//! 명령줄 인수. 쓰지 않고 남은 옵션은 저장하기 전에 거부한다.

use dobongque_core::{DateTime, Invalid};

type Result<T> = std::result::Result<T, Invalid>;

pub struct Arguments {
    pub command: String,
    pub data_path: Option<String>,
    pub dry_run: bool,
    /// 적은 순서를 지켜 첫 번째로 남은 것을 알려 준다.
    values: Vec<(String, String)>,
}

fn invalid<T>(message: String) -> Result<T> {
    Err(Invalid(message))
}

impl Arguments {
    pub fn read(args: Vec<String>) -> Result<Self> {
        let mut a = Self { command: String::new(), data_path: None, dry_run: false, values: vec![] };
        let mut args = args.into_iter();
        while let Some(key) = args.next() {
            if !key.starts_with("--") || key == "--help" {
                if !a.command.is_empty() {
                    return invalid(format!("예상하지 못한 인수 '{key}'입니다."));
                }
                a.command = key;
                continue;
            }
            if a.values.iter().any(|(other, _)| *other == key) {
                return invalid(format!("'{key}' 옵션이 중복되었습니다."));
            }
            let value = match key.as_str() {
                "--dry-run" | "--undone" | "--important-only" | "--unused" | "--clear" => "true".into(),
                _ => match args.next() {
                    Some(value) if !value.starts_with("--") && !value.trim().is_empty() => value,
                    _ => return invalid(format!("'{key}' 옵션에 값이 필요합니다.")),
                },
            };
            a.values.push((key, value));
        }
        a.data_path = a.take("--data");
        a.dry_run = a.flag("--dry-run");
        if a.command.is_empty() && a.values.is_empty() && a.data_path.is_none() && !a.dry_run {
            a.command = "--help".into();
        }
        Ok(a)
    }

    pub fn has_options(&self) -> bool {
        !self.values.is_empty()
    }

    pub fn has(&self, key: &str) -> bool {
        self.values.iter().any(|(other, _)| other == key)
    }

    pub fn finish(&self) -> Result<()> {
        match self.values.first() {
            Some((key, _)) => invalid(format!("이 명령에는 '{key}' 옵션을 쓸 수 없습니다.")),
            None => Ok(()),
        }
    }

    pub fn require_changes(&self) -> Result<()> {
        if self.has_options() { Ok(()) } else { invalid("변경할 옵션을 하나 이상 지정하세요.".into()) }
    }

    pub fn take(&mut self, key: &str) -> Option<String> {
        let at = self.values.iter().position(|(other, _)| other == key)?;
        Some(self.values.remove(at).1)
    }

    pub fn require(&mut self, key: &str) -> Result<String> {
        self.take(key).ok_or_else(|| Invalid(format!("'{key}' 옵션이 필요합니다.")))
    }

    pub fn flag(&mut self, key: &str) -> bool {
        self.take(key).is_some()
    }

    /// `none`은 지정 해제다.
    pub fn nullable(&mut self, key: &str, current: Option<String>) -> Option<String> {
        match self.take(key) {
            None => current,
            Some(text) => (text != "none").then_some(text),
        }
    }

    /// `current`가 없으면 꼭 적어야 한다.
    pub fn bool(&mut self, key: &str, current: Option<bool>) -> Result<bool> {
        match (self.take(key).map(|text| text.trim().to_ascii_lowercase()).as_deref(), current) {
            (None, Some(current)) => Ok(current),
            (Some("true"), _) => Ok(true),
            (Some("false"), _) => Ok(false),
            _ => invalid(format!("'{key}' 값은 true 또는 false여야 합니다.")),
        }
    }

    pub fn int(&mut self, key: &str, current: Option<i32>) -> Result<i32> {
        let value = self.take(key).map_or(current, |text| text.trim().parse().ok());
        value.ok_or_else(|| Invalid(format!("'{key}' 값에 정수를 입력하세요.")))
    }

    pub fn nullable_int(&mut self, key: &str, current: Option<i32>) -> Result<Option<i32>> {
        match self.take(key).as_deref() {
            None => Ok(current),
            Some("none") => Ok(None),
            Some(text) => match text.trim().parse() {
                Ok(value) => Ok(Some(value)),
                Err(_) => invalid(format!("'{key}' 값에 정수 또는 none을 입력하세요.")),
            },
        }
    }

    pub fn position(&mut self, key: &str, current: Option<f64>) -> Result<Option<f64>> {
        match self.take(key).as_deref() {
            None => Ok(current),
            Some("none") => Ok(None),
            Some(text) => match text.trim().parse() {
                Ok(value) => Ok(Some(value)),
                Err(_) => invalid(format!("'{key}' 값에 숫자 또는 none을 입력하세요.")),
            },
        }
    }

    pub fn anchor(&mut self, current: Option<DateTime>) -> Result<Option<DateTime>> {
        self.date("--anchor", current, "격주 기준일")
    }

    pub fn date(&mut self, key: &str, current: Option<DateTime>, label: &str) -> Result<Option<DateTime>> {
        match self.take(key).as_deref() {
            None => Ok(current),
            Some("none") => Ok(None),
            Some(text) => match DateTime::parse_day(text) {
                Some(day) => Ok(Some(day)),
                None => invalid(format!("{label}은 yyyy-MM-dd 또는 none으로 입력하세요.")),
            },
        }
    }

    pub fn month(&mut self) -> Result<Option<DateTime>> {
        let month = |text: String| {
            DateTime::parse_month(&text).ok_or_else(|| Invalid("'--month' 값은 yyyy-MM으로 입력하세요.".into()))
        };
        self.take("--month").map(month).transpose()
    }

    pub fn choice<T: Copy>(&mut self, key: &str, current: T, all: &[T], name: fn(T) -> &'static str) -> Result<T> {
        let Some(text) = self.take(key) else { return Ok(current) };
        all.iter().copied().find(|v| name(*v).eq_ignore_ascii_case(&text)).ok_or_else(|| {
            let names: Vec<_> = all.iter().map(|v| name(*v)).collect();
            Invalid(format!("'{key}' 값은 {} 중에서 선택하세요.", names.join(", ")))
        })
    }
}
