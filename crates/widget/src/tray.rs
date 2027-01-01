//! 알림 영역(트레이)의 아이콘. 위젯을 숨겨도 오늘 남은 중요 숙제 수를 보여 준다.

use crate::canvas::{Area, Canvas, Color, Paint};
use crate::info::{GameInfo, Today};
use crate::text::Font;
use crate::ui::{Align, Tools, Ui};
use crate::window::{self, TRAY, Window};
use std::ptr::null;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows_sys::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon, HICON, ICONINFO, SM_CXSMICON};

/// 판의 위아래 색. 위젯 안에서 쓰는 색은 밝아서 흰 숫자가 묻히므로 더 진하게 쓴다.
const CALM: [Color; 2] = [Color::rgb(0x5B7BF7), Color::rgb(0x3B3FD8)];
const URGENT: [Color; 2] = [Color::rgb(0xF4564A), Color::rgb(0xC9243A)];
const DONE: [Color; 2] = [Color::rgb(0x2FA56B), Color::rgb(0x14784A)];

/// 아이콘에 적는 것.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    /// 오늘까지 할 중요 숙제가 남았다. 3시간 안에 초기화되면 급한 것이다.
    Left {
        count: usize,
        urgent: bool,
    },
    Done,
}

impl Badge {
    pub fn of(today: Today) -> Self {
        match today.remaining() {
            0 => Self::Done,
            count => Self::Left { count, urgent: today.urgent },
        }
    }

    /// 아이콘에 마우스를 올리면 보이는 설명. 먼저 마감되는 게임부터 남은 수와 시간을 적는다.
    pub fn tip(self, games: &[GameInfo]) -> String {
        let Self::Left { count, .. } = self else {
            return tr!("도봉퀘 · 오늘 할 숙제가 없어요", "DobongQue · nothing left today").into();
        };
        let mut tip = trf!("도봉퀘 · 오늘 {count}개 남음", "DobongQue · {count} left today");
        let mut left: Vec<_> = games.iter().filter_map(|g| Some((g.urgency()?, g))).collect();
        left.sort_by_key(|(at, _)| *at);
        let length = |text: &str| text.encode_utf16().count();
        let mut rest = left.len();
        for (_, game) in left.into_iter().take(TIP_GAMES) {
            let line = trf!("\n{} {}개 · {}", "\n{}: {} · {}", game.game.name, game.remaining(), game.deadline_text());
            let more = if rest > 1 { length(&others(rest - 1)) } else { 0 };
            if length(&tip) + length(&line) + more > TIP_LENGTH {
                break;
            }
            tip += &line;
            rest -= 1;
        }
        if rest > 0 {
            tip += &others(rest);
        }
        tip
    }

    fn colors(self) -> [Color; 2] {
        match self {
            Self::Left { urgent: true, .. } => URGENT,
            Self::Left { .. } => CALM,
            Self::Done => DONE,
        }
    }

    /// 한 변이 `size` 화소인 그림. 투명도를 미리 곱한 값이다.
    pub fn picture(self, size: i32, tools: &mut Tools) -> Vec<u32> {
        // 16칸짜리 모눈에 맞춰 그린다.
        let mut ui = Ui::new(tools, size as f32 / 16.0, None, None);
        let all = Area::new(0, 0, size, size);
        // 앱 아이콘과 같은 둥근 판에 숫자만 크게 적는다. 작업 표시줄에서는 작아서 다른 그림을 넣으면 숫자가 묻힌다.
        let [top, bottom] = self.colors();
        ui.paint(all, [4.0; 4], Paint::Down(top, bottom));
        let (text, font) = match self {
            Self::Left { count, .. } => {
                (count.min(99).to_string(), Font::new(if count < 10 { 14.0 } else { 10.5 }).bold())
            }
            // 작은 크기에서도 보이게 체크박스의 표시보다 굵고 크게 그린다.
            Self::Done => ("\u{E73E}".into(), Font::icon(13.5).bold()),
        };
        // 판보다 넓은 수가 말줄임으로 사라지지 않게 폭을 넉넉히 준다.
        let line = Area { x: -size, w: 3 * size, ..all };
        ui.text(line, Align::Center, &text, font, Color::rgb(0xFFFFFF));
        let items = ui.items;
        let mut pixels = vec![0; (size * size) as usize];
        Canvas::new(&mut pixels, size, size).draw(&items, all, Color::CLEAR);
        pixels
    }
}

/// 설명에 적는 게임 수와 Windows가 받는 글자 수
const TIP_GAMES: usize = 4;
const TIP_LENGTH: usize = 127;

fn others(count: usize) -> String {
    trf!("\n외 {count}개 게임", "\n+{count} more games")
}

/// 아이콘을 넣지 못했을 때 다시 해 보기까지. 로그인 직후처럼 탐색기가 바쁘면 거절하거나 한참 기다리게 한다.
const RETRY: Duration = Duration::from_secs(5);

pub struct Tray {
    window: HWND,
    icon: HICON,
    /// 지금 보이는 그림과 설명
    shown: Option<(Badge, String)>,
    /// 마지막으로 넣지 못한 때
    failed: Option<Instant>,
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.data());
            DestroyIcon(self.icon);
        }
    }
}

impl Tray {
    /// 아이콘은 처음 `update`할 때 나타난다.
    pub fn new(window: &Window) -> Self {
        Self { window: window.handle(), icon: std::ptr::null_mut(), shown: None, failed: None }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let size = size_of::<NOTIFYICONDATAW>() as u32;
        NOTIFYICONDATAW { cbSize: size, hWnd: self.window, uID: 1, ..Default::default() }
    }

    /// 탐색기가 다시 켜졌거나 배율이 바뀌면 다음 `update`에서 다시 만든다.
    pub fn forget(&mut self) {
        (self.shown, self.failed) = (None, None);
    }

    /// 넣지 못했으면 다음에 부를 때 다시 한다. 할 일이 없어도 1분마다 부른다.
    pub fn update(&mut self, badge: Badge, tip: String, tools: &mut Tools) {
        let shown = self.shown.as_ref();
        if shown.is_some_and(|(old, text)| (*old, text) == (badge, &tip))
            || self.failed.is_some_and(|at| at.elapsed() < RETRY)
        {
            return;
        }
        // 설명은 1분마다 바뀌므로 그림은 달라졌을 때만 새로 만든다.
        let redraws = shown.is_none_or(|(old, _)| *old != badge);
        let old = redraws.then(|| {
            // 트레이는 주 모니터에 있다. 시스템 배율은 로그인한 뒤로 바뀌지 않아 쓸 수 없다.
            let dpi = window::monitor(Area::new(0, 0, 1, 1)).1 * 96.0;
            let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi as u32) }.max(16);
            std::mem::replace(&mut self.icon, make_icon(&badge.picture(size, tools), size))
        });
        let done = unsafe {
            let mut data = self.data();
            data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
            data.uCallbackMessage = TRAY;
            data.hIcon = self.icon;
            put(&mut data.szTip, &tip);
            // 이미 있으면 고치고, 없으면 (처음이거나 탐색기가 다시 켜졌으면) 새로 넣는다.
            let mut done = Shell_NotifyIconW(NIM_MODIFY, &data) != 0;
            if !done && Shell_NotifyIconW(NIM_ADD, &data) != 0 {
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                Shell_NotifyIconW(NIM_SETVERSION, &data);
                done = true;
            }
            if let Some(old) = old {
                DestroyIcon(old);
            }
            done
        };
        self.shown = done.then_some((badge, tip));
        self.failed = (!done).then(Instant::now);
    }

    /// 아이콘이 아직 없으면 알릴 수 없다.
    pub fn is_shown(&self) -> bool {
        self.shown.is_some()
    }

    pub fn notify(&self, title: &str, text: &str) {
        let mut data = self.data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_NONE;
        put(&mut data.szInfoTitle, title);
        put(&mut data.szInfo, text);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }
}

/// 넘치면 글자 중간이 아닌 곳에서 자르고, 끝에는 항상 0을 남긴다.
fn put(to: &mut [u16], text: &str) {
    let mut length = 0;
    for c in text.chars() {
        if length + c.len_utf16() >= to.len() {
            break;
        }
        length += c.encode_utf16(&mut to[length..]).len();
    }
    to[length] = 0;
}

fn make_icon(pixels: &[u32], size: i32) -> HICON {
    unsafe {
        let (color, bits) = window::bitmap(size, size);
        if color.is_null() {
            return std::ptr::null_mut();
        }
        // 아이콘은 투명도를 곱하지 않은 색을 받는다.
        for (i, pixel) in pixels.iter().enumerate() {
            let [b, g, r, a] = pixel.to_le_bytes();
            let plain = |c: u8| (c as u32 * 255).checked_div(a.into()).unwrap_or(0).min(255) as u8;
            *bits.add(i) = u32::from_le_bytes([plain(b), plain(g), plain(r), a]);
        }
        let mask = CreateBitmap(size, size, 1, 1, null());
        let icon = CreateIconIndirect(&ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color });
        DeleteObject(mask);
        DeleteObject(color);
        icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::tools;
    use dobongque_core::time::HOUR;
    use dobongque_core::{DateTime, Game, Task};

    #[test]
    fn 남은_수와_급한_정도를_그린다() {
        let today = |done, total, urgent| Badge::of(Today { done, total, finished: done == total, urgent });
        assert_eq!(today(1, 4, true), Badge::Left { count: 3, urgent: true });
        assert_eq!((today(4, 4, false), today(0, 0, false)), (Badge::Done, Badge::Done));

        let mut tools = tools();
        for size in [16, 24, 32] {
            let mut picture = |badge: Badge| badge.picture(size, &mut tools);
            let calm = picture(Badge::Left { count: 12, urgent: false });
            let urgent = picture(Badge::Left { count: 12, urgent: true });
            assert!(calm != urgent && calm != picture(Badge::Left { count: 13, urgent: false }));
            assert_eq!(
                picture(Badge::Left { count: 100, urgent: true }),
                picture(Badge::Left { count: 99, urgent: true })
            );
            // 네 귀퉁이는 비어 있고 가운데는 차 있다.
            for pixels in [calm, urgent, picture(Badge::Done)] {
                assert_eq!(pixels.len(), (size * size) as usize);
                assert!(pixels[0] >> 24 < 0x60 && pixels[(size * size / 2 + size / 2) as usize] >> 24 == 0xFF);
            }
        }
    }

    #[test]
    fn 급한_게임부터_설명한다() {
        let now = DateTime::day(2026, 12, 24).plus(HOUR);
        let game = |name: &str, reset: &str, count: usize| Game {
            name: name.into(),
            reset_time: reset.into(),
            tasks: vec![Task::default(); count],
            ..Game::default()
        };
        let tip = |games: &[Game]| {
            let games = GameInfo::all(games, now);
            Badge::of(Today::of(&games)).tip(&games)
        };
        assert_eq!(tip(&[]), "도봉퀘 · 오늘 할 숙제가 없어요");
        let few = [game("나중", "05:00", 2), game("할 것 없음", "02:00", 0), game("먼저", "03:30", 1)];
        assert_eq!(tip(&few), "도봉퀘 · 오늘 3개 남음\n먼저 1개 · 2시간 30분\n나중 2개 · 4시간 0분");
        // 이미 입장이 막힌 게임은 급하지 않다.
        let raid = Task { cutoff_minutes: Some(180), ..Task::default() };
        let closed = Game { tasks: vec![raid], ..game("마감", "02:00", 0) };
        let text = tip(&[closed, game("나중", "05:00", 2)]);
        assert_eq!(text, "도봉퀘 · 오늘 3개 남음\n나중 2개 · 4시간 0분\n마감 1개 · 입장 마감");
        let many: Vec<_> = (0..6).map(|i| game(&format!("게임{i}"), "05:00", 1)).collect();
        let text = tip(&many);
        assert!(text.contains("게임3") && !text.contains("게임4") && text.ends_with("\n외 2개 게임"), "{text}");
        // 이름이 길면 줄 중간에서 자르지 않고 덜 적는다.
        let long: Vec<_> = (0..6).map(|_| game(&"가".repeat(40), "05:00", 1)).collect();
        let text = tip(&long);
        assert!(text.encode_utf16().count() <= TIP_LENGTH && text.ends_with("\n외 5개 게임"), "{text}");
    }

    #[test]
    fn 어떤_수든_또렷하게_적는다() {
        let mut tools = tools();
        // 배율 100%부터 300%까지의 트레이 아이콘 크기
        for size in [16, 20, 24, 28, 32, 40, 48] {
            let mut seen = std::collections::HashSet::new();
            for count in 1..=99 {
                let pixels = Badge::Left { count, urgent: false }.picture(size, &mut tools);
                let white = pixels.iter().filter(|p| p.to_le_bytes().iter().all(|&c| c > 0xC0)).count();
                assert!(white * 40 >= (size * size) as usize, "{size}: {count}은 흰 화소가 {white}개뿐");
                assert!(seen.insert(pixels), "{size}: {count}이 다른 수와 똑같이 보인다");
            }
        }
    }

    #[test]
    fn 넣지_못한_아이콘은_나중에_다시_넣는다() {
        // 없는 창의 아이콘은 탐색기가 받지 않는다.
        let mut tray = Tray { window: std::ptr::null_mut(), icon: std::ptr::null_mut(), shown: None, failed: None };
        let mut tools = tools();
        tray.update(Badge::Done, String::new(), &mut tools);
        let first = tray.failed;
        assert!(!tray.is_shown() && first.is_some());
        // 바로 다시 하지 않는다.
        tray.update(Badge::Done, String::new(), &mut tools);
        assert_eq!(tray.failed, first);
        tray.failed = first.and_then(|at| at.checked_sub(RETRY));
        tray.update(Badge::Done, String::new(), &mut tools);
        assert!(tray.failed.is_some_and(|at| at.elapsed() < RETRY));
        // 탐색기가 다시 켜지면 기다리지 않는다.
        tray.forget();
        assert!(tray.failed.is_none());
    }

    #[test]
    fn 아이콘을_만들고_글자를_자른다() {
        let icon = make_icon(&[0x8040_4040; 16 * 16], 16);
        assert!(!icon.is_null());
        unsafe { DestroyIcon(icon) };
        let mut to = [7u16; 5];
        put(&mut to, "숙제");
        assert_eq!(to[..3], ['숙' as u16, '제' as u16, 0]);
        put(&mut to, "abc🎮d");
        assert_eq!(to[..4], ['a' as u16, 'b' as u16, 'c' as u16, 0]);
    }
}
