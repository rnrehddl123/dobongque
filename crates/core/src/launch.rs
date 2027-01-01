//! 이 PC에서 게임을 실행할 파일의 경로. 누르면 그대로 실행하므로 내 컴퓨터에 있는 .exe와 .lnk만 받는다.
//!
//! 경로만 저장하고 인수는 받지 않는다. 인수가 필요하면 바로 가기(.lnk)를 만들어 고른다.

use crate::{Invalid, invalid};
use std::path::PathBuf;

const MAX_PATH: usize = 1000;

/// 저장할 모양으로 다듬는다. 파일이 실제로 있는지는 보지 않으므로 지운 게임의 경로가 남아 있어도 파일을 읽을 수 있다.
pub fn clean(path: &str) -> Result<String, Invalid> {
    let path = path.trim().replace('/', "\\");
    let drive = path.as_bytes();
    // "\\서버\공유", "\\?\", "\\.\", 상대 경로, "steam://"을 모두 거른다.
    if drive.len() < 4 || !drive[0].is_ascii_alphabetic() || drive[1..3] != *b":\\" {
        return invalid(tr!(
            "실행 파일은 C:\\처럼 드라이브로 시작하는 전체 경로로 적으세요. 네트워크 경로는 쓸 수 없습니다.",
            "Use a full path that starts with a drive, like C:\\. Network paths aren't allowed."
        ));
    }
    // 따옴표로 인수를 붙이거나 콜론으로 숨은 스트림을 가리키지 못하게 한다.
    if path[3..].contains(|c: char| c.is_control() || "\"<>|?*:".contains(c)) || path.encode_utf16().count() > MAX_PATH
    {
        return invalid(tr!(
            "실행 파일 경로에 쓸 수 없는 글자가 있습니다. 인수 없이 파일 경로만 적으세요.",
            "The program path has characters that aren't allowed. Enter only the path, without arguments."
        ));
    }
    if !is_program(&path) {
        return invalid(tr!("실행 파일은 .exe나 .lnk만 고를 수 있습니다.", "Only .exe or .lnk files can be used."));
    }
    Ok(path)
}

fn is_program(path: &str) -> bool {
    let name = path.rsplit('\\').next().unwrap_or_default();
    name.rsplit_once('.').is_some_and(|(stem, kind)| {
        !stem.is_empty() && ["exe", "lnk"].iter().any(|known| kind.eq_ignore_ascii_case(known))
    })
}

/// 지금 실행할 수 있는 파일인지 확인한다. 저장할 때와 실행하기 직전에 모두 부른다.
pub fn find(path: &str) -> Result<PathBuf, Invalid> {
    let path = PathBuf::from(clean(path)?);
    let missing = || Invalid(trf!("실행 파일을 찾을 수 없습니다. {}", "Couldn't find the program. {}", path.display()));
    if !path.metadata().map_err(|_| missing())?.is_file() {
        return Err(missing());
    }
    // 네트워크 드라이브와 링크는 드라이브 글자로 시작해도 다른 컴퓨터의 파일일 수 있다.
    let real = path.canonicalize().map_err(|_| missing())?;
    let real = real.to_string_lossy();
    let real = real.strip_prefix(r"\\?\").unwrap_or(&real);
    if real.as_bytes().get(1) != Some(&b':') || !is_program(real) {
        return invalid(tr!(
            "내 컴퓨터에 있는 .exe나 .lnk 파일만 실행할 수 있습니다.",
            "Only .exe or .lnk files on this computer can be launched."
        ));
    }
    Ok(path)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ids::new_id;
    use std::fs;

    /// 실행 파일인 척하는 빈 파일. 시험이 끝나면 폴더째 지운다.
    pub struct Program(PathBuf);

    impl Program {
        pub fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("dobongque-launch-{}", new_id()));
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join(name), "").unwrap();
            Self(folder.join(name))
        }

        pub fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }
    }

    impl Drop for Program {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    #[test]
    fn 내_컴퓨터의_실행_파일_경로만_받는다() {
        assert_eq!(clean(r" C:\게임\My Game (1)\100%.EXE ").unwrap(), r"C:\게임\My Game (1)\100%.EXE");
        assert_eq!(clean("d:/games/a.lnk").unwrap(), r"d:\games\a.lnk");
        for wrong in [
            "",
            "a.exe",
            r"games\a.exe",
            r"\a.exe",
            "C:a.exe",
            r"\\server\share\a.exe",
            "//server/share/a.exe",
            r"\\?\C:\a.exe",
            r"\\.\C:\a.exe",
            r"\\?\UNC\server\share\a.exe",
            "https://a.b/a.exe",
            "steam://rungameid/1",
            "file:///C:/a.exe",
            r"%APPDATA%\a.exe",
            "\"C:\\a.exe\"",
            r#"C:\a.exe" /c b.exe"#,
            r"C:\a.exe --run",
            r"C:\a.exe & b.exe --",
            r"C:\a.txt:b.exe",
            "C:\\a\n.exe",
            r"C:\a*.exe",
            r"C:\a.bat",
            r"C:\a.exe.cmd",
            r"C:\a.url",
            r"C:\a.exe.",
            r"C:\a.exe\",
            r"C:\exe",
            r"C:\.exe",
        ] {
            assert!(clean(wrong).is_err() && find(wrong).is_err(), "{wrong}");
        }
        assert!(clean(&format!(r"C:\{}.exe", "가".repeat(MAX_PATH))).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn 실제로_있는_파일만_실행한다() {
        for name in ["게임 1.exe", "바로 가기.LNK"] {
            let program = Program::new(name);
            assert_eq!(find(program.path()).unwrap().to_str(), Some(program.path()));
            assert!(clean(program.path()).is_ok());
            let gone = program.path().to_owned();
            drop(program);
            assert!(find(&gone).unwrap_err().0.contains("찾을 수 없습니다") && clean(&gone).is_ok());
        }
        // 이름만 실행 파일인 폴더
        let folder = Program::new("a.exe");
        fs::remove_file(folder.path()).unwrap();
        fs::create_dir(folder.path()).unwrap();
        assert!(find(folder.path()).is_err());
    }
}
