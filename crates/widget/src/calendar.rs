//! 이벤트 달력: 기간이 있는 시즌 숙제를 주마다 겹치지 않는 막대로 나누고, 사람이 적은 날짜를 읽는다.

use crate::canvas::Color;
use crate::info::{GameInfo, Section, TaskInfo};
use crate::state::event_order;
use crate::theme;
use dobongque_core::DateTime;

/// 한 주에 겹쳐 그리는 막대의 줄 수. 넘치는 일정은 개수만 적는다.
pub const MAX_LANES: usize = 4;

/// 한 주 안에서 일정 하나가 차지하는 막대.
pub struct Bar<'a> {
    pub task: &'a TaskInfo<'a>,
    /// 게임의 순서. 막대 색을 정한다.
    pub game: usize,
    pub column: usize,
    pub span: usize,
    pub lane: usize,
    pub from_earlier: bool,
    pub to_later: bool,
}

pub struct Week<'a> {
    pub first: DateTime,
    pub bars: Vec<Bar<'a>>,
    pub lanes: usize,
    /// 요일마다 막대로 그리지 못한 일정 수
    pub hidden: [usize; 7],
}

/// 기간이 있는 시즌 숙제와 그 게임의 순서. 시작하기 전에 끝나는 것은 칠할 칸이 없으므로 따로 알린다.
pub fn dated<'a>(games: &'a [GameInfo<'a>]) -> Vec<(usize, &'a TaskInfo<'a>)> {
    let mut events: Vec<_> = games
        .iter()
        .flat_map(|g| g.section(Section::Season).map(|t| (g.index, t)))
        .filter(|(_, t)| t.has_period() && !t.is_reversed)
        .collect();
    // 먼저 시작한 것, 오래 하는 것, 앞에 있는 게임 순으로 위 줄에 놓는다.
    events.sort_by_key(|(game, t)| {
        let (first, last) = t.days();
        (first, std::cmp::Reverse(last), *game)
    });
    events
}

pub fn weeks<'a>(month: DateTime, events: &[(usize, &'a TaskInfo<'a>)]) -> Vec<Week<'a>> {
    let end = month.plus_months(1);
    let mut first = month.plus_days(-(month.weekday() as i64));
    let mut weeks = Vec::new();
    while first < end {
        weeks.push(week(first, events));
        first = first.plus_days(7);
    }
    weeks
}

fn week<'a>(first: DateTime, events: &[(usize, &'a TaskInfo<'a>)]) -> Week<'a> {
    let last = first.plus_days(6);
    let mut week = Week { first, bars: Vec::new(), lanes: 1, hidden: [0; 7] };
    // 줄마다 비어 있는 첫 칸을 기억해 두고, 겹치지 않는 가장 위 줄에 놓는다.
    let mut free = [0; MAX_LANES];
    for &(game, task) in events {
        let (start, end) = task.days();
        // 뒤집힌 기간은 `dated`가 거르지만, 거치지 않고 불러도 칸을 거꾸로 세지 않게 한다.
        if start > end || start > last || end < first {
            continue;
        }
        let day = |at: DateTime| (at.day_number() - first.day_number()) as usize;
        let (from_earlier, to_later) = (start < first, end > last);
        let column = if from_earlier { 0 } else { day(start) };
        let until = if to_later { 7 } else { day(end) + 1 };
        match free.iter().position(|free| *free <= column) {
            Some(lane) => {
                free[lane] = until;
                week.lanes = week.lanes.max(lane + 1);
                week.bars.push(Bar { task, game, column, span: until - column, lane, from_earlier, to_later });
            }
            None => week.hidden[column..until].iter_mut().for_each(|n| *n += 1),
        }
    }
    week
}

/// 달력 아래 목록: 고른 날(없으면 보고 있는 달)에 걸친 일정.
pub fn listed<'a>(
    month: DateTime,
    day: Option<DateTime>,
    events: &[(usize, &'a TaskInfo<'a>)],
) -> Vec<(usize, &'a TaskInfo<'a>)> {
    let (from, to) = day.map_or((month, month.plus_months(1).plus_days(-1)), |day| (day, day));
    let mut listed: Vec<_> = events
        .iter()
        .copied()
        .filter(|(_, t)| {
            let (first, last) = t.days();
            first <= to && last >= from
        })
        .collect();
    listed.sort_by_key(|(_, t)| event_order(t));
    listed
}

/// 막대의 색과 글자.
pub struct BarLook {
    pub text: String,
    pub back: Color,
    pub color: Color,
    /// 시작하는 칸의 왼쪽 띠. 옅게 깐 막대가 어느 게임 것인지 또렷한 색으로 알려 준다.
    pub edge: Option<Color>,
    pub bold: bool,
}

impl Bar<'_> {
    pub fn look(&self) -> BarLook {
        let task = self.task;
        let (color, name) = (theme::event(self.game), &task.task.name);
        let look = |color: Color, back, text, edge| BarLook {
            text: name.clone(),
            back: color.with_alpha(back),
            color: color.with_alpha(text),
            edge: Some(color.with_alpha(edge)),
            bold: false,
        };
        let mut look = if task.is_done() {
            BarLook { text: format!("✓ {name}"), ..look(color, 0x1C, theme::bar_alpha(0xA6), 0x66) }
        } else if task.is_ended() {
            // 놓친 일정
            look(theme::muted(), 0x1E, theme::bar_alpha(0xB8), 0x66)
        } else if task.is_upcoming() {
            look(color, 0x26, theme::bar_alpha(0xD9), 0x99)
        } else if task.is_urgent() {
            // 하루도 안 남은 일정만 꽉 채운 붉은 막대로 눈에 띄게 한다.
            BarLook { text: name.clone(), back: theme::urgent(), color: theme::on_color(), edge: None, bold: true }
        } else {
            // 지금 할 수 있는 일정: 게임 색을 깔고 글자는 그 색을 또렷하게 올려 쓴다.
            BarLook { color: theme::bar_text(color), bold: true, ..look(color, 0x57, 0xFF, 0xFF) }
        };
        // 막대 색은 게임을 구분하는 데 쓰므로, 곧 끝나는 일정은 이름 앞에 남은 날만 적는다.
        // 한 칸에는 둘 다 들어가지 않으므로 이름만 적는다.
        if let Some(days) = task.days_left().filter(|_| self.span > 1) {
            look.text = format!("{days} {name}");
        }
        if self.from_earlier {
            look.edge = None;
        }
        look
    }
}

/// 여러 형식의 날짜를 읽는다: 2026-12-24, 12/24, 12.24, 12월 24일.
///
/// 연도를 생략하면 `near`에 가장 가까운 해로 읽는다. `from`이 있으면 그 날이나 그보다 뒤인 해를 고른다
/// (12/20 ~ 1/7처럼 해를 넘기는 기간).
pub fn read_day(text: &str, near: DateTime, from: Option<DateTime>) -> Option<DateTime> {
    let numbers: Vec<i32> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| if part.len() <= 4 { part.parse().ok() } else { None })
        .collect::<Option<_>>()?;
    let make = |year: i32, month: i32, day: i32| {
        let valid = (2000..=2100).contains(&year);
        DateTime::from_ymd(year, month as u32, day as u32).filter(|_| valid)
    };
    match numbers[..] {
        [year, month, day] => make(if year < 100 { 2000 + year } else { year }, month, day),
        [month, day] => {
            let year = near.ymd().0;
            [year, year - 1, year + 1]
                .into_iter()
                .filter_map(|year| make(year, month, day))
                .filter(|date| from.is_none_or(|from| *date >= from.date()))
                .min_by_key(|date| date.since(near).abs())
        }
        _ => None,
    }
}

/// "2026-12-24"
pub fn write_day(date: DateTime) -> String {
    let (year, month, day) = date.ymd();
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dobongque_core::time::HOUR;
    use dobongque_core::{Game, Task, TaskKind};

    const NOW: DateTime = DateTime::day(2026, 12, 24).plus(12 * HOUR);

    fn event(name: &str, start: Option<(u32, u32)>, end: Option<(u32, u32)>) -> Task {
        let day = |at: Option<(u32, u32)>| at.map(|(m, d)| DateTime::day(if m == 1 { 2027 } else { 2026 }, m, d));
        Task {
            name: name.into(),
            kind: TaskKind::Season,
            start_date: day(start),
            end_date: day(end),
            ..Task::default()
        }
    }

    fn game(tasks: Vec<Task>) -> Game {
        Game { reset_time: "00:00".into(), tasks, ..Game::default() }
    }

    #[test]
    fn 겹치는_일정은_아래_줄로_내려간다() {
        let games = [
            game(vec![event("짧은", Some((12, 21)), Some((12, 23))), event("긴", Some((12, 21)), Some((1, 5)))]),
            game(vec![event("없음", None, None), event("뒤", Some((12, 23)), Some((12, 26)))]),
        ];
        let games = GameInfo::all(&games, NOW);
        let events = dated(&games);
        assert_eq!(events.iter().map(|(_, t)| t.task.name.as_str()).collect::<Vec<_>>(), ["긴", "짧은", "뒤"]);
        let weeks = weeks(DateTime::day(2026, 12, 1), &events);
        assert_eq!((weeks.len(), weeks[0].first), (5, DateTime::day(2026, 11, 29)));
        assert!(weeks[..3].iter().all(|w| w.bars.is_empty() && w.lanes == 1));
        let bars = |w: &Week| -> Vec<_> { w.bars.iter().map(|b| (b.column, b.span, b.lane, b.game)).collect() };
        // 자정에 끝나는 일정은 전날까지 칠하므로 "짧은"이 끝난 23일에 "뒤"가 같은 줄에 들어간다.
        assert_eq!(bars(&weeks[3]), [(1, 6, 0, 0), (1, 2, 1, 0), (3, 3, 1, 1)]);
        assert!(weeks[3].bars[0].to_later && !weeks[3].bars[0].from_earlier && weeks[3].lanes == 2);
        assert_eq!(bars(&weeks[4]), [(0, 7, 0, 0)]);
        assert!(weeks[4].bars[0].from_earlier && weeks[4].bars[0].look().edge.is_none());
    }

    #[test]
    fn 줄이_모자라면_개수만_센다() {
        let tasks = (0..6).map(|i| event(&i.to_string(), Some((12, 1)), Some((12, 3 + i)))).collect();
        let games = [game(tasks)];
        let games = GameInfo::all(&games, NOW);
        let weeks = weeks(DateTime::day(2026, 12, 1), &dated(&games));
        // 오래 하는 것부터 네 줄을 쓰고 짧은 두 개가 밀려난다.
        assert_eq!((weeks[0].lanes, weeks[0].bars.len(), weeks[0].hidden), (4, 4, [0, 0, 2, 2, 1, 0, 0]));
        assert_eq!(weeks[1].hidden, [0; 7]);
    }

    #[test]
    fn 끝이_없는_일정과_고른_날의_목록() {
        let tasks = vec![
            event("끝없음", Some((12, 30)), None),
            event("진행", Some((12, 1)), Some((12, 28))),
            event("지난", Some((12, 1)), Some((12, 24))),
        ];
        let games = [game(tasks)];
        let games = GameInfo::all(&games, NOW);
        let events = dated(&games);
        let month = DateTime::day(2026, 12, 1);
        let names =
            |list: Vec<(usize, &TaskInfo)>| -> Vec<String> { list.iter().map(|(_, t)| t.task.name.clone()).collect() };
        assert_eq!(names(listed(month, None, &events)), ["진행", "끝없음", "지난"]);
        assert_eq!(names(listed(month, Some(DateTime::day(2026, 12, 24)), &events)), ["진행"]);
        assert_eq!(names(listed(DateTime::day(2027, 5, 1), None, &events)), ["끝없음"]);
        let bars = weeks(DateTime::day(2027, 5, 1), &events);
        assert!(bars.iter().all(|w| w.bars.len() == 1 && w.bars[0].span == 7));
    }

    #[test]
    fn 뒤집힌_기간은_달력에_올리지_않는다() {
        let until = |name: &str, time: &str| Task {
            end_time_override: Some(time.into()),
            ..event(name, Some((12, 26)), Some((12, 26)))
        };
        let tasks = vec![until("뒤집힌", "08:00"), until("하루", "10:00")];
        let games = [Game { reset_time: "09:00".into(), ..game(tasks) }];
        let games = GameInfo::all(&games, NOW);
        let events = dated(&games);
        assert_eq!(events.iter().map(|(_, t)| t.task.name.as_str()).collect::<Vec<_>>(), ["하루"]);
        assert_eq!(weeks(DateTime::day(2026, 12, 1), &events).iter().map(|w| w.bars.len()).sum::<usize>(), 1);
    }

    #[test]
    fn 뒤집힌_기간을_바로_넘겨도_건너뛴다() {
        let long = |i: u32| event(&i.to_string(), Some((12, 1)), Some((1, 5)));
        let reversed = event("뒤집힌", Some((12, 26)), Some((12, 22)));
        let first = DateTime::day(2026, 12, 20);
        // 빈 줄이 있을 때와, 줄이 모두 차서 개수만 셀 때.
        for lanes in [1, MAX_LANES] {
            let mut tasks: Vec<_> = (0..lanes as u32).map(long).collect();
            tasks.push(reversed.clone());
            let games = [game(tasks)];
            let games = GameInfo::all(&games, NOW);
            let events: Vec<_> = games[0].tasks.iter().map(|t| (0, t)).collect();
            assert!(events[lanes].1.is_reversed);
            let week = week(first, &events);
            assert_eq!((week.bars.len(), week.lanes, week.hidden), (lanes, lanes, [0; 7]));
            assert!(week.bars.iter().all(|bar| bar.span == 7 && !bar.task.is_reversed));
            assert!(weeks(DateTime::day(2026, 12, 1), &events).iter().all(|w| w.hidden == [0; 7]));
        }
    }

    #[test]
    fn 막대는_상태마다_다르게_보인다() {
        let done = Task { done_at: Some(NOW), ..event("완료", Some((12, 20)), Some((12, 30))) };
        let tasks = vec![
            done,
            event("지난", Some((12, 20)), Some((12, 23))),
            event("예정", Some((12, 25)), Some((12, 30))),
            event("급함", Some((12, 20)), Some((12, 25))),
            event("곧", Some((12, 20)), Some((12, 28))),
            event("진행", Some((12, 20)), Some((1, 9))),
        ];
        let games = [game(tasks)];
        let games = GameInfo::all(&games, NOW);
        let bar = |name: &str, span| {
            let task = games[0].tasks.iter().find(|t| t.task.name == name).unwrap();
            Bar { task, game: 1, column: 0, span, lane: 0, from_earlier: false, to_later: false }.look()
        };
        let look = |name: &str| bar(name, 2);
        let game = theme::event(1);
        assert_eq!((look("완료").text.as_str(), look("완료").back), ("✓ 완료", game.with_alpha(0x1C)));
        assert_eq!(look("지난").back, theme::muted().with_alpha(0x1E));
        assert_eq!((look("예정").back, look("예정").bold), (game.with_alpha(0x26), false));
        assert_eq!((look("급함").back, look("급함").edge, look("급함").text), (theme::urgent(), None, "급함".into()));
        assert_eq!((look("곧").text, look("곧").edge), ("D-3 곧".into(), Some(game)));
        assert_eq!((bar("곧", 1).text, bar("완료", 1).text), ("곧".into(), "✓ 완료".into()));
        assert_eq!(
            (look("진행").text, look("진행").back, look("진행").bold),
            ("진행".into(), game.with_alpha(0x57), true)
        );
    }

    #[test]
    fn 사람이_적은_날짜를_읽는다() {
        let day = |y, m, d| Some(DateTime::day(y, m, d));
        let read = |text| read_day(text, NOW, None);
        for text in ["2026-12-24", "26.12.24", "12/24", " 12.24 ", "12월 24일", "2026년 12월 24일"] {
            assert_eq!(read(text), day(2026, 12, 24), "{text}");
        }
        // 가장 가까운 해를 고른다.
        assert_eq!((read("1/7"), read("7/1")), (day(2027, 1, 7), day(2026, 7, 1)));
        assert_eq!(read_day("12/20", NOW, day(2026, 12, 21)), day(2027, 12, 20));
        assert_eq!(read_day("1/7", DateTime::day(2026, 1, 3), day(2026, 1, 8)), day(2027, 1, 7));
        // 하루짜리 일정은 시작한 날에 끝난다.
        assert_eq!(read_day("12/24", NOW, day(2026, 12, 24)), day(2026, 12, 24));
        for text in ["", "24", "2/30", "13/1", "20261224", "1999-1-1", "2101-1-1", "1/2/3/4", "내일"] {
            assert_eq!(read(text), None, "{text}");
        }
        assert_eq!(read("2028-2-29").map(write_day).as_deref(), Some("2028-02-29"));
    }
}
