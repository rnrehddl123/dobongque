//! 홈 서버와의 동기화. 별도 스레드가 올리고 기다리며, 화면 스레드에는 결과만 알린다.
//!
//! 위젯은 항상 로컬 파일로 동작한다. 연결이 끊겨도 쓸 수 있고, 다시 연결되면 그동안의 변경을 합친다.

use crate::macros::{End, Report};
use dobongque_core::client::{Failure, FailureKind, SyncClient, SyncSettings, login};
use dobongque_core::ids::new_id;
use dobongque_core::sync::{PriorSync, SyncResult};
use dobongque_core::templates::Templates;
use dobongque_core::version::Version;
use dobongque_core::{AppData, Game, SyncCheckpoint};
use std::convert::Infallible;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

const FIRST_RETRY: Duration = Duration::from_secs(2);
const LAST_RETRY: Duration = Duration::from_secs(60);
/// 서버에 새 위젯이 올라왔는지 이만큼마다 본다.
const LOOK: Duration = Duration::from_secs(60 * 60);

/// 동기화 스레드가 알리는 것.
#[derive(Debug)]
pub enum News {
    Syncing,
    /// `version`일 때 보낸 게임(`sent`)을 서버와 합친 결과. 그 뒤에 로컬이 바뀌었으면 그 편집을 이 위에 얹는다.
    Synced {
        version: u64,
        sent: Vec<Game>,
        data: Box<AppData>,
        changed: bool,
    },
    /// 파일의 숙제가 로그인한 계정(`account`)의 것이 아니라서 아무것도 보내지 않고 연결을 끝냈다.
    WrongAccount {
        account: String,
        /// 로그인한 계정에 아직 게임이 없는지
        is_new: bool,
        templates: Option<Box<Templates>>,
    },
    /// 관리자가 템플릿을 고쳤다.
    Templates(Box<Templates>),
    /// 서버에 올려 둔 위젯의 버전
    Widget(Version),
    /// 내려받은 새 위젯
    Downloaded(Result<Vec<u8>, Failure>),
    /// 다시 로그인해야 하는 실패가 아니면 스스로 다시 시도한다.
    Failed(Failure),
    LoggedIn(Result<Login, Failure>),
    /// 프리텐다드를 설치했거나 하지 못한 이유
    Font(Result<(), String>),
    /// 숙제의 매크로가 끝났다.
    Macro {
        number: u64,
        end: End,
        report: Report,
    },
}

/// 새로 로그인한 계정. 저장하기 전에 이 PC의 숙제가 그 계정의 것인지 확인한다.
#[derive(Clone, Debug)]
pub struct Login {
    pub settings: SyncSettings,
    /// 서버가 계정마다 붙인 ID
    pub account: String,
    /// 그 계정에 아직 게임이 없는지
    pub is_new: bool,
    /// 그 서버의 템플릿. 첫 동기화를 기다리지 않고 게임을 고르게 한다. 템플릿이 없던 이전 서버면 None.
    pub templates: Option<Templates>,
}

/// 서버에 보낼 데이터와 그때의 번호.
struct Job {
    version: u64,
    data: AppData,
}

/// 서버에 보낸 요청. 답을 받지 못했으면 서버가 저장했는지 모르므로, 정해질 때까지 기억한다.
struct Attempt {
    id: String,
    basis: Option<SyncCheckpoint>,
    games: Vec<Game>,
    /// 이 요청에 붙인, 그보다 먼저 답을 받지 못한 요청
    prior: Option<PriorSync>,
    /// 서버가 저장했다는 답을 받았다. 다시 보내지는 않지만, 그 답을 보기 전에 만든 데이터에는 기준점이 된다.
    stored: bool,
}

/// 연결하는 동안 서버에 대해 알게 된 것.
#[derive(Default)]
struct Known {
    /// 이 토큰이 속한 계정
    account: String,
    /// 마지막으로 보낸 요청
    last: Option<Attempt>,
    /// 받아 둔 템플릿의 버전
    templates: String,
    /// 새 위젯이 있는지 본 때
    looked: Option<Instant>,
}

/// 맞추기를 그만둔 이유.
enum Stop {
    Failed(Failure),
    /// 보내기 전에 새 데이터가 왔거나 닫혔다.
    Outdated,
    WrongAccount(Box<News>),
}

impl From<Failure> for Stop {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

#[derive(Default)]
struct Inbox {
    job: Option<Job>,
    closed: bool,
}

struct Shared {
    client: SyncClient,
    inbox: Mutex<Inbox>,
    wake: Condvar,
}

/// 서버 하나와의 연결. 버리면 스레드도 끝난다.
pub struct Link(Arc<Shared>);

impl Drop for Link {
    fn drop(&mut self) {
        self.0.interrupt(|inbox| inbox.closed = true);
    }
}

impl Link {
    /// 첫 데이터는 `send`로 보낸다.
    pub fn open(url: &str, token: &str, report: impl Fn(News) + Send + 'static) -> Result<Self, Failure> {
        let client = SyncClient::new(url, token)?;
        let shared = Arc::new(Shared { client, inbox: Mutex::default(), wake: Condvar::new() });
        let worker = shared.clone();
        thread::spawn(move || worker.work(report));
        Ok(Self(shared))
    }

    /// 로컬이 바뀌었다. 서버의 변경을 기다리던 것을 멈추고 이 데이터로 맞춘다.
    pub fn send(&self, version: u64, data: AppData) {
        self.0.interrupt(|inbox| inbox.job = Some(Job { version, data }));
    }
}

impl Shared {
    fn inbox(&self) -> MutexGuard<'_, Inbox> {
        self.inbox.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 일감을 바꾸고 하던 일을 멈추게 한다. 스레드가 쉬는 중이면 깨운다.
    fn interrupt(&self, change: impl FnOnce(&mut Inbox)) {
        let mut inbox = self.inbox();
        change(&mut inbox);
        // 잠근 채로 멈춰야 스레드가 새 일감으로 막 시작한 요청을 잘못 멈추지 않는다.
        self.client.cancel();
        self.wake.notify_one();
    }

    /// 새 데이터가 오거나 닫히거나 시간이 다 될 때까지 기다린다. 닫혔으면 Err.
    fn next(&self, limit: Duration) -> Result<Option<Job>, ()> {
        let waiting = |inbox: &mut Inbox| inbox.job.is_none() && !inbox.closed;
        let (mut inbox, _) =
            self.wake.wait_timeout_while(self.inbox(), limit, waiting).unwrap_or_else(PoisonError::into_inner);
        if inbox.closed {
            return Err(());
        }
        self.client.resume();
        Ok(inbox.job.take())
    }

    /// 새 일감이 왔거나 닫혔으면 지금 것은 보낼 필요가 없다.
    fn is_outdated(&self) -> bool {
        let inbox = self.inbox();
        inbox.job.is_some() || inbox.closed
    }

    fn work(&self, report: impl Fn(News)) {
        // 받아 둔 템플릿과 버전이 같아도 처음에는 다시 받는다. 이전 위젯이 저장한 것에는 그 위젯이 모르던 항목이 빠져 있다.
        let (mut retry, mut known) = (FIRST_RETRY, Known::default());
        let Ok(Some(mut job)) = self.next(Duration::MAX) else { return };
        loop {
            let Err(stop) = self.keep(&mut job, &mut known, &mut retry, &report);
            let pause = match stop {
                Stop::WrongAccount(news) => return report(*news),
                Stop::Outdated => Duration::ZERO,
                // 새 데이터가 왔거나 닫혔다.
                Stop::Failed(failure) if failure.kind == FailureKind::Cancelled => Duration::ZERO,
                Stop::Failed(failure) if failure.kind == FailureKind::Unauthorized => {
                    return report(News::Failed(failure));
                }
                Stop::Failed(failure) => {
                    let kind = failure.kind;
                    report(News::Failed(failure));
                    let pause = retry;
                    retry = (retry * 2).min(LAST_RETRY);
                    // 데이터의 형식이 맞지 않는 것은 이 위젯이 오래된 탓일 수 있다. 맞추지 못해도 새 위젯은 알린다.
                    let interrupted = kind == FailureKind::Rejected && self.look(&mut known.looked, &report).is_err();
                    if interrupted { Duration::ZERO } else { pause }
                }
            };
            match self.next(pause) {
                Ok(newer) => job = newer.unwrap_or(job),
                Err(()) => return,
            }
        }
    }

    /// 실패할 때까지 맞추고 기다리기를 되풀이한다.
    fn keep(
        &self,
        job: &mut Job,
        known: &mut Known,
        retry: &mut Duration,
        report: &impl Fn(News),
    ) -> Result<Infallible, Stop> {
        loop {
            report(News::Syncing);
            self.check_account(&job.data, known)?;
            let result = self.post(&job.data, known)?;
            *retry = FIRST_RETRY;
            if let Some(base) = &result.data.sync_base {
                known.account.clone_from(&base.server_id);
            }
            // 화면이 이 결과를 받아들이면 다음에 보낼 것과 같다. 그 사이 고친 것이 있으면 새 데이터를 보내온다.
            let sent = std::mem::replace(&mut job.data, result.data).games;
            let data = Box::new(job.data.clone());
            report(News::Synced { version: job.version, sent, data, changed: result.changed });
            if let Some(version) = result.templates.filter(|version| *version != known.templates) {
                match self.client.templates(&version) {
                    Ok(templates) => report(News::Templates(Box::new(templates))),
                    // 이 위젯이 읽을 수 없는 템플릿이면 받아 둔 것을 쓴다. 숙제는 계속 맞춘다.
                    Err(failure) if failure.kind == FailureKind::Rejected => {}
                    Err(failure) => return Err(failure.into()),
                }
                known.templates = version;
            }
            loop {
                self.look(&mut known.looked, report)?;
                if self.client.wait_for_change(result.revision, &known.templates)? {
                    break;
                }
            }
        }
    }

    /// 데이터가 로그인한 계정의 것인지 보내기 전에 확인한다. 백업을 되돌렸으면 다른 계정의 숙제일 수 있다.
    /// 어느 계정에도 맞춘 적이 없는 데이터는 그대로 보낸다.
    fn check_account(&self, data: &AppData, known: &mut Known) -> Result<(), Stop> {
        let Some(base) = data.sync_base.as_ref().filter(|base| base.server_id != known.account) else {
            return Ok(());
        };
        let snapshot = self.client.snapshot()?;
        if snapshot.server_id == base.server_id {
            known.account = snapshot.server_id;
            return Ok(());
        }
        let templates = snapshot.templates.and_then(|version| self.client.templates(&version).ok()).map(Box::new);
        let is_new = snapshot.games.is_empty();
        Err(Stop::WrongAccount(Box::new(News::WrongAccount { account: snapshot.server_id, is_new, templates })))
    }

    /// 로컬의 게임을 보낸다. 직전 요청의 답을 받지 못했으면 그것을 함께 알려, 서버가 이미 저장한 이 기기의 값을
    /// 다른 기기의 편집으로 보지 않게 한다.
    fn post(&self, data: &AppData, known: &mut Known) -> Result<SyncResult, Stop> {
        loop {
            // 시작하지도 않은 요청을 답을 잃은 요청으로 적지 않게 한다.
            if self.is_outdated() {
                return Err(Stop::Outdated);
            }
            // 기준점이 바뀌었으면 그 요청의 결과를 이미 받아들인 데이터다.
            let last = known.last.take().filter(|last| last.basis == data.sync_base);
            let (attempt, is_old) = match last {
                // 똑같은 것을 다시 보낸다. 서버가 저장했으면 같은 식별자로 알아본다.
                Some(last) if !last.stored && last.games == data.games => (last, false),
                // 답을 받지 못한 요청이 둘이면 어느 것까지 저장됐는지 하나로는 말할 수 없다. 앞의 것부터 다시 보내 정한다.
                Some(last) if last.prior.is_some() => (last, true),
                last => {
                    let prior = last.map(|last| PriorSync { request_id: last.id, games: last.games });
                    let (basis, games) = (data.sync_base.clone(), data.games.clone());
                    (Attempt { id: new_id(), basis, games, prior, stored: false }, false)
                }
            };
            let old = is_old.then(|| AppData { games: attempt.games.clone(), ..data.clone() });
            let result =
                self.client.sync_with(old.as_ref().unwrap_or(data), Some(attempt.id.clone()), attempt.prior.clone());
            match result {
                Ok(result) => {
                    // 기준점이 그대로면 그 요청은 서버를 바꾸지 않았으므로 기억할 것이 없다.
                    let moved = result.data.sync_base != attempt.basis;
                    known.last = moved.then_some(Attempt { prior: None, stored: true, ..attempt });
                    if !is_old {
                        return Ok(result);
                    }
                }
                Err(failure) => {
                    let refused = matches!(failure.kind, FailureKind::Rejected | FailureKind::Throttled);
                    known.last = match attempt.prior {
                        // 서버가 받지 않은 요청이다. 모르는 것은 여전히 그 앞의 요청이다.
                        Some(prior) if refused => {
                            Some(Attempt { id: prior.request_id, games: prior.games, prior: None, ..attempt })
                        }
                        None if refused => None,
                        prior => Some(Attempt { prior, ..attempt }),
                    };
                    return Err(failure.into());
                }
            }
        }
    }
    /// 볼 때가 되었으면 서버에 있는 위젯의 버전을 알린다. 알아내지 못해도 숙제는 계속 맞춘다.
    fn look(&self, looked: &mut Option<Instant>, report: &impl Fn(News)) -> Result<(), Failure> {
        if looked.is_some_and(|at| at.elapsed() < LOOK) {
            return Ok(());
        }
        match self.client.widget() {
            Ok(version) => report(News::Widget(version)),
            Err(failure) if failure.kind == FailureKind::Cancelled => return Err(failure),
            Err(_) => {}
        }
        *looked = Some(Instant::now());
        Ok(())
    }
}

/// 비밀번호를 토큰으로 바꾼다. 비밀번호는 저장하지 않는다.
pub fn log_in(url: String, user: String, password: String, report: impl FnOnce(News) + Send + 'static) {
    thread::spawn(move || {
        let result = login(&url, &user, &password).and_then(|token| {
            let client = SyncClient::new(&url, &token)?;
            let snapshot = client.snapshot()?;
            let templates = snapshot.templates.as_deref().and_then(|version| client.templates(version).ok());
            let user_id = Some(user).filter(|user| !user.is_empty());
            let settings = SyncSettings { server_url: Some(url), user_id, token: Some(token) };
            Ok(Login { settings, account: snapshot.server_id, is_new: snapshot.games.is_empty(), templates })
        });
        report(News::LoggedIn(result));
    });
}

/// 새 위젯을 받는다. 숙제를 맞추는 연결은 그대로 두고 따로 연결한다.
pub fn download(url: String, token: String, report: impl FnOnce(News) + Send + 'static) {
    thread::spawn(move || {
        let result = SyncClient::new(&url, &token).and_then(|client| client.download_widget());
        report(News::Downloaded(result));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use dobongque_core::Game;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{Receiver, Sender, channel};

    /// 받은 요청의 첫 줄과 본문을 알리고, 시험이 정한 대답을 보내는 서버.
    struct Fake {
        url: String,
        asked: Receiver<(String, String)>,
        answer: Sender<(u32, String)>,
    }

    impl Fake {
        fn new() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let ((ask, asked), (answer, answers)) = (channel(), channel());
            thread::spawn(move || {
                for stream in listener.incoming() {
                    if serve(stream.unwrap(), &ask, &answers).is_none() {
                        return;
                    }
                }
            });
            Self { url, asked, answer }
        }

        fn expect(&self, start: &str) -> String {
            let (line, body) = self.asked.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(line.starts_with(start), "{line}");
            body
        }

        fn reply(&self, status: u32, body: &str) {
            self.answer.send((status, body.into())).unwrap();
        }

        fn snapshot(&self, revision: i64, name: &str) {
            let body = format!(
                r#"{{"serverId":"s","revision":{revision},"periods":true,"games":[{{"Id":"g","Name":"{name}"}}]}}"#
            );
            self.reply(200, &body);
        }
    }

    /// 연결이 끊긴 요청은 건너뛴다. 시험이 끝났으면 None.
    fn serve(stream: TcpStream, ask: &Sender<(String, String)>, answers: &Receiver<(u32, String)>) -> Option<()> {
        let mut reader = BufReader::new(&stream);
        let (mut first, mut length) = (String::new(), 0);
        reader.read_line(&mut first).ok();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) <= 2 {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).ok();
        ask.send((first, String::from_utf8(body).unwrap())).ok()?;
        let (status, body) = answers.recv().ok()?;
        let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        (&stream).write_all((head + &body).as_bytes()).ok();
        Some(())
    }

    fn data(name: &str) -> AppData {
        let game = Game { id: "g".into(), name: name.into(), ..Game::default() };
        AppData { games: vec![game], ..AppData::default() }
    }

    fn heard(news: &Receiver<News>) -> News {
        news.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    #[test]
    fn 서버와_로컬의_변경을_번갈아_맞춘다() {
        let server = Fake::new();
        let (report, news) = channel();
        let link = Link::open(&server.url, "token", move |event| report.send(event).unwrap_or(())).unwrap();
        link.send(1, data("처음"));
        assert!(matches!(heard(&news), News::Syncing));
        assert!(server.expect("POST /api/sync ").contains("처음"));
        server.snapshot(5, "처음");
        // 기준점이 생겼으므로 게임이 같아도 저장할 것이 있다.
        let News::Synced { version: 1, changed: true, data: synced, .. } = heard(&news) else { panic!() };
        assert!(synced.sync_base.is_some());
        // 연결하면 새 위젯이 있는지 한 번 묻는다. 그 뒤에는 한 시간에 한 번이다.
        server.expect("GET /api/widget ");
        server.reply(200, r#"{"version":"9.0.1","size":3}"#);
        assert!(matches!(heard(&news), News::Widget(version) if version.to_string() == "9.0.1"));
        // 시간이 다 되면 같은 번호로 다시 기다린다.
        server.expect("GET /api/sync?wait=5 ");
        server.reply(204, "");
        server.expect("GET /api/sync?wait=5 ");
        // 서버에서 바뀌면 다시 맞춘다. 앞에서 받은 기준점을 함께 보낸다.
        server.snapshot(6, "서버");
        assert!(matches!(heard(&news), News::Syncing));
        let body = server.expect("POST /api/sync ");
        assert!(body.contains("\"serverId\":\"s\"") || body.contains("\"ServerId\":\"s\""), "{body}");
        server.snapshot(6, "서버");
        let News::Synced { data: synced, .. } = heard(&news) else { panic!() };
        assert_eq!(synced.games[0].name, "서버");
        // 기다리는 중에 로컬이 바뀌면 바로 보낸다.
        server.expect("GET /api/sync?wait=6 ");
        link.send(2, data("로컬"));
        assert!(matches!(heard(&news), News::Syncing));
        server.reply(204, "");
        assert!(server.expect("POST /api/sync ").contains("로컬"));
        server.reply(401, "{}");
        // 토큰이 거부되면 다시 시도하지 않고 끝난다.
        assert!(matches!(heard(&news), News::Failed(failure) if failure.kind == FailureKind::Unauthorized));
        assert!(news.recv().is_err());
    }

    #[test]
    fn 숙제를_맞추지_못해도_새_위젯은_알린다() {
        // 이 위젯이 모르는 형식의 답(시작하기 전에 끝나는 일정, 깨진 JSON)과 서버의 거부
        let season = |rest: &str| {
            let task = format!(r#"{{"Id":"t","Name":"행사","Kind":"Season",{rest}}}"#);
            format!(
                r#"{{"serverId":"s","revision":5,"periods":true,"games":[{{"Id":"g","Name":"게임","Tasks":[{task}]}}]}}"#
            )
        };
        let reversed = season(r#""StartDate":"2027-01-02T00:00:00","EndDate":"2027-01-01T00:00:00""#);
        let unknown = season(r#""StartDate":{"next":"format"}"#);
        for (status, body) in [(200, reversed.as_str()), (200, unknown.as_str()), (200, "{"), (400, "{}")] {
            let server = Fake::new();
            let (report, news) = channel();
            let link = Link::open(&server.url, "token", move |event| report.send(event).unwrap_or(())).unwrap();
            link.send(1, data("처음"));
            assert!(matches!(heard(&news), News::Syncing));
            server.expect("POST /api/sync ");
            server.reply(status, body);
            assert!(matches!(heard(&news), News::Failed(failure) if failure.kind == FailureKind::Rejected), "{body}");
            server.expect("GET /api/widget ");
            server.reply(200, r#"{"version":"9.0.1","size":3}"#);
            assert!(matches!(heard(&news), News::Widget(version) if version.to_string() == "9.0.1"));
            // 다시 맞춰 보되 버전은 한 시간에 한 번만 묻는다.
            link.send(2, data("다시"));
            assert!(matches!(heard(&news), News::Syncing));
            server.expect("POST /api/sync ");
            server.reply(status, body);
            assert!(matches!(heard(&news), News::Failed(_)));
            link.send(3, data("또"));
            assert!(matches!(heard(&news), News::Syncing));
            server.expect("POST /api/sync ");
            drop(link);
        }
    }

    #[test]
    fn 버전을_묻는_사이_고친_숙제를_바로_보낸다() {
        let server = Fake::new();
        let (report, news) = channel();
        let link = Link::open(&server.url, "token", move |event| report.send(event).unwrap_or(())).unwrap();
        link.send(1, data("처음"));
        heard(&news);
        server.expect("POST /api/sync ");
        server.reply(400, "{}");
        assert!(matches!(heard(&news), News::Failed(_)));
        server.expect("GET /api/widget ");
        let begun = Instant::now();
        link.send(2, data("로컬"));
        assert!(matches!(heard(&news), News::Syncing));
        assert!(begun.elapsed() < FIRST_RETRY);
        server.reply(200, "{}");
        assert!(server.expect("POST /api/sync ").contains("로컬"));
        // 로그인이 풀렸으면 버전을 묻지 않고 끝난다.
        server.reply(401, "{}");
        assert!(matches!(heard(&news), News::Failed(failure) if failure.kind == FailureKind::Unauthorized));
        assert!(news.recv().is_err() && server.asked.try_recv().is_err());
    }

    #[test]
    fn 템플릿이_바뀌면_다시_받는다() {
        let server = Fake::new();
        let (report, news) = channel();
        let link = Link::open(&server.url, "token", move |event| report.send(event).unwrap_or(())).unwrap();
        let snapshot = |templates: &str| {
            let games = r#""games":[{"Id":"g","Name":"처음"}]"#;
            let body = format!(r#"{{"serverId":"s","revision":5,"periods":true,"templates":"{templates}",{games}}}"#);
            server.reply(200, &body);
        };
        let synced = |version: &str| {
            assert!(matches!(heard(&news), News::Syncing));
            server.expect("POST /api/sync ");
            snapshot(version);
            assert!(matches!(heard(&news), News::Synced { .. }));
        };
        link.send(1, data("처음"));
        // 연결하면 한 번은 받고, 그 뒤에는 버전이 달라질 때만 받는다.
        for (version, count) in [("old", 1), ("new", 2)] {
            synced(version);
            server.expect("GET /api/presets ");
            let games = &Templates::built_in().games[..count];
            server.reply(200, &dobongque_core::json::to_wire(&games));
            let News::Templates(templates) = heard(&news) else { panic!() };
            assert!(templates.version == version && templates.games == games);
            if version == "old" {
                // 올려 둔 위젯이 없거나 이 주소가 없던 서버여도 계속 맞춘다.
                server.expect("GET /api/widget ");
                server.reply(404, "{}");
                server.expect("GET /api/sync?wait=5&templates=old ");
                snapshot("new");
            }
        }
        // 읽을 수 없는 템플릿은 건너뛰고 되풀이해서 받지 않는다.
        server.expect("GET /api/sync?wait=5&templates=new ");
        snapshot("bad");
        synced("bad");
        server.expect("GET /api/presets ");
        server.reply(200, "[{}]");
        server.expect("GET /api/sync?wait=5&templates=bad ");
        drop(link);
        assert!(news.recv().is_err());
    }

    #[test]
    fn 받은_위젯이_올려_둔_것과_같은지_확인한다() {
        let server = Fake::new();
        // SHA-256("abc")
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let get = |size: u32, status: u32, body: &str| {
            let (report, news) = channel();
            download(server.url.clone(), "token".into(), move |event| report.send(event).unwrap_or(()));
            server.expect("GET /api/widget ");
            server.reply(200, &format!(r#"{{"version":"9.0.1","size":{size},"sha256":"{hash}"}}"#));
            server.expect("GET /api/widget/download ");
            server.reply(status, body);
            let News::Downloaded(result) = heard(&news) else { panic!() };
            result.map_err(|failure| failure.kind)
        };
        assert_eq!(get(3, 200, "abc"), Ok(b"abc".to_vec()));
        assert_eq!(get(3, 200, "abc\n주소"), Ok("abc\n주소".into()), "끝에 붙은 주소는 견주지 않는다");
        for (size, body) in [(3, "abd"), (3, "ab"), (4, "abc"), (2, "abc")] {
            assert_eq!(get(size, 200, body), Err(FailureKind::Rejected), "{size} {body}");
        }
        assert_eq!(get(3, 500, "abc"), Err(FailureKind::Unreachable));
    }

    #[test]
    fn 연결이_안_되면_쉬었다가_다시_시도한다() {
        let server = Fake::new();
        let (report, news) = channel();
        let link = Link::open(&server.url, "token", move |event| report.send(event).unwrap_or(())).unwrap();
        link.send(1, data("처음"));
        heard(&news);
        server.expect("POST ");
        server.reply(500, "");
        assert!(matches!(heard(&news), News::Failed(failure) if failure.kind == FailureKind::Unreachable));
        // 쉬는 동안 새 데이터가 오면 바로 다시 보낸다.
        let begun = Instant::now();
        link.send(2, data("다시"));
        assert!(matches!(heard(&news), News::Syncing));
        assert!(server.expect("POST ").contains("다시") && begun.elapsed() < FIRST_RETRY);
        server.snapshot(1, "다시");
        assert!(matches!(heard(&news), News::Synced { version: 2, .. }));
        server.expect("GET ");
        // 연결을 버리면 기다리던 스레드도 바로 끝난다.
        let begun = Instant::now();
        drop(link);
        assert!(news.recv().is_err() && begun.elapsed() < FIRST_RETRY);
    }

    /// `server`와 `basis`까지 맞춘 뒤에 이름을 `name`으로 바꾼 데이터.
    fn based(server: &str, basis: &str, name: &str) -> AppData {
        let base = SyncCheckpoint { server_id: server.into(), games: data(basis).games };
        AppData { sync_base: Some(base), ..data(name) }
    }

    /// 요청의 식별자와, 함께 알린 직전 요청의 식별자.
    fn ids(body: &str) -> (String, Option<String>) {
        let id = |text: &str| {
            let rest = text.split("\"requestid\":\"").nth(1).unwrap();
            rest.split('"').next().unwrap().to_owned()
        };
        let body = body.to_lowercase();
        (id(&body), body.split_once("\"prior\":").map(|(_, prior)| id(prior)))
    }

    #[test]
    fn 다른_계정의_숙제는_보내지_않는다() {
        for (games, empty) in [(r#"[{"Id":"g","Name":"서버"}]"#, false), ("[]", true)] {
            let server = Fake::new();
            let (report, news) = channel();
            let link = Link::open(&server.url, "token", move |event| report.send(event).unwrap_or(())).unwrap();
            link.send(1, based("old", "처음", "처음"));
            assert!(matches!(heard(&news), News::Syncing));
            assert_eq!(server.expect("GET /api/sync "), "");
            server.reply(200, &format!(r#"{{"serverId":"s","revision":5,"periods":true,"games":{games}}}"#));
            let News::WrongAccount { account, is_new, templates } = heard(&news) else { panic!() };
            assert!(account == "s" && is_new == empty && templates.is_none());
            // 스스로 끝나고, 그 뒤에 준 데이터도 보내지 않는다.
            assert!(news.recv().is_err());
            link.send(2, based("old", "처음", "로컬"));
            assert!(server.asked.recv_timeout(Duration::from_millis(100)).is_err());
        }
    }

    #[test]
    fn 계정은_한_번만_확인하고_백업을_되돌리면_다시_본다() {
        let server = Fake::new();
        let (report, news) = channel();
        let link = Link::open(&server.url, "token", move |event| report.send(event).unwrap_or(())).unwrap();
        link.send(1, based("s", "처음", "처음"));
        assert!(matches!(heard(&news), News::Syncing));
        server.expect("GET /api/sync ");
        server.snapshot(5, "처음");
        server.expect("POST /api/sync ");
        server.reply(500, "");
        assert!(matches!(heard(&news), News::Failed(_)));
        link.send(2, based("s", "처음", "로컬"));
        assert!(matches!(heard(&news), News::Syncing));
        server.expect("POST /api/sync ");
        server.reply(500, "");
        assert!(matches!(heard(&news), News::Failed(_)));
        link.send(3, based("old", "처음", "로컬"));
        assert!(matches!(heard(&news), News::Syncing));
        server.expect("GET /api/sync ");
        server.snapshot(5, "처음");
        assert!(matches!(heard(&news), News::WrongAccount { .. }));
    }

    #[test]
    fn 답을_받지_못한_요청을_다음_요청에_알린다() {
        let server = Fake::new();
        let (report, news) = channel();
        let link = Link::open(&server.url, "token", move |event| report.send(event).unwrap_or(())).unwrap();
        link.send(1, based("s", "처음", "하나"));
        heard(&news);
        server.expect("GET /api/sync ");
        server.snapshot(5, "처음");
        let first = server.expect("POST /api/sync ");
        assert_eq!(ids(&first).1, None);
        // 답을 기다리는 사이 또 고쳤다. 서버가 저장했는지는 모른다.
        link.send(2, based("s", "처음", "둘"));
        assert!(matches!(heard(&news), News::Syncing));
        server.snapshot(6, "하나");
        let second = server.expect("POST /api/sync ");
        assert_eq!(ids(&second).1, Some(ids(&first).0));
        assert!(second.to_lowercase().split_once("\"prior\":").unwrap().1.contains("하나"));
        server.reply(500, "");
        assert!(matches!(heard(&news), News::Failed(_)));
        // 똑같은 것은 같은 식별자로 다시 보낸다.
        link.send(2, based("s", "처음", "둘"));
        assert!(matches!(heard(&news), News::Syncing));
        assert_eq!(server.expect("POST /api/sync "), second);
        server.reply(500, "");
        assert!(matches!(heard(&news), News::Failed(_)));
        // 모르는 요청이 둘이 되지 않게, 새로 고친 것보다 먼저 보내 정한다.
        link.send(3, based("s", "처음", "셋"));
        assert!(matches!(heard(&news), News::Syncing));
        assert_eq!(server.expect("POST /api/sync "), second);
        server.snapshot(7, "둘");
        let third = server.expect("POST /api/sync ");
        assert!(third.contains("셋") && ids(&third).1 == Some(ids(&second).0) && ids(&third).0 != ids(&second).0);
        server.snapshot(8, "셋");
        let News::Synced { version: 3, sent, data: synced, .. } = heard(&news) else { panic!() };
        assert_eq!((sent, synced.games[0].name.as_str()), (data("셋").games, "셋"));
    }

    #[test]
    fn 받지_않은_요청은_저장됐을_수_있는_것으로_보지_않는다() {
        let server = Fake::new();
        let (report, news) = channel();
        let link = Link::open(&server.url, "token", move |event| report.send(event).unwrap_or(())).unwrap();
        link.send(1, data("하나"));
        heard(&news);
        let first = server.expect("POST /api/sync ");
        server.reply(500, "");
        assert!(matches!(heard(&news), News::Failed(_)));
        link.send(2, data("둘"));
        heard(&news);
        server.expect("POST /api/sync ");
        server.reply(429, "{}");
        assert!(matches!(heard(&news), News::Failed(_)));
        link.send(3, data("셋"));
        heard(&news);
        let third = server.expect("POST /api/sync ");
        assert!(third.contains("셋") && ids(&third).1 == Some(ids(&first).0));
    }

    #[test]
    fn 답을_보기_전에_만든_데이터에도_직전_요청을_알린다() {
        let server = Fake::new();
        let (report, news) = channel();
        let link = Link::open(&server.url, "token", move |event| report.send(event).unwrap_or(())).unwrap();
        link.send(1, data("하나"));
        heard(&news);
        let first = server.expect("POST /api/sync ");
        server.snapshot(5, "하나");
        assert!(matches!(heard(&news), News::Synced { version: 1, .. }));
        server.expect("GET /api/widget ");
        server.reply(404, "{}");
        server.expect("GET /api/sync?wait=5 ");
        // 화면이 답을 받아들이기 전의 기준점 그대로다.
        link.send(2, data("둘"));
        heard(&news);
        server.reply(204, "");
        let second = server.expect("POST /api/sync ");
        assert_eq!(ids(&second).1, Some(ids(&first).0));
        server.snapshot(6, "둘");
        assert!(matches!(heard(&news), News::Synced { version: 2, .. }));
        server.expect("GET /api/sync?wait=6 ");
        // 답을 받아들인 데이터에는 알릴 것이 없다.
        link.send(3, based("s", "둘", "셋"));
        heard(&news);
        server.reply(204, "");
        assert_eq!(ids(&server.expect("POST /api/sync ")).1, None);
    }
}
