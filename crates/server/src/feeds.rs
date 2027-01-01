//! 달력 앱이 로그인 없이 읽는 일정 주소.
//!
//! 달력 앱은 주소만 받으므로 그 안에 토큰을 넣는다. 이 토큰으로는 일정만 읽을 수 있고, 새로 만들거나 끊으면 바로 못 쓴다.

use crate::accounts::{Account, Accounts};
use crate::vault::{Vault, keyed_hash, random};
use crate::{Broken, lock};
use dobongque_core::DateTime;
use dobongque_core::ids::hex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const FILE: &str = "calendars.enc";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Feed {
    /// 토큰 원문은 저장하지 않는다.
    hash: String,
    issued: DateTime,
}

pub struct Feeds {
    vault: Arc<Vault>,
    accounts: Arc<Accounts>,
    secret: [u8; 32],
    /// 계정의 uid별 주소
    open: Mutex<BTreeMap<String, Feed>>,
}

impl Feeds {
    pub fn open(vault: Arc<Vault>, accounts: Arc<Accounts>) -> Result<Self, Broken> {
        let open = Mutex::new(vault.load(FILE)?.unwrap_or_default());
        Ok(Self { secret: vault.key("calendars"), vault, accounts, open })
    }

    fn hash(&self, token: &str) -> String {
        hex(&keyed_hash(&self.secret, &[token]))
    }

    /// 만든 때. 만들지 않았으면 None.
    pub fn issued(&self, account: &Account) -> Option<DateTime> {
        lock(&self.open).get(account.uid()).map(|feed| feed.issued)
    }

    /// 새로 만든다. 전의 것은 못 쓰게 된다. 토큰은 이때 한 번만 알 수 있다.
    pub fn issue(&self, account: &Account) -> Result<String, Broken> {
        let mut bytes = [0; 32];
        random(&mut bytes);
        let token = hex(&bytes);
        let feed = Feed { hash: self.hash(&token), issued: DateTime::now_in_korea() };
        self.edit(|open| drop(open.insert(account.uid().into(), feed)))?;
        Ok(token)
    }

    pub fn revoke(&self, account: &Account) -> Result<(), Broken> {
        self.edit(|open| drop(open.remove(account.uid())))
    }

    /// 지운 계정의 것도 함께 치운다.
    fn edit(&self, change: impl FnOnce(&mut BTreeMap<String, Feed>)) -> Result<(), Broken> {
        let accounts = self.accounts.all()?;
        let mut open = lock(&self.open);
        let mut next = open.clone();
        change(&mut next);
        next.retain(|uid, _| accounts.iter().any(|account| account.uid() == uid));
        if *open != next {
            self.vault.save(FILE, &next)?;
            *open = next;
        }
        Ok(())
    }

    /// 이 토큰을 만든 계정. 틀렸거나 계정이 없어졌으면 None.
    pub fn owner(&self, token: &str) -> Result<Option<Account>, Broken> {
        let hash = self.hash(token);
        let uid = lock(&self.open).iter().find(|(_, feed)| feed.hash == hash).map(|(uid, _)| uid.clone());
        let Some(uid) = uid else { return Ok(None) };
        Ok(self.accounts.all()?.iter().find(|account| account.uid() == uid).cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::Secret;
    use dobongque_core::ids::new_id;

    #[test]
    fn 새로_만들면_전의_주소는_못_쓴다() {
        let folder = std::env::temp_dir().join(format!("dobongque-feeds-{}", new_id()));
        let vault = Arc::new(Vault::open(folder.clone(), Some(&(new_id() + &new_id()))).unwrap());
        let accounts = Arc::new(Accounts::open(vault.clone()).unwrap());
        let [me, friend] =
            ["me", "friend"].map(|id| accounts.add(id, Secret::new("시험용 비밀번호"), |_| Ok(())).unwrap());
        let feeds = Feeds::open(vault.clone(), accounts.clone()).unwrap();
        let owner = |feeds: &Feeds, token: &str| feeds.owner(token).unwrap().map(|account| account.id);
        assert!(feeds.issued(&me).is_none() && owner(&feeds, "").is_none());
        let (first, other) = (feeds.issue(&me).unwrap(), feeds.issue(&friend).unwrap());
        assert_eq!((owner(&feeds, &first), owner(&feeds, &other)), (Some("me".into()), Some("friend".into())));
        let second = feeds.issue(&me).unwrap();
        assert!(first != second && owner(&feeds, &first).is_none());

        let feeds = Feeds::open(vault.clone(), accounts.clone()).unwrap();
        assert!(feeds.issued(&me).is_some() && owner(&feeds, &second).as_deref() == Some("me"), "다시 켜도 그대로다");
        accounts.remove("friend").unwrap();
        assert!(owner(&feeds, &other).is_none());
        feeds.revoke(&me).unwrap();
        assert!(owner(&feeds, &second).is_none() && lock(&feeds.open).is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
