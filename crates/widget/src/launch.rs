//! 이 PC에 정해 둔 실행 파일로 게임을 연다. 고를 때와 열기 직전에 모두 내 컴퓨터의 .exe나 .lnk인지 다시 본다. 숙제의 매크로는 `runner`가 돌린다.

use crate::window::{Window, wide};
use dobongque_core::launch;
use std::path::Path;
use std::ptr::null;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_sys::w;

/// 긴 경로까지 받는 칸의 크기 (글자)
const ROOM: usize = 2048;

/// 고른 파일을 어디에 쓸지.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Game,
    Task,
}

/// 실행 파일을 고르는 창. 고르지 않고 닫으면 None. `now`가 있으면 그 폴더에서 시작한다.
pub fn pick(owner: &Window, now: Option<&str>, what: Use) -> Option<Result<String, String>> {
    let folder = now.and_then(|path| Path::new(path).parent()).map(|folder| wide(&folder.to_string_lossy()));
    let mut path = vec![0u16; ROOM];
    let (filter, title) = match what {
        Use::Game => (
            tr!(w!("게임 실행 파일 (*.exe, *.lnk)\0*.exe;*.lnk\0"), w!("Game programs (*.exe, *.lnk)\0*.exe;*.lnk\0")),
            tr!(w!("게임 실행 파일"), w!("Game program")),
        ),
        Use::Task => (
            tr!(w!("매크로 (*.exe, *.lnk)\0*.exe;*.lnk\0"), w!("Macros (*.exe, *.lnk)\0*.exe;*.lnk\0")),
            tr!(w!("숙제 매크로"), w!("Task macro")),
        ),
    };
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner.handle(),
        lpstrFilter: filter,
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: ROOM as u32,
        lpstrInitialDir: folder.as_ref().map_or(null(), |folder| folder.as_ptr()),
        lpstrTitle: title,
        // 바로 가기는 가리키는 파일 대신 그대로 받아야 거기에 적은 인수로 실행할 수 있다.
        Flags: OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NODEREFERENCELINKS
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        return None;
    }
    let length = path.iter().position(|unit| *unit == 0).unwrap_or(ROOM);
    Some(check(&String::from_utf16_lossy(&path[..length])))
}

/// 저장할 경로. 받을 수 없는 파일이면 창에 보일 이유다.
pub fn check(path: &str) -> Result<String, String> {
    launch::find(path).map(|path| path.to_string_lossy().into_owned()).map_err(|_| {
        tr!(
            "이 PC에 있는 .exe나 바로 가기(.lnk)만 고를 수 있어요.",
            "Only .exe files or shortcuts (.lnk) on this PC can be used."
        )
        .into()
    })
}

/// 실행할 파일과 시작할 폴더. 바로 가기는 자기가 정해 둔 폴더에서 시작한다.
pub fn target(path: &Path) -> (Vec<u16>, Option<Vec<u16>>) {
    let is_link = path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("lnk"));
    let folder = path.parent().filter(|_| !is_link).map(|folder| wide(&folder.to_string_lossy()));
    (wide(&path.to_string_lossy()), folder)
}

/// 게임을 실행한다. 못 하면 화면에 보일 이유를 돌려준다.
pub fn open(owner: &Window, path: &str) -> Result<(), &'static str> {
    // 고른 뒤에 지우거나 옮겼을 수 있고, 데이터 파일은 손으로도 고칠 수 있다.
    let path = launch::find(path).map_err(|_| {
        tr!(
            "실행 파일을 찾지 못했어요. 게임 설정에서 다시 골라 주세요",
            "Couldn't find the program. Choose it again in the game settings"
        )
    })?;
    let (file, folder) = target(&path);
    let done = unsafe {
        // 이미 준비되어 있어도 된다.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let folder = folder.as_ref().map_or(null(), |folder| folder.as_ptr());
        ShellExecuteW(owner.handle(), w!("open"), file.as_ptr(), null(), folder, SW_SHOWNORMAL) as isize
    };
    if done > 32 { Ok(()) } else { Err(tr!("게임을 실행하지 못했어요", "Couldn't launch the game")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::Kind;

    #[test]
    fn 이_PC의_실행_파일만_받고_연다() {
        let owner = Window::new(Kind::Widget, "", None).unwrap();
        let program = std::env::current_exe().unwrap();
        let program = program.to_string_lossy();
        assert_eq!(check(&program).as_deref(), Ok(&*program));
        for wrong in [r"C:\없는 폴더\게임.exe", r"C:\Windows\win.ini", r"\\server\share\a.exe", "https://a.b/c.exe"]
        {
            assert!(check(wrong).unwrap_err().contains(".lnk"), "{wrong}");
            assert!(open(&owner, wrong).unwrap_err().contains("찾지 못했어요"), "{wrong}");
        }
    }
}
