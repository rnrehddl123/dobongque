//! 숙제 파일. 위젯과 명령줄 도구가 같은 파일을 통째로 바꿔 가며 쓴다.

use crate::ids::{ensure_ids, new_id};
use crate::json::{Json, to_file_text};
use crate::model::{APP_FIELDS, AppData, GAME_FIELDS, TASK_FIELDS};
use crate::stamina;
use crate::time::DateTime;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{fmt, fs, io, thread};

#[derive(Debug)]
pub enum StoreError {
    /// 문법이나 값의 형식이 잘못된 JSON
    Json(serde_json::Error),
    /// 글자로 읽을 수 없는 파일
    Encoding,
    /// 구조가 다르거나 이 버전이 모르는 내용
    Invalid(String),
    /// 읽은 뒤 다른 저장이 있었다
    Changed,
    /// 다른 프로세스가 저장 중이다
    Busy,
    Io(io::Error),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Json(e) => f.write_str(&trf!(
                "숙제 JSON을 읽을 수 없습니다. 줄 {}, 칸 {}.",
                "Couldn't read the task JSON. Line {}, column {}.",
                e.line(),
                e.column()
            )),
            Self::Encoding => f.write_str(tr!("파일의 문자 인코딩을 확인하세요.", "Check the file's text encoding.")),
            Self::Invalid(message) => f.write_str(message),
            Self::Changed => f.write_str(tr!(
                "파일이 변경되었습니다. 다시 읽은 뒤 변경을 적용하세요.",
                "The file has changed. Read it again before applying your change."
            )),
            Self::Busy => f.write_str(tr!(
                "다른 저장이 끝나지 않았습니다. 잠시 후 다시 시도하세요.",
                "Another save is still in progress. Try again in a moment."
            )),
            Self::Io(e) if e.kind() == io::ErrorKind::PermissionDenied => f.write_str(tr!(
                "파일에 접근할 수 없습니다. 경로와 권한을 확인하세요.",
                "Couldn't access the file. Check its path and permissions."
            )),
            Self::Io(e) => {
                f.write_str(&trf!("숙제 파일 처리에 실패했습니다. {e}", "Couldn't process the task file. {e}"))
            }
        }
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// 어느 시점의 파일 내용. 파일이 없던 때는 `Version::MISSING`이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version(Option<[u8; 32]>);

impl Version {
    pub const MISSING: Self = Self(None);

    fn of(bytes: &[u8]) -> Self {
        Self(Some(Sha256::digest(bytes).into()))
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn new(path: impl AsRef<Path>) -> io::Result<Self> {
        Ok(Self { path: std::path::absolute(path)? })
    }

    /// %APPDATA%\DobongQue\data.json. 2.12.0까지 쓰던 폴더만 있으면 이름을 바꿔 이어 쓴다.
    pub fn default_path() -> PathBuf {
        let roaming = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("AppData").join("Roaming")
        });
        Self::folder(&roaming).join("data.json")
    }

    /// 옮기지 못했으면 쓰던 폴더를 그대로 쓴다. 빈 목록으로 시작하지 않게 하기 위해서다.
    fn folder(roaming: &Path) -> PathBuf {
        let (new, old) = (roaming.join("DobongQue"), roaming.join("HomeworkWidget"));
        // 위젯과 dq.exe가 함께 옮기려다 한쪽이 실패했으면 새 폴더가 이미 있다.
        if !new.exists() && old.is_dir() && fs::rename(&old, &new).is_err() && !new.exists() { old } else { new }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn version(&self) -> io::Result<Version> {
        Ok(self.read()?.map_or(Version::MISSING, |bytes| Version::of(&bytes)))
    }

    /// 손상된 파일은 덮어쓰지 않고 `.broken-…`으로 따로 보관한 뒤 빈 데이터로 시작한다. 보관했으면 그 경로도 돌려준다.
    pub fn load(&self) -> Result<(AppData, Version, Option<PathBuf>), StoreError> {
        let Some(bytes) = self.read()? else { return Ok((AppData::default(), Version::MISSING, None)) };
        let (data, broken) = match parse(&bytes) {
            Ok(data) => (data, None),
            Err(StoreError::Io(e)) => return Err(e.into()),
            Err(_) => (AppData::default(), Some(self.keep_broken(&bytes, DateTime::now())?)),
        };
        Ok((data, Version::of(&bytes), broken))
    }

    /// 읽은 뒤 원본이 바뀌어도 실제로 읽지 못한 내용을 보관한다. 같은 초에 만든 다른 사본도 덮지 않는다.
    fn keep_broken(&self, bytes: &[u8], now: DateTime) -> io::Result<PathBuf> {
        let (year, month, day) = now.ymd();
        let (hour, minute, second) = (now.hour(), now.minute(), now.second());
        let mut base = self.path.clone().into_os_string();
        base.push(format!(".broken-{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}"));
        let mut path = base.clone();
        let mut number = 1;
        loop {
            match fs::File::create_new(&path) {
                Ok(mut file) => {
                    io::Write::write_all(&mut file, bytes)?;
                    file.sync_all()?;
                    return Ok(path.into());
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    path.clone_from(&base);
                    path.push(format!("-{number}"));
                    number += 1;
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// 위젯이 떠 있는 동안 밖에서 바뀐 파일을 읽는다. 쓰다 만 파일일 수 있으므로 읽지 못해도 백업본을 만들지 않는다.
    pub fn reload(&self) -> Result<(AppData, Version), StoreError> {
        match self.read()? {
            Some(bytes) => Ok((parse(&bytes)?, Version::of(&bytes))),
            None => Ok((AppData::default(), Version::MISSING)),
        }
    }

    /// 명령줄에서는 손상된 파일을 빈 데이터로 보거나 백업본을 만들지 않는다.
    /// 새 버전이 추가한 항목이나 겹친 항목도 조용히 버리지 않고 거부한다.
    pub fn load_strict(&self) -> Result<(AppData, Version), StoreError> {
        let Some(bytes) = self.read()? else { return Ok((AppData::default(), Version::MISSING)) };
        let root = Json::parse(&decode(&bytes)?).map_err(StoreError::Json)?;
        let Json::Object(fields) = &root else {
            return invalid(tr!("숙제 파일에 Games 목록이 없습니다.", "The task file has no Games list."));
        };
        let Some((_, Json::Array(games))) = fields.iter().find(|(name, _)| name == "Games") else {
            return invalid(tr!("숙제 파일에 Games 목록이 없습니다.", "The task file has no Games list."));
        };
        check_fields(&root, APP_FIELDS)?;
        check_games(games)?;
        if let Some((_, base)) = fields.iter().find(|(name, _)| name == "SyncBase")
            && !matches!(base, Json::Null)
        {
            for (name, value) in check_fields(base, &["ServerId", "Games"])? {
                if let ("Games", Json::Array(games)) = (name.as_str(), value) {
                    check_games(games)?;
                }
            }
        }
        for (name, value) in fields {
            if let ("LaunchPaths" | "TaskLaunchPaths", Json::Object(paths)) = (name.as_str(), value) {
                check_repeats(paths)?;
            }
        }
        Ok((parse(&bytes)?, Version::of(&bytes)))
    }

    /// ID가 없는 항목에 ID를 붙이고 파일 전체를 바꾼다. `expected`를 주면 그 뒤로 다른 저장이 있었을 때 덮어쓰지 않는다.
    pub fn save(&self, data: &mut AppData, expected: Option<Version>) -> Result<Version, StoreError> {
        ensure_ids(&mut data.games, None);
        data.prune_launch_paths();
        let text = to_file_text(data);
        if let Some(directory) = self.path.parent() {
            fs::create_dir_all(directory)?;
        }
        write_atomically(&self.path, text.as_bytes(), || match expected {
            Some(expected) if self.version()? != expected => Err(StoreError::Changed),
            _ => Ok(()),
        })?;
        Ok(Version::of(text.as_bytes()))
    }

    /// 다른 파일로 내보내기 전에 부른다. 숙제 파일 자신이면 거부한다. 같은지 알 수 없어도 쓰지 않게 한다.
    pub fn check_export(&self, path: &Path) -> Result<(), StoreError> {
        if is_same_file(&self.path, path)? {
            return invalid("숙제 파일에는 내보낼 수 없습니다. 다른 파일을 지정하세요.");
        }
        Ok(())
    }

    /// 숙제 파일이 아닌 `path`에 쓴다. 실패하면 전에 있던 파일이 그대로 남는다.
    pub fn export(&self, path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
        // 먼저 보아 임시 파일을 만들지 않고, 쓰는 사이 바뀌었을 수 있으므로 바꾸기 직전에 다시 본다.
        self.check_export(path)?;
        write_atomically(path, bytes, || self.check_export(path))
    }
}

/// 두 경로가 같은 파일을 가리키는지. 상대 경로, 대소문자, 링크로 다르게 적어도 알아본다.
fn is_same_file(a: &Path, b: &Path) -> io::Result<bool> {
    let known = |path: &Path| match file_id(path) {
        Ok(id) => Ok(Some(id)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    };
    if let (Some(a), Some(b)) = (known(a)?, known(b)?) {
        return Ok(a == b);
    }
    // 아직 없는 파일은 폴더와 이름으로 견준다.
    let place = |path: &Path| -> io::Result<String> {
        let path = std::path::absolute(path)?;
        let folder = path.parent().and_then(|folder| fs::canonicalize(folder).ok());
        let full = folder.zip(path.file_name()).map_or_else(|| path.clone(), |(folder, name)| folder.join(name));
        let text = full.to_string_lossy();
        Ok(if cfg!(windows) { text.to_lowercase() } else { text.into_owned() })
    };
    Ok(place(a)? == place(b)?)
}

/// 하드 링크까지 같은 파일이면 같은 값.
#[cfg(windows)]
fn file_id(path: &Path) -> io::Result<(u64, u64)> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, GetFileInformationByHandle,
    };
    // 내용을 읽지 않으므로 다른 프로그램이 잡고 있어도 열리고, 폴더도 열린다.
    let file = fs::OpenOptions::new().access_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((info.dwVolumeSerialNumber.into(), u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow)))
}

#[cfg(not(windows))]
fn file_id(path: &Path) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).map(|file| (file.dev(), file.ino()))
}

/// 옆에 새로 쓴 뒤 한 번에 바꾼다. `check`는 다른 프로세스의 저장이 끼어들지 못하는 동안 부른다.
pub(crate) fn write_atomically(
    path: &Path,
    bytes: &[u8],
    check: impl FnOnce() -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    let mut temp = path.to_owned().into_os_string();
    temp.push(format!(".{}.tmp", new_id()));
    let temp = PathBuf::from(temp);
    let result = (|| {
        let mut file = fs::File::create_new(&temp)?;
        io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
        drop(file);
        let _lock = SaveLock::acquire()?;
        check()?;
        replace(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// 파일을 바꿔 놓는다. 백신이나 색인기가 이전 파일을 잠깐 잡고 있으면 조금 쉬었다가 다시 해 본다.
/// 화면 스레드에서도 부르므로 모두 합쳐 0.2초를 넘기지 않는다.
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    // 접근 거부, 공유 위반, 잠금 위반
    let held = |e: &io::Error| cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33));
    for wait in [10, 40, 150] {
        match fs::rename(from, to) {
            Err(e) if held(&e) => thread::sleep(Duration::from_millis(wait)),
            result => return result,
        }
    }
    fs::rename(from, to)
}

/// 앞에 표시(BOM)가 있으면 UTF-16도 읽는다. Windows PowerShell의 `>`가 그렇게 쓴다. 깨진 글자는 바꾸지 않고 거부한다.
pub fn decode(bytes: &[u8]) -> Result<Cow<'_, str>, StoreError> {
    let wide = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let (units, rest) = bytes.as_chunks();
        let text = char::decode_utf16(units.iter().map(|pair| unit(*pair))).collect::<Result<String, _>>();
        text.ok().filter(|_| rest.is_empty()).map(Cow::Owned)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] | rest => std::str::from_utf8(rest).ok().map(Cow::Borrowed),
    }
    .ok_or(StoreError::Encoding)
}

fn parse(bytes: &[u8]) -> Result<AppData, StoreError> {
    let text = decode(bytes)?;
    let mut data: AppData = serde_json::from_str(&text).map_err(StoreError::Json)?;
    ensure_ids(&mut data.games, Some(&text));
    Ok(data)
}

fn invalid<T>(message: impl Into<String>) -> Result<T, StoreError> {
    Err(StoreError::Invalid(message.into()))
}

fn check_games(games: &[Json]) -> Result<(), StoreError> {
    for game in games {
        for (name, value) in check_fields(game, GAME_FIELDS)? {
            match (name.as_str(), value) {
                ("Tasks", Json::Array(tasks)) => {
                    tasks.iter().try_for_each(|task| check_fields(task, TASK_FIELDS).map(drop))?;
                }
                ("Stamina", Json::Object(_)) => drop(check_fields(value, stamina::FIELDS)?),
                _ => {}
            }
        }
    }
    Ok(())
}

fn check_fields<'a>(item: &'a Json, known: &[&str]) -> Result<&'a [(String, Json)], StoreError> {
    let Json::Object(fields) = item else {
        return invalid(tr!("잘못된 숙제 파일 구조입니다.", "The task file has an invalid structure."));
    };
    check_repeats(fields)?;
    match fields.iter().find(|(name, _)| !known.contains(&name.as_str())) {
        Some((name, _)) => invalid(trf!(
            "이 버전이 지원하지 않는 필드 '{name}'이 있습니다.",
            "The file has a field this version doesn't support: '{name}'."
        )),
        None => Ok(fields),
    }
}

fn check_repeats(fields: &[(String, Json)]) -> Result<(), StoreError> {
    let repeated = |&i: &usize| fields[..i].iter().any(|(other, _)| *other == fields[i].0);
    match (0..fields.len()).find(repeated) {
        Some(i) => invalid(trf!("'{}' 필드가 중복되었습니다.", "The field '{}' is duplicated.", fields[i].0)),
        None => Ok(()),
    }
}

/// 같은 세션의 위젯과 명령줄 도구가 비교와 교체 사이에 끼어들지 못하게 한다. 이전 버전과 같은 이름을 쓴다.
struct SaveLock {
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl SaveLock {
    fn acquire() -> Result<Self, StoreError> {
        use windows_sys::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, windows_sys::w!("DobongQue.Store.Save"));
            if handle.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            // 버려진 잠금은 이전 프로세스가 끝나면서 소유권을 넘긴 것이다.
            match WaitForSingleObject(handle, 3000) {
                WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self { handle }),
                _ => {
                    CloseHandle(handle);
                    Err(StoreError::Busy)
                }
            }
        }
    }
}

#[cfg(windows)]
impl Drop for SaveLock {
    fn drop(&mut self) {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::ReleaseMutex};
        unsafe {
            ReleaseMutex(self.handle);
            CloseHandle(self.handle);
        }
    }
}

#[cfg(not(windows))]
impl SaveLock {
    fn acquire() -> Result<Self, StoreError> {
        Ok(Self {})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{current_count, set_count};
    use crate::model::{Game, Task, TaskKind};
    use crate::presets::PRESETS;
    use crate::time::{HOUR, MINUTE};

    const NOW: DateTime = DateTime::day(2026, 12, 21).plus(4 * HOUR + 30 * MINUTE);

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> (Self, Store) {
            let path = std::env::temp_dir().join(format!("dobongque-core-{}", new_id()));
            fs::create_dir(&path).unwrap();
            let store = Store::new(path.join("data.json")).unwrap();
            (Self(path), store)
        }

        fn files(&self) -> usize {
            fs::read_dir(&self.0).unwrap().count()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn 전에_쓰던_폴더를_새_이름으로_한_번만_옮긴다() {
        let (Folder(ref roaming), _) = Folder::new();
        let (new, old) = (roaming.join("DobongQue"), roaming.join("HomeworkWidget"));
        assert_eq!(Store::folder(roaming), new);
        assert!(!new.exists(), "옮길 것이 없으면 만들지 않는다");

        fs::create_dir(&old).unwrap();
        fs::write(old.join("data.json"), "쓰던 것").unwrap();
        // 다른 프로그램이 파일을 잡고 있으면 쓰던 폴더를 쓴다.
        #[cfg(windows)]
        {
            let _busy = std::os::windows::fs::OpenOptionsExt::share_mode(fs::File::options().read(true), 0)
                .open(old.join("data.json"))
                .unwrap();
            assert_eq!(Store::folder(roaming), old);
        }
        assert_eq!(Store::folder(roaming), new);
        assert!(!old.exists() && fs::read_to_string(new.join("data.json")).unwrap() == "쓰던 것");

        // 새 폴더가 있으면 옛 폴더가 다시 생겨도 덮지 않는다.
        fs::create_dir(&old).unwrap();
        assert_eq!(Store::folder(roaming), new);
        assert!(old.exists() && fs::read_to_string(new.join("data.json")).unwrap() == "쓰던 것");
        fs::remove_dir_all(roaming).unwrap();
    }

    #[test]
    fn 구버전_파일을_기본값과_같은_id로_읽는다() {
        let (_folder, store) = Folder::new();
        let old = r#"{"Games":[{"Name":"기존 게임","ResetTime":"06:00","WeeklyResetDay":"Friday",
            "Tasks":[{"Name":"기존 일일","Kind":"Daily"},
            {"Name":"기존 주간","Kind":"Weekly","DoneAt":"2026-12-18T06:00:00"}]}]}"#;
        fs::write(store.path(), old).unwrap();
        let (data, _, broken) = store.load().unwrap();
        assert_eq!(broken, None);
        assert!(data.reminder_minutes == 30 && !data.compact && !data.hide_optional && !data.hide_done);
        let game = &data.games[0];
        let weekly = &game.tasks[1];
        assert!(game.preset_id.is_none() && game.monthly_reset_time.is_none() && !weekly.is_optional);
        assert_eq!((weekly.target, weekly.count, weekly.counted_at), (1, 0, None));
        assert_eq!(current_count(game, weekly, DateTime::day(2026, 12, 20)), 1);
        assert_eq!(current_count(game, weekly, DateTime::day(2026, 12, 25).plus(6 * HOUR)), 0);
        assert_eq!(store.load_strict().unwrap().0, data);
        // 앞의 표시(BOM)는 원문에 넣지 않으므로 ID도 같다.
        fs::write(store.path(), format!("\u{feff}{old}")).unwrap();
        assert_eq!(store.load().unwrap().0, data);
        let wide: Vec<u8> = format!("\u{feff}{old}").encode_utf16().flat_map(u16::to_le_bytes).collect();
        fs::write(store.path(), &wide).unwrap();
        assert_eq!(store.load_strict().unwrap().0, data);
        assert!(decode(&wide[..wide.len() - 1]).is_err() && decode(&[0xFE, 0xFF, 0xAC, 0x00]).unwrap() == "가");
    }

    #[test]
    fn 저장한_내용을_그대로_읽는다() {
        let (folder, store) = Folder::new();
        let mut data = AppData {
            games: PRESETS.iter().map(|p| p.create_game()).collect(),
            left: Some(1308.6666666666665),
            top: Some(0.0),
            hide_done: true,
            hide_optional: true,
            reminder_minutes: 0,
            compact: true,
            show_calendar: true,
            ..AppData::default()
        };
        let event = &mut data.games[0].tasks[0];
        event.kind = TaskKind::Season;
        (event.start_date, event.end_date) = (Some(NOW.date()), Some(NOW.date().plus_days(3)));
        event.source_key = Some("k".into());
        event.target = 3;
        set_count(event, 2, NOW);
        let version = store.save(&mut data, Some(Version::MISSING)).unwrap();
        assert!(data.games.iter().all(|g| !g.id.is_empty() && g.tasks.iter().all(|t| !t.id.is_empty())));
        let (loaded, read) = store.load_strict().unwrap();
        assert_eq!((&loaded, read, folder.files()), (&data, version, 1));
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.starts_with("{\r\n  \"Games\": [\r\n    {\r\n      \"Id\": \""));
        assert!(text.contains("\"Left\": 1308.6666666666665,\r\n  \"Top\": 0,"));

        // 달력을 쓰지 않으면 이전과 같은 모양이다.
        store.save(&mut AppData { games: vec![Game::default()], ..AppData::default() }, None).unwrap();
        let plain = fs::read_to_string(store.path()).unwrap();
        assert!(!plain.contains("StartDate") && !plain.contains("SourceKey") && !plain.contains("Show"));
        for name in ["MuteHotkey", "Opacity", "Theme", "Language", "LaunchPaths", "TaskLaunchPaths"] {
            assert!(!plain.contains(name), "{name}");
        }
    }

    #[test]
    fn 이_PC의_설정을_저장하고_없는_게임과_숙제의_실행_파일은_잊는다() {
        let (_folder, store) = Folder::new();
        let path = |id: &str| (id.to_owned(), format!(r"C:\{id}.exe"));
        let mut data = AppData {
            games: vec![Game {
                id: "g".into(),
                tasks: vec![Task { id: "t".into(), ..Task::default() }],
                ..Game::default()
            }],
            mute_hotkey: true,
            opacity: 70,
            theme: crate::Theme::Light,
            language: Some(crate::Language::English),
            launch_paths: [path("g"), path("지운 게임")].into(),
            task_launch_paths: [path("t"), path("g"), path("지운 숙제")].into(),
            ..AppData::default()
        };
        store.save(&mut data, None).unwrap();
        assert_eq!((&data.launch_paths, &data.task_launch_paths), (&[path("g")].into(), &[path("t")].into()));
        assert_eq!(store.load_strict().unwrap().0, data);
        // 숙제를 못 읽게 되지 않도록 범위 밖의 값은 가까운 값으로 읽는다.
        for (written, read) in [(0, 60), (-5, 60), (85, 85), (3000, 100)] {
            fs::write(store.path(), format!(r#"{{"Games":[],"Opacity":{written}}}"#)).unwrap();
            assert_eq!(store.load_strict().unwrap().0.opacity, read);
        }
        for name in ["LaunchPaths", "TaskLaunchPaths"] {
            let twice = format!(r#"{{"Games":[],"{name}":{{"g":"C:\\a.exe","g":"C:\\b.exe"}}}}"#);
            fs::write(store.path(), twice).unwrap();
            assert_eq!(store.load_strict().unwrap_err().to_string(), "'g' 필드가 중복되었습니다.");
        }
    }

    #[test]
    fn 읽은_뒤의_다른_저장을_덮어쓰지_않는다() {
        let (folder, store) = Folder::new();
        let mut mine = store.load().unwrap().0;
        let mut other = AppData { reminder_minutes: 5, ..AppData::default() };
        let theirs = store.save(&mut other, None).unwrap();
        assert!(matches!(store.save(&mut mine, Some(Version::MISSING)), Err(StoreError::Changed)));
        assert_eq!((store.version().unwrap(), folder.files()), (theirs, 1));
        let next = store.save(&mut mine, Some(theirs)).unwrap();
        assert!(next != theirs && store.version().unwrap() == next);
    }

    /// 백신처럼 파일을 잠깐 잡고 있는 프로그램이 있어도 저장한다.
    #[cfg(windows)]
    #[test]
    fn 잠깐_잡힌_파일은_다시_바꿔_본다() {
        use std::os::windows::fs::OpenOptionsExt;
        let (folder, store) = Folder::new();
        store.save(&mut AppData::default(), None).unwrap();
        // 읽기만 함께 쓰게 열면 다른 프로그램이 이 파일을 바꾸거나 지울 수 없다.
        let hold = || fs::OpenOptions::new().read(true).share_mode(1).open(store.path()).unwrap();
        let held = hold();
        let release = thread::spawn(move || {
            thread::sleep(Duration::from_millis(30));
            drop(held);
        });
        let mut data = AppData { reminder_minutes: 5, ..AppData::default() };
        store.save(&mut data, None).unwrap();
        release.join().unwrap();
        assert_eq!((store.reload().unwrap().0, folder.files()), (data.clone(), 1));
        // 계속 잡혀 있으면 원래 파일과 폴더를 그대로 두고 알린다.
        let held = hold();
        let failed = store.save(&mut AppData::default(), None);
        drop(held);
        assert!(matches!(failed, Err(StoreError::Io(_))));
        assert_eq!((store.reload().unwrap().0, folder.files()), (data, 1));
    }

    #[test]
    fn 숙제_파일_자신에는_내보내지_않는다() {
        let (folder, store) = Folder::new();
        let name = |name: &str| folder.0.join(name);
        // 파일이 아직 없어도 같은 자리면 막는다. 대소문자는 Windows에서만 같다.
        let same =
            [name("data.json"), name(".").join("data.json"), folder.0.join("없는 폴더").join("..").join("data.json")];
        assert!(same[..2].iter().all(|path| store.check_export(path).is_err()));
        assert!(store.export(&same[0], b"x").is_err() && folder.files() == 0);
        // 임시 파일을 만들 수 없는 자리여도 이 까닭으로 거부하면, 만들어 보기 전에 확인한 것이다.
        let nowhere = Store { path: name("없는 폴더").join("data.json") };
        let refused = nowhere.export(nowhere.path(), b"x").unwrap_err();
        assert!(refused.to_string().starts_with("숙제 파일에는"), "{refused}");

        store.save(&mut AppData { reminder_minutes: 5, ..AppData::default() }, None).unwrap();
        let before = fs::read(store.path()).unwrap();
        fs::hard_link(store.path(), name("링크.ics")).unwrap();
        let mut others = vec![name("data.json"), name(".").join("data.json"), name("링크.ics")];
        if cfg!(windows) {
            others.extend([
                name("DATA.JSON"),
                PathBuf::from(folder.0.to_string_lossy().to_uppercase()).join("Data.json"),
            ]);
        }
        for path in others {
            let refused = store.export(&path, b"BEGIN:VCALENDAR").unwrap_err();
            assert!(refused.to_string().starts_with("숙제 파일에는"), "{}: {refused}", path.display());
            assert!(store.check_export(&path).is_err());
        }
        assert_eq!((fs::read(store.path()).unwrap(), folder.files()), (before.clone(), 2));

        let calendar = name("달력.ics");
        for text in ["하나", "둘"] {
            store.check_export(&calendar).unwrap();
            store.export(&calendar, text.as_bytes()).unwrap();
            assert_eq!(fs::read_to_string(&calendar).unwrap(), text);
        }
        assert!(store.export(&name("없는 폴더").join("a.ics"), b"x").is_err());
        assert_eq!((fs::read(store.path()).unwrap(), folder.files()), (before, 3), "쓰다 만 파일도 남지 않는다");
    }

    #[cfg(windows)]
    #[test]
    fn 내보내지_못하면_전의_달력을_남긴다() {
        use std::os::windows::fs::OpenOptionsExt;
        let (folder, store) = Folder::new();
        let calendar = folder.0.join("달력.ics");
        store.export(&calendar, "이전".as_bytes()).unwrap();
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(&calendar).unwrap();
        assert!(matches!(store.export(&calendar, "새것".as_bytes()), Err(StoreError::Io(_))));
        drop(held);
        assert_eq!((fs::read_to_string(&calendar).unwrap(), folder.files()), ("이전".into(), 1));
    }

    #[test]
    fn 손상된_파일은_보관한다() {
        let (folder, store) = Folder::new();
        for text in ["{", r#"{"Games":null}"#, r#"{"Games":[{"Tasks":null}]}"#, r#"{"Games":[{"Tasks":[null]}]}"#] {
            fs::write(store.path(), text).unwrap();
            assert!(store.load_strict().is_err() && store.reload().is_err(), "{text}");
            assert_eq!(folder.files(), 1);
        }
        let (data, _, broken) = store.load().unwrap();
        assert_eq!((data, folder.files()), (AppData::default(), 2));
        for path in [store.path(), &broken.unwrap()] {
            assert_eq!(fs::read_to_string(path).unwrap(), r#"{"Games":[{"Tasks":[null]}]}"#);
        }
        fs::write(store.path(), b"{\"Games\":[{\"Name\":\"\xff\"}]}").unwrap();
        assert!(matches!(store.load_strict(), Err(StoreError::Encoding)));
    }

    #[test]
    fn 같은_초에_고장난_파일_둘을_각각_보관한다() {
        let (folder, store) = Folder::new();
        let first = store.keep_broken(b"{", NOW).unwrap();
        let second = store.keep_broken(b"{\xff", NOW).unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(first).unwrap(), b"{");
        assert_eq!(fs::read(second).unwrap(), b"{\xff");
        assert_eq!(folder.files(), 2);
    }

    #[test]
    fn 동기화_기준점의_모르는_항목도_저장_전에_잡는다() {
        let (_folder, store) = Folder::new();
        let games = vec![PRESETS[0].create_game()];
        let mut data = AppData {
            sync_base: Some(crate::SyncCheckpoint { server_id: "server".into(), games }),
            ..AppData::default()
        };
        store.save(&mut data, None).unwrap();
        assert_eq!(store.load_strict().unwrap().0, data);
        for base in [
            r#"{"ServerId":"s","Games":[],"Extra":false}"#,
            r#"{"ServerId":"s","Games":[{"Tasks":[{"Future":"ok"}]}]}"#,
            r#"{"ServerId":"s","Games":[{"Stamina":{"Next":5}}]}"#,
            r#"{"ServerId":"s","Games":[{"Name":"a","Name":"b"}]}"#,
        ] {
            let text = format!(r#"{{"Games":[],"SyncBase":{base}}}"#);
            fs::write(store.path(), &text).unwrap();
            assert!(matches!(store.load_strict(), Err(StoreError::Invalid(_))), "{text}");
            assert_eq!(fs::read_to_string(store.path()).unwrap(), text);
        }
    }

    #[test]
    fn 명령줄은_모르는_항목을_거부한다() {
        let (_folder, store) = Folder::new();
        for (text, message) in [
            ("null", "숙제 파일에 Games 목록이 없습니다."),
            ("{}", "숙제 파일에 Games 목록이 없습니다."),
            (r#"{"Games":[null]}"#, "잘못된 숙제 파일 구조입니다."),
            (r#"{"Games":[],"Games":[]}"#, "'Games' 필드가 중복되었습니다."),
            (r#"{"Games":[],"FutureSetting":true}"#, "이 버전이 지원하지 않는 필드 'FutureSetting'이 있습니다."),
            (r#"{"Games":[{"id":"x"}]}"#, "이 버전이 지원하지 않는 필드 'id'이 있습니다."),
            (r#"{"Games":[{"Tasks":[{"New":1}]}]}"#, "이 버전이 지원하지 않는 필드 'New'이 있습니다."),
            ("{\n  \"Games\": [{\"Collapsed\": 5}]}", "숙제 JSON을 읽을 수 없습니다. 줄 2, 칸 27."),
        ] {
            fs::write(store.path(), text).unwrap();
            assert_eq!(store.load_strict().unwrap_err().to_string(), message);
        }
        let task =
            r#"{"Games":[{"Tasks":[{"DoneAt":"2026-12-21T04:30:00+00:00","CountedAt":"2026-12-21T04:30:00+09:00"}]}]}"#;
        fs::write(store.path(), task).unwrap();
        let expected = Task { done_at: Some(NOW), counted_at: Some(NOW), ..Task::default() };
        let read = store.load_strict().unwrap().0.games.remove(0).tasks.remove(0);
        assert_eq!(Task { id: String::new(), ..read }, expected);
    }
}
