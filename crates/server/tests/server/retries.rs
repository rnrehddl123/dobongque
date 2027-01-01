//! 답을 잃어 다시 보낸 요청, 다른 기기와 겹친 편집, 저절로 바뀌는 상태.

use crate::support::*;
use dobongque_core::time::{HOUR, MINUTE, format_time};
use dobongque_core::{DateTime, Weekday};
use serde_json::{Value, json};

const NONE: Value = Value::Null;

fn me() -> (Server, Client) {
    let (server, password) = Server::with_user();
    let me = server.agent("me", &password);
    (server, me)
}

/// 위젯이 마지막으로 받은 것.
fn basis(client: &Client) -> Value {
    let now = client.get("/api/sync");
    json!({ "serverId": now["serverId"], "games": now["games"] })
}

fn first(state: &Value) -> &Value {
    &state["games"][0]["tasks"][0]
}

#[test]
fn 답을_잃은_동기화를_이어서_합친다() {
    // 서버가 그대로 켜져 있을 때와 다시 켜진 뒤가 같다.
    for restart in [false, true] {
        let (mut server, me) = me();
        let (game, task) = me.seed();
        let old = basis(&me);
        // 위젯이 모르는 사이 휴대폰에서 게임 이름을 바꾸고 숙제를 더했다.
        me.ok("PATCH", &game, json!({ "name": "휴대폰에서 바꾼 이름" }));
        me.ok("POST", &format!("{game}/tasks"), json!({ "name": "휴대폰에서 더한 것" }));
        let with_note = |note: &str| {
            let mut games = old["games"].clone();
            (games[0]["tasks"][0]["note"], games[0]["tasks"][0]["noteEdited"]) = (note.into(), true.into());
            games
        };
        let send = |id: &str, games: &Value, prior: Value| {
            me.ok("POST", "/api/sync", json!({ "basis": old, "games": games, "requestId": id, "prior": prior }))
        };
        // 서버는 B를 저장했지만 위젯은 답을 받지 못하고 C로 고쳐 다시 보낸다.
        let stored = send("one", &with_note("B"), NONE);
        if restart {
            server.stop();
            server.start();
        }
        // 서버가 모르는 요청이면 B를 다른 기기의 편집으로 본다.
        let prior = |id: &str| json!({ "requestId": id, "games": with_note("B") });
        assert_eq!(first(&send("unknown", &with_note("C"), prior("lost")))["note"], "B");
        let merged = send("two", &with_note("C"), prior("one"));
        assert_eq!(first(&merged)["note"], "C");
        assert!(revision(&merged) > revision(&stored));
        // 위젯이 받지 못한 다른 기기의 편집을 되돌리거나 지운 것으로 보지 않는다.
        assert_eq!(merged["games"][0]["name"], "휴대폰에서 바꾼 이름");
        assert_eq!(merged["games"][0]["tasks"].as_array().unwrap().len(), 2);

        // 이미 합친 요청이 다시 오면 그 뒤에 고친 것을 건드리지 않는다.
        let after = me.ok("PATCH", &task, json!({ "note": "D", "name": "새 이름" }));
        for id in ["two", "one", " two "] {
            let again = send(id, &with_note("C"), NONE);
            assert_eq!((revision(&again), &first(&again)["note"]), (revision(&after), &json!("D")), "{id}");
        }
        for bad in [json!(""), json!("a".repeat(129)), json!(3)] {
            me.fail("POST", "/api/sync", json!({ "games": old["games"], "requestId": bad }), 400);
        }
    }
}

#[test]
fn 고친_것이_없는_동기화는_버전을_올리지_않는다() {
    let (_server, me) = me();
    let (_, task) = me.seed();
    let (now, seen) = (basis(&me), revision(&me.get("/api/state")));
    // 버전이 오르면 기다리던 위젯들이 서로를 끝없이 깨운다. 기준점이 없으면 요청은 적어 두지만 그래도 그대로다.
    for (id, basis) in [("a", now.clone()), ("b", NONE), ("b", NONE)] {
        let same = me.ok("POST", "/api/sync", json!({ "basis": basis, "games": now["games"], "requestId": id }));
        assert_eq!((revision(&same), &same["games"]), (seen, &now["games"]), "{id}");
    }
    // 식별자를 보내지 않는 이전 위젯도 전처럼 합친다.
    let mut games = now["games"].clone();
    games[0]["tasks"][0]["name"] = "이전 위젯".into();
    let old = me.ok("POST", "/api/sync", json!({ "Basis": now, "Games": games }));
    assert_eq!((first(&old)["name"].as_str(), revision(&old)), (Some("이전 위젯"), seen + 1));
    me.ok("PATCH", &task, json!({ "name": "x" }));
}

#[test]
fn 횟수를_다시_보내도_다른_기기의_것을_덮지_않는다() {
    let (mut server, me) = me();
    let (game, task) = me.seed();
    let other = me.ok("POST", &format!("{game}/tasks"), json!({ "name": "다른 숙제", "optional": true }));
    let other = format!("/api/tasks/{}", text(&other["games"][0]["tasks"][1]["id"]));
    let count = |client: &Client, task: &str, body: Value| client.ok("POST", &format!("{task}/count"), body);
    let seen = |state: &Value| (first(state)["count"].as_i64().unwrap(), first(state)["lastRequestId"].clone());
    let stale = me.with("If-Match", format!("\"{}\"", revision(&me.get("/api/state"))));

    assert_eq!(seen(&count(&me, &task, json!({ "count": 3, "requestId": "x" }))), (3, json!("x")));
    assert_eq!(seen(&count(&me, &task, json!({ "count": 1, "requestId": " y " }))), (1, json!("y")));
    // 리뷰 3번: 웹이 1회로 바꾼 답을 잃은 사이 다른 기기가 3회로 끝냈다. 다시 보내도 3회가 남는다.
    let done = count(&me, &task, json!({ "count": 3 }));
    assert_eq!(seen(&done), (3, NONE));
    assert!(first(&done).get("lastRequestId").is_none());
    for id in ["y", "x"] {
        let again = count(&stale, &task, json!({ "count": 1, "requestId": id }));
        assert_eq!((seen(&again), revision(&again)), ((3, NONE), revision(&done)), "옛 버전이어도 412가 아니다");
    }
    // 처음 온 요청이면 전처럼 412이고, 실패한 요청은 저장한 것으로 치지 않는다.
    let fresh = json!({ "count": 2, "requestId": "z" });
    stale.fail("POST", &format!("{task}/count"), fresh.clone(), 412);
    assert_eq!(seen(&count(&me, &task, fresh.clone())), (2, json!("z")));

    // 다른 기기가 바꿨다가 같은 횟수로 돌아와도 이 요청의 것이 아니다.
    count(&me, &task, json!({ "count": 1 }));
    assert_eq!(seen(&count(&me, &task, json!({ "count": 2 }))), (2, NONE));

    // 이름을 고치거나 다른 숙제를 세는 것은 상관없고, 서버를 다시 켜도 남는다.
    count(&me, &task, json!({ "count": 2, "requestId": "w" }));
    me.ok("PATCH", &task, json!({ "name": "새 이름" }));
    count(&me, &other, json!({ "count": 1, "requestId": "v" }));
    server.stop();
    server.start();
    let state = count(&stale, &task, json!({ "count": 0, "requestId": "w" }));
    assert_eq!((seen(&state), &state["games"][0]["tasks"][1]["lastRequestId"]), ((2, json!("w")), &json!("v")));

    // 횟수를 바꾸는 다른 길도 모두 표시를 지운다.
    let synced = |_: &str| {
        let now = basis(&me);
        let mut games = now["games"].clone();
        let task = &mut games[0]["tasks"][0];
        let later = DateTime::now_in_korea().plus(MINUTE).to_string();
        (task["count"], task["countedAt"], task["doneAt"]) = (2.into(), later.into(), NONE);
        me.ok("POST", "/api/sync", json!({ "basis": now, "games": games }));
    };
    let post = |path: &str| drop(me.post(&format!("{game}/{path}")));
    let mark = |_: &str| drop(me.ok("POST", &format!("{game}/mark"), json!({ "done": true })));
    type Way<'a> = (&'a str, &'a dyn Fn(&str));
    let ways: [Way; 4] = [("complete", &post), ("clear", &post), ("mark", &mark), ("sync", &synced)];
    for (name, way) in ways {
        count(&me, &task, json!({ "count": 1, "requestId": format!("before {name}") }));
        way(name);
        assert_eq!(seen(&me.get("/api/state")).1, NONE, "{name}");
    }

    for bad in [json!(""), json!(" "), json!("가".repeat(129)), json!(3)] {
        me.fail("POST", &format!("{task}/count"), json!({ "count": 1, "requestId": bad }), 400);
    }
    // 그 사이 지운 숙제에 다시 보내도 이미 저장한 요청이다.
    count(&me, &task, json!({ "count": 1, "requestId": "last" }));
    me.ok("DELETE", &task, NONE);
    let left = count(&stale, &task, json!({ "count": 1, "requestId": "last" }));
    assert_eq!(left["games"][0]["tasks"].as_array().unwrap().len(), 1);
}

#[test]
fn 목표를_바꿔도_실제로_한_횟수가_남는다() {
    let (_server, me) = me();
    let (_, task) = me.seed();
    me.ok("POST", &format!("{task}/count"), json!({ "count": 2 }));
    let seen = |state: &Value| (first(state)["count"].clone(), first(state)["target"].clone());
    assert_eq!(seen(&me.ok("PATCH", &task, json!({ "target": 4 }))), (json!(2), json!(4)));
    let less = me.ok("PATCH", &task, json!({ "target": 2 }));
    assert!(seen(&less) == (json!(2), json!(2)) && first(&less)["done"] == true);

    let today = DateTime::now_in_korea().date();
    let weekday = |days: i64| Weekday::ALL[today.plus_days(days).weekday() as usize].name();
    let put = |kind: &str, at: DateTime| {
        let (_server, me) = self::me();
        let task =
            json!({ "id": "t", "name": "숙제", "kind": kind, "target": 3, "count": 2, "countedAt": at.to_string() });
        let game =
            json!({ "id": "g", "name": "게임", "resetTime": "00:00", "weeklyResetDay": weekday(-3), "tasks": [task] });
        me.ok("POST", "/api/sync", json!({ "games": [game] }));
        (_server, me)
    };
    // 리뷰 4번 가: 어제 2회 하고 맞춘 숙제를 오늘 휴대폰에서 1회 하고, 오프라인이던 PC는 목표만 바꿨다.
    let (_one, me) = put("Daily", today.plus(-12 * HOUR));
    let old = basis(&me);
    assert_eq!(first(&me.ok("POST", "/api/tasks/t/count", json!({ "count": 1 })))["count"], 1);
    let mut games = old["games"].clone();
    games[0]["tasks"][0]["target"] = 4.into();
    me.ok("POST", "/api/sync", json!({ "basis": old, "games": games }));
    assert_eq!(seen(&me.get("/api/state")), (json!(1), json!(4)));
    // 나: 그제 2회 한 주간 숙제의 초기화를 어제로 옮기며 목표도 바꾸면 지난 횟수는 살아나지 않는다.
    let (_two, me) = put("Weekly", today.plus(-36 * HOUR));
    assert_eq!(first(&me.get("/api/state"))["count"], 2);
    let moved = me.ok("PATCH", "/api/tasks/t", json!({ "resetWeekday": weekday(-1), "target": 4 }));
    assert_eq!(seen(&moved), (json!(0), json!(4)));
}

#[test]
fn 일정이_아닌_숙제는_같은_키의_일정으로_덮지_않는다() {
    let (_server, me) = me();
    let (game, _) = me.seed();
    let event = |name: &str| json!({ "events": [{ "game": &game[11..], "key": "ev-1", "name": name, "end": "2999-01-07", "note": name }] });
    let id = text(&me.ok("POST", "/api/events", event("겨울"))["import"]["items"][0]["id"]).to_owned();
    let path = format!("/api/tasks/{id}");
    let before = me.ok("PATCH", &path, json!({ "kind": "Daily", "name": "매일 접속" }));
    let reason = me.fail("POST", "/api/events", event("봄"), 400);
    assert!(reason.contains("ev-1") && reason.contains("매일 접속"), "{reason}");
    let after = me.get("/api/state");
    assert_eq!((revision(&after), &after["games"]), (revision(&before), &before["games"]));
    me.ok("PATCH", &path, json!({ "sourceKey": null }));
    assert_eq!(me.ok("POST", "/api/events", event("봄"))["import"]["created"], 1);
}

#[test]
fn 숙제가_아주_많아도_동기화한다() {
    let (_server, me) = me();
    let note = "가".repeat(1000);
    let task = |n: usize| json!({ "id": format!("t{n}"), "name": format!("숙제 {n}"), "note": note });
    let games = json!([{ "id": "g", "name": "게임", "tasks": (0..800).map(task).collect::<Vec<_>>() }]);
    let server = me.get("/api/sync")["serverId"].clone();
    let body = json!({ "basis": { "serverId": server, "games": games }, "games": games });
    assert!(body.to_string().len() > 4 * 1024 * 1024);
    me.ok("POST", "/api/sync", json!({ "games": games }));
    assert_eq!(me.ok("POST", "/api/sync", body.clone())["games"][0]["tasks"].as_array().unwrap().len(), 800);
    me.fail("POST", "/api/events", body, 413);
}

#[test]
fn 지운_기록은_한_번만_지금_게임에_맞을_때_되살린다() {
    let (mut server, me) = me();
    let (game, task) = me.seed();
    let tasks = format!("{game}/tasks");
    let add = |key: &str| {
        let body = json!({ "name": key, "kind": "Season", "sourceKey": key, "startDate": "2999-01-07", "endDate": "2999-01-07",
            "endTimeOverride": "06:00" });
        let state = me.ok("POST", &tasks, body);
        let list = state["games"][0]["tasks"].as_array().unwrap();
        format!("/api/tasks/{}", text(&list.iter().find(|t| t["key"] == key).unwrap()["id"]))
    };
    let names = |state: &Value| -> Vec<String> {
        state["games"][0]["tasks"].as_array().unwrap().iter().map(|t| text(&t["name"]).to_owned()).collect()
    };
    let restore = |removed: &Value| json!({ "removed": removed });
    const PATH: &str = "/api/tasks/restore";

    // 05시에 시작해 06시에 끝나던 일정은 게임 초기화가 07시면 시작하기 전에 끝난다.
    let removed = me.ok("DELETE", &add("하루"), NONE)["removed"].clone();
    me.ok("PATCH", &game, json!({ "resetTime": "07:00" }));
    assert!(me.fail("POST", PATH, restore(&removed), 400).contains("하루"));
    let back = me.ok("PATCH", &game, json!({ "resetTime": "05:00" }));
    assert_eq!(names(&back), ["도전"]);

    // 실패한 것은 되살린 것으로 치지 않는다. 답을 잃어 옛 버전으로 다시 보내도 하나만 남는다.
    let stale = me.with("If-Match", format!("\"{}\"", revision(&back)));
    let first = stale.ok("POST", PATH, restore(&removed));
    assert_eq!(names(&first), ["도전", "하루"]);
    server.stop();
    server.start();
    let again = stale.ok("POST", PATH, restore(&removed));
    assert_eq!((revision(&again), &again["games"]), (revision(&first), &first["games"]));
    // 섞어 보내면 남은 것만 되살린다.
    let other = me.ok("DELETE", &task, NONE)["removed"].clone();
    stale.fail("POST", PATH, restore(&other), 412);
    let both = json!([removed[0], other[0]]);
    assert_eq!(names(&me.ok("POST", PATH, restore(&both))), ["도전", "하루"]);

    // 지운 사이 같은 키의 일정을 다시 넣었거나, 같은 기록을 두 번 적었다.
    let event = add("행사");
    let removed = me.ok("DELETE", &event, NONE)["removed"].clone();
    me.fail("POST", PATH, restore(&json!([removed[0], removed[0]])), 400);
    add("행사");
    me.fail("POST", PATH, restore(&removed), 400);
    assert_eq!(names(&me.get("/api/state")), ["도전", "하루", "행사"]);
}

#[test]
fn 정한_날까지_쉬고_저절로_돌아온다() {
    let (_server, me) = me();
    let (game, _) = me.seed();
    let today = DateTime::now_in_korea().date();
    let date = |days: i64| day(today.plus_days(days));
    let edit = |body: Value| me.ok("PATCH", &game, body);
    let seen = |state: &Value| {
        let until = state["games"][0]["pausedUntil"].as_str().map(|text| text[..10].to_owned());
        (state["games"][0]["paused"].as_bool().unwrap(), until)
    };
    assert_eq!(seen(&me.get("/api/state")), (false, None));
    assert_eq!(seen(&edit(json!({ "pausedUntil": date(3) }))), (true, Some(date(3))), "날짜만 적어도 쉰다");
    assert_eq!(
        seen(&edit(json!({ "paused": true, "name": "이름" }))),
        (true, Some(date(3))),
        "이미 쉬면 날짜를 지킨다"
    );
    assert_eq!(seen(&edit(json!({ "paused": true, "pausedUntil": date(5) }))), (true, Some(date(5))));
    assert_eq!(seen(&edit(json!({ "pausedUntil": null }))), (true, None), "직접 꺼낼 때까지 쉰다");
    edit(json!({ "pausedUntil": date(3) }));
    assert_eq!(seen(&edit(json!({ "paused": false, "pausedUntil": date(9) }))), (false, None));
    assert_eq!(seen(&edit(json!({ "paused": true }))), (true, None), "전에 정한 날이 남지 않는다");

    // 꺼낼 날이 지나면 저장된 값을 고치지 않아도 돌아와 있다.
    let back = || {
        edit(json!({ "paused": false }));
        let now = basis(&me);
        let mut games = now["games"].clone();
        (games[0]["paused"], games[0]["pausedUntil"]) = (true.into(), today.to_string().into());
        me.ok("POST", "/api/sync", json!({ "basis": now, "games": games }));
        assert_eq!(me.get("/api/sync")["games"][0]["paused"], true);
        assert_eq!(seen(&me.get("/api/state")), (false, None));
    };
    for (body, expected) in [
        (json!({ "paused": true }), (true, None)),
        (json!({ "paused": true, "pausedUntil": date(2) }), (true, Some(date(2)))),
        (json!({ "pausedUntil": date(2) }), (true, Some(date(2)))),
        (json!({ "pausedUntil": null }), (false, None)),
        (json!({ "muted": true }), (false, None)),
        (json!({ "paused": false }), (false, None)),
    ] {
        back();
        assert_eq!(seen(&edit(body.clone())), expected, "{body}");
    }
    for bad in [json!("내일"), json!("2027-02-30"), json!(3)] {
        me.fail("PATCH", &game, json!({ "pausedUntil": bad }), 400);
    }
}

#[test]
fn 입장_마감을_알려_준다() {
    let (_server, me) = me();
    let (_, task) = me.seed();
    let path = format!("{task}/count");
    let seen = |state: &Value| {
        let task = first(state);
        (task["cutoffMinutes"].clone(), task["deadline"].clone(), task["pastCutoff"].clone())
    };
    assert_eq!(seen(&me.get("/api/state")), (NONE, NONE, json!(false)));
    // 30분쯤 뒤에 초기화하지만 한 시간 전부터 입장이 막힌다.
    let reset = format_time(DateTime::now_in_korea().plus(30 * MINUTE).time_of_day() / MINUTE * MINUTE);
    let closed = me.ok("PATCH", &task, json!({ "kind": "Daily", "resetTimeOverride": reset, "cutoffMinutes": 60 }));
    assert_eq!((&seen(&closed).0, &seen(&closed).2), (&json!(60), &json!(true)));
    let until = |state: &Value| time(&first(state)["nextReset"]).since(time(&first(state)["deadline"]));
    assert_eq!(until(&closed), HOUR);
    assert_eq!(first(&me.ok("POST", &path, json!({ "count": 3 })))["pastCutoff"], false, "끝냈으면 상관없다");
    me.ok("POST", &path, json!({ "count": 0 }));
    let open = me.ok("PATCH", &task, json!({ "cutoffMinutes": 5 }));
    assert_eq!((until(&open), &first(&open)["pastCutoff"]), (5 * MINUTE, &json!(false)));
    for bad in [json!(0), json!(721), json!("20"), json!(1.5)] {
        me.fail("PATCH", &task, json!({ "cutoffMinutes": bad }), 400);
    }
    assert_eq!(first(&me.ok("PATCH", &task, json!({ "name": "그대로" })))["cutoffMinutes"], 5);
    let season = me.ok("PATCH", &task, json!({ "kind": "Season", "endDate": "2999-01-01" }));
    assert_eq!(seen(&season), (NONE, NONE, json!(false)));
    me.ok("PATCH", &task, json!({ "kind": "Daily", "cutoffMinutes": 5 }));
    assert_eq!(seen(&me.ok("PATCH", &task, json!({ "cutoffMinutes": null }))), (NONE, NONE, json!(false)));
}
