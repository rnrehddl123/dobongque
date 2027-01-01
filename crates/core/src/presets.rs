//! 게임별 기본 숙제 목록(템플릿)의 모양과 처음부터 들어 있는 것.

use crate::clock::set_count;
use crate::codes::RedeemCode;
use crate::model::TaskKind::{self, Biweekly, Daily, Monthly, Weekly};
use crate::model::{AppData, Game, Task, Weekday};
use crate::time::DateTime;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskPreset {
    /// 이름을 바꿔도 그대로다. 관리자가 템플릿을 고칠 때 쓴다.
    pub id: String,
    pub name: String,
    pub kind: TaskKind,
    pub is_optional: bool,
    pub reset_time_override: Option<String>,
    pub biweekly_anchor: Option<DateTime>,
    /// `Task::reset_weekday`와 `Task::reset_day`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_weekday: Option<Weekday>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_day: Option<i32>,
    /// `Task::cutoff_minutes`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutoff_minutes: Option<i32>,
    pub target: i32,
    /// 전에 쓰던 이름. 이 이름으로 이미 가져간 숙제도 같은 것으로 본다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former_names: Vec<String>,
    /// 템플릿에 나중에 더한 때. 처음부터 있던 숙제에는 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_at: Option<DateTime>,
    // 아래는 이벤트에만 있다.
    /// 이미 가져간 이벤트를 이 키로 찾는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_date: Option<DateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_date: Option<DateTime>,
    /// `Task::end_time_override`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time_override: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GamePreset {
    pub id: String,
    pub name: String,
    pub reset_time: String,
    pub weekly_reset_day: Weekday,
    /// 항상 하나 이상이고 이름이 겹치지 않는다.
    pub tasks: Vec<TaskPreset>,
    /// 기간이 있는 시즌 숙제. 모두 키와 종료일이 있고, 끝난 것은 빠진다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<TaskPreset>,
    pub note: Option<String>,
    pub monthly_reset_time: Option<String>,
    pub biweekly_anchor: Option<DateTime>,
    /// 지금 쓸 수 있는 리딤코드. 서버가 모아서 붙이며 템플릿과 따로 저장한다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codes: Vec<RedeemCode>,
}

/// 프리셋에 연결된 게임의 1회짜리 숙제 중 횟수로 바뀐 것을 옮긴다. 바뀐 숙제 수를 돌려준다.
///
/// 옛 파일을 위한 것이라 처음부터 들어 있는 템플릿만 본다. 관리자가 고친 것은 이미 가져간 숙제에 손대지 않는다.
pub fn upgrade_all(data: &mut AppData) -> usize {
    data.games.iter_mut().map(upgrade).sum()
}

pub fn upgrade(game: &mut Game) -> usize {
    let mut changed = 0;
    let preset_id = game.preset_id.clone();
    for task in game.tasks.iter_mut().filter(|t| t.target == 1) {
        let Some(counter) = find_counter(preset_id.as_deref(), &task.name) else { continue };
        // 완료 시각을 그대로 써야 이미 초기화된 숙제가 다시 완료되지 않는다.
        let completed = task.done_at.or(if task.count > 0 { task.counted_at } else { None });
        task.name.clone_from(&counter.name);
        task.target = counter.target;
        match completed {
            Some(at) => set_count(task, counter.target, at),
            None => task.count = 0,
        }
        changed += 1;
    }
    changed
}

/// 이 이름으로 관리하는 횟수 숙제. 같은 이름의 1회짜리 숙제는 업그레이드할 때 이 횟수로 바뀐다.
pub fn find_counter(preset_id: Option<&str>, name: &str) -> Option<&'static TaskPreset> {
    let preset = PRESETS.iter().find(|p| Some(p.id.as_str()) == preset_id)?;
    preset.tasks.iter().find(|p| p.target > 1 && p.is_called(name))
}

impl GamePreset {
    /// ID는 비워 둔다. 저장하거나 목록에 넣을 때 붙인다.
    pub fn create_game(&self) -> Game {
        self.create_game_with(|_| true)
    }

    /// 고른 숙제만 넣는다.
    pub fn create_game_with(&self, pick: impl Fn(&TaskPreset) -> bool) -> Game {
        let mut tasks: Vec<_> = self.all().filter(|task| pick(task)).map(TaskPreset::create_task).collect();
        tasks.sort_by_key(|task| task.is_optional);
        Game {
            preset_id: Some(self.id.clone()),
            name: self.name.clone(),
            reset_time: self.reset_time.clone(),
            weekly_reset_day: self.weekly_reset_day,
            monthly_reset_time: self.monthly_reset_time.clone(),
            biweekly_anchor: self.biweekly_anchor,
            template_seen: self.latest(),
            tasks,
            ..Game::default()
        }
    }

    /// 가져갈 수 있는 숙제와 이벤트. 이름이 서로 겹치지 않는다.
    pub fn all(&self) -> impl Iterator<Item = &TaskPreset> + Clone {
        self.tasks.iter().chain(&self.events)
    }

    /// 숙제나 이벤트를 마지막으로 더한 때.
    pub fn latest(&self) -> Option<DateTime> {
        self.all().filter_map(|task| task.added_at).max()
    }

    /// 이 게임을 가져가거나 알림을 치운 뒤에 더해진 숙제. 그 전부터 있던 것은 일부러 뺀 것이므로 알리지 않는다.
    pub fn fresh<'a>(&'a self, game: &'a Game) -> impl Iterator<Item = &'a TaskPreset> {
        self.all().filter(|task| task.added_at > game.template_seen && !task.is_in(game))
    }
}

impl TaskPreset {
    pub(crate) fn is_called(&self, name: &str) -> bool {
        self.name == name || self.former_names.iter().any(|former| former == name)
    }

    /// 그 게임에 이 숙제가 이미 있는지. 사용자가 이름을 바꾼 것은 다른 숙제로 본다.
    /// 이벤트는 키로 견준다. 다음 회차는 이름이 같아도 키가 다르므로, 이름은 키 없이 직접 적은 것만 본다.
    pub fn is_in(&self, game: &Game) -> bool {
        game.tasks.iter().any(|t| match &self.source_key {
            None => self.is_called(&t.name),
            Some(_) if t.source_key.is_some() => t.source_key == self.source_key,
            Some(_) => t.name == self.name,
        })
    }

    pub fn create_task(&self) -> Task {
        Task {
            name: self.name.clone(),
            kind: self.kind,
            is_optional: self.is_optional,
            target: self.target,
            reset_time_override: self.reset_time_override.clone(),
            biweekly_anchor: self.biweekly_anchor,
            reset_weekday: self.reset_weekday,
            reset_day: self.reset_day,
            cutoff_minutes: self.cutoff_minutes,
            source_key: self.source_key.clone(),
            start_date: self.start_date,
            end_date: self.end_date,
            end_time_override: self.end_time_override.clone(),
            source_url: self.source_url.clone(),
            video: self.video.clone(),
            note: self.note.clone(),
            ..Task::default()
        }
    }

    fn optional(self) -> Self {
        Self { is_optional: true, ..self }
    }

    fn at(self, time: &str) -> Self {
        Self { reset_time_override: Some(time.into()), ..self }
    }

    fn anchor(self, date: DateTime) -> Self {
        Self { biweekly_anchor: Some(date), ..self }
    }

    /// 1회짜리로 관리하던 때의 이름도 함께 적는다.
    fn times(self, target: i32, former_name: &str) -> Self {
        Self { target, former_names: vec![former_name.into()], ..self }
    }
}

fn task(name: &str, kind: TaskKind) -> TaskPreset {
    TaskPreset {
        id: String::new(),
        name: name.into(),
        kind,
        is_optional: false,
        reset_time_override: None,
        biweekly_anchor: None,
        reset_weekday: None,
        reset_day: None,
        cutoff_minutes: None,
        target: 1,
        former_names: vec![],
        added_at: None,
        source_key: None,
        start_date: None,
        end_date: None,
        end_time_override: None,
        source_url: None,
        video: None,
        note: None,
    }
}

fn game(id: &str, name: &str, reset_time: &str, mut tasks: Vec<TaskPreset>) -> GamePreset {
    for (i, task) in tasks.iter_mut().enumerate() {
        task.id = format!("{id}-{}", i + 1);
    }
    GamePreset {
        id: id.into(),
        name: name.into(),
        reset_time: reset_time.into(),
        weekly_reset_day: Weekday::Monday,
        tasks,
        events: vec![],
        note: None,
        monthly_reset_time: None,
        biweekly_anchor: None,
        codes: vec![],
    }
}

/// 처음부터 들어 있는 템플릿. 모두 가상의 게임으로, 템플릿을 적는 방법을 보여 준다.
/// 서버의 관리자가 고친 것은 `templates`에 있다.
pub static PRESETS: LazyLock<Vec<GamePreset>> = LazyLock::new(|| {
    vec![
        game(
            "galaxy",
            "은하 탐험대",
            "04:00",
            vec![
                task("에너지 소모", Daily),
                task("기지 자원 수확", Daily),
                task("일일 의뢰 보상", Daily),
                task("교환소 확인", Daily),
                task("유적 탐험", Weekly),
                task("주간 의뢰 보상", Weekly),
                task("월간 상점 교환", Monthly),
                task("동료 기지 방문", Daily).optional(),
                task("기념품 교환", Monthly).optional(),
            ],
        ),
        GamePreset {
            note: Some("해적단 토벌과 등대 시련은 월요일마다 번갈아 갱신돼요.".into()),
            biweekly_anchor: Some(DateTime::day(2026, 12, 7)),
            ..game(
                "harbor",
                "달빛 항구",
                "05:00",
                vec![
                    task("일일 활약도 100", Daily),
                    task("항해력 소모", Daily),
                    task("선원 선물", Daily),
                    task("주간 보스", Weekly).times(3, "주간 보스 3회"),
                    task("무역로 의뢰", Weekly),
                    task("경매장 입찰", Weekly),
                    task("해저 던전", Weekly),
                    task("해적단 토벌", Biweekly),
                    task("등대 시련", Biweekly).anchor(DateTime::day(2026, 12, 14)),
                    task("분수대 소원", Daily).optional().times(2, "분수대 소원 2회"),
                    task("오늘의 낚시", Daily).optional(),
                    task("우편함 의뢰", Weekly).optional(),
                ],
            )
        },
        GamePreset {
            note: Some("퍼즐은 자정, 로그인 보너스는 오전 4시, 상점은 매월 1일 정오에 갱신돼요.".into()),
            monthly_reset_time: Some("12:00".into()),
            ..game(
                "puzzle",
                "오늘의 퍼즐",
                "00:00",
                vec![
                    task("일일 퍼즐 3개", Daily),
                    task("로그인 보너스", Daily).at("04:00"),
                    task("주간 미션", Weekly),
                    task("상점 월간 교환", Monthly),
                    task("친구 응원", Daily).optional(),
                    task("한정 조각 교환", Monthly).optional(),
                ],
            )
        },
    ]
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{current_count, is_done};
    use crate::time::{HOUR, MINUTE};

    #[test]
    fn 이름이_같은_1회_숙제만_횟수로_바뀐다() {
        let now = DateTime::day(2026, 12, 21).plus(4 * HOUR + 30 * MINUTE);
        let old = |name: &str| Task { name: name.into(), ..Task::default() };
        let mut data = AppData::default();
        let mut counters = Vec::new();
        for preset in PRESETS.iter() {
            for counter in preset.tasks.iter().filter(|t| t.target > 1) {
                let former = counter.former_names[0].as_str();
                counters.push((counter, former));
                data.games.push(Game {
                    preset_id: Some(preset.id.clone()),
                    tasks: vec![
                        Task {
                            done_at: Some(now),
                            is_optional: true,
                            reset_time_override: Some("10:00".into()),
                            ..old(former)
                        },
                        old(&counter.name),
                        old(&format!("{former} 내 숙제")),
                        Task { target: 8, ..old(former) },
                        Task { done_at: Some(now.plus_days(-2)), ..old(former) },
                    ],
                    ..Game::default()
                });
            }
        }
        assert_eq!(counters.len(), 2);
        data.games.push(Game { tasks: vec![old("주간 보스 3회")], ..Game::default() });
        assert_eq!(upgrade_all(&mut data), counters.len() * 3);
        assert_eq!(upgrade_all(&mut data), 0);
        assert_eq!(data.games.last().unwrap().tasks[0].target, 1);
        for ((counter, former), game) in counters.iter().zip(&data.games) {
            let t = &game.tasks;
            assert_eq!((&t[0].name, t[0].target, t[0].count), (&counter.name, counter.target, counter.target));
            assert!(t[0].is_optional && t[0].reset_time_override.as_deref() == Some("10:00"));
            assert!(t[0].done_at == Some(now) && t[0].counted_at == Some(now) && is_done(game, &t[0], now));
            assert_eq!((t[1].target, t[1].count, is_done(game, &t[1], now)), (counter.target, 0, false));
            assert_eq!((t[2].name.clone(), t[2].target), (format!("{former} 내 숙제"), 1));
            assert_eq!((t[3].name.as_str(), t[3].target), (*former, 8));
            assert_eq!(current_count(game, &t[4], now), 0);
        }
    }
}
