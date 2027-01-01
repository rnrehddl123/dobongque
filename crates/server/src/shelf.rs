//! 모든 계정이 함께 쓰는 템플릿과 리딤코드의 저장과 공개. 관리자가 처음 고칠 때까지는 파일 없이 처음부터 들어 있는 것을 쓴다.

use crate::api::ApiError;
use crate::codes::{Codes, keep_dates};
use crate::vault::{Vault, keyed_hash};
use crate::{Broken, lock};
use dobongque_core::codes::RedeemCode;
use dobongque_core::json::to_wire;
use dobongque_core::presets::GamePreset;
use dobongque_core::templates::Templates;
use dobongque_core::{DateTime, Game, Invalid, clock};
use hyper::StatusCode;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

const FILE: &str = "templates.enc";
const CODES: &str = "codes.enc";
const LOG: &str = "templates_log.enc";
/// 이만큼의 변경을 두고 오래된 것부터 버린다. 켜져 있는 서버는 바로 옮기므로 밀리는 것은 꺼지거나 저장하지 못했을 때뿐이다.
const MAX_STEPS: usize = 64;

/// 이미 가져간 숙제에도 옮길 변경 하나. 바뀐 템플릿만 들어 있다.
#[derive(Clone, Serialize, Deserialize)]
struct TemplateStep {
    seq: u64,
    old: Templates,
    new: Templates,
}

impl TemplateStep {
    fn new(seq: u64, old: &[GamePreset], new: &[GamePreset]) -> Self {
        let pairs = old.iter().filter_map(|old| Some((old, new.iter().find(|new| new.id == old.id)?)));
        let (old, new) = pairs.filter(|(old, new)| old != new).map(|(old, new)| (old.clone(), new.clone())).unzip();
        let list = |games: Vec<GamePreset>| Templates { version: String::new(), games: bare(&games) };
        Self { seq, old: list(old), new: list(new) }
    }

    /// 기록은 저장했지만 템플릿을 저장하기 전에 꺼졌는지. 파일에 있는 원본(만료 필터 전)으로 견준다.
    fn is_lost(&self, saved: &[GamePreset]) -> bool {
        let same = |old: &GamePreset| saved.iter().find(|game| game.id == old.id).cloned();
        let now_saved: Vec<_> = self.old.games.iter().filter_map(same).collect();
        now_saved == self.old.games && now_saved != self.new.games
    }
}

/// 계정의 숙제에 옮겨야 하는 템플릿 변경의 차례. 계정마다 어디까지 옮겼는지 적어 두고 (`Database::template_seq`)
/// 그 뒤의 것만 순서대로 옮긴다.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct TemplateLog {
    seq: u64,
    steps: Vec<TemplateStep>,
}

impl TemplateLog {
    pub fn seq(&self) -> u64 {
        self.seq
    }

    fn with(&self, old: &[GamePreset], new: &[GamePreset]) -> Self {
        let mut next = Self { seq: self.seq + 1, ..self.clone() };
        next.steps.push(TemplateStep::new(next.seq, old, new));
        next.steps.drain(..next.steps.len().saturating_sub(MAX_STEPS));
        next
    }

    /// `seen`까지 옮긴 숙제에 나머지를 옮긴다. 기록 파일을 잃어 차례가 처음으로 돌아갔으면 지금 있는 것을 모두 옮긴다.
    pub fn follow(&self, seen: u64, games: &mut [Game]) {
        let seen = if seen > self.seq { 0 } else { seen };
        self.steps.iter().filter(|step| step.seq > seen).for_each(|step| step.new.follow(&step.old, games));
    }
}

/// 지금 보여 주는 템플릿과, 그 가운데 가장 먼저 끝나는 이벤트의 종료 시각.
struct Shown {
    templates: Arc<Templates>,
    next_end: Option<DateTime>,
}

impl Shown {
    fn new(templates: Templates) -> Self {
        let end = |preset: &GamePreset| {
            let game = preset.create_game_with(|_| false);
            preset.events.iter().filter_map(|event| clock::season_end(&game, &event.create_task())).min()
        };
        let next_end = templates.games.iter().filter_map(end).min();
        Self { templates: Arc::new(templates), next_end }
    }
}

pub struct Shelf {
    vault: Arc<Vault>,
    /// 고쳐서 저장하는 동안 잡는다. 읽는 요청은 기다리지 않는다.
    writer: Mutex<Codes>,
    /// 리딤코드까지 붙인 것
    current: Mutex<Shown>,
    log: Mutex<Arc<TemplateLog>>,
    changed: watch::Sender<()>,
}
/// 내용이 같으면 같은 버전이다. 서버를 다시 켜거나 새로 배포해도 기기들이 헛되이 다시 받지 않는다.
fn stamp(mut games: Vec<GamePreset>, codes: &Codes) -> Templates {
    codes.attach(&mut games);
    seal(games)
}

fn seal(games: Vec<GamePreset>) -> Templates {
    let hash = keyed_hash(b"templates", &[&to_wire(&games)]);
    Templates { version: hash[..8].iter().map(|byte| format!("{byte:02x}")).collect(), games }
}

/// 템플릿 파일에는 리딤코드를 넣지 않는다.
fn bare(games: &[GamePreset]) -> Vec<GamePreset> {
    games.iter().map(|game| GamePreset { codes: vec![], ..game.clone() }).collect()
}

impl Shelf {
    pub fn open(vault: Arc<Vault>) -> Result<Self, Broken> {
        let games = vault.load(FILE)?.unwrap_or_else(|| Templates::built_in().games.clone());
        let codes: Codes = vault.load(CODES)?.unwrap_or_default();
        let mut log: TemplateLog = vault.load(LOG)?.unwrap_or_default();
        // 차례는 되돌리지 않는다. 번호를 다시 쓰면 이미 지나온 계정이 새 변경을 건너뛴다.
        log.steps.pop_if(|step| step.is_lost(&games));
        let templates = stamp(games, &codes);
        templates.check().map_err(|e| Broken(format!("{FILE}의 내용이 잘못되었습니다. {e}")))?;
        Ok(Self {
            vault,
            writer: Mutex::new(codes),
            current: Mutex::new(Shown::new(templates)),
            log: Mutex::new(Arc::new(log)),
            changed: watch::Sender::new(()),
        })
    }

    pub fn current(&self) -> Arc<Templates> {
        self.current_at(DateTime::now_in_korea())
    }

    /// 그 사이 끝난 이벤트가 있으면 빼고 알린다. 파일에서는 다음에 고칠 때 빠진다.
    fn current_at(&self, now: DateTime) -> Arc<Templates> {
        let mut current = lock(&self.current);
        if current.next_end.is_some_and(|end| end <= now) {
            let mut left = Templates::clone(&current.templates);
            left.drop_ended(now);
            *current = Shown::new(seal(left.games));
            self.changed.send_replace(());
        }
        current.templates.clone()
    }

    /// 계정에 옮길 변경. `writer`를 기다리지 않으므로 고치는 도중에도 읽을 수 있다.
    pub fn log(&self) -> Arc<TemplateLog> {
        lock(&self.log).clone()
    }

    /// 고칠 때마다 알린다.
    pub fn watch(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    /// `writer`를 잡고 부른다.
    fn expect(&self, version: Option<&str>) -> Result<Arc<Templates>, ApiError> {
        let current = self.current();
        if version.is_some_and(|version| version != current.version) {
            return Err(ApiError::new(StatusCode::PRECONDITION_FAILED, "템플릿이 변경되었습니다. 다시 불러오세요."));
        }
        Ok(current)
    }

    fn publish(&self, templates: Templates) {
        *lock(&self.current) = Shown::new(templates);
        self.changed.send_replace(());
    }

    /// 파일에 저장하므로 느리다. `expected`를 주면 그 버전일 때만 고친다. 실패하면 아무것도 바뀌지 않는다.
    pub fn edit<T>(
        &self,
        expected: Option<&str>,
        change: impl FnOnce(&mut Templates, DateTime) -> Result<T, Invalid>,
    ) -> Result<T, ApiError> {
        self.store(&lock(&self.writer), expected, false, change)
    }

    /// `edit`와 같고, 이미 가져간 숙제에도 옮길 변경으로 적는다. `spread`는 계정들에 옮기고 실패한 수를 돌려준다.
    /// 다음 변경이 앞지르지 않게 쓰기 잠금 안에서 부른다.
    pub fn edit_followed<T>(
        &self,
        expected: Option<&str>,
        change: impl FnOnce(&mut Templates, DateTime) -> Result<T, Invalid>,
        spread: impl FnOnce() -> usize,
    ) -> Result<(T, usize), ApiError> {
        let codes = lock(&self.writer);
        let result = self.store(&codes, expected, true, change)?;
        // 바뀐 것이 없어도 부른다. 전에 실패한 계정은 같은 요청을 다시 보내 이을 수 있다.
        Ok((result, spread()))
    }

    fn store<T>(
        &self,
        codes: &Codes,
        expected: Option<&str>,
        is_followed: bool,
        change: impl FnOnce(&mut Templates, DateTime) -> Result<T, Invalid>,
    ) -> Result<T, ApiError> {
        let current = self.expect(expected)?;
        let mut next = Templates::clone(&current);
        let result = change(&mut next, DateTime::now_in_korea())?;
        next.check()?;
        if next.games != current.games {
            let games = bare(&next.games);
            // 기록을 먼저 저장한다. 사이에 꺼지면 다시 켤 때 알아보고 버린다. 거꾸로 하면 바뀐 줄 모르고 지나간다.
            let log = is_followed.then(|| self.log().with(&current.games, &next.games));
            if let Some(log) = &log {
                self.vault.save(LOG, log)?;
            }
            self.vault.save(FILE, &games)?;
            if let Some(log) = log {
                *lock(&self.log) = Arc::new(log);
            }
            self.publish(stamp(games, codes));
        }
        Ok(result)
    }
    /// 관리자가 적은 리딤코드를 고치고 그 템플릿을 돌려준다.
    pub fn edit_codes(
        &self,
        expected: Option<&str>,
        id: &str,
        change: impl FnOnce(&mut Vec<RedeemCode>, DateTime) -> Result<(), Invalid>,
    ) -> Result<GamePreset, ApiError> {
        let mut codes = lock(&self.writer);
        let current = self.expect(expected)?;
        current.find(id)?;
        let (mut next, now) = (codes.clone(), DateTime::now_in_korea());
        let list = next.written.entry(id.into()).or_default();
        list.retain(|code| code.is_open(now));
        change(list, now)?;
        dobongque_core::codes::check(list)?;
        next.written.retain(|_, list| !list.is_empty());
        self.replace(&mut codes, next, &current)?;
        Ok(self.current().find(id)?.clone())
    }

    /// 공개 목록에서 모은 것으로 바꾼다. 그대로면 아무것도 하지 않는다.
    pub fn put_found(&self, id: &str, found: Vec<RedeemCode>) -> Result<(), Broken> {
        // 잘못된 코드를 저장하면 다음에 서버가 시작하지 못한다.
        dobongque_core::codes::check(&found).map_err(|e| Broken(e.0))?;
        let mut codes = lock(&self.writer);
        let mut next = codes.clone();
        let old = next.found.remove(id).unwrap_or_default();
        let found = keep_dates(&old, found, DateTime::now_in_korea());
        if !found.is_empty() {
            next.found.insert(id.into(), found);
        }
        self.replace(&mut codes, next, &self.current())
    }

    /// 모은 코드를 `keep`인 템플릿의 것만 남긴다. 관리자가 적은 것은 그대로 둔다.
    pub fn keep_found(&self, keep: impl Fn(&str) -> bool) -> Result<(), Broken> {
        let mut codes = lock(&self.writer);
        let mut next = codes.clone();
        next.found.retain(|id, _| keep(id));
        self.replace(&mut codes, next, &self.current())
    }

    fn replace(&self, codes: &mut Codes, next: Codes, current: &Templates) -> Result<(), Broken> {
        if *codes != next {
            self.vault.save(CODES, &next)?;
            *codes = next;
            self.publish(stamp(bare(&current.games), codes));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dobongque_core::ids::new_id;
    use dobongque_core::ops::TaskOptions;

    fn code(text: &str) -> RedeemCode {
        let (rewards, url, source) = (String::new(), None, None);
        RedeemCode { code: text.into(), rewards, verified: false, added_at: None, expires_at: None, url, source }
    }

    #[test]
    fn 모은_코드를_알리고_저장한다() {
        let folder = std::env::temp_dir().join(format!("dobongque-shelf-{}", new_id()));
        let vault = Arc::new(Vault::open(folder.clone(), Some(&(new_id() + &new_id()))).unwrap());
        let shelf = Shelf::open(vault.clone()).unwrap();
        let (mut watch, version) = (shelf.watch(), shelf.current().version.clone());
        let names = |shelf: &Shelf| -> Vec<String> {
            shelf.current().find("harbor").unwrap().codes.iter().map(|code| code.code.clone()).collect()
        };
        shelf.put_found("galaxy", vec![]).unwrap();
        shelf.keep_found(|_| false).unwrap();
        assert!(!watch.has_changed().unwrap() && !vault.path(CODES).exists(), "그대로면 알리지 않는다");

        shelf.put_found("harbor", vec![code("A"), code("B")]).unwrap();
        assert!(watch.has_changed().unwrap() && shelf.current().version != version);
        watch.borrow_and_update();
        shelf.put_found("harbor", vec![code("A"), code("B")]).unwrap();
        assert!(!watch.has_changed().unwrap(), "처음 본 때를 이어 쓰므로 그대로다");
        shelf
            .edit_codes(None, "harbor", |list, _| {
                list.push(code("C"));
                Ok(())
            })
            .unwrap();
        assert!(shelf.edit_codes(None, "none", |_, _| Ok(())).is_err());
        assert!(shelf.edit_codes(Some("old"), "harbor", |_, _| Ok(())).is_err());
        shelf.put_found("harbor", vec![code("B")]).unwrap();
        assert_eq!(names(&shelf), ["C", "B"], "사라진 코드는 빼고 적은 것은 남긴다");
        let saved = std::fs::read(vault.path(CODES)).unwrap();
        let script = RedeemCode { url: Some("javascript:1".into()), ..code("D") };
        for bad in [vec![code("띄어 쓴 코드")], vec![code("D"), code("D")], vec![script]] {
            assert!(shelf.put_found("harbor", bad).is_err());
        }
        assert!(std::fs::read(vault.path(CODES)).unwrap() == saved && names(&shelf) == ["C", "B"]);

        // 템플릿을 고쳐도 코드는 남고, 템플릿 파일에는 들어가지 않는다.
        shelf.edit(None, |all, _| all.move_game("harbor", 0).map(drop)).unwrap();
        assert_eq!(names(&shelf), ["C", "B"]);
        let saved: Vec<GamePreset> = vault.load(FILE).unwrap().unwrap();
        assert!(saved[0].id == "harbor" && saved[0].codes.is_empty());
        let again = Shelf::open(vault.clone()).unwrap();
        assert!(again.current() == shelf.current());
        shelf.keep_found(|id| id != "harbor").unwrap();
        assert_eq!(names(&shelf), ["C"]);
        assert_eq!(names(&Shelf::open(vault).unwrap()), ["C"]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    fn temp() -> (std::path::PathBuf, Arc<Vault>) {
        let folder = std::env::temp_dir().join(format!("dobongque-shelf-{}", new_id()));
        let vault = Arc::new(Vault::open(folder.clone(), Some(&(new_id() + &new_id()))).unwrap());
        (folder, vault)
    }

    fn event(all: &mut Templates, key: &str, end: DateTime, now: DateTime) -> Result<(), Invalid> {
        let edit = |options| Ok(TaskOptions { name: key.into(), end_date: Some(end), ..options });
        all.put_event("harbor", key, edit, now).map(drop)
    }

    #[test]
    fn 이벤트가_끝날_때만_템플릿을_다시_만든다() {
        let (folder, vault) = temp();
        let shelf = Shelf::open(vault).unwrap();
        assert!(Arc::ptr_eq(&shelf.current(), &shelf.current_at(DateTime::MAX)), "이벤트가 없으면 끝날 것도 없다");
        let day = |n| DateTime::day(2999, 1, n);
        for (key, end) in [("late", day(20)), ("soon", day(10))] {
            shelf.edit(None, |all, now| event(all, key, end, now)).unwrap();
        }
        let (mut watch, all) = (shelf.watch(), shelf.current());
        let keys = |templates: &Templates| -> Vec<_> {
            templates.find("harbor").unwrap().events.iter().map(|event| event.name.clone()).collect()
        };
        // 달빛 항구는 05:00에 초기화하므로 그때 끝난다.
        let end = lock(&shelf.current).next_end.unwrap();
        assert_eq!(end, day(10).plus(5 * dobongque_core::time::HOUR));
        assert!(Arc::ptr_eq(&all, &shelf.current_at(end.plus(-1))) && !watch.has_changed().unwrap());
        let left = shelf.current_at(end);
        assert!(watch.has_changed().unwrap() && left.version != all.version);
        watch.borrow_and_update();
        assert_eq!((keys(&all), keys(&left)), (vec!["soon".into(), "late".into()], vec!["late".to_owned()]));
        assert!(Arc::ptr_eq(&left, &shelf.current_at(end.plus(1))) && !watch.has_changed().unwrap());
        assert!(keys(&shelf.current_at(day(21))).is_empty() && lock(&shelf.current).next_end.is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }

    fn note(shelf: &Shelf, text: &str, spread: impl FnOnce() -> usize) -> usize {
        let edit = |all: &mut Templates, _| {
            let task = all.find("harbor")?.tasks[0].clone();
            let options = TaskOptions { note: Some(text.into()), ..(&task.create_task()).into() };
            all.update_task("harbor", &task.id, options).map(drop)
        };
        shelf.edit_followed(None, edit, spread).unwrap().1
    }

    #[test]
    fn 옮길_변경을_차례로_적고_꺼진_사이의_것을_가려낸다() {
        let (folder, vault) = temp();
        let shelf = Shelf::open(vault.clone()).unwrap();
        assert!(shelf.log().seq() == 0 && !vault.path(LOG).exists(), "2.9.0의 폴더에는 없다");
        let notes = |shelf: &Shelf, seen: u64| {
            let mut games = [shelf.current().find("harbor").unwrap().create_game()];
            games[0].tasks[0].note = None;
            shelf.log().follow(seen, &mut games);
            games[0].tasks[0].note.clone()
        };
        // 계정에 옮기는 동안에도 기록을 읽을 수 있어야 한다.
        assert_eq!(note(&shelf, "가", || shelf.log().seq() as usize), 1);
        shelf.edit(None, |all, _| all.move_game("harbor", 0).map(drop)).unwrap();
        assert_eq!(shelf.log().seq(), 1, "옮길 것이 없는 변경은 적지 않는다");
        note(&shelf, "나", || 0);
        assert_eq!(
            (notes(&shelf, 0), notes(&shelf, 1), notes(&shelf, 9)),
            (Some("나".into()), None, Some("나".into()))
        );
        assert!(shelf.log().steps.iter().all(|step| step.old.games.len() == 1), "바뀐 템플릿만 적는다");
        let again = Shelf::open(vault.clone()).unwrap();
        assert_eq!((again.log().seq(), notes(&again, 0)), (2, Some("나".into())));

        // 기록만 저장하고 꺼졌으면 없던 변경이다. 번호는 다시 쓰지 않는다.
        let before = std::fs::read(vault.path(FILE)).unwrap();
        note(&again, "다", || 0);
        std::fs::write(vault.path(FILE), before).unwrap();
        let lost = Shelf::open(vault.clone()).unwrap();
        assert_eq!((lost.log().seq(), lost.log().steps.len(), notes(&lost, 0)), (3, 2, Some("나".into())));
        note(&lost, "라", || 0);
        assert_eq!((lost.log().seq(), notes(&lost, 0)), (4, Some("라".into())));

        for n in 0..MAX_STEPS {
            note(&lost, &n.to_string(), || 0);
        }
        let log = lost.log();
        assert_eq!((log.steps.len(), log.steps[0].seq, log.seq), (MAX_STEPS, 5, 4 + MAX_STEPS as u64));
        std::fs::remove_dir_all(folder).unwrap();
    }
}
