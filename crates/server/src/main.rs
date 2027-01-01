//! 휴대폰 웹 화면과 PC 위젯을 잇는 홈 서버.

mod accounts;
mod api;
mod codes;
mod collect;
mod command;
mod feeds;
mod fields;
mod files;
mod guide;
mod home;
mod notify;
mod release;
mod sessions;
mod shelf;
mod state;
mod vault;
mod worker;

use accounts::Accounts;
use api::{ApiError, App, Options};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use std::convert::Infallible;
use std::fmt;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::pin::pin;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, watch};
use vault::Vault;
use worker::Worker;

/// 요청한 사람의 잘못이 아닌 문제. 내용은 서버 기록이나 관리 명령의 화면에만 나온다.
#[derive(Debug)]
pub struct Broken(pub String);

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// 잠금 안에서는 다 만든 값을 마지막에 바꿔 넣기만 하므로, 다른 스레드가 중간에 멈췄어도 내용은 온전하다.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 파일 저장이나 비밀번호 계산처럼 느린 일을 다른 스레드에서 한다. 그동안 다른 요청을 계속 처리한다.
pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|e| Err(Broken(e.to_string()).into()))
}

/// 서버가 꺼지기 시작할 때까지 기다린다.
pub async fn stopped(stopping: &mut watch::Receiver<bool>) {
    let _ = stopping.wait_for(|stopping| *stopping).await;
}

/// 켜고 끄는 환경 변수. 정하지 않으면 켠다.
fn switch(name: &str) -> Result<bool, Broken> {
    match setting(name).as_deref() {
        None | Some("on") => Ok(true),
        Some("off") => Ok(false),
        Some(other) => Err(Broken(format!("{name}에는 on이나 off를 적으세요. 입력값은 '{other}'입니다."))),
    }
}

/// 비어 있는 환경 변수는 없는 것으로 본다. Compose는 정하지 않은 값도 빈 값으로 넘긴다.
fn setting(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

fn open_vault() -> Result<Arc<Vault>, Broken> {
    let folder = PathBuf::from(setting("DQ_DATA_DIR").unwrap_or_else(|| "server-data".into()));
    Ok(Arc::new(Vault::open(folder, setting("DQ_DATA_KEY").as_deref())?))
}

fn address() -> Result<SocketAddr, Broken> {
    let text = setting("DQ_LISTEN").unwrap_or_else(|| "127.0.0.1:8080".into());
    text.parse().map_err(|_| Broken(format!("DQ_LISTEN은 127.0.0.1:8080처럼 적으세요. 입력값은 '{text}'입니다.")))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        [] => serve(),
        ["health"] => health(),
        ["user", ..] => return command::run(&args[1..]),
        _ => Err(Broken(format!("사용법: dobongque-server | dobongque-server health | {}", command::USAGE))),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn serve() -> Result<(), Broken> {
    let vault = open_vault()?;
    let accounts = Arc::new(Accounts::open(vault.clone())?);
    let proxy = setting("DQ_TRUSTED_PROXY")
        .map(|text| text.parse::<IpAddr>().map_err(|_| Broken("DQ_TRUSTED_PROXY에는 IP 주소 하나만 적으세요.".into())))
        .transpose()?;
    let command = "docker compose run --rm dobongque user add 아이디";
    if accounts.all()?.is_empty() {
        eprintln!("계정이 없습니다. 만들기: {command}");
    }
    if home::has_old_data(&vault) {
        eprintln!("이전 버전의 암호화되지 않은 data.json이 있습니다. 옮기기: {command} --old-data");
    }
    let options = Options {
        proxy,
        signup: switch("DQ_SIGNUP")?,
        notify: switch("DQ_NOTIFY")?,
        widgets: setting("DQ_CLIENT_DIR").map(PathBuf::from),
    };
    let app = Arc::new(App::new(vault, accounts, options)?);
    let address = address()?;
    let mut workers = app.start_workers();
    let threads = std::thread::available_parallelism().map_or(MIN_THREADS, usize::from);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(threads.clamp(MIN_THREADS, MAX_THREADS))
        .enable_all()
        .max_blocking_threads(8)
        .thread_stack_size(1024 * 1024)
        .build()
        .map_err(|e| Broken(format!("서버를 시작할 수 없습니다. {e}")))?;
    let result = runtime.block_on(async {
        let failed = |e| Broken(format!("{address}에서 시작할 수 없습니다. {e}"));
        let listener = TcpListener::bind(address).await.map_err(failed)?;
        println!("http://{} 시작", listener.local_addr().map_err(failed)?);
        let stop = async {
            stop_requested().await;
            workers.iter_mut().for_each(Worker::quit);
        };
        listen(app, listener, stop).await;
        Ok(())
    });
    // 저장 중이던 작업이 끝나기를 기다린다.
    drop(runtime);
    let limit = Instant::now() + LAST_WORK;
    for worker in workers {
        worker.join(limit.saturating_duration_since(Instant::now()));
    }
    result
}

/// 요청을 처리하는 스레드의 수. CPU 3개, 메모리 4GB인 홈 서버에 맞췄다. 저장과 비밀번호 계산은 다른 스레드에서 한다.
const MIN_THREADS: usize = 2;
const MAX_THREADS: usize = 4;
const MAX_CONNECTIONS: usize = 1024;
/// 요청 머리글을 다 보내지 않거나 놀고 있는 연결을 끊을 때까지의 시간.
const IDLE: Duration = Duration::from_secs(60);
/// 꺼질 때 처리하던 요청을 기다리는 시간. 다음 것과 더해도 Docker가 강제로 끝내는 10초보다 짧아야 한다.
const DRAIN: Duration = Duration::from_secs(5);
/// 꺼질 때 읽고 있던 리딤코드 목록과 보내고 있던 알림을 함께 기다리는 시간
const LAST_WORK: Duration = Duration::from_secs(2);

/// `stop`이 끝나면 새 연결을 받지 않고, 처리하던 요청에 답한 뒤 돌아온다.
async fn listen(app: Arc<App>, listener: TcpListener, stop: impl Future<Output = ()>) {
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new()).header_read_timeout(IDLE).max_buf_size(64 * 1024);
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut stop = pin!(stop);
    loop {
        let accepted = tokio::select! {
            () = &mut stop => break,
            accepted = listener.accept() => accepted,
        };
        let Ok((stream, peer)) = accepted else {
            // 열 수 있는 파일 수를 넘긴 경우 등. 곧바로 다시 시도하면 헛돈다.
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let Ok(slot) = slots.clone().try_acquire_owned() else { continue };
        let _ = stream.set_nodelay(true);
        let (app, mut stopping) = (app.clone(), app.stopping());
        let service = service_fn(move |request| {
            let app = app.clone();
            async move { Ok::<_, Infallible>(api::handle(&app, peer.ip(), request).await) }
        });
        let connection = http.serve_connection(TokioIo::new(stream), service);
        tokio::spawn(async move {
            let mut connection = pin!(connection);
            tokio::select! {
                _ = &mut connection => {}
                () = stopped(&mut stopping) => {
                    // 놀고 있으면 바로 끊고, 처리하던 요청이 있으면 답까지 보내고 끊는다.
                    connection.as_mut().graceful_shutdown();
                    let _ = connection.await;
                }
            }
            drop(slot);
        });
    }
    drop(listener);
    app.stop();
    // 연결마다 하나씩 쥔 자리가 모두 돌아오면 다 끝난 것이다.
    if tokio::time::timeout(DRAIN, slots.acquire_many(MAX_CONNECTIONS as u32)).await.is_err() {
        eprintln!("끝나지 않은 요청을 끊고 종료합니다.");
    }
}

/// 컨테이너의 첫 프로세스는 직접 처리하지 않은 종료 신호를 무시하므로 꼭 기다려야 한다.
async fn stop_requested() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => return,
                _ = tokio::signal::ctrl_c() => return,
            }
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// 컨테이너 상태 확인용. 이미지에 curl이나 셸을 넣지 않아도 된다.
fn health() -> Result<(), Broken> {
    let mut address = address()?;
    if address.ip().is_unspecified() {
        address.set_ip(if address.is_ipv4() { Ipv4Addr::LOCALHOST.into() } else { Ipv6Addr::LOCALHOST.into() });
    }
    let limit = Duration::from_secs(3);
    let mut reply = String::new();
    let mut ask = || {
        let mut stream = TcpStream::connect_timeout(&address, limit)?;
        stream.set_read_timeout(Some(limit))?;
        stream.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
        stream.take(4096).read_to_string(&mut reply)
    };
    match ask() {
        Ok(_) if reply.starts_with("HTTP/1.1 200 ") => Ok(()),
        Ok(_) => Err(Broken("서버가 정상 응답을 하지 않습니다.".into())),
        Err(e) => Err(Broken(format!("서버에 연결할 수 없습니다. {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use accounts::Secret;
    use dobongque_core::ids::new_id;

    /// 요청을 보내고 연결이 끊길 때까지 받은 것.
    fn ask(address: SocketAddr, request: String) -> String {
        let mut reply = String::new();
        let mut stream = TcpStream::connect(address).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        stream.read_to_string(&mut reply).unwrap();
        reply
    }

    /// 서버를 켜고 `during`을 부른 뒤 끈다. 끄는 데 걸린 시간을 돌려준다.
    fn run(during: impl FnOnce(SocketAddr, &str)) -> Duration {
        let folder = std::env::temp_dir().join(format!("dobongque-stop-{}", new_id()));
        let vault = Arc::new(Vault::open(folder.clone(), Some(&(new_id() + &new_id()))).unwrap());
        let accounts = Arc::new(Accounts::open(vault.clone()).unwrap());
        accounts.add("me", Secret::new("시험용 비밀번호"), |_| Ok(())).unwrap();
        let options = Options { proxy: None, signup: false, notify: false, widgets: None };
        let app = Arc::new(App::new(vault, accounts, options).unwrap());
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let listener = runtime.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, asked) = tokio::sync::oneshot::channel::<()>();
        let server = runtime.spawn(listen(app, listener, async { drop(asked.await) }));

        let body = r#"{"id":"me","password":"시험용 비밀번호"}"#;
        let login = format!(
            "POST /api/login?token=true HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let reply = ask(address, login);
        let token = reply.split("\"token\":\"").nth(1).unwrap_or_else(|| panic!("{reply}"))[..64].to_owned();
        during(address, &token);
        let started = Instant::now();
        stop.send(()).unwrap();
        runtime.block_on(server).unwrap();
        let took = started.elapsed();
        assert!(TcpStream::connect(address).is_err(), "끝난 뒤에도 연결을 받는다");
        drop(runtime);
        std::fs::remove_dir_all(folder).unwrap();
        took
    }

    #[test]
    fn 꺼질_때_기다리던_요청에_바로_답한다() {
        let mut polls = Vec::new();
        let took = run(|address, token| {
            // 연결을 이어 쓰는 요청이라 서버가 끊어야 끝난다. 마지막 것은 답을 받고 놀고 있는 연결이다.
            for path in ["/api/state?wait=0", "/api/sync?wait=0", "/health"] {
                let request = format!("GET {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\n\r\n");
                polls.push(std::thread::spawn(move || ask(address, request)));
            }
            std::thread::sleep(Duration::from_millis(500));
            assert!(polls.iter().all(|poll| !poll.is_finished()));
        });
        assert!(took < Duration::from_secs(3), "{took:?}");
        let replies: Vec<String> = polls.into_iter().map(|poll| poll.join().unwrap()).collect();
        let status: Vec<&str> = replies.iter().map(|reply| &reply[9..12]).collect();
        assert_eq!(status, ["204", "204", "200"], "{replies:?}");
    }

    #[test]
    fn 끝나지_않는_요청은_정한_시간만_기다린다() {
        let mut slow = None;
        let took = run(|address, token| {
            let mut stream = TcpStream::connect(address).unwrap();
            let head = "Host: x\r\nContent-Type: application/json\r\nContent-Length: 100";
            write!(stream, "POST /api/games HTTP/1.1\r\nAuthorization: Bearer {token}\r\n{head}\r\n\r\n{{").unwrap();
            slow = Some(stream);
            std::thread::sleep(Duration::from_millis(300));
        });
        assert!((DRAIN..DRAIN + Duration::from_secs(3)).contains(&took), "{took:?}");
    }
}
