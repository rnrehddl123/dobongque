//! 게임과 숙제를 고치고 조회하는 명령. 명령줄 도구, 서버, 위젯이 같은 규칙을 쓴다.
//!
//! 한 번 읽은 데이터에 적용한다. 저장 여부와 시각은 호출자가 결정한다.

use crate::address::Address;
use crate::clock;
use crate::codes::{self, RedeemCode, is_code};
use crate::icon;
use crate::ics;
use crate::ids::{ensure_ids, fresh_id};
use crate::launch;
use crate::model::{AppData, CUTOFF, Game, Language, OPACITY, SeasonPhase, Task, TaskKind, Theme, Weekday};
use crate::note::{self, MAX_NOTE};
use crate::presets::{self, GamePreset, TaskPreset};
use crate::removed::{Removed, put_back, take_ended};
use crate::stamina::Stamina;
use crate::templates::Templates;
use crate::time::{DAY, DateTime, HOUR, format_time, parse_time};
use crate::{Invalid, invalid};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

pub type Result<T> = std::result::Result<T, Invalid>;

#[derive(Clone, Debug, PartialEq)]
pub struct GameOptions {
    pub name: String,
    pub reset_time: String,
    pub weekly_reset_day: Weekday,
    pub monthly_reset_time: Option<String>,
    pub biweekly_anchor: Option<DateTime>,
    pub collapsed: bool,
    pub paused: bool,
    /// `Game::paused_until`. 새로 정하면 쉬게 하고, 그대로 둔 채 `paused`만 끄면 함께 지운다.
    pub paused_until: Option<DateTime>,
    pub muted: bool,
    pub preset_id: Option<String>,
    /// `Game::icon`. 템플릿에는 쓰지 않는다.
    pub icon: Option<String>,
}

impl GameOptions {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), ..Self::from(&Game::default()) }
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return invalid(tr!("게임 이름이 필요합니다.", "A game name is required."));
        }
        let monthly = self.monthly_reset_time.as_deref();
        if parse_time(&self.reset_time).is_none() || monthly.is_some_and(|t| parse_time(t).is_none()) {
            return invalid(tr!(
                "게임 초기화 시각은 00:00~23:59로 입력하세요.",
                "Enter the game's reset time from 00:00 to 23:59."
            ));
        }
        self.icon.as_deref().map_or(Ok(()), icon::check)
    }
}

impl From<&Game> for GameOptions {
    fn from(g: &Game) -> Self {
        Self {
            name: g.name.clone(),
            reset_time: g.reset_time.clone(),
            weekly_reset_day: g.weekly_reset_day,
            monthly_reset_time: g.monthly_reset_time.clone(),
            biweekly_anchor: g.biweekly_anchor,
            collapsed: g.collapsed,
            paused: g.paused,
            paused_until: g.paused_until,
            muted: g.muted,
            preset_id: g.preset_id.clone(),
            icon: g.icon.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TaskOptions {
    pub name: String,
    pub kind: TaskKind,
    pub is_optional: bool,
    pub target: i32,
    pub reset_time_override: Option<String>,
    pub biweekly_anchor: Option<DateTime>,
    pub reset_weekday: Option<Weekday>,
    pub reset_day: Option<i32>,
    /// `Task::cutoff_minutes`. 시즌이면 저장할 때 지운다.
    pub cutoff_minutes: Option<i32>,
    pub start_date: Option<DateTime>,
    pub end_date: Option<DateTime>,
    pub end_time_override: Option<String>,
    pub source_key: Option<String>,
    pub source_url: Option<String>,
    pub video: Option<String>,
    pub note: Option<String>,
}

impl TaskOptions {
    pub fn new(name: impl Into<String>, kind: TaskKind) -> Self {
        Self { name: name.into(), kind, ..Self::from(&Task::default()) }
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return invalid(tr!("숙제 이름이 필요합니다.", "A task name is required."));
        }
        if self.target < 1 {
            return invalid(tr!("목표 횟수는 1 이상이어야 합니다.", "The target count must be 1 or more."));
        }
        if self.reset_time_override.as_deref().is_some_and(|t| parse_time(t).is_none()) {
            return invalid(tr!(
                "숙제 초기화 시각은 00:00~23:59로 입력하세요.",
                "Enter the task's reset time from 00:00 to 23:59."
            ));
        }
        if self.reset_day.is_some_and(|day| !(1..=31).contains(&day)) {
            return invalid(tr!("월간 초기화 날짜는 1~31로 입력하세요.", "Enter the monthly reset date from 1 to 31."));
        }
        if self.cutoff_minutes.is_some_and(|minutes| !CUTOFF.contains(&minutes)) {
            return invalid(trf!(
                "입장 마감은 초기화 {}~{}분 전으로 입력하세요.",
                "Enter the entry cutoff as {} to {} minutes before the reset.",
                CUTOFF.start(),
                CUTOFF.end()
            ));
        }
        if self.end_time_override.as_deref().is_some_and(|t| parse_time(t).is_none()) {
            return invalid(tr!("종료 시각은 00:00~23:59로 입력하세요.", "Enter the end time from 00:00 to 23:59."));
        }
        self.check_period(None)?;
        let length = |text: &str| text.encode_utf16().count();
        if self.source_key.as_deref().is_some_and(|key| key.trim().is_empty() || length(key) > 200) {
            return invalid(tr!("일정 키는 1~200자로 입력하세요.", "Event keys must be 1 to 200 characters."));
        }
        // 위젯과 웹 화면이 그대로 여는 주소라서 웹 주소만 받는다.
        let wrong = |url: &Option<String>| {
            url.as_deref().is_some_and(|url| length(url) > 2000 || Address::parse(url).is_none())
        };
        if wrong(&self.source_url) {
            return invalid(tr!(
                "출처 주소는 http 또는 https 주소로 입력하세요.",
                "The source link must be an http or https address."
            ));
        }
        if wrong(&self.video) {
            return invalid(tr!(
                "영상 링크는 http 또는 https 주소로 입력하세요.",
                "The video link must be an http or https address."
            ));
        }
        if self.note.as_deref().is_some_and(|note| length(note) > MAX_NOTE) {
            return invalid(trf!(
                "노트는 {MAX_NOTE}자까지 적을 수 있습니다.",
                "Notes are limited to {MAX_NOTE} characters."
            ));
        }
        Ok(())
    }

    /// 시작하는 시각을 게임에서 가져오면 게임까지 보아야 기간이 맞는지 안다. 저장된 뒤에 게임의 시각이 바뀌어
    /// 뒤집힌 것은 일정이 열리지 않을 뿐이므로, 파일을 읽을 때는 게임 없이 검사한다.
    fn check_period(&self, game: Option<&Game>) -> Result<()> {
        let period = Task {
            kind: self.kind,
            start_date: self.start_date,
            end_date: self.end_date,
            reset_time_override: self.reset_time_override.clone(),
            end_time_override: self.end_time_override.clone(),
            ..Task::default()
        };
        if clock::is_forward(&period, game) {
            Ok(())
        } else if self.start_date.map(DateTime::date) == self.end_date.map(DateTime::date) {
            invalid(tr!(
                "종료일이 시작일과 같으면 종료 시각을 시작 시각보다 늦게 입력하세요.",
                "If it starts and ends on the same day, the end time must be later than the start time."
            ))
        } else {
            invalid(tr!("종료일은 시작일 이후로 입력하세요.", "The end date can't be before the start date."))
        }
    }

    /// 저장되는 모양으로 맞춘다. 검사를 통과한 뒤에만 쓴다.
    pub(crate) fn normalize(self) -> Self {
        let trim = |text: String| text.trim().to_owned();
        Self {
            name: trim(self.name),
            reset_time_override: normalize_time(self.reset_time_override),
            biweekly_anchor: self.biweekly_anchor.map(DateTime::date),
            cutoff_minutes: self.cutoff_minutes.filter(|_| self.kind != TaskKind::Season),
            start_date: self.start_date.map(DateTime::date),
            end_date: self.end_date.map(DateTime::date),
            end_time_override: normalize_time(self.end_time_override),
            source_key: self.source_key.map(trim),
            source_url: self.source_url.map(trim),
            video: self.video.map(trim),
            note: self.note.as_deref().and_then(note::clean),
            ..self
        }
    }

    pub(crate) fn apply(self, task: &mut Task) {
        let o = self.normalize();
        task.name = o.name;
        task.kind = o.kind;
        task.is_optional = o.is_optional;
        task.target = o.target;
        task.reset_time_override = o.reset_time_override;
        task.biweekly_anchor = o.biweekly_anchor;
        task.reset_weekday = o.reset_weekday;
        task.reset_day = o.reset_day;
        task.cutoff_minutes = o.cutoff_minutes;
        task.start_date = o.start_date;
        task.end_date = o.end_date;
        task.end_time_override = o.end_time_override;
        task.source_key = o.source_key;
        task.source_url = o.source_url;
        task.video = o.video;
        task.note = o.note;
    }
}

impl From<&Task> for TaskOptions {
    fn from(t: &Task) -> Self {
        Self {
            name: t.name.clone(),
            kind: t.kind,
            is_optional: t.is_optional,
            target: t.target,
            reset_time_override: t.reset_time_override.clone(),
            biweekly_anchor: t.biweekly_anchor,
            reset_weekday: t.reset_weekday,
            reset_day: t.reset_day,
            cutoff_minutes: t.cutoff_minutes,
            start_date: t.start_date,
            end_date: t.end_date,
            end_time_override: t.end_time_override.clone(),
            source_key: t.source_key.clone(),
            source_url: t.source_url.clone(),
            video: t.video.clone(),
            note: t.note.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct WidgetSettings {
    #[serde(serialize_with = "crate::json::number")]
    pub left: Option<f64>,
    #[serde(serialize_with = "crate::json::number")]
    pub top: Option<f64>,
    pub topmost: bool,
    pub hide_done: bool,
    pub hide_optional: bool,
    pub reminder_minutes: i32,
    /// 행동력이 가득 차기 몇 분 전에 미리 알릴지. 0이면 가득 찼을 때만 알린다.
    pub stamina_minutes: i32,
    pub compact: bool,
    /// 새 리딤코드가 나오면 알린다.
    pub code_alerts: bool,
    /// 단축키로 위젯을 부르거나 숨긴다.
    pub hotkey: bool,
    /// 위젯의 불투명도(%)
    pub opacity: u8,
    pub theme: Theme,
    /// 화면의 말. 없으면 Windows의 표시 언어를 따른다.
    pub language: Option<Language>,
}

impl WidgetSettings {
    fn validate(&self) -> Result<()> {
        if self.reminder_minutes < 0 || self.stamina_minutes < 0 {
            return invalid("알림 시간은 0분 이상이어야 합니다.");
        }
        if [self.left, self.top].into_iter().flatten().any(|v| !v.is_finite()) {
            return invalid("위젯 위치에 유한한 숫자를 입력하세요.");
        }
        if !OPACITY.contains(&self.opacity) {
            return invalid(format!("불투명도는 {}~{} 사이로 입력하세요.", OPACITY.start(), OPACITY.end()));
        }
        Ok(())
    }
}

impl From<&AppData> for WidgetSettings {
    fn from(d: &AppData) -> Self {
        Self {
            left: d.left,
            top: d.top,
            topmost: d.topmost,
            hide_done: d.hide_done,
            hide_optional: d.hide_optional,
            reminder_minutes: d.reminder_minutes,
            stamina_minutes: d.stamina_minutes,
            compact: d.compact,
            code_alerts: !d.mute_codes,
            hotkey: !d.mute_hotkey,
            opacity: d.opacity,
            theme: d.theme,
            language: d.language,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct TaskProgress<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub kind: TaskKind,
    pub is_optional: bool,
    pub count: i32,
    pub target: i32,
    pub done: bool,
    pub next_reset: Option<DateTime>,
    pub urgent: bool,
    /// 시작 전이거나 끝난 시즌 숙제와, 시작하기 전에 끝나게 적힌 일정은 false다.
    pub active: bool,
    pub starts_at: Option<DateTime>,
    pub ends_at: Option<DateTime>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct GameProgress<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub done: usize,
    pub remaining: usize,
    pub optional_done: usize,
    pub optional_remaining: usize,
    pub deadline: Option<DateTime>,
    pub urgent: bool,
    pub paused: bool,
    pub muted: bool,
    pub tasks: Vec<TaskProgress<'a>>,
}

/// 달력에 올리는 시즌 숙제 하나. 날짜는 달력 칸, 시각은 실제로 시작하고 끝나는 때다.
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SeasonEvent<'a> {
    pub game_id: &'a str,
    pub game_name: &'a str,
    pub preset_id: Option<&'a str>,
    pub id: &'a str,
    pub name: &'a str,
    pub is_optional: bool,
    pub phase: SeasonPhase,
    pub start_date: Option<DateTime>,
    pub end_date: Option<DateTime>,
    pub starts_at: Option<DateTime>,
    pub ends_at: Option<DateTime>,
    /// 시작하기 전에 끝나서 달력에 올리지 않는 일정. 기간을 고쳐야 한다.
    pub reversed: bool,
    pub count: i32,
    pub target: i32,
    pub done: bool,
    pub source_key: Option<&'a str>,
    pub source_url: Option<&'a str>,
    pub video: Option<&'a str>,
    pub note: Option<&'a str>,
}

impl SeasonEvent<'_> {
    /// 아직 끝나지 않았는데 기간이 뒤집혀 `Homework::calendar`에 넣지 못한 일정인지.
    pub fn is_skipped(&self, undone_only: bool) -> bool {
        self.reversed && self.phase != SeasonPhase::Ended && !(undone_only && self.done)
    }
}

/// 키로 넣은 일정이나 이름으로 넣은 숙제 하나의 처리 결과.
#[derive(Debug, PartialEq)]
pub struct EventPut {
    pub task_id: String,
    pub created: bool,
    pub changed: bool,
}

/// 한 게임의 리딤코드 하나.
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct GameCode<'a> {
    pub game_id: &'a str,
    pub game_name: &'a str,
    pub used: bool,
    /// 주소가 없던 코드에는 그 게임의 공식 교환 페이지를 적는다.
    #[serde(flatten)]
    pub code: RedeemCode,
}

/// 게임에 넣거나 고친 일정이 그 게임의 시각으로도 시작한 뒤에 끝나는지. 이름을 붙여 알린다.
pub fn check_event(game: &Game, task: &Task) -> Result<()> {
    TaskOptions::from(task).check_period(Some(game)).map_err(|e| Invalid(format!("'{}': {e}", task.name)))
}

/// 게임의 시각을 바꿔서 시작하기 전에 끝나게 되는 일정이 있으면 거부한다.
/// 전부터 그런 일정은 이름이나 아이콘을 고치는 것까지 막지 않도록 둔다.
pub fn check_events(before: &Game, after: &Game) -> Result<()> {
    let broken = |t: &&Task| clock::is_reversed(after, t) && !clock::is_reversed(before, t);
    let mut broken = after.tasks.iter().filter(broken);
    let Some(first) = broken.next() else { return Ok(()) };
    let more = match broken.count() {
        0 => String::new(),
        n => trf!(" 외 {n}개", " and {n} more"),
    };
    invalid(trf!(
        "초기화 시각을 {}로 바꾸면 '{}'{more} 일정이 시작하기 전에 끝납니다. 일정의 시작 시각을 직접 정하거나 종료 시각을 늦춘 뒤 바꾸세요.",
        "Changing the reset time to {} would make '{}'{more} end before it starts. Set the event's own start time or a later end time first.",
        after.reset_time,
        first.name
    ))
}

pub fn validate_games(games: &[Game]) -> Result<()> {
    for game in games {
        GameOptions::from(game).validate()?;
        for task in &game.tasks {
            TaskOptions::from(task).validate()?;
        }
        codes::check_used(&game.used_codes)?;
        game.stamina.as_ref().map_or(Ok(()), Stamina::check)?;
    }
    Ok(())
}

/// 실행할 파일을 적거나 지운다. 지금 이 PC에 있는 파일만 적는다.
fn put_path(paths: &mut BTreeMap<String, String>, id: &str, path: Option<&str>) -> Result<()> {
    match path {
        None => drop(paths.remove(id)),
        Some(path) => {
            launch::find(path)?;
            paths.insert(id.into(), launch::clean(path)?);
        }
    }
    Ok(())
}

pub struct Homework<'a> {
    data: &'a mut AppData,
    templates: &'a Templates,
}

impl<'a> Homework<'a> {
    /// ID가 없거나 겹치는 항목에 새 ID를 붙이고 저장된 설정을 모두 검사한다.
    pub fn open(data: &'a mut AppData) -> Result<Self> {
        Self::open_with(data, Templates::built_in())
    }

    /// 처음부터 들어 있는 것 대신 이 템플릿을 쓴다.
    pub fn open_with(data: &'a mut AppData, templates: &'a Templates) -> Result<Self> {
        ensure_ids(&mut data.games, None);
        WidgetSettings::from(&*data).validate()?;
        let mut paths = data.launch_paths.values().chain(data.task_launch_paths.values());
        paths.try_for_each(|path| launch::clean(path).map(drop))?;
        validate_games(&data.games)?;
        Ok(Self { data, templates })
    }

    pub fn games(&self) -> &[Game] {
        &self.data.games
    }

    /// 가져올 항목 하나라도 잘못되면 그 앞의 변경도 남기지 않는다.
    pub(crate) fn edit_games<T>(&mut self, edit: impl FnOnce(&mut Homework) -> Result<T>) -> Result<T> {
        let mut draft = AppData { games: self.data.games.clone(), ..AppData::default() };
        let result = edit(&mut Homework { data: &mut draft, templates: self.templates })?;
        self.data.games = draft.games;
        Ok(result)
    }

    fn game_index(&self, id: &str) -> Result<usize> {
        self.data.games.iter().position(|g| g.id == id).ok_or_else(|| {
            Invalid(trf!("게임 ID를 찾을 수 없습니다. 입력값은 '{id}'입니다.", "Couldn't find the game ID '{id}'."))
        })
    }

    fn task_index(&self, id: &str) -> Result<(usize, usize)> {
        self.data
            .games
            .iter()
            .enumerate()
            .find_map(|(g, game)| Some((g, game.tasks.iter().position(|t| t.id == id)?)))
            .ok_or_else(|| {
                Invalid(trf!("숙제 ID를 찾을 수 없습니다. 입력값은 '{id}'입니다.", "Couldn't find the task ID '{id}'."))
            })
    }

    pub fn game(&self, id: &str) -> Result<&Game> {
        Ok(&self.data.games[self.game_index(id)?])
    }

    pub fn task(&self, id: &str) -> Result<&Task> {
        let (game, task) = self.task_index(id)?;
        Ok(&self.data.games[game].tasks[task])
    }

    /// 프리셋 ID로 연결된 게임을 찾는다. 가져오는 쪽은 기기마다 다른 게임 ID를 몰라도 된다.
    pub fn preset_game(&self, preset_id: &str) -> Option<&Game> {
        self.data.games.iter().find(|g| g.preset_id.as_deref() == Some(preset_id))
    }

    fn check_preset(&self, id: &str) -> Result<&'a GamePreset> {
        let preset = self.templates.find(id)?;
        match self.preset_game(id) {
            Some(_) => invalid(tr!("이미 추가한 프리셋입니다.", "This template has already been added.")),
            None => Ok(preset),
        }
    }

    fn push(&mut self, game: Game) -> &Game {
        self.data.games.push(game);
        ensure_ids(&mut self.data.games, None);
        self.data.games.last().expect("방금 넣었다")
    }

    /// 숙제를 모두 넣는다. 옛 템플릿에 남은 뒤집힌 일정은 고르거나 고칠 수 없으므로 빼고 넣는다.
    pub fn add_preset(&mut self, preset_id: &str) -> Result<&Game> {
        let mut game = self.check_preset(preset_id)?.create_game();
        let tasks = std::mem::take(&mut game.tasks);
        game.tasks = tasks.into_iter().filter(|task| !clock::is_reversed(&game, task)).collect();
        Ok(self.push(game))
    }

    /// 프리셋에서 고른 숙제만 넣는다. 연결된 게임이 없으면 만들고, 있으면 빠진 숙제만 더한다. 쉬던 게임이면 꺼낸다.
    pub fn add_preset_tasks(&mut self, preset_id: &str, names: &[String]) -> Result<&Game> {
        let preset = self.templates.find(preset_id)?;
        if names.is_empty() {
            return invalid(tr!("숙제를 하나 이상 고르세요.", "Choose at least one task."));
        }
        if let Some(name) = names.iter().find(|name| preset.all().all(|t| t.name != **name)) {
            return invalid(trf!("프리셋에 '{name}' 숙제가 없습니다.", "The template has no task named '{name}'."));
        }
        let picked = |task: &TaskPreset| names.contains(&task.name);
        let Some(id) = self.preset_game(preset_id).map(|g| g.id.clone()) else {
            let game = preset.create_game_with(picked);
            game.tasks.iter().try_for_each(|task| check_event(&game, task))?;
            return Ok(self.push(game));
        };
        let index = self.game_index(&id)?;
        let game = &self.data.games[index];
        let new = preset.all().filter(|task| picked(task) && !task.is_in(game)).map(TaskPreset::create_task);
        let new: Vec<_> = new.collect();
        // 템플릿과 초기화 시각이 다른 게임일 수 있다. 하나라도 맞지 않으면 아무것도 넣지 않는다.
        new.iter().try_for_each(|task| check_event(game, task))?;
        let added = !new.is_empty();
        for task in new {
            append(&mut self.data.games[index], task);
        }
        if added {
            let game = &mut self.data.games[index];
            (game.paused, game.paused_until) = (false, None);
        }
        ensure_ids(&mut self.data.games, None);
        self.see_template(&id)
    }

    /// 템플릿에 새로 더해진 숙제를 다 보았다고 적는다. 더 더해질 때까지 알리지 않는다.
    pub fn see_template(&mut self, game_id: &str) -> Result<&Game> {
        let index = self.game_index(game_id)?;
        let game = &mut self.data.games[index];
        if let Some(preset) = self.templates.of(game) {
            game.template_seen = game.template_seen.max(preset.latest());
        }
        Ok(game)
    }

    /// 리딤코드를 썼다고 적거나 되돌린다. 목록에서 이미 사라진 코드도 받는다.
    pub fn use_code(&mut self, game_id: &str, code: &str, used: bool) -> Result<&Game> {
        let index = self.game_index(game_id)?;
        if !is_code(code) {
            return invalid(tr!("리딤코드를 확인하세요.", "Check the redeem code."));
        }
        codes::set_used(&mut self.data.games[index], code, used);
        Ok(&self.data.games[index])
    }

    pub fn codes(&self, game_id: Option<&str>, unused_only: bool, now: DateTime) -> Result<Vec<GameCode<'_>>> {
        let templates = self.templates;
        let codes = self.select(game_id, now)?.into_iter().flat_map(|game| {
            templates.codes(game, now).map(move |code| GameCode {
                game_id: &game.id,
                game_name: &game.name,
                used: codes::is_used(game, &code.code),
                code: RedeemCode { url: codes::redeem_url(game.preset_id.as_deref(), code), ..code.clone() },
            })
        });
        Ok(codes.filter(|code| !unused_only || !code.used).collect())
    }

    /// 지금 게임에서 본 행동력을 적는다. None이면 지운다.
    pub fn set_stamina(&mut self, game_id: &str, stamina: Option<Stamina>) -> Result<&Game> {
        let index = self.game_index(game_id)?;
        stamina.as_ref().map_or(Ok(()), Stamina::check)?;
        self.data.games[index].stamina = stamina;
        Ok(&self.data.games[index])
    }

    pub fn upgrade(&mut self, game_id: Option<&str>) -> Result<usize> {
        match game_id {
            None => Ok(presets::upgrade_all(self.data)),
            Some(id) => {
                let index = self.game_index(id)?;
                Ok(presets::upgrade(&mut self.data.games[index]))
            }
        }
    }

    pub fn add_game(&mut self, options: GameOptions) -> Result<&Game> {
        let game = self.apply_game(Game::default(), options)?;
        Ok(self.push(game))
    }

    pub fn update_game(&mut self, id: &str, options: GameOptions) -> Result<&Game> {
        let index = self.game_index(id)?;
        let game = self.apply_game(self.data.games[index].clone(), options)?;
        check_events(&self.data.games[index], &game)?;
        self.data.games[index] = game;
        Ok(&self.data.games[index])
    }

    fn apply_game(&self, game: Game, options: GameOptions) -> Result<Game> {
        options.validate()?;
        // 새로 연결하면 그때까지의 숙제는 본 것으로 친다.
        let template_seen = match options.preset_id.as_deref().filter(|id| game.preset_id.as_deref() != Some(id)) {
            Some(id) => self.check_preset(id)?.latest(),
            None => game.template_seen,
        };
        // 쉬던 게임을 꺼낼 때 전에 정한 날이 남아 다시 쉬게 되지 않도록, 새로 정한 날만 쉬라는 뜻으로 본다.
        let until = options.paused_until.map(DateTime::date);
        let paused = options.paused || until.is_some() && until != game.paused_until.map(DateTime::date);
        Ok(Game {
            template_seen,
            name: options.name.trim().to_owned(),
            reset_time: normalize_time(Some(options.reset_time)).expect("검사한 시각이다"),
            weekly_reset_day: options.weekly_reset_day,
            monthly_reset_time: normalize_time(options.monthly_reset_time),
            biweekly_anchor: options.biweekly_anchor.map(DateTime::date),
            collapsed: options.collapsed,
            paused,
            paused_until: until.filter(|_| paused),
            muted: options.muted,
            preset_id: options.preset_id,
            icon: options.icon,
            ..game
        })
    }

    pub fn remove_game(&mut self, id: &str) -> Result<Game> {
        let index = self.game_index(id)?;
        let game = self.data.games.remove(index);
        self.data.prune_launch_paths();
        Ok(game)
    }

    /// 이 PC에서 게임을 실행할 파일. 저장한 뒤에 지워졌을 수 있으므로 실행하기 전에 `launch::find`로 다시 본다.
    pub fn launch_path(&self, id: &str) -> Option<&str> {
        self.data.launch_paths.get(id).map(String::as_str)
    }

    /// 실행할 파일을 정하거나 None으로 지운다. 지금 있는 파일만 받는다.
    pub fn set_launch_path(&mut self, id: &str, path: Option<&str>) -> Result<()> {
        self.game_index(id)?;
        put_path(&mut self.data.launch_paths, id, path)
    }

    /// 이 PC에서 숙제를 대신 할 매크로. 게임의 실행 파일처럼 실행하기 전에 다시 확인한다.
    pub fn task_launch_path(&self, id: &str) -> Option<&str> {
        self.data.task_launch_paths.get(id).map(String::as_str)
    }

    /// 숙제의 매크로를 정하거나 None으로 지운다. 지금 있는 파일만 받는다.
    pub fn set_task_launch_path(&mut self, id: &str, path: Option<&str>) -> Result<()> {
        self.task_index(id)?;
        put_path(&mut self.data.task_launch_paths, id, path)
    }

    pub fn move_game(&mut self, id: &str, index: i32) -> Result<()> {
        let from = self.game_index(id)?;
        let to = check_index(index, self.data.games.len())?;
        let game = self.data.games.remove(from);
        self.data.games.insert(to, game);
        Ok(())
    }

    pub fn add_task(&mut self, game_id: &str, options: TaskOptions) -> Result<&Task> {
        let index = self.game_index(game_id)?;
        options.validate()?;
        options.check_period(Some(&self.data.games[index]))?;
        check_key(&self.data.games[index], None, options.source_key.as_deref())?;
        let mut task = Task { id: fresh_id(&self.data.games), ..Task::default() };
        options.apply(&mut task);
        (task.note_edited, task.video_edited) = (task.note.is_some(), task.video.is_some());
        let at = append(&mut self.data.games[index], task);
        Ok(&self.data.games[index].tasks[at])
    }

    pub fn update_task(&mut self, id: &str, options: TaskOptions, now: DateTime) -> Result<&Task> {
        let (g, t) = self.task_index(id)?;
        let game = &mut self.data.games[g];
        options.validate()?;
        options.check_period(Some(game))?;
        // 두 기기에서 같은 일정을 각각 가져온 뒤 합쳐지면 키가 겹칠 수 있다. 키를 바꾸지 않는 수정은 막지 않는다.
        let key = options.source_key.as_deref().map(str::trim);
        if key != game.tasks[t].source_key.as_deref() {
            check_key(game, Some(t), key)?;
        }
        let moved = game.tasks[t].is_optional != options.is_optional;
        let mut task = game.tasks.remove(t);
        let (target, note, video) = (task.target, task.note.clone(), task.video.clone());
        options.apply(&mut task);
        // 지운 것도 직접 고친 것이다.
        task.note_edited |= task.note != note;
        task.video_edited |= task.video != video;
        // 목표를 바꾸면 새 요일과 날짜로 보아 이번 주기에 실제로 채운 횟수만 새 목표로 가져온다.
        clock::retarget(game, &mut task, target, now);
        let at = if moved {
            append(game, task)
        } else {
            game.tasks.insert(t, task);
            t
        };
        Ok(&self.data.games[g].tasks[at])
    }

    /// 키가 같은 숙제가 있으면 고치고 없으면 시즌 숙제로 추가한다. 같은 내용으로 다시 호출해도 결과가 같다.
    /// `edit`는 현재 설정(새 숙제는 기본값)을 받아 바꿀 부분만 바꾼 설정을 돌려준다.
    pub fn put_event(
        &mut self,
        game_id: &str,
        key: &str,
        edit: impl FnOnce(TaskOptions) -> Result<TaskOptions>,
        now: DateTime,
    ) -> Result<EventPut> {
        let game = self.game(game_id)?;
        let key = key.trim();
        if key.is_empty() {
            return invalid("일정 키가 필요합니다.");
        }
        let same = || game.tasks.iter().filter(|t| t.source_key.as_deref() == Some(key));
        let existing = same().find(|t| t.kind == TaskKind::Season);
        // 일정을 다른 주기로 바꾼 숙제에는 키가 남는다. 이제 일정이 아니므로 덮어쓰지 않는다.
        if let (None, Some(other)) = (existing, same().next()) {
            return invalid(trf!(
                "키 '{key}'가 일정이 아닌 숙제 '{}'에 남아 있습니다. 그 숙제의 키를 지우거나 시즌으로 바꾼 뒤 넣으세요.",
                "The key '{key}' is still on '{}', which isn't an event. Clear that task's key or make it seasonal first.",
                other.name
            ));
        }
        let task_id = existing.map(|t| t.id.clone());
        let before = existing.map_or_else(
            || TaskOptions { source_key: Some(key.into()), ..TaskOptions::new("", TaskKind::Season) },
            TaskOptions::from,
        );
        let options = TaskOptions { source_key: Some(key.into()), ..edit(before.clone())? };
        options.validate()?;
        // 저장되는 모양으로 맞춘 뒤 비교해야 "5:00"과 "05:00" 같은 차이를 변경으로 보지 않는다.
        let options = options.normalize();
        let Some(task_id) = task_id else {
            let task_id = self.add_task(game_id, options)?.id.clone();
            return Ok(EventPut { task_id, created: true, changed: true });
        };
        let changed = options != before;
        if changed {
            self.update_task(&task_id, options, now)?;
        }
        Ok(EventPut { task_id, created: false, changed })
    }

    /// 이름이 같은 숙제가 있으면 고치고 없으면 추가한다. 어느 숙제인지 분명하지 않으면 거부한다.
    /// `edit`는 현재 설정(새 숙제는 None)을 받아 바꿀 부분만 바꾼 설정을 돌려준다. 이름은 바꾸지 않는다.
    pub fn put_task(
        &mut self,
        game_id: &str,
        name: &str,
        edit: impl FnOnce(Option<TaskOptions>) -> Result<TaskOptions>,
        now: DateTime,
    ) -> Result<EventPut> {
        let name = name.trim();
        let mut same = self.game(game_id)?.tasks.iter().filter(|t| t.name == name);
        let existing = same.next();
        if same.next().is_some() {
            return invalid("이 게임에 이름이 같은 숙제가 둘 이상 있습니다. 하나만 남기거나 이름을 바꾼 뒤 넣으세요.");
        }
        if existing.is_some_and(|t| t.source_key.is_some()) {
            return invalid("이름이 같은 일정이 이미 있습니다. 키가 있는 일정은 일정 가져오기로 고치세요.");
        }
        let before = existing.map(|t| (t.id.clone(), TaskOptions::from(t)));
        let options = edit(before.as_ref().map(|(_, options)| options.clone()))?;
        options.validate()?;
        let options = TaskOptions { name: name.into(), ..options }.normalize();
        let Some((task_id, before)) = before else {
            let task_id = self.add_task(game_id, options)?.id.clone();
            return Ok(EventPut { task_id, created: true, changed: true });
        };
        let changed = options != before;
        if changed {
            self.update_task(&task_id, options, now)?;
        }
        Ok(EventPut { task_id, created: false, changed })
    }

    pub fn remove_task(&mut self, id: &str) -> Result<Removed> {
        let (game, index) = self.task_index(id)?;
        let game = &mut self.data.games[game];
        let removed = Removed { game_id: game.id.clone(), index, task: game.tasks.remove(index) };
        self.data.prune_launch_paths();
        Ok(removed)
    }

    pub fn remove_ended(&mut self, game_id: Option<&str>, now: DateTime) -> Result<Vec<Removed>> {
        self.select(game_id, now)?;
        let removed = take_ended(&mut self.data.games, game_id, now);
        self.data.prune_launch_paths();
        Ok(removed)
    }

    /// 지운 숙제를 되살린다. 하나라도 넣을 수 없으면 모두 그대로 둔다. 지운 뒤에 게임의 시각이 바뀌었거나 같은 일정을
    /// 다시 넣었을 수 있으므로 지금 게임에 견주어 본다.
    pub fn restore(&mut self, removed: Vec<Removed>) -> Result<()> {
        let (mut ids, mut keys) = (HashSet::new(), HashSet::new());
        for Removed { game_id, task, .. } in &removed {
            let game = self.game(game_id)?;
            if task.id.trim().is_empty() {
                return invalid(tr!("되살릴 숙제 ID가 비어 있습니다.", "The task ID to restore is missing."));
            }
            TaskOptions::from(task).validate()?;
            check_event(game, task)?;
            let key = task.source_key.as_deref().map(str::trim);
            check_key(game, None, key)?;
            if !ids.insert(task.id.as_str()) || key.is_some_and(|key| !keys.insert((game_id.as_str(), key))) {
                return invalid(trf!(
                    "되살릴 목록에 '{}' 숙제가 두 번 있습니다.",
                    "'{}' appears twice in the list to restore.",
                    task.name
                ));
            }
        }
        put_back(&mut self.data.games, removed);
        Ok(())
    }

    /// 화면처럼 중요/부가 목록 안에서 0부터 센다.
    pub fn move_task(&mut self, id: &str, index: i32) -> Result<()> {
        let (game, task) = self.task_index(id)?;
        let tasks = &mut self.data.games[game].tasks;
        let optional = tasks[task].is_optional;
        let places: Vec<usize> = (0..tasks.len()).filter(|&i| tasks[i].is_optional == optional).collect();
        let to = check_index(index, places.len())?;
        let from = places.iter().position(|&i| i == task).expect("같은 목록에 있다");
        let mut section: Vec<Task> = places.iter().map(|&i| std::mem::take(&mut tasks[i])).collect();
        let moved = section.remove(from);
        section.insert(to, moved);
        for (place, task) in places.into_iter().zip(section) {
            tasks[place] = task;
        }
        Ok(())
    }

    pub fn set_count(&mut self, id: &str, count: i32, now: DateTime) -> Result<&Task> {
        let (game, task) = self.task_index(id)?;
        let task = &mut self.data.games[game].tasks[task];
        if count < 0 || count > task.target {
            return invalid(trf!("횟수는 0부터 {}까지 입력하세요.", "Enter a count from 0 to {}.", task.target));
        }
        clock::set_count(task, count, now);
        Ok(task)
    }

    pub fn set_done(&mut self, id: &str, done: bool, now: DateTime) -> Result<&Task> {
        let target = self.task(id)?.target;
        self.set_count(id, if done { target } else { 0 }, now)
    }

    pub fn mark_game(&mut self, id: &str, done: bool, now: DateTime, important_only: bool) -> Result<usize> {
        let index = self.game_index(id)?;
        let game = &mut self.data.games[index];
        let mut changed = 0;
        for i in 0..game.tasks.len() {
            let task = &game.tasks[i];
            // 시작 전이거나 끝난 시즌 숙제는 한꺼번에 완료하지 않는다. 해제는 모두 적용한다.
            if important_only && task.is_optional || done && !clock::is_active(game, task, now) {
                continue;
            }
            let count = if done { task.target } else { 0 };
            if clock::current_count(game, task, now) == count {
                continue;
            }
            clock::set_count(&mut game.tasks[i], count, now);
            changed += 1;
        }
        Ok(changed)
    }

    pub fn settings(&self) -> WidgetSettings {
        WidgetSettings::from(&*self.data)
    }

    pub fn update_settings(&mut self, settings: WidgetSettings) -> Result<WidgetSettings> {
        settings.validate()?;
        let s = settings;
        let data = &mut *self.data;
        (data.left, data.top, data.topmost) = (s.left, s.top, s.topmost);
        (data.hide_done, data.hide_optional) = (s.hide_done, s.hide_optional);
        (data.reminder_minutes, data.stamina_minutes, data.compact) =
            (s.reminder_minutes, s.stamina_minutes, s.compact);
        (data.mute_codes, data.mute_hotkey) = (!s.code_alerts, !s.hotkey);
        (data.opacity, data.theme, data.language) = (s.opacity, s.theme, s.language);
        Ok(self.settings())
    }

    /// 게임을 주지 않으면 지금 쉬는 게임은 뺀다.
    fn select(&self, game_id: Option<&str>, now: DateTime) -> Result<Vec<&Game>> {
        Ok(match game_id {
            None => self.games().iter().filter(|game| !game.is_paused(now)).collect(),
            Some(id) => vec![self.game(id)?],
        })
    }

    pub fn status(&self, now: DateTime, game_id: Option<&str>, undone_only: bool) -> Result<Vec<GameProgress<'_>>> {
        Ok(self.select(game_id, now)?.into_iter().map(|game| progress(game, now, undone_only)).collect())
    }

    /// 달력에 올릴 시즌 숙제를 시작이 빠른 순으로 돌려준다. 달을 지정하면 그 달에 하루라도 걸친 것만 고른다.
    /// 시작일과 종료일이 모두 없는 숙제는 날짜를 알 수 없으므로 달을 지정하지 않았을 때만 포함한다.
    pub fn events(
        &self,
        now: DateTime,
        game_id: Option<&str>,
        month: Option<DateTime>,
    ) -> Result<Vec<SeasonEvent<'_>>> {
        let mut events = Vec::new();
        for game in self.select(game_id, now)? {
            for t in game.tasks.iter().filter(|t| t.kind == TaskKind::Season) {
                let (starts, ends) = (clock::season_start(game, t), clock::season_end(game, t));
                if let Some(first) = month
                    && (starts.is_none() && ends.is_none()
                        || starts.is_some_and(|at| at >= first.plus_months(1))
                        || ends.is_some_and(|at| at <= first))
                {
                    continue;
                }
                let count = clock::current_count(game, t, now);
                events.push(SeasonEvent {
                    game_id: &game.id,
                    game_name: &game.name,
                    preset_id: game.preset_id.as_deref(),
                    id: &t.id,
                    name: &t.name,
                    is_optional: t.is_optional,
                    phase: clock::phase(game, t, now),
                    start_date: t.start_date.map(DateTime::date),
                    end_date: t.end_date.map(DateTime::date),
                    starts_at: starts,
                    ends_at: ends,
                    reversed: clock::is_reversed(game, t),
                    count,
                    target: t.target,
                    done: count >= t.target,
                    source_key: t.source_key.as_deref(),
                    source_url: t.source_url.as_deref(),
                    video: t.video.as_deref(),
                    note: t.note.as_deref(),
                });
            }
        }
        events.sort_by_key(|e| (e.starts_at.unwrap_or(DateTime::MIN), e.ends_at.unwrap_or(DateTime::MAX)));
        Ok(events)
    }

    /// 남은 일정을 달력 앱이 읽는 iCalendar로 돌려준다.
    pub fn calendar(&self, now: DateTime, game_id: Option<&str>, undone_only: bool) -> Result<String> {
        Ok(ics::calendar(self.select(game_id, now)?, undone_only, now))
    }
}

fn progress(game: &Game, now: DateTime, undone_only: bool) -> GameProgress<'_> {
    let within = |at: Option<DateTime>, limit: i64| at.is_some_and(|at| at.since(now) < limit);
    let alerts = game.alerts_at(now);
    // 입장이 마감된 숙제는 더 할 수 없으므로 급하지 않고, 그 게임의 다음 기한을 가리지도 않는다.
    let limit = |t| Some(clock::effective_deadline(game, t, now)).filter(|at| *at > now && *at != DateTime::MAX);
    let mut tasks: Vec<TaskProgress> = game
        .tasks
        .iter()
        .map(|t| {
            let count = clock::current_count(game, t, now);
            let done = count >= t.target;
            let active = clock::is_active(game, t, now);
            let next = Some(clock::next_reset(game, t, now)).filter(|at| *at != DateTime::MAX);
            let tag = clock::has_own_reset(game, t, now);
            TaskProgress {
                id: &t.id,
                name: &t.name,
                kind: t.kind,
                is_optional: t.is_optional,
                count,
                target: t.target,
                done,
                next_reset: next,
                urgent: alerts && active && tag && !done && within(limit(t), DAY),
                active,
                starts_at: clock::season_start(game, t),
                ends_at: clock::season_end(game, t),
            }
        })
        .collect();
    // 시작 전이거나 끝난 시즌 숙제는 목록에는 남기고 집계와 기한에서 뺀다.
    let count =
        |optional, done| tasks.iter().filter(|t| t.active && t.is_optional == optional && t.done == done).count();
    let (done, remaining, optional_done, optional_remaining) =
        (count(false, true), count(false, false), count(true, true), count(true, false));
    let undone = game.tasks.iter().zip(&tasks).filter(|(_, t)| t.active && !t.is_optional && !t.done);
    let deadline = undone.filter_map(|(task, _)| limit(task)).min();
    if undone_only {
        tasks.retain(|t| t.active && !t.done);
    }
    GameProgress {
        id: &game.id,
        name: &game.name,
        done,
        remaining,
        optional_done,
        optional_remaining,
        deadline,
        urgent: alerts && within(deadline, 3 * HOUR),
        paused: game.is_paused(now),
        muted: game.muted,
        tasks,
    }
}

/// 중요 숙제는 부가 숙제 앞에 넣는다.
fn append(game: &mut Game, task: Task) -> usize {
    let first_optional = game.tasks.iter().position(|t| t.is_optional);
    let at = first_optional.filter(|_| !task.is_optional).unwrap_or(game.tasks.len());
    game.tasks.insert(at, task);
    at
}

/// 같은 게임 안에서 키 하나는 숙제 하나만 가리킨다.
fn check_key(game: &Game, own: Option<usize>, key: Option<&str>) -> Result<()> {
    let Some(key) = key.map(str::trim) else { return Ok(()) };
    let taken = |(i, t): (usize, &Task)| Some(i) != own && t.source_key.as_deref() == Some(key);
    if game.tasks.iter().enumerate().any(taken) {
        return invalid(format!("이 게임에 같은 키 '{key}'의 숙제가 이미 있습니다."));
    }
    Ok(())
}

pub(crate) fn check_index(index: i32, size: usize) -> Result<usize> {
    match usize::try_from(index) {
        Ok(index) if index < size => Ok(index),
        _ => invalid(format!("순서는 0부터 {}까지 입력하세요.", size as i64 - 1)),
    }
}

pub(crate) fn normalize_time(time: Option<String>) -> Option<String> {
    time.map(|text| parse_time(&text).map_or(text, format_time))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::is_done;
    use crate::time::MINUTE;
    use TaskKind::*;

    const NOW: DateTime = DateTime::day(2026, 12, 21).plus(4 * HOUR + 30 * MINUTE);

    fn ids(game: &Game) -> Vec<String> {
        game.tasks.iter().map(|t| t.id.clone()).collect()
    }

    #[test]
    fn 게임을_추가하고_고치고_옮긴다() {
        let mut data = AppData::default();
        let mut ops = Homework::open(&mut data).unwrap();
        let a = ops.add_game(GameOptions::new("같은 이름")).unwrap().id.clone();
        let b = ops.add_game(GameOptions::new("같은 이름")).unwrap().id.clone();
        assert!(a != b && !a.is_empty());
        let options = GameOptions {
            name: " 수정 ".into(),
            reset_time: "6:08".into(),
            weekly_reset_day: Weekday::Friday,
            monthly_reset_time: Some("12:00".into()),
            biweekly_anchor: Some(NOW),
            collapsed: true,
            paused: true,
            paused_until: None,
            muted: true,
            preset_id: Some("harbor".into()),
            icon: Some(icon::write(icon::tests::png(128, 128)).unwrap()),
        };
        let edited = GameOptions::from(ops.update_game(&a, options.clone()).unwrap());
        let expected = GameOptions {
            name: "수정".into(),
            reset_time: "06:08".into(),
            biweekly_anchor: Some(NOW.date()),
            ..options.clone()
        };
        assert_eq!(edited, expected);
        // 이미 연결된 프리셋을 그대로 두는 수정은 막지 않는다.
        ops.update_game(&a, expected.clone()).unwrap();
        ops.move_game(&b, 0).unwrap();
        assert_eq!(ops.games()[0].id, b);
        let puzzle = ops.add_preset("puzzle").unwrap();
        assert!(puzzle.tasks.len() == 6 && puzzle.tasks.iter().all(|t| !t.id.is_empty()));

        let bad = |o: GameOptions| GameOptions { name: "실패".into(), ..o };
        let base = GameOptions::new("실패");
        assert!(ops.add_preset("puzzle").is_err() && ops.add_preset("unknown").is_err());
        assert!(ops.add_game(GameOptions::new(" ")).is_err());
        assert!(ops.update_game(&a, bad(GameOptions { reset_time: "24:00".into(), ..base.clone() })).is_err());
        assert!(
            ops.update_game(&a, bad(GameOptions { monthly_reset_time: Some("12:60".into()), ..base.clone() })).is_err()
        );
        assert!(ops.update_game(&a, bad(GameOptions { preset_id: Some("unknown".into()), ..base.clone() })).is_err());
        assert!(ops.update_game(&a, bad(GameOptions { icon: Some("그림".into()), ..base.clone() })).is_err());
        assert!(ops.update_game(&b, bad(GameOptions { preset_id: Some("puzzle".into()), ..base })).is_err());
        assert!(ops.move_game(&a, 3).is_err() && ops.move_game(&a, -1).is_err() && ops.remove_game("unknown").is_err());
        assert!(GameOptions::from(ops.game(&a).unwrap()) == expected && ops.games().len() == 3);
        ops.remove_game(&b).unwrap();
        assert!(ops.game(&b).is_err());
    }

    #[test]
    fn 숙제를_추가하고_고치고_옮긴다() {
        let mut data = AppData::default();
        let mut ops = Homework::open(&mut data).unwrap();
        let a = ops
            .add_game(GameOptions { preset_id: Some("harbor".into()), ..GameOptions::new("게임") })
            .unwrap()
            .id
            .clone();
        let first = ops.add_task(&a, TaskOptions::new("주간 보스 3회", Weekly)).unwrap().id.clone();
        assert_eq!(ops.upgrade(Some(&a)).unwrap(), 1);
        assert_eq!(ops.task(&first).unwrap().target, 3);
        let optional = |name: &str| TaskOptions { is_optional: true, ..TaskOptions::new(name, Daily) };
        let extra = ops.add_task(&a, optional("둘")).unwrap().id.clone();
        let second = ops.add_task(&a, TaskOptions::new("둘", Daily)).unwrap().id.clone();
        assert_eq!(ids(ops.game(&a).unwrap()), [first.clone(), second.clone(), extra.clone()]);
        ops.move_task(&second, 0).unwrap();
        assert_eq!(ids(ops.game(&a).unwrap()), [second.clone(), first.clone(), extra.clone()]);

        let edit = TaskOptions {
            is_optional: true,
            target: 4,
            reset_time_override: Some("07:20".into()),
            biweekly_anchor: Some(NOW.date()),
            ..TaskOptions::new("변경", Biweekly)
        };
        assert_eq!(TaskOptions::from(ops.update_task(&second, edit.clone(), NOW).unwrap()), edit);
        assert_eq!(ids(ops.game(&a).unwrap()), [first.clone(), extra.clone(), second.clone()]);
        ops.move_task(&second, 0).unwrap();
        assert_eq!(ids(ops.game(&a).unwrap()), [first.clone(), second.clone(), extra.clone()]);

        let fail = TaskOptions::new("실패", Daily);
        assert!(ops.add_task(&a, TaskOptions::new("", Daily)).is_err());
        assert!(ops.update_task(&second, TaskOptions { target: 0, ..fail.clone() }, NOW).is_err());
        assert!(
            ops.update_task(&second, TaskOptions { reset_time_override: Some("오전".into()), ..fail }, NOW).is_err()
        );
        assert!(ops.move_task(&second, -1).is_err() && ops.move_task(&second, 2).is_err());
        assert!(ops.set_count(&second, 5, NOW).is_err() && ops.set_count(&second, -1, NOW).is_err());
        assert!(ops.remove_task("unknown").is_err());
        assert_eq!(TaskOptions::from(ops.task(&second).unwrap()), edit);

        ops.set_count(&first, 2, NOW).unwrap();
        assert_eq!(ops.set_done(&second, true, NOW).unwrap().done_at, Some(NOW));
        let status = ops.status(NOW, Some(&a), true).unwrap();
        let p = &status[0];
        assert_eq!((p.done, p.remaining, p.optional_done, p.optional_remaining), (0, 1, 1, 1));
        assert!(p.tasks.len() == 2 && p.urgent, "월요일 초기화 30분 전");
        drop(status);
        ops.set_done(&second, false, NOW).unwrap();
        assert_eq!(ops.mark_game(&a, true, NOW, true).unwrap(), 1);
        assert_eq!((ops.task(&first).unwrap().count, ops.task(&second).unwrap().count), (3, 0));
        assert_eq!(ops.mark_game(&a, true, NOW, false).unwrap(), 2);
        assert_eq!(ops.mark_game(&a, true, NOW, false).unwrap(), 0);
        assert_eq!(ops.mark_game(&a, false, NOW, false).unwrap(), 3);
        // 목표를 줄이면 상한에 맞추고, 늘리면 채운 만큼 남긴다.
        ops.set_count(&second, 3, NOW).unwrap();
        let fewer = ops.update_task(&second, TaskOptions { target: 2, ..edit.clone() }, NOW).unwrap();
        assert!(fewer.count == 2 && fewer.done_at.is_some());
        let more = ops.update_task(&second, edit, NOW).unwrap();
        assert!(more.count == 2 && more.done_at.is_none());
        ops.set_count(&first, 2, NOW).unwrap();
        let removed = ops.remove_task(&first).unwrap();
        assert!(removed.game_id == a && removed.index == 0 && removed.task.id == first);
        assert_eq!(ids(ops.game(&a).unwrap()), [second.clone(), extra.clone()]);
        // 하나라도 잘못되었으면 아무것도 되살리지 않는다.
        let lost = Removed { game_id: "unknown".into(), ..removed.clone() };
        let broken = Removed { task: Task { name: " ".into(), ..removed.task.clone() }, ..removed.clone() };
        for wrong in [lost, broken] {
            assert!(ops.restore(vec![removed.clone(), wrong]).is_err() && ops.game(&a).unwrap().tasks.len() == 2);
        }
        ops.restore(vec![removed.clone()]).unwrap();
        let back = &ops.game(&a).unwrap().tasks[0];
        assert!(back.name == removed.task.name && back.count == 2 && back.id != first);
        assert!(ops.remove_ended(None, NOW).unwrap().is_empty() && ops.remove_ended(Some("unknown"), NOW).is_err());
    }

    #[test]
    fn 기한과_긴급_표시() {
        let mut data = AppData::default();
        let mut ops = Homework::open(&mut data).unwrap();
        let g = ops.add_game(GameOptions::new("게임")).unwrap().id.clone();
        for (name, kind) in [("기본", Daily), ("주간", Weekly), ("시즌", Season)] {
            ops.add_task(&g, TaskOptions::new(name, kind)).unwrap();
        }
        let special = TaskOptions { reset_time_override: Some("06:00".into()), ..TaskOptions::new("별도", Daily) };
        ops.add_task(&g, special).unwrap();
        let status = ops.status(NOW, None, false).unwrap();
        assert!(status[0].deadline == Some(NOW.plus(30 * MINUTE)) && status[0].urgent);
        assert_eq!(status[0].tasks.iter().map(|t| t.urgent).collect::<Vec<_>>(), [false, true, false, true]);
        assert!(status[0].tasks[2].next_reset.is_none());
        assert!(!ops.status(NOW.plus(-150 * MINUTE), None, false).unwrap()[0].urgent, "정확히 세 시간");
        // 알리지 않는 게임은 급하다고 하지 않고, 쉬는 게임은 따로 고를 때만 보인다.
        let quiet = GameOptions { muted: true, ..GameOptions::from(ops.game(&g).unwrap()) };
        ops.update_game(&g, quiet.clone()).unwrap();
        let status = ops.status(NOW, None, false).unwrap();
        assert!(status[0].muted && status[0].deadline.is_some() && !status[0].urgent);
        assert!(status[0].tasks.iter().all(|t| !t.urgent));
        drop(status);
        ops.update_game(&g, GameOptions { muted: false, paused: true, ..quiet.clone() }).unwrap();
        assert!(ops.status(NOW, None, false).unwrap().is_empty() && ops.events(NOW, None, None).unwrap().is_empty());
        let status = ops.status(NOW, Some(&g), false).unwrap();
        assert!(status[0].paused && status[0].remaining == 4 && !status[0].urgent);
        drop(status);
        ops.update_game(&g, GameOptions { muted: false, ..quiet }).unwrap();

        ops.mark_game(&g, true, NOW, false).unwrap();
        assert!(ops.status(NOW, None, false).unwrap()[0].deadline.is_none());

        let settings = WidgetSettings {
            left: Some(-1.5),
            top: Some(3.0),
            topmost: true,
            hide_done: true,
            hide_optional: true,
            reminder_minutes: 0,
            stamina_minutes: 0,
            compact: true,
            code_alerts: false,
            hotkey: false,
            opacity: 60,
            theme: Theme::Light,
            language: Some(Language::English),
        };
        ops.update_settings(settings.clone()).unwrap();
        assert!(ops.update_settings(WidgetSettings { reminder_minutes: -1, ..settings.clone() }).is_err());
        assert!(ops.update_settings(WidgetSettings { stamina_minutes: -1, ..settings.clone() }).is_err());
        assert!(ops.update_settings(WidgetSettings { left: Some(f64::NAN), ..settings.clone() }).is_err());
        for opacity in [59, 101] {
            assert!(ops.update_settings(WidgetSettings { opacity, ..settings.clone() }).is_err());
        }
        assert_eq!(ops.settings(), settings);
    }

    #[cfg(windows)]
    #[test]
    fn 실행_파일은_게임과_따로_적고_함께_지운다() {
        let program = launch::tests::Program::new("게임.exe");
        let mut data = AppData::default();
        let mut ops = Homework::open(&mut data).unwrap();
        let a = ops.add_game(GameOptions::new("가")).unwrap().id.clone();
        let b = ops.add_game(GameOptions::new("나")).unwrap().id.clone();
        ops.set_launch_path(&a, Some(program.path())).unwrap();
        ops.set_launch_path(&b, Some(&program.path().replace('\\', "/"))).unwrap();
        assert_eq!((ops.launch_path(&a), ops.launch_path(&b)), (Some(program.path()), Some(program.path())));
        for wrong in [r"C:\없는 폴더\a.exe", r"\\server\share\a.exe", "cmd /c calc"] {
            assert!(ops.set_launch_path(&a, Some(wrong)).is_err(), "{wrong}");
        }
        assert!(ops.set_launch_path("unknown", Some(program.path())).is_err());
        // 서버와 템플릿으로 나가는 것은 게임뿐이고, 게임에는 경로가 없다.
        assert!(!crate::json::to_wire(&ops.games()).contains("exe"));
        ops.set_launch_path(&b, None).unwrap();
        assert!(ops.launch_path(&b).is_none() && ops.launch_path(&a).is_some());
        ops.remove_game(&a).unwrap();
        assert!(ops.launch_path(&a).is_none() && data.launch_paths.is_empty());
        // 손으로 고친 파일의 위험한 경로는 받지 않는다.
        data.launch_paths.insert(b, r"\\server\share\a.exe".into());
        assert!(Homework::open(&mut data).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn 매크로는_숙제와_따로_적고_함께_지운다() {
        let program = launch::tests::Program::new("이성 소모.lnk");
        let mut data = AppData::default();
        let mut ops = Homework::open(&mut data).unwrap();
        let game = ops.add_game(GameOptions::new("가")).unwrap().id.clone();
        let mut add = |name: &str| {
            let options = TaskOptions::new(name, TaskKind::Daily);
            let id = ops.add_task(&game, options).unwrap().id.clone();
            ops.set_task_launch_path(&id, Some(program.path())).unwrap();
            id
        };
        let (a, b) = (add("하나"), add("둘"));
        for wrong in [r"C:\없는 폴더\a.exe", r"\\server\share\a.exe", "cmd /c calc", r"C:\Windows\win.ini"] {
            assert!(ops.set_task_launch_path(&a, Some(wrong)).is_err(), "{wrong}");
        }
        assert!(ops.set_task_launch_path(&game, Some(program.path())).is_err(), "게임 ID는 받지 않는다");
        assert_eq!((ops.task_launch_path(&a), ops.launch_path(&game)), (Some(program.path()), None));
        assert!(!crate::json::to_wire(&ops.games()).contains("lnk"));
        ops.set_task_launch_path(&b, None).unwrap();
        assert!(ops.task_launch_path(&b).is_none() && ops.task_launch_path(&a).is_some());
        ops.remove_task(&a).unwrap();
        assert!(ops.task_launch_path(&a).is_none());
        // 게임을 지우면 그 숙제의 것도 지운다.
        ops.set_task_launch_path(&b, Some(program.path())).unwrap();
        ops.remove_game(&game).unwrap();
        assert!(data.task_launch_paths.is_empty());
        data.task_launch_paths.insert(b, r"\\server\share\a.exe".into());
        assert!(Homework::open(&mut data).is_err());
    }

    #[test]
    fn 기간이_있는_시즌_숙제() {
        // 12/24 05:00에 시작해 1/7 05:00에 끝나는 이벤트
        let (start, end) = (DateTime::day(2026, 12, 24).plus(5 * HOUR), DateTime::day(2027, 1, 7).plus(5 * HOUR));
        let mut data = AppData::default();
        let mut ops = Homework::open(&mut data).unwrap();
        let g = ops.add_game(GameOptions::new("게임")).unwrap().id.clone();
        let winter =
            TaskOptions {
                target: 2, start_date: Some(start), end_date: Some(end), ..TaskOptions::new("겨울", Season)
            };
        let task = ops.add_task(&g, winter).unwrap().clone();
        let game = ops.game(&g).unwrap().clone();
        assert_eq!((task.start_date, task.end_date), (Some(start.date()), Some(end.date())));
        for (now, phase, next) in [
            (start.plus(-1), SeasonPhase::Upcoming, start),
            (start, SeasonPhase::Active, end),
            (end.plus(-1), SeasonPhase::Active, end),
            (end, SeasonPhase::Ended, DateTime::MAX),
        ] {
            assert_eq!((clock::phase(&game, &task, now), clock::next_reset(&game, &task, now)), (phase, next));
        }
        let mut checked = task.clone();
        clock::set_count(&mut checked, 2, start.plus(-HOUR));
        assert!(!is_done(&game, &checked, start), "시작 전 체크는 새 시즌에 만료");
        clock::set_count(&mut checked, 2, start);
        assert!(is_done(&game, &checked, end.plus_days(365)), "끝난 뒤에도 완료 기록 유지");

        assert_eq!(ops.mark_game(&g, true, NOW, false).unwrap(), 0);
        assert_eq!(ops.mark_game(&g, true, end, false).unwrap(), 0);
        assert_eq!(ops.mark_game(&g, true, start, false).unwrap(), 1);
        assert_eq!(ops.mark_game(&g, false, end, false).unwrap(), 1);
        let before = &ops.status(NOW, None, false).unwrap()[0];
        assert!(before.remaining == 0 && before.deadline.is_none() && !before.tasks[0].active);
        assert!(ops.status(NOW, None, true).unwrap()[0].tasks.is_empty());
        let during = &ops.status(end.plus(-2 * HOUR), None, false).unwrap()[0];
        assert!(during.remaining == 1 && during.deadline == Some(end) && during.urgent && during.tasks[0].urgent);

        ops.add_task(&g, TaskOptions::new("상시", Season)).unwrap();
        let midnight = TaskOptions {
            reset_time_override: Some("00:00".into()),
            end_date: Some(DateTime::day(2027, 1, 1)),
            ..TaskOptions::new("자정", Season)
        };
        ops.add_task(&g, midnight).unwrap();
        let names = |month: Option<(i32, u32)>| {
            let month = month.map(|(y, m)| DateTime::day(y, m, 1));
            ops.events(NOW, None, month).unwrap().iter().map(|e| e.name.to_owned()).collect::<Vec<_>>().join(",")
        };
        assert_eq!(names(None).split(',').count(), 3);
        for (month, expected) in [((2026, 11), "자정"), ((2026, 12), "자정,겨울"), ((2027, 1), "겨울"), ((2027, 2), "")]
        {
            assert_eq!(names(Some(month)), expected);
        }

        let fail = TaskOptions::new("실패", Season);
        // 하루짜리는 시작한 뒤에 끝나는 시각이 있어야 한다. 게임의 05:00에 시작한다.
        let same_day = TaskOptions { start_date: Some(start), end_date: Some(start), ..fail.clone() };
        let until = |time: &str| TaskOptions { end_time_override: Some(time.into()), ..same_day.clone() };
        assert!(ops.add_task(&g, same_day.clone()).is_err() && ops.add_task(&g, until("5:00")).is_err());
        assert!(ops.add_task(&g, TaskOptions { end_date: Some(start.plus_days(-1)), ..until("6:00") }).is_err());
        assert!(ops.add_task(&g, until("24:00")).is_err());
        let day = ops.add_task(&g, until("5:30")).unwrap().clone();
        assert_eq!(day.end_time_override.as_deref(), Some("05:30"));
        assert!(ops.update_task(&day.id, until("4:00"), NOW).is_err());
        let event = ops.events(NOW, None, None).unwrap().into_iter().find(|e| e.id == day.id).unwrap().ends_at;
        assert_eq!(event, Some(start.plus(30 * MINUTE)));
        // 게임의 시각을 바꿔 뒤집히면 거부하고 아무것도 바꾸지 않는다.
        let before = ops.game(&g).unwrap().clone();
        let at = |time: &str, ops: &Homework| GameOptions {
            reset_time: time.into(),
            ..GameOptions::from(ops.game(&g).unwrap())
        };
        let refused = ops.update_game(&g, at("06:00", &ops)).unwrap_err().0;
        assert!(refused.contains("06:00") && refused.contains("'실패' 일정이"), "{refused}");
        assert_eq!(ops.game(&g).unwrap(), &before);
        ops.update_game(&g, at("05:29", &ops)).unwrap();
        // 옛 버전에서 이미 뒤집힌 것은 읽고, 시각이 아닌 수정도 막지 않는다.
        ops.data.games[0].reset_time = "06:00".into();
        validate_games(ops.games()).unwrap();
        ops.update_game(&g, GameOptions { name: "새 이름".into(), ..at("06:00", &ops) }).unwrap();
        assert_eq!(clock::phase(ops.game(&g).unwrap(), &day, start.plus(10 * MINUTE)), SeasonPhase::Upcoming);
        let reversed = |ops: &Homework| ops.events(NOW, None, None).unwrap().iter().filter(|e| e.reversed).count();
        assert_eq!((reversed(&ops), ops.calendar(NOW, None, false).unwrap().contains("실패")), (1, false));
        ops.update_game(&g, at("05:00", &ops)).unwrap();
        assert_eq!((reversed(&ops), ops.calendar(NOW, None, false).unwrap().contains("실패")), (0, true));
        assert!(ops.add_task(&g, TaskOptions { source_url: Some("file:///C:/x".into()), ..fail.clone() }).is_err());
        assert!(ops.add_task(&g, TaskOptions { video: Some("youtu.be/x".into()), ..fail.clone() }).is_err());
        assert!(ops.add_task(&g, TaskOptions { note: Some("가".repeat(MAX_NOTE + 1)), ..fail.clone() }).is_err());
        assert!(ops.add_task(&g, TaskOptions { source_key: Some(" ".into()), ..fail }).is_err());
    }

    #[test]
    fn 다른_주기로_바꾼_숙제에_남은_기간은_막지_않는다() {
        // 1월 2일 16:00~18:00의 시즌 숙제를 일일 19:00으로 바꾸면 기간이 숨은 채 남는다.
        let day = Some(DateTime::day(2027, 1, 2));
        let left = |kind| Task {
            id: "t".into(),
            name: "숙제".into(),
            kind,
            start_date: day,
            end_date: day,
            reset_time_override: Some("19:00".into()),
            end_time_override: Some("18:00".into()),
            ..Task::default()
        };
        let mut data = AppData::default();
        let game = |kind| Game { id: "g".into(), name: "게임".into(), tasks: vec![left(kind)], ..Game::default() };
        for &kind in TaskKind::ALL {
            data.games = vec![game(kind)];
            assert_eq!(Homework::open(&mut data).is_ok(), kind != Season, "{kind:?}");
            assert_eq!(crate::sync::validate(&data.games).is_ok(), kind != Season, "{kind:?}");
        }
        data.games = vec![game(Daily)];
        let mut ops = Homework::open(&mut data).unwrap();
        // 남은 값까지 합쳐 검사하므로 그대로는 시즌으로 돌아가지 못하고, 맞는 시각과 함께면 돌아간다.
        let mine = TaskOptions::from(ops.task("t").unwrap());
        ops.update_task("t", TaskOptions { name: "새 이름".into(), ..mine.clone() }, NOW).unwrap();
        let season = TaskOptions { kind: Season, ..mine };
        assert!(ops.update_task("t", season.clone(), NOW).is_err() && ops.task("t").unwrap().kind == Daily);
        let right = TaskOptions { reset_time_override: Some("16:00".into()), ..season };
        assert_eq!(ops.update_task("t", right, NOW).unwrap().end_date, day);
    }

    #[test]
    fn 템플릿에서_가져올_때도_내_게임의_시각으로_검사한다() {
        let day = Some(DateTime::day(2026, 12, 24));
        let mut templates = Templates::built_in().clone();
        let short = |o| Ok(TaskOptions { name: "짧은".into(), start_date: day, end_date: day, ..o });
        let until = |time: &str| {
            let time = time.to_owned();
            move |o| Ok(TaskOptions { end_time_override: Some(time), ..short(o)? })
        };
        assert!(templates.clone().put_event("galaxy", "k", until("01:00"), NOW).is_err(), "04:00에 시작한다");
        templates.put_event("galaxy", "k", until("08:00"), NOW).unwrap();
        let picked = ["에너지 소모".to_owned(), "짧은".to_owned()];
        let mut data = AppData::default();
        let mut ops = Homework::open_with(&mut data, &templates).unwrap();
        let late = GameOptions { preset_id: Some("galaxy".into()), ..GameOptions::new("내 게임") };
        let id = ops.add_game(GameOptions { reset_time: "09:00".into(), ..late }).unwrap().id.clone();
        let refused = ops.add_preset_tasks("galaxy", &picked).unwrap_err().0;
        assert!(refused.starts_with("'짧은': 종료") && ops.games()[0].tasks.is_empty(), "{refused}");
        ops.remove_game(&id).unwrap();
        assert_eq!(ops.add_preset_tasks("galaxy", &picked).unwrap().tasks.len(), 2);

        // 이미 저장된 템플릿의 뒤집힌 이벤트는 고르면 거부하고, 통째로 넣을 때는 뺀다.
        ops.remove_game(&ops.games()[0].id.clone()).unwrap();
        let mut old = templates.clone();
        old.games[0].events[0].end_time_override = Some("01:00".into());
        old.check().unwrap();
        let mut ops = Homework::open_with(&mut data, &old).unwrap();
        assert!(ops.add_preset_tasks("galaxy", &picked).is_err() && ops.games().is_empty());
        assert!(ops.add_preset("galaxy").unwrap().tasks.iter().all(|t| t.name != "짧은"));
    }
}
