use crate::support::*;
use homework_core::DateTime;
use homework_core::clock::last_daily;
use homework_core::time::{HOUR, SECOND};
use serde_json::{Value, json};
use std::fs;
use std::io::Read;
use std::time::Duration;

const NONE: Value = Value::Null;

#[test]
fn 로그인하지_않으면_모두_거부한다() {
    let (server, password) = Server::with_user();
    let guest = server.client();
    let reads = [
        "/api",
        "/api/",
        "/api/state",
        "/api/state?wait=0",
        "/api/sync",
        "/api/presets",
        "/api/widget",
        "/api/widget/download",
        "/api/notifications",
        "/api/calendar",
        "/api/codes/status",
        "/api/unknown",
    ];
    let writes = [
        "/api/logout",
        "/api/password",
        "/api/games",
        "/api/sync",
        "/api/events",
        "/api/upgrade",
        "/api/tasks/x/count",
        "/api/games/x/complete",
        "/api/games/x/clear",
        "/api/games/x/mark",
        "/api/games/x/tasks",
        "/api/tasks/restore",
        "/api/notifications/test",
        "/api/calendar",
    ];
    for path in reads {
        guest.fail("GET", path, NONE, 401);
    }
    for path in writes {
        guest.fail("POST", path, NONE, 401);
    }
    guest.fail("DELETE", "/api/games/x", NONE, 401);
    guest.fail("DELETE", "/api/events/ended", NONE, 401);
    guest.fail("PATCH", "/api/tasks/x", json!({ "name": "x" }), 401);

    let token = server.token("me", &password);
    guest.bearer(&token).get("/api/state");
    // 쿠키와 토큰은 서로 바꿔 쓸 수 없다.
    guest.with("Cookie", format!("hw_session={token}")).fail("GET", "/api/state", NONE, 401);
    for wrong in ["", "x", &"0".repeat(64), &token[1..]] {
        guest.bearer(wrong).fail("GET", "/api/state", NONE, 401);
    }
    guest.with("Authorization", format!("Basic {token}")).fail("GET", "/api/state", NONE, 401);
    // 없는 주소는 로그인한 뒤에만 알려 준다.
    guest.bearer(&token).fail("GET", "/api/unknown", NONE, 404);
    guest.bearer(&token).fail("PUT", "/api/state", NONE, 404);
}

#[test]
fn 정적_파일을_캐시하고_압축한다() {
    let (server, _) = Server::with_user();
    let guest = server.client();
    assert_eq!(guest.get("/health"), json!({ "status": "ok" }));
    for (path, file) in [
        ("/", "index.html"),
        ("/index.html", "index.html"),
        ("/app.js", "app.js"),
        ("/sw.js", "sw.js"),
        ("/style.css", "style.css"),
        ("/manifest.webmanifest", "manifest.webmanifest"),
        ("/app-192.png", "app-192.png"),
    ] {
        let source = fs::read(format!("{}/../../web/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let plain = guest.raw("GET", path, "");
        assert!(plain.status == 200 && plain.body == source && plain.header("content-encoding").is_none(), "{path}");
        let image = path.ends_with(".png");
        assert_eq!(plain.header("cache-control"), Some(if image { "public, max-age=86400" } else { "no-cache" }));
        assert_eq!(plain.header("x-content-type-options"), Some("nosniff"));
        assert_eq!(plain.header("x-frame-options"), Some("DENY"));
        let policy = plain.header("content-security-policy").unwrap();
        assert!(policy.starts_with("default-src 'none'; script-src 'self';") && !policy.contains("unsafe"), "{policy}");

        let etag = plain.header("etag").unwrap();
        let known = guest.with("If-None-Match", etag).raw("GET", path, "");
        assert!(known.status == 304 && known.body.is_empty() && known.header("etag") == Some(etag));
        assert_eq!(guest.with("If-None-Match", "\"other\"").raw("GET", path, "").status, 200);
        let head = guest.raw("HEAD", path, "");
        assert!(head.status == 200 && head.body.is_empty());
        assert_eq!(head.header("content-length"), Some(source.len().to_string().as_str()));

        let packed = guest.with("Accept-Encoding", "gzip, deflate, br").raw("GET", path, "");
        assert_eq!(packed.header("content-encoding"), (!image).then_some("gzip"));
        if !image {
            assert!(
                packed.body.len() < source.len() && unzip(&packed.body) == source && packed.header("vary").is_some()
            );
        }
    }
    for path in ["/missing", "/icons", "/icons/", "/../Cargo.toml", "/%2e%2e/Cargo.toml", "/data/accounts.enc"] {
        assert_eq!(guest.raw("GET", path, "").status, 404, "{path}");
    }
    assert_eq!(guest.raw("POST", "/", "").status, 405);
}

#[test]
fn 위젯을_내려받는다() {
    let (server, password) = Server::with_user();
    let me = server.login("me", &password);
    me.fail("GET", "/api/widget", NONE, 404);
    // 서버가 켜진 채로 넣어도 된다. 숫자로 견주어 가장 새것을 준다.
    fs::create_dir(server.widgets()).unwrap();
    me.fail("GET", "/api/widget/download", NONE, 404);
    let put = |name: &str, bytes: &[u8]| fs::write(server.widgets().join(name), bytes).unwrap();
    put("HomeworkWidget-2.9.0.exe", b"old");
    put("HomeworkWidget-2.10.0.exe", b"MZ\0new");
    for other in ["HomeworkWidget-9.0.0.exe.part", "HomeworkWidget-x.exe", "HomeworkWidget.exe", "hw-9.0.0.exe"] {
        put(other, b"other");
    }
    fs::create_dir(server.widgets().join("HomeworkWidget-9.9.9.exe")).unwrap();
    let hash = "b85ba0bf455eb6c1e0b6a2d4b6017940eac8bf3a334abedb733733410a6181be";
    assert_eq!(me.get("/api/widget"), json!({ "version": "2.10.0", "size": 6, "sha256": hash }));
    let file = me.raw("GET", "/api/widget/download", "");
    assert!(file.status == 200 && file.body.starts_with(b"MZ\0new"));
    // 받은 파일은 받은 곳의 주소를 안다.
    let origin = |body: &[u8]| {
        let path = server.data("received.exe");
        fs::write(&path, body).unwrap();
        let url = homework_core::origin::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        url
    };
    assert_eq!(origin(&file.body).as_deref(), Some("http://127.0.0.1"));
    let named = me.with("Host", "home.example:8080").raw("GET", "/api/widget/download", "");
    assert_eq!(origin(&named.body).as_deref(), Some("http://home.example:8080"));
    let odd = me.with("Host", "u:p@home.example").raw("GET", "/api/widget/download", "");
    assert_eq!(origin(&odd.body), None);
    assert_eq!(file.header("content-disposition"), Some("attachment; filename=\"HomeworkWidget.exe\""));
    assert_eq!(file.header("content-type"), Some("application/octet-stream"));
    fs::remove_file(server.widgets().join("HomeworkWidget-2.10.0.exe")).unwrap();
    assert_eq!(me.get("/api/widget")["version"], "2.9.0", "빼면 이전 것으로 돌아간다");
}

fn unzip(bytes: &[u8]) -> Vec<u8> {
    let mut plain = Vec::new();
    flate2::read::GzDecoder::new(bytes).read_to_end(&mut plain).unwrap();
    plain
}

#[test]
fn 쿠키와_다른_출처의_요청() {
    let (server, password) = Server::with_user();
    let body = json!({ "id": " ME ", "password": password });
    // 믿는 프록시를 정하지 않았으면 전달 헤더를 무시한다.
    let forwarded = server.client().with("X-Forwarded-Proto", "https").with("X-Forwarded-For", "8.8.8.8");
    let login = forwarded.send("POST", "/api/login", Some(&body));
    let cookie = login.header("set-cookie").unwrap().to_owned();
    assert_eq!(login.status, 204);
    for part in ["hw_session=", "Max-Age=2592000", "Path=/api", "HttpOnly", "SameSite=Strict"] {
        assert!(cookie.contains(part), "{cookie}");
    }
    assert!(!cookie.contains("Secure"));
    assert_eq!(login.header("cache-control"), Some("no-store"));
    assert_eq!(login.header("strict-transport-security"), None);
    assert!(login.header("permissions-policy").unwrap().contains("camera=()"));

    let me = server.client().with("Cookie", format!("other=1; {}", cookie.split(';').next().unwrap()));
    me.get("/api/state");
    let foreign = [
        ("Origin", "https://other.example"),
        ("Origin", "null"),
        ("Sec-Fetch-Site", "cross-site"),
        ("Sec-Fetch-Site", "same-site"),
    ];
    for (name, value) in foreign {
        me.with(name, value).fail("POST", "/api/games", json!({ "name": "몰래" }), 403);
        server.client().with(name, value).fail("POST", "/api/login", body.clone(), 403);
    }
    me.with("Host", "home:8080").with("Origin", "http://home:8080").ok("POST", "/api/games", json!({ "name": "게임" }));
    me.fail("POST", "/api/upgrade", NONE, 403);
    me.fail("POST", "/api/logout", NONE, 403);
    me.with("Sec-Fetch-Site", "same-origin").with("Origin", "null").fail("POST", "/api/upgrade", NONE, 403);
    me.with("Origin", "http://127.0.0.1").with("Origin", "https://other.example").fail(
        "POST",
        "/api/upgrade",
        NONE,
        403,
    );
    // 토큰은 브라우저가 저절로 붙이지 않으므로 출처를 따지지 않는다.
    server.agent("me", &password).with("Origin", "https://other.example").post("/api/upgrade");

    let out = me.with("Sec-Fetch-Site", "same-origin").send("POST", "/api/logout", None);
    assert!(out.status == 204 && out.header("set-cookie").unwrap().starts_with("hw_session=; Max-Age=0;"));
    me.fail("GET", "/api/state", NONE, 401);
}

#[test]
fn 상태의_모양() {
    let (server, password) = Server::with_user();
    let me = server.login("me", &password);
    let empty = me.get("/api/state");
    assert_eq!(
        (keys(&empty).as_str(), revision(&empty), &empty["games"]),
        ("accountId admin games now revision templates", 0, &json!([]))
    );
    let state = me.ok("POST", "/api/games", json!({ "name": "가나다", "resetTime": "05:00" }));
    assert_eq!(revision(&state), 1);
    let expected = last_daily(time(&state["now"]), 5 * HOUR).plus_days(1);
    assert_eq!(time(&state["games"][0]["nextDailyReset"]), expected);
    assert!((time(&state["now"]).since(DateTime::now_in_korea())).abs() < 60 * SECOND);

    let tasks = format!("/api/games/{}/tasks", text(&state["games"][0]["id"]));
    me.ok("POST", &tasks, json!({ "name": "도전", "kind": "Weekly", "target": 3 }));
    me.ok("POST", &tasks, json!({ "name": "시즌", "kind": "Season", "optional": true }));
    me.ok("POST", &tasks, json!({ "name": "산책", "resetTimeOverride": "03:13" }));
    let state = me.ok("POST", &tasks, json!({ "name": "보상", "resetTimeOverride": "12:05" }));
    let game = &state["games"][0];
    assert_eq!(
        keys(game),
        "biweeklyAnchor codeHelp codes done icon id monthlyResetTime muted name newTasks nextDailyReset paused pausedUntil presetId \
         resetTime stamina staminaKind tasks total weeklyResetDay"
    );
    assert_eq!(
        keys(&game["tasks"][0]),
        "active biweeklyAnchor count cutoffMinutes daysLeft deadline done dueToday endTimeOverride endingSoon endsAt id key kind kindLabel name nextReset note optional \
         ownReset pastCutoff resetDay resetTimeOverride resetWeekday reversed startsAt target url video"
    );
    let names: Vec<_> = game["tasks"].as_array().unwrap().iter().map(|t| text(&t["name"])).collect();
    assert_eq!(names, ["도전", "산책", "보상", "시즌"], "중요 숙제를 부가 숙제 앞에 넣는다");
    assert_eq!((&game["total"], &game["done"], &game["presetId"]), (&json!(3), &json!(0), &NONE));
    let weekly = &game["tasks"][0];
    assert_eq!((text(&weekly["kind"]), text(&weekly["kindLabel"]), &weekly["target"]), ("Weekly", "주간", &json!(3)));
    assert_eq!([1, 2, 3].map(|i| &game["tasks"][i]["dueToday"]), [&json!(true), &json!(true), &json!(false)]);
    assert!(game["tasks"][3]["nextReset"].is_null() && game["tasks"][3]["active"] == true);
    let earliest = [1, 2].map(|i| time(&game["tasks"][i]["nextReset"])).into_iter().min().unwrap();
    assert_eq!(time(&game["nextDailyReset"]), earliest);
    assert_eq!((&game["resetTime"], &game["weeklyResetDay"]), (&json!("05:00"), &json!("Monday")));
    assert!(game["monthlyResetTime"].is_null() && game["biweeklyAnchor"].is_null());

    // 숙제마다 따로 둔 초기화 시각은 다시 게임 설정으로 돌릴 수 있다.
    assert_eq!([0, 1, 2].map(|i| &game["tasks"][i]["resetTimeOverride"]), [&NONE, &json!("03:13"), &json!("12:05")]);
    let walk = format!("/api/tasks/{}", text(&game["tasks"][1]["id"]));
    let state = me.ok("PATCH", &walk, json!({ "resetTimeOverride": null }));
    let task = &state["games"][0]["tasks"][1];
    assert_eq!(
        (&task["resetTimeOverride"], time(&task["nextReset"])),
        (&NONE, last_daily(time(&state["now"]), 5 * HOUR).plus_days(1))
    );

    let sync = me.get("/api/sync");
    assert_eq!(
        keys(&sync),
        "cutoffs endTimes games icons noteFlags notes pauseUntil pauses periods resetDays revision serverId templates videos"
    );
    assert!(!sync.to_string().contains("reminderMinutes") && !sync.to_string().contains("topmost"));
    assert_eq!(me.get("/api/presets").as_array().unwrap().len(), preset_count());

    // 큰 응답은 압축한다.
    for path in ["/api/state", "/api/sync", "/api/presets"] {
        let plain: Value = serde_json::from_slice(&me.raw("GET", path, "").body).unwrap();
        let packed = me.with("Accept-Encoding", "gzip").raw("GET", path, "");
        assert_eq!(packed.header("content-encoding"), Some("gzip"));
        assert_eq!(packed.header("vary"), Some("Accept-Encoding"));
        let packed: Value = serde_json::from_slice(&unzip(&packed.body)).unwrap();
        assert_eq!(keys_or_length(&packed), keys_or_length(&plain));
    }
}

#[test]
fn 아이콘을_올리고_내려받는다() {
    let (server, password) = Server::with_user();
    let me = server.login("me", &password);
    // 1×1 PNG
    let picture = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let state = me.ok("POST", "/api/games", json!({ "name": "게임", "icon": picture }));
    let game = &state["games"][0];
    let (path, version) = (format!("/api/games/{}", text(&game["id"])), text(&game["icon"]).to_owned());
    // 상태에는 그림을 싣지 않는다. 동기화에는 싣는다.
    assert!(version.len() == 16 && !state.to_string().contains("iVBOR"));
    assert_eq!(me.get("/api/sync")["games"][0]["icon"], picture);
    let icon = me.raw("GET", &format!("{path}/icon?v={version}"), "");
    assert!(icon.status == 200 && icon.body.starts_with(b"\x89PNG"));
    assert_eq!(icon.header("content-type"), Some("image/png"));
    assert_eq!(icon.header("cache-control"), Some("private, max-age=31536000, immutable"));
    let plain = me.raw("GET", &format!("{path}/icon"), "");
    assert_eq!(plain.header("cache-control"), Some("no-store"), "버전이 없으면 바뀌어도 알 수 없다");
    // 다른 계정에는 보이지 않는다.
    server.client().fail("GET", &format!("{path}/icon"), NONE, 401);
    let friend = server.add_user(&["friend"]);
    server.login("friend", &friend).fail("GET", &format!("{path}/icon"), NONE, 400);

    for bad in [json!("그림"), json!("PHN2Zy8+"), json!(3)] {
        me.fail("PATCH", &path, json!({ "icon": bad }), 400);
    }
    assert_eq!(me.ok("PATCH", &path, json!({ "name": "새 이름" }))["games"][0]["icon"], version.as_str());
    assert_eq!(me.ok("PATCH", &path, json!({ "icon": null }))["games"][0]["icon"], NONE);
    me.fail("GET", &format!("{path}/icon"), NONE, 400);
}

fn keys_or_length(value: &Value) -> String {
    value.as_array().map_or_else(|| keys(value), |list| list.len().to_string())
}

#[test]
fn 횟수를_기록한다() {
    let (server, password) = Server::with_user();
    let (me, agent) = (server.login("me", &password), server.agent("me", &password));
    let (game, task) = me.seed();
    me.ok("POST", &format!("{game}/tasks"), json!({ "name": "보상" }));
    me.ok("POST", &format!("{game}/tasks"), json!({ "name": "부가", "optional": true }));
    let count = format!("{task}/count");
    let first = |state: &Value| state["games"][0]["tasks"][0].clone();

    let state = me.ok("POST", &count, json!({ "count": 2 }));
    assert_eq!((&first(&state)["count"], &first(&state)["done"]), (&json!(2), &json!(false)));
    let now = revision(&state);
    let matching = |n: i64| agent.with("If-Match", format!("\"{n}\""));
    matching(now - 1).fail("POST", &count, json!({ "count": 0 }), 412);
    agent.with("If-Match", "x").fail("POST", &count, json!({ "count": 0 }), 400);
    let state = matching(now).ok("POST", &count, json!({ "count": 99 }));
    assert_eq!((&first(&state)["count"], &first(&state)["done"]), (&json!(3), &json!(true)), "상한");
    let state = me.ok("POST", &count, json!({ "count": -1 }));
    assert_eq!(first(&state)["count"], 0, "하한");

    let state = me.post(&format!("{game}/complete"));
    assert_eq!((&state["games"][0]["done"], &state["games"][0]["tasks"][2]["done"]), (&json!(2), &json!(false)));
    assert_eq!(revision(&me.post(&format!("{game}/complete"))), revision(&state), "바뀐 것이 없으면 버전도 그대로");
    let state = agent.ok("POST", &format!("{game}/mark"), json!({ "done": true }));
    assert_eq!(state["games"][0]["tasks"][2]["done"], true, "부가 포함");
    let state = agent.ok("POST", &format!("{game}/mark"), json!({ "done": false, "importantOnly": true }));
    assert_eq!((&state["games"][0]["done"], &state["games"][0]["tasks"][2]["done"]), (&json!(0), &json!(true)));
    let state = me.post(&format!("{game}/clear"));
    assert!(state["games"][0]["tasks"].as_array().unwrap().iter().all(|t| t["count"] == 0));

    for body in [json!({ "wrong": 1 }), json!({}), json!({ "count": "1" }), json!({ "count": 1.5 }), json!([1])] {
        agent.fail("POST", &count, body, 400);
    }
    assert!(agent.fail("POST", "/api/tasks/none/count", json!({ "count": 1 }), 400).contains("숙제 ID"));
    assert!(agent.fail("POST", "/api/games/none/complete", NONE, 400).contains("게임 ID"));
    assert_eq!(revision(&agent.get("/api/state")), revision(&state), "실패하면 버전 유지");
}

#[test]
fn 게임과_숙제를_고친다() {
    let (server, password) = Server::with_user();
    let me = server.agent("me", &password);
    let (game, task) = me.seed();
    me.ok("POST", &format!("{game}/tasks"), json!({ "name": "둘째" }));
    let state =
        me.ok("PATCH", &game, json!({ "name": " 변경 ", "weeklyResetDay": "Friday", "monthlyResetTime": "9:05" }));
    assert_eq!(state["games"][0]["name"], "변경");
    let stored = &me.get("/api/sync")["games"][0];
    assert_eq!((&stored["weeklyResetDay"], &stored["monthlyResetTime"]), (&json!("Friday"), &json!("09:05")));
    me.ok("PATCH", &game, json!({ "monthlyResetTime": null }));
    assert!(me.get("/api/sync")["games"][0]["monthlyResetTime"].is_null());

    let state = me.ok("PATCH", &task, json!({ "name": "주간", "biweeklyAnchor": "2026-12-11", "sourceKey": "k" }));
    assert_eq!(
        (&state["games"][0]["tasks"][0]["name"], &state["games"][0]["tasks"][0]["target"]),
        (&json!("주간"), &json!(3))
    );
    let noted = me.ok("PATCH", &task, json!({ "note": " 공략\nhttps://youtu.be/abc " }));
    assert_eq!(noted["games"][0]["tasks"][0]["note"], "공략\nhttps://youtu.be/abc");
    let kept = me.ok("PATCH", &task, json!({ "target": 3 }));
    assert_eq!(kept["games"][0]["tasks"][0]["note"], "공략\nhttps://youtu.be/abc", "적지 않으면 그대로 둔다");
    me.ok("PATCH", &task, json!({ "video": " https://youtu.be/xyz " }));
    let cleared = me.ok("PATCH", &task, json!({ "note": null }));
    assert!(cleared["games"][0]["tasks"][0]["note"].is_null());
    assert_eq!(cleared["games"][0]["tasks"][0]["video"], "https://youtu.be/xyz", "노트를 지워도 영상은 남는다");
    assert!(me.ok("PATCH", &task, json!({ "video": null }))["games"][0]["tasks"][0]["video"].is_null());
    let state = me.ok("POST", &format!("{task}/move"), json!({ "index": 1 }));
    assert_eq!(state["games"][0]["tasks"][1]["name"], "주간");
    me.fail("POST", &format!("{task}/move"), json!({ "index": 2 }), 400);

    let state = me.post("/api/presets/harbor");
    let other = format!("/api/games/{}", text(&state["games"][1]["id"]));
    assert_eq!((&state["games"][1]["name"], &state["games"][1]["presetId"]), (&json!("달빛 항구"), &json!("harbor")));
    me.fail("POST", "/api/presets/harbor", NONE, 400);
    me.fail("POST", "/api/presets/none", NONE, 400);

    // 템플릿에서 고른 숙제만 넣고, 나중에 빠진 것만 더한다.
    let pick = |names: Value| json!({ "tasks": names });
    let names = |state: &Value| {
        let tasks = state["games"][2]["tasks"].as_array().unwrap();
        tasks.iter().map(|t| text(&t["name"]).to_owned()).collect::<Vec<_>>()
    };
    let puzzle = "/api/presets/puzzle";
    let picked = me.ok("POST", puzzle, pick(json!(["주간 미션", "로그인 보너스"])));
    assert_eq!(
        (names(&picked), &picked["games"][2]["presetId"]),
        (vec!["로그인 보너스".into(), "주간 미션".into()], &json!("puzzle"))
    );
    let more = me.ok("POST", puzzle, pick(json!(["한정 조각 교환", "로그인 보너스", "일일 퍼즐 3개"])));
    assert_eq!(names(&more), ["로그인 보너스", "주간 미션", "일일 퍼즐 3개", "한정 조각 교환"]);
    for wrong in [json!([]), json!(["없는 숙제"]), json!("로그인 보너스"), json!([1])] {
        me.fail("POST", puzzle, pick(wrong), 400);
    }
    let state = me.ok("DELETE", &format!("/api/games/{}", text(&more["games"][2]["id"])), NONE);
    assert_eq!(revision(&me.post("/api/upgrade")), revision(&state), "이미 최신이다");
    me.post(&format!("/api/upgrade?gameId={}", &other[11..]));
    me.fail("POST", "/api/upgrade?gameId=none", NONE, 400);
    let state = me.ok("POST", &format!("{other}/move"), json!({ "index": 0 }));
    assert_eq!(state["games"][0]["name"], "달빛 항구");

    for (method, path, body) in [
        ("PATCH", &task, json!({ "target": 0 })),
        ("PATCH", &task, json!({ "kind": "weekly" })),
        ("PATCH", &task, json!({ "startDate": "2026-12-32" })),
        ("PATCH", &task, json!({ "sourceUrl": "javascript:alert(1)" })),
        ("PATCH", &task, json!({ "video": "javascript:alert(1)" })),
        ("PATCH", &task, json!({ "video": "" })),
        ("PATCH", &task, json!({ "optional": null })),
        ("PATCH", &task, json!({ "note": "가".repeat(1001) })),
        ("PATCH", &task, json!({ "count": 1 })),
        ("PATCH", &game, json!({ "resetTime": "24:00" })),
        ("PATCH", &game, json!({ "name": "" })),
        ("PATCH", &game, json!({ "presetId": "harbor" })),
        ("POST", &"/api/games".to_owned(), json!({ "resetTime": "05:00" })),
    ] {
        me.fail(method, path, body, 400);
    }
    let duplicate = me.raw("PATCH", &task, r#"{"name":"a","name":"b"}"#);
    assert!(duplicate.status == 400 && duplicate.text().contains("중복된 항목"));
    assert_eq!(revision(&me.get("/api/state")), revision(&state));

    let state = me.ok("DELETE", &task, NONE);
    assert_eq!(state["games"][1]["tasks"].as_array().unwrap().len(), 1);
    let state = me.ok("DELETE", &other, NONE);
    assert_eq!(state["games"].as_array().unwrap().len(), 1);
    me.fail("DELETE", &other, NONE, 400);
}

#[test]
fn 지운_숙제를_되살린다() {
    let (server, password) = Server::with_user();
    let me = server.agent("me", &password);
    let (game, task) = me.seed();
    let today = DateTime::now_in_korea().date();
    for (name, end) in [("지난", -3), ("이번", 3)] {
        let event = json!({ "name": name, "kind": "Season", "resetTimeOverride": "04:00", "endDate": day(today.plus_days(end)) });
        me.ok("POST", &format!("{game}/tasks"), event);
    }
    me.ok("POST", &format!("{task}/count"), json!({ "count": 2 }));
    let names = |state: &Value| {
        state["games"][0]["tasks"].as_array().unwrap().iter().map(|t| text(&t["name"])).collect::<Vec<_>>().join(" ")
    };
    let restore = |state: &Value| me.ok("POST", "/api/tasks/restore", json!({ "removed": state["removed"] }));

    let state = me.ok("DELETE", &task, NONE);
    assert_eq!(
        (keys(&state).as_str(), names(&state).as_str()),
        ("accountId admin games now removed revision templates", "지난 이번")
    );
    let state = restore(&state);
    assert_eq!(
        (keys(&state).as_str(), names(&state).as_str()),
        ("accountId admin games now revision templates", "도전 지난 이번")
    );
    let back = &state["games"][0]["tasks"][0];
    assert!(
        back["count"] == 2 && back["target"] == 3 && text(&back["id"]) != &task[11..],
        "지운 ID는 다시 쓰지 않는다"
    );

    me.fail("DELETE", "/api/events/ended?gameId=none", NONE, 400);
    let ended = me.ok("DELETE", &format!("/api/events/ended?gameId={}", &game[11..]), NONE);
    assert_eq!((names(&ended).as_str(), &ended["removed"][0]["index"]), ("도전 이번", &json!(1)));
    assert_eq!(ended["removed"][0]["task"]["resetTimeOverride"], "04:00");
    let again = me.ok("DELETE", "/api/events/ended", NONE);
    assert_eq!((&again["removed"], revision(&again)), (&json!([]), revision(&ended)), "지울 것이 없으면 버전도 그대로");
    assert_eq!(names(&restore(&ended)), names(&state));

    let mut wrong = ended["removed"][0].clone();
    (wrong["gameId"], wrong["task"]["id"]) = ("none".into(), "other".into());
    for body in
        [json!({}), json!({ "removed": null }), json!({ "removed": [], "more": 1 }), json!({ "removed": [wrong] })]
    {
        me.fail("POST", "/api/tasks/restore", body, 400);
    }
}

#[test]
fn 잘못된_본문을_거부한다() {
    let (server, password) = Server::with_user();
    let me = server.agent("me", &password);
    for body in ["{", "null", "[]", "\"x\"", "{\"name\":\"a\"} x", "\u{feff}"] {
        assert_eq!(me.raw("POST", "/api/games", body).status, 400, "{body}");
    }
    assert_eq!(me.with("Content-Type", "text/plain").raw("POST", "/api/games", "{\"name\":\"a\"}").status, 415);
    assert_eq!(me.raw("POST", "/api/games", "").status, 415);
    me.with("Content-Type", "application/json; charset=utf-8").ok("POST", "/api/games", json!({ "name": "a" }));
    let huge = "x".repeat(16 * 1024 * 1024 + 1);
    assert_eq!(me.raw("POST", "/api/games", &huge[..4 * 1024 * 1024 + 1]).status, 413);
    // 숙제 전체를 여러 벌 보내는 동기화만 더 크게 받는다.
    assert_eq!(me.raw("POST", "/api/sync", &huge[..4 * 1024 * 1024 + 1]).status, 400);
    assert_eq!(me.raw("POST", "/api/sync", &huge).status, 413);
    // 로그인하기 전에는 훨씬 적게 받는다.
    assert_eq!(server.client().raw("POST", "/api/login", &huge[..16 * 1024 + 1]).status, 413);
    let deep = "[".repeat(100_000);
    assert_eq!(me.raw("POST", "/api/events", &deep).status, 400);
    let twice = json!({ "games": [{ "id": "x", "name": "게임", "tasks": [{ "id": "x", "name": "중복" }] }] });
    me.fail("POST", "/api/sync", twice, 400);
    for games in [json!({}), json!({ "games": null }), json!({ "games": [null] })] {
        me.fail("POST", "/api/sync", games, 400);
    }
    assert_eq!(me.get("/api/state")["games"].as_array().unwrap().len(), 1);
}

#[test]
fn 바뀔_때까지_기다린다() {
    let (server, password) = Server::with_user();
    let (phone, pc) = (server.login("me", &password), server.agent("me", &password));
    assert_eq!(revision(&phone.get("/api/state?wait=5")), 0, "다른 버전이면 바로 답한다");
    for wait in ["", "x", "-1", "1.5"] {
        phone.fail("GET", &format!("/api/state?wait={wait}"), NONE, 400);
    }
    let waiting: Vec<_> = ["/api/state?wait=0", "/api/sync?wait=0", "/api/state?wait=0"]
        .map(|path| (phone.clone(), path))
        .map(|(phone, path)| background(move || phone.get(path)))
        .into_iter()
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    assert!(waiting.iter().all(|w| !w.is_finished()));
    pc.seed();
    for waiter in waiting {
        let (state, took) = waiter.join().unwrap();
        assert!(revision(&state) == 1 && took < Duration::from_secs(5), "{took:?}");
    }

    // 변경이 없으면 25초쯤 뒤에 본문 없이 끝난다. 다른 계정의 변경에는 깨지 않는다.
    let other = server.add_user(&["other"]);
    let now = revision(&phone.get("/api/state"));
    let waiter = background({
        let phone = phone.clone();
        move || phone.done("GET", &format!("/api/state?wait={now}"), NONE)
    });
    server.agent("other", &other).seed();
    let took = waiter.join().unwrap().1;
    assert!((24.0..30.0).contains(&took.as_secs_f64()), "{took:?}");
}

#[test]
fn 일정을_가져온다() {
    let (server, password) = Server::with_user();
    let me = server.agent("me", &password);
    let (game, _) = me.seed();
    let today = DateTime::now_in_korea().date();
    let event = |start: i64, end: i64| {
        json!({ "events": [{ "game": &game[11..], "key": "ev-1", "name": "이벤트", "time": "05:00",
            "start": day(today.plus_days(start)), "end": day(today.plus_days(end)), "url": "https://example.com/1" }] })
    };
    let state = me.ok("POST", "/api/events", event(5, 9));
    assert_eq!(keys(&state), "accountId admin games import now revision templates");
    assert_eq!(keys(&state["import"]), "created items skipped unchanged updated");
    assert_eq!((&state["import"]["created"], &state["games"][0]["total"]), (&json!(1), &json!(1)));
    let planned = &state["games"][0]["tasks"][1];
    assert_eq!(
        (&planned["active"], &planned["endingSoon"], &planned["daysLeft"]),
        (&json!(false), &json!(false), &NONE)
    );
    assert_eq!(time(&planned["startsAt"]), today.plus_days(5).plus(5 * HOUR));
    assert_eq!((&planned["nextReset"], &planned["url"]), (&planned["startsAt"], &json!("https://example.com/1")));

    let again = me.ok("POST", "/api/events", event(5, 9));
    assert_eq!((revision(&again), &again["import"]["unchanged"]), (revision(&state), &json!(1)));
    let running = me.ok("POST", "/api/events", event(-5, 4));
    let running = &running["games"][0]["tasks"][1];
    assert!(running["active"] == true && running["endingSoon"] == true && running["daysLeft"].is_number());

    let skipped = me.ok("POST", "/api/events", json!({ "events": [{ "preset": "puzzle", "key": "k", "name": "x" }] }));
    assert_eq!(skipped["import"]["skipped"][0]["key"], "k");
    let mut mixed = event(1, 9);
    mixed["events"].as_array_mut().unwrap().push(json!({ "key": "k" }));
    assert!(me.fail("POST", "/api/events", mixed, 400).starts_with("events[1] 'k'"));
    assert_eq!(revision(&me.get("/api/state")), revision(&skipped), "하나라도 잘못되면 모두 버린다");
}

#[test]
fn 갑자기_꺼져도_이어진다() {
    let (mut server, password) = Server::with_user();
    let (phone, pc) = (server.login("me", &password), server.agent("me", &password));
    let (_, task) = pc.seed();
    let before = phone.ok("POST", &format!("{task}/count"), json!({ "count": 2 }));
    server.stop();
    server.start();
    for client in [&phone, &pc] {
        let after = client.get("/api/state");
        assert_eq!((revision(&after), &after["games"]), (revision(&before), &before["games"]));
    }
    assert!(!server.log().contains("실패") && !server.log().contains(&password), "{}", server.log());
}

#[test]
fn 믿는_프록시가_알려_준_주소를_쓴다() {
    let mut server = Server::new();
    server.proxy = "127.0.0.1";
    let password = server.add_user(&["me"]);
    server.start();
    let from = |ip: &str, scheme: &str| server.client().with("X-Forwarded-For", ip).with("X-Forwarded-Proto", scheme);
    let body = json!({ "id": "me", "password": password });
    let secure = from("8.8.8.8", "https").send("POST", "/api/login", Some(&body));
    assert!(secure.status == 204 && secure.header("set-cookie").unwrap().ends_with("; Secure"));
    assert_eq!(secure.header("strict-transport-security"), Some("max-age=31536000"));
    // 앞에 붙은 값은 아무나 적어 보낼 수 있으므로 프록시가 덧붙인 마지막 값만 믿는다.
    let public = from("192.168.0.5, 8.8.8.8", "http");
    assert_eq!(public.raw("GET", "/", "").status, 403);
    public.fail("POST", "/api/login", body.clone(), 403);
    from("192.168.0.5", "http").with("Host", "home").done("POST", "/api/login", body.clone());
    // 실제 주소를 빠뜨리거나 읽을 수 없게 보내면 프록시의 사설망 주소로 봐주지 않는다.
    assert_eq!(server.client().with("X-Forwarded-Proto", "http").raw("GET", "/", "").status, 403);
    assert_eq!(from("unknown", "http").raw("GET", "/", "").status, 403);
    // 프록시를 거치지 않고 같은 컴퓨터에서 바로 온 요청은 받는다.
    assert_eq!(server.client().raw("GET", "/", "").status, 200);

    // 프록시 뒤의 여러 사람을 한 주소로 세지 않는다.
    let wrong = json!({ "id": "someone", "password": "틀린 비밀번호" });
    for _ in 0..5 {
        from("1.1.1.1", "https").fail("POST", "/api/login", wrong.clone(), 401);
    }
    let blocked = from("1.1.1.1", "https").send("POST", "/api/login", Some(&body));
    assert_eq!((blocked.status, blocked.header("retry-after")), (429, Some("60")));
    from("1.1.1.2", "https").done("POST", "/api/login", body);
}

#[test]
fn 로그인_시도를_제한한다() {
    let mut server = Server::new();
    server.proxy = "127.0.0.1";
    let password = server.add_user(&["me"]);
    let other = server.add_user(&["other"]);
    server.start();
    let from = |ip: String| server.client().with("X-Forwarded-For", ip).with("X-Forwarded-Proto", "https");
    let right = json!({ "id": "me", "password": password });
    let wrong = json!({ "id": "me", "password": "틀린 비밀번호" });
    // 맞으면 그 주소의 실패 횟수를 지운다.
    for _ in 0..2 {
        for _ in 0..4 {
            from("1.1.1.1".into()).fail("POST", "/api/login", wrong.clone(), 401);
        }
        from("1.1.1.1".into()).done("POST", "/api/login", right.clone());
    }
    // 여러 주소에서 계속 틀려도 그 주소들만 막힌다. 계정의 주인이나 다른 사람은 그대로 들어온다.
    for i in 0..11 {
        let attacker = from(format!("2.2.2.{i}"));
        for _ in 0..5 {
            attacker.fail("POST", "/api/login", wrong.clone(), 401);
        }
        let blocked = attacker.send("POST", "/api/login", Some(&right));
        assert_eq!((blocked.status, blocked.header("retry-after")), (429, Some("60")));
    }
    from("3.3.3.3".into()).done("POST", "/api/login", right.clone());
    from("3.3.3.3".into()).done("POST", "/api/login", json!({ "id": "other", "password": other }));
    // 한꺼번에 보내도 한도를 넘지 못한다.
    let body = json!({ "id": "nobody", "password": "x" });
    let tries: Vec<_> = (0..12)
        .map(|_| (from("4.4.4.4".into()), body.clone()))
        .map(|(client, body)| background(move || client.send("POST", "/api/login", Some(&body)).status))
        .collect();
    let refused = tries.into_iter().filter(|_| true).map(|t| t.join().unwrap().0).filter(|s| *s == 401).count();
    assert_eq!(refused, 5);
}

#[test]
fn 초기화_시각을_지나면_버전이_오른다() {
    let mut server = Server::new();
    // 서버가 꺼진 사이 지난 경우. 옮겨 온 이전 데이터로 재현한다.
    let old = |boundary: DateTime| json!({ "serverId": "s", "revision": 7, "games": [], "deleted": [], "nextBoundary": boundary.to_string() });
    fs::write(server.data("data.json"), old(DateTime::day(2001, 1, 1)).to_string()).unwrap();
    let past = server.add_user(&["past", "--old-data"]);
    // 기다리는 사이 지나는 경우.
    let soon = DateTime::now_in_korea().plus(6 * SECOND);
    fs::write(server.data("data.json"), old(soon).to_string()).unwrap();
    let live = server.add_user(&["live", "--old-data"]);
    server.start();
    let past = server.agent("past", &past);
    assert_eq!(revision(&past.get("/api/state?wait=7")), 8);
    assert_eq!(revision(&past.get("/api/state")), 8);
    let live = server.agent("live", &live);
    let state = live.get("/api/state?wait=7");
    assert_eq!(revision(&state), 8);
    let late = time(&state["now"]).since(soon);
    assert!((0..3 * SECOND).contains(&late), "{late}");
}

#[test]
fn 상태_확인_명령() {
    let (server, _) = Server::with_user();
    let ask = |listen: &str| server.command(&["health"]).env("HW_LISTEN", listen).output().unwrap();
    let port = server.url().rsplit(':').next().unwrap().to_owned();
    // 컨테이너 안에서는 모든 주소에서 듣는다.
    for address in ["127.0.0.1", "0.0.0.0"] {
        assert!(ask(&format!("{address}:{port}")).status.success());
    }
    assert!(!ask("127.0.0.1:1").status.success());
    let (ok, message) = server.run(&["wrong"]);
    assert!(!ok && message.starts_with("사용법"));
}
