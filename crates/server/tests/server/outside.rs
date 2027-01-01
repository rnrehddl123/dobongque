//! 숙제를 밖으로 내보내는 길(알림과 달력 구독)과 밖에서 리딤코드를 모으는 길. 쉬는 게임과 종료 시각도 여기서 함께 본다.

use crate::support::*;
use serde_json::{Value, json};
use std::fs;
use std::time::{Duration, Instant};

const NONE: Value = Value::Null;
const HOOK: &str = "https://discord.com/api/webhooks/123456789012345678/abcdefghijklmnopqrstuvwxyz0123";

#[test]
fn 알림을_받을_곳을_저장하고_가려서_보여_준다() {
    let (mut server, password) = Server::with_user();
    let friend = server.add_user(&["friend"]);
    let me = server.login("me", &password);
    let blank = me.get("/api/notifications");
    assert_eq!(
        blank,
        json!({
            "enabled": false, "target": null, "resetMinutes": 60, "stamina": true, "staminaMinutes": 60, "codes": true,
            "lastSentAt": null, "lastError": null
        })
    );
    let saved = me.ok(
        "PATCH",
        "/api/notifications",
        json!({ "target": { "kind": "discord", "url": HOOK }, "resetMinutes": 90 }),
    );
    assert_eq!(saved["target"], json!({ "kind": "discord", "hint": "디스코드 웹훅 …5678" }));
    let changed = me.ok("PATCH", "/api/notifications", json!({ "codes": false }));
    assert_eq!((&changed["target"], &changed["resetMinutes"]), (&saved["target"], &json!(90)), "적은 것만 고친다");
    for body in [
        json!({ "target": { "kind": "discord", "url": "https://example.com/api/webhooks/1/2" } }),
        json!({ "target": { "kind": "ntfy", "url": "https://192.168.1.100/topic" } }),
        json!({ "target": { "kind": "ntfy", "url": "http://ntfy.sh/topic" } }),
        json!({ "target": null }),
        json!({ "resetMinutes": -1 }),
        json!({ "sent": [] }),
    ] {
        let message = me.fail("PATCH", "/api/notifications", body, 400);
        assert!(!message.contains("example.com") && !message.contains("192.168"), "{message}");
    }
    assert!(me.fail("POST", "/api/notifications/test", NONE, 403).contains("보내지 않게"));

    // 다른 계정에는 보이지 않고, 껐다 켜도 남으며, 파일과 기록에서 주소를 알아볼 수 없다.
    let friend = server.login("friend", &friend);
    assert_eq!(friend.get("/api/notifications"), blank);
    server.stop();
    server.start();
    assert_eq!(me.get("/api/notifications"), changed);
    let files = server.files();
    assert_eq!(files.iter().filter(|(name, _)| name.starts_with("notify-")).count(), 1);
    let secret = b"abcdefghijklmnopqrstuvwxyz0123";
    assert!(files.iter().all(|(_, bytes)| !bytes.windows(secret.len()).any(|part| part == secret)));
    assert!(!server.log().contains("webhooks"));

    me.done("DELETE", "/api/notifications", NONE);
    me.done("DELETE", "/api/notifications", NONE);
    assert_eq!(me.get("/api/notifications"), blank);
    me.ok("PATCH", "/api/notifications", json!({ "target": { "kind": "discord", "url": HOOK } }));
    server.user(&["remove", "me"]);
    assert!(server.files().iter().all(|(name, _)| !name.starts_with("notify-")), "계정을 지우면 함께 지운다");
}

#[test]
fn 달력_앱이_로그인_없이_읽는다() {
    let (mut server, password) = Server::with_user();
    let me = server.login("me", &password);
    let (game, _) = me.seed();
    let season =
        |name: &str, end: &str| json!({ "name": name, "kind": "Season", "startDate": "2026-12-01", "endDate": end });
    me.ok("POST", &format!("{game}/tasks"), season("축제", "2999-12-24"));
    let state = me.ok("POST", "/api/games", json!({ "name": "둘째" }));
    let second = format!("/api/games/{}", text(&state["games"][1]["id"]));
    let state = me.ok("POST", &format!("{second}/tasks"), season("공연", "2999-11-24"));
    let show = format!("/api/tasks/{}", text(&state["games"][1]["tasks"][0]["id"]));

    assert_eq!(me.get("/api/calendar"), json!({ "issuedAt": null }));
    let url = text(&me.post("/api/calendar")["url"]).to_owned();
    let path = url.strip_prefix("http://127.0.0.1").unwrap();
    assert!(path.starts_with("/api/calendar.ics?token=") && !me.get("/api/calendar")["issuedAt"].is_null());

    // 쿠키 없이 읽는다. 이 토큰으로 다른 것은 할 수 없다.
    let guest = server.client();
    let read = |path: &str| {
        let reply = guest.raw("GET", path, "");
        assert_eq!((reply.status, reply.header("content-type")), (200, Some("text/calendar; charset=utf-8")));
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        // 긴 줄은 접혀 있다.
        reply.text().replace("\r\n ", "")
    };
    let names = |text: &str| ["축제", "공연"].map(|name| text.contains(name));
    let all = read(path);
    assert!(all.starts_with("BEGIN:VCALENDAR\r\n") && all.ends_with("END:VCALENDAR\r\n"));
    assert_eq!(names(&all), [true, true]);
    assert_eq!(names(&read(&format!("{path}&gameId={}", &second[11..]))), [false, true]);
    me.ok("POST", &format!("{show}/count"), json!({ "count": 1 }));
    assert_eq!(names(&read(&format!("{path}&undone=true"))), [true, false]);
    let packed = guest.with("Accept-Encoding", "gzip").raw("GET", path, "");
    assert_eq!((packed.status, packed.header("content-encoding")), (200, Some("gzip")));
    assert_eq!(packed.header("vary"), Some("Accept-Encoding"));
    me.ok("PATCH", &second, json!({ "paused": true }));
    assert_eq!(names(&read(path)), [true, false], "쉬는 게임은 빠진다");
    guest.fail("GET", &format!("{path}&gameId=none"), NONE, 400);

    let token = path.split_once('=').unwrap().1;
    guest.bearer(token).fail("GET", "/api/state", NONE, 401);
    guest.with("Cookie", format!("dq_session={token}")).fail("GET", "/api/state", NONE, 401);
    for wrong in ["/api/calendar.ics", "/api/calendar.ics?token=", "/api/calendar.ics?token=00"] {
        guest.fail("GET", wrong, NONE, 401);
    }
    me.fail("POST", "/api/calendar.ics", NONE, 404);

    server.stop();
    assert!(server.files().iter().all(|(_, bytes)| !bytes.windows(64).any(|part| part == token.as_bytes())));
    server.start();
    read(path);
    let next = text(&me.post("/api/calendar")["url"]).to_owned();
    guest.fail("GET", path, NONE, 401);
    let next = next.strip_prefix("http://127.0.0.1").unwrap();
    read(next);
    me.done("DELETE", "/api/calendar", NONE);
    guest.fail("GET", next, NONE, 401);
    assert_eq!(me.get("/api/calendar"), json!({ "issuedAt": null }));
    let again = text(&me.post("/api/calendar")["url"]).to_owned();
    server.user(&["remove", "me"]);
    guest.fail("GET", again.strip_prefix("http://127.0.0.1").unwrap(), NONE, 401);
}

/// 검증은 밖으로 나가지 않으므로 이 PC의 닫힌 포트를 적는다. 목록을 읽는 것은 `collect.rs`의 시험이 본다.
#[test]
fn 적어_둔_곳에서만_리딤코드를_모은다() {
    let (mut server, password) = Server::with_user();
    let path = "/api/codes/status";
    assert!(server.login("me", &password).fail("GET", path, NONE, 403).contains("관리자"));
    server.user(&["admin", "me"]);
    let me = server.login("me", &password);
    assert_eq!(me.get(path), json!({ "sources": [] }), "적어 둔 곳이 없으면 모으지 않는다");

    let file = server.data("sources.json");
    let source =
        |preset: &str| json!({ "preset": preset, "format": "rss", "url": "https://127.0.0.1:1/codes.xml?key=secret" });
    server.stop();
    fs::write(&file, json!({ "codes": [source("harbor"), source("none")] }).to_string()).unwrap();
    server.start();
    let limit = Instant::now() + Duration::from_secs(30);
    let sources = loop {
        let status = me.get(path);
        let sources = status["sources"].as_array().unwrap();
        if sources.iter().all(|source| !source["checkedAt"].is_null()) {
            break sources.clone();
        }
        assert!(Instant::now() < limit, "{status}");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(sources.len(), 2);
    assert_eq!(keys(&sources[0]), "checkedAt count error preset site succeededAt");
    assert_eq!([&sources[0]["preset"], &sources[0]["site"]], ["harbor", "127.0.0.1"]);
    assert_eq!([&sources[0]["count"], &sources[0]["succeededAt"]], [&NONE, &NONE]);
    assert!(text(&sources[0]["error"]).contains("연결할 수 없습니다"), "{sources:?}");
    assert!(text(&sources[1]["error"]).contains("'none'"), "없는 템플릿이면 받지 않고 알린다");
    let log = server.log();
    assert!(log.contains("harbor의 리딤코드를 모으지 못했습니다") && !log.contains("secret"), "{log}");

    // 잘못 적은 것을 조용히 넘기면 왜 모이지 않는지 알 수 없으므로 켜지지 않는다.
    server.stop();
    for wrong in ["{", r#"{"codes":[{"preset":"harbor","format":"rss","url":"http://example.com/codes.xml"}]}"#] {
        fs::write(&file, wrong).unwrap();
        let (ok, message) = server.run(&[]);
        assert!(!ok && message.contains("sources.json"), "{message}");
    }
    fs::remove_file(file).unwrap();
    server.start();
    assert_eq!(me.get(path), json!({ "sources": [] }));
}

/// 이전 버전이 저장한 것처럼, 게임 시각 09:00에 당일 08:00에 끝나는 일정을 동기화로 넣는다.
fn put_reversed(client: &Client) {
    let task = json!({
        "Id": "rt", "Name": "뒤집힌 행사", "Kind": "Season", "StartDate": "2999-12-26T00:00:00",
        "EndDate": "2999-12-26T00:00:00", "EndTimeOverride": "08:00"
    });
    let games = json!([{ "Id": "rg", "Name": "이전 게임", "ResetTime": "09:00", "Tasks": [task] }]);
    client.ok("POST", "/api/sync", json!({ "Games": games }));
}

#[test]
fn 뒤집힌_일정은_달력에서_빼고_알린다() {
    let (server, password) = Server::with_user();
    let me = server.login("me", &password);
    put_reversed(&me);
    let task = |state: &Value| state["games"][0]["tasks"][0].clone();
    let state = me.get("/api/state");
    assert_eq!((&task(&state)["reversed"], &task(&state)["active"]), (&json!(true), &json!(false)));
    let url = text(&me.post("/api/calendar")["url"]).to_owned();
    let path = url.strip_prefix("http://127.0.0.1").unwrap();
    let read = || server.client().raw("GET", path, "").text().replace("\r\n ", "");
    assert!(!read().contains("뒤집힌 행사") && read().ends_with("END:VCALENDAR\r\n"));
    // 이미 뒤집힌 것을 고치지 않는 변경은 막지 않는다. 고치면 달력에 돌아온다.
    me.ok("PATCH", "/api/games/rg", json!({ "name": "새 이름", "resetTime": "10:00" }));
    me.fail("PATCH", "/api/tasks/rt", json!({ "endTimeOverride": "09:59" }), 400);
    let state = me.ok("PATCH", "/api/tasks/rt", json!({ "endTimeOverride": "10:01" }));
    assert_eq!(task(&state)["reversed"], false);
    assert!(read().contains("뒤집힌 행사") && read().contains("29991226T010100Z"));
}

#[test]
fn 기간을_뒤집는_변경은_어디서든_거부한다() {
    let (server, password) = Server::with_user();
    server.user(&["admin", "me"]);
    let me = server.login("me", &password);
    let (game, _) = me.seed();
    me.ok("PATCH", &game, json!({ "resetTime": "05:00" }));
    let event = |end: &str| {
        json!({
            "name": "당일 행사", "kind": "Season", "startDate": "2999-12-26", "endDate": "2999-12-26", "endTimeOverride": end
        })
    };
    me.ok("POST", &format!("{game}/tasks"), event("08:00"));
    let message = me.fail("PATCH", &game, json!({ "name": "바뀐 이름", "resetTime": "09:00" }), 400);
    assert!(message.contains("09:00") && message.contains("'당일 행사'"), "{message}");
    let now = &me.get("/api/state")["games"][0];
    assert_eq!((&now["name"], &now["resetTime"]), (&json!("가나다"), &json!("05:00")), "아무것도 바꾸지 않는다");
    me.ok("PATCH", &game, json!({ "resetTime": "07:59" }));

    // 템플릿에서는 템플릿의 시각으로 본다. 은하 탐험대는 04:00이다.
    let shared = |start: Value, end: &str| {
        json!({
            "preset": "galaxy", "key": "ev:day", "name": "하루", "start": "2999-12-26", "end": "2999-12-26",
            "startTime": start, "endTime": end
        })
    };
    let list = |event: Value| json!({ "events": [event] });
    let one = |end: &str| {
        json!({
            "sourceKey": "ev:day", "name": "하루", "startDate": "2999-12-26", "endDate": "2999-12-26", "endTimeOverride": end
        })
    };
    me.post("/api/presets/galaxy");
    for path in ["/api/events", "/api/events/templates"] {
        me.fail("POST", path, list(shared(NONE, "01:00")), 400);
    }
    me.fail("POST", "/api/presets/galaxy/events", one("01:00"), 400);
    assert!(me.get("/api/presets/galaxy")["events"].as_array().is_none_or(Vec::is_empty), "템플릿에 남지 않는다");
    me.ok("POST", "/api/presets/galaxy/events", one("05:30"));
    me.fail("PATCH", "/api/presets/galaxy/events/ak%3Aday", json!({ "endTimeOverride": "04:00" }), 400);
    me.fail("PATCH", "/api/presets/galaxy", json!({ "resetTime": "06:00" }), 400);

    // 내 게임의 시각이 템플릿과 달라 뒤집히면 가져오지 않는다.
    let galaxy = |state: &Value| {
        state["games"].as_array().unwrap().iter().find(|game| game["presetId"] == "galaxy").unwrap().clone()
    };
    let mine = galaxy(&me.get("/api/state"));
    let path = format!("/api/games/{}", text(&mine["id"]));
    me.ok("PATCH", &path, json!({ "resetTime": "06:00" }));
    me.fail("POST", "/api/presets/galaxy", json!({ "tasks": ["하루"] }), 400);
    let count = |state: &Value| galaxy(state)["tasks"].as_array().unwrap().len();
    assert_eq!(count(&me.get("/api/state")), mine["tasks"].as_array().unwrap().len());
    me.ok("PATCH", &path, json!({ "resetTime": "04:00" }));
    let state = me.ok("POST", "/api/presets/galaxy", json!({ "tasks": ["하루"] }));
    assert_eq!(count(&state), mine["tasks"].as_array().unwrap().len() + 1);
}

#[test]
fn 개별_시각이_기본과_다른_일일_숙제만_가려_준다() {
    let (server, password) = Server::with_user();
    let me = server.login("me", &password);
    let id = text(&me.ok("POST", "/api/games", json!({ "name": "게임", "resetTime": "12:03" }))["games"][0]["id"])
        .to_owned();
    let tasks = format!("/api/games/{id}/tasks");
    me.ok("POST", &tasks, json!({ "name": "기본" }));
    for time in ["09:03", "18:00", "12:03"] {
        me.ok("POST", &tasks, json!({ "name": time, "resetTimeOverride": time }));
    }
    let state = me.ok("POST", &tasks, json!({ "name": "주간", "kind": "Weekly" }));
    let game = &state["games"][0];
    let tasks = game["tasks"].as_array().unwrap();
    let own: Vec<_> = tasks.iter().map(|task| (text(&task["name"]), task["ownReset"].as_bool().unwrap())).collect();
    assert_eq!(own, [("기본", false), ("09:03", true), ("18:00", true), ("12:03", false), ("주간", true)]);
    // 카드 위쪽에 쓰는 것은 가장 가까운 일일 초기화 그대로다.
    let first = tasks[..4].iter().map(|task| time(&task["nextReset"])).min().unwrap();
    assert_eq!(time(&game["nextDailyReset"]), first);
}

#[test]
fn 게임을_쉬게_하고_종료_시각을_따로_둔다() {
    let (server, password) = Server::with_user();
    let me = server.login("me", &password);
    let (game, _) = me.seed();
    let state = me.ok("PATCH", &game, json!({ "paused": true, "muted": true }));
    assert_eq!([&state["games"][0]["paused"], &state["games"][0]["muted"]], [&json!(true), &json!(true)]);
    let state = me.ok("PATCH", &game, json!({ "paused": false }));
    assert_eq!([&state["games"][0]["paused"], &state["games"][0]["muted"]], [&json!(false), &json!(true)]);
    me.fail("PATCH", &game, json!({ "paused": 1 }), 400);

    let tasks = format!("{game}/tasks");
    let day = |start: &str, end: &str| {
        json!({
            "name": "당일 이벤트", "kind": "Season", "startDate": "2999-12-26", "endDate": "2999-12-26",
            "resetTimeOverride": start, "endTimeOverride": end
        })
    };
    let state = me.ok("POST", &tasks, day("18:00", "23:00"));
    let task = &state["games"][0]["tasks"][1];
    let times = [&task["startsAt"], &task["endsAt"], &task["endTimeOverride"]];
    assert_eq!(times, ["2999-12-26T18:00:00+09:00", "2999-12-26T23:00:00+09:00", "23:00"]);
    me.fail("POST", &tasks, day("18:00", "18:00"), 400);
    me.fail("POST", &tasks, day("18:00", "24:00"), 400);
    let path = format!("/api/tasks/{}", text(&task["id"]));
    me.fail("PATCH", &path, json!({ "endTimeOverride": null }), 400);
    let state = me.ok("PATCH", &path, json!({ "endDate": "2999-12-28", "endTimeOverride": null }));
    assert_eq!(state["games"][0]["tasks"][1]["endsAt"], "2999-12-28T18:00:00+09:00");

    // 자동으로 모은 일정과 템플릿의 이벤트에도 적을 수 있다.
    server.user(&["admin", "me"]);
    let event = json!({
        "preset": "harbor", "key": "harbor:live", "name": "생방송", "start": "2999-12-26", "end": "2999-12-26",
        "startTime": "20:00", "endTime": "21:30"
    });
    assert_eq!(me.ok("POST", "/api/events/templates", json!({ "events": [event] }))["created"], 1);
    let shared = &me.get("/api/presets/harbor")["events"][0];
    assert_eq!([&shared["resetTimeOverride"], &shared["endTimeOverride"]], ["20:00", "21:30"]);
    let path = "/api/presets/harbor/events/harbor%3Alive";
    assert_eq!(me.ok("PATCH", path, json!({ "endTimeOverride": "22:00" }))["events"][0]["endTimeOverride"], "22:00");
}
