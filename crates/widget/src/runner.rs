//! 숙제 매크로의 프로세스. 정보를 환경 변수로 넘기고, 출력을 로그로 남기고, 멈추면 함께 켠 것까지 끝낸다.
//!
//! 바로 가기는 적힌 프로그램, 인수, 시작 위치를 읽어 직접 켠다. 그럴 수 없는 것은 더블클릭한 것처럼 윈도우에 맡긴다.
//! 출력은 파이프가 아니라 파일로 받는다. adb처럼 뒤에 남는 프로그램이 파이프를 물려받으면 끝난 줄 모르기 때문이다.
//! 결과는 표준 출력에서만 읽으므로 임시 파일에 따로 받아 로그로 옮겨 적는다. 표준 오류는 로그로 바로 간다.

use crate::lang;
use crate::launch::target;
use crate::macros::{End, MARK, Report, Start};
use crate::window::{Window, wide};
use dobongque_core::{DateTime, ids::new_id, launch};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::thread;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::{IShellLinkDataList, IShellLinkW, SLDF_RUNAS_USER, ShellLink};
use windows::core::{HSTRING, Interface};
use windows_sys::Win32::Foundation::{
    DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_ELEVATION_REQUIRED, GetLastError, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Globalization::{CP_OEMCP, MultiByteToWideChar};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW, ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_sys::w;

/// 멈춘 프로세스에 남기는 종료 코드. Ctrl+C로 끝낸 프로그램과 같다.
const STOPPED: u32 = 0xC000_013A;
/// 로그가 이보다 크면 글자를 한 가지로 맞추지 않는다 (바이트)
const TAIL: u64 = 4 * 1024 * 1024;
/// 표준 출력을 한 번에 읽는 크기 (바이트)
const CHUNK: usize = 256 * 1024;
/// 도는 동안 표준 출력을 로그로 옮기는 간격 (밀리초)
const POLL: u32 = 500;
/// 한 줄이 끝나지 않아도 메모리를 계속 늘리지 않는다.
const MAX_LINE: usize = 4 * 1024 * 1024;
/// 로그를 남겨 두는 날수와 개수
const KEEP_DAYS: i64 = 30;
const KEEP: usize = 100;
/// 바로 가기에 적힌 글과 환경 변수를 푼 글을 받는 칸의 크기 (글자)
const ROOM: usize = 32_768;

/// 돌고 있는 매크로.
pub struct Running {
    /// 윈도우에 맡긴 파일은 기다릴 프로세스가 없을 수 있다.
    process: Option<Arc<OwnedHandle>>,
    /// 매크로가 켠 프로세스까지 든다. 닫아도 남은 것을 끝내지 않는다.
    job: Option<OwnedHandle>,
    pub log: Option<PathBuf>,
}

impl Running {
    /// 매크로와 그것이 켠 것을 모두 끝낸다. 권한이 모자라면 false.
    pub fn stop(&self) -> bool {
        let job = self.job.as_ref().is_some_and(|job| unsafe { TerminateJobObject(raw(job), STOPPED) != 0 });
        job || self.process.as_ref().is_some_and(|process| unsafe {
            let process = raw(&**process);
            TerminateProcess(process, STOPPED) != 0 || WaitForSingleObject(process, 0) == WAIT_OBJECT_0
        })
    }
}

fn raw(handle: &impl AsRawHandle) -> HANDLE {
    handle.as_raw_handle() as HANDLE
}

/// 매크로를 시작하고, 끝나면 다른 스레드에서 `done`을 부른다. 시작하지 못하면 화면에 보일 까닭을 돌려준다.
/// `data`는 숙제 파일이고 로그는 그 옆에 둔다.
pub fn start(
    owner: &Window,
    start: &Start,
    data: &Path,
    done: impl FnOnce(End, Report) + Send + 'static,
) -> Result<Running, &'static str> {
    let path = launch::find(&start.path).map_err(|_| {
        tr!(
            "매크로 파일을 찾지 못했어요. 숙제 수정에서 다시 골라 주세요",
            "Couldn't find the macro. Choose it again in the task editor"
        )
    })?;
    // 로그를 남길 수 없어도 매크로는 돌린다.
    let mut log = Log::create(&logs(data), &start.name, DateTime::now()).ok();
    let mut note = |text: String| log.iter_mut().for_each(|log| log.line(&text));
    note(trf!("매크로: {} · {}", "Macro: {} · {}", start.name, path.display()));
    let found = Command::read(&path);
    if let Ok(command) = &found {
        note(trf!("실행: {}", "Command: {}", command.line));
    }
    let values = values(start, data);
    let direct = found.and_then(|command| {
        // 결과를 받을 곳이 없으면 `done:false`를 놓치므로 시작하지 않는다.
        let mut folders = vec![std::env::temp_dir()];
        folders.extend(data.parent().filter(|folder| folder.is_absolute()).map(Path::to_owned));
        let launched = Output::create(&folders).map_err(|error| error.raw_os_error().unwrap_or_default() as u32);
        match launched.and_then(|output| {
            let (process, job) = spawn(&command, &values, &output.file, log.as_ref().map(|log| &log.file))?;
            Ok((process, job, output))
        }) {
            Err(ERROR_ELEVATION_REQUIRED) => Err(needs_admin()),
            other => Ok(other),
        }
    });
    let mut output = None;
    let launched = match direct {
        Ok(launched) => launched.map(|(process, job, from)| {
            output = Some(from);
            (Some(process), job)
        }),
        Err(why) => {
            let mut note = |text: String| log.iter_mut().for_each(|log| log.line(&text));
            note(trf!(
                "{why} 윈도우에 맡겨 실행해요. 숙제 정보(DQ_*)를 넘기지 못하고 출력도 남지 않아요.",
                "{why} Opening it with Windows, so task info (DQ_*) isn't passed and output isn't logged."
            ));
            open(owner, &path)
        }
    };
    let (process, job) = match launched {
        Ok((process, job)) => (process.map(Arc::new), job),
        Err(_) => {
            log.map(|log| log.path).iter().for_each(|log| _ = fs::remove_file(log));
            return Err(tr!("매크로를 실행하지 못했어요", "Couldn't run the macro"));
        }
    };
    let path = log.as_ref().map(|log| log.path.clone());
    let (waited, language) = (process.clone(), lang::current());
    thread::spawn(move || {
        lang::set(language);
        if let (Some(process), Some(output)) = (&waited, &mut output) {
            while unsafe { WaitForSingleObject(raw(&**process), POLL) } == WAIT_TIMEOUT {
                // 읽지 못한 것은 다음에 이어서 읽는다.
                let _ = output.pour(log.as_mut().map(|log| &mut log.file));
            }
        }
        let end = waited.and_then(|process| wait(&process)).map_or(End::Unknown, End::Code);
        // 윈도우에 맡긴 것은 출력이 없으므로 종료 코드만 본다.
        let report = output.map(|output| output.report(log.as_mut().map(|log| &mut log.file))).unwrap_or_default();
        // 로그를 마무리하지 못해도 결과는 그대로다.
        log.map(|log| log.path).iter().for_each(|log| _ = finish(log, &end));
        done(end, report);
    });
    Ok(Running { process, job, log: path })
}

/// 끝날 때까지 기다려 종료 코드를 읽는다.
fn wait(process: &OwnedHandle) -> Option<u32> {
    let mut code = 0;
    let read = unsafe {
        WaitForSingleObject(raw(process), INFINITE) == WAIT_OBJECT_0 && GetExitCodeProcess(raw(process), &mut code) != 0
    };
    read.then_some(code)
}

/// 매크로에 환경 변수로 알려 줄 것.
fn values(start: &Start, data: &Path) -> Vec<(&'static str, String)> {
    let mut values = start.values.clone();
    values.push(("DQ_DATA", data.to_string_lossy().into_owned()));
    let tool = std::env::current_exe().ok().map(|program| program.with_file_name("dq.exe"));
    values.extend(tool.filter(|tool| tool.is_file()).map(|tool| ("DQ_EXE", tool.to_string_lossy().into_owned())));
    values
}

// ───── 무엇을 어떻게 켤지 ─────

/// 직접 켤 프로그램.
#[derive(Debug, PartialEq)]
struct Command {
    program: PathBuf,
    /// 프로그램의 이름까지 든 명령줄
    line: String,
    folder: PathBuf,
    /// 창을 어떻게 띄울지 (`SW_*`)
    show: u16,
}

fn needs_admin() -> &'static str {
    tr!("관리자 권한으로 실행해야 해요.", "It needs to run as administrator.")
}

impl Command {
    /// 직접 켤 수 없으면 그 까닭.
    fn read(path: &Path) -> Result<Self, &'static str> {
        let is = |path: &Path, kinds: &[&str]| {
            path.extension().is_some_and(|kind| kinds.iter().any(|known| kind.eq_ignore_ascii_case(known)))
        };
        if !is(path, &["lnk"]) {
            return Ok(Self::new(path.into(), "", None, SW_SHOWNORMAL as u16));
        }
        let other = || tr!("바로 가기가 프로그램을 가리키지 않아요.", "The shortcut doesn't point to a program.");
        let link = Link::read(path).map_err(|_| other())?;
        if link.as_admin {
            return Err(needs_admin());
        }
        let target = PathBuf::from(&link.target);
        let on_drive = link.target.as_bytes().get(1..3) == Some(b":\\");
        if !on_drive || !target.is_file() {
            return Err(other());
        }
        let folder = Some(PathBuf::from(&link.folder)).filter(|folder| folder.is_absolute() && folder.is_dir());
        if is(&target, &["exe"]) {
            Ok(Self::new(target, &link.arguments, folder, link.show))
        } else if is(&target, &["bat", "cmd"]) {
            // 배치 파일은 명령 프롬프트가 읽는다. 바깥 따옴표 한 쌍은 /s가 벗긴다.
            let shell = std::env::var_os("SystemRoot").map(|root| Path::new(&root).join(r"System32\cmd.exe"));
            let shell = shell.ok_or_else(other)?;
            let arguments = format!("/d /s /c \"\"{}\" {}\"", target.display(), link.arguments);
            let folder = folder.or_else(|| target.parent().map(Into::into));
            Ok(Self::new(shell, &arguments, folder, link.show))
        } else {
            Err(other())
        }
    }

    /// 시작할 폴더를 정하지 않았으면 프로그램이 있는 곳이다.
    fn new(program: PathBuf, arguments: &str, folder: Option<PathBuf>, show: u16) -> Self {
        let line = format!("\"{}\" {arguments}", program.display()).trim_end().into();
        let folder = folder.or_else(|| program.parent().map(Into::into)).unwrap_or_default();
        Self { program, line, folder, show }
    }
}

/// 바로 가기에 적힌 것.
#[derive(Debug)]
struct Link {
    target: String,
    arguments: String,
    folder: String,
    show: u16,
    as_admin: bool,
}

impl Link {
    fn read(path: &Path) -> windows::core::Result<Self> {
        let text = |room: &[u16]| {
            let end = room.iter().position(|unit| *unit == 0).unwrap_or(room.len());
            // 탐색기로 켤 때처럼 %USERPROFILE% 같은 것을 푼다.
            expand(&String::from_utf16_lossy(&room[..end]))
        };
        unsafe {
            // 이미 준비되어 있어도 된다.
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            // 옮긴 파일을 찾아 헤매지 않는다. 가리키는 것이 없으면 윈도우에 맡긴다.
            link.cast::<IPersistFile>()?.Load(&HSTRING::from(path.as_os_str()), STGM_READ)?;
            let mut room = vec![0u16; ROOM];
            link.GetPath(&mut room, null_mut(), 0)?;
            let target = text(&room);
            room.fill(0);
            link.GetArguments(&mut room)?;
            let arguments = text(&room);
            room.fill(0);
            link.GetWorkingDirectory(&mut room)?;
            let folder = text(&room);
            let flags = link.cast::<IShellLinkDataList>()?.GetFlags()?;
            let as_admin = flags & SLDF_RUNAS_USER.0 as u32 != 0;
            Ok(Self { target, arguments, folder, show: link.GetShowCmd()?.0 as u16, as_admin })
        }
    }
}

/// %이름%을 지금 환경의 값으로 바꾼다. 없는 이름은 그대로 둔다.
fn expand(text: &str) -> String {
    let (from, mut room) = (wide(text), vec![0u16; ROOM]);
    let length = unsafe { ExpandEnvironmentStringsW(from.as_ptr(), room.as_mut_ptr(), ROOM as u32) } as usize;
    if (1..=ROOM).contains(&length) { String::from_utf16_lossy(&room[..length - 1]) } else { text.into() }
}

/// 지금 환경에 `values`를 더한 것. 물려받은 `DQ_*`는 다른 숙제의 것일 수 있어 뺀다.
fn environment(values: &[(&str, String)]) -> Vec<u16> {
    let ours = |name: &str| name.get(..3).is_some_and(|start| start.eq_ignore_ascii_case("DQ_"));
    let inherited = std::env::vars_os().filter(|(name, _)| !ours(&name.to_string_lossy()));
    let mut all: Vec<(String, Vec<u16>)> = inherited
        .map(|(name, value)| {
            let (name, value) = (name.as_os_str(), value.as_os_str());
            let units = std::os::windows::ffi::OsStrExt::encode_wide(name)
                .chain([u16::from(b'=')])
                .chain(std::os::windows::ffi::OsStrExt::encode_wide(value));
            (name.to_string_lossy().to_uppercase(), units.collect())
        })
        .collect();
    all.extend(values.iter().map(|(name, value)| {
        // 이름은 서버에서도 온다. 줄바꿈이나 NUL로 다른 변수를 끼워 넣지 못하게 한다.
        let value: String = value.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        (name.to_string(), format!("{name}={value}").encode_utf16().collect())
    }));
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all.into_iter().flat_map(|(_, units)| units.into_iter().chain([0])).chain([0]).collect()
}

type Launched<T> = Result<(T, Option<OwnedHandle>), u32>;

/// 프로그램을 콘솔 창 없이 직접 켠다. 표준 출력은 `output`으로, 오류는 로그로 간다. 실패하면 윈도우의 오류 번호다.
fn spawn(command: &Command, values: &[(&str, String)], output: &File, log: Option<&File>) -> Launched<OwnedHandle> {
    let error = |error: io::Error| error.raw_os_error().unwrap_or_default() as u32;
    let nothing = File::options().read(true).write(true).open("NUL").map_err(error)?;
    let (input, output, errors) = (shared(&nothing)?, shared(output)?, shared(log.unwrap_or(&nothing))?);
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW,
        wShowWindow: command.show,
        hStdInput: raw(&input),
        hStdOutput: raw(&output),
        hStdError: raw(&errors),
        ..Default::default()
    };
    let (program, folder) = (wide(&command.program.to_string_lossy()), wide(&command.folder.to_string_lossy()));
    let (mut line, environment) = (wide(&command.line), environment(values));
    let mut info = PROCESS_INFORMATION::default();
    unsafe {
        let made = CreateProcessW(
            program.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
            environment.as_ptr().cast(),
            folder.as_ptr(),
            &startup,
            &mut info,
        );
        if made == 0 {
            return Err(GetLastError());
        }
        let (process, main) = (OwnedHandle::from_raw_handle(info.hProcess), OwnedHandle::from_raw_handle(info.hThread));
        // 움직이기 전에 묶어야 처음 켜는 것부터 함께 끝낼 수 있다.
        let job = gather(&process);
        ResumeThread(raw(&main));
        Ok((process, job))
    }
}

/// 켤 프로그램이 물려받을 핸들.
fn shared(file: &File) -> Result<OwnedHandle, u32> {
    let mut copy = null_mut();
    unsafe {
        let me = GetCurrentProcess();
        if DuplicateHandle(me, raw(file), me, &mut copy, 0, 1, DUPLICATE_SAME_ACCESS) == 0 {
            return Err(GetLastError());
        }
        Ok(OwnedHandle::from_raw_handle(copy))
    }
}

/// 프로세스와 앞으로 그것이 켤 것을 묶는다. 할 수 없으면 멈출 때 그 프로세스만 끝낸다.
fn gather(process: &OwnedHandle) -> Option<OwnedHandle> {
    unsafe {
        let job = CreateJobObjectW(null(), null());
        let job = (!job.is_null()).then(|| OwnedHandle::from_raw_handle(job))?;
        (AssignProcessToJobObject(raw(&job), raw(process)) != 0).then_some(job)
    }
}

/// 탐색기에서 더블클릭한 것처럼 연다.
fn open(owner: &Window, path: &Path) -> Launched<Option<OwnedHandle>> {
    let (file, folder) = target(path);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        hwnd: owner.handle(),
        lpVerb: w!("open"),
        lpFile: file.as_ptr(),
        lpDirectory: folder.as_ref().map_or(null(), |folder| folder.as_ptr()),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if ShellExecuteExW(&mut info) == 0 {
            return Err(GetLastError());
        }
        let process = (!info.hProcess.is_null()).then(|| OwnedHandle::from_raw_handle(info.hProcess));
        let job = process.as_ref().and_then(gather);
        Ok((process, job))
    }
}

// ───── 표준 출력 ─────

/// 표준 출력을 받는 임시 파일. 물려받은 프로그램까지 모두 닫으면 윈도우가 지운다.
struct Output {
    /// 덧붙이기로만 열어서, 여기서 읽는 자리가 매크로가 쓰는 자리를 옮기지 않는다.
    file: File,
    /// 로그로 옮긴 데까지의 크기
    read: u64,
    /// 아직 끝나지 않은 한 줄과 마지막으로 읽은 결과만 남긴다.
    line: Vec<u8>,
    report: Report,
}

impl Output {
    /// 만들 수 있는 첫 폴더에 만든다.
    fn create(folders: &[PathBuf]) -> io::Result<Self> {
        let mut failed = ErrorKind::NotFound.into();
        for folder in folders {
            let path = folder.join(format!("dobongque-{}.out", new_id()));
            let mut options = File::options();
            options.read(true).append(true).create_new(true).custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
            match options.open(path) {
                Ok(file) => return Ok(Self { file, read: 0, line: Vec::new(), report: Report::default() }),
                Err(error) => failed = error,
            }
        }
        Err(failed)
    }

    /// 경계에서 잘린 글자와 JSON은 줄이 끝난 다음 읽는다.
    fn read_line(&mut self) {
        let line = &self.line;
        if line.windows(MARK.len()).any(|part| part == MARK.as_bytes()) {
            let text = decode(line);
            if line.len() > MAX_LINE && text.trim_start().starts_with(MARK) {
                self.report = Self::unreadable();
            } else if let Some(report) = Report::line(&text) {
                self.report = report;
            }
        }
        self.line.clear();
    }

    fn unreadable() -> Report {
        let why = tr!("매크로의 출력을 읽지 못했어요", "Couldn't read the macro's output");
        Report { message: Some(why.into()), stamina: None, done: false }
    }

    /// 새로 나온 부분을 로그로 옮기고 결과 줄을 챙긴다.
    /// 뒤에 남은 프로그램이 계속 적어도 끝나도록, 부른 때까지 나온 것만 읽는다.
    fn pour(&mut self, mut log: Option<&mut File>) -> io::Result<()> {
        let end = self.file.metadata()?.len();
        if self.read >= end {
            return Ok(());
        }
        let mut room = vec![0; CHUNK];
        while self.read < end {
            let want = (end - self.read).min(CHUNK as u64) as usize;
            let count = self.file.seek_read(&mut room[..want], self.read)?;
            if count == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
            let bytes = &room[..count];
            for part in bytes.split_inclusive(|byte| matches!(byte, b'\r' | b'\n')) {
                let ended = matches!(part.last(), Some(b'\r' | b'\n'));
                let take = (part.len() - usize::from(ended)).min(MAX_LINE + 1 - self.line.len());
                self.line.extend_from_slice(&part[..take]);
                if ended {
                    self.read_line();
                }
            }
            if let Some(log) = log.as_deref_mut() {
                // 로그를 적지 못해도 결과는 읽는다.
                let _ = log.write_all(bytes);
            }
            self.read += bytes.len() as u64;
        }
        Ok(())
    }

    /// 남은 것을 옮기고 매크로가 알려 준 결과를 읽는다. 읽지 못하면 `done:false`였을 수 있으므로 체크하지 않게 한다.
    fn report(mut self, log: Option<&mut File>) -> Report {
        if self.pour(log).is_err() {
            return Self::unreadable();
        }
        self.read_line();
        self.report
    }
}

// ───── 로그 ─────

/// 로그를 두는 폴더. 숙제 파일마다 따로다.
pub fn logs(data: &Path) -> PathBuf {
    data.with_file_name("macro-logs")
}

/// 로그나 로그 폴더를 연다. 그 사이 치웠으면 false.
pub fn show(owner: &Window, path: &str) -> bool {
    let what = Path::new(path);
    // .log에 정해 둔 앱이 없는 PC에서는 앱을 고르는 창이 떠서 위젯까지 멈추므로 메모장으로 연다.
    let (program, file) = match what.is_dir() {
        true => (wide(path), None),
        false if what.is_file() => (wide("notepad.exe"), Some(wide(&format!("\"{path}\"")))),
        false => return false,
    };
    let file = file.as_ref().map_or(null(), |file| file.as_ptr());
    unsafe { ShellExecuteW(owner.handle(), w!("open"), program.as_ptr(), file, null(), SW_SHOWNORMAL) as isize > 32 }
}
struct Log {
    path: PathBuf,
    file: File,
}

impl Log {
    /// 오래된 것을 치우고 새 로그를 만든다.
    fn create(folder: &Path, name: &str, now: DateTime) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        prune(folder, now);
        let ((year, month, day), name) = (now.ymd(), file_name(name));
        let stem =
            format!("{year:04}{month:02}{day:02}-{:02}{:02}{:02}-{name}", now.hour(), now.minute(), now.second());
        for number in 1..100 {
            let more = if number > 1 { format!("-{number}") } else { String::new() };
            let path = folder.join(format!("{stem}{more}.log"));
            match File::options().read(true).append(true).create_new(true).open(&path) {
                Ok(file) => return Ok(Self { path, file }),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(ErrorKind::AlreadyExists.into())
    }

    fn line(&mut self, text: &str) {
        // 로그를 적지 못해도 매크로는 돌린다.
        let _ = writeln!(self.file, "== {text}\r");
    }
}

/// 숙제 이름에서 파일 이름에 쓸 수 없는 글자를 바꾸고 길면 자른다.
fn file_name(name: &str) -> String {
    let safe = |c: char| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c };
    let name: String = name.trim().chars().map(safe).take(40).collect();
    let name = name.trim_end_matches(['.', ' ']);
    if name.is_empty() { "macro".into() } else { name.into() }
}

/// 위젯이 만든 로그면 만든 날.
fn made_on(name: &str) -> Option<DateTime> {
    let stamp = name.strip_suffix(".log")?.as_bytes().get(..16)?;
    let shaped = stamp.iter().enumerate().all(|(i, c)| if i == 8 || i == 15 { *c == b'-' } else { c.is_ascii_digit() });
    let number = |from: usize, to: usize| str::from_utf8(&stamp[from..to]).ok()?.parse::<u32>().ok();
    shaped.then(|| DateTime::from_ymd(number(0, 4)? as i32, number(4, 6)?, number(6, 8)?)).flatten()
}

/// 새 로그까지 `KEEP`개만 남긴다. 위젯이 만든 것이 아니면 건드리지 않는다.
fn prune(folder: &Path, now: DateTime) {
    let Ok(files) = fs::read_dir(folder) else { return };
    let mut names: Vec<_> = files
        .filter_map(|file| file.ok()?.file_name().into_string().ok())
        .filter_map(|name| made_on(&name).map(|day| (name, day)))
        .collect();
    names.sort_by(|a, b| b.0.cmp(&a.0));
    let oldest = now.date().plus_days(-KEEP_DAYS);
    for (_, (name, _)) in names.iter().enumerate().filter(|(i, (_, day))| *i >= KEEP - 1 || *day < oldest) {
        // 열려 있으면 다음에 지운다.
        let _ = fs::remove_file(folder.join(name));
    }
}

/// 로그의 글자를 맞추고 끝난 모습을 적는다.
fn finish(path: &Path, end: &End) -> io::Result<()> {
    let mut file = File::options().read(true).append(true).open(path)?;
    let size = file.metadata()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(TAIL)))?;
    let mut bytes = Vec::new();
    (&mut file).take(TAIL).read_to_end(&mut bytes)?;
    let text = decode(&bytes);
    if size <= TAIL && text.as_bytes() != bytes {
        // 메모장에서 글자가 깨지지 않게 한 가지로 맞춘다.
        fs::write(path, &text)?;
    }
    let line = match end {
        End::Code(STOPPED) => tr!("중지함", "Stopped").into(),
        End::Code(code) => trf!("종료 코드: {code}", "Exit code: {code}"),
        _ => tr!("끝나는 때를 알 수 없음", "Its end can't be tracked").into(),
    };
    let gap = if text.is_empty() || text.ends_with('\n') { "" } else { "\r\n" };
    write!(file, "{gap}== {line}\r\n")
}

/// 프로그램마다 UTF-8로도, 콘솔의 코드 페이지로도 적으므로 줄마다 가려 읽는다.
fn decode(bytes: &[u8]) -> String {
    bytes
        .split_inclusive(|byte| *byte == b'\n')
        .map(|line| str::from_utf8(line).map_or_else(|_| from_console(line), Into::into))
        .collect()
}

fn from_console(bytes: &[u8]) -> String {
    // 한 바이트가 두 글자를 넘게 되지는 않는다.
    let mut room = vec![0u16; 2 * bytes.len()];
    let count = unsafe {
        MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), bytes.len() as i32, room.as_mut_ptr(), room.len() as i32)
    };
    String::from_utf16_lossy(&room[..count.max(0) as usize])
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::file::tests::Folder;
    use crate::window::Kind;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;
    use windows_sys::Win32::Globalization::GetOEMCP;
    use windows_sys::Win32::System::JobObjects::{
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JobObjectBasicAccountingInformation, QueryInformationJobObject,
    };

    /// 명령 프롬프트로 이 명령을 하는 바로 가기를 만든다. 실제 매크로처럼 인수는 바로 가기에만 적는다.
    pub fn shortcut(folder: &Path, name: &str, command: &str) -> PathBuf {
        let shell = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        link(folder, name, &shell, &format!("/d /s /c \"{command}\""), folder)
    }

    fn link(folder: &Path, name: &str, target: &Path, arguments: &str, from: &Path) -> PathBuf {
        let path = folder.join(format!("{name}.lnk"));
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(&HSTRING::from(target.as_os_str())).unwrap();
            link.SetArguments(&HSTRING::from(arguments)).unwrap();
            link.SetWorkingDirectory(&HSTRING::from(from.as_os_str())).unwrap();
            link.cast::<IPersistFile>().unwrap().Save(&HSTRING::from(path.as_os_str()), true).unwrap();
        }
        path
    }

    fn folder() -> Folder {
        let (folder, _store) = Folder::new();
        fs::create_dir_all(folder.path()).unwrap();
        folder
    }

    type Ends = Receiver<(End, Report)>;

    fn run(folder: &Folder, path: &Path, values: Vec<(&'static str, String)>) -> Result<(Running, Ends), &'static str> {
        run_as("보스: 3회", folder, path, values)
    }

    fn run_as(
        name: &str,
        folder: &Folder,
        path: &Path,
        values: Vec<(&'static str, String)>,
    ) -> Result<(Running, Ends), &'static str> {
        let owner = Window::new(Kind::Widget, "", None).unwrap();
        let (sender, ends) = channel();
        let what = Start { number: 1, name: name.into(), path: path.to_string_lossy().into(), values };
        let data = folder.path().join("data.json");
        start(&owner, &what, &data, move |end, report| sender.send((end, report)).unwrap())
            .map(|running| (running, ends))
    }

    fn ended(ends: &Ends) -> (End, Report) {
        ends.recv_timeout(Duration::from_secs(20)).unwrap()
    }

    #[test]
    fn 정보를_넘기고_출력과_결과를_받는다() {
        let folder = folder();
        let command = r#"set DQ_&cd&echo DQ_RESULT:{"message":"4 runs","stamina":12}&echo oops 1>&2&exit 3"#;
        let path = shortcut(folder.path(), "보스", command);
        let values = vec![("DQ_TASK_ID", "t1".into()), ("DQ_TASK_NAME", "보스 & calc\nDQ_X=1".into())];
        let (running, ends) = run(&folder, &path, values).unwrap();
        let report = Report { message: Some("4 runs".into()), stamina: Some(12), done: true };
        assert_eq!(ended(&ends), (End::Code(3), report));
        let log = running.log.as_ref().unwrap();
        assert!(
            log.parent() == Some(&folder.path().join("macro-logs"))
                && log.to_string_lossy().ends_with("-보스_ 3회.log")
        );
        let text = fs::read_to_string(log).unwrap();
        let data = format!("DQ_DATA={}", folder.path().join("data.json").display());
        for line in ["DQ_TASK_ID=t1", &data, &folder.path().to_string_lossy(), "oops ", "== 종료 코드: 3"] {
            assert!(text.lines().any(|seen| seen == line), "{line}\n{text}");
        }
        assert!(text.starts_with("== 매크로: 보스: 3회 · ") && !text.contains("\nDQ_X=1"), "{text}");
        if unsafe { GetOEMCP() } == 949 {
            assert!(text.contains("DQ_TASK_NAME=보스 & calc DQ_X=1"), "{text}");
        }
    }

    #[test]
    fn 결과는_표준_출력에서만_읽고_로그에는_모두_남긴다() {
        let folder = folder();
        let command =
            r#"echo DQ_RESULT:{"message":"out","done":false}&echo DQ_RESULT:{"message":"err","stamina":9} 1>&2"#;
        let path = shortcut(folder.path(), "둘", command);
        let (running, ends) = run(&folder, &path, vec![]).unwrap();
        let report = Report { message: Some("out".into()), stamina: None, done: false };
        assert_eq!(ended(&ends), (End::Code(0), report));
        let text = fs::read_to_string(running.log.unwrap()).unwrap();
        assert!(text.contains(r#""message":"out""#) && text.contains(r#""message":"err""#), "{text}");

        // 로그 머리에 적는 이름과 표준 오류에만 있는 것은 결과가 아니다.
        let path = shortcut(folder.path(), "오류만", r#"echo DQ_RESULT:{"done":false} 1>&2"#);
        let name = "이름\nDQ_RESULT:{\"done\":false}\n";
        let (running, ends) = run_as(name, &folder, &path, vec![]).unwrap();
        assert_eq!(ended(&ends), (End::Code(0), Report::default()));
        let text = fs::read_to_string(running.log.unwrap()).unwrap();
        assert_eq!(text.lines().filter(|line| line.starts_with("DQ_RESULT:")).count(), 2, "{text}");
    }

    #[test]
    fn 로그를_만들지_못해도_결과를_읽는다() {
        let folder = folder();
        // 로그 폴더의 자리에 파일이 있다.
        fs::write(folder.path().join("macro-logs"), "").unwrap();
        let path = shortcut(folder.path(), "덜", r#"echo DQ_RESULT:{"stamina":7,"done":false}"#);
        let (running, ends) = run(&folder, &path, vec![]).unwrap();
        assert_eq!(running.log, None);
        assert_eq!(ended(&ends), (End::Code(0), Report { message: None, stamina: Some(7), done: false }));
    }

    #[test]
    fn 출력을_물려받은_프로그램이_남아도_기다리지_않는다() {
        let folder = folder();
        let command = r#"echo DQ_RESULT:{"done":false}&start /b ping -n 60 127.0.0.1&exit 0"#;
        let (running, ends) = run(&folder, &shortcut(folder.path(), "남김", command), vec![]).unwrap();
        let end = ended(&ends);
        assert!(running.stop());
        assert_eq!(end, (End::Code(0), Report { done: false, ..Report::default() }));
    }

    #[test]
    fn 결과_줄이_여러_번에_나뉘어도_마지막_결과만_읽는다() {
        let folder = folder();
        let mut output = Output::create(&[folder.path().into()]).unwrap();
        output.file.write_all(b"DQ_RESULT:{\"done\":true}\r").unwrap();
        output.file.write_all(b"DQ_RES").unwrap();
        output.pour(None).unwrap();
        let message = format!("ULT:{{\"done\":false,\"message\":\"{}\"}}\r", "가".repeat(CHUNK));
        output.file.write_all(message.as_bytes()).unwrap();
        output.file.write_all(b"DQ_RESULT:{broken").unwrap();
        let report = output.report(None);
        assert!(!report.done);
        assert_eq!(report.message, Some("가".repeat(200)));
    }

    #[test]
    fn 출력을_받지_못하면_체크하지_않는다() {
        let folder = folder();
        let missing = folder.path().join("없는 폴더");
        assert!(Output::create(std::slice::from_ref(&missing)).is_err());
        // 앞의 폴더에 만들 수 없으면 다음 폴더에 만든다. 결과 뒤에 출력이 아무리 많아도 놓치지 않는다.
        let mut output = Output::create(&[missing, folder.path().into()]).unwrap();
        output.file.write_all(b"DQ_RESULT:{\"done\":false}\r\n").unwrap();
        output.file.write_all(&b"0123456789abcdef0123456789abcde\n".repeat(TAIL as usize / 32 + 1)).unwrap();
        output.file.write_all(b"DQ_RESULT:{\"sta").unwrap();
        output.pour(None).unwrap();
        // 덜 적은 줄은 다 적은 뒤에 읽는다.
        output.file.write_all(b"mina\":3,\"done\":false}").unwrap();
        assert_eq!(output.report(None), Report { message: None, stamina: Some(3), done: false });
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0, "임시 파일을 남기지 않는다");

        // 읽을 수 없는 파일
        let file = File::options().append(true).create_new(true).open(folder.path().join("쓰기만")).unwrap();
        (&file).write_all(b"DQ_RESULT:{}\n").unwrap();
        let report = Output { file, read: 0, line: Vec::new(), report: Report::default() }.report(None);
        assert!(!report.done && report.message.is_some());
    }

    #[test]
    fn 시작하지_못하면_까닭만_돌려준다() {
        let folder = folder();
        let missing = folder.path().join("없음.lnk");
        assert!(run(&folder, &missing, vec![]).err().unwrap().contains("찾지 못했어요"));
        // 내용이 바로 가기나 프로그램이 아니면 창을 띄우지 않고 까닭만 돌려준다. 빈 로그는 남기지 않는다.
        for name in ["빈 것.lnk", "빈 것.exe"] {
            fs::write(folder.path().join(name), "").unwrap();
            assert!(run(&folder, &folder.path().join(name), vec![]).err().unwrap().contains("실행하지 못했어요"));
        }
        assert_eq!(fs::read_dir(folder.path().join("macro-logs")).unwrap().count(), 0);
    }

    #[test]
    fn 멈추면_함께_켠_것까지_끝낸다() {
        let folder = folder();
        let path = shortcut(folder.path(), "오래", "echo begin&ping -n 60 127.0.0.1");
        let (running, ends) = run(&folder, &path, vec![]).unwrap();
        let active = || unsafe {
            let (mut info, kind) =
                (JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default(), JobObjectBasicAccountingInformation);
            let size = size_of_val(&info) as u32;
            QueryInformationJobObject(
                raw(running.job.as_ref().unwrap()),
                kind,
                (&raw mut info).cast(),
                size,
                null_mut(),
            );
            info.ActiveProcesses
        };
        let wait_for = |test: &dyn Fn() -> bool| {
            (0..200).any(|_| {
                thread::sleep(Duration::from_millis(50));
                test()
            })
        };
        assert!(wait_for(&|| active() >= 2), "ping까지 떴다");
        let seen = || fs::read_to_string(running.log.as_ref().unwrap()).unwrap().contains("begin");
        assert!(wait_for(&seen), "도는 동안에도 로그에 보인다");
        assert!(running.stop());
        assert_eq!(ended(&ends), (End::Code(STOPPED), Report::default()));
        assert!(wait_for(&|| active() == 0) && running.stop(), "이미 끝났으면 멈춘 것이다");
        let text = fs::read_to_string(running.log.as_ref().unwrap()).unwrap();
        assert!(text.contains("begin") && text.ends_with("== 중지함\r\n"), "{text}");
    }

    #[test]
    fn 바로_가기를_읽어_직접_켤지_정한다() {
        let folder = folder();
        let (batch, text) = (folder.path().join("내 것.bat"), folder.path().join("글.txt"));
        fs::write(&batch, "@echo off\r\necho %~1 %OS%\r\nexit 4\r\n").unwrap();
        fs::write(&text, "").unwrap();
        let shell = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        let program = Command::read(&shell).unwrap();
        assert_eq!((program.line, Some(&*program.folder)), (format!("\"{}\"", shell.display()), shell.parent()));
        // 변수는 풀고, 없는 폴더에서는 시작하지 않는다.
        let path = link(folder.path(), "변수", &shell, "/c %OS% %없는변수%", Path::new(r"C:\없는 폴더"));
        let command = Command::read(&path).unwrap();
        // 윈도우가 폴더 이름의 대소문자를 바꿔 적기도 한다.
        assert!(command.line.ends_with("cmd.exe\" /c Windows_NT %없는변수%"), "{}", command.line);
        assert_eq!(Some(&*command.folder), command.program.parent());
        // 배치 파일도 인수의 따옴표까지 그대로 받는다.
        let path = link(folder.path(), "배치", &batch, "\"두 낱말\"", Path::new(""));
        let (running, ends) = run(&folder, &path, vec![]).unwrap();
        assert_eq!(ended(&ends).0, End::Code(4));
        assert!(fs::read_to_string(running.log.unwrap()).unwrap().contains("두 낱말 Windows_NT"));
        // 문서를 여는 것과 관리자 권한은 윈도우에 맡긴다.
        let path = link(folder.path(), "문서", &text, "", folder.path());
        assert!(Command::read(&path).unwrap_err().contains("프로그램을 가리키지"));
        let path = shortcut(folder.path(), "관리자", "exit 0");
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let (file, name) = (link.cast::<IPersistFile>().unwrap(), HSTRING::from(path.as_os_str()));
            file.Load(&name, windows::Win32::System::Com::STGM_READWRITE).unwrap();
            let list = link.cast::<IShellLinkDataList>().unwrap();
            list.SetFlags(list.GetFlags().unwrap() | SLDF_RUNAS_USER.0 as u32).unwrap();
            file.Save(&name, true).unwrap();
        }
        assert!(Command::read(&path).unwrap_err().contains("관리자"));
        // 윈도우에 맡겨도 프로세스를 얻으면 끝을 기다리고 멈출 수 있다.
        let owner = Window::new(Kind::Widget, "", None).unwrap();
        let (process, job) = open(&owner, &shortcut(folder.path(), "맡김", "exit 7")).unwrap();
        assert!(wait(&process.unwrap()) == Some(7) && job.is_some());
    }

    #[test]
    fn 로그는_읽을_수_있게_적고_오래된_것을_치운다() {
        // "가나"를 코드 페이지 949로 적은 줄이 섞여도 나머지 줄은 그대로다.
        let text = decode(b"\xEA\xB0\x80\r\n\xB0\xA1\xB3\xAA\r\nend");
        assert!(text.starts_with("가\r\n") && text.ends_with("\r\nend"));
        assert!(unsafe { GetOEMCP() } != 949 || text == "가\r\n가나\r\nend");
        assert_eq!([r"a:b\c", "  ", "끝. "].map(file_name), ["a_b_c", "macro", "끝"]);
        assert_eq!(file_name(&"가".repeat(90)).chars().count(), 40);

        let folder = folder();
        let now = DateTime::day(2027, 1, 31);
        let add = |name: &str| fs::write(folder.path().join(name), "").unwrap();
        for name in [
            "내 것.log",
            "20260101-000000.txt",
            "20261301-000000-a.log",
            "20270101-000000-a.log",
            "20261231-235959-a.log",
        ] {
            add(name);
        }
        (0..120).for_each(|i| add(&format!("20270130-{i:06}-a.log")));
        let log = Log::create(folder.path(), "새것", now).unwrap();
        let again = Log::create(folder.path(), "새것", now).unwrap();
        assert!(log.path.ends_with("20270131-000000-새것.log") && again.path.ends_with("20270131-000000-새것-2.log"));
        let left = |name: &str| folder.path().join(name).exists();
        assert!(left("내 것.log") && left("20260101-000000.txt") && left("20261301-000000-a.log"));
        assert!(!left("20261231-235959-a.log") && !left("20270101-000000-a.log") && left("20270130-000119-a.log"));
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), KEEP + 3);
    }
}
