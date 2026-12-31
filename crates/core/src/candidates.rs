//! 다른 달력의 파일(iCalendar, RFC 5545)에서 일정 후보를 고른다.
//!
//! 결과의 `events`는 `import`가 받는 모양이라, 이름과 기간을 공지와 견준 뒤 그대로 넣을 수 있다. 여기서는 아무것도
//! 저장하지 않는다. 틀린 때를 넣는 것보다 빼고 알리는 쪽이 나으므로, 확실히 읽지 못한 일정은 까닭과 함께 `skipped`에 둔다.

use crate::address::Address;
use crate::time::{DateTime, HOUR, format_time, parse_time};
use crate::{Invalid, invalid};
use serde::Serialize;
use std::collections::BTreeSet;

/// 일정을 넣을 게임. `import`의 `game`과 `preset` 가운데 하나다.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Owner {
    Game(String),
    Preset(String),
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    #[serde(flatten)]
    pub owner: Owner,
    /// 달력에 적힌 UID. 다시 읽어도 같으므로 넣은 뒤에는 고치기만 한다.
    pub key: String,
    pub name: String,
    pub start: String,
    pub start_time: String,
    /// 언제 끝나는지 적혀 있지 않으면 없다. 공지를 보고 채운다.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<String>,
    /// 시작하는 시각과 같으면 없다.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skip {
    pub name: String,
    pub reason: &'static str,
}

#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidates {
    /// 먼저 시작하는 것부터
    pub events: Vec<Candidate>,
    /// 이미 끝나서 뺀 일정의 수
    pub ended: usize,
    pub skipped: Vec<Skip>,
    /// 달력에 있는 모든 분류. 고를 이름을 여기서 찾는다.
    pub categories: BTreeSet<String>,
}

/// `wanted`를 적으면 그 분류가 모두 붙은 일정만 고른다. 여러 게임이 한 달력에 들어 있을 때 쓴다.
pub fn read(text: &str, owner: &Owner, wanted: &[&str], now: DateTime) -> Result<Candidates, Invalid> {
    let lines = unfold(text);
    let ends = [lines.first(), lines.last()].map(|line| line.map_or("", |line| line.trim()));
    if ends != ["BEGIN:VCALENDAR", "END:VCALENDAR"] {
        return invalid("달력 파일(.ics)이 아니거나 끝까지 받지 못한 파일입니다.");
    }
    let mut found = Candidates::default();
    for event in events(&lines) {
        let categories = event.categories();
        let picked = wanted.iter().all(|name| categories.iter().any(|category| category == name));
        found.categories.extend(categories);
        if !picked {
            continue;
        }
        match event.candidate(owner, now) {
            Ok(Some(candidate)) => found.events.push(candidate),
            Ok(None) => found.ended += 1,
            Err(reason) => found.skipped.push(Skip { name: event.text("SUMMARY"), reason }),
        }
    }
    found.events.sort_by(|a, b| (&a.start, &a.start_time).cmp(&(&b.start, &b.start_time)));
    Ok(found)
}

/// 접은 줄을 펴고 빈 줄을 버린다. 빈칸이나 탭으로 시작하는 줄은 앞줄에 이어진 것이다.
fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        match (line.strip_prefix([' ', '\t']), lines.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ if line.trim().is_empty() => {}
            _ => lines.push(line.to_owned()),
        }
    }
    lines
}

/// `이름;설정=값:내용` 한 줄.
struct Line<'a> {
    name: &'a str,
    settings: &'a str,
    value: &'a str,
}

impl<'a> Line<'a> {
    fn read(line: &'a str) -> Option<Self> {
        // 따옴표 안의 쌍점은 설정의 일부다.
        let mut quoted = false;
        let at = line.find(|c| {
            quoted ^= c == '"';
            c == ':' && !quoted
        })?;
        let (name, settings) = line[..at].split_once(';').unwrap_or((&line[..at], ""));
        Some(Self { name, settings, value: &line[at + 1..] })
    }

    fn is(&self, name: &str, value: &str) -> bool {
        self.name.eq_ignore_ascii_case(name) && self.value.trim().eq_ignore_ascii_case(value)
    }

    /// 한국 시각. 날짜만 있으면 그날 0시다. 이 앱은 분까지만 쓰므로 초는 버린다.
    fn time(&self) -> Result<DateTime, &'static str> {
        const WRONG: &str = "날짜나 시각의 형식이 다릅니다.";
        /// 한국과 시각이 같은 곳. Outlook은 Windows의 이름을 쓴다.
        const SAME: [&str; 4] = ["Asia/Seoul", "Asia/Tokyo", "Korea Standard Time", "Tokyo Standard Time"];
        let digits = |text: &'a str, count| {
            Some(text).filter(|text| text.len() == count && text.bytes().all(|b| b.is_ascii_digit())).ok_or(WRONG)
        };
        let value = self.value.trim();
        let (day, time) = value.split_once('T').map_or((value, None), |(day, time)| (day, Some(time)));
        let day = digits(day, 8)?;
        let day = DateTime::parse_day(&format!("{}-{}-{}", &day[..4], &day[4..6], &day[6..])).ok_or(WRONG)?;
        let Some(time) = time else { return Ok(day) };
        let world = time.strip_suffix('Z');
        let time = digits(world.unwrap_or(time), 6)?;
        let at = day.plus(parse_time(&format!("{}:{}", &time[..2], &time[2..4])).ok_or(WRONG)?);
        if world.is_some() {
            return Ok(at.plus(9 * HOUR));
        }
        let mut settings = self.settings.split(';').filter_map(|setting| setting.split_once('='));
        let zone = settings.find(|(name, _)| name.eq_ignore_ascii_case("TZID")).map(|(_, zone)| zone.trim_matches('"'));
        // 시간대가 없으면 보는 사람의 시각이다.
        let known = zone.is_none_or(|zone| SAME.iter().any(|same| zone.ends_with(same)));
        if known { Ok(at) } else { Err("시간대가 한국 시각이나 세계시(UTC)가 아닙니다.") }
    }
}

struct Event<'a>(Vec<Line<'a>>);

fn events(lines: &[String]) -> Vec<Event<'_>> {
    let (mut events, mut open, mut inside) = (Vec::new(), None, 0);
    for line in lines.iter().filter_map(|line| Line::read(line)) {
        match &mut open {
            None if line.is("BEGIN", "VEVENT") => open = Some(Event(vec![])),
            None => {}
            Some(_) if inside == 0 && line.is("END", "VEVENT") => events.extend(open.take()),
            // 알림(VALARM)처럼 일정 안에 든 묶음에도 이름과 설명이 있다.
            Some(_) if line.name.eq_ignore_ascii_case("BEGIN") => inside += 1,
            Some(_) if line.name.eq_ignore_ascii_case("END") => inside -= 1,
            Some(event) if inside == 0 => event.0.push(line),
            Some(_) => {}
        }
    }
    events
}

impl Event<'_> {
    fn line(&self, name: &str) -> Option<&Line<'_>> {
        self.0.iter().find(|line| line.name.eq_ignore_ascii_case(name))
    }

    fn text(&self, name: &str) -> String {
        plain(self.line(name).map_or("", |line| line.value))
    }

    fn categories(&self) -> Vec<String> {
        let lines = self.0.iter().filter(|line| line.name.eq_ignore_ascii_case("CATEGORIES"));
        let mut names = Vec::new();
        for line in lines {
            // 앞에 \가 붙은 쉼표는 이름의 일부다.
            let mut escaped = false;
            let parts = line.value.split(|c| {
                let split = c == ',' && !escaped;
                escaped = c == '\\' && !escaped;
                split
            });
            names.extend(parts.map(plain).filter(|name| !name.is_empty()));
        }
        names
    }

    /// 이미 끝났으면 None.
    fn candidate(&self, owner: &Owner, now: DateTime) -> Result<Option<Candidate>, &'static str> {
        let has = |name: &str| self.line(name).is_some();
        if self.line("STATUS").is_some_and(|line| line.is("STATUS", "CANCELLED")) {
            return Err("취소된 일정입니다.");
        }
        if has("RRULE") || has("RDATE") || has("RECURRENCE-ID") {
            return Err("되풀이되는 일정은 읽지 못합니다.");
        }
        let first = self.line("DTSTART").ok_or("시작하는 때가 없습니다.")?;
        let start = first.time()?;
        let end = match self.line("DTEND") {
            Some(line) => Some(line.time()?),
            None if has("DURATION") => return Err("끝나는 때를 DURATION으로 적은 일정은 읽지 못합니다."),
            // 날짜만 적은 일정은 하루짜리다.
            None => (!first.value.contains('T')).then(|| start.plus_days(1)),
        };
        // 시작과 끝이 같으면 언제 끝나는지 적지 않은 것이다.
        let end = end.filter(|end| *end != start);
        if end.is_some_and(|end| end < start) {
            return Err("시작하기 전에 끝나는 일정입니다.");
        }
        if end.unwrap_or(start) <= now {
            return Ok(None);
        }
        let (key, name) = (self.text("UID"), self.text("SUMMARY"));
        if key.is_empty() || key.encode_utf16().count() > 200 {
            return Err("일정 키로 쓸 UID가 없거나 200자를 넘습니다.");
        }
        if name.is_empty() {
            return Err("이름이 없습니다.");
        }
        let url = self.line("URL").map(|line| line.value.trim());
        let url = url.filter(|url| url.len() <= 2000 && Address::link(url).is_some());
        let (day, time) =
            (|at: DateTime| at.to_string()[..10].to_owned(), |at: DateTime| format_time(at.time_of_day()));
        Ok(Some(Candidate {
            owner: owner.clone(),
            key,
            name,
            start: day(start),
            start_time: time(start),
            end: end.map(day),
            end_time: end.map(time).filter(|end| *end != time(start)),
            url: url.map(str::to_owned),
        }))
    }
}

/// `\,`, `\;`, `\n`, `\\`를 푼다. 이름은 한 줄이므로 줄바꿈과 이어진 빈칸은 빈칸 하나로 만든다.
fn plain(text: &str) -> String {
    let (mut out, mut chars) = (String::with_capacity(text.len()), text.chars());
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => ' ',
                other => other.unwrap_or('\\'),
            },
            c if c.is_control() => ' ',
            c => c,
        });
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::{Json, to_wire};
    use crate::model::{AppData, Game, Task, TaskKind};
    use crate::ops::Homework;
    use crate::{ics, import};

    const NOW: DateTime = DateTime::day(2026, 12, 24).plus(12 * HOUR);

    fn owner() -> Owner {
        Owner::Preset("galaxy".into())
    }

    fn calendar(events: &[&str]) -> String {
        let events: String = events.iter().map(|lines| format!("BEGIN:VEVENT\n{lines}\nEND:VEVENT\n")).collect();
        format!("BEGIN:VCALENDAR\nVERSION:2.0\n{events}END:VCALENDAR\n").replace('\n', "\r\n")
    }

    /// 일정 하나짜리 달력의 `시작 시각~끝 시각` 또는 빠진 까닭.
    fn period(lines: &str) -> String {
        let found = read(&calendar(&[&format!("UID:u\nSUMMARY:이름\n{lines}")]), &owner(), &[], NOW).unwrap();
        match (found.events.first(), found.skipped.first()) {
            (Some(e), None) => {
                let end = e
                    .end
                    .as_ref()
                    .map_or("?".into(), |end| format!("{end} {}", e.end_time.as_ref().unwrap_or(&e.start_time)));
                format!("{} {}~{end}", e.start, e.start_time)
            }
            (None, Some(skip)) => skip.reason.into(),
            _ => format!("끝남 {}", found.ended),
        }
    }

    #[test]
    fn 고른_분류의_남은_일정만_먼저_시작하는_것부터_돌려준다() {
        let text = calendar(&[
            "UID:late\nSUMMARY:설날 이벤트\nDTSTART:20270120T190000Z\nDTEND:20270127T190000Z\nCATEGORIES:Galaxy,Event",
            "UID:winter@example.com\nSUMMARY:겨울 축제\\, 1부\\n보상 두\n  배\nDTSTART:20261216T190000Z\n\
             DTEND:20270107T145959Z\nURL:https://example.com/notice?a=1\nCATEGORIES:Galaxy,Event\n\
             BEGIN:VALARM\nTRIGGER:-PT1H\nDESCRIPTION:알림\nSUMMARY:알림\nEND:VALARM",
            "UID:banner\nSUMMARY:뽑기\nDTSTART:20261216T190000Z\nDTEND:20270107T190000Z\nCATEGORIES:Galaxy,Banner",
            "UID:other\nSUMMARY:다른 게임\nDTSTART:20261216T190000Z\nDTEND:20270107T190000Z\nCATEGORIES:Harbor\\, Moon,Event",
            "UID:old\nSUMMARY:지난 일정\nDTSTART:20261201T190000Z\nDTEND:20261224T030000Z\nCATEGORIES:Galaxy,Event",
        ]);
        let found = read(&text, &owner(), &["Galaxy", "Event"], NOW).unwrap();
        let winter = r#"{"preset":"galaxy","key":"winter@example.com","name":"겨울 축제, 1부 보상 두 배","start":"2026-12-17","startTime":"04:00","end":"2027-01-07","endTime":"23:59","url":"https://example.com/notice?a=1"}"#;
        let late = r#"{"preset":"galaxy","key":"late","name":"설날 이벤트","start":"2027-01-21","startTime":"04:00","end":"2027-01-28"}"#;
        let rest = r#""ended":1,"skipped":[],"categories":["Banner","Event","Galaxy","Harbor, Moon"]"#;
        assert_eq!(to_wire(&found), format!(r#"{{"events":[{winter},{late}],{rest}}}"#));
        assert_eq!(read(&text, &owner(), &[], NOW).unwrap().events.len(), 4);
        let none = read(&text, &owner(), &["galaxy"], NOW).unwrap();
        assert!(none.events.is_empty() && none.categories.len() == 4, "없는 분류면 고를 수 있는 이름을 보여 준다");
    }

    #[test]
    fn 때를_한국_시각으로_읽고_모르면_뺀다() {
        for (lines, expected) in [
            ("DTSTART:20270101T190000Z\nDTEND:20270102T190000Z", "2027-01-02 04:00~2027-01-03 04:00"),
            ("DTSTART:20270101T190000\nDTEND:20270102T190000", "2027-01-01 19:00~2027-01-02 19:00"),
            (
                "DTSTART;TZID=Asia/Seoul:20270101T190000\nDTEND;TZID=\"Korea Standard Time\":20270101T200000",
                "2027-01-01 19:00~2027-01-01 20:00",
            ),
            ("dtstart;x=\"a:b\";tzid=/x.org/Asia/Tokyo:20270101T190000", "2027-01-01 19:00~?"),
            // 종일 일정의 끝은 마지막 날의 다음 날 0시다.
            ("DTSTART;VALUE=DATE:20270101\nDTEND;VALUE=DATE:20270104", "2027-01-01 00:00~2027-01-04 00:00"),
            ("DTSTART;VALUE=DATE:20270101", "2027-01-01 00:00~2027-01-02 00:00"),
            ("DTSTART:20270101T190000Z\nDTEND:20270101T190030Z", "2027-01-02 04:00~?"),
            ("DTSTART:20261224T030000Z", "끝남 1"),
            ("DTSTART;TZID=America/New_York:20270101T190000", "시간대가 한국 시각이나 세계시(UTC)가 아닙니다."),
            ("DTSTART:20270102T190000Z\nDTEND:20270101T190000Z", "시작하기 전에 끝나는 일정입니다."),
            ("DTSTART:20270101T190000Z\nDURATION:P7D", "끝나는 때를 DURATION으로 적은 일정은 읽지 못합니다."),
            ("DTSTART:20270101T190000Z\nRRULE:FREQ=WEEKLY", "되풀이되는 일정은 읽지 못합니다."),
            ("DTSTART:20270101T190000Z\nSTATUS:CANCELLED", "취소된 일정입니다."),
            ("DTEND:20270101T190000Z", "시작하는 때가 없습니다."),
            ("DTSTART:20270230T190000Z", "날짜나 시각의 형식이 다릅니다."),
            ("DTSTART:20270101T250000Z", "날짜나 시각의 형식이 다릅니다."),
            ("DTSTART:20270101T", "날짜나 시각의 형식이 다릅니다."),
            ("DTSTART:내일", "날짜나 시각의 형식이 다릅니다."),
        ] {
            assert_eq!(period(lines), expected, "{lines}");
        }
        let time = "DTSTART:20270101T190000Z";
        let text = calendar(&[&format!("SUMMARY:키 없음\n{time}"), &format!("UID:u\n{time}")]);
        let found = read(&text, &owner(), &[], NOW).unwrap();
        assert!(found.events.is_empty() && found.skipped.len() == 2 && found.skipped[0].name == "키 없음");
        for broken in ["", "<html></html>", "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:u", &text[..text.len() - 20]] {
            assert!(read(broken, &owner(), &[], NOW).is_err(), "{broken}");
        }
    }

    #[test]
    fn 내보낸_달력을_다시_읽어_그대로_넣는다() {
        let event = |id: &str, start: u32, end: u32| Task {
            id: id.into(),
            name: format!("{id}; 긴 이름을 접어 쓴 일정, 다시 읽으면 한 줄이 된다"),
            kind: TaskKind::Season,
            start_date: Some(DateTime::day(2026, 12, start)),
            end_date: Some(DateTime::day(2026, 12, end)),
            source_url: Some("https://example.com/notice".into()),
            ..Task::default()
        };
        let tasks =
            vec![Task { end_time_override: Some("23:59".into()), ..event("하나", 20, 30) }, event("둘", 26, 31)];
        let game = Game { name: "게임".into(), preset_id: Some("galaxy".into()), tasks, ..Game::default() };
        let found = read(&ics::calendar([&game], false, NOW), &owner(), &[], NOW).unwrap();
        assert_eq!((found.events.len(), found.skipped.len()), (2, 0));
        let mut data = AppData { games: vec![Game { tasks: vec![], ..game.clone() }], ..AppData::default() };
        let mut ops = Homework::open(&mut data).unwrap();
        let list = Json::parse(&format!(r#"{{"events":{}}}"#, to_wire(&found.events))).unwrap();
        assert_eq!(import::apply(&mut ops, &list, NOW).unwrap().created, 2);
        assert_eq!(import::apply(&mut ops, &list, NOW).unwrap().unchanged, 2, "다시 넣어도 늘지 않는다");
        for (new, old) in ops.games()[0].tasks.iter().zip(&game.tasks) {
            assert_eq!(new.name, format!("게임 · {}", old.name));
            assert_eq!((new.start_date, new.end_date), (old.start_date, old.end_date));
            assert_eq!((&new.end_time_override, &new.source_url), (&old.end_time_override, &old.source_url));
        }
    }
}
