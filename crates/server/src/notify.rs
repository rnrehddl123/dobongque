//! 계정마다 정한 곳(디스코드, 텔레그램, ntfy)으로 알림을 보낸다. 무엇을 알릴지는 위젯과 같은 규칙(`core/alerts.rs`)을 쓴다.
//!
//! 받는 곳의 주소와 토큰은 암호화한 파일에만 두고, 응답과 서버 기록에는 가린 것만 적는다.

use crate::accounts::{Account, Accounts};
use crate::api::ApiError;
use crate::fields::Fields;
use crate::home::Homes;
use crate::shelf::Shelf;
use crate::state::Korean;
use crate::vault::Vault;
use crate::worker::{Quit, Worker, outgoing};
use crate::{Broken, lock};
use dobongque_core::address::{Address, is_private};
use dobongque_core::alerts::{self, Alert};
use dobongque_core::stamina::Filling;
use dobongque_core::templates::Templates;
use dobongque_core::time::HOUR;
use dobongque_core::{DateTime, Game, Invalid};
use hyper::StatusCode;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

const EVERY: Duration = Duration::from_secs(60);
/// 한 번 보내는 데 쓰는 시간
const LIMIT: Duration = Duration::from_secs(10);
/// 시험은 이만큼 지나야 다시 보낸다.
const TEST_REST: Duration = Duration::from_secs(10);
/// 서버가 꺼져 있거나 보내지 못한 동안 찬 행동력은 이만큼까지 늦게라도 알린다.
const LATE: i64 = 6 * HOUR;
/// 나온 지 이만큼 안 된 리딤코드만 알린다.
const FRESH: i64 = 24 * HOUR;
/// 보낸 기록을 두는 시간. 위의 두 시간보다 길어야 같은 것을 다시 보내지 않는다.
const KEEP: i64 = 48 * HOUR;
/// 디스코드는 한 번에 2000자까지 받는다.
const MAX_TEXT: usize = 1500;
const MAX_MINUTES: i32 = 24 * 60;

const TARGET: &[&str] = &["kind", "url", "token", "chat"];
pub const SETTINGS: &[&str] = &["target", "resetMinutes", "stamina", "staminaMinutes", "codes"];

/// 알림을 받는 곳. 주소와 토큰을 아는 사람은 누구나 그곳에 글을 쓸 수 있다.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Target {
    Discord { url: String },
    Telegram { token: String, chat: String },
    Ntfy { server: String, topic: String },
}

/// 보낼 요청 하나.
struct Post {
    url: String,
    body: serde_json::Value,
}

fn invalid<T>(message: &str) -> Result<T, Invalid> {
    Err(Invalid(message.into()))
}

impl Target {
    fn new(fields: &Fields) -> Result<Self, Invalid> {
        let text = |key: &str| Ok::<_, Invalid>(fields.text(key, String::new())?.trim().to_owned());
        match text("kind")?.as_str() {
            "discord" => Self::discord(&text("url")?).map_or_else(
                || invalid("디스코드의 웹훅 주소를 그대로 붙여 넣으세요. https://discord.com/api/webhooks/…입니다."),
                Ok,
            ),
            "telegram" => {
                let (token, chat) = (text("token")?, text("chat")?);
                let secret = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
                let number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
                let known = token.len() <= 100
                    && token.split_once(':').is_some_and(|(id, key)| {
                        number(id) && key.len() >= 20 && key.chars().all(secret)
                    });
                let name = |name: &str| (5..=32).contains(&name.len()) && name.chars().all(secret);
                let place = chat.strip_prefix('@').map_or_else(
                    || chat.len() <= 20 && number(chat.strip_prefix('-').unwrap_or(&chat)),
                    name,
                );
                if !known {
                    return invalid("BotFather가 알려 준 텔레그램 봇 토큰을 그대로 붙여 넣으세요.");
                }
                if !place {
                    return invalid("텔레그램의 대화 ID(숫자)나 @채널이름을 입력하세요.");
                }
                Ok(Self::Telegram { token, chat })
            }
            "ntfy" => Self::ntfy(&text("url")?).map_or_else(
                || invalid("ntfy의 주제 주소를 입력하세요. https://ntfy.sh/주제이름처럼 인터넷에서 접속되는 https 주소입니다."),
                Ok,
            ),
            _ => invalid("'kind' 값을 확인하세요. discord, telegram, ntfy 가운데 하나입니다."),
        }
    }

    fn discord(url: &str) -> Option<Self> {
        let address = Address::link(url).filter(|address| address.https && address.port == 443)?;
        let host = address.host.to_ascii_lowercase();
        let known = ["discord.com", "discordapp.com", "ptb.discord.com", "canary.discord.com"];
        let parts: Vec<_> = address.path.split('/').collect();
        let ["", "api", "webhooks", id, token] = parts[..] else { return None };
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
        let valid = known.contains(&host.as_str())
            && (10..=30).contains(&id.len())
            && id.bytes().all(|b| b.is_ascii_digit())
            && (20..=200).contains(&token.len())
            && token.chars().all(plain);
        valid.then(|| Self::Discord { url: format!("https://{host}/api/webhooks/{id}/{token}") })
    }

    fn ntfy(url: &str) -> Option<Self> {
        let address = Address::link(url).filter(|address| address.https && address.host.is_ascii())?;
        let topic = address.path.strip_prefix('/')?;
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
        let host = address.host.to_ascii_lowercase();
        // 이름이 사설망을 가리키는지는 보낼 때 다시 확인한다.
        let (outside, host) = match host.parse::<IpAddr>() {
            Ok(IpAddr::V6(ip)) => (is_public(ip.into()), format!("[{ip}]")),
            Ok(ip) => (is_public(ip), host),
            Err(_) => (host.contains('.') && !host.contains(':') && !host.ends_with(".local"), host),
        };
        let valid = outside && (1..=64).contains(&topic.len()) && topic.chars().all(plain);
        let port = if address.port == 443 { String::new() } else { format!(":{}", address.port) };
        valid.then(|| Self::Ntfy { server: format!("https://{host}{port}/"), topic: topic.into() })
    }

    /// 어디인지 알아볼 만큼만 남긴 표시. 이것만으로는 글을 쓸 수 없다.
    fn view(&self) -> TargetView {
        let last = |text: &str| {
            let count = text.chars().count();
            text.chars().skip(count.saturating_sub(4).max(count.min(4))).collect::<String>()
        };
        match self {
            Self::Discord { url } => {
                let id = url.rsplit('/').nth(1).unwrap_or_default();
                TargetView { kind: "discord", hint: format!("디스코드 웹훅 …{}", last(id)) }
            }
            Self::Telegram { chat, .. } => {
                TargetView { kind: "telegram", hint: format!("텔레그램 대화 …{}", last(chat)) }
            }
            Self::Ntfy { server, topic } => {
                let host = server.trim_start_matches("https://").trim_end_matches('/');
                TargetView { kind: "ntfy", hint: format!("{host} 주제 …{}", last(topic)) }
            }
        }
    }

    fn post(&self, title: &str, text: &str) -> Post {
        let text: String = text.chars().take(MAX_TEXT).collect();
        let (url, body) = match self {
            // 이름에 @everyone 등이 있어도 아무도 부르지 않고, 링크를 펼치지 않는다.
            Self::Discord { url } => {
                let content = format!("**{title}**\n{text}");
                let quiet = serde_json::json!({ "parse": [] });
                (url.clone(), serde_json::json!({ "content": content, "allowed_mentions": quiet, "flags": 4 }))
            }
            Self::Telegram { token, chat } => {
                let preview = serde_json::json!({ "is_disabled": true });
                let text = format!("{title}\n{text}");
                let body = serde_json::json!({ "chat_id": chat, "text": text, "link_preview_options": preview });
                (format!("https://api.telegram.org/bot{token}/sendMessage"), body)
            }
            Self::Ntfy { server, topic } => {
                (server.clone(), serde_json::json!({ "topic": topic, "title": title, "message": text }))
            }
        };
        Post { url, body }
    }
}

/// 인터넷에서 누구나 접속하는 주소인지. 확실하지 않은 대역은 모두 아니라고 본다.
fn is_public(address: IpAddr) -> bool {
    let address = address.to_canonical();
    !is_private(address)
        && match address {
            IpAddr::V4(ip) => {
                let [a, b, c, _] = ip.octets();
                let special = a == 0 || a >= 224 || (a, b, c) == (192, 0, 0) || a == 198 && (b == 18 || b == 19);
                !special && !ip.is_documentation()
            }
            // 전 세계에서 쓰는 2000::/3만 받는다. 그 안에서도 IPv4 주소를 품은 것과 문서용은 뺀다.
            IpAddr::V6(ip) => {
                let [a, b, ..] = ip.segments();
                a & 0xe000 == 0x2000 && a != 0x2002 && !(a == 0x2001 && (b < 0x0200 || b == 0x0db8))
            }
        }
}

/// 이름을 찾은 뒤 집 안의 주소를 버린다. 저장할 때는 밖을 가리키다가 나중에 바꾼 이름도 여기서 막힌다.
#[derive(Debug, Default)]
struct Outside(DefaultResolver);

impl Resolver for Outside {
    fn resolve(
        &self,
        uri: &Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        let mut public = self.empty();
        found.iter().filter(|address| is_public(address.ip())).for_each(|address| public.push(*address));
        if public.is_empty() { Err(ureq::Error::HostNotFound) } else { Ok(public) }
    }
}

/// 실패한 까닭을 받는 곳의 주소 없이 적는다. 사용자에게 그대로 보인다.
type Sent = Result<(), String>;

fn send(agent: &ureq::Agent, post: &Post) -> Sent {
    let request = agent.post(&post.url).header("content-type", "application/json");
    let status = match request.send(post.body.to_string()) {
        Ok(reply) => reply.status().as_u16(),
        Err(ureq::Error::StatusCode(status)) => status,
        Err(ureq::Error::Timeout(_)) => return Err("받는 곳이 제때 답하지 않았습니다.".into()),
        Err(ureq::Error::HostNotFound) => return Err("받는 곳의 주소를 인터넷에서 찾을 수 없습니다.".into()),
        Err(_) => return Err("받는 곳에 연결할 수 없습니다.".into()),
    };
    match status {
        200..=299 => Ok(()),
        400 | 401 | 403 | 404 => Err(format!("받는 곳이 거부했습니다({status}). 주소나 토큰을 확인하세요.")),
        429 => Err("받는 곳이 너무 잦다고 답했습니다(429). 잠시 뒤 다시 보냅니다.".into()),
        _ => Err(format!("받는 곳이 {status}로 답했습니다.")),
    }
}

/// 한 계정의 설정과 보낸 기록.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Settings {
    target: Option<Target>,
    /// 중요 숙제의 초기화 몇 분 전에 알릴지. 0이면 알리지 않는다.
    reset_minutes: i32,
    stamina: bool,
    /// 행동력이 가득 차기 몇 분 전에 미리 알릴지. 0이면 가득 찼을 때만 알린다.
    stamina_minutes: i32,
    codes: bool,
    /// 종류마다 이보다 먼저 있던 일은 알리지 않는다. 하나를 켜도 다른 종류가 기다리던 알림은 남는다.
    stamina_since: Option<DateTime>,
    codes_since: Option<DateTime>,
    /// 두 종류가 함께 쓰던 옛 파일의 값. `Settings::renew`가 나누고 다시 적지 않는다.
    #[serde(skip_serializing)]
    since: Option<DateTime>,
    /// 보낸 것과 그때
    sent: Vec<(String, DateTime)>,
    last_sent: Option<DateTime>,
    last_error: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            target: None,
            reset_minutes: 60,
            stamina: true,
            stamina_minutes: 60,
            codes: true,
            stamina_since: None,
            codes_since: None,
            since: None,
            sent: vec![],
            last_sent: None,
            last_error: None,
        }
    }
}

#[derive(Serialize)]
struct TargetView {
    kind: &'static str,
    hint: String,
}

/// 화면에 보이는 설정. 받는 곳의 주소와 토큰은 들어 있지 않다.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    /// 이 서버가 알림을 보내는지 (`DQ_NOTIFY`)
    enabled: bool,
    target: Option<TargetView>,
    reset_minutes: i32,
    stamina: bool,
    stamina_minutes: i32,
    codes: bool,
    last_sent_at: Option<Korean>,
    /// 마지막으로 보내지 못한 까닭. 그 뒤에 보냈으면 null
    last_error: Option<String>,
}

/// 보낼 알림 하나. 보낸 뒤 `keys`를 적어 두면 다시 보내지 않는다.
#[derive(Debug, PartialEq)]
struct Message {
    title: &'static str,
    text: String,
    keys: Vec<String>,
}

impl Settings {
    /// 읽은 파일을 지금의 모양으로 바꾼다.
    fn renew(mut self) -> Self {
        if let Some(since) = self.since.take() {
            self.stamina_since.get_or_insert(since);
            self.codes_since.get_or_insert(since);
        }
        self
    }

    /// 적은 항목만 고친다. 받는 곳을 새로 정하거나 끈 것을 켜면 그때부터의 일만 알린다.
    fn edit(&mut self, body: &Fields, now: DateTime) -> Result<(), Invalid> {
        let minutes = |key: &str, now: i32| match body.number(key, Some(now))? {
            minutes @ 0..=MAX_MINUTES => Ok(minutes),
            _ => invalid("알림 시간은 0분부터 1440분까지 입력하세요."),
        };
        let mut next = Self {
            reset_minutes: minutes("resetMinutes", self.reset_minutes)?,
            stamina: body.flag("stamina", Some(self.stamina))?,
            stamina_minutes: minutes("staminaMinutes", self.stamina_minutes)?,
            codes: body.flag("codes", Some(self.codes))?,
            ..self.clone()
        };
        if let Some(target) = body.object("target", TARGET)? {
            next.target = Some(Target::new(&target)?);
        }
        let moved = next.target != self.target;
        if moved || next.stamina && !self.stamina {
            next.stamina_since = Some(now);
        }
        if moved || next.codes && !self.codes {
            next.codes_since = Some(now);
        }
        if moved {
            (next.last_sent, next.last_error) = (None, None);
        }
        *self = next;
        Ok(())
    }

    fn view(&self, enabled: bool) -> View {
        View {
            enabled,
            target: self.target.as_ref().map(Target::view),
            reset_minutes: self.reset_minutes,
            stamina: self.stamina,
            stamina_minutes: self.stamina_minutes,
            codes: self.codes,
            last_sent_at: self.last_sent.map(Korean),
            last_error: self.last_error.clone(),
        }
    }

    /// 아직 보내지 않은 알림.
    fn due(&self, games: &[Game], templates: &Templates, now: DateTime) -> Vec<Message> {
        let since = |from: Option<DateTime>, ticks: i64| from.unwrap_or(now).max(now.plus(-ticks));
        let is_new = |key: &str| self.sent.iter().all(|(sent, _)| sent != key);
        let mut messages = Vec::new();
        let mut add = |title: &'static str, lines: Vec<(String, Vec<String>)>| {
            if !lines.is_empty() {
                let (lines, keys): (Vec<_>, Vec<_>) = lines.into_iter().unzip();
                messages.push(Message { title, text: alerts::listed(lines), keys: keys.concat() });
            }
        };
        let fresh = |name: &str, found: Vec<Alert>| -> Vec<_> {
            let keyed = found.into_iter().map(|alert| {
                let key = format!("{name}:{}:{}", alert.game.id, alert.at.ticks());
                (alert.line, vec![key])
            });
            keyed.filter(|(_, keys)| is_new(&keys[0])).collect()
        };
        add(alerts::RESET, fresh("reset", alerts::resets(games, self.reset_minutes, now)));
        if self.stamina {
            let since = since(self.stamina_since, LATE);
            for (name, title, what) in [("soon", alerts::SOON, Filling::Soon), ("full", alerts::FULL, Filling::Full)] {
                add(title, fresh(name, alerts::staminas(games, what, self.stamina_minutes, since, now)));
            }
        }
        if self.codes {
            let key = |game: &Game, code: &str| format!("code:{}:{code}", game.id);
            let since = since(self.codes_since, FRESH);
            let found = alerts::codes(games, templates, now, |game, code| {
                code.added_at.is_some_and(|at| at > since && at <= now) && is_new(&key(game, &code.code))
            });
            let line = |(game, codes): (&Game, Vec<_>)| {
                let keys =
                    codes.iter().map(|code: &&dobongque_core::codes::RedeemCode| key(game, &code.code)).collect();
                (alerts::code_line(game, &codes), keys)
            };
            add(alerts::CODES, found.into_iter().map(line).collect());
        }
        messages
    }

    fn record(&mut self, keys: Vec<String>, result: &Sent, now: DateTime) {
        match result {
            Ok(()) => {
                self.sent.retain(|(_, at)| now.since(*at) < KEEP);
                self.sent.extend(keys.into_iter().map(|key| (key, now)));
                (self.last_sent, self.last_error) = (Some(now), None);
            }
            Err(reason) => self.last_error = Some(reason.clone()),
        }
    }
}

/// 보내지 못한 계정을 다시 볼 때까지 쉬는 시간. 1분부터 두 배씩 늘려 한 시간까지 쉰다.
fn rest(failures: u32) -> Duration {
    Duration::from_secs(60 << failures.saturating_sub(1).min(6)).min(Duration::from_secs(60 * 60))
}

pub struct Notifier {
    vault: Arc<Vault>,
    accounts: Arc<Accounts>,
    homes: Arc<Homes>,
    shelf: Arc<Shelf>,
    enabled: bool,
    /// 설정 파일을 고쳐 저장하는 동안 잡는다. 보내는 동안에는 잡지 않는다.
    writer: Mutex<()>,
    /// 연달아 실패한 횟수와 다시 볼 때
    failing: Mutex<HashMap<String, (u32, Instant)>>,
    tested: Mutex<HashMap<String, Instant>>,
    send: Box<dyn Fn(&Post) -> Sent + Send + Sync>,
}

impl Notifier {
    pub fn new(
        vault: Arc<Vault>,
        accounts: Arc<Accounts>,
        homes: Arc<Homes>,
        shelf: Arc<Shelf>,
        enabled: bool,
    ) -> Self {
        // 프록시를 거치면 이름을 여기서 찾지 않아 집 안의 주소를 막을 수 없다.
        let config = outgoing(LIMIT).proxy(None).build();
        let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), Outside::default());
        Self {
            vault,
            accounts,
            homes,
            shelf,
            enabled,
            writer: Mutex::default(),
            failing: Mutex::default(),
            tested: Mutex::default(),
            send: Box::new(move |post| send(&agent, post)),
        }
    }

    pub fn start(self: Arc<Self>) -> Option<Worker> {
        if !self.enabled {
            return None;
        }
        Worker::spawn("notify", EVERY, move |quit| self.check_all(quit))
            .inspect_err(|e| eprintln!("알림을 보낼 수 없습니다. {e}"))
            .ok()
    }

    fn check_all(&self, quit: &Quit) {
        let accounts = match self.accounts.all() {
            Ok(accounts) => accounts,
            Err(e) => return eprintln!("알림을 보낼 계정을 읽지 못했습니다. {e}"),
        };
        for account in accounts.iter() {
            if quit.asked() {
                return;
            }
            if let Err(e) = self.check(account, DateTime::now_in_korea(), quit) {
                eprintln!("한 계정의 알림을 확인하지 못했습니다. {e}");
            }
        }
    }

    fn load(&self, account: &Account) -> Result<Option<Settings>, Broken> {
        Ok(self.vault.load::<Settings>(&account.notify_file())?.map(Settings::renew))
    }

    fn check(&self, account: &Account, now: DateTime, quit: &Quit) -> Result<(), Broken> {
        let resting = lock(&self.failing).get(account.uid()).is_some_and(|(_, until)| Instant::now() < *until);
        if resting {
            return Ok(());
        }
        // 하나를 보내는 데 몇 초가 걸릴 수 있다. 그 사이 연결을 끊거나 받는 곳과 알릴 것을 바꿨으면 다음 것부터
        // 바로 따르도록, 보낼 때마다 설정을 다시 읽고 첫 알림만 보낸다.
        loop {
            // 서버가 꺼지는 중이면 남은 것은 다시 켜졌을 때 보낸다.
            if quit.asked() {
                return Ok(());
            }
            // 숙제 파일은 처음 열 때 만들어진다. 지운 계정의 것을 되살리지 않는다.
            if !self.vault.path(&account.data_file()).exists() {
                return Ok(());
            }
            let Some(settings) = self.load(account)? else { return Ok(()) };
            let Some(target) = &settings.target else { return Ok(()) };
            let games = self.homes.open(account.data_file())?.current();
            let due = settings.due(&games.games, &self.shelf.current(), now);
            let Some(message) = due.into_iter().next() else { return Ok(()) };
            let result = (self.send)(&target.post(message.title, &message.text));
            let same = self.record(account, target, message.keys, &result, now)?;
            // 이전 주소에서 실패한 것이면 새 주소로는 바로 보내 본다.
            if same && result.is_err() {
                return Ok(());
            }
        }
    }

    /// 보낸 결과를 적는다. 보내는 사이 받는 곳을 바꾸거나 지웠으면 적지 않고 false를 돌려준다.
    fn record(
        &self,
        account: &Account,
        target: &Target,
        keys: Vec<String>,
        result: &Sent,
        now: DateTime,
    ) -> Result<bool, Broken> {
        let _alone = lock(&self.writer);
        let Some(old) = self.load(account)?.filter(|old| old.target.as_ref() == Some(target)) else {
            return Ok(false);
        };
        {
            // 설정을 바꾸는 쪽도 `writer`를 잡고 쉬는 시간을 지우므로, 이전 주소의 실패가 새 주소를 쉬게 하지 않는다.
            let mut failing = lock(&self.failing);
            match result {
                Ok(()) => drop(failing.remove(account.uid())),
                Err(_) => {
                    let failures = failing.get(account.uid()).map_or(0, |(failures, _)| *failures) + 1;
                    failing.insert(account.uid().into(), (failures, Instant::now() + rest(failures)));
                }
            }
        }
        let mut next = old.clone();
        next.record(keys, result, now);
        if next != old {
            self.vault.save(&account.notify_file(), &next)?;
        }
        Ok(true)
    }

    pub fn view(&self, account: &Account) -> Result<View, ApiError> {
        Ok(self.load(account)?.unwrap_or_default().view(self.enabled))
    }

    pub fn update(&self, account: &Account, body: &Fields) -> Result<View, ApiError> {
        let _alone = lock(&self.writer);
        let mut settings = self.load(account)?.unwrap_or_default();
        settings.edit(body, DateTime::now_in_korea())?;
        // 요청하는 사이 지워진 계정의 파일을 만들지 않는다.
        if self.accounts.by_stamp(&account.stamp)?.is_none() {
            return Err(ApiError::new(StatusCode::UNAUTHORIZED, "다시 로그인하세요."));
        }
        self.vault.save(&account.notify_file(), &settings)?;
        lock(&self.failing).remove(account.uid());
        Ok(settings.view(self.enabled))
    }

    /// 받는 곳과 보낸 기록을 모두 지운다.
    pub fn forget(&self, account: &Account) -> Result<(), ApiError> {
        let _alone = lock(&self.writer);
        lock(&self.failing).remove(account.uid());
        Ok(self.vault.delete(&account.notify_file())?)
    }

    /// 지금 한 번 보내 본다. 답을 기다리므로 느리다.
    pub fn test(&self, account: &Account) -> Result<(), ApiError> {
        if !self.enabled {
            return Err(ApiError::new(StatusCode::FORBIDDEN, "이 서버는 알림을 보내지 않게 설정되어 있습니다."));
        }
        let target = self.load(account)?.and_then(|settings| settings.target);
        let target = target.ok_or_else(|| ApiError::bad("먼저 알림을 받을 곳을 정하세요."))?;
        {
            let mut tested = lock(&self.tested);
            tested.retain(|_, at| at.elapsed() < TEST_REST);
            if tested.contains_key(account.uid()) {
                return Err(ApiError {
                    retry_after: Some(TEST_REST.as_secs() as u32),
                    ..ApiError::new(StatusCode::TOO_MANY_REQUESTS, "조금 전에 보냈습니다. 10초 뒤에 다시 시도하세요.")
                });
            }
            tested.insert(account.uid().into(), Instant::now());
        }
        let result = (self.send)(&target.post("알림 시험", "이 글이 보이면 숙제 알림을 받을 준비가 끝났어요."));
        self.record(account, &target, vec![], &result, DateTime::now_in_korea())?;
        result.map_err(|reason| ApiError::new(StatusCode::BAD_GATEWAY, reason))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::Secret;
    use dobongque_core::Task;
    use dobongque_core::codes::RedeemCode;
    use dobongque_core::ids::new_id;
    use dobongque_core::json::{Json, to_wire};
    use dobongque_core::stamina::Stamina;
    use dobongque_core::time::MINUTE;
    use std::sync::mpsc::channel;

    const NOW: DateTime = DateTime::day(2026, 12, 24).plus(4 * HOUR + 30 * MINUTE);
    const HOOK: &str = "https://discord.com/api/webhooks/123456789012345678/abcdefghijklmnopqrstuvwxyz_-0123";
    const BOT: &str = "123456789:ABCdefGHIjklMNOpqrSTUvwxYZ_-012345";

    fn fields(text: &str, allowed: &[&str]) -> Result<Fields, Invalid> {
        Fields::new(serde_json::from_str::<Json>(text).unwrap(), allowed)
    }

    fn target(kind: &str, rest: &str) -> Result<Target, Invalid> {
        Target::new(&fields(&format!(r#"{{"kind":"{kind}",{rest}}}"#), TARGET)?)
    }

    fn at(minutes: i64) -> DateTime {
        NOW.plus(minutes * MINUTE)
    }

    #[test]
    fn 받는_곳을_확인하고_가린다() {
        let discord = target("discord", &format!(r#""url":" {HOOK} ""#)).unwrap();
        let telegram = target("telegram", &format!(r#""token":"{BOT}","chat":"-1001234567890""#)).unwrap();
        let ntfy = target("ntfy", r#""url":"https://Ntfy.sh/my-homework-topic""#).unwrap();
        let hints: Vec<_> = [&discord, &telegram, &ntfy].iter().map(|target| target.view().hint).collect();
        assert_eq!(hints, ["디스코드 웹훅 …5678", "텔레그램 대화 …7890", "ntfy.sh 주제 …opic"]);
        let short = target("ntfy", r#""url":"https://ntfy.sh/abc""#).unwrap();
        assert_eq!(short.view().hint, "ntfy.sh 주제 …", "짧은 이름은 모두 가린다");

        let post = discord.post("제목", "@everyone 내용");
        assert_eq!((post.url.as_str(), &post.body["allowed_mentions"]["parse"]), (HOOK, &serde_json::json!([])));
        assert_eq!(post.body["content"], "**제목**\n@everyone 내용");
        let post = telegram.post("제목", "내용");
        assert_eq!(post.url, format!("https://api.telegram.org/bot{BOT}/sendMessage"));
        assert_eq!((&post.body["chat_id"], &post.body["text"]), (&"-1001234567890".into(), &"제목\n내용".into()));
        let post = ntfy.post("제목", &"가".repeat(5000));
        assert_eq!((post.url.as_str(), &post.body["topic"]), ("https://ntfy.sh/", &"my-homework-topic".into()));
        assert_eq!(post.body["message"].as_str().unwrap().chars().count(), MAX_TEXT);
        let port = target("ntfy", r#""url":"https://push.example.com:8443/a""#).unwrap();
        assert_eq!(port.post("", "").url, "https://push.example.com:8443/");
        assert!(target("telegram", &format!(r#""token":"{BOT}","chat":"@my_channel""#)).is_ok());

        let http = HOOK.replace("https", "http");
        let other = HOOK.replace("discord.com", "discord.com.example.com");
        let user = HOOK.replace("discord.com", "discord.com@example.com");
        for url in
            [&http, &other, &user, "https://discord.com/api/webhooks/123456789012345678", &format!("{HOOK}/slack")]
        {
            assert!(target("discord", &format!(r#""url":"{url}""#)).is_err(), "{url}");
        }
        for url in [
            "http://ntfy.sh/a",
            "https://ntfy.sh/",
            "https://ntfy.sh",
            "https://ntfy.sh/a/b",
            "https://ntfy.sh/a?b=c",
            "https://localhost/a",
            "https://nas.local/a",
            "https://127.0.0.1/a",
            "https://192.168.1.100/a",
            "https://[::1]/a",
            "https://[fd00::1]/a",
            "https://169.254.169.254/a",
            "https://0.0.0.0/a",
            "https://user@ntfy.sh/a",
        ] {
            assert!(target("ntfy", &format!(r#""url":"{url}""#)).is_err(), "{url}");
        }
        for (token, chat) in [("1:short", "1"), (BOT, ""), (BOT, "내 방"), (BOT, "@a"), (&format!("{BOT}/x"), "1")] {
            assert!(target("telegram", &format!(r#""token":"{token}","chat":"{chat}""#)).is_err(), "{token} {chat}");
        }
        assert!(target("slack", r#""url":"https://a.b/c""#).is_err() && target("ntfy", r#""host":"a""#).is_err());
    }

    #[test]
    fn 집_안의_주소로는_보내지_않는다() {
        for ip in ["8.8.8.8", "1.1.1.1", "203.0.114.1", "2606:4700::1111", "2001:4860:4860::8888", "::ffff:8.8.8.8"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "0.0.0.0",
            "10.0.0.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.169.254",
            "172.17.0.1",
            "192.0.0.1",
            "192.168.0.1",
            "198.18.0.1",
            "203.0.113.1",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "::ffff:127.0.0.1",
            "64:ff9b::7f00:1",
            "2001::1",
            "2001:db8::1",
            "2002:7f00:1::",
            "fd00::1",
            "fe80::1",
            "ff02::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        // 이름이 이 PC를 가리키면 접속하지 않는다. 실제 검사는 이름을 찾은 다음에 한다.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let config = outgoing(LIMIT).https_only(false).proxy(None).build();
        let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), Outside::default());
        let port = listener.local_addr().unwrap().port();
        for host in ["127.0.0.1", "localhost"] {
            let post = Post { url: format!("http://{host}:{port}/secret"), body: serde_json::json!({}) };
            let reason = send(&agent, &post).unwrap_err();
            assert!(reason.contains("찾을 수 없습니다") && !reason.contains("secret"), "{reason}");
        }
        assert!(listener.accept().is_err(), "집 안의 주소에 접속했다");
    }

    /// 세 가지 알림이 모두 있는 게임과 템플릿.
    fn sample(now: DateTime) -> (Vec<Game>, Templates) {
        let game = Game {
            id: "g".into(),
            name: "달빛 항구".into(),
            preset_id: Some("harbor".into()),
            reset_time: "05:00".into(),
            stamina: Some(Stamina { count: 220, max: 240, seconds: 360, at: now }),
            tasks: vec![Task { id: "t".into(), name: "일일".into(), ..Task::default() }],
            ..Game::default()
        };
        let mut templates = Templates::built_in().clone();
        let code = |text: &str, added: i64| RedeemCode {
            code: text.into(),
            rewards: String::new(),
            verified: true,
            added_at: Some(now.plus(added * MINUTE)),
            expires_at: None,
            url: None,
            source: None,
        };
        let codes = vec![code("NEW1", 5), code("NEW2", 5), code("OLD", -5)];
        templates.games.iter_mut().find(|preset| preset.id == "harbor").unwrap().codes = codes;
        (vec![game], templates)
    }

    #[test]
    fn 켠_뒤의_일을_한_번씩_알린다() {
        let (mut games, templates) = sample(NOW);
        let since = |at| Settings { stamina_since: Some(at), codes_since: Some(at), ..Settings::default() };
        let mut settings = Settings { reset_minutes: 20, ..since(NOW) };
        let told = |settings: &mut Settings, games: &[Game], minutes: i64| -> Vec<String> {
            let messages = settings.due(games, &templates, at(minutes));
            let texts = messages.iter().map(|m| format!("{} / {}", m.title, m.text)).collect();
            messages.into_iter().for_each(|m| settings.record(m.keys, &Ok(()), at(minutes)));
            texts
        };
        assert!(told(&mut settings, &games, 0).is_empty());
        let codes = "새 리딤코드가 나왔어요 / 달빛 항구: NEW1 외 1개";
        assert_eq!(told(&mut settings, &games, 6), [codes], "켜기 전부터 있던 코드는 알리지 않는다");
        let reset = "숙제 초기화가 얼마 안 남았어요 / 달빛 항구: 1개 남음 (20분 뒤 초기화)";
        assert_eq!(told(&mut settings, &games, 10), [reset]);
        assert!(told(&mut settings, &games, 11).is_empty() && told(&mut settings, &games, 20).is_empty());
        let soon = "행동력이 곧 가득 차요 / 달빛 항구: 항해력 230/240 · 1시간 뒤 가득";
        assert_eq!(told(&mut settings, &games, 60), [soon]);
        assert!(told(&mut settings, &games, 90).is_empty());
        // 보내지 못한 채 시간이 지났으면 늦게라도 한 번 알리고, 너무 늦은 것은 버린다.
        let full = "행동력이 가득 찼어요 / 달빛 항구: 항해력 240/240";
        let (mut late, mut never) = (settings.clone(), settings.clone());
        assert_eq!(told(&mut settings, &games, 120), [full]);
        assert_eq!(told(&mut late, &games, 400), [full]);
        assert!(told(&mut never, &games, 120 + 6 * 60).is_empty());

        let mut again = Settings { reset_minutes: 20, ..since(NOW) };
        games[0].muted = true;
        assert!([6, 10, 60, 120].iter().all(|minutes| told(&mut again, &games, *minutes).is_empty()));
        games[0].muted = false;
        let mut off = Settings { reset_minutes: 0, stamina: false, codes: false, ..again };
        assert!([6, 10, 60, 120].iter().all(|minutes| told(&mut off, &games, *minutes).is_empty()));
    }

    #[test]
    fn 적은_항목만_고친다() {
        let mut settings = Settings::default();
        let mut edit = |text: &str, minutes: i64| {
            let result = fields(text, SETTINGS).and_then(|body| settings.edit(&body, at(minutes)));
            result.map(|()| ((settings.stamina_since, settings.codes_since), settings.reset_minutes))
        };
        let both = |minutes| (Some(at(minutes)), Some(at(minutes)));
        assert_eq!(edit(r#"{"resetMinutes":30}"#, 0).unwrap(), ((None, None), 30));
        let hook = format!(r#"{{"target":{{"kind":"discord","url":"{HOOK}"}}}}"#);
        assert_eq!(edit(&hook, 1).unwrap(), (both(1), 30));
        assert_eq!(edit(&hook, 2).unwrap(), (both(1), 30), "같은 곳이면 이어서 센다");
        assert_eq!(edit(r#"{"codes":false}"#, 3).unwrap().0, both(1));
        // 꺼 둔 동안의 것은 알리지 않고, 다른 종류의 기준은 그대로 둔다.
        assert_eq!(edit(r#"{"codes":true}"#, 4).unwrap().0, (Some(at(1)), Some(at(4))));
        assert_eq!(edit(r#"{"codes":true}"#, 5).unwrap().0, (Some(at(1)), Some(at(4))), "이미 켜져 있었다");
        assert_eq!(edit(r#"{"stamina":false}"#, 6).unwrap().0, (Some(at(1)), Some(at(4))));
        assert_eq!(edit(r#"{"stamina":true}"#, 7).unwrap().0, (Some(at(7)), Some(at(4))));
        let other = r#"{"target":{"kind":"ntfy","url":"https://ntfy.sh/other-topic"}}"#;
        assert_eq!(edit(other, 8).unwrap().0, both(8), "받는 곳이 바뀌면 둘 다 새로 센다");
        assert_eq!(edit(&hook, 9).unwrap().0, both(9));
        for bad in [
            r#"{"resetMinutes":-1}"#,
            r#"{"staminaMinutes":1441}"#,
            r#"{"stamina":"on"}"#,
            r#"{"target":null}"#,
            r#"{"url":"x"}"#,
        ] {
            assert!(edit(bad, 5).is_err(), "{bad}");
        }
        let text = to_wire(&settings.view(true));
        assert!(
            text.contains("디스코드 웹훅 …5678") && !text.contains("abcdef") && !text.contains("discord.com"),
            "{text}"
        );
    }

    #[test]
    fn 한_종류를_켜도_다른_종류의_밀린_알림은_남는다() {
        let (games, templates) = sample(NOW);
        let titles = |settings: &Settings, minutes: i64| -> Vec<_> {
            settings.due(&games, &templates, at(minutes)).iter().map(|message| message.title).collect()
        };
        // 옛 파일의 기준 시각은 두 종류가 함께 이어받고, 다시 적으면 사라진다.
        let old = |rest: &str| -> Settings {
            let text = format!(r#"{{"since":{},"resetMinutes":0{rest}}}"#, serde_json::to_string(&NOW).unwrap());
            serde_json::from_str::<Settings>(&text).unwrap().renew()
        };
        let read = old("");
        assert_eq!((read.stamina_since, read.codes_since, read.since), (Some(NOW), Some(NOW), None));
        let written = serde_json::to_string(&read).unwrap();
        assert!(written.contains("staminaSince") && !written.contains("\"since\""), "{written}");
        assert!(serde_json::from_str::<Settings>(&written).unwrap().renew() == read);
        assert_eq!(titles(&read, 121), [alerts::FULL, alerts::CODES]);

        // 행동력은 120분에 가득 차고 코드는 5분에 나왔다. 121분에 하나를 켜도 다른 하나는 그대로 알린다.
        for (off, on, left) in [
            (r#","codes":false"#, r#"{"codes":true}"#, alerts::FULL),
            (r#","stamina":false"#, r#"{"stamina":true}"#, alerts::CODES),
        ] {
            let mut settings = old(off);
            assert_eq!(titles(&settings, 121), [left]);
            settings.edit(&fields(on, SETTINGS).unwrap(), at(121)).unwrap();
            assert_eq!(titles(&settings, 121), [left], "{on}");
        }
        let mut moved = old("");
        let other = r#"{"target":{"kind":"ntfy","url":"https://ntfy.sh/other-topic"}}"#;
        moved.edit(&fields(other, SETTINGS).unwrap(), at(121)).unwrap();
        assert!(titles(&moved, 121).is_empty());
    }

    #[test]
    fn 초기화_시각마다_한_번씩_알린다() {
        let task = |id: &str, time: &str| Task {
            id: id.into(),
            name: id.into(),
            reset_time_override: Some(time.into()),
            ..Task::default()
        };
        let tasks = vec![task("a", "05:00"), task("b", "05:10"), task("c", "05:10")];
        let game = Game { id: "g".into(), name: "게임".into(), tasks, ..Game::default() };
        let mut settings = Settings::default();
        let mut told = Vec::new();
        for minute in 0..70 {
            let now = at(minute - 30);
            for message in settings.due(std::slice::from_ref(&game), Templates::built_in(), now) {
                told.push((minute, message.text));
                settings.record(message.keys, &Ok(()), now);
            }
        }
        let expected = [(0, "게임: 1개 남음 (1시간 0분 뒤 초기화)"), (10, "게임: 2개 남음 (1시간 0분 뒤 초기화)")];
        assert_eq!(told, expected.map(|(minute, text)| (minute, text.to_owned())));
    }

    /// 전송하는 도중에 할 일. 시험이 하나 넣어 두면 다음 전송이 답하기 전에 한 번 한다.
    type Meanwhile = Arc<Mutex<Option<Box<dyn FnOnce(&Notifier, &Account) + Send>>>>;

    #[test]
    fn 보내는_사이_끊거나_바꾼_설정을_바로_따른다() {
        const OLD: &str = r#"{"target":{"kind":"ntfy","url":"https://ntfy.sh/old-topic"},"resetMinutes":1440}"#;
        const NEW: &str = r#"{"target":{"kind":"ntfy","url":"https://ntfy.sh/new-topic"}}"#;
        let folder = std::env::temp_dir().join(format!("dobongque-notify-{}", new_id()));
        let vault = Arc::new(Vault::open(folder.clone(), Some(&(new_id() + &new_id()))).unwrap());
        let accounts = Arc::new(Accounts::open(vault.clone()).unwrap());
        let shelf = Arc::new(Shelf::open(vault.clone()).unwrap());
        let homes = Arc::new(Homes::new(vault.clone(), shelf.clone()));
        // 행동력과 초기화 알림이 함께 밀린 계정에서, 첫 알림을 보내는 사이 `change`를 하고 어디로 무엇을 보냈는지 본다.
        let run = |name: &str, answers: Vec<Sent>, change: fn(&Notifier, &Account)| {
            let me = accounts.add(name, Secret::new("시험용 비밀번호"), |_| Ok(())).unwrap();
            let (now, meanwhile) = (DateTime::now_in_korea(), Meanwhile::default());
            let home = homes.open(me.data_file()).unwrap();
            home.write(None, |db, _| {
                db.games = sample(now).0;
                Ok(())
            })
            .unwrap();
            let (sent, posts) = channel();
            let answers = Mutex::new(answers.into_iter());
            let notifier = Arc::new_cyclic(|weak: &std::sync::Weak<Notifier>| {
                let (weak, meanwhile, me) = (weak.clone(), meanwhile.clone(), me.clone());
                let send = move |post: &Post| {
                    let text = |key: &str| post.body[key].as_str().unwrap().to_owned();
                    sent.send((text("topic"), text("title"))).unwrap();
                    if let Some(change) = lock(&meanwhile).take() {
                        change(&weak.upgrade().unwrap(), &me);
                    }
                    lock(&answers).next().unwrap_or(Ok(()))
                };
                let real = Notifier::new(vault.clone(), accounts.clone(), homes.clone(), shelf.clone(), true);
                Notifier { send: Box::new(send), ..real }
            });
            let (_running, quit) = Quit::pair();
            notifier.update(&me, &fields(OLD, SETTINGS).unwrap()).unwrap();
            *lock(&meanwhile) = Some(Box::new(change));
            notifier.check(&me, now.plus(61 * MINUTE), &quit).unwrap();
            let first: Vec<_> = posts.try_iter().collect();
            notifier.check(&me, now.plus(61 * MINUTE), &quit).unwrap();
            let more = posts.try_iter().count();
            let resting = lock(&notifier.failing).contains_key(me.uid());
            (first, more, resting, notifier.load(&me).unwrap())
        };
        let to = |topic: &str, title: &str| (topic.to_owned(), title.to_owned());
        let failed: Sent = Err("받는 곳이 503로 답했습니다.".into());

        let (sent, more, ..) = run("same", vec![], |_, _| ());
        assert_eq!((sent, more), (vec![to("old-topic", alerts::RESET), to("old-topic", alerts::SOON)], 0));

        for answer in [Ok(()), failed.clone()] {
            let name = if answer.is_ok() { "gone" } else { "gone-failed" };
            let (sent, more, resting, saved) = run(name, vec![answer], |notifier, me| notifier.forget(me).unwrap());
            assert_eq!((sent, more, resting), (vec![to("old-topic", alerts::RESET)], 0, false), "끊은 곳에 더 보냈다");
            assert!(saved.is_none());
        }

        let quiet = |notifier: &Notifier, me: &Account| {
            notifier.update(me, &fields(r#"{"stamina":false}"#, SETTINGS).unwrap()).unwrap();
        };
        let (sent, more, ..) = run("quiet", vec![], quiet);
        assert_eq!((sent, more), (vec![to("old-topic", alerts::RESET)], 0), "끈 알림을 보냈다");

        // 주소를 바꾸면 그 뒤의 것은 새 주소로만 간다. 이전 주소의 실패로 새 주소가 쉬지도 않는다.
        for answer in [Ok(()), failed] {
            let name = if answer.is_ok() { "moved" } else { "moved-failed" };
            let (sent, more, resting, saved) = run(name, vec![answer], |notifier, me| {
                notifier.update(me, &fields(NEW, SETTINGS).unwrap()).unwrap();
            });
            assert_eq!(sent[0], to("old-topic", alerts::RESET));
            assert_eq!(sent[1], to("new-topic", alerts::RESET), "이전 주소에 보낸 것은 새 주소에 보낸 것이 아니다");
            assert!(sent[1..].iter().all(|(topic, _)| topic == "new-topic") && more == 0 && !resting);
            let saved = saved.unwrap();
            assert!(saved.last_error.is_none() && saved.last_sent.is_some());
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn 서버가_꺼지면_남은_알림은_다시_켜졌을_때_보낸다() {
        let folder = std::env::temp_dir().join(format!("dobongque-notify-{}", new_id()));
        let vault = Arc::new(Vault::open(folder.clone(), Some(&(new_id() + &new_id()))).unwrap());
        let accounts = Arc::new(Accounts::open(vault.clone()).unwrap());
        let me = accounts.add("me", Secret::new("시험용 비밀번호"), |_| Ok(())).unwrap();
        let shelf = Arc::new(Shelf::open(vault.clone()).unwrap());
        let homes = Arc::new(Homes::new(vault.clone(), shelf.clone()));
        let now = DateTime::now_in_korea();
        homes
            .open(me.data_file())
            .unwrap()
            .write(None, |db, _| {
                db.games = sample(now).0;
                Ok(())
            })
            .unwrap();

        // 첫 알림을 보내는 도중에 서버를 끈다.
        let (stop, quit) = Quit::pair();
        let (stop, (sent, posts)) = (Mutex::new(Some(stop)), channel());
        let send = move |post: &Post| {
            sent.send(post.body["title"].as_str().unwrap().to_owned()).unwrap();
            drop(lock(&stop).take());
            Ok(())
        };
        let real = Notifier::new(vault.clone(), accounts.clone(), homes.clone(), shelf.clone(), true);
        let notifier = Notifier { send: Box::new(send), ..real };
        let body = r#"{"target":{"kind":"ntfy","url":"https://ntfy.sh/topic-name"},"resetMinutes":1440}"#;
        notifier.update(&me, &fields(body, SETTINGS).unwrap()).unwrap();
        let later = now.plus(61 * MINUTE);
        notifier.check(&me, later, &quit).unwrap();
        assert_eq!(posts.try_iter().collect::<Vec<_>>(), [alerts::RESET], "꺼지는 중에 더 보냈다");
        let saved = notifier.load(&me).unwrap().unwrap();
        assert!(saved.last_sent.is_some() && !saved.sent.is_empty(), "보낸 것은 적어 둔다");
        notifier.check(&me, later, &quit).unwrap();
        assert!(posts.try_recv().is_err());

        let (_running, quit) = Quit::pair();
        notifier.check(&me, later, &quit).unwrap();
        assert_eq!(posts.try_iter().collect::<Vec<_>>(), [alerts::SOON], "보낸 것은 빼고 남은 것만 보낸다");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn 계정마다_보내고_실패하면_쉬었다_보낸다() {
        let folder = std::env::temp_dir().join(format!("dobongque-notify-{}", new_id()));
        let vault = Arc::new(Vault::open(folder.clone(), Some(&(new_id() + &new_id()))).unwrap());
        let accounts = Arc::new(Accounts::open(vault.clone()).unwrap());
        let me = accounts.add("me", Secret::new("시험용 비밀번호"), |_| Ok(())).unwrap();
        let shelf = Arc::new(Shelf::open(vault.clone()).unwrap());
        let homes = Arc::new(Homes::new(vault.clone(), shelf.clone()));
        let (sent, posts) = channel();
        let answer = Arc::new(Mutex::new(Ok(())));
        let reply = answer.clone();
        let send = move |post: &Post| {
            sent.send(post.body["message"].as_str().unwrap().to_owned()).unwrap();
            lock(&reply).clone()
        };
        let make = |enabled| Notifier::new(vault.clone(), accounts.clone(), homes.clone(), shelf.clone(), enabled);
        let notifier = Notifier { send: Box::new(send), ..make(true) };
        let (_running, quit) = Quit::pair();
        let now = DateTime::now_in_korea();
        notifier.check(&me, now, &quit).unwrap();
        assert!(!vault.path(&me.data_file()).exists(), "숙제가 없는 계정의 파일을 만들었다");

        let home = homes.open(me.data_file()).unwrap();
        home.write(None, |db, _| {
            db.games = sample(now).0;
            Ok(())
        })
        .unwrap();
        assert!(notifier.test(&me).unwrap_err().message.contains("받을 곳"));
        let body = r#"{"target":{"kind":"ntfy","url":"https://ntfy.sh/topic-name"},"resetMinutes":0}"#;
        notifier.update(&me, &fields(body, SETTINGS).unwrap()).unwrap();
        let later = |minutes: i64| DateTime::now_in_korea().plus(minutes * MINUTE);
        notifier.check(&me, now, &quit).unwrap();
        assert!(posts.try_recv().is_err());

        *lock(&answer) = Err("받는 곳이 503로 답했습니다.".to_owned());
        notifier.check(&me, later(61), &quit).unwrap();
        assert!(posts.try_recv().unwrap().contains("항해력"));
        assert!(notifier.load(&me).unwrap().unwrap().last_error.unwrap().contains("503"));
        *lock(&answer) = Ok(());
        notifier.check(&me, later(61), &quit).unwrap();
        assert!(posts.try_recv().is_err(), "실패한 뒤에는 쉰다");
        lock(&notifier.failing).clear();
        notifier.check(&me, later(61), &quit).unwrap();
        notifier.check(&me, later(62), &quit).unwrap();
        assert_eq!(posts.try_iter().count(), 1, "다시 보내고, 보낸 것은 또 보내지 않는다");
        let saved = notifier.load(&me).unwrap().unwrap();
        assert!(saved.last_error.is_none() && saved.last_sent.is_some() && saved.sent.len() == 1);

        notifier.test(&me).unwrap();
        assert_eq!(notifier.test(&me).unwrap_err().status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(posts.try_iter().count(), 1);
        assert_eq!(make(false).test(&me).unwrap_err().status, StatusCode::FORBIDDEN);
        assert!(Arc::new(make(false)).start().is_none());

        // 받는 곳을 지우거나 계정을 지우면 파일도 사라지고, 보내던 것이 되살리지 않는다.
        let target = saved.target.unwrap();
        notifier.forget(&me).unwrap();
        notifier.record(&me, &target, vec!["x".into()], &Ok(()), now).unwrap();
        assert!(!vault.path(&me.notify_file()).exists());
        notifier.update(&me, &fields(body, SETTINGS).unwrap()).unwrap();
        accounts.remove("me").unwrap();
        assert!(!vault.path(&me.notify_file()).exists());
        assert!(notifier.update(&me, &fields(body, SETTINGS).unwrap()).is_err());
        assert!(!vault.path(&me.notify_file()).exists());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn 실패할수록_오래_쉰다() {
        let minutes: Vec<_> = (1..=9).map(|failures| rest(failures).as_secs() / 60).collect();
        assert_eq!(minutes, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
    }
}
