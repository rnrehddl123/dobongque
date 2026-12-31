//! 모든 계정이 함께 쓰는 템플릿과 API 설명서.

use crate::support::*;
use serde_json::{Value, json};
use std::time::Duration;

const NONE: Value = Value::Null;

/// 관리자 `me`와 보통 계정 `friend`.
fn pair() -> (Server, Client, Client) {
    let (server, password) = Server::with_user();
    assert_eq!(server.user(&["admin", "me"]), json!({ "id": "me", "admin": true }));
    let friend = server.add_user(&["friend"]);
    let (me, friend) = (server.agent("me", &password), server.agent("friend", &friend));
    (server, me, friend)
}

fn names(template: &Value) -> Vec<&str> {
    template["tasks"].as_array().unwrap().iter().map(|t| text(&t["name"])).collect()
}

fn task_id(template: &Value, name: &str) -> String {
    let tasks = template["tasks"].as_array().unwrap();
    text(&tasks.iter().find(|t| t["name"] == name).unwrap()["id"]).to_owned()
}

#[test]
fn 관리자가_고치면_모두에게_보인다() {
    let (mut server, me, friend) = pair();
    let before = friend.post("/api/presets/harbor");
    assert_eq!((&before["admin"], &before["games"][0]["newTasks"]), (&json!(false), &json!([])));
    let (revision, version) = (revision(&before), text(&before["templates"]).to_owned());

    // 기다리던 화면과 위젯에 바로 알린다. 템플릿의 버전을 보내지 않는 이전 위젯은 깨우지 않는다.
    let wait = |path: String| {
        let friend = friend.clone();
        background(move || friend.get(&path))
    };
    let state = wait(format!("/api/state?wait={revision}&templates={version}"));
    let sync = wait(format!("/api/sync?wait={revision}&templates={version}"));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!state.is_finished() && !sync.is_finished());
    let added =
        me.ok("POST", "/api/presets/harbor/tasks", json!({ "name": "새 던전 ", "kind": "Weekly", "target": 2 }));
    let ((state, took), (sync, _)) = (state.join().unwrap(), sync.join().unwrap());
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!((&state["games"][0]["newTasks"], crate::support::revision(&state)), (&json!(["새 던전"]), revision));
    assert!(sync["templates"] == state["templates"] && state["templates"] != version.as_str());
    assert_eq!(friend.get("/api/presets/harbor"), added);
    assert_eq!(state["games"][0]["tasks"], before["games"][0]["tasks"], "이미 가져간 숙제는 그대로다");

    // 알림을 치우면 사라지고, 가져오면 목록에 들어간다.
    let game = format!("/api/games/{}", text(&state["games"][0]["id"]));
    let quiet = friend.post(&format!("{game}/dismiss"));
    assert_eq!(quiet["games"][0]["newTasks"], json!([]));
    me.ok("POST", "/api/presets/harbor/tasks", json!({ "name": "산책", "optional": true }));
    assert_eq!(friend.get("/api/state")["games"][0]["newTasks"], json!(["산책"]), "치운 것은 다시 알리지 않는다");
    let taken = friend.ok("POST", "/api/presets/harbor", json!({ "tasks": ["산책"] }));
    assert!(taken["games"][0]["newTasks"] == json!([]) && taken["games"][0]["tasks"].as_array().unwrap().len() == 13);

    // 다시 켜도 남는다.
    let templates = friend.get("/api/presets");
    server.stop();
    assert!(server.files().iter().any(|(name, _)| name == "templates.enc"));
    server.start();
    assert_eq!(friend.get("/api/presets"), templates);
    assert_eq!(friend.get("/api/state")["templates"], taken["templates"]);
}

#[test]
fn 관리자만_고칠_수_있다() {
    let (server, me, friend) = pair();
    let templates = me.get("/api/presets");
    let id = text(&templates[0]["tasks"][0]["id"]);
    let task = format!("/api/presets/galaxy/tasks/{id}");
    let edits = [
        ("POST", "/api/presets".to_owned(), json!({ "name": "몰래", "tasks": [{ "name": "하나" }] })),
        ("PATCH", "/api/presets/galaxy".to_owned(), json!({ "name": "몰래" })),
        ("DELETE", "/api/presets/galaxy".to_owned(), NONE),
        ("POST", "/api/presets/galaxy/move".to_owned(), json!({ "index": 1 })),
        ("POST", "/api/presets/galaxy/tasks".to_owned(), json!({ "name": "몰래" })),
        ("PATCH", task.clone(), json!({ "name": "몰래" })),
        ("DELETE", task.clone(), NONE),
        ("POST", format!("{task}/move"), json!({ "index": 1 })),
        ("POST", "/api/presets/galaxy/codes".to_owned(), json!({ "code": "A" })),
        ("POST", "/api/presets/galaxy/events".to_owned(), json!({ "name": "몰래", "endDate": "2999-01-01" })),
        ("PATCH", "/api/presets/galaxy/events/a".to_owned(), json!({ "name": "몰래" })),
        ("DELETE", "/api/presets/galaxy/events/a".to_owned(), NONE),
        ("POST", "/api/events/templates".to_owned(), json!({ "events": [] })),
        ("DELETE", "/api/presets/galaxy/codes/A".to_owned(), NONE),
    ];
    for (method, path, body) in &edits {
        assert!(friend.fail(method, path, body.clone(), 403).contains("관리자"), "{method} {path}");
    }
    assert_eq!(friend.get("/api/presets"), templates);
    // 관리자에서 빼면 로그인은 그대로이고 다음 요청부터 막힌다.
    assert_eq!(me.get("/api/state")["admin"], true);
    server.user(&["admin", "me", "--off"]);
    assert_eq!(me.get("/api/state")["admin"], false);
    me.fail("DELETE", "/api/presets/galaxy", NONE, 403);
    assert_eq!(server.user(&["list"])["users"][0]["admin"], false);
    assert!(!server.run(&["user", "admin", "nobody"]).0);
}

#[test]
fn 템플릿을_만들고_고친다() {
    let (_server, me, friend) = pair();
    let body = json!({ "name": "별빛 여행", "resetTime": "4:00", "note": "안내", "tasks": [
        { "name": "산책", "isOptional": true }, { "name": "주간 보스", "kind": "Weekly", "target": 3 }] });
    let made = me.ok("POST", "/api/presets", body);
    assert_eq!((names(&made), &made["resetTime"]), (vec!["주간 보스", "산책"], &json!("04:00")));
    assert_eq!(keys(&made), "biweeklyAnchor id monthlyResetTime name note resetTime tasks weeklyResetDay");
    let path = format!("/api/presets/{}", text(&made["id"]));
    let edited = me.ok("PATCH", &path, json!({ "weeklyResetDay": "Friday", "note": null }));
    assert!(edited["weeklyResetDay"] == "Friday" && edited["note"].is_null() && edited["resetTime"] == "04:00");

    // 이름을 바꿔도 이미 가져간 계정에 새 숙제로 알리지 않는다.
    friend.post(&path);
    let boss = format!("{path}/tasks/{}", task_id(&made, "주간 보스"));
    let renamed = me.ok("PATCH", &boss, json!({ "name": "보스 토벌" }));
    assert_eq!(
        (&renamed["tasks"][0]["target"], &renamed["tasks"][0]["formerNames"]),
        (&json!(3), &json!(["주간 보스"]))
    );
    assert_eq!(friend.get("/api/state")["games"][0]["newTasks"], json!([]));
    let more = me.ok("POST", &format!("{path}/tasks"), json!({ "name": "던전" }));
    assert_eq!(names(&more), ["보스 토벌", "던전", "산책"]);
    let dungeon = format!("{path}/tasks/{}", task_id(&more, "던전"));
    assert_eq!(names(&me.ok("POST", &format!("{dungeon}/move"), json!({ "index": 0 }))), ["던전", "보스 토벌", "산책"]);
    assert_eq!(names(&me.ok("DELETE", &dungeon, NONE)), ["보스 토벌", "산책"]);
    me.ok("POST", &format!("{path}/move"), json!({ "index": 0 }));
    assert_eq!(friend.get("/api/presets")[0]["id"], made["id"]);

    // 잘못된 요청은 이유를 알려 주고 아무것도 바꾸지 않는다.
    let before = me.get("/api/presets");
    for (method, path, body) in [
        ("POST", "/api/presets", json!({ "name": "빈 것" })),
        ("POST", "/api/presets", json!({ "name": "틀림", "tasks": [{ "name": "a" }, { "name": "a" }] })),
        ("POST", "/api/presets", json!({ "name": "틀림", "tasks": [{ "name": "a", "startDate": "2026-12-24" }] })),
        ("POST", "/api/presets", json!({ "gameId": "none" })),
        ("PATCH", path.as_str(), json!({ "resetTime": "24:00" })),
        ("PATCH", "/api/presets/none", json!({ "name": "a" })),
        ("PATCH", boss.as_str(), json!({ "target": 0 })),
        ("PATCH", boss.as_str(), json!({ "name": "산책" })),
        ("DELETE", dungeon.as_str(), NONE),
        ("GET", "/api/presets/none", NONE),
    ] {
        me.fail(method, path, body, 400);
    }
    let unknown = me.fail("PATCH", &boss, json!({ "count": 1 }), 400);
    assert!(unknown.contains("'count'") && unknown.contains("resetTimeOverride"), "{unknown}");
    let version = text(&me.get("/api/state")["templates"]).to_owned();
    me.with("If-Match", "\"old\"").fail("DELETE", &path, NONE, 412);
    assert_eq!(me.get("/api/presets"), before);

    // 지워도 이미 가져간 게임은 남는다.
    me.with("If-Match", format!("\"{version}\"")).done("DELETE", &path, NONE);
    let left = friend.get("/api/state");
    assert_eq!((&left["games"][0]["name"], &left["games"][0]["newTasks"]), (&json!("별빛 여행"), &json!([])));
}

#[test]
fn 내_게임을_템플릿으로_올린다() {
    let (_server, me, friend) = pair();
    let (game, _) = me.seed();
    me.ok("POST", &format!("{game}/tasks"), json!({ "name": "축제", "kind": "Season", "endDate": "2999-12-24" }));
    let made = me.ok("POST", "/api/presets", json!({ "gameId": &game[11..], "note": "안내" }));
    assert_eq!((names(&made), &made["note"]), (vec!["도전"], &json!("안내")), "기간이 있는 일정은 올리지 않는다");
    let mine = me.get("/api/state");
    assert_eq!((&mine["games"][0]["presetId"], &mine["games"][0]["newTasks"]), (&made["id"], &json!([])));
    me.fail("POST", "/api/presets", json!({ "gameId": &game[11..] }), 400);
    let path = format!("/api/presets/{}", text(&made["id"]));
    assert_eq!(friend.post(&path)["games"][0]["tasks"][0]["target"], 3);

    // 지웠다가 다시 올리면 같은 ID라서 가져간 게임과 이어진다.
    me.done("DELETE", &path, NONE);
    let again = me.ok("POST", "/api/presets", json!({ "gameId": &game[11..] }));
    assert_eq!(again["id"], made["id"]);
}

#[test]
fn 미리_본_이벤트만_공유한다() {
    let (_server, me, friend) = pair();
    let (game, _) = me.seed();
    for key in ["공개", "개인"] {
        me.ok(
            "POST",
            &format!("{game}/tasks"),
            json!({
                "name": key, "kind": "Season", "sourceKey": key, "endDate": "2999-12-24", "note": format!("{key} 메모")
            }),
        );
    }
    let version = revision(&me.get("/api/state"));
    let publish = |keys: Value, seen: i64| json!({ "gameId": &game[11..], "gameRevision": seen, "eventKeys": keys });
    me.fail("POST", "/api/presets", publish(json!(["공개"]), version - 1), 412);
    me.fail("POST", "/api/presets", publish(json!(["없는 키"]), version), 400);
    let made = me.ok("POST", "/api/presets", publish(json!(["공개"]), version));
    let path = format!("/api/presets/{}", text(&made["id"]));
    let public = friend.get(&path);
    assert_eq!(public["events"][0]["note"], "공개 메모");
    assert!(!public.to_string().contains("개인"));
    me.done("DELETE", &path, NONE);
    let again = me.ok("POST", "/api/presets", publish(json!([]), revision(&me.get("/api/state"))));
    assert!(again.get("events").is_none_or(|events| events == &json!([])));
}

#[test]
fn 이벤트를_모두에게_나눈다() {
    let (mut server, me, friend) = pair();
    let late = server.add_user(&["late"]);
    friend.post("/api/presets/harbor");
    let list = json!({ "events": [
        { "preset": "harbor", "key": "harbor:1:login", "name": "출석", "start": "2026-12-01", "end": "2999-01-10", "time": "06:00" },
        { "preset": "harbor", "key": "harbor:0", "name": "끝난 것", "end": "2020-01-10" },
    ] });
    let result = me.ok("POST", "/api/events/templates", list.clone());
    assert_eq!(keys(&result), "created items skipped unchanged updated");
    assert_eq!((&result["created"], &result["skipped"][0]["key"]), (&json!(1), &json!("harbor:0")));
    assert_eq!(me.ok("POST", "/api/events/templates", list)["unchanged"], 1);
    let version = text(&friend.get("/api/state")["templates"]).to_owned();
    assert_eq!(friend.get("/api/state")["games"][0]["newTasks"], json!(["출석"]));
    let event = me.get("/api/presets/harbor")["events"][0].clone();
    assert_eq!((&event["sourceKey"], &event["kind"]), (&json!("harbor:1:login"), &json!("Season")));

    // 가져간 뒤에 기간을 고치면 그 숙제도 바뀌고, 기다리던 화면에 바로 보인다.
    let taken = friend.ok("POST", "/api/presets/harbor", json!({ "tasks": ["출석"] }));
    let mine = |state: &Value| {
        let tasks = state["games"][0]["tasks"].as_array().unwrap();
        tasks.iter().find(|t| t["key"] == "harbor:1:login").unwrap().clone()
    };
    assert_eq!(mine(&taken)["endsAt"], "2999-01-10T06:00:00+09:00");
    let (waiting, path) = (friend.clone(), format!("/api/state?wait={}", revision(&taken)));
    let waiting = background(move || waiting.get(&path));
    let path = "/api/presets/harbor/events/harbor%3A1%3Alogin";
    let edited = me.ok("PATCH", path, json!({ "endDate": "2999-02-10", "note": "연장됨" }));
    assert_eq!(&edited["events"][0]["note"], "연장됨");
    let (state, took) = waiting.join().unwrap();
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!(
        (&mine(&state)["endsAt"], &mine(&state)["note"]),
        (&json!("2999-02-10T06:00:00+09:00"), &json!("연장됨"))
    );
    // 직접 바꾼 기간은 지킨다.
    let task = format!("/api/tasks/{}", text(&mine(&state)["id"]));
    friend.ok("PATCH", &task, json!({ "endDate": "2999-03-01" }));
    me.ok("PATCH", path, json!({ "endDate": "2999-04-01", "name": "7일 출석" }));
    let kept = mine(&friend.get("/api/state"));
    assert_eq!((&kept["endsAt"], &kept["name"]), (&json!("2999-03-01T06:00:00+09:00"), &json!("7일 출석")));

    // 키를 적지 않으면 만들고, 새로 온 계정은 함께 가져간다.
    let body = json!({ "name": "교환", "endDate": "2999-01-05", "optional": true });
    let added = me.ok("POST", "/api/presets/harbor/events", body);
    let key = text(&added["events"][0]["sourceKey"]).to_owned();
    assert!(added["events"].as_array().unwrap().len() == 2 && key.len() == 32);
    server.stop();
    server.start();
    let late = server.agent("late", &late);
    assert_eq!(late.post("/api/presets/harbor")["games"][0]["tasks"].as_array().unwrap().len(), 14);
    let left = me.ok("DELETE", &format!("/api/presets/harbor/events/{key}"), NONE);
    assert_eq!(left["events"].as_array().unwrap().len(), 1);
    assert_ne!(friend.get("/api/state")["templates"], version.as_str());

    for (method, path, body) in [
        ("POST", "/api/presets/harbor/events", json!({ "name": "종료일 없음" })),
        ("POST", "/api/presets/harbor/events", json!({ "name": "끝난 것", "endDate": "2020-01-01" })),
        ("POST", "/api/presets/harbor/events", json!({ "name": "틀림", "endDate": "2999-01-01", "kind": "Daily" })),
        ("POST", "/api/presets/none/events", json!({ "name": "틀림", "endDate": "2999-01-01" })),
        ("PATCH", "/api/presets/harbor/events/none", json!({ "name": "없는 키", "endDate": "2999-01-01" })),
        ("PATCH", path, json!({ "endDate": null })),
        ("DELETE", "/api/presets/harbor/events/none", NONE),
        ("POST", "/api/events/templates", json!({ "events": [{ "preset": "harbor", "key": "k", "name": "x" }] })),
    ] {
        me.fail(method, path, body, 400);
    }

    // 내 게임을 올리면 공지에서 모은 이벤트도 함께 올라간다.
    let (game, _) = me.seed();
    for body in [
        json!({ "name": "축제", "kind": "Season", "endDate": "2999-12-24", "sourceKey": "star:1" }),
        json!({ "name": "내 약속", "kind": "Season", "endDate": "2999-12-24" }),
    ] {
        me.ok("POST", &format!("{game}/tasks"), body);
    }
    let made = me.ok("POST", "/api/presets", json!({ "gameId": &game[11..] }));
    assert_eq!((names(&made), &made["events"][0]["name"]), (vec!["도전"], &json!("축제")));
    assert!(made["events"].as_array().unwrap().len() == 1);
}

#[test]
fn 리딤코드를_알리고_쓴_것을_적는다() {
    let (mut server, me, friend) = pair();
    let state = friend.post("/api/presets/puzzle");
    assert_eq!(state["games"][0]["codes"], json!([]));
    let (revision, version) = (revision(&state), text(&state["templates"]).to_owned());
    let waiting = friend.clone();
    let path = format!("/api/state?wait={revision}&templates={version}");
    let waiting = background(move || waiting.get(&path));
    std::thread::sleep(Duration::from_millis(200));
    let body = json!({ "code": "한글코드", "rewards": "티켓 ×1", "expires": "2999-12-31" });
    let made = me.ok("POST", "/api/presets/puzzle/codes", body.clone());
    assert_eq!(made["codes"][0]["code"], "한글코드");
    let (state, took) = waiting.join().unwrap();
    assert!(took < Duration::from_secs(5), "{took:?}");
    let code = &state["games"][0]["codes"][0];
    assert_eq!(keys(code), "code expiresAt rewards source url used verified");
    assert!(code["used"] == false && code["verified"] == true && code["expiresAt"] == "3000-01-01T00:00:00+09:00");
    assert_eq!(code["source"], NONE, "관리자가 적은 것에는 출처가 없다");

    // 쓴 것은 계정마다 따로다. 같은 코드를 다시 적으면 바꾼다.
    let game = format!("/api/games/{}", text(&state["games"][0]["id"]));
    let used = friend.ok("POST", &format!("{game}/codes"), json!({ "code": "한글코드" }));
    assert_eq!(used["games"][0]["codes"][0]["used"], true);
    assert_eq!(me.post("/api/presets/puzzle")["games"][0]["codes"][0]["used"], false);
    me.ok("POST", "/api/presets/puzzle/codes", json!({ "code": "한글코드", "rewards": "티켓 ×2" }));
    me.ok(
        "POST",
        "/api/presets/puzzle/codes",
        json!({ "code": "PANCAKES", "url": "https://example.com/", "verified": false }),
    );
    // 다시 켜도 남는다.
    server.stop();
    server.start();
    let codes = friend.get("/api/state")["games"][0]["codes"].clone();
    assert_eq!((codes.as_array().unwrap().len(), &codes[1]["rewards"]), (2, &json!("티켓 ×2")));
    assert!(codes[1]["used"] == true && codes[0]["used"] == false);
    assert!(codes[1]["verified"] == true && codes[0]["verified"] == false);
    let undone = friend.ok("POST", &format!("{game}/codes"), json!({ "code": "한글코드", "used": false }));
    assert_eq!(undone["games"][0]["codes"][1]["used"], false);

    let left = me.ok("DELETE", "/api/presets/puzzle/codes/%ED%95%9C%EA%B8%80%EC%BD%94%EB%93%9C", NONE);
    assert_eq!(left["codes"].as_array().unwrap().len(), 1);
    for (method, path, body) in [
        ("POST", "/api/presets/puzzle/codes", json!({ "code": "A B" })),
        ("POST", "/api/presets/puzzle/codes", json!({ "code": "A", "url": "javascript:1" })),
        ("POST", "/api/presets/puzzle/codes", json!({ "code": "A", "expires": "내일" })),
        ("POST", "/api/presets/puzzle/codes", json!({ "code": "A", "verified": "아니요" })),
        ("POST", "/api/presets/none/codes", json!({ "code": "A" })),
        ("DELETE", "/api/presets/puzzle/codes/NONE", NONE),
    ] {
        me.fail(method, path, body, 400);
    }
    friend.fail("POST", &format!("{game}/codes"), json!({ "code": " " }), 400);
}

#[test]
fn 행동력을_적는다() {
    let (_server, me, _friend) = pair();
    let state = me.post("/api/presets/harbor");
    let game = &state["games"][0];
    assert_eq!((&game["stamina"], &game["staminaKind"]["label"]), (&NONE, &json!("항해력")));
    let path = format!("/api/games/{}/stamina", text(&game["id"]));
    let first = me.ok("POST", &path, json!({ "count": 180 }))["games"][0]["stamina"].clone();
    assert_eq!(keys(&first), "at count fullAt max saved seconds");
    assert_eq!((&first["count"], &first["max"], &first["seconds"]), (&json!(180), &json!(240), &json!(360)));
    assert_eq!(time(&first["fullAt"]).since(time(&first["at"])), 6 * homework_core::time::HOUR);
    let more = me.ok("POST", &path, json!({ "max": 300 }))["games"][0]["stamina"].clone();
    assert_eq!((&more["count"], &more["max"]), (&json!(180), &json!(300)));
    // 쓴 만큼 줄여 적어도 차던 것은 이어서 센다.
    let less = me.ok("POST", &path, json!({ "count": 140 }))["games"][0]["stamina"].clone();
    assert_eq!((&less["count"], &less["at"]), (&json!(140), &first["at"]));
    for body in [json!({ "count": -1 }), json!({ "max": 0 }), json!({ "seconds": 0 }), json!({ "now": 1 })] {
        me.fail("POST", &path, body, 400);
    }
    assert_eq!(me.ok("DELETE", &path, NONE)["games"][0]["stamina"], NONE);
    // 회복 속도를 모르는 게임은 적어야 한다.
    let state = me.post("/api/presets/puzzle");
    let path = format!("/api/games/{}/stamina", text(&state["games"][1]["id"]));
    me.fail("POST", &path, json!({ "count": 1 }), 400);
    me.ok("POST", &path, json!({ "count": 1, "max": 100, "seconds": 60 }));
}

#[test]
fn 설명서대로_부를_수_있다() {
    let (server, me, _friend) = pair();
    server.client().fail("GET", "/api", NONE, 401);
    // 올려 둔 위젯이 없을 때의 404를 없는 주소와 헷갈리지 않게 하나 넣어 둔다.
    std::fs::create_dir(server.widgets()).unwrap();
    std::fs::write(server.widgets().join("HomeworkWidget-1.0.0.exe"), "MZ").unwrap();
    let guide = me.get("/api");
    let endpoints = guide["endpoints"].as_array().unwrap();
    assert!(endpoints.len() > 30 && text(&guide["templates"]).contains("newTasks"));
    for endpoint in endpoints {
        let (method, path) = (text(&endpoint["method"]), text(&endpoint["path"]));
        // 달력 주소는 로그인이 아니라 토큰으로 연다.
        if matches!(path, "/api/logout" | "/api/login" | "/api/calendar.ics") {
            continue;
        }
        let path: Vec<_> = path.split('/').map(|part| if part.starts_with('{') { "none" } else { part }).collect();
        // 본문을 비워 보내면 값이 잘못됐다고 할 뿐, 없는 주소라고 하지 않는다.
        let body = endpoint.get("body").map(|_| json!({}));
        let reply = me.send(method, &path.join("/"), body.as_ref());
        // 검증하는 서버는 밖으로 알림을 보내지 않는다.
        let quiet = path == ["", "api", "notifications", "test"] && reply.status == 403;
        assert!(
            quiet || matches!(reply.status, 200 | 204 | 400),
            "{method} {path:?} {} {}",
            reply.status,
            reply.text()
        );
    }
    assert!(me.fail("GET", "/api/none", NONE, 404).contains("GET /api"));
}
