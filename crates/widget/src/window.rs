//! Win32 창과 메시지. 창 프로시저는 일어난 일을 줄에 세우기만 하고 `app`이 차례로 처리한다.
//!
//! 제목 줄을 끌거나 입력 칸의 메뉴를 열면 Windows가 자체 루프를 돌며 창 프로시저를 부른다.
//! 그때 상태를 건드리면 처리하던 일과 뒤섞이므로 여기서는 상태를 모른다.

use crate::canvas::{Area, Canvas, Color, Item, difference};
use crate::input::{Cursor, Input, Key};
use crate::theme;
use crate::ui::Frame;
use homework_core::Theme;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io;
use std::ptr::{null, null_mut};
use std::sync::Once;
use windows_sys::Win32::Foundation::{COLORREF, GlobalFree, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::SystemServices::MK_SHIFT;
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{NIN_BALLOONUSERCLICK, NIN_SELECT};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

/// 다른 스레드가 기다리는 화면 스레드를 깨울 때 보낸다.
pub const WAKE: u32 = WM_APP;
/// 트레이 아이콘이 보내는 메시지
pub const TRAY: u32 = WM_APP + 1;
/// 키보드로 트레이 아이콘을 골랐을 때 (NIN_SELECT | NINF_KEY)
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
/// 창에 하나뿐인 단축키의 번호
const HOTKEY: i32 = 1;

/// 창에서 일어난 일.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Input(Input),
    Activated(bool),
    /// 화면 배율이 바뀌었다. 새 dpi와 Windows가 권하는 자리.
    Scaled(u32, i32, i32),
    /// 모니터나 작업 표시줄이 바뀌었다.
    Rearranged,
    /// 절전에서 깨어났다.
    Resumed,
    Close,
    /// 입력 칸의 글자가 바뀌었다. 번호는 어느 입력 칸인지 알려 준다.
    Typed(u16),
    /// 입력 칸에서 벗어났다.
    TypingLeft(u16),
    TrayClicked,
    TrayMenu(i32, i32),
    NoticeClicked,
    /// 탐색기가 다시 켜져 트레이 아이콘이 사라졌다.
    TrayLost,
    /// 어디서든 누를 수 있는 단축키를 눌렀다.
    Hotkey,
}

thread_local! {
    static EVENTS: RefCell<VecDeque<(HWND, Event)>> = const { RefCell::new(VecDeque::new()) };
    static HOVERED: Cell<HWND> = const { Cell::new(null_mut()) };
    /// 메뉴가 떠 있는 동안 다른 창을 누르면 메뉴만 닫히고 그 창은 눌리지 않는다.
    static MENU: Cell<HWND> = const { Cell::new(null_mut()) };
    /// 입력 칸의 바탕색과 그 색의 붓
    static FIELD: Cell<(COLORREF, HBRUSH)> = const { Cell::new((0, null_mut())) };
    static TASKBAR_CREATED: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
}

pub fn push(window: HWND, event: Event) {
    EVENTS.with_borrow_mut(|events| events.push_back((window, event)));
}

pub fn next_event() -> Option<(HWND, Event)> {
    EVENTS.with_borrow_mut(VecDeque::pop_front)
}

pub fn has_events() -> bool {
    EVENTS.with_borrow(|events| !events.is_empty())
}

pub fn set_open_menu(menu: Option<&Window>) {
    MENU.set(menu.map_or(null_mut(), Window::handle));
}

pub fn set_field_color(color: Color, brush: HBRUSH) {
    FIELD.set((color_ref(color), brush));
}

/// 지우려는 붓을 다음 입력 칸이 쓰지 않게 한다.
pub fn forget_field_brush(brush: HBRUSH) {
    if FIELD.get().1 == brush {
        FIELD.set((0, null_mut()));
    }
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub fn color_ref(color: Color) -> COLORREF {
    let [b, g, r, _] = color.0.to_le_bytes();
    u32::from_le_bytes([r, g, b, 0])
}

fn area(r: RECT) -> Area {
    Area::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
}

fn rect(a: Area) -> RECT {
    RECT { left: a.x, top: a.y, right: a.right(), bottom: a.bottom() }
}

/// 화면에서 쓰는 키. 나머지 키는 None이다.
pub fn key(code: WPARAM) -> Option<Key> {
    let held = |code: VIRTUAL_KEY| unsafe { GetKeyState(code.into()) } < 0;
    let ctrl = held(VK_CONTROL);
    Some(match code as VIRTUAL_KEY {
        VK_Z if ctrl => Key::Undo,
        _ if ctrl => return None,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_TAB => Key::Tab(if held(VK_SHIFT) { -1 } else { 1 }),
        VK_RETURN => Key::Enter,
        VK_SPACE => Key::Space,
        VK_ESCAPE => Key::Escape,
        _ => return None,
    })
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wide: WPARAM, long: LPARAM) -> LRESULT {
    let (x, y) = (long as i16 as i32, (long >> 16) as i16 as i32);
    let (low, high) = (wide as u16, (wide >> 16) as u16);
    let event = unsafe {
        match message {
            WM_MOUSEMOVE => {
                if HOVERED.replace(window) != window {
                    let size = size_of::<TRACKMOUSEEVENT>() as u32;
                    let mut leave =
                        TRACKMOUSEEVENT { cbSize: size, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
                    TrackMouseEvent(&mut leave);
                }
                Event::Input(Input::Move(x, y))
            }
            WM_MOUSELEAVE => {
                HOVERED.set(null_mut());
                Event::Input(Input::Leave)
            }
            WM_LBUTTONDOWN => {
                SetCapture(window);
                Event::Input(Input::Down(x, y))
            }
            WM_LBUTTONUP => {
                // 놓은 것을 먼저 줄에 세워야 이어서 오는 WM_CAPTURECHANGED가 누르기를 취소하지 않는다.
                push(window, Event::Input(Input::Up(x, y)));
                ReleaseCapture();
                return 0;
            }
            WM_CAPTURECHANGED => Event::Input(Input::Lost),
            WM_RBUTTONUP => Event::Input(Input::RightUp(x, y)),
            WM_MOUSEWHEEL => {
                Event::Input(Input::Wheel { delta: high as i16 as i32, shift: low as u32 & MK_SHIFT != 0 })
            }
            WM_KEYDOWN => match key(wide) {
                // 키를 계속 누르고 있어도 체크나 삭제를 반복하지 않는다.
                Some(Key::Space | Key::Enter) if long & (1 << 30) != 0 => return 0,
                Some(key) => Event::Input(Input::Key(key)),
                None => return DefWindowProcW(window, message, wide, long),
            },
            WM_ACTIVATE => {
                push(window, Event::Activated(low != 0));
                return DefWindowProcW(window, message, wide, long);
            }
            WM_MOUSEACTIVATE if !MENU.get().is_null() && MENU.get() != window => return MA_ACTIVATEANDEAT as LRESULT,
            WM_DPICHANGED => {
                let place = &*(long as *const RECT);
                Event::Scaled(low.into(), place.left, place.top)
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE => Event::Rearranged,
            WM_POWERBROADCAST if wide as u32 == PBT_APMRESUMEAUTOMATIC => Event::Resumed,
            WM_CLOSE => Event::Close,
            WM_HOTKEY => Event::Hotkey,
            WM_COMMAND => match high.into() {
                EN_CHANGE => Event::Typed(low),
                EN_KILLFOCUS => Event::TypingLeft(low),
                _ => return 0,
            },
            WM_CTLCOLOREDIT if !FIELD.get().1.is_null() => {
                let (back, brush) = FIELD.get();
                SetTextColor(wide as HDC, color_ref(theme::text()));
                SetBkColor(wide as HDC, back);
                return brush as LRESULT;
            }
            // 모양은 마우스가 움직일 때 `set_cursor`로 정한다. 입력 칸은 자기 모양을 쓴다.
            WM_SETCURSOR if wide as HWND == window && long as u16 as u32 == HTCLIENT => return 1,
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                paint(window);
                return 0;
            }
            TRAY => match long as u16 as u32 {
                NIN_SELECT | NIN_KEYSELECT => Event::TrayClicked,
                WM_CONTEXTMENU => Event::TrayMenu(low as i16 as i32, high as i16 as i32),
                NIN_BALLOONUSERCLICK => Event::NoticeClicked,
                _ => return 0,
            },
            _ if message == TASKBAR_CREATED.with(|message| *message) => Event::TrayLost,
            _ => return DefWindowProcW(window, message, wide, long),
        }
    };
    push(window, event);
    0
}

/// 테두리가 있는 창은 `Surface`의 그림을 그대로 옮겨 그린다. 겹쳐 보이는 창에는 WM_PAINT가 할 일이 없다.
unsafe fn paint(window: HWND) {
    unsafe {
        let mut paint = std::mem::zeroed();
        let to = BeginPaint(window, &mut paint);
        let from = GetWindowLongPtrW(window, GWLP_USERDATA) as HDC;
        if !from.is_null() {
            let Area { x, y, w, h } = area(paint.rcPaint);
            BitBlt(to, x, y, w, h, from, x, y, SRCCOPY);
        }
        EndPaint(window, &paint);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 본 위젯
    Widget,
    Menu,
    /// 마우스를 가로채지 않는 설명
    Tip,
    /// 제목 줄이 있는 창
    Dialog,
    /// 위젯 위에 얹는 입력 칸을 담는 창. 겹쳐 보이는 창 안에는 자식 창이 보이지 않아 따로 띄운다.
    Typing,
}

impl Kind {
    fn style(self) -> (WINDOW_EX_STYLE, WINDOW_STYLE) {
        match self {
            Self::Widget => (WS_EX_LAYERED | WS_EX_TOOLWINDOW, WS_POPUP),
            Self::Menu => (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST, WS_POPUP),
            Self::Tip => {
                let through = WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
                (WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | through, WS_POPUP)
            }
            Self::Dialog => (WS_EX_TOOLWINDOW, WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN),
            Self::Typing => (WS_EX_TOOLWINDOW, WS_POPUP | WS_CLIPCHILDREN),
        }
    }
}

const CLASS: windows_sys::core::PCWSTR = w!("HomeworkWidget.Window");

pub struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

impl Window {
    /// 숨긴 채로 만든다.
    pub fn new(kind: Kind, title: &str, owner: Option<&Self>) -> io::Result<Self> {
        static REGISTER: Once = Once::new();
        let (extended, style) = kind.style();
        unsafe {
            let module = GetModuleHandleW(null());
            REGISTER.call_once(|| {
                let class = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(procedure),
                    hInstance: module,
                    hIcon: LoadIconW(module, 1 as _),
                    lpszClassName: CLASS,
                    ..std::mem::zeroed()
                };
                RegisterClassExW(&class);
            });
            let owner = owner.map_or(null_mut(), Self::handle);
            // 항상 위에 있는 위젯에서 연 창이 위젯 뒤로 가지 않게 한다.
            let above = if owner.is_null() { 0 } else { GetWindowLongPtrW(owner, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST };
            let title = wide(title);
            let window = CreateWindowExW(
                extended | above,
                CLASS,
                title.as_ptr(),
                style,
                0,
                0,
                0,
                0,
                owner,
                null_mut(),
                module,
                null(),
            );
            if window.is_null() { Err(io::Error::last_os_error()) } else { Ok(Self(window)) }
        }
    }

    pub fn handle(&self) -> HWND {
        self.0
    }

    /// 글자를 클립보드에 넣는다. 다른 프로그램이 쓰는 중이면 false.
    pub fn copy(&self, text: &str) -> bool {
        const CF_UNICODETEXT: u32 = 13;
        let text = wide(text);
        unsafe {
            if OpenClipboard(self.0) == 0 {
                return false;
            }
            EmptyClipboard();
            let memory = GlobalAlloc(GMEM_MOVEABLE, size_of_val(&text[..]));
            let to = GlobalLock(memory).cast::<u16>();
            let mut done = false;
            if !to.is_null() {
                std::ptr::copy_nonoverlapping(text.as_ptr(), to, text.len());
                GlobalUnlock(memory);
                done = !SetClipboardData(CF_UNICODETEXT, memory).is_null();
            }
            if !done {
                // 넣지 못한 것은 여기서 치운다. 넣은 것은 Windows가 가져간다.
                GlobalFree(memory);
            }
            CloseClipboard();
            done
        }
    }

    pub fn dpi(&self) -> u32 {
        unsafe { GetDpiForWindow(self.0) }
    }

    pub fn area(&self) -> Area {
        let mut place = RECT::default();
        unsafe { GetWindowRect(self.0, &mut place) };
        area(place)
    }

    pub fn is_visible(&self) -> bool {
        unsafe { IsWindowVisible(self.0) != 0 }
    }

    /// 다른 창에 절반 넘게 가려 있는지. 트레이의 숨겨진 아이콘 창이 조금 걸친 것은 치지 않는다.
    pub fn is_covered(&self) -> bool {
        let Area { x, y, w, h } = self.area();
        let hidden = |(i, j): (i32, i32)| {
            let at = POINT { x: x + w * i / 4, y: y + h * j / 4 };
            unsafe { GetAncestor(WindowFromPoint(at), GA_ROOT) != self.0 }
        };
        (1..4).flat_map(|i| (1..4).map(move |j| (i, j))).filter(|at| hidden(*at)).count() > 4
    }

    /// 다른 프로그램의 입력을 빼앗지 않고 보인다.
    pub fn show(&self) {
        unsafe { ShowWindow(self.0, SW_SHOWNOACTIVATE) };
    }

    pub fn hide(&self) {
        unsafe { ShowWindow(self.0, SW_HIDE) };
    }

    /// 앞으로 꺼내 키를 받게 한다.
    pub fn activate(&self) {
        unsafe {
            ShowWindow(self.0, SW_SHOW);
            SetForegroundWindow(self.0);
        }
    }

    pub fn enable(&self, on: bool) {
        unsafe { EnableWindow(self.0, on.into()) };
    }

    pub fn move_to(&self, x: i32, y: i32) {
        unsafe { SetWindowPos(self.0, null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    pub fn set_area(&self, to: Area) {
        unsafe { SetWindowPos(self.0, null_mut(), to.x, to.y, to.w, to.h, SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    pub fn set_topmost(&self, on: bool) {
        let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe { SetWindowPos(self.0, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }

    /// 이 창이나 이 창에서 연 메뉴와 입력 칸이 키를 받고 있는지.
    pub fn is_active(&self) -> bool {
        unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) == self.0 }
    }

    /// 다른 프로그램을 쓰는 중에도 Alt+Shift+H를 받는다. 다른 앱이 먼저 쓰고 있으면 false.
    pub fn listen(&self, on: bool) -> bool {
        unsafe {
            UnregisterHotKey(self.0, HOTKEY);
            on && RegisterHotKey(self.0, HOTKEY, MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, VK_H.into()) != 0
        }
    }

    /// 자식 창까지 통째로 비쳐 보이게 한다. `Surface`로 그리는 창에는 쓰지 않는다.
    pub fn set_alpha(&self, alpha: u8) {
        unsafe {
            let style = GetWindowLongPtrW(self.0, GWL_EXSTYLE);
            SetWindowLongPtrW(self.0, GWL_EXSTYLE, style | WS_EX_LAYERED as isize);
            SetLayeredWindowAttributes(self.0, 0, alpha, LWA_ALPHA);
        }
    }

    pub fn set_title(&self, title: &str) {
        unsafe { SetWindowTextW(self.0, wide(title).as_ptr()) };
    }

    /// 안쪽이 이 크기인 창의 바깥 크기 (제목 줄이 있는 창).
    pub fn outer_size(&self, w: i32, h: i32) -> (i32, i32) {
        let (extended, style) = Kind::Dialog.style();
        let mut outer = RECT { left: 0, top: 0, right: w, bottom: h };
        unsafe { AdjustWindowRectExForDpi(&mut outer, style, 0, extended, self.dpi()) };
        (outer.right - outer.left, outer.bottom - outer.top)
    }

    /// 제목 줄을 테마의 창 바탕과 같은 색으로 맞춘다. 지원하지 않는 Windows에서는 그대로 남는다.
    pub fn color_title(&self) {
        let set = |attribute: DWMWINDOWATTRIBUTE, value: u32| unsafe {
            DwmSetWindowAttribute(self.0, attribute as u32, (&raw const value).cast(), size_of::<u32>() as u32)
        };
        set(DWMWA_USE_IMMERSIVE_DARK_MODE, (theme::current() == Theme::Dark).into());
        set(DWMWA_CAPTION_COLOR, color_ref(theme::dialog()));
        set(DWMWA_TEXT_COLOR, color_ref(theme::text()));
    }
}

/// 창에 올릴 그림을 담는 메모리.
pub struct Surface {
    dc: HDC,
    /// `dc`에 처음부터 들어 있던 그림. 우리 그림을 지우기 전에 되돌려 놓는다.
    empty: HGDIOBJ,
    pixels: *mut u32,
    w: i32,
    h: i32,
    items: Vec<Item>,
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.resize(0, 0);
        unsafe { DeleteDC(self.dc) };
    }
}

impl Default for Surface {
    fn default() -> Self {
        let dc = unsafe { CreateCompatibleDC(null_mut()) };
        Self { dc, empty: null_mut(), pixels: null_mut(), w: 0, h: 0, items: Vec::new() }
    }
}

impl Surface {
    fn resize(&mut self, w: i32, h: i32) {
        unsafe {
            if !self.empty.is_null() {
                DeleteObject(SelectObject(self.dc, self.empty));
            }
            (self.empty, self.pixels, self.w, self.h) = (null_mut(), null_mut(), 0, 0);
            if w <= 0 || h <= 0 {
                return;
            }
            let (bitmap, pixels) = bitmap(w, h);
            if !bitmap.is_null() {
                self.empty = SelectObject(self.dc, bitmap);
                (self.pixels, self.w, self.h) = (pixels, w, h);
            }
        }
    }

    /// 달라진 곳만 다시 그리고 그 범위를 돌려준다. 크기가 바뀌면 전부 다시 그린다.
    pub fn draw(&mut self, frame: &Frame, back: Color) -> Area {
        let all = Area::new(0, 0, frame.w, frame.h);
        let dirty = if (self.w, self.h) == (frame.w, frame.h) {
            difference(&self.items, &frame.items).intersect(all)
        } else {
            self.resize(frame.w, frame.h);
            all
        };
        if dirty.is_empty() || self.pixels.is_null() {
            return Area::default();
        }
        // 이 메모리를 창으로 옮기던 일이 남아 있으면 먼저 끝낸다.
        unsafe { GdiFlush() };
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.pixels, self.w as usize * self.h as usize) };
        Canvas::new(pixels, self.w, self.h).draw(&frame.items, dirty, back);
        self.items.clone_from(&frame.items);
        dirty
    }

    /// 바탕색이 달라져 다음에는 전부 다시 그려야 한다.
    pub fn forget(&mut self) {
        self.resize(0, 0);
    }

    /// 그 자리의 색. 입력 칸의 바탕을 주변과 맞출 때 쓴다.
    pub fn color(&self, x: i32, y: i32) -> Color {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return theme::dialog();
        }
        Color(unsafe { *self.pixels.add((y * self.w + x) as usize) }).with_alpha(0xFF)
    }

    /// 투명도가 있는 창의 그림, 자리, 크기를 한 번에 바꾼다. `alpha`는 창 전체의 불투명도다.
    pub fn show_on(&self, window: &Window, (x, y): (i32, i32), dirty: Area, alpha: u8) {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let whole = dirty == self.area();
        let (at, size, from, dirty) =
            (POINT { x, y }, SIZE { cx: self.w, cy: self.h }, POINT { x: 0, y: 0 }, rect(dirty));
        let update = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            hdcDst: null_mut(),
            pptDst: &at,
            psize: &size,
            hdcSrc: self.dc,
            pptSrc: &from,
            crKey: 0,
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: if whole { null() } else { &dirty },
        };
        unsafe { UpdateLayeredWindowIndirect(window.handle(), &update) };
    }

    pub fn area(&self) -> Area {
        Area::new(0, 0, self.w, self.h)
    }

    /// 제목 줄이 있는 창에 그림을 맡긴다. 창보다 오래 살아야 한다.
    pub fn attach(&self, window: &Window) {
        unsafe { SetWindowLongPtrW(window.handle(), GWLP_USERDATA, self.dc as isize) };
    }

    pub fn invalidate(&self, window: &Window, dirty: Area) {
        unsafe { InvalidateRect(window.handle(), &rect(dirty), 0) };
    }
}

/// 위에서 아래로 담는 32비트 그림과 그 화소. 실패하면 둘 다 null이다.
pub fn bitmap(w: i32, h: i32) -> (HBITMAP, *mut u32) {
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..Default::default()
    };
    let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
    let mut pixels = null_mut();
    let bitmap = unsafe { CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0) };
    (bitmap, pixels.cast())
}

// ───── 화면 ─────

/// 그 자리에서 가장 가까운 모니터의 작업 영역과 배율.
pub fn monitor(near: Area) -> (Area, f32) {
    unsafe {
        let monitor = MonitorFromRect(&rect(near), MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(monitor, &mut info);
        let (mut x, mut y) = (96, 96);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        (area(info.rcWork), x as f32 / 96.0)
    }
}

/// 저장하는 자리(`Left`, `Top`)의 단위. 이전 버전이 로그인할 때의 배율로 나눠 적었다.
pub fn system_scale() -> f32 {
    unsafe { GetDpiForSystem() as f32 / 96.0 }
}

/// Windows 설정에서 애니메이션을 켜 두었는지.
pub fn animates() -> bool {
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    on != 0
}

/// 두 번 누른 것으로 치는 간격 (밀리초).
pub fn double_click_time() -> u64 {
    unsafe { GetDoubleClickTime() }.into()
}

pub fn pointer() -> (i32, i32) {
    let mut at = POINT::default();
    unsafe { GetCursorPos(&mut at) };
    (at.x, at.y)
}

pub fn set_cursor(cursor: Cursor) {
    let name = match cursor {
        Cursor::Arrow => IDC_ARROW,
        Cursor::Hand => IDC_HAND,
        Cursor::Text => IDC_IBEAM,
        Cursor::Vertical => IDC_SIZENS,
    };
    unsafe { SetCursor(LoadCursorW(null_mut(), name)) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{Paint, Shape};

    fn frame(w: i32, h: i32, color: Color) -> Frame {
        let area = Area::new(2, 2, w - 4, h - 4);
        let shape = Shape::Fill { radii: [0.0; 4], paint: Paint::Solid(color) };
        Frame { w, h, items: vec![Item { area, clip: area, shape }], ..Frame::default() }
    }

    #[test]
    fn 달라진_곳만_다시_그린다() {
        let mut surface = Surface::default();
        assert_eq!(surface.color(0, 0), theme::dialog());
        assert_eq!(surface.draw(&frame(20, 10, theme::done()), theme::dialog()), Area::new(0, 0, 20, 10));
        assert_eq!((surface.color(5, 5), surface.color(1, 1)), (theme::done(), theme::dialog()));
        assert!(surface.draw(&frame(20, 10, theme::done()), theme::dialog()).is_empty());
        assert_eq!(surface.draw(&frame(20, 10, theme::soon()), theme::dialog()), Area::new(2, 2, 16, 6));
        assert_eq!(surface.draw(&frame(20, 12, theme::soon()), theme::dialog()), Area::new(0, 0, 20, 12));
        assert_eq!((surface.color(5, 9), surface.color(5, 12)), (theme::soon(), theme::dialog()));
    }

    #[test]
    fn 창을_만들고_일어난_일을_차례로_꺼낸다() {
        let widget = Window::new(Kind::Widget, "시험", None).unwrap();
        let menu = Window::new(Kind::Menu, "", Some(&widget)).unwrap();
        while next_event().is_some() {}
        assert!(!widget.is_visible() && widget.dpi() >= 96);
        let send = |window: &Window, message, wide, long| unsafe { SendMessageW(window.handle(), message, wide, long) };
        let at = |x: i32, y: i32| (y << 16 | x & 0xFFFF) as LPARAM;
        send(&widget, WM_LBUTTONDOWN, 1, at(5, -3));
        send(&widget, WM_LBUTTONUP, 0, at(6, 7));
        send(&widget, WM_MOUSEWHEEL, (-120i32 << 16) as WPARAM | MK_SHIFT as WPARAM, 0);
        send(&widget, WM_KEYDOWN, VK_LEFT.into(), 0);
        send(&widget, WM_KEYDOWN, VK_SPACE.into(), 1 << 30);
        send(&widget, WM_KEYDOWN, VK_RETURN.into(), 1 << 30);
        send(&widget, WM_KEYDOWN, VK_F5.into(), 0);
        send(&widget, WM_COMMAND, (EN_CHANGE as usize) << 16 | 7, 0);
        send(&widget, WM_POWERBROADCAST, PBT_APMSUSPEND as WPARAM, 0);
        send(&widget, WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as WPARAM, 0);
        send(&widget, TRAY, 0, NIN_SELECT as LPARAM);
        send(&widget, WM_HOTKEY, HOTKEY as WPARAM, 0);
        let mut events = std::iter::from_fn(next_event).inspect(|(window, _)| assert_eq!(*window, widget.handle()));
        for expected in [
            Event::Input(Input::Down(5, -3)),
            Event::Input(Input::Up(6, 7)),
            Event::Input(Input::Lost),
            Event::Input(Input::Wheel { delta: -120, shift: true }),
            Event::Input(Input::Key(Key::Left)),
            Event::Typed(7),
            Event::Resumed,
            Event::TrayClicked,
            Event::Hotkey,
        ] {
            assert_eq!(events.next().map(|(_, event)| event), Some(expected));
        }
        assert!(events.next().is_none());
        // 메뉴가 떠 있을 때 위젯을 누르면 메뉴만 닫힌다.
        let click = |window: &Window| send(window, WM_MOUSEACTIVATE, 0, (WM_LBUTTONDOWN << 16 | HTCLIENT) as LPARAM);
        set_open_menu(Some(&menu));
        assert_eq!(click(&widget), MA_ACTIVATEANDEAT as LRESULT);
        assert_ne!(click(&menu), MA_ACTIVATEANDEAT as LRESULT);
        set_open_menu(None);
        assert_ne!(click(&widget), MA_ACTIVATEANDEAT as LRESULT);
    }

    #[test]
    fn 색을_윈도우의_순서로_바꾼다() {
        assert_eq!(color_ref(Color(0xFF12_3456)), 0x0056_3412);
        let (work, scale) = monitor(Area::new(0, 0, 10, 10));
        assert!(work.w > 300 && work.h > 300 && scale >= 1.0 && system_scale() >= 1.0);
    }
}
