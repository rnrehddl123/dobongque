use crate::support::*;
use serde_json::{Value, json};
use std::fs;

const NONE: Value = Value::Null;

#[test]
fn 계정을_만들고_바꾸고_지운다() {
    let mut server = Server::new();
    assert_eq!(server.user(&["list"]), json!({ "users": [] }));
    server.start();
    assert!(server.log().contains("user add"), "계정이 없으면 만드는 방법을 알린다");
    server.client().fail("POST", "/api/login", json!({ "id": "friend", "password": "x" }), 401);

    // 서버가 켜진 채로 바꿔도 바로 적용된다.
    let first = server.add_user(&["Friend"]);
    let list = server.user(&["list"]);
    assert_eq!((&list["users"][0]["id"], keys(&list["users"][0]).as_str()), (&json!("friend"), "admin created id"));
    let friend = server.agent("friend", &first);
    friend.seed();

    let reset = server.user(&["reset", "friend"]);
    let second = text(&reset["password"]);
    friend.fail("GET", "/api/state", NONE, 401);
    server.client().fail("POST", "/api/login", json!({ "id": "friend", "password": first }), 401);
    let friend = server.agent("friend", second);
    assert_eq!(friend.get("/api/state")["games"].as_array().unwrap().len(), 1, "비밀번호를 바꿔도 숙제는 남는다");

    assert_eq!(server.user(&["remove", "friend"]), json!({ "id": "friend", "removed": true }));
    friend.fail("GET", "/api/state", NONE, 401);
    assert!(server.files().iter().all(|(name, _)| !name.starts_with("user-")), "숙제 파일도 지운다");
    let third = server.add_user(&["friend"]);
    let friend = server.agent("friend", &third);
    assert_eq!(friend.get("/api/state")["games"], json!([]), "같은 아이디를 다시 만들어도 예전 숙제가 나오지 않는다");

    for args in [
        &["add", "friend"][..],
        &["add", "a"],
        &["add", "친구"],
        &["add", "../x"],
        &["reset", "none"],
        &["remove", "none"],
        &["add", "new", "--old-data"],
        &["add"],
        &["wrong"],
        &[],
    ] {
        let (ok, message) = server.run(&[&["user"], args].concat());
        let error: Value = serde_json::from_str(&message).unwrap();
        assert!(!ok && keys(&error) == "error" && message.is_ascii(), "{args:?} {message}");
    }
    assert_eq!(server.user(&["list"])["users"].as_array().unwrap().len(), 1);
}

#[test]
fn 웹에서_가입한다() {
    let (mut server, _) = Server::with_user();
    let guest = server.client();
    let who = |id: &str, password: &str| json!({ "id": id, "password": password });
    let reply = guest.send("POST", "/api/signup", Some(&who(" Friend ", "친구의 비밀번호")));
    let cookie = reply.header("set-cookie").unwrap().split(';').next().unwrap().to_owned();
    assert!(reply.status == 204 && cookie.len() > 64);
    // 바로 로그인되어 있고, 숙제는 비어 있으며 관리자가 아니다.
    let state = guest.with("Cookie", cookie).get("/api/state");
    assert_eq!((&state["games"], &state["admin"]), (&json!([]), &json!(false)));
    server.login("friend", "친구의 비밀번호").seed();
    let token = guest.ok("POST", "/api/signup?token=true", who("agent", "또 다른 비밀번호"));
    guest.bearer(text(&token["token"])).get("/api/state");
    assert_eq!(server.user(&["list"])["users"].as_array().unwrap().len(), 3);

    // 이미 있는 아이디는 비밀번호를 바꾸거나 로그인시키지 않는다.
    guest.fail("POST", "/api/signup", who("ME", "빼앗을 비밀번호"), 409);
    guest.fail("POST", "/api/login", who("me", "빼앗을 비밀번호"), 401);
    for (id, password) in
        [("a", "충분히 긴 비밀번호"), ("친구", "충분히 긴 비밀번호"), ("../x", "충분히 긴 비밀번호"), ("new", "짧다")]
    {
        guest.fail("POST", "/api/signup", who(id, password), 400);
    }
    guest.fail("POST", "/api/signup", json!({ "id": "new", "password": "충분히 긴 비밀번호", "admin": true }), 400);
    guest.with("Origin", "https://other.example").fail("POST", "/api/signup", who("new", "충분히 긴 비밀번호"), 403);

    // 모양이 맞는 요청은 이미 세 번 보냈다. 한 주소에서 한 시간에 열 번까지만 받는다.
    for _ in 3..10 {
        guest.fail("POST", "/api/signup", who("me", "충분히 긴 비밀번호"), 409);
    }
    guest.fail("POST", "/api/signup", who("new", "충분히 긴 비밀번호"), 429);
    assert_eq!(server.user(&["list"])["users"].as_array().unwrap().len(), 3);

    server.stop();
    server.signup = "off";
    server.start();
    server.client().fail("POST", "/api/signup", who("new", "충분히 긴 비밀번호"), 403);
    server.login("friend", "친구의 비밀번호");
}

#[test]
fn 서로의_숙제를_보거나_고칠_수_없다() {
    let (server, password) = Server::with_user();
    let friend = server.add_user(&["friend"]);
    let (me, friend) = (server.agent("me", &password), server.agent("friend", &friend));
    let (game, task) = me.seed();
    assert_eq!(friend.get("/api/state")["games"], json!([]));
    assert_ne!(friend.get("/api/sync")["serverId"], me.get("/api/sync")["serverId"]);
    friend.fail("POST", &format!("{task}/count"), json!({ "count": 1 }), 400);
    friend.fail("PATCH", &game, json!({ "name": "훔친 게임" }), 400);
    friend.fail("DELETE", &game, NONE, 400);
    friend.post("/api/presets/puzzle");
    let mine = me.get("/api/state");
    assert_eq!((mine["games"].as_array().unwrap().len(), &mine["games"][0]["name"]), (1, &json!("가나다")));

    // 한 사람이 로그아웃하거나 지워져도 다른 사람은 그대로다.
    server.user(&["remove", "friend"]);
    friend.fail("GET", "/api/state", NONE, 401);
    me.get("/api/state");
}

#[test]
fn 다른_탭에서_계정이_바뀌면_옛_화면의_요청은_거부한다() {
    let (server, password) = Server::with_user();
    let first = server.login("me", &password);
    let state = first.get("/api/state");
    let id = text(&state["accountId"]);
    let same = server.login("me", &password).with("X-DobongQue-Account", id);
    assert_eq!(same.get("/api/state")["accountId"], id);
    let friend = server.login("friend", &server.add_user(&["friend"]));
    let stale = friend.with("X-DobongQue-Account", id);
    stale.fail("GET", "/api/state", Value::Null, 401);
    stale.fail("POST", "/api/games", json!({ "name": "이전 계정의 게임" }), 401);
    stale.fail("POST", "/api/logout", Value::Null, 401);
    assert_eq!(friend.get("/api/state")["games"], json!([]));
    server.user(&["remove", "me"]);
    let again = server.login("me", &server.add_user(&["me"]));
    assert_ne!(again.get("/api/state")["accountId"], id);
}

#[test]
fn 기다리던_로그인이_풀리면_바뀐_내용을_보내지_않는다() {
    let (server, password) = Server::with_user();
    let (phone, pc) = (server.login("me", &password), server.agent("me", &password));
    let polls = ["/api/state?wait=0", "/api/sync?wait=0"].map(|path| {
        let client = phone.clone();
        background(move || client.raw("GET", path, ""))
    });
    std::thread::sleep(std::time::Duration::from_millis(200));
    phone.done("POST", "/api/logout", Value::Null);
    pc.ok("POST", "/api/games", json!({ "name": "비공개" }));
    for poll in polls {
        let reply = poll.join().unwrap().0;
        assert_eq!(reply.status, 401);
        assert!(!reply.text().contains("비공개"));
    }
}

#[test]
fn 비밀번호를_바꾸면_다른_기기가_끊긴다() {
    let (server, password) = Server::with_user();
    let (phone, pc) = (server.login("me", &password), server.agent("me", &password));
    let friend = server.add_user(&["friend"]);
    let friend = server.agent("friend", &friend);
    phone.seed();
    let change = |current: &str, next: &str| json!({ "current": current, "password": next });
    phone.fail("POST", "/api/password", change("틀린 비밀번호", "새로운 비밀번호"), 400);
    phone.fail("POST", "/api/password", change(&password, "짧다"), 400);
    phone.fail("POST", "/api/password", json!({ "password": "새로운 비밀번호" }), 400);
    phone.with("Origin", "https://other.example").fail(
        "POST",
        "/api/password",
        change(&password, "새로운 비밀번호"),
        403,
    );
    pc.get("/api/state");
    phone.done("POST", "/api/password", change(&password, "새로운 비밀번호"));
    assert_eq!(phone.get("/api/state")["games"].as_array().unwrap().len(), 1, "바꾼 기기는 그대로 쓴다");
    pc.fail("GET", "/api/state", NONE, 401);
    friend.get("/api/state");
    server.client().fail("POST", "/api/login", json!({ "id": "me", "password": password }), 401);
    server.agent("me", "새로운 비밀번호").get("/api/state");
}

#[test]
fn 저장한_파일에서_내용을_알아볼_수_없다() {
    let (mut server, password) = Server::with_user();
    let token = server.token("me", &password);
    let me = server.client().bearer(&token);
    me.ok("POST", "/api/games", json!({ "name": "SecretGame" }));
    me.ok("POST", "/api/games", json!({ "name": "비밀 게임" }));
    server.stop();
    let files = server.files();
    let names: Vec<_> = files.iter().map(|(name, _)| name.as_str()).collect();
    assert!(
        matches!(names[..], ["accounts.enc", "accounts.lock", "sessions.enc", user] if user.ends_with(".enc")),
        "{names:?}"
    );
    for (name, bytes) in &files {
        for secret in ["SecretGame", "비밀 게임", &password, &token, "argon2", "\"me\"", "games"] {
            assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()), "{name}에 {secret}이 보인다");
        }
    }

    // 키가 다르면 새로 시작하지 않고 멈추며, 원래 키로는 그대로 열린다.
    let key = std::mem::replace(&mut server.key, "0".repeat(64));
    let (ok, message) = server.run(&[]);
    assert!(!ok && message.contains("DQ_DATA_KEY"), "{message}");
    assert_eq!(server.files(), files);
    server.key = key;
    server.start();
    assert_eq!(me.get("/api/state")["games"].as_array().unwrap().len(), 2);
}

#[test]
fn 손상되거나_뒤바뀐_파일을_거부한다() {
    let (mut server, password) = Server::with_user();
    let friend = server.add_user(&["friend"]);
    server.agent("me", &password).seed();
    server.agent("friend", &friend).post("/api/presets/puzzle");
    server.stop();
    let users: Vec<_> = server.files().into_iter().filter(|(name, _)| name.starts_with("user-")).collect();
    assert_eq!(users.len(), 2);

    // 서로의 파일을 바꿔 놓아도 남의 숙제가 열리지 않는다.
    fs::write(server.data(&users[0].0), &users[1].1).unwrap();
    let mut broken = users[1].1.clone();
    *broken.last_mut().unwrap() ^= 1;
    fs::write(server.data(&users[1].0), &broken).unwrap();
    server.start();
    for (id, password) in [("me", &password), ("friend", &friend)] {
        let client = server.agent(id, password);
        assert!(!client.fail("GET", "/api/state", NONE, 500).contains("enc"), "이유는 서버 기록에만 남긴다");
        client.fail("POST", "/api/presets/harbor", NONE, 500);
    }
    assert!(server.log().contains("열 수 없습니다"));
    assert_eq!(fs::read(server.data(&users[1].0)).unwrap(), broken, "덮어쓰지 않는다");

    server.stop();
    let mut accounts = fs::read(server.data("accounts.enc")).unwrap();
    accounts[40] ^= 1;
    fs::write(server.data("accounts.enc"), accounts).unwrap();
    assert!(!server.run(&[]).0, "계정 목록이 손상되면 시작하지 않는다");
}

#[test]
fn 계정이_없던_이전_버전의_데이터를_옮긴다() {
    let mut server = Server::new();
    let old = json!({
        "serverId": "0123456789abcdef0123456789abcdef", "revision": 41,
        "games": [{ "id": "g", "presetId": "harbor", "name": "달빛 항구", "resetTime": "05:00", "weeklyResetDay": "Monday",
            "monthlyResetTime": null, "biweeklyAnchor": null, "collapsed": false,
            "tasks": [{ "id": "t", "name": "주간 보스", "kind": "Weekly", "isOptional": false, "resetTimeOverride": null,
                "biweeklyAnchor": null, "startDate": null, "endDate": null, "sourceKey": null, "sourceUrl": null,
                "doneAt": null, "target": 3, "count": 2, "countedAt": "2999-12-23T09:00:00.1234567" }] }],
        "deleted": ["gone"], "nextBoundary": "2999-12-24T05:00:00"
    });
    fs::write(server.data("data.json"), old.to_string()).unwrap();
    fs::write(server.data("sessions.json"), "{}").unwrap();
    server.start();
    assert!(server.log().contains("--old-data"), "옮기는 방법을 알린다");
    let password = server.add_user(&["me", "--old-data"]);
    assert!(!server.data("data.json").exists() && !server.data("sessions.json").exists(), "평문을 남기지 않는다");
    let me = server.agent("me", &password);
    let sync = me.get("/api/sync");
    assert_eq!(
        (&sync["serverId"], &sync["revision"], &sync["games"][0]["tasks"][0]["count"]),
        (&old["serverId"], &json!(41), &json!(2))
    );
    assert_eq!(sync["games"][0]["tasks"][0]["countedAt"], "2999-12-23T09:00:00.1234567");
    // 삭제 기록도 따라온다.
    let revive =
        json!({ "games": [{ "id": "g", "name": "달빛 항구", "tasks": [{ "id": "gone", "name": "지운 숙제" }] }] });
    let after = me.ok("POST", "/api/sync", revive);
    assert_eq!(
        after["games"][0]["tasks"].as_array().unwrap().iter().map(|t| text(&t["id"])).collect::<Vec<_>>(),
        ["t"]
    );

    fs::write(server.data("data.json"), "{\"revision\":1}").unwrap();
    let (ok, _) = server.run(&["user", "add", "second", "--old-data"]);
    assert!(!ok && server.data("data.json").exists(), "읽지 못한 원본은 지우지 않는다");
    assert_eq!(server.user(&["list"])["users"].as_array().unwrap().len(), 1, "실패하면 계정도 만들지 않는다");
}

#[test]
fn 잘못된_설정으로_시작하지_않는다() {
    let server = Server::new();
    for (name, value) in [
        ("DQ_DATA_KEY", ""),
        ("DQ_DATA_KEY", "짧은 키"),
        ("DQ_DATA_KEY", &"g".repeat(64)),
        ("DQ_TRUSTED_PROXY", "proxy"),
        ("DQ_LISTEN", "8080"),
        ("DQ_SIGNUP", "maybe"),
    ] {
        let output = server.command(&[]).env(name, value).output().unwrap();
        let message = String::from_utf8(output.stderr).unwrap();
        assert!(!output.status.success() && output.stdout.is_empty() && message.contains(name), "{name} {message}");
    }
}
