'use strict';

// 서버에 닿지 않아도 화면 틀은 열리게 한다. 늘 서버의 것을 먼저 쓰고, 받지 못할 때만 전에 받아 둔 것을 쓴다.
// 숙제와 로그인이 오가는 /api와 상태 확인용 /health는 건드리지도 보관하지도 않는다.

const PREFIX = 'dobongque-shell-';
const OLD_PREFIX = 'homework-shell-'; // 2.12.0까지 쓰던 이름
const CACHE = PREFIX + 'v1'; // 보관하는 방법을 바꾸면 올린다. 파일은 받을 때마다 새것으로 바뀐다.
const SHELL = ['/', '/app.js', '/theme.js', '/style.css', '/manifest.webmanifest', '/app-192.png', '/app-512.png', '/app-maskable.png'];
const WAIT = 5000; // 반쯤 끊긴 연결은 실패했다는 답도 없다

// 보관할 이름. 여기 없는 주소는 브라우저가 하던 대로 둔다.
function shellPath(url) {
  if (url.origin !== location.origin) return null;
  if (url.pathname === '/index.html') return '/';
  return SHELL.includes(url.pathname) ? url.pathname : null;
}

addEventListener('install', (event) => {
  event.waitUntil((async () => {
    const cache = await caches.open(CACHE);
    await cache.addAll(SHELL.map((path) => new Request(path, { cache: 'no-cache' })));
    await skipWaiting();
  })());
});

addEventListener('activate', (event) => {
  event.waitUntil((async () => {
    const old = (await caches.keys()).filter((name) => name.startsWith(OLD_PREFIX) || (name.startsWith(PREFIX) && name !== CACHE));
    await Promise.all(old.map((name) => caches.delete(name)));
    await clients.claim();
  })());
});

addEventListener('fetch', (event) => {
  const { request } = event;
  const path = request.method === 'GET' ? shellPath(new URL(request.url)) : null;
  if (!path) return;
  const reply = fetch(request);
  // 늦게 온 답도 다음을 위해 보관한다.
  const saved = reply.then((response) => keep(path, response.clone(), response.status)).catch(() => { /* 전에 받은 것을 둔다 */ });
  event.waitUntil(saved);
  event.respondWith(answer(path, reply));
});

async function keep(path, response, status) {
  if (status !== 200) return;
  await (await caches.open(CACHE)).put(path, response);
}

async function answer(path, reply) {
  const known = await caches.open(CACHE).then((cache) => cache.match(path, { ignoreVary: true })).catch(() => undefined);
  if (!known) return reply;
  try {
    const late = new Promise((_, reject) => setTimeout(reject, WAIT));
    const response = await Promise.race([reply, late]);
    // 서버가 꺼져 있으면 앞의 프록시가 502 같은 답을 대신 보낸다.
    return response.status >= 500 ? known : response;
  } catch {
    return known;
  }
}
