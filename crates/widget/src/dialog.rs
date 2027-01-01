//! 열려 있는 창(대화 상자) 하나의 조작. 마우스는 위젯과 같고, 키보드는 Tab으로 자리를 옮겨 Enter나 Space로 누른다.

use crate::action::{Action, Field, FormAction};
use crate::canvas::Area;
use crate::forms::{Form, Outcome};
use crate::input::{Cursor, Hand, Input, Key};
use crate::state::State;
use crate::ui::{Frame, Tools};
use crate::view::Look;
use std::borrow::Cow;

pub struct Dialog {
    pub form: Form,
    pub scale: f32,
    pub max_height: i32,
    frame: Frame,
    hand: Hand,
    typing: Option<Field>,
    /// 키보드로 옮겨 간 버튼. 글자를 적는 칸에 있을 때는 없다.
    focus: Option<Action>,
    /// 적고 있는 칸의 글자가 입력 말고 다른 조작으로 바뀌었다.
    renewed: bool,
}

impl Dialog {
    pub fn new(form: Form, scale: f32, max_height: i32) -> Self {
        let mut dialog = Self {
            form,
            scale,
            max_height,
            frame: Frame::default(),
            hand: Hand { dirty: true, ..Hand::default() },
            typing: None,
            focus: None,
            renewed: false,
        };
        if let Some(first) = dialog.form.first() {
            dialog.focus_on(Action::Form(first));
        }
        dialog
    }

    pub fn redraw(&mut self) {
        self.hand.dirty = true;
    }

    /// 클립보드에 넣지 못했으면 복사 버튼이 "썼어요"로 바뀌지 않게 한다.
    pub fn copy_failed(&mut self) {
        if let Form::Codes(form) = &mut self.form {
            form.copied = None;
            self.hand.dirty = true;
        }
    }

    /// 템플릿이 바뀌었으면 고르던 목록도 바꾼다. 줄의 자리가 달라지므로 누르거나 고르던 자리는 놓는다.
    pub fn renew(&mut self, state: &State) {
        if let Form::Presets(form) = &mut self.form {
            form.renew(state);
            (self.hand.press, self.focus, self.hand.dirty) = (None, None, true);
        } else if let Form::Codes(_) = &self.form {
            (self.hand.press, self.focus, self.hand.dirty) = (None, None, true);
        }
    }

    pub fn frame(&mut self, state: &State, tools: &mut Tools) -> &Frame {
        if std::mem::take(&mut self.hand.dirty) {
            let typing = self.typing.map(|field| Action::Form(FormAction::Type(field)));
            let look = Look {
                scale: self.scale,
                max_height: self.max_height,
                pointer: self.hand.shown(),
                scroll: self.hand.scroll,
                typing: typing.as_ref(),
                focus: self.focus.as_ref(),
                ..Look::default()
            };
            self.frame = self.form.draw(state, &look, tools);
            self.hand.scroll = self.hand.scroll.clamp(0, self.frame.max_scroll());
        }
        &self.frame
    }

    pub fn cursor(&self) -> Cursor {
        self.hand.cursor(&self.frame)
    }

    pub fn tip(&self) -> Option<Cow<'static, str>> {
        self.hand.pointer.filter(|_| self.hand.press.is_none()).and_then(|at| self.frame.tip(at))
    }

    pub fn next_due(&self) -> Option<u64> {
        self.hand.next_repeat()
    }

    /// 버튼을 누르고 있으면 되풀이한다.
    pub fn advance(&mut self, state: &mut State) {
        if let Some(action) = self.hand.repeated(state.tick) {
            self.perform(action, state);
        }
    }

    // ───── 글자 입력 ─────

    /// 적고 있는 칸과 그 자리. 고른 주기에 없는 칸이 됐으면 None.
    pub fn typing(&self) -> Option<(Field, Area)> {
        self.typing.zip(self.frame.field)
    }

    pub fn typed(&mut self, text: String) {
        if let Some(field) = self.typing
            && self.form.text(field) != text
        {
            self.form.set_text(field, text);
            self.hand.dirty = true;
        }
    }

    /// 입력 칸의 글자를 새로 채워야 하는지. 한 번만 알려 준다.
    pub fn take_renewed(&mut self) -> bool {
        std::mem::take(&mut self.renewed)
    }

    fn typing_text(&self) -> Option<String> {
        self.typing.map(|field| self.form.text(field))
    }

    // ───── 조작 ─────

    pub fn handle(&mut self, input: Input, state: &mut State) -> Outcome {
        let action = match input {
            Input::Move(x, y) => {
                self.hand.moved(&self.frame, Some((x, y)));
                None
            }
            Input::Leave => {
                self.hand.moved(&self.frame, None);
                None
            }
            Input::Down(x, y) => {
                self.focus = None;
                self.hand.pressed(&self.frame, (x, y), state.tick)
            }
            Input::Up(x, y) => self.hand.released(Some((x, y))),
            Input::Lost => self.hand.released(None),
            Input::Wheel { delta, .. } => {
                self.hand.wheeled(&self.frame, delta, self.scale);
                None
            }
            Input::RightUp(..) => None,
            Input::Key(key) => self.key(key, state),
        };
        action.map_or(Outcome::Stay, |action| self.perform(action, state))
    }

    /// 키로 누른 것을 돌려준다.
    fn key(&mut self, key: Key, state: &State) -> Option<Action> {
        let view = self.frame.view.h;
        match key {
            Key::Escape => return Some(Action::Form(FormAction::Cancel)),
            Key::Enter => return self.focus.clone().or(Some(Action::Form(FormAction::Submit))),
            Key::Space => return self.focus.clone(),
            Key::Tab(by) => self.step(by),
            Key::Up | Key::Down if self.typing.is_some() => {
                let (before, by) = (self.typing_text(), if key == Key::Up { 1 } else { -1 });
                if self.typing.is_some_and(|field| self.form.nudge(field, by, state.now)) {
                    self.renewed |= self.typing_text() != before;
                    self.hand.dirty = true;
                }
            }
            Key::Left | Key::Up => self.step(-1),
            Key::Right | Key::Down => self.step(1),
            Key::PageUp => self.hand.scroll_to(&self.frame, self.hand.scroll - view),
            Key::PageDown => self.hand.scroll_to(&self.frame, self.hand.scroll + view),
            Key::Undo => {}
        }
        None
    }

    fn perform(&mut self, action: Action, state: &mut State) -> Outcome {
        self.hand.dirty = true;
        let Action::Form(action) = action else { return Outcome::Stay };
        if let FormAction::Type(field) = action {
            self.focus_on(Action::Form(FormAction::Type(field)));
            return Outcome::Stay;
        }
        let before = self.typing_text();
        let outcome = self.form.act(&action, state);
        self.renewed |= self.typing_text() != before;
        if let Outcome::Focus(field) = outcome {
            self.focus_on(Action::Form(FormAction::Type(field)));
        }
        outcome
    }

    fn focus_on(&mut self, action: Action) {
        self.hand.dirty = true;
        (self.typing, self.focus) = match action {
            Action::Form(FormAction::Type(field)) => (Some(field), None),
            action => (None, Some(action)),
        };
    }

    /// 화면에 놓인 순서대로 다음(1)이나 이전(-1) 자리로 간다.
    fn step(&mut self, by: i32) {
        let now = self.typing.map(|field| Action::Form(FormAction::Type(field))).or_else(|| self.focus.clone());
        // 횟수의 −, + 는 숫자 칸에서 위아래 키로 대신한다.
        let skip = |a: &Action| matches!(a, Action::Scroll | Action::Form(FormAction::StepTarget(_)));
        let stops: Vec<_> = self.frame.spots.iter().filter_map(|s| s.action.as_ref()).filter(|a| !skip(a)).collect();
        let count = stops.len() as i32;
        if count == 0 {
            return;
        }
        let now = stops.iter().position(|action| Some(*action) == now.as_ref());
        let next = now.map_or(if by > 0 { 0 } else { count - 1 }, |now| (now as i32 + by).rem_euclid(count));
        let next = stops[next as usize].clone();
        self.reveal(&next);
        self.focus_on(next);
    }

    /// 스크롤로 가려진 자리에 닿으면 앞뒤로 조금 더 보이게 스크롤한다.
    fn reveal(&mut self, action: &Action) {
        const LISTED: fn(&FormAction) -> bool = |action| {
            use FormAction::{CopyCode, OpenCode, OpenPreset, ToggleCode, TogglePreset, TogglePresetTask};
            matches!(
                action,
                TogglePreset(_) | OpenPreset(_) | TogglePresetTask(..) | ToggleCode(..) | CopyCode(..) | OpenCode(..)
            )
        };
        if !matches!(action, Action::Form(action) if LISTED(action)) {
            return;
        }
        let Some(spot) = self.frame.spots.iter().find(|s| s.action.as_ref() == Some(action)) else { return };
        let (view, now, more) = (self.frame.view, self.hand.scroll, (40.0 * self.scale) as i32);
        let (above, below) = (now + spot.whole.y - more - view.y, now + spot.whole.bottom() + more - view.bottom());
        let scroll = if below > now { below } else { now.min(above) };
        self.hand.scroll_to(&self.frame, scroll);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::forms::{PresetForm, RemoveForm, StaminaForm, TaskForm};
    use crate::ui::tests::tools;
    use dobongque_core::presets::PRESETS;
    use dobongque_core::stamina::Stamina;
    use dobongque_core::{AppData, DateTime, Game, Task, TaskKind};

    fn state() -> State {
        let task = Task { id: "t".into(), name: "보스".into(), kind: TaskKind::Weekly, target: 3, ..Task::default() };
        let game = Game { id: "g".into(), name: "게임".into(), tasks: vec![task], ..Game::default() };
        State::new(AppData { games: vec![game], ..AppData::default() }, DateTime::day(2026, 12, 24))
    }

    struct Desk {
        state: State,
        tools: Tools,
        dialog: Dialog,
    }

    impl Desk {
        fn new(form: impl FnOnce(&State) -> Form) -> Self {
            let state = state();
            let mut desk = Self { dialog: Dialog::new(form(&state), 1.0, 500), state, tools: tools() };
            desk.draw();
            desk
        }

        fn draw(&mut self) -> &Frame {
            self.dialog.frame(&self.state, &mut self.tools)
        }

        fn send(&mut self, input: Input) -> Outcome {
            let outcome = self.dialog.handle(input, &mut self.state);
            self.draw();
            outcome
        }

        fn press(&mut self, key: Key) -> Outcome {
            self.send(Input::Key(key))
        }

        fn click(&mut self, action: FormAction) -> Outcome {
            let area = self.dialog.frame.place(&Action::Form(action)).unwrap();
            let (x, y) = (area.x + 3, area.y + 3);
            self.send(Input::Move(x, y));
            self.send(Input::Down(x, y));
            self.send(Input::Up(x, y))
        }

        fn typing(&self) -> Option<Field> {
            self.dialog.typing().map(|(field, _)| field)
        }

        fn text(&self, field: Field) -> String {
            self.dialog.form.text(field)
        }
    }

    #[test]
    fn 탭으로_자리를_옮기고_키로_누른다() {
        let mut desk = Desk::new(|_| Form::Task(TaskForm::add("g")));
        assert_eq!(desk.typing(), Some(Field::Name));
        desk.dialog.typed("던전 3회".into());
        desk.press(Key::Tab(1));
        // 주기 다섯 개를 지나 횟수로 간다.
        assert_eq!((desk.typing(), desk.dialog.focus.is_some()), (None, true));
        desk.press(Key::Right);
        desk.press(Key::Space);
        for _ in 0..4 {
            desk.press(Key::Tab(1));
        }
        assert_eq!((desk.typing(), desk.text(Field::Target)), (Some(Field::Target), "3".into()));
        desk.press(Key::Up);
        assert!(desk.dialog.take_renewed() && !desk.dialog.take_renewed() && desk.text(Field::Target) == "4");
        // Space는 글자를 적는 칸에서는 아무것도 누르지 않는다.
        assert_eq!(desk.press(Key::Space), Outcome::Stay);
        assert_eq!(desk.press(Key::Enter), Outcome::Close);
        let task = &desk.state.game("g").unwrap().tasks[1];
        assert_eq!((task.name.as_str(), task.kind, task.target), ("던전 3회", TaskKind::Weekly, 4));

        desk.dialog.typed(" ".into());
        for _ in 0..3 {
            desk.press(Key::Tab(-1));
        }
        assert_eq!(desk.dialog.focus, Some(Action::Form(FormAction::Kind(TaskKind::Biweekly))));
        assert_eq!(desk.press(Key::Escape), Outcome::Close);
    }

    #[test]
    fn 없어진_칸은_더_적지_않는다() {
        let mut desk = Desk::new(|state| Form::Task(TaskForm::edit(state, "t").unwrap()));
        desk.click(FormAction::Kind(TaskKind::Season));
        // 주기를 바꿔도 적던 칸이 있으면 이어서 적는다.
        assert_eq!(desk.typing(), Some(Field::Name));
        desk.click(FormAction::Type(Field::End));
        assert_eq!(desk.typing(), Some(Field::End));
        desk.dialog.take_renewed();
        desk.click(FormAction::EndAfterWeeks(1));
        assert!(desk.dialog.take_renewed() && desk.text(Field::End) == "2026-12-31");
        desk.press(Key::Down);
        assert_eq!(desk.text(Field::End), "2026-12-30");
        desk.click(FormAction::Kind(TaskKind::Daily));
        assert_eq!(desk.typing(), None);
        // 잘못 적은 칸으로 돌아간다.
        desk.click(FormAction::Type(Field::Time));
        desk.dialog.typed("25시".into());
        desk.press(Key::Tab(1));
        assert_eq!(desk.click(FormAction::Submit), Outcome::Focus(Field::Time));
        assert_eq!(desk.typing(), Some(Field::Time));
    }

    #[test]
    fn 요일은_누르고_날짜는_적는다() {
        use dobongque_core::Weekday;
        let mut desk = Desk::new(|state| Form::Task(TaskForm::edit(state, "t").unwrap()));
        let places = |desk: &Desk, action| desk.dialog.frame.place(&Action::Form(action)).is_some();
        assert!(!places(&desk, FormAction::Type(Field::Day)));
        desk.click(FormAction::TaskWeekday(Some(Weekday::Sunday)));
        desk.click(FormAction::TaskWeekday(None));
        desk.click(FormAction::TaskWeekday(Some(Weekday::Friday)));
        desk.click(FormAction::Kind(TaskKind::Monthly));
        assert!(!places(&desk, FormAction::TaskWeekday(None)));
        desk.click(FormAction::Type(Field::Day));
        desk.press(Key::Up);
        assert!(desk.dialog.take_renewed() && desk.text(Field::Day) == "2");
        desk.dialog.typed("40".into());
        assert_eq!(desk.press(Key::Enter), Outcome::Focus(Field::Day));
        desk.dialog.typed("15".into());
        assert_eq!(desk.press(Key::Enter), Outcome::Close);
        let task = &desk.state.game("g").unwrap().tasks[0];
        assert_eq!((task.kind, task.reset_day, task.reset_weekday), (TaskKind::Monthly, Some(15), None));
    }

    #[test]
    fn 행동력_버튼을_누르면_적던_칸이_바뀐다() {
        let mut desk = Desk::new(|state| {
            let mut state = State::new(state.data.clone(), state.now);
            state.set_stamina("g", Some(Stamina { count: 132, max: 240, seconds: 360, at: state.now }));
            Form::Stamina(StaminaForm::new(&state, "g").unwrap())
        });
        // 지금 값의 칸에 커서를 둔 채 눌러도 입력 칸의 글자가 새로 채워진다.
        assert_eq!((desk.typing(), desk.dialog.take_renewed()), (Some(Field::Count), false));
        desk.click(FormAction::Spend(40));
        assert!(desk.dialog.take_renewed() && desk.text(Field::Count) == "92");
        assert_eq!(desk.typing(), Some(Field::Count));
        desk.press(Key::Down);
        desk.click(FormAction::Spend(10));
        assert_eq!(desk.text(Field::Count), "81");
        // 비워 두고 빼면 다른 칸에 있던 커서가 지금 값으로 간다.
        desk.dialog.typed(String::new());
        desk.click(FormAction::Type(Field::Max));
        assert_eq!(desk.click(FormAction::Spend(20)), Outcome::Focus(Field::Count));
        assert_eq!(desk.typing(), Some(Field::Count));
        assert_eq!(desk.press(Key::Enter), Outcome::Focus(Field::Count));
        desk.click(FormAction::FillUp);
        assert_eq!(desk.press(Key::Enter), Outcome::Close);
        assert_eq!(desk.state.game("g").unwrap().stamina.as_ref().unwrap().count, 240);
    }

    #[test]
    fn 누르고_있으면_횟수가_이어서_바뀐다() {
        let mut desk = Desk::new(|state| Form::Task(TaskForm::edit(state, "t").unwrap()));
        let area = desk.dialog.frame.place(&Action::Form(FormAction::StepTarget(1))).unwrap();
        let at = (area.x + 5, area.y + 5);
        desk.send(Input::Move(at.0, at.1));
        desk.send(Input::Down(at.0, at.1));
        assert_eq!((desk.text(Field::Target), desk.dialog.next_due()), ("4".into(), Some(400)));
        desk.state.tick = 400;
        desk.dialog.advance(&mut desk.state);
        assert_eq!((desk.text(Field::Target), desk.dialog.next_due()), ("5".into(), Some(490)));
        assert_eq!(desk.send(Input::Up(at.0, at.1)), Outcome::Stay);
        assert_eq!((desk.text(Field::Target), desk.dialog.next_due()), ("5".into(), None));
    }

    #[test]
    fn 긴_목록은_스크롤하고_키로도_따라간다() {
        let mut desk = Desk::new(|state| Form::Presets(PresetForm::new(state)));
        desk.dialog.max_height = 220;
        desk.dialog.hand.dirty = true;
        desk.draw();
        let max = desk.dialog.frame.max_scroll();
        assert!(max > 0);
        desk.send(Input::Wheel { delta: -120, shift: false });
        assert_eq!(desk.dialog.hand.scroll, 60);
        desk.press(Key::PageDown);
        assert_eq!(desk.dialog.hand.scroll, max);
        desk.press(Key::PageUp);
        for index in 0..PRESETS.len() {
            let preset = Action::Form(FormAction::TogglePreset(index));
            for _ in 0..3 {
                if desk.dialog.focus != Some(preset.clone()) {
                    desk.press(Key::Down);
                }
            }
            let area = desk.dialog.frame.place(&preset).unwrap();
            assert!(desk.dialog.focus == Some(preset) && area.h > 30, "{index}: {area:?}");
        }
        desk.press(Key::Space);
        assert_eq!(desk.click(FormAction::Submit), Outcome::Close);
        assert_eq!(desk.state.data.games.len(), 2);
    }

    #[test]
    fn 게임_삭제는_취소가_먼저다() {
        let mut desk = Desk::new(|state| Form::Remove(RemoveForm::new(state, "g").unwrap()));
        assert_eq!(desk.press(Key::Enter), Outcome::Close);
        assert!(desk.state.game("g").is_some());
        desk.press(Key::Tab(1));
        assert_eq!(desk.press(Key::Enter), Outcome::Close);
        assert!(desk.state.game("g").is_none());
    }
}
