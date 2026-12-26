//! 화면에 보일 말. 한국어와 영어를 쓰는 자리에 나란히 적어 한쪽을 빠뜨릴 수 없게 한다.
//!
//! 위젯만 언어를 고른다. 정하지 않은 스레드는 한국어라서 서버와 `hw.exe`의 말은 늘 한국어다.

use crate::model::Language;
use std::cell::Cell;

thread_local! {
    static CURRENT: Cell<Language> = const { Cell::new(Language::Korean) };
}

/// 이 스레드에서 이제부터 만드는 글의 언어를 정한다. 이미 만든 글은 그대로다.
pub fn set(language: Language) {
    CURRENT.set(language);
}

pub fn current() -> Language {
    CURRENT.get()
}

pub fn is_english() -> bool {
    current() == Language::English
}

/// `tr!("한국어", "English")`. 지금 언어의 것을 고른다.
#[macro_export]
macro_rules! tr {
    ($korean:expr, $english:expr $(,)?) => {
        if $crate::lang::is_english() { $english } else { $korean }
    };
}

/// `trf!("{}개 남음", "{} left", count)`. 지금 언어의 틀로 `format!`한다. 값의 순서가 다르면 `{1}`처럼 번호를 적는다.
#[macro_export]
macro_rules! trf {
    ($korean:literal, $english:literal $(, $($values:tt)*)?) => {
        if $crate::lang::is_english() {
            format!($english $(, $($values)*)?)
        } else {
            format!($korean $(, $($values)*)?)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::{HOUR, MINUTE, format_left, format_remaining};

    #[test]
    fn 고른_언어로_적고_다른_스레드는_한국어다() {
        let (name, count) = ("보스", 3);
        let text = || (tr!("완료", "Done"), trf!("'{name}' {}회", "{0}× '{name}'", count));
        let span = 27 * HOUR + 5 * MINUTE;
        assert_eq!(text(), ("완료", "'보스' 3회".into()));
        set(Language::English);
        assert_eq!(text(), ("Done", "3× '보스'".into()));
        assert_eq!((format_left(span), format_remaining(span)), ("1d 3h 5m".into(), "1d 3h".into()));
        assert_eq!(std::thread::spawn(current).join().unwrap(), Language::Korean);
        set(Language::Korean);
        assert_eq!(format_left(span), "1일 3시간 5분");
    }
}
