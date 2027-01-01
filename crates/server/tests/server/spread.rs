//! 템플릿에서 고친 것이 이미 가져간 계정의 숙제에 옮겨지는 차례와, 가져올 때의 규칙.

use crate::support::*;
use serde_json::{Value, json};
use std::fs;

const NONE: Value = Value::Null;
const HARBOR: &str = "/api/presets/harbor";

/// 관리자 `me`와, 달빛 항구을 가져간 보통 계정 `friend`. 그 숙제 파일의 이름도 돌려준다.
fn pair() -> (Server, Client, Client, String) {
    let (server, password) = Server::with_user();
    server.user(&["admin", "me"]);
    let friend = server.add_user(&["friend"]);
    let (me, friend) = (server.agent("me", &password), server.agent("friend", &friend));
    friend.post(HARBOR);
    // 숙제 파일은 처음 쓸 때 만들므로 아직 친구의 것뿐이다.
    let files = server.files().into_iter().map(|(name, _)| name);
    let mine: Vec<_> = files.filter(|name| name.starts_with("user-")).collect();
    let [file] = &mine[..] else { panic!("{mine:?}") };
    let file = file.clone();
    (server, me, friend, file)
}

/// 달빛 항구 템플릿의 첫 숙제: 고치는 주소와 이름
fn target(me: &Client) -> (String, String) {
    let task = &me.get(HARBOR)["tasks"][0];
    (format!("{HARBOR}/tasks/{}", text(&task["id"])), text(&task["name"]).to_owned())
}

fn find(state: &Value, name: &str) -> Value {
    let games = state["games"].as_array().unwrap();
    let mut tasks = games.iter().flat_map(|game| game["tasks"].as_array().unwrap());
    tasks.find(|task| task["name"] == name).unwrap_or_else(|| panic!("{name}이 없다")).clone()
}

#[test]
fn 옮기지_못한_계정을_알리고_다음에_차례로_잇는다() {
    const FAILED: &str = "x-dobongque-failed-accounts";
    let (mut server, me, friend, file) = pair();
    let (path, name) = target(&me);
    let patch = |note: &str| {
        let reply = me.send("PATCH", &path, Some(&json!({ "note": note })));
        assert_eq!(reply.status, 200, "{}", reply.text());
        reply.header(FAILED).map(str::to_owned)
    };
    let note = |client: &Client| find(&client.get("/api/state"), &name)["note"].clone();
    assert_eq!(patch("하나"), None, "모두 옮겼으면 머리글이 없다");
    assert_eq!(note(&friend), "하나");

    // 친구의 파일을 읽을 수 없는 동안 여러 번 고친다.
    server.stop();
    let good = fs::read(server.data(&file)).unwrap();
    fs::write(server.data(&file), b"broken").unwrap();
    server.start();
    for text in ["둘", "셋"] {
        assert_eq!(patch(text).as_deref(), Some("1"));
    }
    assert!(server.log().contains("계정 1개에 옮기지 못했습니다"), "{}", server.log());
    friend.fail("GET", "/api/state", NONE, 500);
    fs::write(server.data(&file), good).unwrap();
    // 되살아나면 처음 열 때 밀린 것을 차례로 옮긴다. 다시 켜도 두 번 옮기지 않는다.
    assert_eq!(note(&friend), "셋");
    let seen = revision(&friend.get("/api/state"));
    server.stop();
    server.start();
    assert_eq!((note(&friend).as_str(), revision(&friend.get("/api/state"))), (Some("셋"), seen));

    // 기록 파일이 없는 2.9.0의 폴더로 되돌아가도 그 뒤의 변경은 옮긴다.
    server.stop();
    fs::remove_file(server.data("templates_log.enc")).unwrap();
    server.start();
    assert_eq!(patch("넷"), None);
    assert_eq!(note(&friend), "넷");
}

#[test]
fn 연달아_고쳐도_모든_계정이_같은_순서로_받는다() {
    let (_server, me, friend, _) = pair();
    let (path, name) = target(&me);
    let editors: Vec<_> = ["가", "나", "다"]
        .map(|who| (me.clone(), path.clone(), who))
        .map(|(me, path, who)| {
            background(move || (0..8).for_each(|n| drop(me.ok("PATCH", &path, json!({ "note": format!("{who}{n}") })))))
        })
        .into();
    editors.into_iter().for_each(|editor| editor.join().unwrap().0);
    // 노트는 바로 앞의 템플릿과 같을 때만 따라가므로, 하나라도 앞지르거나 빠지면 중간 값에 머문다.
    let last = me.get(HARBOR)["tasks"][0]["note"].clone();
    assert_eq!(find(&friend.get("/api/state"), &name)["note"], last);
}

#[test]
fn 직접_적은_노트는_템플릿의_노트에_덮이지_않는다() {
    let (_server, me, friend, _) = pair();
    let (path, name) = target(&me);
    let template = |note: Value| drop(me.ok("PATCH", &path, json!({ "note": note })));
    let note = || find(&friend.get("/api/state"), &name)["note"].clone();
    let snapshot = || {
        let now = friend.get("/api/sync");
        json!({ "serverId": now["serverId"], "games": now["games"] })
    };
    let place = |games: &Value| games[0]["tasks"].as_array().unwrap().iter().position(|t| t["name"] == name.as_str());
    let send =
        |basis: &Value, games: &Value| drop(friend.ok("POST", "/api/sync", json!({ "basis": basis, "games": games })));

    // 리뷰 5번 가: 오프라인에서 적는 사이 관리자가 템플릿에 노트를 달았다.
    let old = snapshot();
    let at = place(&old["games"]).unwrap();
    let mut games = old["games"].clone();
    (games[0]["tasks"][at]["note"], games[0]["tasks"][at]["noteEdited"]) = ("내 메모".into(), true.into());
    template(json!("공략"));
    assert_eq!(note(), "공략");
    send(&old, &games);
    assert_eq!(note(), "내 메모");

    // 표시를 모르는 2.9.0 위젯이 빼고 보내도 서버가 기억한다.
    let mut now = snapshot();
    now["games"][0]["tasks"][at].as_object_mut().unwrap().remove("noteEdited").unwrap();
    send(&now, &now["games"]);
    template(json!("새 공략"));
    assert_eq!(note(), "내 메모");

    // 나: 직접 지운 노트는 템플릿에서 지웠다 다시 적어도 돌아오지 않는다.
    let mine = format!("/api/tasks/{}", text(&find(&friend.get("/api/state"), &name)["id"]));
    friend.ok("PATCH", &mine, json!({ "note": null }));
    template(NONE);
    template(json!("또 새 공략"));
    assert_eq!(note(), NONE);
}

#[test]
fn 이전_버전의_계정도_템플릿을_따라간다() {
    // 2.9.0이 저장한 모양에는 새 항목이 하나도 없다.
    let mut server = Server::new();
    let name =
        dobongque_core::presets::PRESETS.iter().find(|preset| preset.id == "harbor").unwrap().tasks[0].name.clone();
    let task = json!({ "id": "t", "name": name, "kind": "Daily" });
    let game = json!({ "id": "g", "name": "달빛 항구", "presetId": "harbor", "tasks": [task] });
    let old = json!({ "serverId": "s", "revision": 7, "games": [game], "deleted": [], "nextBoundary": null });
    fs::write(server.data("data.json"), old.to_string()).unwrap();
    let password = server.add_user(&["me", "--old-data"]);
    server.user(&["admin", "me"]);
    server.start();
    let me = server.agent("me", &password);
    assert_eq!(revision(&me.get("/api/state")), 7, "옮길 것이 없으면 그대로다");
    me.ok("PATCH", &target(&me).0, json!({ "note": "공략", "cutoffMinutes": 20 }));
    let task = find(&me.get("/api/state"), &name);
    assert_eq!((&task["note"], &task["cutoffMinutes"]), (&json!("공략"), &NONE), "마감은 저마다 정하는 것이다");
}

#[test]
fn 쉬던_게임에_숙제를_더하면_꺼낸다() {
    let (_server, me, friend, _) = pair();
    for preset in ["harbor", "galaxy"] {
        let body = json!({ "name": "새 던전", "kind": "Weekly", "cutoffMinutes": 20 });
        me.ok("POST", &format!("/api/presets/{preset}/tasks"), body);
    }
    friend.ok("POST", "/api/presets/galaxy", json!({ "tasks": ["새 던전"] }));
    for index in [0, 1] {
        let id = text(&friend.get("/api/state")["games"][index]["id"]).to_owned();
        let rest = json!({ "paused": true, "pausedUntil": "2999-01-01" });
        assert_eq!(friend.ok("PATCH", &format!("/api/games/{id}"), rest)["games"][index]["paused"], true);
    }
    let paused = |state: &Value| [0, 1].map(|i| state["games"][i]["paused"].as_bool().unwrap());
    let state = friend.ok("POST", HARBOR, json!({ "tasks": ["새 던전"] }));
    assert_eq!((paused(&state), &state["games"][0]["pausedUntil"]), ([false, true], &NONE));
    assert_eq!(find(&state, "새 던전")["cutoffMinutes"], 20, "템플릿의 마감도 함께 온다");
    // 이미 있는 숙제만 골라 실제로 더한 것이 없으면 보관과 복귀일을 유지한다.
    let same = friend.ok("POST", "/api/presets/galaxy", json!({ "tasks": ["새 던전"] }));
    assert_eq!(paused(&same), [false, true]);
    assert!(same["games"][1]["pausedUntil"].as_str().unwrap().starts_with("2999-01-01"));
}
