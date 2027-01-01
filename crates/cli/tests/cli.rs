//! 문서의 명령 예제를 두 PowerShell에서 실제로 실행한다. 출력 인코딩과 인수 전달이 서로 다르다.

use dobongque_core::client::SyncSettings;
use dobongque_core::ids::new_id;
use dobongque_core::ops::TaskOptions;
use dobongque_core::templates::Templates;
use dobongque_core::{DateTime, TaskKind};
use serde_json::{Value, json};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;

#[track_caller]
fn check(shell: &str) {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/CliChecks.ps1");
    let output = Command::new(shell).args(["-NoProfile", "-File", script, "-Exe", env!("CARGO_BIN_EXE_dq")]).output();
    let output = output.unwrap_or_else(|e| panic!("{shell}을 실행할 수 없다. {e}"));
    let text = [output.stdout, output.stderr].map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).concat();
    assert!(output.status.success(), "{text}");
}

#[test]
fn Windows_PowerShell에서_동작한다() {
    check("powershell.exe");
}

#[test]
fn PowerShell_7에서_동작한다() {
    check("pwsh.exe");
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("dobongque-cli-{}", new_id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// 종료 코드가 0이면 stdout, 아니면 stderr의 JSON. 토큰은 어디에도 나오지 않아야 한다.
    fn run(&self, args: &[&str]) -> Result<Value, String> {
        let output =
            Command::new(env!("CARGO_BIN_EXE_dq")).arg("--data").arg(self.0.join("data.json")).args(args).output();
        let output = output.unwrap();
        let ok = output.status.success();
        let (text, other) = if ok { (output.stdout, output.stderr) } else { (output.stderr, output.stdout) };
        assert!(other.is_empty() && text.is_ascii() && !String::from_utf8_lossy(&text).contains("secret"));
        let reply: Value = serde_json::from_slice(&text).unwrap();
        if ok { Ok(reply) } else { Err(reply["error"].as_str().unwrap().to_owned()) }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn 위젯의_로그인으로_API를_부른다() {
    let folder = Folder::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let settings = SyncSettings {
        server_url: Some(format!("http://{}", listener.local_addr().unwrap())),
        user_id: None,
        token: Some("secret".into()),
    };
    settings.save(&folder.0.join("data.json")).unwrap();
    let body = folder.0.join("body.json");
    // PowerShell 5가 붙이는 BOM도 읽는다.
    fs::write(&body, "\u{FEFF}{\"name\":\"새 던전\"}").unwrap();
    let body = body.to_str().unwrap();
    let edit = ["api", "--method", "post", "--path", "/api/presets/harbor/tasks", "--file", body];

    // 미리보기와 막아 둔 주소는 서버에 보내지 않는다.
    let shown = folder.run(&[&["--dry-run"][..], &edit].concat()).unwrap();
    assert_eq!(shown["result"], json!({ "method": "POST", "path": edit[4], "body": { "name": "새 던전" } }));
    for path in [
        "/api/login?token=true",
        "/api/logout",
        "/api/password",
        "/api/sync",
        "/apix",
        "http://a/api",
        "/api/가",
        // 막아 둔 주소를 다르게 적은 것
        "/api//sync",
        "/api/%73ync",
        "/api/./sync",
        "/api/state/../sync",
        "/api/state/%2E%2e/sync",
        "/api/state\\..\\sync",
    ] {
        assert!(folder.run(&["api", "--path", path]).is_err(), "{path}");
    }
    assert!(folder.run(&["api", "--path", "/api/state", "--file", body]).is_err());
    assert!(folder.run(&["api", "--path", "/api/state", "--game", "g"]).is_err());

    let server = std::thread::spawn(move || {
        let answers = [
            (200, "{\"name\":\"달빛 항구😀\"}"),
            (204, ""),
            (403, "{\"error\":\"관리자만 고칠 수 있습니다.\"}"),
            (502, "<html>"),
        ];
        answers.map(|(status, answer)| {
            let (mut stream, _) = listener.accept().unwrap();
            let (mut request, mut part) = (Vec::new(), [0; 4096]);
            loop {
                let read = stream.read(&mut part).unwrap();
                request.extend_from_slice(&part[..read]);
                let text = String::from_utf8_lossy(&request).into_owned();
                let done = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
                    let head = head.to_ascii_lowercase();
                    let length = head.split("content-length: ").nth(1).and_then(|rest| rest.lines().next());
                    body.len() >= length.map_or(0, |length| length.parse().unwrap())
                });
                if done {
                    let length = answer.len();
                    let reply = format!("HTTP/1.1 {status} X\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
                    stream.write_all((reply + answer).as_bytes()).unwrap();
                    return text;
                }
            }
        })
    });
    let got = folder.run(&edit).unwrap();
    assert_eq!(got, json!({ "result": { "name": "달빛 항구😀" }, "dryRun": false, "saved": true }));
    let gone = folder.run(&["api", "--method", "DELETE", "--path", "/api/presets/harbor"]).unwrap();
    assert_eq!(gone, json!({ "result": null, "dryRun": false, "saved": true }));
    assert_eq!(folder.run(&["api", "--path", "/api/state?wait=1"]).unwrap_err(), "관리자만 고칠 수 있습니다.");
    assert!(folder.run(&["api", "--path", "/api"]).unwrap_err().contains("502"));
    let asked = server.join().unwrap();
    assert!(
        asked[0].starts_with("POST /api/presets/harbor/tasks HTTP") && asked[0].ends_with("{\"name\":\"새 던전\"}")
    );
    assert!(
        asked[1].starts_with("DELETE /api/presets/harbor HTTP") && asked[2].starts_with("GET /api/state?wait=1 HTTP")
    );
    assert!(asked.iter().all(|request| request.contains("Authorization: Bearer secret\r\n")));
    // 숙제 파일은 만들지 않는다.
    assert!(!folder.0.join("data.json").exists());
}

#[test]
fn 서버에서_받은_템플릿을_쓴다() {
    let folder = Folder::new();
    let mut templates = Templates::built_in().clone();
    let now = DateTime::day(2026, 12, 24);
    templates.add_task("harbor", TaskOptions::new("새 던전", TaskKind::Weekly), now).unwrap();
    templates.move_game("harbor", 0).unwrap();
    templates.save(&folder.0.join("data.json")).unwrap();
    let presets = folder.run(&["presets"]).unwrap();
    let count = presets["result"][0]["tasks"].as_array().unwrap().len();
    let game = folder.run(&["preset-add", "--preset", "harbor"]).unwrap();
    assert_eq!(game["result"]["tasks"].as_array().unwrap().len(), count);
    assert_eq!(count, Templates::built_in().find("harbor").unwrap().tasks.len() + 1);
}
