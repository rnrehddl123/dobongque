//! 알릴 것을 찾는다: 초기화가 가까운데 남은 중요 숙제, 차오르는 행동력, 새 리딤코드.
//!
//! 위젯의 트레이 알림과 서버가 밖으로 보내는 알림이 같은 규칙과 문장을 쓴다. 같은 것을 한 번만 알리는 일은 부르는 쪽이 맡는다.

use crate::clock;
use crate::codes::{RedeemCode, is_used};
use crate::model::Game;
use crate::stamina::{self, Filling};
use crate::templates::Templates;
use crate::time::{DateTime, MINUTE, format_left, format_remaining};

/// 알림 하나에 적는 줄 수
const LINES: usize = 5;

pub const RESET: &str = "숙제 초기화가 얼마 안 남았어요";
pub const SOON: &str = "행동력이 곧 가득 차요";
pub const FULL: &str = "행동력이 가득 찼어요";
pub const CODES: &str = "새 리딤코드가 나왔어요";

/// 위에 적은 제목을 지금 언어로 바꾼다. 서버는 늘 한국어라 그대로 쓴다.
pub fn title(korean: &'static str) -> &'static str {
    let english = match korean {
        RESET => "Tasks are about to reset",
        SOON => "Stamina is almost full",
        FULL => "Stamina is full",
        CODES => "New redeem codes are out",
        _ => korean,
    };
    tr!(korean, english)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Alert<'a> {
    pub game: &'a Game,
    /// 초기화되거나 입장이 마감되거나 차는 때. 같은 게임의 같은 때는 한 번만 알린다.
    pub at: DateTime,
    pub line: String,
}

/// 한 줄씩 적는다. 많으면 줄인다. 초기화 시각이 여럿인 게임은 여러 줄이므로 게임이 아니라 줄을 센다.
pub fn listed(mut lines: Vec<String>) -> String {
    if lines.len() > LINES {
        let more = lines.len() - LINES;
        lines.truncate(LINES);
        lines.push(trf!("외 {more}건", "+{more} more"));
    }
    lines.join("\n")
}

fn loud(games: &[Game], now: DateTime) -> impl Iterator<Item = &Game> {
    games.iter().filter(move |game| game.alerts_at(now))
}

/// 중요 숙제가 남았는데 `minutes`분 안에 초기화되거나 입장이 마감되는 게임. 한 게임이라도 그 시각이 다르면 따로 돌려준다.
/// 가까운 것부터 돌려주고, 0이면 알리지 않는다.
pub fn resets(games: &[Game], minutes: i32, now: DateTime) -> Vec<Alert<'_>> {
    let limit = i64::from(minutes) * MINUTE;
    let mut due = Vec::new();
    for game in loud(games, now).filter(|_| limit > 0) {
        let left = game
            .tasks
            .iter()
            .filter(|t| !t.is_optional && clock::is_active(game, t, now) && !clock::is_done(game, t, now));
        // 기간이 없는 시즌 숙제의 다음 초기화는 끝없이 멀어서 여기서 빠진다.
        // 이미 입장이 마감된 숙제는 알려도 할 수 없다.
        let near = |(at, _): &(DateTime, bool)| *at > now && *at != DateTime::MAX && at.since(now) <= limit;
        let when = |task| {
            let at = clock::effective_deadline(game, task, now);
            (at, at != clock::next_reset(game, task, now))
        };
        let mut resets: Vec<_> = left.map(when).filter(near).collect();
        resets.sort();
        due.extend(resets.chunk_by(|a, b| a.0 == b.0).map(|same| {
            let (at, count, span) = (same[0].0, same.len(), format_left(same[0].0.since(now)));
            let line = if same.iter().any(|(_, closes)| *closes) {
                trf!("{}: {count}개 남음 ({span} 뒤 마감)", "{}: {count} left (closes in {span})", game.name)
            } else {
                trf!("{}: {count}개 남음 ({span} 뒤 초기화)", "{}: {count} left (resets in {span})", game.name)
            };
            Alert { game, at, line }
        }));
    }
    due.sort_by_key(|alert| alert.at);
    due
}

/// `since` 뒤로 `now`까지 곧 가득 차게 되었거나(`minutes`분 전) 가득 찬 행동력.
pub fn staminas(games: &[Game], what: Filling, minutes: i32, since: DateTime, now: DateTime) -> Vec<Alert<'_>> {
    let filling = |game| {
        let game: &Game = game;
        let mine = game.stamina.as_ref()?;
        let (_, at) = mine.alert(minutes, since, now).filter(|(filling, _)| *filling == what)?;
        let label = stamina::kind(game.preset_id.as_deref()).map_or(tr!("행동력", "Stamina"), |kind| kind.label);
        let mut line = format!("{}: {label} {}/{}", game.name, mine.now(now), mine.max);
        if what == Filling::Soon {
            line += &trf!(" · {} 뒤 가득", " · full in {}", format_remaining(mine.full_at().since(now)));
        }
        Some(Alert { game, at, line })
    };
    loud(games, now).filter_map(filling).collect()
}

/// 리딤코드 알림의 한 줄. 여러 개면 첫 코드와 나머지 개수를 적는다.
pub fn code_line(game: &Game, codes: &[&RedeemCode]) -> String {
    let first = codes.first().map_or("", |code| code.code.as_str());
    match codes.len() {
        0 | 1 => format!("{}: {first}", game.name),
        n => trf!("{}: {first} 외 {}개", "{}: {first} +{} more", game.name, n - 1),
    }
}

/// 아직 안 쓴 리딤코드 가운데 `is_new`인 것. 게임마다 모은다.
pub fn codes<'a>(
    games: &'a [Game],
    templates: &'a Templates,
    now: DateTime,
    is_new: impl Fn(&Game, &RedeemCode) -> bool,
) -> Vec<(&'a Game, Vec<&'a RedeemCode>)> {
    let mine = |game| {
        let new = |code: &&RedeemCode| !is_used(game, &code.code) && is_new(game, code);
        (game, templates.codes(game, now).filter(new).collect::<Vec<_>>())
    };
    loud(games, now).map(mine).filter(|(_, codes)| !codes.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Task;
    use crate::stamina::Stamina;
    use crate::time::HOUR;

    const NOW: DateTime = DateTime::day(2026, 12, 24).plus(4 * HOUR + 30 * MINUTE);

    fn game(id: &str, tasks: Vec<Task>) -> Game {
        Game { id: id.into(), name: format!("게임 {id}"), preset_id: Some(id.into()), tasks, ..Game::default() }
    }

    #[test]
    fn 한_게임의_초기화_시각마다_따로_알린다() {
        let at = |time: &str| Task { reset_time_override: Some(time.into()), ..Task::default() };
        let optional = Task { is_optional: true, ..at("05:05") };
        let mine = [game("a", vec![at("05:10"), Task::default(), at("05:10"), optional]), game("b", vec![at("05:03")])];
        let lines = |now| resets(&mine, 60, now).into_iter().map(|alert| alert.line).collect::<Vec<_>>();
        let four = NOW.plus(-30 * MINUTE);
        assert_eq!(lines(four), ["게임 a: 1개 남음 (1시간 0분 뒤 초기화)"]);
        assert_eq!(
            lines(four.plus(10 * MINUTE)),
            [
                "게임 a: 1개 남음 (50분 뒤 초기화)",
                "게임 b: 1개 남음 (53분 뒤 초기화)",
                "게임 a: 2개 남음 (1시간 0분 뒤 초기화)"
            ]
        );
        assert_eq!(listed((0..7).map(|n| n.to_string()).collect()), "0\n1\n2\n3\n4\n외 2건");
    }

    #[test]
    fn 쉬거나_조용한_게임은_아무것도_알리지_않는다() {
        let mut mine = game("harbor", vec![Task::default(), Task { is_optional: true, ..Task::default() }]);
        mine.stamina = Some(Stamina { count: 230, max: 240, seconds: 360, at: NOW.plus(-10 * MINUTE) });
        let mut templates = Templates::built_in().clone();
        let code = RedeemCode {
            code: "A".into(),
            rewards: String::new(),
            verified: true,
            added_at: None,
            expires_at: None,
            url: None,
            source: None,
        };
        templates.games.iter_mut().find(|preset| preset.id == "harbor").unwrap().codes = vec![code];
        let lines = |game: &Game| {
            let games = std::slice::from_ref(game);
            let line = |alerts: Vec<Alert>| alerts.into_iter().map(|alert| alert.line).collect::<Vec<_>>();
            let mut all = line(resets(games, 30, NOW));
            all.extend(line(staminas(games, Filling::Soon, 55, NOW.plus(-MINUTE * 9), NOW)));
            all.extend(line(staminas(games, Filling::Full, 55, NOW, NOW.plus(HOUR))));
            all.extend(codes(games, &templates, NOW, |_, _| true).iter().map(|(_, codes)| codes[0].code.clone()));
            all
        };
        let expected = [
            "게임 harbor: 1개 남음 (30분 뒤 초기화)",
            "게임 harbor: 항해력 231/240 · 50분 뒤 가득",
            "게임 harbor: 항해력 240/240",
            "A",
        ];
        assert_eq!(lines(&mine), expected);
        assert!(resets(std::slice::from_ref(&mine), 29, NOW).is_empty());
        for quiet in [Game { muted: true, ..mine.clone() }, Game { paused: true, ..mine.clone() }] {
            assert!(lines(&quiet).is_empty());
        }
    }
}
