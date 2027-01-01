//! 시즌 숙제를 다른 달력 앱이 읽는 iCalendar(RFC 5545)로 쓴다.

use crate::clock;
use crate::model::{Game, SeasonPhase, Task, TaskKind};
use crate::time::{DateTime, HOUR};
use std::fmt::Write;

/// 진행 중이거나 앞으로 시작할 일정을 담는다. 기간이 없는 숙제는 날짜를 알 수 없어 빼고, 시작하기 전에 끝나는 것은
/// 달력 앱마다 다르게 그리거나 달력을 통째로 거부하므로 뺀다.
pub fn calendar<'a>(games: impl IntoIterator<Item = &'a Game>, undone_only: bool, now: DateTime) -> String {
    let mut out = Lines(String::new());
    out.line("BEGIN", "VCALENDAR");
    out.line("VERSION", "2.0");
    out.line("PRODID", "-//DobongQue//DobongQue//KO");
    out.line("CALSCALE", "GREGORIAN");
    out.line("METHOD", "PUBLISH");
    out.line("X-WR-CALNAME", "게임 일정");
    out.line("X-WR-TIMEZONE", "Asia/Seoul");
    out.line("REFRESH-INTERVAL;VALUE=DURATION", "PT1H");
    out.line("X-PUBLISHED-TTL", "PT1H");
    for game in games {
        for task in game.tasks.iter().filter(|task| task.kind == TaskKind::Season) {
            let ended = clock::phase(game, task, now) == SeasonPhase::Ended;
            if !ended && !clock::is_reversed(game, task) && !(undone_only && clock::is_done(game, task, now)) {
                event(&mut out, game, task, now);
            }
        }
    }
    out.line("END", "VCALENDAR");
    out.0
}

fn event(out: &mut Lines, game: &Game, task: &Task, now: DateTime) {
    // 한쪽 때만 아는 일정은 그때를 한 시간으로 표시한다. 끝없이 긴 막대로 그리면 달력이 가려진다.
    let (from, to, mark) = match (clock::season_start(game, task), clock::season_end(game, task)) {
        (Some(from), Some(to)) => (from, to, ""),
        (Some(from), None) => (from, from.plus(HOUR), " (시작)"),
        (None, Some(to)) => (to.plus(-HOUR), to, " (종료)"),
        (None, None) => return,
    };
    let done = if clock::is_done(game, task, now) { "✓ " } else { "" };
    out.line("BEGIN", "VEVENT");
    // 전의 프로그램 이름이지만, 바꾸면 이미 가져간 달력에 같은 일정이 하나 더 생긴다.
    out.line("UID", &format!("{}@homework-widget", task.id));
    out.line("DTSTAMP", &utc(now));
    out.line("DTSTART", &utc(from));
    out.line("DTEND", &utc(to));
    out.text("SUMMARY", &format!("{done}{} · {}{mark}", game.name, task.name));
    let video = task.video.as_ref().map(|url| format!("영상: {url}"));
    let about: Vec<_> = [task.note.clone(), video].into_iter().flatten().collect();
    if !about.is_empty() {
        out.text("DESCRIPTION", &about.join("\n"));
    }
    if let Some(url) = &task.source_url {
        out.line("URL", url);
    }
    // 일정이 있다고 바쁜 때로 보이지 않게 한다.
    out.line("TRANSP", "TRANSPARENT");
    out.line("END", "VEVENT");
}

/// 저장된 시각은 한국 시각이다.
fn utc(at: DateTime) -> String {
    let at = at.plus(-9 * HOUR);
    let (year, month, day) = at.ymd();
    format!("{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z", at.hour(), at.minute(), at.second())
}

struct Lines(String);

impl Lines {
    /// 한 줄은 75바이트까지다. 넘으면 글자를 쪼개지 않고 접어서, 다음 줄을 빈칸으로 시작한다.
    fn line(&mut self, name: &str, value: &str) {
        let mut used = 0;
        let _ = write!(self.0, "{name}:");
        used += name.len() + 1;
        for c in value.chars().filter(|c| !c.is_control()) {
            if used + c.len_utf8() > 75 {
                self.0.push_str("\r\n ");
                used = 1;
            }
            self.0.push(c);
            used += c.len_utf8();
        }
        self.0.push_str("\r\n");
    }

    fn text(&mut self, name: &str, value: &str) {
        let mut safe = String::with_capacity(value.len());
        for c in value.chars() {
            match c {
                '\n' => safe.push_str("\\n"),
                '\\' | ';' | ',' => safe.extend(['\\', c]),
                _ => safe.push(c),
            }
        }
        self.line(name, &safe);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::set_count;

    const NOW: DateTime = DateTime::day(2026, 12, 24).plus(12 * HOUR);

    fn event(name: &str, start: Option<u32>, end: Option<u32>) -> Task {
        let day = |day: Option<u32>| day.map(|day| DateTime::day(2026, 12, day));
        Task {
            id: name.into(),
            name: name.into(),
            kind: TaskKind::Season,
            start_date: day(start),
            end_date: day(end),
            ..Task::default()
        }
    }

    #[test]
    fn 남은_일정만_세계시로_적는다() {
        let mut tasks = vec![
            Task {
                end_time_override: Some("23:59".into()),
                note: Some("첫 줄; 둘,\n셋\\".into()),
                video: Some("https://youtu.be/1".into()),
                source_url: Some("https://a.b/c?d=1,2".into()),
                ..event("진행", Some(20), Some(26))
            },
            event("예정", Some(30), None),
            event("마감", None, Some(31)),
            event("끝난 것", Some(1), Some(24)),
            event("상시", None, None),
            Task { id: "일일".into(), ..Task::default() },
        ];
        set_count(&mut tasks[1], 1, NOW);
        let game = Game { name: "게임".into(), tasks, ..Game::default() };
        let text = calendar([&game], false, NOW);
        assert!(text.starts_with("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n") && text.ends_with("END:VCALENDAR\r\n"));
        assert_eq!(text.matches("BEGIN:VEVENT").count(), 3);
        for line in [
            "UID:진행@homework-widget",
            "DTSTAMP:20261224T030000Z",
            "DTSTART:20261219T200000Z",
            "DTEND:20261226T145900Z",
            "SUMMARY:게임 · 진행",
            "DESCRIPTION:첫 줄\\; 둘\\,\\n셋\\\\\\n영상: https://youtu.be/1",
            "URL:https://a.b/c?d=1,2",
            "SUMMARY:✓ 게임 · 예정 (시작)",
            "SUMMARY:게임 · 마감 (종료)",
            "DTEND:20261230T200000Z",
        ] {
            assert!(text.contains(&format!("\r\n{line}\r\n")), "{line}\n{text}");
        }
        assert_eq!(calendar([&game], true, NOW).matches("BEGIN:VEVENT").count(), 2);
        // 게임의 09:00에 시작하는데 08:00에 끝나는 일정은 빼고 나머지는 그대로 준다.
        let until =
            |name: &str, time: &str| Task { end_time_override: Some(time.into()), ..event(name, Some(26), Some(26)) };
        let tasks = vec![until("뒤집힌", "08:00"), until("하루", "10:00")];
        let text = calendar([&Game { reset_time: "09:00".into(), tasks, ..game }], false, NOW);
        assert!(text.matches("BEGIN:VEVENT").count() == 1 && text.contains("SUMMARY:게임 · 하루\r\n"));
    }

    #[test]
    fn 긴_줄은_글자를_쪼개지_않고_접는다() {
        let long = "겨울 이벤트 ".repeat(20);
        let game =
            Game { name: "게임".into(), tasks: vec![event(long.trim(), Some(20), Some(26))], ..Game::default() };
        let text = calendar([&game], false, NOW);
        assert!(text.split("\r\n").all(|line| line.len() <= 75));
        assert!(text.replace("\r\n ", "").contains(&format!("SUMMARY:게임 · {}\r\n", long.trim())));
        // 줄바꿈 문자로 다른 항목을 끼워 넣을 수 없다.
        let game = Game { name: "가\r\nURL:x".into(), tasks: vec![event("나", Some(20), None)], ..Game::default() };
        assert!(!calendar([&game], false, NOW).contains("\nURL:x"));
    }
}
