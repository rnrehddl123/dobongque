use dobongque_core::ids::new_id;
use dobongque_core::{DateTime, presets::PRESETS};
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub struct Server {
    root: PathBuf,
    pub key: String,
    pub proxy: &'static str,
    /// 비워 두면 정하지 않은 것과 같다.
    pub signup: &'static str,
    port: Arc<AtomicU16>,
    process: Option<Child>,
}

impl Server {
    /// 폴더만 만들고 아직 시작하지 않는다.
    pub fn new() -> Self {
        let root = std::env::temp_dir().join(format!("dobongque-server-{}", new_id()));
        fs::create_dir_all(root.join("data")).unwrap();
        Self { root, key: new_id() + &new_id(), proxy: "", signup: "", port: Arc::default(), process: None }
    }

    /// `me` 계정을 만들고 시작한다. 그 비밀번호를 함께 돌려준다.
    pub fn with_user() -> (Self, String) {
        let mut server = Self::new();
        let password = server.add_user(&["me"]);
        server.start();
        (server, password)
    }

    pub fn data(&self, name: &str) -> PathBuf {
        self.root.join("data").join(name)
    }

    /// 내려받을 위젯을 두는 폴더. 만들어 두지는 않는다.
    pub fn widgets(&self) -> PathBuf {
        self.root.join("client")
    }

    pub fn files(&self) -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<_> = fs::read_dir(self.data(""))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .map(|path| (path.file_name().unwrap().to_str().unwrap().to_owned(), fs::read(path).unwrap()))
            .collect();
        files.sort();
        files
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_dobongque-server"));
        command
            .args(args)
            .current_dir(&self.root)
            .env("DQ_DATA_DIR", self.data(""))
            .env("DQ_DATA_KEY", &self.key)
            .env("DQ_TRUSTED_PROXY", self.proxy)
            .env("DQ_SIGNUP", self.signup)
            .env("DQ_CLIENT_DIR", self.widgets())
            // 검증은 밖으로 나가지 않는다.
            .env("DQ_NOTIFY", "off")
            .env("DQ_LISTEN", "127.0.0.1:0");
        command
    }

    pub fn start(&mut self) {
        let log = fs::File::options().create(true).append(true).open(self.root.join("log.txt")).unwrap();
        let mut process = self.command(&[]).stdout(Stdio::piped()).stderr(log).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(process.stdout.as_mut().unwrap()).read_line(&mut line).unwrap();
        self.process = Some(process);
        let port = line.trim().strip_prefix("http://127.0.0.1:").and_then(|rest| rest.strip_suffix(" 시작"));
        let port = port.unwrap_or_else(|| panic!("시작하지 못했다: {}", self.log()));
        self.port.store(port.parse().unwrap(), Relaxed);
    }

    /// 전원이 꺼진 것처럼 바로 끝낸다.
    pub fn stop(&mut self) {
        if let Some(mut process) = self.process.take() {
            process.kill().unwrap();
            process.wait().unwrap();
        }
    }

    pub fn log(&self) -> String {
        fs::read_to_string(self.root.join("log.txt")).unwrap()
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port.load(Relaxed))
    }

    /// 성공 여부와, 성공이면 stdout, 실패면 stderr.
    pub fn run(&self, args: &[&str]) -> (bool, String) {
        let output = self.command(args).output().unwrap();
        let ok = output.status.success();
        let (text, other) = if ok { (output.stdout, output.stderr) } else { (output.stderr, output.stdout) };
        assert!(other.is_empty(), "{args:?} {}", String::from_utf8_lossy(&other));
        (ok, String::from_utf8(text).unwrap())
    }

    pub fn user(&self, args: &[&str]) -> Value {
        let (ok, text) = self.run(&[&["user"], args].concat());
        assert!(ok, "{args:?} {text}");
        serde_json::from_str(&text).unwrap()
    }

    pub fn add_user(&self, args: &[&str]) -> String {
        text(&self.user(&[&["add"], args].concat())["password"]).to_owned()
    }

    pub fn client(&self) -> Client {
        Client { port: self.port.clone(), headers: vec![] }
    }

    /// 휴대폰처럼 쿠키로 로그인한다.
    pub fn login(&self, id: &str, password: &str) -> Client {
        let reply = self.client().send("POST", "/api/login", Some(&json!({ "id": id, "password": password })));
        assert_eq!(reply.status, 204, "{}", reply.text());
        let cookie = reply.header("set-cookie").unwrap().split(';').next().unwrap().to_owned();
        self.client().with("Cookie", cookie).with("Sec-Fetch-Site", "same-origin")
    }

    /// 위젯처럼 토큰을 받는다.
    pub fn token(&self, id: &str, password: &str) -> String {
        let body = json!({ "id": id, "password": password });
        text(&self.client().ok("POST", "/api/login?token=true", body)["token"]).to_owned()
    }

    pub fn agent(&self, id: &str, password: &str) -> Client {
        self.client().bearer(&self.token(id, password))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// 요청마다 새로 연결하는 가장 단순한 HTTP 클라이언트.
#[derive(Clone)]
pub struct Client {
    port: Arc<AtomicU16>,
    headers: Vec<(&'static str, String)>,
}

pub struct Reply {
    pub status: u16,
    headers: String,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut lines = self.headers.lines().filter_map(|line| line.split_once(": "));
        lines.find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value)
    }

    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.body).unwrap()
    }
}

impl Client {
    pub fn with(&self, name: &'static str, value: impl Into<String>) -> Self {
        let mut client = self.clone();
        client.headers.push((name, value.into()));
        client
    }

    pub fn bearer(&self, token: &str) -> Self {
        self.with("Authorization", format!("Bearer {token}"))
    }

    pub fn raw(&self, method: &str, path: &str, body: &str) -> Reply {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port.load(Relaxed))).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(40))).unwrap();
        let mut request = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\n");
        let given = |name: &str| self.headers.iter().any(|(key, _)| *key == name);
        if !given("Host") {
            request += "Host: 127.0.0.1\r\n";
        }
        if !body.is_empty() && !given("Content-Type") {
            request += "Content-Type: application/json\r\n";
        }
        for (name, value) in &self.headers {
            request += &format!("{name}: {value}\r\n");
        }
        request += &format!("Content-Length: {}\r\n\r\n{body}", body.len());
        stream.write_all(request.as_bytes()).unwrap();
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply).unwrap();
        let end = reply.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let headers = String::from_utf8(reply[..end].to_vec()).unwrap();
        Reply { status: headers[9..12].parse().unwrap(), headers, body: reply[end + 4..].to_vec() }
    }

    pub fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Reply {
        self.raw(method, path, &body.map(Value::to_string).unwrap_or_default())
    }

    fn expect(&self, method: &str, path: &str, body: Value, status: u16) -> Reply {
        let reply = self.send(method, path, (!body.is_null()).then_some(&body));
        assert_eq!(reply.status, status, "{method} {path} {}", reply.text());
        reply
    }

    pub fn get(&self, path: &str) -> Value {
        self.ok("GET", path, Value::Null)
    }

    pub fn ok(&self, method: &str, path: &str, body: Value) -> Value {
        serde_json::from_slice(&self.expect(method, path, body, 200).body).unwrap()
    }

    pub fn post(&self, path: &str) -> Value {
        self.ok("POST", path, Value::Null)
    }

    /// 본문 없이 204로 끝나는 요청.
    pub fn done(&self, method: &str, path: &str, body: Value) {
        assert!(self.expect(method, path, body, 204).body.is_empty());
    }

    /// 실패 응답의 한국어 설명.
    pub fn fail(&self, method: &str, path: &str, body: Value, status: u16) -> String {
        let reply = self.expect(method, path, body, status);
        let answer: Value = serde_json::from_slice(&reply.body).unwrap();
        assert_eq!(keys(&answer), "error");
        assert!(text(&answer["error"]).contains(|c: char| ('가'..='힣').contains(&c)));
        text(&answer["error"]).to_owned()
    }

    /// 게임과 숙제를 하나씩 만들고 그 주소를 돌려준다.
    pub fn seed(&self) -> (String, String) {
        let state = self.ok("POST", "/api/games", json!({ "name": "가나다" }));
        let game = format!("/api/games/{}", text(&state["games"][0]["id"]));
        let state = self.ok("POST", &format!("{game}/tasks"), json!({ "name": "도전", "kind": "Weekly", "target": 3 }));
        (game, format!("/api/tasks/{}", text(&state["games"][0]["tasks"][0]["id"])))
    }
}

pub fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_else(|| panic!("글자가 아니다: {value}"))
}

/// 객체의 항목 이름을 가나다순으로 이은 것.
pub fn keys(value: &Value) -> String {
    value.as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>().join(" ")
}

pub fn revision(state: &Value) -> i64 {
    state["revision"].as_i64().unwrap()
}

/// API의 시각에서 +09:00을 뗀 한국 시각.
pub fn time(value: &Value) -> DateTime {
    DateTime::parse(text(value).strip_suffix("+09:00").unwrap()).unwrap()
}

pub fn day(date: DateTime) -> String {
    date.date().to_string()[..10].to_owned()
}

/// 다른 스레드에서 일하는 동안 끝났는지 볼 수 있게 한다.
pub fn background<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> std::thread::JoinHandle<(T, Duration)> {
    std::thread::spawn(move || {
        let started = Instant::now();
        (work(), started.elapsed())
    })
}

pub fn preset_count() -> usize {
    PRESETS.len()
}
