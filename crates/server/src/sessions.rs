//! 로그인한 기기와 로그인 시도 제한.

use crate::accounts::{Account, Accounts, ID_RULE, PASSWORD_RULE, Secret, clean_id, is_valid_password};
use crate::api::ApiError;
use crate::vault::{Vault, keyed_hash, random};
use crate::{Broken, lock};
use dobongque_core::ids::{hex, new_id};
use hyper::StatusCode;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const FILE: &str = "sessions.enc";
const MAX_PER_ACCOUNT: usize = 32;
const DAY: u64 = 24 * 60 * 60;
pub const COOKIE_AGE: u64 = 30 * DAY;
const TOKEN_AGE: u64 = 180 * DAY;
/// 누구나 가입할 수 있으므로 한 시간에 한 주소와 전체에서 받는 가입 요청, 그리고 계정의 수를 정해 둔다.
/// 관리자가 명령으로 만드는 계정에는 한도가 없다.
const SIGNUPS_PER_ADDRESS: usize = 10;
const SIGNUPS: usize = 30;
const MAX_ACCOUNTS: usize = 100;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Session {
    stamp: String,
    /// 1970년부터 센 초
    expires: u64,
    /// 비밀번호를 바꾸는 중이면 곧 쓸 표시. 계정이 먼저 바뀌어도 이 기기의 요청을 거부하지 않는다.
    #[serde(skip)]
    next: Option<String>,
}

struct Attempt {
    address: IpAddr,
    id: String,
    time: Instant,
}

/// 로그인에 실패한 기록. 항상 주소별로 센다. 계정이나 서버 전체로 세면 남의 로그인을 일부러 막을 수 있다.
#[derive(Default)]
struct Attempts(Vec<Attempt>);

impl Attempts {
    /// 한 주소에서 1분에 받는 시도
    const PER_ADDRESS: usize = 5;
    /// 한 주소에서 한 아이디로 15분에 받는 시도
    const PER_ID: usize = 10;

    /// 실패로 세어 둔다. 한도를 넘었으면 세지 않고, 다시 시도해도 되는 때까지의 초를 돌려준다.
    fn count(&mut self, address: IpAddr, id: &str, time: Instant) -> Result<(), u32> {
        let within = |a: &Attempt, minutes: u64| time.duration_since(a.time) < Duration::from_secs(minutes * 60);
        self.0.retain(|a| within(a, 15));
        let mine = || self.0.iter().filter(|a| a.address == address);
        if mine().filter(|a| a.id == id).count() >= Self::PER_ID {
            return Err(15 * 60);
        }
        if mine().filter(|a| within(a, 1)).count() >= Self::PER_ADDRESS {
            return Err(60);
        }
        self.0.push(Attempt { address, id: id.to_owned(), time });
        Ok(())
    }

    fn forgive(&mut self, address: IpAddr, id: &str) {
        self.0.retain(|a| a.id != id || a.address != address);
    }
}

/// 로그인을 확인한 요청의 계정과, 그 로그인을 가리키는 값.
#[derive(Clone)]
pub struct Visitor {
    pub account: Account,
    session: String,
}

pub struct Login {
    pub token: String,
    pub expires: Duration,
}

pub struct Sessions {
    vault: Arc<Vault>,
    accounts: Arc<Accounts>,
    secret: [u8; 32],
    /// 모든 요청이 로그인을 확인하려고 잠깐씩 잡는다.
    active: Mutex<HashMap<String, Session>>,
    /// 고쳐서 저장하는 동안 잡는다. `active`보다 먼저 잡는다.
    writer: Mutex<()>,
    attempts: Mutex<Attempts>,
    signups: Mutex<Vec<(IpAddr, Instant)>>,
}

fn now() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

impl Sessions {
    pub fn open(vault: Arc<Vault>, accounts: Arc<Accounts>) -> Result<Self, Broken> {
        let active = vault.load(FILE)?.unwrap_or_default();
        Ok(Self {
            secret: vault.key("sessions"),
            active: Mutex::new(active),
            writer: Mutex::default(),
            attempts: Mutex::default(),
            signups: Mutex::default(),
            vault,
            accounts,
        })
    }

    /// 토큰 원문은 저장하지 않는다.
    fn key(&self, token: &str, bearer: bool) -> String {
        hex(&keyed_hash(&self.secret, &[if bearer { "bearer:" } else { "cookie:" }, token]))
    }

    /// 먼저 실패로 세어 두고 맞으면 지우므로 한꺼번에 보낸 시도도 한도를 넘지 못한다.
    fn verify(&self, address: IpAddr, id: &str, password: &str) -> Result<Option<Account>, ApiError> {
        let address = network(address);
        lock(&self.attempts).count(address, id, Instant::now()).map_err(|seconds| ApiError {
            retry_after: Some(seconds),
            ..ApiError::new(StatusCode::TOO_MANY_REQUESTS, "로그인 시도가 너무 잦습니다. 잠시 후 다시 시도하세요.")
        })?;
        let account = self.accounts.verify(id, password)?;
        if account.is_some() {
            lock(&self.attempts).forgive(address, id);
        }
        Ok(account)
    }

    /// 만료되었거나, 비밀번호 변경이나 계정 삭제로 쓸 수 없게 된 세션을 정리하고 저장한다.
    fn save(&self, active: &mut HashMap<String, Session>) -> Result<(), ApiError> {
        let accounts = self.accounts.all()?;
        let valid: HashSet<&str> = accounts.iter().map(|a| a.stamp.as_str()).collect();
        let now = now().as_secs();
        active.retain(|_, s| s.expires > now && valid.contains(s.stamp.as_str()));
        Ok(self.vault.save(FILE, active)?)
    }

    /// 고친 것을 저장한 뒤에 바꿔 놓는다. 파일에 쓰는 동안에도 다른 요청은 이전 목록으로 로그인을 확인한다.
    fn change(&self, edit: impl FnOnce(&mut HashMap<String, Session>)) -> Result<(), ApiError> {
        let _one = lock(&self.writer);
        let mut next = lock(&self.active).clone();
        edit(&mut next);
        self.save(&mut next)?;
        *lock(&self.active) = next;
        Ok(())
    }

    /// 비밀번호 계산과 저장이 있어 느리다.
    pub fn login(&self, address: IpAddr, id: &str, password: &str, bearer: bool) -> Result<Login, ApiError> {
        let id = clean_id(id).unwrap_or_default();
        let account = self
            .verify(address, &id, password)?
            .ok_or_else(|| ApiError::new(StatusCode::UNAUTHORIZED, "아이디 또는 비밀번호가 올바르지 않습니다."))?;
        self.enter(account, bearer)
    }

    /// 계정을 만들고 바로 로그인한다. 관리자 권한은 명령으로만 준다.
    pub fn sign_up(&self, address: IpAddr, id: &str, password: &str, bearer: bool) -> Result<Login, ApiError> {
        let id = clean_id(id).ok_or_else(|| ApiError::bad(ID_RULE))?;
        if !is_valid_password(password) {
            return Err(ApiError::bad(PASSWORD_RULE));
        }
        {
            let (address, mut signups) = (network(address), lock(&self.signups));
            signups.retain(|(_, time)| time.elapsed() < Duration::from_secs(60 * 60));
            let mine = signups.iter().filter(|(other, _)| *other == address).count();
            if mine >= SIGNUPS_PER_ADDRESS || signups.len() >= SIGNUPS {
                return Err(ApiError {
                    retry_after: Some(60 * 60),
                    ..ApiError::new(
                        StatusCode::TOO_MANY_REQUESTS,
                        "가입 요청이 너무 잦습니다. 한 시간 뒤에 다시 시도하세요.",
                    )
                });
            }
            signups.push((address, Instant::now()));
        }
        let accounts = self.accounts.all()?;
        if accounts.iter().any(|a| a.id == id) {
            return Err(ApiError::new(StatusCode::CONFLICT, "이미 있는 아이디입니다. 다른 아이디로 정하세요."));
        }
        if accounts.len() >= MAX_ACCOUNTS {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "계정을 더 만들 수 없습니다. 서버 관리자에게 알려 주세요.",
            ));
        }
        let account = self.accounts.add(&id, Secret::new(password), |_| Ok(()))?;
        eprintln!("가입: {id}");
        self.enter(account, bearer)
    }

    /// 확인한 계정에 새 로그인을 만든다.
    fn enter(&self, account: Account, bearer: bool) -> Result<Login, ApiError> {
        let mut bytes = [0; 32];
        random(&mut bytes);
        let token = hex(&bytes);
        let expires = now() + Duration::from_secs(if bearer { TOKEN_AGE } else { COOKIE_AGE });
        self.change(|active| {
            let mine = || active.iter().filter(|(_, s)| s.stamp == account.stamp);
            if mine().count() >= MAX_PER_ACCOUNT {
                let oldest = mine().min_by_key(|(_, s)| s.expires).map(|(key, _)| key.clone());
                oldest.and_then(|key| active.remove(&key));
            }
            let session = Session { stamp: account.stamp, expires: expires.as_secs(), next: None };
            active.insert(self.key(&token, bearer), session);
        })?;
        Ok(Login { token, expires })
    }

    pub fn visitor(&self, token: &str, bearer: bool) -> Result<Visitor, ApiError> {
        let key = self.key(token, bearer);
        let mut seen = None;
        loop {
            let session = lock(&self.active).get(&key).filter(|s| s.expires > now().as_secs()).cloned();
            // 로그인을 읽고 계정을 찾는 사이 비밀번호가 바뀌었으면 로그인도 달라졌다. 그대로면 정말 풀린 것이다.
            let Some(session) = session.filter(|s| seen.as_ref() != Some(s)) else {
                return Err(ApiError::new(StatusCode::UNAUTHORIZED, "다시 로그인하세요."));
            };
            for stamp in [Some(&session.stamp), session.next.as_ref()].into_iter().flatten() {
                if let Some(account) = self.accounts.by_stamp(stamp)? {
                    return Ok(Visitor { account, session: key });
                }
            }
            seen = Some(session);
        }
    }

    /// 지금 쓰는 로그인만 남기고 이 계정의 다른 로그인을 모두 끊는다.
    pub fn change_password(
        &self,
        address: IpAddr,
        visitor: &Visitor,
        current: &str,
        next: &str,
    ) -> Result<(), ApiError> {
        if !is_valid_password(next) {
            return Err(ApiError::bad(PASSWORD_RULE));
        }
        // 401은 로그인이 풀렸다는 뜻으로 쓰므로 여기서는 400으로 알린다.
        if self.verify(address, &visitor.account.id, current)?.is_none() {
            return Err(ApiError::bad("현재 비밀번호가 올바르지 않습니다."));
        }
        let (secret, stamp) = (Secret::new(next), new_id());
        let _one = lock(&self.writer);
        // 비밀번호가 바뀌는 순간 이전 로그인은 모두 풀린다. 그 사이에 온 이 기기의 요청이 거부되지 않게 새 표시를
        // 먼저 알려 둔다. 파일에 쓰는 동안 `active`를 잡고 있지 않으므로 다른 요청은 기다리지 않는다.
        let announce = |stamp: Option<String>| {
            if let Some(session) = lock(&self.active).get_mut(&visitor.session) {
                session.next = stamp;
            }
        };
        announce(Some(stamp.clone()));
        let account = &visitor.account;
        let changed = self.accounts.set_secret(&account.id, secret, Some(&account.stamp), stamp.clone());
        if !matches!(changed, Ok(true)) {
            announce(None);
            changed?;
            return Err(ApiError::new(StatusCode::UNAUTHORIZED, "다시 로그인하세요."));
        }
        let mut active = lock(&self.active).clone();
        if let Some(session) = active.get_mut(&visitor.session) {
            (session.stamp, session.next) = (stamp, None);
        }
        // 비밀번호는 이미 바뀌었으므로 저장하지 못해도 켜져 있는 동안은 이 로그인을 쓴다.
        let saved = self.save(&mut active);
        *lock(&self.active) = active;
        saved
    }

    pub fn logout(&self, visitor: &Visitor) -> Result<(), ApiError> {
        self.change(|active| drop(active.remove(&visitor.session)))
    }
}

/// IPv6는 한 사람이 받는 범위(/64)를 한 주소로 센다.
fn network(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(ip) => IpAddr::V6((ip.to_bits() >> 64 << 64).into()),
        v4 => v4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn 실패를_주소와_아이디로_나눠_센다() {
        let (mut attempts, start) = (Attempts::default(), Instant::now());
        let (attacker, owner) = (IpAddr::from([1, 1, 1, 1]), IpAddr::from([2, 2, 2, 2]));
        let at = |seconds| start + Duration::from_secs(seconds);
        for round in [0, 60] {
            for _ in 0..5 {
                attempts.count(attacker, "me", at(round)).unwrap();
            }
            assert!(attempts.count(attacker, "other", at(round + 59)).is_err(), "아이디를 바꿔도 1분에 다섯 번이다");
        }
        assert_eq!(attempts.count(attacker, "me", at(120)), Err(900), "한 아이디로는 15분에 열 번이다");
        attempts.count(attacker, "other", at(120)).unwrap();
        // 남의 주소에서 실패한 것은 이 주소의 로그인을 막지 않는다.
        attempts.count(owner, "me", at(120)).unwrap();
        // 맞으면 그 주소와 아이디의 기록만 지운다.
        attempts.forgive(owner, "me");
        assert_eq!(attempts.count(attacker, "me", at(121)), Err(900));
        attempts.count(attacker, "me", at(15 * 60)).unwrap();
    }

    #[test]
    fn 비밀번호를_저장하는_동안에도_로그인을_확인한다() {
        let folder = std::env::temp_dir().join(format!("dobongque-sessions-{}", new_id()));
        let vault = Arc::new(Vault::open(folder.clone(), Some(&(new_id() + &new_id()))).unwrap());
        let accounts = Arc::new(Accounts::open(vault.clone()).unwrap());
        accounts.add("me", Secret::new("처음 비밀번호"), |_| Ok(())).unwrap();
        let sessions = Arc::new(Sessions::open(vault.clone(), accounts).unwrap());
        let address = IpAddr::from([127, 0, 0, 1]);
        let [mine, other] = [(); 2].map(|()| sessions.login(address, "me", "처음 비밀번호", true).unwrap().token);
        let visitor = sessions.visitor(&mine, true).unwrap();

        // 관리 명령이 계정 파일을 잡고 있는 것처럼 저장을 멈춰 둔다.
        let file = std::fs::File::options().write(true).open(vault.path("accounts.lock")).unwrap();
        file.lock().unwrap();
        let change = std::thread::spawn({
            let sessions = sessions.clone();
            move || {
                sessions
                    .change_password(address, &visitor, "처음 비밀번호", "새로 정한 비밀번호")
                    .map_err(|e| e.message)
            }
        });
        let waiting = || lock(&sessions.active).values().any(|s| s.next.is_some());
        let end = Instant::now() + Duration::from_secs(10);
        while !waiting() {
            assert!(Instant::now() < end, "저장을 시작하지 않았다");
            std::thread::sleep(Duration::from_millis(5));
        }
        let (tell, told) = mpsc::channel();
        std::thread::spawn({
            let (sessions, tokens) = (sessions.clone(), [mine.clone(), other.clone()]);
            move || tell.send(tokens.map(|token| sessions.visitor(&token, true).is_ok()))
        });
        let answer = told.recv_timeout(Duration::from_secs(5));
        file.unlock().unwrap();
        change.join().unwrap().unwrap();
        assert_eq!(answer, Ok([true, true]), "저장이 끝나기를 기다렸다");

        // 바꾼 기기만 남고, 다시 켜도 그대로다.
        let again = Sessions::open(vault.clone(), Arc::new(Accounts::open(vault).unwrap())).unwrap();
        for sessions in [&*sessions, &again] {
            assert!(sessions.visitor(&mine, true).is_ok() && sessions.visitor(&other, true).is_err());
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
