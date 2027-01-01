//! 숙제를 지우고 되살리는 규칙. 위젯과 서버가 같은 코드를 쓴다.

use crate::clock;
use crate::ids::new_id;
use crate::model::{Game, SeasonPhase, Task};
use crate::time::DateTime;
use serde::{Deserialize, Serialize};

/// 지운 숙제와 있던 자리. 그대로 `put_back`에 넘기면 되살아난다.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Removed {
    #[serde(alias = "gameId")]
    pub game_id: String,
    /// 지우기 전 목록에서의 순서
    #[serde(alias = "index")]
    pub index: usize,
    #[serde(alias = "task")]
    pub task: Task,
}

/// 기간이 끝난 시즌 숙제를 모두 뺀다. 게임을 주지 않으면 모든 게임에서 뺀다. 쉬는 게임은 화면에 보이지 않으므로 골랐을 때만 뺀다.
pub fn take_ended(games: &mut [Game], game_id: Option<&str>, now: DateTime) -> Vec<Removed> {
    let mut removed = Vec::new();
    for game in games.iter_mut().filter(|g| game_id.map_or(!g.is_paused(now), |id| g.id == id)) {
        let ended: Vec<bool> = game.tasks.iter().map(|t| clock::phase(game, t, now) == SeasonPhase::Ended).collect();
        for (index, (task, ended)) in std::mem::take(&mut game.tasks).into_iter().zip(ended).enumerate() {
            if ended {
                removed.push(Removed { game_id: game.id.clone(), index, task });
            } else {
                game.tasks.push(task);
            }
        }
    }
    removed
}

/// 뺀 순서대로 제자리에 다시 넣는다. 그 사이 없어진 게임의 숙제는 버린다.
/// 서버는 지운 ID를 계속 기억해 다시 받지 않으므로 새 ID를 붙이고, 이전 ID와 새 ID를 짝지어 돌려준다.
pub fn put_back(games: &mut [Game], removed: Vec<Removed>) -> Vec<(String, String)> {
    let mut renamed = Vec::with_capacity(removed.len());
    for Removed { game_id, index, mut task } in removed {
        if let Some(game) = games.iter_mut().find(|g| g.id == game_id) {
            let old = std::mem::replace(&mut task.id, new_id());
            renamed.push((old, task.id.clone()));
            game.tasks.insert(index.min(game.tasks.len()), task);
        }
    }
    renamed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::to_wire;
    use crate::model::TaskKind;

    const NOW: DateTime = DateTime::day(2026, 12, 24);

    fn game(id: &str, ends: &[Option<u32>]) -> Game {
        let task = |(i, end): (usize, &Option<u32>)| Task {
            id: format!("{id}{i}"),
            name: format!("{id}{i}"),
            kind: TaskKind::Season,
            end_date: end.map(|day| DateTime::day(2026, 12, day)),
            ..Task::default()
        };
        Game { id: id.into(), tasks: ends.iter().enumerate().map(task).collect(), ..Game::default() }
    }

    fn names(games: &[Game]) -> Vec<&str> {
        games.iter().flat_map(|g| g.tasks.iter().map(|t| t.name.as_str())).collect()
    }

    #[test]
    fn 쉬는_게임은_골랐을_때만_지운다() {
        let mut games = [game("a", &[Some(20)]), Game { paused: true, ..game("b", &[Some(1)]) }];
        assert_eq!(take_ended(&mut games, None, NOW).len(), 1);
        assert_eq!(names(&games), ["b0"]);
        assert_eq!(take_ended(&mut games, Some("b"), NOW).len(), 1);
    }

    #[test]
    fn 끝난_것만_빼고_제자리에_되살린다() {
        let before = [game("a", &[Some(20), None, Some(23), Some(30)]), game("b", &[Some(1)])];
        let mut games = before.clone();
        assert_eq!(take_ended(&mut games, Some("a"), NOW).len(), 2);
        assert_eq!(names(&games), ["a1", "a3", "b0"]);

        let mut games = before.clone();
        let removed = take_ended(&mut games, None, NOW);
        assert_eq!(removed.iter().map(|r| r.index).collect::<Vec<_>>(), [0, 2, 0]);
        let sent: Vec<Removed> = serde_json::from_str(&to_wire(&removed)).unwrap();
        assert_eq!(sent, removed);
        let renamed = put_back(&mut games, sent);
        assert_eq!(names(&games), names(&before));
        assert_eq!(renamed.iter().map(|(old, _)| old.as_str()).collect::<Vec<_>>(), ["a0", "a2", "b0"]);
        assert!(games[0].tasks[0].id == renamed[0].1 && games[0].tasks[0].id != "a0" && games[0].tasks[1].id == "a1");
    }

    #[test]
    fn 없어진_게임과_줄어든_목록() {
        let mut games = [game("a", &[Some(1), Some(2)])];
        let mut removed = take_ended(&mut games, None, NOW);
        removed[1].index = 9;
        removed.push(Removed { game_id: "없음".into(), index: 0, task: Task::default() });
        assert_eq!(put_back(&mut games, removed).len(), 2);
        assert_eq!(names(&games), ["a0", "a1"]);
    }
}
