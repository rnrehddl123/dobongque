//! 위젯이 서버와 동기화하는 연결. Windows에 들어 있는 WinHTTP를 쓴다.
//!
//! 모든 호출은 응답이 올 때까지 멈추므로 화면과 다른 스레드에서 부른다.

use crate::address::Address;
use crate::json::to_wire;
use crate::model::AppData;
use crate::seal;
use crate::store::write_atomically;
use crate::sync::{PriorSync, SyncRequest, SyncResult, SyncSnapshot};
use crate::templates::Templates;
use crate::version::Version;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::{fmt, fs, io};
use windows_sys::Win32::Networking::WinHttp::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    Unreachable,
    Unauthorized,
    Rejected,
    Throttled,
    LocalStorage,
    /// `SyncClient::cancel`로 멈췄다.
    Cancelled,
}

/// 화면에 그대로 보여 주는 문장을 두 말로 가진다. 다른 스레드에서 만들어도 보일 때의 언어로 적는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    pub message: &'static str,
    english: &'static str,
}

impl Failure {
    pub fn text(&self) -> &'static str {
        tr!(self.message, self.english)
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.text())
    }
}

impl std::error::Error for Failure {}

const fn fail(kind: FailureKind, message: &'static str, english: &'static str) -> Failure {
    Failure { kind, message, english }
}

const BAD_ADDRESS: Failure = fail(FailureKind::Rejected, "서버 주소를 확인하세요.", "Check the server address.");
const BAD_DATA: Failure =
    fail(FailureKind::Rejected, "동기화 데이터 형식을 확인하세요.", "The sync data is in the wrong format.");
const BAD_FILE: Failure = fail(
    FailureKind::Rejected,
    "받은 위젯이 서버의 것과 달라요. 잠시 후 다시 시도하세요.",
    "The downloaded widget doesn't match the server's. Try again later.",
);
const LOGIN_AGAIN: Failure = fail(FailureKind::Unauthorized, "다시 로그인하세요.", "Please sign in again.");
const NOT_MINE: Failure = fail(
    FailureKind::Unauthorized,
    "저장된 로그인은 다른 PC나 사용자의 것이라 쓸 수 없어요. 다시 로그인하세요.",
    "The saved sign-in belongs to another PC or user. Please sign in again.",
);
const EXPOSED: Failure = fail(
    FailureKind::Rejected,
    "이 주소는 암호화되지 않아 비밀번호와 로그인이 노출돼요. https:// 주소로 연결하세요.",
    "This address isn't encrypted, so your password would be exposed. Use an https:// address.",
);
const UNREACHABLE: Failure = fail(
    FailureKind::Unreachable,
    "서버에 연결할 수 없습니다. 나중에 다시 시도하세요.",
    "Couldn't connect to the server. Try again later.",
);
const TOO_LARGE: Failure = fail(
    FailureKind::Rejected,
    "숙제 데이터가 너무 커서 동기화할 수 없어요. 오래된 일정이나 긴 노트를 정리하세요.",
    "Your task data is too large to sync. Try removing old events or long notes.",
);
const CANCELLED: Failure = fail(FailureKind::Cancelled, "동기화를 멈췄습니다.", "Sync was stopped.");

/// 서버 주소와 토큰. 토큰이 있으면 로그인한 것과 같으므로 숙제 파일과 따로 `data.sync.json`에 두고 잠가서 적는다.
#[derive(Clone, Default, PartialEq)]
pub struct SyncSettings {
    pub server_url: Option<String>,
    pub user_id: Option<String>,
    pub token: Option<String>,
}

/// 토큰이 기록에 남지 않게 한다.
impl fmt::Debug for SyncSettings {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let token = self.token.as_ref().map(|_| "●");
        f.debug_struct("SyncSettings")
            .field("server_url", &self.server_url)
            .field("user_id", &self.user_id)
            .field("token", &token)
            .finish()
    }
}

/// `data.sync.json`에 적는 모양.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct SavedSettings {
    server_url: Option<String>,
    user_id: Option<String>,
    sealed_token: Option<String>,
    /// 이전 버전이 잠그지 않고 적어 둔 토큰. 읽기만 한다.
    #[serde(skip_serializing)]
    token: Option<String>,
}

impl SavedSettings {
    fn load(path: &Path) -> Result<Self, Failure> {
        const FAILED: Failure =
            fail(FailureKind::LocalStorage, "동기화 설정을 읽을 수 없습니다.", "Couldn't read the sync settings.");
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| FAILED),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err(FAILED),
        }
    }
}

impl SyncSettings {
    fn path(data_file: &Path) -> PathBuf {
        data_file.with_extension("sync.json")
    }

    pub fn load(data_file: &Path) -> Result<Self, Failure> {
        let saved = SavedSettings::load(&Self::path(data_file))?;
        let token = match &saved.sealed_token {
            Some(sealed) => Some(seal::open(sealed).ok_or(NOT_MINE)?),
            None => saved.token,
        };
        Ok(Self { server_url: saved.server_url, user_id: saved.user_id, token })
    }

    pub fn save(&self, data_file: &Path) -> Result<(), Failure> {
        const FAILED: Failure =
            fail(FailureKind::LocalStorage, "동기화 설정을 저장할 수 없습니다.", "Couldn't save the sync settings.");
        let sealed_token = self.token.as_deref().map(|token| seal::seal(token).ok_or(FAILED)).transpose()?;
        let (server_url, user_id) = (self.server_url.clone(), self.user_id.clone());
        let saved = SavedSettings { server_url, user_id, sealed_token, token: None };
        let text = serde_json::to_string(&saved).expect("메모리에 쓰는 JSON은 실패하지 않는다");
        let path = Self::path(data_file);
        path.parent().map_or(Ok(()), fs::create_dir_all).map_err(|_| FAILED)?;
        write_atomically(&path, text.as_bytes(), || Ok(())).map_err(|_| FAILED)
    }

    /// 이전 버전이 토큰을 잠그지 않고 적어 둔 파일이면 잠가서 다시 쓴다.
    pub fn upgrade(data_file: &Path) -> Result<(), Failure> {
        let saved = SavedSettings::load(&Self::path(data_file))?;
        if saved.token.is_some() { Self::load(data_file)?.save(data_file) } else { Ok(()) }
    }
}

/// 닫으면 진행 중인 요청도 멈춘다.
struct Handle(*mut c_void);

// 세션과 연결은 여러 스레드에서 쓸 수 있다. 요청 핸들은 그 요청을 보낸 스레드만 만진다.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self, Failure> {
        if raw.is_null() { Err(UNREACHABLE) } else { Ok(Self(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Progress {
    Waiting,
    /// 한 단계가 끝났다. 본문을 읽는 단계였으면 읽은 바이트 수.
    Done(usize),
    Failed,
    /// 멈추라고 했다. 그 뒤의 결과는 버린다.
    Stopped,
}

/// 요청 하나. 보낸 스레드는 한 단계씩 시작하고 콜백이 결과를 알릴 때까지 기다린다.
///
/// WinHTTP는 핸들을 닫은 뒤에도 `HANDLE_CLOSING`을 알릴 때까지 이 안의 버퍼를 쓸 수 있다. 그래서 콜백도 하나를 쥐고 있다.
struct Request {
    headers: Vec<u16>,
    body: Vec<u8>,
    /// 본문을 읽는 단계 동안에는 WinHTTP만 만진다.
    part: UnsafeCell<[u8; 16 * 1024]>,
    progress: Mutex<Progress>,
    moved: Condvar,
}

// `part`는 읽는 단계가 끝났다는 알림을 받은 뒤에 보낸 스레드만 본다.
unsafe impl Send for Request {}
unsafe impl Sync for Request {}

/// 콜백으로 들을 알림. 켜는 비트는 알림의 값과 같다.
const HEARD: u32 = WINHTTP_CALLBACK_STATUS_HANDLE_CREATED
    | WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING
    | WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE
    | WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE
    | WINHTTP_CALLBACK_STATUS_READ_COMPLETE
    | WINHTTP_CALLBACK_STATUS_REQUEST_ERROR;

/// WinHTTP가 아무 스레드에서나 부른다. 요청 핸들의 `context`는 콜백이 쥔 `Arc<Request>`다.
unsafe extern "system" fn hear(_: *mut c_void, context: usize, status: u32, _: *mut c_void, length: u32) {
    let request = context as *const Request;
    if request.is_null() {
        return; // 세션이나 연결의 알림이다.
    }
    let progress = match status {
        // 이 핸들의 마지막 알림이다.
        WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING => return drop(unsafe { Arc::from_raw(request) }),
        WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE | WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE => Progress::Done(0),
        WINHTTP_CALLBACK_STATUS_READ_COMPLETE => Progress::Done(length as usize),
        WINHTTP_CALLBACK_STATUS_REQUEST_ERROR => Progress::Failed,
        _ => return,
    };
    unsafe { &*request }.report(progress);
}

impl Request {
    fn new(headers: &str, body: &str) -> Arc<Self> {
        Arc::new(Self {
            headers: wide(headers),
            body: body.into(),
            part: UnsafeCell::new([0; _]),
            progress: Mutex::new(Progress::Waiting),
            moved: Condvar::new(),
        })
    }

    fn report(&self, progress: Progress) {
        let mut now = lock(&self.progress);
        if *now != Progress::Stopped {
            *now = progress;
        }
        self.moved.notify_one();
    }

    fn is_stopped(&self) -> bool {
        *lock(&self.progress) == Progress::Stopped
    }

    /// 한 단계를 시작하고 끝날 때까지 기다린다. 실패했거나 멈추라고 했으면 None.
    fn step(&self, start: impl FnOnce() -> i32) -> Option<usize> {
        self.report(Progress::Waiting);
        if self.is_stopped() || start() == 0 {
            return None;
        }
        let waiting = |now: &mut Progress| *now == Progress::Waiting;
        let now = self.moved.wait_while(lock(&self.progress), waiting).unwrap_or_else(PoisonError::into_inner);
        if let Progress::Done(size) = *now { Some(size) } else { None }
    }

    /// 상태 코드와 본문. 실패한 이유는 연결할 수 없다는 것 하나로 알린다.
    fn exchange(&self, handle: *mut c_void, context: usize) -> Option<(u32, Vec<u8>)> {
        const MAX_REPLY: usize = 32 * 1024 * 1024;
        let headers = if self.headers.len() > 1 { self.headers.as_ptr() } else { null() };
        let (body, size) = (self.body.as_ptr().cast(), self.body.len() as u32);
        self.step(|| unsafe { WinHttpSendRequest(handle, headers, u32::MAX, body, size, size, context) })?;
        self.step(|| unsafe { WinHttpReceiveResponse(handle, null_mut()) })?;

        let (mut status, mut length) = (0u32, size_of::<u32>() as u32);
        let code = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        let found = unsafe {
            WinHttpQueryHeaders(handle, code, null(), (&raw mut status).cast(), &mut length, null_mut()) != 0
        };
        let mut reply = Vec::new();
        while found && reply.len() <= MAX_REPLY {
            let part = self.part.get();
            let room = size_of_val(&self.part) as u32;
            let read = self.step(|| unsafe { WinHttpReadData(handle, part.cast(), room, null_mut()) })?;
            if read == 0 {
                return Some((status, reply));
            }
            reply.extend_from_slice(unsafe { &*part }.get(..read)?);
        }
        None
    }
}

/// 다른 스레드에서 멈출 수 있는 지금의 요청.
#[derive(Default)]
struct Pending {
    request: Option<Arc<Request>>,
    /// 보내는 요청이 없을 때 멈추라고 했다. 다음 요청을 보내지 않는다.
    stopped: bool,
}

struct Server {
    address: Address,
    _session: Handle,
    connection: Handle,
    /// 한 번에 요청 하나만 보낸다.
    busy: Mutex<()>,
    pending: Mutex<Pending>,
}

impl Server {
    fn open(url: &str) -> Result<Self, Failure> {
        let mut address = Address::parse(url).ok_or(BAD_ADDRESS)?;
        if address.has_user || address.path.contains(['?', '#']) || !address.path.is_ascii() {
            return Err(BAD_ADDRESS);
        }
        address.path = address.path.trim_end_matches('/').to_owned();
        unsafe {
            let session = Handle::new(WinHttpOpen(
                windows_sys::w!("HomeworkWidget"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                WINHTTP_FLAG_ASYNC,
            ))?;
            // 연결과 요청이 이 콜백을 물려받는다. 처음 다는 것이라 이전 콜백이 없어야 성공이다.
            if WinHttpSetStatusCallback(session.0, Some(hear), HEARD, 0).is_some() {
                return Err(UNREACHABLE);
            }
            // 서버는 변경이 없으면 25초까지 답하지 않는다.
            WinHttpSetTimeouts(session.0, 10_000, 10_000, 20_000, 40_000);
            // 휴대폰 화면과 같은 응답이라 크다. 압축을 풀지 못하는 Windows에서는 그대로 받는다.
            set_option(session.0, WINHTTP_OPTION_DECOMPRESSION, WINHTTP_DECOMPRESSION_FLAG_GZIP);
            let connection = Handle::new(WinHttpConnect(session.0, wide(&address.host).as_ptr(), address.port, 0))?;
            Ok(Self { address, _session: session, connection, busy: Mutex::default(), pending: Mutex::default() })
        }
    }

    /// 핸들은 보낸 스레드가 닫는다. 다른 스레드에서 닫으면 그 스레드가 닫힌 핸들을 쓸 수 있다.
    fn cancel(&self) {
        let mut pending = lock(&self.pending);
        match &pending.request {
            Some(request) => request.report(Progress::Stopped),
            None => pending.stopped = true,
        }
    }

    /// 상태 코드와 본문. 주소를 옮기라는 응답을 따라가면 토큰이 다른 곳으로 갈 수 있어 따르지 않는다.
    fn send(&self, verb: &str, path: &str, token: Option<&str>, body: Option<&str>) -> Result<(u32, Vec<u8>), Failure> {
        let _one = lock(&self.busy);
        // 이름으로 적은 주소는 연결된 망에 따라 다른 곳을 가리킬 수 있어 보낼 때마다 본다.
        if !self.address.is_safe().map_err(|_| UNREACHABLE)? {
            return Err(EXPOSED);
        }
        let mut headers = String::new();
        if body.is_some() {
            headers += "Content-Type: application/json\r\n";
        }
        if let Some(token) = token {
            headers += &format!("Authorization: Bearer {token}\r\n");
        }
        let request = Request::new(&headers, body.unwrap_or_default());
        let (handle, context) = unsafe {
            let handle = Handle::new(WinHttpOpenRequest(
                self.connection.0,
                wide(verb).as_ptr(),
                wide(&format!("{}/{path}", self.address.path)).as_ptr(),
                null(),
                null(),
                null(),
                if self.address.https { WINHTTP_FLAG_SECURE } else { 0 },
            ))?;
            let off = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
            set_option(handle.0, WINHTTP_OPTION_DISABLE_FEATURE, off);
            // 콜백의 몫. 핸들을 닫은 뒤 마지막 알림에서 놓는다.
            let context = Arc::into_raw(request.clone());
            if !set_option(handle.0, WINHTTP_OPTION_CONTEXT_VALUE, context as usize) {
                drop(Arc::from_raw(context));
                return Err(UNREACHABLE);
            }
            (handle, context as usize)
        };
        {
            let mut pending = lock(&self.pending);
            if std::mem::take(&mut pending.stopped) {
                return Err(CANCELLED);
            }
            pending.request = Some(request.clone());
        }
        let result = request.exchange(handle.0, context);
        lock(&self.pending).request = None;
        if request.is_stopped() { Err(CANCELLED) } else { result.ok_or(UNREACHABLE) }
    }
}

unsafe fn set_option<T>(handle: *mut c_void, option: u32, value: T) -> bool {
    unsafe { WinHttpSetOption(handle, option, (&raw const value).cast(), size_of::<T>() as u32) != 0 }
}

fn read<T: DeserializeOwned>((status, body): (u32, Vec<u8>)) -> Result<T, Failure> {
    match status {
        200..=299 => serde_json::from_slice(&body).map_err(|_| BAD_DATA),
        401 | 403 => Err(fail(
            FailureKind::Unauthorized,
            "인증에 실패했습니다. 다시 로그인하세요.",
            "Authentication failed. Please sign in again.",
        )),
        413 => Err(TOO_LARGE),
        429 => Err(fail(
            FailureKind::Throttled,
            "시도가 너무 잦습니다. 잠시 후 다시 시도하세요.",
            "Too many attempts. Try again in a moment.",
        )),
        500.. => Err(fail(
            FailureKind::Unreachable,
            "서버를 일시적으로 사용할 수 없습니다.",
            "The server is temporarily unavailable.",
        )),
        _ => Err(fail(
            FailureKind::Rejected,
            "서버가 요청을 거부했습니다. 주소와 데이터를 확인하세요.",
            "The server rejected the request. Check the address and data.",
        )),
    }
}

/// 이 기기만의 토큰을 받는다. 계정이 없던 이전 서버에는 비밀번호만 보내야 하므로 아이디를 비워 둔다.
pub fn login(url: &str, id: &str, password: &str) -> Result<String, Failure> {
    #[derive(Serialize)]
    struct Request<'a> {
        #[serde(skip_serializing_if = "str::is_empty")]
        id: &'a str,
        password: &'a str,
    }
    #[derive(Deserialize)]
    struct Answer {
        token: String,
    }
    let body = to_wire(&Request { id, password });
    let reply = Server::open(url)?.send("POST", "api/login?token=true", None, Some(&body))?;
    if reply.0 == 401 {
        return Err(fail(FailureKind::Unauthorized, "아이디나 비밀번호가 맞지 않아요.", "Wrong username or password."));
    }
    let token = read::<Answer>(reply)?.token;
    if is_token(&token) { Ok(token) } else { Err(BAD_DATA) }
}

/// 주소에 그대로 붙일 수 있는 버전.
fn is_version(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_token(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic())
}

/// 정해 둔 파일을 인터넷에서 받는다. 내용이 `sha256`과 다르면 버린다. `folder`는 https 주소다.
pub fn download(folder: &str, file: &str, sha256: &str) -> Result<Vec<u8>, Failure> {
    const WRONG: Failure = fail(
        FailureKind::Rejected,
        "받은 파일이 원래 것과 달라요. 잠시 후 다시 시도하세요.",
        "The downloaded file isn't the expected one. Try again later.",
    );
    let (status, bytes) = Server::open(folder)?.send("GET", file, None, None)?;
    if status != 200 {
        return Err(UNREACHABLE);
    }
    if hex(&bytes) == sha256 { Ok(bytes) } else { Err(WRONG) }
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

pub struct SyncClient {
    server: Server,
    token: String,
}

impl SyncClient {
    pub fn new(url: &str, token: &str) -> Result<Self, Failure> {
        if !is_token(token) {
            return Err(LOGIN_AGAIN);
        }
        Ok(Self { server: Server::open(url)?, token: token.to_owned() })
    }

    /// 다른 스레드에서 기다리는 요청을 바로 끝낸다. 그 요청은 `Cancelled`로 돌아온다.
    /// 보내는 요청이 없으면 다음 요청이 `Cancelled`가 되므로 언제 불러도 빠뜨리지 않는다.
    pub fn cancel(&self) {
        self.server.cancel();
    }

    /// 아직 보내지 않은 요청을 멈추라고 했던 것을 거둔다. 새 일을 시작할 때 부른다.
    pub fn resume(&self) {
        lock(&self.server.pending).stopped = false;
    }

    /// 로컬의 게임을 보내고 합친 결과를 받는다. 그 사이 새 편집이 있었다면 `sync::rebase`로 결과 위에 얹는다.
    pub fn sync(&self, local: &AppData) -> Result<SyncResult, Failure> {
        self.sync_with(local, None, None)
    }

    /// `sync`와 같고, 답을 받지 못했을 때 서버가 저장했는지 나중에 알아볼 수 있게 이 요청의 식별자를 붙인다.
    /// 직전 요청의 답을 받지 못했으면 그때의 식별자와 보낸 게임을 `prior`에 넣는다. 둘 다 이전 서버는 무시한다.
    pub fn sync_with(
        &self,
        local: &AppData,
        request_id: Option<String>,
        prior: Option<PriorSync>,
    ) -> Result<SyncResult, Failure> {
        let request = SyncRequest { basis: local.sync_base.clone(), games: local.games.clone(), request_id, prior };
        let reply = self.server.send("POST", "api/sync", Some(&self.token), Some(&to_wire(&request)))?;
        SyncResult::new(local, read::<SyncSnapshot>(reply)?).map_err(|_| BAD_DATA)
    }

    /// 이 토큰이 속한 계정에 지금 있는 것. `server_id`는 계정마다 다르고 바뀌지 않으며 `SyncCheckpoint::server_id`와 같다.
    pub fn snapshot(&self) -> Result<SyncSnapshot, Failure> {
        let snapshot = read::<SyncSnapshot>(self.server.send("GET", "api/sync", Some(&self.token), None)?)?;
        if snapshot.server_id.trim().is_empty() { Err(BAD_DATA) } else { Ok(snapshot) }
    }

    /// 서버가 `revision`보다 새로워지거나 템플릿이 `templates`와 달라질 때까지 기다린다. 변경 없이 시간이 다 되면 false.
    /// 템플릿의 버전을 모르면 비워 둔다.
    pub fn wait_for_change(&self, revision: i64, templates: &str) -> Result<bool, Failure> {
        let mut path = format!("api/sync?wait={revision}");
        if is_version(templates) {
            path += &format!("&templates={templates}");
        }
        let reply = self.server.send("GET", &path, Some(&self.token), None)?;
        if reply.0 == 204 {
            return Ok(false);
        }
        let now = read::<SyncSnapshot>(reply)?;
        Ok(now.revision != revision || now.templates.is_some_and(|version| version != templates))
    }

    /// 서버에 있는 템플릿. `version`은 이것을 알려 준 스냅샷의 값이다.
    pub fn templates(&self, version: &str) -> Result<Templates, Failure> {
        let games = read(self.server.send("GET", "api/presets", Some(&self.token), None)?)?;
        let templates = Templates { version: version.into(), games };
        templates.check().map_err(|_| BAD_DATA).map(|()| templates)
    }

    /// 서버에 올려 둔 위젯의 버전. 올려 둔 것이 없거나 이 기능이 없던 서버면 `Rejected`다.
    pub fn widget(&self) -> Result<Version, Failure> {
        #[derive(Deserialize)]
        struct Answer {
            version: String,
        }
        let answer = read::<Answer>(self.server.send("GET", "api/widget", Some(&self.token), None)?)?;
        Version::parse(&answer.version).ok_or(BAD_DATA)
    }

    /// 서버에 올려 둔 위젯의 실행 파일. 끝에 붙은 서버 주소를 뺀 나머지가 올려 둔 것과 같은지 확인한다.
    pub fn download_widget(&self) -> Result<Vec<u8>, Failure> {
        #[derive(Deserialize)]
        struct Answer {
            size: usize,
            sha256: String,
        }
        let answer = read::<Answer>(self.server.send("GET", "api/widget", Some(&self.token), None)?)?;
        let (status, program) = self.server.send("GET", "api/widget/download", Some(&self.token), None)?;
        if status != 200 {
            return read((status, program));
        }
        let hash = program.get(..answer.size).map(hex).ok_or(BAD_FILE)?;
        if hash == answer.sha256 { Ok(program) } else { Err(BAD_FILE) }
    }

    /// 아무 API나 부른다. `path`는 `/api/`로 시작한다. 상태 코드와 본문을 그대로 돌려준다.
    pub fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<(u32, Vec<u8>), Failure> {
        self.server.send(method, path.trim_start_matches('/'), Some(&self.token), body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::new_id;
    use crate::model::{Game, Task};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn 잘못된_주소와_토큰을_거부한다() {
        for url in ["", "example", "ftp://a", "http://u:p@a", "http://a/?x=1", "http://a/#x"] {
            assert_eq!(SyncClient::new(url, "token").err(), Some(BAD_ADDRESS), "{url}");
        }
        for token in ["", " ", "a b", "a\r\nX: y"] {
            assert_eq!(SyncClient::new("http://a", token).err(), Some(LOGIN_AGAIN));
        }
        // 요청 사이에 멈추라고 하면 다음 요청 하나만 멈춘다.
        let client = SyncClient::new("http://127.0.0.1:1", "token").unwrap();
        client.cancel();
        let failure = |client: &SyncClient| client.wait_for_change(0, "").unwrap_err().kind;
        assert_eq!(failure(&client), FailureKind::Cancelled);
        client.cancel();
        client.resume();
        assert_eq!(failure(&client), FailureKind::Unreachable);
        // 비밀번호도 토큰도 암호화되지 않은 채 인터넷으로 보내지 않는다.
        assert_eq!(login("http://8.8.8.8", "a", "b"), Err(EXPOSED));
        assert_eq!(SyncClient::new("http://8.8.8.8", "token").unwrap().wait_for_change(0, ""), Err(EXPOSED));
    }

    /// 요청 하나를 끝까지 읽고 연결을 돌려준다.
    fn accept(listener: &TcpListener, body: usize) -> TcpStream {
        let mut stream = listener.accept().unwrap().0;
        let (mut request, mut part) = (Vec::new(), [0; 4096]);
        while request.windows(4).position(|end| end == b"\r\n\r\n").is_none_or(|end| request.len() < end + 4 + body) {
            let read = stream.read(&mut part).unwrap();
            assert!(read > 0);
            request.extend_from_slice(&part[..read]);
        }
        stream
    }

    #[test]
    fn 기다리는_요청을_다른_스레드에서_멈춘다() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = SyncClient::new(&format!("http://{}", listener.local_addr().unwrap()), "token").unwrap();
        for _ in 0..20 {
            thread::scope(|scope| {
                let waiting = scope.spawn(|| client.wait_for_change(0, ""));
                let mut stream = accept(&listener, 0);
                let request = Arc::downgrade(lock(&client.server.pending).request.as_ref().unwrap());
                client.cancel();
                assert_eq!(waiting.join().unwrap(), Err(CANCELLED));
                // 멈추면 연결도 끊겨 서버가 기다리지 않고, 콜백이 쥔 버퍼도 풀린다.
                stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                assert!(!matches!(stream.read(&mut [0]), Ok(1..)));
                let begun = Instant::now();
                while request.strong_count() > 0 {
                    assert!(begun.elapsed() < Duration::from_secs(10));
                    thread::yield_now();
                }
            });
        }
        // 멈춘 뒤에도 같은 연결로 새 요청을 보낸다. 큰 본문도 나뉘어 온 대로 이어 붙인다.
        let (sent, reply) = ("보낼 글자".repeat(9_000), "받은 글자".repeat(20_000));
        thread::scope(|scope| {
            scope.spawn(|| {
                let mut stream = accept(&listener, sent.len());
                write!(stream, "HTTP/1.1 201 X\r\nContent-Length: {}\r\n\r\n", reply.len()).unwrap();
                for part in reply.as_bytes().chunks(50_000) {
                    stream.write_all(part).unwrap();
                }
            });
            assert_eq!(client.call("POST", "/api/x", Some(&sent)), Ok((201, reply.clone().into_bytes())));
        });
    }

    #[test]
    fn 요청의_식별자를_보내고_너무_크면_까닭을_알린다() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = SyncClient::new(&format!("http://{}", listener.local_addr().unwrap()), "token").unwrap();
        let task = Task { id: "t".into(), name: "숙제".into(), ..Task::default() };
        let game = Game { id: "g".into(), name: "게임".into(), tasks: vec![task], ..Game::default() };
        let local = AppData { games: vec![game], ..AppData::default() };
        let send = |status: &str, reply: &str, sync: &dyn Fn() -> Result<SyncResult, Failure>| {
            thread::scope(|scope| {
                let server = scope.spawn(|| {
                    let mut stream = listener.accept().unwrap().0;
                    let (mut request, mut part) = (Vec::new(), [0; 4096]);
                    let body = loop {
                        let read = stream.read(&mut part).unwrap();
                        assert!(read > 0);
                        request.extend_from_slice(&part[..read]);
                        let end = request.windows(4).position(|end| end == b"\r\n\r\n").map(|end| end + 4);
                        // 본문이 모두 왔으면 온전한 JSON이다.
                        if let Some(body) =
                            end.and_then(|end| serde_json::from_slice::<SyncRequest>(&request[end..]).ok())
                        {
                            break body;
                        }
                    };
                    write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{reply}", reply.len()).unwrap();
                    body
                });
                (sync(), server.join().unwrap())
            })
        };
        let empty = r#"{"serverId":"s","revision":1,"games":[]}"#;
        let (result, request) = send("200 OK", empty, &|| client.sync(&local));
        assert!(result.is_ok() && request.games == local.games);
        assert!(request.request_id.is_none() && request.prior.is_none());

        let prior = PriorSync { request_id: "1".into(), games: local.games.clone() };
        let sync = || client.sync_with(&local, Some("2".into()), Some(prior.clone()));
        let (result, request) = send("200 OK", empty, &sync);
        assert!(result.is_ok() && request.request_id.as_deref() == Some("2") && request.prior.as_ref() == Some(&prior));

        let (result, _) = send("413 Payload Too Large", "", &sync);
        let failure = result.unwrap_err();
        assert!(failure == TOO_LARGE && failure.kind == FailureKind::Rejected);
        assert!(failure.text().starts_with("숙제 데이터가 너무 커서 동기화할 수 없어요."), "{failure}");
    }

    #[test]
    fn 접속_정보를_숙제_파일과_따로_둔다() {
        let folder = std::env::temp_dir().join(format!("homework-client-{}", new_id()));
        let data = folder.join("data.json");
        assert_eq!(SyncSettings::load(&data), Ok(SyncSettings::default()));
        let settings = SyncSettings {
            server_url: Some("http://192.168.0.2:8080".into()),
            user_id: Some("me".into()),
            token: Some("t".into()),
        };
        settings.save(&data).unwrap();
        assert_eq!(SyncSettings::load(&data), Ok(settings));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        // 이전 버전의 파일에는 아이디가 없다.
        fs::write(folder.join("data.sync.json"), r#"{"ServerUrl":"http://a","Token":"t"}"#).unwrap();
        assert_eq!(SyncSettings::load(&data).unwrap().user_id, None);
        fs::write(folder.join("data.sync.json"), "{").unwrap();
        assert_eq!(SyncSettings::load(&data).unwrap_err().kind, FailureKind::LocalStorage);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn 토큰은_잠가서_적는다() {
        let folder = std::env::temp_dir().join(format!("homework-client-{}", new_id()));
        let (data, file) = (folder.join("data.json"), folder.join("data.sync.json"));
        SyncSettings::upgrade(&data).unwrap();
        assert!(!file.exists());
        let settings = SyncSettings { token: Some("비밀token".into()), ..SyncSettings::default() };
        settings.save(&data).unwrap();
        let saved = fs::read_to_string(&file).unwrap();
        assert!(!saved.contains("token") && !format!("{settings:?}").contains("비밀"), "{saved}");
        // 이미 잠근 파일은 다시 쓰지 않는다. 잠글 때마다 글자가 달라지므로 썼으면 알 수 있다.
        SyncSettings::upgrade(&data).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), saved);

        // 이전 버전이 그대로 적어 둔 것은 읽어서 잠근다.
        fs::write(&file, r#"{"ServerUrl":"http://a","UserId":"me","Token":"비밀token"}"#).unwrap();
        let old = SyncSettings::load(&data).unwrap();
        assert_eq!((old.user_id.as_deref(), old.token.as_deref()), (Some("me"), Some("비밀token")));
        SyncSettings::upgrade(&data).unwrap();
        assert!(!fs::read_to_string(&file).unwrap().contains("비밀") && SyncSettings::load(&data).unwrap() == old);

        // 다른 PC에서 가져온 파일이면 다시 로그인하게 한다.
        fs::write(&file, r#"{"ServerUrl":"http://a","SealedToken":"00ff"}"#).unwrap();
        assert_eq!(SyncSettings::load(&data), Err(NOT_MINE));
        SyncSettings::default().save(&data).unwrap();
        assert_eq!(SyncSettings::load(&data), Ok(SyncSettings::default()));
        fs::remove_dir_all(folder).unwrap();
    }
}
