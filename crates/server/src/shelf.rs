//! 모든 계정이 함께 쓰는 템플릿과 리딤코드의 저장과 공개. 관리자가 처음 고칠 때까지는 파일 없이 처음부터 들어 있는 것을 쓴다.

use crate::api::ApiError;
use crate::codes::{Codes, keep_dates};
use crate::vault::{Vault, keyed_hash};
use crate::{Broken, lock};
use homework_core::codes::RedeemCode;
use homework_core::json::to_wire;
use homework_core::presets::GamePreset;
use homework_core::templates::Templates;
use homework_core::{DateTime, Invalid};
use hyper::StatusCode;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

const FILE: &str = "templates.enc";
const CODES: &str = "codes.enc";

pub struct Shelf {
    vault: Arc<Vault>,
    /// 고쳐서 저장하는 동안 잡는다. 읽는 요청은 기다리지 않는다.
    writer: Mutex<Codes>,
    /// 리딤코드까지 붙인 것
    current: Mutex<Arc<Templates>>,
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
        let templates = stamp(games, &codes);
        templates.check().map_err(|e| Broken(format!("{FILE}의 내용이 잘못되었습니다. {e}")))?;
        Ok(Self {
            vault,
            writer: Mutex::new(codes),
            current: Mutex::new(Arc::new(templates)),
            changed: watch::Sender::new(()),
        })
    }

    /// 그 사이 끝난 이벤트가 있으면 빼고 알린다. 파일에서는 다음에 고칠 때 빠진다.
    pub fn current(&self) -> Arc<Templates> {
        let mut current = lock(&self.current);
        if current.games.iter().any(|preset| !preset.events.is_empty()) {
            let mut left = Templates::clone(&current);
            if left.drop_ended(DateTime::now_in_korea()) {
                *current = Arc::new(seal(left.games));
                self.changed.send_replace(());
            }
        }
        current.clone()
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
        *lock(&self.current) = Arc::new(templates);
        self.changed.send_replace(());
    }

    /// 파일에 저장하므로 느리다. `expected`를 주면 그 버전일 때만 고친다. 실패하면 아무것도 바뀌지 않는다.
    pub fn edit<T>(
        &self,
        expected: Option<&str>,
        change: impl FnOnce(&mut Templates, DateTime) -> Result<T, Invalid>,
    ) -> Result<T, ApiError> {
        let codes = lock(&self.writer);
        let current = self.expect(expected)?;
        let mut next = Templates::clone(&current);
        let result = change(&mut next, DateTime::now_in_korea())?;
        next.check()?;
        if next.games != current.games {
            let games = bare(&next.games);
            self.vault.save(FILE, &games)?;
            self.publish(stamp(games, &codes));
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
        homework_core::codes::check(list)?;
        next.written.retain(|_, list| !list.is_empty());
        self.replace(&mut codes, next, &current)?;
        Ok(self.current().find(id)?.clone())
    }

    /// 그 템플릿의 모은 코드를 새로 모은 것으로 바꾼다. 그대로면 아무것도 하지 않는다.
    pub fn put_found(&self, id: &str, found: Vec<RedeemCode>) -> Result<(), Broken> {
        // 잘못된 코드를 저장하면 다음에 서버가 시작하지 못한다.
        homework_core::codes::check(&found).map_err(|e| Broken(e.0))?;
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
    use homework_core::ids::new_id;

    fn code(text: &str) -> RedeemCode {
        let (rewards, url, source) = (String::new(), None, None);
        RedeemCode { code: text.into(), rewards, verified: false, added_at: None, expires_at: None, url, source }
    }

    #[test]
    fn 적은_코드를_알리고_저장한다() {
        let folder = std::env::temp_dir().join(format!("homework-shelf-{}", new_id()));
        let vault = Arc::new(Vault::open(folder.clone(), Some(&(new_id() + &new_id()))).unwrap());
        let shelf = Shelf::open(vault.clone()).unwrap();
        let (mut watch, version) = (shelf.watch(), shelf.current().version.clone());
        let names = |shelf: &Shelf| -> Vec<String> {
            shelf.current().find("harbor").unwrap().codes.iter().map(|code| code.code.clone()).collect()
        };
        let put = |codes: Vec<RedeemCode>| {
            shelf.edit_codes(None, "harbor", |list, _| {
                *list = codes;
                Ok(())
            })
        };
        put(vec![]).unwrap();
        assert!(!watch.has_changed().unwrap() && !vault.path(CODES).exists(), "그대로면 알리지 않는다");

        put(vec![code("A"), code("B")]).unwrap();
        assert!(watch.has_changed().unwrap() && shelf.current().version != version);
        watch.borrow_and_update();
        put(vec![code("A"), code("B")]).unwrap();
        assert!(!watch.has_changed().unwrap(), "같은 내용이면 그대로다");
        assert!(shelf.edit_codes(None, "none", |_, _| Ok(())).is_err());
        assert!(shelf.edit_codes(Some("old"), "harbor", |_, _| Ok(())).is_err());
        put(vec![code("C"), code("B")]).unwrap();
        assert_eq!(names(&shelf), ["C", "B"]);
        assert!(shelf.current().find("galaxy").unwrap().codes.is_empty(), "다른 게임에는 붙지 않는다");
        let saved = std::fs::read(vault.path(CODES)).unwrap();
        let script = RedeemCode { url: Some("javascript:1".into()), ..code("D") };
        for bad in [vec![code("띄어 쓴 코드")], vec![code("D"), code("D")], vec![script]] {
            assert!(put(bad).is_err());
        }
        assert!(std::fs::read(vault.path(CODES)).unwrap() == saved && names(&shelf) == ["C", "B"]);

        // 템플릿을 고쳐도 코드는 남고, 템플릿 파일에는 들어가지 않는다.
        shelf.edit(None, |all, _| all.move_game("harbor", 0).map(drop)).unwrap();
        assert_eq!(names(&shelf), ["C", "B"]);
        let saved: Vec<GamePreset> = vault.load(FILE).unwrap().unwrap();
        assert!(saved[0].id == "harbor" && saved[0].codes.is_empty());
        let again = Shelf::open(vault).unwrap();
        assert!(again.current() == shelf.current());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn 모은_코드를_바꿔_넣고_적은_코드는_남긴다() {
        let folder = std::env::temp_dir().join(format!("homework-found-{}", new_id()));
        let vault = Arc::new(Vault::open(folder.clone(), Some(&(new_id() + &new_id()))).unwrap());
        let shelf = Shelf::open(vault.clone()).unwrap();
        let mut watch = shelf.watch();
        let names = |shelf: &Shelf| -> Vec<String> {
            shelf.current().find("harbor").unwrap().codes.iter().map(|code| code.code.clone()).collect()
        };
        shelf.put_found("harbor", vec![]).unwrap();
        shelf.keep_found(|_| false).unwrap();
        assert!(!watch.has_changed().unwrap() && !vault.path(CODES).exists(), "그대로면 알리지 않는다");

        shelf.put_found("harbor", vec![code("A"), code("B")]).unwrap();
        assert!(watch.has_changed().unwrap());
        watch.borrow_and_update();
        shelf.put_found("harbor", vec![code("A"), code("B")]).unwrap();
        assert!(!watch.has_changed().unwrap(), "처음 본 때를 이어 쓰므로 그대로다");
        shelf
            .edit_codes(None, "harbor", |list, _| {
                list.push(code("C"));
                Ok(())
            })
            .unwrap();
        shelf.put_found("harbor", vec![code("B")]).unwrap();
        assert_eq!(names(&shelf), ["C", "B"], "사라진 코드는 빼고 적은 것은 남긴다");
        let saved = std::fs::read(vault.path(CODES)).unwrap();
        for bad in [vec![code("띄어 쓴 코드")], vec![code("D"), code("D")]] {
            assert!(shelf.put_found("harbor", bad).is_err());
        }
        assert!(std::fs::read(vault.path(CODES)).unwrap() == saved && names(&shelf) == ["C", "B"]);

        shelf.keep_found(|id| id == "harbor").unwrap();
        assert_eq!(names(&Shelf::open(vault.clone()).unwrap()), ["C", "B"]);
        shelf.keep_found(|id| id != "harbor").unwrap();
        assert_eq!(names(&shelf), ["C"]);
        assert_eq!(names(&Shelf::open(vault).unwrap()), ["C"]);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
