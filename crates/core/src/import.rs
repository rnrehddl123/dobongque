//! 밖에서 조사하거나 자동으로 모은 일정과 숙제를 한꺼번에 넣는다. 명령줄 도구와 서버가 같은 형식을 쓴다.
//!
//! `{"events":[{"preset":"galaxy","key":"ak-2026-winter","name":"겨울 이벤트",
//! "start":"2026-12-17","end":"2027-01-07","time":"04:00","url":"https://…"}]}`
//!
//! 시작하고 끝나는 시각이 다르면 `startTime`과 `endTime`을 적는다. `time`은 `startTime`의 다른 이름이다.
//! 키가 같은 숙제는 고치고 없으면 시즌 숙제로 추가한다. 적지 않은 항목은 그대로 두므로
//! 사용자가 바꾼 중요/부가, 목표 횟수, 순서, 체크는 다시 가져와도 유지된다.
//!
//! 기간이 없는 숙제는 키 대신 이름으로 찾는다. 이름이 같은 숙제는 고치고 없으면 추가하며, 새 숙제에는 주기가 필요하다.
//!
//! `{"tasks":[{"preset":"harbor","name":"주간 보스","kind":"Weekly","target":3,"weekday":"Friday","note":"…"}]}`
//!
//! 초기화보다 먼저 입장이 막히면 `cutoff`에 몇 분 전인지 적는다.
//!
//! 내 목록에 넣는 `apply`, `apply_tasks`와 모두가 함께 쓰는 템플릿에 넣는 `apply_to_templates`,
//! `apply_tasks_to_templates`가 있다. 하나라도 잘못되면 아무것도 넣지 않는다.

use crate::json::Json;
use crate::model::{TaskKind, Weekday};
use crate::ops::{EventPut, Homework, Result, TaskOptions};
use crate::templates::Templates;
use crate::time::DateTime;
use crate::{Invalid, invalid};
use serde::Serialize;

pub const MAX_EVENTS: usize = 500;

/// 파일 하나에 든 것의 모양.
struct Shape {
    list: &'static str,
    /// 하나를 가리키는 항목. 꼭 있어야 한다.
    id: &'static str,
    missing: &'static str,
    /// 오류의 주어
    label: &'static str,
    allowed: &'static [&'static str],
}

const EVENTS: Shape = Shape {
    list: "events",
    id: "key",
    missing: "key가 필요합니다.",
    label: "일정은",
    allowed: &[
        "game",
        "preset",
        "key",
        "name",
        "start",
        "end",
        "time",
        "startTime",
        "endTime",
        "url",
        "video",
        "note",
        "optional",
        "target",
    ],
};

const TASKS: Shape = Shape {
    list: "tasks",
    id: "name",
    missing: "name이 필요합니다.",
    label: "숙제는",
    allowed: &[
        "game", "preset", "name", "kind", "optional", "target", "time", "weekday", "day", "cutoff", "anchor", "url",
        "video", "note",
    ],
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ImportItem {
    /// 일정은 키, 숙제는 이름
    pub key: String,
    pub game_id: String,
    pub id: String,
    pub result: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ImportSkip {
    pub key: String,
    pub reason: String,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ImportResult {
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub items: Vec<ImportItem>,
    pub skipped: Vec<ImportSkip>,
}

pub fn apply(ops: &mut Homework, root: &Json, now: DateTime) -> Result<ImportResult> {
    ops.edit_games(|draft| {
        apply_to_games(draft, root, &EVENTS, |ops, game, key, entry| {
            ops.put_event(game, key, |current| entry.merge(current), now)
        })
    })
}

pub fn apply_tasks(ops: &mut Homework, root: &Json, now: DateTime) -> Result<ImportResult> {
    ops.edit_games(|draft| {
        apply_to_games(draft, root, &TASKS, |ops, game, name, entry| {
            ops.put_task(game, name, |current| entry.task(current), now)
        })
    })
}

fn apply_to_games(
    ops: &mut Homework,
    root: &Json,
    shape: &Shape,
    put: impl Fn(&mut Homework, &str, &str, &Entry) -> Result<EventPut>,
) -> Result<ImportResult> {
    each(root, shape, |entry, key, result| {
        let (game, preset) = (entry.text("game")?, entry.text("preset")?);
        // 사용자가 추가하지 않았거나 지운 게임의 일정은 실패로 보지 않고 건너뛴다.
        let (found, reason) = match (game, preset) {
            (Some(id), None) => (ops.game(id).ok(), format!("게임 ID '{id}'를 찾을 수 없습니다.")),
            (None, Some(id)) => (ops.preset_game(id), format!("프리셋 '{id}'에 연결된 게임이 없습니다.")),
            _ => return invalid("game과 preset 중 하나만 지정하세요."),
        };
        let Some(game_id) = found.map(|g| g.id.clone()) else {
            result.skip(key, reason);
            return Ok(());
        };
        result.check_once(shape, key, &game_id)?;
        let put = put(ops, &game_id, key, entry)?;
        result.record(key, game_id, put);
        Ok(())
    })
}

/// 템플릿의 이벤트로 넣는다. 게임은 `preset`으로만 정한다. 결과의 게임 ID는 템플릿 ID, 숙제 ID는 키다.
pub fn apply_to_templates(templates: &mut Templates, root: &Json, now: DateTime) -> Result<ImportResult> {
    edit_templates(templates, root, &EVENTS, |draft, id, key, entry| {
        draft.put_event(id, key, |current| entry.merge(current), now)
    })
}

/// 템플릿의 숙제로 넣는다. 결과의 숙제 ID는 템플릿 숙제의 ID다.
pub fn apply_tasks_to_templates(templates: &mut Templates, root: &Json, now: DateTime) -> Result<ImportResult> {
    edit_templates(templates, root, &TASKS, |draft, id, name, entry| {
        draft.put_task(id, name, |current| entry.task(current), now).map(Some)
    })
}

/// `put`이 None을 돌려주면 이미 끝나서 넣지 않은 것이다.
fn edit_templates(
    templates: &mut Templates,
    root: &Json,
    shape: &Shape,
    put: impl Fn(&mut Templates, &str, &str, &Entry) -> Result<Option<EventPut>>,
) -> Result<ImportResult> {
    let mut draft = templates.clone();
    let result = each(root, shape, |entry, key, result| {
        let (None, Some(id)) = (entry.text("game")?, entry.text("preset")?) else {
            return invalid("템플릿에 넣을 때는 preset을 지정하세요.");
        };
        if draft.find(id).is_err() {
            result.skip(key, format!("프리셋 '{id}'을 찾을 수 없습니다."));
            return Ok(());
        }
        result.check_once(shape, key, id)?;
        match put(&mut draft, id, key, entry)? {
            Some(put) => result.record(key, id.to_owned(), put),
            None => result.skip(key, "이미 끝난 일정입니다.".into()),
        }
        Ok(())
    })?;
    *templates = draft;
    Ok(result)
}

impl ImportResult {
    /// 숙제는 이름으로 찾으므로, 파일에 같은 것이 또 있으면 잘못 적은 것이다.
    fn check_once(&self, shape: &Shape, key: &str, game_id: &str) -> Result<()> {
        let same = |item: &ImportItem| item.key == key.trim() && item.game_id == game_id;
        if shape.list == TASKS.list && self.items.iter().any(same) {
            return invalid("같은 숙제가 파일에 두 번 있습니다.");
        }
        Ok(())
    }

    fn skip(&mut self, key: &str, reason: String) {
        self.skipped.push(ImportSkip { key: key.to_owned(), reason });
    }

    fn record(&mut self, key: &str, game_id: String, put: EventPut) {
        let (count, result) = match (put.created, put.changed) {
            (true, _) => (&mut self.created, "created"),
            (_, true) => (&mut self.updated, "updated"),
            _ => (&mut self.unchanged, "unchanged"),
        };
        *count += 1;
        self.items.push(ImportItem { key: key.trim().to_owned(), game_id, id: put.task_id, result });
    }
}

/// 하나씩 `put`에 넘긴다. 실패하면 몇 번째인지 덧붙인다.
fn each(
    root: &Json,
    shape: &Shape,
    mut put: impl FnMut(&Entry, &str, &mut ImportResult) -> Result<()>,
) -> Result<ImportResult> {
    let list = match root {
        Json::Object(fields) => match &fields[..] {
            [(name, Json::Array(list))] if name == shape.list => Some(list),
            _ => None,
        },
        _ => None,
    };
    let Some(list) = list else {
        return invalid(format!("가져올 {} {{\"{}\":[…]}} 형식으로 입력하세요.", shape.label, shape.list));
    };
    if list.len() > MAX_EVENTS {
        return invalid(format!("{} 한 번에 {MAX_EVENTS}개까지 가져올 수 있습니다.", shape.label));
    }
    let mut result = ImportResult::default();
    for (index, entry) in list.iter().enumerate() {
        let mut place = format!("{}[{index}]", shape.list);
        let mut read = || {
            let entry = Entry::read(entry, shape)?;
            let Some(key) = entry.text(shape.id)? else { return invalid(shape.missing) };
            place += &format!(" '{key}'");
            put(&entry, key, &mut result)
        };
        read().map_err(|e: Invalid| Invalid(format!("{place}: {e}")))?;
    }
    Ok(result)
}

struct Entry<'a>(&'a [(String, Json)]);

impl<'a> Entry<'a> {
    fn read(entry: &'a Json, shape: &Shape) -> Result<Self> {
        let Json::Object(fields) = entry else {
            return invalid(format!("{} 객체로 입력하세요.", shape.label));
        };
        for (i, (name, _)) in fields.iter().enumerate() {
            if !shape.allowed.contains(&name.as_str()) || fields[..i].iter().any(|(other, _)| other == name) {
                return invalid(format!("잘못되었거나 중복된 항목 '{name}'입니다."));
            }
        }
        let entry = Self(fields);
        if entry.get("time").and(entry.get("startTime")).is_some() {
            return invalid("time과 startTime 중 하나만 지정하세요.");
        }
        Ok(entry)
    }

    fn get(&self, name: &str) -> Option<&'a Json> {
        self.0.iter().find(|(key, _)| key == name).map(|(_, value)| value)
    }

    /// 없는 항목과 null은 모두 None이다. 지우기와 그대로 두기는 호출하는 쪽이 항목이 있는지로 구분한다.
    fn text(&self, name: &str) -> Result<Option<&'a str>> {
        match self.get(name) {
            None | Some(Json::Null) => Ok(None),
            Some(Json::String(text)) => Ok(Some(text)),
            Some(_) => bad(name),
        }
    }

    fn day(&self, name: &str) -> Result<Option<DateTime>> {
        self.text(name)?.map(|text| DateTime::parse_day(text).map_or_else(|| bad(name), Ok)).transpose()
    }

    fn number(&self, name: &str) -> Result<Option<i32>> {
        match self.get(name) {
            None | Some(Json::Null) => Ok(None),
            Some(value) => value.as_i32().map_or_else(|| bad(name), |number| Ok(Some(number))),
        }
    }

    /// 이름으로 찾은 숙제(없으면 None)에 적은 항목만 얹는다.
    fn task(&self, current: Option<TaskOptions>) -> Result<TaskOptions> {
        match current {
            Some(current) => self.merge(current),
            None if self.get("kind").is_none() => invalid("새 숙제에는 kind가 필요합니다."),
            None => self.merge(TaskOptions::new("", TaskKind::Daily)),
        }
    }

    fn merge(&self, mut o: TaskOptions) -> Result<TaskOptions> {
        for (name, value) in self.0 {
            let owned = |name| Ok(self.text(name)?.map(str::to_owned));
            match name.as_str() {
                "name" => o.name = owned("name")?.unwrap_or_default(),
                "start" => o.start_date = self.day("start")?,
                "end" => o.end_date = self.day("end")?,
                "time" => o.reset_time_override = owned("time")?,
                "startTime" => o.reset_time_override = owned("startTime")?,
                "endTime" => o.end_time_override = owned("endTime")?,
                "url" => o.source_url = owned("url")?,
                "video" => o.video = owned("video")?,
                "note" => o.note = owned("note")?,
                "kind" => {
                    let kind = self.text("kind")?.and_then(TaskKind::from_name);
                    o.kind = kind.map_or_else(|| bad("kind"), Ok)?;
                }
                "weekday" => {
                    let day = self.text("weekday")?;
                    let day = day.map(|day| Weekday::from_name(day).map_or_else(|| bad("weekday"), Ok));
                    o.reset_weekday = day.transpose()?;
                }
                "day" => o.reset_day = self.number("day")?,
                "cutoff" => o.cutoff_minutes = self.number("cutoff")?,
                "anchor" => o.biweekly_anchor = self.day("anchor")?,
                "optional" => match value {
                    Json::Bool(optional) => o.is_optional = *optional,
                    _ => return bad("optional"),
                },
                "target" => o.target = value.as_i32().map_or_else(|| bad("target"), Ok)?,
                _ => {}
            }
        }
        Ok(o)
    }
}

fn bad<T>(name: &str) -> Result<T> {
    invalid(format!("'{name}' 값을 확인하세요."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppData, Game, Task, TaskKind};

    const NOW: DateTime = DateTime::day(2026, 12, 21);

    fn import(ops: &mut Homework, json: &str) -> Result<ImportResult> {
        apply(ops, &Json::parse(json).unwrap(), NOW)
    }

    #[test]
    fn 같은_키는_고치고_새_키는_추가한다() {
        let game = Game { name: "게임".into(), preset_id: Some("galaxy".into()), ..Game::default() };
        let mut data = AppData { games: vec![game], ..AppData::default() };
        let mut ops = Homework::open(&mut data).unwrap();
        let winter = r#"{"events":[{"preset":"galaxy","key":"ev-1","name":"가져온 일정",
            "start":"2026-12-17","end":"2027-01-07","time":"4:00","url":"https://example.com/1"},
            {"preset":"puzzle","key":"puzzle-1","name":"없는 게임"}]}"#;
        let first = import(&mut ops, winter).unwrap();
        assert_eq!((first.created, first.skipped.len(), first.skipped[0].key.as_str()), (1, 1, "puzzle-1"));
        let id = first.items[0].id.clone();
        let put = ops.task(&id).unwrap().clone();
        assert_eq!((put.kind, put.reset_time_override.as_deref()), (TaskKind::Season, Some("04:00")));
        assert_eq!(put.end_date, Some(DateTime::day(2027, 1, 7)));

        let mine = TaskOptions { is_optional: true, target: 3, ..TaskOptions::from(&put) };
        ops.update_task(&id, mine, NOW).unwrap();
        ops.set_count(&id, 2, NOW).unwrap();
        let again = import(&mut ops, winter).unwrap();
        assert_eq!((again.created, again.updated, again.unchanged), (0, 0, 1));
        let moved = import(&mut ops, r#"{"events":[{"preset":"galaxy","key":"ev-1","end":"2027-01-14"}]}"#).unwrap();
        let put = ops.task(&id).unwrap();
        assert_eq!((moved.updated, put.end_date), (1, Some(DateTime::day(2027, 1, 14))));
        assert!(put.name == "가져온 일정" && put.is_optional && put.target == 3 && put.count == 2);

        // 시작과 종료의 시각을 따로 넣고, 같은 날에 끝나는 것도 받는다.
        let day = r#"{"events":[{"preset":"galaxy","key":"ev-2","name":"방송 보상",
            "start":"2026-12-24","end":"2026-12-24","startTime":"18:00","endTime":"9:00"}]}"#;
        assert!(import(&mut ops, day).unwrap_err().0.starts_with("events[0] 'ev-2': 종료"));
        let day = import(&mut ops, &day.replace("9:00", "23:59")).unwrap().items[0].id.clone();
        let put = ops.task(&day).unwrap();
        let times = (put.reset_time_override.as_deref(), put.end_time_override.as_deref());
        assert_eq!(times, (Some("18:00"), Some("23:59")));
        ops.remove_task(&day).unwrap();

        let open =
            ops.add_task(&ops.games()[0].id.clone(), TaskOptions::new("상시", TaskKind::Season)).unwrap().clone();
        let taken = TaskOptions { source_key: Some("ev-1".into()), ..TaskOptions::from(&open) };
        assert!(ops.update_task(&open.id, taken, NOW).is_err());
    }

    #[test]
    fn 마지막_항목이_잘못되면_앞의_수정과_추가도_남기지_않는다() {
        let mut data = AppData::default();
        let mut ops = Homework::open(&mut data).unwrap();
        ops.add_preset("galaxy").unwrap();
        let mut templates = Templates::built_in().clone();
        let first =
            Json::parse(r#"{"events":[{"preset":"galaxy","key":"a","name":"기존","end":"2027-01-01"}]}"#).unwrap();
        apply(&mut ops, &first, NOW).unwrap();
        apply_to_templates(&mut templates, &first, NOW).unwrap();
        let (before, shared) = (ops.games().to_vec(), templates.clone());
        let batch = Json::parse(
            r#"{"events":[
            {"preset":"galaxy","key":"a","name":"수정"},
            {"preset":"galaxy","key":"b","name":"추가","end":"2027-01-02"},
            {"preset":"galaxy","key":"c","name":"실패","target":0}]}"#,
        )
        .unwrap();
        for result in [apply(&mut ops, &batch, NOW), apply_to_templates(&mut templates, &batch, NOW)] {
            assert!(result.unwrap_err().0.starts_with("events[2]"));
        }
        assert_eq!(ops.games(), before);
        assert_eq!(templates, shared);
    }

    #[test]
    fn 잘못된_항목은_위치와_함께_거부한다() {
        let game = Game { name: "게임".into(), preset_id: Some("galaxy".into()), ..Game::default() };
        let mut data = AppData { games: vec![game], ..AppData::default() };
        let mut ops = Homework::open(&mut data).unwrap();
        for (json, message) in [
            (r#"{"events":[{"preset":"galaxy","key":"ev-2"}]}"#, "events[0] 'ev-2': 숙제 이름이 필요합니다."),
            (
                r#"{"events":[{"preset":"galaxy","key":"k","wrong":1}]}"#,
                "events[0]: 잘못되었거나 중복된 항목 'wrong'입니다.",
            ),
            (
                r#"{"events":[{"preset":"galaxy","key":"k","key":"k"}]}"#,
                "events[0]: 잘못되었거나 중복된 항목 'key'입니다.",
            ),
            (r#"{"events":[{"key":"k"}]}"#, "events[0] 'k': game과 preset 중 하나만 지정하세요."),
            (
                r#"{"events":[{"preset":"galaxy","key":"k","name":"x","start":"2026-1-1"}]}"#,
                "events[0] 'k': 'start' 값을 확인하세요.",
            ),
            (
                r#"{"events":[{"preset":"galaxy","key":"k","name":"x","target":1.5}]}"#,
                "events[0] 'k': 'target' 값을 확인하세요.",
            ),
            (
                r#"{"events":[{"preset":"galaxy","key":"k","time":"4:00","startTime":"4:00"}]}"#,
                "events[0]: time과 startTime 중 하나만 지정하세요.",
            ),
            (r#"{"events":[5]}"#, "events[0]: 일정은 객체로 입력하세요."),
            (r#"{"events":[],"more":1}"#, "가져올 일정은 {\"events\":[…]} 형식으로 입력하세요."),
            ("[]", "가져올 일정은 {\"events\":[…]} 형식으로 입력하세요."),
        ] {
            assert_eq!(import(&mut ops, json).unwrap_err().0, message);
        }
        let many = format!(r#"{{"events":[{}]}}"#, vec!["1"; MAX_EVENTS + 1].join(","));
        assert!(import(&mut ops, &many).unwrap_err().0.contains("500"));
    }

    #[test]
    fn 템플릿에도_같은_파일을_넣는다() {
        let mut templates = Templates::built_in().clone();
        let mut import = |json: &str| apply_to_templates(&mut templates, &Json::parse(json).unwrap(), NOW);
        let first = import(
            r#"{"events":[{"preset":"galaxy","key":"ev-1","name":"가져온 일정","start":"2026-12-17","end":"2027-01-07"},
            {"preset":"galaxy","key":"ev-0","name":"끝난 일정","end":"2026-12-20"},
            {"preset":"none","key":"x","name":"없는 게임","end":"2027-01-07"}]}"#,
        )
        .unwrap();
        assert_eq!((first.created, &first.items[0].game_id, &first.items[0].id), (1, &"galaxy".into(), &"ev-1".into()));
        assert_eq!(first.skipped.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(), ["ev-0", "x"]);
        let moved = import(r#"{"events":[{"preset":"galaxy","key":"ev-1","end":"2027-01-14"}]}"#).unwrap();
        assert_eq!((moved.created, moved.updated), (0, 1));
        for (json, message) in [
            (
                r#"{"events":[{"game":"g","key":"k","name":"x"}]}"#,
                "events[0] 'k': 템플릿에 넣을 때는 preset을 지정하세요.",
            ),
            (
                r#"{"events":[{"preset":"galaxy","key":"k","name":"x"}]}"#,
                "events[0] 'k': 템플릿의 이벤트에는 종료일이 필요합니다.",
            ),
        ] {
            // 실패하면 넣다 만 것이 남으므로 사본에 넣는다.
            let result = apply_to_templates(&mut templates.clone(), &Json::parse(json).unwrap(), NOW);
            assert_eq!(result.unwrap_err().0, message);
        }
        let events = &templates.find("galaxy").unwrap().events;
        assert_eq!((events.len(), events[0].end_date), (1, Some(DateTime::day(2027, 1, 14))));
    }

    #[test]
    fn 동기화로_겹친_키도_계속_갱신한다() {
        let twin = |id: &str| Task {
            id: id.into(),
            name: "쌍둥이".into(),
            kind: TaskKind::Season,
            source_key: Some("ev-1".into()),
            ..Task::default()
        };
        let game = Game {
            name: "게임".into(),
            preset_id: Some("galaxy".into()),
            tasks: vec![twin("a"), twin("b")],
            ..Game::default()
        };
        let mut data = AppData { games: vec![game], ..AppData::default() };
        let mut ops = Homework::open(&mut data).unwrap();
        let result = import(&mut ops, r#"{"events":[{"preset":"galaxy","key":"ev-1","end":"2027-01-15"}]}"#).unwrap();
        assert_eq!((result.updated, result.items[0].id.as_str()), (1, "a"));
    }
}
