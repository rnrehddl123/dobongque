//! 웹에서 내려받은 위젯이 받은 곳의 주소를 알게 한다. 서버가 실행 파일 맨 끝에 붙이고 위젯이 자기 파일에서 읽는다.
//!
//! Windows는 실행 파일 끝에 덧붙은 것을 읽지 않으므로 프로그램은 그대로다.

use crate::address::Address;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const MARK: &str = "\nHomeworkWidget-server=";
/// 표시와 주소가 들어갈 만큼만 뒤에서 읽는다.
const TAIL: u64 = 512;

fn is_server(url: &str) -> bool {
    MARK.len() + url.len() <= TAIL as usize && Address::parse(url).is_some_and(|a| !a.has_user && a.path.is_empty())
}

/// `https://homework.example.com`처럼 경로가 없는 주소만 붙인다. 다른 모양이면 그대로 둔다.
pub fn attach(program: &mut Vec<u8>, url: &str) {
    if is_server(url) {
        program.extend_from_slice(MARK.as_bytes());
        program.extend_from_slice(url.as_bytes());
    }
}

/// 이 실행 파일을 내려받은 서버. 직접 빌드한 것처럼 붙은 주소가 없으면 None.
pub fn read(program: &Path) -> io::Result<Option<String>> {
    let mut file = File::open(program)?;
    let size = file.metadata()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(TAIL)))?;
    let mut tail = Vec::new();
    file.take(TAIL).read_to_end(&mut tail)?;
    let mark = MARK.as_bytes();
    let Some(at) = tail.windows(mark.len()).rposition(|part| part == mark) else { return Ok(None) };
    let url = std::str::from_utf8(&tail[at + mark.len()..]).ok().filter(|url| is_server(url));
    Ok(url.map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::new_id;

    #[test]
    fn 붙인_주소를_다시_읽는다() {
        let path = std::env::temp_dir().join(format!("homework-origin-{}", new_id()));
        let after = |program: &[u8], url: &str| {
            let mut bytes = program.to_vec();
            attach(&mut bytes, url);
            assert!(bytes.starts_with(program));
            std::fs::write(&path, &bytes).unwrap();
            (bytes.len() > program.len(), read(&path).unwrap())
        };
        let big = vec![b'x'; 5000];
        for program in [&b""[..], b"MZ", &big] {
            for url in ["https://a.example.ts.net", "http://192.168.1.100:8080", "http://[fd00::1]:80"] {
                assert_eq!(after(program, url), (true, Some(url.into())));
            }
            let long = format!("https://{}", "a".repeat(600));
            for bad in ["", "a.example", "file:///C:/x.exe", "https://u:p@a", "https://a/path", "https://a\nb", &long] {
                assert_eq!(after(program, bad), (false, None), "{bad}");
            }
        }
        // 표시만 있거나 뒤에 다른 것이 붙었으면 주소로 보지 않는다.
        for tail in ["", "calc.exe", "https://a\0\0"] {
            std::fs::write(&path, format!("MZ{MARK}{tail}")).unwrap();
            assert_eq!(read(&path).unwrap(), None);
        }
        std::fs::remove_file(&path).unwrap();
        assert!(read(&path).is_err());
    }
}
