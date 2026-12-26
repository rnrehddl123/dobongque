//! 위젯의 로그인으로 서버 API를 부른다. 토큰은 여기서만 읽고 어디에도 적지 않는다.

use crate::arguments::Arguments;
use homework_core::client::{SyncClient, SyncSettings};
use homework_core::json::Json;
use homework_core::store::{StoreError, decode};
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
        return Err("'--path'에는 /api로 시작하는 주소를 적으세요. 목록은 'hw api --path /api'로 봅니다.".into());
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
        let body: Option<Value> = body.as_deref().map(serde_json::from_str).transpose()?;
        return Ok((crate::text(json!({ "method": method, "path": path, "body": body })), false));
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
