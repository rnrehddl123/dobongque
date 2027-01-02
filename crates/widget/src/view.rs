//! 위젯 화면 한 장을 만든다: 제목 줄, 아이콘 줄, 게임 카드나 달력, 알림 줄.
//!
//! 상태를 읽기만 하므로 언제든 다시 불러도 된다. 높이는 내용에 맞추고, 화면보다 길면 가운데를 스크롤한다.

use crate::action::{Action, Menu};
use crate::calendar::{self, Bar, MAX_LANES, Week};
use crate::canvas::{Area, Color, Paint};
use crate::info::{self, Due, GameInfo, Section, TaskInfo, Today};
use crate::macros::Phase;
use crate::state::{Panel, State, SyncState};
use crate::strip::Tabs;
use crate::text::Font;
use crate::theme;
use crate::ui::{Align, Frame, STEPPER_HEIGHT, Stepper, Style, Tools, Ui};
use dobongque_core::input::MAX_TARGET;
use dobongque_core::stamina::{self, Stamina};
use dobongque_core::{DateTime, Game, TaskKind};
use std::borrow::Cow;

pub const WIDTH: f32 = 396.0;
/// 그림자가 번지는 바깥 여백
pub const MARGIN: f32 = 12.0;
/// 새 숙제의 이름 칸이 비어 있을 때의 안내
pub fn new_task_hint() -> &'static str {
    tr!("새 숙제 (예: 주간 보스 3회)", "New task (e.g. Weekly boss x3)")
}
/// 게임을 넘길 때 카드가 미끄러져 들어오는 거리
const SLIDE: f32 = 36.0;

/// 숙제 줄의 높이: 이름만, 꼬리표까지, 게임 이름과 기간까지
const ROW: f32 = 28.7;
const TAGGED_ROW: f32 = 44.7;
const EVENT_ROW: f32 = 45.3;
/// 기간까지 적는 줄에서 횟수 조각이 들어가는 셋째 줄의 높이
const EVENT_COUNT: f32 = 28.0;
/// 줄 안에서 이름과 둘째 줄이 놓이는 자리와 높이
const NAME: (f32, f32) = (5.0, 18.0);
const DETAIL: (f32, f32) = (25.3, 14.7);
/// 체크박스와 그 여백이 차지하는 폭
const CHECK: f32 = 32.0;
/// 편집 중에 줄 왼쪽의 손잡이와 오른쪽 버튼 하나의 폭
const GRIP: f32 = 18.0;
const EDIT_BUTTON: f32 = 22.0;
/// 이름과 그 옆에 적은 주기 사이
const TAG_GAP: f32 = 10.0;

/// 상태 말고 화면을 정하는 것.
#[derive(Clone, Copy, Default)]
pub struct Look<'a> {
    pub scale: f32,
    /// 모니터에 들어가는 가장 큰 높이 (화소)
    pub max_height: i32,
    pub pointer: Option<(i32, i32)>,
    pub scroll: i32,
    /// 직전 화면에 스크롤 막대가 있었으면 그 폭으로 먼저 그린다.
    pub had_scrollbar: bool,
    /// 아이콘 줄이 왼쪽으로 밀려난 거리
    pub strip: i32,
    /// 카드가 들어오는 중이면 (0에서 1까지의 진행, 오는 방향)
    pub slide: Option<(f32, i32)>,
    /// 끌어서 옮기는 게임이나 숙제의 ID
    pub dragged: Option<&'a str>,
    pub typing: Option<&'a Action>,
    /// 키보드로 옮겨 간 자리
    pub focus: Option<&'a Action>,
}

pub fn widget(state: &State, look: &Look, tools: &mut Tools) -> Frame {
    let games = GameInfo::all(&state.data.games, state.now);
    let ui = Ui::new(tools, look.scale, look.pointer, look.typing);
    View { ui, state, games: &games, dragged: look.dragged }.build(look)
}

struct View<'a> {
    ui: Ui<'a>,
    state: &'a State,
    games: &'a [GameInfo<'a>],
    dragged: Option<&'a str>,
}

impl<'a> View<'a> {
    fn build(mut self, look: &Look) -> Frame {
        let ui = &mut self.ui;
        let (w, margin) = (ui.px(WIDTH), ui.px(MARGIN));
        let edge = margin + ui.px(1.0);
        // 그림자, 바탕, 테두리. 높이는 다 쌓은 뒤에 정한다.
        let (body, drop) = (Area::new(margin, margin, w - 2 * margin, 0), ui.px(2.0));
        ui.shadow(Area::new(body.x + drop, body.y + drop, body.w, 0), 16.0, MARGIN, 0.5);
        ui.paint(body, [16.0; 4], Paint::Down(theme::body_top(), theme::body_bottom()));
        ui.outline(body, 16.0, 1.0, theme::body_edge());

        let (x, inner) = (edge, w - 2 * edge);
        let mut y = edge;
        let mut tabs = Tabs::default();
        y += self.header(x, y, inner);
        if !self.games.is_empty() {
            y += self.overall(x, y, inner);
            tabs = self.tabs(x, y, inner, look.strip);
            y = tabs.area.bottom() + self.ui.px(8.0);
        }
        let toast = if self.state.toast.is_some() { self.ui.px(34.0) + self.ui.px(10.0) } else { 0 };
        let running = if self.state.macros.running().is_some() { self.ui.px(30.0) + self.ui.px(8.0) } else { 0 };
        let room = (look.max_height - y - running - toast - edge).max(self.ui.px(60.0));
        let (view, content) = self.panel(look, Area::new(x, y, inner, room));
        y = view.bottom();
        if running > 0 {
            self.macro_line(x, y, inner);
            y += running;
        }
        if toast > 0 {
            self.toast(x, y, inner);
            y += toast;
        }
        let h = y + edge;
        // 한 동작에 자리가 여럿일 때도 테두리는 한 곳에만 그린다. 스크롤로 잘린 뒤의 자리다.
        if let Some(focus) = look.focus
            && let Some(spot) = self.ui.spots.iter().find(|spot| spot.keyboard(tabs.area) == Some(focus))
            && !spot.area.is_empty()
        {
            self.ui.outline(spot.area, 6.0, 1.5, theme::accent());
        }
        for item in &mut self.ui.items[..3] {
            item.area.h = h - 2 * margin;
        }
        Frame { w, h, items: self.ui.items, spots: self.ui.spots, view, content, field: self.ui.field, tabs }
    }

    // ───── 제목 줄 ─────

    fn header(&mut self, x: i32, y: i32, w: i32) -> i32 {
        let (state, today) = (self.state, Today::of(self.games));
        let ui = &mut self.ui;
        let h = ui.px(43.3);
        ui.spot(Area::new(x, y, w, h), Action::MoveWindow, "");
        let left = x + ui.px(16.0);
        let title = Area::new(left, y + ui.px(4.0), w, h - ui.px(4.0) + ui.px(1.0));
        let used = ui.text(title, Align::Left, tr!("도봉퀘", "DobongQue"), Font::new(16.0).bold(), theme::text());

        let summary = today.summary();
        if !summary.is_empty() {
            let font = Font::new(12.5);
            let (font, color) = if today.finished { (font.semibold(), theme::done()) } else { (font, theme::sub()) };
            let (pad, line) = (ui.px(6.0), ui.px(22.0));
            let area = Area::new(left + used + ui.px(3.0), y, ui.pill_width(&summary, font, 6.0), h + ui.px(3.0));
            let area = area.center(area.w, line);
            let mut color = color;
            if state.has_today() {
                if ui.hot(area) {
                    ui.fill(area, 6.0, theme::hover());
                    color = if today.finished { color } else { theme::text() };
                }
                ui.spot(
                    area,
                    Action::ShowToday,
                    tr!("모든 게임에서 오늘 할 숙제만 모아 보기", "Show only today's tasks from every game"),
                );
            }
            ui.text(Area::new(area.x + pad, area.y, area.w, area.h), Align::Left, &summary, font, color);
        }

        let data = &state.data;
        let mut buttons = vec![
            ("\u{E921}", theme::sub(), Action::HideWindow, tr!("트레이로 숨기기", "Hide to tray").into()),
            on(
                data.compact,
                "\u{E73F}",
                Action::ToggleCompact,
                tr!("접기: 게임 아이콘과 오늘 남은 개수만 보기", "Compact: only game icons and what's left today"),
            ),
            on(data.topmost, "\u{E718}", Action::ToggleTopmost, tr!("항상 위에 표시", "Always on top")),
            on(
                state.editing,
                "\u{E70F}",
                Action::ToggleEditing,
                if state.editing { tr!("편집 끝내기", "Finish editing") } else { tr!("편집", "Edit") },
            ),
            on(data.hide_done, "\u{ED1A}", Action::ToggleHideDone, tr!("완료한 숙제 숨기기", "Hide completed tasks")),
            on(
                state.panel() == Panel::Calendar,
                "\u{E787}",
                Action::ToggleCalendar,
                tr!("이벤트 달력: 시즌 숙제의 기간을 한눈에 보기", "Event calendar: see season task dates at a glance"),
            ),
        ];
        // 서버 동기화 상태는 연결했을 때만 보인다. 누르면 서버 연결 창이 열린다.
        let sync = match state.sync.state {
            SyncState::Off => None,
            SyncState::Synced => Some(theme::done()),
            SyncState::Syncing => Some(theme::accent()),
            SyncState::Offline | SyncState::NeedsLogin => Some(theme::urgent()),
        };
        buttons.extend(sync.map(|color| ("\u{E753}", color, Action::OpenServer, state.sync.tip.clone().into())));
        let side = ui.px(26.0);
        let mut area = Area::new(x + w - ui.px(8.0), y, side, h + ui.px(2.0)).center(side, side);
        for (glyph, color, action, tip) in buttons {
            // 달력·숨기기·편집과 창 제어를 구분한다.
            if action == Action::ToggleEditing {
                let gap = ui.px(10.0);
                ui.fill(Area::new(area.x - gap / 2, area.y + side / 4, ui.px(1.0), side / 2), 0.0, theme::line());
                area.x -= gap;
            }
            area.x -= side;
            if color == theme::accent() && action != Action::OpenServer {
                ui.fill(area.center(ui.px(24.0), ui.px(24.0)), 7.0, theme::soft(theme::accent()));
            }
            ui.icon_button(area, (glyph, 12.0), color, action, tip);
        }
        h
    }

    /// 모든 게임을 합친 오늘의 진행률.
    fn overall(&mut self, x: i32, y: i32, w: i32) -> i32 {
        let ui = &mut self.ui;
        let (pad, h) = (ui.px(16.0), ui.px(3.0));
        let fill = Paint::Across(theme::accent(), theme::done());
        ui.progress(Area::new(x + pad, y, w - 2 * pad, h), Today::of(self.games).progress(), fill);
        h + ui.px(10.0)
    }

    // ───── 아이콘 줄 ─────

    /// 오늘 모아보기와 게임 아이콘. 한 줄에 놓고, 많으면 옆으로 스크롤한다.
    fn tabs(&mut self, x: i32, y: i32, w: i32, scroll: i32) -> Tabs {
        let (cell_w, cell_h) = (self.ui.px(36.0), self.ui.px(42.0));
        let area = Area::new(x, y, w, cell_h);
        let clip = std::mem::replace(&mut self.ui.clip, area);
        let (first, chosen) = (self.state.has_today() as i32, self.state.position() as i32);
        let count = self.state.positions() as i32;
        // 한두 화소가 모자라 스크롤하게 되면 양 끝의 여백을 줄여 다 보이게 한다.
        let tight = (w - count * cell_w) / 2;
        let pad = if tight >= self.ui.px(4.0) { tight.min(self.ui.px(10.0)) } else { self.ui.px(10.0) };
        // 달력에는 모든 게임이 함께 보이므로 그 게임의 일정만 볼 때만 표시한다.
        let marked = if self.state.panel() == Panel::Calendar {
            let shown = self.state.calendar_game();
            self.games.iter().position(|g| Some(g.game.id.as_str()) == shown).map(|index| index as i32 + first)
        } else {
            Some(chosen)
        };
        for i in 0..count {
            let cell = Area::new(x + pad + i * cell_w - scroll, y, cell_w, cell_h);
            let shown = cell.intersect(area).w;
            if shown <= 0 {
                continue;
            }
            // 끝에 걸친 아이콘은 흐려지며 사라져서 옆에 더 있다는 것을 알린다.
            self.ui.opacity = 0.25 + 0.75 * shown as f32 / cell_w as f32;
            let side = self.ui.px(30.0);
            let tile = Area::new(cell.x + self.ui.px(3.0), cell.bottom() - self.ui.px(4.0) - side, side, side);
            if i < first {
                self.today_tab(cell, tile);
            } else {
                self.game_tab(&self.games[(i - first) as usize], cell, tile);
            }
            if marked == Some(i) {
                self.ui.outline(tile.inset(-self.ui.px(3.0)), 11.0, 2.0, theme::accent());
            }
            if i >= first {
                self.badges(&self.games[(i - first) as usize], tile);
            }
        }
        (self.ui.opacity, self.ui.clip) = (1.0, clip);
        Tabs { area, content: 2 * pad + count * cell_w, cell: cell_w, chosen: pad + chosen * cell_w }
    }

    fn today_tab(&mut self, cell: Area, tile: Area) {
        let ui = &mut self.ui;
        ui.fill(tile, 8.0, if ui.hot(cell) { theme::soft(theme::accent()) } else { theme::field() });
        ui.glyph(tile, "\u{E9D5}", 15.0, theme::accent());
        if self.state.panel() == Panel::Calendar && self.state.calendar_game().is_some() {
            ui.spot(cell, Action::ShowAllEvents, tr!("모든 게임의 일정 보기", "Show events from every game"));
        } else {
            ui.spot(cell, Action::ShowToday, tr!("오늘 할 숙제 모아 보기", "Show today's tasks"));
        }
    }

    fn dragging(&self, id: &str) -> f32 {
        if self.dragged == Some(id) { 0.45 } else { 1.0 }
    }

    fn game_tab(&mut self, info: &GameInfo, cell: Area, tile: Area) {
        let id = &info.game.id;
        // 주간·월간까지 다 끝낸 게임만 흐리게 한다.
        let finished = info.is_all_done() && !self.ui.hot(cell);
        let opacity = self.dragging(id) * if finished { 0.4 } else { 1.0 };
        let ui = &mut self.ui;
        ui.faded(opacity, |ui| ui.game_icon(tile, 8.0, 14.0, info.game));
        ui.menu(cell, Menu::Game(id.clone()));
        let mut tip = info.tip();
        if let Some(stamina) = &info.game.stamina {
            tip += &format!("\n{} {}", stamina_label(info.game), info::stamina_text(stamina, self.state.now));
        }
        let codes = self.state.unused_codes(info.game);
        if codes > 0 {
            tip += &trf!("\n안 쓴 리딤코드 {codes}개", "\nUnused redeem codes: {codes}");
        }
        if self.state.editing {
            tip.push_str(tr!("\n끌어서 순서 바꾸기", "\nDrag to reorder"));
        }
        if self.state.panel() == Panel::Calendar {
            let only = self.state.calendar_game() == Some(id);
            tip += if only {
                tr!("\n누르면 모든 게임의 일정 보기", "\nClick to show events from every game")
            } else {
                tr!("\n누르면 이 게임의 일정만 보기", "\nClick to show only this game's events")
            };
            ui.spot(cell, Action::FilterCalendar(id.clone()), tip);
        } else {
            ui.spot(cell, Action::ShowGame(id.clone()), tip);
        }
    }

    /// 오늘까지 할 중요 숙제 수, 다 했으면 초록 체크. 곧 끝나는 시즌 숙제가 있으면 주황 점.
    fn badges(&mut self, info: &GameInfo, tile: Area) {
        let opacity = self.dragging(&info.game.id);
        let ui = &mut self.ui;
        ui.faded(opacity, |ui| {
            let (side, edge) = (ui.px(16.0), ui.px(1.5));
            let (right, top) = (tile.right() + ui.px(6.0), tile.y - ui.px(7.0));
            let mut badge = |text: &str, font: Font, color, back| {
                let w = (ui.pill_width(text, font, 3.0) + 2 * edge).max(side);
                let area = Area::new(right - w, top, w, side);
                ui.fill(area, 8.0, theme::badge_edge());
                ui.pill(area.inset(edge), 6.5, text, font, color, back);
            };
            if info.remaining() > 0 {
                let (color, back) = if info.is_urgent() {
                    (theme::on_color(), theme::urgent())
                } else {
                    (theme::text(), theme::badge())
                };
                badge(&info.remaining().to_string(), Font::new(9.5).bold(), color, back);
            } else if info.is_today_done() {
                badge("\u{E73E}", Font::icon(8.0).bold(), theme::on_color(), theme::done());
            }
            if info.ending_soon() > 0 {
                let side = ui.px(12.0);
                let (right, bottom) = (tile.right() + ui.px(4.0), tile.bottom() + ui.px(3.0));
                let area = Area::new(right - side, bottom - side, side, side);
                ui.fill(area, 6.0, theme::badge_edge());
                ui.fill(area.inset(ui.px(2.0)), 4.0, theme::soon_dot());
            }
        });
    }

    // ───── 가운데 ─────

    /// 카드나 달력. `room` 안에 다 들어가지 않으면 스크롤한다. 보이는 자리와 내용의 높이를 돌려준다.
    fn panel(&mut self, look: &Look, room: Area) -> (Area, i32) {
        if self.state.panel() == Panel::Folded {
            return (Area { h: 0, ..room }, 0);
        }
        let first = self.ui.mark();
        let draw = |view: &mut Self, w: i32, scroll: i32| {
            view.ui.rewind(first);
            view.ui.pointer = look.pointer.filter(|at| room.contains(*at)).map(|(x, y)| (x, y + scroll));
            let h = view.content(look, Area { w, ..room });
            view.ui.pointer = look.pointer;
            h
        };
        // 줄 높이는 폭과 무관하다. 긴 목록을 스크롤할 때는 처음부터 막대 너비를 빼고 그려
        // 마우스를 움직일 때마다 전체 목록을 두 번 구성하지 않는다.
        let bar = self.ui.px(6.0);
        let narrow = look.had_scrollbar || look.scroll > 0;
        let initial = if narrow { look.scroll.max(0) } else { 0 };
        let content = draw(self, if narrow { room.w - bar } else { room.w }, initial);
        if content <= room.h {
            if narrow {
                draw(self, room.w, 0);
            }
            return (Area { h: content, ..room }, content);
        }
        let scroll = look.scroll.clamp(0, content - room.h);
        if !narrow || initial != scroll {
            draw(self, room.w - bar, scroll);
        }
        self.ui.shift(first, (0, -scroll), room);

        let thumb = (room.h as i64 * room.h as i64 / content as i64).max(self.ui.px(24.0).into()) as i32;
        let offset = scroll as i64 * (room.h - thumb) as i64 / (content - room.h) as i64;
        // 가는 막대를 잡기 쉽게 누르는 자리는 더 넓게 둔다.
        let track = Area::new(room.right() - self.ui.px(10.0), room.y, self.ui.px(10.0), room.h);
        let color = if self.ui.hot(track) { theme::scroll_hot() } else { theme::scroll() };
        self.ui.fill(Area::new(room.right() - bar, room.y + offset as i32, bar, thumb), 3.0, color);
        self.ui.spot(track, Action::Scroll, "");
        (room, content)
    }

    fn content(&mut self, look: &Look, room: Area) -> i32 {
        let pad = self.ui.px(10.0);
        let (x, w) = (room.x + pad, room.w - 2 * pad);
        let first = self.ui.mark();
        let panel = self.state.panel();
        // 모두 쉬고 있으면 아이콘 줄도 메뉴도 없으므로 여기에서 꺼낸다.
        let resting = if panel == Panel::Empty { self.state.paused().count() } else { 0 };
        let mut y = room.y;
        let slide = look.slide.filter(|_| matches!(panel, Panel::Game | Panel::Today));
        self.ui.opacity = slide.map_or(1.0, |(progress, _)| 0.2 + 0.8 * progress);
        y = match panel {
            Panel::Calendar => self.calendar(x, y, w),
            Panel::Today => self.today_card(x, y, w),
            Panel::Game => self.game_card(x, y, w),
            Panel::Empty | Panel::Folded => {
                y += self.ui.px(10.0);
                let line = Area::new(x, y, w, self.ui.line(13.0));
                let text = if resting > 0 {
                    tr!(
                        "모든 게임을 쉬고 있어요. 꺼내면 그대로 이어서 해요.",
                        "Every game is paused. Resume one to pick up where you left off."
                    )
                } else {
                    tr!(
                        "아직 게임이 없어요. 템플릿에서 골라 시작하세요.",
                        "No games yet. Pick one from the templates to start."
                    )
                };
                self.ui.text(line, Align::Center, text, Font::new(13.0), theme::sub());
                line.bottom() + self.ui.px(4.0)
            }
        };
        self.ui.opacity = 1.0;
        if let Some((progress, direction)) = slide {
            // 끝으로 갈수록 느려진다.
            let left = (1.0 - progress).powi(3);
            let by = self.ui.px(SLIDE * left) * direction;
            self.ui.shift(first, (by, 0), Area::new(x, room.y, w, y - room.y));
        }
        if resting > 0 {
            let area = Area::new(x, y + self.ui.px(8.0), w, self.ui.px(31.3));
            let label = trf!("보관한 게임 {resting}개 보기", "Show paused games ({resting})");
            self.ui.button(area, (&label, 13.0), Style::Accent, Action::OpenPaused, "");
            y = area.bottom();
        }
        if self.state.editing || panel == Panel::Empty {
            y += self.ui.px(8.0);
            let area = Area::new(x, y, w, self.ui.px(31.3));
            let style = if panel == Panel::Empty && resting == 0 { Style::Accent } else { Style::Plain };
            self.ui.button(area, (tr!("+ 게임 추가", "+ Add game"), 13.0), style, Action::AddGame, "");
            y = area.bottom();
        }
        if panel == Panel::Empty && resting == 0 && self.state.sync.state == SyncState::Off {
            // 다른 PC나 휴대폰에서 이미 쓰던 사람은 게임을 새로 고를 필요가 없다.
            let area = Area::new(x, y + self.ui.px(6.0), w, self.ui.px(31.3));
            let tip =
                tr!("서버에 로그인하면 쓰던 숙제를 그대로 가져와요", "Sign in to the server to bring back your tasks");
            self.ui.button(
                area,
                (tr!("쓰던 계정에서 불러오기", "Load from my account"), 13.0),
                Style::Plain,
                Action::OpenServer,
                tip,
            );
            y = area.bottom();
        }
        y + pad - room.y
    }

    /// 카드 맨 위의 제목과 오른쪽 버튼 사이에 들어가는 두 줄.
    fn title(&mut self, x: i32, y: i32, right: i32, name: &str, detail: &str) {
        let ui = &mut self.ui;
        let line = Area::new(x, y + ui.px(2.0), right - x, ui.line(14.5));
        ui.text(line, Align::Left, name, Font::new(14.5).semibold(), theme::text());
        let below = Area::new(x, line.bottom() + ui.px(2.0), right - x, ui.line(11.0));
        ui.text(below, Align::Left, detail, Font::new(11.0), theme::sub());
    }

    /// 오른쪽 끝부터 기호 버튼을 놓고 남은 자리의 끝을 돌려준다.
    fn buttons<T>(&mut self, area: Area, side: f32, buttons: &[(&str, f32, Action, T)]) -> i32
    where
        T: Clone + Into<Cow<'static, str>>,
    {
        let (w, h) = (self.ui.px(side), self.ui.px(26.0));
        let mut x = area.right();
        for (glyph, size, action, tip) in buttons {
            x -= w;
            let at = Area::new(x, area.y, w, area.h).center(w, h);
            self.ui.icon_button(at, (glyph, *size), theme::sub(), action.clone(), tip.clone());
        }
        x
    }

    /// 진행률 알약을 `right`에 붙여 놓고 그 왼쪽 끝을 돌려준다.
    fn progress_pill(&mut self, area: Area, right: i32, text: &str, finished: bool) -> i32 {
        let ui = &mut self.ui;
        let font = Font::new(11.5);
        let (font, color, back) = if finished {
            (font.bold(), theme::on_color(), theme::done())
        } else {
            (font, theme::sub(), theme::field())
        };
        let w = ui.pill_width(text, font, 9.0);
        let x = right - ui.px(4.0) - w;
        ui.pill(Area::new(x, area.y, w, area.h).center(w, ui.px(20.0)), 10.0, text, font, color, back);
        x - ui.px(6.0)
    }

    fn card_progress(&mut self, x: i32, y: i32, w: i32, amount: f32, finished: bool) -> i32 {
        let ui = &mut self.ui;
        let pad = ui.px(2.0);
        let area = Area::new(x + pad, y + ui.px(10.0), w - 2 * pad, ui.px(3.0));
        ui.progress(area, amount, Paint::Solid(if finished { theme::done() } else { theme::accent() }));
        area.bottom() + ui.px(6.0)
    }

    /// 구역의 제목 줄. `right`는 오른쪽 글자와 테두리 사이의 거리다.
    fn section(&mut self, area: Area, title: &str, color: Color, count: &str, right: f32) {
        self.section_with(area, (title, color), (count, theme::sub()), right);
    }

    fn section_with(&mut self, area: Area, (title, color): (&str, Color), (count, note): (&str, Color), right: f32) {
        let ui = &mut self.ui;
        let pad = ui.px(6.0);
        let (x, end) = (area.x + pad, area.right() - pad - ui.px(right));
        let used = ui.text(Area { x, w: end - x, ..area }, Align::Left, title, Font::new(11.5).semibold(), color);
        let count = ui.text(Area { x, w: end - x, ..area }, Align::Right, count, Font::new(11.0), note);
        let line = if color == theme::accent() { color.with_alpha(0x40) } else { theme::line() };
        let gap = ui.px(9.0);
        let (from, to) = (x + used + gap, end - if count > 0 { count + gap } else { 0 });
        let h = ui.px(1.0).max(1);
        if to > from {
            ui.fill(Area::new(from, area.y + (area.h - h) / 2 + h, to - from, h), 0.0, line);
        }
    }

    fn section_height(&self) -> i32 {
        self.ui.px(25.3)
    }

    // ───── 게임 카드 ─────

    fn game_card(&mut self, x: i32, y: i32, w: i32) -> i32 {
        let state = self.state;
        let Some(info) = self.games.iter().find(|g| g.game.id == state.selected) else { return y };
        let id = &info.game.id;
        let card = self.ui.card(x, y, w);
        let (x, w) = (x + self.ui.px(9.0), w - 2 * self.ui.px(9.0));
        let head = Area::new(x, y + self.ui.px(11.0), w, self.ui.px(40.0));
        self.ui.menu(head, Menu::Game(id.clone()));
        let icon = Area::new(x + self.ui.px(2.0), head.y, head.h, head.h);
        self.ui.game_icon(icon, 10.0, 18.0, info.game);
        self.ui.outline(icon, 10.0, 1.0, theme::icon_edge());
        let right = if state.editing {
            self.buttons(
                head,
                26.0,
                &[
                    ("\u{E74D}", 12.0, Action::DeleteGame(id.clone()), tr!("게임 삭제", "Delete game")),
                    ("\u{E713}", 12.0, Action::EditGame(id.clone()), tr!("게임 설정", "Game settings")),
                ],
            )
        } else {
            let mut buttons: Vec<(_, _, _, Cow<_>)> = vec![(
                "\u{E712}",
                12.0,
                Action::OpenGameMenu(id.clone()),
                tr!("모두 완료 / 해제 / 되돌리기", "Complete all / uncheck / undo").into(),
            )];
            if state.positions() > 1 {
                buttons.push(("\u{E76C}", 10.0, Action::Turn(1), tr!("다음 게임 (→)", "Next game (→)").into()));
                buttons.push(("\u{E76B}", 10.0, Action::Turn(-1), tr!("이전 게임 (←)", "Previous game (←)").into()));
            }
            if state.launch_path(id).is_some() {
                let tip = tr!("게임 실행", "Launch game").into();
                buttons.push(("\u{E7FC}", 13.0, Action::LaunchGame(id.clone()), tip));
            }
            if state.has_macros(id) {
                let tip = match state.macros_left(id).len() {
                    0 => tr!(
                        "매크로 일괄 실행\n매크로로 할 숙제가 남아 있지 않아요",
                        "Run macros\nNo macro tasks left to do"
                    )
                    .into(),
                    left => trf!(
                        "매크로 일괄 실행 · 남은 {left}개\n안 한 숙제만 위에서부터 하나씩 돌려요",
                        "Run macros · {left} left\nRuns unfinished tasks one by one from the top"
                    )
                    .into(),
                };
                buttons.push(("\u{E945}", 13.0, Action::RunGame(id.clone()), tip));
            }
            let right = self.buttons(head, 22.0, &buttons);
            // 버튼이 다 있으면 이름과 남은 시간이 잘리므로 "오늘"을 빼고 수만 적는다.
            let text = if buttons.len() > 4 && info.today > 0 {
                format!("{}/{}", info.today_done, info.today)
            } else {
                info.progress_text()
            };
            self.progress_pill(head, right, &text, info.is_today_done())
        };
        self.title(icon.right() + self.ui.px(10.0), head.y, right, &info.game.name, &info.reset_text());
        let mut y = self.card_progress(x, head.bottom(), w, info.progress(), info.is_today_done());
        if !state.editing {
            y = self.extras(info.game, x, y, w);
        }

        let gap = self.ui.px(4.0);
        let h = self.section_height();
        let done_of = |section: Section| {
            let (done, all) = info.section(section).fold((0, 0), |(d, n), t| (d + t.is_done() as i32, n + 1));
            (all > 0).then(|| format!("{done}/{all}"))
        };
        if let Some(count) = done_of(Section::Daily) {
            self.section(Area::new(x, y, w, h), tr!("일일 숙제", "Daily tasks"), theme::text(), &count, 19.0);
            y = self.rows(info.section(Section::Daily), x, y + h, w);
        }
        if let Some(count) = done_of(Section::Periodic) {
            y += gap;
            let area = Area::new(x, y, w, h);
            let open = state.periodic_open(id);
            let due =
                if open { 0 } else { info.section(Section::Periodic).filter(|t| t.due_today && !t.is_done()).count() };
            if !state.editing {
                let tip = if open {
                    tr!("주간·격주·월간 숙제 접기", "Hide weekly, biweekly and monthly tasks")
                } else {
                    tr!("주간·격주·월간 숙제 펼치기", "Show weekly, biweekly and monthly tasks")
                };
                self.fold_button(area, open, Action::TogglePeriodic(id.clone()), tip);
            }
            let count = if due > 0 { trf!("오늘 {due}개  ·  {count}", "{due} today  ·  {count}") } else { count };
            let color = if due > 0 { theme::soon() } else { theme::sub() };
            self.section_with(area, (info.periodic_title(), theme::accent()), (&count, color), 19.0);
            y += h;
            if open {
                y = self.rows(info.section(Section::Periodic), x, y, w);
            }
        }
        if info.tasks.is_empty() && !state.editing {
            let text = tr!("편집(연필) 버튼을 눌러 숙제를 추가하세요", "Click the edit (pencil) button to add tasks");
            y = self.remark(x, y + self.ui.px(2.0), w, text, 11.0, theme::sub()) + self.ui.px(2.0);
        }
        if info.is_all_done() && state.data.hide_done && !state.editing {
            y = self.remark(
                x,
                y + gap,
                w,
                tr!("중요 숙제를 모두 끝냈어요", "All important tasks are done"),
                12.0,
                theme::done(),
            ) + gap;
        }
        if let Some(count) = done_of(Section::Optional) {
            y += gap;
            // 접어도 제목 줄과 개수는 남는다. 편집 중에는 항상 펼친다.
            let open = state.editing || !state.data.hide_optional;
            let area = Area::new(x, y, w, h);
            if !state.editing {
                self.fold_button(
                    area,
                    open,
                    Action::ToggleOptionalList,
                    tr!("부가 숙제 접기 / 펼치기", "Hide / show optional tasks"),
                );
            }
            self.section(area, tr!("부가 숙제", "Optional tasks"), theme::sub(), &count, 19.0);
            y += h;
            if open {
                y = self.rows(info.section(Section::Optional), x, y, w);
            }
        }
        if info.section(Section::Season).next().is_some() {
            y = self.season(info, x, y + gap, w);
        }
        let fresh = if state.editing { vec![] } else { state.fresh(info.game) };
        if !fresh.is_empty() {
            let names: Vec<_> = fresh.iter().map(|task| task.name.as_str()).collect();
            y = self.fresh_line(id, &names, x, y + self.ui.px(8.0), w);
        }
        if state.editing {
            y = self.entry(x, y, w);
        }
        let bottom = y + self.ui.px(9.0);
        self.ui.close_card(card, bottom);
        bottom
    }

    /// 행동력과 리딤코드를 여는 한 줄. 둘 다 없는 게임이면 자리를 쓰지 않는다.
    fn extras(&mut self, game: &Game, x: i32, y: i32, w: i32) -> i32 {
        let (state, id) = (self.state, &game.id);
        // 직접 추가한 게임은 행동력이 있는지 모르므로 메뉴에서 적은 뒤에만 보인다.
        let known = game.preset_id.as_deref().and_then(|id| stamina::kind(Some(id)));
        let (codes, unused) = (state.codes(game).count(), state.unused_codes(game));
        if codes == 0 && known.is_none() && game.stamina.is_none() {
            return y;
        }
        let ui = &mut self.ui;
        let (pad, font) = (ui.px(2.0), Font::new(11.5).semibold());
        let row = Area::new(x + pad, y + ui.px(2.0), w - 2 * pad, ui.px(24.0));
        let mut end = row.right();
        if codes > 0 {
            let text = if unused > 0 {
                trf!("리딤코드 {unused}", "Codes {unused}")
            } else {
                tr!("리딤코드", "Redeem codes").into()
            };
            let (color, back) = if unused > 0 {
                (theme::accent(), theme::soft(theme::accent()))
            } else {
                (theme::sub(), theme::field())
            };
            let w = ui.pill_width(&text, font, 9.0);
            end -= w;
            let tip = if unused > 0 {
                trf!("안 쓴 코드 {unused}개 보기", "Show unused codes ({unused})")
            } else {
                tr!("모두 썼어요", "All used").into()
            };
            chip(ui, Area { x: end, w, ..row }, (&text, font), color, back, Action::OpenCodes(Some(id.clone())), tip);
            end -= ui.px(6.0);
        }
        let label = stamina_label(game);
        let (text, color, tip) = match &game.stamina {
            Some(stamina) => {
                let color = if stamina.is_nearly_full(state.now) { theme::soon() } else { theme::text() };
                let tip = trf!(
                    "{}\n누르면 쓴 만큼 빼거나 다시 적기",
                    "{}\nClick to subtract what you spent or enter it again",
                    info::stamina_full(stamina, state.now)
                );
                (format!("{label} {}", info::stamina_text(stamina, state.now)), color, tip)
            }
            None if known.is_some() => {
                let tip = tr!(
                    "게임에서 본 값을 적으면 가득 찰 때 알려 드려요",
                    "Enter the value from the game to get an alert when it's full"
                )
                .into();
                (format!("+ {label}"), theme::sub(), tip)
            }
            None => return row.bottom() + ui.px(4.0),
        };
        let area = Area { w: ui.pill_width(&text, font, 9.0).min(end - row.x), ..row };
        if let Some(stamina) = &game.stamina {
            // 찬 만큼 알약의 바탕을 칠한다. 글자는 그 위에 적는다.
            let tint = if stamina.is_nearly_full(state.now) { theme::soon() } else { theme::accent() };
            let filled = Area { w: (area.w as f32 * stamina.ratio(state.now)).round() as i32, ..area };
            let whole = ui.clip;
            ui.clip = filled.intersect(whole);
            ui.fill(area, 8.0, tint.with_alpha(0x33));
            ui.clip = whole;
        }
        chip(ui, area, (&text, font), color, theme::field(), Action::OpenStamina(id.clone()), tip);
        row.bottom() + ui.px(4.0)
    }

    /// 모아보기 아래쪽: 적어 둔 행동력을 먼저 차는 것부터, 그리고 안 쓴 리딤코드.
    fn all_extras(&mut self, x: i32, mut y: i32, w: i32) -> i32 {
        let state = self.state;
        let mut filling: Vec<(&Game, &Stamina)> =
            self.games.iter().filter_map(|g| Some((g.game, g.game.stamina.as_ref()?))).collect();
        filling.sort_by_key(|(_, stamina)| stamina.full_at());
        if !filling.is_empty() {
            let line = Area::new(x, y + self.ui.px(4.0), w, self.section_height());
            self.section(line, tr!("행동력", "Stamina"), theme::sub(), "", 0.0);
            y = line.bottom();
        }
        for (game, stamina) in filling {
            let ui = &mut self.ui;
            let row = Area::new(x, y, w, ui.px(26.0));
            if ui.hot(row) {
                ui.fill(row, 7.0, theme::hover());
            }
            let side = ui.px(16.0);
            let icon = Area { x: row.x + ui.px(6.0), w: side, ..row }.center(side, side);
            ui.game_icon(icon, 4.5, 9.0, game);
            let (left, right) = (icon.right() + ui.px(8.0), row.right() - ui.px(6.0));
            let color = if stamina.is_nearly_full(state.now) { theme::soon() } else { theme::sub() };
            let text = info::stamina_text(stamina, state.now);
            let rest = Area { x: left, w: right - left, ..row };
            let used = ui.text(rest, Align::Right, &text, Font::new(11.0), color);
            let name = format!("{} {}", game.name, stamina_label(game));
            ui.text(Area { w: rest.w - used - ui.px(8.0), ..rest }, Align::Left, &name, Font::new(12.0), theme::text());
            let tip = trf!(
                "{}\n누르면 쓴 만큼 빼거나 다시 적기",
                "{}\nClick to subtract what you spent or enter it again",
                info::stamina_full(stamina, state.now)
            );
            ui.spot(row, Action::OpenStamina(game.id.clone()), tip);
            y = row.bottom();
        }
        let codes: usize = self.games.iter().map(|g| state.unused_codes(g.game)).sum();
        if codes > 0 {
            let ui = &mut self.ui;
            let row = Area::new(x, y + ui.px(8.0), w, ui.px(30.0));
            let (back, font) = (theme::accent().with_alpha(0x1F), Font::new(12.0).semibold());
            let text = trf!("안 쓴 리딤코드 {codes}개 보기", "Show unused redeem codes ({codes})");
            chip(ui, row, (&text, font), theme::accent(), back, Action::OpenCodes(None), String::new());
            y = row.bottom();
        }
        y
    }

    /// 템플릿에 새로 더해진 숙제를 알린다. 저절로 넣지 않고, 누르면 고르는 창을 연다.
    fn fresh_line(&mut self, id: &str, names: &[&str], x: i32, y: i32, w: i32) -> i32 {
        let ui = &mut self.ui;
        let area = Area::new(x, y, w, ui.px(30.0));
        ui.fill(area, 8.0, theme::accent().with_alpha(0x1F));
        let side = ui.px(24.0);
        let close = Area { x: area.right() - ui.px(3.0) - side, w: side, ..area }.center(side, side);
        ui.icon_button(
            close,
            ("\u{E711}", 9.0),
            theme::sub(),
            Action::DismissFresh(id.into()),
            tr!("이 알림 치우기", "Dismiss"),
        );
        let label = tr!("추가", "Add");
        let button = ui.button_width(label, 12.0, Style::Link, 10.0);
        let button = Area { x: close.x - button, w: button, ..area }.center(button, ui.px(24.0));
        ui.button(button, (label, 12.0), Style::Link, Action::AddFromPreset(id.into()), "");
        let left = area.x + ui.px(10.0);
        let text = Area { x: left, w: button.x - left, ..area };
        ui.text(
            text,
            Align::Left,
            &trf!("템플릿에 새 숙제 {}개", "New in template: {}", names.len()),
            Font::new(12.0),
            theme::text(),
        );
        ui.note(text, names.join("\n"));
        area.bottom()
    }

    fn remark(&mut self, x: i32, y: i32, w: i32, text: &str, size: f32, color: Color) -> i32 {
        let pad = self.ui.px(6.0);
        let area = Area::new(x + pad, y, w - 2 * pad, self.ui.line(size));
        self.ui.text(area, Align::Left, text, Font::new(size), color);
        area.bottom()
    }

    /// 접고 펼치는 제목 줄의 오른쪽 끝에 붙는 화살표.
    fn fold_button(&mut self, area: Area, open: bool, action: Action, tip: &'static str) {
        if self.ui.hot(area) {
            self.ui.fill(area, 7.0, theme::hover());
        } else if !open {
            self.ui.fill(area, 7.0, theme::field());
        }
        self.chevron(area, open);
        self.ui.spot(area, action, tip);
    }

    fn chevron(&mut self, area: Area, open: bool) {
        let (right, w) = (area.right() - self.ui.px(8.0), self.ui.px(9.0));
        let glyph = if open { "\u{E70D}" } else { "\u{E76C}" };
        self.ui.glyph(Area::new(right - w, area.y + self.ui.px(1.0), w, area.h), glyph, 9.0, theme::sub());
    }

    /// 숙제 줄을 차례로 놓고 아래 끝을 돌려준다.
    fn rows<'t>(&mut self, tasks: impl Iterator<Item = &'t TaskInfo<'t>>, x: i32, mut y: i32, w: i32) -> i32 {
        for task in tasks {
            if self.state.shows(task) {
                y += self.task_row(task, x, y, w);
            }
        }
        y
    }

    /// 시즌 구역. 끝난 일정은 아래에 접어 둔다.
    fn season(&mut self, info: &GameInfo, x: i32, y: i32, w: i32) -> i32 {
        let area = Area::new(x, y, w, self.section_height());
        let active = info.section(Section::Season).filter(|t| t.is_active());
        let (done, all) = active.fold((0, 0), |(d, n), t| (d + t.is_done() as i32, n + 1));
        self.ui.note(
            area,
            tr!("기간을 정한 숙제는 달력에 표시되고 시작할 때 체크가 풀려요.\n기간이 없으면 새 시즌에 체크를 직접 풀어 주세요.", "Tasks with dates show on the calendar and uncheck when they start.\nWithout dates, uncheck them yourself each season."),
        );
        let soon = info.ending_soon();
        if soon > 0 {
            // 구역 이름 옆에 주황색으로 적어야 하므로 선은 그 뒤에서 시작한다.
            let ui = &mut self.ui;
            let (title, pad) = (ui.measure(tr!("시즌 숙제", "Season tasks"), Font::new(11.5).semibold()), ui.px(6.0));
            let name = Area::new(area.x + pad, area.y, title, area.h);
            ui.text(name, Align::Left, tr!("시즌 숙제", "Season tasks"), Font::new(11.5).semibold(), theme::sub());
            let x = name.right() + ui.px(1.0);
            let rest = Area::new(x, area.y, area.right() - x, area.h);
            self.section(
                rest,
                &trf!("곧 종료 {soon}", "Ending soon {soon}"),
                theme::soon(),
                &format!("{done}/{all}"),
                19.0,
            );
        } else {
            self.section(area, tr!("시즌 숙제", "Season tasks"), theme::sub(), &format!("{done}/{all}"), 19.0);
        }
        let (ended, current): (Vec<_>, Vec<_>) = info.section(Section::Season).partition(|t| t.is_ended());
        let mut y = self.rows(current.into_iter(), x, area.bottom(), w);
        let ended: Vec<_> = ended.into_iter().filter(|t| self.state.shows(t)).collect();
        if !ended.is_empty() {
            let line = Area::new(x, y, w, self.section_height());
            self.ended_line(line, ended.len(), Some(&info.game.id), true);
            y = line.bottom();
            if self.state.shows_ended {
                y = self.rows(ended.into_iter(), x, y, w);
            }
        }
        y
    }

    /// "끝난 일정 n개"와 모두 지우기. 게임이 없으면 모든 게임을 가리킨다. 달력에는 목록이 이미 있으므로 펼치지 않는다.
    fn ended_line(&mut self, area: Area, count: usize, game: Option<&str>, folds: bool) {
        let label = tr!("모두 지우기", "Clear all");
        let w = self.ui.button_width(label, 11.0, Style::Link, 6.0);
        let h = self.ui.px(20.0);
        let button = Area::new(area.right() - w - self.ui.px(2.0), area.y, w, area.h).center(w, h);
        let title = trf!("끝난 일정 {count}개", "Ended events: {count}");
        let rest = Area { w: button.x - area.x, ..area };
        if folds {
            if self.ui.hot(rest) {
                self.ui.fill(rest, 7.0, theme::hover());
            }
            self.section(rest, &title, theme::muted(), "", 13.0);
            self.chevron(rest, self.state.shows_ended);
            self.ui.spot(rest, Action::ToggleEndedList, tr!("끝난 일정 접기 / 펼치기", "Hide / show ended events"));
        } else {
            self.section(rest, &title, theme::muted(), "", 3.0);
        }
        let action = Action::RemoveEnded(game.map(Into::into));
        let tip = if game.is_some() {
            tr!("이 게임의 끝난 일정을 목록에서 지우기", "Remove this game's ended events")
        } else {
            tr!("모든 게임의 끝난 일정을 지우기", "Remove ended events from every game")
        };
        self.ui.button(button, (label, 11.0), Style::Link, action, tip);
    }

    // ───── 숙제 한 줄 ─────

    fn task_row(&mut self, task: &TaskInfo, x: i32, y: i32, w: i32) -> i32 {
        let (editing, id) = (self.state.editing, &task.task.id);
        let beside = self.tag_beside(task, w);
        let row = Area::new(x, y, w, self.ui.px(if task.shows_tag() && beside.is_none() { TAGGED_ROW } else { ROW }));
        let before = self.ui.opacity;
        self.ui.opacity *= self.dragging(id);
        self.ui.menu(row, Menu::Task(id.clone()));

        let mut body = row;
        if editing {
            // 손잡이를 끌면 순서가 바뀐다.
            let grip = Area { w: self.ui.px(GRIP), ..row };
            self.ui.glyph(grip, "\u{E76F}", 11.0, theme::sub());
            self.ui.spot(grip, Action::DragTask(id.clone()), tr!("끌어서 순서 바꾸기", "Drag to reorder"));
            let (star, tip) = if task.task.is_optional {
                ("\u{E734}", tr!("중요 숙제로 옮기기", "Move to important"))
            } else {
                ("\u{E735}", tr!("부가 숙제로 옮기기", "Move to optional"))
            };
            let buttons = [
                ("\u{E711}", 10.0, Action::DeleteTask(id.clone()), tr!("숙제 삭제", "Delete task")),
                (star, 11.0, Action::ToggleImportance(id.clone()), tip),
                (
                    "\u{E70F}",
                    11.0,
                    Action::EditTask(id.clone()),
                    tr!("이름·주기·횟수 바꾸기", "Change name, repeat and count"),
                ),
            ];
            // 줄마다 있는 버튼이 이름보다 눈에 띄지 않게, 마우스를 올린 줄만 또렷하게 한다.
            let shown = self.ui.opacity;
            self.ui.opacity *= if self.ui.hot(row) { 1.0 } else { 0.45 };
            let right = self.buttons(row, EDIT_BUTTON, &buttons);
            self.ui.opacity = shown;
            body = Area { x: grip.right(), w: right - grip.right(), ..row };
        }
        let first = self.ui.spots.len();
        self.check_spots(task, body, task.reset_tip());

        self.ui.opacity *= dimmed(task);
        let left = self.check_box(task, body);
        let mut name = self.line_in(body, left, NAME);
        if task.is_counter() {
            let used = if editing {
                name.w -= self.ui.px(4.0);
                self.right_pill(name, &trf!("{}회", "{}×", task.task.target), (11.0, 7.0), theme::sub(), theme::field())
            } else {
                self.count_stepper(task, name)
            };
            name.w -= used + self.ui.px(8.0);
        }
        let color = task.tag_color();
        if let Some(days) = task.days_left() {
            let used = self.right_pill(name, &days, (11.0, 7.0), color, color.with_alpha(0x30));
            name.w -= used + self.ui.px(8.0);
        }
        if !editing {
            name.w -= self.side_buttons(task, name);
        }
        if let Some(used) = beside {
            let line = Area { x: name.right() - used, w: used, ..name }.center(used, self.ui.px(DETAIL.1));
            self.ui.faded(if task.is_done() { 0.5 } else { 1.0 }, |ui| tag_line(ui, task, line, color));
            name.w -= used + self.ui.px(TAG_GAP);
        }
        if self.name(task, name) {
            // 이름이 잘렸으면 설명의 첫 줄에 모두 적는다.
            for spot in self.ui.spots[first..].iter_mut().filter(|s| s.area.contains((name.x, name.y))) {
                spot.tip = format!("{}\n{}", task.task.name, spot.tip).into();
            }
        }
        if task.shows_tag() && beside.is_none() {
            let line = self.line_in(body, left, DETAIL);
            self.ui.faded(if task.is_done() { 0.5 } else { 1.0 }, |ui| tag_line(ui, task, line, color));
        }
        self.ui.opacity = before;
        row.h
    }

    /// 주기와 남은 시간이 이름 옆에 다 들어가면 그 폭. 이름을 줄여야 하면 None이고 아랫줄에 적는다.
    /// 시즌 숙제는 "D-5"와 끝나는 때가 함께 있으므로 늘 아랫줄에 적는다.
    fn tag_beside(&mut self, task: &TaskInfo, w: i32) -> Option<i32> {
        if !task.shows_tag() || task.task.kind == TaskKind::Season {
            return None;
        }
        let ui = &mut self.ui;
        let mut room = w - ui.px(CHECK) - ui.px(6.0) - ui.px(TAG_GAP);
        if self.state.editing {
            room -= ui.px(GRIP) + 3 * ui.px(EDIT_BUTTON);
        } else {
            let has = [
                task.task.note.is_some(),
                task.task.video.is_some(),
                self.state.task_launch_path(&task.task.id).is_some(),
            ];
            let icons = has.into_iter().filter(|has| *has).count() as i32;
            room -= icons * (ui.px(22.0) + ui.px(4.0));
        }
        if task.is_counter() {
            let used = if self.state.editing {
                let font = Font::new(11.0).semibold();
                ui.px(4.0) + ui.pill_width(&trf!("{}회", "{}×", task.task.target), font, 7.0)
            } else {
                let suffix = format!("/{}", task.task.target);
                ui.stepper_width(&count_stepper(task, &suffix))
            };
            room -= used + ui.px(8.0);
        }
        let used = tag_width(ui, task);
        (ui.measure(&task.task.name, Font::new(13.0)) + used <= room).then_some(used)
    }

    /// 숙제 줄 안의 글자 한 줄. 오른쪽에 여백을 둔다.
    fn line_in(&self, row: Area, left: i32, (top, h): (f32, f32)) -> Area {
        Area::new(left, row.y + self.ui.px(top), row.right() - self.ui.px(6.0) - left, self.ui.px(h))
    }

    /// 이름 줄 오른쪽에 두는 영상, 노트, 매크로 아이콘. 있는 것만 그리고 쓴 폭을 돌려준다.
    fn side_buttons(&mut self, task: &TaskInfo, line: Area) -> i32 {
        let id = &task.task.id;
        // 오른쪽 끝부터 놓으므로 매크로가 먼저다. 노트가 있는 줄과 없는 줄에서도 같은 자리에 온다.
        let (w, h) = (self.ui.px(22.0), self.ui.px(20.0));
        let run = self.state.task_launch_path(id).map(|path| {
            // 마우스를 올리면 누르면 할 일을 보여 준다.
            let hot = self.ui.hot(Area { x: line.right() - w, w, ..line }.center(w, h));
            let stop = Action::StopTask(id.clone());
            // 멈추는 중에도 자리를 지킨다. 빼면 같은 자리를 다시 눌렀을 때 숙제가 체크된다.
            match self.state.macros.phase(id) {
                Phase::Idle => {
                    let file = path.rsplit('\\').next().unwrap_or(path);
                    let tip = trf!(
                        "매크로 실행 · {file}\n성공하면 완료로 적어요",
                        "Run macro · {file}\nChecks the task on success"
                    );
                    ("\u{E945}", theme::accent(), Action::RunTask(id.clone()), tip)
                }
                Phase::Waiting(place) => {
                    let tip = trf!(
                        "매크로 차례를 기다려요 ({place}번째)\n누르면 대기 취소",
                        "Macro is waiting (no. {place})\nClick to remove it from the queue"
                    );
                    (if hot { "\u{E711}" } else { "\u{E823}" }, theme::sub(), stop, tip)
                }
                Phase::Running => {
                    let tip = tr!(
                        "매크로가 돌고 있어요. 끝나면 완료로 적어요\n누르면 중지",
                        "The macro is running. Checks the task when done\nClick to stop"
                    );
                    (if hot { "\u{E71A}" } else { "\u{E895}" }, theme::soon(), stop, tip.into())
                }
                Phase::Stopping => {
                    let tip = tr!("매크로를 중지하고 있어요", "Stopping the macro");
                    ("\u{E71A}", theme::sub(), stop, tip.into())
                }
            }
        });
        let note = task.task.note.is_some().then(|| {
            let (glyph, color) = match task.note_links().first() {
                Some(link) if link.youtube => ("\u{E768}", theme::accent()),
                Some(_) => ("\u{E71B}", theme::accent()),
                None => ("\u{E70B}", theme::sub()),
            };
            (glyph, color, Action::OpenNote(id.clone()), task.note_tip())
        });
        let video = task.task.video.is_some();
        let video = video.then(|| ("\u{E768}", theme::accent(), Action::OpenVideo(id.clone()), task.video_tip()));
        let mut used = 0;
        for (glyph, color, action, tip) in run.into_iter().chain(note).chain(video) {
            let area = Area { x: line.right() - used - w, w, ..line }.center(w, h);
            self.ui.icon_button(area, (glyph, 11.0), color, action, tip);
            used += w + self.ui.px(4.0);
        }
        used
    }

    /// 줄을 누르면 체크하고, 횟수 숙제의 체크박스는 한 번에 모두 채운다. 편집 중에는 이름이 수정 창을 연다.
    fn check_spots(&mut self, task: &TaskInfo, body: Area, tip: String) {
        let (ui, id) = (&mut self.ui, &task.task.id);
        let enabled = !task.is_upcoming();
        let left = Area { w: ui.px(30.0), ..body };
        let rest = Area { x: left.right(), w: body.w - left.w, ..body };
        let all = task.is_counter() && enabled;
        let edits = self.state.editing;
        let lit = if all && ui.hot(left) {
            Some(left)
        } else if edits && ui.hot(rest) {
            Some(rest)
        } else {
            (enabled && ui.hot(body)).then_some(body)
        };
        if let Some(area) = lit {
            ui.fill(area, 7.0, theme::hover());
        }
        if enabled {
            ui.spot(body, Action::Check(id.clone()), tip);
        } else {
            // 아직 시작하지 않은 시즌 숙제는 누를 수 없고 설명만 뜬다.
            ui.note(body, tip);
        }
        if all {
            let tip = if task.is_done() {
                tr!("모두 해제", "Uncheck all").into()
            } else {
                trf!("{}회 모두 완료", "Complete all {}", task.task.target)
            };
            ui.spot(left, Action::ToggleAll(id.clone()), tip);
        }
        if edits {
            ui.spot(rest, Action::EditTask(id.clone()), tr!("이름·주기·횟수 바꾸기", "Change name, repeat and count"));
        }
    }

    /// 체크박스를 그리고 이름이 시작할 자리를 돌려준다.
    fn check_box(&mut self, task: &TaskInfo, body: Area) -> i32 {
        let part = if task.is_counter() { task.count as f32 / task.task.target as f32 } else { 0.0 };
        let top = self.line_in(body, 0, NAME).bottom() - self.ui.px(17.0);
        self.ui.check_box(body.x + self.ui.px(6.0), top, task.is_done(), part);
        body.x + self.ui.px(CHECK)
    }

    /// 이름을 적는다. 자리가 모자라 뒤가 잘렸는지 돌려준다.
    fn name(&mut self, task: &TaskInfo, area: Area) -> bool {
        let font = Font::new(13.0).strike(task.is_done());
        let color = if task.is_done() { theme::sub() } else { theme::text() };
        self.ui.text(area, Align::Left, &task.task.name, font, color);
        self.ui.is_cut(&task.task.name, font, area.w)
    }

    /// 이름 줄 오른쪽의 "− 1/3 +". 쓴 폭을 돌려준다.
    fn count_stepper(&mut self, task: &TaskInfo, line: Area) -> i32 {
        let suffix = format!("/{}", task.task.target);
        let stepper = count_stepper(task, &suffix);
        let (w, h) = (self.ui.stepper_width(&stepper), self.ui.px(STEPPER_HEIGHT));
        let area = Area::new(line.right() - w, line.y, w, line.h).center(w, h);
        if task.is_upcoming() {
            // 시작 전에는 숫자만 보여 준다.
            let color = theme::sub();
            self.ui.pill(
                area,
                9.0,
                &format!("{}{suffix}", task.count),
                Font::new(12.0).semibold(),
                color,
                theme::field(),
            );
        } else {
            self.ui.stepper(area, stepper);
        }
        w
    }

    /// 줄 오른쪽 끝의 알약. 쓴 폭을 돌려준다.
    fn right_pill(&mut self, line: Area, text: &str, (size, pad): (f32, f32), color: Color, back: Color) -> i32 {
        let font = Font::new(size).semibold();
        let w = self.ui.pill_width(text, font, pad);
        let area = Area::new(line.right() - w, line.y, w, line.h).center(w, self.ui.px(15.6));
        self.ui.pill(area, 7.8, text, font, color, back);
        w
    }

    /// 게임 이름과 기간까지 적는 줄. 달력 아래 목록과 곧 끝나는 숙제에 쓴다.
    fn event_row(&mut self, game: usize, task: &TaskInfo, x: i32, y: i32, w: i32) -> i32 {
        let id = &task.task.id;
        let count = if task.is_counter() { self.ui.px(EVENT_COUNT) } else { 0 };
        let row = Area::new(x, y, w, self.ui.px(EVENT_ROW) + count);
        self.ui.menu(row, Menu::Task(id.clone()));
        let mut buttons =
            vec![("\u{E70F}", 11.0, Action::EditTask(id.clone()), tr!("이름·기간 수정", "Edit name and dates"))];
        if task.task.source_url.as_deref().is_some_and(|url| !url.is_empty()) {
            buttons.push(("\u{E8A7}", 11.0, Action::OpenUrl(id.clone()), tr!("공지 열기", "Open notice")));
        }
        // 공지와 수정 버튼은 줄에 마우스를 올렸을 때만 또렷해진다.
        let before = self.ui.opacity;
        self.ui.opacity *= if self.ui.hot(row) { 1.0 } else { 0.4 };
        let right = self.buttons(row, 22.0, &buttons);
        self.ui.opacity = before;

        let body = Area { w: right - x, ..row };
        self.check_spots(task, body, task.event_tip());
        self.ui.opacity *= dimmed(task);
        let left = self.check_box(task, body);
        let color = theme::event(game);
        let band = Area::new(left, y + self.ui.px(6.0), self.ui.px(3.0), row.h - 2 * self.ui.px(6.0));
        self.ui.fill(band, 1.5, color);
        let left = band.right() + self.ui.px(8.0);
        let (mut name, mut detail) = (self.line_in(body, left, NAME), self.line_in(body, left, DETAIL));
        let side = self.ui.px(16.0);
        self.ui.game_icon(Area { w: side, ..name }.center(side, side), 4.5, 9.0, task.game);
        let shift = side + self.ui.px(6.0);
        (name.x, name.w) = (name.x + shift, name.w - shift);
        name.w -= self.side_buttons(task, name);
        if task.is_counter() {
            // 이름과 남은 시간을 가리지 않게 횟수 조각은 셋째 줄에 따로 둔다.
            let line = Area { y: detail.bottom() + self.ui.px(4.0), h: self.ui.px(STEPPER_HEIGHT), ..detail };
            self.count_stepper(task, line);
        }
        self.name(task, name);
        let phase = task.phase_text();
        if !phase.is_empty() {
            let color = task.phase_color(color);
            let used = self.right_pill(detail, &phase, (10.5, 6.0), color, color.with_alpha(0x26));
            detail.w -= used + self.ui.px(8.0);
        }
        // 자리가 모자라면 기간은 두고 게임 이름을 줄인다.
        let (font, period) = (Font::new(11.0), format!(" · {}", task.period()));
        let room = (detail.w - self.ui.measure(&period, font)).max(0);
        let used = self.ui.text(Area { w: room, ..detail }, Align::Left, &task.game.name, font, theme::sub());
        let rest = Area { x: detail.x + used, w: detail.w - used, ..detail };
        self.ui.text(rest, Align::Left, &period, font, theme::sub());
        self.ui.opacity = before;
        row.h
    }

    /// 편집 중의 숙제 추가 줄: 이름을 적고 Enter. 이름 끝에 "3회"라고 적으면 횟수로 읽는다.
    fn entry(&mut self, x: i32, y: i32, w: i32) -> i32 {
        let entry = &self.state.entry;
        let ui = &mut self.ui;
        let (x, w) = (x + ui.px(4.0), w - ui.px(4.0) - ui.px(2.0));
        let line = Area::new(x, y + ui.px(8.0), w, ui.px(30.0));
        let button = ui.button_width(tr!("추가", "Add"), 12.0, Style::Accent, 13.0);
        let field = Area { w: w - button - ui.px(6.0), ..line };
        ui.field(field, &entry.name, new_task_hint(), Action::TypeName);
        let add = Area { x: line.right() - button, w: button, ..line };
        ui.button(add, (tr!("추가", "Add"), 12.0), Style::Accent, Action::AddTyped, "");

        let (h, gap) = (ui.px(24.0), ui.px(4.0));
        let mut pill = Area::new(x, line.bottom() + ui.px(6.0), ui.px(34.0), h);
        for kind in [TaskKind::Daily, TaskKind::Weekly, TaskKind::Biweekly, TaskKind::Monthly, TaskKind::Season] {
            let tip = if kind == TaskKind::Biweekly {
                tr!(
                    "2주마다 초기화돼요. 기준일은 추가한 뒤 숙제 수정에서 정해요",
                    "Resets every two weeks. Set the reference date later by editing the task"
                )
            } else {
                ""
            };
            ui.choice(pill, (kind.label(), 11.0), entry.kind == kind, Action::SetNewKind(kind), tip);
            pill.x += pill.w + gap;
        }
        pill.x += ui.px(6.0);
        let tip = tr!(
            "켜면 부가 숙제로 추가해요 (진행률과 알림에서 제외)",
            "Add as optional (not counted in progress or alerts)"
        );
        ui.choice(pill, (tr!("부가", "Optional"), 11.0), entry.optional, Action::ToggleNewOptional, tip);
        let stepper = Stepper {
            value: entry.target(),
            min: 1,
            max: MAX_TARGET,
            suffix: tr!("회", "×"),
            progress: false,
            down: Action::StepNewTarget(-1),
            up: Action::StepNewTarget(1),
            number: Action::TypeNewTarget,
        };
        let used = ui.stepper_width(&stepper);
        ui.stepper(Area::new(line.right() - used, pill.y, used, h), stepper);
        pill.bottom() + ui.px(2.0)
    }

    // ───── 오늘 모아보기 ─────

    fn today_card(&mut self, x: i32, y: i32, w: i32) -> i32 {
        let today = Today::of(self.games);
        let card = self.ui.card(x, y, w);
        let (x, w) = (x + self.ui.px(9.0), w - 2 * self.ui.px(9.0));
        let head = Area::new(x, y + self.ui.px(11.0), w, self.ui.px(40.0));
        let icon = Area::new(x + self.ui.px(2.0), head.y, head.h, head.h);
        self.ui.fill(icon, 10.0, theme::soft(theme::accent()));
        self.ui.glyph(icon, "\u{E9D5}", 19.0, theme::accent());
        let turns = [
            ("\u{E76C}", 10.0, Action::Turn(1), tr!("다음 게임 (→)", "Next game (→)")),
            ("\u{E76B}", 10.0, Action::Turn(-1), tr!("이전 게임 (←)", "Previous game (←)")),
        ];
        let mut right = self.buttons(head, 22.0, &turns);
        if today.total > 0 {
            right = self.progress_pill(head, right, &format!("{}/{}", today.done, today.total), today.finished);
        }
        let next = self.games.iter().filter_map(|g| Some((g.urgency()?, g.due))).min();
        let detail = match next {
            Some(((_, at), due)) => {
                let left = info::remaining(at.since(self.state.now));
                if due == Due::Cutoff {
                    trf!("가장 가까운 마감까지 {left}", "Next entry cutoff in {left}")
                } else {
                    trf!("가장 가까운 초기화까지 {left}", "Next reset in {left}")
                }
            }
            None => info::long_day(self.state.now),
        };
        self.title(icon.right() + self.ui.px(10.0), head.y, right, tr!("오늘 할 숙제", "Today's tasks"), &detail);
        let mut y = self.card_progress(x, head.bottom(), w, today.progress(), today.finished);

        let state = self.state;
        // 방금 끝낸 줄이 남아 있는 동안 순서가 바뀌지 않도록, 보이는 줄의 기한으로 줄을 세운다.
        let mut groups: Vec<_> = self
            .games
            .iter()
            .map(|g| (g, g.tasks.iter().filter(|t| state.shows_today(t)).collect::<Vec<_>>()))
            .filter(|(_, tasks)| !tasks.is_empty())
            .collect();
        groups.sort_by_key(|(_, tasks)| tasks.iter().map(|t| (t.is_closed(), t.due())).min());
        let gap = self.ui.px(4.0);
        if groups.is_empty() {
            let text = if today.finished {
                tr!("오늘 할 숙제를 모두 끝냈어요", "You're done for today")
            } else {
                tr!("오늘까지 할 숙제가 없어요", "Nothing is due today")
            };
            let color = if today.finished { theme::done() } else { theme::sub() };
            y = self.remark(x, y + gap, w, text, 12.0, color) + gap;
        }
        for (i, (game, tasks)) in groups.into_iter().enumerate() {
            y += if i > 0 { gap } else { 0 };
            let line = Area::new(x, y, w, self.section_height());
            self.game_line(game, line);
            y = line.bottom();
            for task in tasks {
                y += self.task_row(task, x, y, w);
            }
        }

        let mut soon: Vec<_> = self
            .games
            .iter()
            .flat_map(|g| g.tasks.iter().map(|t| (g.index, t)))
            .filter(|(_, t)| state.shows_soon(t))
            .collect();
        soon.sort_by_key(|(_, t)| t.next);
        if !soon.is_empty() {
            y += gap;
            let line = Area::new(x, y, w, self.section_height());
            self.section(
                line,
                tr!("곧 종료되는 시즌 숙제", "Season tasks ending soon"),
                theme::soon(),
                &trf!("{}개", "{}", soon.len()),
                0.0,
            );
            y = line.bottom();
            for (game, task) in soon {
                y += self.event_row(game, task, x, y, w);
            }
        }
        y = self.all_extras(x, y, w);
        let bottom = y + self.ui.px(9.0);
        self.ui.close_card(card, bottom);
        bottom
    }

    /// 모아보기에서 게임마다 붙는 제목 줄. 누르면 그 게임을 펼친다.
    fn game_line(&mut self, info: &GameInfo, area: Area) {
        let side = self.ui.px(16.0);
        if self.ui.hot(area) {
            self.ui.fill(area, 7.0, theme::hover());
        }
        let icon = Area::new(area.x + self.ui.px(6.0), area.y, side, area.h).center(side, side);
        self.ui.game_icon(icon, 4.5, 9.0, info.game);
        let x = icon.right() + self.ui.px(1.0);
        let left = info.deadline_text();
        let color = if info.is_urgent() { theme::urgent() } else { theme::sub() };
        let rest = Area { x, w: area.right() - x, ..area };
        self.section_with(rest, (&info.game.name, theme::text()), (&left, color), 19.0);
        self.chevron(area, false);
        self.ui.menu(area, Menu::Game(info.game.id.clone()));
        self.ui.spot(area, Action::ShowGame(info.game.id.clone()), info.tip());
    }

    // ───── 달력 ─────

    fn calendar(&mut self, x: i32, y: i32, w: i32) -> i32 {
        let state = self.state;
        // 아이콘 줄에서 게임을 골랐으면 달력과 목록 모두 그 게임의 일정만 보인다. 막대의 색은 그대로다.
        let only = state.calendar_game();
        let shown = |g: &GameInfo| only.is_none_or(|id| g.game.id == id);
        let mut events = calendar::dated(self.games);
        events.retain(|(_, task)| only.is_none_or(|id| task.game.id == id));
        let card = self.ui.card(x, y, w);
        let pad = self.ui.px(7.0);
        let (left, inner) = (x + pad, w - 2 * pad);
        let head = Area::new(left, y + self.ui.px(11.0), inner, self.ui.px(26.0));
        self.month_line(head);
        let mut at = head.bottom() + self.ui.px(10.0);

        let columns: [i32; 8] = std::array::from_fn(|i| left + inner * i as i32 / 7);
        let names = Area::new(0, at, 0, self.ui.line(10.5));
        for i in 0..7 {
            let area = Area { x: columns[i], w: columns[i + 1] - columns[i], ..names };
            let color = match i {
                0 => theme::weekend(theme::sunday()),
                6 => theme::weekend(theme::saturday()),
                _ => theme::sub(),
            };
            self.ui.text(area, Align::Center, info::weekday_name(i), Font::new(10.5).semibold(), color);
        }
        at = names.bottom() + self.ui.px(6.0);
        for week in calendar::weeks(state.month, &events) {
            at = self.week(&week, &columns, at);
        }
        at += self.ui.px(5.0);
        self.ui.close_card(card, at);

        at += self.ui.px(8.0);
        let card = self.ui.card(x, at, w);
        let (x, w) = (x + self.ui.px(9.0), w - 2 * self.ui.px(9.0));
        let listed = calendar::listed(state.month, state.day, &events);
        let title = state
            .day
            .map_or_else(|| trf!("{} 일정", "{} events", info::month_name(state.month.ymd().1)), info::long_day);
        let done = listed.iter().filter(|(_, t)| t.is_done()).count();
        let count = if listed.is_empty() { String::new() } else { format!("{done}/{}", listed.len()) };
        let line = Area::new(x, at + self.ui.px(7.0), w, self.section_height());
        self.section(line, &title, theme::sub(), &count, 0.0);
        let mut y = line.bottom();
        if listed.is_empty() {
            let when = if state.day.is_some() { tr!("이 날", "this day") } else { tr!("이 달", "this month") };
            let text = trf!("{when}에는 일정이 없어요", "No events {when}");
            y = self.remark(x, y + self.ui.px(2.0), w, &text, 11.5, theme::sub()) + self.ui.px(4.0);
        }
        for (game, task) in listed {
            y += self.event_row(game, task, x, y, w);
        }

        // 달력에 올리지 못한 시즌 숙제: 연필을 눌러 기간을 넣거나 고치면 올라간다.
        let seasons =
            || self.games.iter().filter(|g| shown(g)).flat_map(|g| g.section(Section::Season).map(|t| (g.index, t)));
        let wrong: Vec<_> = seasons().filter(|(_, t)| t.needs_period()).collect();
        let undated: Vec<_> = seasons().filter(|(_, t)| !t.has_period()).collect();
        let ended = seasons().filter(|(_, t)| t.is_ended()).count();
        let left_out = [
            (
                tr!("기간을 고쳐야 하는 일정", "Events that need new dates"),
                theme::soon(),
                tr!(
                    "시작하기 전에 끝나서 달력에 표시하지 않아요.",
                    "They end before they start, so they aren't on the calendar."
                ),
                wrong,
            ),
            (
                tr!("기간 없는 시즌 숙제", "Season tasks without dates"),
                theme::sub(),
                tr!(
                    "연필을 눌러 시작일과 종료일을 넣으면 달력에 표시돼요.",
                    "Click the pencil and set dates to show them on the calendar."
                ),
                undated,
            ),
        ];
        for (title, color, note, tasks) in left_out {
            if tasks.is_empty() || state.day.is_some() {
                continue;
            }
            let line = Area::new(x, y + self.ui.px(4.0), w, self.section_height());
            self.ui.note(line, note);
            self.section(line, title, color, "", 0.0);
            y = line.bottom();
            for (game, task) in tasks {
                y += self.event_row(game, task, x, y, w);
            }
        }
        if ended > 0 && state.day.is_none() {
            let line = Area::new(x, y + self.ui.px(4.0), w, self.section_height());
            self.ended_line(line, ended, only, false);
            y = line.bottom();
        }
        let bottom = y + self.ui.px(9.0);
        self.ui.close_card(card, bottom);
        bottom
    }

    /// 달은 크게, 연도는 작게. 오른쪽에 오늘, 이전/다음 달, 일정 추가.
    fn month_line(&mut self, area: Area) {
        let state = self.state;
        let ui = &mut self.ui;
        let (year, month, _) = state.month.ymd();
        let x = area.x + ui.px(8.0);
        let used =
            ui.text(Area { x, ..area }, Align::Left, &info::month_name(month), Font::new(18.0).bold(), theme::text());
        let year_area = Area { x: x + used + ui.px(7.0), y: area.y + ui.px(2.0), ..area };
        ui.text(year_area, Align::Left, &year.to_string(), Font::new(12.0), theme::sub());

        let mut right = area.right() - ui.px(4.0);
        let mut chip = |ui: &mut Ui, label: &str, accent: bool, action, tip: &'static str| {
            let font = if accent { Font::new(11.5).semibold() } else { Font::new(11.5) };
            let w = ui.pill_width(label, font, 11.0);
            right -= w;
            let area = Area::new(right, area.y, w, area.h).center(w, ui.px(24.0));
            let hot = ui.hot(area);
            let (color, back) = match (accent, hot) {
                (true, _) => (theme::accent(), theme::accent().with_alpha(if hot { 0x47 } else { 0x29 })),
                (_, true) => (theme::text(), theme::hover()),
                _ => (theme::sub(), theme::field()),
            };
            ui.pill(area, 12.0, label, font, color, back);
            ui.spot(area, action, tip);
            right
        };
        let end = chip(
            ui,
            tr!("+ 일정", "+ Event"),
            true,
            Action::NewEvent,
            tr!("이벤트 추가 (기간이 있는 시즌 숙제)", "Add event (a season task with dates)"),
        ) - ui.px(6.0);
        right = end - 2 * ui.px(24.0) - ui.px(4.0);
        let turns = [
            ("\u{E76C}", 1, tr!("다음 달 (→)", "Next month (→)")),
            ("\u{E76B}", -1, tr!("이전 달 (←)", "Previous month (←)")),
        ];
        for (i, (glyph, delta, tip)) in turns.into_iter().enumerate() {
            let side = ui.px(24.0);
            let button = Area::new(end - side * (i as i32 + 1), area.y, side, area.h);
            ui.icon_button(button, (glyph, 10.0), theme::sub(), Action::Turn(delta), tip);
        }
        let today = state.now;
        if today.ymd().0 != year || today.ymd().1 != month {
            let font = Font::new(11.5);
            let w = ui.pill_width(tr!("오늘", "Today"), font, 11.0);
            let area = Area::new(right - w, area.y, w, area.h).center(w, ui.px(24.0));
            let (color, back) =
                if ui.hot(area) { (theme::text(), theme::hover()) } else { (theme::sub(), theme::field()) };
            ui.pill(area, 12.0, tr!("오늘", "Today"), font, color, back);
            ui.spot(area, Action::ThisMonth, tr!("이번 달로 돌아가기", "Back to this month"));
        }
    }

    /// 날짜 줄 아래에 일정 막대를 쌓는다. 일정이 겹친 만큼만 높이를 써서 한 화면에 한 달이 들어오게 한다.
    fn week(&mut self, week: &Week, columns: &[i32; 8], y: i32) -> i32 {
        let ui = &mut self.ui;
        let (days_h, lane_h, line) = (ui.px(28.0), ui.px(18.0), ui.px(1.0).max(1));
        let hidden = if week.hidden.iter().any(|n| *n > 0) { ui.px(13.0) } else { 0 };
        let h = days_h + week.lanes.min(MAX_LANES) as i32 * lane_h + hidden + ui.px(5.0);
        ui.fill(Area::new(columns[0], y, columns[7] - columns[0], line), 0.0, theme::faint_line());
        for i in 0..7 {
            let date = week.first.plus_days(i as i64);
            let cell = Area::new(columns[i], y, columns[i + 1] - columns[i], h);
            self.day(date, week.hidden[i], cell);
        }
        for bar in &week.bars {
            let ui = &mut self.ui;
            let (gap, top) = (ui.px(2.0), y + days_h + bar.lane as i32 * lane_h + line);
            let left = columns[bar.column] + if bar.from_earlier { 0 } else { gap };
            let right = columns[bar.column + bar.span] - if bar.to_later { 0 } else { gap };
            self.bar(bar, Area::new(left, top, right - left, lane_h - 2 * line));
        }
        y + h
    }

    fn day(&mut self, date: DateTime, hidden: usize, cell: Area) {
        let state = self.state;
        let ui = &mut self.ui;
        let side = ui.px(1.0);
        let area = Area::new(cell.x + side, cell.y + ui.px(3.0), cell.w - 2 * side, cell.h - ui.px(3.0) - ui.px(2.0));
        let (is_today, chosen) = (date == state.now.date(), state.day == Some(date));
        // 날짜를 누르면 그 날 일정만 아래에 보여 준다. 오늘은 칸 전체에 옅은 띠를 깐다.
        let back = if chosen {
            Some(theme::accent().with_alpha(0x24))
        } else if ui.hot(area) {
            Some(theme::hover())
        } else {
            is_today.then_some(theme::accent().with_alpha(0x14))
        };
        if let Some(back) = back {
            ui.fill(area, 7.0, back);
        }
        if chosen {
            ui.outline(area, 7.0, 1.0, theme::accent().with_alpha(0xB3));
        }
        let inside = area.inset(side);
        let faded = if date.ymd().1 == state.month.ymd().1 { 1.0 } else { 0.35 };
        ui.faded(faded, |ui| {
            let circle = Area::new(inside.x, inside.y + side, inside.w, ui.px(20.0)).center(ui.px(20.0), ui.px(20.0));
            let (font, color) = match date.weekday() {
                _ if is_today => (Font::new(11.5).bold(), theme::on_color()),
                0 => (Font::new(11.5), theme::sunday()),
                6 => (Font::new(11.5), theme::saturday()),
                _ => (Font::new(11.5), theme::weekday()),
            };
            if is_today {
                ui.fill(circle, 10.0, theme::accent());
            }
            ui.text(circle, Align::Center, &date.ymd().2.to_string(), font, color);
        });
        ui.spot(area, Action::PickDay(date), "");
        if hidden > 0 {
            let h = ui.line(9.5);
            let line = Area::new(inside.x, inside.bottom() - side - h, inside.w, h);
            ui.text(line, Align::Center, &format!("+{hidden}"), Font::new(9.5), theme::sub());
            ui.note(line, tr!("표시하지 못한 일정 수", "Number of events not shown"));
        }
    }

    fn bar(&mut self, bar: &Bar, area: Area) {
        let look = bar.look();
        let ui = &mut self.ui;
        let opacity = if ui.hot(area) { 0.8 } else { 1.0 };
        ui.faded(opacity, |ui| {
            // 앞뒤 주로 이어지는 쪽은 모서리를 세우고 여백 없이 붙인다.
            let (left, right) = (if bar.from_earlier { 0.0 } else { 5.0 }, if bar.to_later { 0.0 } else { 5.0 });
            ui.paint(area, [left, right, right, left], Paint::Solid(look.back));
            let mut x = area.x + ui.px(5.0);
            if let Some(edge) = look.edge {
                let (w, gap) = (ui.px(3.0), ui.px(3.0));
                ui.fill(Area::new(area.x + ui.px(4.0), area.y + gap, w, area.h - 2 * gap), 1.5, edge);
                x = area.x + ui.px(12.0);
            }
            let font = if look.bold { Font::new(10.0).semibold() } else { Font::new(10.0) };
            let inside = Area::new(x, area.y, area.right() - ui.px(4.0) - x, area.h);
            ui.text(inside, Align::Left, &look.text, font, look.color);
        });
        let id = &bar.task.task.id;
        ui.menu(area, Menu::Task(id.clone()));
        ui.spot(area, Action::EditTask(id.clone()), trf!("{}\n누르면 수정", "{}\nClick to edit", bar.task.event_tip()));
    }

    // ───── 매크로와 알림 줄 ─────

    /// 돌고 있는 매크로와 모두 멈추는 버튼. 본문이 움직이지 않게 아래에 두고 접어도 보인다.
    fn macro_line(&mut self, x: i32, y: i32, w: i32) {
        let macros = &self.state.macros;
        let Some((id, index, total)) = macros.running() else { return };
        // 도는 동안 지운 숙제도 멈출 수는 있어야 한다.
        let info = self.state.task(id);
        let name = match &info {
            Some(info) => &info.task.name,
            None if id.is_empty() => tr!("이전 계정의 숙제", "Previous account's task"),
            None => tr!("지운 숙제", "Deleted task"),
        };
        let stopping = macros.phase(id) == Phase::Stopping;
        let text = if stopping {
            trf!("중지하는 중: {name}", "Stopping: {name}")
        } else {
            trf!("실행 중: {name}", "Running: {name}")
        };
        let count = if total > 1 && !stopping { format!(" ({index}/{total})") } else { String::new() };
        let mut tip = info.as_ref().map_or(String::new(), |info| format!("{} · {name}", info.game.name));
        let next: Vec<_> = macros.waiting().filter_map(|id| self.state.task(id)).collect();
        if !next.is_empty() {
            tip += tr!("\n다음 차례:", "\nUp next:");
            for info in next.iter().take(8) {
                tip += &format!("\n· {}", info.task.name);
            }
            if next.len() > 8 {
                tip += &trf!("\n외 {}개", "\n+{} more", next.len() - 8);
            }
        }
        let ui = &mut self.ui;
        let pad = ui.px(10.0);
        let area = Area::new(x + pad, y, w - 2 * pad, ui.px(30.0));
        ui.fill(area, 9.0, theme::soon().with_alpha(0x22));
        ui.spot(area, Action::ShowMacro, tip);
        let icon = Area { x: area.x + ui.px(8.0), w: ui.px(18.0), ..area };
        ui.glyph(icon, "\u{E895}", 11.0, theme::soon());
        let mut right = area.right() - ui.px(6.0);
        if !stopping {
            let label = tr!("중지", "Stop");
            let w = ui.button_width(label, 12.0, Style::Link, 12.0);
            right = area.right() - w;
            let tip = if total > index {
                tr!("모두 중지하고 기다리는 것도 취소", "Stop and clear the queue")
            } else {
                tr!("매크로 중지", "Stop macro")
            };
            ui.button(Area { x: right, w, ..area }, (label, 12.0), Style::Link, Action::StopMacros, tip);
        }
        // 이름이 길면 이름만 줄이고 몇 번째인지는 남긴다.
        let (left, font) = (icon.right() + ui.px(5.0), Font::new(12.0));
        let room = right - left - ui.measure(&count, font);
        let used = ui.text(Area { x: left, w: room, ..area }, Align::Left, &text, font, theme::text());
        let rest = Area { x: left + used, w: right - left - used, ..area };
        ui.text(rest, Align::Left, &count, font, theme::sub());
    }

    /// 방금 한 일을 알리는 줄. 잠깐 보였다가 사라지고, 누르면 바로 사라진다.
    fn toast(&mut self, x: i32, y: i32, w: i32) {
        let Some(toast) = &self.state.toast else { return };
        let ui = &mut self.ui;
        let pad = ui.px(10.0);
        let area = Area::new(x + pad, y, w - 2 * pad, ui.px(34.0));
        ui.fill(area, 9.0, theme::toast());
        ui.spot(area, Action::HideToast, "");
        let mut right = area.right();
        if toast.undo {
            let w = ui.button_width(tr!("되돌리기", "Undo"), 12.0, Style::Link, 12.0);
            right -= w;
            ui.button(Area { x: right, w, ..area }, (tr!("되돌리기", "Undo"), 12.0), Style::Link, Action::Undo, "");
        }
        if let Some(log) = &toast.log {
            let label = tr!("로그 열기", "Open log");
            let w = ui.button_width(label, 12.0, Style::Link, 12.0);
            right -= w;
            ui.button(Area { x: right, w, ..area }, (label, 12.0), Style::Link, Action::OpenLog(log.clone()), "");
        }
        let left = area.x + ui.px(12.0);
        let (line, font) = (Area { x: left, w: right - left, ..area }, Font::new(12.0));
        ui.text(line, Align::Left, &toast.text, font, theme::text());
        if ui.is_cut(&toast.text, font, line.w) {
            ui.note(line, toast.text.clone());
        }
    }
}

type Button = (&'static str, Color, Action, Cow<'static, str>);

/// 켜고 끄는 제목 줄 버튼. 켜져 있으면 강조색이다.
fn on(on: bool, glyph: &'static str, action: Action, tip: &'static str) -> Button {
    (glyph, if on { theme::accent() } else { theme::sub() }, action, tip.into())
}

/// 게임에서 행동력을 부르는 이름.
fn stamina_label(game: &Game) -> &'static str {
    stamina::kind(game.preset_id.as_deref()).map_or(tr!("행동력", "Stamina"), |kind| kind.label)
}

/// 누를 수 있는 알약.
fn chip(ui: &mut Ui, area: Area, (text, font): (&str, Font), color: Color, back: Color, action: Action, tip: String) {
    let opacity = if ui.hot(area) { 0.8 } else { 1.0 };
    ui.faded(opacity, |ui| ui.pill(area, 8.0, text, font, color, back));
    ui.spot(area, action, tip);
}

/// 지금 할 수 없는 숙제는 흐리게 한다.
fn dimmed(task: &TaskInfo) -> f32 {
    if task.needs_period() {
        1.0
    } else if task.is_upcoming() {
        0.45
    } else if task.is_ended() {
        0.5
    } else {
        1.0
    }
}

fn count_stepper<'t>(task: &TaskInfo, suffix: &'t str) -> Stepper<'t> {
    let id = &task.task.id;
    Stepper {
        value: task.count,
        min: 0,
        max: task.task.target,
        suffix,
        progress: true,
        down: Action::Step(id.clone(), -1),
        up: Action::Step(id.clone(), 1),
        number: Action::TypeCount(id.clone()),
    }
}

/// `tag_line`이 쓰는 폭. 체크하면 말이 바뀌므로 둘 중 긴 쪽에 맞춘다.
fn tag_width(ui: &mut Ui, task: &TaskInfo) -> i32 {
    let [before, after] = task.remaining_texts().map(|text| ui.measure(&text, Font::new(11.0)));
    let label = ui.pill_width(task.task.kind.label(), Font::new(10.0).semibold(), 5.0);
    label + ui.px(7.0) + ui.px(10.0) + ui.px(3.0) + before.max(after)
}

/// 주기와 초기화까지 남은 시간. 이름 옆이나 아래에 적는다.
fn tag_line(ui: &mut Ui, task: &TaskInfo, area: Area, color: Color) {
    let (label, font) = (task.task.kind.label(), Font::new(10.0).semibold());
    let pill = Area { w: ui.pill_width(label, font, 5.0), ..area };
    ui.pill(pill, 4.0, label, font, color, color.with_alpha(0x30));
    let clock = Area::new(pill.right() + ui.px(7.0), area.y, ui.px(10.0), area.h);
    ui.glyph(clock, "\u{E823}", 10.0, color);
    let x = clock.right() + ui.px(3.0);
    let rest = Area::new(x, area.y, area.right() - x, area.h);
    ui.text(rest, Align::Left, &task.remaining_text(), Font::new(11.0), color);
}
