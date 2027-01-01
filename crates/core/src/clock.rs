//! 숙제가 초기화되는 때와 지금의 상태. 초기화 시각 정각은 새 주기에 속한다.

use crate::model::{Game, SeasonPhase, Task, TaskKind, Weekday};
use crate::time::{DAY, DateTime, HOUR, MINUTE, days_in_month, parse_time};

const FALLBACK_TIME: i64 = 5 * HOUR;

pub fn last_daily(now: DateTime, time: i64) -> DateTime {
    let today = now.date().plus(time);
    if today <= now { today } else { today.plus_days(-1) }
}

pub fn last_weekly(now: DateTime, time: i64, day: Weekday) -> DateTime {
    let back = (now.weekday() + 7 - day as u32) % 7;
    let candidate = now.date().plus_days(-(back as i64)).plus(time);
    if candidate <= now { candidate } else { candidate.plus_days(-7) }
}

/// `at`이 있는 달에서 `months`달 뒤의 `day`일. 그 날짜가 없는 달은 말일이다.
fn month_day(at: DateTime, months: i32, day: i32) -> DateTime {
    let (_, _, today) = at.ymd();
    let first = at.date().plus_days(1 - today as i64).plus_months(months);
    let (year, month, _) = first.ymd();
    first.plus_days(day.clamp(1, days_in_month(year, month) as i32) as i64 - 1)
}

pub fn is_done(game: &Game, task: &Task, now: DateTime) -> bool {
    current_count(game, task, now) >= task.target
}

/// 이번 주기에 유효한 횟수. 지난 주기의 기록은 파일에 남아 있어도 0이다.
pub fn current_count(game: &Game, task: &Task, now: DateTime) -> i32 {
    let last = last_reset(game, task, now);
    // 구버전 파일에는 완료 시각만 있다.
    if task.done_at >= Some(last) {
        task.target
    } else if task.counted_at >= Some(last) {
        task.count.clamp(0, task.target)
    } else {
        0
    }
}

pub fn set_count(task: &mut Task, count: i32, now: DateTime) {
    task.count = count.clamp(0, task.target);
    task.counted_at = Some(now);
    task.done_at = (task.count == task.target).then_some(now);
}

/// 목표를 바꾼 숙제의 횟수를 새 목표에 맞춘다. 새 요일, 날짜, 주기와 목표를 모두 적은 **뒤에** 부른다.
/// 진행한 것이 아니므로 시각을 새로 적지 않는다. 그래야 다른 기기에서 실제로 한 것보다 늦은 기록이 되지 않는다.
pub fn retarget(game: &Game, task: &mut Task, old_target: i32, now: DateTime) {
    if task.target == old_target {
        return;
    }
    let last = last_reset(game, task, now);
    let current = |at: &DateTime| *at >= last;
    if task.done_at.as_ref().is_some_and(current) {
        if task.target > old_target {
            task.count = old_target;
            // 구버전 파일에는 완료 시각만 새것일 수 있다.
            task.counted_at = task.counted_at.filter(current).or(task.done_at);
            task.done_at = None;
        } else {
            task.count = task.target;
        }
    } else if task.counted_at.as_ref().is_some_and(current) {
        task.count = task.count.clamp(0, old_target.max(0));
        if task.target <= task.count {
            task.count = task.target;
            task.done_at = task.counted_at;
        }
    }
    // 지난 주기의 기록은 그대로 둔다. 요일을 되돌리면 다시 이번 주기의 것이 된다.
}

pub fn last_reset(game: &Game, task: &Task, now: DateTime) -> DateTime {
    last_boundary(game, task.kind, Some(task), now)
}

/// 다음에 저절로 상태가 바뀌는 시각. 시즌 숙제는 시작 전이면 시작 시각, 진행 중이면 종료 시각이고
/// 기간이 없거나 이미 끝났으면 `DateTime::MAX`다.
pub fn next_reset(game: &Game, task: &Task, now: DateTime) -> DateTime {
    if task.kind != TaskKind::Season {
        return advance(last_reset(game, task, now), task.kind, Some(task));
    }
    let later = |at: &DateTime| *at > now;
    season_start(game, task).filter(later).or_else(|| season_end(game, task).filter(later)).unwrap_or(DateTime::MAX)
}

/// 이 숙제를 늦어도 언제까지 해야 하는지. 입장 마감(`Task::cutoff_minutes`)이 없으면 다음 초기화와 같다.
/// 마감이 지나도 초기화될 때까지는 지난 마감 시각을 돌려준다.
pub fn effective_deadline(game: &Game, task: &Task, now: DateTime) -> DateTime {
    let next = next_reset(game, task, now);
    let cutoff = task.cutoff_minutes.filter(|_| task.kind != TaskKind::Season);
    cutoff.map_or(next, |minutes| next.plus(-i64::from(minutes) * MINUTE))
}

/// 못 끝낸 채 입장이 마감되어 초기화를 기다리는 숙제인지.
pub fn is_past_cutoff(game: &Game, task: &Task, now: DateTime) -> bool {
    task.kind != TaskKind::Season
        && task.cutoff_minutes.is_some()
        && !is_done(game, task, now)
        && now >= effective_deadline(game, task, now)
}

/// 개별 설정이 없는 숙제의 다음 초기화.
pub fn next_reset_of(game: &Game, kind: TaskKind, now: DateTime) -> DateTime {
    advance(last_boundary(game, kind, None, now), kind, None)
}

// ───── 시즌 숙제의 기간 ─────

fn season_time(game: &Game, task: &Task) -> i64 {
    task.reset_time_override.as_deref().and_then(parse_time).unwrap_or_else(|| game_time(game))
}

fn season_day(task: &Task, day: Option<DateTime>) -> Option<DateTime> {
    day.filter(|_| task.kind == TaskKind::Season).map(DateTime::date)
}

/// 시작일의 초기화 시각.
pub fn season_start(game: &Game, task: &Task) -> Option<DateTime> {
    season_day(task, task.start_date).map(|day| day.plus(season_time(game, task)))
}

/// 종료일의 종료 시각. 따로 정하지 않았으면 시작하는 시각과 같다.
pub fn season_end(game: &Game, task: &Task) -> Option<DateTime> {
    let own = task.end_time_override.as_deref().and_then(parse_time);
    season_day(task, task.end_date).map(|day| day.plus(own.unwrap_or_else(|| season_time(game, task))))
}

/// 시즌 숙제가 시작한 뒤에 끝나는지. 하루짜리 이벤트는 끝나는 시각을 따로 정해야 한다.
/// 시작하는 시각을 게임에서 가져오는데 게임을 모르면(None) 맞는 것으로 본다.
/// 주기를 바꾼 숙제에는 쓰지 않는 기간이 남아 있을 수 있으므로 시즌이 아니면 보지 않는다.
pub fn is_forward(task: &Task, game: Option<&Game>) -> bool {
    let (Some(start), Some(end)) = (season_day(task, task.start_date), season_day(task, task.end_date)) else {
        return true;
    };
    if start != end {
        return start < end;
    }
    let time = |text: &Option<String>| text.as_deref().and_then(parse_time);
    let from = time(&task.reset_time_override).or_else(|| game.map(game_time));
    time(&task.end_time_override).is_some_and(|to| from.is_none_or(|from| from < to))
}

/// 시작하기 전에 끝나서 한 번도 열리지 않는 일정인지. 저장할 때 막지만 옛 파일에는 남아 있을 수 있다.
pub fn is_reversed(game: &Game, task: &Task) -> bool {
    !is_forward(task, Some(game))
}

/// 화면에서 이 숙제의 초기화를 따로 적을지. 게임의 일일 초기화를 그대로 따르고 입장 마감도 없는 일일 숙제만 false다.
pub fn has_own_reset(game: &Game, task: &Task, now: DateTime) -> bool {
    task.kind != TaskKind::Daily
        || task.cutoff_minutes.is_some()
        || next_reset(game, task, now) != next_reset_of(game, TaskKind::Daily, now)
}

pub fn phase(game: &Game, task: &Task, now: DateTime) -> SeasonPhase {
    if season_end(game, task).is_some_and(|end| end <= now) {
        SeasonPhase::Ended
    } else if season_start(game, task).is_some_and(|start| start > now) {
        SeasonPhase::Upcoming
    } else {
        SeasonPhase::Active
    }
}

/// 지금 할 수 있는 숙제인지. 시작 전이거나 끝난 시즌 숙제만 false다.
pub fn is_active(game: &Game, task: &Task, now: DateTime) -> bool {
    phase(game, task, now) == SeasonPhase::Active
}

/// 오늘까지 해야 하는 숙제인지 (완료 여부와 무관). 일일 숙제는 항상 해당하고, 나머지는 오늘이 끝나기 전에
/// 초기화되거나 끝나거나 입장이 마감되는 것만 해당한다.
pub fn is_due_today(game: &Game, task: &Task, now: DateTime) -> bool {
    task.kind == TaskKind::Daily
        || is_active(game, task, now) && effective_deadline(game, task, now) <= end_of_today(game, now)
}

/// 진행 중인 시즌 숙제를 할 수 있는 날이 오늘 말고 며칠 더 남았는지. 마지막 날이면 0, 종료일이 없거나 진행 중이 아니면 None.
pub fn season_days_left(game: &Game, task: &Task, now: DateTime) -> Option<i32> {
    let end = season_end(game, task).filter(|_| is_active(game, task, now))?;
    let left = end.since(end_of_today(game, now)).max(0);
    Some(((left + DAY - 1) / DAY) as i32)
}

/// 시즌 숙제가 곧 끝나는지 (오늘을 포함해 할 수 있는 날이 7일 이하). 완료 여부와 무관하다.
pub fn is_ending_soon(game: &Game, task: &Task, now: DateTime) -> bool {
    season_days_left(game, task, now).is_some_and(|days| days <= 6)
}

// 게임의 하루는 자정이 아니라 일일 초기화 시각에 바뀐다. 다만 초기화 직후의 이른 아침(09시까지)에 끝나는 것은
// 전날 밤이 사실상 마지막 기회이므로 전날까지로 본다 (예: 05시 초기화 게임에서 07시에 끝나는 이벤트).
fn end_of_today(game: &Game, now: DateTime) -> DateTime {
    let reset = next_reset_of(game, TaskKind::Daily, now);
    reset.max(reset.date().plus(9 * HOUR))
}

fn game_time(game: &Game) -> i64 {
    parse_time(&game.reset_time).unwrap_or(FALLBACK_TIME)
}

fn last_boundary(game: &Game, kind: TaskKind, task: Option<&Task>, now: DateTime) -> DateTime {
    // 시즌 숙제는 사용자가 직접 체크를 해제할 때까지 완료 상태를 유지한다.
    // 시작일이 있으면 시작 시각부터 새 시즌이므로 그 전의 체크는 반영하지 않는다.
    if kind == TaskKind::Season {
        let start = task.and_then(|t| season_start(game, t));
        return start.filter(|at| *at <= now).unwrap_or(DateTime::MIN);
    }

    let own = task.and_then(|t| t.reset_time_override.as_deref()).and_then(parse_time);
    let monthly = || game.monthly_reset_time.as_deref().filter(|_| kind == TaskKind::Monthly).and_then(parse_time);
    let time = own.or_else(monthly).unwrap_or_else(|| game_time(game));
    match kind {
        TaskKind::Weekly => last_weekly(now, time, task.and_then(|t| t.reset_weekday).unwrap_or(game.weekly_reset_day)),
        TaskKind::Monthly => {
            let this = month_day(now, 0, reset_day(task)).plus(time);
            if this <= now { this } else { month_day(now, -1, reset_day(task)).plus(time) }
        }
        TaskKind::Biweekly => {
            // 기준일이 없으면 2001년 첫 주의 주간 초기화 요일부터 2주마다 갱신한다.
            let anchor = task
                .and_then(|t| t.biweekly_anchor)
                .or(game.biweekly_anchor)
                .unwrap_or_else(|| DateTime::day(2001, 1, 1).plus_days((game.weekly_reset_day as i64 + 6) % 7));
            let last = last_daily(now, time);
            // 기준일 이전에도 나머지를 0~13으로 맞춘다.
            last.plus_days(-(last.day_number() - anchor.day_number()).rem_euclid(14))
        }
        TaskKind::Daily | TaskKind::Season => last_daily(now, time),
    }
}

fn reset_day(task: Option<&Task>) -> i32 {
    task.and_then(|t| t.reset_day).unwrap_or(1)
}

fn advance(last: DateTime, kind: TaskKind, task: Option<&Task>) -> DateTime {
    match kind {
        TaskKind::Daily => last.plus_days(1),
        TaskKind::Weekly => last.plus_days(7),
        // 말일로 당겨진 달에서도 원래 날짜로 돌아간다 (1월 31일 → 2월 28일 → 3월 31일).
        TaskKind::Monthly => month_day(last, 1, reset_day(task)).plus(last.time_of_day()),
        TaskKind::Biweekly => last.plus_days(14),
        TaskKind::Season => DateTime::MAX,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::PRESETS;
    use crate::time::{MINUTE, SECOND, format_time};
    use TaskKind::*;

    fn at(year: i32, month: u32, day: u32, hour: i64, minute: i64) -> DateTime {
        DateTime::day(year, month, day).plus(hour * HOUR + minute * MINUTE)
    }

    fn task(kind: TaskKind) -> Task {
        Task { kind, ..Task::default() }
    }

    fn preset(id: &str) -> Game {
        PRESETS.iter().find(|p| p.id == id).unwrap().create_game()
    }

    fn named(game: &Game, name: &str) -> Task {
        game.tasks.iter().find(|t| t.name.starts_with(name)).unwrap().clone()
    }

    #[track_caller]
    fn boundary(game: &Game, mut task: Task, previous: DateTime, at: DateTime, next: DateTime) {
        let before = at.plus(-1);
        for (now, last, coming) in [(before, previous, at), (at, at, next), (at.plus(1), at, next)] {
            assert_eq!(last_reset(game, &task, now), last, "{} {now}", task.name);
            assert_eq!(next_reset(game, &task, now), coming, "{} {now}", task.name);
        }
        task.done_at = Some(before);
        assert!(is_done(game, &task, before) && !is_done(game, &task, at));
        task.done_at = Some(at);
        assert!(is_done(game, &task, at) && !is_done(game, &task, next));
        task.done_at = None;
        assert!(!is_done(game, &task, at));
    }

    #[test]
    fn 주기별_초기화_경계() {
        let custom = Game { reset_time: "04:37".into(), weekly_reset_day: Weekday::Sunday, ..Game::default() };
        let d = |y, m, d| at(y, m, d, 4, 37);
        boundary(&custom, task(Daily), d(2024, 2, 28), d(2024, 2, 29), d(2024, 3, 1));
        boundary(&custom, task(Weekly), d(2023, 12, 24), d(2023, 12, 31), d(2024, 1, 7));
        boundary(&custom, task(Biweekly), d(2000, 12, 24), d(2001, 1, 7), d(2001, 1, 21));
        boundary(&custom, task(Monthly), d(2023, 12, 1), d(2024, 1, 1), d(2024, 2, 1));
        boundary(&custom, task(Monthly), d(2024, 2, 1), d(2024, 3, 1), d(2024, 4, 1));
        let early = Task {
            biweekly_anchor: Some(DateTime::day(2027, 1, 15)),
            reset_time_override: Some("07:20".into()),
            ..task(Biweekly)
        };
        boundary(&custom, early, at(2026, 12, 4, 7, 20), at(2026, 12, 18, 7, 20), at(2027, 1, 1, 7, 20));
    }

    #[test]
    fn 프리셋의_초기화_경계() {
        let puzzle = preset("puzzle");
        boundary(
            &puzzle,
            named(&puzzle, "로그인 보너스"),
            at(2026, 12, 20, 4, 0),
            at(2026, 12, 21, 4, 0),
            at(2026, 12, 22, 4, 0),
        );
        boundary(
            &puzzle,
            named(&puzzle, "주간 미션"),
            at(2026, 12, 14, 0, 0),
            at(2026, 12, 21, 0, 0),
            at(2026, 12, 28, 0, 0),
        );
        assert_eq!(next_reset_of(&puzzle, Daily, at(2026, 12, 20, 0, 0)), at(2026, 12, 21, 0, 0));
        let shop = named(&puzzle, "상점 월간");
        boundary(&puzzle, shop, at(2026, 11, 1, 12, 0), at(2026, 12, 1, 12, 0), at(2027, 1, 1, 12, 0));
        assert_eq!(next_reset_of(&puzzle, Monthly, at(2026, 12, 1, 5, 0)), at(2026, 12, 1, 12, 0));
        let harbor = preset("harbor");
        let five = |y, m, d| at(y, m, d, 5, 0);
        boundary(&harbor, named(&harbor, "해적단"), five(2026, 12, 7), five(2026, 12, 21), five(2027, 1, 4));
        boundary(&harbor, named(&harbor, "등대"), five(2026, 12, 14), five(2026, 12, 28), five(2027, 1, 11));
        assert_eq!(next_reset_of(&harbor, Biweekly, DateTime::day(2026, 12, 20)), five(2026, 12, 21));
    }

    #[test]
    fn 오늘까지_할_숙제는_게임의_하루를_따른다() {
        let week = Game::default();
        let due = |kind, now| is_due_today(&week, &task(kind), now);
        assert!(due(Daily, at(2026, 12, 16, 12, 0)) && !due(Weekly, at(2026, 12, 16, 12, 0)));
        assert!(!due(Weekly, at(2026, 12, 20, 5, 0).plus(-SECOND)) && due(Weekly, at(2026, 12, 20, 5, 0)));
        assert!(due(Weekly, at(2026, 12, 21, 5, 0).plus(-SECOND)) && !due(Weekly, at(2026, 12, 21, 5, 0)));
        assert!(!due(Monthly, at(2026, 12, 30, 12, 0)) && due(Monthly, at(2026, 12, 31, 12, 0)));
        assert!(!due(Season, at(2026, 12, 20, 12, 0)));
        let evening = Task { reset_time_override: Some("20:00".into()), ..task(Daily) };
        assert!(is_due_today(&week, &evening, at(2026, 12, 16, 21, 0)));

        let last = Task {
            start_date: Some(DateTime::day(2026, 12, 17)),
            end_date: Some(DateTime::day(2026, 12, 21)),
            ..task(Season)
        };
        for (now, expected) in [
            (at(2026, 12, 16, 12, 0), false),
            (at(2026, 12, 19, 12, 0), false),
            (at(2026, 12, 20, 12, 0), true),
            (at(2026, 12, 21, 5, 0), false),
        ] {
            assert_eq!(is_due_today(&week, &last, now), expected, "{now}");
        }
        assert_eq!(season_days_left(&week, &last, at(2026, 12, 16, 0, 0)), None);
    }

    #[test]
    fn 이른_아침에_끝나는_이벤트는_전날까지다() {
        let week = Game::default();
        let until = |time: &str| Task {
            end_date: Some(DateTime::day(2026, 12, 23)),
            reset_time_override: Some(time.into()),
            ..task(Season)
        };
        let due = |time, now| is_due_today(&week, &until(time), now);
        assert!(!due("07:00", at(2026, 12, 22, 5, 0).plus(-SECOND)) && due("07:00", at(2026, 12, 22, 20, 0)));
        assert!(due("07:00", at(2026, 12, 23, 6, 0)) && !due("13:00", at(2026, 12, 22, 20, 0)));
        assert!(due("13:00", at(2026, 12, 23, 5, 0)));

        let left = |time, now| season_days_left(&week, &until(time), now);
        let evening = at(2026, 12, 20, 20, 0);
        assert_eq!(
            (left("05:00", evening), left("07:00", evening), left("13:00", evening)),
            (Some(2), Some(2), Some(3))
        );
        assert_eq!(left("05:00", at(2026, 12, 22, 20, 0)), Some(0));
        assert_eq!(left("05:00", at(2026, 12, 23, 5, 0)), None);
        assert_eq!(season_days_left(&week, &task(Season), evening), None);
        let soon = |now| is_ending_soon(&week, &until("05:00"), now);
        assert!(!soon(at(2026, 12, 16, 5, 0).plus(-SECOND)) && soon(at(2026, 12, 16, 5, 0)));
        assert!(!is_ending_soon(&week, &task(Season), evening));
    }

    #[test]
    fn 시작과_종료의_시각을_따로_정한다() {
        let game = Game::default();
        let day = |d| Some(DateTime::day(2026, 12, d));
        let own = |text: &str| Some(text.to_owned());
        let event = Task { start_date: day(24), end_date: day(26), ..task(Season) };
        let ends = |start: Option<String>, end: Option<String>| {
            let task = Task { reset_time_override: start, end_time_override: end, ..event.clone() };
            (season_start(&game, &task).unwrap(), season_end(&game, &task).unwrap())
        };
        assert_eq!(ends(None, None), (at(2026, 12, 24, 5, 0), at(2026, 12, 26, 5, 0)));
        assert_eq!(ends(own("11:00"), None), (at(2026, 12, 24, 11, 0), at(2026, 12, 26, 11, 0)));
        assert_eq!(ends(None, own("23:59")), (at(2026, 12, 24, 5, 0), at(2026, 12, 26, 23, 59)));
        assert_eq!(ends(own("11:00"), own("03:59")), (at(2026, 12, 24, 11, 0), at(2026, 12, 26, 3, 59)));

        // 하루짜리: 24일 18시부터 22시까지
        let evening = Task {
            end_date: day(24),
            reset_time_override: own("18:00"),
            end_time_override: own("22:00"),
            ..event.clone()
        };
        let phases = [at(2026, 12, 24, 17, 59), at(2026, 12, 24, 18, 0), at(2026, 12, 24, 22, 0)];
        assert_eq!(
            phases.map(|now| phase(&game, &evening, now)),
            [SeasonPhase::Upcoming, SeasonPhase::Active, SeasonPhase::Ended]
        );
        assert!(is_due_today(&game, &evening, phases[1]) && season_days_left(&game, &evening, phases[1]) == Some(0));

        let same = |start: Option<&str>, end: Option<&str>, game: Option<&Game>| {
            let own = |text: Option<&str>| text.map(str::to_owned);
            let times = Task { reset_time_override: own(start), end_time_override: own(end), ..evening.clone() };
            is_forward(&times, game)
        };
        assert!(same(Some("18:00"), Some("18:01"), None) && !same(Some("18:00"), Some("18:00"), None));
        assert!(!same(Some("18:00"), None, None) && !same(None, None, Some(&game)), "종료 시각이 없으면 기간이 없다");
        assert!(same(None, Some("04:00"), None) && !same(None, Some("04:00"), Some(&game)), "게임을 알아야 가린다");
        assert!(is_forward(&event, None) && !is_forward(&Task { end_date: day(23), ..event.clone() }, None));
        assert!(is_forward(&Task { start_date: None, ..event.clone() }, None));
        // 다른 주기에 남은 기간은 쓰지 않으므로 보지 않는다.
        for &kind in TaskKind::ALL {
            let left = Task { kind, end_date: day(23), ..event.clone() };
            assert_eq!(is_reversed(&game, &left), kind == Season, "{kind:?}");
        }
    }

    #[test]
    fn 기본과_다른_일일_초기화만_따로_적는다() {
        let game = Game { reset_time: "12:03".into(), ..Game::default() };
        let own = |time: Option<&str>| Task { reset_time_override: time.map(str::to_owned), ..task(Daily) };
        let now = at(2026, 12, 26, 8, 9);
        for (time, expected) in [(None, false), (Some("09:03"), true), (Some("18:00"), true), (Some("12:03"), false)] {
            assert_eq!(has_own_reset(&game, &own(time), now), expected, "{time:?}");
        }
        assert!(has_own_reset(&game, &task(Weekly), now) && has_own_reset(&game, &task(Season), now));
    }

    #[test]
    fn 모든_프리셋이_주기에_맞게_초기화된다() {
        let samples = [
            at(2024, 2, 29, 23, 59).plus(59 * SECOND),
            at(2026, 12, 1, 0, 1),
            at(2026, 12, 20, 3, 35),
            at(2026, 12, 21, 4, 59).plus(59 * SECOND),
            at(2027, 1, 1, 12, 1),
            at(2028, 3, 1, 2, 1),
        ];
        assert_eq!(PRESETS.len(), 3);
        for preset in PRESETS.iter() {
            let game = preset.create_game();
            assert_eq!(game.preset_id.as_deref(), Some(preset.id.as_str()));
            assert_eq!(parse_time(&game.reset_time).map(format_time).as_ref(), Some(&game.reset_time));
            let main = game.tasks.iter().take_while(|t| !t.is_optional).count();
            assert!(main < game.tasks.len() && game.tasks[main..].iter().all(|t| t.is_optional), "{}", game.name);
            for task in &game.tasks {
                assert!(task.done_at.is_none() && !task.name.is_empty());
                for now in samples {
                    let (last, next) = (last_reset(&game, task, now), next_reset(&game, task, now));
                    if task.kind == Season {
                        assert_eq!((last, next), (DateTime::MIN, DateTime::MAX));
                        let done = Task { done_at: Some(samples[0]), ..task.clone() };
                        assert!(is_done(&game, &done, now) && !is_done(&game, task, now));
                        continue;
                    }
                    assert!(last < now && now < next, "{} {now}", task.name);
                    assert_eq!(next_reset(&game, task, last), next);
                    assert_eq!(last_reset(&game, task, next), next);
                    if task.reset_time_override.is_none() && task.biweekly_anchor.is_none() {
                        assert_eq!(next, next_reset_of(&game, task.kind, now));
                    }
                }
            }
        }
    }

    #[test]
    fn 횟수는_주기가_바뀌면_만료된다() {
        let now = at(2026, 12, 21, 4, 30);
        let game = Game { biweekly_anchor: Some(now.date()), ..Game::default() };
        for &kind in TaskKind::ALL {
            let mut task = Task { target: 3, ..task(kind) };
            let edge = next_reset(&game, &task, now);
            let before = edge.plus(-1);
            for value in [i32::MIN, 0, 1, 2, 3, i32::MAX] {
                let expected = value.clamp(0, 3);
                set_count(&mut task, value, before);
                assert_eq!((task.count, task.counted_at), (expected, Some(before)));
                assert_eq!(task.done_at, (expected == 3).then_some(before));
                assert_eq!(current_count(&game, &task, before), expected);
                assert_eq!(current_count(&game, &task, edge), if kind == Season { expected } else { 0 });
                set_count(&mut task, value, edge);
                assert_eq!(current_count(&game, &task, edge), expected);
                assert_eq!(is_done(&game, &task, edge), expected == 3);
            }
            set_count(&mut task, 2, now);
            assert!(!is_done(&game, &task, now) && task.done_at.is_none());
            task.count = -42;
            assert_eq!(current_count(&game, &task, now), 0);
            task.count = 42;
            assert_eq!(current_count(&game, &task, now), 3);
            task.counted_at = None;
            assert_eq!(current_count(&game, &task, now), 0);
        }
    }
}
