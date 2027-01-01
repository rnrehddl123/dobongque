/* Node 22+ 내장 WebSocket과 Chrome으로 휴대폰 화면을 점검한다. 임시 서버와 전용 브라우저 프로필만 쓴다.
 * node crates/server/tests/WebChecks.mjs 서버실행파일 Chrome실행파일 [PNG출력폴더]
 */
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve, dirname, basename } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

const [serverPath, chromePath, output] = process.argv.slice(2);
assert(serverPath && chromePath, '서버 실행 파일과 Chrome 경로를 주세요.');
const temp = resolve(tmpdir());
const root = await mkdtemp(join(temp, 'dobongque-web-'));
const children = [];
const key = randomBytes(32).toString('hex');
const password = randomBytes(18).toString('base64url');
const env = { ...process.env, DQ_DATA_DIR: join(root, 'data'), DQ_DATA_KEY: key, DQ_NOTIFY: 'off',
  DQ_SIGNUP: 'on', DQ_TRUSTED_PROXY: '', DQ_LISTEN: '127.0.0.1:0', DQ_CLIENT_DIR: join(root, 'client') };
const errors = [];
let socket;

async function launch(file, args, stream, pattern, env) {
  const child = spawn(resolve(file), args, { windowsHide: true, env, stdio: ['ignore', 'pipe', 'pipe'] });
  children.push(child);
  return new Promise((accept, reject) => {
    const timer = setTimeout(() => reject(new Error(basename(file) + ' 시작 시간 초과')), 15000);
    child.on('error', reject);
    child.on('exit', code => { clearTimeout(timer); reject(new Error(basename(file) + ' 종료 ' + code)); });
    let text = '';
    child[stream].on('data', bytes => {
      text += bytes;
      const found = pattern.exec(text);
      if (found) { clearTimeout(timer); accept(found[0]); }
    });
  });
}

async function devtools(url) {
  const ws = new WebSocket(url);
  socket = ws;
  let serial = 0;
  const calls = new Map();
  await once(ws, 'open');
  ws.onmessage = ({ data }) => {
    const { id, result, error, method, params } = JSON.parse(data);
    if (method === 'Runtime.exceptionThrown') errors.push(params.exceptionDetails.text);
    if (method === 'Log.entryAdded' && params.entry.source === 'security') errors.push(params.entry.text);
    if (!calls.has(id)) return;
    const { accept, reject, timer } = calls.get(id);
    calls.delete(id);
    clearTimeout(timer);
    if (error) reject(new Error(error.message));
    else accept(result);
  };
  return (method, params = {}) => new Promise((accept, reject) => {
    const id = ++serial;
    const timer = setTimeout(() => reject(new Error(method + ' 시간 초과')), 20000);
    calls.set(id, { accept, reject, timer });
    ws.send(JSON.stringify({ id, method, params }));
  });
}

try {
  const base = await launch(serverPath, [], 'stdout', /http:\/\/127\.0\.0\.1:\d+/, env);
  const credentials = { id: 'web-test', password };
  const auth = await fetch(base + '/api/signup?token=true', { method: 'POST', body: JSON.stringify(credentials),
    headers: { 'Content-Type': 'application/json' } });
  assert.equal(auth.status, 200);
  const { token } = await auth.json();
  execFileSync(resolve(serverPath), ['user', 'admin', credentials.id], { env, windowsHide: true, stdio: 'pipe' });
  async function api(path = '', method = 'GET', data) {
    const response = await fetch(base + '/api' + path, { method, body: JSON.stringify(data),
      headers: { Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' } });
    assert(response.ok, method + ' ' + path + ' ' + response.status);
    return response.status === 204 ? null : response.json();
  }
  assert((await api()).endpoints.length > 0);
  // 처음부터 들어 있는 것만으로는 아이콘 줄과 템플릿 창이 넘치지 않으므로 여섯을 더한다. 가져가는 것은 그중 셋이다.
  const samples = [];
  for (let i = 1; i <= 6; i++) {
    samples.push((await api('/presets', 'POST', { name: '예시 게임 ' + i, resetTime: '05:00', tasks: [{ name: '일일 임무' }, { name: '주간 던전', kind: 'Weekly' }] })).id);
  }
  for (const preset of ['galaxy', 'harbor', 'puzzle', ...samples.slice(0, 3)]) await api('/presets/' + preset, 'POST');
  const main = (await api('/state')).games[0];
  const game = '/games/' + main.id;
  await api(game + '/stamina', 'POST', { count: 131, max: 135 });
  await api(game + '/tasks', 'POST', { name: '주간 도전', kind: 'Weekly', target: 3 });
  const today = Date.parse((await api('/state')).now.slice(0, 10));
  const date = offset => new Date(today + 86400000 * offset).toISOString().slice(0, 10);
  await api(game + '/tasks', 'POST', { name: '겨울 축제 보상 교환', kind: 'Season', target: 3,
    startDate: date(-3), endDate: date(4), video: 'https://example.com/video', note: '보상 받기' });
  const other = (await api('/state')).games[1];
  for (const [name, from, to] of [['다른 게임 행사', -1, 3], ['다른 게임 지난 행사', -6, -4]]) {
    await api('/games/' + other.id + '/tasks', 'POST', { name, kind: 'Season', startDate: date(from), endDate: date(to) });
  }

  const wsUrl = await launch(chromePath, [
    '--headless', '--user-data-dir=' + join(root, 'browser'), '--remote-debugging-port=0',
    '--remote-debugging-address=127.0.0.1', '--no-first-run', '--no-default-browser-check',
    '--disable-background-networking', '--disable-component-update', '--disable-sync',
    '--lang=ko', '--accept-lang=ko', 'about:blank', // 고르지 않은 언어는 브라우저를 따른다
  ], 'stderr', /ws:\/\/127\.0\.0\.1:\d+\/devtools\/browser\/[\w-]+/);
  const port = new URL(wsUrl).port;
  const pages = await (await fetch('http://127.0.0.1:' + port + '/json/list')).json();
  const send = await devtools(pages.find(page => page.type === 'page').webSocketDebuggerUrl);
  await send('Runtime.enable');
  await send('Page.enable');
  await send('Log.enable');
  const run = async expression => {
    const { result, exceptionDetails } = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description || exceptionDetails.text);
    return result.value;
  };
  const wait = async (expression, seconds = 7) => {
    const end = Date.now() + seconds * 1000;
    do {
      if (await run(expression)) return;
      await delay(40);
    } while (Date.now() < end && !errors.length);
    throw new Error('화면 확인 실패 ' + expression + ' ' + errors.join(' '));
  };
  const click = selector => run('document.querySelector(' + JSON.stringify(selector) + ').click()');
  const press = label => run('[...document.querySelectorAll("dialog button")].find(b => b.innerText === ' + JSON.stringify(label) + ').click()');
  const type = (selector, value) => run(`(() => {
    const input = document.querySelector(${JSON.stringify(selector)});
    input.value = ${JSON.stringify(value)};
    input.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  const login = async id => {
    await type('#userId', id);
    await type('#password', password);
    await click('#enter');
    await wait('!document.getElementById("app").hidden && state !== null');
  };
  const fits = async () => {
    assert(await run('document.documentElement.scrollWidth <= innerWidth && (!document.querySelector("dialog").open || document.querySelector("dialog").scrollWidth <= innerWidth)'),
      '가로로 넘친 화면');
  };
  const size = width => send('Emulation.setDeviceMetricsOverride', { width, height: 844, deviceScaleFactor: 1, mobile: true });
  const shot = async name => {
    if (!output) return;
    await mkdir(output, { recursive: true });
    await delay(260);
    const { data } = await send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true });
    await writeFile(join(output, name + '.png'), Buffer.from(data, 'base64'));
  };
  await size(390);
  // 전 버전이 남긴 보관함은 새 서비스 워커가 지운다. 화면을 처음 열기 전에 만들어 둔다.
  await send('Page.navigate', { url: base + '/style.css' });
  await wait('location.pathname === "/style.css" && document.readyState === "complete"');
  for (const name of ['homework-shell-v1', 'dobongque-shell-v0']) {
    await run(`caches.open("${name}").then(cache => cache.put("/", new Response("옛 화면"))).then(() => true)`);
  }
  await send('Page.navigate', { url: base + '/' });
  await wait('document.querySelector("#login")?.hidden === false');
  const worker = await fetch(base + '/sw.js');
  assert.equal(worker.status, 200);
  assert.match(worker.headers.get('content-type'), /^text\/javascript/);
  assert.equal(worker.headers.get('cache-control'), 'no-cache');
  await wait('!!navigator.serviceWorker.controller');
  assert.equal(await run('navigator.serviceWorker.controller.scriptURL'), base + '/sw.js');
  assert.equal(await run('navigator.serviceWorker.ready.then(registration => registration.scope)'), base + '/');
  assert.deepEqual(await run('caches.keys()'), ['dobongque-shell-v1']);
  await shot('login');
  await login('web-test');
  await wait('document.querySelectorAll(".tab").length >= 6');
  await click('[data-key="tab:' + main.id + '"]');
  await fits();
  await shot('card');
  await size(320);
  await fits();
  await shot('narrow');
  await click('button.periodic');
  assert(await run('!document.querySelector(".kind-Weekly") && document.querySelector("button.periodic").ariaExpanded === "false"'));
  await shot('folded');
  await click('button.periodic');
  await fits();
  await size(390);
  await click('#calendar');
  await fits();
  await shot('calendar');
  // 달력에서 아이콘을 누르면 그 게임의 일정만 보이고, 같은 아이콘이나 오늘 탭을 누르면 모두 보인다.
  const tab = id => '[data-key="tab:' + id + '"]';
  const listed = () => run('[...document.querySelectorAll("#card .event-row .detail")].map(row => row.textContent.split(" · ")[0])');
  const marked = () => run('[...document.querySelectorAll(".tab.selected")].map(tab => tab.dataset.key)');
  const bars = () => run('document.querySelectorAll(".event-bar").length');
  const [everything, allBars] = [await listed(), await bars()];
  assert(everything.includes(main.name) && everything.includes(other.name));
  assert.deepEqual(await marked(), []);
  await click(tab(other.id));
  assert(await run('panel() === "calendar"') && (await listed()).every(name => name === other.name));
  assert((await listed()).length > 0 && await bars() > 0 && await bars() < allBars);
  assert.deepEqual(await marked(), ['tab:' + other.id]);
  assert(await run('document.activeElement === document.body || document.activeElement.dataset.key?.startsWith("tab:")'));
  assert.equal(await run('document.querySelector(' + JSON.stringify(tab(other.id)) + ').ariaPressed'), 'true');
  await fits();
  await shot('calendar-filter');
  // 끝난 일정도 보이는 게임에서만 지운다.
  assert(await run('document.querySelector(".ended-line").innerText.includes("끝난 일정")'));
  await click('[data-key="event:add"]');
  assert.equal(await run('document.querySelector("#sheetTitle").textContent'), other.name + ' · 일정 추가');
  await press('취소');
  await click(tab(main.id));
  assert((await listed()).every(name => name === main.name));
  await click(tab(main.id));
  assert.deepEqual([await listed(), await marked()], [everything, []]);
  await click(tab(main.id));
  await click(tab('today'));
  assert.deepEqual([await run('panel()'), await listed(), await marked()], ['calendar', everything, []]);
  await click(tab(main.id));
  await click('#calendar');
  await click('#calendar');
  assert.deepEqual(await marked(), [], '달력을 다시 열면 모든 게임');

  // 밝은 테마: 메뉴에서 바꾸고, 새로 열어도 처음부터 그 색이다.
  const color = selector => run('getComputedStyle(document.querySelector(' + JSON.stringify(selector) + ')).color');
  const theme = () => run('[document.documentElement.dataset.theme, document.querySelector("meta[name=theme-color]").content]');
  assert.deepEqual([await theme(), await color('body')], [['dark', '#1a1b24'], 'rgb(240, 241, 246)']);
  await click('#menuButton');
  await press('밝은 테마 켜기');
  assert.deepEqual([await theme(), await color('body')], [['light', '#f5f6fb'], 'rgb(28, 30, 42)']);
  await click(tab(other.id));
  await fits();
  await shot('light-calendar-filter');
  await click(tab(other.id));
  await shot('light-calendar');
  await click('#calendar');
  await shot('light-card');
  await click(tab('today'));
  await shot('light-today');
  await click('#menuButton');
  await shot('light-menu');
  await press('게임 추가');
  await wait('!!document.querySelector("dialog .template")');
  await shot('light-templates');
  await run('closeSheet()');
  // 본문 스크립트가 돌기 전에 이미 밝아서 어두운 화면이 번쩍이지 않는다.
  const { identifier } = await send('Page.addScriptToEvaluateOnNewDocument', { source:
    'addEventListener("DOMContentLoaded", () => { window.firstTheme = document.documentElement.dataset.theme; });'
    + 'new MutationObserver((_, watch) => { if (document.body) { window.bodyTheme = document.documentElement.dataset.theme; watch.disconnect(); } })'
    + '.observe(document, { childList: true, subtree: true });' });
  await send('Page.reload');
  await wait('document.readyState === "complete" && document.querySelectorAll(".tab").length >= 6');
  assert.deepEqual(await run('[window.bodyTheme, window.firstTheme]'), ['light', 'light']);
  await send('Page.removeScriptToEvaluateOnNewDocument', { identifier });
  await click('#menuButton');
  await press('밝은 테마 끄기');
  assert.deepEqual([await theme(), await color('body')], [['dark', '#1a1b24'], 'rgb(240, 241, 246)']);
  await click(tab(main.id));  await click('#menuButton');
  await shot('menu');
  await press('숙제 추가');
  await shot('task');
  await type('dialog form input:not([type])', '격주 수집 3회');
  await click('[aria-label="격주"]');
  await type('dialog .field:not([hidden]) > input[type=date]', '2026-12-18');
  await fits();
  await shot('biweekly');
  await press('추가');
  await wait('!document.querySelector("dialog").open && document.body.innerText.includes("격주 수집")');
  const current = async () => (await api('/state')).games.find(g => g.id === main.id);
  const created = (await current()).tasks.find(t => t.name === '격주 수집');
  assert.equal(created.kind, 'Biweekly');
  assert.equal(created.target, 3);
  assert.equal(created.biweeklyAnchor.slice(0, 10), '2026-12-18');
  assert(await run('document.querySelector(".periodic").innerText.includes("격주")'));
  const plus = '[data-key="up:' + created.id + '"]';
  const minus = '[data-key="down:' + created.id + '"]';
  await run('window.firstTab = document.querySelector(".tab"); void 0');
  await click(plus);
  await wait('pending.size === 0 && !flushing');
  assert(await run('window.firstTab === document.querySelector(".tab")'), '배지가 그대로인 아이콘 줄을 다시 만듦');
  await run('for (let i = 0; i < 2; i++) document.querySelector(' + JSON.stringify(plus) + ').click()');
  await wait('pending.size === 0 && !flushing');
  assert.equal((await current()).tasks.find(t => t.id === created.id).count, 3);
  // 횟수 전송만 끊는다. 재시도할 때 마지막으로 누른 값 하나만 저장한다.
  const blockCounts = () => run(`window.sendFetch = window.fetch;
    window.fetch = (url, init) => url.endsWith('/count') ? Promise.reject(new TypeError('offline')) : window.sendFetch(url, init);
    void 0`);
  const online = () => run('window.fetch = window.sendFetch; void 0');
  await blockCounts();
  await click(minus);
  await click(minus);
  await wait('!document.getElementById("offline").hidden && pending.size === 1');
  assert.equal((await current()).tasks.find(t => t.id === created.id).count, 3);
  await online();
  await wait('!pending.size && !flushing && document.getElementById("offline").hidden');
  assert.equal((await current()).tasks.find(t => t.id === created.id).count, 1);
  // 보내지 못한 채 페이지를 닫아도 다음에 열 때 이어서 보낸다.
  const saved = async count => assert.equal((await current()).tasks.find(t => t.id === created.id).count, count);
  const reopen = async () => {
    await send('Page.reload');
    await wait('typeof state !== "undefined" && state !== null && !document.getElementById("app").hidden && pending.size === 0 && !flushing');
  };
  const wishes = 'Object.keys(localStorage).filter(key => key.startsWith("wish:")).length';
  await blockCounts();
  await click(plus);
  await wait('pending.size === 1 && !document.getElementById("offline").hidden');
  await saved(1);
  await reopen();
  await saved(2);
  assert.equal(await run(wishes), 0);
  // 닫아 둔 사이 다른 기기에서 고쳤으면 그 값을 지킨다.
  await blockCounts();
  await click(plus);
  await wait('pending.size === 1 && !document.getElementById("offline").hidden');
  await send('Page.navigate', { url: 'about:blank' });
  await api('/tasks/' + created.id + '/count', 'POST', { count: 0 });
  await send('Page.navigate', { url: base + '/' });
  await wait('typeof state !== "undefined" && state !== null && !document.getElementById("app").hidden && !flushing');
  await saved(0);
  assert.equal(await run(wishes), 0);
  assert(await run('document.querySelector("#toast").textContent.includes("다른 기기")'));
  await click(plus);
  await wait('pending.size === 0 && !flushing');
  await saved(1);
  // 열어 둔 탭도 다른 기기가 먼저 고친 횟수를 덮어쓰지 않는다. 화면과 서버가 모두 그 기기의 값이어야 한다.
  const elsewhere = async (count, id = created.id) => {
    await api('/tasks/' + id + '/count', 'POST', { count });
    if (id === created.id) await saved(count);
  };
  const seen = count => wait('!pending.size && !flushing && findTask(' + JSON.stringify(created.id) + ').count === ' + count);
  const warned = () => run('!document.querySelector("#toast").hidden && document.querySelector("#toast").textContent.includes("다른 기기")');
  const kept = async count => {
    await seen(count);
    assert(await warned(), '다른 기기에서 바뀐 것을 알리지 않음');
    await delay(300);
    await saved(count);
    assert.equal(await run('document.querySelector(\'[data-key="value:' + created.id + '"]\').innerText'), count + '/3');
    assert.equal(await run(wishes), 0);
  };
  const quiet = async count => {
    await seen(count);
    await saved(count);
    assert(!await warned(), '이 탭에서 고친 것을 다른 기기의 것으로 알림');
    assert.equal(await run(wishes), 0);
  };
  const reset = async () => { await run('hideToast()'); await elsewhere(0); await seen(0); };
  // 끊긴 사이 다른 기기에서 끝냈으면 다시 이어져도 보내지 않는다.
  await reset();
  await blockCounts();
  await click(plus);
  await wait('pending.size === 1 && !document.getElementById("offline").hidden');
  await elsewhere(3);
  await wait('pending.size === 0');
  await online();
  await kept(3);
  // 바뀔 때까지 기다리는 요청의 답을 붙잡아, 다른 기기에서 고친 것을 모르는 채로 보내게 한다. 보낸 횟수의 응답 코드를 적어 둔다.
  const other2 = main.tasks.find(t => t.kind === 'Daily' && t.target === 1).id;
  const holdNews = async () => {
    await run(`window.sendFetch = window.fetch; window.held = []; window.codes = [];
      window.fetch = (url, init) => {
        if (url.includes('?wait=')) return new Promise((accept, reject) => window.held.push(() => window.sendFetch('/api/state').then(accept, reject)));
        const reply = window.sendFetch(url, init);
        return url.endsWith('/count') ? reply.then(answer => { window.codes.push(answer.status); return answer; }) : reply;
      };
      void 0`);
    await elsewhere(1, other2);
    await wait('window.held.length === 1');
  };
  const release = async () => { await online(); await run('window.held.forEach(go => go()); void 0'); };
  // 다른 숙제만 바뀌었으면 412를 받아도 새 버전으로 다시 보내 저장한다.
  await reset();
  await holdNews();
  await elsewhere(0, other2);
  await click(plus);
  await quiet(1);
  assert.deepEqual(await run('window.codes'), [412, 200]);
  await release();
  // 같은 숙제가 바뀌었으면 412 뒤에 다시 보내지 않는다.
  await reset();
  await holdNews();
  await elsewhere(3);
  await click(plus);
  await kept(3);
  assert.deepEqual(await run('window.codes'), [412]);
  await release();
  await elsewhere(0, other2);
  // 보내는 요청만 늦어지는 사이 최신 상태를 먼저 받았다. 늦은 요청은 저장되지 않는다.
  const holdCount = () => run(`window.sendFetch = window.fetch; window.held = []; window.codes = [];
    window.fetch = (url, init) => !url.endsWith('/count') ? window.sendFetch(url, init)
      : new Promise((accept, reject) => window.held.push(() => window.sendFetch(url, init)
        .then(answer => { window.codes.push(answer.status); accept(answer); }, reject)));
    void 0`);
  await reset();
  await holdCount();
  await click(plus);
  await wait('window.held.length === 1');
  await elsewhere(3);
  await wait('pending.size === 0');
  await release();
  await kept(3);
  assert.deepEqual(await run('window.codes'), [412]);
  // 보내는 사이 한 번 더 누른 값도 마찬가지다. 다른 기기의 값이 보내던 값과 같아도 이 탭이 저장한 것은 아니다.
  await reset();
  await holdCount();
  await click(plus);
  await wait('window.held.length === 1');
  await click(plus);
  await elsewhere(1);
  await wait('state.games.some(g => g.tasks.some(t => t.id === ' + JSON.stringify(created.id) + ' && taskIndex.get(t.id).saved === 1))');
  await release();
  await kept(1);
  assert.deepEqual(await run('window.codes'), [412]);
  // 연달아 누르면 앞의 것이 저장된 뒤 마지막 값을 이어서 보낸다.
  await reset();
  await holdCount();
  await click(plus);
  await wait('window.held.length === 1');
  await click(plus);
  await click(plus);
  await release();
  await quiet(3);
  assert.deepEqual(await run('window.codes'), [200]);
  // 저장은 됐는데 답만 끊겼으면 다른 기기의 것으로 잘못 알지 않고, 그 뒤에 누른 것을 이어서 저장한다. 페이지를 새로 열어도 같다.
  for (const reopens of [false, true]) {
    await reset();
    await holdNews();
    await run(`window.lost = undefined; window.heldFetch = window.fetch;
      window.fetch = (url, init) => !url.endsWith('/count') ? window.heldFetch(url, init)
        : (window.lost ??= window.sendFetch(url, init)).then(() => Promise.reject(new TypeError('offline')));
      void 0`);
    await click(plus);
    await wait('!!window.lost && !document.getElementById("offline").hidden');
    await saved(1);
    await click(plus);
    if (reopens) await reopen();
    else await release();
    await quiet(2);
    await elsewhere(0, other2);
  }
  await elsewhere(1);
  await seen(1);
  // 자리가 있으면 한 줄로 적고, 체크해도 줄 높이가 달라지지 않는다.
  // 오늘까지인 숙제는 분까지 적어 두 줄이 될 수 있으므로 아닌 것을 고른다. 모두 오늘까지인 날에는 높이가 그대로인지만 본다.
  const longer = main.tasks.filter(t => ['Weekly', 'Monthly'].includes(t.kind) && !t.optional);
  const weekly = longer.find(t => !t.dueToday) ?? longer[0];
  for (const width of [390, 320]) {
    await size(width);
    const heights = () => run('JSON.stringify([...document.querySelectorAll(".task")].map(row => row.offsetHeight))');
    const before = await heights();
    if (width === 390 && !weekly.dueToday) assert(await run('document.querySelector(\'[data-key="check:' + weekly.id + '"]\').offsetHeight <= 46'));
    for (let turn = 0; turn < 2; turn++) {
      await click('[data-key="check:' + weekly.id + '"]');
      await wait('pending.size === 0 && !flushing');
      assert.equal(await heights(), before, width + '에서 체크하면 줄이 움직임');
    }
  }
  await size(390);
  // 초기화 시각이 바뀌었으면 옛 주기의 미전송 횟수를 주지 않는다.
  await blockCounts();
  await click(plus);
  await wait('pending.size === 1 && !document.getElementById("offline").hidden');
  await api('/tasks/' + created.id, 'PATCH', { resetTimeOverride: '09:17' });
  await wait('pending.size === 0');
  await online();
  await wait('!flushing');
  assert.notEqual((await current()).tasks.find(t => t.id === created.id).count, 2);
  // 메뉴를 열어 두고 위젯에서 고친 값으로 폼을 연다.
  await click('#menuButton');
  await api(game, 'PATCH', { name: '새 게임 이름' });
  await wait('document.querySelector(".card-head .name").textContent === "새 게임 이름"');
  await press('게임 설정');
  assert.equal(await run('document.querySelector("dialog .fields input:not([type])").value'), '새 게임 이름');
  await type('dialog .fields input:not([type])', '은하 탐험대 테스트');
  await type('dialog input[type=time]', '06:10');
  await click('dialog [aria-label="금요일"]');
  await type('dialog input[type=date]', '2026-12-11');
  await shot('settings');
  await press('저장');
  await wait('!document.querySelector("dialog").open');
  const changed = await current();
  assert.equal(changed.resetTime, '06:10');
  assert.equal(changed.weeklyResetDay, 'Friday');
  assert.equal(changed.biweeklyAnchor.slice(0, 10), '2026-12-11');
  // 편집 창을 열어 둔 사이 위젯이 저장한 이름을 옛 화면으로 덮지 않는다.
  await click('#menuButton');
  await press('게임 설정');
  await type('dialog .fields input:not([type])', '겹친 수정');
  await api(game, 'PATCH', { name: '은하 탐험대' });
  await press('저장');
  await wait('document.querySelector("dialog .error")?.textContent.includes("다른 기기")');
  assert.equal((await current()).name, '은하 탐험대');
  assert.equal(await run('document.querySelector("dialog .fields input:not([type])").value'), '겹친 수정');
  await shot('conflict');
  await press('취소');
  await wait('document.querySelector(".card-head .name").textContent === "은하 탐험대"');
  // 이미 다 가져온 게임은 새로 고를 게임의 아래에 둔다.
  await click('#menuButton');
  await press('게임 추가');
  await wait('document.querySelectorAll("dialog .template").length > 6');
  assert(await run(`(() => {
    const full = [...document.querySelectorAll('dialog .template')].map(row => row.disabled);
    return full.includes(true) && !full[0] && full.lastIndexOf(false) < full.indexOf(true);
  })()`));
  await shot('templates');
  await click('dialog .dismiss');
  await click('#menuButton');
  await press('게임 순서 변경');
  await shot('games');
  await click('dialog [aria-label="은하 탐험대 아래로"]');
  await wait('document.querySelector(".order-row:nth-child(2) .name").textContent === "은하 탐험대"');
  assert.equal((await api('/state')).games[1].id, main.id);
  await click('dialog .dismiss');
  await click('[data-key="edit"]');
  await click('[data-key="order"]');
  const first = changed.tasks.find(t => t.kind === 'Daily' && !t.optional);
  await shot('tasks');
  await click('[data-key="move:' + first.id + ':1"]');
  await wait('document.querySelector(".order-row .name").textContent !== ' + JSON.stringify(first.name));
  assert.equal((await current()).tasks.filter(t => t.kind === 'Daily' && !t.optional)[1].id, first.id);
  await click('dialog .dismiss');
  // 삭제 알림을 연달아 눌러도 한 건만 복원한다.
  await click('[data-key="edit:' + first.id + '"]');
  await press('삭제');
  await wait('!document.querySelector("#toast").hidden && !!document.querySelector("#toast .undo")');
  await run('window.undoButton = document.querySelector("#toast .undo"); window.undoButton.click(); window.undoButton.click()');
  await wait('state.games.find(g => g.id === ' + JSON.stringify(main.id) + ').tasks.some(t => t.name === ' + JSON.stringify(first.name) + ')');
  assert.equal((await current()).tasks.filter(t => t.name === first.name).length, 1);
  assert(await run('window.undoButton.disabled'));
  await click('[data-key="edit"]');
  assert.equal(await run('hostOf("https://public.example@private.example/")'), null);
  assert.equal(await run('noteLinks("https://example.com/path").length'), 1);
  // 하루짜리 일정은 종료 시각을 따로 적는다. 비운 시각이 언제가 되는지 창에 보인다.
  const inPeriod = nth => 'dialog .period .field:nth-child(' + nth + ') input';
  await click('[data-key="add"]');
  await click('dialog [aria-label="시즌"]');
  assert(await run('document.querySelector("dialog .period .hint").textContent.includes("06:10에 시작하고 끝나요")'));
  await type('dialog form input:not([type])', '하루 행사');
  for (const nth of [1, 3]) await type(inPeriod(nth), date(1));
  await press('추가');
  await wait('document.querySelector("dialog .error").textContent.includes("종료 시각")');
  await type(inPeriod(2), '10:00');
  assert(await run('document.querySelector("dialog .period .hint").textContent.includes("같은 10:00에 끝나요")'));
  await type(inPeriod(4), '22:30');
  await fits();
  await shot('day-event');
  await press('추가');
  await wait('!document.querySelector("dialog").open && document.body.innerText.includes("하루 행사")');
  const oneDay = (await current()).tasks.find(t => t.name === '하루 행사');
  assert.deepEqual([oneDay.resetTimeOverride, oneDay.endTimeOverride, oneDay.startsAt.slice(0, 16), oneDay.endsAt.slice(0, 16)],
    ['10:00', '22:30', date(1) + 'T10:00', date(1) + 'T22:30']);
  assert(!await run('periodText(findTask(' + JSON.stringify(oneDay.id) + ')).includes("~")'));
  await click('#menuButton');
  await press('숙제 편집');
  await click('[data-key="edit:' + oneDay.id + '"]');
  assert.deepEqual(await run('[...document.querySelectorAll("dialog .period input")].map(input => input.value)'), [date(1), '10:00', date(1), '22:30']);
  await click('dialog .dismiss');
  await click('[data-key="edit"]');

  // 행동력: 그 게임에서 쓰는 양을 빼고, 목표치까지 언제 차는지 본다.
  await click('[data-key="stamina"]');
  assert.deepEqual(await run('[...document.querySelectorAll("dialog .quick button")].map(b => b.innerText)'), ['−12', '−24', '−36', '0으로', '가득']);
  await type('dialog .thirds .field:nth-child(1) input', '100');
  await type('dialog .thirds .field:nth-child(3) input', '6:00');
  const arrival = async goal => { await type('dialog .goal-line input', goal); return run('document.querySelector("dialog .goal-line .hint").textContent'); };
  assert.match(await arrival('120'), /^\d+월 \d+일 \d\d:\d\d · 2시간 뒤$/);
  assert.equal(await arrival('90'), '이미 90만큼 있어요.');
  assert.equal(await arrival('999'), '최대보다 큰 값은 저절로 차지 않아요.');
  await arrival('120');
  await fits();
  await shot('stamina');
  await press('취소');

  // 알림을 끈 게임은 목록에 남고 급한 색만 빠진다. 보관한 게임은 화면에서 빠지고 한 번에 돌아온다.
  await click('#menuButton');
  await press('이 게임 알림 끄기');
  await wait('state.games.find(g => g.id === ' + JSON.stringify(main.id) + ').muted');
  assert(await run('!document.querySelector("#card .urgent") && document.querySelector(' + JSON.stringify(tab(main.id)) + ').title.includes("알림을 꺼 둔")'));
  await click('#menuButton');
  await press('이 게임 알림 켜기');
  await wait('!state.games.find(g => g.id === ' + JSON.stringify(main.id) + ').muted');
  const summary = await run('overall().total');
  await click('#menuButton');
  await press('잠시 쉬기 (보관)');
  assert(await run('document.querySelector("dialog .preview, dialog .weeks + .hint").textContent.includes("직접 꺼낼 때까지")'));
  await press('쉬기');
  await wait('!document.querySelector(' + JSON.stringify(tab(main.id)) + ')');
  assert(await run('overall().total') < summary && (await current()).paused && (await current()).pausedUntil === null);
  await click('#menuButton');
  await fits();
  await shot('paused-menu');
  await press('보관한 게임 1개');
  await shot('paused');
  const shortDate = offset => date(offset).slice(5).split('-').map(Number).join('/');
  const pausedDetail = () => run('document.querySelector("dialog .paused-line .detail")?.textContent ?? ""');
  await click('dialog .paused-line .link');
  await type('dialog input[type=date]', date(0));
  await press('저장');
  await wait('document.querySelector("dialog .error").textContent.includes("내일이나 그 뒤")');
  await press('+2주');
  assert.equal(await run('document.querySelector("dialog input[type=date]").value + document.querySelector("dialog .error").textContent'), date(14));
  await fits();
  await press('저장');
  await wait('document.querySelector("#sheetTitle").textContent === "보관한 게임"');
  assert((await pausedDetail()).endsWith(' · ' + shortDate(14) + ' 복귀'), await pausedDetail());
  assert.equal((await current()).pausedUntil.slice(0, 10), date(14));
  await click('dialog .paused-line .link');
  await press('기한 없이');
  await press('저장');
  await wait('document.querySelector("#sheetTitle").textContent === "보관한 게임"');
  assert(!(await pausedDetail()).includes('복귀') && (await current()).pausedUntil === null);
  await click('dialog .item.template');
  await wait('document.querySelector(".card-head .name")?.textContent === "은하 탐험대"');
  assert(!(await current()).paused && await run('overall().total') === summary);
  await click('#menuButton');
  await press('잠시 쉬기 (보관)');
  await press('+1주');
  await press('쉬기');
  await wait('document.querySelector("#toast").textContent.includes(' + JSON.stringify(shortDate(7) + ' 복귀') + ')');
  await click('#toast .undo');
  await wait('document.querySelector(".card-head .name")?.textContent === "은하 탐험대"');
  assert(!(await current()).paused && (await current()).pausedUntil === null);
  const everyGame = (await api('/state')).games.map(g => g.id);
  for (const id of everyGame) await api('/games/' + id, 'PATCH', { paused: true });
  await wait('!!document.querySelector("[data-key=paused]")');
  assert(await run('document.querySelector("#card").innerText.includes("모든 게임을 쉬고 있어요") && !document.querySelector(".tab") && panel() === "game"'));
  await fits();
  await shot('paused-all');
  for (const id of everyGame) await api('/games/' + id, 'PATCH', { paused: false });
  await wait('document.querySelectorAll(".tab").length > 6');
  await click(tab(main.id));

  // 교환: 코드를 복사하고 넣는 페이지를 연다. 돌아오면 바로 썼다고 표시할 수 있다. 바깥 주소는 열지 않는다.
  await api('/presets/harbor/codes', 'POST', { code: 'WEBTEST2026', rewards: 'Gems x60' });
  const harbor = (await api('/state')).games.find(g => g.presetId === 'harbor');
  await wait('state.games.some(g => g.codes.length > 0)');
  await click(tab(harbor.id));
  await click('[data-key="codes"]');
  const link = 'document.querySelector("dialog .code a.link")';
  assert.match(await run(link + '.href'), /^https:\/\/example\.com\/redeem\?code=WEBTEST2026$/);
  assert.equal(await run(link + '.innerText'), '교환');
  await run('window.realCopy = window.copyNow; window.copyNow = text => { window.copiedCode = text; return true; };'
    + link + '.addEventListener("click", event => event.preventDefault()); ' + link + '.click(); window.copyNow = window.realCopy; void 0');
  assert.equal(await run('window.copiedCode'), 'WEBTEST2026');
  await wait('document.querySelector("dialog .copy").innerText === "썼어요"');
  await fits();
  await shot('codes');
  await click('dialog .copy');
  await wait('document.querySelector("dialog .code").classList.contains("used") && state.games.some(g => g.codes.some(c => c.used))');
  await click('dialog .dismiss');

  // 휴대폰 알림: 받는 곳의 주소와 토큰은 저장한 뒤 다시 보이지 않는다.
  const secret = randomBytes(24).toString('base64url');
  await click('#menuButton');
  await press('휴대폰 알림');
  await wait('document.querySelector("#sheetTitle").textContent === "휴대폰 알림"');
  assert(await run('document.querySelector("dialog .error").textContent.includes("보내지 않도록") && !document.querySelector("dialog .current")'));
  await press('저장');
  await wait('[...document.querySelectorAll("dialog .error")].at(-1).textContent.includes("웹훅")');
  await click('dialog [aria-label="텔레그램"]');
  await shot('notifications-new');
  await type('dialog .target .field:nth-child(2) input', '123456789:' + secret);
  await type('dialog .target .field:nth-child(3) input', '987654321');
  await type('dialog .period .field:nth-child(1) input', '90');
  await press('저장');
  await wait('document.querySelector("dialog .current")?.innerText.includes("텔레그램 대화 …4321")');
  assert(await run('!document.querySelector("dialog").innerHTML.includes(' + JSON.stringify(secret) + ') && [...document.querySelectorAll("dialog .target input")].every(input => !input.value)'));
  const alerts = await api('/notifications');
  assert.deepEqual([alerts.target.kind, alerts.resetMinutes, alerts.stamina, alerts.codes], ['telegram', 90, true, true]);
  assert(!JSON.stringify(alerts).includes(secret));
  await press('시험 알림 보내기');
  await wait('document.querySelector("dialog .current").innerText.includes("보내지 않게 설정")');
  await fits();
  await shot('notifications');
  await size(320);
  await fits();
  await shot('notifications-narrow');
  await size(390);
  await press('그만 받기');
  await wait('!document.querySelector("dialog").open');
  assert.equal((await api('/notifications')).target, null);

  // 달력 구독: 주소는 만들 때 한 번만 보이고, 로그인 없이 읽히며, 끊으면 바로 막힌다.
  await click('#menuButton');
  await press('달력 구독');
  await wait('document.querySelector("#sheetTitle").textContent === "달력 구독"');
  await press('주소 만들기');
  await wait('!!document.querySelector("dialog input[readonly]")');
  const feed = await run('document.querySelector("dialog input[readonly]").value');
  assert(feed.startsWith(base + '/api/calendar.ics?token='));
  await fits();
  await shot('calendar-feed');
  const calendar = await fetch(feed);
  assert.match(calendar.headers.get('content-type'), /^text\/calendar/);
  assert((await calendar.text()).includes('하루 행사'));
  await click('dialog .switch input');
  assert((await run('document.querySelector("dialog input[readonly]").value')).endsWith('&undone=true'));
  await press('닫기');
  await click('#menuButton');
  await press('달력 구독');
  await wait('document.querySelector("dialog .fields")?.innerText.includes("만든 주소를 쓰고 있어요")');
  assert(await run('!document.querySelector("dialog input[readonly]")'));
  await press('주소 끊기');
  await wait('!document.querySelector("dialog").open');
  assert.equal((await fetch(feed)).status, 401);

  // 리딤코드를 모으는 곳: 적어 둔 곳이 없으면 어디에 적는지 알린다. 있을 때의 모습은 밖에서 읽지 않도록 서버의 답을 흉내 내서 본다.
  const openSites = preset => {
    const [last, before] = ['2026-12-24T09:00:00+09:00', '2026-12-23T21:00:00+09:00'];
    const sources = [
      { preset, site: 'codes.example.com', count: 3, checkedAt: last, succeededAt: last, error: null },
      { preset: 'second', site: 'a-very-long-name-for-a-list.example.org', count: 1, checkedAt: last, succeededAt: before, error: '목록 대신 503 응답을 받았습니다.' },
      { preset: 'third', site: 'example.net', count: null, checkedAt: null, succeededAt: null, error: null }];
    return run('window.realAsk = window.ask; window.ask = async () => (' + JSON.stringify({ sources }) + ');'
      + 'openCodeStatus().then(() => { window.ask = window.realAsk; return true; })');
  };
  await click('#menuButton');
  for (const title of ['게임 추가', '템플릿 고치기', '리딤코드 수집 상태']) {
    await press(title);
    await wait('document.querySelector("dialog").open && document.querySelector("#sheetTitle").textContent === ' + JSON.stringify(title));
  }
  assert(await run('document.querySelector("dialog .hint").textContent.includes("sources.json") && !document.querySelector("dialog .source")'));
  await fits();
  await shot('code-status-none');
  await openSites('harbor');
  assert.deepEqual(await run('[...document.querySelectorAll("dialog .source")].map(row => row.innerText.split(/\\s*\\n\\s*/))'), [
    ['달빛 항구', 'codes.example.com', '3개', '받은 때 12월 24일 09:00'],
    ['second', 'a-very-long-name-for-a-list.example.org', '실패', '12월 24일 09:00 · 목록 대신 503 응답을 받았습니다.', '마지막 성공 12월 23일 21:00'],
    ['third', 'example.net', '확인 전']]);
  for (const width of [320, 390]) {
    await size(width);
    await fits();
    await shot('code-status-' + width);
  }
  // 모은 코드에는 가져온 곳을 적고, 관리자의 목록에서도 지우는 버튼을 두지 않는다.
  await run('loadTemplates().then(list => { list.find(t => t.id === "harbor").codes.push({ code: "FOUND2026", rewards: "", verified: false, source: "codes.example.com" }); })'
    + '.then(() => openTemplateCodes("harbor")).then(() => true)');
  assert.deepEqual(await run('[...document.querySelectorAll("dialog .item.template")].map(row => [row.tagName, ...row.innerText.split(/\\s*\\n\\s*/)])'),
    [['BUTTON', 'WEBTEST2026', '확인됨', '×'], ['DIV', 'FOUND2026', 'codes.example.com', '미확인']]);
  await fits();
  await shot('code-list');
  await run('templatesVersion = null; void 0');
  const credit = 'state.games.find(g => g.codes.length > 0).codes[0]';
  assert.equal(await run('openCodes(null), document.querySelector("dialog .sites")'), null);
  assert.equal(await run(credit + '.source = "codes.example.com", openCodes(null), document.querySelector("dialog .sites").textContent'), '코드 출처: codes.example.com');
  await fits();
  await shot('code-credit');
  await click('dialog .dismiss');

  // 개별 시각이 게임 기본과 다른 일일 숙제에만 남은 시간을 적고 재촉한다. 카드 위쪽에는 가장 가까운 초기화를 적는다.
  const clockNow = Date.parse((await api('/state')).now) + 9 * 3600000;
  const at = minutes => new Date(clockNow + minutes * 60000).toISOString().slice(11, 16);
  const special = (await api('/games', 'POST', { name: '개별 시각', resetTime: at(240) })).games.at(-1);
  const plain = '/games/' + special.id;
  await api(plain + '/tasks', 'POST', { name: '기본 일일' });
  const early = (await api(plain + '/tasks', 'POST', { name: '개별 일일', resetTimeOverride: at(60) })).games.at(-1).tasks[1];
  await wait('!!document.querySelector(' + JSON.stringify(tab(special.id)) + ')');
  await click(tab(special.id));
  const daily = () => run('[...document.querySelectorAll("#card .task.kind-Daily")].map(row => [row.querySelector(".name").innerText, row.querySelector(".when")?.innerText ?? "", row.classList.contains("urgent")])');
  const headLeft = () => run('document.querySelector(".card-head .reset").innerText');
  for (const [minutes, head, mine] of [[60, /^초기화까지 (59분|1시간 0분)$/, /^(59분|1시간 0분) 남음$/],
    [600, /^초기화까지 (3시간 59분|4시간 0분)$/, /^(9시간 5\d분|10시간 0분) 남음$/],
    [240, /^초기화까지 (3시간 59분|4시간 0분)$/, /^$/]]) {
    await api('/tasks/' + early.id, 'PATCH', { resetTimeOverride: at(minutes) });
    await wait('findTask(' + JSON.stringify(early.id) + ').resetTimeOverride === ' + JSON.stringify(at(minutes)));
    const [base, own] = await daily();
    assert.deepEqual(base, ['기본 일일', '', false], minutes + '분 뒤');
    assert.match(own[1], mine);
    assert.equal(own[2], minutes !== 240);
    assert.match(await headLeft(), head);
    await fits();
    if (minutes === 60) await shot('own-reset');
  }

  // 시작하기 전에 끝나게 저장된 이전 일정은 달력에서 빼고 고치라고 알린다. 이제는 이렇게 저장할 수 없어서 동기화로 넣는다.
  const day = date(2) + 'T00:00:00';
  await api('/sync', 'POST', { Games: [{ Id: 'reversed-game', Name: '뒤집힌 게임', ResetTime: '09:00', Tasks: [
    { Id: 'reversed-task', Name: '뒤집힌 행사', Kind: 'Season', StartDate: day, EndDate: day, EndTimeOverride: '08:00' }] }] });
  await wait('!!findTask("reversed-task")');
  await click(tab('reversed-game'));
  assert(await run('document.querySelector("#card .task.kind-Season.soon .when").innerText === "기간 확인" && !document.querySelector("#card .task.inactive")'));
  await click('#calendar');
  await click(tab('reversed-game'));
  assert.equal(await bars(), 0);
  assert(await run('document.querySelector("#card .section .soon").innerText === "기간을 고쳐야 하는 일정" && !document.querySelector("#card").innerText.includes("기간 없는 시즌 숙제")'));
  assert.equal(await run('document.querySelector("#card .event-row .phase").innerText'), '기간 확인');
  await fits();
  await shot('reversed');
  await click('#menuButton');
  await press('달력 구독');
  await wait('document.querySelector("dialog .fields")?.innerText.includes("시작하기 전에 끝나는 일정 1개는 빠져요")');
  await fits();
  await click('dialog .dismiss');
  await click('[data-key="edit:reversed-task"]');
  await type(inPeriod(4), '10:00');
  await press('저장');
  await wait('!document.querySelector("dialog").open && !document.querySelector("#card").innerText.includes("기간을 고쳐야 하는 일정")');
  assert.equal(await bars(), 1);
  // 게임의 기본 시각을 옮겨 일정이 뒤집히면 저장하지 않고 까닭을 보인다.
  await click('#calendar');
  await click('#menuButton');
  await press('게임 설정');
  await type('dialog input[type=time]', '11:00');
  await press('저장');
  await wait('document.querySelector("dialog .error")?.textContent.includes("뒤집힌 행사")');
  await fits();
  await shot('reversed-settings');
  await press('취소');
  assert.equal((await api('/state')).games.find(g => g.id === 'reversed-game').resetTime, '09:00');
  for (const id of ['reversed-game', special.id]) await api('/games/' + id, 'DELETE');
  await wait('!document.querySelector(' + JSON.stringify(tab('reversed-game')) + ') && !document.querySelector(' + JSON.stringify(tab(special.id)) + ')');
  await click(tab(main.id));

  // 템플릿에 공유할 정보를 미리 보고 직접 고른 이벤트만 올린다.
  const temporary = (await api('/games', 'POST', { name: '테스트 공유 게임' })).games.at(-1);
  const tasksPath = '/games/' + temporary.id + '/tasks';
  await api(tasksPath, 'POST', { name: '일일 미션', note: '개인 메모' });
  for (const title of ['공개', '비공개']) {
    await api(tasksPath, 'POST', { name: title, kind: 'Season', sourceKey: title, endDate: date(5), note: title + ' 내용' });
  }
  await wait('state.games.at(-1).tasks.length === 3 && state.games.at(-1).id === ' + JSON.stringify(temporary.id));
  await click('[data-key="tab:' + temporary.id + '"]');
  await click('#menuButton');
  await press('템플릿으로 올리기');
  assert.equal(await run('document.querySelectorAll("dialog .picks input:not(:checked)").length'), 2);
  await click('dialog .picks input');
  await fits();
  await shot('publish');
  await press('올리기');
  await wait('!document.querySelector("dialog").open && !!state.games.at(-1).presetId');
  const published = (await api('/presets')).find(preset => preset.name === temporary.name);
  assert.deepEqual(published.events.map(event => event.note), ['공개 내용']);
  assert(!JSON.stringify(published).includes('개인 메모'));
  await click('[data-key="tab:' + main.id + '"]');
  // 다른 탭이 로그인 쿠키를 교체한 경우 현재 탭의 대기 중인 체크를 다른 계정에 보내지 않는다.
  const ownAccount = await run('state.accountId');
  await blockCounts();
  await click(plus);
  await wait('pending.size === 1 && !document.getElementById("offline").hidden');
  assert.equal(await run(`window.sendFetch('/api/signup', { method: 'POST', headers: {'Content-Type': 'application/json'},
    body: JSON.stringify(${JSON.stringify({ id: 'web-other', password })}) }).then(r => r.status)`), 204);
  await run('load("/api/state").catch(report)');
  await wait('!document.querySelector("#login").hidden');
  assert(await run('pending.size === 1 && !document.querySelector("#card").textContent'));
  await online();
  await login('web-other');
  assert.notEqual(await run('state.accountId'), ownAccount);
  assert(await run('state.games.length === 0 && pending.size === 0'));
  await click('#menuButton');
  await press('로그아웃 (web-other)');
  await wait('!document.querySelector("#login").hidden');

  // 영어 화면. 이름을 모두 영어로 지은 계정에서 한국어가 보이면 화면이 적은 것이다.
  {
    assert.equal(await run('english'), false);
    const reload = async () => {
      await run('window.isOld = true');
      await send('Page.reload');
      await wait('!window.isOld && document.readyState === "complete" && (state !== null || !document.querySelector("#login").hidden)');
    };
    await run('prefs.english = true');
    await reload();
    const korean = () => run(`(() => {
      const said = [document.title, document.body.innerText];
      for (const node of document.querySelectorAll('body *')) {
        said.push(node.title, node.placeholder, node.getAttribute('aria-label'), node.dataset?.wide);
      }
      return said.join('\\n').split('\\n').filter(line => /[가-힣]/.test(line) && line !== '한국어로 바꾸기').join(' | ');
    })()`);
    const clean = async name => {
      assert.equal(await korean(), '', name);
      await fits();
      await shot('en-' + name);
    };
    await clean('login');
    await click('#join');
    await clean('signup');
    await type('#userId', 'web-test');
    await type('#password', password);
    await click('#enter');
    await wait('document.querySelector("#loginError").textContent !== ""');
    await clean('signup-taken');
    await type('#userId', 'web-english');
    await click('#enter');
    await wait('!document.getElementById("app").hidden && state !== null');
    await clean('empty');
    const english = async (path, method, body) => {
      const sent = { method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) };
      const status = await run('fetch(' + JSON.stringify('/api' + path) + ', ' + JSON.stringify(sent) + ').then(reply => reply.status)');
      assert.equal(status, 200, path);
      await run('load("/api/state")');
    };
    // 템플릿과 이어진 게임이라야 행동력과 리딤코드가 보인다.
    await english('/presets/harbor', 'POST', { tasks: [(await api('/presets/harbor')).tasks[0].name] });
    await english('/games', 'POST', { name: 'Second game' });
    const [first, second] = await run('state.games.map(game => game.id)');
    await english('/tasks/' + await run('state.games[0].tasks[0].id'), 'PATCH', { name: 'Login' });
    await english('/games/' + first, 'PATCH', { name: 'First game' });
    await english('/games/' + first + '/stamina', 'POST', { count: 100, max: 240 });
    for (const task of [{ name: 'Weekly boss', kind: 'Weekly', target: 3 }, { name: 'Tower', kind: 'Biweekly' }, { name: 'Shop', kind: 'Monthly' },
      { name: 'Visit friends', optional: true }, { name: 'Winter event', kind: 'Season', startDate: date(-3), endDate: date(4), target: 5,
        note: 'Bring keys https://example.com https://youtu.be/a', video: 'https://youtu.be/b' },
      { name: 'New year', kind: 'Season', startDate: date(3), endDate: date(9) }, { name: 'Old event', kind: 'Season', startDate: date(-9), endDate: date(-4) },
      { name: 'Someday', kind: 'Season' }]) await english('/games/' + first + '/tasks', 'POST', task);
    await english('/games/' + second + '/tasks', 'POST', { name: 'Daily run', note: 'Only text' });
    for (const width of [390, 320]) {
      await size(width);
      if (await run('panel() !== "game"')) await run('show(state.games[0])');
      await click(tab(first));
      await clean('card-' + width);
      await click(tab('today'));
      await clean('today-' + width);
      await click('#calendar');
      await clean('calendar-' + width);
      await click('#calendar');
    }
    await size(390);
    await click(tab(first));
    await click('[data-key="edit"]');
    await clean('edit');
    await click('[data-key="edit"]');
    // 창마다 연다. 저장을 눌러 보면 비운 칸의 오류도 보인다.
    const sheets = {
      menu: 'openMenu()', task: 'openTaskForm(state.games[0], null)', event: 'openTaskForm(state.games[0], null, true)',
      'task-season': 'openTaskForm(state.games[0], state.games[0].tasks.find(task => task.name === "Winter event"))',
      note: 'openNote(state.games[0], state.games[0].tasks.find(task => task.name === "Winter event"))',
      counts: 'openCounts(state.games[0].tasks.find(task => task.target === 3).id)', stamina: 'openStamina(state.games[0])',
      codes: 'openCodes(null)', game: 'openGameForm(state.games[0])', 'game-new': 'openGameForm()', icon: 'openIcon(state.games[0])',
      order: 'openOrder(state.games[0])', 'order-games': 'openOrder()', remove: 'openRemoveGame(state.games[0])', password: 'openPasswordForm()',
      notifications: 'openNotifications()', feed: 'openFeed()', paused: 'openPaused()',
    };
    for (const [name, open] of Object.entries(sheets)) {
      await run('Promise.resolve(' + open + ').then(() => true)');
      await wait('document.querySelector("dialog").open');
      await clean('sheet-' + name);
      if (name === 'task' || name === 'game-new' || name === 'password') {
        await run('document.querySelector("dialog form").requestSubmit()');
        await clean('sheet-' + name + '-error');
      }
      await run('closeSheet()');
    }
    await openSites('first');
    await clean('sheet-code-status');
    await run(credit + '.source = "codes.example.com", openCodes(null)');
    await clean('sheet-code-credit');
    await run('closeSheet()');
    // 한 일을 알리는 말과 되돌리기
    for (const [name, act] of [['complete', 'changeGame(state.games[0], "complete", count => tr("", "Completed important tasks: " + count))'],
      ['mute', 'toggleMute(state.games[1])'], ['ended', 'removeEnded(state.games[0])'], ['pause', '(openPause(state.games[1]), document.querySelector("dialog .weeks .chip").click(), document.querySelector("dialog form").requestSubmit())']]) {
      await run('hideToast(); Promise.resolve(' + act + ').then(() => true)');
      await wait('!document.querySelector("#toast").hidden');
      await clean('toast-' + name);
    }
    // 서버가 한국어로 주는 말은 모두 소스에 있는 것이어야 하고, 값의 수가 맞아야 한다.
    const sources = [];
    for (const crate of ['core', 'server']) {
      const folder = new URL('../../' + crate + '/src/', import.meta.url);
      for (const name of await readdir(folder)) sources.push(await readFile(new URL(name, folder), 'utf8'));
    }
    const source = sources.join('\n').replace(/\\\r?\n\s*/g, '').replace(/\{[^{}"\n]*\}/g, '{}');
    for (const [said, other] of await run('SERVER_TEXTS')) {
      assert(source.includes('"' + said + '"'), '소스에 없는 말: ' + said);
      assert.equal(said.split('{}').length, other.split('{}').length, said);
    }
    assert.deepEqual(await run(`["횟수는 0부터 7까지 입력하세요.", "초기화 시각을 04:00로 바꾸면 '겨울 (1)' 외 2개 일정이 시작하기 전에 끝납니다. " +
      "일정의 시작 시각을 직접 정하거나 종료 시각을 늦춘 뒤 바꾸세요.", "표에 없는 말"].map(fromServer)`), ['Enter a count from 0 to 7.',
      "Changing the reset time to 04:00 would make '겨울 (1)' and 2 more end before it starts. Set the event's own start time or a later end time first.",
      '표에 없는 말']);
    // 메뉴에서 돌아온다.
    await click('#menuButton');
    await press('한국어로 바꾸기');
    await wait('typeof english !== "undefined" && !english && state !== null');
    assert.equal(await run('document.documentElement.lang + document.querySelector("#calendar").textContent'), 'ko달력');
    await click('#menuButton');
    await press('로그아웃 (web-english)');
    await wait('!document.querySelector("#login").hidden');
  }

  // 브라우저가 화면 설정 저장을 막아도 로그인과 화면 전환이 된다.
  await send('Page.addScriptToEvaluateOnNewDocument', {
    source: 'Object.defineProperty(window, "localStorage", { get() { throw new DOMException("차단됨", "SecurityError"); } }); window.storageBlocked = true;',
  });
  await send('Page.reload');
  await wait('window.storageBlocked && document.querySelector("#login")?.hidden === false');
  assert.equal(await run('prefs.userId'), '');
  await login('web-test');
  assert.equal(await run('state.accountId'), ownAccount);
  await click('#hideDone');
  assert.equal(await run('document.querySelector("#hideDone").ariaPressed'), 'true');
  await click('#menuButton');
  await press('로그아웃 (web-test)');
  await wait('!document.querySelector("#login").hidden');
  assert(await run('!document.querySelector("#card").textContent && !document.querySelector("dialog").textContent'));
  await send('Page.reload');
  await wait('document.querySelector("#login")?.hidden === false');
  // 서버가 켜져 있으면 보관한 것이 달라도 서버의 화면을 쓰고, 보관한 것도 새것으로 바꾼다.
  await run('caches.open("dobongque-shell-v1").then(cache => cache.put("/", new Response("옛 화면"))).then(() => true)');
  await send('Page.reload');
  await wait('document.querySelector("#login")?.hidden === false');
  await wait('caches.match("/").then(kept => kept.text()).then(text => text.includes("app.js"))');
  // 화면 틀만 보관한다. 지금까지 쓴 API의 답은 하나도 남지 않는다.
  assert(await run('fetch("/health").then(reply => reply.ok)'));
  const stored = await run(`caches.open("dobongque-shell-v1").then(cache => cache.keys())
    .then(list => list.map(request => new URL(request.url).pathname))`);
  for (const path of ['/', '/app.js', '/theme.js', '/style.css', '/manifest.webmanifest', '/app-192.png']) assert(stored.includes(path), path);
  assert(stored.every(path => !path.startsWith('/api') && path !== '/health'), stored.join(' '));
  // 서버가 꺼져 있어도 화면 틀이 열려 다시 연결하고, 로그인이 풀린 것으로 잘못 알리지 않는다.
  const [server] = children.splice(0, 1);
  const stopped = once(server, 'exit');
  server.kill();
  await stopped;
  await send('Page.reload');
  await wait('document.querySelector("#offline")?.hidden === false && document.styleSheets[0]?.cssRules.length > 0', 15);
  assert(await run('document.querySelector("#login").hidden && document.querySelector("#app").hidden'));
  for (const path of ['/api/state', '/health']) {
    assert(await run('fetch(' + JSON.stringify(path) + ').then(() => false, () => true)'), path + '에 보관한 답을 줌');
  }
  await shot('offline');
  assert.equal(await launch(serverPath, [], 'stdout', /http:\/\/127\.0\.0\.1:\d+/, { ...env, DQ_LISTEN: new URL(base).host }), base);
  await wait('document.querySelector("#login").hidden === false', 15);
  await login('web-test');
  assert.deepEqual(errors, []);
  console.log('웹 화면 확인 완료');
} finally {
  socket?.close();
  for (const child of children.reverse()) {
    if (child.exitCode === null && child.pid) {
      const exited = once(child, 'exit').catch(() => {});
      child.kill();
      await exited;
    }
  }
  if (dirname(root) === temp && basename(root).startsWith('dobongque-web-')) {
    await rm(root, { recursive: true, force: true, maxRetries: 8, retryDelay: 150 });
  }
}
