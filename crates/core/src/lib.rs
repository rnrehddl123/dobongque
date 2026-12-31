//! 숙제 데이터와 초기화 규칙. 위젯, 명령줄 도구, 서버가 함께 쓴다.

#[macro_use]
pub mod lang;

pub mod address;
pub mod alerts;
pub mod candidates;
#[cfg(windows)]
pub mod client;
pub mod clock;
pub mod codes;
pub mod icon;
pub mod ics;
pub mod ids;
pub mod import;
pub mod input;
pub mod json;
pub mod launch;
pub mod model;
pub mod note;
pub mod ops;
pub mod origin;
pub mod presets;
pub mod removed;
#[cfg(windows)]
mod seal;
pub mod stamina;
pub mod store;
pub mod sync;
pub mod templates;
pub mod time;
pub mod version;

pub use model::{AppData, Game, Language, SeasonPhase, SyncCheckpoint, Task, TaskKind, Theme, Weekday};
pub use ops::Homework;
pub use time::DateTime;

/// 잘못된 입력. 내용은 사용자에게 그대로 보여 주는 한국어 문장이다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invalid(pub String);

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Invalid {}

pub(crate) fn invalid<T>(message: impl Into<String>) -> Result<T, Invalid> {
    Err(Invalid(message.into()))
}
