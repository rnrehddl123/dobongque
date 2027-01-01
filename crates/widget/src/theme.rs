//! 색과 게임 아이콘. 색은 웹 화면(style.css)과 같은 값을 쓴다.

use crate::canvas::{Color, shrink};
use crate::picture;
use dobongque_core::{Game, TaskKind, Theme};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

thread_local! {
    static CURRENT: Cell<Theme> = const { Cell::new(Theme::Dark) };
}

/// 이제부터 그리는 것의 테마를 정한다. 이미 그린 화면은 다시 그려야 바뀐다.
pub fn set(theme: Theme) {
    CURRENT.set(theme);
}

pub fn current() -> Theme {
    CURRENT.get()
}

fn pick<T>(dark: T, light: T) -> T {
    match current() {
        Theme::Dark => dark,
        Theme::Light => light,
    }
}

/// 이름마다 어두운 테마와 밝은 테마의 색을 둔다. 앞의 두 자리는 불투명도다.
macro_rules! colors {
    ($($(#[$doc:meta])* $name:ident: $dark:literal, $light:literal;)*) => {
        $($(#[$doc])* pub fn $name() -> Color { Color(pick($dark, $light)) })*
    };
}

colors! {
    text: 0xFFF0_F1F6, 0xFF1C_1E2A;
    /// 보조 글자. 작은 글자가 카드 안의 칩 위에서도 잘 읽히도록 바탕과의 명도 대비를 4.5:1 안팎으로 둔다.
    sub: 0xFFA8_ACC0, 0xFF54_5A70;
    accent: 0xFF7C_9AFF, 0xFF34_54C9;
    done: 0xFF4C_C38A, 0xFF12_693D;
    /// 일주일 안에 끝나는 시즌 숙제
    soon: 0xFFFF_B02E, 0xFF7D_4E00;
    /// 그런 숙제가 있는 게임의 점. 글자가 아니므로 밝은 테마에서는 더 밝다.
    soon_dot: 0xFFFF_B02E, 0xFFC7_7700;
    urgent: 0xFFFF_8A7A, 0xFFA8_2C1C;
    muted: 0xFF9A_9CA8, 0xFF5F_6373;
    error: 0xFFFF_7A7A, 0xFFB3_262A;
    /// 강조색 위에 얹는 글자
    on_color: 0xFF16_171F, 0xFFFF_FFFF;

    body_top: 0xF420_2230, 0xF4F7_F8FC;
    body_bottom: 0xF416_171F, 0xF4E9_ECF5;
    body_edge: 0x26FF_FFFF, 0x2E1B_1F38;
    dialog: 0xFF1A_1B24, 0xFFF5_F6FB;
    card: 0x0FFF_FFFF, 0xB3FF_FFFF;
    card_edge: 0x14FF_FFFF, 0x1A1B_1F38;
    field: 0x16FF_FFFF, 0x141B_1F38;
    hover: 0x1AFF_FFFF, 0x171B_1F38;
    line: 0x1AFF_FFFF, 0x1F1B_1F38;
    /// 달력의 주 사이 가는 줄
    faint_line: 0x12FF_FFFF, 0x171B_1F38;
    track: 0x14FF_FFFF, 0x1F1B_1F38;
    popup: 0xFF23_252F, 0xFFFF_FFFF;
    popup_edge: 0x30FF_FFFF, 0x301B_1F38;
    popup_line: 0x1FFF_FFFF, 0x1F1B_1F38;
    toast: 0xFF2E_3142, 0xFFDC_E1F2;
    check_edge: 0xFF6B_6F80, 0xFF85_8A9E;
    badge: 0xFF3A_3D4E, 0xFFD5_D9E8;
    badge_edge: 0xFF1B_1C26, 0xFFF3_F4FA;
    icon_edge: 0x1FFF_FFFF, 0x1F1B_1F38;
    /// 고를 수 있는 것에 마우스를 올렸을 때의 테두리
    choice_edge: 0x40FF_FFFF, 0x401B_1F38;
    /// 메뉴에서 지금 고른 색이나 값의 테두리
    chosen_edge: 0x60FF_FFFF, 0x601B_1F38;
    scroll: 0x55FF_FFFF, 0x551B_1F38;
    scroll_hot: 0x80FF_FFFF, 0x801B_1F38;

    sunday: 0xFFF0_9A9A, 0xFFAE_3A38;
    saturday: 0xFF9A_B4F0, 0xFF2B_57AD;
    weekday: 0xFFC8_CAD4, 0xFF3A_3D4E;
}

/// 게임의 바탕색 위에 얹는 글자. 바탕색이 테마를 따르지 않으므로 이것도 그대로다.
pub const INK: Color = Color::rgb(0x16171F);

/// 강조색을 옅게 깐 바탕
pub const fn soft(color: Color) -> Color {
    color.with_alpha(0x33)
}

/// 달력 막대의 글자: 게임 색을 옅게 깐 바탕 위에서 잘 읽히도록 밝은 테마에서는 어둡게, 어두운 테마에서는 밝게 올린다.
pub fn bar_text(color: Color) -> Color {
    pick(color.mix(Color::rgb(0xFF_FFFF), 0.62), color.mix(INK, 0.5))
}

/// 달력 막대에 색을 그대로 쓰는 글자의 불투명도. 밝은 바탕에서는 흐리게 하면 읽기 어렵다.
pub fn bar_alpha(dark: u8) -> u8 {
    pick(dark, 0xFF)
}

/// 요일 줄의 일요일과 토요일. 밝은 바탕에서는 흐리게 하면 읽기 어려워 그대로 둔다.
pub fn weekend(color: Color) -> Color {
    pick(color.with_alpha(0xB3), color)
}

pub fn kind(kind: TaskKind) -> Color {
    Color::rgb(match kind {
        TaskKind::Daily => return sub(),
        TaskKind::Weekly => return accent(),
        TaskKind::Monthly => pick(0xC098FF, 0x7038C0),
        TaskKind::Biweekly => pick(0xF0B45A, 0x7D4E00),
        TaskKind::Season => pick(0x5AC8C8, 0x0B686E),
    })
}

/// 달력에서 게임을 구분하는 색. 게임 순서대로 돌려 쓴다.
pub fn event(index: usize) -> Color {
    const DARK: [u32; 10] =
        [0x7C9AFF, 0xF08CB4, 0x4CC38A, 0xF0B45A, 0xC098FF, 0x5AC8C8, 0xE6D05A, 0x6CC0FF, 0xB4D86A, 0xE89AE0];
    const LIGHT: [u32; 10] =
        [0x3454C9, 0xAE2F6B, 0x12693D, 0x7D4E00, 0x7038C0, 0x0B686E, 0x6B5900, 0x1766A3, 0x4C660B, 0x94368B];
    Color::rgb(pick(DARK, LIGHT)[index % DARK.len()])
}
/// 아이콘이 없는 게임의 바탕색. 이름이 같으면 색도 같다.
pub fn monogram(name: &str) -> Color {
    const COLORS: [u32; 6] = [0x6C8CFF, 0xB88CFF, 0xF08CB4, 0xF0A85A, 0x4CC38A, 0x4CB8D8];
    let hash = name.encode_utf16().fold(0u32, |hash, c| hash.wrapping_mul(31).wrapping_add(c.into()) & 0x7FFF_FFFF);
    Color::rgb(COLORS[hash as usize % COLORS.len()])
}

/// 화면에 쓴 크기로 줄여 둔 게임 아이콘. 적힌 글자로 찾는다.
#[derive(Default)]
pub struct Icons(HashMap<String, Own>);

struct Own {
    /// 읽을 수 없는 그림이면 None. 그릴 때마다 다시 읽지 않는다.
    source: Option<Vec<u32>>,
    sizes: HashMap<i32, Rc<Vec<u32>>>,
}

impl Icons {
    /// 게임에 올린 그림. 없으면 None이고 이름 첫 글자로 대신 표시한다.
    pub fn get(&mut self, game: &Game, size: i32) -> Option<Rc<Vec<u32>>> {
        let text = game.icon.as_deref()?;
        if !self.0.contains_key(text) {
            // 바꾸기 전의 그림이 계속 쌓이지 않게 가끔 비운다.
            if self.0.len() >= 100 {
                self.0.clear();
            }
            self.0.insert(text.to_owned(), Own { source: picture::read(text), sizes: HashMap::new() });
        }
        let own = self.0.get_mut(text)?;
        let source = own.source.as_ref()?;
        let made = own.sizes.entry(size).or_insert_with(|| Rc::new(shrink(source, picture::SIDE, size as usize)));
        Some(made.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 읽을_수_없는_그림은_첫_글자로_보인다() {
        let mut icons = Icons::default();
        let broken = Game { icon: Some("그림".into()), ..Game::default() };
        assert!(icons.get(&broken, 45).is_none() && icons.get(&Game::default(), 45).is_none());
    }

    /// WCAG의 명도 대비. `layers`를 밑에서부터 쌓은 바탕 위에 글자를 얹는다.
    fn contrast(text: Color, layers: &[Color]) -> f64 {
        let split = |color: Color| [16, 8, 0].map(|shift| f64::from((color.0 >> shift & 0xFF) as u8));
        let over = |back: [f64; 3], top: Color| {
            let (top, alpha) = (split(top), f64::from(top.0 >> 24) / 255.0);
            std::array::from_fn(|i| back[i] + (top[i] - back[i]) * alpha)
        };
        let light = |color: [f64; 3]| {
            let linear = color.map(|v| {
                let v = v / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            });
            0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
        };
        let back = layers.iter().fold([0.0; 3], |back, layer| over(back, *layer));
        let (a, b) = (light(over(back, text)), light(back));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn 두_테마_모두_글자가_잘_읽힌다() {
        for theme in [Theme::Dark, Theme::Light] {
            set(theme);
            let opaque = |color: Color| color.with_alpha(0xFF);
            let body = [opaque(body_top()), opaque(body_bottom())];
            let mut backs: Vec<Vec<Color>> = body.iter().flat_map(|b| [vec![*b], vec![*b, card()]]).collect();
            backs.extend([vec![dialog()], vec![popup()], vec![toast()]]);
            let kinds = [TaskKind::Weekly, TaskKind::Monthly, TaskKind::Biweekly, TaskKind::Season].map(kind);
            let mut texts = vec![text(), sub(), accent(), done(), soon(), urgent(), muted(), error(), weekday()];
            texts.extend(kinds.into_iter().chain([sunday(), saturday()]));
            for color in &texts {
                for back in &backs {
                    let ratio = contrast(*color, back);
                    assert!(ratio >= 4.5, "{theme:?} {color:?} {back:?} {ratio:.2}");
                }
            }
            // 칸과 옅은 강조 바탕, 꽉 채운 버튼. 어두운 테마의 색은 전부터 쓰던 그대로다.
            let chip = if theme == Theme::Dark { 3.5 } else { 4.4 };
            for back in body {
                assert!(contrast(text(), &[back, card(), field()]) >= 7.0);
                let ratio = contrast(sub(), &[back, card(), field()]);
                assert!(ratio >= chip, "{theme:?} {ratio:.2}");
                for tint in [accent(), done()] {
                    let ratio = contrast(tint, &[back, card(), soft(tint)]);
                    assert!(ratio >= chip, "{theme:?} {tint:?} {ratio:.2}");
                }
                for i in 0..10 {
                    let bar = [back, card(), event(i).with_alpha(0x57)];
                    assert!(contrast(bar_text(event(i)), &bar) >= 4.5, "{theme:?} {i}");
                }
            }
            for back in [accent(), done(), urgent()] {
                assert!(contrast(on_color(), &[back]) >= 4.5, "{theme:?} {back:?}");
            }
            assert!(contrast(text(), &[badge()]) >= 7.0);
        }
        set(Theme::Dark);
    }

    #[test]
    fn 웹_화면과_같은_색을_쓴다() {
        let css = include_str!("../../../web/style.css");
        let dark = css.split(":root {").nth(1).unwrap().split('}').next().unwrap();
        let light = css.split(":root[data-theme=\"light\"] {").nth(1).unwrap().split('}').next().unwrap();
        for (theme, css) in [(Theme::Dark, dark), (Theme::Light, light)] {
            set(theme);
            let mut colors = vec![
                ("bg-top", body_top()),
                ("bg-bottom", body_bottom()),
                ("sheet", popup()),
                ("text", text()),
                ("sub", sub()),
                ("muted", muted()),
                ("accent", accent()),
                ("done", done()),
                ("urgent", urgent()),
                ("soon", soon()),
                ("soon-dot", soon_dot()),
                ("on-color", on_color()),
                ("weekly", kind(TaskKind::Weekly)),
                ("monthly", kind(TaskKind::Monthly)),
                ("biweekly", kind(TaskKind::Biweekly)),
                ("season", kind(TaskKind::Season)),
                ("check-edge", check_edge()),
                ("badge", badge()),
                ("badge-edge", badge_edge()),
                ("sunday", sunday()),
                ("saturday", saturday()),
                ("weekday", weekday()),
            ]
            .into_iter()
            .map(|(name, color)| (name.to_owned(), color))
            .collect::<Vec<_>>();
            colors.extend((0..10).map(|i| (format!("game-{i}"), event(i))));
            for (name, color) in colors {
                let rule = format!("--{name}: #{:06x};", color.0 & 0xFF_FFFF);
                assert!(css.contains(&rule), "{theme:?} {rule}");
            }
        }
        set(Theme::Dark);
    }

    #[test]
    fn 색은_이름과_순서로_정해진다() {
        // 이전 버전과 웹 화면이 같은 이름에 쓰던 색
        assert_eq!(monogram(""), Color::rgb(0x6C8CFF));
        assert_eq!(monogram("a"), Color::rgb([0x6C8CFF, 0xB88CFF, 0xF08CB4, 0xF0A85A, 0x4CC38A, 0x4CB8D8][97 % 6]));
        assert_eq!(event(0), event(10));
        assert_eq!(kind(TaskKind::Weekly), accent());
    }
}
