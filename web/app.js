'use strict';

// 도봉퀘 웹 화면. 초기화 계산은 서버가 하고, 여기서는 받은 상태를 그리고 누른 것을 서버에 보낸다.
// 저장하기 전에 보여 주는 숙제 창의 "다음 초기화"(nextReset)만 여기서 계산한다.

const $ = (id) => document.getElementById(id);
const el = (tag, className, text) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
};
// key는 화면을 다시 그린 뒤에도 같은 버튼에 포커스를 돌려주는 데 쓴다 (키보드, 화면 읽기).
const button = (className, text, action, { label, key } = {}) => {
  const node = el('button', className, text);
  node.type = 'button';
  if (label) node.setAttribute('aria-label', label);
  if (key) node.dataset.key = key;
  node.addEventListener('click', action);
  return node;
};
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

const DAY = 24 * 60 * 60 * 1000;
const HOUR = 60 * 60 * 1000;

// 이 탭에서 쓸 값을 한 번만 읽는다. 브라우저가 저장을 막아도 창을 닫을 때까지는 쓸 수 있다.
const settings = new Map();
function readSetting(name) {
  if (!settings.has(name)) {
    try { settings.set(name, localStorage.getItem(name)); }
    catch { settings.set(name, null); }
  }
  return settings.get(name);
}

function saveSetting(name, value) {
  settings.set(name, value);
  try { localStorage.setItem(name, value); } catch { /* 이 탭에서만 유지 */ }
}

const prefs = {
  get hideDone() { return readSetting('hideDone') === '1'; },
  set hideDone(value) { saveSetting('hideDone', value ? '1' : '0'); },
  get hideOptional() { return readSetting('hideOptional') === '1'; },
  set hideOptional(value) { saveSetting('hideOptional', value ? '1' : '0'); },
  get calendar() { return readSetting('calendar') === '1'; },
  set calendar(value) { saveSetting('calendar', value ? '1' : '0'); },
  // 밝은 테마. theme.js가 화면을 그리기 전에 같은 값을 읽는다.
  get light() { return readSetting('theme') === 'light'; },
  set light(value) { saveSetting('theme', value ? 'light' : 'dark'); },
  // 화면의 말. 고르지 않았으면 브라우저의 언어를 따르고, 한국어가 아니면 영어다.
  get english() { return !(readSetting('language') ?? navigator.language ?? 'ko').startsWith('ko'); },
  set english(value) { saveSetting('language', value ? 'en' : 'ko'); },
  // 게임 하나 대신 오늘 할 숙제를 모아 보여 주는 중인지
  get today() { return readSetting('today') === '1'; },
  set today(value) { saveSetting('today', value ? '1' : '0'); },
  get game() { return readSetting('game'); },
  set game(id) { saveSetting('game', id); },
  // 보내지 않고 다른 기기의 값을 남긴 숙제 가운데 아직 알리지 않은 수. 계정마다 따로 센다.
  get outdated() {
    const [account, count] = (readSetting('outdated') || '').split(' ');
    return account === state?.accountId ? Number(count) || 0 : 0;
  },
  set outdated(count) { saveSetting('outdated', count > 0 ? `${state.accountId} ${count}` : ''); },
  // 마지막으로 로그인한 아이디. 비밀번호는 저장하지 않는다.
  get userId() { return readSetting('userId') || ''; },
  set userId(id) { saveSetting('userId', id); },
};

// 두 말을 쓰는 자리에 나란히 적는다. 언어를 바꾸면 화면을 새로 연다.
const english = prefs.english;
const tr = (korean, other) => (english ? other : korean);

let state = null;      // 서버가 준 마지막 상태에 아직 보내는 중인 횟수를 얹은 것
let skew = 0;          // 서버 시계 - 이 기기 시계 (남은 시간을 서버 기준으로 계산하려고)
let session = 0;       // 긴 대기(poll) 세대 번호
let editing = false;   // 숙제를 고치는 중 (줄을 누르면 체크 대신 수정 창이 열린다)
let showsEnded = false; // 끝난 일정을 펼쳐 볼지
let calendarGame = null; // 달력에서 이 게임(ID)의 일정만 본다. null이면 모든 게임
const foldedPeriodic = new Set(); // 이 화면에서 주간·월간 구역을 접어 둔 게임

const now = () => Date.now() + skew;

// ───── 서버가 준 글 ─────

// 서버의 안내문은 위젯, 명령줄, 에이전트가 함께 받으므로 한국어 하나뿐이다. 영어 화면에서는 여기서 옮긴다. {}는 값이 들어가는 자리다.
// 표에 없는 글은 한국어 그대로 보인다. 왼쪽은 crates의 소스에 적힌 것과 같아야 한다 (WebChecks.mjs가 확인한다).
const SERVER_TEXTS = [
  ["에너지",
    "Energy"],
  ["항해력",
    "Sail power"],
  ["행동력",
    "Stamina"],
  ["설정 → 계정 → 교환 코드",
    "Settings → Account → Redemption code"],
  ["서버에서 요청을 처리할 수 없습니다.",
    "The server couldn't process the request."],
  ["암호화되지 않은 연결입니다. https:// 주소로 접속하세요.",
    "This connection isn't encrypted. Use the https:// address."],
  ["지금은 회원가입을 받지 않습니다.",
    "Sign-ups are closed right now."],
  ["아이디는 영문이나 숫자로 시작하는 2~32자로 정하세요. 그 뒤에는 점, 밑줄, 붙임표도 쓸 수 있습니다.",
    "Usernames must be 2–32 characters and start with a letter or digit. Dots, underscores and hyphens are allowed after that."],
  ["비밀번호는 8자 이상 128자 이하로 정하세요.",
    "Passwords must be 8–128 characters."],
  ["이미 있는 아이디입니다. 다른 아이디로 정하세요.",
    "That username is taken. Choose another one."],
  ["가입 요청이 너무 잦습니다. 한 시간 뒤에 다시 시도하세요.",
    "Too many sign-ups. Try again in an hour."],
  ["계정을 더 만들 수 없습니다. 서버 관리자에게 알려 주세요.",
    "No more accounts can be created. Please tell the server admin."],
  ["로그인 시도가 너무 잦습니다. 잠시 후 다시 시도하세요.",
    "Too many sign-in attempts. Try again in a moment."],
  ["현재 비밀번호가 올바르지 않습니다.",
    "The current password is wrong."],
  ["템플릿은 관리자 계정만 고칠 수 있습니다.",
    "Only admin accounts can edit templates."],
  ["아직 올려 둔 위젯이 없습니다.",
    "No widget has been uploaded to this server yet."],
  ["이미 끝난 이벤트입니다. 기간을 확인하세요.",
    "This event has already ended. Check the dates."],
  ["게임이 바뀌었습니다. 공유할 내용을 다시 확인하세요.",
    "The game has changed. Check what you're sharing again."],
  ["이미 템플릿에 있는 게임입니다. 템플릿 ID는 '{}'입니다.",
    "This game is already a template. Its ID is '{}'."],
  ["같은 키의 이벤트가 두 개 이상 있어 공유할 수 없습니다.",
    "Two or more events have the same key, so they can't be shared."],
  ["게임에서 선택한 이벤트를 찾지 못했습니다.",
    "Couldn't find the chosen events in the game."],
  ["관리자가 적은 코드가 아닙니다. 입력값은 '{}'입니다.",
    "'{}' wasn't added by an admin."],
  ["요청 크기나 형식을 확인하세요.",
    "Check the size or format of the request."],
  ["같은 주소에서 요청해 주세요.",
    "The request must come from the same address."],
  ["'{}' 값을 확인하세요.",
    "Check the value of '{}'."],
  ["디스코드의 웹훅 주소를 그대로 붙여 넣으세요. https://discord.com/api/webhooks/…입니다.",
    "Paste the Discord webhook URL as is. It looks like https://discord.com/api/webhooks/…."],
  ["BotFather가 알려 준 텔레그램 봇 토큰을 그대로 붙여 넣으세요.",
    "Paste the Telegram bot token from BotFather as is."],
  ["텔레그램의 대화 ID(숫자)나 @채널이름을 입력하세요.",
    "Enter the Telegram chat ID (a number) or @channel."],
  ["ntfy의 주제 주소를 입력하세요. https://ntfy.sh/주제이름처럼 인터넷에서 접속되는 https 주소입니다.",
    "Enter the ntfy topic URL. It must be a public https address like https://ntfy.sh/topic."],
  ["디스코드 웹훅 …{}",
    "Discord webhook …{}"],
  ["텔레그램 대화 …{}",
    "Telegram chat …{}"],
  ["{} 주제 …{}",
    "{} topic …{}"],
  ["받는 곳이 제때 답하지 않았습니다.",
    "The service didn't answer in time."],
  ["받는 곳의 주소를 인터넷에서 찾을 수 없습니다.",
    "The service's address couldn't be found on the internet."],
  ["받는 곳에 연결할 수 없습니다.",
    "Couldn't connect to the service."],
  ["받는 곳이 거부했습니다({}). 주소나 토큰을 확인하세요.",
    "The service refused it ({}). Check the URL or token."],
  ["받는 곳이 너무 잦다고 답했습니다(429). 잠시 뒤 다시 보냅니다.",
    "The service said it was too frequent (429). It will be sent again shortly."],
  ["받는 곳이 {}로 답했습니다.",
    "The service answered with {}."],
  ["알림 시간은 0분부터 1440분까지 입력하세요.",
    "Enter an alert time from 0 to 1440 minutes."],
  ["이 서버는 알림을 보내지 않게 설정되어 있습니다.",
    "This server is set not to send alerts."],
  ["먼저 알림을 받을 곳을 정하세요.",
    "Choose where to send alerts first."],
  ["조금 전에 보냈습니다. 10초 뒤에 다시 시도하세요.",
    "One was just sent. Try again in 10 seconds."],
  ["목록 대신 {} 응답을 받았습니다.",
    "Got a {} response instead of the list."],
  ["제때 답하지 않았습니다.",
    "It didn't answer in time."],
  ["주소를 인터넷에서 찾을 수 없습니다.",
    "Its address couldn't be found on the internet."],
  ["목록이 너무 큽니다.",
    "The list is too large."],
  ["연결할 수 없습니다. {}",
    "Couldn't connect. {}"],
  ["목록의 형식이 다릅니다.",
    "The list isn't in the expected format."],
  ["JSON 형식을 확인하세요.",
    "Check the JSON format."],
  ["잘못되었거나 중복된 항목입니다. '{}'. 쓸 수 있는 항목은 {}입니다.",
    "'{}' is unknown or repeated. Allowed fields: {}."],
  ["게임 이름이 필요합니다.",
    "A game name is required."],
  ["게임 초기화 시각은 00:00~23:59로 입력하세요.",
    "Enter the game's reset time from 00:00 to 23:59."],
  ["숙제 이름이 필요합니다.",
    "A task name is required."],
  ["목표 횟수는 1 이상이어야 합니다.",
    "The target count must be 1 or more."],
  ["숙제 초기화 시각은 00:00~23:59로 입력하세요.",
    "Enter the task's reset time from 00:00 to 23:59."],
  ["월간 초기화 날짜는 1~31로 입력하세요.",
    "Enter the monthly reset date from 1 to 31."],
  ["입장 마감은 초기화 {}~{}분 전으로 입력하세요.",
    "Enter the entry cutoff as {} to {} minutes before the reset."],
  ["종료 시각은 00:00~23:59로 입력하세요.",
    "Enter the end time from 00:00 to 23:59."],
  ["일정 키는 1~200자로 입력하세요.",
    "Event keys must be 1 to 200 characters."],
  ["출처 주소는 http 또는 https 주소로 입력하세요.",
    "The notice link must be an http or https address."],
  ["영상 링크는 http 또는 https 주소로 입력하세요.",
    "The video link must be an http or https address."],
  ["노트는 {}자까지 적을 수 있습니다.",
    "Notes are limited to {} characters."],
  ["종료일이 시작일과 같으면 종료 시각을 시작 시각보다 늦게 입력하세요.",
    "If it starts and ends on the same day, the end time must be later than the start time."],
  ["종료일은 시작일 이후로 입력하세요.",
    "The end date can't be before the start date."],
  [" 외 {}개",
    " and {} more"],
  ["초기화 시각을 {}로 바꾸면 '{}'{} 일정이 시작하기 전에 끝납니다. 일정의 시작 시각을 직접 정하거나 종료 시각을 늦춘 뒤 바꾸세요.",
    "Changing the reset time to {} would make '{}'{} end before it starts. Set the event's own start time or a later end time first."],
  ["게임 ID를 찾을 수 없습니다. 입력값은 '{}'입니다.",
    "Couldn't find the game ID '{}'."],
  ["숙제 ID를 찾을 수 없습니다. 입력값은 '{}'입니다.",
    "Couldn't find the task ID '{}'."],
  ["숙제를 하나 이상 고르세요.",
    "Choose at least one task."],
  ["프리셋에 '{}' 숙제가 없습니다.",
    "The template has no task named '{}'."],
  ["리딤코드를 확인하세요.",
    "Check the redeem code."],
  ["횟수는 0부터 {}까지 입력하세요.",
    "Enter a count from 0 to {}."],
  ["이 게임에 같은 키 '{}'의 숙제가 이미 있습니다.",
    "This game already has a task with the key '{}'."],
  ["키 '{}'가 일정이 아닌 숙제 '{}'에 남아 있습니다. 그 숙제의 키를 지우거나 시즌으로 바꾼 뒤 넣으세요.",
    "The key '{}' is still on '{}', which isn't an event. Clear that task's key or make it seasonal first."],
  ["되살릴 목록에 '{}' 숙제가 두 번 있습니다.",
    "'{}' appears twice in the list to restore."],
  ["되살릴 숙제 ID가 비어 있습니다.",
    "The task ID to restore is missing."],
  ["돌아오는 날은 내일 이후로 입력하세요.",
    "Enter a return date starting from tomorrow."],
  ["숙제 데이터가 너무 커서 동기화할 수 없어요. 오래된 일정이나 긴 노트를 정리하세요.",
    "Your task data is too large to sync. Try removing old events or long notes."],
  ["행동력은 0부터, 최대는 1부터 {}까지 입력하세요.",
    "Stamina must be from 0 and the maximum from 1, both up to {}."],
  ["행동력 1이 차는 시간은 1초부터 24시간까지 입력하세요.",
    "The time per point must be from 1 second to 24 hours."],
  ["아이콘은 {}KB, {}×{}픽셀 이하의 PNG나 JPEG로 올리세요.",
    "Icons must be PNG or JPEG, up to {} KB and {}×{} pixels."],
  ["리딤코드는 띄어쓰기 없이 {}자까지 입력하세요.",
    "Redeem codes can't contain spaces and are limited to {} characters."],
  ["리딤코드의 보상은 {}자까지 적을 수 있습니다.",
    "Rewards are limited to {} characters."],
  ["리딤코드의 주소는 http 또는 https 주소로 입력하세요.",
    "The redeem code link must be an http or https address."],
  ["리딤코드는 게임마다 {}개까지 둘 수 있습니다.",
    "Each game can have up to {} redeem codes."],
  ["같은 리딤코드가 이미 있습니다. '{}'",
    "The redeem code '{}' already exists."],
  ["템플릿은 {}개, 템플릿 하나의 숙제는 {}개까지 둘 수 있습니다.",
    "There can be up to {} templates with up to {} tasks each."],
  ["템플릿 하나의 이벤트는 {}개까지 둘 수 있습니다.",
    "A template can have up to {} events."],
  ["템플릿에는 숙제가 하나 이상 필요합니다.",
    "A template needs at least one task."],
  ["템플릿에는 숙제가 하나 이상 필요합니다. 필요 없으면 템플릿을 지우세요.",
    "A template needs at least one task. Delete the template if you don't need it."],
  ["템플릿에 같은 이름의 숙제가 이미 있습니다. '{}'",
    "The template already has a task named '{}'."],
  ["템플릿 숙제의 횟수는 {}까지 정할 수 있습니다.",
    "Template tasks can have a count of up to {}."],
  ["템플릿에 같은 키 '{}'의 이벤트가 이미 있습니다.",
    "The template already has an event with the key '{}'."],
  ["템플릿의 이벤트에는 종료일이 필요합니다.",
    "Template events need an end date."],
  ["템플릿의 이름은 {}자까지 적을 수 있습니다.",
    "Template names are limited to {} characters."],
  ["템플릿의 안내는 {}자까지 적을 수 있습니다.",
    "Template descriptions are limited to {} characters."],
  ["템플릿 '{}'에서 숙제 ID를 찾을 수 없습니다. 입력값은 '{}'입니다.",
    "The template '{}' has no task ID '{}'."],
  ["템플릿 '{}'에서 이벤트 키를 찾을 수 없습니다. 입력값은 '{}'입니다.",
    "The template '{}' has no event key '{}'."],
  ["프리셋 '{}'을 찾을 수 없습니다.",
    "Couldn't find the template '{}'."],
];

function fromServer(text) {
  if (!english || !text) return text;
  for (const [korean, other] of SERVER_TEXTS) {
    const parts = korean.split('{}').map((part) => part.replace(/[.*+?^$()|[\]\\]/g, '\\$&'));
    const values = new RegExp(`^${parts.join('([^]*?)')}$`).exec(text)?.slice(1);
    // 이름은 옮기지 않는다. " 외 2개"처럼 띄어쓰기로 시작하는 값만 이어진 말이다.
    if (values) return other.replace(/\{\}/g, () => { const value = values.shift(); return value.startsWith(' ') ? fromServer(value) : value; });
  }
  return text;
}

// ───── 서버 통신 ─────

class Unauthorized extends Error {}
class Offline extends Error {}
class ChangedSession extends Error {}
class Conflict extends Error {
  constructor() { super(tr('다른 기기에서 변경됐어요. 이 창을 닫고 최신 내용을 확인한 뒤 다시 시도해 주세요.',
    'This was changed on another device. Close this, check the latest, and try again.')); }
}

// 와이파이를 벗어나는 순간처럼 반쯤 끊긴 연결은 실패했다는 답도 없으므로 기다릴 시간을 정해 둔다.
// 오래된 브라우저에는 이 기능이 없고, 그때는 브라우저가 포기할 때까지 기다린다.
const within = (seconds) => AbortSignal.timeout?.(seconds * 1000);

async function api(path, body, method = body === undefined ? 'GET' : 'POST', expected) {
  const mine = session;
  const headers = {};
  if (body !== undefined) headers['Content-Type'] = 'application/json';
  if (state?.accountId) headers['X-DobongQue-Account'] = state.accountId;
  if (expected !== undefined) headers['If-Match'] = `"${expected}"`;
  let response, text;
  try {
    response = await fetch(path, {
      method, headers,
      body: body === undefined ? undefined : JSON.stringify(body),
      credentials: 'same-origin',
      redirect: 'error',
      cache: 'no-store',
      signal: within(path.includes('?wait=') ? 40 : 15), // 바뀔 때까지 기다리는 요청에는 25초쯤 뒤에 답한다
    });
    text = await response.text();
  } catch {
    if (mine !== session) throw new ChangedSession();
    throw new Offline(tr('서버에 연결할 수 없어요.', "Can't connect to the server."));
  }
  if (mine !== session) throw new ChangedSession();
  if (response.status === 401) throw new Unauthorized();
  if (response.status === 412) throw new Conflict();
  if (response.status === 204) return null;
  if (!response.ok) {
    let message = tr(`서버 오류 (${response.status})`, `Server error (${response.status})`);
    try { message = fromServer(JSON.parse(text).error) || message; } catch { /* JSON이 아니면 기본 문구 */ }
    if (response.status >= 500 || response.status === 429 || response.status === 408) throw new Offline(message);
    throw new Error(message);
  }
  return JSON.parse(text);
}

// asked는 요청을 보낼 때 화면의 버전이다.
function apply(next, asked) {
  if (!next) return;
  // 기다리는 사이 다른 응답으로 더 새 상태를 받았다면, 늦게 도착한 옛 상태로 되돌리지 않는다.
  if (state && asked !== state.revision && next.revision < state.revision) return;
  const moved = state && state.templates !== next.templates;
  state = next;
  skew = Date.parse(next.now) - Date.now();
  taskIndex.clear();
  for (const game of state.games) {
    for (const task of game.tasks) taskIndex.set(task.id, { game, task, saved: task.count });
  }
  reconcile();
  overlay();
  $('offline').hidden = true;
  render();
  if (moved) refreshSheet?.(); // 관리자가 템플릿을 고쳤다
}

async function load(path, body, method, expected) {
  const asked = state?.revision;
  const next = await api(path, body, method, expected);
  apply(next, asked);
  return next;
}

// 로그인이 필요하다는 답을 받았을 때만 로그인 화면을 연다. 잠깐 연결이 안 되는 것이면 이어질 때까지 기다린다.
async function start() {
  const mine = ++session; // 기다리는 사이 다시 로그인하면 새로 시작한 쪽에 맡긴다
  for (;;) {
    try {
      await load('/api/state');
      break;
    } catch (error) {
      if (mine !== session) return;
      if (error instanceof Unauthorized) { showLogin(); return; }
      showOffline();
      await sleep(4000);
    }
  }
  if (mine !== session) return;
  showApp();
  poll();
  if (pending.size > 0) flush(); // 로그인이 풀려 보내지 못했던 것
  // 위젯의 새 버전 알림을 누르면 이 주소로 온다.
  if (location.hash === '#widget') {
    history.replaceState(null, '', location.pathname);
    openWidget();
  }
}

// 다른 기기(위젯, 다른 폰)에서 바뀌면 바로 반영되도록 서버가 알려 줄 때까지 기다린다.
async function poll() {
  const mine = session; // 로그아웃하거나 다시 로그인하면 이전 대기는 결과를 버리고 끝낸다
  let lost = false;
  while (state && mine === session) {
    try {
      // 끊겼다 다시 이어질 때는 바뀐 것이 없어도 바로 받아서 끊김 안내를 지운다.
      await load(lost ? '/api/state' : `/api/state?wait=${state.revision}&templates=${encodeURIComponent(state.templates)}`);
      lost = false;
    } catch (error) {
      if (mine !== session) return;
      if (error instanceof Unauthorized) { showLogin(); return; }
      lost = true;
      showOffline();
      await sleep(4000);
    }
  }
}

function showOffline() {
  $('offline').textContent = pending.size > 0
    ? tr(`연결 끊김 · 이어지면 바뀐 횟수 ${pending.size}개를 보낼게요`, `Offline · ${pending.size} changes will be sent once reconnected`)
    : tr('서버에 연결할 수 없어요. 다시 시도하는 중…', "Can't connect to the server. Retrying…");
  $('offline').hidden = false;
}

function report(error) {
  if (error instanceof ChangedSession) return;
  if (error instanceof Unauthorized) showLogin();
  else toast(error.message);
}

// ───── 횟수 바꾸기 ─────

// 누르는 즉시 화면에 반영하고 서버에는 뒤따라 보낸다. 보내는 동안 더 누르면 마지막 값만 이어서 보내므로
// 느린 연결에서 빠르게 눌러도 빠지는 횟수가 없다.
// from은 서버가 마지막으로 알려 준 횟수이고, sent는 보냈지만 저장됐는지 아직 모르는 { count, revision, id } 목록이다.
// id는 요청마다 붙이는 이름이다. 서버는 마지막으로 저장한 요청의 id를 lastRequestId로 알려 주고, 같은 id를 다시 받으면 한 번만 저장한다.
const pending = new Map(); // 숙제 ID → { count, until, account, from, sent }
let flushing = null;
let sending = null; // 지금 답을 기다리는 숙제 ID

// 공유기 안의 HTTP 주소에는 randomUUID가 없다.
const newRequestId = () => crypto.randomUUID?.() ?? [...crypto.getRandomValues(new Uint32Array(4))].join('-');

// 서버에 있는 횟수를 이 요청이 저장했는지. 횟수만 같으면 다른 기기가 적은 것일 수 있다. id가 없는 것은 이전 버전이 남긴 것이다.
const storedBy = ({ id, count }, { saved, task }) => count === saved && (!id || id === task.lastRequestId);

// 보내기 전에 페이지를 닫거나 휴대폰이 탭을 정리해도 다음에 열 때 이어서 보낸다. 이름은 적지 않고 ID와 횟수만 남긴다.
// 탭마다 따로 지울 수 있게 숙제 하나에 한 칸을 쓴다.
const WISH = 'wish:';

function remember(id, wish) {
  pending.set(id, wish);
  // 저절로 초기화되지 않는 숙제의 Infinity는 JSON에서 null이 된다.
  try { localStorage.setItem(WISH + id, JSON.stringify(wish)); } catch { /* 이 탭에서만 유지 */ }
}

function forget(id) {
  pending.delete(id);
  try { localStorage.removeItem(WISH + id); } catch { /* 저장한 것이 없다 */ }
}

function restoreWishes() {
  try {
    for (const key of Object.keys(localStorage).filter((name) => name.startsWith(WISH))) {
      try {
        const { count, until, account, from, sent } = JSON.parse(localStorage.getItem(key));
        if (!Number.isInteger(count) || !Number.isInteger(from) || !account) throw new Error(key);
        pending.set(key.slice(WISH.length), { count, until: until ?? Infinity, account, from, sent: Array.isArray(sent) ? sent : [] });
      } catch { localStorage.removeItem(key); }
    }
  } catch { /* 브라우저가 저장을 막았다 */ }
}

// 보내지 못한 횟수를 서버의 지금 값과 견준다. 그 사이 다른 기기에서 고쳤으면 그것이 더 새 기록이므로 덮어쓰지 않고 알린다.
function reconcile() {
  let outdated = 0;
  for (const [id, wish] of pending) {
    const entry = taskIndex.get(id);
    // 같은 아이디를 지웠다가 다시 만든 경우도 다른 계정이다. 연결이 끊긴 사이 초기화됐다면 지난 주기의 기록이므로 새 주기에 넣지 않는다.
    if (wish.account !== state.accountId || !entry || now() >= wish.until || resetAt(entry.task) !== wish.until) { forget(id); continue; }
    const { saved } = entry, mine = wish.sent.some((sent) => storedBy(sent, entry));
    // 답이 끊겼을 뿐 저장된 값이면 이 탭의 기록이다. 아직 보내는 중이면 답을 보고 정한다.
    if (saved !== wish.from && mine && sending === id && saved !== wish.count) continue;
    if (saved !== wish.from && (saved === wish.count || !mine)) {
      if (saved !== wish.count) outdated++;
      forget(id);
      continue;
    }
    // 버전이 넘어가면 그 전에 보낸 것은 더 저장될 수 없다.
    const sent = wish.sent.filter(({ revision }) => revision >= state.revision);
    if (saved === wish.from && sent.length === wish.sent.length) continue;
    Object.assign(wish, { from: saved, sent });
    remember(id, wish);
  }
  if (outdated > 0) prefs.outdated = prefs.outdated + outdated;
  tellOutdated();
}

// 화면이 꺼졌거나 페이지를 닫는 사이 알게 된 것은 다음에 볼 때 알린다. 잠깐이라도 보인 뒤에야 알린 것으로 친다.
let told = 0;

function tellOutdated() {
  const count = prefs.outdated;
  if (count === 0 || count === told || document.visibilityState !== 'visible') return;
  told = count;
  toast(tr(`다른 기기에서 먼저 바뀐 숙제 ${count}개는 그대로 뒀어요`, `Kept changes made earlier on another device (${count})`));
  setTimeout(() => {
    if (state && document.visibilityState === 'visible') prefs.outdated = 0;
    told = 0;
  }, 1000);
}

const taskIndex = new Map(); // 서버의 새 상태를 받을 때 한 번만 만든다. saved는 덧씌우기 전 서버의 횟수다.
const findTask = (id) => taskIndex.get(id)?.task;
const resetAt = (task) => task.nextReset ? Date.parse(task.nextReset) : Infinity;

function overlay() {
  for (const [id, wish] of pending) {
    const entry = taskIndex.get(id);
    if (!entry) continue;
    const { game, task } = entry;
    const was = task.done;
    task.count = Math.min(wish.count, task.target);
    task.done = task.count >= task.target;
    if (task.active && !task.optional && was !== task.done) game.done += task.done ? 1 : -1;
    progressCache.delete(game);
  }
}

// changes는 [숙제 ID, 횟수, 초기화 시각(되돌리기만)] 목록이다.
function setCounts(changes) {
  const before = [];
  for (const [id, wanted, until] of changes) {
    const task = findTask(id);
    if (!task || upcoming(task) || now() >= resetAt(task)) continue;
    if (until !== undefined && until !== resetAt(task)) continue; // 이전 주기의 되돌리기
    const count = Math.max(0, Math.min(wanted, task.target));
    if (count === task.count) continue;
    before.push([id, task.count, resetAt(task)]);
    const { from = task.count, sent = [] } = pending.get(id) ?? {};
    remember(id, { count, until: resetAt(task), account: state.accountId, from, sent });
  }
  if (before.length === 0) return before;
  hideToast(); // 알림의 되돌리기는 항상 가장 최근 일을 가리켜야 한다
  overlay();
  render();
  if (!$('offline').hidden) showOffline();
  flush();
  return before;
}

function flush() {
  flushing ??= drain().catch(report).finally(() => {
    flushing = null;
    if (state && pending.size > 0) flush(); // 마지막으로 상태를 다시 받는 사이에 누른 것
  });
  return flushing;
}

async function drain() {
  let dropped = false;
  while (state && pending.size > 0) { // 로그인이 풀리면 남겨 두었다가 다시 들어온 뒤에 보낸다
    // 답을 기다리는 사이 받은 상태가 있으면 다시 보내기 전에 견준다.
    const waiting = pending.size;
    reconcile();
    if (pending.size < waiting) dropped = true;
    if (pending.size === 0) break;
    const [id, wish] = pending.entries().next().value;
    const settle = () => { if (pending.get(id) === wish) forget(id); }; // 그 사이 더 눌렀으면 남겨 둔다
    const asked = state.revision, mine = session;
    // 답을 받지 못했으면 같은 id로 다시 보낸다. 이미 저장됐어도 서버가 같은 요청으로 안다.
    const again = wish.sent.find((sent) => sent.count === wish.count && sent.revision === asked);
    const sent = again ?? { count: wish.count, revision: asked, id: newRequestId() };
    if (!again) {
      wish.sent = [...wish.sent, sent];
      remember(id, wish);
    }
    try {
      // 요청이 서버에 도착할 때 초기화가 지났다면 이전 버전으로는 저장할 수 없다.
      sending = id;
      const next = await api(`/api/tasks/${encodeURIComponent(id)}/count`, { count: wish.count, requestId: sent.id }, 'POST', asked)
        .finally(() => { sending = null; });
      if (mine !== session) return;
      settle();
      const newer = pending.get(id);
      if (newer) {
        const savedTask = next.games.flatMap((game) => game.tasks).find((task) => task.id === id);
        if (savedTask?.lastRequestId === sent.id) remember(id, { ...newer, from: wish.count, sent: [] });
      }
      apply(next, asked);
    } catch (error) {
      if (mine !== session) return;
      if (error instanceof Unauthorized) throw error;
      if (error instanceof Conflict) {
        // 처음 보낸 것이 거절됐으면 저장된 적이 없다. 서버의 값이 같더라도 다른 기기가 적은 것이다.
        const kept = pending.get(id);
        if (kept && !again) remember(id, Object.assign(kept, { sent: kept.sent.filter((item) => item !== sent) }));
        try {
          await load('/api/state'); // 이 사이 주기가 바뀌거나 지운 숙제는 apply에서 제외한다.
          continue;
        } catch (refresh) {
          if (!(refresh instanceof Offline)) throw refresh;
          error = refresh;
        }
      }
      if (error instanceof Offline) { showOffline(); await sleep(3000); continue; }
      settle();
      dropped = true;
      toast(error.message);
    }
  }
  if (dropped && state) await load('/api/state'); // 보내지 못한 것은 서버 값으로 되돌려 보여 준다
}

// 사용자가 누른 한 번. 줄이 사라지거나 여러 번 누른 기록이 한꺼번에 바뀌면 되돌리기를 보여 준다.
function change(id, count) {
  const task = findTask(id);
  if (!task) return;
  const { name, count: was, done } = task;
  const view = panel();
  const vanishes = !done && count >= task.target && (view === 'today' || (view === 'game' && prefs.hideDone && !editing));
  linger(vanishes ? id : null);
  const before = setCounts([[id, count]]);
  if (before.length === 0) return;
  const undo = () => setCounts(before);
  if (Math.abs(task.count - was) > 1) toast(tr(`'${name}' ${was}회 → ${task.count}회`, `'${name}' ${was} → ${task.count}`), undo);
  else if (vanishes) toast(tr(`'${name}' 완료`, `'${name}' done`), undo);
}

// 끝낸 숙제를 숨기는 화면에서도 방금 끝낸 줄은 조작이 멈출 때까지 남겨 둔다. 바로 없애면 아래 줄이 손가락 밑으로
// 올라와 한 번 더 누른 것이 다른 숙제에 기록된다.
const lingering = new Set();
let lingerTimer = 0;

function linger(id) {
  if (id) lingering.add(id);
  if (lingering.size === 0) return;
  clearTimeout(lingerTimer);
  lingerTimer = setTimeout(() => { lingering.clear(); render(); }, 1500);
}

// 게임 전체를 한 번에 완료하거나 해제한다.
async function changeGame(game, action, message) {
  const mine = session;
  const affected = (task) => action === 'complete' ? task.active && !task.optional && !task.done : task.count > 0;
  const before = game.tasks.filter(affected).map((task) => [task.id, task.count, resetAt(task), task.target]);
  if (before.length === 0) return;
  try {
    await flush();
    if (mine !== session || !state) return;
    const latest = state.games.find((item) => item.id === game.id)?.tasks.filter(affected);
    if (latest?.length !== before.length || before.some(([id, count, until, target], index) => {
      const task = latest[index];
      return id !== task.id || count !== task.count || until !== resetAt(task) || target !== task.target;
    })) throw new Conflict();
    await load(`/api/games/${encodeURIComponent(game.id)}/${action}`, {}, 'POST', state.revision);
    toast(`${game.name} · ${message(before.length)}`, () => setCounts(before));
  } catch (error) {
    report(error);
  }
}

// 지운 숙제를 되살릴 수 있게 알린다. 되살리지 못했으면 다시 눌러 볼 수 있게 남겨 둔다.
function offerRestore(message, removed) {
  toast(message, async () => {
    try {
      await load('/api/tasks/restore', { removed });
    } catch (error) {
      if (error instanceof ChangedSession) return;
      if (error instanceof Unauthorized) showLogin();
      else offerRestore(error.message, removed);
    }
  });
}

// 기간이 끝난 시즌 숙제를 모두 지운다. 게임을 주지 않으면 모든 게임에서 지운다.
async function removeEnded(game) {
  try {
    const path = `/api/events/ended${game ? `?gameId=${encodeURIComponent(game.id)}` : ''}`;
    const { removed } = await load(path, undefined, 'DELETE', state.revision);
    if (removed.length > 0) offerRestore(tr(`끝난 일정 ${removed.length}개 삭제함`, `Deleted ended events (${removed.length})`), removed);
  } catch (error) {
    report(error);
  }
}

// ───── 알림 ─────

let toastTimer = 0;

function toast(message, undo) {
  const box = $('toast');
  box.replaceChildren(el('span', '', message));
  if (undo) {
    const restore = button('undo', tr('되돌리기', 'Undo'), () => {
      // 같은 삭제를 두 번 복원하면 서로 다른 ID의 숙제가 두 개 생긴다.
      restore.disabled = true;
      hideToast();
      undo();
    });
    box.append(restore);
  }
  box.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(hideToast, undo ? 6000 : 4000);
}

function hideToast() {
  clearTimeout(toastTimer);
  $('toast').hidden = true;
}

$('toast').addEventListener('click', hideToast); // 가리고 있으면 눌러서 치운다

// ───── 화면 전환 ─────

// index.html에 적힌 글도 고른 언어로 바꾼다.
if (english) {
  document.documentElement.lang = 'en';
  document.title = 'DobongQue';
  for (const [selector, text] of [
    ['#login .welcome', 'Check your tasks with the same account as the PC widget.'],
    ['#login .field > span.label', 'Username'],
    ['label[for="password"]', 'Password'],
    ['#joinHint', 'Usernames are 2–32 characters and start with a letter or digit. Passwords are 8–128 characters.'],
    ['header h1', 'DobongQue'],
    ['#calendar', 'Calendar'],
    ['#hideDone', 'Hide done'],
  ]) document.querySelector(selector).textContent = text;
  $('summary').title = "Show today's tasks";
  $('menuButton').setAttribute('aria-label', 'Menu');
  $('tabs').setAttribute('aria-label', 'Games');
}

// 로그인 화면은 회원가입에도 함께 쓴다.
let joining = false;

function setJoining(on) {
  joining = on;
  $('loginTitle').textContent = on ? tr('회원가입', 'Sign up') : tr('도봉퀘', 'DobongQue');
  $('enter').textContent = on ? tr('가입하기', 'Create account') : tr('들어가기', 'Sign in');
  $('join').textContent = on ? tr('이미 계정이 있어요', 'I already have an account') : tr('회원가입', 'Sign up');
  $('joinHint').hidden = !on;
  $('loginError').textContent = '';
  // 비밀번호 관리자가 저장된 것을 채울지 새로 만들지 이것으로 안다.
  $('password').autocomplete = on ? 'new-password' : 'current-password';
  if (on) $('password').minLength = 8;
  else $('password').removeAttribute('minlength');
  reveal(false);
}

// 한 번만 적으므로 잘못 적지 않았는지 볼 수 있게 한다.
function reveal(on) {
  $('password').type = on ? 'text' : 'password';
  $('reveal').textContent = on ? tr('숨기기', 'Hide') : tr('보기', 'Show');
  $('reveal').setAttribute('aria-label', on ? tr('비밀번호 숨기기', 'Hide password') : tr('비밀번호 보기', 'Show password'));
}

$('join').addEventListener('click', () => {
  setJoining(!joining);
  $('password').value = '';
  $('userId').focus();
});
$('reveal').addEventListener('click', () => reveal($('password').type === 'password'));

function showLogin() {
  state = null;
  session++;
  taskIndex.clear();
  lingering.clear();
  clearTimeout(lingerTimer);
  editing = showsEnded = false;
  calendarGame = null;
  foldedPeriodic.clear();
  templates = null;
  templatesVersion = null;
  shownTab = null;
  tabSignature = null;
  selectedGame = null;
  closeSheet();
  hideToast();
  // 숨겨 둔 창이나 목록에 이전 계정의 노트나 입력값을 남기지 않는다.
  for (const id of ['sheet', 'tabs', 'card', 'toast', 'summary']) $(id).replaceChildren();
  setJoining(false);
  $('offline').hidden = true;
  $('app').hidden = true;
  $('login').hidden = false;
  $('loginError').textContent = pending.size > 0
    ? tr(`같은 계정으로 다시 들어오면 바뀐 횟수 ${pending.size}개를 보낼게요.`, `Sign in to the same account to send your ${pending.size} pending changes.`) : '';
  $('userId').value = prefs.userId;
  $($('userId').value ? 'password' : 'userId').focus();
}

function showApp() {
  $('login').hidden = true;
  $('app').hidden = false;
  $('tabs').querySelector('.selected')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
}

$('login').addEventListener('submit', async (event) => {
  event.preventDefault();
  $('loginError').textContent = '';
  const id = $('userId').value.trim().toLowerCase(), isNew = joining;
  $('enter').disabled = true; // 두 번 누르면 방금 만든 아이디가 이미 있다고 나온다
  $('join').disabled = true;
  try {
    const response = await fetch(isNew ? '/api/signup' : '/api/login', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ id, password: $('password').value }),
      credentials: 'same-origin',
      redirect: 'error',
      signal: within(15),
    });
    if (isNew && !response.ok) {
      const { error } = await response.json().catch(() => ({}));
      $('loginError').textContent = fromServer(error) || tr(`가입하지 못했어요 (${response.status}).`, `Couldn't sign up (${response.status}).`);
      return;
    }
    if (response.status === 401) { $('loginError').textContent = tr('아이디나 비밀번호가 맞지 않아요.', 'Wrong username or password.'); return; }
    if (response.status === 429) { $('loginError').textContent = tr('여러 번 틀렸어요. 잠시 뒤 다시 시도해 주세요.',
      'Too many failed attempts. Try again in a moment.'); return; }
    if (!response.ok) { $('loginError').textContent = tr(`로그인하지 못했어요 (${response.status}).`, `Couldn't sign in (${response.status}).`); return; }
    $('password').value = '';
    setJoining(false);
    noArt.clear(); // 로그인이 풀려 받지 못한 것일 수 있다
    if (!pending.values().next().value?.account && id !== prefs.userId) [...pending.keys()].forEach(forget);
    prefs.userId = id;
    start();
  } catch {
    $('loginError').textContent = tr('서버에 연결할 수 없어요.', "Can't connect to the server.");
  } finally {
    $('enter').disabled = false;
    $('join').disabled = false;
  }
});

// ───── 계산 ─────

// 화면에 적는 분. 1분이 안 남아도 "0분"이라고 하지 않는다.
const wholeMinutes = (ms) => Math.max(1, Math.ceil(ms / 60000));

// 남은 시간을 분까지 적는다: "1일 3시간 12분". 짧게(brief) 적으면 큰 단위 둘까지만 쓰고 0은 뺀다: "1일 3시간", "5일".
function remaining(ms, brief = false) {
  const total = wholeMinutes(ms);
  const parts = [[Math.floor(total / 1440), tr('일', 'd')], [Math.floor((total % 1440) / 60), tr('시간', 'h')], [total % 60, tr('분', 'm')]];
  const first = parts.findIndex(([count]) => count > 0);
  return (brief ? parts.slice(first, first + 2).filter(([count]) => count > 0) : parts.slice(first))
    .map(([count, unit]) => `${count}${unit}`).join(' ');
}

const important = (game) => game.tasks.filter((task) => !task.optional);
// 화면 구역: 시즌 숙제는 (중요든 부가든) 맨 아래에 따로 모은다
const isSeason = (task) => task.kind === 'Season';
const daily = (game) => important(game).filter((task) => task.kind === 'Daily');
const periodic = (game) => important(game).filter((task) => task.kind !== 'Daily' && !isSeason(task));
const optional = (game) => game.tasks.filter((task) => task.optional && !isSeason(task));
const seasonal = (game) => game.tasks.filter(isSeason);
// 오늘(게임의 다음 일일 초기화)까지 해야 하는 중요 숙제. 배지와 진행률은 이것만 센다.
// 상태를 새로 받기 전까지 한 게임의 배지와 합계는 같은 계산을 쓴다. 임시 체크는 overlay에서 비운다.
const progressCache = new WeakMap();
function progressOf(game) {
  if (!progressCache.has(game)) {
    const tasks = [];
    let rest = 0, soon = false;
    for (const task of game.tasks) {
      if (endingSoon(task)) soon = true;
      if (task.optional || !task.dueToday) continue;
      tasks.push(task);
      if (!task.done) rest++;
    }
    progressCache.set(game, { tasks, rest, soon });
  }
  return progressCache.get(game);
}
const todays = (game) => progressOf(game).tasks;
const todayRest = (game) => progressOf(game).rest;
// 주간·월간까지 포함해 안 한 중요 숙제 수
const allRest = (game) => game.total - game.done;
const left = (task) => (task.nextReset ? Date.parse(task.nextReset) - now() : Infinity);

// 초기화보다 먼저 입장이 막히는 숙제. 상태를 받은 뒤에 마감이 지났을 수 있으므로 지금 시각과도 견준다. 이미 한 숙제인지는 보지 않는다.
const closesAt = (task) => (task.deadline ? Date.parse(task.deadline) : Infinity);
const closed = (task) => Boolean(task.pastCutoff) || closesAt(task) <= now();
// 늦어도 언제까지 해야 하는지. 입장이 마감됐으면 더 할 수 없으므로 재촉하지 않는다 (dobongque_core의 progress와 같은 규칙).
const dueAt = (task) => (closed(task) ? Infinity : Math.min(closesAt(task), resetAt(task)));

// 일주일 안에 끝나는데 아직 안 한 시즌 숙제 (판정은 서버가 한다). 마지막 날에는 "오늘까지"라고 따로 적으므로 D-day를 비운다.
const endingSoon = (task) => Boolean(task.endingSoon) && !task.done;
const dday = (task) => (endingSoon(task) && task.daysLeft > 0 ? `D-${task.daysLeft}` : '');

// 시즌 숙제의 기간 상태. 시작 전이면 nextReset이 시작 시각이고, 끝났으면 nextReset이 없다.
const upcoming = (task) => !task.active && Boolean(task.nextReset);
const ended = (task) => !task.active && !task.nextReset;

// 시작하기 전에 끝나게 적혀서 달력에 올리지 않는 일정. 이미 지난 것은 끝난 일정으로 다룬다. 위젯도 같은 말을 쓴다.
const wrongPeriod = (task) => Boolean(task.reversed) && !ended(task);
const WRONG_PERIOD = tr('기간 확인', 'Check dates');

// 목록에 적는 남은 시간. 하루 넘게 남았으면 날수만 적는다: "3일". 시즌 숙제는 같은 줄의 "D-3"과 날수가 어긋나지 않게 한다.
function briefLeft(task, rest = left(task)) {
  const days = Math.floor(wholeMinutes(rest) / 1440);
  return days === 0 || task.dueToday ? remaining(rest) : `${task.daysLeft ?? days}${tr('일', 'd')}`;
}

function metaText(task, done = task.done) {
  if (wrongPeriod(task)) return WRONG_PERIOD;
  if (ended(task)) return tr('종료됨', 'Ended');
  if (!task.nextReset) return task.startsAt ? tr('종료일 없음', 'No end date') : tr('자동 초기화 없음', 'No auto reset');
  const time = briefLeft(task);
  if (upcoming(task)) return tr(`${time} 뒤 시작`, `Starts in ${time}`);
  if (done) return isSeason(task) ? tr(`${time} 뒤 종료`, `Ends in ${time}`) : tr(`${time} 뒤 초기화`, `Resets in ${time}`);
  if (closed(task)) return tr(`입장 마감 · ${time} 뒤 초기화`, `Entry closed · resets in ${time}`);
  if (task.deadline) {
    const rest = briefLeft(task, closesAt(task) - now());
    return tr(`마감 ${rest} 남음`, `Closes in ${rest}`);
  }
  // 남은 날은 같은 줄의 "D-5"에 있으므로 끝나는 때를 적는다. 서버가 준 시각은 한국 시각 문자열이다.
  if (dday(task)) return tr(`${shortDay(task.nextReset)} ${task.nextReset.slice(11, 16)} 종료`,
    `Ends ${shortDay(task.nextReset)} ${task.nextReset.slice(11, 16)}`);
  const today = task.dueToday && task.kind !== 'Daily' ? tr('오늘까지 · ', 'Today · ') : '';
  return tr(`${today}${time} 남음`, `${today}${time} left`);
}

// 오늘 할 안 한 중요 숙제 가운데 가장 이른 기한과 그때까지 남은 시간. 입장 마감이 있으면 초기화가 아니라 마감이다.
const firstDue = (game) => Math.min(...todays(game).filter((task) => !task.done).map(dueAt));
const deadline = (game) => firstDue(game) - now();

// 기한이 세 시간도 안 남았다. 알림을 꺼 둔 게임은 재촉하지 않는다.
const hurried = (game) => !game.muted && deadline(game) < 3 * HOUR;

// 잠시 쉬는 게임은 보관함에만 있고 화면과 집계에서 빠진다. 순서를 바꾸거나 템플릿과 견줄 때만 모든 게임을 본다.
const shownGames = () => state.games.filter((game) => !game.paused);
const pausedGames = () => state.games.filter((game) => game.paused);

// 모든 게임을 합친 오늘의 진행
function overall() {
  const games = shownGames();
  const total = games.reduce((sum, game) => sum + todays(game).length, 0);
  const rest = games.reduce((sum, game) => sum + todayRest(game), 0);
  return { total, done: total - rest, finished: rest === 0 && games.some((game) => game.total > 0) };
}

// 게임이 하나면 모아보기는 그 게임과 다를 것이 없다.
const hasToday = () => shownGames().length > 1;

// 달력에서 일정을 보고 있는 게임. 모든 게임이거나 그 사이 지우거나 보관했으면 undefined.
const onlyGame = () => shownGames().find((game) => game.id === calendarGame);

// 달력에서 아이콘을 누르면 그 게임의 일정만 보여 주고, 다시 누르거나 오늘 탭(null)을 누르면 모든 게임으로 돌아간다.
function filterCalendar(id) {
  calendarGame = id === calendarGame ? null : id;
  render();
}

// 아이콘 줄 아래에 보여 줄 것. 편집은 게임 하나의 숙제 목록에서 한다.
function panel() {
  if (prefs.calendar && shownGames().length > 0) return 'calendar';
  return prefs.today && hasToday() && !editing ? 'today' : 'game';
}

let selectedGame = null;
function currentGame() {
  const games = state ? shownGames() : [];
  if (games.length === 0) return null;
  // 처음 자동으로 고른 게임도 마지막 숙제를 체크한 순간 다른 게임으로 넘어가지 않게 한다.
  const selected = selectedGame ?? prefs.game;
  const current = games.find((game) => game.id === selected)
    || games.filter((game) => todayRest(game) > 0).sort((a, b) => compare(firstDue(a), firstDue(b)))[0]
    || games.find((game) => allRest(game) > 0)
    || games[0];
  selectedGame = current.id;
  return current;
}

// ───── 행동력과 리딤코드 ─────

const staminaLabel = (game) => fromServer(game.staminaKind?.label) ?? tr('행동력', 'Stamina');

// 서버가 준 가득 차는 때에서 지금 값을 거꾸로 센다. 물약으로 최대를 넘긴 것은 그대로 둔다.
function staminaNow({ count, max, seconds, fullAt }) {
  const rest = Date.parse(fullAt) - now();
  return rest <= 0 ? Math.max(count, max) : Math.max(0, max - Math.ceil(rest / 1000 / seconds));
}

function staminaText(stamina) {
  const count = staminaNow(stamina), rest = Date.parse(stamina.fullAt) - now();
  const time = remaining(rest, true);
  return `${count}/${stamina.max} · ${rest <= 0 ? tr('가득 참', 'full') : tr(`${time} 뒤 가득`, `full in ${time}`)}`;
}

const isFull = (stamina) => Date.parse(stamina.fullAt) <= now();
// 85%부터 곧 가득 찬다고 본다 (dobongque_core의 Stamina::is_nearly_full과 같은 값).
const nearlyFull = (stamina) => staminaNow(stamina) * 100 >= stamina.max * 85;
const unusedCodes = (game) => game.codes.filter((code) => !code.used).length;

// "7:12"는 7분 12초, "6"은 6분 (dobongque_core의 parse_pace와 같은 규칙).
function parsePace(text) {
  const match = /^\s*(\d{1,4})(?::([0-5]?\d))?\s*$/.exec(text);
  const seconds = match ? Number(match[1]) * 60 + Number(match[2] ?? 0) : 0;
  return seconds >= 1 && seconds <= 86400 ? seconds : null;
}
const formatPace = (seconds) => `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;

// ───── 노트 ─────

// 주소의 서버 이름. 열 수 있는 웹 주소가 아니면 null (dobongque_core의 Address::parse와 같은 규칙).
function hostOf(url) {
  if (!url || /[\\\p{Cc}]/u.test(url)) return null;
  const authority = /^https?:\/\/([^/?#]*)/i.exec(url)?.[1] ?? '';
  const match = /^(?:\[([\da-f:.]+)\]|([\p{L}\p{N}\-_.]+))(?::(\d*))?$/iu.exec(authority);
  if (!match || Number(match[3] || 1) === 0) return null;
  try { new URL(url); } catch { return null; }
  return match[1] ?? match[2];
}

const isYoutube = (url) => /(^|\.)(youtube\.com|youtu\.be)$/i.test(hostOf(url) ?? '');

// 노트에 섞어 적은 웹 주소 (dobongque_core의 note::links와 같은 규칙).
function noteLinks(text) {
  const found = [];
  for (const [whole] of (text ?? '').matchAll(/https?:\/\/[^\s\p{Cc}<>"]*/giu)) {
    // 유튜브 주소에는 한글이 없으므로 "https://youtu.be/abc를 보기"처럼 붙여 적어도 알아본다.
    const latin = /^[\x00-\x7f]*/.exec(whole)[0], youtube = isYoutube(latin);
    let url = youtube ? latin : whole;
    // 문장 끝의 부호와, 여는 짝이 없는 닫는 괄호를 뺀다.
    while (/[.,;:!?'…。、]$/.test(url) || (url.endsWith(')') && !url.includes('(')) || (url.endsWith(']') && !url.includes('['))) {
      url = url.slice(0, -1);
    }
    if (hostOf(url) && found.every((link) => link.url !== url)) found.push({ url, youtube });
  }
  return found;
}

// 영상 링크 칸이 없을 때 노트에 적은 유튜브 주소를 나눈다. 그 주소만 있는 첫 줄을 빼고 나머지를 노트로 남긴다
// (dobongque_core의 note::split_video와 같은 규칙).
function splitVideo(note) {
  const lines = (note ?? '').split('\n');
  const at = lines.findIndex((line) => noteLinks(line)[0]?.youtube && noteLinks(line)[0].url === line.trim());
  const video = at < 0 ? '' : lines.splice(at, 1)[0].trim();
  return { video, note: at < 0 ? note ?? '' : lines.join('\n').trim() };
}

function outside(node, url) {
  if (!hostOf(url)) {
    node.setAttribute('aria-disabled', 'true');
    node.title = tr('웹 주소를 확인하세요.', 'Check the web address.');
    return node;
  }
  node.href = url;
  node.target = '_blank';
  node.rel = 'noopener noreferrer';
  return node;
}

// "유튜브 열기", "a.b 열기". 같은 곳을 여럿 적었으면 번호를 붙여 가린다.
function linkButtons(links, className) {
  const sites = links.map(({ url, youtube }) => (youtube ? tr('유튜브', 'YouTube') : hostOf(url).slice(0, 30)));
  return links.map(({ url }, i) => {
    const same = (list) => list.filter((site) => site === sites[i]).length;
    const number = same(sites) > 1 ? ` ${same(sites.slice(0, i)) + 1}` : '';
    return outside(el('a', className, tr(`${sites[i]} 열기${number}`, `Open ${sites[i]}${number}`)), url);
  });
}

const NOTE_ICONS = {
  play: 'M7 5.2v13.6L18.5 12z',
  link: 'M10 7.5H7.5a4.5 4.5 0 0 0 0 9H10M14 7.5h2.5a4.5 4.5 0 0 1 0 9H14M8.5 12h7',
  text: 'M5.5 4.5h13v9.5l-5 5h-8zM18.5 14h-5v5',
};

// 줄 오른쪽 아이콘의 모양
function noteIcon(node, shape, linked) {
  const icon = document.createElementNS('http://www.w3.org/2000/svg', 'svg'), path = document.createElementNS(icon.namespaceURI, 'path');
  icon.setAttribute('viewBox', '0 0 24 24');
  icon.setAttribute('aria-hidden', 'true');
  path.setAttribute('d', NOTE_ICONS[shape]);
  icon.append(path);
  node.classList.toggle('linked', linked);
  node.append(icon);
  return node;
}

// 영상 링크가 있는 숙제의 줄 오른쪽 아이콘. 노트와 따로 두고 누르면 바로 연다.
function videoButton(task) {
  const node = outside(el('a', 'note-button'), task.video);
  node.dataset.key = `video:${task.id}`;
  node.setAttribute('aria-label', tr(`${task.name} 영상 열기`, `Open video for ${task.name}`));
  return noteIcon(node, 'play', true);
}

// 노트가 있는 숙제의 줄 오른쪽 아이콘. 노트에 링크 하나만 적었으면 바로 열고, 다른 글도 있으면 노트를 보여 준다.
function noteButton(game, task) {
  const links = noteLinks(task.note), alone = links.length === 1 && links[0].url === task.note.trim();
  const node = alone ? outside(el('a', 'note-button'), links[0].url) : button('note-button', undefined, () => openNote(game, task));
  node.dataset.key = `note:${task.id}`;
  const what = !alone ? tr('노트 보기', 'Show notes') : links[0].youtube ? tr('유튜브 열기', 'Open YouTube') : tr('링크 열기', 'Open link');
  node.setAttribute('aria-label', tr(`${task.name} ${what}`, `${what}: ${task.name}`));
  return noteIcon(node, links.some(({ youtube }) => youtube) ? 'play' : links.length > 0 ? 'link' : 'text', links.length > 0);
}

function openNote(game, task) {
  openSheet(task.name, el('p', 'note-text', task.note), ...linkButtons(noteLinks(task.note), 'item go-link'),
    button('item', tr('숙제 수정', 'Edit task'), () => openTaskForm(game, task)), menuItem(tr('닫기', 'Close'), null, 'item dim'));
}

// ───── 그리기 ─────

// 그림이 없는 템플릿. 다시 그릴 때마다 찾느라 깜빡이지 않게 한다.
const noArt = new Set();

// 그림 대신 첫 글자를 적을 때의 바탕색. 이름이 같으면 위젯과 색도 같다 (위젯의 theme::monogram과 같은 계산).
const LETTER_COLORS = ['#6c8cff', '#b88cff', '#f08cb4', '#f0a85a', '#4cc38a', '#4cb8d8'];
function letterColor(name) {
  let hash = 0;
  for (let i = 0; i < name.length; i++) hash = (Math.imul(hash, 31) + name.charCodeAt(i)) & 0x7fffffff;
  return LETTER_COLORS[hash % LETTER_COLORS.length];
}

function art(game) {
  const box = el('span', 'art');
  // 올린 아이콘, 템플릿의 그림, 첫 글자 순으로 쓴다.
  const sources = [game.icon && `api/games/${encodeURIComponent(game.id)}/icon?v=${game.icon}`,
    game.presetId && `icons/${encodeURIComponent(game.presetId)}.png`].filter((src) => src && !noArt.has(src));
  const fill = () => {
    const src = sources.shift();
    if (!src) {
      box.textContent = (Array.from(game.name.trim())[0] || '?').toUpperCase();
      box.style.background = letterColor(game.name);
      return;
    }
    const img = el('img');
    img.alt = '';
    img.src = src;
    img.onerror = () => { if ($('offline').hidden) noArt.add(src); fill(); };
    box.replaceChildren(img);
  };
  fill();
  return box;
}

const ICON_SIDE = 128, ICON_BYTES = 24 * 1024;

// 고른 그림의 가운데를 정사각형으로 잘라 줄인다. 투명한 곳은 위젯(picture.rs의 BACK)과 같은 색으로 채운다.
async function squareIcon(file) {
  const picture = await createImageBitmap(file);
  let from = picture, size = Math.min(picture.width, picture.height);
  let x = (picture.width - size) / 2, y = (picture.height - size) / 2;
  do {
    // 한 번에 많이 줄이면 거칠어지므로 절반씩 줄인다.
    const next = Math.max(ICON_SIDE, Math.ceil(size / 2)), canvas = el('canvas');
    canvas.width = canvas.height = next;
    const pen = canvas.getContext('2d');
    pen.imageSmoothingQuality = 'high';
    pen.fillStyle = '#2a2c3a';
    pen.fillRect(0, 0, next, next);
    pen.drawImage(from, x, y, size, size, 0, 0, next, next);
    [from, size, x, y] = [canvas, next, 0, 0];
  } while (size > ICON_SIDE);
  picture.close();
  for (const quality of [0.9, 0.7, 0.4]) {
    const text = from.toDataURL('image/jpeg', quality).split(',')[1];
    if (text.length * 3 / 4 <= ICON_BYTES) return { canvas: from, text };
  }
  throw new Error(tr('그림이 너무 커요.', 'The image is too large.'));
}

// 아이콘을 고르는 칸. read()는 바꾸지 않았으면 undefined, 지웠으면 null, 골랐으면 서버에 보낼 그림이다.
function iconPicker(game, error) {
  let icon, turn = 0;
  const line = el('div', 'icon-line'), file = el('input');
  file.type = 'file';
  file.accept = 'image/*';
  file.hidden = true;
  const pick = button('pick', tr('그림 고르기', 'Choose image'), () => file.click());
  const clear = button('pick', tr('지우기', 'Clear'), () => { turn++; icon = null; show(); });
  let canvas = null;
  const show = () => {
    const now = icon === undefined ? game() : { ...game(), icon: null };
    let tile = art(now);
    if (icon) {
      tile = el('span', 'art');
      tile.append(canvas);
    }
    clear.hidden = !(icon || now.icon);
    line.replaceChildren(tile, pick, clear, file);
  };
  file.addEventListener('change', async () => {
    const [chosen] = file.files, mine = ++turn;
    file.value = ''; // 같은 파일을 다시 골라도 알 수 있게
    if (!chosen) return;
    error.textContent = '';
    try {
      const made = await squareIcon(chosen);
      if (mine !== turn) return;
      ({ canvas, text: icon } = made);
      show();
    } catch {
      if (mine === turn) error.textContent = tr('그림을 읽지 못했어요. PNG나 JPG 파일을 골라 주세요.', "Couldn't read the image. Choose a PNG or JPG file.");
    }
  });
  show();
  return { line, show, read: () => icon };
}

function openIcon(game) {
  const box = el('div', 'fields'), error = errorLine(), actions = el('div', 'actions');
  const picker = iconPicker(() => game, error);
  const save = () => {
    const icon = picker.read();
    if (icon === undefined) closeSheet();
    else submitSheet(actions, error, `/api/games/${encodeURIComponent(game.id)}`, { icon }, 'PATCH');
  };
  actions.append(button('secondary', tr('취소', 'Cancel'), closeSheet), button('primary', tr('저장', 'Save'), save));
  box.append(picker.line, el('p', 'hint', tr('가운데를 정사각형으로 잘라 써요. PC 위젯에도 함께 바뀌어요.',
    'The center is cropped to a square. It also changes in the PC widget.')), error, actions);
  openSheet(tr('아이콘 바꾸기', 'Change icon'), box);
}

// 누르고 있는 버튼을 새로 그리면 그 클릭이 사라지므로, 손을 뗄 때까지 미뤘다가 그린다.
const pointers = new Set();
let stale = false;
addEventListener('pointerdown', (event) => { pointers.add(event.pointerId); }, true);
for (const type of ['pointerup', 'pointercancel']) {
  addEventListener(type, (event) => {
    pointers.delete(event.pointerId);
    setTimeout(() => { if (stale) render(); }); // 클릭까지 마친 다음
  }, true);
}
addEventListener('blur', () => {
  pointers.clear();
  pull = touch = null;
  if (stale) render();
});

function render() {
  if (!state) return;
  stale = pointers.size > 0;
  if (stale) return;
  const active = document.activeElement, focused = active?.dataset.key, tab = shownTab;
  const rows = [...$('card').querySelectorAll('.task [data-key^="check:"]')].map((node) => node.dataset.key);
  const at = rows.indexOf(active?.closest('#card .task')?.querySelector('[data-key^="check:"]')?.dataset.key);
  draw();
  if (!focused) return;
  const find = (key) => document.querySelector(`[data-key="${CSS.escape(key)}"]:not(:disabled)`);
  // 포커스가 있던 줄이 사라졌으면 다음 숙제로, 마지막이었으면 앞의 숙제로 옮긴다. 다 채워서 +가 눌리지 않게 됐으면 그 줄에 남는다.
  // 다른 게임으로 넘긴 것이면 옮기지 않는다.
  const near = at < 0 || tab !== shownTab ? [] : [...rows.slice(at), ...rows.slice(0, at).reverse()];
  [focused, ...near].reduce((found, key) => found ?? find(key), null)?.focus({ preventScroll: true });
}

// 할 것이 없으면 다 했는지에 따라 꽉 차거나 비어 보인다.
const width = ({ done, total, finished }) => (total ? `${(done / total) * 100}%` : finished ? '100%' : '0');

function draw() {
  const progress = overall(), view = panel();
  const summary = $('summary');
  summary.textContent = progress.total ? tr(`오늘 ${progress.done}/${progress.total}`, `${progress.done}/${progress.total}`) : '';
  summary.classList.toggle('all-done', progress.finished);
  summary.disabled = !hasToday();
  $('overall').style.width = width(progress);
  $('hideDone').setAttribute('aria-pressed', String(prefs.hideDone));
  $('calendar').setAttribute('aria-pressed', String(view === 'calendar'));

  const game = currentGame();
  renderTabs(shownGames(), view, game);
  if (view === 'calendar') renderCalendar();
  else if (view === 'today') renderToday(progress);
  else renderCard(game);
}

let shownTab = null; // 마지막으로 고른 자리. 바뀔 때만 그 아이콘이 보이게 민다.
let tabSignature = null;

function renderTabs(games, view, current) {
  // 횟수 조절, 남은 시간 갱신 등으로 배지와 선택이 그대로면 그림과 버튼을 다시 만들지 않는다.
  const only = view === 'calendar' ? onlyGame() : undefined;
  const signature = JSON.stringify([view, current?.id, only?.id, games.map((game) =>
    [game.id, game.name, game.presetId, game.icon, todayRest(game), allRest(game) > 0, game.total > 0,
      game.muted, hurried(game), progressOf(game).soon])]);
  if (signature === tabSignature) return;
  tabSignature = signature;
  const tabs = $('tabs');
  const scroll = tabs.scrollLeft;
  const first = button('tab', undefined, () => (only ? filterCalendar(null) : show(null)),
    { key: 'tab:today', label: only ? tr('모든 게임의 일정 보기', 'Show events from every game') : tr('오늘 할 숙제 모아 보기', "Show today's tasks") });
  first.classList.toggle('selected', view === 'today');
  first.setAttribute('aria-pressed', String(view === 'today'));
  first.append(el('span', 'art today', tr('오늘', 'Today')));
  tabs.replaceChildren(...(hasToday() ? [first] : []), ...games.map((game) => {
    const rest = todayRest(game);
    const { id } = game;
    const tab = button('tab', undefined, () => (view === 'calendar' ? filterCalendar(id) : show({ id })), { key: `tab:${id}` });
    // 달력에는 모든 게임이 함께 보이므로 그 게임의 일정만 볼 때만 표시한다.
    const chosen = view === 'calendar' ? game === only : view === 'game' && game === current;
    tab.title = view !== 'calendar' ? game.name
      : `${game.name}\n${chosen ? tr('누르면 모든 게임의 일정 보기', 'Click to show events from every game') : tr('누르면 이 게임의 일정만 보기',
        "Click to show only this game's events")}`;
    if (game.muted) tab.title += tr('\n알림을 꺼 둔 게임', '\nAlerts are off for this game');
    tab.setAttribute('aria-label', rest > 0 ? tr(`${game.name}, 오늘까지 ${rest}개 남음`, `${game.name}, ${rest} left today`)
      : allRest(game) > 0 ? tr(`${game.name}, 오늘 할 숙제 완료`, `${game.name}, done for today`) : tr(`${game.name}, 완료`, `${game.name}, done`));
    tab.classList.toggle('selected', chosen);
    tab.setAttribute('aria-pressed', String(chosen));
    tab.classList.toggle('finished', game.total > 0 && allRest(game) === 0);
    tab.append(art(game));
    if (rest > 0) {
      const badge = el('span', 'badge', String(rest));
      badge.classList.toggle('urgent', hurried(game));
      tab.append(badge);
    } else if (game.total > 0) {
      tab.append(el('span', 'badge finished', '✓'));
    }
    if (progressOf(game).soon) {
      tab.append(el('span', 'soon-dot'));
      tab.setAttribute('aria-label', tr(`${tab.getAttribute('aria-label')}, 곧 종료되는 시즌 숙제 있음`,
        `${tab.getAttribute('aria-label')}, season tasks ending soon`));
    }
    return tab;
  }));
  tabs.scrollLeft = scroll;
  const chosen = tabs.querySelector('.selected');
  if (chosen && chosen.dataset.key !== shownTab) chosen.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  shownTab = chosen?.dataset.key ?? null;
}

// 아이콘 줄에서 보고 있는 자리. 오늘 모아보기가 0번이고 게임은 1번부터다.
const place = () => (panel() === 'today' ? 0 : shownGames().indexOf(currentGame()) + 1);

// 게임(null이면 오늘 모아보기)을 펼치고 옮겨 간 방향으로 살짝 미끄러지게 한다.
function show(game, direction) {
  const from = place(), calendar = prefs.calendar;
  if (game) selectedGame = prefs.game = game.id;
  else editing = false;
  prefs.today = !game;
  prefs.calendar = false;
  render();
  if (!calendar && from !== place()) slide(direction ?? Math.sign(place() - from));
}

// 이전(-1)이나 다음(1) 자리로 간다. 끝에서는 반대편으로 넘어간다. 달력을 볼 때는 달을 넘긴다.
function turn(step) {
  const games = shownGames();
  if (games.length === 0) return;
  if (panel() === 'calendar') { moveMonth(step); return; }
  const places = [...(hasToday() && !editing ? [null] : []), ...games]; // 편집하는 동안에는 게임 사이만 오간다
  if (places.length < 2) return;
  const at = places.indexOf(panel() === 'today' ? null : currentGame());
  show(places[(at + step + places.length) % places.length], step);
}

function slide(direction) {
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  $('card').animate([{ transform: `translateX(${direction * 28}px)`, opacity: 0.25 }, { transform: 'none', opacity: 1 }],
    { duration: 160, easing: 'ease-out' });
}

// 카드 맨 위: 그림, 이름, 남은 시간, 오늘의 진행
function cardHead(icon, name, detail, progress, count) {
  const head = el('div', 'card-head'), title = el('div', 'title');
  title.append(el('div', 'name', name), el('div', 'reset', detail));
  head.append(icon, title);
  if (count) {
    const pill = el('span', 'pill', count);
    pill.classList.toggle('complete', progress.finished);
    head.append(pill);
  }
  const bar = el('div', 'bar'), fill = el('i');
  bar.classList.toggle('complete', progress.finished);
  fill.style.width = width(progress);
  bar.append(fill);
  return [head, bar];
}

// 모든 게임에서 오늘 할 안 한 중요 숙제를 기한이 가까운 게임부터 보여 주고, 아래에 곧 끝나는 시즌 숙제를 둔다.
function renderToday(progress) {
  const box = el('section', 'card');
  const next = Math.min(...shownGames().map(firstDue)), time = remaining(next - now());
  const closing = shownGames().some((game) => todays(game).some((task) => !task.done && task.deadline && dueAt(task) === next));
  const today = dateOf(dayOf(now()));
  box.append(...cardHead(el('span', 'art today', tr('오늘', 'Today')), tr('오늘 할 숙제', "Today's tasks"),
    next < Infinity ? (closing ? tr(`가장 가까운 입장 마감까지 ${time}`, `Next entry closes in ${time}`)
      : tr(`가장 가까운 초기화까지 ${time}`, `Next reset in ${time}`)) : `${dateText(today)} (${WEEKDAYS[today.getUTCDay()]})`,
    progress, progress.total ? `${progress.done}/${progress.total}` : ''));

  const unfinished = (task) => !task.done || lingering.has(task.id);
  // 방금 끝낸 줄이 남아 있는 동안 순서가 바뀌지 않도록, 보이는 줄의 기한으로 줄을 세운다.
  const groups = shownGames().map((game) => ({ game, tasks: todays(game).filter(unfinished) }))
    .filter(({ tasks }) => tasks.length > 0)
    .sort((a, b) => compare(Math.min(...a.tasks.map(dueAt)), Math.min(...b.tasks.map(dueAt))));
  for (const { game, tasks } of groups) box.append(gameLine(game), ...tasks.map((task) => taskRow(game, task)));
  if (groups.length === 0) {
    box.append(progress.finished ? el('p', 'note good', tr('오늘 할 숙제를 모두 끝냈어요', "You're done for today")) : el('p', 'note', tr('오늘까지 할 숙제가 없어요',
      'Nothing is due today')));
  }

  const soon = calendarEvents().filter(({ task }) => task.endingSoon && (task.optional || !task.dueToday) && unfinished(task))
    .sort((a, b) => left(a.task) - left(b.task));
  if (soon.length > 0) {
    const section = el('div', 'section ending');
    section.append(el('span', '', tr('곧 종료되는 시즌 숙제', 'Season tasks ending soon')), el('span', 'num', tr(`${soon.length}개`, `${soon.length}`)));
    box.append(section, ...soon.map(eventRow));
  }
  box.append(...allExtras());
  $('card').replaceChildren(box);
}

// 모아보기에서 게임마다 붙는 제목 줄. 누르면 그 게임을 펼친다.
function gameLine(game) {
  const line = button('section game-line', undefined, () => show(game), { key: `game:${game.id}` });
  const rest = deadline(game);
  const time = el('span', 'num', rest < Infinity ? remaining(rest) : '');
  time.classList.toggle('urgent', hurried(game));
  line.append(art(game), el('span', 'name', game.name), time, el('span', 'chev', '▸'));
  return line;
}

function renderCard(game) {
  const card = $('card');
  if (!game) {
    const empty = el('section', 'card'), foot = el('div', 'card-foot'), resting = pausedGames().length;
    if (resting > 0) foot.append(button('quiet codes', tr(`보관한 게임 ${resting}개 보기`, `Show paused games (${resting})`), openPaused, { key: 'paused' }));
    foot.append(button('quiet', tr('+ 게임 추가', '+ Add game'), openTemplates, { key: 'add-game' }));
    empty.append(el('p', 'note', resting > 0 ? tr('모든 게임을 쉬고 있어요. 꺼내면 그대로 이어서 해요.', 'Every game is paused. Resume one to pick up where you left off.')
      : tr('아직 게임이 없어요. 템플릿에서 골라 시작하세요.', 'No games yet. Pick one from the templates to start.')), foot);
    card.replaceChildren(empty);
    return;
  }

  const box = el('section', 'card');
  const total = todays(game).length, rest = todayRest(game);
  box.append(...cardHead(art(game), game.name, tr(`초기화까지 ${remaining(Date.parse(game.nextDailyReset) - now())}`,
    `Resets in ${remaining(Date.parse(game.nextDailyReset) - now())}`),
    { total, done: total - rest, finished: game.total > 0 && rest === 0 }, total ? tr(`오늘 ${total - rest}/${total}`,
      `Today ${total - rest}/${total}`) : tr('오늘 없음', 'None today')));

  if (!editing) box.append(...extras(game));

  const visible = (task) => editing || lingering.has(task.id) || !(prefs.hideDone && (task.done || ended(task)));
  const rowOf = (task) => (editing ? editRow(game, task) : taskRow(game, task));
  // 제목에는 실제로 있는 주기만 적는다.
  const group = (name, tasks, className) => {
    if (tasks.length === 0) return;
    const canFold = className === 'periodic' && !editing;
    const open = !canFold || !foldedPeriodic.has(game.id);
    const section = canFold ? button('section periodic', undefined, () => {
      if (open) foldedPeriodic.add(game.id);
      else foldedPeriodic.delete(game.id);
      render();
    }, { key: 'periodic' }) : el('div', `section ${className}`);
    section.append(el('span', '', name));
    const due = tasks.filter((task) => task.dueToday && !task.done).length;
    if (!open && due) section.append(el('span', 'soon', tr(`오늘 ${due}개`, `${due} today`)));
    section.append(el('span', 'num', `${tasks.filter((task) => task.done).length}/${tasks.length}`));
    if (canFold) {
      section.setAttribute('aria-expanded', String(open));
      section.append(el('span', 'chev', open ? '▾' : '▸'));
    }
    box.append(section);
    if (open) box.append(...tasks.filter(visible).map(rowOf));
  };
  const longer = periodic(game);
  const cycles = KINDS.filter(([kind]) => longer.some((task) => task.kind === kind)).map(([, label]) => label);
  group(tr('일일 숙제', 'Daily tasks'), daily(game), 'daily');
  group(tr(`${cycles.join(' · ')} 숙제`, `${cycles.join(' · ')}${cycles.length < 2 ? ' tasks' : ''}`), longer, 'periodic');
  if (game.tasks.length === 0) box.append(el('p', 'note', tr('아직 숙제가 없어요. 아래에서 추가해 주세요.', 'No tasks yet. Add one below.')));
  else if (!editing && prefs.hideDone && game.total > 0 && allRest(game) === 0) box.append(el('p', 'note good', tr('중요 숙제를 모두 끝냈어요',
    'All important tasks are done')));

  const extra = optional(game);
  if (extra.length > 0) {
    const open = editing || !prefs.hideOptional;
    const section = editing ? el('div', 'section') :
      button('section', undefined, () => { prefs.hideOptional = !prefs.hideOptional; render(); }, { key: 'optional' });
    if (!editing) section.setAttribute('aria-expanded', String(open));
    section.append(el('span', '', tr('부가 숙제', 'Optional tasks')));
    section.append(el('span', 'num', `${extra.filter((task) => task.done).length}/${extra.length}`));
    if (!editing) section.append(el('span', 'chev', open ? '▾' : '▸'));
    box.append(section);
    if (open) box.append(...extra.filter(visible).map(rowOf));
  }

  // 시즌 숙제: 자동 초기화가 없어서 맨 아래에 따로 둔다
  const season = seasonal(game);
  if (season.length > 0) {
    const section = el('div', 'section');
    section.append(el('span', '', tr('시즌 숙제', 'Season tasks')));
    const soon = season.filter(endingSoon).length;
    if (soon > 0) section.append(el('span', 'soon', tr(`곧 종료 ${soon}`, `Ending soon ${soon}`)));
    const current = season.filter((task) => task.active); // 시작 전이거나 끝난 것은 세지 않는다
    section.append(el('span', 'num', `${current.filter((task) => task.done).length}/${current.length}`));
    const shown = season.filter(visible), over = shown.filter(ended);
    box.append(section, ...shown.filter((task) => !ended(task)).map(rowOf));
    if (over.length > 0) box.append(endedLine(over.length, game), ...(showsEnded ? over.map(rowOf) : []));
  }

  const foot = el('div', 'card-foot');
  foot.append(button('quiet', tr('+ 숙제 추가', '+ Add task'), () => openTaskForm(game), { key: 'add' }));
  if (editing && game.tasks.length > 1) foot.append(button('quiet', tr('순서 변경', 'Reorder'), () => openOrder(game), { key: 'order' }));
  if (game.tasks.length > 0 || editing) {
    foot.append(button('quiet', editing ? tr('편집 끝내기', 'Finish editing') : tr('편집',
      'Edit'), () => { editing = !editing; render(); }, { key: 'edit' }));
  }
  box.append(foot);
  if (game.newTasks.length > 0 && !editing) box.append(freshLine(game));
  card.replaceChildren(box);
}

// 행동력과 리딤코드를 여는 한 줄. 둘 다 없는 게임이면 자리를 쓰지 않는다.
function extras(game) {
  const { stamina, codes } = game;
  // 직접 추가한 게임은 행동력이 있는지 모르므로 메뉴에서 적은 뒤에만 보인다.
  const known = Boolean(game.presetId && game.staminaKind);
  if (!stamina && !known && codes.length === 0) return [];
  const line = el('div', 'extras');
  if (stamina || known) {
    const chip = button('chip', stamina ? `${staminaLabel(game)} ${staminaText(stamina)}` : `+ ${staminaLabel(game)}`,
      () => openStamina(game), { key: 'stamina' });
    chip.classList.toggle('set', Boolean(stamina));
    chip.classList.toggle('full', Boolean(stamina) && nearlyFull(stamina));
    if (stamina) chip.style.setProperty('--fill', `${Math.min(100, (staminaNow(stamina) / stamina.max) * 100)}%`); // 찬 만큼 바탕을 칠한다
    line.append(chip);
  }
  if (codes.length > 0) {
    const unused = unusedCodes(game);
    line.append(el('span', 'spacer'), button(unused > 0 ? 'chip accent' : 'chip', unused > 0 ? tr(`리딤코드 ${unused}`, `Codes ${unused}`) : tr('리딤코드',
      'Redeem codes'),
      () => openCodes(game.id), { key: 'codes', label: tr(`리딤코드, 안 쓴 것 ${unused}개`, `Redeem codes, ${unused} unused`) }));
  }
  return [line];
}

// 모아보기 아래쪽: 적어 둔 행동력을 먼저 차는 것부터, 그리고 안 쓴 리딤코드.
function allExtras() {
  const parts = [];
  const filling = shownGames().filter((game) => game.stamina).sort((a, b) => compare(Date.parse(a.stamina.fullAt), Date.parse(b.stamina.fullAt)));
  if (filling.length > 0) {
    const section = el('div', 'section');
    section.append(el('span', '', tr('행동력', 'Stamina')));
    parts.push(section, ...filling.map((game) => {
      const row = button('stamina-row', undefined, () => openStamina(game), { key: `stamina:${game.id}` });
      const text = el('span', 'num', staminaText(game.stamina));
      text.classList.toggle('full', nearlyFull(game.stamina));
      row.append(art(game), el('span', 'name', `${game.name} ${staminaLabel(game)}`), text);
      return row;
    }));
  }
  const unused = shownGames().reduce((sum, game) => sum + unusedCodes(game), 0);
  if (unused > 0) {
    const foot = el('div', 'card-foot');
    foot.append(button('quiet codes', tr(`안 쓴 리딤코드 ${unused}개 보기`, `Show unused redeem codes (${unused})`), () => openCodes(null), { key: 'codes' }));
    parts.push(foot);
  }
  return parts;
}

// 게임을 가져온 뒤 템플릿에 더해진 숙제를 알린다. 저절로 넣지 않고, 누르면 고르는 창을 연다.
function freshLine(game) {
  const line = el('div', 'fresh'), text = el('span', '', tr(`템플릿에 새 숙제 ${game.newTasks.length}개`, `New in template: ${game.newTasks.length}`));
  text.title = game.newTasks.join('\n');
  const add = async () => {
    const list = await loadTemplates(), template = list?.find(({ id }) => id === game.presetId);
    if (template) openTemplate(template, closeSheet);
  };
  const dismiss = async () => {
    try {
      await load(`/api/games/${encodeURIComponent(game.id)}/dismiss`, undefined, 'POST');
    } catch (error) {
      report(error);
    }
  };
  line.append(text, button('link', tr('추가', 'Add'), add, { key: 'fresh:add' }),
    button('icon', '×', dismiss, { key: 'fresh:dismiss', label: tr('새 숙제 알림 치우기', 'Dismiss new task notice') }));
  return line;
}

// "끝난 일정 n개"와 모두 지우기. 게임이 없으면 모든 게임을 가리킨다. 달력에는 목록이 이미 있으므로 펼치지 않는다.
function endedLine(count, game, folds = true) {
  const line = el('div', 'ended-line');
  const title = folds
    ? button('section', undefined, () => { showsEnded = !showsEnded; render(); }, { key: 'ended' })
    : el('div', 'section');
  title.append(el('span', '', tr(`끝난 일정 ${count}개`, `Ended events: ${count}`)));
  if (folds) {
    title.setAttribute('aria-expanded', String(showsEnded));
    title.append(el('span', 'chev', showsEnded ? '▾' : '▸'));
  }
  line.append(title, button('link', tr('모두 지우기', 'Clear all'), () => removeEnded(game),
    { key: 'clear-ended', label: tr(`끝난 일정 ${count}개 모두 지우기`, `Clear all ended events (${count})`) }));
  return line;
}

function taskRow(game, task) {
  // 게임의 일일 초기화를 그대로 따르는 일일 숙제에는 따로 적지 않는다 (판정은 서버가 한다).
  // 부가 구역에는 일일과 주간이 섞여 있으므로 항상 주기를 적는다.
  const { ownReset } = task;
  const meta = ownReset || task.optional ? el('span', 'meta') : null;
  const when = el('span', 'when', metaText(task));
  meta?.append(el('span', 'kind', kindLabel(task)), when);
  const row = checkRow(game, task, meta, ownReset);
  if (meta && !isSeason(task)) {
    // 이름 옆에 자리가 있으면 한 줄로 적는다. 체크하면 말이 달라져 줄이 움직이지 않게, 긴 쪽이 자리를 잡고 그 위에 지금 말을 적는다.
    row.classList.add('beside');
    const texts = [metaText(task, false), metaText(task, true)];
    when.dataset.wide = texts[0].length > texts[1].length ? texts[0] : texts[1];
    when.replaceChildren(el('span', '', when.textContent));
  }
  if (dday(task)) row.querySelector('.hit').after(el('span', 'dday', dday(task)));
  return row;
}

// 체크할 수 있는 한 줄. 숙제 목록과 달력이 함께 쓰고 둘째 줄(meta)만 다르다.
// 한 번짜리 숙제는 줄 전체가 체크박스다. 횟수 숙제는 체크박스가 전부 채우거나 비우고, 이름을 누르면 +1이며,
// 오른쪽의 − 1/3 +로 고친다. 다 채운 뒤에 이름을 더 눌러도 기록은 지워지지 않는다.
function checkRow(game, task, meta, canBeUrgent = true) {
  const row = el('div', `task kind-${task.kind}`);
  row.classList.toggle('done', task.done);
  row.classList.toggle('urgent', canBeUrgent && !game.muted && task.active && !task.done && dueAt(task) - now() < DAY);
  row.classList.toggle('soon', endingSoon(task) || wrongPeriod(task));
  row.classList.toggle('inactive', !task.active && !wrongPeriod(task));

  const box = el('span', 'box', task.done ? '✓' : '');
  if (!task.done) box.style.setProperty('--fill', `${(task.count / task.target) * 100}%`);
  const body = el('span', 'body');
  body.append(el('span', 'name', task.name));
  if (meta) body.append(meta);

  const counter = task.target > 1;
  const toggle = () => change(task.id, findTask(task.id)?.done ? 0 : task.target);
  const add = (delta) => () => change(task.id, (findTask(task.id)?.count ?? 0) + delta);
  const check = button(counter ? 'check' : 'hit', undefined, toggle, { key: `check:${task.id}` });
  check.setAttribute('role', 'checkbox');
  check.setAttribute('aria-checked', task.done ? 'true' : task.count > 0 ? 'mixed' : 'false');
  check.append(box);
  row.append(check);
  if (!counter) {
    check.append(body);
  } else {
    check.setAttribute('aria-label', tr(`${task.name} ${task.target}회 모두 ${task.done ? '해제' : '완료'}`,
      `${task.done ? 'Uncheck' : 'Complete'} all ${task.target} of ${task.name}`));
    const hit = button('hit', undefined, add(1), { key: `hit:${task.id}`, label: `${task.name}, ${task.done ? tr('완료', 'done') : tr('한 번 더하기',
      'add one')}` });
    hit.append(body);
    const stepper = el('span', 'stepper');
    stepper.classList.toggle('started', task.count > 0);
    const down = button('step', '−', add(-1), { label: tr(`${task.name} 한 번 줄이기`, `Decrease ${task.name} by one`), key: `down:${task.id}` });
    const up = button('step', '+', add(1), { label: tr(`${task.name} 한 번 더하기`, `Increase ${task.name} by one`), key: `up:${task.id}` });
    down.disabled = task.count === 0;
    up.disabled = task.done;
    const value = button('value', `${task.count}/${task.target}`, () => openCounts(task.id),
      { label: tr(`${task.target}회 중 ${task.count}회, 횟수 고르기`, `${task.count} of ${task.target}, choose count`), key: `value:${task.id}` });
    value.style.minWidth = `max(34px, ${String(task.target).length * 2 + 1.5}ch)`; // 9/12가 10/12가 되어도 버튼이 움직이지 않게
    stepper.append(down, value, up);
    row.append(hit, stepper);
  }
  // 시작할 때 어차피 풀리므로 미리 체크하지 않는다
  if (upcoming(task)) row.querySelectorAll('button').forEach((node) => { node.disabled = true; });
  if (task.note) {
    row.classList.add('noted');
    row.querySelector('.hit').after(noteButton(game, task));
  }
  if (hostOf(task.video)) {
    row.classList.add('filmed');
    row.querySelector('.hit').after(videoButton(task));
  }
  return row;
}

// 편집 중의 한 줄: 어디를 눌러도 수정 창이 열린다.
function editRow(game, task) {
  const row = el('div', `task kind-${task.kind}`);
  const hit = button('hit', undefined, () => openTaskForm(game, task), { key: `edit:${task.id}` });
  const body = el('span', 'body'), meta = el('span', 'meta');
  const detail = [task.target > 1 ? tr(`${task.target}회`,
    `${task.target}×`) : '', isSeason(task) ? periodText(task) : ''].filter(Boolean).join(' · ');
  meta.append(el('span', 'kind', kindLabel(task)), el('span', '', detail));
  body.append(el('span', 'name', task.name), meta);
  hit.append(body, el('span', 'go', tr('수정 ›', 'Edit ›')));
  row.append(hit);
  return row;
}

// ───── 아래에서 올라오는 창 ─────

// 템플릿이 바뀌면 열려 있는 목록을 다시 만든다. 적거나 고르는 중인 창은 그대로 둔다.
let refreshSheet = null;

function openSheet(title, ...content) {
  refreshSheet = null;
  const heading = el('h2', '', title);
  heading.id = 'sheetTitle';
  heading.tabIndex = -1;
  // 입력칸에 바로 포커스를 주면 자판이 화면을 가리므로, 따로 정하지 않으면 제목에 둔다.
  if (!content.some((node) => node.querySelector?.('[autofocus]'))) heading.autofocus = true;
  const body = el('div', 'sheet-body'), head = el('div', 'sheet-head');
  body.dataset.revision = state.revision;
  body.dataset.templates = state.templates;
  head.append(heading, button('icon dismiss', '×', closeSheet, { label: tr('창 닫기', 'Close') }));
  body.append(head, ...content);
  $('sheet').replaceChildren(body);
  $('sheet').scrollTop = 0;
  // 처음 열 때는 브라우저가 포커스를 정하지만, 내용만 바꿀 때는 눌렀던 버튼과 함께 포커스도 사라진다.
  if (!$('sheet').open) $('sheet').showModal();
  else body.querySelector('[autofocus]').focus();
}

function closeSheet() {
  if ($('sheet').open) $('sheet').close();
}

$('sheet').addEventListener('click', (event) => { if (event.target === $('sheet')) closeSheet(); });
$('sheet').addEventListener('close', () => { if (!$('sheet').open) refreshSheet = null; });

const menuItem = (text, action, className = 'item') => button(className, text, () => { closeSheet(); action?.(); });

function openMenu() {
  // 달력과 모아보기에는 모든 게임이 함께 보이므로 한 게임에만 적용되는 메뉴는 숨긴다.
  const game = panel() === 'game' ? currentGame() : null;
  const items = [];
  if (game) {
    // 메뉴가 열린 사이 위젯이 저장한 새 값으로 편집을 시작한다.
    const withGame = (action) => () => {
      const latest = state?.games.find((entry) => entry.id === game.id);
      if (latest) action(latest);
      else { closeSheet(); toast(tr('이 게임은 다른 기기에서 삭제됐어요.', 'This game was deleted on another device.')); }
    };
    items.push(
      menuItem(tr('숙제 추가', 'Add task'), withGame(openTaskForm)),
      menuItem(editing ? tr('편집 끝내기', 'Finish editing') : tr('숙제 편집', 'Edit tasks'), () => { editing = !editing; render(); }),
      menuItem(tr('중요 숙제 모두 완료', 'Complete all important'), withGame((item) => changeGame(item, 'complete', (count) => tr(`중요 숙제 ${count}개 완료`,
        `Completed important tasks: ${count}`)))),
      menuItem(tr('체크 모두 해제', 'Uncheck everything'), withGame((item) => changeGame(item, 'clear', (count) => tr(`체크 ${count}개 해제`,
        `Cleared checks: ${count}`)))),
      ...(game.codes.length > 0 ? [button('item', tr('리딤코드', 'Redeem codes'), () => openCodes(game.id))] : []),
      button(game.codes.length ? 'item' : 'item wide', tr('행동력 적기', 'Set stamina'), withGame(openStamina)),
      el('hr'),
      button('item', tr('게임 설정', 'Game settings'), withGame(openGameForm)),
      ...(state.games.length > 1 ? [button('item', tr('게임 순서 변경', 'Reorder games'), () => openOrder())] : []),
      button('item', tr('아이콘 바꾸기', 'Change icon'), withGame(openIcon)),
      menuItem(game.muted ? tr('이 게임 알림 켜기', 'Turn alerts on') : tr('이 게임 알림 끄기', 'Turn alerts off'), withGame(toggleMute)),
      button('item', tr('잠시 쉬기 (보관)', 'Pause this game'), withGame(openPause)),
      menuItem(tr('게임 삭제', 'Delete game'), withGame(openRemoveGame), state.games.length > 1 ? 'item danger' : 'item danger wide'));
    if (state.admin) {
      // 받아 둔 목록이 예전 것이면 이 게임에 적힌 것을 믿는다.
      const shared = templatesVersion === state.templates ? templates.some(({ id }) => id === game.presetId) : Boolean(game.presetId);
      items.push(button('item wide', shared ? tr('템플릿 고치기', 'Edit templates') : tr('템플릿으로 올리기', 'Publish as template'),
        withGame((latest) => {
          if (latest.presetId !== game.presetId) { openMenu(); return; }
          if (shared) openTemplateEditor(latest.presetId);
          else openPublish(latest);
        })));
    }
    items.push(el('hr'));
  }
  const resting = pausedGames().length;
  openSheet(game ? game.name : tr('메뉴', 'Menu'), ...items,
    menuItem(tr('게임 추가', 'Add game'), openTemplates, resting > 0 ? 'item' : 'item wide'),
    ...(resting > 0 ? [button('item', tr(`보관한 게임 ${resting}개`, `Paused games (${resting})`), openPaused)] : []),
    button('item', tr('휴대폰 알림', 'Phone alerts'), openNotifications),
    button('item', tr('달력 구독', 'Calendar feed'), openFeed),
    menuItem(tr('비밀번호 바꾸기', 'Change password'), openPasswordForm),
    menuItem(prefs.light ? tr('밝은 테마 끄기', 'Light theme off') : tr('밝은 테마 켜기',
      'Light theme on'), () => { prefs.light = !prefs.light; paintTheme(prefs.light); }),
    button('item wide', tr('English로 바꾸기', '한국어로 바꾸기'), () => { prefs.english = !english; location.reload(); }),
    button('item wide', tr('PC 위젯 받기', 'Get the PC widget'), openWidget),
    menuItem(prefs.userId ? tr(`로그아웃 (${prefs.userId})`, `Sign out (${prefs.userId})`) : tr('로그아웃', 'Sign out'), logout, 'item wide'));
  $('sheet').firstChild.classList.add('main-menu');
}

// 게임의 항목을 창 없이 바로 바꾼다. 실패하면 알리고 false.
async function setGame(game, change, message, undo) {
  try {
    await load(`/api/games/${encodeURIComponent(game.id)}`, change, 'PATCH');
    if (message) toast(message, undo);
    return true;
  } catch (error) {
    report(error);
    return false;
  }
}

const toggleMute = (game) => setGame(game, { muted: !game.muted }, tr(`'${game.name}' 알림을 ${game.muted ? '켰어요' : '껐어요'}`,
  `Turned alerts ${game.muted ? 'on' : 'off'} for '${game.name}'`));

// 쉬던 게임이 저절로 돌아오는 날(날수). 그날 0시부터 다시 보인다. 쉬지 않거나 날을 정하지 않았으면 null.
const returnDay = (game) => (game.paused && game.pausedUntil ? Date.parse(game.pausedUntil.slice(0, 10)) / DAY : null);
const returnText = (game) => (returnDay(game) === null ? '' : tr(`${shortDay(game.pausedUntil)} 복귀`, `Returns ${shortDay(game.pausedUntil)}`));

// 게임을 잠시 쉰다. 숙제와 기록은 그대로 두고 화면과 알림에서만 뺀다. 이미 쉬는 게임이면 돌아올 날만 바꾼다.
function openPause(game) {
  const form = el('form', 'fields'), hint = el('p', 'hint'), error = errorLine(), actions = el('div', 'actions'), quick = el('div', 'weeks');
  const until = dateInput(returnDay(game) === null ? null : game.pausedUntil);
  const today = dayOf(now());
  until.min = dayText(today + 1);
  const show = () => {
    const back = until.value && dateOf(Date.parse(until.value) / DAY);
    hint.textContent = !back ? tr('날을 비우면 직접 꺼낼 때까지 쉬어요.', 'Without a date, it stays paused until you resume it.')
      : tr(`${dateText(back)} (${WEEKDAYS[back.getUTCDay()]}) 0시에 저절로 돌아와요.`,
        `Comes back by itself on ${dateText(back)} (${WEEKDAYS[back.getUTCDay()]}) at 00:00.`);
  };
  const set = (text) => () => { until.value = text; error.textContent = ''; show(); };
  for (const count of [1, 2]) {
    quick.append(button('chip', tr(`+${count}주`, `+${count} wk`), set(dayText(today + 7 * count)),
      { label: tr(`오늘부터 ${count}주 뒤에 복귀`, `Return ${count} ${count === 1 ? 'week' : 'weeks'} from today`) }));
  }
  quick.append(button('chip', tr('기한 없이', 'No date'), set('')));
  actions.append(button('secondary', tr('취소', 'Cancel'), game.paused ? openPaused : closeSheet),
    el('button', 'primary', game.paused ? tr('저장', 'Save') : tr('쉬기', 'Pause')));
  form.append(el('p', 'hint', tr('쉬는 동안 오늘 할 숙제와 알림에서 빠지고, 숙제와 기록은 그대로 남아요.',
    "While paused, it's left out of today's tasks and alerts. Its tasks and progress are kept.")),
    field(tr('복귀일 (선택)', 'Return date (optional)'), until), quick, hint, error, actions);
  form.noValidate = true;
  form.addEventListener('input', () => { error.textContent = ''; show(); });
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    // 적다 만 날짜는 값이 비어 있다.
    if (until.validity.badInput || (until.value && Date.parse(until.value) / DAY <= today)) {
      error.textContent = tr('복귀일은 내일이나 그 뒤로 정하세요.', 'Choose tomorrow or later as the return date.');
      until.focus();
      return;
    }
    const resting = game.paused;
    if (!resting) editing = false;
    const next = await submitSheet(actions, error, `/api/games/${encodeURIComponent(game.id)}`, { paused: true, pausedUntil: until.value || null }, 'PATCH');
    const saved = next?.games.find((item) => item.id === game.id);
    if (!saved) return;
    if (resting) { openPaused(); return; }
    const back = returnText(saved);
    toast(tr(`'${game.name}' 보관함`, `Paused '${game.name}'`) + (back && ` · ${back}`), () => resumeGame(game));
  });
  show();
  openSheet(tr(`${game.name} · 잠시 쉬기`, `${game.name} · pause`), form);
}

async function resumeGame(game) {
  if (await setGame(game, { paused: false }, tr(`'${game.name}' 꺼냄`, `Resumed '${game.name}'`))) show(game);
}

const openPaused = () => openSheet(tr('보관한 게임', 'Paused games'),
  el('p', 'hint lead', tr('쉬는 동안 오늘 할 숙제와 알림에서 빠져요. 누르면 기록 그대로 꺼내요.',
    "Paused games are left out of today's tasks and alerts. Tap one to resume with its progress intact.")),
  ...pausedGames().map((game) => {
    const line = el('div', 'paused-line'), row = menuItem('', () => resumeGame(game), 'item template'), body = el('span', 'body');
    body.append(el('span', 'name', game.name),
      el('span', 'detail', [tr(`숙제 ${game.tasks.length}개`, `Tasks: ${game.tasks.length}`), returnText(game)].filter(Boolean).join(' · ')));
    row.append(art(game), body, el('span', 'take', tr('꺼내기', 'Resume')));
    line.append(row, button('link', tr('복귀일', 'Date'), () => openPause(game), { label: tr(`${game.name} 복귀일 정하기`, `Set the return date for ${game.name}`) }));
    return line;
  }), menuItem(tr('닫기', 'Close'), null, 'item dim'));

// 창을 열기 전에 받아 올 것. 받지 못했으면 알리고 null, 그 사이 로그아웃했어도 null.
async function ask(path) {
  const mine = session;
  try {
    const answer = await api(path);
    return mine === session ? answer : null;
  } catch (error) {
    if (mine !== session) return null;
    closeSheet(); // 알림은 창에 가려진다
    report(error);
    return null;
  }
}

// 서버에 올려 둔 PC 위젯. 처음 받는 사람과 새 버전으로 바꾸는 사람이 할 일을 함께 적는다.
async function openWidget() {
  const widget = await ask('/api/widget');
  if (!widget) return;
  const steps = (...lines) => {
    const list = el('ol', 'steps');
    list.append(...lines.map((line) => el('li', '', line)));
    return list;
  };
  const body = el('div', 'fields'), actions = el('div', 'actions');
  const get = button('primary', tr('내려받기', 'Download'), () => { location.href = '/api/widget/download'; });
  actions.append(button('secondary', tr('닫기', 'Close'), closeSheet), get);
  body.append(
    el('p', 'hint', tr(`버전 ${widget.version} · ${(widget.size / 1024 / 1024).toFixed(1)}MB · Windows 10 이상`,
      `Version ${widget.version} · ${(widget.size / 1024 / 1024).toFixed(1)} MB · Windows 10 or later`)),
    el('strong', '', tr('처음 쓸 때', 'First time')),
    steps(tr('받은 파일을 실행하고, 설치할지 물으면 "예"를 눌러요.',
      'Run the downloaded file and choose "Yes" when asked to install.'), tr('이 서버의 주소가 채워진 연결 창이 뜨면, 여기서 쓰는 아이디와 비밀번호로 로그인해요.',
      "When the connection window opens with this server's address, sign in with the same username and password."),
      tr('창이 뜨지 않으면 트레이 아이콘을 오른쪽 클릭해 "서버 연결…"을 눌러요.', `If it doesn't open, right-click the tray icon and choose "Server connection…".`)),
    el('strong', '', tr('새 버전으로 바꿀 때', 'Updating')),
    steps(tr('새 버전 알림이나 트레이 메뉴의 "새 버전 설치"를 누르면 위젯이 스스로 바꿔요.',
      'Click the update notification or "Install version" in the tray menu and the widget updates itself.'),
      tr('그 메뉴가 없으면 받은 파일을 실행해 "예"를 눌러요. 숙제와 설정은 그대로예요.',
        `If you don't see that menu, run the downloaded file and choose "Yes". Your tasks and settings are kept.`)),
    el('p', 'hint', tr('서명이 없는 프로그램이라 Windows가 경고할 수 있어요. 그때는 "추가 정보"를 누르면 "실행"이 나와요.',
      `The program isn't signed, so Windows may warn you. Click "More info" and then "Run anyway".`)),
    actions);
  openSheet(tr('PC 위젯 받기', 'Get the PC widget'), body);
}

// ───── 휴대폰 알림과 달력 구독 ─────

// 알림을 받는 곳마다 적을 칸 [이름, 제목, 예]와 찾는 방법. 적은 주소와 토큰은 서버에만 두고 다시 보여 주지 않는다.
const TARGETS = [
  { kind: 'discord', label: tr('디스코드', 'Discord'), help: tr('알림을 받을 채널의 설정 → 연동 → 웹후크에서 주소를 복사해요.',
    "Copy the URL from the channel's Settings → Integrations → Webhooks."),
    inputs: [['url', tr('웹훅 주소', 'Webhook URL'), 'https://discord.com/api/webhooks/…']] },
  { kind: 'telegram', label: tr('텔레그램', 'Telegram'), help: tr('@BotFather에게 봇을 만들어 달라고 하고, 그 봇에게 먼저 말을 건 뒤 적어요.',
    'Ask @BotFather to create a bot and send that bot a message first.'),
    inputs: [['token', tr('봇 토큰', 'Bot token'), '123456789:AA…'], ['chat', tr('대화 ID나 @채널이름', 'Chat ID or @channel'), tr('예: 123456789',
      'e.g. 123456789')]] },
  { kind: 'ntfy', label: 'ntfy', help: tr('ntfy 앱에서 구독한 주제의 주소예요. 이름을 아는 사람은 누구나 볼 수 있으니 길고 어렵게 지어요.',
    'The address of the topic you subscribed to in the ntfy app. Anyone who knows the name can read it, so make it long and hard to guess.'),
    inputs: [['url', tr('주제 주소', 'Topic URL'), 'https://ntfy.sh/…']] },
];

async function openNotifications() {
  const view = await ask('/api/notifications');
  if (view) drawNotifications(view);
}

function drawNotifications(view, message = '') {
  const { target } = view, form = el('form', 'fields'), error = errorLine(), actions = el('div', 'actions');
  let kind = target?.kind ?? TARGETS[0].kind;
  const place = el('div', 'target'), written = new Map();
  const show = () => {
    const { help, inputs } = TARGETS.find((item) => item.kind === kind);
    written.clear();
    place.replaceChildren(el('p', 'hint', help), ...inputs.map(([name, label, example]) => {
      const input = textInput('', 300, target?.kind === kind ? tr('바꿀 때만 적어요', 'Only when changing') : example);
      input.autocapitalize = 'off';
      input.spellcheck = false;
      written.set(name, input);
      return field(label, input);
    }));
  };
  const minutes = (value) => { const input = textInput(String(value), 4); input.inputMode = 'numeric'; return input; };
  const reset = minutes(view.resetMinutes), filling = minutes(view.staminaMinutes), before = el('div', 'period');
  before.append(field(tr('숙제 초기화 몇 분 전 (0은 끔)', 'Minutes before reset (0 = off)'), reset), field(tr('행동력이 차기 몇 분 전 (0은 끔)',
    'Minutes before stamina is full (0 = off)'), filling));
  const stamina = switchLine(tr('행동력이 가득 차면 알리기', 'Alert when stamina is full'), view.stamina), codes = switchLine(tr('새 리딤코드 알리기',
    'Alert for new redeem codes'), view.codes);

  form.append(el('p', 'hint', tr('브라우저와 PC를 꺼 두어도 서버가 보내요. 보관하거나 알림을 끈 게임은 빼요.',
    'The server sends these even when your browser and PC are off. Paused and muted games are skipped. Alerts are written in Korean.')));
  if (!view.enabled) form.append(el('p', 'error', tr('이 서버는 알림을 보내지 않도록 설정돼 있어요. 서버 관리자에게 물어보세요.',
    'This server is set not to send alerts. Ask the server admin.')));
  if (target) {
    const now = el('div', 'current'), status = el('p', 'hint'), test = el('div', 'test');
    status.setAttribute('role', 'status');
    status.textContent = message || (view.lastError ? tr(`마지막 알림을 보내지 못했어요. ${view.lastError}`,
      `Couldn't send the last alert. ${fromServer(view.lastError)}`)
      : view.lastSentAt ? tr(`마지막 알림 ${clockText(view.lastSentAt)}`, `Last alert ${clockText(view.lastSentAt)}`) : tr('아직 보낸 알림이 없어요.',
        'No alerts sent yet.'));
    test.append(button('chip accent', tr('시험 알림 보내기', 'Send a test alert'), async () => {
      // 보내지 못한 까닭도 버튼 바로 위에 적는다.
      const sent = await locked(test, status, async () => {
        status.textContent = tr('보내는 중…', 'Sending…');
        await api('/api/notifications/test', undefined, 'POST');
        return true;
      });
      if (sent) status.textContent = tr('보냈어요. 휴대폰을 확인해 보세요.', 'Sent. Check your phone.');
    }));
    now.append(el('strong', '', fromServer(target.hint)), status, test);
    form.append(now);
    actions.append(button('danger', tr('그만 받기', 'Stop alerts'), async () => {
      const removed = await locked(actions, error, async () => { await api('/api/notifications', undefined, 'DELETE'); return true; });
      if (!removed || !form.isConnected) return;
      closeSheet();
      toast(tr('휴대폰 알림을 껐어요', 'Phone alerts are off'));
    }), el('span', 'spacer'));
  }
  actions.append(button('secondary', tr('닫기', 'Close'), closeSheet), el('button', 'primary', tr('저장', 'Save')));
  form.append(field(target ? tr('받는 곳 바꾸기', 'Change where to send') : tr('받는 곳', 'Send to'), choices('segments', tr('받는 곳',
    'Send to'), TARGETS.map((item) => ({
    content: el('span', '', item.label), label: item.label, checked: item.kind === kind, pick: () => { kind = item.kind; show(); },
  })))), place, before, stamina.line, codes.line, error, actions);
  form.noValidate = true;
  form.addEventListener('input', () => { error.textContent = ''; });
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    const wrong = [reset, filling].find((input) => !/^\s*\d{1,4}\s*$/.test(input.value));
    if (wrong) {
      error.textContent = tr('몇 분 전에 알릴지 숫자로 입력하세요.', 'Enter how many minutes before as a number.');
      wrong.focus();
      return;
    }
    const address = Object.fromEntries([...written].map(([name, input]) => [name, input.value.trim()]));
    const moves = kind !== target?.kind || Object.values(address).some(Boolean);
    const body = { resetMinutes: Number(reset.value), staminaMinutes: Number(filling.value), stamina: stamina.box.checked,
      codes: codes.box.checked, ...(moves ? { target: { kind, ...address } } : {}) };
    const next = await locked(actions, error, () => api('/api/notifications', body, 'PATCH'));
    if (!next || !form.isConnected || !$('sheet').open) return;
    // 받는 곳을 새로 정했으면 이어서 시험해 볼 수 있게 창을 남긴다.
    if (moves) drawNotifications(next, tr('저장했어요. 시험 알림을 보내 제대로 오는지 확인해 보세요.', 'Saved. Send a test alert to make sure it arrives.'));
    else { closeSheet(); toast(tr('알림 설정을 저장했어요', 'Alert settings saved')); }
  });
  show();
  openSheet(tr('휴대폰 알림', 'Phone alerts'), form);
}

async function openFeed() {
  const view = await ask('/api/calendar');
  if (view) drawFeed(view.issuedAt);
}

// path는 방금 만든 주소다. 서버는 다시 알려 주지 않으므로 이 창에서만 보인다.
function drawFeed(issuedAt, path = null) {
  const box = el('div', 'fields'), error = errorLine(), actions = el('div', 'actions');
  const issue = async () => {
    const made = await locked(actions, error, () => api('/api/calendar', undefined, 'POST'));
    if (made && box.isConnected && $('sheet').open) drawFeed(issuedAt, new URL(made.url, location.origin));
  };
  const revoke = async () => {
    const done = await locked(actions, error, async () => { await api('/api/calendar', undefined, 'DELETE'); return true; });
    if (!done || !box.isConnected) return;
    closeSheet();
    toast(tr('달력 주소를 끊었어요', 'Calendar address removed'));
  };
  box.append(el('p', 'hint', tr('구글 달력이나 휴대폰의 달력 앱에 이벤트 일정을 읽기 전용으로 보여 줘요.',
    "Shows your events, read-only, in Google Calendar or your phone's calendar app.")));
  const wrong = calendarEvents().filter(({ task }) => wrongPeriod(task)).length;
  if (wrong > 0) box.append(el('p', 'hint', tr(`시작하기 전에 끝나는 일정 ${wrong}개는 빠져요. 달력 화면에서 기간을 고쳐 주세요.`,
    `Events that end before they start are left out (${wrong}). Fix their dates in the calendar.`)));
  if (path) {
    const address = textInput('', 500), undone = switchLine(tr('안 끝낸 일정만', 'Unfinished events only'), false);
    // 서버가 아는 주소보다 지금 접속한 주소가 확실하다.
    const show = () => { address.value = `${location.origin}${path.pathname}${path.search}${undone.box.checked ? '&undone=true' : ''}`; };
    address.readOnly = true;
    address.addEventListener('focus', () => address.select());
    undone.box.addEventListener('change', show);
    show();
    const steps = el('ol', 'steps');
    steps.append(...[tr('구글 달력은 PC 화면의 "다른 캘린더 +" → "URL로 추가"에 붙여 넣어요.', 'Google Calendar: on a PC, paste it into "Other calendars +" → "From URL".'),
      tr('아이폰은 달력 앱의 "캘린더" → "캘린더 추가" → "구독 캘린더 추가"에 붙여 넣어요.',
        'iPhone: in the Calendar app, paste it into "Calendars" → "Add Calendar" → "Add Subscription Calendar".')].map((text) => el('li', '', text)));
    const copy = button('primary', tr('주소 복사', 'Copy address'), async () => {
      copy.textContent = await copyText(address.value) ? tr('복사됨', 'Copied') : tr('복사하지 못함', 'Copy failed');
      await sleep(2000);
      copy.textContent = tr('주소 복사', 'Copy address');
    });
    actions.append(button('secondary', tr('닫기', 'Close'), closeSheet), copy);
    box.append(field(tr('달력 주소', 'Calendar address'), address), undone.line, steps,
      el('p', 'hint', tr('이 주소는 지금만 보여요. 아는 사람은 누구나 일정을 볼 수 있으니 비밀번호처럼 다뤄 주세요.',
        'This address is shown only once. Anyone who has it can see your events, so treat it like a password.')));
  } else if (issuedAt) {
    actions.append(button('danger', tr('주소 끊기', 'Remove address'), revoke), el('span', 'spacer'), button('secondary', tr('닫기', 'Close'), closeSheet),
      button('primary', tr('새 주소', 'New address'), issue));
    box.append(el('p', '', tr(`${clockText(issuedAt)}에 만든 주소를 쓰고 있어요.`, `Using the address created on ${clockText(issuedAt)}.`)),
      el('p', 'hint', tr('만든 주소는 다시 보여 드리지 않아요. 잊었거나 남이 알게 됐으면 새로 만드세요. 전 주소는 바로 끊겨요.',
        "The address can't be shown again. If you lost it or someone else has it, create a new one. The old one stops working right away.")));
  } else {
    actions.append(button('secondary', tr('닫기', 'Close'), closeSheet), button('primary', tr('주소 만들기', 'Create address'), issue));
  }
  box.append(error, actions);
  openSheet(tr('달력 구독', 'Calendar feed'), box);
}

function openPasswordForm() {
  const form = el('form', 'fields');
  const input = (autocomplete) => {
    const node = el('input');
    node.type = 'password';
    node.autocomplete = autocomplete;
    node.required = true;
    return node;
  };
  const current = input('current-password'), next = input('new-password'), again = input('new-password');
  next.minLength = 8;
  next.maxLength = 128;
  // 비밀번호 관리자가 어느 계정의 비밀번호인지 알 수 있게 한다.
  const user = el('input');
  user.autocomplete = 'username';
  user.value = prefs.userId;
  user.hidden = true;
  const error = el('p', 'error');
  error.setAttribute('role', 'alert');
  const actions = el('div', 'actions');
  const save = el('button', 'primary', tr('바꾸기', 'Change'));
  actions.append(button('secondary', tr('취소', 'Cancel'), closeSheet), save);
  form.append(user, field(tr('현재 비밀번호', 'Current password'), current), field(tr('새 비밀번호 (8자 이상)',
    'New password (8+ characters)'), next), field(tr('새 비밀번호 확인', 'Confirm new password'), again), error, actions);
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    error.textContent = next.value === again.value ? '' : tr('새 비밀번호가 서로 달라요.', "The new passwords don't match.");
    if (error.textContent) return;
    save.disabled = true;
    try {
      await api('/api/password', { current: current.value, password: next.value });
      if (form.isConnected) closeSheet();
      toast(tr('비밀번호를 바꿨어요. 위젯과 다른 기기는 새 비밀번호로 다시 로그인해 주세요.', 'Password changed. Sign in again with it on the widget and your other devices.'));
    } catch (failure) {
      if (failure instanceof Unauthorized) showLogin();
      else error.textContent = failure.message;
    } finally {
      save.disabled = false;
    }
  });
  openSheet(tr('비밀번호 바꾸기', 'Change password'), form);
}

async function logout() {
  try {
    await api('/api/logout', undefined, 'POST');
  } catch (error) {
    if (error instanceof ChangedSession) return;
    if (!(error instanceof Unauthorized)) {
      toast(tr('로그아웃하지 못했어요. 연결을 확인한 뒤 다시 시도해 주세요.', "Couldn't sign out. Check your connection and try again."));
      return;
    }
  }
  showLogin();
}

// 공유기 안의 HTTP 주소에서는 브라우저가 클립보드 API를 막으므로, 그때는 글자를 선택해서 복사한다.
async function copyText(text) {
  if (navigator.clipboard && isSecureContext) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch { /* 아래 방법으로 다시 해 본다 */ }
  }
  return copyNow(text);
}

// 누른 자리에서 바로 끝나므로, 이어서 새 탭을 열어도 복사가 끊기지 않는다.
function copyNow(text) {
  const box = el('textarea', 'copy-box'), focused = document.activeElement;
  box.value = text;
  box.readOnly = true;
  ($('sheet').open ? $('sheet') : document.body).append(box); // 창이 열려 있으면 그 밖의 칸은 선택할 수 없다
  box.select();
  const done = document.execCommand('copy');
  box.remove();
  focused?.focus({ preventScroll: true });
  return done;
}

// 지금 쓸 수 있는 리딤코드. 게임을 주지 않으면 모든 게임의 것을 보인다.
// used는 창을 열 때 이미 쓴 것이다. 아래에 두고, 창에서 표시한 것은 자리를 지킨다.
function openCodes(gameId, used = null) {
  const key = (game, code) => `${game.id}/${code.code}`;
  used ??= new Set(state.games.flatMap((game) => game.codes.filter((code) => code.used).map((code) => key(game, code))));
  const games = state.games.filter((game) => (gameId === null ? !game.paused : game.id === gameId) && game.codes.length > 0);
  const error = errorLine();
  const lead = el('p', 'hint lead', games.length > 0
    ? tr("'교환'은 코드를 복사하고 넣는 페이지를 열어요. 넣은 뒤 눌러서 표시해 두세요. '미확인'은 안 될 수 있어요.",
      "'Redeem' copies the code and opens the redemption page. Tap a code to mark it once used. 'Unverified' codes may not work.")
    : tr('지금 쓸 수 있는 코드가 없어요.', 'No codes available right now.'));
  const parts = [lead, error], line = { lead, error, forget: null };
  for (const game of games) {
    if (gameId === null) {
      const head = el('div', 'code-game');
      head.append(art(game), el('span', '', game.name));
      parts.push(head);
    }
    if (game.codeHelp) parts.push(el('p', 'hint lead', tr(`넣는 곳: ${game.codeHelp}`, `Redeem at: ${fromServer(game.codeHelp)}`)));
    const codes = [...game.codes].sort((a, b) => used.has(key(game, a)) - used.has(key(game, b)));
    parts.push(...codes.map((code) => codeRow(game, code, line)));
  }
  const sites = [...new Set(games.flatMap((game) => game.codes.flatMap((code) => code.source ?? [])))].sort().join(', ');
  if (sites) parts.push(el('p', 'hint lead sites', tr(`코드 출처: ${sites}`, `Sources: ${sites}`)));
  const scroll = shows(tr('리딤코드', 'Redeem codes')) ? $('sheet').scrollTop : 0;
  openSheet(tr('리딤코드', 'Redeem codes'), ...parts, menuItem(tr('닫기', 'Close'), null, 'item dim'));
  $('sheet').scrollTop = scroll;
  refreshSheet = () => openCodes(gameId, used);
}

// line은 창에 하나씩 있는 안내와 오류 줄, 그리고 마지막으로 복사한 줄의 버튼을 되돌리는 forget이다.
function codeRow(game, code, line) {
  const { lead, error } = line;
  const row = el('div', 'code'), pick = el('label', 'pick-code'), box = el('input'), body = el('span', 'body');
  box.type = 'checkbox';
  box.checked = code.used;
  box.setAttribute('aria-label', tr(`${code.code} 썼음`, `${code.code} used`));
  const name = el('span', 'name', code.code);
  const tag = el('span', code.verified ? 'tag good' : 'tag', code.verified ? tr('확인됨', 'Verified') : tr('미확인', 'Unverified'));
  const head = el('span', 'head');
  head.append(name, tag);
  body.append(head);
  if (code.rewards) body.append(el('span', 'detail', code.rewards));
  if (code.expiresAt) body.append(el('span', 'detail', tr(`${dateText(dateOf(dayOf(Date.parse(code.expiresAt) - 1)))}까지`,
    `Until ${dateText(dateOf(dayOf(Date.parse(code.expiresAt) - 1)))}`)));
  pick.append(box, body);
  row.classList.toggle('used', code.used);
  const mark = async (used) => {
    box.checked = used;
    if (used) reset();
    row.classList.toggle('used', used);
    error.textContent = '';
    box.disabled = true;
    try {
      await load(`/api/games/${encodeURIComponent(game.id)}/codes`, { code: code.code, used });
    } catch (failure) {
      if (failure instanceof Unauthorized) { showLogin(); return; }
      box.checked = !used;
      row.classList.toggle('used', !used);
      error.textContent = failure.message;
    } finally {
      box.disabled = false;
    }
  };
  box.addEventListener('change', () => mark(box.checked));
  row.append(pick);
  if (/^https:/i.test(code.url ?? '') && hostOf(code.url)) {
    // 링크가 새 탭을 여는 동안 코드는 이미 복사돼 있다. 돌아오면 옆 버튼이 "썼어요"가 되어 있다.
    const link = outside(el('a', 'link', tr('교환', 'Redeem')), code.url);
    link.title = tr(`코드를 복사하고 ${hostOf(code.url)} 열기`, `Copy the code and open ${hostOf(code.url)}`);
    link.setAttribute('aria-label', tr(`${code.code} 복사하고 교환 페이지 열기`, `Copy ${code.code} and open the redemption page`));
    link.addEventListener('click', () => took(copyNow(code.code) || copyText(code.code)));
    row.append(link);
  }
  // 복사한 줄의 버튼은 "썼어요"가 된다. 잇따라 두 번 누른 것이 사용 표시가 되지 않게 잠깐 쉬었다 바꾼다.
  let copied = false;
  const face = (text, label) => { copy.textContent = text; copy.setAttribute('aria-label', `${code.code} ${label}`); };
  const reset = () => { copied = false; copy.classList.remove('did'); face(tr('복사', 'Copy'), tr('복사', 'Copy')); };
  const copy = button('link copy', tr('복사', 'Copy'), () => {
    if (copied === 'ready') mark(true);
    else if (!copied) took(copyText(code.code));
  }, { label: tr(`${code.code} 복사`, `${code.code} copy`) });
  async function took(copying) {
    line.forget?.();
    line.forget = reset;
    copied = true;
    const done = await copying;
    if (!copied) return; // 그 사이 다른 줄을 복사했다
    face(done ? tr('복사됨', 'Copied') : tr('실패', 'Failed'), done ? tr('복사됨', 'Copied') : tr('복사하지 못함', 'Copy failed'));
    await sleep(done && !box.checked ? 600 : 2000);
    if (!copied) return;
    if (!done || box.checked) { reset(); return; }
    copied = 'ready';
    copy.classList.add('did');
    face(tr('썼어요', 'Used'), tr('썼다고 표시', 'mark as used'));
    lead.style.minHeight = `${lead.offsetHeight}px`; // 안내가 짧아져도 줄이 움직이지 않게 한다
    lead.textContent = tr("복사했어요. 넣은 뒤 '썼어요'를 누르면 모든 기기에 표시돼요.", "Copied. After redeeming it, tap 'Used' to mark it on all your devices.");
  }
  row.append(copy);
  return row;
}

// 게임에서 본 행동력을 적는다. 가득 차는 때는 위젯과 서버가 알린다.
function openStamina(game) {
  const { stamina, staminaKind: kind } = game, form = el('form', 'fields');
  const count = textInput(stamina ? String(staminaNow(stamina)) : '', 4, tr('예: 120', 'e.g. 120'));
  const max = textInput(String(stamina?.max ?? kind?.max ?? ''), 4, tr('예: 240', 'e.g. 240'));
  const seconds = stamina?.seconds ?? kind?.seconds;
  const pace = textInput(seconds ? formatPace(seconds) : '', 7, tr('예: 6:00', 'e.g. 6:00'));
  count.inputMode = max.inputMode = 'numeric';
  // 이미 적어 둔 것이 있으면 버튼으로 빼는 일이 많으므로 자판을 띄우지 않는다. 칸을 누르면 바로 새로 적을 수 있다.
  count.autofocus = !stamina;
  count.addEventListener('focus', () => count.select());
  const goal = textInput('', 4, tr('예: 160', 'e.g. 160')), arrival = el('p', 'hint'), target = el('div', 'goal-line');
  goal.inputMode = 'numeric';
  goal.setAttribute('aria-label', tr('목표치', 'Target'));
  target.append(goal, arrival);
  const line = el('div', 'thirds'), quick = el('div', 'quick'), hint = el('p', 'hint'), error = errorLine(), actions = el('div', 'actions');
  line.append(field(tr('지금', 'Current'), count), field(tr('최대', 'Maximum'), max), field(tr('1이 차는 시간', 'Time per point'), pace));
  const number = (input) => (/^\s*\d{1,4}\s*$/.test(input.value) ? Number(input.value) : null);
  // 잘못 적은 칸이면 그리로 옮기고 이유를 보여 준다.
  const refuse = (input, reason) => { input.focus(); error.textContent = reason; return null; };
  const readCount = () => number(count) ?? refuse(count, tr('지금 값을 숫자로 입력하세요.', 'Enter the current value as a number.'));
  const readMax = () => number(max) || refuse(max, tr('최대를 1 이상으로 입력하세요.', 'Enter a maximum of 1 or more.'));
  const readPace = () => parsePace(pace.value) ?? refuse(pace, tr('1이 차는 시간을 6:00처럼 분:초로 입력하세요.',
    'Enter the time per point as minutes:seconds, like 6:00.'));
  // 버튼은 지금 값의 칸만 고친다. 이어서 누르거나 취소할 수 있게 저장은 따로 한다.
  const fill = (value) => {
    if (value === null) return;
    count.value = String(value);
    error.textContent = '';
    show();
  };
  const spend = (by) => {
    const have = readCount();
    fill(have === null ? null : Math.max(0, have - by));
  };
  // 그 게임에서 한 번에 쓰는 양
  quick.append(...(kind?.spends ?? [10, 20, 40, 60]).map((by) => button('', `−${by}`, () => spend(by), { label: tr(`지금 값에서 ${by} 빼기`,
    `Subtract ${by} from the current value`) })),
    button('', tr('0으로', 'Zero'), () => fill(0), { label: tr('지금 값을 0으로', 'Set the current value to 0') }),
    button('', tr('가득', 'Full'), () => fill(readMax()), { label: tr('지금 값을 최대로', 'Set the current value to the maximum') }));
  quick.style.gridTemplateColumns = `repeat(${quick.childElementCount}, minmax(0, 1fr))`;
  const when = (rest) => {
    const at = new Date(now() + rest + 9 * HOUR);
    return `${dateText(at)} ${String(at.getUTCHours()).padStart(2, '0')}:${String(at.getUTCMinutes()).padStart(2, '0')}`;
  };
  const show = () => {
    const [value, top, each] = [number(count), number(max), parsePace(pace.value)];
    const known = value !== null && Boolean(top && each), tick = (each ?? 0) * 1000;
    // 쓴 만큼 줄었을 뿐이면 차던 1을 이어서 센다 (dobongque_core의 Stamina::following과 같은 규칙).
    const passed = known && stamina && each === stamina.seconds && !isFull(stamina) && value <= staminaNow(stamina)
      ? (tick - (Date.parse(stamina.fullAt) - now()) % tick) % tick : 0;
    const until = (count) => (count - value) * tick - passed;
    hint.textContent = !known ? tr('분:초로 적어요. 7:12는 7분 12초예요.', 'Use minutes:seconds. 7:12 is 7 min 12 sec.')
      : value >= top ? tr('가득 찼어요', "It's full") : tr(`${when(until(top))}에 가득 차요 · ${remaining(until(top), true)} 뒤`,
        `Full at ${when(until(top))} · in ${remaining(until(top), true)}`);
    const wanted = number(goal);
    arrival.textContent = !goal.value.trim() ? tr('모으려는 값을 적으면 언제 차는지 보여 드려요.', "Enter a target to see when you'll reach it.")
      : wanted === null ? tr('목표치를 숫자로 입력하세요.', 'Enter the target as a number.')
        : !known ? tr('지금 값과 최대, 차는 시간을 먼저 적어 주세요.', 'Fill in current, maximum and time per point first.')
          : value >= wanted ? tr(`이미 ${wanted}만큼 있어요.`, `You already have ${wanted}.`)
            : wanted > top ? tr('최대보다 큰 값은 저절로 차지 않아요.', 'It never refills past the maximum.')
              : tr(`${when(until(wanted))} · ${remaining(until(wanted), true)} 뒤`, `${when(until(wanted))} · in ${remaining(until(wanted), true)}`);
  };
  form.addEventListener('input', () => { error.textContent = ''; show(); });
  const path = `/api/games/${encodeURIComponent(game.id)}/stamina`;
  if (stamina) {
    actions.append(button('danger', tr('그만 보기',
      'Stop tracking'), () => submitSheet(actions, error, path, undefined, 'DELETE')), el('span', 'spacer'));
  }
  actions.append(button('secondary', tr('취소', 'Cancel'), closeSheet), el('button', 'primary', tr('저장', 'Save')));
  form.noValidate = true;
  form.append(el('p', 'hint', tr('게임에서 지금 보이는 값을 적으면 가득 찰 때 PC 위젯과 휴대폰 알림으로 알려 드려요.',
    "Enter the value you see in the game and we'll let you know on the PC widget and your phone when it's full.")), line, quick, hint,
    field(tr('목표치 (저장하지 않아요)', 'Target (not saved)'), target), error, actions);
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    // 앞의 칸부터 보고 잘못 적은 칸에서 멈춘다.
    const value = readCount(), top = value !== null && readMax(), each = top && readPace();
    if (each) await submitSheet(actions, error, path, { count: value, max: top, seconds: each });
  });
  show();
  openSheet(`${game.name} · ${staminaLabel(game)}`, form);
}

// 횟수 바로 고르기: 목표가 크지 않으면 숫자를 늘어놓고, 크면 직접 적는다.
function openCounts(id) {
  const task = findTask(id);
  if (!task) return;
  const pick = (count) => { closeSheet(); change(id, count); };
  if (task.target <= 20) {
    const grid = el('div', 'counts');
    for (let count = 0; count <= task.target; count++) {
      const chip = button('', String(count), () => pick(count), { label: tr(`${count}회`, `${count}×`) });
      chip.setAttribute('aria-pressed', String(count === task.count));
      grid.append(chip);
    }
    openSheet(tr(`${task.name} · 몇 번 했나요?`, `${task.name} · how many times?`), grid);
    return;
  }
  const form = el('form', 'fields');
  const input = numberInput(task.count);
  input.autofocus = true;
  const line = el('div', 'amount-line');
  line.append(input, el('span', '', tr(`/ ${task.target}회`, `/ ${task.target}`)));
  const save = el('button', 'primary', tr('저장', 'Save'));
  form.append(line, save);
  form.addEventListener('submit', (event) => { event.preventDefault(); pick(Number.parseInt(input.value, 10) || 0); });
  openSheet(tr(`${task.name} · 몇 번 했나요?`, `${task.name} · how many times?`), form);
  input.select();
}

function numberInput(value) {
  const input = el('input', 'amount');
  input.inputMode = 'numeric';
  input.maxLength = 3;
  input.autocomplete = 'off';
  input.value = String(value);
  return input;
}

// ───── 숙제 추가와 수정 ─────

const KINDS = [['Daily', tr('일일', 'Daily'), tr('하루에', 'a day')], ['Weekly', tr('주간', 'Weekly'), tr('한 주에', 'a week')],
  ['Biweekly', tr('격주', 'Biweekly'), tr('두 주에', 'every two weeks')], ['Monthly', tr('월간', 'Monthly'), tr('한 달에', 'a month')],
  ['Season', tr('시즌', 'Season'), tr('기간 안에', 'within the period')]];
const kindLabel = (task) => KINDS.find(([kind]) => kind === task.kind)[1];

// "주간 보스 3회"처럼 끝에 적은 횟수를 나눈다 (dobongque_core의 split_target과 같은 규칙).
function splitTarget(text) {
  const name = text.trim();
  const match = /^(.*\S)\s+(?:([0-9]{1,3})\s*회|[x×]([0-9]{1,3}))$/i.exec(name);
  const target = match ? Number(match[2] || match[3]) : 1;
  return target < 2 ? { name, target: 1 } : { name: match[1], target };
}

function field(label, ...inputs) {
  const node = el(inputs.length === 1 && /^(INPUT|TEXTAREA)$/.test(inputs[0].tagName) ? 'label' : 'div', 'field');
  node.append(el('span', 'label', label), ...inputs);
  return node;
}

// 여럿 중 하나를 고르는 칸들. items는 { content, label, checked, pick } 목록이다.
function choices(className, label, items) {
  const group = el('div', className);
  group.setAttribute('role', 'radiogroup');
  group.setAttribute('aria-label', label);
  group.append(...items.map((item) => {
    const option = el('label'), radio = el('input');
    radio.type = 'radio';
    radio.name = className;
    radio.checked = item.checked;
    radio.setAttribute('aria-label', item.label);
    radio.addEventListener('change', item.pick);
    option.append(radio, item.content);
    return option;
  }));
  return group;
}

// 창의 버튼으로 서버에 보낸다. 보내는 동안 두 번 눌리지 않게 잠그고, 실패하면 입력한 내용을 그대로 둔 채 이유를 보여 준다.
async function locked(actions, error, work) {
  if (actions.hasAttribute('aria-busy')) return null;
  actions.setAttribute('aria-busy', 'true');
  const buttons = [...actions.querySelectorAll('button:enabled')];
  buttons.forEach((node) => { node.disabled = true; });
  error.textContent = '';
  try {
    return await work();
  } catch (failure) {
    if (failure instanceof ChangedSession) return null;
    if (failure instanceof Unauthorized) showLogin();
    else {
      error.textContent = failure.message;
      error.scrollIntoView({ block: 'nearest' });
      if (failure instanceof Conflict) load('/api/state').catch(report);
    }
    return null;
  } finally {
    actions.removeAttribute('aria-busy');
    buttons.forEach((node) => { node.disabled = false; });
  }
}

const submitSheet = (actions, error, path, data, method) => locked(actions, error, async () => {
  const edit = method === 'PATCH' || method === 'DELETE' || path.endsWith('/stamina');
  const next = await load(path, data, method, edit ? actions.closest('.sheet-body').dataset.revision : undefined);
  if (actions.isConnected) closeSheet();
  return next;
});

function errorLine() {
  const error = el('p', 'error');
  error.setAttribute('role', 'alert');
  return error;
}

// 이름 끝에 적은 "3회"를 따르는 횟수 칸. 횟수를 직접 고르면(chosen) 이름은 적은 그대로 쓴다.
function amountPicker(name, target, chosen, kind) {
  const amount = numberInput(target);
  amount.setAttribute('aria-label', tr('횟수', 'Count'));
  const hint = el('span', 'hint');
  const fit = () => { amount.style.width = `${Math.max(1, amount.value.length) + 0.4}ch`; };
  const show = () => {
    fit();
    const [,, period] = KINDS.find(([value]) => value === kind());
    hint.textContent = tr(`${period} ${target}번 하면 완료`, `Done after ${target}× ${period}`);
  };
  amount.addEventListener('input', fit);
  const setTarget = (value) => {
    target = Math.max(1, Math.min(999, value || 1));
    amount.value = String(target);
    show();
  };
  const choose = (value) => { chosen = true; setTarget(value); };
  const typed = () => Number.parseInt(amount.value, 10);
  amount.addEventListener('focus', () => amount.select());
  amount.addEventListener('change', () => choose(typed()));
  name.addEventListener('input', () => { if (!chosen) setTarget(splitTarget(name.value).target); });
  const stepper = el('span', 'stepper started');
  const middle = el('label', 'value');
  middle.append(amount, el('span', '', tr('회', '×')));
  stepper.append(button('step', '−', () => choose(typed() - 1), { label: tr('횟수 줄이기', 'Decrease count') }), middle,
    button('step', '+', () => choose((typed() || 0) + 1), { label: tr('횟수 늘리기', 'Increase count') }));
  const line = el('div', 'amount-line');
  line.append(stepper, hint);
  const read = () => {
    if (typed() !== target) choose(typed()); // 숫자를 적다가 바로 저장한 경우
    return { name: chosen ? name.value.trim() : splitTarget(name.value).name, target };
  };
  return { line, show, read };
}

const kindPicker = (kinds, kind, pick) => choices('segments', tr('주기', 'Repeats'), kinds.map(([value, label]) => ({
  content: el('span', '', label), label, checked: value === kind, pick: () => pick(value),
})));

function textInput(value, maxLength, placeholder = '') {
  const input = el('input');
  input.maxLength = maxLength;
  input.autocomplete = 'off';
  input.placeholder = placeholder;
  input.value = value ?? '';
  return input;
}

// 서버가 준 시각은 한국 시각 문자열이라 앞 10자가 그대로 날짜다.
function dateInput(time) {
  const input = el('input');
  input.type = 'date';
  input.max = '9999-12-31'; // 없으면 크롬이 연도를 여섯 자리까지 받는다
  input.value = time?.slice(0, 10) ?? '';
  return input;
}

function timeInput(time) {
  const input = el('input');
  input.type = 'time';
  input.value = time ?? '';
  return input;
}

function switchLine(text, on) {
  const box = el('input'), line = el('label', 'switch');
  box.type = 'checkbox';
  box.checked = on;
  line.append(box, el('span', '', text));
  return { box, line };
}

const optionalSwitch = (on) => switchLine(tr('부가 숙제 (진행률과 알림에서 제외)', 'Optional task (not in progress or alerts)'), on);

// 시즌 숙제가 시작하고 끝나는 날과 시각. 시각을 비우면 언제가 되는지 아래에 적는다. 게임을 바꾸면 show를 다시 부른다.
function periodPicker(resetTime, startLabel, { startDate, startTime, endDate, endTime }) {
  const start = dateInput(startDate), from = timeInput(startTime), end = dateInput(endDate), to = timeInput(endTime);
  const line = el('div', 'period'), weeks = el('div', 'weeks'), hint = el('p', 'hint');
  // 대부분의 이벤트는 몇 주짜리라서, 종료일을 시작일(없으면 오늘)부터 세어 채우는 버튼을 둔다.
  for (const count of [1, 2, 3]) {
    weeks.append(button('chip', tr(`+${count}주`, `+${count} wk`), () => {
      end.value = dayText((start.value ? Date.parse(start.value) / DAY : dayOf(now())) + 7 * count);
      end.dispatchEvent(new Event('input', { bubbles: true })); // 적은 것과 똑같이 오류 안내를 지운다
    }, { label: tr(`종료일을 시작일부터 ${count}주 뒤로`, `Set the end date ${count} weeks after the start date`) }));
  }
  const show = () => {
    hint.textContent = to.value ? (from.value ? '' : tr(`시작 시각을 비우면 게임 설정대로 ${resetTime()}에 시작해요.`,
      `Without a start time, it starts at the game's reset time, ${resetTime()}.`))
      : from.value ? tr(`종료 시각을 비우면 시작 시각과 같은 ${from.value}에 끝나요.`, `Without an end time, it ends at the start time, ${from.value}.`)
        : tr(`시각을 비우면 게임 설정대로 ${resetTime()}에 시작하고 끝나요.`, `Without times, it starts and ends at the game's reset time, ${resetTime()}.`);
  };
  for (const input of [from, to]) input.addEventListener('input', show);
  show();
  line.append(field(startLabel, start), field(tr('시작 시각', 'Start time'), from), field(tr('종료일', 'End date'), end), field(tr('종료 시각',
    'End time'), to), weeks, hint);
  const read = () => ({ startDate: start.value || null, resetTimeOverride: from.value || null,
    endDate: end.value || null, endTimeOverride: to.value || null });
  return { line, start, end, show, read };
}

// 숙제만의 주간 요일과 월간 날짜, 입장 마감. 주기에 맞는 것만 보이고, 보이는 것만 보낸다.
function resetPicker(task) {
  let weekday = task?.resetWeekday ?? null;
  const day = textInput(task?.resetDay, 2, '1');
  day.inputMode = 'numeric';
  day.setAttribute('aria-label', tr('초기화 날짜', 'Reset date'));
  const week = field(tr('초기화 요일', 'Reset day'), weekdayPicker(weekday, (value) => { weekday = value; }, true));
  const hint = el('span', 'hint'), month = field(tr('초기화 날짜 (비우면 1일)', 'Reset date (blank = the 1st)'), day, hint);
  const cutoff = textInput(task?.cutoffMinutes, 3, tr('예: 20', 'e.g. 20'));
  cutoff.inputMode = 'numeric';
  const close = field(tr('입장 마감 (초기화 몇 분 전, 선택)', 'Entry closes (minutes before the reset, optional)'), cutoff);
  // 숫자가 아니면 0을 보내 서버의 설명을 보인다.
  const number = (input) => (input.value.trim() ? Number(/^\d+$/.test(input.value.trim()) && input.value) : null);
  const explain = () => {
    hint.textContent = number(day) > 28 && number(day) < 32 ? tr('그 날짜가 없는 달은 말일에 초기화돼요.', 'Months without that date reset on their last day.')
      : tr('1일부터 31일까지 적어요.', 'Enter a date from 1 to 31.');
  };
  day.addEventListener('input', explain);
  explain();
  const show = (kind) => {
    week.hidden = kind !== 'Weekly';
    month.hidden = kind !== 'Monthly';
    close.hidden = kind === 'Season';
  };
  const read = (kind) => ({ ...(kind === 'Weekly' ? { resetWeekday: weekday } : kind === 'Monthly' ? { resetDay: number(day) } : {}),
    ...(kind === 'Season' ? {} : { cutoffMinutes: number(cutoff) }) });
  return { fields: [week, month], close, show, read };
}

// "05:00"을 그날 0시부터의 밀리초로
const clockMs = (time) => { const [hours, minutes] = time.split(':').map(Number); return hours * HOUR + minutes * 60000; };
// 한국 시각을 UTC처럼 다룬 밀리초(날수 × DAY + 그날의 시각)를 "1월 4일 (월) 05:00"으로
const momentText = (wall) => {
  const date = new Date(wall);
  return `${dateText(date)} (${WEEKDAYS[date.getUTCDay()]}) ${date.toISOString().slice(11, 16)}`;
};

// 창에 적은 대로 저장하면 다음에 언제 초기화되는지 (dobongque_core의 clock::next_reset과 같은 규칙). wall은 지금의 한국 시각이다.
function nextReset(game, { kind, resetTimeOverride, resetWeekday, resetDay, biweeklyAnchor }, wall) {
  const time = clockMs(resetTimeOverride || (kind === 'Monthly' && game.monthlyResetTime) || game.resetTime);
  const today = Math.floor(wall / DAY), coming = today * DAY + time > wall ? today : today + 1; // 정각은 새 주기에 속한다
  const skip = (days, cycle) => coming + (((days % cycle) + cycle) % cycle);
  if (kind === 'Weekly') return skip(DAYS.indexOf(resetWeekday ?? game.weeklyResetDay) - weekdayOf(coming), 7) * DAY + time;
  if (kind === 'Biweekly') {
    const anchor = biweeklyAnchor || game.biweeklyAnchor?.slice(0, 10);
    // 기준일이 없으면 2001년 첫 주의 주간 초기화 요일부터 센다. 2001년 1월 1일은 월요일이다.
    const from = anchor ? Date.parse(anchor) / DAY : firstOf(2001, 0) + (DAYS.indexOf(game.weeklyResetDay) + 6) % 7;
    return skip(from - coming, 14) * DAY + time;
  }
  if (kind !== 'Monthly') return coming * DAY + time;
  const { year, month } = monthOf(dateOf(today));
  const inMonth = (at) => Math.min(firstOf(year, at) + (resetDay ?? 1), firstOf(year, at + 1)) - 1; // 그 날짜가 없는 달은 말일
  const first = inMonth(month) * DAY + time;
  return first > wall ? first : inMonth(month + 1) * DAY + time;
}

// 숙제 창에 적은 대로면 언제 초기화되고 마감되는지, 시즌이면 언제 시작하고 끝나는지. 아직 맞지 않게 적었으면 비운다.
function previewText(game, task) {
  const wall = now() + 9 * HOUR;
  if (task.kind !== 'Season') {
    const { resetDay, cutoffMinutes } = task;
    if (resetDay != null && !(resetDay >= 1 && resetDay <= 31)) return '';
    const next = nextReset(game, task, wall), lines = [tr(`다음 초기화 ${momentText(next)} · ${remaining(next - wall, true)} 뒤`,
      `Next reset ${momentText(next)} · in ${remaining(next - wall, true)}`)];
    if (cutoffMinutes >= 1 && cutoffMinutes <= 720) {
      const close = next - cutoffMinutes * 60000;
      lines.push(close > wall ? tr(`입장 마감 ${momentText(close)} · ${remaining(close - wall, true)} 뒤`,
        `Entry closes ${momentText(close)} · in ${remaining(close - wall, true)}`)
        : tr(`입장 마감 ${momentText(close)} · 이미 지남`, `Entry closed ${momentText(close)}`));
    }
    return lines.join('\n');
  }
  const from = task.resetTimeOverride || game.resetTime;
  const at = (date, time) => (date ? Date.parse(date) + clockMs(time) : null);
  const start = at(task.startDate, from), end = at(task.endDate, task.endTimeOverride || from);
  if (start === null && end === null) return tr('기간을 비워 두면 달력에는 표시되지 않고, 체크는 직접 풀 때까지 유지돼요.',
    "Without dates it won't show on the calendar, and it stays checked until you uncheck it.");
  if (end === null) return tr(`${momentText(start)} 시작 · 종료일 없음`, `Starts ${momentText(start)} · no end date`);
  if (start === null) return tr(`${momentText(end)} 종료`, `Ends ${momentText(end)}`);
  if (end <= start) return '';
  // 하루가 넘으면 시간은 적지 않고, 같은 날 끝나면 날짜를 되풀이하지 않는다 (위젯의 TaskForm::preview와 같은 말).
  const days = Math.floor((end - start) / DAY), rest = (end - start) % DAY, rounded = days + (rest >= DAY / 2 ? 1 : 0);
  const long = days === 0 ? tr(`${remaining(end - start, true)} 동안`, remaining(end - start, true))
    : rest === 0 ? tr(`${days}일간`, `${days}d`) : tr(`약 ${rounded}일간`, `about ${rounded}d`);
  const until = task.startDate === task.endDate ? momentText(end).slice(-5) : momentText(end);
  return tr(`${momentText(start)} 시작 → ${until} 종료 (${long})`, `${momentText(start)} → ${until} (${long})`);
}

// 숙제를 추가하거나 고친다. event면 달력에서 추가하는 일정이므로 게임을 고르게 하고 주기는 시즌으로 둔다.
function openTaskForm(game, task, event = false) {
  const title = () => (task ? tr('숙제 수정', 'Edit task') : event ? tr(`${game.name} · 일정 추가`, `${game.name} · add event`) : tr(`${game.name} · 숙제 추가`,
    `${game.name} · add task`));
  let kind = task?.kind ?? (event ? 'Season' : 'Daily');

  const form = el('form', 'fields');
  const name = textInput(task?.name, 60, event ? tr('예: 겨울 이벤트 미션 10회', 'e.g. Winter event missions x10') : tr('예: 주간 보스 3회', 'e.g. Weekly boss x3'));
  name.autofocus = !task;

  const picker = event && choices('games', tr('게임', 'Game'), shownGames().map((item) => ({
    content: art(item), label: item.name, checked: item === game,
    pick: () => { game = item; $('sheetTitle').textContent = title(); period.show(); },
  })));
  const kinds = !event && kindPicker(KINDS, kind, (value) => { kind = value; show(); });
  const anchor = dateInput(task?.biweeklyAnchor);
  const anchorField = field(tr('격주 기준일 (비우면 게임 설정)', 'Biweekly reference date (blank = game setting)'), anchor);
  const amount = amountPicker(name, task?.target ?? 1, Boolean(task), () => kind);
  const time = timeInput(task?.resetTimeOverride), timeField = field(tr('초기화 시각 (비우면 게임 설정)', 'Reset time (blank = game setting)'), time);
  const reset = resetPicker(task), preview = el('p', 'hint preview');
  const period = periodPicker(() => game.resetTime, tr('시작일', 'Start date'), { startDate: task?.startsAt, startTime: task?.resetTimeOverride,
    endDate: task?.endsAt, endTime: task?.endTimeOverride });
  const { start } = period;
  if (event && picked !== null) start.value = dayText(picked); // 달력에서 고른 날부터
  const url = el('input');
  url.type = 'url';
  url.placeholder = 'https://…';
  url.value = task?.url ?? '';
  const source = field(tr('공지 주소 (선택)', 'Notice link (optional)'), url);
  // 전에 노트에 적은 유튜브 주소는 영상 링크 칸으로 옮겨 보인다. 저장하면 그대로 나뉜다.
  const written = task?.video ? task : splitVideo(task?.note);
  const video = el('input'), videoLink = el('div', 'note-links');
  video.type = 'url';
  video.placeholder = tr('예: 유튜브 주소', 'e.g. a YouTube link');
  video.value = written.video;
  const note = el('textarea'), links = el('div', 'note-links');
  note.maxLength = 1000;
  note.rows = 3;
  note.placeholder = tr('예: 공략 메모', 'e.g. strategy notes');
  note.value = written.note ?? '';
  const showVideo = () => {
    const address = video.value.trim();
    videoLink.replaceChildren(...linkButtons(hostOf(address) ? [{ url: address, youtube: isYoutube(address) }] : [], 'link'));
  };
  const showLinks = () => links.replaceChildren(...linkButtons(noteLinks(note.value), 'link'));
  video.addEventListener('input', showVideo);
  note.addEventListener('input', showLinks);
  showVideo();
  showLinks();

  const optional = optionalSwitch(task?.optional ?? false);

  const error = errorLine(), actions = el('div', 'actions');
  const submit = (...request) => submitSheet(actions, error, ...request);
  const save = el('button', 'primary', task ? tr('저장', 'Save') : tr('추가', 'Add'));

  // 주기와 시각, 기간으로 정해지는 것. 미리보기와 저장이 같은 값을 쓴다.
  const schedule = () => ({ kind, resetTimeOverride: time.value || null, ...reset.read(kind),
    ...(kind === 'Biweekly' ? { biweeklyAnchor: anchor.value || null } : kind === 'Season' ? period.read() : {}) });
  const foresee = () => { preview.textContent = previewText(game, schedule()); };

  function show() {
    amount.show();
    period.line.hidden = source.hidden = kind !== 'Season';
    timeField.hidden = kind === 'Season';
    reset.show(kind);
    anchorField.hidden = kind !== 'Biweekly';
    foresee();
  }

  if (task) {
    // 확인을 묻지 않는 대신 되돌릴 수 있다.
    actions.append(button('danger', tr('삭제', 'Delete'), async () => {
      const next = await submit(`/api/tasks/${encodeURIComponent(task.id)}`, undefined, 'DELETE');
      if (next) offerRestore(tr(`'${task.name}' 삭제함`, `Deleted '${task.name}'`), next.removed);
    }), el('span', 'spacer'));
  }
  actions.append(button('secondary', tr('취소', 'Cancel'), closeSheet), save);

  form.noValidate = true; // 잘못된 주소도 서버의 한국어 설명으로 알려 준다
  form.addEventListener('input', () => { error.textContent = ''; foresee(); });
  form.addEventListener('change', foresee); // 고르는 칸은 값을 바꾼 뒤에 이것이 온다
  form.addEventListener('submit', async (submission) => {
    submission.preventDefault();
    const named = amount.read();
    if (!named.name) {
      error.textContent = tr('이름을 입력하세요.', 'Enter a name.');
      name.focus();
      return;
    }
    const body = { ...named, ...schedule(), optional: optional.box.checked, video: video.value.trim() || null, note: note.value.trim() || null };
    if (kind === 'Season') body.sourceUrl = url.value.trim() || null;
    const saved = task ? await submit(`/api/tasks/${encodeURIComponent(task.id)}`, body, 'PATCH')
      : await submit(`/api/games/${encodeURIComponent(game.id)}/tasks`, body);
    // 추가한 일정이 바로 보이게 다른 게임만 보고 있었으면 풀고, 다른 달에 시작하면 그 달을 보여 준다.
    if (saved && event && onlyGame() && calendarGame !== game.id) filterCalendar(null);
    if (saved && event && start.value && picked === null) showMonth(Date.parse(start.value) / DAY);
  });
  form.append(...[picker && field(tr('게임', 'Game'), picker), field(tr('이름', 'Name'), name), kinds && field(tr('주기', 'Repeats'), kinds), field(tr('횟수',
    'Count'), amount.line),
    ...reset.fields, timeField, anchorField, reset.close, period.line, preview, source, field(tr('영상 링크 (선택)', 'Video link (optional)'), video), videoLink, field(tr('노트 (선택)',
      'Notes (optional)'), note), links, optional.line, error, actions].filter(Boolean));
  show();
  openSheet(title(), form);
}

// ───── 템플릿에서 게임과 숙제 추가 ─────

let templates = null;        // 모든 계정이 함께 쓰는 게임 목록
let templatesVersion = null; // 그것을 받을 때 상태에 적혀 있던 버전

// 바뀌었을 때만 다시 받는다. 실패했거나 그 사이 로그아웃했으면 null.
async function loadTemplates() {
  const mine = session, version = state.templates;
  try {
    if (!templates || templatesVersion !== version) {
      const next = await api('/api/presets');
      if (mine !== session) return null;
      [templates, templatesVersion] = [next, version];
    }
    return state ? templates : null;
  } catch (error) {
    if (mine === session) report(error);
    return null;
  }
}

// 목록을 보여 주고, 템플릿이 바뀌면 보던 자리에서 다시 만든다.
async function openList(title, content, again = false) {
  const list = await loadTemplates();
  if (!list || (again && !shows(title))) return; // 받는 사이 다른 창으로 옮겨 갔다
  const scroll = again ? $('sheet').scrollTop : 0;
  openSheet(title, ...content(list));
  $('sheet').scrollTop = scroll;
  refreshSheet = () => openList(title, content, true);
}

const shows = (title) => $('sheet').open && $('sheetTitle')?.textContent === title;

const shortDay = (time) => time.slice(5, 10).split('-').map(Number).join('/');
const clockText = (time) => `${dateText(dateOf(dayOf(Date.parse(time))))} ${time.slice(11, 16)}`;

// 템플릿에서 기간이 있는 것은 모두 이벤트다. 주기 대신 끝나는 날을 적는다.
const taskDetail = (task) => [
  `${task.endDate ? tr('이벤트', 'Event') : kindLabel(task)}${task.target > 1 ? tr(` ${task.target}회`, ` ${task.target}×`) : ''}`,
  task.endDate ? tr(`${shortDay(task.endDate)}까지`, `until ${shortDay(task.endDate)}`) : '',
  task.kind === 'Weekly' && task.resetWeekday ? weekdayLabel(task.resetWeekday) : '',
  task.kind === 'Monthly' && task.resetDay ? tr(`${task.resetDay}일`, `day ${task.resetDay}`) : '',
  task.isOptional ? tr('부가', 'optional') : '', (!task.endDate && task.resetTimeOverride) || ''].filter(Boolean).join(' · ');

function templateRow(template, detail, action, open = true) {
  const row = button('item template', undefined, action), body = el('span', 'body');
  body.append(el('span', 'name', template.name), el('span', 'detail', detail));
  row.append(art({ name: template.name, presetId: template.id }), body, el('span', 'chev', open ? '›' : ''));
  row.disabled = !open;
  return row;
}

const gameOf = (template) => state.games.find((game) => game.presetId === template.id);
const offers = (template) => [...template.tasks, ...(template.events ?? [])];
// 이미 추가한 게임이면 빠진 숙제만 고를 수 있다.
const missing = (template) => {
  const game = gameOf(template);
  // 템플릿에서 이름을 바꾼 숙제는 전의 이름으로 가져갔어도 같은 것으로 본다.
  const names = (task) => [task.name, ...(task.formerNames ?? [])];
  // 이벤트의 다음 회차는 이름이 같아도 키가 다르므로, 이름은 키 없이 직접 적은 것만 본다.
  const same = (task) => ({ name, key }) => (task.sourceKey && key ? key === task.sourceKey : names(task).includes(name));
  return offers(template).filter((task) => !game?.tasks.some(same(task)));
};

// 새로 고를 수 있는 게임을 먼저, 더 가져올 것이 없는 게임을 맨 아래에 둔다 (위젯의 PresetForm과 같은 순서).
const templateRank = (template) => (!gameOf(template) ? 0 : missing(template).length > 0 ? 1 : 2);

const openTemplates = () => openList(tr('게임 추가', 'Add game'), (list) => [
  ...[...list].sort((a, b) => templateRank(a) - templateRank(b)).map((template) => {
    const rest = missing(template).length, game = gameOf(template), known = game?.paused ? tr('보관 중', 'Paused') : tr('추가됨', 'Added');
    const detail = !game ? tr(`숙제 ${rest}개`, `Tasks: ${rest}`) : rest > 0 ? tr(`${known} · 빠진 숙제 ${rest}개`,
      `${known} · ${rest} tasks not added`) : known;
    return templateRow(template, detail, () => openTemplate(template), rest > 0);
  }),
  el('hr'), button('item', tr('목록에 없는 게임 직접 입력', 'Add a game not listed'), () => openGameForm()),
  ...(state.admin ? [button('item', tr('템플릿 고치기', 'Edit templates'), openTemplateAdmin)] : []),
  menuItem(tr('닫기', 'Close'), null, 'item dim')]);

// 템플릿의 게임 하나에서 가져올 숙제를 고른다. 새 게임이면 모두, 이미 있는 게임이면 새로 더해진 것만 골라 둔다.
function openTemplate(template, back = openTemplates) {
  const game = gameOf(template), form = el('form', 'fields');
  const picks = missing(template).map((task) => {
    const box = el('input'), line = el('label', 'switch pick');
    box.type = 'checkbox';
    box.checked = !game || game.newTasks.includes(task.name);
    line.append(box, el('span', 'name', task.name), el('span', 'detail', taskDetail(task)));
    return { box, line, name: task.name };
  });
  const chosen = () => picks.filter(({ box }) => box.checked).map(({ name }) => name);
  const error = errorLine(), actions = el('div', 'actions'), save = el('button', 'primary');
  const all = button('link', undefined, () => {
    const on = chosen().length < picks.length;
    picks.forEach(({ box }) => { box.checked = on; });
    show();
  });
  function show() {
    const count = chosen().length;
    save.textContent = tr(`숙제 ${count}개 추가`, `Add tasks (${count})`);
    save.disabled = count === 0;
    all.textContent = count < picks.length ? tr('모두 선택', 'Select all') : tr('모두 해제', 'Uncheck all');
  }
  form.addEventListener('change', show);
  actions.append(button('secondary', back === closeSheet ? tr('취소', 'Cancel') : tr('뒤로', 'Back'), back), save);
  const list = el('div', 'picks');
  list.append(all, ...picks.map(({ line }) => line));
  form.append(...(template.note ? [el('p', 'hint', template.note)] : []), list, error, actions);
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    const tasks = chosen();
    if (!await submitSheet(actions, error, `/api/presets/${encodeURIComponent(template.id)}`, { tasks })) return;
    // 보관해 둔 게임이면 서버가 숙제를 더하면서 꺼낸다.
    showAdded(gameOf(template), tr(`숙제 ${tasks.length}개 추가함`, `Added tasks (${tasks.length})`));
  });
  show();
  openSheet(template.name, form);
}

function showAdded(game, message) {
  if (!game) return; // 그 사이 다른 기기에서 지웠다
  show(game);
  toast(`${game.name} · ${message}`);
}

const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const weekdayLabel = (value) => tr(`${WEEKDAYS[DAYS.indexOf(value)]}요일`, value);

// follows면 맨 앞에 게임 설정을 따르는 칸(null)을 둔다.
const weekdayPicker = (weekday, pick, follows = false) => choices('segments weekdays', tr('주간 초기화 요일', 'Weekly reset day'), [
  ...(follows ? [{ content: el('span', '', tr('기본', 'Auto')), label: tr('게임 설정의 요일', 'Day in the game settings'), checked: weekday === null,
    pick: () => pick(null) }] : []),
  ...[...DAYS.slice(1), DAYS[0]].map((value) => ({ content: el('span', '', WEEKDAYS[DAYS.indexOf(value)]), label: weekdayLabel(value),
    checked: value === weekday, pick: () => pick(value) }))]);

function openGameForm(game = null) {
  const form = el('form', 'fields'), name = textInput(game?.name, 60), time = timeInput(game?.resetTime ?? '05:00');
  const monthly = timeInput(game?.monthlyResetTime), anchor = dateInput(game?.biweeklyAnchor);
  let weekday = game?.weeklyResetDay ?? 'Monday';
  name.autofocus = !game;
  const error = errorLine(), actions = el('div', 'actions');
  actions.append(game ? button('secondary', tr('취소', 'Cancel'), closeSheet) : button('secondary', tr('뒤로', 'Back'), openTemplates),
    el('button', 'primary', game ? tr('저장', 'Save') : tr('추가', 'Add')));
  const picker = iconPicker(() => ({ ...game, name: name.value }), error);
  name.addEventListener('input', () => { if (!picker.read()) picker.show(); }); // 첫 글자가 바뀐다
  form.append(field(tr('게임 이름', 'Game name'), name), field(tr('아이콘 (선택)', 'Icon (optional)'), picker.line), field(tr('일일 초기화 시각',
    'Daily reset time'), time),
    field(tr('주간 초기화 요일', 'Weekly reset day'), weekdayPicker(weekday, (value) => { weekday = value; })),
    field(tr('월간 초기화 시각 (비우면 일일과 같음)', 'Monthly reset time (blank = same as daily)'), monthly), field(tr('격주 기준일 (선택)',
      'Biweekly reference date (optional)'), anchor), error, actions);
  form.noValidate = true;
  form.addEventListener('input', () => { error.textContent = ''; });
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    const text = name.value.trim();
    if (!text || !time.value) {
      error.textContent = text ? tr('초기화 시각을 입력하세요.', 'Enter the reset time.') : tr('이름을 입력하세요.', 'Enter a name.');
      (text ? time : name).focus();
      return;
    }
    const data = { name: text, resetTime: time.value, weeklyResetDay: weekday, icon: picker.read(),
      monthlyResetTime: monthly.value || null, biweeklyAnchor: anchor.value || null };
    if (game) {
      if (await submitSheet(actions, error, `/api/games/${encodeURIComponent(game.id)}`, data, 'PATCH')) toast(tr('게임 설정을 저장했어요',
        'Game settings saved'));
    } else {
      const known = new Set(state.games.map((item) => item.id));
      const next = await submitSheet(actions, error, '/api/games', data);
      if (next) showAdded(next.games.find((item) => !known.has(item.id)), tr('추가함', 'added'));
    }
  });
  openSheet(game ? tr('게임 설정', 'Game settings') : tr('게임 직접 추가', 'Add your own game'), form);
}

// 화면의 바로 위/아래 줄을 서버가 쓰는 중요 또는 부가 목록 안의 위치로 바꾼다.
function openOrder(game = null) {
  const list = el('div', 'order-list'), error = errorLine(), status = el('p', 'hint lead');
  status.setAttribute('role', 'status');
  status.textContent = game ? tr('같은 구역에서 옮길 수 있어요. 누르면 바로 저장돼요.',
    'Move tasks within a section. Changes are saved right away.') : tr('아이콘 순서를 바꿔요. 누르면 바로 저장돼요.',
    'Reorder the icons. Changes are saved right away.');
  function drawOrder() {
    const current = game && state.games.find((item) => item.id === game.id);
    if (game && !current) { closeSheet(); return; }
    const revision = state.revision;
    list.replaceChildren();
    const groups = current ? [[tr('일일 숙제', 'Daily tasks'), daily(current)], [tr('주간 · 월간 숙제',
      'Weekly · Monthly tasks'), periodic(current)], [tr('부가 숙제', 'Optional tasks'), optional(current)],
      [tr('시즌 숙제', 'Season tasks'), seasonal(current).filter((task) => !task.optional)], [tr('부가 시즌 숙제',
        'Optional season tasks'), seasonal(current).filter((task) => task.optional)]]
      : [['', state.games]];
    for (const [title, group] of groups) {
      if (!group.length) continue;
      if (title) list.append(el('h3', '', title));
      const order = current ? current.tasks.filter((t) => t.optional === group[0].optional) : state.games;
      group.forEach((item, at) => {
        const line = el('div', 'order-row');
        if (!game) line.append(art(item));
        line.append(el('span', 'name', item.paused
          ? [item.name, tr('보관 중', 'paused'), returnText(item)].filter(Boolean).join(' · ') : item.name));
        for (const step of [-1, 1]) {
          const neighbor = group[at + step];
          const move = async () => {
            const path = `/api/${game ? 'tasks' : 'games'}/${encodeURIComponent(item.id)}/move`;
            const next = await locked(list, error, () => load(path, { index: order.indexOf(neighbor) }, 'POST', revision));
            if (!next || !list.isConnected) return;
            status.textContent = tr(`${item.name} · ${group.length}개 중 ${at + step + 1}번째`, `${item.name} · ${at + step + 1} of ${group.length}`);
            drawOrder();
            const key = `move:${item.id}:${group[at + 2 * step] ? step : -step}`;
            list.querySelector(`[data-key="${CSS.escape(key)}"]`)?.focus();
          };
          const arrow = button('icon', step < 0 ? '↑' : '↓', move, {
            label: tr(`${item.name} ${step < 0 ? '위로' : '아래로'}`, `Move ${item.name} ${step < 0 ? 'up' : 'down'}`), key: `move:${item.id}:${step}`,
          });
          arrow.disabled = !neighbor;
          line.append(arrow);
        }
        list.append(line);
      });
    }
  }
  openSheet(game ? tr('숙제 순서 변경', 'Reorder tasks') : tr('게임 순서 변경', 'Reorder games'), status, list, error, menuItem(tr('닫기',
    'Close'), null, 'item dim'));
  drawOrder();
}

// 숙제와 달리 되돌릴 수 없으므로 먼저 묻는다.
function openRemoveGame(game) {
  const box = el('div', 'fields'), error = errorLine(), actions = el('div', 'actions');
  const remove = () => submitSheet(actions, error, `/api/games/${encodeURIComponent(game.id)}`, undefined, 'DELETE');
  actions.append(button('danger', tr('삭제', 'Delete'), remove), el('span', 'spacer'), button('secondary', tr('취소', 'Cancel'), closeSheet));
  box.append(el('p', 'hint', tr(`숙제 ${game.tasks.length}개와 기록이 함께 지워지고 되돌릴 수 없어요.`,
    `Its tasks (${game.tasks.length}) and progress will be deleted too. This can't be undone.`)), error, actions);
  openSheet(tr(`'${game.name}' 게임을 삭제할까요?`, `Delete '${game.name}'?`), box);
}

// ───── 템플릿 고치기 (관리자) ─────

const presetPath = (id, ...rest) => ['/api/presets', ...[id, ...rest].map(encodeURIComponent)].join('/');

// 템플릿을 고치고 새 목록을 받는다. 고친 뒤에 받지 못한 것은 기다리던 쪽에서 다시 받으므로 실패로 알리지 않는다.
const submitTemplate = (actions, error, path, data, method) => locked(actions, error, async () => {
  const next = await api(path, data, method, actions.closest('.sheet-body').dataset.templates);
  await load('/api/state').catch(() => {});
  if (!actions.isConnected) return null;
  return next ?? true;
});

const openTemplateAdmin = () => openList(tr('템플릿 고치기', 'Edit templates'), (list) => [
  el('p', 'hint lead', tr('고치면 모든 계정의 목록에 바로 보여요. 새 템플릿은 내 게임을 펼치고 ⋯ 메뉴의 "템플릿으로 올리기"로 만드세요.',
    'Changes show up for every account right away. To create a template, open one of your games and choose "Publish as template" in the ⋯ menu.')),
  ...list.map((template) => templateRow(template, tr(`숙제 ${offers(template).length}개`,
    `Tasks: ${offers(template).length}`), () => openTemplateEditor(template.id))),
  el('hr'), button('item', tr('리딤코드 수집 상태', 'Redeem code sources'), openCodeStatus), menuItem(tr('닫기', 'Close'), null, 'item dim')]);

// 서버가 리딤코드를 모으는 곳마다 마지막으로 받은 때와 실패한 까닭. 어디서 모을지는 서버의 sources.json에 적는다.
async function openCodeStatus() {
  const status = await ask('/api/codes/status'), list = status && await loadTemplates();
  if (!list) return;
  const rows = status.sources.map(({ preset, site, count, checkedAt, succeededAt, error }) => {
    const row = el('div', 'source'), head = el('div', 'head');
    const [look, result] = error ? ['tag bad', tr('실패', 'Failed')]
      : count === null ? ['tag', tr('확인 전', 'Not checked')] : ['tag good', tr(`${count}개`, `Codes: ${count}`)];
    head.append(el('span', 'name', list.find(({ id }) => id === preset)?.name ?? preset), el('span', 'detail', site), el('span', look, result));
    row.append(head);
    if (error) row.append(el('p', 'detail', `${clockText(checkedAt)} · ${fromServer(error)}`));
    if (succeededAt) row.append(el('p', 'detail', `${error ? tr('마지막 성공', 'Last success') : tr('받은 때', 'Received')} ${clockText(succeededAt)}`));
    return row;
  });
  const lead = rows.length > 0 ? tr('서버가 한 시간마다 새로 받아요. 한 곳이 실패하면 전에 받은 코드를 그대로 써요.',
    'The server refreshes these every hour. If a source fails, its previous codes are kept.')
    : tr('모으는 곳이 없어요. 서버의 데이터 폴더에 sources.json을 두고 서버를 다시 켜면 적어 둔 곳에서 한 시간마다 모아요.',
      "No sources yet. Put a sources.json in the server's data folder and restart the server to collect from the listed feeds every hour.");
  openSheet(tr('리딤코드 수집 상태', 'Redeem code sources'), el('p', 'hint lead', lead), ...rows,
    ...(rows.length > 0 ? [button('item', tr('다시 확인', 'Check again'), openCodeStatus)] : []),
    button('item dim', tr('뒤로', 'Back'), openTemplateAdmin));
}

async function openTemplateEditor(id, shown = null) {
  const template = (await loadTemplates())?.find((item) => item.id === id);
  if (!state || (shown && !shows(shown))) return;
  if (!template) {
    closeSheet();
    if (templatesVersion === state.templates) toast(tr('이 템플릿은 삭제됐어요.', 'This template was deleted.'));
    return;
  }
  const title = tr(`템플릿 · ${template.name}`, `Template · ${template.name}`), scroll = shown || shows(title) ? $('sheet').scrollTop : 0;
  const row = (task, open) => {
    const line = button('item template', undefined, () => open(template, task));
    line.append(el('span', 'body', task.name), el('span', 'detail', taskDetail(task)), el('span', 'chev', '›'));
    return line;
  };
  const events = (template.events ?? []).map((event) => row(event, openTemplateEvent));
  openSheet(title, ...template.tasks.map((task) => row(task, openTemplateTask)), el('hr'),
    ...(events.length > 0 ? [...events, el('hr')] : []),
    button('item', tr('+ 숙제 추가', '+ Add task'), () => openTemplateTask(template)),
    button('item', tr('+ 이벤트 추가', '+ Add event'), () => openTemplateEvent(template)),
    button('item', tr('이름과 초기화 시각', 'Name and reset times'), () => openTemplateSettings(template)),
    button('item', template.codes?.length ? tr(`리딤코드 ${template.codes.length}개`, `Redeem codes (${template.codes.length})`) : tr('리딤코드',
      'Redeem codes'), () => openTemplateCodes(id)),
    button('item danger', tr('템플릿 삭제', 'Delete template'), () => openConfirm(tr(`'${template.name}' 템플릿을 삭제할까요?`,
      `Delete the '${template.name}' template?`),
      tr('모든 계정의 목록에서 사라지고 되돌릴 수 없어요. 이미 가져간 게임은 그대로 남아요.', "It disappears from every account's list and can't be undone. Games already added stay."),
      [presetPath(id), undefined, 'DELETE'], () => openTemplateEditor(id), openTemplateAdmin)),
    button('item dim', tr('뒤로', 'Back'), openTemplateAdmin));
  $('sheet').scrollTop = scroll;
  refreshSheet = () => openTemplateEditor(id, title);
}

// 되돌릴 수 없는 일을 묻는다.
function openConfirm(title, text, request, back, done) {
  const box = el('div', 'fields'), error = errorLine(), actions = el('div', 'actions');
  const remove = async () => { if (await submitTemplate(actions, error, ...request)) done(); };
  actions.append(button('danger', tr('삭제', 'Delete'), remove), el('span', 'spacer'), button('secondary', tr('취소', 'Cancel'), back));
  box.append(el('p', 'hint', text), error, actions);
  openSheet(title, box);
}

function linkInput(value) {
  const input = el('input');
  input.type = 'url';
  input.placeholder = 'https://…';
  input.value = value ?? '';
  return input;
}

function noteInput(value) {
  const input = el('textarea');
  input.maxLength = 1000;
  input.rows = 3;
  input.value = value ?? '';
  return input;
}

function openTemplateTask(template, task) {
  const form = el('form', 'fields'), back = () => openTemplateEditor(template.id);
  let kind = task?.kind ?? 'Daily';
  const name = textInput(task?.name, 60, tr('예: 주간 보스 3회', 'e.g. Weekly boss x3'));
  name.autofocus = !task;
  const amount = amountPicker(name, task?.target ?? 1, Boolean(task), () => kind);
  const time = timeInput(task?.resetTimeOverride), anchor = dateInput(task?.biweeklyAnchor);
  const anchorField = field(tr('격주 기준일 (비우면 게임 설정)',
    'Biweekly reference date (blank = game setting)'), anchor), optional = optionalSwitch(task?.isOptional ?? false);
  const reset = resetPicker(task), video = linkInput(task?.video), note = noteInput(task?.note);
  const show = () => { amount.show(); reset.show(kind); anchorField.hidden = kind !== 'Biweekly'; };
  const error = errorLine(), actions = el('div', 'actions');
  if (task) {
    actions.append(button('danger', tr('삭제', 'Delete'), () => openConfirm(tr(`'${task.name}' 숙제를 템플릿에서 뺄까요?`,
      `Remove '${task.name}' from the template?`),
      tr('이미 가져간 계정의 숙제는 그대로 남아요.',
        'Accounts that already added it keep their task.'), [presetPath(template.id, 'tasks', task.id), undefined, 'DELETE'],
      () => openTemplateTask(template, task), back)), el('span', 'spacer'));
  }
  actions.append(button('secondary', tr('뒤로', 'Back'), back), el('button', 'primary', task ? tr('저장', 'Save') : tr('추가', 'Add')));
  form.append(...(task ? [el('p', 'hint', tr('영상 링크와 노트는 이미 가져간 계정에도 바뀌어요. 직접 바꿔 둔 값과 나머지 설정은 그대로예요.',
    'Changes to the video link and notes also reach accounts that already added it, except for values they edited themselves. Their other settings stay.'))] : []),
  field(tr('이름', 'Name'), name), field(tr('주기', 'Repeats'), kindPicker(KINDS, kind, (value) => { kind = value; show(); })),
    field(tr('횟수', 'Count'), amount.line), ...reset.fields, field(tr('초기화 시각 (비우면 게임 설정)',
      'Reset time (blank = game setting)'), time), anchorField, reset.close, field(tr('영상 링크 (선택)', 'Video link (optional)'), video),
    field(tr('노트 (선택)', 'Notes (optional)'), note), optional.line, error, actions);
  form.noValidate = true;
  form.addEventListener('input', () => { error.textContent = ''; });
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    const written = amount.read();
    if (!written.name) {
      error.textContent = tr('이름을 입력하세요.', 'Enter a name.');
      name.focus();
      return;
    }
    const body = { ...written, kind, optional: optional.box.checked, resetTimeOverride: time.value || null,
      biweeklyAnchor: kind === 'Biweekly' && anchor.value ? anchor.value : null, ...reset.read(kind),
      video: video.value.trim() || null, note: note.value.trim() || null };
    const saved = task ? await submitTemplate(actions, error, presetPath(template.id, 'tasks', task.id), body, 'PATCH')
      : await submitTemplate(actions, error, presetPath(template.id, 'tasks'), body);
    if (saved) back();
  });
  show();
  openSheet(task ? tr('템플릿 숙제 수정', 'Edit template task') : tr(`${template.name} · 숙제 추가`, `${template.name} · add task`), form);
}

// 기간이 있는 숙제. 끝나면 저절로 빠지고, 고치면 이미 가져간 계정의 이름과 기간도 바뀐다.
function openTemplateEvent(template, event) {
  const form = el('form', 'fields'), back = () => openTemplateEditor(template.id);
  const path = event ? presetPath(template.id, 'events', event.sourceKey) : presetPath(template.id, 'events');
  const name = textInput(event?.name, 60, tr('예: 겨울 이벤트 미션 10회', 'e.g. Winter event missions x10'));
  name.autofocus = !event;
  const amount = amountPicker(name, event?.target ?? 1, Boolean(event), () => 'Season');
  const period = periodPicker(() => template.resetTime, tr('시작일 (선택)', 'Start date (optional)'), { startDate: event?.startDate,
    startTime: event?.resetTimeOverride, endDate: event?.endDate, endTime: event?.endTimeOverride });
  const { end } = period;
  const url = linkInput(event?.sourceUrl), video = linkInput(event?.video), note = noteInput(event?.note);
  const optional = optionalSwitch(event?.isOptional ?? false), error = errorLine(), actions = el('div', 'actions');
  if (event) {
    actions.append(button('danger', tr('삭제', 'Delete'), () => openConfirm(tr(`'${event.name}' 이벤트를 템플릿에서 뺄까요?`,
      `Remove '${event.name}' from the template?`),
      tr('이미 가져간 계정의 숙제는 그대로 남아요.', 'Accounts that already added it keep their task.'), [path, undefined, 'DELETE'],
      () => openTemplateEvent(template, event), back)), el('span', 'spacer'));
  }
  actions.append(button('secondary', tr('뒤로', 'Back'), back), el('button', 'primary', event ? tr('저장', 'Save') : tr('추가', 'Add')));
  form.append(el('p', 'hint', event ? tr('이름과 기간, 주소, 노트를 고치면 이미 가져간 계정에도 바뀌어요. 직접 바꿔 둔 값은 그대로예요.',
    'Changes to the name, dates, links and notes also reach accounts that already added it, except for values they edited themselves.')
    : tr('추가하면 이 게임을 하는 모든 계정에 새 숙제로 알려요. 끝나면 저절로 빠져요.',
      "Every account with this game is told about the new task. It's removed automatically when it ends.")),
  field(tr('이름', 'Name'), name), field(tr('횟수', 'Count'), amount.line), period.line,
  field(tr('공지 주소 (선택)', 'Notice link (optional)'), url), field(tr('영상 링크 (선택)', 'Video link (optional)'), video), field(tr('노트 (선택)',
    'Notes (optional)'), note), optional.line, error, actions);
  form.noValidate = true;
  form.addEventListener('input', () => { error.textContent = ''; });
  form.addEventListener('submit', async (submission) => {
    submission.preventDefault();
    const written = amount.read();
    if (!written.name || !end.value) {
      error.textContent = written.name ? tr('종료일을 입력하세요.', 'Enter an end date.') : tr('이름을 입력하세요.', 'Enter a name.');
      (written.name ? end : name).focus();
      return;
    }
    const body = { ...written, ...period.read(), optional: optional.box.checked, sourceUrl: url.value.trim() || null,
      video: video.value.trim() || null, note: note.value.trim() || null };
    if (await submitTemplate(actions, error, path, body, event ? 'PATCH' : 'POST')) back();
  });
  amount.show();
  openSheet(event ? tr('템플릿 이벤트 수정', 'Edit template event') : tr(`${template.name} · 이벤트 추가`, `${template.name} · add event`), form);
}

// 모으는 목록에 없는 리딤코드를 적는다. 모은 것은 서버가 지우지 못하게 막으므로 버튼 대신 가져온 곳을 보인다.
async function openTemplateCodes(id) {
  const template = (await loadTemplates())?.find((item) => item.id === id), back = () => openTemplateEditor(id);
  if (!template) return;
  const form = el('form', 'fields'), code = textInput('', 64), rewards = textInput('', 300), expires = dateInput(null);
  code.autocapitalize = 'off';
  code.spellcheck = false;
  const error = errorLine(), actions = el('div', 'actions');
  actions.append(button('secondary', tr('뒤로', 'Back'), back), el('button', 'primary', tr('추가', 'Add')));
  const rows = (template.codes ?? []).map((item) => {
    const body = el('span', 'body', item.code), mark = el('span', 'detail', item.verified ? tr('확인됨', 'Verified') : tr('미확인', 'Unverified'));
    if (item.source) {
      const found = el('div', 'item template');
      body.append(el('span', 'detail', item.source));
      found.append(body, mark);
      return found;
    }
    const row = button('item template', undefined, () => openConfirm(tr(`'${item.code}' 코드를 지울까요?`,
      `Delete the code '${item.code}'?`), tr('모든 계정의 목록에서 사라져요.', "It disappears from every account's list."),
      [presetPath(id, 'codes', item.code), undefined, 'DELETE'], () => openTemplateCodes(id), () => openTemplateCodes(id)));
    row.append(body, mark, el('span', 'chev', '×'));
    return row;
  });
  form.append(el('p', 'hint', tr('공식 공지에서 확인한 코드만 적어 주세요. 추가하면 이 게임을 하는 모든 계정에 알려요.',
    'Only add codes confirmed in official notices. Every account with this game will be notified.')),
    field(tr('코드', 'Code'), code), field(tr('보상 (선택)', 'Rewards (optional)'), rewards), field(tr('쓸 수 있는 마지막 날 (선택)',
      'Last valid day (optional)'), expires), error, actions);
  form.noValidate = true;
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    const text = code.value.trim();
    if (!text) {
      error.textContent = tr('코드를 입력하세요.', 'Enter a code.');
      code.focus();
      return;
    }
    const body = { code: text, rewards: rewards.value.trim(), expires: expires.value || null };
    if (await submitTemplate(actions, error, presetPath(id, 'codes'), body)) openTemplateCodes(id);
  });
  openSheet(tr(`${template.name} · 리딤코드`, `${template.name} · redeem codes`), form, ...(rows.length > 0 ? [el('hr'), ...rows] : []));
}

function openTemplateSettings(template) {
  const form = el('form', 'fields'), back = () => openTemplateEditor(template.id);
  let weekday = template.weeklyResetDay;
  const name = textInput(template.name, 60), note = textInput(template.note, 500);
  const time = timeInput(template.resetTime), monthly = timeInput(template.monthlyResetTime), anchor = dateInput(template.biweeklyAnchor);
  const error = errorLine(), actions = el('div', 'actions');
  actions.append(button('secondary', tr('뒤로', 'Back'), back), el('button', 'primary', tr('저장', 'Save')));
  form.append(el('p', 'hint', tr('이미 가져간 게임의 설정은 바뀌지 않아요.', 'Games already added keep their settings.')), field(tr('게임 이름',
    'Game name'), name), field(tr('일일 초기화 시각', 'Daily reset time'), time),
    field(tr('주간 초기화 요일', 'Weekly reset day'), weekdayPicker(weekday, (value) => { weekday = value; })),
    field(tr('월간 초기화 시각 (비우면 일일과 같음)', 'Monthly reset time (blank = same as daily)'), monthly), field(tr('격주 기준일 (선택)',
      'Biweekly reference date (optional)'), anchor), field(tr('안내 (선택)', 'Description (optional)'), note), error, actions);
  form.noValidate = true;
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    const text = name.value.trim();
    if (!text || !time.value) {
      error.textContent = text ? tr('초기화 시각을 입력하세요.', 'Enter the reset time.') : tr('이름을 입력하세요.', 'Enter a name.');
      (text ? time : name).focus();
      return;
    }
    const body = { name: text, resetTime: time.value, weeklyResetDay: weekday, monthlyResetTime: monthly.value || null,
      biweeklyAnchor: anchor.value || null, note: note.value.trim() || null };
    if (await submitTemplate(actions, error, presetPath(template.id), body, 'PATCH')) back();
  });
  openSheet(tr(`${template.name} · 설정`, `${template.name} · settings`), form);
}

// 내 게임을 모두가 쓰는 템플릿으로 올린다.
function openPublish(game) {
  const form = el('form', 'fields'), note = textInput('', 500), error = errorLine(), actions = el('div', 'actions');
  const gameRevision = state.revision;
  const dated = game.tasks.filter((task) => isSeason(task) && task.key && task.endsAt);
  const events = dated.filter((task) => !ended(task));
  const keys = new Set(), duplicates = new Set();
  for (const task of dated) {
    if (keys.has(task.key)) duplicates.add(task.key);
    keys.add(task.key);
  }
  const chosen = new Set();
  actions.append(button('secondary', tr('취소', 'Cancel'), closeSheet), el('button', 'primary', tr('올리기', 'Publish')));
  form.append(el('p', 'hint', tr('모든 계정에 게임 설정과 숙제의 이름, 주기, 목표 횟수가 보여요. 진행 기록과 일반 숙제의 노트는 공유하지 않아요.',
    "Every account sees the game settings and each task's name, repeat and count. Progress and the notes on regular tasks aren't shared.")));
  if (events.length) {
    const list = el('div', 'picks');
    for (const task of events) {
      const line = el('label', 'switch pick'), box = el('input');
      box.type = 'checkbox';
      box.disabled = duplicates.has(task.key);
      box.addEventListener('change', () => box.checked ? chosen.add(task.key) : chosen.delete(task.key));
      line.append(box, el('span', 'name', task.name), el('span', 'detail', tr(`${shortDay(task.endsAt)}까지`, `until ${shortDay(task.endsAt)}`)));
      list.append(line);
      if (box.disabled) list.append(el('p', 'hint', tr('같은 일정 키가 여러 개라 공유할 수 없어요.', "Can't be shared because several events have the same key.")));
      const content = [task.note, task.url, task.video].filter(Boolean);
      if (content.length) list.append(el('p', 'note-text', content.join('\n')));
    }
    form.append(field(tr('함께 올릴 이벤트 (선택)', 'Events to include (optional)'), list), el('p', 'hint', tr('선택한 이벤트는 기간, 노트, 공지 주소, 영상 링크까지 공개돼요.',
      'The chosen events are shared with their dates, notes, notice links and video links.')));
  }
  form.append(field(tr('안내 (선택)', 'Description (optional)'), note), error, actions);
  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    if (await submitTemplate(actions, error, '/api/presets', { gameId: game.id, gameRevision, eventKeys: [...chosen], note: note.value.trim() || null })) {
      closeSheet();
      toast(tr(`'${game.name}' 템플릿을 올렸어요`, `Published the '${game.name}' template`));
    }
  });
  openSheet(tr(`${game.name} · 템플릿으로 올리기`, `${game.name} · publish as template`), form);
}

// ───── 이벤트 달력 ─────

const GAME_COLORS = 10; // 게임 순서대로 돌려 쓰는 색의 수. 색은 style.css의 --game-0부터
const MAX_LANES = 4;

// 날짜는 한국 시각으로 1970-01-01부터 센 날수로 다룬다. 휴대폰의 시간대와 상관없이 같은 칸에 놓인다.
const dayOf = (ms) => Math.floor((ms + 9 * HOUR) / DAY);
const dateOf = (day) => new Date(day * DAY);             // getUTC…로 읽는다
const weekdayOf = (day) => (((day + 4) % 7) + 7) % 7;    // 0 = 일요일
const firstOf = (year, month) => Date.UTC(year, month, 1) / DAY;
const dayText = (day) => dateOf(day).toISOString().slice(0, 10);
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
const monthText = (month) => tr(`${month + 1}월`, MONTHS[month]); // 0 = 1월
const dateText = (date) => `${monthText(date.getUTCMonth())} ${date.getUTCDate()}${tr('일', '')}`;
const WEEKDAYS = tr(['일', '월', '화', '수', '목', '금', '토'], ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat']);

let month = null;   // 보고 있는 달 {year, month}. null이면 이번 달
let picked = null;  // 고른 날

const monthOf = (date) => ({ year: date.getUTCFullYear(), month: date.getUTCMonth() });
const shownMonth = () => month || monthOf(dateOf(dayOf(now())));

// 그 날이 있는 달을 보여 준다.
function showMonth(day) {
  month = monthOf(dateOf(day));
  picked = null;
  render();
}

function moveMonth(delta) {
  const shown = shownMonth();
  showMonth(firstOf(shown.year, shown.month + delta));
}

function calendarEvents() {
  // 색은 전체 순서를 따르므로 다른 게임을 보관해도 바뀌지 않는다.
  return state.games.flatMap((game, index) => (game.paused ? [] : seasonal(game)).map((task) => ({
    game, task, index,
    color: `var(--game-${index % GAME_COLORS})`,
    dated: Boolean(task.startsAt || task.endsAt) && !task.reversed, // 뒤집힌 기간은 칠할 칸이 없으므로 따로 알린다
    first: task.startsAt ? dayOf(Date.parse(task.startsAt)) : -Infinity,
    last: task.endsAt ? dayOf(Date.parse(task.endsAt) - 1) : Infinity, // 자정에 끝나면 전날까지만 칠한다
  })));
}

function periodText(task) {
  const thisYear = dateOf(dayOf(now())).getUTCFullYear();
  const day = (time) => {
    if (!time) return '';
    const date = dateOf(dayOf(Date.parse(time)));
    const text = `${date.getUTCMonth() + 1}/${date.getUTCDate()}`;
    return date.getUTCFullYear() === thisYear ? text : `${date.getUTCFullYear() % 100}/${text}`;
  };
  if (!task.startsAt && !task.endsAt) return tr('기간 없음', 'No dates');
  const [from, to] = [day(task.startsAt), day(task.endsAt)];
  return from === to ? from : `${from} ~ ${to}`.trim(); // 하루짜리는 날짜를 한 번만 적는다
}

function phaseText(task) {
  if (wrongPeriod(task)) return WRONG_PERIOD;
  if (task.done) return tr('완료', 'Done');
  if (ended(task)) return tr('종료', 'Ended');
  if (upcoming(task)) return tr(`${remaining(left(task), true)} 뒤 시작`, `Starts in ${remaining(left(task), true)}`);
  if (task.endsAt) return tr(`${remaining(left(task), true)} 남음`, `${remaining(left(task), true)} left`);
  return task.startsAt ? tr('진행 중', 'Ongoing') : '';
}

function renderCalendar() {
  const shown = shownMonth();
  const today = dayOf(now());
  const start = firstOf(shown.year, shown.month), end = firstOf(shown.year, shown.month + 1) - 1;
  // 아이콘 줄에서 게임을 골랐으면 달력과 목록 모두 그 게임의 일정만 보인다. 막대의 색은 그대로다.
  const only = onlyGame();
  const events = calendarEvents().filter(({ game }) => !only || game === only);
  const dated = events.filter((event) => event.dated)
    .sort((a, b) => compare(a.first, b.first) || compare(b.last, a.last) || a.index - b.index);

  const box = el('section', 'card calendar');
  const head = el('div', 'month-head');

  // 제목은 달을 크게, 연도를 작게 적고 오른쪽에 오늘 · 이전 달 · 다음 달 · 일정 추가를 둔다.
  const title = el('span', 'month-title');
  title.append(el('span', '', monthText(shown.month)), el('span', 'year', String(shown.year)));
  head.append(title, el('span', 'spacer'));
  if (today < start || today > end) {
    head.append(button('chip', tr('오늘', 'Today'), () => { month = null; picked = null; render(); }, { label: tr('이번 달로', 'Back to this month') }));
  }
  head.append(button('nav', '‹', () => moveMonth(-1), { label: tr('이전 달', 'Previous month'), key: 'month:previous' }),
    button('nav', '›', () => moveMonth(1), { label: tr('다음 달', 'Next month'), key: 'month:next' }),
    button('chip accent', tr('+ 일정', '+ Event'), () => openTaskForm(only ?? currentGame(), null, true), { label: tr('일정 추가',
      'Add event'), key: 'event:add' }));
  box.append(head);

  const names = el('div', 'weekdays');
  names.append(...WEEKDAYS.map((name, index) =>
    el('span', index === 0 ? 'sunday' : index === 6 ? 'saturday' : '', name)));
  box.append(names);
  for (let first = start - weekdayOf(start); first <= end; first += 7) {
    box.append(weekRow(first, start, end, today, dated));
  }

  // 아래 목록: 고른 날(없으면 보고 있는 달)에 걸친 일정. 진행 중, 예정, 종료 순
  const from = picked ?? start, to = picked ?? end;
  const order = ({ task }) => (task.active ? 0 : upcoming(task) ? 1 : 2);
  const listed = dated.filter((event) => event.first <= to && event.last >= from)
    .sort((a, b) => order(a) - order(b)
      || (order(a) === 0 ? compare(a.last, b.last) : order(a) === 1 ? compare(a.first, b.first) : compare(b.last, a.last)));
  const list = el('section', 'card');
  const listTitle = el('div', 'section');
  listTitle.append(el('span', '', picked === null ? tr(`${monthText(shown.month)} 일정`,
    `${monthText(shown.month)} events`) : dateText(dateOf(picked))));
  if (listed.length > 0) {
    listTitle.append(el('span', 'num', `${listed.filter(({ task }) => task.done).length}/${listed.length}`));
  }
  list.append(listTitle, ...listed.map(eventRow));
  if (listed.length === 0) list.append(el('p', 'note', picked === null ? tr('이 달에는 일정이 없어요', 'No events this month') : tr('이 날에는 일정이 없어요',
    'No events this day')));

  // 달력에 올리지 못한 것은 아래에 모아 고칠 수 있게 한다.
  const leftOut = [
    [tr('기간을 고쳐야 하는 일정', 'Events that need new dates'), 'soon', tr('시작하기 전에 끝나서 달력에 표시하지 않아요. 수정을 눌러 시작 시각이나 종료 시각을 고쳐 주세요.',
      "They end before they start, so they aren't on the calendar. Tap Edit to fix the start or end time."),
      events.filter(({ task }) => wrongPeriod(task))],
    [tr('기간 없는 시즌 숙제', 'Season tasks without dates'), '', tr('수정을 눌러 기간을 넣으면 달력에 표시돼요',
      'Tap Edit and set dates to show them on the calendar'), events.filter(({ task }) => !task.startsAt && !task.endsAt)],
  ];
  for (const [title, className, note, rows] of leftOut) {
    if (rows.length === 0 || picked !== null) continue;
    const section = el('div', 'section');
    section.append(el('span', className, title));
    list.append(section, el('p', 'note', note), ...rows.map(eventRow));
  }
  const over = events.filter(({ task }) => ended(task)).length;
  if (over > 0 && picked === null) list.append(endedLine(over, only, false));
  $('card').replaceChildren(box, list);
}

// 무한대끼리 빼면 NaN이 되므로 크기만 비교한다.
function compare(a, b) { return a < b ? -1 : a > b ? 1 : 0; }

function weekRow(first, monthStart, monthEnd, today, dated) {
  const week = el('div', 'week');
  const last = first + 6;
  const hidden = new Array(7).fill(0);
  const taken = new Array(MAX_LANES).fill(-1); // 줄마다 마지막으로 칠한 칸
  const bars = [];
  let lanes = 1; // 일정이 겹친 만큼만 높이를 쓴다
  for (const event of dated.filter((item) => item.first <= last && item.last >= first)) {
    const column = Math.max(0, event.first - first), stop = Math.min(6, event.last - first);
    const lane = taken.findIndex((used) => used < column);
    if (lane < 0) {
      for (let i = column; i <= stop; i++) hidden[i]++;
      continue;
    }
    taken[lane] = stop;
    lanes = Math.max(lanes, lane + 1);
    const bar = el('span', 'event-bar');
    const days = stop > column ? dday(event.task) : ''; // 한 칸에는 둘 다 들어가지 않으므로 이름만 적는다
    bar.append(el('span', 'label', (event.task.done ? '✓ ' : days ? `${days} ` : '') + event.task.name));
    bar.style.gridColumn = `${column + 1} / ${stop + 2}`;
    bar.style.gridRow = String(lane + 2);
    bar.style.setProperty('--game', event.color);
    bar.classList.toggle('done', event.task.done);
    bar.classList.toggle('ended', !event.task.done && ended(event.task));
    bar.classList.toggle('upcoming', !event.task.done && upcoming(event.task));
    bar.classList.toggle('urgent', !event.game.muted && event.task.active && !event.task.done && left(event.task) < DAY);
    bar.classList.toggle('from-earlier', event.first < first);
    bar.classList.toggle('to-later', event.last > last);
    bars.push(bar);
  }

  // 날짜 줄, 막대 줄, 그리고 그리지 못한 일정이 있을 때만 "+2"를 적을 줄
  const more = hidden.some((count) => count > 0);
  week.style.gridTemplateRows = `30px repeat(${lanes}, 20px)${more ? ' 15px' : ''}`;

  for (let i = 0; i < 7; i++) {
    const day = first + i;
    // 누르면 그 날 일정만 보여 주고, 다시 누르면 달 전체로 돌아간다.
    const cell = button('day', undefined, () => {
      picked = picked === day ? null : day;
      if (picked !== null) month = monthOf(date);
      render();
    }, { key: `day:${day}` });
    cell.style.gridColumn = String(i + 1);
    cell.style.gridRow = '1 / -1';
    const date = dateOf(day);
    cell.setAttribute('aria-label', dateText(date));
    cell.setAttribute('aria-pressed', String(day === picked));
    cell.classList.toggle('outside', day < monthStart || day > monthEnd);
    cell.classList.toggle('today', day === today);
    cell.classList.toggle('sunday', i === 0);
    cell.classList.toggle('saturday', i === 6);
    cell.append(el('span', 'number', String(date.getUTCDate())));
    if (hidden[i] > 0) cell.append(el('span', 'more', `+${hidden[i]}`));
    week.append(cell);
  }
  week.append(...bars); // 막대는 날짜 칸 위에 그리고 누르는 것은 칸이 받는다
  return week;
}

function eventRow({ game, task, color }) {
  const meta = el('span', 'meta event-meta');
  const detail = el('span', 'detail', `${game.name} · `);
  detail.append(el('span', 'dates', periodText(task)));
  meta.append(detail, el('span', 'phase', phaseText(task)));
  const row = el('div', 'event-row');
  row.style.setProperty('--game', color);
  const links = el('span', 'event-links');
  if (hostOf(task.url)) links.append(outside(el('a', '', tr('공지', 'Notice')), task.url));
  links.append(button('', tr('수정', 'Edit'), () => openTaskForm(game, task), { label: tr(`${task.name} 수정`,
    `Edit ${task.name}`), key: `edit:${task.id}` }));
  const check = checkRow(game, task, meta), icon = art(game);
  icon.setAttribute('aria-hidden', 'true'); // 게임 이름은 둘째 줄에 있다
  check.querySelector('.name').prepend(icon);
  row.append(check, links);
  return row;
}

// ───── 조작 ─────

$('calendar').addEventListener('click', () => {
  prefs.calendar = !prefs.calendar;
  calendarGame = null;
  editing = false;
  month = null;
  picked = null;
  render();
});
$('hideDone').addEventListener('click', () => { prefs.hideDone = !prefs.hideDone; render(); });
$('summary').addEventListener('click', () => show(null));
$('menuButton').addEventListener('click', openMenu);

// 아이콘 줄은 손가락으로 밀면 브라우저가 스크롤한다. 마우스로도 끌어서 밀 수 있게 하고, 민 것은 누른 것으로 치지 않는다.
let pull = null;
$('tabs').addEventListener('pointerdown', (event) => {
  pull = event.pointerType === 'mouse' && event.button === 0 ? { x: event.clientX, from: $('tabs').scrollLeft, moved: false } : null;
});
addEventListener('pointermove', (event) => {
  if (!pull) return;
  const dx = event.clientX - pull.x;
  if (!pull.moved && Math.abs(dx) < 5) return;
  pull.moved = true;
  $('tabs').scrollLeft = pull.from - dx;
});
for (const type of ['pointerup', 'pointercancel']) {
  // 클릭은 손을 뗀 바로 뒤에 온다.
  addEventListener(type, () => { const last = pull; setTimeout(() => { if (pull === last) pull = null; }); });
}
$('tabs').addEventListener('click', (event) => {
  if (!pull?.moved) return;
  event.preventDefault();
  event.stopPropagation();
}, true);
$('tabs').addEventListener('dragstart', (event) => event.preventDefault());

// 좌우로 밀어서 게임(달력에서는 달) 넘기기
let touch = null;
$('card').addEventListener('touchstart', (event) => {
  const point = event.changedTouches[0];
  touch = { x: point.clientX, y: point.clientY };
}, { passive: true });
$('card').addEventListener('touchend', (event) => {
  if (!touch || !state) return;
  const point = event.changedTouches[0];
  const dx = point.clientX - touch.x, dy = point.clientY - touch.y;
  touch = null;
  if (Math.abs(dx) >= 60 && Math.abs(dx) >= Math.abs(dy) * 2) turn(dx < 0 ? 1 : -1);
}, { passive: true });

// 남은 시간 표시 갱신. 초기화 시각이 지났거나 쉬던 게임이 돌아올 날이 되면 서버에서 새 상태를 받아 온다.
setInterval(async () => {
  if (!state || $('app').hidden) return;
  const today = dayOf(now());
  const passed = state.games.some((game) => (returnDay(game) ?? Infinity) <= today || game.tasks.some((task) => task.nextReset && left(task) <= 0));
  if (passed && !flushing) {
    try { await load('/api/state'); } catch { /* 긴 대기 쪽에서 다시 시도한다 */ }
  } else {
    render();
  }
}, 30000);

// 화면을 다시 켰을 때 바로 최신 상태로
document.addEventListener('visibilitychange', async () => {
  if (document.visibilityState !== 'visible' || !state) return;
  tellOutdated();
  try { await load('/api/state'); } catch (error) { if (error instanceof Unauthorized) showLogin(); }
});

restoreWishes();
start();

// 서버에 닿지 않아도 화면 틀은 열리게 한다. HTTPS가 아니거나 브라우저가 막으면 없이도 똑같이 쓴다.
try { navigator.serviceWorker?.register('/sw.js').catch(() => { /* 없이 쓴다 */ }); } catch { /* 없이 쓴다 */ }
