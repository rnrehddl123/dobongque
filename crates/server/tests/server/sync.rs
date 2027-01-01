//! 위젯이 쓰는 동기화 클라이언트를 실제 서버에 연결해 확인한다.

use crate::support::*;
use dobongque_core::client::{FailureKind, SyncClient, login};
use dobongque_core::ops::{GameOptions, TaskOptions, WidgetSettings};
use dobongque_core::sync::{PriorSync, SyncResult};
use dobongque_core::time::{HOUR, SECOND};
use dobongque_core::{AppData, DateTime, Homework, SyncCheckpoint, Task, TaskKind, Theme};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::time::Duration;

struct Home {
    server: Server,
    token: String,
    web: Client,
}

impl Home {
    fn new() -> Self {
        let (server, password) = Server::with_user();
        let token = login(&server.url(), "me", &password).unwrap();
        let web = server.login("me", &password);
        Self { server, token, web }
    }

    fn device(&self) -> SyncClient {
        SyncClient::new(&self.server.url(), &self.token).unwrap()
    }
}

/// 받은 결과를 저장하고 다시 읽은 것처럼 바꾼다.
fn adopt(result: SyncResult) -> AppData {
    result.data
}

fn task(data: &AppData, id: &str) -> Task {
    let mut found = data.games.iter().flat_map(|g| &g.tasks).filter(|t| t.id == id);
    found.next().unwrap_or_else(|| panic!("{id}이 없다")).clone()
}

fn has(data: &AppData, id: &str) -> bool {
    data.games.iter().any(|g| g.id == id || g.tasks.iter().any(|t| t.id == id))
}

fn edit<T>(data: &mut AppData, change: impl FnOnce(&mut Homework, DateTime) -> dobongque_core::ops::Result<T>) -> T {
    change(&mut Homework::open(data).unwrap(), DateTime::now()).unwrap()
}

/// 게임 하나에 중요 숙제 a(3회), b와 부가 숙제 c가 있는 데이터와 그 ID들.
fn sample() -> (AppData, [String; 4]) {
    let mut data = AppData::default();
    let ids = edit(&mut data, |ops, _| {
        let g = ops.add_game(GameOptions::new("게임"))?.id.clone();
        let a = ops.add_task(&g, TaskOptions { target: 3, ..TaskOptions::new("a", TaskKind::Season) })?.id.clone();
        let b = ops.add_task(&g, TaskOptions::new("b", TaskKind::Season))?.id.clone();
        let c =
            ops.add_task(&g, TaskOptions { is_optional: true, ..TaskOptions::new("c", TaskKind::Season) })?.id.clone();
        Ok([g, a, b, c])
    });
    (data, ids)
}

/// 위젯이 계정을 바꿀 때 하는 일. 계정마다 ID가 다르고, 빈 기준점으로 맞추면 그 계정의 것만 받는다.
#[test]
fn 계정마다_숙제가_따로다() {
    let home = Home::new();
    home.web.post("/api/presets/puzzle");
    let password = home.server.add_user(&["friend"]);
    let url = home.server.url();
    let friend = SyncClient::new(&url, &login(&url, "friend", &password).unwrap()).unwrap();
    let account = |device: &SyncClient| device.snapshot().unwrap().server_id;
    let (mine, theirs) = (account(&home.device()), account(&friend));
    assert!(mine != theirs && mine == account(&home.device()));
    assert!(friend.snapshot().unwrap().games.is_empty() && home.device().snapshot().unwrap().games.len() == 1);

    let owner = |id: &str| AppData {
        sync_base: Some(SyncCheckpoint { server_id: id.into(), games: vec![] }),
        ..AppData::default()
    };
    let first = friend.sync(&owner(&theirs)).unwrap().data;
    assert!(first.games.is_empty() && first.sync_base.unwrap().server_id == theirs);
    let (data, [g, ..]) = sample();
    assert!(has(&friend.sync(&data).unwrap().data, &g));
    let back = home.device().sync(&owner(&mine)).unwrap().data;
    assert!(back.games.len() == 1 && back.games[0].preset_id.as_deref() == Some("puzzle") && !has(&back, &g));
}

#[test]
fn 처음_연결하고_기기의_설정을_지킨다() {
    let home = Home::new();
    for preset in dobongque_core::presets::PRESETS.iter() {
        home.web.post(&format!("/api/presets/{}", preset.id));
    }
    let device = home.device();
    let local = AppData {
        left: Some(123.4),
        top: Some(-10.0),
        hide_done: true,
        reminder_minutes: 42,
        mute_hotkey: true,
        opacity: 80,
        theme: Theme::Light,
        ..AppData::default()
    };
    let settings = WidgetSettings::from(&local);
    let first = device.sync(&local).unwrap();
    assert!(first.changed && first.data.games.len() == preset_count(), "압축된 큰 응답도 읽는다");
    assert_eq!(first.revision, revision(&home.web.get("/api/state")));
    assert_eq!(WidgetSettings::from(&first.data), settings);
    let local = adopt(first);
    let same = device.sync(&local).unwrap();
    assert!(!same.changed && same.data == local);

    // 빈 서버에는 PC의 게임이 올라간다.
    let empty = Home::new();
    let (mut data, [g, a, ..]) = sample();
    data.launch_paths.insert(g.clone(), r"C:\Games\secret.exe".into());
    data.task_launch_paths.insert(a, r"C:\Games\secret.exe".into());
    let seeded = empty.device().sync(&data).unwrap();
    // 실행 파일은 이 PC에만 있고 서버의 어떤 답에도 나오지 않는다.
    assert_eq!(seeded.data.launch_paths, data.launch_paths);
    assert_eq!(seeded.data.task_launch_paths, data.task_launch_paths);
    let seen = empty.web.get("/api/state").to_string();
    assert!(seen.contains(&g) && !seen.contains("secret.exe") && !seen.to_lowercase().contains("launch"));
    assert_eq!((&seeded.data.games, seeded.revision), (&data.games, 1));
    assert_eq!(empty.web.get("/api/state")["games"][0]["id"], json!(g));
}

#[test]
fn 오프라인에서_고친_것을_합친다() {
    let home = Home::new();
    let device = home.device();
    let (data, [g, a, b, c]) = sample();
    let mut local = adopt(device.sync(&data).unwrap());
    let old = DateTime::now().plus(-4 * HOUR);
    let (new_task, new_game) = edit(&mut local, |ops, _| {
        let renamed = GameOptions { name: "오프라인 게임".into(), ..ops.game(&g)?.into() };
        ops.update_game(&g, renamed)?;
        let changed = TaskOptions {
            is_optional: true,
            target: 5,
            reset_time_override: Some("01:02".into()),
            biweekly_anchor: Some(DateTime::day(2026, 12, 11)),
            ..TaskOptions::new("바뀐 숙제", TaskKind::Biweekly)
        };
        ops.update_task(&b, changed, old)?;
        ops.set_count(&b, 2, old)?;
        ops.set_count(&a, 1, old)?;
        let new_task = ops.add_task(&g, TaskOptions::new("추가", TaskKind::Daily))?.id.clone();
        ops.move_task(&new_task, 0)?;
        let new_game = ops.add_game(GameOptions::new("추가 게임"))?.id.clone();
        ops.move_game(&new_game, 0)?;
        Ok((new_task, new_game))
    });
    home.web.ok("PATCH", &format!("/api/games/{g}"), json!({ "resetTime": "08:15" }));
    home.web.ok("PATCH", &format!("/api/tasks/{a}"), json!({ "name": "서버에서 수정" }));
    home.web.ok("POST", &format!("/api/tasks/{a}/count"), json!({ "count": 3 }));
    home.web.ok("POST", &format!("/api/tasks/{c}/count"), json!({ "count": 1 }));

    let merged = device.sync(&local).unwrap();
    let game = merged.data.games.iter().find(|game| game.id == g).unwrap();
    assert_eq!((game.name.as_str(), game.reset_time.as_str()), ("오프라인 게임", "08:15"));
    let (ta, tb, tc) = (task(&merged.data, &a), task(&merged.data, &b), task(&merged.data, &c));
    assert_eq!((ta.name.as_str(), ta.count, tc.count), ("서버에서 수정", 3, 1), "더 나중에 기록한 횟수를 쓴다");
    assert_eq!((tb.count, tb.target, tb.kind, tb.is_optional), (2, 5, TaskKind::Biweekly, true));
    assert_eq!((&merged.data.games[0].id, &game.tasks[0].id), (&new_game, &new_task), "순서도 따라간다");

    // 응답을 받지 못해 같은 내용을 다시 보내도 결과가 같다.
    let again = device.sync(&local).unwrap();
    assert_eq!((again.revision, &again.data.games), (merged.revision, &merged.data.games));
}

#[test]
fn 두_기기가_동시에_고친_것을_합친다() {
    let home = Home::new();
    let (data, [_, a, b, c]) = sample();
    let mut one = adopt(home.device().sync(&data).unwrap());
    let mut two = adopt(home.device().sync(&AppData { left: Some(-3.0), ..AppData::default() }).unwrap());
    edit(&mut one, |ops, now| {
        ops.set_done(&b, true, now)?;
        let renamed = TaskOptions { name: "동시 이름".into(), ..ops.task(&a)?.into() };
        ops.update_task(&a, renamed, now).map(drop)
    });
    edit(&mut two, |ops, now| {
        ops.set_done(&c, true, now)?;
        let optional = TaskOptions { is_optional: true, ..ops.task(&a)?.into() };
        ops.update_task(&a, optional, now).map(drop)
    });
    let send = |device: SyncClient, data: AppData| background(move || device.sync(&data).unwrap());
    let (first, second) = (send(home.device(), one), send(home.device(), two));
    let (first, second) = (first.join().unwrap().0, second.join().unwrap().0);
    assert_ne!(first.revision, second.revision, "한 번에 하나씩 저장한다");
    let (one, two) = (home.device().sync(&first.data).unwrap().data, home.device().sync(&second.data).unwrap().data);
    assert_eq!((&one.games, two.left), (&two.games, Some(-3.0)));
    let ta = task(&one, &a);
    assert_eq!(
        (ta.name.as_str(), ta.is_optional, task(&one, &b).count, task(&one, &c).count),
        ("동시 이름", true, 1, 1)
    );

    // 도착한 순서와 상관없이 나중에 한 조작이 남는다.
    let (mut late, mut early) = (one, two);
    edit(&mut late, |ops, now| ops.set_done(&a, true, now).map(drop));
    edit(&mut early, |ops, now| ops.set_count(&a, 1, now.plus(-HOUR)).map(drop));
    home.device().sync(&late).unwrap();
    assert_eq!(task(&home.device().sync(&early).unwrap().data, &a).count, 3);
}

#[test]
fn 답을_잃은_체크를_바로_되돌린다() {
    let home = Home::new();
    let (data, [g, a, b, _]) = sample();
    let local = adopt(home.device().sync(&data).unwrap());
    // 체크하고 숙제를 더해 보냈지만 답을 받기 전에 둘 다 되돌렸다.
    let mut sent = local.clone();
    let added = edit(&mut sent, |ops, now| {
        ops.set_done(&a, true, now)?;
        Ok(ops.add_task(&g, TaskOptions::new("잘못 더한 것", TaskKind::Daily))?.id.clone())
    });
    home.device().sync_with(&sent, Some("one".into()), None).unwrap();
    home.web.ok("POST", &format!("/api/tasks/{b}/count"), json!({ "count": 1 }));
    let prior = PriorSync { request_id: "one".into(), games: sent.games.clone() };
    let merged = home.device().sync_with(&local, Some("two".into()), Some(prior)).unwrap();
    assert!(task(&merged.data, &a).count == 0 && !has(&merged.data, &added));
    assert_eq!(task(&merged.data, &b).count, 1, "그 사이 다른 기기에서 한 것은 남는다");
}

#[test]
fn 지운_것을_되살리지_않는다() {
    let mut home = Home::new();
    let (data, [g, a, b, c]) = sample();
    let mut local = adopt(home.device().sync(&data).unwrap());
    let stale = AppData { sync_base: None, ..local.clone() };
    home.web.ok("DELETE", &format!("/api/tasks/{b}"), Value::Null);
    edit(&mut local, |ops, now| {
        ops.remove_task(&c)?;
        ops.set_done(&b, true, now).map(drop)
    });
    let merged = adopt(home.device().sync(&local).unwrap());
    assert!(has(&merged, &a) && !has(&merged, &b) && !has(&merged, &c));
    home.server.stop();
    home.server.start();
    let revived = adopt(home.device().sync(&stale).unwrap());
    assert!(has(&revived, &a) && !has(&revived, &b) && !has(&revived, &c), "오래된 사본을 연결해도 그대로다");
    let mut last = revived;
    edit(&mut last, |ops, _| ops.remove_game(&g).map(drop));
    home.device().sync(&last).unwrap();
    assert!(home.device().sync(&stale).unwrap().data.games.is_empty());
}

#[test]
fn 목표와_완료를_함께_살린다() {
    let home = Home::new();
    let (data, [_, _, b, _]) = sample();
    let mut local = adopt(home.device().sync(&data).unwrap());
    home.web.ok("POST", &format!("/api/tasks/{b}/count"), json!({ "count": 1 }));
    edit(&mut local, |ops, now| {
        let more = TaskOptions { target: 4, ..ops.task(&b)?.into() };
        ops.update_task(&b, more, now.plus(SECOND)).map(drop)
    });
    let kept = task(&home.device().sync(&local).unwrap().data, &b);
    assert!(kept.count == 4 && kept.target == 4 && kept.done_at.is_some());
}

#[test]
fn 이벤트_기간을_합친다() {
    let home = Home::new();
    let today = DateTime::now_in_korea().date();
    let (data, [g, ..]) = sample();
    home.device().sync(&data).unwrap();
    let event = json!({ "events": [{ "game": g, "key": "ev-1", "name": "이벤트", "start": day(today.plus_days(5)),
        "end": day(today.plus_days(9)) }] });
    let ev = text(&home.web.ok("POST", "/api/events", event)["import"]["items"][0]["id"]).to_owned();
    let path = format!("/api/tasks/{ev}");
    let mut local = adopt(home.device().sync(&data).unwrap());
    let period = |data: &AppData| {
        let t = task(data, &ev);
        (t.start_date.unwrap().since(today), t.end_date.unwrap().since(today))
    };
    let days = |start: i64, end: i64| (start * 24 * HOUR, end * 24 * HOUR);
    assert_eq!(period(&local), days(5, 9));
    let set_end = |data: &mut AppData, days: i64| {
        edit(data, |ops, now| {
            let options = TaskOptions { end_date: Some(today.plus_days(days)), ..ops.task(&ev)?.into() };
            ops.update_task(&ev, options, now).map(drop)
        })
    };
    set_end(&mut local, 12);
    home.web.ok("PATCH", &path, json!({ "startDate": day(today.plus_days(4)) }));
    local = adopt(home.device().sync(&local).unwrap());
    assert_eq!(period(&local), days(4, 12));
    // PC는 종료를 앞당기고 서버는 시작을 미뤄, 따로 합치면 시작이 종료보다 늦어진다.
    set_end(&mut local, 6);
    home.web.ok("PATCH", &path, json!({ "startDate": day(today.plus_days(10)) }));
    local = adopt(home.device().sync(&local).unwrap());
    assert_eq!(period(&local), days(10, 12), "뒤집힌 기간은 서버의 것을 유지한다");
}

#[test]
fn 주기를_바꾼_숙제에_남은_기간은_동기화를_막지_않는다() {
    let home = Home::new();
    let (mut data, [g, ..]) = sample();
    let day = DateTime::parse("2027-01-02T00:00:00");
    let time = |text: &str| Some(text.to_owned());
    let id = edit(&mut data, |ops, _| {
        let event = TaskOptions {
            start_date: day,
            end_date: day,
            reset_time_override: time("16:00"),
            end_time_override: time("18:00"),
            ..TaskOptions::new("행사", TaskKind::Season)
        };
        Ok(ops.add_task(&g, event)?.id.clone())
    });
    let mut local = adopt(home.device().sync(&data).unwrap());
    // 위젯의 숙제 창은 보이지 않는 기간을 남긴 채 주기와 시각만 바꾼다.
    let daily = local.games[0].tasks.iter_mut().find(|task| task.id == id).unwrap();
    (daily.kind, daily.reset_time_override) = (TaskKind::Daily, time("19:00"));
    for data in [&local, &data] {
        // 이미 연결된 기기와, 그 파일로 처음 연결하는 기기.
        let synced = adopt(home.device().sync(data).unwrap());
        let task = task(&synced, &id);
        assert_eq!((task.kind, task.end_time_override), (TaskKind::Daily, time("18:00")));
        assert_eq!((task.start_date, task.end_date), (day, day));
    }
    let raw = |data: &AppData| json!({ "Games": serde_json::to_value(&data.games).unwrap() });
    home.web.ok("POST", "/api/sync", raw(&local));
    let path = format!("/api/tasks/{id}");
    home.web.fail("PATCH", &path, json!({ "kind": "Season" }), 400);
    home.web.ok("PATCH", &path, json!({ "kind": "Season", "resetTimeOverride": "17:00" }));
}

#[test]
fn 게임_시각과_일정을_따로_바꿔도_뒤집히지_않는다() {
    let home = Home::new();
    let (mut data, [g, ..]) = sample();
    let day = DateTime::parse("2027-01-02T00:00:00");
    let id = edit(&mut data, |ops, _| {
        let end_time_override = Some("08:00".into());
        let event = TaskOptions {
            start_date: day,
            end_date: day,
            end_time_override,
            ..TaskOptions::new("행사", TaskKind::Season)
        };
        Ok(ops.add_task(&g, event)?.id.clone())
    });
    let mut local = adopt(home.device().sync(&data).unwrap());
    // PC는 일정을 더 일찍 끝내고, 서버는 게임 시각을 늦췄다. 하나씩은 맞지만 합치면 시작보다 먼저 끝난다.
    edit(&mut local, |ops, now| {
        let options = TaskOptions { end_time_override: Some("06:00".into()), ..ops.task(&id)?.into() };
        ops.update_task(&id, options, now).map(drop)
    });
    home.web.ok("PATCH", &format!("/api/games/{g}"), json!({ "resetTime": "07:00" }));
    local = adopt(home.device().sync(&local).unwrap());
    let state = home.web.get("/api/state");
    let event = state["games"][0]["tasks"].as_array().unwrap().iter().find(|task| task["id"] == id.as_str()).unwrap();
    assert_eq!(event["reversed"], false);
    assert!(time(&event["startsAt"]) < time(&event["endsAt"]));
    assert_eq!((local.games[0].reset_time.as_str(), &state["games"][0]["resetTime"]), ("07:00", &json!("07:00")));
}

#[test]
fn 변경을_기다리고_멈춘다() {
    let home = Home::new();
    let (data, [_, a, ..]) = sample();
    let now = home.device().sync(&data).unwrap().revision;
    let wait = |device: Arc<SyncClient>| background(move || device.wait_for_change(now, ""));
    let (woken, expired, stopped) = (Arc::new(home.device()), Arc::new(home.device()), Arc::new(home.device()));
    let (first, stop) = (wait(woken), wait(stopped.clone()));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!first.is_finished() && !stop.is_finished());
    stopped.cancel();
    let (result, took) = stop.join().unwrap();
    assert_eq!(result.unwrap_err().kind, FailureKind::Cancelled);
    assert!(took < Duration::from_secs(5), "{took:?}");
    // 멈춘 뒤에도 다시 쓸 수 있다.
    assert!(stopped.sync(&data).is_ok());
    home.web.ok("POST", &format!("/api/tasks/{a}/count"), json!({ "count": 1 }));
    let (result, took) = first.join().unwrap();
    assert!(result == Ok(true) && took < Duration::from_secs(5), "{took:?}");
    assert_eq!(expired.wait_for_change(now, ""), Ok(true), "이미 바뀌었으면 바로 끝난다");
    let (result, took) = background(move || expired.wait_for_change(now + 1, "")).join().unwrap();
    assert!(result == Ok(false) && took > Duration::from_secs(24), "{result:?} {took:?}");
}

#[test]
fn 실패한_이유를_구분한다() {
    let (mut server, password) = Server::with_user();
    let url = server.url();
    let kind = |result: Result<String, _>| result.map_err(|e: dobongque_core::client::Failure| e.kind).unwrap_err();
    let token = login(&url, "me", &password).unwrap();
    let data = AppData::default();
    let expired = SyncClient::new(&url, &"0".repeat(64)).unwrap();
    assert_eq!(expired.sync(&data).unwrap_err().kind, FailureKind::Unauthorized);
    assert_eq!(expired.wait_for_change(0, "").unwrap_err().kind, FailureKind::Unauthorized);
    let bad = AppData { games: vec![Default::default()], ..AppData::default() };
    let device = SyncClient::new(&url, &token).unwrap();
    assert_eq!(device.sync(&bad).unwrap_err().kind, FailureKind::Rejected);
    assert_eq!(kind(login(&format!("{url}/없는 경로"), "me", &password)), FailureKind::Rejected);
    assert_eq!(kind(login(&format!("{url}/none"), "me", &password)), FailureKind::Rejected);
    for _ in 0..5 {
        assert_eq!(kind(login(&url, "me", "틀린 비밀번호")), FailureKind::Unauthorized);
    }
    assert_eq!(kind(login(&url, "me", &password)), FailureKind::Throttled);
    server.stop();
    assert_eq!(device.sync(&data).unwrap_err().kind, FailureKind::Unreachable);
}

/// 요청을 하나씩 받아 본문을 `answer`에 넘기고 그 결과로 답하는 서버.
fn fake(times: usize, answer: impl Fn(&str, Value) -> Value + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for _ in 0..times {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let body = loop {
                let mut part = [0; 4096];
                let read = stream.read(&mut part).unwrap();
                request.extend_from_slice(&part[..read]);
                let text = String::from_utf8_lossy(&request).into_owned();
                let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                let head = head.to_ascii_lowercase();
                let size =
                    head.lines().find_map(|l| l.strip_prefix("content-length: ")).unwrap().parse::<usize>().unwrap();
                if body.len() >= size {
                    break serde_json::from_str(body).unwrap();
                }
            };
            let line = String::from_utf8_lossy(&request).lines().next().unwrap().to_owned();
            let reply = answer(&line, body).to_string();
            let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close";
            write!(stream, "{head}\r\nContent-Length: {}\r\n\r\n{reply}", reply.len()).unwrap();
        }
    });
    url
}

#[test]
fn 계정과_기간을_모르던_이전_서버에도_연결한다() {
    let url = fake(1, |line, body| {
        assert_eq!((line, body), ("POST /api/login?token=true HTTP/1.1", json!({ "password": "비밀 번호" })));
        json!({ "token": "old", "expires": "2027-06-20T00:00:00+09:00" })
    });
    assert_eq!(login(&url, "", "비밀 번호").unwrap(), "old");

    let (mut data, [_, a, ..]) = sample();
    edit(&mut data, |ops, now| {
        let dated = TaskOptions {
            end_date: Some(DateTime::day(2027, 1, 7)),
            source_key: Some("ev-1".into()),
            note: Some("https://youtu.be/abc".into()),
            video: Some("https://youtu.be/xyz".into()),
            ..ops.task(&a)?.into()
        };
        ops.update_task(&a, dated, now).map(drop)
    });
    let url = fake(2, |line, mut body| {
        assert_eq!(line, "POST /api/sync HTTP/1.1");
        for task in body["games"].as_array_mut().unwrap().iter_mut().flat_map(|g| g["tasks"].as_array_mut().unwrap()) {
            for name in ["startDate", "endDate", "sourceKey", "sourceUrl", "video", "note"] {
                task.as_object_mut().unwrap().remove(name);
            }
        }
        json!({ "serverId": "old", "revision": 1, "games": body["games"] })
    });
    let old = SyncClient::new(&url, "legacy").unwrap();
    let first = old.sync(&data).unwrap();
    assert_eq!(first.data.games, data.games, "로컬의 기간, 영상 링크, 노트를 잃지 않는다");
    assert!(first.data.sync_base.as_ref().unwrap().games[0].tasks.iter().all(|t| t.end_date.is_none()));
    assert!(!old.sync(&first.data).unwrap().changed, "다시 동기화해도 그대로다");

    // 서버를 업데이트하면 (같은 서버 ID) 다음 동기화에서 기간이 올라간다.
    let mut server = Server::new();
    let saved = json!({ "serverId": "old", "revision": 1, "games": serde_json::to_value(&first.data.sync_base.as_ref().unwrap().games).unwrap(),
        "deleted": [], "nextBoundary": null });
    std::fs::write(server.data("data.json"), saved.to_string()).unwrap();
    let password = server.add_user(&["me", "--old-data"]);
    server.start();
    let device = SyncClient::new(&server.url(), &server.token("me", &password)).unwrap();
    device.sync(&first.data).unwrap();
    let state = server.agent("me", &password).get("/api/state");
    assert_eq!(
        (&state["games"][0]["tasks"][0]["key"], state["games"][0]["tasks"][0]["endsAt"].is_string()),
        (&json!("ev-1"), true)
    );
    assert_eq!(state["games"][0]["tasks"][0]["note"], "https://youtu.be/abc");
    assert_eq!(state["games"][0]["tasks"][0]["video"], "https://youtu.be/xyz");
}
