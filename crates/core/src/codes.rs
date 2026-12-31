//! 게임에 넣으면 보상을 주는 리딤코드.
//!
//! 목록은 서버가 모으거나 관리자가 적은 것이 템플릿에 붙어 가고, 썼는지는 계정의 게임(`Game::used_codes`)에 적어 모든
//! 기기가 함께 쓴다.

use crate::model::Game;
use crate::time::DateTime;
use crate::{Invalid, invalid};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};

pub const MAX_CODES: usize = 100;
const MAX_CODE: usize = 64;
const MAX_REWARDS: usize = 300;
/// 다 쓴 코드는 목록에서 사라지므로 오래된 기록은 버려도 된다.
const MAX_USED: usize = 300;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedeemCode {
    /// 대소문자를 가리는 게임이 있어 적힌 그대로 둔다.
    pub code: String,
    pub rewards: String,
    /// 실제 계정으로 받아지는 것을 확인했는지. 아니면 떠도는 코드라 안 될 수 있다.
    pub verified: bool,
    /// 서버가 처음 본 때
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_at: Option<DateTime>,
    /// 이때부터 쓸 수 없다. 모르면 비어 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime>,
    /// 코드를 넣는 웹 페이지. 게임 안에서만 넣으면 비어 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// 서버가 모아 온 사이트의 이름(example.com). 관리자가 적은 것에는 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// 코드를 모아 온 사이트들. 목록 아래에 출처로 적는다. 관리자가 적은 것뿐이면 비어 있다.
pub fn sources<'a>(codes: impl IntoIterator<Item = &'a RedeemCode>) -> String {
    let sites: BTreeSet<_> = codes.into_iter().filter_map(|code| code.source.as_deref()).collect();
    sites.into_iter().collect::<Vec<_>>().join(", ")
}

impl RedeemCode {
    pub fn is_open(&self, now: DateTime) -> bool {
        self.expires_at.is_none_or(|at| now < at)
    }

    pub fn check(&self) -> Result<(), Invalid> {
        if !is_code(&self.code) {
            return invalid(trf!(
                "리딤코드는 띄어쓰기 없이 {MAX_CODE}자까지 입력하세요.",
                "Redeem codes can't contain spaces and are limited to {MAX_CODE} characters."
            ));
        }
        if self.rewards.chars().count() > MAX_REWARDS {
            return invalid(trf!(
                "리딤코드의 보상은 {MAX_REWARDS}자까지 적을 수 있습니다.",
                "Rewards are limited to {MAX_REWARDS} characters."
            ));
        }
        let web = |url: &str| url.len() <= 2000 && crate::address::Address::parse(url).is_some();
        if self.url.as_deref().is_some_and(|url| !web(url)) {
            return invalid(tr!(
                "리딤코드의 주소는 http 또는 https 주소로 입력하세요.",
                "The redeem code link must be an http or https address."
            ));
        }
        Ok(())
    }
}

/// 게임 안에서 코드를 넣는 곳. 확인한 게임만 적는다.
pub fn how_to_enter(preset_id: Option<&str>) -> Option<&'static str> {
    Some(match preset_id? {
        "galaxy" => tr!("설정 → 계정 → 교환 코드", "Settings → Account → Redemption code"),
        _ => return None,
    })
}

/// 코드를 넣는 웹 페이지. 코드에 https 주소가 없으면 그 게임의 공식 교환 페이지를 쓴다. 웹에서 넣을 수 없는 게임이면 None.
pub fn redeem_url(preset_id: Option<&str>, code: &RedeemCode) -> Option<String> {
    let page = |template: &str| template.replace("{code}", &escape(&code.code));
    let safe = |url: &&String| url.get(..8).is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"));
    code.url.as_ref().filter(safe).cloned().or_else(|| {
        Some(page(match preset_id? {
            // 코드를 받아 적지 않는 페이지면 {code} 없이 적는다. 복사한 것을 붙여 넣으면 된다.
            "harbor" => "https://example.com/redeem?code={code}",
            _ => return None,
        }))
    })
}

/// 주소의 값에 넣을 수 있게 바꾼다.
pub fn escape(text: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~');
    text.bytes().map(|b| if plain(b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn is_code(text: &str) -> bool {
    (1..=MAX_CODE).contains(&text.chars().count()) && !text.contains(|c: char| c.is_whitespace() || c.is_control())
}

/// 같은 코드가 두 번 있거나 형식이 틀리면 거부한다.
pub fn check(codes: &[RedeemCode]) -> Result<(), Invalid> {
    let mut seen = HashSet::new();
    if codes.len() > MAX_CODES {
        return invalid(format!("리딤코드는 게임마다 {MAX_CODES}개까지 둘 수 있습니다."));
    }
    for code in codes {
        code.check()?;
        if !seen.insert(code.code.as_str()) {
            return invalid(format!("같은 리딤코드가 이미 있습니다. '{}'", code.code));
        }
    }
    Ok(())
}

pub fn is_used(game: &Game, code: &str) -> bool {
    game.used_codes.iter().any(|used| used == code)
}

/// 썼다고 적거나 되돌린다. 바뀌었으면 true.
pub fn set_used(game: &mut Game, code: &str, used: bool) -> bool {
    if is_used(game, code) == used {
        return false;
    }
    if used {
        game.used_codes.push(code.to_owned());
        let extra = game.used_codes.len().saturating_sub(MAX_USED);
        game.used_codes.drain(..extra);
    } else {
        game.used_codes.retain(|other| other != code);
    }
    true
}

pub(crate) fn check_used(codes: &[String]) -> Result<(), Invalid> {
    if codes.len() > MAX_USED || codes.iter().any(|code| !is_code(code)) {
        return invalid("쓴 리딤코드의 기록을 확인하세요.");
    }
    Ok(())
}

/// 두 기기에서 적은 것을 합친다. 한쪽이 되돌린 것은 되돌린다.
pub(crate) fn merge_used(basis: &[String], local: Vec<String>, remote: &mut Vec<String>) {
    remote.retain(|code| local.contains(code) || !basis.contains(code));
    let new: Vec<_> = local.into_iter().filter(|code| !basis.contains(code) && !remote.contains(code)).collect();
    remote.extend(new);
    let extra = remote.len().saturating_sub(MAX_USED);
    remote.drain(..extra);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::HOUR;

    const NOW: DateTime = DateTime::day(2026, 12, 24).plus(12 * HOUR);

    fn code(text: &str) -> RedeemCode {
        RedeemCode {
            code: text.into(),
            rewards: "젬 ×60".into(),
            verified: false,
            added_at: None,
            expires_at: None,
            url: None,
            source: None,
        }
    }

    #[test]
    fn 쓴_코드를_기억한다() {
        let mut game = Game::default();
        assert!(set_used(&mut game, "A1", true) && !set_used(&mut game, "A1", true));
        assert!(is_used(&game, "A1") && !is_used(&game, "a1"), "대소문자를 가린다");
        assert!(set_used(&mut game, "A1", false) && game.used_codes.is_empty());
        for i in 0..MAX_USED + 5 {
            set_used(&mut game, &format!("C{i}"), true);
        }
        assert!(game.used_codes.len() == MAX_USED && game.used_codes[0] == "C5");
        check_used(&game.used_codes).unwrap();
    }

    #[test]
    fn 교환_페이지를_안다() {
        let page = redeem_url(Some("harbor"), &code("가 &A1")).unwrap();
        assert_eq!(page, "https://example.com/redeem?code=%EA%B0%80%20%26A1");
        assert!(crate::address::Address::parse(&page).is_some());
        assert_eq!((redeem_url(Some("puzzle"), &code("A")), redeem_url(None, &code("A"))), (None, None));
        let own = RedeemCode { url: Some("https://a.b/c".into()), ..code("A") };
        for id in [Some("harbor"), Some("puzzle"), None] {
            assert_eq!(redeem_url(id, &own).as_deref(), Some("https://a.b/c"), "코드에 적은 주소가 먼저다");
        }
        // 암호화하지 않는 주소는 열지 않는다.
        let plain = RedeemCode { url: Some("http://a.b/c".into()), ..code("A") };
        assert_eq!(redeem_url(Some("puzzle"), &plain), None);
        assert!(redeem_url(Some("harbor"), &plain).unwrap().starts_with("https://example.com"));
    }

    #[test]
    fn 출처를_한_번씩만_적는다() {
        let from = |site: &str| RedeemCode { source: Some(site.into()), ..code("A") };
        assert_eq!(
            sources(&[from("b.example"), code("B"), from("a.example"), from("b.example")]),
            "a.example, b.example"
        );
        assert_eq!(sources(&[code("B")]), "");
        // 출처를 모르던 때 저장한 것도 읽고, 없으면 적지 않는다.
        let old = r#"{"code":"A","rewards":"젬 ×60","verified":false}"#;
        assert_eq!(serde_json::from_str::<RedeemCode>(old).unwrap(), code("A"));
        assert_eq!(serde_json::to_string(&code("A")).unwrap(), old);
    }

    #[test]
    fn 두_기기의_기록을_합친다() {
        let list = |text: &str| -> Vec<String> { text.chars().map(String::from).collect() };
        let merged = |basis: &str, local: &str, remote: &str| {
            let mut remote = list(remote);
            merge_used(&list(basis), list(local), &mut remote);
            remote.concat()
        };
        assert_eq!(merged("a", "ab", "ac"), "acb");
        assert_eq!(merged("ab", "b", "abc"), "bc", "로컬에서 되돌림");
        assert_eq!(merged("ab", "ab", "b"), "b", "서버에서 되돌림");
        assert_eq!(merged("", "ab", "ba"), "ba");
    }

    #[test]
    fn 형식을_검사한다() {
        let ended = RedeemCode { expires_at: Some(NOW), ..code("A") };
        assert!(!ended.is_open(NOW) && ended.is_open(NOW.plus(-1)) && code("A").is_open(NOW));
        check(&[code("한글코드"), code("GIFTCODE"), code("giftcode")]).unwrap();
        for bad in [
            vec![code("")],
            vec![code("A B")],
            vec![code(&"A".repeat(65))],
            vec![code("A"), code("A")],
            vec![RedeemCode { url: Some("javascript:1".into()), ..code("A") }],
            vec![RedeemCode { rewards: "가".repeat(301), ..code("A") }],
        ] {
            assert!(check(&bad).is_err(), "{bad:?}");
        }
    }
}
