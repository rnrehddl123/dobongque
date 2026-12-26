//! 웹에서 내려받는 PC 위젯. 관리자가 폴더에 `HomeworkWidget-버전.exe`로 넣어 둔 것 중 가장 새것을 준다.
//!
//! 부를 때마다 폴더를 보므로 파일을 넣거나 빼면 서버를 다시 켜지 않아도 된다.

use homework_core::version::Version;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::{fs, io};

pub struct Release {
    pub version: Version,
    pub size: u64,
    pub path: PathBuf,
}

impl Release {
    /// 받은 쪽이 파일이 온전한지 확인하는 값.
    pub fn sha256(&self) -> io::Result<String> {
        Ok(Sha256::digest(fs::read(&self.path)?).iter().map(|byte| format!("{byte:02x}")).collect())
    }
}

/// 폴더가 없거나 비었으면 None.
pub fn latest(folder: &Path) -> Option<Release> {
    let release = |entry: fs::DirEntry| {
        let name = entry.file_name().into_string().ok()?;
        let version = Version::parse(name.strip_prefix("HomeworkWidget-")?.strip_suffix(".exe")?)?;
        let path = entry.path();
        let file = fs::metadata(&path).ok().filter(fs::Metadata::is_file)?;
        Some(Release { version, size: file.len(), path })
    };
    fs::read_dir(folder).ok()?.flatten().filter_map(release).max_by_key(|release| release.version)
}
