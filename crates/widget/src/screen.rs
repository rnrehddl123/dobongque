//! 마우스와 키를 `State` 조작으로 바꾼다. 창이 해야 할 일은 `Request`로 돌려주므로 창 없이 시험할 수 있다.

use crate::action::{Action, Id, Menu};
use crate::canvas::Area;
use crate::forms::{CodesForm, Form, GameForm, PresetForm, RemoveForm, StaminaForm, TaskForm};
use crate::input::{Cursor, Hand, Input, Key, NOTCH, WHEEL_STEP};
use crate::state::{Panel, State};
use crate::strip::Strip;
use crate::ui::{Frame, Tools};
use crate::view::{self, Look};
use dobongque_core::DateTime;
use dobongque_core::input::MAX_TARGET;
use dobongque_core::time::MINUTE;
use std::borrow::Cow;

/// 이만큼 움직여야 끌기로 본다. 그 전에는 클릭이다. (DIP)
const DRAG: f32 = 5.0;
/// 휠로 게임을 넘기는 최소 간격 (밀리초)
const WHEEL_REST: u64 = 110;
/// 카드가 미끄러져 들어오는 시간 (밀리초)
const SLIDE_TIME: u64 = 170;
/// 아이콘 줄에서 휠 한 칸에 밀리는 거리. 아이콘 두 개만큼이다. (DIP)
const STRIP_STEP: f32 = 72.0;
/// 순서를 바꾸다가 아이콘 줄 끝의 이만큼 안에 대고 있으면 줄이 밀린다 (DIP), 그 빠르기 (DIP/밀리초)
const STRIP_EDGE: f32 = 22.0;
const STRIP_PUSH: f32 = 0.25;

/// 창이 할 일.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    MoveWindow,
    HideWindow,
    /// 보이면 숨기고 숨겼으면 보인다.
    ToggleWindow,
    OpenServer,
    OpenForm(Box<Form>),
    OpenUrl(String),
    /// 게임의 실행 파일을 연다.
    Launch(Id),
    /// 게임의 남은 매크로를 모두, 또는 숙제의 매크로를 돌리거나 멈춘다.
    RunGame(Id),
    RunTask(Id),
    StopTask(Id),
    StopMacros,
    OpenLog(String),
    /// 메뉴를 이 자리의 아래에 연다.
    OpenMenu(Menu, Area),
    /// 이 칸 위에 입력 칸을 얹는다.
    Type(Action),
    SetAutostart(bool),
    Update,
    Quit,
}

pub struct Screen {
    pub state: State,
    pub scale: f32,
    /// 모니터에 들어가는 가장 큰 높이 (화소)
    pub max_height: i32,
    /// 움직임을 보여 줄지. Windows에서 애니메이션을 끄면 바로 바꾼다.
    pub animates: bool,
    frame: Frame,
    hand: Hand,
    strip: Strip,
    /// 끌어서 순서를 바꿨다. 놓을 때 저장한다.
    reordered: bool,
    slide: Option<(u64, i32)>,
    typing: Option<Action>,
    /// 동기화로 순서가 바뀌어도 같은 동작을 가리킨다.
    focus: Option<Action>,
    /// 적기 시작한 칸이 가려져 있으면 보이는 곳까지 스크롤한다.
    reveal: bool,
    wheel: i32,
    wheel_at: u64,
    requests: Vec<Request>,
}

impl Screen {
    pub fn new(state: State, scale: f32, max_height: i32) -> Self {
        Self {
            state,
            scale,
            max_height,
            animates: true,
            frame: Frame::default(),
            hand: Hand { dirty: true, ..Hand::default() },
            strip: Strip::default(),
            reordered: false,
            slide: None,
            typing: None,
            focus: None,
            reveal: false,
            wheel: 0,
            wheel_at: 0,
            requests: Vec::new(),
        }
    }

    // ───── 시간 ─────

    /// 입력을 처리하기 전과 정해 둔 때마다 부른다. `tick`은 되돌아가지 않는 밀리초 시계다.
    pub fn advance(&mut self, tick: u64, now: DateTime) {
        // 남은 시간은 분 단위로 적으므로 분이 바뀔 때만 다시 그린다.
        let turned = now.ticks() / MINUTE != self.state.now.ticks() / MINUTE;
        self.hand.dirty |= turned;
        (self.state.tick, self.state.now) = (tick, now);
        if turned {
            self.state.woken();
        }
        self.hand.dirty |= self.state.expire();
        if self.slide.is_some() {
            self.hand.dirty = true;
            self.slide = self.slide.filter(|(since, _)| tick < since + SLIDE_TIME);
        }
        let push = self.push();
        if push != 0.0
            && let Some(at) = self.hand.pointer
        {
            // 마우스는 가만히 있어도 그 밑의 아이콘이 바뀐다.
            self.dragged(at);
        }
        self.hand.dirty |= self.strip.advance(tick, push);
        if let Some(action) = self.hand.repeated(tick) {
            self.perform(action);
        }
    }

    /// 다음에 `advance`를 불러야 하는 때. 분이 바뀌는 때는 따로 센다.
    pub fn next_due(&self) -> Option<u64> {
        self.state.next_expiry().into_iter().chain(self.hand.next_repeat()).min()
    }

    pub fn is_moving(&self) -> bool {
        self.slide.is_some() || self.strip.is_moving() || self.push() != 0.0
    }

    /// 아이콘을 끌어서 순서를 바꾸는 중인지.
    fn is_sorting_games(&self) -> bool {
        let press = self.hand.press.as_ref().filter(|p| p.dragging);
        self.state.editing && press.is_some_and(|p| matches!(p.action, Action::ShowGame(_)))
    }

    /// 순서를 바꾸다가 줄 끝에 대고 있으면 가려진 쪽으로 미는 빠르기 (화소/밀리초).
    fn push(&self) -> f32 {
        let Some((x, _)) = self.hand.pointer.filter(|_| self.is_sorting_games()) else { return 0.0 };
        let (area, edge) = (self.frame.tabs.area, (STRIP_EDGE * self.scale) as i32);
        let way = if x < area.x + edge { -1.0 } else { f32::from(u8::from(x >= area.right() - edge)) };
        if self.strip.has_more(way) { way * STRIP_PUSH * self.scale } else { 0.0 }
    }

    // ───── 화면 ─────

    pub fn redraw(&mut self) {
        self.hand.dirty = true;
    }

    /// 마지막으로 만든 화면 뒤로 달라진 것이 있는지.
    pub fn is_stale(&self) -> bool {
        self.hand.dirty
    }

    /// 달라진 것이 있으면 다시 만든다. 입력은 항상 가장 최근 화면을 기준으로 처리한다.
    pub fn frame(&mut self, tools: &mut Tools) -> &Frame {
        self.build(tools);
        if std::mem::take(&mut self.reveal)
            && let Some(field) = self.frame.field
        {
            // 새 숙제의 이름 칸 밑에는 주기와 횟수가 있으므로 그 줄까지 보이게 한다.
            let (view, px) = (self.frame.view, |dip: f32| (dip * self.scale) as i32);
            let (above, below) = (view.y + px(8.0) - field.y, field.bottom() + px(44.0) - view.bottom());
            self.hand.scroll_to(&self.frame, self.hand.scroll + below.max(0) - above.max(0));
            self.build(tools);
        }
        &self.frame
    }

    fn build(&mut self, tools: &mut Tools) {
        if std::mem::take(&mut self.hand.dirty) {
            self.compose(tools);
            self.hand.scroll = self.hand.scroll.clamp(0, self.frame.max_scroll());
            let sorting = self.is_sorting_games();
            if self.strip.fit(&self.frame.tabs, self.state.position(), sorting, self.animates) {
                self.compose(tools);
            }
        }
    }

    fn compose(&mut self, tools: &mut Tools) {
        let sorting = self.is_sorting_games();
        let dragged = self.hand.press.as_ref().filter(|p| p.dragging).and_then(|p| match &p.action {
            Action::DragTask(id) => Some(id.as_str()),
            Action::ShowGame(id) if sorting => Some(id.as_str()),
            _ => None,
        });
        let slide = self
            .slide
            .map(|(since, direction)| (self.state.tick.saturating_sub(since) as f32 / SLIDE_TIME as f32, direction));
        let look = Look {
            scale: self.scale,
            max_height: self.max_height,
            pointer: self.hand.shown(),
            scroll: self.hand.scroll,
            had_scrollbar: self.frame.max_scroll() > 0,
            strip: self.strip.offset(),
            slide,
            dragged,
            typing: self.typing.as_ref(),
            focus: self.focus.as_ref().filter(|_| self.typing.is_none()),
        };
        self.frame = view::widget(&self.state, &look, tools);
        if self.focus.is_some() && self.focused().is_none() {
            self.focus = None;
        }
    }

    pub fn requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    pub fn pointer(&self) -> Option<(i32, i32)> {
        self.hand.pointer
    }

    pub fn cursor(&self) -> Cursor {
        self.hand.cursor(&self.frame)
    }

    /// 마우스가 가리키는 자리의 설명. 누르고 있는 동안에는 보이지 않는다.
    pub fn tip(&self) -> Option<Cow<'static, str>> {
        self.hand.pointer.filter(|_| self.hand.press.is_none()).and_then(|at| self.frame.tip(at))
    }

    // ───── 입력 ─────

    pub fn handle(&mut self, input: Input) {
        if matches!(input, Input::Down(..) | Input::RightUp(..) | Input::Wheel { .. }) {
            self.hand.dirty |= self.focus.take().is_some();
        }
        match input {
            Input::Move(x, y) => {
                self.hand.moved(&self.frame, Some((x, y)));
                self.dragged((x, y));
            }
            Input::Leave => self.hand.moved(&self.frame, None),
            Input::Down(x, y) => {
                if self.frame.tabs.area.contains((x, y)) {
                    self.strip.stop();
                }
                if let Some(action) = self.hand.pressed(&self.frame, (x, y), self.state.tick) {
                    self.perform(action);
                }
            }
            Input::Up(x, y) => self.released(Some((x, y))),
            Input::Lost => self.released(None),
            Input::RightUp(x, y) => {
                if let Some(menu) = self.frame.menu((x, y)) {
                    self.requests.push(Request::OpenMenu(menu, Area::new(x, y, 0, 0)));
                }
            }
            Input::Wheel { delta, shift } => self.wheeled(delta, shift),
            Input::Key(key) => self.key(key),
        }
    }

    fn released(&mut self, at: Option<(i32, i32)>) {
        if std::mem::take(&mut self.reordered) {
            self.state.dropped();
        }
        self.strip.release();
        if let Some(action) = self.hand.released(at) {
            self.perform(action);
        }
    }

    /// 아이콘 줄을 끌면 옆으로 민다. 편집 중의 게임과 숙제의 손잡이는 마우스가 올라간 자리로 바로바로 옮긴다.
    fn dragged(&mut self, at: (i32, i32)) {
        let Some(press) = &mut self.hand.press else { return };
        // 모아보기의 게임 이름도 같은 일을 하지만 끌 수 있는 자리는 아이콘 줄뿐이다.
        let on_strip = self.frame.tabs.area.contains(press.start);
        let sorts = match press.action {
            Action::DragTask(_) => true,
            Action::ShowGame(_) => on_strip && self.state.editing,
            _ => false,
        };
        let pulls = on_strip && !sorts && self.strip.can_move();
        if !sorts && !pulls {
            return;
        }
        if !press.dragging {
            let (dx, dy) = ((at.0 - press.start.0).abs(), (at.1 - press.start.1).abs());
            if (if pulls { dx } else { dx.max(dy) }) < (DRAG * self.scale) as i32 {
                return;
            }
            press.dragging = true;
            self.hand.dirty = true;
            if pulls {
                self.strip.hold(at.0);
            }
        }
        if pulls {
            self.hand.dirty |= self.strip.pull(at.0);
            return;
        }
        let spots = || self.frame.spots.iter().filter(|s| s.area.contains(at));
        let moved = match &press.action {
            Action::ShowGame(id) => {
                let onto = spots().find_map(|s| match &s.action {
                    Some(Action::ShowGame(other)) if other != id => Some(other.clone()),
                    _ => None,
                });
                onto.is_some_and(|onto| at.1 < self.frame.view.y && self.state.move_game(id, &onto))
            }
            Action::DragTask(id) => {
                let own = self.frame.spots.iter().find(|s| matches!(&s.menu, Some(Menu::Task(other)) if other == id));
                let own = own.map_or(Area::default(), |s| s.area);
                let onto = spots().find_map(|s| match &s.menu {
                    Some(Menu::Task(other)) if other != id => Some((other.clone(), s.area)),
                    _ => None,
                });
                // 줄 높이가 서로 달라서, 옮긴 뒤에도 마우스 밑에 있을 때만 옮긴다. 아니면 두 줄이 계속 자리를 바꾼다.
                onto.is_some_and(|(onto, area)| {
                    let stays = if area.y > own.y { at.1 >= area.bottom() - own.h } else { at.1 < area.y + own.h };
                    stays && self.state.move_task(id, &onto)
                })
            }
            _ => false,
        };
        self.reordered |= moved;
        self.hand.dirty |= moved;
    }

    fn wheeled(&mut self, delta: i32, shift: bool) {
        let on_strip = self.hand.pointer.is_some_and(|at| self.frame.tabs.area.contains(at));
        if on_strip && !shift && self.strip.can_move() {
            let by = -delta as f32 / NOTCH as f32 * STRIP_STEP * self.scale;
            self.strip.wheel(by, self.animates);
            self.hand.dirty = true;
            return;
        }
        // 휠은 스크롤만 한다. 목록이 다 보여도 옆 게임으로 넘어가지 않고, Shift+휠이 게임을 넘긴다.
        // 달력은 다 보이면 휠로 달을 넘긴다.
        let turns_month = self.state.panel() == Panel::Calendar && self.frame.max_scroll() == 0;
        if !shift && !turns_month {
            return self.hand.wheeled(&self.frame, delta, self.scale);
        }
        // 터치패드는 작은 값이 연달아 들어오므로 한 칸이 모일 때만, 너무 빠르지 않게 넘긴다.
        if delta.signum() != self.wheel.signum() {
            self.wheel = 0;
        }
        self.wheel += delta;
        if self.wheel.abs() < NOTCH || self.state.tick < self.wheel_at + WHEEL_REST {
            return;
        }
        self.perform(Action::Turn(-self.wheel.signum()));
        (self.wheel, self.wheel_at) = (0, self.state.tick);
    }

    fn focused(&self) -> Option<&Action> {
        let focus = self.focus.as_ref()?;
        let spot = self.frame.spots.iter().find(|spot| spot.keyboard(self.frame.tabs.area) == Some(focus))?;
        (!spot.area.is_empty()).then_some(focus)
    }

    /// 처음에는 보이는 첫 숙제부터 시작한다. 그 뒤에는 위에서 아래, 같은 줄 안에서는 왼쪽에서 오른쪽 순이다.
    pub fn tab_from(&mut self, from: Option<Action>, by: i32) {
        let mut edits = std::collections::HashSet::new();
        let mut stops: Vec<_> = self
            .frame
            .spots
            .iter()
            .filter_map(|spot| {
                let action = spot.keyboard(self.frame.tabs.area)?;
                // 연필과 이름, 같은 일정의 여러 주에 걸친 막대는 같은 곳을 연다.
                if let Action::EditTask(id) = action
                    && !edits.insert(id)
                {
                    return None;
                }
                Some((action, spot))
            })
            .collect();
        if stops.is_empty() {
            return;
        }
        // 스크롤하면 가린 줄의 좌표가 제목 줄 위로 올라간다. 고정 영역과 목록을 따로 정렬한다.
        stops.sort_by_key(|(action, spot)| {
            let region = match action {
                Action::ShowToday
                | Action::OpenServer
                | Action::ToggleCalendar
                | Action::ToggleHideDone
                | Action::ToggleTopmost
                | Action::ToggleEditing
                | Action::ToggleCompact
                | Action::HideWindow => 0,
                Action::Undo | Action::OpenLog(_) | Action::ShowMacro | Action::StopMacros => 2,
                _ => 1,
            };
            (region, spot.whole.y, spot.whole.x)
        });
        let count = stops.len() as i32;
        let first = || stops.iter().position(|(a, s)| matches!(a, Action::Check(_)) && !s.area.is_empty()).unwrap_or(0);
        let next = match stops.iter().position(|(a, _)| Some(*a) == from.as_ref()) {
            Some(at) => (at as i32 + by).rem_euclid(count) as usize,
            None if by < 0 => stops.len() - 1,
            None => first(),
        };
        let (action, spot) = stops[next];
        self.focus = Some(action.clone());
        self.hand.dirty = true;
        if spot.area.h != spot.whole.h {
            let (view, area) = (self.frame.view, spot.whole);
            let margin = ((8.0 * self.scale) as i32).min((view.h - area.h).max(0) / 2);
            let above = (view.y + margin - area.y).max(0);
            let below = (area.bottom() + margin - view.bottom()).max(0);
            self.hand.scroll_to(&self.frame, self.hand.scroll + below - above);
        }
    }

    fn key(&mut self, key: Key) {
        if !matches!(key, Key::Tab(_) | Key::Space | Key::Enter) {
            self.hand.dirty |= self.focus.take().is_some();
        }
        let step = (WHEEL_STEP * self.scale) as i32;
        let mut scroll = |by: i32| self.hand.scroll_to(&self.frame, self.hand.scroll + by);
        match key {
            Key::Left => self.perform(Action::Turn(-1)),
            Key::Right => self.perform(Action::Turn(1)),
            Key::Up => scroll(-step),
            Key::Down => scroll(step),
            Key::PageUp => scroll(-self.frame.view.h),
            Key::PageDown => scroll(self.frame.view.h),
            Key::Undo => self.perform(Action::Undo),
            Key::Escape => {
                self.hand.dirty = true;
                if self.state.toast.take().is_none() {
                    self.state.day = None;
                    self.state.show_all_events();
                    self.state.set_editing(false);
                }
            }
            Key::Tab(by) => self.tab_from(self.focus.clone(), by),
            Key::Enter | Key::Space => {
                if let Some(action) = self.focused().cloned() {
                    self.perform(action);
                }
            }
        }
    }

    // ───── 실행 ─────

    /// 게임이나 달을 넘긴다. 카드는 넘긴 방향에서 미끄러져 들어온다.
    fn go(&mut self, direction: Option<i32>, change: impl FnOnce(&mut State)) {
        let card = |state: &State| matches!(state.panel(), Panel::Game | Panel::Today);
        let (before, shown) = (self.state.position() as i32, card(&self.state));
        change(&mut self.state);
        let after = self.state.position() as i32;
        if before != after || !shown {
            self.hand.scroll = 0;
        }
        if before != after && shown && card(&self.state) && self.animates {
            self.slide = Some((self.state.tick, direction.unwrap_or(after - before).signum()));
        }
    }

    fn open(&mut self, form: Option<Form>) {
        self.requests.extend(form.map(|form| Request::OpenForm(Box::new(form))));
    }

    pub fn perform(&mut self, action: Action) {
        self.hand.dirty = true;
        let state = &mut self.state;
        match action {
            Action::MoveWindow => self.requests.push(Request::MoveWindow),
            Action::HideWindow => self.requests.push(Request::HideWindow),
            Action::OpenServer => self.requests.push(Request::OpenServer),
            Action::ToggleCalendar => {
                state.toggle_calendar();
                self.hand.scroll = 0;
            }
            Action::ToggleHideDone => state.toggle_hide_done(),
            Action::ToggleTopmost => state.toggle_topmost(),
            Action::ToggleEditing => state.set_editing(!state.editing),
            Action::ToggleCompact => state.toggle_compact(),

            Action::ToggleWindow => self.requests.push(Request::ToggleWindow),
            Action::SetAutostart(on) => self.requests.push(Request::SetAutostart(on)),
            Action::SetReminder(minutes) => state.set_reminder(minutes),
            Action::SetStaminaAlert(minutes) => state.set_stamina_alert(minutes),
            Action::ToggleCodeAlerts => state.toggle_code_alerts(),
            Action::ToggleHotkey => state.toggle_hotkey(),
            Action::SetOpacity(percent) => state.set_opacity(percent),
            Action::ToggleTheme => state.toggle_theme(),
            Action::SetLanguage(language) => state.set_language(language),
            Action::Quit => self.requests.push(Request::Quit),

            Action::ShowToday => self.go(None, State::show_today),
            Action::ShowGame(id) => self.go(None, |state| state.show_game(&id)),
            Action::Turn(delta) => self.go(Some(delta), |state| state.turn(delta)),
            Action::OpenGameMenu(id) => {
                let area = self.frame.place(&Action::OpenGameMenu(id.clone())).unwrap_or_default();
                self.requests.push(Request::OpenMenu(Menu::Game(id), area));
            }
            Action::AddGame => {
                let form = PresetForm::new(state);
                self.open(Some(Form::Presets(form)));
            }
            Action::AddFromPreset(id) => {
                self.go(None, |state| state.show_game(&id));
                let form = PresetForm::missing(&self.state, &id);
                self.open(form.map(Form::Presets));
            }
            Action::DismissFresh(id) => state.see_template(&id),
            Action::OpenCodes(id) => {
                let form = CodesForm::new(state, id);
                self.open(Some(Form::Codes(form)));
            }
            Action::OpenStamina(id) => {
                let form = StaminaForm::new(state, &id);
                self.open(form.map(Form::Stamina));
            }
            Action::EditGame(id) => {
                let form = GameForm::edit(state, &id);
                self.open(form.map(Form::Game));
            }
            Action::DeleteGame(id) => {
                let form = RemoveForm::new(state, &id);
                self.open(form.map(Form::Remove));
            }
            Action::CompleteGame(id) => state.complete_game(&id),
            Action::ClearGame(id) => state.clear_game(&id),
            Action::PauseGame(id) => self.go(None, |state| state.pause_game(&id)),
            Action::ResumeGame(id) => self.go(None, |state| state.resume_game(&id)),
            Action::OpenPaused => {
                // 메뉴에서 골랐으면 누른 자리가 화면에 없으므로 마우스가 있는 곳에 연다.
                let area = self.frame.place(&Action::OpenPaused);
                self.requests.push(Request::OpenMenu(Menu::Paused, area.unwrap_or_default()));
            }
            Action::ToggleMute(id) => state.toggle_mute(&id),
            Action::LaunchGame(id) => self.requests.push(Request::Launch(id)),
            Action::TogglePeriodic(id) => state.toggle_periodic(id),
            Action::ToggleOptionalList => state.toggle_optional_list(),
            Action::ToggleEndedList => state.shows_ended = !state.shows_ended,
            Action::RemoveEnded(id) => state.remove_ended(id.as_deref()),

            Action::Check(id) => state.check(&id),
            Action::ToggleAll(id) => state.toggle_all(&id),
            Action::Step(id, by) => state.step(&id, by),
            Action::NewTask(id) => {
                // 추가한 숙제가 바로 보이게 그 게임을 펼친다.
                self.go(None, |state| state.show_game(&id));
                self.open(Some(Form::Task(TaskForm::add(&id))));
            }
            Action::EditTask(id) => {
                let form = TaskForm::edit(state, &id);
                self.open(form.map(Form::Task));
            }
            Action::ToggleImportance(id) => state.toggle_importance(&id),
            Action::DeleteTask(id) => {
                state.remove_task(&id);
            }
            Action::OpenUrl(id) => {
                let url = state.task(&id).and_then(|t| t.task.source_url.clone());
                self.requests.extend(url.map(Request::OpenUrl));
            }
            Action::OpenVideo(id) => {
                let url = state.task(&id).and_then(|t| t.task.video.clone());
                self.requests.extend(url.map(Request::OpenUrl));
            }
            Action::RunGame(id) => self.requests.push(Request::RunGame(id)),
            Action::RunTask(id) => self.requests.push(Request::RunTask(id)),
            Action::StopTask(id) => self.requests.push(Request::StopTask(id)),
            Action::StopMacros => self.requests.push(Request::StopMacros),
            Action::OpenLog(path) => self.requests.push(Request::OpenLog(path)),
            Action::ShowMacro => {
                let game = state.macros.running().and_then(|(id, ..)| Some(state.task(id)?.game.id.clone()));
                game.into_iter().for_each(|id| self.go(None, |state| state.show_game(&id)));
            }
            Action::OpenLink(url) => self.requests.push(Request::OpenUrl(url)),
            Action::Update => self.requests.push(Request::Update),
            Action::OpenNote(id) => {
                let links = state.task(&id).map(|t| t.note_links()).unwrap_or_default();
                match links[..] {
                    [] => self.perform(Action::EditTask(id)),
                    [link] => self.requests.push(Request::OpenUrl(link.url.into())),
                    _ => {
                        let area = self.frame.place(&Action::OpenNote(id.clone())).unwrap_or_default();
                        self.requests.push(Request::OpenMenu(Menu::Task(id), area));
                    }
                }
            }

            Action::SetNewKind(kind) => state.entry.kind = kind,
            Action::ToggleNewOptional => state.entry.optional = !state.entry.optional,
            Action::StepNewTarget(by) => self.set_new_target(self.state.entry.target() + by),
            Action::AddTyped => {
                state.add_typed();
                // 이어서 추가하거나, 비어 있으면 이름부터 적게 한다. 추가한 줄에 밀려 내려간 칸도 다시 보이게 한다.
                self.requests.push(Request::Type(Action::TypeName));
                self.reveal = true;
            }

            Action::FilterCalendar(id) => {
                state.filter_calendar(&id);
                self.hand.scroll = 0;
            }
            Action::ShowAllEvents => {
                state.show_all_events();
                self.hand.scroll = 0;
            }
            Action::ThisMonth => {
                let today = state.now;
                state.show_month(today);
            }
            Action::PickDay(day) => state.pick_day(day),
            Action::NewEvent => {
                let form = TaskForm::event(state);
                self.open(Some(Form::Task(form)));
            }
            Action::Undo => state.undo(),
            Action::HideToast => state.toast = None,
            Action::TypeCount(_) | Action::TypeName | Action::TypeNewTarget => {
                self.requests.push(Request::Type(action));
            }
            Action::DragTask(_) | Action::Scroll | Action::Form(_) => {}
        }
    }

    fn set_new_target(&mut self, target: i32) {
        self.state.entry.chosen = Some(target.clamp(1, MAX_TARGET));
        self.hand.dirty = true;
    }

    // ───── 글자 입력 ─────

    /// 입력 칸을 얹을 자리. 화면이 바뀌어 없어졌거나 스크롤로 가려졌으면 None.
    pub fn typing_area(&self) -> Option<Area> {
        let view = self.frame.view;
        self.frame.field.filter(|field| field.y >= view.y && field.bottom() <= view.bottom())
    }

    pub fn typing(&self) -> Option<&Action> {
        self.typing.as_ref()
    }

    /// 입력 칸을 얹거나(Some) 치운다(None).
    pub fn set_typing(&mut self, action: Option<Action>) {
        self.hand.dirty |= self.typing != action;
        self.reveal |= action.is_some();
        self.typing = action;
    }

    /// 입력 칸에 처음 넣을 글자.
    pub fn typing_text(&self) -> String {
        match &self.typing {
            Some(Action::TypeCount(id)) => self.state.task(id).map_or(0, |t| t.count).to_string(),
            Some(Action::TypeNewTarget) => self.state.entry.target().to_string(),
            Some(Action::TypeName) => self.state.entry.name.clone(),
            _ => String::new(),
        }
    }

    /// 글자를 적을 때마다. 이름은 바로 반영해야 끝에 적은 "3회"를 횟수 칸에 보여 줄 수 있다.
    pub fn typed(&mut self, text: &str) {
        if self.typing == Some(Action::TypeName) && self.state.entry.name != text {
            self.state.entry.name = text.into();
            self.hand.dirty = true;
        }
    }

    /// 다 적었을 때. 숫자가 아니면 원래 값을 그대로 둔다.
    pub fn commit(&mut self, text: &str) {
        let Ok(number) = text.trim().parse::<i32>() else { return };
        match self.typing.clone() {
            Some(Action::TypeCount(id)) => self.state.set_count(&id, number),
            Some(Action::TypeNewTarget) if number != self.state.entry.target() => self.set_new_target(number),
            _ => return,
        }
        self.hand.dirty = true;
    }

    /// 숫자를 적다가 위아래 키를 눌렀을 때.
    pub fn nudge(&mut self, by: i32) {
        match self.typing.clone() {
            Some(Action::TypeCount(id)) => self.perform(Action::Step(id, by)),
            Some(Action::TypeNewTarget) => self.perform(Action::StepNewTarget(by)),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::FormAction;
    use crate::canvas::{Paint, Shape};
    use crate::forms::Outcome;
    use crate::macros::{End, Report};
    use crate::theme;
    use crate::ui::tests::tools;
    use dobongque_core::ops::TaskOptions;
    use dobongque_core::templates::Templates;
    use dobongque_core::time::{HOUR, SECOND};
    use dobongque_core::{AppData, Game, Task, TaskKind};
    use std::sync::Arc;

    const NOW: DateTime = DateTime::day(2026, 12, 24).plus(12 * HOUR);

    fn task(name: &str, kind: TaskKind, target: i32) -> Task {
        Task { id: name.into(), name: name.into(), kind, target, ..Task::default() }
    }

    struct Hand {
        screen: Screen,
        tools: Tools,
        tick: u64,
    }

    impl Hand {
        fn new(count: usize) -> Self {
            let mut tasks: Vec<_> = (0..count).map(|i| task(&format!("일일{i}"), TaskKind::Daily, 1)).collect();
            tasks.extend([task("보스", TaskKind::Weekly, 3), task("던전", TaskKind::Weekly, 1)]);
            tasks[1].reset_time_override = Some("20:00".into());
            let game = |id: &str, tasks| Game { id: id.into(), name: id.into(), tasks, ..Game::default() };
            let games = vec![game("a", tasks), game("b", vec![task("둘", TaskKind::Daily, 1)]), game("c", vec![])];
            let mut state = State::new(AppData { games, ..AppData::default() }, NOW);
            state.show_game("a");
            let mut hand = Self { screen: Screen::new(state, 1.0, 700), tools: tools(), tick: 0 };
            hand.draw();
            hand
        }

        fn draw(&mut self) {
            self.screen.frame(&mut self.tools);
        }

        fn send(&mut self, input: Input) {
            self.screen.handle(input);
            self.draw();
        }

        fn wait(&mut self, ms: u64) {
            self.tick += ms;
            self.screen.advance(self.tick, NOW.plus(self.tick as i64 * SECOND / 1000));
            self.draw();
        }

        fn at(&self, action: &Action) -> (i32, i32) {
            let area = self.screen.frame.place(action).unwrap_or_else(|| panic!("{action:?}"));
            (area.x + area.w / 2, area.y + area.h / 2)
        }

        fn down(&mut self, action: &Action) -> (i32, i32) {
            let (x, y) = self.at(action);
            self.send(Input::Move(x, y));
            self.send(Input::Down(x, y));
            (x, y)
        }

        fn click(&mut self, action: Action) -> Vec<Request> {
            let (x, y) = self.down(&action);
            self.send(Input::Up(x, y));
            self.screen.requests()
        }

        fn count(&self, id: &str) -> i32 {
            self.screen.state.task(id).unwrap().count
        }

        fn scroll(&self) -> i32 {
            self.screen.hand.scroll
        }
    }

    fn id(name: &str) -> Id {
        name.into()
    }

    #[test]
    fn 주간_목록은_게임별로_접고_편집할_때_잠시_펼친다() {
        let mut hand = Hand::new(1);
        let toggle = Action::TogglePeriodic(id("a"));
        let boss = Action::Check(id("보스"));
        let visible = |hand: &Hand, action: &Action| hand.screen.frame.place(action).is_some();
        let old = hand.screen.state.data.clone();
        assert!(visible(&hand, &boss));
        hand.click(toggle.clone());
        assert!(!visible(&hand, &boss) && visible(&hand, &Action::Check(id("일일0"))));
        assert_eq!(hand.screen.state.data, old);
        assert!(hand.screen.state.periodic_open("b"));
        hand.click(Action::ToggleEditing);
        assert!(!visible(&hand, &toggle) && visible(&hand, &Action::EditTask(id("보스"))));
        hand.click(Action::ToggleEditing);
        assert!(!visible(&hand, &boss));
        hand.click(toggle);
        assert!(visible(&hand, &boss));
    }

    #[test]
    fn 주기는_자리가_있으면_이름_옆에_적고_체크해도_줄이_움직이지_않는다() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let mut hand = Hand::new(1);
            hand.screen.scale = scale;
            // 이름을 한 글자씩 늘려 한 줄에서 두 줄로 넘어가는 자리를 모두 지나간다.
            let mut seen = [false; 2];
            for letters in 1..40 {
                let boss = &mut hand.screen.state.data.games[0].tasks[1..];
                for task in boss {
                    task.name = "가".repeat(letters);
                }
                hand.screen.redraw();
                hand.draw();
                let all = |name: &str| Action::ToggleAll(id(name));
                let height = |hand: &Hand| {
                    ["보스", "던전"].map(|name| hand.screen.frame.place(&Action::Check(id(name))).unwrap().h)
                };
                let before = height(&hand);
                for h in before {
                    seen[(h > (30.0 * scale) as i32) as usize] = true;
                }
                hand.screen.perform(all("보스"));
                hand.screen.perform(Action::Check(id("던전")));
                hand.draw();
                assert_eq!(height(&hand), before, "{scale} {letters}");
                hand.screen.perform(all("보스"));
                hand.screen.perform(Action::Check(id("던전")));
            }
            assert_eq!(seen, [true, true]);
        }
    }

    #[test]
    fn 게임이_없으면_고르거나_쓰던_계정을_불러온다() {
        let mut hand = Hand::new(1);
        hand.screen.state = State::new(AppData::default(), NOW);
        hand.screen.redraw();
        hand.draw();
        assert!(hand.screen.frame.place(&Action::AddGame).is_some());
        assert!(!hand.click(Action::OpenServer).is_empty());
        // 이미 연결했으면 불러올 것이 없다.
        hand.screen.state.sync.state = crate::state::SyncState::Synced;
        hand.screen.redraw();
        hand.draw();
        let buttons = hand.screen.frame.spots.iter().filter(|spot| spot.action == Some(Action::OpenServer));
        assert_eq!(buttons.count(), 1);
    }

    #[test]
    fn 게임을_보관하고_꺼낸다() {
        let mut hand = Hand::new(1);
        let shown = |hand: &Hand| -> Vec<Id> {
            let spots = hand
                .screen
                .frame
                .spots
                .iter()
                .filter(|spot| hand.screen.frame.tabs.area.contains((spot.area.x, spot.area.y)));
            let game = |action: &Option<Action>| match action {
                Some(Action::ShowGame(id)) => Some(id.clone()),
                _ => None,
            };
            spots.filter_map(|spot| game(&spot.action)).collect()
        };
        assert_eq!(shown(&hand), ["a", "b", "c"]);
        hand.screen.perform(Action::PauseGame(id("a")));
        hand.draw();
        assert_eq!((shown(&hand), hand.screen.state.selected.as_str()), (vec![id("b"), id("c")], "b"));
        // 알림 줄의 되돌리기를 누르면 바로 돌아온다.
        hand.click(Action::Undo);
        assert_eq!((shown(&hand).len(), hand.screen.state.selected.as_str()), (3, "a"));

        for game in ["a", "b", "c"] {
            hand.screen.perform(Action::PauseGame(id(game)));
        }
        hand.draw();
        assert!(shown(&hand).is_empty() && hand.screen.state.panel() == Panel::Empty);
        // 아이콘 줄이 없어도 꺼낼 길이 있고, 다른 계정을 불러오라고 하지 않는다.
        assert!(hand.screen.frame.place(&Action::OpenServer).is_none());
        let requests = hand.click(Action::OpenPaused);
        assert!(matches!(&requests[..], [Request::OpenMenu(Menu::Paused, area)] if !area.is_empty()));
        hand.screen.perform(Action::ResumeGame(id("c")));
        hand.draw();
        assert_eq!((shown(&hand), hand.screen.state.panel()), (vec![id("c")], Panel::Game));
        // 메뉴에서 이어 열 때는 화면에 자리가 없다.
        hand.screen.perform(Action::OpenPaused);
        assert_eq!(hand.screen.requests(), [Request::OpenMenu(Menu::Paused, Area::default())]);
    }

    #[test]
    fn 탭으로_화면_밖_숙제까지_찾아가고_뒤로도_간다() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let mut hand = Hand::new(20);
            hand.screen.scale = scale;
            hand.screen.max_height = (400.0 * scale) as i32;
            hand.screen.redraw();
            hand.draw();
            for n in 0..20 {
                hand.send(Input::Key(Key::Tab(1)));
                let check = Action::Check(format!("일일{n}"));
                assert_eq!(hand.screen.focused(), Some(&check));
                let row = hand.screen.frame.place(&check).unwrap();
                let view = hand.screen.frame.view;
                assert!(row.y >= view.y && row.bottom() <= view.bottom() && row.h >= (26.0 * scale) as i32);
            }
            assert!(hand.scroll() > 0);
            hand.send(Input::Key(Key::Tab(-1)));
            hand.send(Input::Key(Key::Space));
            assert_eq!(hand.count("일일18"), 1);
            hand.send(Input::Key(Key::Enter));
            assert_eq!(hand.count("일일18"), 0);
            hand.send(Input::Key(Key::Escape));
            assert_eq!(hand.screen.focused(), None);
        }
    }

    #[test]
    fn 동기화로_포커스한_숙제가_사라져도_다른_줄을_누르지_않는다() {
        let mut hand = Hand::new(3);
        hand.send(Input::Key(Key::Tab(1)));
        let mut games = hand.screen.state.data.games.clone();
        games[0].tasks.remove(0);
        hand.screen.state.adopt(games, None);
        hand.screen.redraw();
        hand.draw();
        hand.send(Input::Key(Key::Space));
        assert!(hand.screen.focused().is_none());
        assert_eq!(hand.count("일일1"), 0);
        hand.send(Input::Key(Key::Tab(1)));
        hand.click(Action::Check(id("일일2")));
        assert!(hand.screen.focused().is_none());
        assert_eq!(hand.count("일일2"), 1);
    }

    #[test]
    fn 곧_끝나는_횟수_숙제의_조각은_남은_시간과_겹치지_않는다() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let mut hand = Hand::new(1);
            let mut season = task("순령의 축제 13탄 · 스타팅 편성 클리어", TaskKind::Season, 5);
            season.id = id("축제");
            season.start_date = Some(DateTime::day(2026, 12, 14));
            season.end_date = Some(DateTime::day(2026, 12, 29));
            hand.screen.state.data.games[1].tasks.push(season);
            hand.screen.state.show_today();
            hand.screen.scale = scale;
            hand.screen.max_height = (900.0 * scale) as i32;
            hand.screen.hand.dirty = true;
            hand.draw();

            let back = Paint::Solid(theme::soon().with_alpha(0x26));
            let pills: Vec<_> = hand
                .screen
                .frame
                .items
                .iter()
                .filter(|item| matches!(&item.shape, Shape::Fill { paint, .. } if *paint == back))
                .map(|item| item.area)
                .collect();
            let [pill] = pills[..] else { panic!("{scale}: {pills:?}") };
            let row = hand.screen.frame.place(&Action::Check(id("축제"))).unwrap();
            for action in [Action::Step(id("축제"), 1), Action::TypeCount(id("축제"))] {
                let part = hand.screen.frame.place(&action).unwrap();
                assert!(part.y > pill.bottom() && part.bottom() <= row.bottom(), "{scale}: {part:?} {pill:?} {row:?}");
            }
            hand.click(Action::Step(id("축제"), 1));
            assert_eq!(hand.count("축제"), 1);
        }
    }

    #[test]
    fn 노트_아이콘은_링크를_열고_체크는_바꾸지_않는다() {
        let mut hand = Hand::new(1);
        let mut season = task("행사", TaskKind::Season, 1);
        season.end_date = Some(DateTime::day(2026, 12, 29));
        hand.screen.state.data.games[0].tasks.push(season);
        hand.screen.redraw();
        hand.draw();
        for name in ["던전", "보스", "행사"] {
            let icon = Action::OpenNote(id(name));
            assert!(hand.screen.frame.place(&icon).is_none(), "노트가 없으면 자리를 쓰지 않는다");
            let write = |hand: &mut Hand, note: &str| {
                hand.screen.state.update_task(name, |task| task.note = Some(note.into()));
                hand.screen.redraw();
                hand.draw();
                hand.click(Action::OpenNote(id(name)))
            };
            let requests = write(&mut hand, "2페이즈에서 회피");
            assert!(matches!(&requests[..], [Request::OpenForm(form)] if form.title() == "숙제 수정"));
            assert!(hand.screen.tip().unwrap().starts_with("2페이즈에서 회피\n"));
            let requests = write(&mut hand, "공략 https://youtu.be/abc 참고");
            assert_eq!(requests, [Request::OpenUrl("https://youtu.be/abc".into())]);
            assert!(hand.screen.tip().unwrap().ends_with("누르면 유튜브 열기"));
            let requests = write(&mut hand, "https://youtu.be/abc https://a.b/c");
            assert!(matches!(&requests[..], [Request::OpenMenu(Menu::Task(task), area)] if task == name && area.w > 0));
            assert_eq!(hand.count(name), 0);
        }
        // 영상과 노트가 둘 다 있으면 아이콘도 따로 있고 저마다 제 일을 한다.
        for name in ["던전", "보스", "행사"] {
            let (video, note) = (Action::OpenVideo(id(name)), Action::OpenNote(id(name)));
            assert!(hand.screen.frame.place(&video).is_none(), "영상이 없으면 자리를 쓰지 않는다");
            hand.screen.state.update_task(name, |task| {
                (task.video, task.note) = (Some("https://youtu.be/xyz".into()), Some("회피".into()));
            });
            hand.screen.redraw();
            hand.draw();
            let place = |action| hand.screen.frame.place(action).unwrap();
            assert!(place(&video).right() <= place(&note).x);
            assert_eq!(hand.click(video), [Request::OpenUrl("https://youtu.be/xyz".into())]);
            assert!(hand.screen.tip().unwrap().ends_with("누르면 영상 열기"));
            assert!(matches!(&hand.click(note)[..], [Request::OpenForm(_)]));
            assert_eq!(hand.count(name), 0);
        }
        hand.screen.perform(Action::OpenLink("https://a.b/c".into()));
        assert_eq!(hand.screen.requests(), [Request::OpenUrl("https://a.b/c".into())]);
        // 달력과 모아보기의 일정 줄에도 있다.
        hand.click(Action::ToggleCalendar);
        for icon in [Action::OpenVideo(id("행사")), Action::OpenNote(id("행사"))] {
            assert!(hand.screen.frame.place(&icon).is_some());
        }
    }

    #[test]
    fn 격주_숙제를_바로_추가한다() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let mut hand = Hand::new(1);
            (hand.screen.scale, hand.screen.max_height) = (scale, (900.0 * scale) as i32);
            hand.screen.redraw();
            hand.draw();
            hand.click(Action::ToggleEditing);
            hand.click(Action::SetNewKind(TaskKind::Biweekly));
            let place = |action: Action| hand.screen.frame.place(&action).unwrap();
            let (last, count) = (place(Action::ToggleNewOptional), place(Action::StepNewTarget(-1)));
            assert!(last.right() < count.x, "{scale}: {last:?} {count:?}");
            hand.screen.set_typing(Some(Action::TypeName));
            hand.screen.typed("심연");
            hand.draw();
            hand.click(Action::AddTyped);
            let kinds = hand.screen.state.game("a").unwrap().tasks.iter().filter(|t| t.name == "심연");
            assert_eq!(kinds.map(|t| t.kind).collect::<Vec<_>>(), [TaskKind::Biweekly]);
        }
    }

    #[test]
    fn 카드에서_행동력과_리딤코드를_연다() {
        let mut hand = Hand::new(1);
        // 직접 추가한 게임에는 적어 둔 뒤에만 보인다.
        assert!(hand.screen.frame.place(&Action::OpenStamina(id("a"))).is_none());
        hand.screen.state.update_game("a", |game| game.preset_id = Some("harbor".into()));
        let mut templates = Templates::built_in().clone();
        let harbor = templates.games.iter_mut().find(|preset| preset.id == "harbor").unwrap();
        harbor.codes = vec![dobongque_core::codes::RedeemCode {
            code: "GIFT".into(),
            rewards: String::new(),
            verified: true,
            added_at: None,
            expires_at: None,
            url: None,
            source: None,
        }];
        hand.screen.state.templates = Arc::new(templates);
        hand.screen.redraw();
        hand.draw();
        let form = |requests: Vec<Request>| match requests.into_iter().next() {
            Some(Request::OpenForm(form)) => *form,
            other => panic!("{other:?}"),
        };
        assert!(matches!(form(hand.click(Action::OpenStamina(id("a")))), Form::Stamina(_)));
        assert!(matches!(form(hand.click(Action::OpenCodes(Some(id("a"))))), Form::Codes(_)));
        // 모아보기에는 모든 게임의 것이 보인다.
        let stamina = dobongque_core::stamina::Stamina { count: 1, max: 240, seconds: 360, at: NOW };
        assert!(hand.screen.state.set_stamina("b", Some(stamina)));
        hand.click(Action::ShowToday);
        hand.wait(1000);
        assert!(hand.screen.frame.place(&Action::OpenStamina(id("a"))).is_none());
        assert!(matches!(form(hand.click(Action::OpenStamina(id("b")))), Form::Stamina(_)));
        assert!(matches!(form(hand.click(Action::OpenCodes(None))), Form::Codes(_)));
        hand.screen.state.toggle_code("a", "GIFT");
        hand.screen.redraw();
        hand.draw();
        assert!(hand.screen.frame.place(&Action::OpenCodes(None)).is_none(), "다 썼으면 줄이 없다");
    }

    #[test]
    fn 누른_자리에서_떼야_체크된다() {
        let mut hand = Hand::new(3);
        assert!(hand.click(Action::Check(id("일일0"))).is_empty());
        assert_eq!(hand.count("일일0"), 1);
        let (x, y) = hand.down(&Action::Check(id("일일2")));
        hand.send(Input::Move(x, y - 60));
        hand.send(Input::Up(x, y - 60));
        assert_eq!(hand.count("일일2"), 0);
        hand.down(&Action::Check(id("일일2")));
        hand.send(Input::Lost);
        hand.send(Input::Up(x, y));
        assert_eq!(hand.count("일일2"), 0);
        // 횟수 숙제: 줄은 하나씩, 체크박스 자리는 한꺼번에
        let row = hand.screen.frame.place(&Action::Check(id("보스"))).unwrap();
        for input in [Input::Down(row.x + 60, row.y + 14), Input::Up(row.x + 60, row.y + 14)] {
            hand.send(input);
        }
        assert_eq!(hand.count("보스"), 1);
        hand.click(Action::ToggleAll(id("보스")));
        assert_eq!(hand.count("보스"), 3);
        hand.send(Input::Key(Key::Undo));
        assert_eq!(hand.count("보스"), 1);
    }

    #[test]
    fn 템플릿의_새_숙제를_알린다() {
        let mut hand = Hand::new(1);
        let mut templates = Templates::built_in().clone();
        for (i, name) in ["새 던전", "새 상점"].into_iter().enumerate() {
            templates.add_task("puzzle", TaskOptions::new(name, TaskKind::Weekly), NOW.plus(i as i64)).unwrap();
        }
        let state = &mut hand.screen.state;
        state.templates = Arc::new(templates);
        state.update_game("a", |game| game.preset_id = Some("puzzle".into()));
        hand.screen.redraw();
        hand.draw();
        // 처음부터 있던 숙제는 일부러 뺀 것이므로 알리지 않는다. 여는 창에는 새 숙제만 골라져 있다.
        let (add, hide) = (Action::AddFromPreset(id("a")), Action::DismissFresh(id("a")));
        let requests = hand.click(add.clone());
        let [Request::OpenForm(form)] = &requests[..] else { panic!("{requests:?}") };
        let mut form = form.clone();
        assert_eq!(form.act(&FormAction::Submit, &mut hand.screen.state), Outcome::Close);
        let names = |hand: &Hand| {
            let tasks = &hand.screen.state.game("a").unwrap().tasks;
            tasks.iter().map(|t| t.name.clone()).filter(|name| name.starts_with("새")).collect::<Vec<_>>()
        };
        assert_eq!(names(&hand), ["새 던전", "새 상점"]);
        hand.screen.redraw();
        hand.draw();
        assert!(hand.screen.frame.place(&hide).is_none());

        // 치우면 그때까지 더해진 것은 다시 알리지 않는다. 편집 중에는 보이지 않는다.
        let mut templates = (*hand.screen.state.templates).clone();
        templates.add_task("puzzle", TaskOptions::new("새 탐험", TaskKind::Daily), NOW).unwrap();
        hand.screen.state.templates = Arc::new(templates);
        hand.screen.perform(Action::ToggleEditing);
        hand.draw();
        assert!(hand.screen.frame.place(&hide).is_none());
        hand.screen.perform(Action::ToggleEditing);
        hand.draw();
        let version = hand.screen.state.version;
        hand.click(hide.clone());
        assert!(hand.screen.frame.place(&hide).is_none() && hand.screen.frame.place(&add).is_none());
        assert!(hand.screen.state.version == version + 1 && hand.screen.state.unsaved && names(&hand).len() == 2);
    }

    #[test]
    fn 잘린_이름은_설명에_모두_적는다() {
        let mut hand = Hand::new(2);
        // 한 줄에는 다 들어가고, 횟수 버튼이 있는 줄에서만 잘리는 길이
        let name = "순례의 축제 열세 번째 이야기 · 처음부터 끝까지 모두 보기";
        let long = format!("{name} (추가 보상까지)");
        for (task, name) in [(0, &*long), (1, name), (2, name)] {
            hand.screen.state.data.games[0].tasks[task].name = name.into();
        }
        hand.screen.redraw();
        hand.draw();
        let tip = |hand: &Hand, name| {
            let row = hand.screen.frame.place(&Action::Check(id(name))).unwrap();
            hand.screen.frame.tip((row.x + 60, row.y + 14)).unwrap().into_owned()
        };
        assert!(tip(&hand, "일일0").starts_with(&format!("{long}\n")) && !tip(&hand, "일일1").contains(name));
        // 횟수 숙제의 체크박스 자리에는 하는 일만 적는다.
        let boss = tip(&hand, "보스");
        assert!(boss.starts_with(&format!("{name}\n")) && boss.ends_with("누르면 +1"));
        let all = hand.at(&Action::ToggleAll(id("보스")));
        assert_eq!(hand.screen.frame.tip(all).as_deref(), Some("3회 모두 완료"));
        // 편집 중에는 자리가 더 좁다. 손잡이와 버튼의 설명은 그대로다.
        hand.click(Action::ToggleEditing);
        assert_eq!(tip(&hand, "일일1"), format!("{name}\n이름·주기·횟수 바꾸기"));
        assert_eq!(hand.screen.frame.tip(hand.at(&Action::DeleteTask(id("일일0")))).as_deref(), Some("숙제 삭제"));
    }

    #[test]
    fn 누르고_있으면_되풀이한다() {
        let mut hand = Hand::new(2);
        let (x, y) = hand.down(&Action::Step(id("보스"), 1));
        assert_eq!((hand.count("보스"), hand.screen.next_due()), (1, Some(400)));
        hand.wait(399);
        assert_eq!(hand.count("보스"), 1);
        hand.wait(1);
        assert_eq!(hand.count("보스"), 2);
        // 버튼을 벗어나면 멈춘다.
        hand.send(Input::Move(x, y + 100));
        hand.wait(90);
        assert_eq!(hand.count("보스"), 2);
        hand.send(Input::Move(x, y));
        hand.wait(90);
        assert_eq!(hand.count("보스"), 3);
        hand.send(Input::Up(x, y));
        hand.wait(500);
        assert_eq!((hand.count("보스"), hand.screen.next_due()), (3, None));
    }

    #[test]
    fn 끌어서_순서를_바꾼다() {
        let mut hand = Hand::new(3);
        hand.screen.state.data.games[0].tasks[1].name = "일일 숙제인데 이름이 아주 긴 것".into();
        hand.click(Action::ToggleEditing);
        let names = |hand: &Hand| -> Vec<String> {
            hand.screen.state.game("a").unwrap().tasks.iter().map(|t| t.id.clone()).collect()
        };
        let row = |hand: &Hand, name: &str| hand.screen.frame.place(&Action::DragTask(id(name))).unwrap();
        // 0번은 한 줄, 1번은 이름이 길어 주기를 아랫줄에 적는다. 두 줄짜리의 위쪽에서는 아직 옮기지 않는다.
        let (x, _) = hand.down(&Action::DragTask(id("일일0")));
        let second = row(&hand, "일일1");
        hand.send(Input::Move(x, second.y + 5));
        assert_eq!(names(&hand)[..3], ["일일0", "일일1", "일일2"]);
        let version = hand.screen.state.version;
        for _ in 0..4 {
            hand.send(Input::Move(x, second.bottom() - 4));
            assert_eq!(names(&hand)[..3], ["일일1", "일일0", "일일2"]);
        }
        // 다른 구역으로는 넘어가지 않는다.
        let boss = row(&hand, "보스");
        hand.send(Input::Move(x, boss.y + 20));
        assert_eq!(names(&hand)[3..], ["보스", "던전"]);
        assert_eq!(hand.screen.state.version, version);
        hand.send(Input::Up(x, boss.y + 20));
        assert!(hand.screen.state.version > version && hand.screen.state.unsaved);

        let (x, y) = hand.down(&Action::ShowGame(id("a")));
        let target = hand.at(&Action::ShowGame(id("c")));
        hand.send(Input::Move(target.0, target.1));
        hand.send(Input::Up(target.0, target.1));
        let games: Vec<_> = hand.screen.state.data.games.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(games, ["b", "c", "a"]);
        // 조금 움직인 것은 클릭이다.
        let near = hand.at(&Action::ShowGame(id("b")));
        assert_eq!(near, (x, y));
        for input in [Input::Down(x, y), Input::Move(x + 3, y), Input::Up(x + 3, y)] {
            hand.send(input);
        }
        assert_eq!(hand.screen.state.selected, "b");
    }

    /// 게임 20개. 모아보기까지 21칸이라 아이콘 줄에 다 들어가지 않는다.
    fn many() -> Hand {
        let mut hand = Hand::new(3);
        for i in 0..17 {
            hand.screen.state.data.games.push(Game { id: format!("g{i}"), name: "게임".into(), ..Game::default() });
        }
        hand.screen.redraw();
        hand.wait(16);
        hand
    }

    #[test]
    fn 아이콘_줄을_끌어서_민다() {
        let mut hand = many();
        let tabs = hand.screen.frame.tabs;
        assert_eq!((tabs.area.h, tabs.content, tabs.max_scroll()), (42, 776, 406));
        let order = |hand: &Hand| hand.screen.state.data.games.iter().map(|g| g.id.clone()).collect::<Vec<_>>();
        let (before, version) = (order(&hand), hand.screen.state.version);
        assert!(hand.screen.frame.place(&Action::ShowGame(id("g16"))).is_none());

        let (x, y) = hand.down(&Action::ShowGame(id("g3")));
        for step in 1..=6 {
            hand.wait(16);
            hand.send(Input::Move(x - step * 20, y + 30));
        }
        // 5화소를 넘긴 순간부터 따라온다.
        assert_eq!(hand.screen.strip.offset(), 100);
        assert!(hand.screen.tip().is_none());
        hand.send(Input::Up(x - 120, y + 30));
        assert!(hand.screen.is_moving());
        hand.wait(16);
        assert!(hand.screen.strip.offset() > 110);
        for _ in 0..200 {
            hand.wait(16);
        }
        assert!(!hand.screen.is_moving() && hand.screen.strip.offset() > 300);
        // 민 것은 고르거나 순서를 바꾼 것이 아니다.
        assert_eq!(
            (hand.screen.state.selected.as_str(), order(&hand), hand.screen.state.version),
            ("a", before, version)
        );

        // 다시 그려도 민 자리가 그대로고, 누르면 그 게임이 열린다.
        let at = hand.screen.strip.offset();
        hand.screen.redraw();
        hand.draw();
        assert_eq!(hand.screen.strip.offset(), at);
        hand.click(Action::ShowGame(id("g15")));
        assert_eq!(hand.screen.state.selected, "g15");
        // 키로 넘기면 고른 아이콘이 따라 보인다.
        for _ in 0..17 {
            hand.send(Input::Key(Key::Left));
        }
        for _ in 0..100 {
            hand.wait(16);
        }
        assert_eq!((hand.screen.state.selected.as_str(), hand.screen.strip.offset()), ("b", 60));
        assert!(hand.screen.frame.place(&Action::ShowGame(id("b"))).unwrap().w == 36);

        // 줄 위의 휠은 줄을 밀고, Shift+휠은 게임을 넘긴다.
        hand.send(Input::Move(x, y));
        hand.send(Input::Wheel { delta: -120, shift: false });
        for _ in 0..100 {
            hand.wait(16);
        }
        assert_eq!((hand.screen.strip.offset(), hand.screen.state.selected.as_str()), (132, "b"));
        hand.send(Input::Wheel { delta: -120, shift: true });
        assert_eq!(hand.screen.state.selected, "c");
    }

    #[test]
    fn 열_칸까지는_스크롤하지_않는다() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for (games, scrolls) in [(9, false), (10, true)] {
                let mut hand = many();
                hand.screen.state.data.games.truncate(games);
                hand.screen.scale = scale;
                hand.screen.redraw();
                hand.draw();
                let tabs = hand.screen.frame.tabs;
                assert_eq!(tabs.max_scroll() > 0, scrolls, "{scale} {games} {tabs:?}");
            }
        }
    }

    #[test]
    fn 편집할_때만_아이콘_순서를_바꾼다() {
        let mut hand = many();
        hand.click(Action::ToggleEditing);
        assert!(hand.screen.frame.tip(hand.at(&Action::ShowGame(id("b")))).unwrap().ends_with("끌어서 순서 바꾸기"));
        let (_, y) = hand.down(&Action::ShowGame(id("b")));
        let end = hand.screen.frame.tabs.area.right() - 3;
        hand.send(Input::Move(end, y));
        // 끝에 대고 있으면 줄이 밀리면서 가려진 자리까지 간다.
        for _ in 0..200 {
            hand.wait(16);
        }
        assert_eq!(hand.screen.strip.offset(), 406);
        assert!(!hand.screen.is_moving());
        hand.send(Input::Move(end - 20, y));
        hand.send(Input::Up(end - 20, y));
        assert_eq!(hand.screen.state.data.games.last().unwrap().id, "b");
        assert!(hand.screen.state.unsaved);

        // 편집이 아니고 다 들어가는 줄은 끌어도 그대로다.
        let mut hand = Hand::new(3);
        hand.down(&Action::ShowGame(id("a")));
        let (x, y) = hand.at(&Action::ShowGame(id("c")));
        hand.send(Input::Move(x, y));
        hand.send(Input::Up(x, y));
        assert_eq!((hand.screen.state.data.games[0].id.as_str(), hand.screen.strip.offset()), ("a", 0));
        assert_eq!(hand.screen.state.selected, "a");
    }

    #[test]
    fn 휠은_스크롤하고_시프트와_함께면_넘긴다() {
        let mut hand = Hand::new(3);
        let wheel = |delta| Input::Wheel { delta, shift: false };
        let turn = |delta| Input::Wheel { delta, shift: true };
        // 스크롤할 것이 없으면 카드, 모아보기, 접은 위젯 어디서 굴려도 옆 게임으로 넘어가지 않는다.
        for action in [Action::ShowGame(id("a")), Action::ShowToday, Action::ToggleCompact] {
            hand.screen.perform(action.clone());
            hand.wait(200);
            assert_eq!(hand.screen.frame.max_scroll(), 0);
            let before = hand.screen.state.position();
            for delta in [-120, 120] {
                hand.send(wheel(delta));
                assert!(hand.screen.state.position() == before && !hand.screen.is_moving(), "{action:?} {delta}");
                hand.wait(200);
            }
        }

        hand.screen.perform(Action::ShowGame(id("a")));
        hand.wait(200);
        hand.send(turn(-60));
        assert_eq!(hand.screen.state.selected, "a");
        hand.send(turn(-60));
        assert_eq!(hand.screen.state.selected, "b");
        // 너무 빠르게 넘기지 않는다.
        hand.send(turn(-120));
        assert_eq!(hand.screen.state.selected, "b");
        hand.wait(110);
        hand.send(turn(-1));
        assert_eq!(hand.screen.state.selected, "c");
        assert!(hand.screen.is_moving());
        hand.wait(200);
        assert!(!hand.screen.is_moving());

        // 달력은 다 보이면 휠로 달을 넘긴다.
        hand.screen.perform(Action::ToggleCalendar);
        hand.wait(200);
        assert_eq!(hand.screen.frame.max_scroll(), 0);
        let month = hand.screen.state.month;
        hand.send(wheel(-120));
        assert_eq!(hand.screen.state.month, month.plus_months(1));

        let mut hand = Hand::new(30);
        assert!(hand.screen.frame.max_scroll() > 100);
        hand.send(wheel(-120));
        assert_eq!((hand.scroll(), hand.screen.state.selected.as_str()), (60, "a"));
        hand.send(wheel(-12000));
        assert_eq!(hand.scroll(), hand.screen.frame.max_scroll());
        hand.wait(200);
        hand.send(turn(120));
        assert_eq!((hand.screen.state.data.show_today, hand.scroll()), (true, 0));
    }

    #[test]
    fn 스크롤_막대를_미리_잡아도_글자와_누르는_자리는_같다() {
        let mut hand = Hand::new(36);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for editing in [false, true] {
                hand.screen.state.set_editing(editing);
                for height in [500.0, 2400.0] {
                    let look = Look {
                        scale,
                        max_height: (height * scale) as i32,
                        pointer: Some((137, 339)),
                        ..Look::default()
                    };
                    let render = |tools: &mut Tools, look| view::widget(&hand.screen.state, &look, tools);
                    let measured = render(&mut hand.tools, look);
                    let direct = render(&mut hand.tools, Look { had_scrollbar: true, ..look });
                    assert_eq!(measured, direct);
                    let end = render(&mut hand.tools, Look { scroll: measured.max_scroll(), ..look });
                    let shorter = render(&mut hand.tools, Look { scroll: 9000, had_scrollbar: true, ..look });
                    assert_eq!(end, shorter);
                }
            }
        }
    }

    #[test]
    fn 스크롤_막대를_끈다() {
        let mut hand = Hand::new(30);
        let view = hand.screen.frame.view;
        let x = view.right() - 3;
        hand.send(Input::Move(x, view.y + 5));
        hand.send(Input::Down(x, view.y + 5));
        hand.send(Input::Move(x, view.y + 25));
        let expected = 20 * hand.screen.frame.content / view.h;
        assert!((hand.scroll() - expected).abs() <= 1);
        hand.send(Input::Move(x + 300, view.bottom() + 500));
        assert_eq!(hand.scroll(), hand.screen.frame.max_scroll());
        hand.send(Input::Up(x, view.bottom()));
        // 막대 밖을 누르면 그 자리로 간다.
        hand.send(Input::Down(x, view.y + 1));
        assert_eq!(hand.scroll(), 0);
        hand.send(Input::Up(x, view.y + 1));
        hand.send(Input::Key(Key::PageDown));
        assert_eq!(hand.scroll(), view.h.min(hand.screen.frame.max_scroll()));
    }

    #[test]
    fn 창이_할_일을_요청한다() {
        let mut hand = Hand::new(2);
        let (x, y) = hand.at(&Action::MoveWindow);
        hand.send(Input::Down(x, y));
        assert_eq!(hand.screen.requests(), [Request::MoveWindow]);
        hand.send(Input::Up(x, y));
        assert_eq!(hand.click(Action::HideWindow), [Request::HideWindow]);
        let requests = hand.click(Action::OpenGameMenu(id("a")));
        assert!(
            matches!(&requests[..], [Request::OpenMenu(Menu::Game(game), area)] if game == "a" && !area.is_empty())
        );
        let (x, y) = hand.at(&Action::Check(id("보스")));
        hand.send(Input::RightUp(x, y));
        assert_eq!(hand.screen.requests(), [Request::OpenMenu(Menu::Task(id("보스")), Area::new(x, y, 0, 0))]);
        hand.click(Action::ToggleEditing);
        for (action, title) in [
            (Action::EditTask(id("보스")), "숙제 수정"),
            (Action::AddGame, "게임 추가"),
            (Action::EditGame(id("a")), "게임 설정"),
            (Action::DeleteGame(id("a")), "게임 삭제"),
        ] {
            let requests = hand.click(action);
            assert!(matches!(&requests[..], [Request::OpenForm(form)] if form.title() == title), "{title}");
        }
        assert!(hand.screen.state.game("a").is_some());
        hand.click(Action::ToggleCalendar);
        let requests = hand.click(Action::NewEvent);
        assert!(matches!(&requests[..], [Request::OpenForm(form)] if form.title() == "이벤트 추가"));
        // 트레이 메뉴의 일도 여기를 거친다.
        hand.screen.perform(Action::SetReminder(60));
        assert!(hand.screen.state.data.reminder_minutes == 60 && hand.screen.state.unsaved);
        hand.screen.perform(Action::Quit);
        assert_eq!(hand.screen.requests(), [Request::Quit]);
    }

    #[test]
    fn 달력에서는_고른_게임을_표시하지_않는다() {
        let mut hand = Hand::new(1);
        let is_marked = |hand: &Hand| {
            let edges = hand.screen.frame.items.iter().filter_map(|item| match item.shape {
                Shape::Outline { color, .. } => Some(color),
                _ => None,
            });
            edges.filter(|color| *color == theme::accent()).count() == 1
        };
        assert!(is_marked(&hand));
        hand.click(Action::ToggleCalendar);
        assert!(!is_marked(&hand));
        // 알림에서 온 것은 달력을 닫고 그 게임을 연다.
        hand.screen.perform(Action::ShowGame(id("b")));
        hand.draw();
        assert!(is_marked(&hand) && hand.screen.state.panel() == Panel::Game);
    }

    #[test]
    fn 달력에서_아이콘을_누르면_그_게임의_일정만_본다() {
        let mut hand = Hand::new(1);
        let season = |name: &str, days: Option<(u32, u32)>| {
            let day = |day| DateTime::day(2026, 12, day);
            let mut task = task(name, TaskKind::Season, 1);
            (task.start_date, task.end_date) = (days.map(|d| day(d.0)), days.map(|d| day(d.1)));
            task
        };
        let games = &mut hand.screen.state.data.games;
        games[0].tasks.extend([
            season("가 행사", Some((20, 29))),
            season("가 끝", Some((1, 9))),
            season("가 미정", None),
        ]);
        games[1].tasks.extend([season("나 행사", Some((21, 30))), season("나 끝", Some((2, 8)))]);
        hand.screen.max_height = 1400;
        hand.click(Action::ToggleCalendar);
        let outlined = |hand: &Hand| {
            let mut edges = hand
                .screen
                .frame
                .items
                .iter()
                .filter(|item| matches!(item.shape, Shape::Outline { color, .. } if color == theme::accent()));
            (edges.next().map(|item| item.area), edges.count()).0
        };
        let seen = |hand: &Hand| -> Vec<bool> {
            ["가 행사", "가 끝", "가 미정", "나 행사", "나 끝"]
                .iter()
                .map(|name| hand.screen.frame.place(&Action::EditTask(id(name))).is_some())
                .collect()
        };
        let whole = seen(&hand);
        assert_eq!((whole, outlined(&hand)), (vec![true; 5], None));
        assert!(hand.screen.frame.place(&Action::RemoveEnded(None)).is_some());

        let icon = |name: &str| Action::FilterCalendar(id(name));
        hand.click(icon("b"));
        assert_eq!((hand.screen.state.panel(), hand.screen.state.selected.as_str()), (Panel::Calendar, "a"));
        assert_eq!(seen(&hand), [false, false, false, true, true]);
        let (edge, tab) = (outlined(&hand).unwrap(), hand.screen.frame.place(&icon("b")).unwrap());
        assert!(tab.contains((edge.x + edge.w / 2, edge.y + edge.h / 2)));
        assert!(hand.screen.frame.tip(hand.at(&icon("b"))).unwrap().ends_with("누르면 모든 게임의 일정 보기"));
        // 지우기도 보이는 게임에만 한다.
        hand.click(Action::RemoveEnded(Some(id("b"))));
        assert!(hand.screen.state.task("나 끝").is_none() && hand.screen.state.task("가 끝").is_some());
        // 다른 아이콘은 그 게임으로 바꾸고, 같은 아이콘과 오늘 탭은 모두 보이게 한다.
        hand.click(icon("a"));
        assert_eq!(seen(&hand), [true, true, true, false, false]);
        hand.click(icon("a"));
        assert_eq!((seen(&hand), outlined(&hand)), (vec![true, true, true, true, false], None));
        hand.click(icon("c"));
        assert_eq!(seen(&hand), [false; 5]);
        hand.click(Action::ShowAllEvents);
        assert!(hand.screen.state.calendar_game().is_none() && hand.screen.state.panel() == Panel::Calendar);
        // 더 풀 것이 없으면 오늘 탭은 평소처럼 모아보기를 연다.
        hand.click(Action::ShowToday);
        assert_eq!(hand.screen.state.panel(), Panel::Today);

        // 새 일정은 고른 게임에 넣고, 달력을 다시 열면 모두 보인다.
        hand.click(Action::ToggleCalendar);
        hand.click(icon("c"));
        let requests = hand.click(Action::NewEvent);
        let [Request::OpenForm(form)] = &requests[..] else { panic!("{requests:?}") };
        assert!(matches!(&**form, Form::Task(form) if form.belongs_to("c")));
        // Esc는 알림 줄부터 치우고 그다음에 모두 보이게 한다.
        hand.wait(7000);
        hand.send(Input::Key(Key::Escape));
        assert_eq!(hand.screen.state.calendar_game(), None);
        hand.click(icon("c"));
        hand.click(Action::ToggleCalendar);
        hand.click(Action::ToggleCalendar);
        assert_eq!(hand.screen.state.calendar_game(), None);
    }

    #[test]
    fn 뒤집힌_일정은_달력_아래에서_고칠_수_있다() {
        let mut hand = Hand::new(1);
        let day = Some(DateTime::day(2026, 12, 26));
        let event = |name: &str, end: &str| Task {
            start_date: day,
            end_date: day,
            end_time_override: Some(end.into()),
            ..task(name, TaskKind::Season, 1)
        };
        hand.screen.state.data.games[0].tasks.extend([event("행사", "10:00"), event("뒤집힌 행사", "04:00")]);
        hand.screen.max_height = 1400;
        hand.click(Action::ToggleCalendar);
        let seen = |hand: &Hand, name: &str| hand.screen.frame.place(&Action::EditTask(id(name))).map(|area| area.y);
        let warned = |hand: &Hand| hand.screen.frame.spots.iter().any(|spot| spot.tip.contains("시작하기 전에 끝나서"));
        let (fine, wrong) = (seen(&hand, "행사").unwrap(), seen(&hand, "뒤집힌 행사").unwrap());
        assert!(fine < wrong && warned(&hand), "달력의 일정보다 아래에 두고 까닭을 알린다");
        // 그 날을 골라도 뒤집힌 일정은 그 날의 일정에 섞이지 않는다.
        hand.click(Action::PickDay(DateTime::day(2026, 12, 26)));
        assert!(seen(&hand, "행사").is_some() && seen(&hand, "뒤집힌 행사").is_none());
        hand.click(Action::PickDay(DateTime::day(2026, 12, 26)));
        assert!(warned(&hand));
        hand.screen.state.update_task("뒤집힌 행사", |task| task.end_time_override = Some("09:00".into()));
        hand.wait(60_000);
        assert_eq!((seen(&hand, "뒤집힌 행사").is_some(), warned(&hand)), (true, false));
    }

    #[test]
    fn 실행_파일을_정한_게임만_실행_버튼이_있다() {
        let mut hand = Hand::new(1);
        let launch = Action::LaunchGame(id("a"));
        assert!(hand.screen.frame.place(&launch).is_none());
        hand.screen.state.set_launch_path("a", Some(r"C:\a.exe"));
        hand.screen.redraw();
        hand.draw();
        assert_eq!(hand.click(launch.clone()), [Request::Launch(id("a"))]);
        // 편집 중에는 게임 설정과 삭제만 둔다.
        hand.click(Action::ToggleEditing);
        assert!(hand.screen.frame.place(&launch).is_none());
    }

    #[test]
    fn 매크로를_정한_숙제만_실행_버튼이_있다() {
        let mut hand = Hand::new(1);
        let run = Action::RunTask(id("보스"));
        assert!(hand.screen.frame.place(&run).is_none());
        hand.screen.state.set_task_launch_path("보스", Some(r"C:\보스.lnk"));
        hand.screen.redraw();
        hand.draw();
        // 버튼은 매크로만 돌리고, 줄의 나머지는 그대로 체크한다.
        assert_eq!(hand.click(run.clone()), [Request::RunTask(id("보스"))]);
        assert_eq!(hand.count("보스"), 0);
        assert!(hand.click(Action::Check(id("보스"))).is_empty() && hand.count("보스") == 1);
        // 도는 동안에는 같은 자리가 중지로 바뀐다. 그 아래의 체크는 눌리지 않는다.
        let place = hand.screen.frame.place(&run);
        let stop = Action::StopTask(id("보스"));
        let number = hand.screen.state.start_macro("보스").unwrap();
        hand.screen.redraw();
        hand.draw();
        assert!(hand.screen.frame.place(&run).is_none() && hand.screen.frame.place(&stop) == place);
        assert_eq!(hand.click(stop.clone()), [Request::StopTask(id("보스"))]);
        hand.screen.state.stop_macro("보스");
        hand.screen.redraw();
        hand.draw();
        assert!(hand.screen.frame.place(&stop) == place && hand.count("보스") == 1, "멈추는 중에도 자리를 지킨다");
        hand.screen.state.macro_ended(number, End::Unknown, Report::default());
        hand.click(Action::ToggleEditing);
        assert!(hand.screen.frame.place(&run).is_none());
    }

    #[test]
    fn 게임의_매크로를_모두_돌리고_아래_줄에서_멈춘다() {
        let mut hand = Hand::new(1);
        let all = Action::RunGame(id("a"));
        assert!(hand.screen.frame.place(&all).is_none());
        for task in ["일일0", "보스"] {
            hand.screen.state.set_task_launch_path(task, Some(r"C:\매크로.lnk"));
        }
        hand.screen.redraw();
        hand.draw();
        assert_eq!(hand.click(all), [Request::RunGame(id("a"))]);
        let (before, view) = (hand.screen.frame.h, hand.screen.frame.view);
        hand.screen.state.queue_game("a");
        hand.screen.state.toast = None;
        hand.screen.state.next_macro().unwrap();
        hand.screen.redraw();
        hand.draw();
        // 본문은 그대로 두고 그 아래에 줄이 생긴다. 접거나 다른 게임을 보아도 남는다.
        assert!(hand.screen.frame.h == before + 38 && hand.screen.frame.view == view);
        let tip =
            hand.screen.frame.spots.iter().find(|spot| spot.action == Some(Action::ShowMacro)).unwrap().tip.clone();
        assert!(tip.contains("a · 일일0") && tip.contains("보스"), "{tip}");
        assert!(hand.screen.frame.place(&Action::StopTask(id("보스"))).is_some(), "차례에서 뺄 수 있다");
        hand.click(Action::ShowGame(id("b")));
        hand.click(Action::ToggleCompact);
        assert_eq!(hand.click(Action::StopMacros), [Request::StopMacros]);
        hand.click(Action::ShowMacro);
        assert!(hand.screen.state.selected == "a" && hand.screen.state.panel() == Panel::Game);
        // 실패한 알림에는 로그를 여는 버튼이 붙는다.
        hand.screen.state.say_with_log("실패".repeat(40), Some(r"C:\a.log".into()));
        hand.screen.redraw();
        hand.draw();
        let (x, y) = hand.at(&Action::HideToast);
        assert!(hand.screen.frame.tip((x, y)).unwrap().starts_with("실패실패"), "잘린 글은 설명에 모두 적는다");
        assert_eq!(hand.click(Action::OpenLog(r"C:\a.log".into())), [Request::OpenLog(r"C:\a.log".into())]);
    }

    #[test]
    fn 숫자와_이름을_적는다() {
        let mut hand = Hand::new(2);
        let count = Action::TypeCount(id("보스"));
        assert_eq!(hand.click(count.clone()), [Request::Type(count.clone())]);
        hand.screen.set_typing(Some(count));
        hand.draw();
        assert_eq!(hand.screen.typing_text(), "0");
        hand.screen.commit("");
        hand.screen.commit("7");
        assert_eq!((hand.count("보스"), hand.screen.typing_text()), (3, "3".into()));
        hand.screen.nudge(-1);
        assert_eq!(hand.count("보스"), 2);
        assert!(hand.screen.typing_area().is_some());

        hand.click(Action::ToggleEditing);
        // 편집을 시작하면 횟수 칸이 없어지므로 입력도 끝나야 한다.
        assert!(hand.screen.typing_area().is_none());
        hand.screen.set_typing(Some(Action::TypeName));
        hand.screen.typed("탐험 4회");
        hand.draw();
        assert_eq!(hand.screen.state.entry.target(), 4);
        assert_eq!(hand.click(Action::AddTyped), [Request::Type(Action::TypeName)]);
        assert_eq!((hand.screen.state.entry.name.as_str(), hand.count("보스")), ("", 2));
        hand.click(Action::StepNewTarget(1));
        hand.screen.set_typing(Some(Action::TypeNewTarget));
        assert_eq!(hand.screen.typing_text(), "2");
        hand.screen.commit("5000");
        assert_eq!(hand.screen.state.entry.target(), MAX_TARGET);
    }

    #[test]
    fn 적는_칸은_항상_보인다() {
        let mut hand = Hand::new(20);
        hand.click(Action::ToggleEditing);
        assert!(hand.screen.frame.max_scroll() > 300 && hand.scroll() == 0);
        hand.screen.set_typing(Some(Action::TypeName));
        hand.draw();
        assert!(hand.scroll() > 100);
        for i in 0..5 {
            hand.screen.typed(&format!("탐험{i}"));
            hand.screen.perform(Action::AddTyped);
            hand.draw();
            let (field, view) = (hand.screen.typing_area().unwrap(), hand.screen.frame.view);
            assert!(field.h == 30 && field.bottom() + 40 <= view.bottom() && field.y > view.y);
        }
        // 조금 스크롤하면 칸도 따라 움직이고, 가려지면 입력을 끝낸다.
        let before = hand.screen.typing_area().unwrap();
        hand.send(Input::Wheel { delta: 20, shift: false });
        assert!(hand.screen.typing_area().is_none_or(|area| area.y == before.y + 10));
        hand.send(Input::Wheel { delta: 1200, shift: false });
        assert!(hand.screen.typing_area().is_none() && hand.screen.frame.field.is_some());
    }

    #[test]
    fn 분이_바뀔_때만_다시_그린다() {
        let mut hand = Hand::new(2);
        hand.screen.advance(1000, NOW.plus(59 * SECOND));
        assert!(!hand.screen.hand.dirty);
        hand.screen.advance(2000, NOW.plus(60 * SECOND));
        assert!(hand.screen.hand.dirty);
        hand.draw();
        // 같은 자리 안에서 움직이면 다시 그리지 않는다.
        let (x, y) = hand.at(&Action::Check(id("일일0")));
        hand.send(Input::Move(x, y));
        hand.screen.handle(Input::Move(x + 1, y));
        assert!(!hand.screen.hand.dirty && hand.screen.cursor() == Cursor::Hand && hand.screen.tip().is_some());
        hand.screen.handle(Input::Leave);
        assert!(hand.screen.hand.dirty && hand.screen.cursor() == Cursor::Arrow && hand.screen.tip().is_none());
    }
}
