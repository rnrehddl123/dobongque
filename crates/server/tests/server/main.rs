//! 서버 실행 파일을 임시 폴더와 빈 포트에서 띄워 밖에서 확인한다. 테스트마다 서버가 따로라서 동시에 돈다.

mod accounts;
mod http;
mod outside;
mod retries;
mod spread;
mod support;
#[cfg(windows)]
mod sync;
mod templates;
