//! 계정과 비밀번호.

use crate::vault::Vault;
use crate::{Broken, lock};
use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use dobongque_core::DateTime;
use dobongque_core::ids::new_id;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use unicode_normalization::UnicodeNormalization;

const FILE: &str = "accounts.enc";
const MAX_PASSWORD: usize = 128;

/// 비밀번호 원문은 저장하지 않는다. 계정마다 다른 솔트로 일부러 느리게(Argon2id, 19MiB) 계산한 해시만 남긴다.
/// 설정값도 해시에 함께 적히므로 나중에 올려도 이미 저장한 계정은 저장된 값으로 확인한다.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Secret(String);

/// 메모리를 많이 쓰는 계산이라 한 번에 하나씩만 한다.
static HASHING: Mutex<()> = Mutex::new(());

/// 없는 아이디로 로그인할 때 대신 확인할 값. 맞는 비밀번호를 아는 사람이 없다.
const NOBODY: &str = "$argon2id$v=19$m=19456,t=2,p=1$aG9tZXdvcmstbm9ib2R5$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

impl Secret {
    pub fn new(password: &str) -> Self {
        let _one = lock(&HASHING);
        let hash = Argon2::default().hash_password(&normal(password)).expect("기본 설정의 해시는 실패하지 않는다");
        Self(hash.to_string())
    }

    fn matches(&self, password: &str) -> bool {
        let _one = lock(&HASHING);
        PasswordHash::new(&self.0).is_ok_and(|hash| Argon2::default().verify_password(&normal(password), &hash).is_ok())
    }
}

/// 휴대폰과 PC는 같은 한글을 다르게 풀어 보낼 수 있다.
fn normal(password: &str) -> Vec<u8> {
    password.nfc().collect::<String>().into_bytes()
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    /// 숙제 파일을 가리키며 바뀌지 않는다. 같은 아이디를 지웠다 다시 만들어도 예전 파일과 섞이지 않는다.
    uid: String,
    secret: Secret,
    /// 비밀번호를 바꿀 때마다 새로 만든다. 세션은 이 값으로 계정을 찾으므로 이전 로그인이 모두 끊긴다.
    pub stamp: String,
    pub created: DateTime,
    /// 모두가 쓰는 템플릿을 고칠 수 있는지. 숙제는 관리자라도 자기 것만 본다.
    #[serde(default)]
    pub admin: bool,
}

impl Account {
    /// 다른 탭에서 같은 브라우저의 로그인 계정이 바뀌었는지 확인할 때 쓴다.
    /// 아이디를 지우고 다시 만들어도 같아지지 않는다. 인증에는 쓰지 않는다.
    pub fn uid(&self) -> &str {
        &self.uid
    }

    pub fn data_file(&self) -> String {
        format!("user-{}.enc", self.uid)
    }

    /// 알림을 받는 곳과 보낸 기록
    pub fn notify_file(&self) -> String {
        format!("notify-{}.enc", self.uid)
    }
}

pub const ID_RULE: &str =
    "아이디는 영문이나 숫자로 시작하는 2~32자로 정하세요. 그 뒤에는 점, 밑줄, 붙임표도 쓸 수 있습니다.";
pub const PASSWORD_RULE: &str = "비밀번호는 8자 이상 128자 이하로 정하세요.";

/// 앞뒤 공백을 빼고 소문자로 맞춘 아이디. 쓸 수 없는 모양이면 None.
pub fn clean_id(text: &str) -> Option<String> {
    let id = text.trim().to_ascii_lowercase();
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    let valid = (2..=32).contains(&id.len())
        && plain(id.as_bytes()[0])
        && id.bytes().all(|b| plain(b) || matches!(b, b'.' | b'_' | b'-'));
    valid.then_some(id)
}

pub fn is_valid_password(password: &str) -> bool {
    (8..=MAX_PASSWORD).contains(&password.chars().count())
}

/// 계정 목록이 바뀌었는지 알아보는 표시: 수정 시각, 크기, (유닉스에서) 파일 번호.
type Mark = Option<(SystemTime, u64, u64)>;

/// 서버와 user 명령은 서로 다른 프로세스다. 고칠 때는 잠금 파일을 잡고 다시 읽은 뒤 저장한다.
pub struct Accounts {
    vault: Arc<Vault>,
    /// 고쳐서 저장하는 동안 잡는다. `known`보다 먼저 잡는다.
    writer: Mutex<()>,
    /// 모든 요청이 로그인을 확인하려고 잠깐씩 잡는다.
    known: Mutex<(Mark, Arc<Vec<Account>>)>,
}

impl Accounts {
    /// 키가 맞지 않으면 여기서 바로 알린다.
    pub fn open(vault: Arc<Vault>) -> Result<Self, Broken> {
        let accounts = Self { vault, writer: Mutex::default(), known: Mutex::new((None, Arc::default())) };
        accounts.all()?;
        Ok(accounts)
    }

    fn mark(&self) -> Mark {
        let file = fs::metadata(self.vault.path(FILE)).ok()?;
        #[cfg(unix)]
        let number = std::os::unix::fs::MetadataExt::ino(&file);
        #[cfg(not(unix))]
        let number = 0;
        Some((file.modified().ok()?, file.len(), number))
    }

    fn load(&self) -> Result<Vec<Account>, Broken> {
        Ok(self.vault.load(FILE)?.unwrap_or_default())
    }

    /// 현재 계정. user 명령이 파일을 바꿨으면 다시 읽으므로 서버를 재시작하지 않아도 된다.
    pub fn all(&self) -> Result<Arc<Vec<Account>>, Broken> {
        let mut known = lock(&self.known);
        let mark = self.mark(); // 읽기 전에 확인한다. 읽는 사이 또 바뀌면 다음 조회에서 다시 읽는다.
        if mark != known.0 {
            *known = (mark, Arc::new(self.load()?));
        }
        Ok(known.1.clone())
    }

    /// 파일에 쓰는 동안에도 다른 요청은 이전 목록으로 로그인을 확인한다.
    fn edit<T, E: From<Broken>>(&self, change: impl FnOnce(&mut Vec<Account>) -> Result<T, E>) -> Result<T, E> {
        let _one = lock(&self.writer);
        let broken = |e| Broken(format!("계정 잠금 파일을 쓸 수 없습니다. {e}"));
        let guard = File::options().create(true).truncate(false).write(true).open(self.vault.path("accounts.lock"));
        let guard = guard.map_err(broken)?;
        guard.lock().map_err(broken)?;
        let mut next = self.load()?;
        let result = change(&mut next)?;
        self.vault.save(FILE, &next)?;
        *lock(&self.known) = (self.mark(), Arc::new(next));
        Ok(result)
    }

    pub fn by_stamp(&self, stamp: &str) -> Result<Option<Account>, Broken> {
        Ok(self.all()?.iter().find(|a| a.stamp == stamp).cloned())
    }

    /// 아이디가 없을 때도 똑같이 계산해서, 응답 시간으로 아이디가 있는지 알아낼 수 없게 한다.
    pub fn verify(&self, id: &str, password: &str) -> Result<Option<Account>, Broken> {
        let account = self.all()?.iter().find(|a| a.id == id).cloned();
        let secret = account.as_ref().map_or_else(|| Secret(NOBODY.into()), |a| a.secret.clone());
        let password = if password.chars().count() > MAX_PASSWORD { "" } else { password };
        let right = secret.matches(password); // filter 안에 넣으면 계정이 없을 때 계산하지 않는다.
        Ok(account.filter(|_| right))
    }

    /// `seed`는 계정을 공개하기 전에 숙제 파일을 채운다. 실패하면 계정도 만들어지지 않는다.
    pub fn add(
        &self,
        id: &str,
        secret: Secret,
        seed: impl FnOnce(&Account) -> Result<(), Broken>,
    ) -> Result<Account, Broken> {
        self.edit(|accounts| {
            if accounts.iter().any(|a| a.id == id) {
                return Err(Broken(format!("'{id}' 계정이 이미 있습니다.")));
            }
            let created = DateTime::now_in_korea();
            let account = Account { id: id.into(), uid: new_id(), secret, stamp: new_id(), created, admin: false };
            seed(&account)?;
            accounts.push(account.clone());
            Ok(account)
        })
    }

    /// 비밀번호를 바꾸고 표시를 `next`로 새로 적는다. `stamp`를 주면 그 사이 비밀번호가 바뀌지 않았을 때만 바꾸고,
    /// 바꾸지 않았으면 false를 돌려준다.
    pub fn set_secret(&self, id: &str, secret: Secret, stamp: Option<&str>, next: String) -> Result<bool, Broken> {
        self.edit(|accounts| {
            let account = find(accounts, id)?;
            if stamp.is_some_and(|stamp| stamp != account.stamp) {
                return Ok(false);
            }
            account.secret = secret;
            account.stamp = next;
            Ok(true)
        })
    }

    /// 로그인은 그대로 두고 다음 요청부터 적용한다.
    pub fn set_admin(&self, id: &str, on: bool) -> Result<(), Broken> {
        self.edit(|accounts| {
            find(accounts, id)?.admin = on;
            Ok(())
        })
    }

    pub fn remove(&self, id: &str) -> Result<(), Broken> {
        let removed: Account = self.edit(|accounts| {
            let found = find(accounts, id)?.clone();
            accounts.retain(|a| a.id != id);
            Ok::<_, Broken>(found)
        })?;
        // 하나를 지우지 못해도 나머지는 지운다.
        let files = [removed.data_file(), removed.notify_file()].map(|name| self.vault.delete(&name));
        files
            .into_iter()
            .collect::<Result<_, _>>()
            .map_err(|e| Broken(format!("계정은 지웠지만 파일이 남았습니다. {e}")))
    }
}

fn find<'a>(accounts: &'a mut [Account], id: &str) -> Result<&'a mut Account, Broken> {
    accounts.iter_mut().find(|a| a.id == id).ok_or_else(|| Broken(format!("'{id}' 계정이 없습니다.")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 아이디의_모양() {
        for (text, expected) in [
            ("friend", Some("friend")),
            ("  Friend.1_-2 ", Some("friend.1_-2")),
            ("ab", Some("ab")),
            ("a", None),
            ("", None),
            ("-ab", None),
            ("친구", None),
            ("a b", None),
            ("a/../b", None),
        ] {
            assert_eq!(clean_id(text).as_deref(), expected, "{text}");
        }
        assert!(clean_id(&"a".repeat(32)).is_some() && clean_id(&"a".repeat(33)).is_none());
        assert!(!is_valid_password("1234567") && is_valid_password("비밀번호여덟글자"));
        assert!(is_valid_password(&"a".repeat(128)) && !is_valid_password(&"a".repeat(129)));
    }

    #[test]
    fn 해시로만_확인한다() {
        let secret = Secret::new("비밀번호 하나");
        assert!(secret.0.starts_with("$argon2id$v=19$m=19456,t=2,p=1$") && !secret.0.contains("비밀"));
        assert!(secret.matches("비밀번호 하나") && !secret.matches("비밀번호 둘") && !secret.matches(""));
        // 자모를 풀어 보내는 기기에서도 같은 비밀번호다.
        assert!(secret.matches(&"비밀번호 하나".nfd().collect::<String>()));
        assert!(Secret::new("같은 비밀번호") != Secret::new("같은 비밀번호"));
        assert!(PasswordHash::new(NOBODY).is_ok() && !Secret(NOBODY.into()).matches(""));
    }

    #[test]
    fn 없는_아이디도_똑같이_계산한다() {
        let folder = std::env::temp_dir().join(format!("dobongque-accounts-{}", new_id()));
        let vault = Arc::new(Vault::open(folder.clone(), Some(&(new_id() + &new_id()))).unwrap());
        let accounts = Accounts::open(vault).unwrap();
        // 계산할 차례를 주지 않으면 답도 나오지 않아야 한다.
        let turn = lock(&HASHING);
        let asked = std::thread::spawn(move || accounts.verify("nobody", "x").unwrap().is_none());
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!asked.is_finished(), "계산하지 않고 답했다");
        drop(turn);
        assert!(asked.join().unwrap());
        fs::remove_dir_all(folder).unwrap();
    }
}
