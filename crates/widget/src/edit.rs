//! 글자를 적는 칸 위에 얹는 Windows 입력 칸. 한글 조합, 붙여넣기, 글자 선택을 Windows에 맡긴다.

use crate::canvas::{Area, Color};
use crate::window::{self, Kind, Window, wide};
use std::io;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU16, Ordering};
use windows_core::HSTRING;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Controls::{EM_SCROLLCARET, EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETMARGINS, EM_SETSEL};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

/// 입력 칸의 모양과 받는 글자.
pub struct Look<'a> {
    pub family: &'a HSTRING,
    /// 글자 크기 (화소)
    pub size: i32,
    pub weight: i32,
    pub centered: bool,
    pub numeric: bool,
    pub password: bool,
    /// 여러 줄을 적는 칸인지
    pub lines: bool,
    pub limit: usize,
}

pub struct Edit {
    /// 이 칸에서 온 알림인지 알아보는 번호
    pub id: u16,
    control: HWND,
    /// 위젯 위에서는 입력 칸을 담는 창을 따로 띄운다.
    host: Option<Window>,
    owner: HWND,
    font: HFONT,
    brush: HBRUSH,
    back: Color,
    /// 글자 한 줄의 높이
    line: i32,
    lines: bool,
    place: Area,
    hint: String,
}

impl Drop for Edit {
    fn drop(&mut self) {
        unsafe {
            // 없어지는 칸에 키 입력이 남지 않게 먼저 돌려준다.
            SetFocus(self.owner);
            DestroyWindow(self.control);
            self.host = None;
            DeleteObject(self.font);
            window::forget_field_brush(self.brush);
            DeleteObject(self.brush);
        }
    }
}

impl Edit {
    /// 제목 줄이 있는 창에서는 그 안에(`inside`), 위젯에서는 그 위에 만든다. 자리는 `place`로 정한다.
    pub fn open(owner: &Window, inside: bool, look: &Look, text: &str) -> io::Result<Self> {
        static NEXT: AtomicU16 = AtomicU16::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let host = if inside { None } else { Some(Window::new(Kind::Typing, "", Some(owner))?) };
        let parent = host.as_ref().unwrap_or(owner).handle();
        let pick = |on: bool, style: i32| if on { style } else { 0 };
        // 여러 줄이면 폭에 맞춰 줄을 바꾸고 Enter도 글자로 받는다.
        let wrap = if look.lines { ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN } else { ES_AUTOHSCROLL };
        let style =
            wrap | pick(look.centered, ES_CENTER) | pick(look.numeric, ES_NUMBER) | pick(look.password, ES_PASSWORD);
        unsafe {
            let control = CreateWindowExW(
                0,
                w!("EDIT"),
                null(),
                WS_CHILD | WS_VISIBLE | style as u32,
                0,
                0,
                0,
                0,
                parent,
                id as usize as HMENU,
                null_mut(),
                null(),
            );
            if control.is_null() {
                return Err(io::Error::last_os_error());
            }
            let (charset, quality) = (DEFAULT_CHARSET.into(), ANTIALIASED_QUALITY.into());
            let font =
                CreateFontW(-look.size, 0, 0, 0, look.weight, 0, 0, 0, charset, 0, 0, quality, 0, look.family.as_ptr());
            SendMessageW(control, WM_SETFONT, font as usize, 0);
            SendMessageW(control, EM_SETMARGINS, (EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize, 0);
            SendMessageW(control, EM_SETLIMITTEXT, look.limit, 0);
            let edit = Self {
                id,
                control,
                host,
                owner: owner.handle(),
                font,
                brush: null_mut(),
                back: Color::CLEAR,
                line: line_height(font),
                lines: look.lines,
                place: Area::default(),
                hint: String::new(),
            };
            edit.set_text(text);
            Ok(edit)
        }
    }

    pub fn handle(&self) -> HWND {
        self.control
    }

    /// 칸(`field`) 안에서 글자가 놓이는 자리에 맞춘다. `corner`는 위젯 위에 얹을 때 위젯 왼쪽 위의 자리다.
    pub fn place(&mut self, field: Area, pad: i32, corner: (i32, i32)) {
        let inside = field.inset(pad);
        let place = if self.lines {
            // 아래에 반만 걸친 줄이 보이지 않게 줄 높이에 맞춘다.
            Area { h: (inside.h / self.line).max(1) * self.line, ..inside }
        } else {
            Area { y: field.y, h: field.h, ..inside }.center(inside.w, self.line)
        };
        let place = Area { x: place.x + corner.0, y: place.y + corner.1, ..place };
        if place == self.place {
            return;
        }
        self.place = place;
        let mut inside = place;
        if let Some(host) = &self.host {
            host.set_area(place);
            inside = Area { x: 0, y: 0, ..place };
        }
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        unsafe { SetWindowPos(self.control, null_mut(), inside.x, inside.y, inside.w, inside.h, flags) };
    }

    /// 위젯 위에 얹은 칸은 위젯만큼 비쳐 보이게 한다.
    pub fn set_alpha(&self, alpha: u8) {
        if let Some(host) = &self.host {
            host.set_alpha(alpha);
        }
    }

    /// 주변과 같은 바탕색을 쓴다.
    pub fn set_back(&mut self, back: Color) {
        if back == self.back {
            return;
        }
        unsafe {
            let brush = CreateSolidBrush(window::color_ref(back));
            window::set_field_color(back, brush);
            DeleteObject(std::mem::replace(&mut self.brush, brush));
            self.back = back;
            InvalidateRect(self.control, null(), 1);
        }
    }

    /// 비어 있을 때 흐리게 보이는 안내.
    pub fn set_hint(&mut self, hint: String) {
        if hint != self.hint {
            // 커서가 있어도 글자를 적을 때까지는 보인다 (1).
            unsafe { SendMessageW(self.control, EM_SETCUEBANNER, 1, wide(&hint).as_ptr() as isize) };
            self.hint = hint;
        }
    }

    /// 보이고 키 입력을 받는다. 커서는 글자 끝에 두거나 모두 선택한다.
    pub fn focus(&self, select: bool) {
        if let Some(host) = &self.host {
            host.show();
        }
        unsafe { SetFocus(self.control) };
        self.select(select);
    }

    pub fn select(&self, all: bool) {
        let end = unsafe { GetWindowTextLengthW(self.control) };
        let from = if all { 0 } else { end };
        unsafe { SendMessageW(self.control, EM_SETSEL, from as usize, end as isize) };
        unsafe { SendMessageW(self.control, EM_SCROLLCARET, 0, 0) };
    }

    pub fn text(&self) -> String {
        unsafe {
            let mut units = vec![0u16; GetWindowTextLengthW(self.control) as usize + 1];
            let length = GetWindowTextW(self.control, units.as_mut_ptr(), units.len() as i32);
            String::from_utf16_lossy(&units[..length as usize]).replace("\r\n", "\n")
        }
    }

    pub fn set_text(&self, text: &str) {
        if self.text() != text {
            unsafe { SetWindowTextW(self.control, wide(&text.replace('\n', "\r\n")).as_ptr()) };
        }
    }
}

fn line_height(font: HFONT) -> i32 {
    unsafe {
        let dc = GetDC(null_mut());
        let before = SelectObject(dc, font);
        let mut metrics = TEXTMETRICW::default();
        GetTextMetricsW(dc, &mut metrics);
        SelectObject(dc, before);
        ReleaseDC(null_mut(), dc);
        metrics.tmHeight
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::{Event, next_event};

    #[test]
    fn 글자를_주고받는다() {
        let owner = Window::new(Kind::Widget, "", None).unwrap();
        let family = HSTRING::from("Segoe UI");
        let look = Look {
            family: &family,
            size: 20,
            weight: 400,
            centered: false,
            numeric: false,
            password: false,
            lines: false,
            limit: 5,
        };
        for inside in [false, true] {
            let mut edit = Edit::open(&owner, inside, &look, "보스").unwrap();
            assert_eq!(edit.text(), "보스");
            while next_event().is_some() {}
            edit.set_text("보스");
            assert!(next_event().is_none());
            edit.set_text("던전 3회");
            assert_eq!(edit.text(), "던전 3회");
            let expected = edit.host.as_ref().map_or(owner.handle(), Window::handle);
            assert_eq!(next_event(), Some((expected, Event::Typed(edit.id))));
            edit.place(Area::new(10, 20, 100, 40), 9, (1000, 500));
            assert_eq!((edit.place.x, edit.place.w, edit.place.h), (1019, 82, edit.line));
            assert!(edit.line >= 20 && edit.place.y == 520 + (40 - edit.line) / 2);
            edit.set_back(Color::rgb(0x112233));
            edit.set_hint("이름".into());
            assert!(edit.text() == "던전 3회" && edit.hint == "이름");
        }

        // 여러 줄을 적는 칸은 줄바꿈을 지키고 칸의 위쪽부터 채운다.
        let mut edit = Edit::open(&owner, true, &Look { lines: true, limit: 100, ..look }, "하나\n둘").unwrap();
        assert_eq!(edit.text(), "하나\n둘");
        edit.set_text("하나\n둘\n셋");
        assert_eq!(edit.text(), "하나\n둘\n셋");
        edit.place(Area::new(10, 20, 100, 90), 9, (0, 0));
        assert_eq!((edit.place.x, edit.place.y, edit.place.w), (19, 29, 82));
        assert!(edit.place.h % edit.line == 0 && edit.place.bottom() <= 101);
    }
}
