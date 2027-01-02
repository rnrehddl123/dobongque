//! 위젯이 보여 주는 것과 할 수 있는 일. 창과 그림을 몰라서 그대로 시험할 수 있다.

use crate::action::{Action, Id};
use crate::info::{GameInfo, Section, TaskInfo};
use crate::macros::Macros;
use dobongque_core::clock;
use dobongque_core::codes::{self, RedeemCode};
use dobongque_core::ids::new_id;
use dobongque_core::input::split_target;
use dobongque_core::model::OPACITY;
use dobongque_core::presets::TaskPreset;
use dobongque_core::removed::{Removed, put_back, take_ended};
use dobongque_core::stamina::Stamina;
use dobongque_core::templates::Templates;
use dobongque_core::version::Version;
use dobongque_core::{AppData, DateTime, Game, Language, SyncCheckpoint, Task, TaskKind, Theme};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

/// 알림 줄을 보여 주는 시간 (밀리초)
const TOAST_TIME: u64 = 6000;
/// 로그를 열 수 있는 알림은 읽고 누를 틈을 더 준다.
const LOG_TIME: u64 = 15_000;
/// 방금 끝낸 줄을 남겨 두는 시간 (밀리초)
const LINGER_TIME: u64 = 1500;
const UNDO_LIMIT: usize = 50;

/// 아이콘 줄 아래에 보이는 것.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    /// 등록한 게임이 없거나 모두 쉬고 있다.
    Empty,
    Game,
    /// 모든 게임에서 오늘 할 숙제만 모은 것
    Today,
    Calendar,
    /// 접어서 아이콘 줄까지만 보인다.
    Folded,
}

/// 아래쪽에 잠깐 보이는 알림 줄.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub text: String,
    /// 되돌리기 버튼을 붙일지
    pub undo: bool,
    /// 로그 열기 버튼으로 열 파일이나 폴더
    pub log: Option<String>,
    until: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncState {
    Off,
    Syncing,
    Synced,
    Offline,
    NeedsLogin,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SyncStatus {
    pub state: SyncState,
    pub tip: String,
}

impl SyncStatus {
    pub fn off() -> Self {
        Self {
            state: SyncState::Off, tip: tr!("서버에 연결되어 있지 않아요", "Not connected to a server").into()
        }
    }
}

/// 서버에 올라온 새 위젯과 그것을 내려받는 웹 주소.
#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub version: Version,
    pub url: String,
    /// 위젯이 스스로 바꿀 수 있는지. 아니면 웹에서 받게 한다.
    pub replaces: bool,
}

impl Update {
    pub fn action(&self) -> Action {
        if self.replaces { Action::Update } else { Action::OpenLink(self.url.clone()) }
    }
}

/// 편집 중의 숙제 추가 줄에 적은 것.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub kind: TaskKind,
    pub optional: bool,
    /// 횟수를 직접 고른 값. 고르지 않았으면 이름 끝에 적은 "3회"를 따른다.
    pub chosen: Option<i32>,
}

impl Default for Entry {
    fn default() -> Self {
        Self { name: String::new(), kind: TaskKind::Daily, optional: false, chosen: None }
    }
}

impl Entry {
    pub fn target(&self) -> i32 {
        self.chosen.unwrap_or_else(|| split_target(&self.name).1)
    }
}

/// 되돌리는 데 필요한 것.
#[derive(Clone, Debug)]
enum Undo {
    /// 체크를 바꾸기 전의 완료 시각, 횟수, 기록 시각
    Checks(Vec<(Id, Option<DateTime>, i32, Option<DateTime>)>),
    /// 지운 숙제와, 거기에 정해 두었던 매크로(숙제 ID → 경로)
    Removed(Vec<Removed>, BTreeMap<Id, String>),
    /// 보관한 게임
    Paused(Id),
}

pub struct State {
    pub data: AppData,
    /// 게임을 고르는 목록. 서버에서 받을 때마다 통째로 바꾼다.
    pub templates: Arc<Templates>,
    /// 지금. 일을 처리하기 전마다 맞춘다.
    pub now: DateTime,
    /// 되돌아가지 않는 시계 (밀리초). 잠깐 보이는 것의 시간을 잰다.
    pub tick: u64,
    /// 펼쳐 둔 게임
    pub selected: Id,
    pub editing: bool,
    /// 끝난 일정을 펼쳐 볼지
    pub shows_ended: bool,
    /// 이번 실행에서 주간·월간 목록을 접어 둔 게임. 다른 기기에는 옮기지 않는다.
    folded_periodic: HashSet<Id>,
    pub entry: Entry,
    /// 달력에서 보는 달의 첫날과 고른 날
    pub month: DateTime,
    pub day: Option<DateTime>,
    /// 달력에서 이 게임의 일정만 본다. 달력을 다시 열면 모두 보인다.
    calendar_game: Option<Id>,
    /// 단축키를 다른 앱이 먼저 쓰고 있다.
    pub hotkey_taken: bool,
    pub toast: Option<Toast>,
    pub sync: SyncStatus,
    pub update: Option<Update>,
    undo: Vec<Undo>,
    lingering: Vec<Id>,
    linger_until: u64,
    /// 돌거나 차례를 기다리는 매크로
    pub macros: Macros,
    /// 파일에 저장하지 않은 변경이 있다.
    pub unsaved: bool,
    /// 게임이나 숙제가 바뀔 때마다 올라간다. 동기화 중에 바뀌었는지 알아본다.
    pub version: u64,
    /// 밖에서 파일의 기준점까지 바꿀 때마다 올라간다. 그 전에 서버로 보낸 것은 지금 숙제의 이전 상태가 아니다.
    pub origin: u64,
}

fn first_of_month(day: DateTime) -> DateTime {
    day.date().plus_days(1 - day.ymd().2 as i64)
}

impl State {
    pub fn new(mut data: AppData, now: DateTime) -> Self {
        for id in data.games.iter_mut().flat_map(|g| g.tasks.iter_mut().map(|t| &mut t.id).chain([&mut g.id])) {
            if id.is_empty() {
                *id = new_id();
            }
        }
        // 오늘 할 일이 남은 게임 중 초기화가 가장 가까운 게임을 펼친다. 없으면 주간·월간이 남은 게임을 펼친다.
        let games = GameInfo::all(&data.games, now);
        let first = games
            .iter()
            .filter(|g| g.deadline.is_some())
            .min_by_key(|g| g.urgency())
            .or_else(|| games.iter().find(|g| g.important > g.done))
            .or(games.first());
        let selected = first.map(|g| g.game.id.clone()).unwrap_or_default();
        Self {
            data,
            templates: Arc::new(Templates::built_in().clone()),
            now,
            tick: 0,
            selected,
            editing: false,
            shows_ended: false,
            folded_periodic: HashSet::new(),
            entry: Entry::default(),
            month: first_of_month(now),
            day: None,
            calendar_game: None,
            hotkey_taken: false,
            toast: None,
            sync: SyncStatus::off(),
            update: None,
            undo: Vec::new(),
            lingering: Vec::new(),
            linger_until: 0,
            macros: Macros::default(),
            unsaved: false,
            version: 0,
            origin: 0,
        }
    }

    /// 게임이나 숙제를 바꾼 뒤에 부른다.
    fn changed(&mut self) {
        self.unsaved = true;
        self.version += 1;
    }

    // ───── 찾기 ─────

    pub fn game(&self, id: &str) -> Option<&Game> {
        self.data.games.iter().find(|g| g.id == id)
    }

    fn find(&self, id: &str) -> Option<(usize, usize)> {
        let games = self.data.games.iter().enumerate();
        games.into_iter().find_map(|(g, game)| Some((g, game.tasks.iter().position(|t| t.id == id)?)))
    }

    pub fn task(&self, id: &str) -> Option<TaskInfo<'_>> {
        let (g, t) = self.find(id)?;
        let game = &self.data.games[g];
        Some(TaskInfo::new(game, &game.tasks[t], self.now))
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.data.games.iter().position(|g| g.id == id)
    }

    /// 화면에 보이는 게임. 쉬는 게임은 데이터에만 남는다.
    fn shown(&self) -> impl Iterator<Item = &Game> {
        let now = self.now;
        self.data.games.iter().filter(move |game| !game.is_paused(now))
    }

    /// 보관해 두고 쉬는 게임.
    pub fn paused(&self) -> impl Iterator<Item = &Game> {
        let now = self.now;
        self.data.games.iter().filter(move |game| game.is_paused(now))
    }

    /// 이 게임을 가져온 뒤 템플릿에 더해진 숙제.
    pub fn fresh<'a>(&'a self, game: &'a Game) -> Vec<&'a TaskPreset> {
        self.templates.fresh(&self.data.games, game)
    }

    /// 이 게임에서 지금 쓸 수 있는 리딤코드와 이미 썼는지.
    pub fn codes<'a>(&'a self, game: &'a Game) -> impl Iterator<Item = (&'a RedeemCode, bool)> {
        self.templates.codes(game, self.now).map(|code| (code, codes::is_used(game, &code.code)))
    }

    pub fn unused_codes(&self, game: &Game) -> usize {
        self.codes(game).filter(|(_, used)| !used).count()
    }

    // ───── 무엇을 보여 줄지 ─────

    pub fn panel(&self) -> Panel {
        if self.shown().next().is_none() {
            Panel::Empty
        } else if self.data.show_calendar && !self.data.compact {
            Panel::Calendar
        } else if self.editing {
            Panel::Game
        } else if self.data.compact {
            Panel::Folded
        } else if self.has_today() && self.data.show_today {
            Panel::Today
        } else {
            Panel::Game
        }
    }

    /// 오늘 모아보기를 쓸 수 있는지. 게임이 하나면 그 게임과 다를 것이 없다.
    pub fn has_today(&self) -> bool {
        self.shown().count() > 1
    }

    /// 아이콘 줄에서 고른 자리. 오늘 모아보기가 있으면 0번이다.
    pub fn position(&self) -> usize {
        let index = self.shown().position(|g| g.id == self.selected).unwrap_or(0);
        match (self.has_today(), self.data.show_today) {
            (true, true) => 0,
            (true, false) => index + 1,
            _ => index,
        }
    }

    pub fn positions(&self) -> usize {
        self.shown().count() + self.has_today() as usize
    }

    fn set_today(&mut self, on: bool) {
        self.unsaved |= self.data.show_today != on;
        self.data.show_today = on;
    }

    /// 아이콘을 눌렀을 때. 달력이나 접힌 상태에서도 그 게임을 펼친다.
    pub fn show_game(&mut self, id: &str) {
        self.select(id);
        self.unfold();
    }

    pub fn show_today(&mut self) {
        self.editing = false;
        self.set_today(true);
        self.unfold();
    }

    fn select(&mut self, id: &str) {
        if self.shown().any(|game| game.id == id) {
            self.selected = id.into();
            self.set_today(false);
        }
    }

    /// 고른 게임이 없어졌거나 쉬게 되었으면 `index`의 다음 게임을, 뒤에 없으면 마지막 게임을 고른다.
    fn reselect(&mut self, index: usize) {
        if self.shown().any(|game| game.id == self.selected) {
            return;
        }
        let next = self.data.games.iter().skip(index).find(|game| !game.is_paused(self.now));
        self.selected = next.or(self.shown().last()).map(|game| game.id.clone()).unwrap_or_default();
    }

    /// 지금 시각이 바뀐 뒤에 부른다. 모두 쉬다가 꺼낼 날이 된 게임이 있으면 그 게임을 고른다.
    pub fn woken(&mut self) {
        self.reselect(0);
    }

    fn unfold(&mut self) {
        self.unsaved |= self.data.show_calendar || self.data.compact;
        self.data.show_calendar = false;
        self.data.compact = false;
    }

    /// 이전(-1)이나 다음(1) 자리로 간다. 끝에서는 반대편으로 넘어간다. 달력을 볼 때는 달을 넘긴다.
    pub fn turn(&mut self, delta: i32) {
        if self.panel() == Panel::Calendar {
            self.turn_month(delta);
            return;
        }
        let count = self.positions() as i32;
        if count < 2 {
            return;
        }
        let mut position = (self.position() as i32 + delta).rem_euclid(count) as usize;
        if self.has_today() {
            if position == 0 && self.editing {
                // 편집하는 동안에는 게임 사이만 오간다.
                position = if delta > 0 { 1 } else { count as usize - 1 };
            }
            if position == 0 {
                return self.set_today(true);
            }
            position -= 1;
        }
        let id = self.shown().nth(position).map(|game| game.id.clone()).unwrap_or_default();
        self.select(&id);
    }

    pub fn toggle_calendar(&mut self) {
        // 접어 두었으면 켜져 있어도 보이지 않으므로 보이게 하는 쪽이 먼저다.
        let on = self.panel() != Panel::Calendar;
        self.data.show_calendar = on;
        self.show_all_events();
        if on {
            self.data.compact = false;
            self.editing = false;
        }
        self.unsaved = true;
    }

    pub fn toggle_compact(&mut self) {
        self.data.compact = !self.data.compact;
        if self.data.compact {
            self.editing = false;
        }
        self.unsaved = true;
    }

    /// 편집은 게임 하나의 숙제 목록에서 한다.
    pub fn set_editing(&mut self, on: bool) {
        self.editing = on;
        if on {
            self.unsaved |= self.data.show_calendar;
            self.data.show_calendar = false;
            self.set_today(false);
        }
    }

    pub fn toggle_hide_done(&mut self) {
        self.data.hide_done = !self.data.hide_done;
        self.unsaved = true;
    }

    pub fn toggle_topmost(&mut self) {
        self.data.topmost = !self.data.topmost;
        self.unsaved = true;
    }

    pub fn set_reminder(&mut self, minutes: i32) {
        self.data.reminder_minutes = minutes;
        self.unsaved = true;
    }

    pub fn set_stamina_alert(&mut self, minutes: i32) {
        self.data.stamina_minutes = minutes;
        self.unsaved = true;
    }

    pub fn toggle_code_alerts(&mut self) {
        self.data.mute_codes = !self.data.mute_codes;
        self.unsaved = true;
    }

    pub fn toggle_hotkey(&mut self) {
        self.data.mute_hotkey = !self.data.mute_hotkey;
        self.unsaved = true;
    }

    pub fn set_opacity(&mut self, percent: u8) {
        self.data.opacity = percent.clamp(*OPACITY.start(), *OPACITY.end());
        self.unsaved = true;
    }

    pub fn set_language(&mut self, language: Language) {
        self.data.language = Some(language);
        self.unsaved = true;
    }

    pub fn toggle_theme(&mut self) {
        self.data.theme = if self.data.theme == Theme::Dark { Theme::Light } else { Theme::Dark };
        self.unsaved = true;
    }

    /// 이 PC에서 게임을 실행할 파일.
    pub fn launch_path(&self, id: &str) -> Option<&str> {
        self.data.launch_paths.get(id).map(String::as_str)
    }

    /// 실행할 파일을 정하거나 None으로 지운다. 이 PC에만 두므로 서버에 보낼 것은 없다.
    pub fn set_launch_path(&mut self, id: &str, path: Option<&str>) {
        if self.game(id).is_none() || self.launch_path(id) == path {
            return;
        }
        match path {
            Some(path) => drop(self.data.launch_paths.insert(id.into(), path.into())),
            None => drop(self.data.launch_paths.remove(id)),
        }
        self.unsaved = true;
    }

    /// 이 PC에서 숙제를 대신 할 매크로.
    pub fn task_launch_path(&self, id: &str) -> Option<&str> {
        self.data.task_launch_paths.get(id).map(String::as_str)
    }

    /// 매크로를 정하거나 None으로 지운다. 게임의 실행 파일처럼 이 PC에만 둔다.
    pub fn set_task_launch_path(&mut self, id: &str, path: Option<&str>) {
        if self.find(id).is_none() || self.task_launch_path(id) == path {
            return;
        }
        match path {
            Some(path) => drop(self.data.task_launch_paths.insert(id.into(), path.into())),
            None => drop(self.data.task_launch_paths.remove(id)),
        }
        self.unsaved = true;
    }

    pub fn periodic_open(&self, game: &str) -> bool {
        self.editing || !self.folded_periodic.contains(game)
    }

    pub fn toggle_periodic(&mut self, game: Id) {
        if !self.editing && self.selected == game && !self.folded_periodic.remove(&game) {
            self.folded_periodic.insert(game);
        }
    }

    /// 부가 숙제 목록을 접거나 펼친다. 모든 게임에 함께 적용한다.
    pub fn toggle_optional_list(&mut self) {
        self.data.hide_optional = !self.data.hide_optional;
        self.unsaved = true;
    }

    /// 게임 목록에서 숙제 줄을 보여 줄지. "완료한 숙제 숨기기"는 끝난 일정도 감춘다.
    pub fn shows(&self, task: &TaskInfo) -> bool {
        self.editing || !self.data.hide_done || self.lingers(task) || !(task.is_done() || task.is_ended())
    }

    /// 오늘 모아보기에 보여 줄 줄인지.
    pub fn shows_today(&self, task: &TaskInfo) -> bool {
        task.is_important() && task.due_today && (!task.is_done() || self.lingers(task))
    }

    /// 오늘까지는 아니지만 곧 끝나는 시즌 숙제인지. 모아보기 아래쪽에 따로 적는다.
    pub fn shows_soon(&self, task: &TaskInfo) -> bool {
        // 방금 끝낸 것은 이미 "곧 끝나는데 안 한 것"이 아니므로 남은 날로 다시 본다.
        let soon = clock::is_ending_soon(task.game, task.task, task.now);
        soon && !(task.is_important() && task.due_today) && (!task.is_done() || self.lingers(task))
    }

    // 방금 끝낸 줄은 조작이 멈출 때까지 남겨 둔다. 바로 없애면 아래 줄이 마우스 밑으로 올라와
    // 한 번 더 누른 것이 다른 숙제에 기록된다.
    fn lingers(&self, task: &TaskInfo) -> bool {
        self.lingering.contains(&task.task.id)
    }

    fn linger(&mut self, id: Option<&str>) {
        self.lingering.extend(id.map(Into::into));
        self.linger_until = self.tick + LINGER_TIME;
    }

    // ───── 잠깐 보이는 것 ─────

    pub fn say(&mut self, text: impl Into<String>, undo: bool) {
        self.toast = Some(Toast { text: text.into(), undo, log: None, until: self.tick + TOAST_TIME });
    }

    /// 로그가 있으면 바로 열 수 있게 알린다.
    pub fn say_with_log(&mut self, text: impl Into<String>, log: Option<String>) {
        let time = if log.is_some() { LOG_TIME } else { TOAST_TIME };
        self.toast = Some(Toast { text: text.into(), undo: false, log, until: self.tick + time });
    }

    /// 때가 지난 알림과 줄을 치운다. 화면이 달라졌으면 true.
    pub fn expire(&mut self) -> bool {
        let toast = self.toast.take_if(|t| t.until <= self.tick).is_some();
        let lines = !self.lingering.is_empty() && self.linger_until <= self.tick;
        if lines {
            self.lingering.clear();
        }
        toast || lines
    }

    /// 다음에 `expire`를 불러야 하는 때.
    pub fn next_expiry(&self) -> Option<u64> {
        let lines = (!self.lingering.is_empty()).then_some(self.linger_until);
        self.toast.as_ref().map(|t| t.until).into_iter().chain(lines).min()
    }

    // ───── 체크 ─────

    /// 줄을 눌렀을 때. 횟수 숙제는 하나씩 올라가고, 연달아 누르다 한 번 더 눌러도 기록이 지워지지 않도록
    /// 다 채운 뒤에는 그대로 둔다.
    pub fn check(&mut self, id: &str) {
        let Some(task) = self.task(id) else { return };
        let (count, target) = (task.count, task.task.target);
        self.set_count(id, if target > 1 { count + 1 } else { 1 - count });
    }

    pub fn step(&mut self, id: &str, by: i32) {
        if let Some(count) = self.task(id).map(|t| t.count) {
            self.set_count(id, count + by);
        }
    }

    /// 횟수 숙제의 체크박스를 누르면 한 번에 다 채우고, 다 채운 것은 비운다.
    pub fn toggle_all(&mut self, id: &str) {
        let Some(task) = self.task(id) else { return };
        let (before, name) = (task.count, task.task.name.clone());
        let after = if task.is_done() { 0 } else { task.task.target };
        self.set_count(id, after);
        // 여러 번 누른 기록이 한 번에 바뀌었으면 되돌릴 수 있게 한다.
        if (after - before).abs() > 1 {
            self.say(trf!("'{name}' {before}회 → {after}회", "'{name}' {before} → {after}"), true);
        }
    }

    pub fn set_count(&mut self, id: &str, count: i32) {
        let Some((g, t)) = self.find(id) else { return };
        let game = &self.data.games[g];
        let info = TaskInfo::new(game, &game.tasks[t], self.now);
        let count = count.clamp(0, info.task.target);
        if count == info.count || info.is_upcoming() {
            return;
        }
        let finished = !info.is_done() && count == info.task.target;
        let name = info.task.name.clone();
        self.remember(&[(g, t)]);
        clock::set_count(&mut self.data.games[g].tasks[t], count, self.now);
        // 곧 줄이 사라지는 화면이면 잘못 눌렀을 때 돌아올 길을 알려 준다.
        let vanishes = finished
            && match self.panel() {
                Panel::Today => true,
                Panel::Game => self.data.hide_done && !self.editing,
                _ => false,
            };
        self.linger(vanishes.then_some(id));
        if vanishes {
            self.say(trf!("'{name}' 완료", "'{name}' done"), true);
        }
        self.changed();
    }

    /// 중요 숙제를 한 번에 모두 체크한다.
    pub fn complete_game(&mut self, id: &str) {
        self.set_all(
            id,
            true,
            |t| t.is_important() && !t.is_done(),
            tr!("중요 숙제", "Important tasks"),
            tr!("완료", "completed"),
        );
    }

    /// 체크를 모두 푼다 (부가 숙제 포함).
    pub fn clear_game(&mut self, id: &str) {
        self.set_all(id, false, |t| t.count > 0, tr!("체크", "Checks"), tr!("해제", "cleared"));
    }

    fn set_all(&mut self, id: &str, done: bool, pick: impl Fn(&TaskInfo) -> bool, what: &str, how: &str) {
        let Some(g) = self.index(id) else { return };
        let game = &self.data.games[g];
        let picked: Vec<_> = (0..game.tasks.len())
            .filter(|&t| pick(&TaskInfo::new(game, &game.tasks[t], self.now)))
            .map(|t| (g, t))
            .collect();
        if picked.is_empty() {
            return;
        }
        let text = trf!("{} · {what} {}개 {how}", "{} · {what}: {} {how}", game.name, picked.len());
        self.remember(&picked);
        for (g, t) in picked {
            let task = &mut self.data.games[g].tasks[t];
            clock::set_count(task, if done { task.target } else { 0 }, self.now);
        }
        self.changed();
        self.say(text, true);
    }

    // ───── 되돌리기 ─────

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    fn push_undo(&mut self, undo: Undo) {
        self.undo.push(undo);
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        // 알림의 되돌리기 버튼은 항상 가장 최근 일을 가리켜야 한다.
        self.toast = None;
    }

    fn remember(&mut self, tasks: &[(usize, usize)]) {
        let task = |&(g, t): &(usize, usize)| {
            let task = &self.data.games[g].tasks[t];
            (task.id.clone(), task.done_at, task.count, task.counted_at)
        };
        let before = tasks.iter().map(task).collect();
        self.push_undo(Undo::Checks(before));
    }

    /// 체크, 횟수, 숙제 삭제, 게임 보관을 최근 것부터 차례로 되돌린다.
    pub fn undo(&mut self) {
        let Some(last) = self.undo.pop() else { return };
        self.toast = None;
        self.lingering.clear();
        match last {
            Undo::Checks(before) => {
                for (id, done_at, count, counted_at) in before {
                    if let Some((g, t)) = self.find(&id) {
                        let task = &mut self.data.games[g].tasks[t];
                        (task.done_at, task.count, task.counted_at) = (done_at, count, counted_at);
                    }
                }
            }
            Undo::Removed(tasks, mut paths) => {
                let mut keys = HashSet::new();
                let mut error = None;
                for Removed { game_id, task, .. } in &tasks {
                    let Some(game) = self.data.games.iter().find(|g| g.id == *game_id) else { continue };
                    if let Err(err) = dobongque_core::ops::check_event(game, task) {
                        error = Some(err.0);
                        break;
                    }
                    if let Some(key) = task.source_key.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
                        let clash = game.tasks.iter().any(|other| other.source_key.as_deref() == Some(key))
                            || !keys.insert((game_id.as_str(), key));
                        if clash {
                            error = Some(trf!(
                                "같은 키 '{}' 일정이 이미 있어서 되돌리지 못했어요.",
                                "Couldn't undo because an event with key '{}' already exists.",
                                key
                            ));
                            break;
                        }
                    }
                }
                if let Some(text) = error {
                    self.push_undo(Undo::Removed(tasks, paths));
                    self.say(text, false);
                    return;
                }
                for (old, new) in put_back(&mut self.data.games, tasks) {
                    self.rename(&old, &new);
                    if let Some(path) = paths.remove(&old) {
                        self.data.task_launch_paths.insert(new, path);
                    }
                }
            }
            Undo::Paused(id) => {
                let now = self.now;
                if let Some(game) = self.data.games.iter_mut().find(|game| game.id == id && game.is_paused(now)) {
                    (game.paused, game.paused_until) = (false, None);
                    self.selected = id;
                }
            }
        }
        self.changed();
    }

    /// 되살린 숙제를 그보다 먼저 한 일도 되돌릴 수 있게 한다.
    fn rename(&mut self, old: &str, new: &str) {
        for undo in &mut self.undo {
            if let Undo::Checks(tasks) = undo {
                tasks.iter_mut().filter(|t| t.0 == old).for_each(|t| t.0 = new.into());
            }
        }
        self.macros.rename(old, new);
    }

    /// 지운 숙제를 되돌릴 수 있게 적는다. 저장하면 매크로의 경로가 파일에서 지워지므로 여기에 옮겨 둔다.
    fn remember_removed(&mut self, tasks: Vec<Removed>) {
        let paths = &mut self.data.task_launch_paths;
        let taken = tasks.iter().filter_map(|removed| paths.remove_entry(&removed.task.id)).collect();
        self.push_undo(Undo::Removed(tasks, taken));
    }

    fn forget(&mut self) {
        self.undo.clear();
        self.lingering.clear();
        self.toast = None;
    }

    /// 두 계정의 숙제가 우연히 같아도 이전 계정의 기록을 되살리거나 로그를 열지 않는다.
    pub(crate) fn forget_account(&mut self) {
        self.forget();
        self.macros.forget_account();
    }

    // ───── 숙제 편집 ─────

    /// 저장되는 순서를 화면의 구역 순서와 맞춘다. 구역 안의 순서는 그대로다.
    fn arrange(game: &mut Game) {
        game.tasks.sort_by_key(Section::of);
    }

    /// 그 구역의 끝에 넣고 새 ID를 돌려준다. 게임이 없어졌으면 None.
    pub fn add_task(&mut self, game_id: &str, task: Task) -> Option<Id> {
        let id = new_id();
        self.insert(game_id, [Task { id: id.clone(), ..task }]).then_some(id)
    }

    pub fn add_tasks(&mut self, game_id: &str, tasks: impl IntoIterator<Item = Task>) -> bool {
        self.insert(game_id, tasks.into_iter().map(|task| Task { id: new_id(), ..task }))
    }

    fn insert(&mut self, game_id: &str, tasks: impl IntoIterator<Item = Task>) -> bool {
        let Some(game) = self.data.games.iter_mut().find(|g| g.id == game_id) else { return false };
        game.tasks.extend(tasks);
        Self::arrange(game);
        self.changed();
        true
    }

    /// 추가 줄에 적은 숙제를 넣는다. 주기와 부가 여부는 이어서 추가하기 쉽게 남겨 둔다.
    pub fn add_typed(&mut self) {
        // 횟수를 직접 골랐으면 이름은 적은 그대로 쓴다.
        let (name, target) = match self.entry.chosen {
            Some(target) => (self.entry.name.trim(), target),
            None => split_target(&self.entry.name),
        };
        if name.is_empty() {
            return;
        }
        let (kind, is_optional) = (self.entry.kind, self.entry.optional);
        let task = Task { name: name.into(), kind, is_optional, target, ..Task::default() };
        let game = self.selected.clone();
        if self.add_task(&game, task).is_some() {
            self.entry.name.clear();
            self.entry.chosen = None;
        }
    }

    /// 이름, 주기, 횟수, 기간 등을 고친다. 구역이 바뀌면 그 끝으로 옮긴다.
    pub fn update_task(&mut self, id: &str, edit: impl FnOnce(&mut Task)) -> bool {
        let Some((g, t)) = self.find(id) else { return false };
        let game = &mut self.data.games[g];
        let old = &game.tasks[t];
        let mut task = old.clone();
        edit(&mut task);
        // 주기나 초기화 시각을 함께 바꿨을 수 있으므로 모두 적은 뒤에 횟수를 새 목표에 맞춘다.
        if task.target != old.target {
            clock::retarget(game, &mut task, old.target, self.now);
        }
        // 직접 고친 것은 템플릿이 바뀌어도 그대로 둔다.
        task.note_edited |= task.note != old.note;
        task.video_edited |= task.video != old.video;
        if Section::of(&task) == Section::of(old) {
            game.tasks[t] = task;
        } else {
            game.tasks.remove(t);
            game.tasks.push(task);
        }
        Self::arrange(game);
        self.changed();
        true
    }

    pub fn toggle_importance(&mut self, id: &str) {
        self.update_task(id, |task| task.is_optional = !task.is_optional);
    }

    /// 확인을 묻지 않는 대신 되돌릴 수 있다.
    pub fn remove_task(&mut self, id: &str) -> bool {
        let Some((g, index)) = self.find(id) else { return false };
        let game = &mut self.data.games[g];
        let task = game.tasks.remove(index);
        let text = trf!("'{}' 삭제함", "Deleted '{}'", task.name);
        let removed = Removed { game_id: game.id.clone(), index, task };
        self.remember_removed(vec![removed]);
        self.changed();
        self.say(text, true);
        true
    }

    /// 기간이 끝난 시즌 숙제를 모두 지운다. 게임을 주지 않으면 모든 게임에서 지운다.
    pub fn remove_ended(&mut self, game_id: Option<&str>) {
        let removed = take_ended(&mut self.data.games, game_id, self.now);
        if removed.is_empty() {
            return;
        }
        let text = trf!("끝난 일정 {}개 삭제함", "Deleted ended events ({})", removed.len());
        self.remember_removed(removed);
        self.changed();
        self.say(text, true);
    }

    /// 끌고 있는 숙제를 같은 구역의 다른 숙제 자리로 옮긴다. 저장은 놓을 때 한다.
    pub fn move_task(&mut self, id: &str, onto: &str) -> bool {
        let (Some((g, from)), Some((other, to))) = (self.find(id), self.find(onto)) else { return false };
        let tasks = &mut self.data.games[g].tasks;
        if g != other || from == to || Section::of(&tasks[from]) != Section::of(&tasks[to]) {
            return false;
        }
        let task = tasks.remove(from);
        tasks.insert(to, task);
        Self::arrange(&mut self.data.games[g]);
        true
    }

    // ───── 게임 편집 ─────

    pub fn move_game(&mut self, id: &str, onto: &str) -> bool {
        let (Some(from), Some(to)) = (self.index(id), self.index(onto)) else { return false };
        if from != to {
            let game = self.data.games.remove(from);
            self.data.games.insert(to, game);
        }
        from != to
    }

    /// 끌어서 바꾼 순서를 저장한다.
    pub fn dropped(&mut self) {
        self.changed();
    }

    pub fn add_games(&mut self, games: Vec<Game>) {
        let from = self.data.games.len();
        for mut game in games {
            game.id = new_id();
            game.tasks.iter_mut().for_each(|t| t.id = new_id());
            self.data.games.push(game);
        }
        if let Some(first) = self.data.games.get(from) {
            let id = first.id.clone();
            self.select(&id);
            self.changed();
        }
    }

    pub fn update_game(&mut self, id: &str, edit: impl FnOnce(&mut Game)) -> bool {
        let Some(game) = self.data.games.iter_mut().find(|g| g.id == id) else { return false };
        edit(game);
        self.changed();
        true
    }

    /// 템플릿에 지금까지 더해진 숙제를 본 것으로 한다. 다른 기기에서도 다시 알리지 않는다.
    pub fn see_template(&mut self, id: &str) {
        let latest = self.game(id).and_then(|game| self.templates.of(game)?.latest());
        if self.game(id).is_some_and(|game| game.template_seen < latest) {
            self.update_game(id, |game| game.template_seen = latest);
        }
    }

    /// 리딤코드를 썼다고 적거나 되돌린다.
    pub fn toggle_code(&mut self, id: &str, code: &str) {
        self.update_game(id, |game| {
            let used = codes::is_used(game, code);
            codes::set_used(game, code, !used);
        });
    }

    /// 지금 게임에서 본 행동력을 적는다. None이면 지운다.
    pub fn set_stamina(&mut self, id: &str, stamina: Option<Stamina>) -> bool {
        self.update_game(id, |game| game.stamina = stamina)
    }

    /// 게임을 잠시 쉰다. 숙제와 기록은 그대로 두고 화면과 알림에서만 뺀다.
    pub fn pause_game(&mut self, id: &str) {
        self.pause_until(id, None);
    }

    /// `until`이 되면 저절로 돌아온다. 전에 정한 날이 남아 있으면 바로 깨어나므로 없을 때도 지운다.
    pub fn pause_until(&mut self, id: &str, until: Option<DateTime>) {
        let Some(index) = self.index(id).filter(|index| !self.data.games[*index].is_paused(self.now)) else { return };
        let game = &mut self.data.games[index];
        (game.paused, game.paused_until) = (true, until.map(DateTime::date));
        let text = match until.map(DateTime::ymd) {
            Some((_, month, day)) => {
                trf!("'{}' {month}/{day}까지 보관함", "Paused '{}' until {month}/{day}", game.name)
            }
            None => trf!("'{}' 보관함", "Paused '{}'", game.name),
        };
        self.reselect(index);
        self.forget_missing();
        self.push_undo(Undo::Paused(id.into()));
        self.changed();
        self.say(text, true);
    }

    /// 보관한 게임을 꺼내고 바로 보여 준다.
    pub fn resume_game(&mut self, id: &str) {
        let Some(game) = self.paused().find(|game| game.id == id) else { return };
        let text = trf!("'{}' 꺼냄", "Resumed '{}'", game.name);
        self.update_game(id, |game| (game.paused, game.paused_until) = (false, None));
        self.select(id);
        self.say(text, false);
    }

    /// 보관한 게임 여럿을 꺼낸다. 쉬지 않는 게임은 그대로 둔다.
    pub fn resume_games(&mut self, ids: &[Id]) {
        let resting: Vec<_> = self.paused().map(|game| &game.id).filter(|id| ids.contains(id)).cloned().collect();
        resting.iter().for_each(|id| self.resume_game(id));
        if resting.len() > 1 {
            self.say(trf!("보관한 게임 {}개 꺼냄", "Resumed games: {}", resting.len()), false);
        }
    }

    /// 게임 하나의 알림과 급한 표시를 끄거나 켠다. 목록에는 그대로 있다.
    pub fn toggle_mute(&mut self, id: &str) {
        self.update_game(id, |game| game.muted = !game.muted);
    }

    pub fn remove_game(&mut self, id: &str) {
        let Some(index) = self.index(id) else { return };
        // 지운 게임의 숙제를 되돌리는 기록이 남아 있을 수 있다.
        self.forget();
        self.data.games.remove(index);
        self.forget_missing();
        self.reselect(index);
        self.changed();
    }

    // ───── 달력 ─────

    /// 달력에서 일정을 보고 있는 게임. 모든 게임이면 None.
    pub fn calendar_game(&self) -> Option<&str> {
        self.calendar_game.as_deref()
    }

    /// 아이콘을 누르면 그 게임의 일정만 보여 주고, 같은 아이콘을 다시 누르면 모든 게임으로 돌아간다.
    pub fn filter_calendar(&mut self, id: &str) {
        let chosen = self.calendar_game() != Some(id) && self.shown().any(|game| game.id == id);
        self.calendar_game = chosen.then(|| id.into());
    }

    pub fn show_all_events(&mut self) {
        self.calendar_game = None;
    }

    pub fn turn_month(&mut self, delta: i32) {
        self.month = self.month.plus_months(delta);
        self.day = None;
    }

    pub fn show_month(&mut self, day: DateTime) {
        self.month = first_of_month(day);
        self.day = None;
    }

    /// 날짜를 누르면 그 날 일정만 보여 주고, 같은 날을 다시 누르면 달 전체로 돌아간다.
    pub fn pick_day(&mut self, day: DateTime) {
        self.day = (self.day != Some(day)).then_some(day);
        if self.day.is_some() {
            // 앞뒤 달의 날짜를 누르면 그 달로 넘어간다.
            self.month = first_of_month(day);
        }
    }

    // ───── 밖에서 온 변경 ─────

    /// 데이터를 통째로 바꾼다. 위젯 위치는 지금 떠 있는 자리를 그대로 쓴다.
    pub fn reload(&mut self, mut data: AppData) {
        (data.left, data.top) = (self.data.left, self.data.top);
        self.origin += u64::from(data.sync_base != self.data.sync_base);
        let games = std::mem::replace(&mut data.games, std::mem::take(&mut self.data.games));
        self.data = data;
        self.replace_games(games);
        self.version += 1;
    }

    /// 서버와 합친 결과를 받아들인다. 게임이 그대로면 보던 것과 되돌리기 기록을 건드리지 않는다.
    pub fn adopt(&mut self, games: Vec<Game>, base: Option<SyncCheckpoint>) {
        self.data.sync_base = base;
        if games != self.data.games {
            self.replace_games(games);
        }
        self.unsaved = true;
    }

    /// 없어지거나 쉬게 된 게임과 없어진 숙제에 붙여 둔 것을 치운다.
    fn forget_missing(&mut self) {
        self.data.prune_launch_paths();
        let games = &self.data.games;
        let exists = |id: &Id| games.iter().any(|game| &game.id == id);
        self.folded_periodic.retain(exists);
        self.calendar_game.take_if(|id| !games.iter().any(|game| &game.id == id && !game.is_paused(self.now)));
    }

    fn replace_games(&mut self, games: Vec<Game>) {
        let index = self.index(&self.selected);
        self.forget();
        let old = std::mem::replace(&mut self.data.games, games);
        self.forget_missing();
        let before = index.map(|i| &old[i]);
        // 보고 있던 게임을 다시 고른다: 같은 ID → 같은 프리셋 → 같은 이름 → 같은 자리.
        let same = |test: fn(&Game, &Game) -> bool| before.and_then(|b| self.shown().find(|g| test(b, g)));
        let found = same(|b, g| b.id == g.id)
            .or_else(|| same(|b, g| b.preset_id.is_some() && b.preset_id == g.preset_id))
            .or_else(|| same(|b, g| b.name == g.name));
        self.selected = found.map(|g| g.id.clone()).unwrap_or_default();
        self.reselect(index.unwrap_or(0));
    }
}
/// 달력 아래 목록의 순서: 진행 중인 것(곧 끝나는 것부터), 예정(곧 시작하는 것부터), 끝난 것(최근 것부터).
pub fn event_order(task: &TaskInfo) -> (u8, i64) {
    let (first, last) = task.days();
    if task.is_active() {
        (0, last.ticks())
    } else if task.is_upcoming() {
        (1, first.ticks())
    } else {
        (2, -last.ticks())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dobongque_core::Weekday;
    use dobongque_core::time::HOUR;

    const NOW: DateTime = DateTime::day(2026, 12, 24).plus(12 * HOUR);

    fn task(name: &str, kind: TaskKind, target: i32) -> Task {
        Task { id: name.into(), name: name.into(), kind, target, ..Task::default() }
    }

    fn event(name: &str, start: u32, end: u32) -> Task {
        let day = |d| Some(DateTime::day(2026, 12, d));
        Task { start_date: day(start), end_date: day(end), ..task(name, TaskKind::Season, 1) }
    }

    fn game(id: &str, tasks: Vec<Task>) -> Game {
        Game { id: id.into(), name: format!("게임 {id}"), tasks, ..Game::default() }
    }

    fn state() -> State {
        let first = vec![
            task("하나", TaskKind::Daily, 1),
            task("보스", TaskKind::Weekly, 3),
            Task { is_optional: true, ..task("산책", TaskKind::Daily, 2) },
            event("지난", 1, 20),
            event("행사", 1, 28),
            event("예정", 28, 30),
        ];
        let second = vec![task("둘", TaskKind::Daily, 1), event("옛날", 1, 10)];
        State::new(AppData { games: vec![game("a", first), game("b", second)], ..AppData::default() }, NOW)
    }

    fn count(state: &State, id: &str) -> i32 {
        state.task(id).unwrap().count
    }

    fn names(state: &State, game: &str) -> Vec<String> {
        state.game(game).unwrap().tasks.iter().map(|t| t.name.clone()).collect()
    }

    fn toast(state: &State) -> &str {
        state.toast.as_ref().map_or("", |t| &t.text)
    }

    #[test]
    fn 줄을_누르면_하나씩_올라가고_다_채우면_멈춘다() {
        let mut state = state();
        state.check("하나");
        assert!(count(&state, "하나") == 1 && state.unsaved && state.version == 1 && state.toast.is_none());
        state.check("하나");
        assert_eq!(count(&state, "하나"), 0);
        for expected in [1, 2, 3, 3] {
            state.check("보스");
            assert_eq!(count(&state, "보스"), expected);
        }
        assert_eq!(state.version, 5);
        state.step("보스", -1);
        state.toggle_all("보스");
        assert!(count(&state, "보스") == 3 && state.toast.is_none());
        state.toggle_all("보스");
        assert_eq!((count(&state, "보스"), toast(&state)), (0, "'보스' 3회 → 0회"));
        state.step("보스", -1);
        state.check("예정");
        state.check("없음");
        assert_eq!((count(&state, "보스"), count(&state, "예정"), state.version), (0, 0, 8));
    }

    #[test]
    fn 최근에_한_일부터_되돌린다() {
        let mut state = state();
        state.check("하나");
        state.set_count("보스", 2);
        assert!(state.remove_task("보스"));
        assert_eq!((toast(&state), names(&state, "a").len()), ("'보스' 삭제함", 5));
        state.undo();
        assert_eq!(names(&state, "a")[1], "보스");
        assert!(state.toast.is_none() && state.task("보스").is_none());
        let id = state.game("a").unwrap().tasks[1].id.clone();
        assert_eq!(count(&state, &id), 2);
        // 새 ID를 받아도 그 전에 한 일까지 이어서 되돌린다.
        state.undo();
        assert_eq!(count(&state, &id), 0);
        state.undo();
        assert!(count(&state, "하나") == 0 && !state.can_undo());
        state.undo();
        for _ in 0..60 {
            state.check("하나");
        }
        assert_eq!(state.undo.len(), 50);
    }

    #[test]
    fn 숨길_줄은_조작이_멈출_때까지_남긴다() {
        let mut state = state();
        state.toggle_hide_done();
        state.check("하나");
        assert_eq!(toast(&state), "'하나' 완료");
        let visible = |state: &State, id: &str| state.shows(&state.task(id).unwrap());
        assert!(visible(&state, "하나") && !visible(&state, "지난") && visible(&state, "보스"));
        state.tick = 1400;
        state.check("보스");
        state.tick = 2800;
        assert!(!state.expire() && visible(&state, "하나") && state.next_expiry() == Some(2900));
        state.tick = 2900;
        assert!(state.expire() && !visible(&state, "하나"));
        state.set_editing(true);
        assert!(visible(&state, "하나") && visible(&state, "지난"));
        // 편집 중에 끝낸 것은 사라지지 않으므로 알리지 않는다.
        state.set_count("보스", 3);
        assert!(state.toast.is_none() && state.next_expiry().is_none());
    }

    #[test]
    fn 게임의_체크를_한꺼번에_바꾼다() {
        let mut state = state();
        state.check("산책");
        state.complete_game("a");
        assert_eq!(toast(&state), "게임 a · 중요 숙제 3개 완료");
        assert_eq!(["하나", "보스", "산책", "행사", "지난"].map(|id| count(&state, id)), [1, 3, 1, 1, 0]);
        state.complete_game("a");
        state.clear_game("a");
        assert_eq!(toast(&state), "게임 a · 체크 4개 해제");
        state.undo();
        assert_eq!(count(&state, "보스"), 3);
        state.undo();
        assert_eq!((count(&state, "보스"), count(&state, "산책")), (0, 1));
    }

    #[test]
    fn 고치면_구역에_맞는_자리로_옮긴다() {
        let mut state = state();
        state.entry = Entry { name: " 던전 3회 ".into(), kind: TaskKind::Weekly, ..Entry::default() };
        assert_eq!(state.entry.target(), 3);
        state.add_typed();
        assert_eq!(names(&state, "a"), ["하나", "보스", "던전", "산책", "지난", "행사", "예정"]);
        assert_eq!((state.entry.name.as_str(), state.entry.kind), ("", TaskKind::Weekly));
        state.add_typed();
        state.entry = Entry { name: "탐험 3회".into(), chosen: Some(1), optional: true, kind: TaskKind::Daily };
        state.add_typed();
        assert_eq!(names(&state, "a")[4], "탐험 3회");
        state.toggle_importance("하나");
        assert_eq!(names(&state, "a")[..5], ["보스", "던전", "산책", "탐험 3회", "하나"]);
        state.set_count("보스", 3);
        assert!(state.update_task("보스", |t| t.target = 5) && count(&state, "보스") == 3);
        assert!(state.update_task("보스", |t| t.target = 2) && count(&state, "보스") == 2);
        assert!(!state.update_task("없음", |_| ()) && !state.remove_task("없음"));
        assert!(state.move_task("하나", "산책") && !state.move_task("하나", "보스") && !state.move_task("하나", "둘"));
        assert_eq!(names(&state, "a")[2..5], ["하나", "산책", "탐험 3회"]);
    }

    #[test]
    fn 끝난_일정을_한꺼번에_지우고_되돌린다() {
        let mut state = state();
        let before = [names(&state, "a"), names(&state, "b")];
        state.remove_ended(Some("a"));
        assert_eq!((toast(&state), names(&state, "a").len(), names(&state, "b").len()), ("끝난 일정 1개 삭제함", 5, 2));
        state.undo();
        state.remove_ended(None);
        assert_eq!((toast(&state), names(&state, "b").len()), ("끝난 일정 2개 삭제함", 1));
        state.undo();
        assert_eq!([names(&state, "a"), names(&state, "b")], before);
        let version = state.version;
        state.remove_ended(Some("없음"));
        assert_eq!(state.version, version);
    }

    #[test]
    fn 오늘과_게임_사이를_오간다() {
        let mut state = state();
        assert_eq!((state.panel(), state.selected.as_str(), state.position()), (Panel::Game, "a", 1));
        state.turn(-1);
        assert_eq!((state.panel(), state.position()), (Panel::Today, 0));
        state.turn(-1);
        assert_eq!((state.panel(), state.selected.as_str()), (Panel::Game, "b"));
        state.turn(1);
        state.turn(1);
        assert_eq!((state.panel(), state.position()), (Panel::Game, 1));
        state.show_today();
        state.toggle_calendar();
        assert_eq!(state.panel(), Panel::Calendar);
        state.show_game("b");
        assert!(state.panel() == Panel::Game && !state.data.show_calendar && !state.data.show_today);
        // 접어 두면 고른 게임만 바뀌고, 아이콘을 누르면 펼쳐진다.
        state.toggle_compact();
        state.turn(1);
        assert!(state.panel() == Panel::Folded && state.position() == 0);
        state.toggle_calendar();
        assert!(state.panel() == Panel::Calendar && !state.data.compact);
        state.toggle_calendar();
        assert_eq!(state.panel(), Panel::Today);
        // 편집하는 동안에는 게임 사이만 오간다.
        state.set_editing(true);
        assert_eq!((state.panel(), state.selected.as_str()), (Panel::Game, "b"));
        state.turn(1);
        assert_eq!(state.selected, "a");
        state.turn(-1);
        assert_eq!(state.selected, "b");
        state.show_today();
        assert!(!state.editing && state.panel() == Panel::Today);

        state.remove_game("b");
        assert!(!state.has_today() && state.panel() == Panel::Game && state.position() == 0);
        state.turn(1);
        state.remove_game("a");
        assert_eq!((state.panel(), state.positions()), (Panel::Empty, 0));
        state.turn(1);
    }

    #[test]
    fn 모아보기는_오늘_할_것과_곧_끝나는_것만_보여_준다() {
        let mut state = state();
        state.show_today();
        let listed = |state: &State, test: fn(&State, &TaskInfo) -> bool| -> Vec<String> {
            let tasks = GameInfo::all(&state.data.games, state.now).into_iter().flat_map(|g| g.tasks);
            tasks.filter(|t| test(state, t)).map(|t| t.task.name.clone()).collect()
        };
        assert_eq!(listed(&state, State::shows_today), ["하나", "둘"]);
        assert_eq!(listed(&state, State::shows_soon), ["행사"]);
        state.check("하나");
        state.check("행사");
        assert_eq!(toast(&state), "'행사' 완료");
        assert_eq!(listed(&state, State::shows_today), ["하나", "둘"]);
        assert_eq!(listed(&state, State::shows_soon), ["행사"]);
        state.tick = 1500;
        assert!(state.expire());
        assert_eq!(listed(&state, State::shows_today), ["둘"]);
        assert!(listed(&state, State::shows_soon).is_empty());
    }

    #[test]
    fn 밖에서_바뀌어도_보던_게임을_유지한다() {
        let mut state = state();
        state.data.left = Some(5.0);
        state.show_game("b");
        state.check("둘");
        let mut data = state.data.clone();
        data.games.reverse();
        data.games[0].id = "새".into();
        data.left = None;
        let version = state.version;
        state.reload(data.clone());
        assert_eq!((state.selected.as_str(), state.data.left, state.can_undo()), ("새", Some(5.0), false));
        assert_eq!(state.version, version + 1);
        // 서버와 맞춘 결과가 같으면 되돌리기 기록을 지우지 않는다.
        state.check("하나");
        let base = Some(SyncCheckpoint { server_id: "s".into(), games: vec![] });
        let games = state.data.games.clone();
        state.adopt(games, base.clone());
        assert!(state.can_undo() && state.data.sync_base == base && state.version == version + 2);
        state.adopt(data.games[1..].to_vec(), None);
        assert!(!state.can_undo() && state.selected == "a" && state.data.left == Some(5.0));
        state.adopt(vec![], None);
        assert_eq!((state.selected.as_str(), state.panel()), ("", Panel::Empty));
    }

    #[test]
    fn 없어진_게임에_붙여_둔_것은_함께_치운다() {
        let mut state = state();
        state.toggle_calendar();
        for id in ["a", "b", "없음"] {
            state.set_launch_path(id, Some(r"C:\게임.exe"));
        }
        assert!(state.launch_path("b").is_some() && state.launch_path("없음").is_none() && state.unsaved);
        assert_eq!(state.version, 0, "서버에 보낼 것이 아니다");
        state.filter_calendar("없음");
        assert_eq!(state.calendar_game(), None);
        state.filter_calendar("a");
        state.adopt(state.data.games.clone(), None);
        assert_eq!(state.calendar_game(), Some("a"));
        // 다른 기기에서 지운 게임
        state.adopt(state.data.games[1..].to_vec(), None);
        assert!(state.calendar_game().is_none() && state.launch_path("a").is_none());
        state.filter_calendar("b");
        state.remove_game("b");
        assert!(state.calendar_game().is_none() && state.data.launch_paths.is_empty());
    }

    #[test]
    fn 지운_숙제의_매크로도_함께_되돌린다() {
        let mut state = state();
        for id in ["하나", "지난", "둘", "없음"] {
            state.set_task_launch_path(id, Some(r"C:\매크로.lnk"));
        }
        assert!(state.data.task_launch_paths.len() == 3 && state.unsaved && state.version == 0);
        state.remove_task("하나");
        state.remove_ended(None);
        assert_eq!(state.data.task_launch_paths.keys().collect::<Vec<_>>(), ["둘"]);
        // 그 사이 저장해도 잊지 않는다.
        state.data.prune_launch_paths();
        state.undo();
        state.undo();
        let back: Vec<_> =
            state.game("a").unwrap().tasks.iter().filter(|t| ["하나", "지난"].contains(&&*t.name)).collect();
        assert!(back.len() == 2 && back.iter().all(|task| state.task_launch_path(&task.id) == Some(r"C:\매크로.lnk")));
        state.set_task_launch_path("둘", None);
        assert!(state.task_launch_path("둘").is_none());
        // 다른 기기에서 지운 게임의 숙제
        state.adopt(state.data.games[1..].to_vec(), None);
        assert!(state.data.task_launch_paths.is_empty());
    }

    #[test]
    fn 쉬는_게임은_화면에서_빠지고_한_번에_돌아온다() {
        let mut state = state();
        state.add_games(vec![game("", vec![])]);
        let third = state.selected.clone();
        state.show_game("b");
        state.toggle_calendar();
        state.filter_calendar("b");
        state.pause_game("b");
        assert_eq!((state.selected.as_str(), toast(&state)), (third.as_str(), "'게임 b' 보관함"));
        assert!(state.calendar_game().is_none() && state.positions() == 3 && state.unsaved);
        state.toggle_calendar();
        // 쉬는 게임은 건너뛰고, 알림이나 달력에서도 고를 수 없다.
        state.turn(-1);
        assert_eq!((state.selected.as_str(), state.position()), ("a", 1));
        state.show_game("b");
        state.filter_calendar("b");
        assert!(state.selected == "a" && state.calendar_game().is_none());
        state.undo();
        assert_eq!((state.selected.as_str(), state.position(), state.panel()), ("b", 2, Panel::Game));

        for id in ["a", "b", &third] {
            state.pause_game(id);
        }
        assert_eq!((state.panel(), state.positions(), state.selected.as_str()), (Panel::Empty, 0, ""));
        state.turn(1);
        assert_eq!(state.paused().count(), 3);
        // 모든 게임의 끝난 일정을 지워도 쉬는 게임의 것은 남는다.
        state.remove_ended(None);
        assert_eq!(names(&state, "b").len(), 2);
        let version = state.version;
        state.pause_game("a");
        state.resume_game("없음");
        assert_eq!(state.version, version);
        state.resume_game("b");
        assert_eq!((state.panel(), state.selected.as_str(), toast(&state)), (Panel::Game, "b", "'게임 b' 꺼냄"));
        assert!(state.data.games[1].tasks.len() == 2 && !state.has_today());
        state.toggle_mute("b");
        assert!(state.game("b").unwrap().muted && !state.game("b").unwrap().alerts());

        // 다른 기기에서 쉬게 한 게임을 보고 있었으면 옆 게임으로 옮긴다.
        state.resume_game("a");
        let mut games = state.data.games.clone();
        games[0].paused = true;
        state.adopt(games, None);
        assert_eq!(state.selected, "b");
        let all = AppData { games: state.data.games.to_vec(), ..AppData::default() };
        assert_eq!(State::new(all, NOW).selected, "b");
    }

    #[test]
    fn 처음에는_급한_게임을_펼친다() {
        let early = Game { reset_time: "18:00".into(), ..game("c", vec![task("셋", TaskKind::Daily, 1)]) };
        let mut data = state().data;
        data.games.push(early);
        let open = |data: &AppData| State::new(data.clone(), NOW).selected;
        assert_eq!(open(&data), "c");
        for game in &mut data.games {
            game.tasks.iter_mut().filter(|t| t.kind == TaskKind::Daily).for_each(|t| t.done_at = Some(NOW));
        }
        data.games.swap(0, 2);
        assert_eq!(open(&data), "a");
        assert_eq!(open(&AppData::default()), "");
        let mut fresh = State::new(AppData::default(), NOW);
        fresh.add_games(vec![game("", vec![task("", TaskKind::Daily, 1)]), game("", vec![])]);
        assert!(fresh.selected.len() == 32 && fresh.data.games[0].tasks[0].id.len() == 32);
        assert!(fresh.position() == 1 && fresh.unsaved);
    }

    #[test]
    fn 달력에서_달과_날을_고른다() {
        let mut state = state();
        assert_eq!(state.month, DateTime::day(2026, 12, 1));
        state.toggle_calendar();
        state.turn(1);
        assert_eq!(state.month, DateTime::day(2027, 1, 1));
        state.pick_day(DateTime::day(2026, 12, 30));
        assert_eq!((state.month, state.day), (DateTime::day(2026, 12, 1), Some(DateTime::day(2026, 12, 30))));
        state.pick_day(DateTime::day(2026, 12, 30));
        assert_eq!(state.day, None);
        state.show_month(DateTime::day(2027, 2, 14));
        assert_eq!(state.month, DateTime::day(2027, 2, 1));
        let mut events: Vec<_> = ["지난", "행사", "예정", "옛날"].iter().map(|id| state.task(id).unwrap()).collect();
        events.sort_by_key(event_order);
        let order: Vec<_> = events.iter().map(|t| t.task.name.as_str()).collect();
        assert_eq!(order, ["행사", "예정", "지난", "옛날"]);
    }

    #[test]
    fn 목표와_요일을_함께_바꿔도_지난_기록을_새로_적지_않는다() {
        // 화요일에 두 번 한 주간 숙제를 목요일에 고친다. 수요일로 바꾸면 이미 새 주다.
        let checked = DateTime::day(2026, 12, 22).plus(12 * HOUR);
        let mut state = state();
        state.now = checked;
        state.set_count("보스", 2);
        state.now = NOW;
        let on = |day| {
            move |t: &mut Task| (t.target, t.reset_weekday) = (if day == Some(Weekday::Wednesday) { 5 } else { 4 }, day)
        };
        state.update_task("보스", on(Some(Weekday::Wednesday)));
        let saved = state.task("보스").unwrap().task.clone();
        assert_eq!((count(&state, "보스"), saved.counted_at, saved.count), (0, Some(checked), 2));
        // 요일을 되돌리면 이번 주에 한 것이 살아난다.
        state.update_task("보스", on(None));
        assert_eq!(count(&state, "보스"), 2);
        // 횟수를 바꾼 것이 아니므로 기록한 때는 그대로다. 다 채우면 그때 끝낸 것이 된다.
        state.update_task("보스", |t| t.target = 2);
        let saved = state.task("보스").unwrap().task;
        assert_eq!((saved.count, saved.counted_at, saved.done_at), (2, Some(checked), Some(checked)));
    }

    #[test]
    fn 직접_고친_노트와_영상을_적어_둔다() {
        let mut state = state();
        let flags = |state: &State, id: &str| {
            let task = state.task(id).unwrap().task;
            (task.note_edited, task.video_edited)
        };
        state.update_task("하나", |t| t.target = 2);
        assert_eq!(flags(&state, "하나"), (false, false));
        state.update_task("하나", |t| t.note = Some("메모".into()));
        assert_eq!(flags(&state, "하나"), (true, false));
        state.update_task("하나", |t| t.video = Some("https://a.b".into()));
        // 지운 것도 직접 고친 것이고, 그 뒤로도 잊지 않는다.
        state.update_task("둘", |t| t.video = Some("https://a.b".into()));
        state.update_task("둘", |t| (t.video, t.video_edited) = (None, false));
        state.toggle_importance("하나");
        assert_eq!((flags(&state, "하나"), flags(&state, "둘")), ((true, true), (false, true)));
        // 템플릿에서 가져온 것은 템플릿을 따라간다.
        state.add_task("b", Task { note: Some("공략".into()), ..task("던전", TaskKind::Daily, 1) });
        let added = state.game("b").unwrap().tasks.iter().find(|t| t.name == "던전").unwrap();
        assert!(!added.note_edited && !added.video_edited);
    }

    #[test]
    fn 정한_날이_되면_저절로_꺼낸다() {
        let mut state = state();
        let day = |d| DateTime::day(2026, 12, d);
        state.pause_until("b", Some(day(26).plus(9 * HOUR)));
        assert_eq!(toast(&state), "'게임 b' 12/26까지 보관함");
        assert_eq!(state.game("b").unwrap().resume_at(NOW), Some(day(26)));
        state.pause_game("a");
        assert_eq!((state.panel(), state.selected.as_str()), (Panel::Empty, ""));
        state.now = day(26).plus(-1);
        state.woken();
        assert_eq!(state.panel(), Panel::Empty);
        // 모두 쉬고 있었으면 돌아온 게임을 보여 준다.
        state.now = day(26);
        state.woken();
        assert_eq!((state.panel(), state.selected.as_str(), state.paused().count()), (Panel::Game, "b", 1));
        // 돌아온 게임을 다시 쉬게 하면 지난 날짜 때문에 바로 깨어나지 않는다.
        state.pause_game("b");
        assert!(state.game("b").unwrap().paused_until.is_none() && state.paused().count() == 2);
        // 꺼내거나 되돌리면 날짜도 지운다.
        state.resume_game("b");
        state.pause_until("b", Some(day(30)));
        state.undo();
        let game = state.game("b").unwrap();
        assert!(!game.paused && game.paused_until.is_none() && state.selected == "b");
        state.pause_until("b", Some(day(30)));
        state.resume_games(&["a".into(), "b".into()]);
        assert!(state.paused().count() == 0 && state.data.games.iter().all(|game| game.paused_until.is_none()));
        assert_eq!(toast(&state), "보관한 게임 2개 꺼냄");
    }
}
