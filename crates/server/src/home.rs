//! 계정 하나의 숙제. 쓰기는 파일에 저장한 뒤 공개하므로 만들고 있는 응답의 내용은 바뀌지 않는다.

use crate::api::ApiError;
use crate::shelf::Shelf;
use crate::vault::Vault;
use crate::{Broken, blocking, lock, stopped};
use homework_core::ids::new_id;
use homework_core::sync::{self, SyncRequest, SyncSnapshot};
use homework_core::{DateTime, Game, Invalid, TaskKind, clock};
use hyper::StatusCode;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, io};
use tokio::sync::watch;

const POLL: Duration = Duration::from_secs(25);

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
}

impl Database {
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
            templates: Some(templates.into()),
        }
    }

    fn is_past_boundary(&self, now: DateTime) -> bool {
        self.next_boundary.is_some_and(|at| at <= now)
    }
}

fn next_boundary(games: &[Game], now: DateTime) -> Option<DateTime> {
    games
        .iter()
        .flat_map(|g| {
            // 시즌 숙제의 시작과 종료도 화면이 바뀌는 경계다. 게임의 하루가 바뀌면 오늘까지 해야 하는 숙제도 바뀐다.
            let tasks = g.tasks.iter().map(move |t| clock::next_reset(g, t, now));
            tasks.chain([clock::next_reset_of(g, TaskKind::Daily, now)])
        })
        .filter(|at| *at != DateTime::MAX)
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
    fn open(vault: Arc<Vault>, name: String) -> Result<Self, Broken> {
        let database = match vault.load::<Database>(&name)? {
            Some(saved) => saved.check()?,
            None => {
                let fresh = Database {
                    server_id: new_id(),
                    revision: 0,
                    games: vec![],
                    deleted: HashSet::new(),
                    next_boundary: None,
                };
                vault.save(&name, &fresh)?;
                fresh
            }
        };
        Ok(Self {
            vault,
            name,
            writer: Mutex::new(()),
            current: Mutex::new(Arc::new(database)),
            changed: watch::Sender::new(()),
        })
    }

    /// 지금 저장된 내용. 기다리지 않는다.
    pub fn current(&self) -> Arc<Database> {
        lock(&self.current).clone()
    }

    fn commit(&self, current: &Database, games: Vec<Game>, now: DateTime) -> Result<Arc<Database>, ApiError> {
        let kept: HashSet<&str> = sync::ids(&games).collect();
        let mut deleted = current.deleted.clone();
        deleted.extend(sync::ids(&current.games).filter(|id| !kept.contains(id)).map(str::to_owned));
        let updated = Database {
            server_id: current.server_id.clone(),
            revision: current.revision + 1,
            next_boundary: next_boundary(&games, now),
            games,
            deleted,
        };
        // 파일은 처음 열 때 만든다. 없어졌다면 계정이 삭제된 것이므로 남은 요청이 되살리지 않게 한다.
        if !self.vault.path(&self.name).exists() {
            return Err(ApiError::new(StatusCode::UNAUTHORIZED, "삭제된 계정입니다."));
        }
        self.vault.save(&self.name, &updated)?;
        let updated = Arc::new(updated);
        *lock(&self.current) = updated.clone();
        self.changed.send_replace(());
        Ok(updated)
    }

    /// 초기화 시각이 지났으면 버전을 올려 기다리던 화면에 알린다. `writer`를 잡고 부른다.
    fn tick(&self, now: DateTime) -> Result<Arc<Database>, ApiError> {
        let current = self.current();
        if !current.is_past_boundary(now) {
            return Ok(current);
        }
        self.commit(&current, current.games.clone(), now)
    }

    /// 파일에 저장하므로 느리다. 내용이 그대로면 버전도 그대로다.
    pub fn write<T>(
        &self,
        expected: Option<i64>,
        edit: impl FnOnce(&Database, DateTime) -> Result<(Vec<Game>, T), Invalid>,
    ) -> Result<(Arc<Database>, T), ApiError> {
        let _alone = lock(&self.writer);
        let now = DateTime::now_in_korea();
        let current = self.tick(now)?;
        if expected.is_some_and(|revision| revision != current.revision) {
            return Err(ApiError::new(StatusCode::PRECONDITION_FAILED, "데이터가 변경되었습니다. 다시 불러오세요."));
        }
        let (games, result) = edit(&current, now)?;
        sync::validate(&games)?;
        let current = if games == current.games { current } else { self.commit(&current, games, now)? };
        Ok((current, result))
    }

    pub fn sync(&self, input: SyncRequest) -> Result<Arc<Database>, ApiError> {
        let merge = |db: &Database, _| Ok((sync::merge(&db.server_id, db.games.clone(), &db.deleted, input)?, ()));
        Ok(self.write(None, merge)?.0)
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
    opening: Mutex<()>,
    open: Mutex<HashMap<String, Arc<Home>>>,
}

impl Homes {
    pub fn new(vault: Arc<Vault>) -> Self {
        Self { vault, opening: Mutex::default(), open: Mutex::default() }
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
        let home = Arc::new(Home::open(self.vault.clone(), name.clone())?);
        lock(&self.open).insert(name, home.clone());
        Ok(home)
    }

    /// 여러 계정의 숙제를 차례로 고친다. 아직 숙제가 없는 계정은 건너뛰고, 한 곳에서 실패해도 나머지는 마저 고친다.
    pub fn edit_all(&self, names: impl Iterator<Item = String>, edit: impl Fn(&mut [Game])) {
        for name in names.filter(|name| self.vault.path(name).exists()) {
            let change = |db: &Database, _| {
                let mut games = db.games.clone();
                edit(&mut games);
                Ok((games, ()))
            };
            let result = self.open(name).map_err(ApiError::from).and_then(|home| home.write(None, change));
            if let Err(e) = result {
                eprintln!("한 계정에 바뀐 이벤트를 옮기지 못했습니다. {}", e.message);
            }
        }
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
