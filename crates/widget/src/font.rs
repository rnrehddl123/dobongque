//! 프리텐다드 설치. 없으면 처음 한 번만 묻고, 공식 배포본을 받아 이 사용자에게만 설치한다. 관리자 권한은 필요 없다.

use crate::setup::set_text;
use crate::text::Fonts;
use crate::window::wide;
use homework_core::client;
use homework_core::ids::new_id;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs, io, thread};
use windows_sys::Win32::Graphics::Gdi::AddFontResourceW;
use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SendNotifyMessageW, WM_FONTCHANGE};

/// 버전을 정해 두어 내용이 바뀌지 않는 주소
const FOLDER: &str =
    "https://cdn.jsdelivr.net/gh/orioncactus/pretendard@v1.3.9/packages/pretendard/dist/public/variable";
const FILE: &str = "PretendardVariable.ttf";
const SHA256: &str = "3090ccde0442bb347aa7685d9ba8b17436a60682df6e8f92a9a670de14056e22";
/// Windows의 글꼴 목록에 적는 이름
const NAME: &str = "Pretendard Variable (TrueType)";

/// 글꼴을 설치하는 자리.
struct Place {
    folder: PathBuf,
    /// HKEY_CURRENT_USER 아래의 키
    key: String,
}

/// 받아서 설치한다. 몇 초 걸리므로 화면 스레드에서 부르지 않는다.
pub fn install() -> Result<(), String> {
    let bytes = client::download(FOLDER, FILE, SHA256).map_err(|failure| failure.to_string())?;
    let local = env::var_os("LOCALAPPDATA").map(PathBuf::from).filter(|path| path.is_absolute());
    let place = Place {
        folder: local.ok_or("LOCALAPPDATA")?.join(r"Microsoft\Windows\Fonts"),
        key: r"Software\Microsoft\Windows NT\CurrentVersion\Fonts".into(),
    };
    place.put(&bytes).map_err(|error| error.to_string())?;
    // Windows가 글꼴 목록을 고칠 때까지 잠깐 걸린다. 그래도 안 보이면 다음에 켤 때 쓴다.
    for _ in 0..40 {
        if Fonts::new().is_ok_and(|fonts| fonts.has_pretendard()) {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

impl Place {
    fn put(&self, bytes: &[u8]) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        let path = self.folder.join(FILE);
        if fs::read(&path).is_ok_and(|old| old == bytes) {
            return self.register(&path);
        }
        // 쓰다 끊긴 파일이 글꼴 자리에 남지 않게 다 쓴 뒤에 이름을 바꾼다.
        let new = self.folder.join(format!("{FILE}.{}", new_id()));
        let done = fs::write(&new, bytes).and_then(|()| fs::rename(&new, &path));
        if done.is_err() {
            let _ = fs::remove_file(&new);
        }
        done?;
        self.register(&path).inspect_err(|_| {
            let _ = fs::remove_file(&path);
        })
    }

    /// 지금 로그인한 동안 바로 쓰게 하고, 다음에 로그인해도 남게 적는다.
    fn register(&self, path: &Path) -> io::Result<()> {
        let text = path.to_string_lossy();
        if unsafe { AddFontResourceW(wide(&text).as_ptr()) } == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        set_text(&self.key, NAME, &text)?;
        // 켜져 있는 다른 프로그램에도 알린다. 대답은 기다리지 않는다.
        unsafe { SendNotifyMessageW(HWND_BROADCAST, WM_FONTCHANGE, 0, 0) };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 글꼴이_아니면_아무것도_남기지_않는다() {
        let id = new_id();
        let folder = env::temp_dir().join(format!("homework-font-{id}"));
        let place = Place { folder: folder.clone(), key: format!(r"Software\HomeworkWidget-test-{id}") };
        assert!(place.put(b"not a font").is_err());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        assert_eq!(crate::setup::text(&place.key, NAME), None);
        fs::remove_dir(&folder).unwrap();
    }
}
