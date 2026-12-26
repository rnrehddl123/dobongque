//! 현지 시계의 날짜와 시각.
//!
//! .NET의 DateTime과 같은 100나노초 눈금을 써서 이전 버전이 저장한 값을 그대로 읽고 쓴다.
//! 시간대 정보는 없다. PC는 자기 시계를, 서버는 한국 시각을 쓴다.

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use std::fmt;

pub const SECOND: i64 = 10_000_000;
pub const MINUTE: i64 = 60 * SECOND;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;

/// 0001-01-01 00:00부터 센 눈금 수. 범위를 벗어나는 계산은 양 끝에서 멈춘다.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateTime(i64);

const fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

pub const fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 => 28 + is_leap(year as i64) as u32,
        _ => 31,
    }
}

impl DateTime {
    pub const MIN: Self = Self(0);
    /// 다시 오지 않는 시각을 뜻하기도 한다 (기간 없는 시즌 숙제의 다음 초기화).
    pub const MAX: Self = Self(3_652_059 * DAY - 1);

    /// 있는 날짜일 때만 그날 자정을 돌려준다.
    pub const fn from_ymd(year: i32, month: u32, day: u32) -> Option<Self> {
        if year < 1 || year > 9999 || month < 1 || month > 12 {
            return None;
        }
        if day < 1 || day > days_in_month(year, month) {
            return None;
        }
        const BEFORE: [i64; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        let past = year as i64 - 1;
        let leap = (month > 2 && is_leap(year as i64)) as i64;
        let days = past * 365 + past / 4 - past / 100 + past / 400 + BEFORE[month as usize - 1] + leap + day as i64 - 1;
        Some(Self(days * DAY))
    }

    /// 코드에 적는 날짜용. 없는 날짜면 컴파일 또는 실행이 멈춘다.
    pub const fn day(year: i32, month: u32, day: u32) -> Self {
        match Self::from_ymd(year, month, day) {
            Some(date) => date,
            None => panic!("없는 날짜"),
        }
    }

    pub const fn from_ticks(ticks: i64) -> Self {
        if ticks < 0 {
            Self::MIN
        } else if ticks > Self::MAX.0 {
            Self::MAX
        } else {
            Self(ticks)
        }
    }

    pub const fn ticks(self) -> i64 {
        self.0
    }

    /// 1601-01-01부터 센 100나노초 눈금(Windows FILETIME)에서 만든다.
    pub const fn from_file_time(ticks: i64) -> Self {
        Self::from_ticks(504_911_232_000_000_000 + ticks)
    }

    /// 1970-01-01부터 센 초(협정 세계시)를 한국 시각으로 바꾼다.
    pub fn korea_from_unix(since_epoch: std::time::Duration) -> Self {
        let ticks = i64::try_from(since_epoch.as_nanos() / 100).unwrap_or(i64::MAX);
        Self::from_ticks((621_355_968_000_000_000 + 9 * HOUR).saturating_add(ticks))
    }

    pub fn now_in_korea() -> Self {
        let now = std::time::SystemTime::now();
        Self::korea_from_unix(now.duration_since(std::time::UNIX_EPOCH).unwrap_or_default())
    }

    /// 이 기기의 시계. Windows가 아니면 한국 시각을 쓴다.
    pub fn now() -> Self {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::FILETIME;
            use windows_sys::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
            use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
            let mut utc = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
            let mut local = utc;
            unsafe {
                GetSystemTimePreciseAsFileTime(&mut utc);
                FileTimeToLocalFileTime(&utc, &mut local);
            }
            Self::from_file_time((local.dwHighDateTime as i64) << 32 | local.dwLowDateTime as i64)
        }
        #[cfg(not(windows))]
        Self::now_in_korea()
    }

    pub const fn date(self) -> Self {
        Self(self.0 - self.0 % DAY)
    }

    /// 자정부터 센 눈금.
    pub const fn time_of_day(self) -> i64 {
        self.0 % DAY
    }

    pub const fn hour(self) -> u32 {
        (self.time_of_day() / HOUR) as u32
    }

    pub const fn minute(self) -> u32 {
        (self.time_of_day() % HOUR / MINUTE) as u32
    }

    pub const fn second(self) -> u32 {
        (self.time_of_day() % MINUTE / SECOND) as u32
    }

    /// 0001-01-01부터 센 날 수. 날짜 사이의 차이를 구할 때 쓴다.
    pub const fn day_number(self) -> i64 {
        self.0 / DAY
    }

    pub const fn ymd(self) -> (i32, u32, u32) {
        // 3월에 시작하는 해로 계산하면 윤일이 마지막 날이 된다.
        let shifted = self.day_number() + 306;
        let era = shifted / 146_097;
        let of_era = shifted % 146_097;
        let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * of_year + 2) / 153;
        let day = of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 };
        let year = year_of_era + era * 400 + (month <= 2) as i64;
        (year as i32, month as u32, day as u32)
    }

    /// 일요일이 0인 요일 번호.
    pub const fn weekday(self) -> u32 {
        ((self.day_number() + 1) % 7) as u32
    }

    pub const fn plus(self, ticks: i64) -> Self {
        Self::from_ticks(self.0.saturating_add(ticks))
    }

    pub const fn plus_days(self, days: i64) -> Self {
        self.plus(days.saturating_mul(DAY))
    }

    /// 그 달에 없는 날이면 말일로 맞춘다.
    pub fn plus_months(self, months: i32) -> Self {
        let (year, month, day) = self.ymd();
        let index = year as i64 * 12 + month as i64 - 1 + months as i64;
        let (year, month) = (index.div_euclid(12), index.rem_euclid(12) as u32 + 1);
        if year < 1 {
            return Self::MIN;
        }
        if year > 9999 {
            return Self::MAX;
        }
        let day = day.min(days_in_month(year as i32, month));
        Self::day(year as i32, month, day).plus(self.time_of_day())
    }

    /// 두 시각의 차이 (눈금).
    pub const fn since(self, earlier: Self) -> i64 {
        self.0 - earlier.0
    }

    /// 저장 파일과 API의 시각. 뒤에 붙은 시간대는 무시하고 적힌 시각 그대로 읽는다.
    pub fn parse(text: &str) -> Option<Self> {
        let b = text.as_bytes();
        let mut date = Self::parse_day(text.get(..10)?)?;
        if b.len() == 10 {
            return Some(date);
        }
        let two = |at: usize, limit: u32| -> Option<i64> {
            let (tens, ones) = (*b.get(at)?, *b.get(at + 1)?);
            if !tens.is_ascii_digit() || !ones.is_ascii_digit() {
                return None;
            }
            let value = (tens - b'0') as u32 * 10 + (ones - b'0') as u32;
            (value < limit).then_some(value as i64)
        };
        if b[10] != b'T' || *b.get(13)? != b':' {
            return None;
        }
        date.0 += two(11, 24)? * HOUR + two(14, 60)? * MINUTE;
        let mut at = 16;
        if b.get(at) == Some(&b':') {
            date.0 += two(17, 60)? * SECOND;
            at = 19;
            if b.get(at) == Some(&b'.') {
                at += 1;
                let digits = b[at..].iter().take(16).take_while(|c| c.is_ascii_digit()).count();
                if digits == 0 {
                    return None;
                }
                let mut unit = SECOND;
                for c in &b[at..at + digits] {
                    unit /= 10; // 일곱 자리 뒤로는 0이 되어 버려진다.
                    date.0 += (c - b'0') as i64 * unit;
                }
                at += digits;
            }
        }
        match b.get(at) {
            None => Some(date),
            Some(b'Z') if b.len() == at + 1 => Some(date),
            Some(b'+' | b'-') => {
                let hours = two(at + 1, 15)?;
                let minutes = match b.len() - at {
                    3 => 0,
                    6 if b[at + 3] == b':' => two(at + 4, 60)?,
                    _ => return None,
                };
                (hours * 60 + minutes <= 14 * 60).then_some(date)
            }
            _ => None,
        }
    }

    /// 정확히 yyyy-MM-dd인 날짜.
    pub fn parse_day(text: &str) -> Option<Self> {
        let (month, day) = text.split_at_checked(7)?;
        let first = Self::parse_month(month)?;
        let b = day.as_bytes();
        if b.len() != 3 || b[0] != b'-' {
            return None;
        }
        let (year, month, _) = first.ymd();
        Self::from_ymd(year, month, number(&day[1..])? as u32)
    }

    /// 정확히 yyyy-MM인 달의 1일.
    pub fn parse_month(text: &str) -> Option<Self> {
        let b = text.as_bytes();
        if b.len() != 7 || b[4] != b'-' {
            return None;
        }
        Self::from_ymd(number(text.get(..4)?)?, number(text.get(5..)?)? as u32, 1)
    }
}

fn number(text: &str) -> Option<i32> {
    if text.is_empty() || !text.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// yyyy-MM-ddTHH:mm:ss. 초 아래는 있을 때만 끝의 0을 빼고 붙인다.
impl fmt::Display for DateTime {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (year, month, day) = self.ymd();
        write!(f, "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}", self.hour(), self.minute(), self.second())?;
        let mut fraction = self.0 % SECOND;
        if fraction != 0 {
            let mut width = 7;
            while fraction % 10 == 0 {
                fraction /= 10;
                width -= 1;
            }
            write!(f, ".{fraction:0width$}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for DateTime {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl Serialize for DateTime {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for DateTime {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = std::borrow::Cow::<str>::deserialize(deserializer)?;
        Self::parse(&text).ok_or_else(|| D::Error::custom("날짜 형식이 잘못되었습니다"))
    }
}

/// `H:mm` 또는 `HH:mm`. 앞뒤 공백은 무시하고 자정부터 센 눈금을 돌려준다.
pub fn parse_time(text: &str) -> Option<i64> {
    let (hour, minute) = text.trim().split_once(':')?;
    if hour.len() > 2 || minute.len() != 2 {
        return None;
    }
    let (hour, minute) = (number(hour)?, number(minute)?);
    (hour < 24 && minute < 60).then_some(hour as i64 * HOUR + minute as i64 * MINUTE)
}

pub fn format_time(time: i64) -> String {
    format!("{:02}:{:02}", time / HOUR, time % HOUR / MINUTE)
}

/// 화면에 적는 분. 1분이 안 남아도 "0분"이라고 하지 않는다.
pub fn whole_minutes(span: i64) -> i64 {
    (span + MINUTE - 1).div_euclid(MINUTE).max(1)
}

/// 남은 시간을 늘 분까지 적는다: "1일 3시간 12분", "3시간 12분", "12분".
pub fn format_left(span: i64) -> String {
    let total = whole_minutes(span);
    let (days, hours, minutes) = (total / 1440, total % 1440 / 60, total % 60);
    match (days, hours) {
        (0, 0) => trf!("{minutes}분", "{minutes}m"),
        (0, _) => trf!("{hours}시간 {minutes}분", "{hours}h {minutes}m"),
        _ => trf!("{days}일 {hours}시간 {minutes}분", "{days}d {hours}h {minutes}m"),
    }
}

/// 남은 시간을 분 단위로 올려 적는다.
pub fn format_remaining(ticks: i64) -> String {
    let total = (ticks.max(0) + MINUTE - 1) / MINUTE;
    let (days, hours, minutes) = (total / 1440, total % 1440 / 60, total % 60);
    match (days, hours, minutes) {
        (1.., 1.., _) => trf!("{days}일 {hours}시간", "{days}d {hours}h"),
        (1.., _, _) => trf!("{days}일", "{days}d"),
        (_, 1.., 1..) => trf!("{hours}시간 {minutes}분", "{hours}h {minutes}m"),
        (_, 1.., _) => trf!("{hours}시간", "{hours}h"),
        _ => trf!("{minutes}분", "{minutes}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 날짜와_날_수가_서로_맞는다() {
        let mut expected = DateTime::MIN;
        for year in [1, 4, 100, 400, 1600, 1900, 2000, 2023, 2024, 2026, 9999] {
            for month in 1..=12 {
                for day in 1..=days_in_month(year, month) {
                    let date = DateTime::day(year, month, day);
                    assert_eq!(date.ymd(), (year, month, day));
                    assert!(date >= expected);
                    expected = date;
                }
            }
        }
        assert_eq!(DateTime::day(9999, 12, 31).plus_days(1), DateTime::MAX);
        assert_eq!(DateTime::day(2026, 12, 21).weekday(), 1);
        assert_eq!(DateTime::from_ymd(2026, 2, 29), None);
        assert_eq!(DateTime::from_ymd(2026, 13, 1), None);
    }

    #[test]
    fn 달을_더하면_말일로_맞춘다() {
        let day = DateTime::day;
        assert_eq!(day(2024, 1, 31).plus_months(1), day(2024, 2, 29));
        assert_eq!(day(2026, 1, 1).plus_months(-1), day(2025, 12, 1));
        assert_eq!(day(2026, 12, 1).plus(HOUR).plus_months(1), day(2027, 1, 1).plus(HOUR));
        assert_eq!(day(1, 1, 1).plus_months(-1), DateTime::MIN);
        assert_eq!(day(9999, 12, 1).plus_months(1), DateTime::MAX);
    }

    #[test]
    fn 저장된_시각을_그대로_읽고_쓴다() {
        for text in
            ["2026-12-22T22:06:17.8300552", "2026-12-21T04:30:00", "0001-01-01T00:00:00", "2026-12-21T04:30:00.5"]
        {
            assert_eq!(DateTime::parse(text).unwrap().to_string(), text);
        }
        let half = DateTime::day(2026, 12, 21).plus(4 * HOUR + 30 * MINUTE);
        for text in [
            "2026-12-21T04:30",
            "2026-12-21T04:30Z",
            "2026-12-21T04:30:00+09:00",
            "2026-12-21T04:30:00-05",
            "2026-12-21T04:30:00.00000009Z",
        ] {
            assert_eq!(DateTime::parse(text), Some(half), "{text}");
        }
        assert_eq!(DateTime::parse("2026-12-21"), Some(half.date()));
        for text in [
            "",
            "2026-12-2",
            "2026-02-30",
            "2026-12-21 04:30",
            "2026-12-21T4:30",
            "2026-12-21T24:00",
            "2026-12-21T04:60",
            "2026-12-21T04:30:60",
            "2026-12-21T04:30:00.",
            "2026-12-21T04:30:00+15:00",
            "2026-12-21T04:30:00+14:01",
            "2026-12-21T04:30:00Z1",
            "2026-12-21T04:30:00+0900",
            "가나다라마바사아자차",
            "2026-12-21T04:30:00가",
        ] {
            assert_eq!(DateTime::parse(text), None, "{text}");
        }
    }

    #[test]
    fn 시각과_남은_시간() {
        assert_eq!(parse_time(" 5:07 "), Some(5 * HOUR + 7 * MINUTE));
        assert_eq!(parse_time("23:59").map(format_time).as_deref(), Some("23:59"));
        for text in ["", "24:00", "12:60", "5:7", "005:00", "오전", "-1:00", "5:00:00", "+5:00"] {
            assert_eq!(parse_time(text), None, "{text}");
        }
        for (ticks, text) in [
            (-HOUR, "0분"),
            (0, "0분"),
            (1, "1분"),
            (59 * MINUTE + 1, "1시간"),
            (61 * MINUTE, "1시간 1분"),
            (DAY, "1일"),
            (DAY + 59 * MINUTE, "1일"),
            (2 * DAY + 3 * HOUR + MINUTE, "2일 3시간"),
        ] {
            assert_eq!(format_remaining(ticks), text);
        }
    }
}
