//! 계정 하나의 숙제. 쓰기는 파일에 저장한 뒤 공개하므로 만들고 있는 응답의 내용은 바뀌지 않는다.

use crate::api::ApiError;
use crate::shelf::Shelf;
use crate::vault::Vault;
use crate::{Broken, blocking, lock, stopped};
use dobongque_core::ids::new_id;
use dobongque_core::removed::Removed;
use dobongque_core::sync::{self, SyncRequest, SyncSnapshot};
use dobongque_core::{DateTime, Game, Invalid, SyncCheckpoint, Task, TaskKind, clock};
use hyper::StatusCode;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, io};
use tokio::sync::watch;

const POLL: Duration = Duration::from_secs(25);

/// 이미 처리한 요청의 식별자를 이만큼 기억한다. 답을 받지 못한 기기가 다시 보낼 때까지만 알아보면 된다.
const KEPT_REQUESTS: usize = 64;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Database {
    pub server_id: String,
    pub revision: i64,
    pub games: Vec<Game>,
    /// 오래된 사본에서도 되살아나지 않도록 지운 ID를 계속 보관한다.
    pub deleted: HashSet<String>,
    /// 화면이 저절로 바뀌는 다음 시각.
    pub next_boundary: Option<DateTime>,
    // 아래는 2.10.0에서 더했다. 쓰지 않으면 이전 버전과 같은 모양으로 저장한다.
    /// 이미 합친 동기화 요청. 오래된 것부터 잊는다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied_sync_ids: Vec<String>,
    /// 숙제마다 지금 횟수를 적은 요청. 그 뒤에 다른 것이 횟수를 바꾸면 지운다.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub task_count_ops: HashMap<String, String>,
    /// 이미 적은 횟수 요청. 오래된 것부터 잊는다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied_count_ops: Vec<String>,
    /// 이미 되살린 삭제 기록의 숙제 ID. 되살린 숙제는 새 ID를 받으므로 같은 기록을 다시 쓸 일이 없다.
    #[serde(default, skip_serializing_if = "HashSet::is_empty")]
    pub restored: HashSet<String>,
    /// 어디까지의 템플릿 변경을 이 계정의 숙제에 옮겼는지 (`TemplateLog`)
    #[serde(default, skip_serializing_if = "is_zero")]
    pub template_seq: u64,
}

fn is_zero(seq: &u64) -> bool {
    *seq == 0
}

fn remember(list: &mut Vec<String>, id: String) {
    list.push(id);
    list.drain(..list.len().saturating_sub(KEPT_REQUESTS));
}

/// 기기가 요청에 붙인 식별자. 저장하므로 길이를 제한한다.
pub fn request_id(text: &str) -> Result<String, Invalid> {
    let text = text.trim();
    if (1..=128).contains(&text.chars().count()) {
        return Ok(text.into());
    }
    Err(Invalid("'requestId'는 1~128자로 적으세요.".into()))
}

impl Database {
    fn new(template_seq: u64) -> Self {
        Self {
            server_id: new_id(),
            revision: 0,
            games: vec![],
            deleted: HashSet::new(),
            next_boundary: None,
            applied_sync_ids: vec![],
            task_count_ops: HashMap::new(),
            applied_count_ops: vec![],
            restored: HashSet::new(),
            template_seq,
        }
    }

    fn check(self) -> Result<Self, Broken> {
        if self.server_id.trim().is_empty() || self.revision < 0 {
            return Err(Broken("서버 데이터 형식을 확인하세요.".into()));
        }
        sync::validate(&self.games).map_err(|e| Broken(e.0))?;
        Ok(self)
    }

    pub fn snapshot(&self, templates: &str) -> SyncSnapshot {
        SyncSnapshot {
            server_id: self.server_id.clone(),
            revision: self.revision,
            games: self.games.clone(),
            periods: true,
            notes: true,
            videos: true,
            icons: true,
            pauses: true,
            end_times: true,
            reset_days: true,
            note_flags: true,
            pause_until: true,
            cutoffs: true,
            templates: Some(templates.into()),
        }
    }

    pub fn has_counted(&self, request: &str) -> bool {
        self.applied_count_ops.iter().any(|id| id == request)
    }

    /// 이 숙제의 횟수를 방금 이 요청이 적었다.
    pub fn note_count(&mut self, task: String, request: String) {
        self.task_count_ops.insert(task, request.clone());
        remember(&mut self.applied_count_ops, request);
    }

    /// 이미 되살린 삭제 기록인지. ID를 빠뜨린 것은 구분할 수 없으므로 언제나 새것으로 본다.
    pub fn has_restored(&self, removed: &Removed) -> bool {
        self.restored.contains(&removed.task.id)
    }

    pub fn note_restored(&mut self, ids: impl Iterator<Item = String>) {
        self.restored.extend(ids.filter(|id| !id.trim().is_empty()));
    }

    fn is_past_boundary(&self, now: DateTime) -> bool {
        self.next_boundary.is_some_and(|at| at <= now)
    }

    /// `before`의 숙제를 고친 뒤 버전을 올리고 숙제에 딸린 기록을 맞춘다.
    fn renew(&mut self, before: &Self, now: DateTime) {
        self.revision = before.revision + 1;
        self.next_boundary = next_boundary(&self.games, now);
        let kept: HashSet<&str> = sync::ids(&self.games).collect();
        self.deleted.extend(sync::ids(&before.games).filter(|id| !kept.contains(id)).map(str::to_owned));
        if self.task_count_ops.is_empty() {
            return;
        }
        // 다른 기기나 버튼이 횟수를 바꿨으면 전에 적은 요청의 것이 아니다.
        let count = |task: &Task| (task.count, task.counted_at, task.done_at);
        let tasks = |db: &Self| -> HashMap<String, _> {
            db.games.iter().flat_map(|game| &game.tasks).map(|task| (task.id.clone(), count(task))).collect()
        };
        let (old, new) = (tasks(before), tasks(self));
        self.task_count_ops.retain(|id, request| {
            let is_new = before.task_count_ops.get(id) != Some(request);
            new.get(id).is_some_and(|count| is_new || old.get(id) == Some(count))
        });
    }
}

fn next_boundary(games: &[Game], now: DateTime) -> Option<DateTime> {
    games
        .iter()
        .flat_map(|g| {
            // 시즌 숙제의 시작과 종료도 화면이 바뀌는 경계다. 게임의 하루가 바뀌면 오늘까지 해야 하는 숙제도 바뀐다.
            // 입장이 마감되거나 쉬던 게임이 돌아올 때도 화면이 바뀐다.
            let tasks =
                g.tasks.iter().flat_map(move |t| [clock::next_reset(g, t, now), clock::effective_deadline(g, t, now)]);
            tasks.chain([clock::next_reset_of(g, TaskKind::Daily, now)]).chain(g.resume_at(now))
        })
        // 마감은 초기화될 때까지 지난 시각으로 남는다.
        .filter(|at| *at > now && *at != DateTime::MAX)
        .min()
}

pub struct Home {
    vault: Arc<Vault>,
    name: String,
    /// 읽고 고쳐 저장하는 동안 잡는다. 저장이 느려도 `current`를 읽는 요청은 기다리지 않는다.
    writer: Mutex<()>,
    current: Mutex<Arc<Database>>,
    changed: watch::Sender<()>,
}

impl Home {
    fn open(vault: Arc<Vault>, name: String, shelf: &Shelf) -> Result<Self, Broken> {
        let database = match vault.load::<Database>(&name)? {
            Some(saved) => saved.check()?,
            None => {
                let fresh = Database::new(shelf.log().seq());
                vault.save(&name, &fresh)?;
                fresh
            }
        };
        let home = Self {
            vault,
            name,
            writer: Mutex::new(()),
            current: Mutex::new(Arc::new(database)),
            changed: watch::Sender::new(()),
        };
        // 템플릿을 고친 직후 서버가 꺼졌거나 그때 저장하지 못했으면 여기서 잇는다. 또 실패해도 숙제는 볼 수 있게 한다.
        if let Err(e) = home.catch_up(shelf) {
            eprintln!("한 계정에 밀린 템플릿 변경을 옮기지 못했습니다. {}", e.message);
        }
        Ok(home)
    }

    /// 지금 저장된 내용. 기다리지 않는다.
    pub fn current(&self) -> Arc<Database> {
        lock(&self.current).clone()
    }

    /// 파일에 저장하고 공개한다. 버전이 올랐을 때만 기다리던 화면에 알린다. `writer`를 잡고 부른다.
    fn save(&self, next: Database) -> Result<Arc<Database>, ApiError> {
        // 파일은 처음 열 때 만든다. 없어졌다면 계정이 삭제된 것이므로 남은 요청이 되살리지 않게 한다.
        if !self.vault.path(&self.name).exists() {
            return Err(ApiError::new(StatusCode::UNAUTHORIZED, "삭제된 계정입니다."));
        }
        self.vault.save(&self.name, &next)?;
        let next = Arc::new(next);
        let before = std::mem::replace(&mut *lock(&self.current), next.clone());
        if before.revision != next.revision {
            self.changed.send_replace(());
        }
        Ok(next)
    }

    /// 초기화 시각이 지났으면 버전을 올려 기다리던 화면에 알린다. `writer`를 잡고 부른다.
    fn tick(&self, now: DateTime) -> Result<Arc<Database>, ApiError> {
        let current = self.current();
        if !current.is_past_boundary(now) {
            return Ok(current);
        }
        let mut next = Database::clone(&current);
        next.renew(&current, now);
        self.save(next)
    }

    /// 파일에 저장하므로 느리다. 숙제가 그대로면 버전도 그대로다. `edit`가 실패하면 고치다 만 것을 버린다.
    pub fn write<T>(
        &self,
        expected: Option<i64>,
        edit: impl FnOnce(&mut Database, DateTime) -> Result<T, Invalid>,
    ) -> Result<(Arc<Database>, T), ApiError> {
        let (db, result) = self.write_once(expected, |_| false, edit)?;
        Ok((db, result.expect("이미 처리한 요청이 아니다")))
    }

    /// `write`와 같지만 `is_done`이면 이미 처리한 요청이 다시 온 것이다. 그 사이 버전이 바뀌었어도 지금 내용을 그대로 돌려준다.
    pub fn write_once<T>(
        &self,
        expected: Option<i64>,
        is_done: impl FnOnce(&Database) -> bool,
        edit: impl FnOnce(&mut Database, DateTime) -> Result<T, Invalid>,
    ) -> Result<(Arc<Database>, Option<T>), ApiError> {
        let _alone = lock(&self.writer);
        let now = DateTime::now_in_korea();
        let current = self.tick(now)?;
        if is_done(&current) {
            return Ok((current, None));
        }
        if expected.is_some_and(|revision| revision != current.revision) {
            return Err(ApiError::new(StatusCode::PRECONDITION_FAILED, "데이터가 변경되었습니다. 다시 불러오세요."));
        }
        let mut next = Database::clone(&current);
        let result = edit(&mut next, now)?;
        sync::validate(&next.games)?;
        if next == *current {
            return Ok((current, Some(result)));
        }
        // 처리한 요청만 적을 때는 버전을 올리지 않는다. 올리면 기다리던 위젯들이 서로를 끝없이 깨운다.
        if next.games != current.games {
            next.renew(&current, now);
        }
        Ok((self.save(next)?, Some(result)))
    }

    /// 기기가 보낸 것을 합친다. 이미 합친 요청이 다시 오면 지금 내용만 돌려준다.
    pub fn sync(&self, input: SyncRequest) -> Result<Arc<Database>, ApiError> {
        let id = input.request_id.as_deref().map(request_id).transpose()?;
        let prior_id = input.prior.as_ref().map(|prior| request_id(&prior.request_id)).transpose()?;
        let is_applied = |db: &Database, id: &str| db.applied_sync_ids.iter().any(|known| known == id.trim());
        let merge = |db: &mut Database, _| {
            // 답을 잃어버린 직전 요청을 저장했으면 그때 기기가 보낸 것이 기준점이다. 합친 결과를 쓰면 안 된다. 기기는 그것을
            // 받지 못했으므로, 다른 기기가 고친 것을 이 기기가 되돌린 것으로 보게 된다.
            let input = input.settle(&db.server_id, |prior| is_applied(db, prior));
            // 고친 것이 없는 요청은 다시 합쳐도, 기준점으로 써도 결과가 같으므로 적지 않는다.
            // 다만 앞선 요청(prior)을 대체한 후속 요청이면 늦게 도착한 앞선 요청을 무시할 수 있게 둘 다 적는다.
            let same = |basis: &SyncCheckpoint| basis.server_id == db.server_id && basis.games == input.games;
            let keep = prior_id.is_some() || !input.basis.as_ref().is_some_and(same);
            let id = id.clone().filter(|_| keep);
            db.games = sync::merge(&db.server_id, std::mem::take(&mut db.games), &db.deleted, input)?;
            if let Some(prior) = prior_id.clone() {
                remember(&mut db.applied_sync_ids, prior);
            }
            if let Some(id) = id {
                remember(&mut db.applied_sync_ids, id);
            }
            Ok(())
        };
        Ok(self.write_once(None, |db| id.as_deref().is_some_and(|id| is_applied(db, id)), merge)?.0)
    }

    /// 아직 옮기지 않은 템플릿 변경을 차례로 이 계정의 숙제에 옮긴다 (`Templates::follow`).
    fn catch_up(&self, shelf: &Shelf) -> Result<(), ApiError> {
        if self.current().template_seq == shelf.log().seq() {
            return Ok(());
        }
        let follow = |db: &mut Database, _| {
            // 기다리는 사이 더 늘었을 수 있으므로 쓰기 잠금 안에서 다시 읽는다.
            let log = shelf.log();
            log.follow(db.template_seq, &mut db.games);
            db.template_seq = log.seq();
            Ok(())
        };
        self.write(None, follow).map(drop)
    }

    /// `wait`이 지금 버전과 같으면 바뀌거나 초기화 시각을 지날 때까지 기다린다. 25초 뒤에도 같으면 None.
    /// `seen`을 주면 템플릿이 그 버전과 달라져도 답한다. 서버가 꺼질 때는 더 기다리지 않고 None을 돌려준다.
    pub async fn read(
        self: &Arc<Self>,
        wait: Option<i64>,
        shelf: &Shelf,
        seen: Option<&str>,
        mut stopping: watch::Receiver<bool>,
    ) -> Result<Option<Arc<Database>>, ApiError> {
        let started = Instant::now();
        let (mut changed, mut templates) = (self.changed.subscribe(), shelf.watch());
        loop {
            changed.borrow_and_update();
            templates.borrow_and_update();
            let mut now = DateTime::now_in_korea();
            let mut current = self.current();
            if current.is_past_boundary(now) {
                let home = self.clone();
                current = blocking(move || {
                    let _alone = lock(&home.writer);
                    home.tick(DateTime::now_in_korea())
                })
                .await?;
                now = DateTime::now_in_korea();
            }
            if wait != Some(current.revision) || seen.is_some_and(|version| version != shelf.current().version) {
                return Ok(Some(current));
            }
            let Some(mut delay) = POLL.checked_sub(started.elapsed()).filter(|d| !d.is_zero()) else {
                return Ok(None);
            };
            if let Some(boundary) = current.next_boundary {
                let ticks = boundary.since(now).max(0) as u64;
                delay = delay.min(Duration::from_nanos(ticks * 100) + Duration::from_millis(1));
            }
            // 바뀌었는지, 경계를 지났는지, 시간이 다 됐는지는 위에서 다시 확인한다.
            tokio::select! {
                _ = changed.changed() => {}
                _ = templates.changed() => {}
                () = tokio::time::sleep(delay) => {}
                () = stopped(&mut stopping) => return Ok(None),
            }
        }
    }
}

/// 처음 쓸 때 열고 서버가 꺼질 때까지 둔다.
pub struct Homes {
    vault: Arc<Vault>,
    shelf: Arc<Shelf>,
    opening: Mutex<()>,
    open: Mutex<HashMap<String, Arc<Home>>>,
}

impl Homes {
    pub fn new(vault: Arc<Vault>, shelf: Arc<Shelf>) -> Self {
        Self { vault, shelf, opening: Mutex::default(), open: Mutex::default() }
    }

    pub fn opened(&self, name: &str) -> Option<Arc<Home>> {
        lock(&self.open).get(name).cloned()
    }

    /// 같은 파일을 두 번 열지 않되, 디스크를 기다리는 동안 이미 열려 있는 계정의 조회는 막지 않는다.
    pub fn open(&self, name: String) -> Result<Arc<Home>, Broken> {
        let _one = lock(&self.opening);
        if let Some(home) = self.opened(&name) {
            return Ok(home);
        }
        let home = Arc::new(Home::open(self.vault.clone(), name.clone(), &self.shelf)?);
        lock(&self.open).insert(name, home.clone());
        Ok(home)
    }

    /// 여러 계정에 밀린 템플릿 변경을 옮기고, 옮기지 못한 계정의 수를 돌려준다. 아직 숙제가 없는 계정은 건너뛰고,
    /// 한 곳에서 실패해도 나머지는 마저 옮긴다. 실패한 계정은 다음에 템플릿을 고치거나 서버를 다시 켰을 때 잇는다.
    /// 바뀐 순서대로 가도록 `Shelf::edit_followed` 안에서 부른다.
    pub fn follow_all(&self, names: impl Iterator<Item = String>) -> usize {
        let mut failed = 0;
        for name in names.filter(|name| self.vault.path(name).exists()) {
            let result = self.open(name).map_err(ApiError::from).and_then(|home| home.catch_up(&self.shelf));
            if let Err(e) = result {
                eprintln!("한 계정에 바뀐 템플릿을 옮기지 못했습니다. {}", e.message);
                failed += 1;
            }
        }
        failed
    }
}

// ───── 계정이 없던 이전 버전의 데이터 ─────

const OLD_DATA: &str = "data.json";
const OLD_SESSIONS: &str = "sessions.json";

/// 이전 버전은 숙제를 암호화하지 않은 data.json 하나에 저장했다.
pub fn has_old_data(vault: &Vault) -> bool {
    vault.path(OLD_DATA).exists()
}

/// 이전 버전의 숙제를 서버 ID와 버전, 삭제 기록까지 그대로 암호화해 옮긴다.
pub fn take_old_data(vault: &Vault, name: &str) -> Result<(), Broken> {
    let bytes = fs::read(vault.path(OLD_DATA)).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => Broken(format!("옮길 {OLD_DATA}이 없습니다.")),
        _ => Broken(format!("{OLD_DATA}을 읽을 수 없습니다. {e}")),
    })?;
    let old: Database =
        serde_json::from_slice(&bytes).map_err(|e| Broken(format!("{OLD_DATA}의 형식이 잘못되었습니다. {e}")))?;
    let old = old.check()?;
    vault.save(name, &old)?;
    // 평문 원본은 이 호출이 끝난 뒤 지워지므로 다시 열어 같은 내용인지 확인한다.
    if vault.load::<Database>(name)?.is_none_or(|copy| copy != old) {
        return Err(Broken("옮긴 파일이 원본과 다릅니다.".into()));
    }
    Ok(())
}

pub fn delete_old_data(vault: &Vault) -> Result<(), Broken> {
    for name in [OLD_DATA, OLD_SESSIONS] {
        match fs::remove_file(vault.path(name)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(Broken(format!("숙제는 옮겼지만 암호화되지 않은 {name}을 지울 수 없습니다. {e}")));
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dobongque_core::time::{HOUR, MINUTE};

    const NOON: DateTime = DateTime::day(2027, 1, 1).plus(12 * HOUR);

    fn game(task: Task) -> Game {
        Game { id: "g".into(), name: "게임".into(), tasks: vec![task], ..Game::default() }
    }

    fn daily() -> Task {
        Task { id: "t".into(), name: "일일".into(), ..Task::default() }
    }

    #[test]
    fn 마감과_돌아오는_날에도_버전을_올린다() {
        let reset = DateTime::day(2027, 1, 2).plus(5 * HOUR);
        let next = |game: &Game, now| next_boundary(std::slice::from_ref(game), now).unwrap();
        assert_eq!(next(&game(daily()), NOON), reset);
        let closing = game(Task { cutoff_minutes: Some(20), ..daily() });
        let close = reset.plus(-20 * MINUTE);
        assert_eq!((next(&closing, NOON), next(&closing, close)), (close, reset), "지난 마감에서 헛돌지 않는다");
        // 초기화보다 먼저 0시에 돌아온다.
        let back = DateTime::day(2027, 1, 2);
        let resting = Game { paused: true, paused_until: Some(back), ..game(daily()) };
        assert_eq!((next(&resting, NOON), next(&resting, back)), (back, reset));
        assert_eq!(next(&Game { paused_until: None, ..resting }, NOON), reset);
    }

    #[test]
    fn 이전_버전의_파일과_같은_모양으로_저장한다() {
        let text = r#"{"serverId":"s","revision":3,"games":[],"deleted":["x"],"nextBoundary":null}"#;
        let old: Database = serde_json::from_str(text).unwrap();
        assert!(old.template_seq == 0 && old.applied_sync_ids.is_empty() && old.restored.is_empty());
        assert_eq!(serde_json::to_string(&old).unwrap(), text);
    }

    #[test]
    fn 최근_요청만_기억한다() {
        let mut db = Database::new(0);
        for n in 0..KEPT_REQUESTS + 3 {
            db.note_count("t".into(), n.to_string());
        }
        assert_eq!((db.applied_count_ops.len(), db.task_count_ops.len()), (KEPT_REQUESTS, 1));
        assert!(!db.has_counted("2") && db.has_counted("3") && db.has_counted("66"));
        assert_eq!(request_id(" a ").unwrap(), "a");
        assert!(request_id(&"가".repeat(128)).is_ok());
        assert!([" ".to_owned(), "a".repeat(129)].iter().all(|text| request_id(text).is_err()));
    }
}
