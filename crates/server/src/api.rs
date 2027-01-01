//! HTTP 요청을 나누어 처리한다.

use crate::accounts::{Account, Accounts};
use crate::collect::Collector;
use crate::feeds::Feeds;
use crate::fields::{self, Fields};
use crate::files::Files;
use crate::guide::GUIDE;
use crate::home::{Database, Home, Homes};
use crate::notify::{self, Notifier};
use crate::release::{self, Release};
use crate::sessions::{COOKIE_AGE, Sessions, Visitor};
use crate::shelf::Shelf;
use crate::state::{Korean, Outcome, state};
use crate::vault::Vault;
use crate::worker::Worker;
use crate::{Broken, blocking};
use dobongque_core::address::is_private;
use dobongque_core::codes::RedeemCode;
use dobongque_core::icon;
use dobongque_core::ids::new_id;
use dobongque_core::json::{Json, to_wire};
use dobongque_core::ops::{GameOptions, TaskOptions};
use dobongque_core::origin;
use dobongque_core::presets::GamePreset;
use dobongque_core::removed::Removed;
use dobongque_core::sync::SyncRequest;
use dobongque_core::templates::Templates;
use dobongque_core::{AppData, DateTime, Homework, Invalid, TaskKind, import};
use flate2::{Compression, write::GzEncoder};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body, Bytes, Incoming};
use hyper::header::{
    ACCEPT_ENCODING, AUTHORIZATION, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_ENCODING, CONTENT_SECURITY_POLICY,
    CONTENT_TYPE, COOKIE, HOST, HeaderMap, HeaderValue, IF_MATCH, ORIGIN, RETRY_AFTER, SET_COOKIE, VARY,
};
use hyper::http::request::Parts;
use hyper::{Method, Request, Response, StatusCode, Uri};
use serde::Serialize;
use std::borrow::Cow;
use std::collections::HashSet;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Semaphore, watch};

const MAX_BODY: usize = 4 * 1024 * 1024;
/// 위젯은 숙제 전체를 세 벌까지 보낸다: 기준점, 지금 것, 답을 받지 못한 직전 것.
const MAX_SYNC_BODY: usize = 16 * 1024 * 1024;
/// 아직 누구인지 모르는 요청의 본문
const MAX_LOGIN_BODY: usize = 16 * 1024;
/// 템플릿은 고쳤지만 숙제에 옮기지 못한 계정의 수. 모두 옮겼으면 붙이지 않는다.
const FAILED_ACCOUNTS: &str = "x-dobongque-failed-accounts";
const NO_ICON: &str = "아이콘을 올린 게임이 아닙니다.";
const BODY_TIME: Duration = Duration::from_secs(30);
/// 화면은 이 서버의 파일과 API만 쓴다. 다른 스크립트가 끼어들어도 돌거나 밖으로 보내지 못한다.
const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; \
     manifest-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

pub type Reply = Response<Full<Bytes>>;

/// 응답 본문의 `{"error":"…"}`에 들어가는 한국어 문장.
#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub message: Cow<'static, str>,
    /// 다시 시도해도 되는 때까지의 초
    pub retry_after: Option<u32>,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<Cow<'static, str>>) -> Self {
        Self { status, message: message.into(), retry_after: None }
    }

    pub fn bad(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    fn into_reply(self) -> Reply {
        let mut response = json(self.status, to_wire(&serde_json::json!({ "error": self.message })), false);
        if let Some(seconds) = self.retry_after {
            response.headers_mut().insert(RETRY_AFTER, seconds.into());
        }
        response
    }
}

impl From<Invalid> for ApiError {
    fn from(e: Invalid) -> Self {
        Self::bad(e.0)
    }
}

impl From<Broken> for ApiError {
    fn from(e: Broken) -> Self {
        eprintln!("요청 처리 실패: {e}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "서버에서 요청을 처리할 수 없습니다.")
    }
}

type Result<T, E = ApiError> = std::result::Result<T, E>;

pub fn reply(status: StatusCode, kind: &'static str, body: impl Into<Bytes>) -> Reply {
    let mut response = Response::new(Full::new(body.into()));
    *response.status_mut() = status;
    response.headers_mut().insert(CONTENT_TYPE, HeaderValue::from_static(kind));
    response
}

fn empty() -> Reply {
    let mut response = Response::new(Full::default());
    *response.status_mut() = StatusCode::NO_CONTENT;
    response
}

pub fn compress(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::with_capacity(bytes.len() / 4), Compression::new(5));
    encoder.write_all(bytes).and_then(|()| encoder.finish()).expect("메모리에 쓰는 압축은 실패하지 않는다")
}

/// 숙제 전체를 담은 응답은 수십 KB라서, 휴대폰이 받을 수 있으면 압축해 보낸다.
fn json(status: StatusCode, text: String, gzip: bool) -> Reply {
    const KIND: &str = "application/json; charset=utf-8";
    if !gzip || text.len() < 1024 {
        return reply(status, KIND, text);
    }
    let mut response = reply(status, KIND, compress(text.as_bytes()));
    response.headers_mut().insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    response.headers_mut().insert(VARY, HeaderValue::from_static("Accept-Encoding"));
    response
}

fn accepts_gzip(headers: &HeaderMap) -> bool {
    let values = headers.get_all(ACCEPT_ENCODING).iter().filter_map(|v| v.to_str().ok());
    values.flat_map(|v| v.split(',')).any(|item| {
        let (name, quality) = item.split_once(';').unwrap_or((item, ""));
        name.trim().eq_ignore_ascii_case("gzip") && !matches!(quality.trim(), "q=0" | "q=0.0" | "q=0.00" | "q=0.000")
    })
}

/// 믿는 프록시를 거쳤다면 프록시가 알려 준 실제 주소와 암호화 여부.
#[derive(Clone, Copy)]
struct Client {
    address: IpAddr,
    https: bool,
}

/// 환경 변수로 정하는 것.
pub struct Options {
    pub proxy: Option<IpAddr>,
    /// 웹에서 누구나 계정을 만들 수 있는지
    pub signup: bool,
    /// 계정마다 정한 곳으로 알림을 보내는지
    pub notify: bool,
    /// 내려받을 위젯을 둔 폴더
    pub widgets: Option<PathBuf>,
}

pub struct App {
    accounts: Arc<Accounts>,
    sessions: Arc<Sessions>,
    homes: Arc<Homes>,
    files: Files,
    shelf: Arc<Shelf>,
    collector: Arc<Collector>,
    options: Options,
    feeds: Arc<Feeds>,
    notifier: Arc<Notifier>,
    /// 비밀번호를 계산하는 차례
    hashing: Arc<Semaphore>,
    /// 시험 알림을 보내는 차례. 답이 늦은 곳이 저장과 동기화가 쓸 스레드를 차지하지 않게 한다.
    sending: Arc<Semaphore>,
    /// 서버가 꺼지는 중인지
    stopping: watch::Sender<bool>,
}

pub async fn handle(app: &Arc<App>, peer: IpAddr, request: Request<Incoming>) -> Reply {
    let client = app.client(peer, request.headers());
    let api = request.uri().path().strip_prefix("/api").is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    let mut response = if !client.https && !is_private(client.address) {
        // 인터넷에서 암호화하지 않은 HTTP로 들어오면 비밀번호를 입력하기 전에 로그인 화면부터 막는다.
        let message = "암호화되지 않은 연결입니다. https:// 주소로 접속하세요.";
        match api {
            true => ApiError::new(StatusCode::FORBIDDEN, message).into_reply(),
            false => reply(StatusCode::FORBIDDEN, "text/plain; charset=utf-8", message),
        }
    } else if api {
        app.api(client, request).await.unwrap_or_else(ApiError::into_reply)
    } else {
        app.page(&request)
    };
    let headers = response.headers_mut();
    if api {
        headers.entry(CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    }
    headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static(POLICY));
    headers.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert("permissions-policy", HeaderValue::from_static("camera=(), microphone=(), geolocation=()"));
    if client.https {
        headers.insert("strict-transport-security", HeaderValue::from_static("max-age=31536000"));
    }
    response
}

impl App {
    pub fn new(vault: Arc<Vault>, accounts: Arc<Accounts>, options: Options) -> Result<Self, Broken> {
        let shelf = Arc::new(Shelf::open(vault.clone())?);
        let homes = Arc::new(Homes::new(vault.clone(), shelf.clone()));
        let notifier = Notifier::new(vault.clone(), accounts.clone(), homes.clone(), shelf.clone(), options.notify);
        Ok(Self {
            sessions: Arc::new(Sessions::open(vault.clone(), accounts.clone())?),
            collector: Arc::new(Collector::open(&vault, shelf.clone())?),
            feeds: Arc::new(Feeds::open(vault, accounts.clone())?),
            notifier: Arc::new(notifier),
            accounts,
            shelf,
            homes,
            files: Files::new(),
            options: Options { proxy: options.proxy.map(|ip| ip.to_canonical()), ..options },
            hashing: Arc::new(Semaphore::new(1)),
            sending: Arc::new(Semaphore::new(1)),
            stopping: watch::Sender::new(false),
        })
    }

    /// 리딤코드를 모으는 스레드와 알림을 보내는 스레드를 시작한다. 모을 곳이 없거나 꺼 둔 것은 빠진다.
    pub fn start_workers(&self) -> Vec<Worker> {
        [self.collector.clone().start(), self.notifier.clone().start()].into_iter().flatten().collect()
    }

    /// 꺼지기 시작했다고 알린다. 바뀌기를 기다리던 요청은 곧바로 답한다.
    pub fn stop(&self) {
        self.stopping.send_replace(true);
    }

    pub fn stopping(&self) -> watch::Receiver<bool> {
        self.stopping.subscribe()
    }

    /// 바로 앞 한 단계만 믿으므로 여러 값이 있으면 마지막 값을 쓴다.
    fn client(&self, peer: IpAddr, headers: &HeaderMap) -> Client {
        let mut client = Client { address: peer.to_canonical(), https: false };
        if self.options.proxy == Some(client.address) {
            let last =
                |name| headers.get_all(name).iter().next_back()?.to_str().ok()?.rsplit(',').next().map(str::trim);
            let parse = |text: &str| {
                let text = text.trim_matches(['[', ']']);
                text.parse().ok().or_else(|| Some(text.parse::<SocketAddr>().ok()?.ip()))
            };
            let (address, scheme) = (last("x-forwarded-for"), last("x-forwarded-proto"));
            // 둘 다 없으면 프록시와 같은 주소에서 바로 온 요청이다. 하나라도 있으면 프록시를 거친 것이므로,
            // 실제 주소를 모를 때 프록시의 사설망 주소로 봐주지 않는다.
            if address.is_some() || scheme.is_some() {
                let unknown = IpAddr::from(Ipv4Addr::UNSPECIFIED);
                client.address = address.and_then(parse).map_or(unknown, |ip: IpAddr| ip.to_canonical());
                client.https = scheme.is_some_and(|scheme| scheme.eq_ignore_ascii_case("https"));
            }
        }
        client
    }

    fn page(&self, request: &Request<Incoming>) -> Reply {
        let path = request.uri().path().trim_start_matches('/');
        match (request.method(), path) {
            (&Method::GET | &Method::HEAD, "health") => json(StatusCode::OK, r#"{"status":"ok"}"#.into(), false),
            (&Method::GET | &Method::HEAD, _) => {
                self.files.get(path, request.headers(), accepts_gzip(request.headers()))
            }
            _ => reply(StatusCode::METHOD_NOT_ALLOWED, "text/plain; charset=utf-8", "지원하지 않는 요청입니다."),
        }
    }

    async fn visitor(&self, client: Client, head: &Parts) -> Result<Visitor> {
        let bearer = head.headers.get(AUTHORIZATION).map(|value| {
            let (scheme, token) = value.to_str().ok()?.split_once(' ')?;
            scheme.eq_ignore_ascii_case("Bearer").then_some(token.trim())
        });
        let is_bearer = bearer.is_some();
        let token = bearer.unwrap_or_else(|| cookie(&head.headers)).filter(|token| token.len() == 64);
        let token = token.ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "로그인이 필요합니다."))?;
        // 계정의 삭제나 권한 변경을 확인하려고 파일을 읽을 수 있다. HTTP 처리 스레드에서 기다리지 않는다.
        let (sessions, token) = (self.sessions.clone(), token.to_owned());
        let visitor = blocking(move || sessions.visitor(&token, is_bearer)).await?;
        if !is_bearer && head.method != Method::GET {
            same_origin(client, &head.headers, true)?;
        }
        // 브라우저의 다른 탭에서 로그인하면 쿠키는 이 탭에서도 바뀐다. 옛 화면에서 보낸 작업을
        // 새 계정에 적용하지 않는다. 구버전과 API 사용자는 이 머리글을 생략할 수 있다.
        if head
            .headers
            .get_all("x-dobongque-account")
            .iter()
            .any(|id| id.as_bytes() != visitor.account.uid().as_bytes())
        {
            return Err(ApiError::new(StatusCode::UNAUTHORIZED, "계정이 바뀌었습니다. 다시 로그인하세요."));
        }
        Ok(visitor)
    }

    async fn home(&self, visitor: &Visitor) -> Result<Arc<Home>> {
        let name = visitor.account.data_file();
        if let Some(home) = self.homes.opened(&name) {
            return Ok(home);
        }
        let homes = self.homes.clone();
        blocking(move || Ok(homes.open(name)?)).await
    }

    async fn api(&self, client: Client, request: Request<Incoming>) -> Result<Reply> {
        let (head, body) = request.into_parts();
        let path: Vec<String> = head.uri.path().split('/').skip(2).map(decode).collect();
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        let gzip = accepts_gzip(&head.headers);

        if head.method == Method::POST && (path == ["login"] || path == ["signup"]) {
            same_origin(client, &head.headers, false)?;
            return self.login(client, &head, body, path == ["signup"]).await;
        }
        if head.method == Method::GET && path == ["calendar.ics"] {
            return self.calendar(&head, gzip).await;
        }
        // 없는 주소도 로그인한 뒤에만 알려 준다.
        let visitor = self.visitor(client, &head).await?;
        let edit = Edit { app: self, visitor: &visitor, head: &head, gzip };
        match (&head.method, &path[..]) {
            (&Method::GET, []) => Ok(json(StatusCode::OK, to_wire(&GUIDE), gzip)),
            (&Method::GET, ["state"]) => self.read(client, &head, visitor, false, gzip).await,
            (&Method::GET, ["sync"]) => self.read(client, &head, visitor, true, gzip).await,
            (&Method::POST, ["sync"]) => {
                let body = read_up_to(MAX_SYNC_BODY, &head, body).await?;
                let (home, shelf) = (self.home(&visitor).await?, self.shelf.clone());
                blocking(move || {
                    let input: SyncRequest = serde_json::from_slice(&body).map_err(|_| bad_json())?;
                    let snapshot = home.sync(input)?.snapshot(&shelf.current().version);
                    Ok(json(StatusCode::OK, to_wire(&snapshot), gzip))
                })
                .await
            }
            (&Method::GET, ["presets"]) => {
                let templates = self.shelf.current();
                blocking(move || Ok(json(StatusCode::OK, to_wire(&templates.games), gzip))).await
            }
            (&Method::GET, ["presets", id]) => Ok(json(StatusCode::OK, to_wire(self.shelf.current().find(id)?), gzip)),
            (&Method::GET, ["widget"]) => {
                let release = self.release().await?;
                let (version, size) = (release.version.to_string(), release.size);
                let hash =
                    move || release.sha256().map_err(|e| Broken(format!("{}: {e}", release.path.display())).into());
                let sha256 = blocking(hash).await?;
                let answer = serde_json::json!({ "version": version, "size": size, "sha256": sha256 });
                Ok(json(StatusCode::OK, to_wire(&answer), gzip))
            }
            (&Method::GET, ["widget", "download"]) => {
                let path = self.release().await?.path;
                let read = move || std::fs::read(&path).map_err(|e| Broken(format!("{}: {e}", path.display())).into());
                let mut program = blocking(read).await?;
                // 받은 위젯이 연결할 주소를 채워 둘 수 있게 지금 접속한 주소를 붙인다.
                if let Some(own) = own_address(client, &head.headers) {
                    origin::attach(&mut program, &own);
                }
                let mut response = reply(StatusCode::OK, "application/octet-stream", program);
                // 받은 파일로 바로 바꿔 쓸 수 있게 이름에서 버전을 뺀다.
                let name = HeaderValue::from_static("attachment; filename=\"DobongQue.exe\"");
                response.headers_mut().insert(CONTENT_DISPOSITION, name);
                Ok(response)
            }
            (&Method::POST, ["logout"]) => {
                let sessions = self.sessions.clone();
                blocking(move || sessions.logout(&visitor)).await?;
                Ok(with_cookie(empty(), "", 0, client.https))
            }
            (&Method::POST, ["password"]) => {
                let body =
                    Fields::new(parse(&read_up_to(MAX_LOGIN_BODY, &head, body).await?)?, &["current", "password"])?;
                let (current, next) = (body.text("current", String::new())?, body.text("password", String::new())?);
                let sessions = self.sessions.clone();
                let change = move || sessions.change_password(client.address, &visitor, &current, &next);
                in_turn(&self.hashing, change).await?;
                Ok(empty())
            }

            // 밖으로 보내는 알림. 받는 곳의 주소와 토큰은 돌려주지 않는다.
            (&Method::GET, ["notifications"]) => {
                let (notifier, account) = (self.notifier.clone(), visitor.account);
                blocking(move || Ok(json(StatusCode::OK, to_wire(&notifier.view(&account)?), gzip))).await
            }
            (&Method::PATCH, ["notifications"]) => {
                let body = read_fields(&head, body, notify::SETTINGS).await?;
                let (notifier, account) = (self.notifier.clone(), visitor.account);
                blocking(move || Ok(json(StatusCode::OK, to_wire(&notifier.update(&account, &body)?), gzip))).await
            }
            (&Method::DELETE, ["notifications"]) => {
                let (notifier, account) = (self.notifier.clone(), visitor.account);
                blocking(move || notifier.forget(&account).map(|()| empty())).await
            }
            (&Method::POST, ["notifications", "test"]) => {
                let (notifier, account) = (self.notifier.clone(), visitor.account);
                in_turn(&self.sending, move || notifier.test(&account).map(|()| empty())).await
            }
            // 달력 앱이 읽는 주소. 일정은 로그인 없이 GET /api/calendar.ics에서 받는다.
            (&Method::GET, ["calendar"]) => {
                let answer = serde_json::json!({ "issuedAt": self.feeds.issued(&visitor.account).map(Korean) });
                Ok(json(StatusCode::OK, to_wire(&answer), gzip))
            }
            (&Method::POST, ["calendar"]) => {
                let (feeds, own) = (self.feeds.clone(), own_address(client, &head.headers).unwrap_or_default());
                let token = blocking(move || Ok(feeds.issue(&visitor.account)?)).await?;
                let answer = serde_json::json!({ "url": format!("{own}/api/calendar.ics?token={token}") });
                Ok(json(StatusCode::OK, to_wire(&answer), gzip))
            }
            (&Method::DELETE, ["calendar"]) => {
                let feeds = self.feeds.clone();
                blocking(move || Ok(feeds.revoke(&visitor.account).map(|()| empty())?)).await
            }

            (&Method::POST, ["tasks", id, "count"]) => {
                let body = read_fields(&head, body, &["count", "requestId"]).await?;
                let (id, count, request) = (id.to_string(), body.number("count", None)?, body.request_id()?);
                let again = request.clone();
                edit.once(
                    move |db| again.is_some_and(|again| db.has_counted(&again)),
                    move |db, templates, now| {
                        edit_games(db, templates, |ops| {
                            let target = ops.task(&id)?.target;
                            ops.set_count(&id, count.clamp(0, target), now).map(drop)
                        })?;
                        if let Some(request) = request {
                            db.note_count(id, request);
                        }
                        Ok(())
                    },
                )
                .await
            }
            (&Method::POST, ["games", id, "complete"]) => {
                let id = id.to_string();
                edit.run(move |ops, now| ops.mark_game(&id, true, now, true).map(drop)).await
            }
            (&Method::POST, ["games", id, "clear"]) => {
                let id = id.to_string();
                edit.run(move |ops, now| ops.mark_game(&id, false, now, false).map(drop)).await
            }
            (&Method::POST, ["games", id, "mark"]) => {
                let body = read_fields(&head, body, &["done", "importantOnly"]).await?;
                let (done, important) = (body.flag("done", None)?, body.flag("importantOnly", Some(false))?);
                let id = id.to_string();
                edit.run(move |ops, now| ops.mark_game(&id, done, now, important).map(drop)).await
            }
            // 고치는 것은 모든 계정에 바로 보인다.
            (&Method::POST, ["presets"]) => {
                edit.admin()?;
                let body = parse(&read_body(&head, body).await?)?;
                if !matches!(&body, Json::Object(fields) if fields.iter().any(|(name, _)| name == "gameId")) {
                    let body = Fields::new(body, fields::NEW_TEMPLATE)?;
                    let (options, note) =
                        (body.game(GameOptions::new(""), DateTime::now_in_korea())?, body.nullable("note", None)?);
                    let tasks = body.new_tasks()?;
                    return edit.template(move |all, _| all.add(options, note, tasks).cloned()).await;
                }
                let body = Fields::new(body, &["gameId", "note", "eventKeys", "gameRevision"])?;
                edit.publish(body).await
            }
            (&Method::PATCH, ["presets", id]) => {
                edit.admin()?;
                let (id, body) = (id.to_string(), read_fields(&head, body, fields::TEMPLATE).await?);
                edit.template(move |all, now| {
                    let old = all.find(&id)?;
                    let (options, note) =
                        (body.game((&old.create_game()).into(), now)?, body.nullable("note", old.note.clone())?);
                    all.update(&id, options, note).cloned()
                })
                .await
            }
            (&Method::DELETE, ["presets", id]) => {
                edit.admin()?;
                let id = id.to_string();
                edit.templates(move |all, _| all.remove(&id)).await?;
                Ok(empty())
            }
            (&Method::POST, ["presets", id, "move"]) => {
                edit.admin()?;
                let (id, index) = (id.to_string(), read_fields(&head, body, &["index"]).await?.number("index", None)?);
                edit.template(move |all, _| all.move_game(&id, index).cloned()).await
            }
            (&Method::POST, ["presets", id, "tasks"]) => {
                edit.admin()?;
                let (id, body) = (id.to_string(), read_fields(&head, body, fields::TEMPLATE_TASK).await?);
                edit.template(move |all, now| {
                    let options = body.task(TaskOptions::new("", TaskKind::Daily))?;
                    all.add_task(&id, options, now).cloned()
                })
                .await
            }
            (&Method::PATCH, ["presets", id, "tasks", task]) => {
                edit.admin()?;
                let (id, task) = (id.to_string(), task.to_string());
                let body = read_fields(&head, body, fields::TEMPLATE_TASK).await?;
                edit.followed(move |all, _| {
                    let options = body.task((&all.task(&id, &task)?.create_task()).into())?;
                    all.update_task(&id, &task, options).cloned()
                })
                .await
            }
            (&Method::DELETE, ["presets", id, "tasks", task]) => {
                edit.admin()?;
                let (id, task) = (id.to_string(), task.to_string());
                edit.template(move |all, _| all.remove_task(&id, &task).cloned()).await
            }
            (&Method::POST, ["presets", id, "tasks", task, "move"]) => {
                edit.admin()?;
                let (id, task) = (id.to_string(), task.to_string());
                let index = read_fields(&head, body, &["index"]).await?.number("index", None)?;
                edit.template(move |all, _| all.move_task(&id, &task, index).cloned()).await
            }
            (&Method::POST, ["presets", id, "events"]) => {
                edit.admin()?;
                let allowed = [fields::TEMPLATE_EVENT, &["sourceKey"]].concat();
                let (id, body) = (id.to_string(), read_fields(&head, body, &allowed).await?);
                let key = body.nullable("sourceKey", None)?.unwrap_or_else(new_id);
                edit.event(id, key, body, false).await
            }
            (&Method::PATCH, ["presets", id, "events", key]) => {
                edit.admin()?;
                let (id, key) = (id.to_string(), key.to_string());
                edit.event(id, key, read_fields(&head, body, fields::TEMPLATE_EVENT).await?, true).await
            }
            (&Method::DELETE, ["presets", id, "events", key]) => {
                edit.admin()?;
                let (id, key) = (id.to_string(), key.to_string());
                edit.template(move |all, _| all.remove_event(&id, &key).cloned()).await
            }
            // 리딤코드를 모으는 곳마다 마지막으로 읽은 결과
            (&Method::GET, ["codes", "status"]) => {
                edit.admin()?;
                let answer = serde_json::json!({ "sources": self.collector.status() });
                Ok(json(StatusCode::OK, to_wire(&answer), gzip))
            }
            // 공개 목록에 없는 리딤코드를 적는다. 모든 계정에 알린다.
            (&Method::POST, ["presets", id, "codes"]) => {
                edit.admin()?;
                let code = read_fields(&head, body, fields::CODE).await?.code()?;
                edit.codes(id, move |list, now| {
                    list.retain(|other| other.code != code.code);
                    list.insert(0, RedeemCode { added_at: Some(now), ..code });
                    Ok(())
                })
                .await
            }
            (&Method::DELETE, ["presets", id, "codes", code]) => {
                edit.admin()?;
                let code = code.to_string();
                edit.codes(id, move |list, _| match list.iter().position(|other| other.code == code) {
                    Some(at) => {
                        list.remove(at);
                        Ok(())
                    }
                    None => Err(Invalid(format!("관리자가 적은 코드가 아닙니다. 입력값은 '{code}'입니다."))),
                })
                .await
            }
            // 내 게임으로 가져온다.
            (&Method::POST, ["presets", id]) => {
                let id = id.to_string();
                // 고른 숙제가 없으면 모두 넣는다. 본문 없이도 부를 수 있다.
                let names = match body.is_end_stream() {
                    true => None,
                    false => read_fields(&head, body, &["tasks"]).await?.texts("tasks")?,
                };
                edit.run(move |ops, _| match names {
                    None => ops.add_preset(&id).map(drop),
                    Some(names) => ops.add_preset_tasks(&id, &names).map(drop),
                })
                .await
            }
            (&Method::POST, ["upgrade"]) => {
                let id = query(&head.uri, "gameId");
                edit.run(move |ops, _| ops.upgrade(id.as_deref()).map(drop)).await
            }
            // 조사하거나 자동으로 모은 일정을 키 기준으로 한꺼번에 반영한다.
            (&Method::POST, ["events"]) => {
                let body = parse(&read_body(&head, body).await?)?;
                edit.report(move |ops, now| import::apply(ops, &body, now).map(Outcome::Import)).await
            }
            // 같은 것을 모두가 함께 쓰는 템플릿에 반영한다.
            (&Method::POST, ["events", "templates"]) => {
                edit.admin()?;
                let body = parse(&read_body(&head, body).await?)?;
                edit.followed(move |all, now| import::apply_to_templates(all, &body, now)).await
            }
            // 기간이 없는 숙제는 이름 기준으로 반영한다.
            (&Method::POST, ["tasks"]) => {
                let body = parse(&read_body(&head, body).await?)?;
                edit.report(move |ops, now| import::apply_tasks(ops, &body, now).map(Outcome::Import)).await
            }
            (&Method::POST, ["tasks", "templates"]) => {
                edit.admin()?;
                let body = parse(&read_body(&head, body).await?)?;
                edit.followed(move |all, now| import::apply_tasks_to_templates(all, &body, now)).await
            }
            (&Method::DELETE, ["events", "ended"]) => {
                let id = query(&head.uri, "gameId");
                edit.report(move |ops, now| ops.remove_ended(id.as_deref(), now).map(Outcome::Removed)).await
            }

            (&Method::POST, ["games"]) => {
                let body = read_fields(&head, body, fields::GAME).await?;
                edit.run(move |ops, now| ops.add_game(body.game(GameOptions::new(""), now)?).map(drop)).await
            }
            (&Method::PATCH, ["games", id]) => {
                let (id, body) = (id.to_string(), read_fields(&head, body, fields::GAME).await?);
                edit.run(move |ops, now| {
                    let options = body.game(ops.game(&id)?.into(), now)?;
                    ops.update_game(&id, options).map(drop)
                })
                .await
            }
            (&Method::DELETE, ["games", id]) => {
                let id = id.to_string();
                edit.run(move |ops, _| ops.remove_game(&id).map(drop)).await
            }
            (&Method::POST, ["games", id, "move"]) => {
                let (id, index) = (id.to_string(), read_fields(&head, body, &["index"]).await?.number("index", None)?);
                edit.run(move |ops, _| ops.move_game(&id, index)).await
            }
            (&Method::POST, ["games", id, "dismiss"]) => {
                let id = id.to_string();
                edit.run(move |ops, _| ops.see_template(&id).map(drop)).await
            }
            (&Method::POST, ["games", id, "codes"]) => {
                let body = read_fields(&head, body, &["code", "used"]).await?;
                let (code, used) = (body.text("code", String::new())?, body.flag("used", Some(true))?);
                let id = id.to_string();
                edit.run(move |ops, _| ops.use_code(&id, &code, used).map(drop)).await
            }
            (&Method::GET, ["games", id, "icon"]) => {
                let db = self.home(&visitor).await?.current();
                let game = db.games.iter().find(|game| game.id == *id);
                let text = game.and_then(|game| game.icon.as_deref()).ok_or_else(|| ApiError::bad(NO_ICON))?;
                let icon = icon::read(text).ok_or_else(|| ApiError::bad(NO_ICON))?;
                let mut response = reply(StatusCode::OK, icon.kind, icon.bytes);
                // 버전을 붙여 부르면 그림이 바뀔 때 주소도 바뀐다.
                if query(&head.uri, "v").is_some_and(|v| v == icon::version(text)) {
                    let keep = HeaderValue::from_static("private, max-age=31536000, immutable");
                    response.headers_mut().insert(CACHE_CONTROL, keep);
                }
                Ok(response)
            }
            (&Method::POST, ["games", id, "stamina"]) => {
                let (id, body) = (id.to_string(), read_fields(&head, body, &["count", "max", "seconds"]).await?);
                edit.run(move |ops, now| {
                    let stamina = body.stamina(ops.game(&id)?, now)?;
                    ops.set_stamina(&id, Some(stamina)).map(drop)
                })
                .await
            }
            (&Method::DELETE, ["games", id, "stamina"]) => {
                let id = id.to_string();
                edit.run(move |ops, _| ops.set_stamina(&id, None).map(drop)).await
            }
            (&Method::POST, ["games", id, "tasks"]) => {
                let (id, body) = (id.to_string(), read_fields(&head, body, fields::TASK).await?);
                edit.run(move |ops, _| {
                    let options = body.task(TaskOptions::new("", TaskKind::Daily))?;
                    ops.add_task(&id, options).map(drop)
                })
                .await
            }
            (&Method::PATCH, ["tasks", id]) => {
                let (id, body) = (id.to_string(), read_fields(&head, body, fields::TASK).await?);
                edit.run(move |ops, now| {
                    let options = body.task(ops.task(&id)?.into())?;
                    ops.update_task(&id, options, now).map(drop)
                })
                .await
            }
            (&Method::DELETE, ["tasks", id]) => {
                let id = id.to_string();
                edit.report(move |ops, _| Ok(Outcome::Removed(vec![ops.remove_task(&id)?]))).await
            }
            (&Method::POST, ["tasks", "restore"]) => {
                let body: Restore = serde_json::from_slice(&read_body(&head, body).await?).map_err(|_| bad_json())?;
                let again: Vec<Removed> = body.removed.clone();
                edit.once(
                    move |db| !again.is_empty() && again.iter().all(|one| db.has_restored(one)),
                    move |db, templates, _| {
                        let left: Vec<_> = body.removed.into_iter().filter(|one| !db.has_restored(one)).collect();
                        let ids: Vec<_> = left.iter().map(|one| one.task.id.clone()).collect();
                        edit_games(db, templates, |ops| ops.restore(left))?;
                        db.note_restored(ids.into_iter());
                        Ok(())
                    },
                )
                .await
            }
            (&Method::POST, ["tasks", id, "move"]) => {
                let (id, index) = (id.to_string(), read_fields(&head, body, &["index"]).await?.number("index", None)?);
                edit.run(move |ops, _| ops.move_task(&id, index)).await
            }
            _ => Err(ApiError::new(StatusCode::NOT_FOUND, "없는 주소입니다. 쓸 수 있는 주소는 GET /api에 있습니다.")),
        }
    }

    /// 달력 앱에 주는 일정. 달력 앱은 로그인할 수 없어 주소에 든 토큰으로 계정을 찾는다.
    async fn calendar(&self, head: &Parts, gzip: bool) -> Result<Reply> {
        let token = query(&head.uri, "token").unwrap_or_default();
        let (game, undone) = (query(&head.uri, "gameId"), query(&head.uri, "undone").as_deref() == Some("true"));
        let (feeds, homes, shelf) = (self.feeds.clone(), self.homes.clone(), self.shelf.clone());
        blocking(move || {
            let account = feeds.owner(&token)?.ok_or_else(|| {
                ApiError::new(StatusCode::UNAUTHORIZED, "끊었거나 새로 만들어 쓸 수 없는 달력 주소입니다.")
            })?;
            let db = homes.open(account.data_file())?.current();
            let mut data = AppData { games: db.games.clone(), ..AppData::default() };
            let templates = shelf.current();
            let homework = Homework::open_with(&mut data, &templates)?;
            let text = homework.calendar(DateTime::now_in_korea(), game.as_deref(), undone)?;
            const KIND: &str = "text/calendar; charset=utf-8";
            if !gzip {
                return Ok(reply(StatusCode::OK, KIND, text));
            }
            let mut response = reply(StatusCode::OK, KIND, compress(text.as_bytes()));
            response.headers_mut().insert(CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            response.headers_mut().insert(VARY, HeaderValue::from_static("Accept-Encoding"));
            Ok(response)
        })
        .await
    }

    /// 지금 내려받을 수 있는 위젯.
    async fn release(&self) -> Result<Release> {
        let folder = self.options.widgets.clone();
        let found = blocking(move || Ok(folder.and_then(|folder| release::latest(&folder)))).await?;
        found.ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "아직 올려 둔 위젯이 없습니다."))
    }

    /// 로그인하거나, `is_new`면 계정을 만들고 로그인한다.
    async fn login(&self, client: Client, head: &Parts, body: Incoming, is_new: bool) -> Result<Reply> {
        if is_new && !self.options.signup {
            return Err(ApiError::new(StatusCode::FORBIDDEN, "지금은 회원가입을 받지 않습니다."));
        }
        let body = Fields::new(parse(&read_up_to(MAX_LOGIN_BODY, head, body).await?)?, &["id", "password"])?;
        let (id, password) = (body.text("id", String::new())?, body.text("password", String::new())?);
        let bearer = query(&head.uri, "token").as_deref() == Some("true");
        let sessions = self.sessions.clone();
        let enter = move || match is_new {
            true => sessions.sign_up(client.address, &id, &password, bearer),
            false => sessions.login(client.address, &id, &password, bearer),
        };
        let login = in_turn(&self.hashing, enter).await?;
        if !bearer {
            return Ok(with_cookie(empty(), &login.token, COOKIE_AGE, client.https));
        }
        let expires = Korean(DateTime::korea_from_unix(login.expires));
        let answer = serde_json::json!({ "token": login.token, "expires": expires });
        Ok(json(StatusCode::OK, to_wire(&answer), false))
    }

    async fn read(&self, client: Client, head: &Parts, mut visitor: Visitor, sync: bool, gzip: bool) -> Result<Reply> {
        let revision = |text: String| text.parse::<i64>().ok().filter(|n| *n >= 0);
        let wait = query(&head.uri, "wait")
            .map(|text| revision(text).ok_or_else(|| ApiError::bad("버전을 확인하세요.")))
            .transpose()?;
        let seen = query(&head.uri, "templates");
        let home = self.home(&visitor).await?;
        let data = home.read(wait, &self.shelf, seen.as_deref(), self.stopping()).await?;
        if wait.is_some() {
            // 대기 중 로그아웃했거나 비밀번호/관리 권한이 바뀌었을 수 있다.
            visitor = self.visitor(client, head).await?;
        }
        let Some(db) = data else { return Ok(empty()) };
        let templates = self.shelf.current();
        if sync {
            return blocking(move || Ok(json(StatusCode::OK, to_wire(&db.snapshot(&templates.version)), gzip))).await;
        }
        state_reply(db, templates, visitor.account, None, gzip).await
    }
}

/// 한 계정의 숙제가 많아도 JSON 변환과 압축을 하는 동안 다른 연결을 계속 받는다.
async fn state_reply(
    db: Arc<Database>,
    templates: Arc<Templates>,
    account: Account,
    outcome: Option<Outcome>,
    gzip: bool,
) -> Result<Reply> {
    blocking(move || {
        let text = state(&db, &templates, &account, outcome.as_ref());
        Ok(json(StatusCode::OK, text, gzip))
    })
    .await
}

/// 비밀번호 계산은 한 번에 하나씩만 스레드에 올린다. 로그인이 몰려도 저장과 동기화가 쓸 스레드는 남는다.
async fn in_turn<T: Send + 'static>(
    turn: &Arc<Semaphore>,
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let turn = turn.clone().acquire_owned().await.expect("닫지 않는다");
    blocking(move || {
        // 기다리던 쪽이 연결을 끊어도 계산이 끝날 때까지 차례를 쥔다.
        let _turn = turn;
        work()
    })
    .await
}

/// 한 계정의 숙제에 명령을 적용한다.
fn edit_games<T>(
    db: &mut Database,
    templates: &Templates,
    operation: impl FnOnce(&mut Homework) -> Result<T, Invalid>,
) -> Result<T, Invalid> {
    let mut data = AppData { games: std::mem::take(&mut db.games), ..AppData::default() };
    let result = operation(&mut Homework::open_with(&mut data, templates)?)?;
    db.games = data.games;
    Ok(result)
}

/// 숙제를 고치는 요청 하나.
struct Edit<'a> {
    app: &'a App,
    visitor: &'a Visitor,
    head: &'a Parts,
    gzip: bool,
}

impl Edit<'_> {
    async fn apply<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Homework, DateTime) -> Result<T, Invalid> + Send + 'static,
    ) -> Result<(Arc<Database>, T)> {
        self.apply_at(self.revision()?, operation).await
    }

    /// 숙제의 버전으로 적은 If-Match.
    fn revision(&self) -> Result<Option<i64>> {
        let revision = |value: &HeaderValue| {
            value.to_str().ok()?.trim_matches('"').parse::<i64>().ok().filter(|revision| *revision >= 0)
        };
        let given = self.head.headers.get(IF_MATCH);
        given.map(|value| revision(value).ok_or_else(|| ApiError::bad("If-Match 버전을 확인하세요."))).transpose()
    }

    /// 답을 받지 못해 다시 보낸 것이면(`is_done`) 다시 고치지 않고 지금 상태를 돌려준다. 첫 요청이 버전을 올렸으므로
    /// 그때는 If-Match를 따지지 않는다.
    async fn once(
        &self,
        is_done: impl FnOnce(&Database) -> bool + Send + 'static,
        operation: impl FnOnce(&mut Database, &Templates, DateTime) -> Result<(), Invalid> + Send + 'static,
    ) -> Result<Reply> {
        let expected = self.revision()?;
        let (home, shelf) = (self.app.home(self.visitor).await?, self.app.shelf.clone());
        let change = move || home.write_once(expected, is_done, |db, now| operation(db, &shelf.current(), now));
        let (db, _) = blocking(change).await?;
        self.reply(db, None).await
    }

    async fn apply_at<T: Send + 'static>(
        &self,
        expected: Option<i64>,
        operation: impl FnOnce(&mut Homework, DateTime) -> Result<T, Invalid> + Send + 'static,
    ) -> Result<(Arc<Database>, T)> {
        let (home, shelf) = (self.app.home(self.visitor).await?, self.app.shelf.clone());
        blocking(move || home.write(expected, |db, now| edit_games(db, &shelf.current(), |ops| operation(ops, now))))
            .await
    }

    async fn reply(&self, db: Arc<Database>, outcome: Option<Outcome>) -> Result<Reply> {
        state_reply(db, self.app.shelf.current(), self.visitor.account.clone(), outcome, self.gzip).await
    }

    /// 템플릿을 고치기 전에 본문보다 먼저 확인한다.
    fn admin(&self) -> Result<()> {
        if self.visitor.account.admin {
            return Ok(());
        }
        Err(ApiError::new(StatusCode::FORBIDDEN, "템플릿은 관리자 계정만 고칠 수 있습니다."))
    }

    async fn templates<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Templates, DateTime) -> Result<T, Invalid> + Send + 'static,
    ) -> Result<T> {
        self.admin()?;
        let (expected, shelf) = (self.expected(), self.app.shelf.clone());
        blocking(move || shelf.edit(expected.as_deref(), operation)).await
    }

    async fn codes(
        &self,
        id: &str,
        operation: impl FnOnce(&mut Vec<RedeemCode>, DateTime) -> Result<(), Invalid> + Send + 'static,
    ) -> Result<Reply> {
        let (id, expected, shelf) = (id.to_owned(), self.expected(), self.app.shelf.clone());
        let preset = blocking(move || shelf.edit_codes(expected.as_deref(), &id, operation)).await?;
        Ok(json(StatusCode::OK, to_wire(&preset), self.gzip))
    }

    /// 템플릿의 버전으로 적은 If-Match.
    fn expected(&self) -> Option<String> {
        self.head.headers.get(IF_MATCH).map(|value| value.to_str().unwrap_or("?").trim_matches('"').to_owned())
    }

    /// 고친 템플릿을 돌려준다.
    async fn template(
        &self,
        operation: impl FnOnce(&mut Templates, DateTime) -> Result<GamePreset, Invalid> + Send + 'static,
    ) -> Result<Reply> {
        Ok(json(StatusCode::OK, to_wire(&self.templates(operation).await?), self.gzip))
    }

    /// 템플릿을 고치고, 이미 가져간 계정의 숙제에도 바뀐 기간과 노트 등을 옮긴다 (`Templates::follow`).
    /// 옮기지 못한 계정이 있으면 그 수를 머리글로 알린다.
    async fn followed<T: Serialize + Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Templates, DateTime) -> Result<T, Invalid> + Send + 'static,
    ) -> Result<Reply> {
        self.admin()?;
        let (expected, shelf) = (self.expected(), self.app.shelf.clone());
        let (accounts, homes) = (self.app.accounts.clone(), self.app.homes.clone());
        let change = move || {
            // 고치기 전에 읽는다. 그 뒤에 만든 계정은 숙제를 처음 열 때 지금 템플릿에서 시작한다.
            let accounts = accounts.all()?;
            let spread = || homes.follow_all(accounts.iter().map(Account::data_file));
            shelf.edit_followed(expected.as_deref(), operation, spread)
        };
        let (result, failed) = blocking(change).await?;
        let mut response = json(StatusCode::OK, to_wire(&result), self.gzip);
        if failed > 0 {
            eprintln!("템플릿은 고쳤지만 계정 {failed}개에 옮기지 못했습니다.");
            response.headers_mut().insert(FAILED_ACCOUNTS, failed.into());
        }
        Ok(response)
    }
    /// 이벤트 하나를 넣거나 고치고 그 템플릿을 돌려준다.
    async fn event(&self, id: String, key: String, body: Fields, existing: bool) -> Result<Reply> {
        let edit = move |all: &mut Templates, now| {
            if existing {
                all.event(&id, &key)?;
            }
            match all.put_event(&id, &key, |event| body.task(event), now)? {
                Some(_) => all.find(&id).cloned(),
                None => Err(Invalid("이미 끝난 이벤트입니다. 기간을 확인하세요.".into())),
            }
        };
        self.followed(edit).await
    }

    /// 내 게임을 템플릿으로 올리고 그 게임과 잇는다.
    async fn publish(&self, body: Fields) -> Result<Reply> {
        let (id, note) = (body.text("gameId", String::new())?, body.nullable("note", None)?);
        let keys = body.texts("eventKeys")?;
        let db = self.app.home(self.visitor).await?.current();
        if body.revision("gameRevision")?.is_some_and(|seen| seen != db.revision) {
            return Err(ApiError::new(
                StatusCode::PRECONDITION_FAILED,
                "게임이 바뀌었습니다. 공유할 내용을 다시 확인하세요.",
            ));
        }
        let game = db.games.iter().find(|g| g.id == id).cloned();
        let game = game.ok_or_else(|| ApiError::bad(format!("게임 ID를 찾을 수 없습니다. 입력값은 '{id}'입니다.")))?;
        let preset = self.templates(move |all, now| {
            if let Some(preset) = all.of(&game) {
                return Err(Invalid(format!("이미 템플릿에 있는 게임입니다. 템플릿 ID는 '{}'입니다.", preset.id)));
            }
            let id = all.add((&game).into(), note, Templates::tasks_of(&game))?.id.clone();
            // 구버전은 키가 있는 일정을 함께 올린다. 목록을 받으면 고른 것만 노트와 링크까지 공유한다.
            let selected = keys.as_ref().map(|keys| keys.iter().collect::<HashSet<_>>());
            let mut found = HashSet::new();
            for task in game.tasks.iter().filter(|t| t.kind == TaskKind::Season && t.end_date.is_some()) {
                if let Some(key) = &task.source_key {
                    if selected.as_ref().is_some_and(|set| !set.contains(key)) {
                        continue;
                    }
                    if !found.insert(key) {
                        return Err(Invalid("같은 키의 이벤트가 두 개 이상 있어 공유할 수 없습니다.".into()));
                    }
                    all.put_event(&id, key, |_| Ok(task.into()), now)?;
                }
            }
            if selected.is_some_and(|set| set.len() != found.len()) {
                return Err(Invalid("게임에서 선택한 이벤트를 찾지 못했습니다.".into()));
            }
            all.find(&id).cloned()
        });
        let preset = preset.await?;
        let link = preset.id.clone();
        // If-Match는 템플릿의 버전이었으므로 여기서는 따지지 않는다.
        self.apply_at(None, move |ops, _| {
            // 그 사이 게임을 지웠으면 이을 것이 없다.
            let Ok(game) = ops.game(&id) else { return Ok(()) };
            let options = GameOptions { preset_id: Some(link), ..game.into() };
            ops.update_game(&id, options).map(drop)
        })
        .await?;
        Ok(json(StatusCode::OK, to_wire(&preset), self.gzip))
    }

    /// 고치고 새 상태를 돌려준다.
    async fn run(
        &self,
        operation: impl FnOnce(&mut Homework, DateTime) -> Result<(), Invalid> + Send + 'static,
    ) -> Result<Reply> {
        let (db, ()) = self.apply(operation).await?;
        self.reply(db, None).await
    }

    /// 새 상태에 무엇을 했는지 붙여 돌려준다.
    async fn report(
        &self,
        operation: impl FnOnce(&mut Homework, DateTime) -> Result<Outcome, Invalid> + Send + 'static,
    ) -> Result<Reply> {
        let (db, outcome) = self.apply(operation).await?;
        self.reply(db, Some(outcome)).await
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Restore {
    removed: Vec<Removed>,
}

fn bad_json() -> ApiError {
    ApiError::bad("JSON 형식을 확인하세요.")
}

fn parse(body: &[u8]) -> Result<Json> {
    serde_json::from_slice(body).map_err(|_| bad_json())
}

async fn read_body(head: &Parts, body: Incoming) -> Result<Bytes> {
    read_up_to(MAX_BODY, head, body).await
}

async fn read_up_to(limit: usize, head: &Parts, body: Incoming) -> Result<Bytes> {
    let kind = head.headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    if kind != "application/json" && !(kind.starts_with("application/") && kind.ends_with("+json")) {
        return Err(ApiError::new(StatusCode::UNSUPPORTED_MEDIA_TYPE, "application/json 형식이 필요합니다."));
    }
    let failed = |status| ApiError::new(status, "요청 크기나 형식을 확인하세요.");
    match tokio::time::timeout(BODY_TIME, Limited::new(body, limit).collect()).await {
        Ok(Ok(body)) => Ok(body.to_bytes()),
        Ok(Err(e)) if e.is::<LengthLimitError>() => Err(failed(StatusCode::PAYLOAD_TOO_LARGE)),
        Ok(Err(_)) => Err(failed(StatusCode::BAD_REQUEST)),
        Err(_) => Err(failed(StatusCode::REQUEST_TIMEOUT)),
    }
}

async fn read_fields(head: &Parts, body: Incoming, allowed: &[&str]) -> Result<Fields> {
    Ok(Fields::new(parse(&read_body(head, body).await?)?, allowed)?)
}

/// 브라우저가 접속한 이 서버의 주소. `https://dobongque.example.com`처럼 경로가 없다.
fn own_address(client: Client, headers: &HeaderMap) -> Option<String> {
    let host = headers.get(HOST)?.to_str().ok()?;
    Some(format!("{}://{host}", if client.https { "https" } else { "http" }))
}

fn same_origin(client: Client, headers: &HeaderMap, cookie_write: bool) -> Result<()> {
    let own = own_address(client, headers);
    let foreign = headers.get_all("sec-fetch-site").iter().any(|site| site.as_bytes() != b"same-origin")
        || headers.get_all(ORIGIN).iter().any(|origin| {
            own.as_ref().is_none_or(|address| !origin.as_bytes().eq_ignore_ascii_case(address.as_bytes()))
        });
    // 빈 본문의 변경 요청에도 브라우저가 확인한 출처가 필요하다. 로그인과 가입은 JSON만 받으며
    // 브라우저가 아닌 위젯과 CLI도 부른다.
    let missing = cookie_write && !headers.contains_key(ORIGIN) && !headers.contains_key("sec-fetch-site");
    if foreign || missing {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "같은 주소에서 요청해 주세요."));
    }
    Ok(())
}

const SESSION_COOKIE: &str = "dq_session";

fn cookie(headers: &HeaderMap) -> Option<&str> {
    let values = headers.get_all(COOKIE).iter().filter_map(|v| v.to_str().ok());
    values
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(name, value)| (name == SESSION_COOKIE).then_some(value.trim_matches('"')))
}

fn with_cookie(mut response: Reply, token: &str, age: u64, https: bool) -> Reply {
    let secure = if https { "; Secure" } else { "" };
    let text = format!("{SESSION_COOKIE}={token}; Max-Age={age}; Path=/api; HttpOnly; SameSite=Strict{secure}");
    response.headers_mut().insert(SET_COOKIE, HeaderValue::from_str(&text).expect("토큰은 16진수다"));
    response
}

fn query(uri: &Uri, name: &str) -> Option<String> {
    let pairs = uri.query()?.split('&').map(|pair| pair.split_once('=').unwrap_or((pair, "")));
    pairs.filter(|(key, _)| decode(key) == name).map(|(_, value)| decode(&value.replace('+', " "))).next()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%').then(|| text.get(at + 1..at + 3)).flatten();
        match code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 주소에서_값을_꺼낸다() {
        let uri: Uri = "/api/state?a=1&wait=12&gameId=%ED%95%9C+%zz".parse().unwrap();
        assert_eq!(query(&uri, "wait").as_deref(), Some("12"));
        assert_eq!(query(&uri, "gameId").as_deref(), Some("한 %zz"));
        assert_eq!(query(&uri, "none"), None);
    }

    #[test]
    fn 압축을_받는지_확인한다() {
        for (value, expected) in [
            ("gzip, deflate, br", true),
            ("br;q=1.0, GZIP;q=0.8", true),
            ("gzip;q=0", false),
            ("br", false),
            ("", false),
        ] {
            let headers = HeaderMap::from_iter([(ACCEPT_ENCODING, HeaderValue::from_static(value))]);
            assert_eq!(accepts_gzip(&headers), expected, "{value}");
        }
    }

    #[test]
    fn 비밀번호_계산이_밀려도_다른_일은_한다() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_time().max_blocking_threads(2).build();
        runtime.unwrap().block_on(async {
            let turn = Arc::new(Semaphore::new(1));
            let (finish, wait) = std::sync::mpsc::channel::<()>();
            let wait = Arc::new(std::sync::Mutex::new(wait));
            let logins: Vec<_> = (0..4)
                .map(|_| (turn.clone(), wait.clone()))
                .map(|(turn, wait)| async move { in_turn(&turn, move || Ok(crate::lock(&wait).recv().is_err())).await })
                .map(tokio::spawn)
                .collect();
            tokio::task::yield_now().await;
            let save = tokio::time::timeout(Duration::from_secs(5), blocking(|| Ok(()))).await;
            assert!(save.is_ok(), "계산이 끝나기를 기다렸다");
            drop(finish);
            for login in logins {
                assert!(login.await.unwrap().unwrap());
            }
        });
    }
}
