//! 이 PC에 설치하기, 새 버전으로 바꾸기, 지우기.
//!
//! 받은 실행 파일 하나가 설치 프로그램을 겸한다. 관리자 권한 없이 사용자 폴더에만 넣는다. 숙제 파일은 건드리지 않는다.
//! Windows는 켜져 있는 실행 파일을 지우거나 덮어쓰지 못하게 하지만 이름은 바꾸게 해 준다. 그래서 쓰던 것을 비켜 두고 새것을 놓는다.

use crate::window::wide;
use homework_core::ids::new_id;
use homework_core::version::Version;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;
use std::time::Duration;
use std::{env, fs, io, thread};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows_core::{HSTRING, Interface};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::*;

/// 이전 위젯이 끝나기를 기다렸다가 그 자리를 잇는 실행 옵션
pub const REPLACE: &str = "--replace";
pub const UNINSTALL: &str = "--uninstall";
const FILE: &str = "HomeworkWidget.exe";
const NAME: &str = "HomeworkWidget";
/// 2.8.1까지 쓰던 이름의 바로 가기
const OLD_SHORTCUT: &str = "숙제 위젯.lnk";

/// 설치하면 생기는 것들의 자리.
pub struct Places {
    pub program: PathBuf,
    shortcut: PathBuf,
    /// HKEY_CURRENT_USER 아래의 키
    run: String,
    uninstall: String,
    settings: String,
}

/// 실행한 파일로 할 일.
#[derive(Debug, PartialEq)]
pub enum Plan {
    /// 그대로 쓴다.
    Run,
    /// 설치할지 묻는다.
    Install,
    /// 설치된 것이 오래됐다. 바꿀지 묻는다.
    Update,
    /// 설치된 것이 같거나 더 새것이다. 그것을 켠다.
    OpenInstalled,
}

fn check(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(code as i32)) }
}

/// 없던 것이면 지운 것과 같다.
fn gone(code: u32) -> io::Result<()> {
    if code == ERROR_FILE_NOT_FOUND { Ok(()) } else { check(code) }
}

pub(crate) fn set_text(key: &str, name: &str, text: &str) -> io::Result<()> {
    let (text, key, name) = (wide(text), wide(key), wide(name));
    let bytes = size_of_val(&text[..]) as u32;
    check(unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, text.as_ptr().cast(), bytes)
    })
}

fn set_number(key: &str, name: &str, number: u32) -> io::Result<()> {
    let (key, name) = (wide(key), wide(name));
    let value = (&raw const number).cast();
    check(unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_DWORD, value, 4) })
}

pub(crate) fn text(key: &str, name: &str) -> Option<String> {
    let mut buffer = [0u16; 2048];
    let mut bytes = size_of_val(&buffer) as u32;
    let (key, name) = (wide(key), wide(name));
    let (kind, to) = (RRF_RT_REG_SZ, buffer.as_mut_ptr().cast());
    let code =
        unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), kind, null_mut(), to, &mut bytes) };
    check(code).ok()?;
    let end = buffer.iter().position(|unit| *unit == 0)?;
    String::from_utf16(&buffer[..end]).ok()
}

fn quoted(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

/// 대소문자나 짧은 이름이 달라도 같은 파일인지.
fn is_same(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// 백신이 방금 만든 파일을 살펴보는 동안에는 이름을 바꿀 수 없으므로 잠깐 기다렸다 다시 해 본다.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    for _ in 0..20 {
        match fs::rename(from, to) {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => thread::sleep(Duration::from_millis(100)),
            result => return result,
        }
    }
    fs::rename(from, to)
}

/// 이전 것을 비켜 두고 `bytes`를 그 자리에 놓는다. 놓지 못하면 원래대로 되돌린다.
fn put(program: &Path, bytes: &[u8]) -> io::Result<()> {
    let (old, new) = (program.with_extension("old"), program.with_extension("new"));
    fs::write(&new, bytes)?;
    let had = program.exists();
    let result = (|| {
        if had {
            rename(program, &old)?;
        }
        rename(&new, program).inspect_err(|_| {
            if had {
                let _ = rename(&old, program);
            }
        })
    })();
    if result.is_err() {
        let _ = fs::remove_file(&new);
    }
    result
}

/// 바꾸고 나서 새것이 잘 켜진 뒤에 부른다. 이전 위젯이 아직 끝나는 중이면 잠깐 기다린다. 그래도 안 되면 다음에 켤 때 지운다.
pub fn clean_up(program: &Path) {
    let old = program.with_extension("old");
    for _ in 0..20 {
        match fs::remove_file(&old) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => thread::sleep(Duration::from_millis(100)),
            _ => return,
        }
    }
}

/// 켜져 있는 이 위젯을 새 실행 파일로 바꾸고 켠다. 성공하면 부른 쪽은 끝나야 한다.
/// 새 위젯은 이 위젯이 끝나기를 기다린다. 켜지 못하면 쓰던 파일로 되돌린다.
pub fn replace(program: &Path, bytes: &[u8], arguments: impl Iterator<Item = OsString>) -> io::Result<()> {
    put(program, bytes)?;
    let arguments = arguments.filter(|argument| argument != REPLACE);
    match Command::new(program).args(arguments).arg(REPLACE).spawn() {
        Ok(_) => Ok(()),
        Err(error) => {
            rename(&program.with_extension("old"), program)?;
            Err(error)
        }
    }
}

/// `hw.exe`와 나란히 둔 위젯은 둘을 함께 바꿔야 하므로 스스로 바꾸지 않는다.
pub fn can_replace(program: &Path) -> bool {
    !program.with_file_name("hw.exe").exists()
}

/// 시작 메뉴의 바로 가기.
fn link(at: &Path, program: &Path) -> io::Result<()> {
    fs::create_dir_all(at.parent().ok_or(io::ErrorKind::NotFound)?)?;
    let folder = program.parent().ok_or(io::ErrorKind::NotFound)?;
    let make = || unsafe {
        // 이미 준비되어 있어도 된다.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(program))?;
        link.SetWorkingDirectory(&HSTRING::from(folder))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(at), true)
    };
    make().map_err(|error: windows_core::Error| io::Error::other(error.message()))
}

impl Places {
    pub fn of_user() -> Option<Self> {
        let folder = |name: &str| env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
        Some(Self {
            program: folder("LOCALAPPDATA")?.join("Programs").join(NAME).join(FILE),
            shortcut: folder("APPDATA")?.join(r"Microsoft\Windows\Start Menu\Programs\도봉퀘.lnk"),
            run: r"Software\Microsoft\Windows\CurrentVersion\Run".into(),
            uninstall: format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{NAME}"),
            settings: format!(r"Software\{NAME}"),
        })
    }

    pub fn is_installed(&self, exe: &Path) -> bool {
        is_same(exe, &self.program)
    }

    /// `from_web`은 서버의 웹에서 받은 파일인지다. 직접 빌드한 위젯은 묻지 않는다.
    pub fn plan(&self, exe: &Path, from_web: bool, mine: Version) -> Plan {
        if !from_web || self.is_installed(exe) || text(&self.settings, "Portable") == Some(exe.display().to_string()) {
            return Plan::Run;
        }
        if !self.program.exists() {
            return Plan::Install;
        }
        match text(&self.uninstall, "DisplayVersion").and_then(|version| Version::parse(&version)) {
            Some(version) if version >= mine => Plan::OpenInstalled,
            _ => Plan::Update,
        }
    }

    /// 이 파일은 설치하지 않고 쓰기로 했다. 자리를 옮기거나 새로 받으면 다시 묻는다.
    pub fn keep_portable(&self, exe: &Path) -> io::Result<()> {
        set_text(&self.settings, "Portable", &exe.display().to_string())
    }

    /// 글꼴을 설치할지 물은 적이 없으면 None. 물었으면 아직 설치할 것이 남았는지다.
    pub fn font_answer(&self) -> Option<bool> {
        text(&self.settings, "Font").map(|answer| answer == "Wanted")
    }

    /// 받지 못한 채 끝나면 다음에 켤 때 묻지 않고 다시 받게 `wanted`로 적어 둔다.
    pub fn answer_font(&self, wanted: bool) -> io::Result<()> {
        set_text(&self.settings, "Font", if wanted { "Wanted" } else { "Done" })
    }

    /// 처음 설치할 때만 자동 실행을 켠다. 바꿀 때는 사용자가 정해 둔 대로 둔다.
    pub fn install(&self, exe: &Path, version: Version) -> io::Result<()> {
        let is_new = !self.program.exists();
        fs::create_dir_all(self.program.parent().ok_or(io::ErrorKind::NotFound)?)?;
        put(&self.program, &fs::read(exe)?)?;
        self.register(version)?;
        link(&self.shortcut, &self.program)?;
        if is_new {
            set_text(&self.run, NAME, &quoted(&self.program))?;
        }
        Ok(())
    }

    /// Windows 설정의 앱 목록에 보이는 것. 스스로 새 버전으로 바꾼 뒤에도 불러 버전을 맞춘다.
    pub fn register(&self, version: Version) -> io::Result<()> {
        let version = version.to_string();
        if text(&self.uninstall, "DisplayVersion").as_ref() == Some(&version) {
            return Ok(());
        }
        // 이름만 바꾸므로 시작 메뉴에서 일부러 지운 바로 가기를 되살리지 않는다.
        let _ = fs::rename(self.shortcut.with_file_name(OLD_SHORTCUT), &self.shortcut);
        let program = quoted(&self.program);
        let folder = self.program.parent().map(|folder| folder.display().to_string()).unwrap_or_default();
        for (name, value) in [
            ("DisplayName", "도봉퀘"),
            ("DisplayIcon", &program),
            ("InstallLocation", &folder),
            ("UninstallString", &format!("{program} {UNINSTALL}")),
            ("DisplayVersion", &version),
        ] {
            set_text(&self.uninstall, name, value)?;
        }
        set_number(&self.uninstall, "NoModify", 1)?;
        set_number(&self.uninstall, "NoRepair", 1)
    }

    /// 설치한 것만 지운다. 숙제와 설정은 남긴다. 켜져 있는 자기 자신은 지울 수 없으므로 임시 폴더로 옮긴다.
    pub fn uninstall(&self) -> io::Result<()> {
        if self.program.exists() {
            rename(&self.program, &env::temp_dir().join(format!("{NAME}-{}.exe", new_id())))?;
        }
        for left in ["old", "new"] {
            let _ = fs::remove_file(self.program.with_extension(left));
        }
        // 다른 파일을 넣어 두었으면 폴더는 남는다.
        let _ = self.program.parent().map(fs::remove_dir);
        for link in [&self.shortcut, &self.shortcut.with_file_name(OLD_SHORTCUT)] {
            let _ = fs::remove_file(link);
        }
        if text(&self.run, NAME) == Some(quoted(&self.program)) {
            let (key, name) = (wide(&self.run), wide(NAME));
            gone(unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) })?;
        }
        for key in [&self.settings, &self.uninstall] {
            gone(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(key).as_ptr()) })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 실제 설치 자리 대신 쓰는 임시 폴더와 레지스트리 키. 시험이 끝나면 지운다.
    struct Trial {
        root: PathBuf,
        key: String,
        places: Places,
    }

    impl Trial {
        fn new() -> Self {
            let id = new_id();
            let root = env::temp_dir().join(format!("homework-setup-{id}"));
            let key = format!(r"Software\HomeworkWidget-test-{id}");
            fs::create_dir(&root).unwrap();
            let places = Places {
                program: root.join("설치 폴더").join(FILE),
                shortcut: root.join("메뉴").join("도봉퀘.lnk"),
                run: format!(r"{key}\Run"),
                uninstall: format!(r"{key}\Uninstall"),
                settings: format!(r"{key}\Settings"),
            };
            Self { root, key, places }
        }

        fn received(&self, name: &str, bytes: &str) -> PathBuf {
            let path = self.root.join(name);
            fs::write(&path, bytes).unwrap();
            path
        }
    }

    impl Drop for Trial {
        fn drop(&mut self) {
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(&self.key).as_ptr()) };
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn 설치하고_바꾸고_지운다() {
        let trial = Trial::new();
        let (places, first) = (&trial.places, trial.received("받은 파일.exe", "하나"));
        assert_eq!(places.plan(&first, false, version("2.3.0")), Plan::Run, "직접 빌드한 위젯은 묻지 않는다");
        assert_eq!(places.plan(&first, true, version("2.3.0")), Plan::Install);
        places.install(&first, version("2.3.0")).unwrap();
        assert_eq!(fs::read_to_string(&places.program).unwrap(), "하나");
        assert!(first.exists() && places.shortcut.metadata().unwrap().len() > 100);
        assert_eq!(text(&places.run, NAME), Some(quoted(&places.program)));
        assert_eq!(
            text(&places.uninstall, "UninstallString"),
            Some(format!("{} --uninstall", quoted(&places.program)))
        );
        assert_eq!(places.plan(&places.program, true, version("2.3.0")), Plan::Run, "설치된 것은 그대로 켠다");
        assert_eq!(places.plan(&first, true, version("2.3.0")), Plan::OpenInstalled);
        assert_eq!(places.plan(&first, true, version("2.2.9")), Plan::OpenInstalled);

        // 바꿀 때는 꺼 둔 자동 실행을 다시 켜지 않는다.
        set_text(&places.run, NAME, "다른 곳").unwrap();
        let next = trial.received("새 파일.exe", "둘");
        assert_eq!(places.plan(&next, true, version("2.4.0")), Plan::Update);
        places.install(&next, version("2.4.0")).unwrap();
        assert_eq!(fs::read_to_string(&places.program).unwrap(), "둘");
        assert_eq!(text(&places.uninstall, "DisplayVersion").as_deref(), Some("2.4.0"));
        assert_eq!(text(&places.run, NAME).as_deref(), Some("다른 곳"));
        clean_up(&places.program);
        assert_eq!(fs::read_dir(places.program.parent().unwrap()).unwrap().count(), 1);

        // 다른 위젯을 가리키는 자동 실행은 지우지 않는다.
        places.uninstall().unwrap();
        assert!(!places.program.parent().unwrap().exists() && !places.shortcut.exists());
        assert_eq!(
            (text(&places.uninstall, "DisplayName"), text(&places.run, NAME).as_deref()),
            (None, Some("다른 곳"))
        );
        places.uninstall().unwrap();
        places.install(&first, version("2.3.0")).unwrap();
        places.uninstall().unwrap();
        assert_eq!(text(&places.run, NAME), None);
    }

    #[test]
    fn 예전_이름의_바로_가기를_새_이름으로_바꾼다() {
        let trial = Trial::new();
        let (places, file) = (&trial.places, trial.received("받은 파일.exe", "하나"));
        let old = places.shortcut.with_file_name(OLD_SHORTCUT);
        places.install(&file, version("2.8.1")).unwrap();
        let before_rename = || {
            fs::rename(&places.shortcut, &old).unwrap();
            set_text(&places.uninstall, "DisplayName", "숙제 위젯").unwrap();
        };

        // 스스로 새 버전으로 바꾼 뒤 처음 켜졌을 때
        before_rename();
        places.register(version("2.9.0")).unwrap();
        assert!(places.shortcut.exists() && !old.exists());
        assert_eq!(text(&places.uninstall, "DisplayName").as_deref(), Some("도봉퀘"));
        // 웹에서 받은 새 버전으로 바꿨을 때
        before_rename();
        places.install(&file, version("2.9.1")).unwrap();
        assert!(places.shortcut.exists() && !old.exists());

        // 사용자가 지운 바로 가기는 만들지 않는다.
        fs::remove_file(&places.shortcut).unwrap();
        places.register(version("2.9.2")).unwrap();
        assert!(!places.shortcut.exists() && !old.exists());
        // 이름을 바꾸지 못한 채 남았어도 함께 지운다.
        fs::write(&old, "").unwrap();
        places.uninstall().unwrap();
        assert!(!old.exists());
    }

    #[test]
    fn 설치하지_않겠다고_하면_그_파일은_다시_묻지_않는다() {
        let trial = Trial::new();
        let (a, b) = (trial.received("a.exe", ""), trial.received("b.exe", ""));
        trial.places.keep_portable(&a).unwrap();
        let plan = |path: &Path| trial.places.plan(path, true, version("2.3.0"));
        assert_eq!((plan(&a), plan(&b)), (Plan::Run, Plan::Install));
    }

    #[test]
    fn 글꼴은_한_번만_묻는다() {
        let trial = Trial::new();
        assert_eq!(trial.places.font_answer(), None);
        for wanted in [true, false] {
            trial.places.answer_font(wanted).unwrap();
            assert_eq!(trial.places.font_answer(), Some(wanted));
        }
    }

    #[test]
    fn 켜지지_않는_파일이면_쓰던_것으로_되돌린다() {
        let trial = Trial::new();
        let program = trial.received(FILE, "쓰던 것");
        assert!(can_replace(&program));
        assert!(replace(&program, b"not a program", std::iter::empty()).is_err());
        assert_eq!(fs::read_to_string(&program).unwrap(), "쓰던 것");
        // 새 파일을 놓을 수 없을 때도 그대로다.
        fs::create_dir(program.with_extension("new")).unwrap();
        assert!(replace(&program, b"x", std::iter::empty()).is_err());
        assert_eq!(fs::read_to_string(&program).unwrap(), "쓰던 것");
        trial.received("hw.exe", "");
        assert!(!can_replace(&program));
    }
}
