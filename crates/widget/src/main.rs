//! 도봉퀘 위젯.
//!
//! `HomeworkWidget.exe [--data 경로]`. 경로를 주면 그 파일을 쓰는 위젯이 평소 위젯과 따로 뜬다.
//! 웹에서 받은 것을 처음 켜면 이 PC에 설치할지 묻는다. `--uninstall`은 설치한 것을 지운다.

#![windows_subsystem = "windows"]

use homework_core::origin;
use homework_core::store::Store;
use homework_core::version::Version;
use homework_core::{DateTime, tr, trf};
use homework_widget::app::App;
use homework_widget::lang;
use homework_widget::setup::{self, Places, Plan};
use homework_widget::text::Fonts;
use homework_widget::window::wide;
use sha2::{Digest, Sha256};
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::thread;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, SetEvent, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

/// 오류를 남기는 파일. 숙제 파일 옆에 둔다.
static LOG: OnceLock<PathBuf> = OnceLock::new();
/// 이보다 커지면 새로 쓴다.
const MAX_LOG: u64 = 256 * 1024;
/// 켜져 있던 위젯이 저장하고 끝나기를 기다리는 시간 (밀리초)
const PATIENCE: u32 = 10_000;

fn main() {
    std::panic::set_hook(Box::new(|panic| complain(&panic.to_string())));
    if let Err(error) = run() {
        complain(&error.to_string());
        std::process::exit(1);
    }
}

fn complain(text: &str) {
    // 창을 닫은 뒤에도 원인을 찾을 수 있게 먼저 적어 둔다. 적지 못해도 창은 띄운다.
    let _ = LOG.get().map(|log| record(log, text));
    unsafe {
        MessageBoxW(null_mut(), wide(text).as_ptr(), tr!(w!("도봉퀘 오류"), w!("DobongQue error")), MB_ICONERROR)
    };
}

fn record(log: &Path, text: &str) -> io::Result<()> {
    if fs::metadata(log).is_ok_and(|file| file.len() > MAX_LOG) {
        fs::remove_file(log)?;
    }
    let line = format!("{} v{} {text}\r\n", DateTime::now(), env!("CARGO_PKG_VERSION"));
    File::options().create(true).append(true).open(log)?.write_all(line.as_bytes())
}

/// 아직 위젯의 창이 없을 때 묻는다. 누른 버튼을 돌려준다.
fn ask(text: &str, buttons: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe {
        MessageBoxW(null_mut(), wide(text).as_ptr(), tr!(w!("도봉퀘"), w!("DobongQue")), buttons | MB_SETFOREGROUND)
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let (mut given, mut replaces, mut uninstalls) = (None, false, false);
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        if argument == "--data" {
            given = Some(arguments.next().ok_or(tr!(
                "--data 뒤에 숙제 파일의 경로를 적어 주세요.",
                "Put the path of the task file after --data."
            ))?);
        }
        replaces |= argument == setup::REPLACE;
        uninstalls |= argument == setup::UNINSTALL;
    }
    let store = Store::new(given.as_ref().map_or_else(Store::default_path, Into::into))?;
    let _ = LOG.set(store.path().with_extension("error.log"));
    // 위젯을 만들기 전에 묻는 창도 고른 언어로 적는다. 파일을 읽지 못하는 까닭은 위젯을 만들 때 알린다.
    lang::set(lang::chosen(store.reload().ok().and_then(|(data, _)| data.language)));
    let exe = std::env::current_exe()?;
    if given.is_none()
        && let Some(places) = Places::of_user()
    {
        if uninstalls {
            return uninstall(&places, store.path());
        }
        if set_up(&places, &exe, replaces)? {
            return Ok(());
        }
    }
    // 같은 파일을 쓰는 위젯은 하나만 띄운다. 이전 버전과 같은 이름을 써서 서로 겹치지 않는다.
    let suffix = given.as_ref().map(|_| suffix(store.path())).unwrap_or_default();
    // 새 버전으로 바꾸고 켠 것이면 이전 위젯이 끝나기를 기다린다.
    if !claim(&suffix, if replaces { PATIENCE } else { 0 }) {
        // 이미 떠 있으면 그 위젯을 앞으로 꺼낸다.
        unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        signal("Show", &suffix);
        return Ok(());
    }
    let (show, quit) = (event("Show", &suffix)?, event("Quit", &suffix)?);
    let fonts = Places::of_user().filter(|places| given.is_none() && wants_font(places));
    let app = App::new(store, given.is_none())?;
    if let Some(places) = fonts {
        app.install_font(move || drop(places.answer_font(false)));
    }
    if setup::can_replace(&exe) {
        thread::spawn(move || setup::clean_up(&exe));
    }
    app.run(show, quit);
    Ok(())
}

/// 이 숙제 파일의 위젯이 될 자리를 끝날 때까지 잡는다. 다른 위젯이 `wait`밀리초 안에 비키지 않으면 false.
fn claim(suffix: &str, wait: u32) -> bool {
    unsafe {
        let mutex = CreateMutexW(null(), 1, wide(&format!("HomeworkWidget.SingleInstance{suffix}")).as_ptr());
        // 핸들은 이 프로그램이 끝날 때 닫힌다.
        GetLastError() != ERROR_ALREADY_EXISTS
            || matches!(WaitForSingleObject(mutex, wait), WAIT_OBJECT_0 | WAIT_ABANDONED)
    }
}

fn event(name: &str, suffix: &str) -> io::Result<HANDLE> {
    let event = unsafe { CreateEventW(null(), 0, 0, wide(&format!("HomeworkWidget.{name}{suffix}")).as_ptr()) };
    if event.is_null() { Err(io::Error::last_os_error()) } else { Ok(event) }
}

/// 떠 있는 위젯에 알린다. 그 이벤트를 듣는 위젯이 없으면 false.
fn signal(name: &str, suffix: &str) -> bool {
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, wide(&format!("HomeworkWidget.{name}{suffix}")).as_ptr());
        if event.is_null() {
            return false;
        }
        SetEvent(event);
        CloseHandle(event);
        true
    }
}

/// 켜져 있는 위젯을 끝내고 자리를 잡는다. 2.2.0까지는 스스로 끝낼 줄 모르므로 사용자에게 부탁한다. 그만두면 false.
fn quit_running() -> bool {
    let text = tr!(
        "도봉퀘(예전 이름은 숙제 위젯)가 켜져 있어요.\n\n트레이 아이콘을 오른쪽 클릭해 \"종료\"를 누른 뒤 \"다시 시도\"를 눌러 주세요.",
        "DobongQue is running.\n\nRight-click its tray icon and choose \"Quit\" (\"종료\"), then press Retry."
    );
    loop {
        let wait = if signal("Quit", "") { PATIENCE } else { 1000 };
        if claim("", wait) {
            return true;
        }
        if ask(text, MB_RETRYCANCEL | MB_ICONINFORMATION) != IDRETRY {
            return false;
        }
    }
}

/// 프리텐다드가 없으면 설치할지 처음 한 번만 묻는다. 설치하기로 했는데 받지 못했으면 묻지 않고 다시 받는다.
fn wants_font(places: &Places) -> bool {
    if places.font_answer() == Some(false) || Fonts::new().is_ok_and(|fonts| fonts.has_pretendard()) {
        return false;
    }
    if places.font_answer() == Some(true) {
        return true;
    }
    let text = tr!(
        "프리텐다드 글꼴이 없어요. 설치할까요?\n\n\
        예: 공식 배포본(약 7MB)을 받아 이 사용자에게만 설치해요. 관리자 권한은 필요 없어요.\n\
        아니요: Windows 기본 글꼴로 보여요. 다시 묻지 않아요.",
        "The Pretendard font isn't installed. Install it?\n\n\
        Yes: Downloads the official release (about 7 MB) and installs it for this user only. No admin rights needed.\n\
        No: Uses the default Windows font. You won't be asked again."
    );
    let wanted = ask(text, MB_YESNO | MB_ICONQUESTION) == IDYES;
    // 적어 두지 못하면 다음에 한 번 더 물을 뿐이다.
    let _ = places.answer_font(wanted);
    wanted
}

/// 웹에서 받은 위젯이면 설치하거나 설치된 것을 켠다. 위젯을 더 띄우지 않고 끝내야 하면 true.
fn set_up(places: &Places, exe: &Path, replaces: bool) -> Result<bool, Box<dyn Error>> {
    let mine =
        Version::parse(env!("CARGO_PKG_VERSION")).ok_or(tr!("버전이 잘못되었어요.", "The version is invalid."))?;
    if places.is_installed(exe) {
        // 스스로 새 버전으로 바꾼 뒤일 수 있다. 앱 목록의 버전이 틀려도 위젯은 쓸 수 있다.
        let _ = places.register(mine);
        return Ok(false);
    }
    if replaces {
        return Ok(false);
    }
    let from_web = origin::read(exe).is_ok_and(|server| server.is_some());
    let question = match places.plan(exe, from_web, mine) {
        Plan::Run => return Ok(false),
        Plan::OpenInstalled => {
            Command::new(&places.program).spawn()?;
            return Ok(true);
        }
        Plan::Install => {
            let text = tr!(
                "이 PC에 도봉퀘를 설치할까요?\n\n\
                예: 시작 메뉴에 넣고, 윈도우를 켤 때 함께 실행해요. 자동 실행은 트레이 메뉴에서 끌 수 있어요.\n\
                아니요: 설치하지 않고 이 파일 그대로 써요.",
                "Install DobongQue on this PC?\n\nYes: Adds it to the Start menu and runs it when Windows starts. You can turn that off from the tray menu.\nNo: Keeps using this file without installing."
            );
            ask(text, MB_YESNOCANCEL | MB_ICONQUESTION)
        }
        Plan::Update => {
            let text = trf!(
                "설치된 위젯을 도봉퀘 {mine} 버전으로 바꿀까요?\n\n숙제와 설정은 그대로예요.",
                "Update the installed widget to DobongQue {mine}?\n\nYour tasks and settings will be kept."
            );
            // 바꾸지 않아도 위젯은 켠다.
            match ask(&text, MB_YESNO | MB_ICONQUESTION) {
                IDYES => IDYES,
                _ => {
                    Command::new(&places.program).spawn()?;
                    return Ok(true);
                }
            }
        }
    };
    match question {
        IDYES if quit_running() => {
            places
                .install(exe, mine)
                .map_err(|error| trf!("설치하지 못했어요. {error}", "Couldn't install. {error}"))?;
            Command::new(&places.program).arg(setup::REPLACE).spawn()?;
            Ok(true)
        }
        IDNO => {
            // 적어 두지 못하면 다음에 한 번 더 물을 뿐이다.
            let _ = places.keep_portable(exe);
            Ok(false)
        }
        _ => Ok(true),
    }
}

fn uninstall(places: &Places, data: &Path) -> Result<(), Box<dyn Error>> {
    let folder = data.parent().unwrap_or(data).display();
    let text = trf!(
        "도봉퀘를 지울까요?\n\n이 PC의 숙제와 설정은 지우지 않아요.\n{folder}",
        "Uninstall DobongQue?\n\nYour tasks and settings on this PC won't be deleted.\n{folder}"
    );
    if ask(&text, MB_YESNO | MB_ICONQUESTION) == IDYES && quit_running() {
        places.uninstall().map_err(|error| trf!("지우지 못했어요. {error}", "Couldn't uninstall. {error}"))?;
        ask(tr!("도봉퀘를 지웠어요.", "DobongQue was uninstalled."), MB_OK | MB_ICONINFORMATION);
    }
    Ok(())
}

fn suffix(path: &Path) -> String {
    let hash = Sha256::digest(path.to_string_lossy().to_uppercase());
    let start: String = hash[..8].iter().map(|byte| format!("{byte:02X}")).collect();
    format!(".{start}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 이전_버전과_같은_이름을_쓴다() {
        // PowerShell: [Convert]::ToHexString([SHA256]::HashData([Text.Encoding]::UTF8.GetBytes('C:\숙제\DATA.JSON')))
        assert_eq!(suffix(Path::new(r"c:\숙제\data.json")), suffix(Path::new(r"C:\숙제\DATA.JSON")));
        assert_eq!(suffix(Path::new("")), ".E3B0C44298FC1C14");
    }

    #[test]
    fn 자리는_하나뿐이고_비면_이어받는다() {
        let suffix = format!(".test-{}", homework_core::ids::new_id());
        let claim_elsewhere = |wait: u32| {
            let suffix = suffix.clone();
            // 자리는 잡은 스레드의 것이고, 그 스레드가 끝나면 빈다.
            thread::spawn(move || claim(&suffix, wait)).join().unwrap()
        };
        assert!(claim(&suffix, 0));
        assert!(!claim_elsewhere(0) && !claim_elsewhere(50));
        let other = format!("{suffix}-2");
        let theirs = other.clone();
        assert!(thread::spawn(move || claim(&theirs, 0)).join().unwrap());
        assert!(claim(&other, 0), "쓰던 쪽이 끝나면 이어받는다");
        assert!(!signal("Quit", &suffix));
        let quit = event("Quit", &suffix).unwrap();
        assert!(signal("Quit", &suffix));
        assert_eq!(unsafe { WaitForSingleObject(quit, 0) }, WAIT_OBJECT_0);
    }

    #[test]
    fn 오류를_이어_적고_커지면_새로_쓴다() {
        let log = std::env::temp_dir().join(format!("homework-widget-{}.error.log", homework_core::ids::new_id()));
        record(&log, "첫 오류").unwrap();
        record(&log, "둘째 오류").unwrap();
        let text = fs::read_to_string(&log).unwrap();
        assert!(text.lines().count() == 2 && text.contains("첫 오류") && text.ends_with("둘째 오류\r\n"));
        fs::write(&log, vec![b'x'; MAX_LOG as usize + 1]).unwrap();
        record(&log, "셋째 오류").unwrap();
        assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 1);
        fs::remove_file(log).unwrap();
    }
}
