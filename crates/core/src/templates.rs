//! 모든 계정이 함께 쓰는 템플릿. 서버가 저장하고 관리자만 고친다.
//!
//! 위젯은 서버에서 받은 것을 숙제 파일 옆에 두어 연결이 끊겨도 쓰고, 명령줄 도구도 그 파일을 읽는다.
//! 템플릿을 고쳐도 이미 가져간 게임은 바뀌지 않는다. 새로 더한 숙제와 이벤트만 `GamePreset::fresh`로 알린다.
//! 이벤트의 이름과 기간처럼 공지를 따라가는 것과 숙제의 노트, 영상은 예외로, 고치면 `Templates::follow`가
//! 가져간 숙제에도 옮긴다.

use crate::clock;
use crate::codes::{self, RedeemCode};
use crate::ids::new_id;
use crate::json::to_file_text;
use crate::model::{Game, Task, TaskKind};
use crate::ops::{self, EventPut, GameOptions, Result, TaskOptions, check_index, normalize_time, validate_games};
use crate::presets::{GamePreset, PRESETS, TaskPreset};
use crate::store::{StoreError, write_atomically};
use crate::time::DateTime;
use crate::{Invalid, invalid};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const MAX_GAMES: usize = 200;
const MAX_TASKS: usize = 200;
const MAX_EVENTS: usize = 200;
const MAX_NAME: usize = 100;
const MAX_NOTE: usize = 500;
const MAX_TARGET: i32 = 999;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Templates {
    /// 서버가 내용으로 만든 값. 처음부터 들어 있는 것이면 비어 있다.
    pub version: String,
    pub games: Vec<GamePreset>,
}

impl Templates {
    pub fn built_in() -> &'static Self {
        static BUILT_IN: LazyLock<Templates> =
            LazyLock::new(|| Templates { version: String::new(), games: PRESETS.clone() });
        &BUILT_IN
    }

    fn path(data_file: &Path) -> PathBuf {
        data_file.with_extension("templates.json")
    }

    /// 마지막으로 서버에서 받은 템플릿. 없거나 읽을 수 없으면 처음부터 들어 있는 것을 쓴다. 연결되면 다시 받는다.
    pub fn load(data_file: &Path) -> Self {
        let saved = fs::read(Self::path(data_file)).ok().and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok());
        let mut templates = saved.filter(|t| t.check().is_ok()).unwrap_or_else(|| Self::built_in().clone());
        templates.drop_ended(DateTime::now_in_korea());
        templates
    }

    pub fn save(&self, data_file: &Path) -> std::result::Result<(), StoreError> {
        write_atomically(&Self::path(data_file), to_file_text(self).as_bytes(), || Ok(()))
    }

    pub fn find(&self, id: &str) -> Result<&GamePreset> {
        self.games.iter().find(|p| p.id == id).ok_or_else(|| missing(id))
    }

    /// 이 게임이 가져온 템플릿.
    pub fn of(&self, game: &Game) -> Option<&GamePreset> {
        self.find(game.preset_id.as_deref()?).ok()
    }

    /// 이 게임에 알릴 새 숙제. 같은 템플릿의 게임이 둘이면 앞의 것에만 알린다.
    pub fn fresh<'a>(&'a self, games: &'a [Game], game: &'a Game) -> Vec<&'a TaskPreset> {
        let first = games.iter().find(|g| g.preset_id == game.preset_id).is_some_and(|first| first.id == game.id);
        self.of(game).filter(|_| first).map(|preset| preset.fresh(game).collect()).unwrap_or_default()
    }

    /// 이 게임에서 아직 쓸 수 있는 리딤코드. 이미 쓴 것도 들어 있다.
    pub fn codes(&self, game: &Game, now: DateTime) -> impl Iterator<Item = &RedeemCode> {
        self.of(game).into_iter().flat_map(|preset| &preset.codes).filter(move |code| code.is_open(now))
    }

    /// 끝난 이벤트를 뺀다. 이미 가져간 숙제는 그대로 남는다. 뺀 것이 있으면 true.
    pub fn drop_ended(&mut self, now: DateTime) -> bool {
        let mut dropped = false;
        for preset in self.games.iter_mut().filter(|preset| !preset.events.is_empty()) {
            let (game, before) = (preset.create_game_with(|_| false), preset.events.len());
            preset.events.retain(|event| !has_ended(&game, event, now));
            dropped |= preset.events.len() != before;
        }
        dropped
    }

    /// 저장하거나 보여 줄 수 있는 내용인지.
    pub fn check(&self) -> Result<()> {
        let mut ids = HashSet::new();
        if self.games.len() > MAX_GAMES || self.games.iter().any(|p| p.tasks.len() > MAX_TASKS) {
            return invalid(format!("템플릿은 {MAX_GAMES}개, 템플릿 하나의 숙제는 {MAX_TASKS}개까지 둘 수 있습니다."));
        }
        if self.games.iter().any(|p| p.events.len() > MAX_EVENTS) {
            return invalid(format!("템플릿 하나의 이벤트는 {MAX_EVENTS}개까지 둘 수 있습니다."));
        }
        for preset in &self.games {
            if preset.id.trim().is_empty() || !ids.insert(preset.id.as_str()) {
                return invalid("템플릿 ID가 없거나 중복됩니다.");
            }
            if preset.tasks.is_empty() {
                return invalid("템플릿에는 숙제가 하나 이상 필요합니다.");
            }
            let too_long = |text: &str, limit: usize| text.chars().count() > limit;
            let mut names = HashSet::new();
            for task in preset.all() {
                if task.id.trim().is_empty() || !ids.insert(task.id.as_str()) {
                    return invalid("템플릿 숙제의 ID가 없거나 중복됩니다.");
                }
                if !names.insert(task.name.as_str()) {
                    return invalid(format!("템플릿에 같은 이름의 숙제가 이미 있습니다. '{}'", task.name));
                }
                if task.target > MAX_TARGET {
                    return invalid(format!("템플릿 숙제의 횟수는 {MAX_TARGET}까지 정할 수 있습니다."));
                }
            }
            let mut keys = HashSet::new();
            for event in &preset.events {
                let Some(key) = &event.source_key else {
                    return invalid("템플릿의 이벤트에는 키가 필요합니다.");
                };
                if !keys.insert(key) {
                    return invalid(format!("템플릿에 같은 키 '{key}'의 이벤트가 이미 있습니다."));
                }
                if event.kind != TaskKind::Season || event.end_date.is_none() {
                    return invalid("템플릿의 이벤트에는 종료일이 필요합니다.");
                }
            }
            if too_long(&preset.name, MAX_NAME) || names.iter().any(|name| too_long(name, MAX_NAME)) {
                return invalid(format!("템플릿의 이름은 {MAX_NAME}자까지 적을 수 있습니다."));
            }
            if preset.note.as_deref().is_some_and(|note| too_long(note, MAX_NOTE)) {
                return invalid(format!("템플릿의 안내는 {MAX_NOTE}자까지 적을 수 있습니다."));
            }
            validate_games(&[preset.create_game()])?;
            codes::check(&preset.codes)?;
        }
        Ok(())
    }

    // ───── 관리자의 편집. 실패하면 고치다 만 것을 버려야 하므로 사본에 대고 부른다. ─────

    fn index(&self, id: &str) -> Result<usize> {
        self.games.iter().position(|p| p.id == id).ok_or_else(|| missing(id))
    }

    fn task_index(&self, id: &str, task_id: &str) -> Result<(usize, usize)> {
        let game = self.index(id)?;
        let task = self.games[game].tasks.iter().position(|t| t.id == task_id);
        let task = task.ok_or_else(|| {
            Invalid(format!("템플릿 '{id}'에서 숙제 ID를 찾을 수 없습니다. 입력값은 '{task_id}'입니다."))
        })?;
        Ok((game, task))
    }

    pub fn task(&self, id: &str, task_id: &str) -> Result<&TaskPreset> {
        let (game, task) = self.task_index(id, task_id)?;
        Ok(&self.games[game].tasks[task])
    }

    /// 새 템플릿을 끝에 넣는다. 처음 넣는 숙제는 새 숙제로 알리지 않는다.
    pub fn add(&mut self, options: GameOptions, note: Option<String>, tasks: Vec<TaskOptions>) -> Result<&GamePreset> {
        let id = self.new_id_for(options.preset_id.as_deref());
        let mut preset = blank(id);
        set_game(&mut preset, options, note)?;
        for options in tasks {
            place(&mut preset, new_task(options, None)?);
        }
        self.games.push(preset);
        self.check()?;
        Ok(self.games.last().expect("방금 넣었다"))
    }

    /// 전에 있던 템플릿의 ID면 다시 써서, 그 템플릿에서 가져간 게임과 이어지게 한다.
    fn new_id_for(&self, former: Option<&str>) -> String {
        let plain = |id: &&str| id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        former.filter(plain).filter(|id| !id.is_empty() && self.find(id).is_err()).map_or_else(new_id, Into::into)
    }

    /// 게임에서 템플릿으로 올릴 숙제. 기간이 있는 일정은 `put_event`로 따로 올리므로 뺀다. 이름이 같으면 앞의 것만 쓴다.
    /// 노트와 링크는 혼자 보려고 적은 것이므로 모두가 보는 템플릿에 싣지 않는다.
    pub fn tasks_of(game: &Game) -> Vec<TaskOptions> {
        let mut names = HashSet::new();
        let lasting = |t: &&Task| t.start_date.is_none() && t.end_date.is_none() && t.source_key.is_none();
        let shared = |t: &Task| TaskOptions { source_url: None, video: None, note: None, ..t.into() };
        game.tasks.iter().filter(lasting).filter(|t| names.insert(t.name.trim())).map(shared).collect()
    }

    pub fn update(&mut self, id: &str, options: GameOptions, note: Option<String>) -> Result<&GamePreset> {
        let index = self.index(id)?;
        let before = self.games[index].create_game();
        set_game(&mut self.games[index], options, note)?;
        ops::check_events(&before, &self.games[index].create_game())?;
        self.check()?;
        Ok(&self.games[index])
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        let index = self.index(id)?;
        self.games.remove(index);
        Ok(())
    }

    pub fn move_game(&mut self, id: &str, index: i32) -> Result<&GamePreset> {
        let from = self.index(id)?;
        let to = check_index(index, self.games.len())?;
        let preset = self.games.remove(from);
        self.games.insert(to, preset);
        Ok(&self.games[to])
    }

    /// 이 템플릿을 이미 가져간 계정에는 새 숙제로 알린다.
    pub fn add_task(&mut self, id: &str, options: TaskOptions, now: DateTime) -> Result<&GamePreset> {
        let index = self.index(id)?;
        let preset = &mut self.games[index];
        // 시계가 뒤로 가도 앞서 더한 것보다 늦어야 이미 알림을 치운 계정에도 알린다.
        let now = preset.latest().map_or(now, |latest| now.max(latest.plus(1)));
        place(preset, new_task(options, Some(now))?);
        self.check()?;
        Ok(&self.games[index])
    }

    /// 이름을 바꾸면 전의 이름을 남겨, 이미 가져간 계정에 새 숙제로 알리지 않는다.
    pub fn update_task(&mut self, id: &str, task_id: &str, options: TaskOptions) -> Result<&GamePreset> {
        let (index, at) = self.task_index(id, task_id)?;
        let preset = &mut self.games[index];
        let old = preset.tasks[at].clone();
        let mut task = TaskPreset { id: old.id, added_at: old.added_at, ..new_task(options, None)? };
        task.former_names = old.former_names.into_iter().filter(|name| *name != task.name).collect();
        if old.name != task.name {
            task.former_names.push(old.name);
        }
        if task.is_optional == old.is_optional {
            settle(preset, &task);
            preset.tasks[at] = task;
        } else {
            preset.tasks.remove(at);
            place(preset, task);
        }
        self.check()?;
        Ok(&self.games[index])
    }

    /// 이름이 같은 숙제가 있으면 고치고 없으면 더한다. `edit`는 `Homework::put_task`와 같다.
    pub fn put_task(
        &mut self,
        id: &str,
        name: &str,
        edit: impl FnOnce(Option<TaskOptions>) -> Result<TaskOptions>,
        now: DateTime,
    ) -> Result<EventPut> {
        let name = name.trim();
        let find = |preset: &GamePreset| preset.tasks.iter().find(|t| t.name == name).cloned();
        let existing = find(self.find(id)?);
        let before = existing.as_ref().map(|t| TaskOptions::from(&t.create_task()));
        let options = edit(before.clone())?;
        options.validate()?;
        let options = TaskOptions { name: name.into(), ..options }.normalize();
        let changed = before.as_ref() != Some(&options);
        let preset = match &existing {
            Some(_) if !changed => self.find(id)?,
            Some(old) => self.update_task(id, &old.id, options)?,
            None => self.add_task(id, options, now)?,
        };
        let task_id = find(preset).expect("방금 넣었다").id;
        Ok(EventPut { task_id, created: existing.is_none(), changed })
    }

    pub fn remove_task(&mut self, id: &str, task_id: &str) -> Result<&GamePreset> {
        let (index, at) = self.task_index(id, task_id)?;
        if self.games[index].tasks.len() == 1 {
            return invalid("템플릿에는 숙제가 하나 이상 필요합니다. 필요 없으면 템플릿을 지우세요.");
        }
        self.games[index].tasks.remove(at);
        Ok(&self.games[index])
    }

    pub fn event(&self, id: &str, key: &str) -> Result<&TaskPreset> {
        let event = self.find(id)?.events.iter().find(|event| event.source_key.as_deref() == Some(key.trim()));
        event.ok_or_else(|| Invalid(format!("템플릿 '{id}'에서 이벤트 키를 찾을 수 없습니다. 입력값은 '{key}'입니다.")))
    }

    /// 키가 같은 이벤트가 있으면 고치고 없으면 더한다. 더한 것은 이미 가져간 계정에 새 숙제로 알린다.
    /// `edit`는 `Homework::put_event`와 같다. 이미 끝난 것을 새로 넣으려 하면 넣지 않고 None을 돌려준다.
    pub fn put_event(
        &mut self,
        id: &str,
        key: &str,
        edit: impl FnOnce(TaskOptions) -> Result<TaskOptions>,
        now: DateTime,
    ) -> Result<Option<EventPut>> {
        let index = self.index(id)?;
        let preset = &mut self.games[index];
        let key = key.trim();
        let at = preset.events.iter().position(|event| event.source_key.as_deref() == Some(key));
        let before = at.map(|at| preset.events[at].clone());
        let blank = || TaskOptions::new("", TaskKind::Season);
        let options = edit(before.as_ref().map_or_else(blank, |event| (&event.create_task()).into()))?;
        let options = TaskOptions {
            source_key: Some(key.into()),
            kind: TaskKind::Season,
            biweekly_anchor: None,
            reset_weekday: None,
            reset_day: None,
            ..options
        };
        let latest = preset.latest().map_or(now, |latest| now.max(latest.plus(1)));
        let mut event = new_event(options, Some(latest))?;
        let put = |changed| EventPut { task_id: key.into(), created: before.is_none(), changed };
        let game = preset.create_game_with(|_| false);
        match (&before, at) {
            (Some(old), Some(at)) => {
                (event.id, event.added_at) = (old.id.clone(), old.added_at);
                if event == *old {
                    return Ok(Some(put(false)));
                }
                ops::check_event(&game, &event.create_task())?;
                preset.events[at] = event;
            }
            _ => {
                ops::check_event(&game, &event.create_task())?;
                if has_ended(&game, &event, now) {
                    return Ok(None);
                }
                preset.events.push(event);
            }
        }
        // 먼저 끝나는 것부터 보인다.
        preset.events.sort_by_key(|event| event.end_date);
        self.check()?;
        Ok(Some(put(true)))
    }

    pub fn remove_event(&mut self, id: &str, key: &str) -> Result<&GamePreset> {
        self.event(id, key)?;
        let index = self.index(id)?;
        self.games[index].events.retain(|event| event.source_key.as_deref() != Some(key.trim()));
        Ok(&self.games[index])
    }

    /// `old`에서 고친 이벤트와, 숙제의 노트와 영상을 이미 가져간 숙제에 옮긴다. 사용자가 직접 바꾼 값은 그대로 둔다.
    /// 숙제의 이름, 주기, 횟수는 저마다 정하는 것이라 옮기지 않는다.
    pub fn follow(&self, old: &Self, games: &mut [Game]) {
        for game in games {
            let Some((before, after)) = old.of(game).zip(self.of(game)) else { continue };
            for new in &after.tasks {
                let Some(old) = before.tasks.iter().find(|old| old.id == new.id) else { continue };
                if (&old.video, &old.note) == (&new.video, &new.note) {
                    continue;
                }
                for task in game.tasks.iter_mut().filter(|t| t.source_key.is_none() && new.is_called(&t.name)) {
                    keep_up_links(task, old, new);
                }
            }
            let mine = Game { reset_time: game.reset_time.clone(), ..Game::default() };
            for new in &after.events {
                let same = |event: &&TaskPreset| event.source_key == new.source_key;
                let Some(old) = before.events.iter().find(same).filter(|old| *old != new) else { continue };
                // 다른 주기로 바꾼 숙제에 남은 키는 이제 이 이벤트의 것이 아니다.
                let taken = |task: &&mut Task| task.kind == TaskKind::Season && task.source_key == new.source_key;
                for task in game.tasks.iter_mut().filter(taken) {
                    let times = (&task.reset_time_override, &task.end_time_override);
                    if (task.start_date, task.end_date) == (old.start_date, old.end_date)
                        && times == (&old.reset_time_override, &old.end_time_override)
                    {
                        let mut moved = Task {
                            start_date: new.start_date,
                            end_date: new.end_date,
                            reset_time_override: new.reset_time_override.clone(),
                            end_time_override: new.end_time_override.clone(),
                            ..task.clone()
                        };
                        // 이 게임의 초기화 시각으로는 시작하기 전에 끝나면, 템플릿의 시작 시각을 적어 기간을 지킨다.
                        if clock::is_reversed(&mine, &moved) && moved.reset_time_override.is_none() {
                            moved.reset_time_override = Some(after.reset_time.clone());
                        }
                        if !clock::is_reversed(&mine, &moved) {
                            *task = moved;
                        }
                    }
                    keep_up(&mut task.name, &old.name, &new.name);
                    keep_up(&mut task.source_url, &old.source_url, &new.source_url);
                    keep_up_links(task, old, new);
                }
            }
        }
    }

    /// 중요 또는 부가 목록 안에서의 순서.
    pub fn move_task(&mut self, id: &str, task_id: &str, index: i32) -> Result<&GamePreset> {
        let (game, at) = self.task_index(id, task_id)?;
        let tasks = &mut self.games[game].tasks;
        let important = tasks.iter().filter(|t| !t.is_optional).count();
        let (first, size) = if tasks[at].is_optional { (important, tasks.len() - important) } else { (0, important) };
        let to = first + check_index(index, size)?;
        let task = tasks.remove(at);
        tasks.insert(to, task);
        Ok(&self.games[game])
    }
}

/// 가져간 그대로인 값만 새 값으로 바꾼다.
fn keep_up<T: Clone + PartialEq>(mine: &mut T, old: &T, new: &T) {
    if mine == old {
        mine.clone_from(new);
    }
}

/// 직접 고치거나 지운 노트와 영상은 우연히 템플릿의 것과 같아도 바꾸지 않는다.
fn keep_up_links(task: &mut Task, old: &TaskPreset, new: &TaskPreset) {
    if !task.video_edited {
        keep_up(&mut task.video, &old.video, &new.video);
    }
    if !task.note_edited {
        keep_up(&mut task.note, &old.note, &new.note);
    }
}

fn missing(id: &str) -> Invalid {
    Invalid(format!("프리셋 '{id}'을 찾을 수 없습니다."))
}

fn blank(id: String) -> GamePreset {
    let game = Game::default();
    GamePreset {
        id,
        name: String::new(),
        reset_time: game.reset_time,
        weekly_reset_day: game.weekly_reset_day,
        tasks: vec![],
        events: vec![],
        note: None,
        monthly_reset_time: None,
        biweekly_anchor: None,
        codes: vec![],
    }
}

fn set_game(preset: &mut GamePreset, options: GameOptions, note: Option<String>) -> Result<()> {
    options.validate()?;
    preset.name = options.name.trim().into();
    preset.reset_time = normalize_time(Some(options.reset_time)).expect("검사한 시각이다");
    preset.weekly_reset_day = options.weekly_reset_day;
    preset.monthly_reset_time = normalize_time(options.monthly_reset_time);
    preset.biweekly_anchor = options.biweekly_anchor.map(DateTime::date);
    preset.note = note.map(|note| note.trim().to_owned()).filter(|note| !note.is_empty());
    Ok(())
}

fn new_task(options: TaskOptions, added_at: Option<DateTime>) -> Result<TaskPreset> {
    options.validate()?;
    let mut task = Task::default();
    options.apply(&mut task);
    Ok(TaskPreset {
        id: new_id(),
        name: task.name,
        kind: task.kind,
        is_optional: task.is_optional,
        reset_time_override: task.reset_time_override,
        biweekly_anchor: task.biweekly_anchor,
        reset_weekday: task.reset_weekday,
        reset_day: task.reset_day,
        cutoff_minutes: task.cutoff_minutes,
        target: task.target,
        former_names: vec![],
        added_at,
        source_key: None,
        start_date: None,
        end_date: None,
        end_time_override: None,
        source_url: task.source_url,
        video: task.video,
        note: task.note,
    })
}

fn new_event(options: TaskOptions, added_at: Option<DateTime>) -> Result<TaskPreset> {
    options.validate()?;
    let options = options.normalize();
    let (start_date, end_date) = (options.start_date, options.end_date);
    let (source_key, end_time_override) = (options.source_key.clone(), options.end_time_override.clone());
    let task = new_task(options, added_at)?;
    Ok(TaskPreset { start_date, end_date, end_time_override, source_key, ..task })
}

/// `game`은 그 템플릿의 초기화 시각을 가진 빈 게임이다.
fn has_ended(game: &Game, event: &TaskPreset, now: DateTime) -> bool {
    clock::season_end(game, &event.create_task()).is_some_and(|end| end <= now)
}

/// 다른 숙제가 전에 쓰던 이름을 새로 쓰면 이제 이 숙제의 이름이다.
fn settle(preset: &mut GamePreset, task: &TaskPreset) {
    for other in &mut preset.tasks {
        other.former_names.retain(|name| *name != task.name);
    }
}

/// 중요 숙제는 부가 숙제 앞에 넣는다.
fn place(preset: &mut GamePreset, task: TaskPreset) {
    settle(preset, &task);
    let first_optional = preset.tasks.iter().position(|t| t.is_optional);
    let at = first_optional.filter(|_| !task.is_optional).unwrap_or(preset.tasks.len());
    preset.tasks.insert(at, task);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppData, TaskKind};
    use crate::ops::Homework;
    use crate::time::HOUR;

    const NOW: DateTime = DateTime::day(2026, 12, 24).plus(12 * HOUR);

    fn weekly(name: &str) -> TaskOptions {
        TaskOptions::new(name, TaskKind::Weekly)
    }

    fn names(preset: &GamePreset) -> Vec<&str> {
        preset.tasks.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn 처음부터_들어_있는_것은_모두_올바르다() {
        let templates = Templates::built_in();
        templates.check().unwrap();
        assert!(templates.games.len() == 3 && templates.games.iter().all(|p| p.latest().is_none()));
        // 파일로 옮겨도 그대로다. 손상되면 처음 것을 쓴다.
        let folder = std::env::temp_dir().join(format!("dobongque-templates-{}", new_id()));
        let data = folder.join("data.json");
        assert_eq!(Templates::load(&data), *templates);
        fs::create_dir_all(&folder).unwrap();
        let mut mine = templates.clone();
        (mine.version, mine.games[0].name) = ("v1".into(), "바꾼 이름".into());
        mine.save(&data).unwrap();
        assert!(Templates::load(&data) == mine && folder.join("data.templates.json").exists());
        for broken in ["{", r#"{"version":"v","games":[{"id":""}]}"#] {
            fs::write(folder.join("data.templates.json"), broken).unwrap();
            assert_eq!(Templates::load(&data), *templates);
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn 새로_더한_숙제만_한_번_알린다() {
        let mut templates = Templates::built_in().clone();
        let mut data = AppData::default();
        let picked = ["선원 선물".to_owned(), "주간 보스".to_owned()];
        let id =
            Homework::open_with(&mut data, &templates).unwrap().add_preset_tasks("harbor", &picked).unwrap().id.clone();
        let fresh = |data: &AppData, templates: &Templates| -> Vec<String> {
            templates.fresh(&data.games, &data.games[0]).iter().map(|t| t.name.clone()).collect()
        };
        assert!(fresh(&data, &templates).is_empty(), "처음부터 있던 것은 일부러 뺀 것이다");

        templates.add_task("harbor", weekly("새 던전"), NOW).unwrap();
        templates.add_task("harbor", TaskOptions { is_optional: true, ..weekly("새 산책") }, NOW).unwrap();
        assert_eq!(fresh(&data, &templates), ["새 던전", "새 산책"]);
        // 이름을 바꿔도 이미 가져간 것은 새 숙제가 아니다.
        let boss = templates.find("harbor").unwrap().tasks.iter().find(|t| t.name == "주간 보스").unwrap().id.clone();
        templates.update_task("harbor", &boss, TaskOptions { target: 5, ..weekly("보스 토벌") }).unwrap();
        assert_eq!(fresh(&data, &templates), ["새 던전", "새 산책"]);

        // 하나만 가져오면 나머지도 본 것이다. 가져온 것을 지워도 다시 알리지 않는다.
        let mut ops = Homework::open_with(&mut data, &templates).unwrap();
        ops.add_preset_tasks("harbor", &["새 던전".into()]).unwrap();
        let added = ops.game(&id).unwrap().tasks.iter().find(|t| t.name == "새 던전").unwrap().id.clone();
        ops.remove_task(&added).unwrap();
        assert!(fresh(&data, &templates).is_empty());
        // 시계가 그대로여도 그 뒤에 더한 것은 알리고, 치우면 사라진다.
        templates.add_task("harbor", weekly("또 던전"), NOW).unwrap();
        assert_eq!(fresh(&data, &templates), ["또 던전"]);
        let mut twin = data.clone();
        twin.games.push(Game { id: "둘째".into(), ..data.games[0].clone() });
        assert!(templates.fresh(&twin.games, &twin.games[1]).is_empty(), "앞의 게임에만 알린다");
        Homework::open_with(&mut data, &templates).unwrap().see_template(&id).unwrap();
        assert!(fresh(&data, &templates).is_empty());
        assert_eq!(data.games[0].tasks[1].target, 3, "이미 가져간 숙제는 그대로다");
        // 새로 가져가는 계정에는 알릴 것이 없다.
        let mut other = AppData::default();
        Homework::open_with(&mut other, &templates).unwrap().add_preset("harbor").unwrap();
        assert!(fresh(&other, &templates).is_empty() && other.games[0].tasks.len() == 15);
        assert!(other.games[0].tasks.iter().any(|t| t.name == "보스 토벌" && t.target == 5));
    }

    #[test]
    fn 템플릿을_고친다() {
        let mut templates = Templates::built_in().clone();
        let game = Game {
            id: "g".into(),
            name: "별빛 여행".into(),
            preset_id: Some("star".into()),
            tasks: vec![
                Task { is_optional: true, ..named("산책") },
                named("던전"),
                Task { done_at: Some(NOW), ..named("던전") },
                Task { end_date: Some(NOW), kind: TaskKind::Season, ..named("축제") },
            ],
            ..Game::default()
        };
        let options = GameOptions { reset_time: "4:00".into(), ..GameOptions::from(&game) };
        let added = templates.add(options.clone(), Some(" ".into()), Templates::tasks_of(&game)).unwrap().clone();
        assert_eq!((names(&added), added.reset_time.as_str(), &added.note), (vec!["던전", "산책"], "04:00", &None));
        assert!(added.id == "star" && added.latest().is_none(), "지운 템플릿의 ID를 이어 쓴다");
        let other = templates.add(options.clone(), None, vec![weekly("하나")]).unwrap().id.clone();
        assert!(other != "star" && templates.games.len() == 5);

        let edited = templates.update("star", GameOptions::new("달빛"), Some("안내".into())).unwrap();
        assert_eq!((edited.name.as_str(), edited.note.as_deref(), edited.id.as_str()), ("달빛", Some("안내"), "star"));
        templates.add_task("star", weekly("셋"), NOW).unwrap();
        assert_eq!(names(templates.find("star").unwrap()), ["던전", "셋", "산책"]);
        let id = |templates: &Templates, at: usize| templates.find("star").unwrap().tasks[at].id.clone();
        let third = id(&templates, 1);
        assert_eq!(names(templates.move_task("star", &third, 0).unwrap()), ["셋", "던전", "산책"]);
        assert!(templates.clone().move_task("star", &third, 2).is_err());
        // 부가로 옮기면 그 목록의 끝으로 간다. ID는 그대로다.
        let moved = templates.update_task("star", &third, TaskOptions { is_optional: true, ..weekly("넷") }).unwrap();
        assert!(names(moved) == ["던전", "산책", "넷"] && moved.tasks[2].former_names == ["셋"]);
        assert!(moved.tasks[2].id == third && moved.tasks[2].added_at == Some(NOW));
        // 원래 이름으로 돌아오거나 다른 숙제가 그 이름을 쓰면 전의 이름에서 뺀다.
        let taken = templates.add_task("star", weekly("셋"), NOW).unwrap();
        assert!(taken.tasks.iter().all(|t| t.former_names.is_empty()));

        for (what, wrong) in [
            ("같은 이름", templates.clone().add_task("star", weekly(" 던전 "), NOW).is_err()),
            ("빈 이름", templates.clone().add_task("star", weekly(" "), NOW).is_err()),
            ("횟수", templates.clone().add_task("star", TaskOptions { target: 1000, ..weekly("많이") }, NOW).is_err()),
            ("긴 이름", templates.clone().add_task("star", weekly(&"가".repeat(101)), NOW).is_err()),
            ("긴 안내", templates.clone().update("star", options.clone(), Some("가".repeat(501))).is_err()),
            ("숙제 없음", templates.clone().add(options.clone(), None, vec![]).is_err()),
            (
                "시각",
                templates.clone().add(GameOptions { reset_time: "24:00".into(), ..options }, None, vec![]).is_err(),
            ),
            ("없는 템플릿", templates.clone().add_task("none", weekly("하나"), NOW).is_err()),
            ("없는 숙제", templates.clone().remove_task("star", "none").is_err()),
        ] {
            assert!(wrong, "{what}");
        }
        assert_eq!(templates.move_game("star", 0).unwrap().id, "star");
        for _ in 0..3 {
            let first = id(&templates, 0);
            templates.remove_task("star", &first).unwrap();
        }
        let last = id(&templates, 0);
        assert!(templates.remove_task("star", &last).is_err(), "마지막 숙제는 지울 수 없다");
        templates.remove("star").unwrap();
        assert!(templates.find("star").is_err() && templates.remove("star").is_err());
        templates.check().unwrap();
    }

    #[test]
    fn 이벤트를_나누고_고친_기간을_옮긴다() {
        let day = |d: i64| Some(NOW.date().plus_days(d));
        let event = |name: &str, start: i64, end: i64| {
            let options = TaskOptions { start_date: day(start), end_date: day(end), ..weekly(name) };
            move |old: TaskOptions| Ok(TaskOptions { target: old.target, ..options })
        };
        let mut templates = Templates::built_in().clone();
        let mut data = AppData::default();
        Homework::open_with(&mut data, &templates).unwrap().add_preset("harbor").unwrap();
        let fresh = |data: &AppData, templates: &Templates| -> Vec<String> {
            templates.fresh(&data.games, &data.games[0]).iter().map(|t| t.name.clone()).collect()
        };
        let put = templates.put_event("harbor", " harbor:1 ", event("출석", -1, 7), NOW).unwrap().unwrap();
        assert!(put.created && put.task_id == "harbor:1");
        assert!(!templates.put_event("harbor", "harbor:1", event("출석", -1, 7), NOW).unwrap().unwrap().changed);
        assert_eq!(templates.put_event("harbor", "harbor:0", event("끝난 것", -9, 0), NOW).unwrap(), None);
        templates.put_event("harbor", "harbor:2", event("교환", 1, 3), NOW).unwrap();
        assert_eq!(fresh(&data, &templates), ["교환", "출석"], "먼저 끝나는 것부터 알린다");
        assert_eq!(templates.find("harbor").unwrap().events[1].kind, TaskKind::Season);

        // 가져오면 키와 기간까지 들어가고, 이름을 바꿔도 다시 알리지 않는다.
        let picked = ["출석".to_owned(), "교환".to_owned()];
        Homework::open_with(&mut data, &templates).unwrap().add_preset_tasks("harbor", &picked).unwrap();
        let at = |data: &AppData, key: &str| {
            data.games[0].tasks.iter().position(|t| t.source_key.as_deref() == Some(key)).unwrap()
        };
        let (first, second) = (at(&data, "harbor:1"), at(&data, "harbor:2"));
        assert!(data.games[0].tasks[first].end_date == day(7) && fresh(&data, &templates).is_empty());
        assert!(data.games[0].tasks.iter().skip_while(|t| !t.is_optional).all(|t| t.is_optional), "부가 앞에 넣는다");
        data.games[0].tasks[first].name = "내 출석".into();
        data.games[0].tasks[first].target = 2;
        data.games[0].tasks[second].end_date = day(2);

        // 고친 것은 그대로 쓰던 값에만 옮긴다.
        let old = templates.clone();
        templates.put_event("harbor", "harbor:1", event("출석 보상", -1, 14), NOW).unwrap();
        templates.put_event("harbor", "harbor:2", event("상점 교환", 1, 5), NOW).unwrap();
        templates.follow(&old, &mut data.games);
        let tasks = &data.games[0].tasks;
        assert_eq!((tasks[first].name.as_str(), tasks[first].end_date, tasks[first].target), ("내 출석", day(14), 2));
        assert_eq!((tasks[second].name.as_str(), tasks[second].end_date), ("상점 교환", day(2)));
        assert!(fresh(&data, &templates).is_empty());

        // 끝나는 시각만 고쳐도 옮긴다. 하루짜리는 끝나는 시각이 있어야 한다.
        let old = templates.clone();
        let late = |old: TaskOptions| Ok(TaskOptions { end_time_override: Some("23:59".into()), ..old });
        assert!(templates.put_event("harbor", "harbor:1", late, NOW).unwrap().unwrap().changed);
        templates.follow(&old, &mut data.games);
        assert_eq!(data.games[0].tasks[first].end_time_override.as_deref(), Some("23:59"));
        let today = |time: Option<&str>| {
            let end_time_override = time.map(str::to_owned);
            move |old: TaskOptions| Ok(TaskOptions { end_time_override, ..event("오늘만", 0, 0)(old)? })
        };
        assert!(templates.clone().put_event("harbor", "harbor:9", today(None), NOW).is_err());
        assert!(templates.clone().put_event("harbor", "harbor:9", today(Some("22:00")), NOW).unwrap().unwrap().created);
        assert_eq!(templates.clone().put_event("harbor", "harbor:9", today(Some("12:00")), NOW).unwrap(), None);

        // 다음 회차는 이름이 같아도 새것이다. 키 없이 직접 적은 것은 이름으로 안다.
        templates.put_event("harbor", "harbor:3", event("내 출석", 0, 9), NOW).unwrap();
        assert_eq!(fresh(&data, &templates), ["내 출석"]);
        data.games[0].tasks[first].source_key = None;
        assert!(fresh(&data, &templates).is_empty());

        // 초기화 시각이 지나면 끝난 것이다. 이미 가져간 숙제는 남는다.
        let reset = day(5).unwrap().plus(5 * HOUR);
        assert!(!templates.drop_ended(reset.plus(-1)) && templates.drop_ended(reset));
        let keys: Vec<_> =
            templates.find("harbor").unwrap().events.iter().filter_map(|e| e.source_key.clone()).collect();
        assert_eq!(keys, ["harbor:3", "harbor:1"]);
        let mut other = AppData::default();
        Homework::open_with(&mut other, &templates).unwrap().add_preset("harbor").unwrap();
        assert!(other.games[0].tasks.len() == 14 && fresh(&other, &templates).is_empty());
        assert_eq!(other.games[0].tasks.last().map(|t| t.is_optional), Some(true));

        for (what, wrong) in [
            ("종료일 없음", templates.clone().put_event("harbor", "k", |_| Ok(weekly("새것")), NOW)),
            ("거꾸로", templates.clone().put_event("harbor", "k", event("새것", 5, 4), NOW)),
            ("숙제와 같은 이름", templates.clone().put_event("harbor", "k", event("주간 보스", 0, 4), NOW)),
            ("빈 키", templates.clone().put_event("harbor", " ", event("새것", 0, 4), NOW)),
            ("없는 템플릿", templates.clone().put_event("none", "k", event("새것", 0, 4), NOW)),
        ] {
            assert!(wrong.is_err(), "{what}");
        }
        assert!(templates.remove_event("harbor", "harbor:3").unwrap().events.len() == 1);
        assert!(templates.remove_event("harbor", "harbor:3").is_err());
        templates.check().unwrap();
    }

    #[test]
    fn 하루짜리_이벤트는_템플릿의_시각으로_검사한다() {
        let day = Some(NOW.date().plus_days(1));
        let until = |end: &str| {
            let end_time_override = Some(end.to_owned());
            move |old| {
                Ok(TaskOptions { name: "하루".into(), start_date: day, end_date: day, end_time_override, ..old })
            }
        };
        let mut templates = Templates::built_in().clone();
        // 은하 탐험대는 04:00에 초기화된다.
        for wrong in ["01:00", "04:00"] {
            let refused = templates.clone().put_event("galaxy", "k", until(wrong), NOW).unwrap_err().0;
            assert!(refused.starts_with("'하루': 종료"), "{refused}");
        }
        templates.put_event("galaxy", "k", until("08:00"), NOW).unwrap();
        assert!(templates.clone().put_event("galaxy", "k", until("01:00"), NOW).is_err(), "고칠 때도 검사한다");
        let at = |time: &str| GameOptions { reset_time: time.into(), ..GameOptions::new("은하 탐험대") };
        assert!(templates.clone().update("galaxy", at("09:00"), None).unwrap_err().0.contains("'하루' 일정이"));
        assert_eq!(templates.clone().update("galaxy", at("07:59"), None).unwrap().reset_time, "07:59");

        // 초기화 시각이 다른 게임에 옮길 때는 템플릿의 시작 시각을 함께 적는다.
        let mut data = AppData::default();
        let mut mine = Homework::open_with(&mut data, &templates).unwrap();
        let id = mine.add_preset_tasks("galaxy", &["하루".into()]).unwrap().id.clone();
        mine.update_game(&id, GameOptions { reset_time: "07:00".into(), ..mine.game(&id).unwrap().into() }).unwrap();
        let old = templates.clone();
        templates.put_event("galaxy", "k", until("06:00"), NOW).unwrap();
        templates.follow(&old, &mut data.games);
        let task = &data.games[0].tasks[0];
        let times = (task.reset_time_override.as_deref(), task.end_time_override.as_deref());
        assert_eq!(times, (Some("04:00"), Some("06:00")));
        assert!(!clock::is_reversed(&data.games[0], task));

        // 이미 뒤집힌 채 저장된 템플릿은 읽고, 다른 수정도 막지 않는다.
        templates.games[0].events[0].end_time_override = Some("01:00".into());
        templates.check().unwrap();
        templates.update("galaxy", at("4:00"), Some("안내".into())).unwrap();
        // 뒤집힌 기간은 이미 가져간 숙제에 옮기지 않는다.
        let mut game = data.games.remove(0);
        (game.tasks[0].reset_time_override, game.tasks[0].end_time_override) = (None, Some("08:00".into()));
        let mine = game.clone();
        templates.follow(&old, std::slice::from_mut(&mut game));
        assert_eq!(game, mine);
    }

    fn named(name: &str) -> Task {
        Task { name: name.into(), ..Task::default() }
    }
}
