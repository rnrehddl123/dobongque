//! 버튼, 알약, 입력 칸 같은 부품. 그릴 것(`Item`)과 누를 수 있는 자리(`Spot`)를 함께 쌓는다.
//!
//! 치수는 DIP(96dpi 기준)로 받고 자리는 실제 화소로 다룬다.

use crate::action::{Action, Menu};
use crate::canvas::{Area, Color, Item, Paint, Shape};
use crate::strip::Tabs;
use crate::text::{Font, Fonts, LINE};
use crate::theme::{self, Icons};
use dobongque_core::Game;
use std::borrow::Cow;

/// 화면에 놓은 자리 하나. 겹치면 나중에 놓은 것이 위에 있다.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub area: Area,
    /// 스크롤로 가려진 부분까지 합친 원래 자리
    pub whole: Area,
    pub action: Option<Action>,
    pub menu: Option<Menu>,
    /// 마우스를 올리고 있으면 보이는 설명
    pub tip: Cow<'static, str>,
}

impl Spot {
    /// 아이콘 줄은 좌우 키로 움직인다. 끌기 전용 자리와 알림 바탕은 탭 순서에서 뺀다.
    pub fn keyboard(&self, tabs: Area) -> Option<&Action> {
        let action = self.action.as_ref()?;
        match action {
            Action::MoveWindow | Action::DragTask(_) | Action::Scroll | Action::HideToast => None,
            Action::ShowGame(_) | Action::ShowToday if !self.area.intersect(tabs).is_empty() => None,
            _ => Some(action),
        }
    }
}

/// 다 만든 화면 한 장.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub w: i32,
    pub h: i32,
    pub items: Vec<Item>,
    pub spots: Vec<Spot>,
    /// 스크롤되는 자리와 그 안에 든 내용의 높이
    pub view: Area,
    pub content: i32,
    /// 글자를 적고 있는 칸. 스크롤로 가려져도 원래 크기 그대로다.
    pub field: Option<Area>,
    /// 옆으로 스크롤되는 아이콘 줄 (위젯에서만)
    pub tabs: Tabs,
}

impl Frame {
    fn find<T>(&self, at: (i32, i32), get: impl Fn(&Spot) -> Option<T>) -> Option<T> {
        self.spots.iter().rev().filter(|s| s.area.contains(at)).find_map(get)
    }

    /// 그 자리를 누르면 할 일과 그 범위.
    pub fn action(&self, at: (i32, i32)) -> Option<(&Action, Area)> {
        let spots = self.spots.iter().rev().filter(|s| s.area.contains(at));
        spots.into_iter().find_map(|s| Some((s.action.as_ref()?, s.area)))
    }

    pub fn menu(&self, at: (i32, i32)) -> Option<Menu> {
        self.find(at, |s| s.menu.clone())
    }

    pub fn tip(&self, at: (i32, i32)) -> Option<Cow<'static, str>> {
        self.find(at, |s| (!s.tip.is_empty()).then(|| s.tip.clone()))
    }

    /// 그 일을 하는 자리. 입력 칸을 얹거나 끌고 있는 것을 다시 찾을 때 쓴다.
    pub fn place(&self, action: &Action) -> Option<Area> {
        self.spots.iter().find(|s| s.action.as_ref() == Some(action)).map(|s| s.area)
    }

    pub fn max_scroll(&self) -> i32 {
        (self.content - self.view.h).max(0)
    }
}

/// 만드는 데 시간이 걸려 계속 쓰는 것.
pub struct Tools {
    pub fonts: Fonts,
    pub icons: Icons,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// 글자 버튼의 모양.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Plain,
    /// 그 창에서 가장 중요한 버튼
    Accent,
    /// 지우는 버튼
    Danger,
    /// 바탕 없이 강조색 글자만
    Link,
}

/// 횟수를 바꾸는 "− 1/3 +".
pub struct Stepper<'a> {
    pub value: i32,
    pub min: i32,
    pub max: i32,
    pub suffix: &'a str,
    /// 숙제 줄의 진행 횟수인지. 다 채우면 초록색이 된다.
    pub progress: bool,
    pub down: Action,
    pub up: Action,
    pub number: Action,
}

pub const STEPPER_HEIGHT: f32 = 24.0;

pub struct Ui<'a> {
    tools: &'a mut Tools,
    pub scale: f32,
    pub pointer: Option<(i32, i32)>,
    /// 글자를 적고 있는 자리. 위에 입력 칸이 얹혀 있으므로 글자를 그리지 않는다.
    pub typing: Option<&'a Action>,
    /// 키보드로 옮겨 간 자리. 테두리를 둘러 알려 준다.
    pub focus: Option<&'a Action>,
    pub clip: Area,
    /// 지금 쌓는 것 전체에 곱하는 불투명도
    pub opacity: f32,
    pub items: Vec<Item>,
    pub spots: Vec<Spot>,
    pub field: Option<Area>,
}

impl<'a> Ui<'a> {
    pub fn new(tools: &'a mut Tools, scale: f32, pointer: Option<(i32, i32)>, typing: Option<&'a Action>) -> Self {
        tools.fonts.next_round();
        let clip = Area::new(-10_000, -10_000, 1_000_000, 1_000_000);
        let (items, spots) = (Vec::new(), Vec::new());
        Self { tools, scale, pointer, typing, focus: None, clip, opacity: 1.0, items, spots, field: None }
    }

    pub fn px(&self, dip: f32) -> i32 {
        (dip * self.scale).round() as i32
    }

    /// 글자 한 줄의 높이.
    pub fn line(&self, size: f32) -> i32 {
        self.px(size * LINE)
    }

    pub fn faded(&mut self, opacity: f32, draw: impl FnOnce(&mut Self)) {
        let before = self.opacity;
        self.opacity *= opacity;
        draw(self);
        self.opacity = before;
    }

    // ───── 도형과 글자 ─────

    fn push(&mut self, area: Area, shape: Shape) {
        self.items.push(Item { area, clip: self.clip, shape });
    }

    pub fn fill(&mut self, area: Area, radius: f32, color: Color) {
        self.paint(area, [radius; 4], Paint::Solid(color));
    }

    pub fn paint(&mut self, area: Area, radii: [f32; 4], paint: Paint) {
        let fade = |color: Color| color.fade(self.opacity);
        let paint = match paint {
            Paint::Solid(color) => Paint::Solid(fade(color)),
            Paint::Down(from, to) => Paint::Down(fade(from), fade(to)),
            Paint::Across(from, to) => Paint::Across(fade(from), fade(to)),
        };
        self.push(area, Shape::Fill { radii: radii.map(|r| r * self.scale), paint });
    }

    pub fn outline(&mut self, area: Area, radius: f32, width: f32, color: Color) {
        let (radius, width) = (radius * self.scale, self.px(width).max(1));
        self.push(area, Shape::Outline { radius, width, color: color.fade(self.opacity) });
    }

    pub fn shadow(&mut self, area: Area, radius: f32, blur: f32, opacity: f32) {
        self.push(area, Shape::Shadow { radius: radius * self.scale, blur: blur * self.scale, opacity });
    }

    pub fn measure(&mut self, text: &str, font: Font) -> i32 {
        self.tools.fonts.text(text, font, self.scale, None).w
    }

    /// 상자 안에 한 줄로 적는다. 넘치면 말줄임표로 줄인다. 실제로 쓴 폭을 돌려준다.
    pub fn text(&mut self, area: Area, align: Align, text: &str, font: Font, color: Color) -> i32 {
        let text = self.tools.fonts.text(text, font, self.scale, Some(area.w));
        let x = match align {
            Align::Left => area.x,
            Align::Center => area.x + (area.w - text.w).div_euclid(2),
            Align::Right => area.right() - text.w,
        };
        let y = area.y + (area.h - text.h).div_euclid(2);
        if !text.area.is_empty() {
            let at = Area::new(x + text.area.x, y + text.area.y, text.area.w, text.area.h);
            self.push(at, Shape::Text { mask: text.mask.clone(), color: color.fade(self.opacity) });
        }
        text.w
    }

    /// 한 줄로 적으면 그 폭에서 뒤가 잘리는지.
    pub fn is_cut(&mut self, text: &str, font: Font, w: i32) -> bool {
        self.tools.fonts.text(text, font, self.scale, Some(w)).cut
    }

    /// 폭에 맞춰 줄을 바꿔 적고 높이를 돌려준다.
    pub fn paragraph(&mut self, x: i32, y: i32, w: i32, text: &str, font: Font, color: Color) -> i32 {
        let text = self.tools.fonts.text(text, font.wrap(), self.scale, Some(w));
        if !text.area.is_empty() {
            let at = Area::new(x + text.area.x, y + text.area.y, text.area.w, text.area.h);
            self.push(at, Shape::Text { mask: text.mask.clone(), color: color.fade(self.opacity) });
        }
        text.h
    }

    /// 가운데의 기호 하나.
    pub fn glyph(&mut self, area: Area, glyph: &str, size: f32, color: Color) {
        self.text(area, Align::Center, glyph, Font::icon(size), color);
    }

    // ───── 자리 ─────

    /// 마우스가 올라와 있는지.
    pub fn hot(&self, area: Area) -> bool {
        self.pointer.is_some_and(|at| area.intersect(self.clip).contains(at))
    }

    fn place(&mut self, area: Area, action: Option<Action>, menu: Option<Menu>, tip: Cow<'static, str>) {
        if action.is_some() && action.as_ref() == self.focus {
            self.outline(area.inset(-self.px(2.0)), 8.0, 1.5, theme::accent());
        }
        if action.is_some() && action.as_ref() == self.typing {
            self.field = Some(area);
        }
        let whole = area;
        let area = area.intersect(self.clip);
        if !area.is_empty() {
            self.spots.push(Spot { area, whole, action, menu, tip });
        }
    }

    pub fn spot(&mut self, area: Area, action: Action, tip: impl Into<Cow<'static, str>>) {
        self.place(area, Some(action), None, tip.into());
    }

    /// 누를 수는 없고 설명만 보이는 자리.
    pub fn note(&mut self, area: Area, tip: impl Into<Cow<'static, str>>) {
        self.place(area, None, None, tip.into());
    }

    pub fn menu(&mut self, area: Area, menu: Menu) {
        self.place(area, None, Some(menu), "".into());
    }

    /// `first` 뒤에 쌓은 것을 옮기고 그 안에서만 보이게 한다.
    pub fn shift(&mut self, first: (usize, usize), by: (i32, i32), view: Area) {
        let shift = |area: Area| Area::new(area.x + by.0, area.y + by.1, area.w, area.h);
        for item in &mut self.items[first.0..] {
            item.area = shift(item.area);
            item.clip = shift(item.clip).intersect(view);
        }
        for spot in &mut self.spots[first.1..] {
            spot.area = shift(spot.area).intersect(view);
            spot.whole = shift(spot.whole);
        }
        self.field = self.field.map(shift);
    }

    pub fn mark(&self) -> (usize, usize) {
        (self.items.len(), self.spots.len())
    }

    pub fn rewind(&mut self, (items, spots): (usize, usize)) {
        self.items.truncate(items);
        self.spots.truncate(spots);
    }

    // ───── 부품 ─────

    /// 카드의 바탕. 내용을 다 쌓은 뒤 돌려준 번호로 `close_card`를 불러 높이를 정한다.
    pub fn card(&mut self, x: i32, y: i32, w: i32) -> usize {
        let area = Area::new(x, y, w, 0);
        self.outline(area, 12.0, 1.0, theme::card_edge());
        // 바탕이 테두리 밑까지 가면 테두리만 두 번 밝아진다.
        self.fill(area.inset(self.px(1.0)), 11.0, theme::card());
        self.items.len() - 2
    }

    pub fn close_card(&mut self, card: usize, bottom: i32) {
        let [edge, back] = &mut self.items[card..card + 2] else { return };
        edge.area.h = bottom - edge.area.y;
        back.area.h = edge.area.h - 2 * (back.area.y - edge.area.y);
    }

    /// 기호 버튼. 켜져 있으면 강조색으로 그린다.
    pub fn icon_button(
        &mut self,
        area: Area,
        (glyph, size): (&str, f32),
        color: Color,
        action: Action,
        tip: impl Into<Cow<'static, str>>,
    ) {
        let hot = self.hot(area);
        if hot {
            self.fill(area, 6.0, theme::hover());
        }
        // 켜진 표시와 상태 색은 마우스를 올려도 그대로 둔다.
        let color = if hot && color == theme::sub() { theme::text() } else { color };
        self.glyph(area, glyph, size, color);
        self.spot(area, action, tip);
    }

    /// 글자 버튼의 폭. 글자 좌우에 `pad`씩 둔다.
    pub fn button_width(&mut self, label: &str, size: f32, style: Style, pad: f32) -> i32 {
        self.measure(label, Self::button_font(size, style)) + 2 * self.px(pad)
    }

    fn button_font(size: f32, style: Style) -> Font {
        let font = Font::new(size);
        if matches!(style, Style::Accent | Style::Link) { font.semibold() } else { font }
    }

    pub fn button(
        &mut self,
        area: Area,
        (label, size): (&str, f32),
        style: Style,
        action: Action,
        tip: impl Into<Cow<'static, str>>,
    ) {
        let (back, color) = match style {
            Style::Plain => (theme::field(), theme::text()),
            Style::Accent => (theme::accent(), theme::on_color()),
            Style::Danger => (theme::field(), theme::urgent()),
            Style::Link => (Color::CLEAR, theme::accent()),
        };
        let opacity = if self.hot(area) { 0.8 } else { 1.0 };
        self.faded(opacity, |ui| {
            ui.fill(area, 6.0, back);
            ui.text(area, Align::Center, label, Self::button_font(size, style), color);
        });
        self.spot(area, action, tip);
    }

    /// 여럿 중 하나를 고르거나 켜고 끄는 알약.
    pub fn choice(
        &mut self,
        area: Area,
        (label, size): (&str, f32),
        on: bool,
        action: Action,
        tip: impl Into<Cow<'static, str>>,
    ) {
        self.fill(area, 6.0, if on { theme::accent() } else { theme::field() });
        if self.hot(area) {
            self.outline(area, 6.0, 1.0, theme::choice_edge());
        }
        let font = Font::new(size);
        let (font, color) = if on { (font.semibold(), theme::on_color()) } else { (font, theme::text()) };
        self.text(area, Align::Center, label, font, color);
        self.spot(area, action, tip);
    }

    /// 글자를 적는 칸. 비어 있으면 안내 문구를 보인다.
    pub fn field(&mut self, area: Area, text: &str, hint: &str, action: Action) {
        self.fill(area, 6.0, theme::field());
        if self.typing == Some(&action) {
            self.outline(area, 6.0, 1.0, theme::accent().with_alpha(0x99));
        } else {
            let (text, color) = if text.is_empty() { (hint, theme::sub()) } else { (text, theme::text()) };
            let pad = self.px(9.0);
            let inside = Area::new(area.x + pad, area.y, area.w - 2 * pad, area.h);
            self.text(inside, Align::Left, text, Font::new(13.0), color);
        }
        self.spot(area, action, "");
    }

    /// 여러 줄을 적는 칸. 넘치는 줄은 가린다.
    pub fn text_box(&mut self, area: Area, text: &str, hint: &str, action: Action) {
        self.fill(area, 6.0, theme::field());
        if self.typing == Some(&action) {
            self.outline(area, 6.0, 1.0, theme::accent().with_alpha(0x99));
        } else {
            let (text, color) = if text.is_empty() { (hint, theme::sub()) } else { (text, theme::text()) };
            let inside = area.inset(self.px(9.0));
            let first = self.mark();
            self.paragraph(inside.x, inside.y, inside.w, text, Font::new(13.0), color);
            self.shift(first, (0, 0), inside);
        }
        self.spot(area, action, "");
    }

    /// 체크박스 모양. `part`는 횟수 숙제를 일부만 했을 때 아래부터 차오르는 정도(0~1)다.
    pub fn check_box(&mut self, x: i32, y: i32, done: bool, part: f32) {
        let area = Area::new(x, y, self.px(17.0), self.px(17.0));
        if done {
            self.fill(area, 5.5, theme::done());
            self.text(area, Align::Center, "\u{E73E}", Font::icon(10.0).bold(), theme::on_color());
            return;
        }
        let width = self.px(1.5).max(1);
        let inside = area.inset(width);
        let h = (inside.h as f32 * part).round() as i32;
        if h > 0 {
            let filled = Area::new(inside.x, inside.bottom() - h, inside.w, h);
            self.paint(filled, [0.0, 0.0, 4.0, 4.0], Paint::Solid(theme::accent().fade(0.8)));
        }
        self.outline(area, 5.5, 1.5, theme::check_edge());
    }

    /// 얇은 진행률 막대.
    pub fn progress(&mut self, area: Area, amount: f32, paint: Paint) {
        self.fill(area, 1.5, theme::track());
        let w = (area.w as f32 * amount).round() as i32;
        if w > 0 {
            self.paint(Area::new(area.x, area.y, w.max(area.h), area.h), [1.5; 4], paint);
        }
    }

    /// 글자를 넣은 알약의 폭.
    pub fn pill_width(&mut self, text: &str, font: Font, pad: f32) -> i32 {
        self.measure(text, font) + 2 * self.px(pad)
    }

    pub fn pill(&mut self, area: Area, radius: f32, text: &str, font: Font, color: Color, back: Color) {
        self.fill(area, radius, back);
        self.text(area, Align::Center, text, font, color);
    }

    const NUMBER: Font = Font::new(12.0).semibold();

    pub fn stepper_width(&mut self, stepper: &Stepper) -> i32 {
        // 숫자를 올리는 동안 폭이 변하면 버튼이 마우스 밑에서 움직인다. 가장 긴 숫자에 맞춘다.
        let widest = format!("{}{}", stepper.max.min(99), stepper.suffix);
        let number = self.measure(&widest, Self::NUMBER) + self.px(10.0);
        number.max(self.px(32.0)) + 2 * self.px(STEPPER_HEIGHT)
    }

    pub fn stepper(&mut self, area: Area, stepper: Stepper) {
        let Stepper { value, min, max, suffix, progress, down, up, number } = stepper;
        let (color, back) = if progress && value >= max {
            (theme::done(), theme::soft(theme::done()))
        } else if value > min {
            (theme::accent(), theme::soft(theme::accent()))
        } else {
            (theme::sub(), theme::field())
        };
        self.fill(area, 9.0, back);
        let side = area.h;
        let middle = Area::new(area.x + side, area.y, area.w - 2 * side, area.h);
        if self.typing != Some(&number) {
            self.text(middle, Align::Center, &format!("{value}{suffix}"), Self::NUMBER, color);
        }
        self.spot(middle, number, tr!("눌러서 숫자를 직접 입력", "Click to type a number"));
        // 끝에 닿은 버튼은 끄지 않고 흐리게만 한다. 꺼진 버튼을 누르면 뒤에 있는 숙제 줄이 대신 눌린다.
        let sides = [
            (area.x, "\u{E738}", value > min, down, tr!("하나 줄이기", "Decrease by one")),
            (middle.right(), "\u{E710}", value < max, up, tr!("하나 늘리기", "Increase by one")),
        ];
        for (x, glyph, enabled, action, tip) in sides {
            let area = Area::new(x, area.y, side, side);
            self.faded(if enabled { 1.0 } else { 0.3 }, |ui| {
                ui.icon_button(area, (glyph, 10.0), theme::sub(), action, tip);
            });
        }
    }

    /// 게임 아이콘. 올린 것이 먼저고, 그림이 없으면 이름 첫 글자로 대신한다.
    pub fn game_icon(&mut self, area: Area, radius: f32, letter: f32, game: &Game) {
        if let Some(pixels) = self.tools.icons.get(game, area.w) {
            self.push(area, Shape::Image { pixels, radius: radius * self.scale, opacity: self.opacity });
        } else {
            self.fill(area, radius, theme::monogram(&game.name));
            let first = crate::info::monogram(&game.name);
            self.text(area, Align::Center, &first, Font::new(letter).bold(), theme::INK);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn tools() -> Tools {
        Tools { fonts: Fonts::new().unwrap(), icons: Icons::default() }
    }

    #[test]
    fn 겹친_자리는_위에_놓은_것부터_찾는다() {
        let mut tools = tools();
        let mut ui = Ui::new(&mut tools, 1.0, None, None);
        let row = Area::new(0, 0, 100, 30);
        ui.spot(row, Action::Check("a".into()), "줄");
        ui.menu(row, Menu::Task("a".into()));
        ui.spot(Area::new(80, 0, 20, 30), Action::Step("a".into(), 1), "");
        ui.note(Area::new(40, 0, 10, 30), "설명만");
        let frame = Frame { items: ui.items, spots: ui.spots, ..Frame::default() };
        assert_eq!(frame.action((5, 5)), Some((&Action::Check("a".into()), row)));
        assert_eq!(frame.action((85, 5)).unwrap().0, &Action::Step("a".into(), 1));
        assert_eq!(frame.action((45, 5)).unwrap().0, &Action::Check("a".into()));
        assert_eq!(frame.menu((85, 5)), Some(Menu::Task("a".into())));
        assert_eq!((frame.tip((85, 5)).as_deref(), frame.tip((45, 5)).as_deref()), (Some("줄"), Some("설명만")));
        assert_eq!((frame.action((5, 30)), frame.place(&Action::Undo)), (None, None));
    }

    #[test]
    fn 스크롤로_가려진_자리는_눌리지_않는다() {
        let mut tools = tools();
        let mut ui = Ui::new(&mut tools, 1.5, None, None);
        assert_eq!((ui.px(1.0), ui.px(17.0), ui.line(13.0)), (2, 26, 26));
        ui.fill(Area::new(0, 0, 10, 10), 0.0, theme::text());
        let first = ui.mark();
        for i in 0..5 {
            ui.fill(Area::new(0, i * 20, 50, 20), 0.0, theme::text());
            ui.spot(
                Area::new(0, i * 20, 50, 20),
                Action::PickDay(dobongque_core::DateTime::day(2026, 1, i as u32 + 1)),
                "",
            );
        }
        let view = Area::new(0, 0, 50, 45);
        ui.shift(first, (0, -30), view);
        let shown: Vec<_> = ui.spots.iter().map(|s| (s.area.y, s.area.h)).collect();
        assert_eq!(shown, [(0, 0), (0, 10), (10, 20), (30, 15), (50, 0)]);
        assert!(ui.items[0].clip != view && ui.items[2].clip == view && ui.items[2].area.y == -10);
        ui.rewind(first);
        assert_eq!(ui.mark(), (1, 0));
    }

    #[test]
    fn 마우스를_올리면_밝아진다() {
        let mut tools = tools();
        let area = Area::new(0, 0, 26, 26);
        let mut draw = |pointer| {
            let mut ui = Ui::new(&mut tools, 1.0, pointer, None);
            ui.icon_button(area, ("\u{E70F}", 12.0), theme::sub(), Action::ToggleEditing, "편집");
            ui.items
        };
        let (cold, hot) = (draw(None), draw(Some((3, 3))));
        assert_eq!((cold.len(), hot.len()), (1, 2));
        assert!(matches!(&hot[1].shape, Shape::Text { color, .. } if *color == theme::text()));
        assert_eq!(draw(Some((26, 3))), cold);
    }

    #[test]
    fn 횟수_버튼은_숫자가_늘어도_자리를_지킨다() {
        let mut tools = tools();
        let mut ui = Ui::new(&mut tools, 1.0, None, None);
        let stepper = |value| Stepper {
            value,
            min: 0,
            max: 20,
            suffix: "/20",
            progress: true,
            down: Action::Step("a".into(), -1),
            up: Action::Step("a".into(), 1),
            number: Action::TypeCount("a".into()),
        };
        let w = ui.stepper_width(&stepper(1));
        assert_eq!(w, ui.stepper_width(&stepper(20)));
        ui.stepper(Area::new(0, 0, w, 24), stepper(20));
        let spots: Vec<_> = ui.spots.iter().map(|s| (s.area.x, s.area.right())).collect();
        assert_eq!(spots, [(24, w - 24), (0, 24), (w - 24, w)]);
    }
}
