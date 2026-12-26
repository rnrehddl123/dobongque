'use strict';

// 저장해 둔 테마를 화면이 그려지기 전에 입힌다. app.js에서 하면 어두운 화면이 잠깐 보였다가 바뀐다.
function paintTheme(light) {
  document.documentElement.dataset.theme = light ? 'light' : 'dark';
  const meta = (name) => document.querySelector(`meta[name="${name}"]`);
  meta('theme-color').content = light ? '#f5f6fb' : '#1a1b24';
  // 홈 화면에 설치한 아이폰의 시계와 배터리 글자색
  meta('apple-mobile-web-app-status-bar-style').content = light ? 'default' : 'black-translucent';
}

let savedTheme = null;
try { savedTheme = localStorage.getItem('theme'); } catch { /* 저장을 막은 브라우저는 어두운 테마로 시작한다 */ }
paintTheme(savedTheme === 'light');
