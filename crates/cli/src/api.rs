//! 위젯의 로그인으로 서버 API를 부른다. 토큰은 여기서만 읽고 어디에도 적지 않는다.

use crate::arguments::Arguments;
use dobongque_core::address::Address;
use dobongque_core::client::{SyncClient, SyncSettings};
use dobongque_core::json::Json;
use dobongque_core::store::{StoreError, decode};
use serde_json::{Value, json};
use std::error::Error;
use std::path::Path;

/// 이 도구로 부르면 위젯의 로그인이 끊기거나 비밀번호가 기록에 남거나 숙제가 지워질 수 있는 주소.
const CLOSED: [&str; 4] = ["login", "logout", "password", "sync"];

/// 응답의 JSON과, 서버의 것을 바꿨는지.
pub fn call(a: &mut Arguments, data_file: &Path) -> Result<(String, bool), Box<dyn Error>> {
    let path = a.require("--path")?;
    let method = a.take("--method").map_or("GET".into(), |method| method.to_ascii_uppercase());
    let file = a.take("--file");
    a.finish()?;
    if !matches!(method.as_str(), "GET" | "POST" | "PATCH" | "DELETE") {
        return Err("'--method' 값은 GET, POST, PATCH, DELETE 중에서 선택하세요.".into());
    }
    let mut parts = path.split('?').next().unwrap_or_default().split('/');
    let is_api = parts.next() == Some("") && parts.next() == Some("api");
    // 서버는 `%73ync`를 sync로 읽는다. 첫 이름은 있는 그대로만 받고, 위로 올라가는 조각은 어디서도 받지 않는다.
    let name = parts.next();
    let is_plain = name.is_none_or(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase()));
    let climbs = parts.any(|part| matches!(part.to_ascii_lowercase().replace("%2e", ".").as_str(), "." | ".."));
    let is_clean = path.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'#' | b'\\'));
    if !is_api || !is_plain || climbs || !is_clean {
        return Err("'--path'에는 /api로 시작하는 주소를 적으세요. 목록은 'dq api --path /api'로 봅니다.".into());
    }
    if name.is_some_and(|name| CLOSED.contains(&name)) {
        return Err("로그인, 비밀번호, 동기화 주소는 이 명령으로 부를 수 없습니다.".into());
    }
    let body = match file {
        Some(_) if method == "GET" => return Err("GET에는 '--file'을 쓸 수 없습니다.".into()),
        Some(file) => {
            let bytes = std::fs::read(file).map_err(StoreError::Io)?;
            let text = decode(&bytes)?.into_owned();
            Json::parse(&text).map_err(|_| "보낼 파일의 JSON 형식을 확인하세요.")?;
            Some(text)
        }
        None => None,
    };
    let changes = method != "GET";
    if a.dry_run && changes {
        let mut body: Option<Value> = body.as_deref().map(serde_json::from_str).transpose()?;
        if let Some(body) = &mut body {
            hide_secrets(body, name == Some("notifications"));
        }
        let shown_path = hide_query(&path, name == Some("notifications"));
        return Ok((crate::text(json!({ "method": method, "path": shown_path, "body": body })), false));
    }

    let settings = SyncSettings::load(data_file)?;
    let given = |value: Option<String>| value.filter(|value| !value.trim().is_empty());
    let Some((url, token)) = given(settings.server_url).zip(given(settings.token)) else {
        return Err("위젯이 서버에 로그인되어 있지 않습니다. 트레이 메뉴의 '서버 연결…'에서 먼저 로그인하세요.".into());
    };
    let (status, reply) = SyncClient::new(&url, &token)?.call(&method, &path, body.as_deref())?;
    let reply = String::from_utf8(reply).ok().filter(|reply| reply.is_empty() || Json::parse(reply).is_ok());
    match (status, reply) {
        (200..=299, Some(reply)) if reply.is_empty() => Ok(("null".into(), changes)),
        (200..=299, Some(reply)) => Ok((crate::escaped(reply), changes)),
        (_, reply) => {
            let reply: Option<Value> = reply.and_then(|reply| serde_json::from_str(&reply).ok());
            let error = reply.as_ref().and_then(|reply| reply["error"].as_str());
            Err(error
                .map_or_else(|| format!("서버가 알 수 없는 응답을 보냈습니다. 상태 코드는 {status}입니다."), Into::into)
                .into())
        }
    }
}

const HIDDEN: &str = "***";

/// 주소의 쿼리에 실수로 적은 토큰이나 비밀 값이 미리보기에 남지 않게 가린다.
fn hide_query(path: &str, is_notification: bool) -> String {
    let Some((base, query)) = path.split_once('?') else { return path.to_owned() };
    let parts: Vec<String> = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((key, value)) => {
                let low = key.to_ascii_lowercase();
                let secret = is_notification
                    || ["token", "password", "secret", "webhook", "key", "url"].iter().any(|s| low.contains(s));
                if secret { format!("{key}={HIDDEN}") } else { format!("{key}={value}") }
            }
            None => pair.to_owned(),
        })
        .collect();
    format!("{base}?{}", parts.join("&"))
}

/// 미리보기에 비밀 값이 남지 않게 가린다. 미리보기는 터미널과 에이전트의 기록에 남는다.
/// 알림 설정의 본문이면 잘못 적은 자리에 든 주소와 토큰도 보이지 않도록 아는 항목만 그대로 둔다.
fn hide_secrets(body: &mut Value, is_notification: bool) {
    match body {
        Value::Object(fields) => {
            for (key, value) in fields {
                let is = |name: &str| key.eq_ignore_ascii_case(name);
                if is("target") && !value.is_number() {
                    hide_target(value);
                } else if is("token") || is("password") {
                    hide(value);
                } else if is_notification {
                    let known = ["resetMinutes", "stamina", "staminaMinutes", "codes"].contains(&key.as_str());
                    if !known || !(value.is_number() || value.is_boolean()) {
                        hide(value);
                    }
                } else {
                    hide_secrets(value, false);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| hide_secrets(item, is_notification)),
        _ if is_notification => hide(body),
        _ => {}
    }
}

/// 지운다는 뜻의 null은 비밀이 아니다.
fn hide(value: &mut Value) {
    if !value.is_null() {
        *value = HIDDEN.into();
    }
}

/// 알림을 받는 곳에서 어디인지 알아볼 만큼만 남긴다. 서버의 `TargetView`처럼 이것만으로는 글을 쓸 수 없다.
fn hide_target(target: &mut Value) {
    let Value::Object(fields) = target else { return hide(target) };
    let kind = fields.get("kind").and_then(Value::as_str).unwrap_or_default().trim().to_owned();
    for (key, value) in fields {
        let shown = match (key.as_str(), value.as_str()) {
            ("kind", Some(_)) if matches!(kind.as_str(), "discord" | "telegram" | "ntfy") => Some(kind.clone()),
            ("url", Some(url)) => hide_url(&kind, url),
            ("chat", Some(chat)) => hide_chat(chat),
            _ => None,
        };
        match shown {
            Some(shown) => *value = shown.into(),
            None => hide(value),
        }
    }
}

/// 디스코드는 웹훅의 ID까지, ntfy는 서버까지만 보인다. 모양이 다르면 어디에 비밀이 있는지 모르므로 모두 가린다.
fn hide_url(kind: &str, url: &str) -> Option<String> {
    let address = Address::link(url).filter(|address| address.https)?;
    let host = address.host.to_ascii_lowercase();
    if matches!(host.as_str(), "discord.com" | "discordapp.com" | "ptb.discord.com" | "canary.discord.com") {
        let mut parts = address.path.split('/');
        let is_webhook = [parts.next(), parts.next(), parts.next()] == [Some(""), Some("api"), Some("webhooks")];
        let is_id = |id: &&str| (10..=30).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit());
        let id = parts.next().filter(is_id).filter(|_| is_webhook)?;
        return Some(format!("https://{host}/api/webhooks/{id}/…"));
    }
    // 주제 이름만 적은 것을 서버로 잘못 읽어 보이지 않게 한다.
    (kind == "ntfy" && host.contains('.')).then(|| format!("https://{host}/…"))
}

/// 대화 ID와 채널 이름의 끝 네 글자. 앞의 네 글자는 늘 가린다. 토큰을 잘못 적었을 수 있으면 모두 가린다.
fn hide_chat(chat: &str) -> Option<String> {
    let chat = chat.trim();
    let name = chat.strip_prefix(['@', '-']).unwrap_or(chat);
    let is_plain = name.len() <= 32 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    is_plain.then(|| format!("…{}", &chat[chat.len().saturating_sub(4).max(chat.len().min(4))..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dobongque_core::ids::new_id;

    const KEY: &str = "SeCrEt-0123456789_abcdefghij";

    /// 본문을 파일로 적어 실제 명령처럼 미리 본다.
    #[track_caller]
    fn preview(path: &str, body: &Value) -> Value {
        let file = std::env::temp_dir().join(format!("dobongque-cli-{}.json", new_id()));
        std::fs::write(&file, body.to_string()).unwrap();
        let args = ["--dry-run", "api", "--method", "PATCH", "--path", path, "--file", file.to_str().unwrap()];
        let mut a = Arguments::read(args.map(String::from).to_vec()).unwrap();
        let result = call(&mut a, Path::new("없는 파일.json"));
        std::fs::remove_file(&file).unwrap();
        let (text, saved) = result.unwrap();
        assert!(!saved && !text.contains(KEY), "{text}");
        serde_json::from_str::<Value>(&text).unwrap()["body"].clone()
    }

    #[track_caller]
    fn target(target: Value) -> Value {
        preview("/api/notifications", &json!({ "target": target }))["target"].clone()
    }

    #[test]
    fn 미리보기는_알림을_받는_곳의_비밀을_가린다() {
        let hook = format!("https://discord.com/api/webhooks/123456789012345678/{KEY}");
        let shown = "https://discord.com/api/webhooks/123456789012345678/…";
        assert_eq!(target(json!({ "kind": "discord", "url": hook })), json!({ "kind": "discord", "url": shown }));
        // 종류를 빠뜨리거나 뒤에 더 붙여도 같다.
        assert_eq!(target(json!({ "url": format!("{hook}/slack?wait={KEY}") })), json!({ "url": shown }));

        let telegram =
            target(json!({ "kind": "telegram", "token": format!("123456:{KEY}"), "chat": "-1001234567890" }));
        assert_eq!(telegram, json!({ "kind": "telegram", "token": "***", "chat": "…7890" }));
        let channel = target(json!({ "kind": "telegram", "token": KEY, "chat": "@abcd" }));
        assert_eq!(channel, json!({ "kind": "telegram", "token": "***", "chat": "…d" }));

        let ntfy = target(json!({ "kind": "ntfy", "url": format!("https://ntfy.sh/{KEY}") }));
        assert_eq!(ntfy, json!({ "kind": "ntfy", "url": "https://ntfy.sh/…" }));
    }

    #[test]
    fn 모르는_모양의_비밀도_가린다() {
        for url in [
            KEY.to_owned(),
            format!("https://{KEY}"),
            format!("http://ntfy.sh/{KEY}"),
            format!("https://{KEY}:x@ntfy.sh/a"),
            format!("https://discord.com/api/webhooks/{KEY}/123456789012345678"),
            format!("https://discord.com/{KEY}"),
        ] {
            for kind in ["discord", "telegram", "ntfy"] {
                assert_eq!(target(json!({ "kind": kind, "url": url }))["url"], "***", "{kind} {url}");
            }
        }
        assert_eq!(target(json!({ "kind": "discord", "url": format!("https://example.com/{KEY}") }))["url"], "***");
        let odd = json!({ "kind": KEY, "Token": KEY, "url": { "a": KEY }, "chat": format!("1:{KEY}"), "x": [KEY] });
        // 보일 때는 항목의 첫 글자가 소문자가 된다.
        let hidden = json!({ "kind": "***", "token": "***", "url": "***", "chat": "***", "x": "***" });
        assert_eq!(target(odd), hidden);
        assert_eq!(target(json!(KEY)), "***");

        // `target`을 빠뜨리고 바로 적은 것
        let flat = json!({ "kind": "telegram", "token": KEY, "url": KEY, "codes": KEY, "resetMinutes": 60 });
        let hidden = json!({ "kind": "***", "token": "***", "url": "***", "codes": "***", "resetMinutes": 60 });
        assert_eq!(preview("/api/notifications", &flat), hidden);
        assert_eq!(preview("/api/notifications", &json!([KEY])), json!(["***"]));
        // 다른 주소로 잘못 보내는 본문도 가린다.
        let nested = json!([{ "Target": { "token": KEY } }, { "password": KEY }]);
        assert_eq!(preview("/api/games", &nested), json!([{ "target": { "token": "***" } }, { "password": "***" }]));
    }

    #[test]
    fn 비밀이_아닌_것은_그대로_보인다() {
        let task = json!({ "name": "주간 보스", "target": 3, "sourceUrl": "https://example.com/a", "video": null });
        assert_eq!(preview("/api/tasks/t", &task), task);
        let list = json!({ "tasks": [task] });
        assert_eq!(preview("/api/tasks", &list), list);
        let off = json!({ "target": null, "resetMinutes": 0, "stamina": true, "staminaMinutes": 60, "codes": false });
        assert_eq!(preview("/api/notifications", &off), off);
    }
}
