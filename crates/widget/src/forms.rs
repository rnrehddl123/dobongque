//! 숙제, 게임, 프리셋, 게임 삭제, 서버 창. 적은 것을 읽고 검사해 `State`에 반영한다.
//!
//! 창을 열어 둔 사이 동기화로 목록이 바뀔 수 있다. 그래서 게임과 숙제는 ID로만 기억하고 저장할 때 다시 찾는다.

use crate::action::{Action, Field, FormAction, Id};
use crate::calendar::{read_day, write_day};
use crate::canvas::{Area, Color};
use crate::info::{long_day, moment, stamina_full, weekday_name};
use crate::state::{State, SyncState};
use crate::text::Font;
use crate::theme;
use crate::ui::{Align, Frame, STEPPER_HEIGHT, Stepper, Style, Tools, Ui};
use crate::view::Look;
use dobongque_core::address::{self, Address};
use dobongque_core::clock;
use dobongque_core::codes::{RedeemCode, how_to_enter, is_used, redeem_url, sources};
use dobongque_core::input::{MAX_TARGET, split_target};
use dobongque_core::model::CUTOFF;
use dobongque_core::note::{self, MAX_NOTE};
use dobongque_core::ops::{check_event, check_events};
use dobongque_core::presets::{self, GamePreset};
use dobongque_core::stamina::{self, Stamina, format_pace, parse_pace};
use dobongque_core::templates::Templates;
use dobongque_core::time::{DAY, format_remaining, format_time, parse_time};
use dobongque_core::{DateTime, Game, Task, TaskKind, Weekday};
use std::sync::Arc;

fn gone() -> &'static str {
    tr!(
        "창을 연 사이 다른 곳에서 삭제되어 저장하지 못했어요",
        "Couldn't save because it was deleted elsewhere while this was open"
    )
}

fn reversed() -> &'static str {
    tr!(
        "종료일이 시작일과 같으면 종료 시각을 시작 시각보다 늦게 입력하세요.",
        "If it starts and ends on the same day, the end time must be later than the start time."
    )
}

/// 창을 연 사이 같은 항목이 다른 기기에서도 바뀌었을 때의 안내.
fn clashed() -> String {
    tr!(
        "다른 기기에서 바꾼 항목이 있어요. 그대로 덮어쓰려면 저장을 한 번 더 누르세요.",
        "Some fields were updated on another device. Click Save again to overwrite them."
    )
    .into()
}

/// 창에서 바꾼 항목만 지금 값에 얹는다. 창을 연 뒤에 다른 곳에서도 바꿨고 값이 서로 다르면 true.
///
/// `opened`는 창을 열 때의 값, `plain`은 아무것도 고치지 않고 저장했을 때의 값이다. 시각을 고쳐 적거나 노트의 영상 주소를
/// 제 칸으로 옮기는 것처럼 저장하면서 저절로 바뀌는 것은 사용자가 바꾼 것이 아니다.
fn overlay<T: PartialEq>(opened: &T, plain: &T, mine: T, now: &mut T) -> bool {
    let (touched, moved) = (mine != *plain, now != opened);
    let clash = touched && moved && mine != *now;
    if touched || !moved {
        *now = mine;
    }
    clash
}

/// 여러 항목에 차례로 `overlay`를 부른다. 하나라도 겹쳤으면 true.
macro_rules! overlay_all {
    ($opened:expr, $plain:expr, $mine:expr, $now:expr, [$($field:ident),* $(,)?]) => {
        [$(overlay(&$opened.$field, &$plain.$field, $mine.$field, &mut $now.$field)),*].contains(&true)
    };
}

/// 창을 열 때의 값과 그때의 창. 저장할 때 사용자가 바꾼 것을 가려낸다.
#[derive(Clone, Debug, PartialEq)]
struct Opened<T, F> {
    value: T,
    form: Box<F>,
}

/// 덮어쓸지 물었을 때의 (현재 설정, 현재 실행 파일, 저장할 설정, 저장할 실행 파일).
type Clash<T> = (T, Option<String>, T, Option<String>);

/// 조작한 뒤에 창이 할 일.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Stay,
    /// 잘못 적은 칸으로 커서를 옮긴다.
    Focus(Field),
    Close,
    /// 프리셋 대신 직접 입력하는 창으로 바꾼다.
    Replace(Box<Form>),
    OpenUrl(String),
    /// 글자를 클립보드에 넣는다.
    Copy(String),
    /// 리딤코드를 복사하고 코드를 넣는 페이지를 연다.
    Exchange {
        code: String,
        url: String,
    },
    /// 아이콘으로 쓸 그림 파일을 고르게 한다.
    PickIcon,
    /// 게임을 실행하거나 숙제를 대신 할 파일을 고르게 한다.
    PickLaunch,
    Connect {
        url: String,
        user: String,
        password: String,
    },
    Disconnect,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Form {
    Task(TaskForm),
    Game(GameForm),
    Presets(PresetForm),
    Remove(RemoveForm),
    Server(ServerForm),
    Codes(CodesForm),
    Stamina(StaminaForm),
}

impl Field {
    /// 적을 수 있는 글자 수.
    pub fn limit(self) -> usize {
        match self {
            Self::Name => 60,
            Self::Target | Self::Cutoff => 3,
            Self::Day => 2,
            Self::Count | Self::Max | Self::Goal => 4,
            Self::Pace => 7,
            Self::Start | Self::End | Self::Anchor | Self::Return => 14,
            Self::Time | Self::EndTime | Self::Monthly => 5,
            Self::User => 32,
            Self::Note => MAX_NOTE,
            Self::Url | Self::Video | Self::Server | Self::Password => 2000,
        }
    }

    /// 숫자만 적는 칸인지.
    pub fn is_number(self) -> bool {
        matches!(self, Self::Target | Self::Day | Self::Cutoff | Self::Count | Self::Max | Self::Goal)
    }
}

impl Form {
    pub fn title(&self) -> &'static str {
        match self {
            Self::Task(form) if form.id.is_some() => tr!("숙제 수정", "Edit task"),
            Self::Task(form) if form.event => tr!("이벤트 추가", "Add event"),
            Self::Task(_) => tr!("숙제 추가", "Add task"),
            Self::Game(form) if form.id.is_some() => tr!("게임 설정", "Game settings"),
            Self::Presets(form) if form.only.is_some() => tr!("숙제 추가", "Add task"),
            Self::Game(_) | Self::Presets(_) => tr!("게임 추가", "Add game"),
            Self::Remove(_) => tr!("게임 삭제", "Delete game"),
            Self::Server(_) => tr!("서버 연결", "Server connection"),
            Self::Codes(_) => tr!("리딤코드", "Redeem codes"),
            Self::Stamina(form) => form.label,
        }
    }

    /// 창을 열면 커서가 놓이는 칸이나 버튼.
    pub fn first(&self) -> Option<FormAction> {
        Some(match self {
            Self::Task(_) | Self::Game(_) => FormAction::Type(Field::Name),
            Self::Presets(_) | Self::Codes(_) => return None,
            Self::Stamina(_) => FormAction::Type(Field::Count),
            // 되돌릴 수 없는 일이라 Enter를 잘못 눌러도 지우지 않는다.
            Self::Remove(_) => FormAction::Cancel,
            Self::Server(form) if form.url.is_empty() => FormAction::Type(Field::Server),
            Self::Server(form) if form.user.is_empty() => FormAction::Type(Field::User),
            Self::Server(_) => FormAction::Type(Field::Password),
        })
    }

    pub fn text(&self, field: Field) -> String {
        if let (Self::Task(form), Field::Target) = (self, field) {
            return form.target.to_string();
        }
        self.slot(field).cloned().unwrap_or_default()
    }

    fn slot(&self, field: Field) -> Option<&String> {
        Some(match (self, field) {
            (Self::Task(form), Field::Name) => &form.name,
            (Self::Task(form), Field::Start) => &form.start,
            (Self::Task(form), Field::End) => &form.end,
            (Self::Task(form), Field::Anchor) => &form.anchor,
            (Self::Task(form), Field::Day) => &form.day,
            (Self::Task(form), Field::Time) => &form.time,
            (Self::Task(form), Field::EndTime) => &form.end_time,
            (Self::Task(form), Field::Cutoff) => &form.cutoff,
            (Self::Task(form), Field::Url) => &form.url,
            (Self::Task(form), Field::Video) => &form.video,
            (Self::Task(form), Field::Note) => &form.note,
            (Self::Game(form), Field::Name) => &form.name,
            (Self::Game(form), Field::Time) => &form.time,
            (Self::Game(form), Field::Monthly) => &form.monthly,
            (Self::Game(form), Field::Anchor) => &form.anchor,
            (Self::Game(form), Field::Return) => &form.until,
            (Self::Server(form), Field::Server) => &form.url,
            (Self::Server(form), Field::User) => &form.user,
            (Self::Server(form), Field::Password) => &form.password,
            (Self::Stamina(form), Field::Count) => &form.count,
            (Self::Stamina(form), Field::Max) => &form.max,
            (Self::Stamina(form), Field::Pace) => &form.pace,
            (Self::Stamina(form), Field::Goal) => &form.goal,
            _ => return None,
        })
    }

    /// 비어 있는 칸에 흐리게 보이는 안내.
    pub fn hint(&self, field: Field, state: &State) -> String {
        match self {
            Self::Task(form) => form.hint(field, state.game(&form.game)),
            Self::Game(form) => form.hint(field),
            Self::Server(_) => ServerForm::hint(field).into(),
            Self::Stamina(_) => StaminaForm::hint(field).into(),
            Self::Presets(_) | Self::Remove(_) | Self::Codes(_) => String::new(),
        }
    }

    /// 칸에 글자를 적을 때마다 부른다.
    pub fn set_text(&mut self, field: Field, text: String) {
        match (&mut *self, field) {
            (Self::Task(form), Field::Name) => form.set_name(text),
            (Self::Task(form), Field::Start) => form.start = text,
            (Self::Task(form), Field::End) => form.end = text,
            (Self::Task(form), Field::Anchor) => form.anchor = text,
            (Self::Task(form), Field::Day) => form.day = text,
            (Self::Task(form), Field::Time) => form.time = text,
            (Self::Task(form), Field::EndTime) => form.end_time = text,
            (Self::Task(form), Field::Cutoff) => form.cutoff = text,
            (Self::Task(form), Field::Url) => form.url = text,
            (Self::Task(form), Field::Video) => form.video = text,
            (Self::Task(form), Field::Note) => form.note = text,
            // 지우고 다시 적는 동안의 빈 칸은 바꾸지 않은 것으로 본다.
            (Self::Task(form), Field::Target) => {
                if let Ok(target) = text.parse() {
                    form.set_target(target);
                }
            }
            (Self::Game(form), Field::Name) => form.name = text,
            (Self::Game(form), Field::Time) => form.time = text,
            (Self::Game(form), Field::Monthly) => form.monthly = text,
            (Self::Game(form), Field::Anchor) => form.anchor = text,
            (Self::Game(form), Field::Return) => form.until = text,
            (Self::Server(form), Field::Server) => form.url = text,
            (Self::Server(form), Field::User) => form.user = text,
            (Self::Server(form), Field::Password) => form.password = text,
            (Self::Stamina(form), Field::Count) => form.count = text,
            (Self::Stamina(form), Field::Max) => form.max = text,
            (Self::Stamina(form), Field::Pace) => form.pace = text,
            (Self::Stamina(form), Field::Goal) => form.goal = text,
            _ => {}
        }
    }

    /// 위아래 키: 날짜는 하루씩, 횟수는 하나씩. 바꿨으면 true.
    pub fn nudge(&mut self, field: Field, by: i32, now: DateTime) -> bool {
        match self {
            Self::Task(form) => form.nudge(field, by, now),
            Self::Game(form) => form.nudge(field, by, now),
            Self::Stamina(form) => form.nudge(field, by),
            _ => false,
        }
    }

    pub fn act(&mut self, action: &FormAction, state: &mut State) -> Outcome {
        if *action == FormAction::Cancel {
            return Outcome::Close;
        }
        match self {
            Self::Task(form) => form.act(action, state),
            Self::Game(form) => form.act(action, state),
            Self::Presets(form) => form.act(action, state),
            Self::Remove(form) => form.act(action, state),
            Self::Server(form) => form.act(action),
            Self::Codes(form) => form.act(action, state),
            Self::Stamina(form) => form.act(action, state),
        }
    }

    pub fn draw(&self, state: &State, look: &Look, tools: &mut Tools) -> Frame {
        let mut ui = Ui::new(tools, look.scale, look.pointer, look.typing);
        ui.focus = look.focus;
        let width = match self {
            Self::Task(_) => 358.0,
            Self::Game(_) | Self::Remove(_) => 326.0,
            Self::Presets(_) | Self::Codes(_) => 386.0,
            Self::Stamina(_) => 346.0,
            Self::Server(_) => 366.0,
        };
        let (w, pad) = (ui.px(width), ui.px(16.0));
        let mut sheet = Sheet { ui, x: pad, y: pad, w: w - 2 * pad };
        let (view, content) = match self {
            Self::Task(form) => form.draw(state, &mut sheet),
            Self::Game(form) => form.draw(&mut sheet),
            Self::Presets(form) => form.draw(look, &mut sheet),
            Self::Remove(form) => form.draw(&mut sheet),
            Self::Server(form) => form.draw(state, &mut sheet),
            Self::Codes(form) => form.draw(state, look, &mut sheet),
            Self::Stamina(form) => form.draw(state, &mut sheet),
        };
        let Sheet { ui: Ui { items, spots, field, .. }, y, .. } = sheet;
        Frame { w, h: y + pad, items, spots, view, content, field, ..Frame::default() }
    }
}

fn form(action: FormAction) -> Action {
    Action::Form(action)
}

fn typed(field: Field) -> Action {
    form(FormAction::Type(field))
}

/// 스크롤할 것이 없는 창.
const STILL: (Area, i32) = (Area::new(0, 0, 0, 0), 0);

/// 창의 내용을 위에서 아래로 쌓는다.
struct Sheet<'a> {
    ui: Ui<'a>,
    x: i32,
    y: i32,
    w: i32,
}

impl Sheet<'_> {
    fn gap(&mut self, dip: f32) {
        self.y += self.ui.px(dip);
    }

    /// 다음 한 줄의 자리.
    fn take(&mut self, h: i32) -> Area {
        let area = Area::new(self.x, self.y, self.w, h);
        self.y += h;
        area
    }

    fn row(&mut self, dip: f32) -> Area {
        let h = self.ui.px(dip);
        self.take(h)
    }

    fn label(&mut self, text: &str) {
        let line = self.ui.line(13.0);
        let area = self.take(line);
        self.ui.text(area, Align::Left, text, Font::new(13.0), theme::sub());
        self.gap(5.0);
    }

    fn note(&mut self, text: &str, size: f32, color: Color) {
        self.y += self.ui.paragraph(self.x, self.y, self.w, text, Font::new(size), color);
    }

    fn field(&mut self, field: Field, text: &str, hint: &str) {
        let area = self.row(32.0);
        self.ui.field(area, text, hint, typed(field));
    }

    /// 이름, 주소를 적는 칸, 그 주소를 여는 버튼을 한 줄에 둔다.
    fn address(&mut self, label: &str, (field, text, hint): (Field, &str, &str), open: FormAction) {
        let row = self.row(32.0);
        let used = self.ui.text(row, Align::Left, label, Font::new(13.0), theme::sub()) + self.ui.px(10.0);
        let button = Area { x: row.right() - row.h, w: row.h, ..row };
        let area = Area { x: row.x + used, w: row.w - used - row.h - self.ui.px(4.0), ..row };
        self.ui.field(area, text, hint, typed(field));
        self.ui.icon_button(
            button,
            ("\u{E8A7}", 12.0),
            theme::sub(),
            form(open),
            tr!("브라우저에서 열기", "Open in browser"),
        );
    }

    /// 체크박스와 글자 한 줄. 줄 전체를 누를 수 있다.
    fn check(&mut self, on: bool, text: &str, action: FormAction) {
        let row = self.row(28.0);
        let row = Area { x: row.x - self.ui.px(6.0), w: row.w + self.ui.px(6.0), ..row };
        if self.ui.hot(row) {
            self.ui.fill(row, 7.0, theme::hover());
        }
        let side = self.ui.px(17.0);
        let boxed = Area { x: row.x + self.ui.px(6.0), w: side, ..row }.center(side, side);
        self.ui.check_box(boxed.x, boxed.y, on, 0.0);
        let x = boxed.right() + self.ui.px(9.0);
        self.ui.text(Area { x, w: row.right() - x, ..row }, Align::Left, text, Font::new(13.0), theme::text());
        self.ui.spot(row, form(action), "");
    }

    /// 창 아래의 버튼: 왼쪽 끝에 하나, 오른쪽 끝에 닫기와 확인.
    fn buttons(&mut self, first: Option<(&str, Style, FormAction)>, close: &str, (submit, look): (&str, Style)) {
        self.gap(16.0);
        let row = self.row(31.3);
        if let Some((label, style, action)) = first {
            let w = self.ui.button_width(label, 13.0, style, 14.0);
            self.ui.button(Area { w, ..row }, (label, 13.0), style, form(action), "");
        }
        let accept = self.ui.button_width(submit, 13.0, look, 14.0);
        let cancel = self.ui.button_width(close, 13.0, Style::Plain, 14.0);
        let x = row.right() - accept;
        let left = Area { x: x - self.ui.px(6.0) - cancel, w: cancel, ..row };
        self.ui.button(left, (close, 13.0), Style::Plain, form(FormAction::Cancel), "");
        self.ui.button(Area { x, w: accept, ..row }, (submit, 13.0), look, form(FormAction::Submit), "");
    }

    fn error(&mut self, error: Option<&str>) {
        if let Some(error) = error {
            self.gap(10.0);
            self.note(error, 13.0, theme::error());
        }
    }

    /// 길면 스크롤되는 목록. 아래에 `foot`만큼 남긴다. 보이는 자리와 내용의 높이를 돌려준다.
    fn list(&mut self, look: &Look, foot: i32, draw: impl Fn(&mut Self)) -> (Area, i32) {
        let (first, top, whole) = (self.ui.mark(), self.y, self.w);
        let room = (look.max_height - top - foot).max(self.ui.px(80.0));
        let view = Area::new(self.x - self.ui.px(6.0), top, whole + 2 * self.ui.px(6.0), room);
        draw(self);
        let mut content = self.y - top;
        let bar = self.ui.px(6.0);
        if content > room {
            // 스크롤 막대 자리만큼 좁혀 다시 놓는다.
            let measure = |sheet: &mut Self, scroll: i32| {
                sheet.ui.rewind(first);
                (sheet.y, sheet.w) = (top, whole - bar - sheet.ui.px(4.0));
                sheet.ui.pointer = look.pointer.filter(|at| view.contains(*at)).map(|(x, y)| (x, y + scroll));
                draw(sheet);
                sheet.ui.pointer = look.pointer;
                sheet.y - top
            };
            content = measure(self, 0);
            let scroll = look.scroll.clamp(0, (content - room).max(0));
            measure(self, scroll);
            self.ui.shift(first, (0, -scroll), view);
            let thumb = room * room / content;
            let y = top + scroll * (room - thumb) / (content - room).max(1);
            let x = self.x + whole - bar;
            self.ui.fill(Area::new(x, y, bar, thumb), 3.0, theme::scroll());
            self.ui.spot(Area::new(x - self.ui.px(4.0), top, self.ui.px(10.0), room), Action::Scroll, "");
        }
        (self.y, self.w) = (top + content.min(room), whole);
        (Area { h: content.min(room), ..view }, content)
    }

    /// `row`에 고른 실행 파일의 이름과 바꾸는 버튼을 놓는다. 전체 경로는 설명으로 보인다.
    fn program(&mut self, row: Area, path: Option<&str>, (pick, clear): (&'static str, &'static str)) {
        let mut right = row.right();
        let pick = (tr!("고르기…", "Choose…"), FormAction::PickLaunch, pick);
        let clear = (tr!("지우기", "Clear"), FormAction::ClearLaunch, clear);
        for (label, action, tip) in path.is_some().then_some(clear).into_iter().chain([pick]) {
            let w = self.ui.button_width(label, 13.0, Style::Plain, 14.0);
            right -= w;
            self.ui.button(Area { x: right, w, ..row }, (label, 13.0), Style::Plain, form(action), tip);
            right -= self.ui.px(6.0);
        }
        let name = Area { w: right - row.x, ..row };
        let (text, color) = match path {
            Some(path) => (path.rsplit('\\').next().unwrap_or(path), theme::text()),
            None => (tr!("고르지 않음", "Not set"), theme::sub()),
        };
        self.ui.text(name, Align::Left, text, Font::new(13.0), color);
        if let Some(path) = path {
            self.ui.note(name, path.to_owned());
        }
    }

    /// 폭을 똑같이 나눈 알약들.
    fn choices(&mut self, labels: &[(&str, bool, FormAction)]) {
        let row = self.row(30.0);
        let (gap, count) = (self.ui.px(4.0), labels.len() as i32);
        for (i, (label, on, action)) in labels.iter().enumerate() {
            let left = row.x + (row.w + gap) * i as i32 / count;
            let right = row.x + (row.w + gap) * (i as i32 + 1) / count - gap;
            self.ui.choice(Area { x: left, w: right - left, ..row }, (label, 13.0), *on, form(action.clone()), "");
        }
    }
}

// ───── 숙제 ─────

#[derive(Clone, Debug, PartialEq)]
pub struct TaskForm {
    /// 고치는 숙제. 새로 만들 때는 없다.
    pub id: Option<Id>,
    game: Id,
    /// 달력에서 이벤트로 추가하는지. 주기는 시즌으로 정해져 있고 게임을 고르게 한다.
    event: bool,
    name: String,
    kind: TaskKind,
    target: i32,
    /// 횟수를 직접 골랐는지. 아니면 이름 끝에 적은 "3회"를 따른다.
    chosen: bool,
    start: String,
    end: String,
    anchor: String,
    /// 이 숙제만의 주간 초기화 요일. 없으면 게임 설정을 따른다.
    weekday: Option<Weekday>,
    /// 월간 초기화 날짜. 비워 두면 1일이다.
    day: String,
    time: String,
    end_time: String,
    /// 초기화 몇 분 전에 입장이 마감되는지. 비워 두면 마감이 없다.
    cutoff: String,
    url: String,
    video: String,
    note: String,
    optional: bool,
    source_key: Option<String>,
    /// 이 PC에서 숙제를 대신 할 매크로. 숙제가 아니라 이 PC의 설정에 저장한다.
    launch: Option<String>,
    opened: Option<Opened<Task, TaskForm>>,
    /// 덮어쓸지 물었을 때의 (현재 설정과 매크로, 저장할 설정과 매크로). 모두 그대로일 때만 다음 저장에서 덮어쓴다.
    warned: Option<Box<Clash<Task>>>,
    error: Option<String>,
}

/// 날짜와 시각 칸에서 읽은 것.
#[derive(Default)]
struct Schedule {
    start: Option<DateTime>,
    end: Option<DateTime>,
    anchor: Option<DateTime>,
    weekday: Option<Weekday>,
    day: Option<i32>,
    time: Option<String>,
    end_time: Option<String>,
    cutoff: Option<i32>,
}

impl Schedule {
    fn put(&self, task: &mut Task) {
        task.reset_time_override = self.time.clone();
        // 시즌에는 쓰지 않으므로 지운다.
        task.cutoff_minutes = self.cutoff;
        if task.kind == TaskKind::Biweekly {
            task.biweekly_anchor = self.anchor;
        }
        if task.kind == TaskKind::Weekly {
            task.reset_weekday = self.weekday;
        }
        if task.kind == TaskKind::Monthly {
            task.reset_day = self.day;
        }
        if task.kind == TaskKind::Season {
            (task.start_date, task.end_date) = (self.start, self.end);
            task.end_time_override = self.end_time.clone();
        }
    }
}

impl TaskForm {
    fn blank(game: Id, kind: TaskKind) -> Self {
        Self {
            id: None,
            game,
            event: false,
            name: String::new(),
            kind,
            target: 1,
            chosen: false,
            start: String::new(),
            end: String::new(),
            anchor: String::new(),
            weekday: None,
            day: String::new(),
            time: String::new(),
            end_time: String::new(),
            cutoff: String::new(),
            url: String::new(),
            video: String::new(),
            note: String::new(),
            optional: false,
            source_key: None,
            launch: None,
            opened: None,
            warned: None,
            error: None,
        }
    }

    pub fn add(game: &str) -> Self {
        Self::blank(game.into(), TaskKind::Daily)
    }

    /// 달력에서 추가하는 일정. 한 게임만 보고 있으면 그 게임에, 날짜를 골라 두었으면 그 날부터로 채워 준다.
    pub fn event(state: &State) -> Self {
        let start = state.day.map(write_day).unwrap_or_default();
        let game = state.calendar_game().unwrap_or(&state.selected).into();
        Self { event: true, start, ..Self::blank(game, TaskKind::Season) }
    }

    pub fn edit(state: &State, id: &str) -> Option<Self> {
        let info = state.task(id)?;
        let task = info.task;
        let day = |day: Option<DateTime>| day.map(write_day).unwrap_or_default();
        let written = task.note.as_deref().unwrap_or_default();
        // 영상 링크 칸이 없을 때 노트에 적어 둔 유튜브 주소는 제 칸으로 옮겨 보인다. 저장하면 그대로 나뉜다.
        let (video, note) = match &task.video {
            Some(video) => (Some(video.as_str()), written.to_owned()),
            None => note::split_video(written),
        };
        let form = Self {
            id: Some(task.id.clone()),
            name: task.name.clone(),
            target: task.target,
            chosen: true,
            start: day(task.start_date),
            end: day(task.end_date),
            anchor: day(task.biweekly_anchor),
            weekday: task.reset_weekday,
            day: task.reset_day.map(|day| day.to_string()).unwrap_or_default(),
            time: task.reset_time_override.clone().unwrap_or_default(),
            end_time: task.end_time_override.clone().unwrap_or_default(),
            cutoff: task.cutoff_minutes.map(|minutes| minutes.to_string()).unwrap_or_default(),
            url: task.source_url.clone().unwrap_or_default(),
            video: video.unwrap_or_default().to_owned(),
            note,
            optional: task.is_optional,
            source_key: task.source_key.clone(),
            launch: state.task_launch_path(id).map(Into::into),
            ..Self::blank(info.game.id.clone(), task.kind)
        };
        let opened = Some(Opened { value: task.clone(), form: Box::new(form.clone()) });
        Some(Self { opened, ..form })
    }

    pub fn launch(&self) -> Option<&str> {
        self.launch.as_deref()
    }

    /// 고른 매크로. 쓸 수 없으면 그 이유다.
    pub fn picked_launch(&mut self, path: Result<String, String>) {
        match path {
            Ok(path) => (self.launch, self.error) = (Some(path), None),
            Err(error) => self.error = Some(error),
        }
    }

    #[cfg(test)]
    pub fn belongs_to(&self, game: &str) -> bool {
        self.game == game
    }

    fn set_name(&mut self, name: String) {
        self.name = name;
        if !self.chosen {
            self.target = split_target(&self.name).1;
        }
    }

    fn set_target(&mut self, target: i32) {
        let target = target.clamp(1, MAX_TARGET);
        self.chosen |= target != self.target;
        self.target = target;
    }

    fn nudge(&mut self, field: Field, by: i32, now: DateTime) -> bool {
        let today = now.date();
        let start = read_day(&self.start, today, None);
        let (slot, near, after) = match field {
            Field::Target => {
                self.set_target(self.target + by);
                return true;
            }
            Field::Day => {
                let day = self.day.trim().parse().unwrap_or(1);
                self.day = (day + by).clamp(1, 31).to_string();
                return true;
            }
            Field::Cutoff => {
                let minutes = self.cutoff.trim().parse().unwrap_or(0);
                self.cutoff = (minutes + by).clamp(*CUTOFF.start(), *CUTOFF.end()).to_string();
                return true;
            }
            Field::Start => (&mut self.start, today, None),
            Field::End => (&mut self.end, start.unwrap_or(today), start),
            Field::Anchor => (&mut self.anchor, today, None),
            _ => return false,
        };
        // 비어 있거나 읽을 수 없으면 오늘(종료일은 시작일)부터 센다.
        let day = read_day(slot, near, after).unwrap_or(near);
        *slot = write_day(day.plus_days(by.into()));
        true
    }

    /// 날짜와 시각 칸을 읽는다. 잘못된 곳이 있으면 그 칸과 설명을 돌려준다.
    fn schedule(&self, game: Option<&Game>, now: DateTime) -> Result<Schedule, (Field, &'static str)> {
        let today = now.date();
        let mut read = Schedule::default();
        let given = |text: &str| !text.trim().is_empty();
        if self.kind == TaskKind::Season {
            if given(&self.start) {
                let day = read_day(&self.start, today, None);
                read.start = Some(day.ok_or((
                    Field::Start,
                    tr!(
                        "시작일을 12/24 또는 2026-12-24처럼 입력하세요.",
                        "Enter the start date like 12/24 or 2026-12-24."
                    ),
                ))?);
            }
            if given(&self.end) {
                let day = read_day(&self.end, read.start.unwrap_or(today), read.start);
                // 연도까지 적은 날짜는 그대로 읽으므로 시작일보다 앞이 아닌지 한 번 더 본다.
                let day = day.filter(|day| read.start.is_none_or(|start| *day >= start));
                let text = if read.start.is_some() {
                    tr!(
                        "종료일은 시작일 이후로 입력하세요. (예: 1/7)",
                        "The end date can't be before the start date. (e.g. 1/7)"
                    )
                } else {
                    tr!("종료일을 1/7 또는 2027-01-07처럼 입력하세요.", "Enter the end date like 1/7 or 2027-01-07.")
                };
                read.end = Some(day.ok_or((Field::End, text))?);
            }
        } else if self.kind == TaskKind::Biweekly && given(&self.anchor) {
            let day = read_day(&self.anchor, today, None);
            read.anchor = Some(day.ok_or((
                Field::Anchor,
                tr!(
                    "기준일을 12/25 또는 2026-12-25처럼 입력하세요.",
                    "Enter the reference date like 12/25 or 2026-12-25."
                ),
            ))?);
        } else if self.kind == TaskKind::Weekly {
            read.weekday = self.weekday;
        } else if self.kind == TaskKind::Monthly && given(&self.day) {
            let day = self.day.trim().parse().ok().filter(|day| (1..=31).contains(day));
            read.day = Some(day.ok_or((
                Field::Day,
                tr!("월간 초기화 날짜는 1~31로 입력하세요.", "Enter the monthly reset date from 1 to 31."),
            ))?);
        }
        if given(&self.time) {
            let time = parse_time(self.time.trim());
            let text = tr!(
                "시각은 00:00 ~ 23:59 형식으로 입력하세요. (예: 05:00)",
                "Enter a time from 00:00 to 23:59. (e.g. 05:00)"
            );
            read.time = Some(format_time(time.ok_or((Field::Time, text))?));
        }
        if self.kind == TaskKind::Season && given(&self.end_time) {
            let time = parse_time(self.end_time.trim());
            let text = tr!(
                "종료 시각은 00:00 ~ 23:59 형식으로 입력하세요. (예: 04:00)",
                "Enter an end time from 00:00 to 23:59. (e.g. 04:00)"
            );
            read.end_time = Some(format_time(time.ok_or((Field::EndTime, text))?));
        }
        if self.kind != TaskKind::Season && given(&self.cutoff) {
            let minutes = self.cutoff.trim().parse().ok().filter(|minutes| CUTOFF.contains(minutes));
            let text = tr!(
                "입장 마감은 초기화 1~720분 전으로 입력하세요.",
                "Enter the entry cutoff as 1 to 720 minutes before the reset."
            );
            read.cutoff = Some(minutes.ok_or((Field::Cutoff, text))?);
        }
        let mut sample = Task { kind: self.kind, ..Task::default() };
        read.put(&mut sample);
        if clock::is_forward(&sample, game) { Ok(read) } else { Err((Field::EndTime, reversed())) }
    }

    fn hint(&self, field: Field, game: Option<&Game>) -> String {
        let text = match field {
            Field::Name if self.event => tr!("예: 겨울 이벤트 미션 10회", "e.g. Winter event missions x10"),
            Field::Name => tr!("예: 주간 보스 3회", "e.g. Weekly boss x3"),
            Field::Start => tr!("예: 12/24", "e.g. 12/24"),
            Field::End => tr!("예: 1/7", "e.g. 1/7"),
            // 비워 두면 게임의 설정을 따르므로 그 값을 보여 준다.
            Field::Anchor => {
                return game.and_then(|g| g.biweekly_anchor).map_or(tr!("예: 12/25", "e.g. 12/25").into(), write_day);
            }
            Field::Day => "1",
            Field::Cutoff => tr!("없음", "none"),
            Field::Time => game.map_or("05:00", |g| {
                g.monthly_reset_time.as_deref().filter(|_| self.kind == TaskKind::Monthly).unwrap_or(&g.reset_time)
            }),
            // 종료 시각을 비워 두면 시작 시각과 같다.
            Field::EndTime if !self.time.trim().is_empty() => self.time.trim(),
            Field::EndTime => game.map_or("05:00", |g| &g.reset_time),
            Field::Url => "https://…",
            Field::Video => tr!("예: 유튜브 주소", "e.g. a YouTube link"),
            Field::Note => tr!("예: 공략 메모", "e.g. strategy notes"),
            _ => "",
        };
        text.into()
    }

    fn target_hint(&self, game: Option<&Game>) -> String {
        let preset = game.and_then(|g| g.preset_id.as_deref());
        if let Some(counter) = presets::find_counter(preset, self.name.trim()).filter(|_| self.target == 1) {
            let target = counter.target;
            return trf!(
                "기본 제공 숙제라 위젯을 다시 켜면 {target}회로 돌아가요. 1회로 두려면 이름을 바꾸세요.",
                "This is a built-in task, so it returns to {target}× when the widget restarts. Rename it to keep it at 1×."
            );
        }
        let period = match self.kind {
            TaskKind::Daily => tr!("하루에", "a day"),
            TaskKind::Weekly => tr!("한 주에", "a week"),
            TaskKind::Biweekly => tr!("두 주에", "every two weeks"),
            TaskKind::Monthly => tr!("한 달에", "a month"),
            TaskKind::Season => tr!("기간 안에", "within the period"),
        };
        trf!("{period} {}번 하면 완료돼요", "Done after {}× {period}", self.target)
    }

    /// 적은 대로면 언제 초기화되거나 끝나는지. 저장했을 때와 같은 계산으로 보여 준다.
    fn preview(&self, game: Option<&Game>, now: DateTime) -> String {
        let (Some(game), Ok(read)) = (game, self.schedule(game, now)) else { return String::new() };
        let mut sample = Task { kind: self.kind, ..Task::default() };
        read.put(&mut sample);
        if self.kind != TaskKind::Season {
            let next = clock::next_reset(game, &sample, now);
            let close = clock::effective_deadline(game, &sample, now);
            let (at, left) = (moment(next), format_remaining(next.since(now)));
            let text = if close > now && close < next {
                let (until, left) = (moment(close), format_remaining(close.since(now)));
                trf!(
                    "{until} 입장 마감 · {left} 뒤\n다음 초기화 {at}",
                    "Entry closes {until} · in {left}\nNext reset {at}"
                )
            } else if close < next {
                trf!(
                    "지금은 입장 마감 · 다음 초기화 {at} · {left} 뒤",
                    "Entry is closed now · next reset {at} · in {left}"
                )
            } else {
                trf!("다음 초기화 {at} · {left} 뒤", "Next reset {at} · in {left}")
            };
            if sample.reset_day.is_none_or(|day| day <= 28) {
                return text;
            }
            let short =
                tr!("그 날짜가 없는 달은 말일에 초기화돼요.", "Months without that date reset on their last day.");
            return format!("{text}\n{short}");
        }
        match (clock::season_start(game, &sample), clock::season_end(game, &sample)) {
            (None, None) => tr!(
                "기간을 비워 두면 달력에는 표시되지 않고, 체크는 직접 풀 때까지 유지돼요.",
                "Without dates it won't show on the calendar, and it stays checked until you uncheck it."
            )
            .into(),
            (Some(from), None) => trf!("{} 시작 · 종료일 없음", "Starts {} · no end date", moment(from)),
            (None, Some(to)) => trf!("{} 종료", "Ends {}", moment(to)),
            (Some(from), Some(to)) => {
                let span = to.since(from);
                // 한 줄에 들어가게, 하루가 넘으면 시간은 적지 않는다.
                let long = match (span / DAY, span % DAY) {
                    (0, _) => trf!("{} 동안", "{}", format_remaining(span)),
                    (days, 0) => trf!("{days}일간", "{days}d"),
                    (days, rest) => trf!("약 {}일간", "about {}d", days + (rest >= DAY / 2) as i64),
                };
                // 하루짜리는 같은 날짜를 되풀이하지 않는다.
                let end =
                    if from.date() == to.date() { format!("{:02}:{:02}", to.hour(), to.minute()) } else { moment(to) };
                trf!("{} 시작 → {end} 종료 ({long})", "{} → {end} ({long})", moment(from))
            }
        }
    }

    fn fail(&mut self, field: Field, text: &str) -> Outcome {
        self.error = Some(text.into());
        Outcome::Focus(field)
    }

    fn act(&mut self, action: &FormAction, state: &mut State) -> Outcome {
        match action {
            FormAction::Game(id) => self.game = id.clone(),
            FormAction::Kind(kind) => self.kind = *kind,
            FormAction::TaskWeekday(day) => self.weekday = *day,
            FormAction::StepTarget(by) => self.set_target(self.target + by),
            FormAction::EndAfterWeeks(weeks) => {
                let today = state.now.date();
                let start = read_day(&self.start, today, None).unwrap_or(today);
                self.end = write_day(start.plus_days(7 * weeks));
                self.error = None;
            }
            FormAction::ToggleOptional => self.optional = !self.optional,
            FormAction::PickLaunch => return Outcome::PickLaunch,
            FormAction::ClearLaunch => self.launch = None,
            FormAction::OpenUrl => {
                let url = self.url.trim();
                if Address::parse(url).is_some() {
                    return Outcome::OpenUrl(url.into());
                }
                return self.fail(Field::Url, tr!("열 수 있는 공지 주소가 없어요.", "There's no notice link to open."));
            }
            FormAction::OpenVideo => {
                let url = self.video.trim();
                if Address::parse(url).is_some() {
                    return Outcome::OpenUrl(url.into());
                }
                return self
                    .fail(Field::Video, tr!("열 수 있는 영상 링크가 없어요.", "There's no video link to open."));
            }
            FormAction::OpenNote => {
                if let Some(link) = note::links(&self.note).first() {
                    return Outcome::OpenUrl(link.url.into());
                }
            }
            FormAction::Delete => {
                // 되돌리기로 복구할 수 있으므로 다시 묻지 않는다.
                if !self.id.as_ref().is_some_and(|id| state.remove_task(id)) {
                    state.say(gone(), false);
                }
                return Outcome::Close;
            }
            FormAction::Submit => return self.submit(state),
            _ => {}
        }
        Outcome::Stay
    }

    /// 창에 적은 것을 `task`에 옮긴다. 체크 상태와 가져온 키, 고른 주기에서 보이지 않는 항목은 건드리지 않는다.
    fn read(&self, game: Option<&Game>, now: DateTime, mut task: Task) -> Result<Task, (Field, &'static str)> {
        // 횟수를 직접 골랐으면 이름은 적은 그대로 쓴다.
        let name = if self.chosen { self.name.trim() } else { split_target(&self.name).0 };
        if name.is_empty() {
            return Err((Field::Name, tr!("이름을 입력하세요.", "Enter a name.")));
        }
        let schedule = self.schedule(game, now)?;
        let given = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
        let url = given(&self.url).filter(|_| self.kind == TaskKind::Season);
        if url.as_deref().is_some_and(|url| Address::parse(url).is_none()) {
            return Err((
                Field::Url,
                tr!(
                    "공지 주소는 http:// 또는 https://로 시작하는 주소로 입력하세요.",
                    "The notice link must start with http:// or https://."
                ),
            ));
        }
        let video = given(&self.video);
        if video.as_deref().is_some_and(|video| Address::parse(video).is_none()) {
            return Err((
                Field::Video,
                tr!(
                    "영상 링크는 http:// 또는 https://로 시작하는 주소로 입력하세요.",
                    "The video link must start with http:// or https://."
                ),
            ));
        }
        (task.name, task.kind, task.target, task.is_optional) = (name.into(), self.kind, self.target, self.optional);
        (task.video, task.note) = (video, note::clean(&self.note));
        schedule.put(&mut task);
        if self.kind == TaskKind::Season {
            task.source_url = url;
        }
        Ok(task)
    }

    /// 창을 연 사이 바뀌었을 수 있는 `now`에 사용자가 바꾼 것만 얹는다. 같은 항목이 다른 곳에서도 바뀌었으면 true.
    fn merge(&self, game: Option<&Game>, time: DateTime, mine: Task, now: &mut Task) -> bool {
        let Some(Opened { value: opened, form }) = &self.opened else {
            *now = mine;
            return false;
        };
        let plain = form.read(game, time, opened.clone()).unwrap_or_else(|_| opened.clone());
        // 노트의 영상 주소를 제 칸으로 옮기는 것은 둘이 함께 그대로일 때만 한다.
        let words = (now.note.clone(), now.video.clone());
        let moved = (&words.0, &words.1) != (&opened.note, &opened.video);
        let untouched = (&mine.note, &mine.video) == (&plain.note, &plain.video);
        let clash = overlay_all!(
            opened,
            plain,
            mine,
            now,
            [
                name,
                kind,
                target,
                is_optional,
                note,
                video,
                reset_time_override,
                end_time_override,
                cutoff_minutes,
                biweekly_anchor,
                reset_weekday,
                reset_day,
                start_date,
                end_date,
                source_url,
            ]
        );
        if moved && untouched {
            (now.note, now.video) = words;
        }
        clash
    }

    fn submit(&mut self, state: &mut State) -> Outcome {
        let game = state.game(&self.game);
        let old = self.opened.as_ref().map(|opened| opened.value.clone()).unwrap_or_default();
        let mut mine = match self.read(game, state.now, old) {
            Ok(task) => task,
            Err((field, text)) => return self.fail(field, text),
        };
        let start = mine.start_date.filter(|_| mine.kind == TaskKind::Season);
        let task = match &self.id {
            None => {
                // 직접 적은 것은 템플릿이 바뀌어도 그대로 둔다.
                (mine.note_edited, mine.video_edited) = (mine.note.is_some(), mine.video.is_some());
                mine
            }
            Some(id) => {
                let Some(now) = state.task(id).map(|info| info.task.clone()) else {
                    state.say(gone(), false);
                    return Outcome::Close;
                };
                let mut task = now.clone();
                let launch = state.task_launch_path(id).map(str::to_owned);
                let launch_clash = self.opened.as_ref().is_some_and(|opened| {
                    let opened = &opened.form.launch;
                    *opened != self.launch && *opened != launch && launch != self.launch
                });
                let clash = self.merge(game, state.now, mine, &mut task) || launch_clash;
                if task.kind == TaskKind::Season {
                    task.cutoff_minutes = None;
                }
                // 횟수는 이 창에서 바꾸지 않으므로 체크한 것은 다른 편집으로 보지 않는다.
                let now = Task { count: 0, counted_at: None, done_at: None, ..now };
                let proposed = Task { count: 0, counted_at: None, done_at: None, ..task.clone() };
                let mark = Box::new((now, launch, proposed, self.launch.clone()));
                if clash && self.warned.as_ref() != Some(&mark) {
                    (self.warned, self.error) = (Some(mark), Some(clashed()));
                    return Outcome::Stay;
                }
                task
            }
        };
        // 보이지 않는 항목까지 합친, 실제로 저장될 값을 한 번 더 본다.
        if state.game(&self.game).is_some_and(|game| clock::is_reversed(game, &task)) {
            return self.fail(Field::EndTime, reversed());
        }
        let saved = match &self.id {
            Some(id) => state.update_task(id, |old| *old = task).then(|| id.clone()),
            None => state.add_task(&self.game, task),
        };
        let Some(id) = saved else {
            state.say(gone(), false);
            return Outcome::Close;
        };
        // 창에서 바꾸지 않았으면 그 사이 명령줄에서 정한 것을 둔다.
        if self.opened.as_ref().is_none_or(|opened| opened.form.launch != self.launch) {
            state.set_task_launch_path(&id, self.launch.as_deref());
        }
        if self.event {
            // 추가한 일정이 바로 보이게 한다.
            if state.calendar_game().is_some_and(|id| id != self.game) {
                state.show_all_events();
            }
            if let (Some(start), None) = (start, state.day) {
                state.show_month(start);
            }
        }
        Outcome::Close
    }

    fn draw(&self, state: &State, sheet: &mut Sheet) -> (Area, i32) {
        let game = state.game(&self.game);
        let line = sheet.ui.line(13.0);
        let head = sheet.take(line);
        let used = sheet.ui.text(head, Align::Left, tr!("게임", "Game"), Font::new(13.0), theme::sub());
        let x = head.x + used + sheet.ui.px(8.0);
        let name = game.map_or("", |g| &g.name);
        let rest = Area { x, w: head.right() - x, ..head };
        sheet.ui.text(rest, Align::Left, name, Font::new(13.0).semibold(), theme::text());
        sheet.gap(6.0);
        if self.event {
            self.draw_games(state, sheet);
        }

        sheet.gap(6.0);
        sheet.label(if self.event { tr!("이벤트 이름", "Event name") } else { tr!("숙제 이름", "Task name") });
        sheet.field(Field::Name, &self.name, &self.hint(Field::Name, game));

        // 스크롤하지 않는 창이라 낮은 화면에도 들어가게 간격을 좁힌다. 시즌은 적을 것이 더 많아 더 좁히고 노트 칸도 줄인다.
        let season = self.kind == TaskKind::Season;
        let gap = match (self.event, season) {
            (true, _) => 10.0,
            (false, true) => 5.0,
            (false, false) => 7.0,
        };
        if !self.event {
            sheet.gap(gap);
            sheet.label(tr!("주기", "Repeats"));
            let kinds = [TaskKind::Daily, TaskKind::Weekly, TaskKind::Biweekly, TaskKind::Monthly, TaskKind::Season];
            sheet.choices(&kinds.map(|kind| (kind.label(), kind == self.kind, FormAction::Kind(kind))));
        }

        sheet.gap(gap);
        sheet.label(tr!("횟수", "Count"));
        self.draw_target(game, sheet);
        sheet.gap(gap);
        self.draw_schedule(game, sheet);
        let preview = self.preview(game, state.now);
        if !preview.is_empty() {
            sheet.gap(7.0);
            sheet.note(&preview, 11.5, theme::sub());
        }
        if !season {
            sheet.gap(8.0);
            self.draw_cutoff(game, sheet);
        }

        if season {
            sheet.gap(gap);
            let hint = self.hint(Field::Url, game);
            sheet.address(tr!("공지 주소", "Notice link"), (Field::Url, &self.url, &hint), FormAction::OpenUrl);
        }
        sheet.gap(if season { gap.min(6.0) } else { gap });
        let hint = self.hint(Field::Video, game);
        sheet.address(tr!("영상 링크", "Video link"), (Field::Video, &self.video, &hint), FormAction::OpenVideo);
        sheet.gap(gap);
        self.draw_note(game, if season && !self.event { 51.0 } else { 53.0 }, sheet);
        sheet.gap(6.0);
        // 달력에서 넣는 이벤트는 게임도 골라야 해서 자리가 없다. 넣은 뒤에 고치면서 정할 수 있다.
        if !self.event {
            self.draw_launch(sheet);
            sheet.gap(6.0);
        }
        sheet.check(
            self.optional,
            tr!("부가 숙제로 넣기 (진행률과 알림에서 제외)", "Optional task (not counted in progress or alerts)"),
            FormAction::ToggleOptional,
        );
        if let Some(key) = &self.source_key {
            sheet.gap(8.0);
            let text = trf!(
                "자동으로 가져온 일정이에요 (키: {key}). 다시 가져오면 이름과 기간이 덮어써질 수 있어요.",
                "This event was imported automatically (key: {key}). Importing again may overwrite its name and dates."
            );
            sheet.note(&text, 11.0, theme::sub());
        }
        sheet.error(self.error.as_deref());
        let delete = self.id.is_some().then_some((tr!("삭제", "Delete"), Style::Danger, FormAction::Delete));
        sheet.buttons(delete, tr!("취소", "Cancel"), (tr!("저장", "Save"), Style::Accent));
        STILL
    }

    /// 초기화보다 먼저 입장이 막히는 숙제의 마감. 문장 가운데의 칸에 분을 적는다.
    fn draw_cutoff(&self, game: Option<&Game>, sheet: &mut Sheet) {
        let (row, gap, font) = (sheet.row(32.0), sheet.ui.px(8.0), Font::new(13.0));
        let before = tr!("입장 마감 (선택) · 초기화", "Entry closes (optional)");
        let x = row.x + sheet.ui.text(row, Align::Left, before, font, theme::sub()) + gap;
        let area = Area { x, w: sheet.ui.px(54.0), ..row };
        sheet.ui.field(area, &self.cutoff, &self.hint(Field::Cutoff, game), typed(Field::Cutoff));
        let x = area.right() + gap;
        let rest = Area { x, w: row.right() - x, ..row };
        sheet.ui.text(rest, Align::Left, tr!("분 전", "min before the reset"), font, theme::sub());
    }

    /// 노트. 웹 주소가 들어 있으면 칸 위의 버튼으로 바로 연다.
    fn draw_note(&self, game: Option<&Game>, height: f32, sheet: &mut Sheet) {
        let top = sheet.y;
        sheet.label(tr!("노트 (선택)", "Notes (optional)"));
        if let Some(link) = note::links(&self.note).first() {
            let label =
                if link.youtube { tr!("유튜브 열기", "Open YouTube") } else { tr!("링크 열기", "Open link") };
            let ui = &mut sheet.ui;
            let (w, h) = (ui.button_width(label, 12.0, Style::Link, 6.0), ui.px(20.0));
            let line = Area::new(sheet.x + sheet.w - w, top, w, ui.line(13.0)).center(w, h);
            ui.button(line, (label, 12.0), Style::Link, form(FormAction::OpenNote), link.url.to_owned());
        }
        let area = sheet.row(height);
        sheet.ui.text_box(area, &self.note, &self.hint(Field::Note, game), typed(Field::Note));
    }

    /// 숙제를 대신 할 매크로. 높이를 아끼려고 한 줄에 모두 놓는다.
    fn draw_launch(&self, sheet: &mut Sheet) {
        let (row, gap, font) = (sheet.row(27.0), sheet.ui.px(10.0), Font::new(13.0));
        let label = tr!("매크로 (선택)", "Macro (optional)");
        let x = row.x + sheet.ui.text(row, Align::Left, label, font, theme::sub()) + gap;
        let tips = (
            tr!(
                "숙제를 대신 할 .exe나 바로 가기(.lnk). 숙제 줄에 실행 버튼이 생기고, 성공하면 완료로 적어요. 이 PC에만 저장해요",
                "An .exe or shortcut (.lnk) that does this task. Adds a run button and checks the task on success. Saved on this PC only"
            ),
            tr!("실행 버튼을 없애기. 파일은 그대로예요", "Remove the run button. The file isn't touched"),
        );
        sheet.program(Area { x, w: row.right() - x, ..row }, self.launch(), tips);
    }

    /// 넣을 게임을 아이콘으로 고른다.
    fn draw_games(&self, state: &State, sheet: &mut Sheet) {
        let (side, step) = (sheet.ui.px(30.0), sheet.ui.px(42.0));
        let columns = ((sheet.w + sheet.ui.px(8.0)) / step).max(1);
        let games: Vec<_> = state.data.games.iter().filter(|game| !game.is_paused(state.now)).collect();
        for (i, game) in games.iter().enumerate() {
            let (column, line) = (i as i32 % columns, i as i32 / columns);
            let cell = Area::new(sheet.x + column * step, sheet.y + line * step, sheet.ui.px(34.0), sheet.ui.px(34.0));
            let chosen = game.id == self.game;
            let icon = cell.center(side, side);
            let opacity = if chosen || sheet.ui.hot(cell) { 1.0 } else { 0.45 };
            sheet.ui.faded(opacity, |ui| ui.game_icon(icon, 8.0, 14.0, game));
            if chosen {
                sheet.ui.outline(cell, 10.0, 2.0, theme::accent());
            }
            sheet.ui.spot(cell, form(FormAction::Game(game.id.clone())), game.name.clone());
        }
        let count = games.len() as i32;
        sheet.y += (count + columns - 1) / columns * step;
    }

    fn draw_target(&self, game: Option<&Game>, sheet: &mut Sheet) {
        let stepper = Stepper {
            value: self.target,
            min: 1,
            max: MAX_TARGET,
            suffix: tr!("회", "×"),
            progress: false,
            down: form(FormAction::StepTarget(-1)),
            up: form(FormAction::StepTarget(1)),
            number: typed(Field::Target),
        };
        let (w, h) = (sheet.ui.stepper_width(&stepper), sheet.ui.px(STEPPER_HEIGHT));
        sheet.ui.stepper(Area::new(sheet.x, sheet.y, w, h), stepper);
        let x = sheet.x + w + sheet.ui.px(10.0);
        let (text, font) = (self.target_hint(game), Font::new(11.5));
        let first = sheet.ui.items.len();
        let used = sheet.ui.paragraph(x, sheet.y, sheet.x + sheet.w - x, &text, font, theme::sub());
        // 한 줄이면 버튼과 가운데를 맞춘다.
        let down = (h - used).max(0) / 2;
        sheet.ui.items[first..].iter_mut().for_each(|item| item.area.y += down);
        sheet.y += h.max(used);
    }

    /// 주간 초기화 요일. 맨 앞은 게임 설정을 따르는 것이고 그 요일은 설명으로 보인다.
    fn draw_weekdays(&self, game: Option<&Game>, sheet: &mut Sheet) {
        sheet.label(tr!("초기화 요일", "Reset day"));
        let row = sheet.row(32.0);
        let (gap, first) = (sheet.ui.px(3.0), sheet.ui.px(38.0));
        let usual = game.map_or(Weekday::Monday, |game| game.weekly_reset_day);
        let tip = trf!(
            "게임 설정의 요일({})을 따라요",
            "Follow the day in the game settings ({})",
            weekday_name(usual as usize)
        );
        let (label, follow) = (tr!("기본", "Auto"), form(FormAction::TaskWeekday(None)));
        sheet.ui.choice(Area { w: first, ..row }, (label, 11.5), self.weekday.is_none(), follow, tip);
        let (x, w) = (row.x + first + gap, row.w - first);
        // 월요일부터 늘어놓는다.
        for (at, i) in [1, 2, 3, 4, 5, 6, 0].into_iter().enumerate() {
            let day = Weekday::ALL[i];
            let (left, right) = (x + w * at as i32 / 7, x + w * (at as i32 + 1) / 7 - gap);
            let area = Area { x: left, w: right - left, ..row };
            let action = form(FormAction::TaskWeekday(Some(day)));
            sheet.ui.choice(area, (weekday_name(i), 11.5), self.weekday == Some(day), action, "");
        }
    }

    /// 시즌은 시작과 종료의 날짜와 시각, 격주는 기준일, 월간은 날짜를 받는다. 시작 시각과 초기화 시각은 같은 칸이다.
    fn draw_schedule(&self, game: Option<&Game>, sheet: &mut Sheet) {
        let season = self.kind == TaskKind::Season;
        // 시즌은 한 줄에 네 칸이, 주간은 요일 일곱 개가 함께 들어가게 시각 칸과 사이를 좁힌다.
        let (gap, time_w) = match self.kind {
            TaskKind::Season => (7.0, 58.0),
            TaskKind::Weekly => (8.0, 66.0),
            _ => (10.0, 96.0),
        };
        let (top, gap, time_w) = (sheet.y, sheet.ui.px(gap), sheet.ui.px(time_w));
        let rest = sheet.w - time_w - gap;
        let time = |label| (label, Field::Time, &self.time, time_w);
        let day_w = (sheet.w - 2 * time_w - 3 * gap) / 2;
        let columns = match self.kind {
            TaskKind::Season => vec![
                (tr!("시작일", "Start date"), Field::Start, &self.start, day_w),
                time(tr!("시작 시각", "Start time")),
                (tr!("종료일", "End date"), Field::End, &self.end, day_w),
                (tr!("종료 시각", "End time"), Field::EndTime, &self.end_time, time_w),
            ],
            TaskKind::Biweekly => {
                vec![
                    (
                        tr!("기준일 (초기화되는 날 중 하루)", "Reference date (any reset day)"),
                        Field::Anchor,
                        &self.anchor,
                        rest,
                    ),
                    time(tr!("초기화 시각", "Reset time")),
                ]
            }
            TaskKind::Monthly => {
                let label = tr!("초기화 날짜 (1~31일)", "Reset date (1–31)");
                vec![(label, Field::Day, &self.day, rest), time(tr!("초기화 시각", "Reset time"))]
            }
            _ => vec![time(tr!("초기화 시각", "Reset time"))],
        };
        let whole = (sheet.x, sheet.w);
        if self.kind == TaskKind::Weekly {
            sheet.w = rest;
            self.draw_weekdays(game, sheet);
            sheet.x += rest + gap;
        }
        for (label, field, text, w) in columns {
            (sheet.y, sheet.w) = (top, w);
            sheet.label(label);
            sheet.field(field, text, &self.hint(field, game));
            sheet.x += w + gap;
        }
        (sheet.x, sheet.w) = whole;
        if season {
            // 이벤트는 대개 몇 주 단위라 종료일을 적지 않고 고를 수 있게 한다.
            sheet.gap(6.0);
            let (row, w) = (sheet.row(24.0), sheet.ui.px(46.0));
            let mut x = sheet.x + day_w + time_w + 2 * gap;
            for (weeks, label) in [(1, tr!("+1주", "+1 wk")), (2, tr!("+2주", "+2 wk")), (3, tr!("+3주", "+3 wk"))] {
                let tip = tr!(
                    "종료일을 시작일(없으면 오늘)부터 세어 채우기",
                    "Set the end date counting from the start date (or today)"
                );
                let area = Area { x, w, ..row };
                sheet.ui.choice(area, (label, 11.0), false, form(FormAction::EndAfterWeeks(weeks)), tip);
                x += w + sheet.ui.px(4.0);
            }
        }
    }
}

// ───── 게임 ─────

#[derive(Clone, Debug, PartialEq)]
pub struct GameForm {
    id: Option<Id>,
    name: String,
    time: String,
    weekday: Weekday,
    /// 월간 초기화 시각. 비워 두면 일일 초기화와 같다.
    monthly: String,
    /// 격주 초기화의 기준일
    anchor: String,
    paused: bool,
    /// 쉬는 게임이 저절로 돌아오는 날. 비워 두면 꺼낼 때까지 쉰다.
    until: String,
    /// 아이콘을 올리지 않으면 이 프리셋의 그림을 쓴다.
    preset_id: Option<Id>,
    icon: Option<String>,
    /// 이 PC에서 게임을 실행할 파일. 서버에는 보내지 않는다.
    launch: Option<String>,
    opened: Option<Opened<Game, GameForm>>,
    /// 덮어쓸지 물었을 때의 (현재 설정, 현재 실행 경로, 저장할 설정, 저장할 실행 경로).
    warned: Option<Box<Clash<Game>>>,
    error: Option<String>,
}

impl GameForm {
    pub fn add() -> Self {
        Self {
            id: None,
            name: String::new(),
            time: "05:00".into(),
            weekday: Weekday::Monday,
            monthly: String::new(),
            anchor: String::new(),
            paused: false,
            until: String::new(),
            preset_id: None,
            icon: None,
            launch: None,
            opened: None,
            warned: None,
            error: None,
        }
    }

    pub fn edit(state: &State, id: &str) -> Option<Self> {
        let game = state.game(id)?;
        let day = |day: Option<DateTime>| day.map(write_day).unwrap_or_default();
        let form = Self {
            id: Some(id.into()),
            name: game.name.clone(),
            time: game.reset_time.clone(),
            weekday: game.weekly_reset_day,
            monthly: game.monthly_reset_time.clone().unwrap_or_default(),
            anchor: day(game.biweekly_anchor),
            paused: game.is_paused(state.now),
            until: day(game.resume_at(state.now)),
            preset_id: game.preset_id.clone(),
            icon: game.icon.clone(),
            launch: state.launch_path(id).map(Into::into),
            ..Self::add()
        };
        let opened = Some(Opened { value: game.clone(), form: Box::new(form.clone()) });
        Some(Self { opened, ..form })
    }
    /// 고른 그림. 읽지 못했으면 그 이유다.
    pub fn picked(&mut self, icon: Result<String, String>) {
        match icon {
            Ok(icon) => (self.icon, self.error) = (Some(icon), None),
            Err(error) => self.error = Some(error),
        }
    }

    pub fn launch(&self) -> Option<&str> {
        self.launch.as_deref()
    }

    /// 고른 실행 파일. 쓸 수 없으면 그 이유다.
    pub fn picked_launch(&mut self, path: Result<String, String>) {
        match path {
            Ok(path) => (self.launch, self.error) = (Some(path), None),
            Err(error) => self.error = Some(error),
        }
    }

    fn hint(&self, field: Field) -> String {
        let text = match field {
            Field::Time => "05:00",
            // 비워 두면 일일 초기화 시각을 따른다.
            Field::Monthly if !self.time.trim().is_empty() => self.time.trim(),
            Field::Monthly => "05:00",
            Field::Anchor => tr!("예: 12/25", "e.g. 12/25"),
            Field::Return => tr!("복귀일 (예: 1/7)", "Returns (e.g. 1/7)"),
            _ => "",
        };
        text.into()
    }

    fn nudge(&mut self, field: Field, by: i32, now: DateTime) -> bool {
        let today = now.date();
        let (slot, after) = match field {
            Field::Anchor => (&mut self.anchor, None),
            Field::Return => (&mut self.until, Some(today)),
            _ => return false,
        };
        let day = read_day(slot, today, after).unwrap_or(today).plus_days(by.into());
        // 복귀일은 오늘보다 앞일 수 없다.
        *slot = write_day(after.map_or(day, |today| day.max(today.plus_days(1))));
        true
    }

    fn act(&mut self, action: &FormAction, state: &mut State) -> Outcome {
        match action {
            FormAction::Weekday(day) => self.weekday = *day,
            FormAction::TogglePause => self.paused = !self.paused,
            FormAction::PickIcon => return Outcome::PickIcon,
            FormAction::ClearIcon => self.icon = None,
            FormAction::PickLaunch => return Outcome::PickLaunch,
            FormAction::ClearLaunch => self.launch = None,
            FormAction::Submit => return self.submit(state),
            _ => {}
        }
        Outcome::Stay
    }

    fn fail(&mut self, field: Field, text: impl Into<String>) -> Outcome {
        self.error = Some(text.into());
        Outcome::Focus(field)
    }

    /// 창에 적은 것을 `game`에 옮긴다. 숙제와 이 창에 없는 항목은 건드리지 않는다.
    fn read(&self, now: DateTime, mut game: Game) -> Result<Game, (Field, &'static str)> {
        let today = now.date();
        let given = |text: &str| !text.trim().is_empty();
        let name = self.name.trim();
        if name.is_empty() {
            return Err((Field::Name, tr!("게임 이름을 입력하세요.", "Enter a game name.")));
        }
        let time = parse_time(self.time.trim()).ok_or((
            Field::Time,
            tr!(
                "초기화 시각은 00:00 ~ 23:59 형식으로 입력하세요. (예: 05:00)",
                "Enter a reset time from 00:00 to 23:59. (e.g. 05:00)"
            ),
        ))?;
        game.monthly_reset_time = None;
        if given(&self.monthly) {
            let text = tr!(
                "월간 초기화 시각은 00:00 ~ 23:59 형식으로 입력하세요. 비워 두면 일일 초기화와 같아요.",
                "Enter a monthly reset time from 00:00 to 23:59. Leave it blank to use the daily reset time."
            );
            let time = parse_time(self.monthly.trim()).ok_or((Field::Monthly, text))?;
            game.monthly_reset_time = Some(format_time(time));
        }
        game.biweekly_anchor = None;
        if given(&self.anchor) {
            let text = tr!(
                "격주 기준일을 12/25 또는 2026-12-25처럼 입력하세요.",
                "Enter the biweekly reference date like 12/25 or 2026-12-25."
            );
            game.biweekly_anchor = Some(read_day(&self.anchor, today, None).ok_or((Field::Anchor, text))?);
        }
        (game.paused, game.paused_until) = (self.paused, None);
        if self.paused && given(&self.until) {
            let day = read_day(&self.until, today, Some(today)).filter(|day| *day > today);
            let text = tr!(
                "복귀일은 내일부터 1/7 또는 2027-01-07처럼 입력하세요. 비워 두면 꺼낼 때까지 쉬어요.",
                "Enter a return date after today like 1/7 or 2027-01-07. Leave it blank to pause until you resume it."
            );
            game.paused_until = Some(day.ok_or((Field::Return, text))?);
        }
        (game.name, game.reset_time, game.weekly_reset_day) = (name.into(), format_time(time), self.weekday);
        game.icon.clone_from(&self.icon);
        Ok(game)
    }

    /// 창을 연 사이 바뀌었을 수 있는 `now`에 사용자가 바꾼 것만 얹는다. 같은 항목이 다른 곳에서도 바뀌었으면 true.
    fn merge(&self, time: DateTime, mine: Game, now: &mut Game) -> bool {
        let Some(Opened { value: opened, form }) = &self.opened else { return false };
        let plain = form.read(time, opened.clone()).unwrap_or_else(|_| opened.clone());
        // 쉬는 것과 복귀일은 한 번의 조작이다.
        let rest = |game: &Game| (game.paused, game.paused_until);
        let mut resting = rest(now);
        let clash = overlay(&rest(opened), &rest(&plain), rest(&mine), &mut resting);
        (now.paused, now.paused_until) = resting;
        clash
            | overlay_all!(
                opened,
                plain,
                mine,
                now,
                [name, reset_time, weekly_reset_day, monthly_reset_time, biweekly_anchor, icon]
            )
    }

    fn submit(&mut self, state: &mut State) -> Outcome {
        let old = self.opened.as_ref().map(|opened| opened.value.clone()).unwrap_or_default();
        let mine = match self.read(state.now, old) {
            Ok(game) => game,
            Err((field, text)) => return self.fail(field, text),
        };
        let Some(id) = self.id.clone() else {
            state.add_games(vec![mine]);
            let id = state.selected.clone();
            state.set_launch_path(&id, self.launch.as_deref());
            // 바로 숙제를 추가할 수 있게
            state.set_editing(true);
            return Outcome::Close;
        };
        let Some(now) = state.game(&id).cloned() else {
            state.say(gone(), false);
            return Outcome::Close;
        };
        let mut game = now.clone();
        let current_launch = state.launch_path(&id).map(str::to_owned);
        let launch_clash = self.opened.as_ref().is_some_and(|opened| {
            opened.form.launch != self.launch && opened.form.launch != current_launch && current_launch != self.launch
        });
        let clash = self.merge(state.now, mine, &mut game) || launch_clash;
        if let Err(error) = check_events(&now, &game) {
            return self.fail(Field::Time, error.0);
        }
        // 숙제와 행동력 등은 이 창에서 바꾸지 않으므로 다른 편집으로 보지 않는다.
        let seen = Game {
            name: now.name.clone(),
            reset_time: now.reset_time.clone(),
            weekly_reset_day: now.weekly_reset_day,
            monthly_reset_time: now.monthly_reset_time.clone(),
            biweekly_anchor: now.biweekly_anchor,
            paused: now.paused,
            paused_until: now.paused_until,
            icon: now.icon.clone(),
            ..Game::default()
        };
        let proposed = Game {
            name: game.name.clone(),
            reset_time: game.reset_time.clone(),
            weekly_reset_day: game.weekly_reset_day,
            monthly_reset_time: game.monthly_reset_time.clone(),
            biweekly_anchor: game.biweekly_anchor,
            paused: game.paused,
            paused_until: game.paused_until,
            icon: game.icon.clone(),
            ..Game::default()
        };
        let mark = Box::new((seen, current_launch, proposed, self.launch.clone()));
        if clash && self.warned.as_ref() != Some(&mark) {
            (self.warned, self.error) = (Some(mark), Some(clashed()));
            return Outcome::Stay;
        }
        // 쉬거나 꺼내면 보던 게임과 알림도 함께 바뀌므로 메뉴에서 한 것처럼 따로 한다.
        let (until, was, rests) = (game.paused_until, now.is_paused(state.now), game.is_paused(state.now));
        if was != rests {
            (game.paused, game.paused_until) = (now.paused, now.paused_until);
        }
        if game != now {
            state.update_game(&id, |old| *old = game);
        }
        if rests && !was {
            state.pause_until(&id, until);
        } else if was && !rests {
            state.resume_game(&id);
        }
        // 창에서 바꾸지 않았으면 그 사이 명령줄에서 정한 것을 둔다.
        if self.opened.as_ref().is_none_or(|opened| opened.form.launch != self.launch) {
            state.set_launch_path(&id, self.launch.as_deref());
        }
        Outcome::Close
    }

    fn draw(&self, sheet: &mut Sheet) -> (Area, i32) {
        sheet.label(tr!("게임 이름", "Game name"));
        sheet.field(Field::Name, &self.name, &self.hint(Field::Name));
        sheet.gap(14.0);
        self.draw_icon(sheet);
        sheet.gap(14.0);
        sheet.label(tr!("일일 초기화 시각 (24시간제, 예: 05:00)", "Daily reset time (24-hour, e.g. 05:00)"));
        sheet.field(Field::Time, &self.time, &self.hint(Field::Time));
        sheet.gap(14.0);
        sheet.label(tr!("주간 초기화 요일", "Weekly reset day"));
        // 월요일부터 늘어놓는다.
        let days = [1, 2, 3, 4, 5, 6, 0].map(|i| {
            let day = Weekday::ALL[i];
            (weekday_name(i), day == self.weekday, FormAction::Weekday(day))
        });
        sheet.choices(&days);
        sheet.gap(14.0);
        self.draw_periods(sheet);
        sheet.gap(14.0);
        self.draw_launch(sheet);
        if self.id.is_some() {
            sheet.gap(8.0);
            self.draw_pause(sheet);
        }
        sheet.error(self.error.as_deref());
        sheet.buttons(None, tr!("취소", "Cancel"), (tr!("저장", "Save"), Style::Accent));
        STILL
    }

    /// 월간 초기화 시각과 격주 기준일. 비워 둘 때가 많아 한 줄에 둔다.
    fn draw_periods(&self, sheet: &mut Sheet) {
        let (whole, top, gap) = ((sheet.x, sheet.w), sheet.y, sheet.ui.px(10.0));
        sheet.w = (sheet.w - gap) / 2;
        for (label, field, text) in [
            (tr!("월간 초기화 시각", "Monthly reset time"), Field::Monthly, &self.monthly),
            (tr!("격주 기준일", "Biweekly ref. date"), Field::Anchor, &self.anchor),
        ] {
            sheet.y = top;
            sheet.label(label);
            sheet.field(field, text, &self.hint(field));
            sheet.x += sheet.w + gap;
        }
        (sheet.x, sheet.w) = whole;
    }

    /// 쉬게 하는 체크와, 켜면 그 오른쪽에 나오는 복귀일.
    fn draw_pause(&self, sheet: &mut Sheet) {
        let (top, whole, field) = (sheet.y, sheet.w, sheet.ui.px(146.0));
        if self.paused {
            sheet.w -= field + sheet.ui.px(8.0);
        }
        sheet.gap(2.0);
        sheet.check(self.paused, tr!("잠시 쉬기 (보관)", "Pause this game"), FormAction::TogglePause);
        sheet.gap(2.0);
        sheet.w = whole;
        if self.paused {
            let area = Area { x: sheet.x + whole - field, y: top, w: field, h: sheet.ui.px(32.0) };
            sheet.ui.field(area, &self.until, &self.hint(Field::Return), typed(Field::Return));
        }
    }
}
impl GameForm {
    /// 지금 보일 아이콘과 바꾸는 버튼.
    fn draw_icon(&self, sheet: &mut Sheet) {
        sheet.label(tr!("아이콘 (선택)", "Icon (optional)"));
        let row = sheet.row(44.0);
        let tile = Area { w: row.h, ..row };
        let (preset_id, icon) = (self.preset_id.clone(), self.icon.clone());
        let game = Game { name: self.name.clone(), preset_id, icon, ..Game::default() };
        sheet.ui.game_icon(tile, 11.0, 18.0, &game);
        let mut x = tile.right() + sheet.ui.px(12.0);
        let pick = (
            tr!("그림 고르기…", "Choose image…"),
            FormAction::PickIcon,
            tr!("PNG나 JPG. 가운데를 정사각형으로 잘라 써요", "PNG or JPG. The center is cropped to a square"),
        );
        let clear = (
            tr!("지우기", "Clear"),
            FormAction::ClearIcon,
            tr!("올린 그림을 빼고 원래 아이콘으로", "Remove your image and use the original icon"),
        );
        for (label, action, tip) in std::iter::once(pick).chain(self.icon.is_some().then_some(clear)) {
            let (w, h) = (sheet.ui.button_width(label, 13.0, Style::Plain, 14.0), sheet.ui.px(31.3));
            let area = Area { x, w, ..row }.center(w, h);
            sheet.ui.button(area, (label, 13.0), Style::Plain, form(action), tip);
            x += w + sheet.ui.px(6.0);
        }
    }
}

impl GameForm {
    /// 실행할 파일의 이름과 바꾸는 버튼. 전체 경로는 설명으로 보인다.
    fn draw_launch(&self, sheet: &mut Sheet) {
        sheet.label(tr!("실행 파일 (선택, 이 PC에만 저장)", "Program (optional, saved on this PC only)"));
        let row = sheet.row(31.3);
        let tips = (
            tr!(
                "게임의 .exe나 바로 가기(.lnk). 정해 두면 카드에 실행 버튼이 생겨요",
                "The game's .exe or shortcut (.lnk). Adds a launch button to the card"
            ),
            tr!("실행 버튼을 없애기. 파일은 그대로예요", "Remove the launch button. The file isn't touched"),
        );
        sheet.program(row, self.launch(), tips);
    }
}

/// 게임을 지우기 전에 묻는 창. 숙제와 달리 되돌릴 수 없다.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoveForm {
    id: Id,
    text: String,
}

impl RemoveForm {
    pub fn new(state: &State, id: &str) -> Option<Self> {
        let game = state.game(id)?;
        let text = trf!(
            "'{}' 게임과 숙제 {}개를 삭제할까요?\n되돌릴 수 없어요.",
            "Delete '{}' and its tasks ({})?\nThis can't be undone.",
            game.name,
            game.tasks.len()
        );
        Some(Self { id: id.into(), text })
    }

    fn act(&mut self, action: &FormAction, state: &mut State) -> Outcome {
        if *action != FormAction::Submit {
            return Outcome::Stay;
        }
        state.remove_game(&self.id);
        Outcome::Close
    }

    fn draw(&self, sheet: &mut Sheet) -> (Area, i32) {
        sheet.note(&self.text, 13.0, theme::text());
        sheet.buttons(None, tr!("취소", "Cancel"), (tr!("삭제", "Delete"), Style::Danger));
        STILL
    }
}

// ───── 템플릿 ─────

/// 템플릿의 게임 하나에서 가져올 숙제.
#[derive(Clone, Debug, PartialEq)]
struct PresetRow {
    /// 이미 추가한 게임. 빠진 숙제만 고를 수 있다.
    added: bool,
    /// 추가했지만 보관해 두고 쉬는 게임
    paused: bool,
    /// 그 게임에 이미 있는 숙제. `GamePreset::all`의 순서를 따른다.
    owned: Vec<bool>,
    chosen: Vec<bool>,
}

fn preset_game<'a>(state: &'a State, preset: &GamePreset) -> Option<&'a Game> {
    state.data.games.iter().find(|g| g.preset_id.as_ref() == Some(&preset.id))
}

impl PresetRow {
    fn new(preset: &GamePreset, game: Option<&Game>, now: DateTime) -> Self {
        let owned: Vec<_> = preset.all().map(|task| game.is_some_and(|game| task.is_in(game))).collect();
        let paused = game.is_some_and(|game| game.is_paused(now));
        Self { added: game.is_some(), paused, chosen: vec![false; owned.len()], owned }
    }

    fn missing(&self) -> usize {
        self.owned.iter().filter(|owned| !**owned).count()
    }

    fn count(&self) -> usize {
        self.chosen.iter().filter(|chosen| **chosen).count()
    }

    fn is_full(&self) -> bool {
        self.count() == self.missing()
    }

    fn choose_all(&mut self, on: bool) {
        self.chosen = self.owned.iter().map(|owned| on && !owned).collect();
    }
}

/// 모두가 함께 쓰는 템플릿에서 게임과 숙제를 골라 온다. 가져온 뒤에는 저마다 고쳐 쓴다.
#[derive(Clone, Debug, PartialEq)]
pub struct PresetForm {
    /// 창에 보이는 목록. `rows`는 이 순서를 따른다.
    templates: Arc<Templates>,
    rows: Vec<PresetRow>,
    /// 숙제를 펼쳐 보는 게임
    open: Option<usize>,
    /// 이 게임의 빠진 숙제만 고르는 창이면 그 자리
    only: Option<usize>,
    /// 고른 것을 넣지 못한 까닭
    error: Option<String>,
}

impl PresetForm {
    pub fn new(state: &State) -> Self {
        let templates = state.templates.clone();
        let rows = templates
            .games
            .iter()
            .map(|preset| PresetRow::new(preset, preset_game(state, preset), state.now))
            .collect();
        Self { templates, rows, open: None, only: None, error: None }
    }

    /// 창을 연 사이 템플릿이 바뀌었을 때. 남아 있는 게임과 숙제는 골라 둔 대로 둔다.
    pub fn renew(&mut self, state: &State) {
        let mut new = Self::new(state);
        let place = |old: usize| new.templates.games.iter().position(|p| p.id == self.templates.games[old].id);
        let (open, only) = (self.open.and_then(place), self.only.and_then(place));
        if self.only.is_some() && only.is_none() {
            // 고르던 템플릿이 없어졌으면 보고 있던 것으로 마저 고르게 둔다.
            return;
        }
        for (preset, row) in new.templates.games.iter().zip(&mut new.rows) {
            let Some(at) = self.templates.games.iter().position(|p| p.id == preset.id) else { continue };
            let (old, before) = (&self.templates.games[at], &self.rows[at]);
            // 통째로 고른 게임에는 새로 더해진 숙제도 넣는다.
            let all = !before.added && before.count() > 0 && before.is_full();
            for (t, task) in preset.all().enumerate().filter(|(t, _)| !row.owned[*t]) {
                let was = old.all().position(|old| old.id == task.id).is_some_and(|t| before.chosen[t]);
                row.chosen[t] = all || was;
            }
        }
        *self = Self { open, only, ..new };
    }

    /// 템플릿에는 있는데 이 게임에는 없는 숙제를 고르는 창. 새로 더해진 숙제는 미리 골라 둔다. 그런 것이 없으면 None.
    pub fn missing(state: &State, id: &str) -> Option<Self> {
        let game = state.game(id)?;
        let index = state.templates.games.iter().position(|preset| game.preset_id.as_ref() == Some(&preset.id))?;
        let preset = &state.templates.games[index];
        // 같은 프리셋의 게임이 둘이면 앞의 것에만 넣는다.
        let first = preset_game(state, preset).is_some_and(|first| first.id == id);
        let mut form = Self { open: Some(index), only: Some(index), ..Self::new(state) };
        let fresh = state.fresh(game);
        form.rows[index].chosen = preset.all().map(|task| fresh.iter().any(|t| t.id == task.id)).collect();
        (first && form.rows[index].missing() > 0).then_some(form)
    }

    /// "모두 선택"이 고르는 줄. 이미 추가한 게임은 하나씩 펼쳐서만 고른다.
    fn all(&mut self) -> impl Iterator<Item = &mut PresetRow> {
        let only = self.only;
        let picks = move |(i, row): &(usize, &mut PresetRow)| only.map_or(!row.added, |only| only == *i);
        self.rows.iter_mut().enumerate().filter(picks).map(|(_, row)| row)
    }

    fn is_all(&self) -> bool {
        self.clone().all().all(|row| row.is_full())
    }

    fn toggle(&mut self, index: usize) {
        self.open = (self.open != Some(index)).then_some(index);
    }

    fn act(&mut self, action: &FormAction, state: &mut State) -> Outcome {
        self.error = None;
        match action {
            FormAction::TogglePreset(i) if self.rows[*i].added => self.toggle(*i),
            FormAction::TogglePreset(i) => {
                let on = !self.rows[*i].is_full();
                self.rows[*i].choose_all(on);
            }
            FormAction::OpenPreset(i) => self.toggle(*i),
            FormAction::TogglePresetTask(i, task) => self.rows[*i].chosen[*task] ^= true,
            FormAction::TogglePresets => {
                // 전부 선택돼 있으면 전부 해제한다.
                let on = !self.is_all();
                self.all().for_each(|row| row.choose_all(on));
            }
            FormAction::CustomGame => return Outcome::Replace(Box::new(Form::Game(GameForm::add()))),
            FormAction::Submit => return self.submit(state),
            _ => {}
        }
        Outcome::Stay
    }

    /// 고른 일정이 넣을 게임의 시각으로도 시작한 뒤에 끝나는지. 하나라도 아니면 아무것도 넣지 않는다.
    fn check(&self, state: &State) -> Result<(), dobongque_core::Invalid> {
        for (preset, row) in self.templates.games.iter().zip(&self.rows) {
            let new = preset.create_game_with(|_| false);
            let game = preset_game(state, preset).unwrap_or(&new);
            let picked = preset.all().zip(&row.chosen).filter(|(task, chosen)| **chosen && !task.is_in(game));
            picked.map(|(task, _)| task.create_task()).try_for_each(|task| check_event(game, &task))?;
        }
        Ok(())
    }

    fn submit(&mut self, state: &mut State) -> Outcome {
        if let Err(error) = self.check(state) {
            self.error = Some(error.0);
            return Outcome::Stay;
        }
        let (mut games, mut grown) = (Vec::new(), Vec::new());
        for (preset, row) in self.templates.games.iter().zip(&self.rows).filter(|(_, row)| row.count() > 0) {
            // 창을 연 사이 동기화로 게임이나 숙제가 생겼을 수 있으므로 지금 있는 것을 다시 본다.
            let game = preset_game(state, preset);
            let picked = preset.all().zip(&row.chosen).filter(|(_, chosen)| **chosen).map(|(task, _)| task);
            let tasks: Vec<_> = picked.filter(|task| !game.is_some_and(|game| task.is_in(game))).collect();
            match game.map(|game| game.id.clone()) {
                Some(id) => {
                    let tasks: Vec<_> = tasks.into_iter().map(|task| task.create_task()).collect();
                    let added = !tasks.is_empty();
                    if added {
                        state.add_tasks(&id, tasks);
                        grown.push(id.clone());
                    }
                    state.see_template(&id);
                }
                None => games.push(preset.create_game_with(|task| tasks.iter().any(|t| t.name == task.name))),
            }
        }
        // 보관해 둔 게임에 숙제를 더했으면 다시 하려는 것이다.
        state.resume_games(&grown);
        if !games.is_empty() {
            state.add_games(games);
        } else if let Some(id) = grown.first() {
            state.show_game(id);
        } else {
            // 아무것도 고르지 않았으면 창을 그대로 둔다.
            return Outcome::Stay;
        }
        Outcome::Close
    }

    fn draw(&self, look: &Look, sheet: &mut Sheet) -> (Area, i32) {
        let head = sheet.row(23.0);
        let title = if self.only.is_some() {
            tr!("추가할 숙제를 선택하세요", "Choose tasks to add")
        } else {
            tr!("추가할 게임을 선택하세요", "Choose games to add")
        };
        sheet.ui.text(head, Align::Left, title, Font::new(13.0), theme::sub());
        let label =
            if self.is_all() { tr!("모두 해제", "Uncheck all") } else { tr!("모두 선택", "Select all") };
        let w = sheet.ui.button_width(label, 11.0, Style::Plain, 10.0);
        let all = Area { x: head.right() - w, w, ..head };
        sheet.ui.button(all, (label, 11.0), Style::Plain, form(FormAction::TogglePresets), "");
        sheet.gap(10.0);

        let mut foot = sheet.ui.px(14.0) + sheet.ui.px(31.3) + sheet.ui.px(16.0);
        if let Some(error) = &self.error {
            let mark = sheet.ui.mark();
            foot += sheet.ui.px(10.0) + sheet.ui.paragraph(sheet.x, 0, sheet.w, error, Font::new(13.0), theme::error());
            sheet.ui.rewind(mark);
        }
        let scrolled = sheet.list(look, foot, |sheet| self.draw_list(sheet));
        sheet.gap(-2.0);
        sheet.error(self.error.as_deref());
        let custom = (tr!("목록에 없는 게임 직접 입력", "Add a game not listed"), Style::Plain, FormAction::CustomGame);
        sheet.buttons(
            self.only.is_none().then_some(custom),
            tr!("취소", "Cancel"),
            (tr!("추가", "Add"), Style::Accent),
        );
        scrolled
    }

    fn draw_list(&self, sheet: &mut Sheet) {
        // 새로 고를 수 있는 게임을 먼저, 더 가져올 것이 없는 게임을 맨 아래에 둔다.
        let mut listed: Vec<_> = self.templates.games.iter().zip(&self.rows).enumerate().collect();
        listed.sort_by_key(|(_, (_, row))| (row.missing() == 0, row.added));
        for (i, (preset, row)) in listed {
            if self.only.is_none_or(|only| only == i) {
                self.draw_preset(i, preset, row, sheet);
                if self.open == Some(i) {
                    Self::draw_tasks(i, preset, row, sheet);
                }
                sheet.gap(2.0);
            }
        }
    }

    fn draw_preset(&self, i: usize, preset: &GamePreset, preset_row: &PresetRow, sheet: &mut Sheet) {
        let (added, missing, count) = (preset_row.added, preset_row.missing(), preset_row.count());
        let (top, pad) = (sheet.y, sheet.ui.px(5.0));
        let icon = Area::new(sheet.x + sheet.ui.px(26.0), top + pad, sheet.ui.px(34.0), sheet.ui.px(34.0));
        let x = icon.right() + sheet.ui.px(10.0);
        let button = sheet.ui.px(28.0);
        let w = sheet.x + sheet.w - x - button;
        // 줄 높이를 알아야 바탕과 체크박스를 놓을 수 있으므로 글자를 먼저 재 둔다.
        let mark = sheet.ui.mark();
        let total = preset_row.owned.len();
        let amount =
            if count > 0 && !added && !preset_row.is_full() { format!("{count}/{total}") } else { total.to_string() };
        let mut detail = trf!("숙제 {amount}개 · 초기화 {}", "Tasks: {amount} · resets {}", preset.reset_time);
        if added {
            detail += if preset_row.paused {
                tr!(" · 보관 중", " · paused")
            } else {
                tr!(" · 이미 추가됨", " · already added")
            };
        }
        if added && missing > 0 {
            detail += &trf!(" · 빠진 숙제 {missing}개", " · {missing} not added");
        }
        // 안내는 처음 고를 때 보는 것이라 이미 추가한 게임은 펼쳤을 때만 보인다.
        if let Some(note) = preset.note.as_ref().filter(|_| !added || self.open == Some(i)) {
            detail += &format!("\n{note}");
        }
        let below = top + pad + sheet.ui.line(13.0) + sheet.ui.px(2.0);
        let used = sheet.ui.paragraph(x, below, w, &detail, Font::new(11.0), theme::sub());
        sheet.ui.rewind(mark);
        let row = Area::new(sheet.x, top, sheet.w, (below + used).max(icon.bottom()) + pad - top);
        if missing > 0 && sheet.ui.hot(row) {
            sheet.ui.fill(row, 7.0, theme::hover());
        }
        sheet.ui.faded(if missing > 0 { 1.0 } else { 0.45 }, |ui| {
            let side = ui.px(17.0);
            let boxed = Area { x: row.x, w: side, ..row }.center(side, side);
            if !added {
                ui.check_box(boxed.x, boxed.y, count > 0 && preset_row.is_full(), count as f32 / total as f32);
            }
            let game = Game { name: preset.name.clone(), preset_id: Some(preset.id.clone()), ..Game::default() };
            ui.game_icon(icon, 9.0, 15.0, &game);
            let name = Area::new(x, top + pad, w, ui.line(13.0));
            ui.text(name, Align::Left, &preset.name, Font::new(13.0).semibold(), theme::text());
            ui.paragraph(x, below, w, &detail, Font::new(11.0), theme::sub());
        });
        if missing > 0 && self.only.is_none() {
            sheet.ui.spot(row, form(FormAction::TogglePreset(i)), "");
            let open = self.open == Some(i);
            let area = Area { x: row.right() - button, w: button, ..row }.center(button, button);
            let glyph = if open { "\u{E70D}" } else { "\u{E76C}" };
            let tip = if open {
                tr!("숙제 접기", "Hide tasks")
            } else {
                tr!("숙제 골라서 추가", "Pick tasks to add")
            };
            sheet.ui.icon_button(area, (glyph, 10.0), theme::sub(), form(FormAction::OpenPreset(i)), tip);
        }
        sheet.y = row.bottom();
    }

    /// 펼친 게임의 숙제. 이미 있는 것은 빼고 보여 준다.
    fn draw_tasks(i: usize, preset: &GamePreset, row: &PresetRow, sheet: &mut Sheet) {
        for (t, task) in preset.all().enumerate().filter(|(t, _)| !row.owned[*t]) {
            let line = sheet.row(28.0);
            let left = sheet.ui.px(26.0);
            let line = Area { x: line.x + left, w: line.w - left, ..line };
            if sheet.ui.hot(line) {
                sheet.ui.fill(line, 7.0, theme::hover());
            }
            let side = sheet.ui.px(17.0);
            let boxed = Area { x: line.x + sheet.ui.px(8.0), w: side, ..line }.center(side, side);
            sheet.ui.check_box(boxed.x, boxed.y, row.chosen[t], 0.0);
            let mut kind = match task.end_date.map(DateTime::ymd) {
                Some((_, month, day)) => trf!("이벤트 · {month}/{day}까지", "Event · until {month}/{day}"),
                None => task.kind.label().to_owned(),
            };
            if task.target > 1 {
                kind += &trf!(" {}회", " {}×", task.target);
            }
            // 게임 설정과 따로 초기화되거나 먼저 마감되는 숙제는 고르기 전에 알린다.
            if let Some(day) = task.reset_weekday.filter(|_| task.kind == TaskKind::Weekly) {
                let day = weekday_name(day as usize);
                kind += &trf!(" · {day}요일", " · {day}");
            }
            if let Some(day) = task.reset_day.filter(|_| task.kind == TaskKind::Monthly) {
                kind += &trf!(" · {day}일", " · day {day}");
            }
            if let Some(minutes) = task.cutoff_minutes.filter(|_| task.kind != TaskKind::Season) {
                kind += &trf!(" · {minutes}분 전 마감", " · closes {minutes}m early");
            }
            if task.is_optional {
                kind += tr!(" · 부가", " · optional");
            }
            let x = boxed.right() + sheet.ui.px(9.0);
            let end = line.right() - sheet.ui.px(8.0);
            let used =
                sheet.ui.text(Area { x, w: end - x, ..line }, Align::Right, &kind, Font::new(11.0), theme::sub());
            let name = Area { x, w: end - x - used - sheet.ui.px(8.0), ..line };
            sheet.ui.text(name, Align::Left, &task.name, Font::new(12.5), theme::text());
            sheet.ui.spot(line, form(FormAction::TogglePresetTask(i, t)), "");
        }
    }
}

// ───── 리딤코드 ─────

/// 지금 쓸 수 있는 리딤코드. 복사해서 게임에 넣고, 쓴 것은 표시해 둔다.
#[derive(Clone, Debug, PartialEq)]
pub struct CodesForm {
    /// 이 게임의 것만. 없으면 쉬지 않는 모든 게임
    game: Option<Id>,
    /// 창을 열 때 이미 쓴 것. 아래에 두고, 창에서 표시한 것은 자리를 지킨다.
    used: Vec<(Id, String)>,
    /// 마지막으로 복사한 코드와 그때(밀리초). 그 줄의 버튼은 "썼어요"가 된다.
    pub copied: Option<(Id, String, u64)>,
}

/// 복사를 두 번 누른 것이 "썼어요"까지 누르지 않게 기다리는 시간 (밀리초)
const COPY_REST: u64 = 600;

impl CodesForm {
    pub fn new(state: &State, game: Option<Id>) -> Self {
        let used = |game: &Game| {
            let codes = state.codes(game).filter(|(_, used)| *used);
            codes.map(|(code, _)| (game.id.clone(), code.code.clone())).collect::<Vec<_>>()
        };
        Self { game, used: state.data.games.iter().flat_map(used).collect(), copied: None }
    }

    fn listed<'a>(&self, state: &'a State) -> Vec<(&'a Game, Vec<&'a RedeemCode>)> {
        let wanted = |game: &&Game| self.game.as_ref().map_or(!game.is_paused(state.now), |id| *id == game.id);
        let codes = |game: &'a Game| {
            let mut codes: Vec<_> = state.codes(game).map(|(code, _)| code).collect();
            codes.sort_by_key(|code| self.used.iter().any(|(id, used)| (id, used) == (&game.id, &code.code)));
            (game, codes)
        };
        state.data.games.iter().filter(wanted).map(codes).filter(|(_, codes)| !codes.is_empty()).collect()
    }

    fn act(&mut self, action: &FormAction, state: &mut State) -> Outcome {
        match action {
            FormAction::CopyCode(game, code) => match self.copied.take() {
                Some((g, c, at)) if (&g, &c) == (game, code) => {
                    if state.tick < at + COPY_REST {
                        self.copied = Some((g, c, at));
                    } else {
                        state.toggle_code(game, code);
                    }
                }
                _ => {
                    self.copied = Some((game.clone(), code.clone(), state.tick));
                    return Outcome::Copy(code.clone());
                }
            },
            FormAction::ToggleCode(game, code) => {
                self.copied = None;
                state.toggle_code(game, code);
            }
            FormAction::OpenCode(id, text) => {
                let found = state.game(id).and_then(|game| {
                    let (code, _) = state.codes(game).find(|(code, _)| code.code == *text)?;
                    redeem_url(game.preset_id.as_deref(), code)
                });
                if let Some(url) = found {
                    self.copied = Some((id.clone(), text.clone(), state.tick));
                    return Outcome::Exchange { code: text.clone(), url };
                }
            }
            FormAction::Submit => return Outcome::Close,
            _ => {}
        }
        Outcome::Stay
    }

    fn draw(&self, state: &State, look: &Look, sheet: &mut Sheet) -> (Area, i32) {
        let listed = self.listed(state);
        if listed.is_empty() {
            sheet.note(
                tr!(
                    "지금 쓸 수 있는 코드가 없어요. 새로 나오면 알려 드려요.",
                    "No codes available right now. We'll let you know when new ones appear."
                ),
                13.0,
                theme::sub(),
            );
        } else {
            let text = tr!(
                "복사해서 게임에 넣은 뒤 눌러서 표시해 두세요. '미확인'은 해외 목록에 올라온 것이라 안 될 수 있어요.",
                "Copy a code, redeem it in the game, then click to mark it. 'Unverified' codes come from community lists and may not work."
            );
            let copied = tr!(
                "복사했어요. 게임에 넣은 뒤 '썼어요'를 누르면 모든 기기에 표시돼요.",
                "Copied. After redeeming it, click 'Used' to mark it on all your devices."
            );
            // 복사하는 순간 아래 줄이 움직이지 않게 두 안내 중 큰 쪽의 자리를 잡아 둔다.
            let (top, mark) = (sheet.y, sheet.ui.mark());
            sheet.note(copied, 12.0, theme::sub());
            let short = sheet.y;
            sheet.ui.rewind(mark);
            sheet.y = top;
            if self.copied.is_some() {
                sheet.note(copied, 12.0, theme::accent());
                let now = sheet.ui.mark();
                sheet.y = top;
                sheet.note(text, 12.0, theme::sub());
                sheet.ui.rewind(now);
            } else {
                sheet.note(text, 12.0, theme::sub());
            }
            sheet.y = sheet.y.max(short);
        }
        sheet.gap(8.0);
        let foot = sheet.ui.px(16.0) + sheet.ui.px(31.3) + sheet.ui.px(16.0);
        let scrolled = sheet.list(look, foot, |sheet| {
            for (game, codes) in &listed {
                if self.game.is_none() {
                    let line = sheet.row(30.0);
                    let side = sheet.ui.px(18.0);
                    let icon = Area { w: side, ..line }.center(side, side);
                    sheet.ui.game_icon(icon, 5.0, 10.0, game);
                    let x = icon.right() + sheet.ui.px(8.0);
                    let name = Area { x, w: line.right() - x, ..line };
                    sheet.ui.text(name, Align::Left, &game.name, Font::new(13.0).semibold(), theme::text());
                }
                if let Some(how) = how_to_enter(game.preset_id.as_deref()) {
                    sheet.note(&trf!("넣는 곳: {how}", "Redeem at: {how}"), 11.0, theme::sub());
                    sheet.gap(4.0);
                }
                for code in codes {
                    self.draw_code(game, code, sheet);
                }
                sheet.gap(6.0);
            }
        });
        // 이 창에서는 고른 것을 바로 저장하므로 닫기만 둔다.
        sheet.gap(10.0);
        let row = sheet.row(31.3);
        let w = sheet.ui.button_width(tr!("닫기", "Close"), 13.0, Style::Plain, 14.0);
        let close = Area { x: row.right() - w, w, ..row };
        let sites = sources(listed.iter().flat_map(|(_, codes)| codes.iter().copied()));
        if !sites.is_empty() {
            let room = Area { w: row.w - w - sheet.ui.px(8.0), ..row };
            let text = trf!("코드 출처: {sites}", "Sources: {sites}");
            sheet.ui.text(room, Align::Left, &text, Font::new(11.0), theme::sub());
        }
        sheet.ui.button(close, (tr!("닫기", "Close"), 13.0), Style::Plain, form(FormAction::Cancel), "");
        scrolled
    }

    fn draw_code(&self, game: &Game, code: &RedeemCode, sheet: &mut Sheet) {
        let (used, pad) = (is_used(game, &code.code), sheet.ui.px(6.0));
        let (ui, top) = (&mut sheet.ui, sheet.y);
        let copied = self.copied.as_ref().is_some_and(|(id, text, _)| (id, text) == (&game.id, &code.code));
        let (label, look, tip) = if copied {
            (
                tr!("썼어요", "Used"),
                Style::Accent,
                tr!("게임에 넣었으면 눌러서 표시하기", "Click to mark it once redeemed"),
            )
        } else {
            (tr!("복사", "Copy"), Style::Link, tr!("코드를 클립보드에 복사", "Copy the code to the clipboard"))
        };
        let copy = ui.button_width(tr!("썼어요", "Used"), 12.0, Style::Accent, 8.0);
        let url = redeem_url(game.preset_id.as_deref(), code);
        let link = if url.is_some() {
            ui.button_width(tr!("교환", "Redeem"), 12.0, Style::Link, 8.0) + ui.px(2.0)
        } else {
            0
        };
        let x = sheet.x + pad + ui.px(17.0) + ui.px(10.0);
        let end = sheet.x + sheet.w - copy - link;
        // 줄 높이를 알아야 바탕을 놓을 수 있으므로 글자를 먼저 재 둔다.
        let mut detail = code.rewards.clone();
        if let Some(at) = code.expires_at {
            let until = trf!("{}까지", "Until {}", long_day(at.plus(-1)));
            detail = if detail.is_empty() { until } else { format!("{detail}\n{until}") };
        }
        let name = Area::new(x, top + pad, end - x, ui.line(13.0));
        let below = name.bottom() + ui.px(2.0);
        let mark = ui.mark();
        let used_h =
            if detail.is_empty() { 0 } else { ui.paragraph(x, below, end - x, &detail, Font::new(11.0), theme::sub()) };
        ui.rewind(mark);
        let row = Area::new(sheet.x, top, sheet.w, below + used_h + pad - top);
        if ui.hot(row) {
            ui.fill(row, 7.0, theme::hover());
        }
        let side = ui.px(17.0);
        ui.check_box(sheet.x + pad, name.center(side, side).y, used, 0.0);
        ui.faded(if used { 0.55 } else { 1.0 }, |ui| {
            let (tag, color) = if code.verified {
                (tr!("확인됨", "Verified"), theme::done())
            } else {
                (tr!("미확인", "Unverified"), theme::sub())
            };
            let font = Font::new(10.0).semibold();
            let tag_w = ui.pill_width(tag, font, 5.0);
            let room = Area { w: name.w - tag_w - ui.px(8.0), ..name };
            let wrote = ui.text(room, Align::Left, &code.code, Font::new(13.0).semibold().strike(used), theme::text());
            let pill = Area { x: x + wrote + ui.px(7.0), w: tag_w, ..name }.center(tag_w, ui.px(15.0));
            ui.pill(pill, 4.0, tag, font, color, color.with_alpha(0x30));
            if !detail.is_empty() {
                ui.paragraph(x, below, end - x, &detail, Font::new(11.0), theme::sub());
            }
        });
        let row_tip = if used {
            tr!("누르면 안 쓴 것으로 되돌리기", "Click to mark as unused")
        } else {
            tr!("게임에 넣었으면 눌러서 표시하기", "Click to mark it once redeemed")
        };
        ui.spot(row, form(FormAction::ToggleCode(game.id.clone(), code.code.clone())), row_tip);
        let button = Area { x: row.right() - copy, w: copy, ..row }.center(copy, ui.px(26.0));
        ui.button(button, (label, 12.0), look, form(FormAction::CopyCode(game.id.clone(), code.code.clone())), tip);
        if let Some(url) = url {
            let area = Area { x: button.x - link, w: link - ui.px(2.0), ..button };
            let action = form(FormAction::OpenCode(game.id.clone(), code.code.clone()));
            let tip = trf!(
                "코드를 복사하고 교환 페이지 열기\n{}",
                "Copy the code and open the redemption page\n{}",
                Address::parse(&url).map(|at| at.host).unwrap_or_default()
            );
            ui.button(area, (tr!("교환", "Redeem"), 12.0), Style::Link, action, tip);
        }
        sheet.y = row.bottom();
    }
}

// ───── 행동력 ─────

/// 게임에서 본 행동력을 적는 창.
#[derive(Clone, Debug, PartialEq)]
pub struct StaminaForm {
    game: Id,
    label: &'static str,
    count: String,
    max: String,
    /// 1이 차는 시간. "7:12"는 7분 12초
    pace: String,
    /// 언제 차는지 볼 값. 적는 동안만 쓰고 저장하지 않는다.
    goal: String,
    /// 한 번에 쓰는 양. 게임마다 다르다.
    spends: &'static [i32],
    /// 이미 적어 둔 것
    saved: Option<Stamina>,
    error: Option<String>,
}

/// 잘못 적은 칸과 그 설명.
type Wrong = (Field, &'static str);

impl StaminaForm {
    /// 행동력이 없는 게임이면 None.
    pub fn new(state: &State, id: &str) -> Option<Self> {
        let game = state.game(id)?;
        let kind = stamina::kind(game.preset_id.as_deref());
        if kind.is_none() && game.stamina.is_none() {
            return None;
        }
        let (max, seconds) = stamina::defaults(game);
        Some(Self {
            game: id.into(),
            label: kind.map_or(tr!("행동력", "Stamina"), |kind| kind.label),
            count: game.stamina.as_ref().map(|s| s.now(state.now).to_string()).unwrap_or_default(),
            max: max.map(|max| max.to_string()).unwrap_or_default(),
            pace: seconds.map(format_pace).unwrap_or_default(),
            goal: String::new(),
            spends: kind.or(stamina::kind(None)).map_or(&[], |kind| kind.spends),
            saved: game.stamina.clone(),
            error: None,
        })
    }

    fn hint(field: Field) -> &'static str {
        match field {
            Field::Count => tr!("예: 120", "e.g. 120"),
            Field::Max => tr!("예: 240", "e.g. 240"),
            Field::Pace => tr!("예: 6:00", "e.g. 6:00"),
            Field::Goal => tr!("예: 180", "e.g. 180"),
            _ => "",
        }
    }

    fn nudge(&mut self, field: Field, by: i32) -> bool {
        let slot = match field {
            Field::Count => &mut self.count,
            Field::Max => &mut self.max,
            Field::Goal => &mut self.goal,
            _ => return false,
        };
        *slot = (slot.trim().parse::<i32>().unwrap_or(0) + by).clamp(0, 9999).to_string();
        true
    }

    fn read_count(&self) -> Result<i32, Wrong> {
        self.count
            .trim()
            .parse()
            .map_err(|_| (Field::Count, tr!("지금 값을 숫자로 입력하세요.", "Enter the current value as a number.")))
    }

    fn read_max(&self) -> Result<i32, Wrong> {
        let max = self.max.trim().parse().ok().filter(|max| *max > 0);
        max.ok_or((Field::Max, tr!("최대를 1 이상으로 입력하세요.", "Enter a maximum of 1 or more.")))
    }

    fn read(&self, now: DateTime) -> Result<Stamina, Wrong> {
        let (count, max) = (self.read_count()?, self.read_max()?);
        let seconds = parse_pace(&self.pace).ok_or((
            Field::Pace,
            tr!(
                "1이 차는 시간을 6:00처럼 분:초로 입력하세요.",
                "Enter the time per point as minutes:seconds, like 6:00."
            ),
        ))?;
        Ok(Stamina { count, max, seconds, at: now }.following(self.saved.as_ref()))
    }

    /// 목표치까지 언제 차는지. 저장하기 전의 칸으로 계산한다.
    fn goal_text(&self, now: DateTime) -> String {
        if self.goal.trim().is_empty() {
            return tr!("모으려는 값을 적으면 언제 차는지 보여 드려요.", "Enter a target to see when you'll reach it.")
                .into();
        }
        let Ok(goal) = self.goal.trim().parse::<i32>() else {
            return tr!("목표치를 숫자로 입력하세요.", "Enter the target as a number.").into();
        };
        let Some(stamina) = self.read(now).ok().filter(|stamina| stamina.check().is_ok()) else {
            return tr!(
                "지금 값과 최대, 차는 시간을 먼저 적어 주세요.",
                "Fill in current, maximum and time per point first."
            )
            .into();
        };
        match stamina.reaches(goal) {
            None => tr!("최대보다 큰 값은 저절로 차지 않아요.", "It never refills past the maximum.").into(),
            Some(at) if at <= now => trf!("이미 {goal}만큼 있어요.", "You already have {goal}."),
            Some(at) => trf!("{} · {} 뒤", "{} · in {}", moment(at), format_remaining(at.since(now))),
        }
    }

    fn act(&mut self, action: &FormAction, state: &mut State) -> Outcome {
        let done = match action {
            FormAction::Spend(count) => self.read_count().map(|have| self.fill((have - count).max(0))),
            FormAction::SpendAll => Ok(self.fill(0)),
            FormAction::FillUp => self.read_max().map(|max| self.fill(max)),
            FormAction::Delete => Ok(self.save(None, state)),
            FormAction::Submit => self.read(state.now).map(|stamina| self.save(Some(stamina), state)),
            _ => Ok(Outcome::Stay),
        };
        done.unwrap_or_else(|(field, text)| {
            self.error = Some(text.into());
            Outcome::Focus(field)
        })
    }

    /// 버튼은 지금 값의 칸만 고친다. 이어서 누르거나 취소할 수 있게 저장은 따로 한다.
    fn fill(&mut self, count: i32) -> Outcome {
        (self.count, self.error) = (count.to_string(), None);
        Outcome::Stay
    }

    fn save(&self, stamina: Option<Stamina>, state: &mut State) -> Outcome {
        if !state.set_stamina(&self.game, stamina) {
            state.say(gone(), false);
        }
        Outcome::Close
    }

    fn draw(&self, state: &State, sheet: &mut Sheet) -> (Area, i32) {
        let name = state.game(&self.game).map_or("", |game| &game.name);
        sheet.note(
            &trf!(
                "{name}에서 지금 보이는 값을 적으면 가득 찰 때 알려 드려요.",
                "Enter the value you see in {name} and we'll let you know when it's full."
            ),
            13.0,
            theme::sub(),
        );
        sheet.gap(12.0);
        let (top, gap, whole) = (sheet.y, sheet.ui.px(10.0), (sheet.x, sheet.w));
        let w = (sheet.w - 2 * gap) / 3;
        let columns = [
            (tr!("지금", "Current"), Field::Count, &self.count),
            (tr!("최대", "Maximum"), Field::Max, &self.max),
            (tr!("1이 차는 시간", "Time per point"), Field::Pace, &self.pace),
        ];
        for (label, field, text) in columns {
            (sheet.y, sheet.w) = (top, w);
            sheet.label(label);
            sheet.field(field, text, Self::hint(field));
            sheet.x += w + gap;
        }
        (sheet.x, sheet.w) = whole;
        sheet.gap(8.0);
        let labels: Vec<_> = self.spends.iter().map(|count| (format!("−{count}"), *count)).collect();
        let mut choices: Vec<_> =
            labels.iter().map(|(label, count)| (label.as_str(), false, FormAction::Spend(*count))).collect();
        choices.extend([
            (tr!("0으로", "Zero"), false, FormAction::SpendAll),
            (tr!("가득", "Full"), false, FormAction::FillUp),
        ]);
        sheet.choices(&choices);
        let preview = self.read(state.now).ok().filter(|stamina| stamina.check().is_ok());
        sheet.gap(8.0);
        let text = preview.map_or(
            tr!("분:초로 적어요. 7:12는 7분 12초예요.", "Use minutes:seconds. 7:12 is 7 min 12 sec.").into(),
            |stamina| {
                let left = stamina.full_at().since(state.now);
                let full = stamina_full(&stamina, state.now);
                if left > 0 { trf!("{full} · {} 뒤", "{full} · in {}", format_remaining(left)) } else { full }
            },
        );
        sheet.note(&text, 11.5, theme::sub());
        sheet.gap(12.0);
        self.draw_goal(state.now, sheet);
        sheet.error(self.error.as_deref());
        let delete =
            self.saved.as_ref().map(|_| (tr!("그만 보기", "Stop tracking"), Style::Danger, FormAction::Delete));
        sheet.buttons(delete, tr!("취소", "Cancel"), (tr!("저장", "Save"), Style::Accent));
        STILL
    }

    /// 목표치를 적는 칸과 그 옆의 계산 결과.
    fn draw_goal(&self, now: DateTime, sheet: &mut Sheet) {
        let row = sheet.row(32.0);
        let ui = &mut sheet.ui;
        let used = ui.text(row, Align::Left, tr!("목표치", "Target"), Font::new(13.0), theme::sub()) + ui.px(8.0);
        let field = Area { x: row.x + used, w: ui.px(66.0), ..row };
        ui.field(field, &self.goal, Self::hint(Field::Goal), typed(Field::Goal));
        let x = field.right() + ui.px(10.0);
        let first = ui.items.len();
        let used = ui.paragraph(x, row.y, row.right() - x, &self.goal_text(now), Font::new(11.5), theme::sub());
        // 한 줄이든 두 줄이든 칸과 가운데를 맞춘다.
        let down = (row.h - used).max(0) / 2;
        ui.items[first..].iter_mut().for_each(|item| item.area.y += down);
    }
}

// ───── 서버 ─────

#[derive(Clone, PartialEq)]
pub struct ServerForm {
    url: String,
    user: String,
    password: String,
    /// 서버의 대답을 기다리는 중
    busy: bool,
    error: Option<String>,
}

/// 비밀번호가 기록에 남지 않게 한다.
impl std::fmt::Debug for ServerForm {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("ServerForm").field("busy", &self.busy).field("error", &self.error).finish_non_exhaustive()
    }
}

impl ServerForm {
    pub fn new(url: &str, user: &str) -> Self {
        Self { url: url.into(), user: user.into(), password: String::new(), busy: false, error: None }
    }

    fn hint(field: Field) -> &'static str {
        match field {
            Field::Server => "https://dobongque.example.com",
            Field::User => tr!("계정이 없는 이전 서버면 비워 두세요", "Leave blank for older servers without accounts"),
            _ => "",
        }
    }

    /// 연결하지 못했을 때 이유를 보여 주고 다시 적을 수 있게 한다.
    pub fn failed(&mut self, message: &str) {
        self.busy = false;
        self.error = Some(message.into());
    }

    fn act(&mut self, action: &FormAction) -> Outcome {
        match action {
            FormAction::Submit if !self.busy => {
                let url = address::complete(&self.url);
                if url.is_empty() || Address::parse(&url).is_none() {
                    self.failed(tr!(
                        "서버 주소를 확인하세요. (예: https://dobongque.example.com)",
                        "Check the server address. (e.g. https://dobongque.example.com)"
                    ));
                    return Outcome::Focus(Field::Server);
                }
                if self.password.is_empty() {
                    self.failed(tr!("비밀번호를 입력하세요.", "Enter your password."));
                    return Outcome::Focus(Field::Password);
                }
                (self.busy, self.error) = (true, None);
                let (user, password) = (self.user.trim().into(), self.password.clone());
                return Outcome::Connect { url, user, password };
            }
            FormAction::Disconnect => {
                // 연결하는 중이었으면 그 대답은 오지 않는다.
                (self.busy, self.error) = (false, None);
                return Outcome::Disconnect;
            }
            _ => {}
        }
        Outcome::Stay
    }

    fn draw(&self, state: &State, sheet: &mut Sheet) -> (Area, i32) {
        let text = tr!(
            "홈 서버에 연결하면 휴대폰 웹 화면과 숙제가 서로 맞춰져요. 서버에 연결되지 않을 때도 위젯은 그대로 쓸 수 있어요. 비밀번호는 같은 주소의 웹 화면 메뉴에서 바꿀 수 있어요.",
            "Connect to your home server to sync tasks with the web app on your phone. The widget still works while offline. You can change your password from the web app's menu."
        );
        sheet.note(text, 13.0, theme::sub());
        sheet.gap(12.0);
        sheet.label(tr!("서버 주소", "Server address"));
        sheet.field(Field::Server, &self.url, Self::hint(Field::Server));
        sheet.gap(14.0);
        sheet.label(tr!("아이디", "Username"));
        sheet.field(Field::User, &self.user, Self::hint(Field::User));
        sheet.gap(14.0);
        sheet.label(tr!("비밀번호", "Password"));
        sheet.field(Field::Password, &"●".repeat(self.password.chars().count().min(24)), "");
        sheet.gap(12.0);
        let (text, color) = match &self.error {
            _ if self.busy => (tr!("연결하는 중…", "Connecting…"), theme::sub()),
            Some(error) => (error.as_str(), theme::urgent()),
            None => (state.sync.tip.as_str(), theme::sub()),
        };
        sheet.note(text, 13.0, color);
        let connected = state.sync.state != SyncState::Off;
        let first = connected.then_some((tr!("연결 끊기", "Disconnect"), Style::Plain, FormAction::Disconnect));
        sheet.buttons(first, tr!("닫기", "Close"), (tr!("연결", "Connect"), Style::Accent));
        STILL
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::tools;
    use dobongque_core::ops::{GameOptions, TaskOptions};
    use dobongque_core::presets::PRESETS;
    use dobongque_core::sync::{SyncRequest, merge};
    use dobongque_core::time::{HOUR, MINUTE};
    use dobongque_core::{AppData, Homework};
    use std::collections::HashSet;

    const NOW: DateTime = DateTime::day(2026, 12, 24).plus(12 * HOUR);

    fn state() -> State {
        let task =
            Task { id: "t".into(), name: "주간 보스".into(), kind: TaskKind::Weekly, target: 3, ..Task::default() };
        let game = |id: &str, tasks| Game { id: id.into(), name: format!("게임 {id}"), tasks, ..Game::default() };
        State::new(AppData { games: vec![game("a", vec![task]), game("b", vec![])], ..AppData::default() }, NOW)
    }

    fn write(form: &mut Form, fields: &[(Field, &str)]) {
        for (field, text) in fields {
            form.set_text(*field, (*text).into());
        }
    }

    fn error(form: &Form) -> &str {
        match form {
            Form::Task(form) => form.error.as_deref(),
            Form::Game(form) => form.error.as_deref(),
            Form::Server(form) => form.error.as_deref(),
            Form::Stamina(form) => form.error.as_deref(),
            Form::Presets(_) | Form::Remove(_) | Form::Codes(_) => None,
        }
        .unwrap_or("")
    }

    fn edit_task(state: &State, id: &str) -> Form {
        Form::Task(TaskForm::edit(state, id).unwrap())
    }

    fn last(state: &State, game: &str) -> Task {
        state.game(game).unwrap().tasks.last().unwrap().clone()
    }

    #[test]
    fn 새_숙제는_이름_끝의_횟수를_읽는다() {
        let mut state = state();
        let mut form = Form::Task(TaskForm::add("b"));
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::Name));
        assert_eq!(error(&form), "이름을 입력하세요.");
        write(&mut form, &[(Field::Name, " 던전 3회 "), (Field::Time, "7:30")]);
        assert_eq!(form.text(Field::Target), "3");
        form.act(&FormAction::Kind(TaskKind::Weekly), &mut state);
        form.act(&FormAction::ToggleOptional, &mut state);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        let task = last(&state, "b");
        assert_eq!((task.name.as_str(), task.target, task.kind), ("던전", 3, TaskKind::Weekly));
        assert_eq!((task.reset_time_override.as_deref(), task.is_optional), (Some("07:30"), true));

        // 횟수를 직접 고르면 이름을 건드리지 않는다.
        let mut form = Form::Task(TaskForm::add("b"));
        write(&mut form, &[(Field::Name, "탐험 3회"), (Field::Target, "5"), (Field::Target, "")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        let first = &state.game("b").unwrap().tasks[0];
        assert_eq!((first.name.as_str(), first.target), ("탐험 3회", 5));
    }

    #[test]
    fn 고칠_때는_보이지_않는_항목을_남긴다() {
        let mut state = state();
        state.set_count("t", 2);
        state.update_task("t", |t| t.source_key = Some("k".into()));
        let mut form = Form::Task(TaskForm::edit(&state, "t").unwrap());
        assert_eq!((form.title(), form.text(Field::Name).as_str()), ("숙제 수정", "주간 보스"));
        form.act(&FormAction::Kind(TaskKind::Season), &mut state);
        write(&mut form, &[(Field::Start, "12/20"), (Field::End, "2026-12-19")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::End));
        write(&mut form, &[(Field::End, "1/7"), (Field::Url, "ftp://a.b")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::Url));
        assert_eq!(form.act(&FormAction::OpenUrl, &mut state), Outcome::Focus(Field::Url));
        write(&mut form, &[(Field::Url, " https://a.b/c ")]);
        assert_eq!(form.act(&FormAction::OpenUrl, &mut state), Outcome::OpenUrl("https://a.b/c".into()));
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        let task = last(&state, "a");
        assert_eq!(
            (task.start_date, task.end_date),
            (Some(DateTime::day(2026, 12, 20)), Some(DateTime::day(2027, 1, 7)))
        );
        assert_eq!((task.source_url.as_deref(), task.source_key.as_deref()), (Some("https://a.b/c"), Some("k")));
        assert_eq!(state.task("t").unwrap().count, 2);

        // 노트는 주기와 무관하게 저장하고, 비우면 지운다.
        let mut form = Form::Task(TaskForm::edit(&state, "t").unwrap());
        assert_eq!(form.act(&FormAction::OpenNote, &mut state), Outcome::Stay);
        write(&mut form, &[(Field::Note, " 2페이즈 주의\nhttps://youtu.be/abc?t=30 ")]);
        assert_eq!(form.act(&FormAction::OpenNote, &mut state), Outcome::OpenUrl("https://youtu.be/abc?t=30".into()));
        form.act(&FormAction::Kind(TaskKind::Weekly), &mut state);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        assert_eq!(last(&state, "a").note.as_deref(), Some("2페이즈 주의\nhttps://youtu.be/abc?t=30"));
        let mut form = Form::Task(TaskForm::edit(&state, "t").unwrap());
        write(&mut form, &[(Field::Note, "\n")]);
        form.act(&FormAction::Submit, &mut state);
        assert_eq!(last(&state, "a").note, None);

        // 영상 링크는 노트와 따로 저장하고 따로 지운다.
        state.update_task("t", |t| t.video = None);
        let mut form = Form::Task(TaskForm::edit(&state, "t").unwrap());
        assert_eq!(form.act(&FormAction::OpenVideo, &mut state), Outcome::Focus(Field::Video));
        write(&mut form, &[(Field::Video, "youtu.be/a"), (Field::Note, "회피")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::Video));
        write(&mut form, &[(Field::Video, " https://youtu.be/a ")]);
        assert_eq!(form.act(&FormAction::OpenVideo, &mut state), Outcome::OpenUrl("https://youtu.be/a".into()));
        form.act(&FormAction::Submit, &mut state);
        let saved = |state: &State| (last(state, "a").video, last(state, "a").note);
        assert_eq!(saved(&state), (Some("https://youtu.be/a".into()), Some("회피".into())));
        let mut form = Form::Task(TaskForm::edit(&state, "t").unwrap());
        write(&mut form, &[(Field::Video, "")]);
        form.act(&FormAction::Submit, &mut state);
        assert_eq!(saved(&state), (None, Some("회피".into())));

        // 전에 노트에 적은 유튜브 주소는 창을 열면 제 칸으로 나뉜다.
        state.update_task("t", |t| t.note = Some("회피\nhttps://youtu.be/b".into()));
        let mut form = Form::Task(TaskForm::edit(&state, "t").unwrap());
        assert_eq!((form.text(Field::Video), form.text(Field::Note)), ("https://youtu.be/b".into(), "회피".into()));
        form.act(&FormAction::Submit, &mut state);
        assert_eq!(saved(&state), (Some("https://youtu.be/b".into()), Some("회피".into())));

        // 창을 연 사이 지워졌으면 되살리지 않고 알린다.
        let mut form = Form::Task(TaskForm::edit(&state, "t").unwrap());
        state.remove_task("t");
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        assert!(state.game("a").unwrap().tasks.is_empty() && state.toast.as_ref().unwrap().text == gone());
        state.undo();
        let id = last(&state, "a").id;
        let mut form = Form::Task(TaskForm::edit(&state, &id).unwrap());
        assert_eq!(form.act(&FormAction::Delete, &mut state), Outcome::Close);
        assert!(state.game("a").unwrap().tasks.is_empty() && state.can_undo());
    }

    #[test]
    fn 종료일을_몇_주_뒤로_고르거나_하루씩_옮긴다() {
        let mut state = state();
        state.show_game("b");
        state.toggle_calendar();
        let mut form = Form::Task(TaskForm::event(&state));
        form.act(&FormAction::EndAfterWeeks(2), &mut state);
        assert_eq!(form.text(Field::End), "2027-01-07");
        write(&mut form, &[(Field::Start, "12/28"), (Field::Name, "행사")]);
        form.act(&FormAction::EndAfterWeeks(1), &mut state);
        assert_eq!(form.text(Field::End), "2027-01-04");
        assert!(form.nudge(Field::End, -1, NOW) && form.nudge(Field::Start, 5, NOW));
        assert_eq!((form.text(Field::Start), form.text(Field::End)), ("2027-01-02".into(), "2027-01-03".into()));
        write(&mut form, &[(Field::Anchor, "")]);
        assert!(form.nudge(Field::Anchor, 1, NOW) && form.text(Field::Anchor) == "2026-12-25");
        assert!(form.nudge(Field::Target, -1, NOW) && form.text(Field::Target) == "1");
        assert!(!form.nudge(Field::Name, 1, NOW));
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        // 추가한 일정이 보이는 달로 옮긴다.
        assert_eq!((state.month, last(&state, "b").kind), (DateTime::day(2027, 1, 1), TaskKind::Season));
        state.pick_day(DateTime::day(2027, 1, 9));
        assert_eq!(Form::Task(TaskForm::event(&state)).text(Field::Start), "2027-01-09");
    }

    #[test]
    fn 언제_초기화되는지_미리_보여_준다() {
        let state = state();
        let game = state.game("a");
        let mut form = TaskForm::add("a");
        assert_eq!(form.preview(game, NOW), "다음 초기화 12월 25일 (금) 05:00 · 17시간 뒤");
        form.time = "25:00".into();
        assert_eq!(form.preview(game, NOW), "");
        (form.kind, form.time) = (TaskKind::Season, String::new());
        assert!(form.preview(game, NOW).starts_with("기간을 비워 두면"));
        form.start = "12/20".into();
        assert_eq!(form.preview(game, NOW), "12월 20일 (일) 05:00 시작 · 종료일 없음");
        form.end = "12/27".into();
        assert_eq!(form.preview(game, NOW), "12월 20일 (일) 05:00 시작 → 12월 27일 (일) 05:00 종료 (7일간)");
        form.start.clear();
        assert_eq!(form.preview(game, NOW), "12월 27일 (일) 05:00 종료");
        // 프리셋의 횟수 숙제를 1회로 바꾸면 다음에 켤 때 돌아간다고 알려 준다.
        let (preset, counter) = PRESETS.iter().find_map(|p| Some((p, p.tasks.iter().find(|t| t.target > 1)?))).unwrap();
        let game = Game { preset_id: Some(preset.id.clone()), ..Game::default() };
        form.name = counter.name.clone();
        assert!(form.target_hint(Some(&game)).starts_with("기본 제공 숙제라"));
        form.target = 2;
        assert_eq!(form.target_hint(Some(&game)), "기간 안에 2번 하면 완료돼요");
    }

    #[test]
    fn 게임을_고르거나_직접_적어_추가한다() {
        let mut state = state();
        let mut form = Form::Presets(PresetForm::new(&state));
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Stay);
        form.act(&FormAction::TogglePreset(1), &mut state);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        assert_eq!(state.data.games[2].preset_id.as_ref(), Some(&PRESETS[1].id));
        let mut form = Form::Presets(PresetForm::new(&state));
        form.act(&FormAction::TogglePreset(1), &mut state);
        form.act(&FormAction::TogglePresets, &mut state);
        let Form::Presets(list) = &form else { unreachable!() };
        assert!(list.rows.iter().enumerate().all(|(i, row)| row.count() == if i == 1 { 0 } else { row.missing() }));
        form.act(&FormAction::TogglePresets, &mut state);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Stay);
        // 이미 다 가져온 게임은 새로 고를 게임의 아래에 둔다.
        let look = Look { scale: 1.0, max_height: 3000, ..Look::default() };
        let frame = form.draw(&state, &look, &mut tools());
        let place = |i| frame.place(&Action::Form(FormAction::TogglePreset(i)));
        assert!(place(1).is_none() && place(2).unwrap().y - place(0).unwrap().bottom() < 10);

        let Outcome::Replace(mut form) = form.act(&FormAction::CustomGame, &mut state) else { panic!() };
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::Name));
        write(&mut form, &[(Field::Name, "별빛"), (Field::Time, "24:00")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::Time));
        write(&mut form, &[(Field::Time, "4:00")]);
        form.act(&FormAction::Weekday(Weekday::Friday), &mut state);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        let game = state.data.games.last().unwrap().clone();
        assert_eq!(
            (game.name.as_str(), game.reset_time.as_str(), game.weekly_reset_day),
            ("별빛", "04:00", Weekday::Friday)
        );
        assert!(state.editing && state.selected == game.id);

        let mut form = Form::Game(GameForm::edit(&state, &game.id).unwrap());
        write(&mut form, &[(Field::Name, "달빛")]);
        form.act(&FormAction::Submit, &mut state);
        assert_eq!(state.game(&game.id).unwrap().name, "달빛");

        // 그림을 고르면 저장할 때 들어간다. 읽지 못한 그림은 이유만 보이고 고른 것을 지킨다.
        let edit = |state: &State| Form::Game(GameForm::edit(state, &game.id).unwrap());
        let mut form = edit(&state);
        assert_eq!(form.act(&FormAction::PickIcon, &mut state), Outcome::PickIcon);
        let Form::Game(picking) = &mut form else { unreachable!() };
        picking.picked(Ok("그림".into()));
        picking.picked(Err("읽지 못했어요".into()));
        assert!(picking.icon.as_deref() == Some("그림") && picking.error.is_some());
        assert_eq!(state.game(&game.id).unwrap().icon, None);
        form.act(&FormAction::Submit, &mut state);
        assert_eq!(state.game(&game.id).unwrap().icon.as_deref(), Some("그림"));
        let mut form = edit(&state);
        form.act(&FormAction::ClearIcon, &mut state);
        form.act(&FormAction::Submit, &mut state);
        assert_eq!(state.game(&game.id).unwrap().icon, None);
    }

    #[test]
    fn 게임마다_실행할_파일을_정한다() {
        let mut state = state();
        let edit = |state: &State| Form::Game(GameForm::edit(state, "a").unwrap());
        let look = Look { scale: 1.0, max_height: 900, ..Look::default() };
        let clear = Action::Form(FormAction::ClearLaunch);
        let mut form = edit(&state);
        assert!(form.draw(&state, &look, &mut tools()).place(&clear).is_none());
        assert_eq!(form.act(&FormAction::PickLaunch, &mut state), Outcome::PickLaunch);
        let Form::Game(picking) = &mut form else { unreachable!() };
        picking.picked_launch(Ok(r"C:\게임\게임.exe".into()));
        picking.picked_launch(Err("고를 수 없어요".into()));
        assert!(picking.launch() == Some(r"C:\게임\게임.exe") && picking.error.is_some());
        let frame = form.draw(&state, &look, &mut tools());
        assert!(frame.place(&clear).is_some());
        assert!(frame.spots.iter().any(|spot| spot.tip == r"C:\게임\게임.exe"));
        // 저장할 때 들어가고, 게임에는 적지 않는다.
        assert_eq!(state.launch_path("a"), None);
        form.act(&FormAction::Submit, &mut state);
        assert_eq!(state.launch_path("a"), Some(r"C:\게임\게임.exe"));
        assert!(!dobongque_core::json::to_wire(&state.data.games).contains("exe"));
        let mut form = edit(&state);
        form.act(&FormAction::ClearLaunch, &mut state);
        form.act(&FormAction::Submit, &mut state);
        assert!(state.data.launch_paths.is_empty());

        // 새 게임에도 바로 정할 수 있다.
        let mut form = GameForm::add();
        form.name = "새 게임".into();
        form.picked_launch(Ok(r"C:\b.lnk".into()));
        Form::Game(form).act(&FormAction::Submit, &mut state);
        assert_eq!(state.launch_path(&state.selected), Some(r"C:\b.lnk"));
    }

    #[test]
    fn 숙제마다_매크로를_정한다() {
        let mut state = state();
        let look = Look { scale: 1.0, max_height: 900, ..Look::default() };
        let clear = Action::Form(FormAction::ClearLaunch);
        let mut form = edit_task(&state, "t");
        assert!(form.draw(&state, &look, &mut tools()).place(&clear).is_none());
        assert_eq!(form.act(&FormAction::PickLaunch, &mut state), Outcome::PickLaunch);
        let pick = |form: &mut Form, path: Result<&str, &str>| {
            let Form::Task(picking) = form else { unreachable!() };
            picking.picked_launch(path.map(Into::into).map_err(Into::into));
        };
        pick(&mut form, Ok(r"C:\매크로\보스.lnk"));
        pick(&mut form, Err("고를 수 없어요"));
        assert_eq!(error(&form), "고를 수 없어요");
        let frame = form.draw(&state, &look, &mut tools());
        assert!(frame.place(&clear).is_some() && frame.spots.iter().any(|spot| spot.tip == r"C:\매크로\보스.lnk"));
        // 저장할 때 들어가고, 숙제에는 적지 않는다.
        assert_eq!(state.task_launch_path("t"), None);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        assert_eq!(state.task_launch_path("t"), Some(r"C:\매크로\보스.lnk"));
        assert!(!dobongque_core::json::to_wire(&state.data.games).contains("lnk"));

        // 창을 연 사이 명령줄에서 바꿨으면 그대로 두고, 창에서도 바꿨으면 한 번 묻는다.
        let mut same = edit_task(&state, "t");
        let mut other = edit_task(&state, "t");
        state.set_task_launch_path("t", Some(r"C:\b.lnk"));
        same.act(&FormAction::Submit, &mut state);
        assert_eq!(state.task_launch_path("t"), Some(r"C:\b.lnk"));
        other.act(&FormAction::ClearLaunch, &mut state);
        assert_eq!(other.act(&FormAction::Submit, &mut state), Outcome::Stay);
        assert_eq!((error(&other), state.task_launch_path("t")), (&*clashed(), Some(r"C:\b.lnk")));
        assert_eq!(other.act(&FormAction::Submit, &mut state), Outcome::Close);
        assert!(state.data.task_launch_paths.is_empty());

        // 새 숙제에도 바로 정할 수 있다.
        let mut form = Form::Task(TaskForm::add("b"));
        write(&mut form, &[(Field::Name, "새 숙제")]);
        pick(&mut form, Ok(r"C:\c.lnk"));
        form.act(&FormAction::Submit, &mut state);
        assert_eq!(state.task_launch_path(&last(&state, "b").id), Some(r"C:\c.lnk"));
    }

    #[test]
    fn 템플릿에서_숙제를_골라_추가한다() {
        let mut state = state();
        let mut form = Form::Presets(PresetForm::new(&state));
        // 펼쳐 보기만 해서는 고르지 않는다.
        form.act(&FormAction::OpenPreset(1), &mut state);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Stay);
        form.act(&FormAction::TogglePreset(1), &mut state);
        for task in 1..PRESETS[1].tasks.len() {
            form.act(&FormAction::TogglePresetTask(1, task), &mut state);
        }
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        let names = |state: &State, game: &str| {
            state.game(game).unwrap().tasks.iter().map(|t| t.name.clone()).collect::<Vec<_>>()
        };
        let id = state.data.games[2].id.clone();
        assert_eq!((names(&state, &id), &state.selected), (vec![PRESETS[1].tasks[0].name.to_owned()], &id));

        // 이미 추가한 게임을 누르면 펼쳐지고, 빠진 숙제만 더한다. "모두 선택"은 새 게임만 고른다.
        let mut form = Form::Presets(PresetForm::new(&state));
        form.act(&FormAction::TogglePreset(1), &mut state);
        form.act(&FormAction::TogglePresets, &mut state);
        form.act(&FormAction::TogglePresets, &mut state);
        let Form::Presets(list) = &form else { unreachable!() };
        assert!(list.open == Some(1) && list.rows.iter().all(|row| row.count() == 0));
        form.act(&FormAction::TogglePresetTask(1, 2), &mut state);
        // 창을 연 사이 다른 기기에서 같은 숙제를 넣었으면 겹쳐 넣지 않는다.
        state.add_task(&id, PRESETS[1].tasks[2].create_task());
        form.act(&FormAction::TogglePresetTask(1, 3), &mut state);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        let expected: Vec<_> = [0, 2, 3].map(|t| PRESETS[1].tasks[t].name.to_owned()).into();
        assert_eq!((names(&state, &id), state.data.games.len()), (expected, 3));

        // 게임 메뉴에서는 그 게임의 것만 고른다.
        assert!(PresetForm::missing(&state, "a").is_none());
        let mut form = Form::Presets(PresetForm::missing(&state, &id).unwrap());
        assert_eq!(form.title(), "숙제 추가");
        form.act(&FormAction::TogglePresets, &mut state);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        assert!(names(&state, &id).len() == PRESETS[1].tasks.len() && state.data.games.len() == 3);
        assert!(PresetForm::missing(&state, &id).is_none());
    }

    #[test]
    fn 템플릿의_이벤트도_골라_추가한다() {
        let (mut state, mut tools) = (state(), tools());
        state.add_games(vec![PRESETS[0].create_game()]);
        let game = state.data.games[2].id.clone();
        let mut templates = Templates::built_in().clone();
        for (id, key) in [(0, "a:1"), (1, "b:1")] {
            let event = |old| Ok(TaskOptions { name: "축제".into(), end_date: Some(NOW.date().plus_days(9)), ..old });
            templates.put_event(&PRESETS[id].id, key, event, NOW).unwrap();
        }
        state.templates = Arc::new(templates);
        // 이미 추가한 게임에서는 미리 골라 두고, 새 게임을 통째로 고르면 함께 들어간다.
        let mut only = Form::Presets(PresetForm::missing(&state, &game).unwrap());
        let look = Look { scale: 1.5, max_height: 900, ..Look::default() };
        let event = FormAction::TogglePresetTask(0, PRESETS[0].tasks.len());
        assert!(only.draw(&state, &look, &mut tools).place(&Action::Form(event)).is_some());
        assert_eq!(only.act(&FormAction::Submit, &mut state), Outcome::Close);
        let last = |state: &State, game: usize| {
            state.data.games[game].tasks.iter().find(|t| t.source_key.is_some()).cloned().unwrap()
        };
        let taken = last(&state, 2);
        assert_eq!(
            (taken.name.as_str(), taken.kind, taken.source_key.as_deref()),
            ("축제", TaskKind::Season, Some("a:1"))
        );
        assert!(PresetForm::missing(&state, &game).is_none());
        let mut all = Form::Presets(PresetForm::new(&state));
        all.act(&FormAction::TogglePreset(1), &mut state);
        assert_eq!(all.act(&FormAction::Submit, &mut state), Outcome::Close);
        assert_eq!(last(&state, 3).source_key.as_deref(), Some("b:1"));
        assert_eq!(state.data.games[3].tasks.len(), PRESETS[1].tasks.len() + 1);
    }

    #[test]
    fn 창을_연_사이_템플릿이_바뀌어도_고른_것을_지킨다() {
        let mut state = state();
        state.add_games(vec![PRESETS[0].create_game_with(|task| task.id == PRESETS[0].tasks[0].id)]);
        let game = state.data.games[2].id.clone();
        let mut form = PresetForm::new(&state);
        let mut only = PresetForm::missing(&state, &game).unwrap();
        for action in [FormAction::TogglePreset(1), FormAction::TogglePresetTask(2, 1), FormAction::OpenPreset(2)] {
            form.act(&action, &mut state);
        }
        only.act(&FormAction::TogglePresetTask(0, 1), &mut state);
        // 고르던 것보다 앞에 새 템플릿이 끼고, 다 고른 것과 일부만 고른 것에 숙제가 더해진다.
        let mut templates = Templates::built_in().clone();
        let new = |name: &str| TaskOptions::new(name, TaskKind::Daily);
        for id in 0..3 {
            templates.add_task(&PRESETS[id].id, new("새 숙제"), NOW).unwrap();
        }
        let made = templates.add(GameOptions::new("별빛"), None, vec![new("산책")]).unwrap().id.clone();
        templates.move_game(&made, 0).unwrap();
        state.templates = Arc::new(templates.clone());
        form.renew(&state);
        only.renew(&state);
        assert_eq!((form.open, only.open, only.only), (Some(3), Some(1), Some(1)));
        assert!(form.rows[0].count() == 0 && form.rows[2].is_full() && form.rows[3].count() == 1);
        assert_eq!(only.submit(&mut state), Outcome::Close);
        assert_eq!(state.game(&game).unwrap().tasks.len(), 2);
        // 하나라도 가져왔으면 나머지는 일부러 뺀 것이다.
        assert!(state.fresh(state.game(&game).unwrap()).is_empty());
        assert_eq!(form.submit(&mut state), Outcome::Close);
        let sizes: Vec<_> = state.data.games[3..].iter().map(|g| g.tasks.len()).collect();
        assert_eq!(sizes, [PRESETS[1].tasks.len() + 1, 1]);

        // 고르던 템플릿이 지워져도 보고 있던 것으로 마칠 수 있다.
        let mut only = PresetForm::missing(&state, &game).unwrap();
        only.act(&FormAction::TogglePresetTask(1, 2), &mut state);
        templates.remove(&PRESETS[0].id).unwrap();
        state.templates = Arc::new(templates);
        only.renew(&state);
        assert_eq!(only.submit(&mut state), Outcome::Close);
        assert_eq!(state.game(&game).unwrap().tasks.len(), 3);
    }

    fn with_codes(state: &mut State) {
        state.update_game("a", |game| game.preset_id = Some("harbor".into()));
        let code = |text: &str, url: Option<&str>| RedeemCode {
            code: text.into(),
            rewards: "젬 ×60".into(),
            verified: url.is_some(),
            added_at: None,
            expires_at: (text == "끝").then_some(NOW),
            url: url.map(Into::into),
            source: url.map(|_| "list.example".into()),
        };
        let mut templates = Templates::built_in().clone();
        let harbor = templates.games.iter_mut().find(|preset| preset.id == "harbor").unwrap();
        harbor.codes = vec![code("하나", Some("https://a.b/?code=1")), code("둘", None), code("끝", None)];
        state.templates = Arc::new(templates);
    }

    #[test]
    fn 리딤코드를_복사하고_쓴_것을_표시한다() {
        let (mut state, mut tools) = (state(), tools());
        with_codes(&mut state);
        let mut form = Form::Codes(CodesForm::new(&state, None));
        let used = |code: &str| FormAction::ToggleCode("a".into(), code.into());
        let look = Look { scale: 1.5, max_height: 900, ..Look::default() };
        let places = |form: &Form, state: &State, tools: &mut Tools| {
            let frame = form.draw(state, &look, tools);
            [used("하나"), used("둘"), used("끝")].map(|code| frame.place(&Action::Form(code)).map(|area| area.y))
        };
        let before = places(&form, &state, &mut tools);
        assert!(before[0] < before[1] && before[2].is_none(), "기한이 지난 코드는 보이지 않는다");
        assert!(tools.fonts.drawn().any(|text| text == "코드 출처: list.example"));
        let copy = FormAction::CopyCode("a".into(), "하나".into());
        assert_eq!(form.act(&copy, &mut state), Outcome::Copy("하나".into()));
        assert_eq!(places(&form, &state, &mut tools), before, "안내가 바뀌어도 줄은 움직이지 않는다");
        // 복사를 두 번 누른 것은 썼다고 치지 않고, 잠시 뒤에 한 번 더 누르면 표시한다.
        state.tick = 300;
        assert_eq!(form.act(&copy, &mut state), Outcome::Stay);
        assert_eq!(state.unused_codes(state.game("a").unwrap()), 2);
        state.tick = 5000;
        assert_eq!(form.act(&copy, &mut state), Outcome::Stay);
        assert_eq!(state.game("a").unwrap().used_codes, ["하나"]);
        // 표시한 코드는 다시 복사할 수 있고, 줄을 눌러 되돌린다.
        assert_eq!(form.act(&copy, &mut state), Outcome::Copy("하나".into()));
        form.act(&used("하나"), &mut state);
        assert!(state.game("a").unwrap().used_codes.is_empty());
        // 교환 페이지를 열 때도 코드를 복사하고, 넣고 나면 바로 표시할 수 있다.
        let open = |code: &str| FormAction::OpenCode("a".into(), code.into());
        let exchange = |code: &str, url: &str| Outcome::Exchange { code: code.into(), url: url.into() };
        assert_eq!(form.act(&open("하나"), &mut state), exchange("하나", "https://a.b/?code=1"));
        state.tick += 5000;
        assert_eq!((form.act(&copy, &mut state), state.game("a").unwrap().used_codes.len()), (Outcome::Stay, 1));
        form.act(&used("하나"), &mut state);
        // 코드에 주소가 없으면 게임의 공식 페이지를 연다.
        let page = "https://example.com/redeem?code=%EB%91%98";
        assert_eq!(form.act(&open("둘"), &mut state), exchange("둘", page));
        assert_eq!(form.act(&open("끝"), &mut state), Outcome::Stay);
        let frame = form.draw(&state, &look, &mut tools);
        assert!(["하나", "둘"].iter().all(|code| frame.place(&Action::Form(open(code))).is_some()));
        assert_eq!(
            (form.act(&used("하나"), &mut state), state.unused_codes(state.game("a").unwrap())),
            (Outcome::Stay, 1)
        );
        // 누른 줄은 그 자리에 있고, 다시 열면 아래로 간다.
        assert_eq!(places(&form, &state, &mut tools), before);
        let again = places(&Form::Codes(CodesForm::new(&state, Some("a".into()))), &state, &mut tools);
        assert!(again[0] > again[1]);
        form.act(&used("하나"), &mut state);
        assert!(state.game("a").unwrap().used_codes.is_empty());
        let frame = Form::Codes(CodesForm::new(&state, Some("b".into()))).draw(&state, &look, &mut tools);
        assert_eq!(frame.spots.len(), 1, "코드가 없으면 닫기만 있다");
        // 쉬는 게임의 코드는 모아 보는 창에서 빠진다.
        state.pause_game("a");
        assert_eq!(form.draw(&state, &look, &mut tools).spots.len(), 1);
        state.undo();
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
    }

    #[test]
    fn 행동력을_적고_지운다() {
        let mut state = state();
        state.update_game("a", |game| game.preset_id = Some("harbor".into()));
        let mut form = Form::Stamina(StaminaForm::new(&state, "a").unwrap());
        assert_eq!(
            (form.title(), form.text(Field::Max), form.text(Field::Pace)),
            ("항해력", "240".into(), "6:00".into())
        );
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::Count));
        assert_eq!(error(&form), "지금 값을 숫자로 입력하세요.");
        write(&mut form, &[(Field::Count, "199"), (Field::Pace, "6:99")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::Pace));
        write(&mut form, &[(Field::Pace, "6")]);
        assert!(form.nudge(Field::Count, 1, NOW) && !form.nudge(Field::Pace, 1, NOW));
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        let saved = state.game("a").unwrap().stamina.clone().unwrap();
        assert_eq!(saved, Stamina { count: 200, max: 240, seconds: 360, at: NOW });
        // 다시 열면 그 사이 찬 값이 들어 있다.
        state.now = NOW.plus(HOUR);
        let mut form = Form::Stamina(StaminaForm::new(&state, "a").unwrap());
        assert_eq!(form.text(Field::Count), "210");
        // 칸은 비었어도 0으로 하거나 채울 수 있고, 빼려면 지금 값이 있어야 한다.
        write(&mut form, &[(Field::Count, "")]);
        assert_eq!(form.act(&FormAction::Spend(10), &mut state), Outcome::Focus(Field::Count));
        assert_eq!(error(&form), "지금 값을 숫자로 입력하세요.");
        assert_eq!(form.act(&FormAction::FillUp, &mut state), Outcome::Stay);
        assert_eq!((form.text(Field::Count).as_str(), error(&form)), ("240", ""));
        write(&mut form, &[(Field::Max, "")]);
        assert_eq!(form.act(&FormAction::FillUp, &mut state), Outcome::Focus(Field::Max));
        assert_eq!((form.act(&FormAction::SpendAll, &mut state), form.text(Field::Count)), (Outcome::Stay, "0".into()));
        assert_eq!(form.act(&FormAction::Delete, &mut state), Outcome::Close);
        assert!(state.game("a").unwrap().stamina.is_none());
        // 직접 추가한 게임은 최대와 시간을 모두 적는다.
        assert_eq!(
            StaminaForm::new(&state, "b").unwrap().read(NOW),
            Err((Field::Count, "지금 값을 숫자로 입력하세요."))
        );
        state.update_game("b", |game| game.preset_id = Some("puzzle".into()));
        assert!(StaminaForm::new(&state, "b").is_none());
    }

    #[test]
    fn 목표치까지_언제_차는지_보여_준다() {
        let mut state = state();
        state.update_game("a", |game| game.preset_id = Some("galaxy".into()));
        let mut form = Form::Stamina(StaminaForm::new(&state, "a").unwrap());
        let goal = |form: &Form| {
            let Form::Stamina(form) = form else { panic!() };
            form.goal_text(NOW)
        };
        assert!(goal(&form).starts_with("모으려는 값을"));
        write(&mut form, &[(Field::Goal, "120")]);
        assert!(goal(&form).starts_with("지금 값과 최대"));
        write(&mut form, &[(Field::Count, "100"), (Field::Max, "135")]);
        assert_eq!(goal(&form), "12월 24일 (목) 14:00 · 2시간 뒤");
        for (text, expected) in [("90", "이미 90만큼 있어요."), ("136", "최대보다 큰"), ("많이", "목표치를 숫자로")]
        {
            write(&mut form, &[(Field::Goal, text)]);
            assert!(goal(&form).starts_with(expected), "{text}");
        }
        // 게임마다 한 번에 쓰는 만큼 빼는 버튼이 다르다.
        let mut tools = tools();
        let frame = form.draw(&state, &Look { scale: 1.5, max_height: 900, ..Look::default() }, &mut tools);
        let place = |count| frame.place(&Action::Form(FormAction::Spend(count)));
        assert!([12, 24, 36].iter().all(|count| place(*count).is_some()) && place(10).is_none());
        assert!(form.nudge(Field::Count, -1, NOW));
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        assert_eq!(state.game("a").unwrap().stamina.as_ref().unwrap().max, 135, "목표치는 저장하지 않는다");
    }

    #[test]
    fn 하루짜리_이벤트는_종료_시각을_따로_적는다() {
        let mut state = state();
        let mut form = Form::Task(TaskForm::event(&state));
        write(&mut form, &[(Field::Name, "행사"), (Field::Start, "12/26"), (Field::End, "12/26")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::EndTime));
        assert_eq!(error(&form), "종료일이 시작일과 같으면 종료 시각을 시작 시각보다 늦게 입력하세요.");
        // 비워 둔 종료 시각은 시작 시각을 따른다.
        assert_eq!(form.hint(Field::EndTime, &state), "05:00");
        write(&mut form, &[(Field::Time, "10:00"), (Field::EndTime, "9:00")]);
        assert_eq!(form.hint(Field::EndTime, &state), "10:00");
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::EndTime));
        write(&mut form, &[(Field::EndTime, "25:00")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::EndTime));
        assert_eq!(error(&form), "종료 시각은 00:00 ~ 23:59 형식으로 입력하세요. (예: 04:00)");
        write(&mut form, &[(Field::EndTime, "14:30")]);
        let preview = |form: &Form, state: &State| {
            let Form::Task(form) = form else { panic!() };
            form.preview(state.game("a"), NOW)
        };
        let day = "12월 26일 (토)";
        assert_eq!(preview(&form, &state), format!("{day} 10:00 시작 → 14:30 종료 (4시간 30분 동안)"));
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        let task = last(&state, "a");
        assert_eq!(
            (task.reset_time_override.as_deref(), task.end_time_override.as_deref()),
            (Some("10:00"), Some("14:30"))
        );
        assert_eq!(task.start_date, task.end_date);
        // 다시 열면 적은 대로 있고, 다른 주기로 바꿔도 보이지 않는 칸은 건드리지 않는다.
        let mut form = Form::Task(TaskForm::edit(&state, &task.id).unwrap());
        assert_eq!((form.text(Field::Time), form.text(Field::EndTime)), ("10:00".into(), "14:30".into()));
        write(&mut form, &[(Field::End, "12/25")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close, "해를 적지 않으면 다음 해로 읽는다");
        assert_eq!(last(&state, "a").end_date, Some(DateTime::day(2027, 12, 25)));
        write(&mut form, &[(Field::End, "2026-12-25")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::End));
        assert!(error(&form).starts_with("종료일은 시작일 이후로"));
    }

    #[test]
    fn 시즌을_일일로_바꿔도_저장한_파일을_모두_읽는다() {
        let mut state = state();
        let mut form = Form::Task(TaskForm::event(&state));
        let fields = [
            (Field::Name, "행사"),
            (Field::Start, "2027-01-02"),
            (Field::End, "2027-01-02"),
            (Field::Time, "16:00"),
            (Field::EndTime, "18:00"),
        ];
        write(&mut form, &fields);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        let id = last(&state, "a").id;
        let mut form = Form::Task(TaskForm::edit(&state, &id).unwrap());
        form.act(&FormAction::Kind(TaskKind::Daily), &mut state);
        write(&mut form, &[(Field::Time, "19:00")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        // 숨은 기간은 남겨 두지만 일일 숙제에는 쓰지 않는다. `dq.exe`와 서버도 같은 검사로 읽는다.
        let task = state.task(&id).unwrap().task.clone();
        let kept = (task.kind, task.reset_time_override.as_deref(), task.end_time_override.as_deref());
        assert_eq!(kept, (TaskKind::Daily, Some("19:00"), Some("18:00")));
        assert_eq!(task.start_date, Some(DateTime::day(2027, 1, 2)));
        assert!(Homework::open(&mut state.data).is_ok());
        let request = SyncRequest { basis: None, games: state.data.games.clone(), ..SyncRequest::default() };
        assert!(merge("s", vec![], &HashSet::new(), request).is_ok());

        // 시즌으로 되돌릴 때는 실제로 저장할 값 전체를 본다.
        let mut form = Form::Task(TaskForm::edit(&state, &id).unwrap());
        form.act(&FormAction::Kind(TaskKind::Season), &mut state);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::EndTime));
        assert_eq!((error(&form), state.task(&id).unwrap().task.kind), (reversed(), TaskKind::Daily));
        write(&mut form, &[(Field::EndTime, "20:00")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        assert_eq!(state.task(&id).unwrap().task.kind, TaskKind::Season);
    }

    #[test]
    fn 게임_시각을_바꿔_일정이_뒤집히면_저장하지_않는다() {
        let mut state = state();
        let mut form = Form::Task(TaskForm::event(&state));
        write(
            &mut form,
            &[(Field::Name, "행사"), (Field::Start, "12/26"), (Field::End, "12/26"), (Field::EndTime, "8:00")],
        );
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        let mut form = Form::Game(GameForm::edit(&state, "a").unwrap());
        write(&mut form, &[(Field::Name, "새 이름"), (Field::Time, "9:00")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::Time));
        assert!(error(&form).contains("'행사'"), "{}", error(&form));
        let game = state.game("a").unwrap();
        assert_eq!((game.name.as_str(), game.reset_time.as_str()), ("게임 a", "05:00"));
        write(&mut form, &[(Field::Time, "7:59")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        assert_eq!(state.game("a").unwrap().reset_time, "07:59");
    }

    #[test]
    fn 이_게임에서_뒤집히는_이벤트는_가져오지_않는다() {
        let mut state = state();
        // 이전 서버가 준 템플릿에는 뒤집힌 이벤트가 있을 수 있다.
        let mut templates = Templates::built_in().clone();
        let day = Some(NOW.date().plus_days(2));
        let put = |templates: &mut Templates, key: &str, end: &str| {
            let end_time_override = Some(end.to_owned());
            let edit =
                |old| Ok(TaskOptions { name: key.into(), start_date: day, end_date: day, end_time_override, ..old });
            templates.put_event(&PRESETS[0].id, key, edit, NOW).unwrap();
        };
        put(&mut templates, "낮", "23:00");
        state.add_games(vec![Game { reset_time: "23:30".into(), ..PRESETS[0].create_game() }]);
        let game = state.data.games[2].id.clone();
        let count = state.data.games[2].tasks.len();
        state.templates = Arc::new(templates);
        let mut form = Form::Presets(PresetForm::missing(&state, &game).unwrap());
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Stay);
        assert_eq!(state.game(&game).unwrap().tasks.len(), count, "하나라도 뒤집히면 아무것도 넣지 않는다");
        let Form::Presets(shown) = &form else { unreachable!() };
        assert!(shown.error.as_ref().unwrap().contains("'낮'"));
        let look = Look { scale: 1.0, max_height: 900, ..Look::default() };
        form.draw(&state, &look, &mut tools());
        // 게임 시각을 되돌리면 넣을 수 있다.
        state.update_game(&game, |game| game.reset_time = "04:00".into());
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        assert_eq!(state.game(&game).unwrap().tasks.len(), count + 1);
    }

    #[test]
    fn 쓴_행동력을_버튼으로_뺀다() {
        let mut state = state();
        state.set_stamina("a", Some(Stamina { count: 130, max: 240, seconds: 360, at: NOW }));
        let full = |state: &State| state.game("a").unwrap().stamina.as_ref().unwrap().full_at();
        let before = full(&state);
        // 140까지 차고 다시 2분이 지났다.
        state.now = NOW.plus(HOUR + 2 * MINUTE);
        let mut form = Form::Stamina(StaminaForm::new(&state, "a").unwrap());
        for (action, count) in [(FormAction::Spend(40), "100"), (FormAction::Spend(20), "80")] {
            assert_eq!((form.act(&action, &mut state), form.text(Field::Count).as_str()), (Outcome::Stay, count));
        }
        assert_eq!(full(&state), before, "저장하기 전에는 칸만 바뀐다");
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        assert_eq!(state.game("a").unwrap().stamina.as_ref().unwrap().now(state.now), 80);
        assert_eq!(full(&state), before.plus(60 * 6 * MINUTE), "쓴 60만큼만 늦어진다");

        // 가진 것보다 많이 빼면 0이다.
        let mut form = Form::Stamina(StaminaForm::new(&state, "a").unwrap());
        form.act(&FormAction::Spend(60), &mut state);
        assert_eq!(
            (form.act(&FormAction::Spend(60), &mut state), form.text(Field::Count)),
            (Outcome::Stay, "0".into())
        );
    }

    #[test]
    fn 이전_서버에는_아이디_없이_연결한다() {
        let mut state = state();
        let mut form = Form::Server(ServerForm::new("", ""));
        assert_eq!(form.first(), Some(FormAction::Type(Field::Server)));
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::Server));
        write(&mut form, &[(Field::Server, "https://home.example")]);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Focus(Field::Password));
        write(&mut form, &[(Field::Password, "비밀")]);
        let Outcome::Connect { url, user, password } = form.act(&FormAction::Submit, &mut state) else { panic!() };
        assert_eq!((url.as_str(), user.as_str(), password.as_str()), ("https://home.example", "", "비밀"));
        // 대답을 기다리는 동안 다시 보내지 않는다.
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Stay);
        assert!(!format!("{form:?}").contains("비밀"));
        let Form::Server(server) = &mut form else { unreachable!() };
        server.failed("아이디 또는 비밀번호가 틀렸습니다.");
        assert!(matches!(form.act(&FormAction::Submit, &mut state), Outcome::Connect { .. }));
        // 연결을 끊으면 기다리던 대답도 버리므로 바로 다시 연결할 수 있어야 한다.
        assert_eq!(form.act(&FormAction::Disconnect, &mut state), Outcome::Disconnect);
        assert!(matches!(form.act(&FormAction::Submit, &mut state), Outcome::Connect { .. }));
        assert_eq!(form.act(&FormAction::Cancel, &mut state), Outcome::Close);
    }

    #[test]
    fn 창마다_누를_수_있는_자리가_있다() {
        let (mut state, mut tools) = (state(), tools());
        let forms = [
            Form::Task(TaskForm::add("a")),
            Form::Task(TaskForm { launch: Some(r"C:\매크로.lnk".into()), ..TaskForm::edit(&state, "t").unwrap() }),
            Form::Task(TaskForm::event(&state)),
            Form::Game(GameForm { launch: Some(r"C:\게임.exe".into()), ..GameForm::edit(&state, "a").unwrap() }),
            Form::Presets(PresetForm::new(&state)),
            Form::Remove(RemoveForm::new(&state, "a").unwrap()),
            Form::Server(ServerForm::new("", "")),
            Form::Stamina(StaminaForm::new(&state, "a").unwrap()),
        ];
        let look = Look { scale: 1.5, max_height: 900, ..Look::default() };
        for mut form in forms {
            let frame = form.draw(&state, &look, &mut tools);
            assert!(frame.w > 400 && frame.h > 120 && frame.h <= 900, "{form:?}");
            for action in [form.first().unwrap_or(FormAction::TogglePresets), FormAction::Cancel, FormAction::Submit] {
                let area = frame.place(&Action::Form(action.clone())).unwrap_or_else(|| panic!("{action:?}"));
                assert!(area.x > 0 && area.right() < frame.w && area.bottom() < frame.h);
            }
            for spot in &frame.spots {
                assert!(spot.area.is_empty() || spot.area.right() <= frame.w && spot.area.bottom() <= frame.h);
            }
            form.act(&FormAction::Submit, &mut state);
        }
        let scrolled = Form::Presets(PresetForm::new(&state));
        let end = scrolled.draw(&state, &Look { scroll: 9999, max_height: 400, ..look }, &mut tools);
        assert!(end.max_scroll() > 0 && end.place(&Action::Scroll).is_some());
        let last = end.place(&form(FormAction::TogglePreset(PRESETS.len() - 1))).unwrap();
        assert!(last.bottom() <= end.view.bottom() && !last.is_empty());
    }

    #[test]
    fn 게임을_지우기_전에_묻는다() {
        let mut state = state();
        assert!(RemoveForm::new(&state, "없음").is_none());
        let mut form = Form::Remove(RemoveForm::new(&state, "a").unwrap());
        assert_eq!(form.first(), Some(FormAction::Cancel));
        assert_eq!(form.act(&FormAction::Cancel, &mut state), Outcome::Close);
        assert_eq!(state.data.games.len(), 2);
        assert_eq!(form.act(&FormAction::Submit, &mut state), Outcome::Close);
        assert!(state.game("a").is_none() && !state.can_undo());
    }
}
