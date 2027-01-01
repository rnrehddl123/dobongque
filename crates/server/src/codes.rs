//! 리딤코드. 서버가 모은 것과 관리자가 적은 것을 템플릿과 따로 저장하고, 보낼 때 붙인다.

use dobongque_core::DateTime;
use dobongque_core::codes::{MAX_CODES, RedeemCode};
use dobongque_core::presets::GamePreset;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 템플릿 ID별 코드.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Codes {
    /// `collect.rs`가 모은 것
    pub found: BTreeMap<String, Vec<RedeemCode>>,
    /// 관리자가 적은 것
    pub written: BTreeMap<String, Vec<RedeemCode>>,
}

impl Codes {
    /// 적은 것을 앞에 둔다. 양쪽에 있는 코드는 적은 대로 보이고, 한쪽에서라도 확인했으면 확인한 것이다.
    pub fn attach(&self, games: &mut [GamePreset]) {
        for game in games {
            let of = |list: &BTreeMap<String, Vec<RedeemCode>>| list.get(&game.id).cloned().unwrap_or_default();
            let mut codes = of(&self.written);
            for code in of(&self.found) {
                match codes.iter_mut().find(|other| other.code == code.code) {
                    Some(other) => other.verified |= code.verified,
                    None => codes.push(code),
                }
            }
            codes.truncate(MAX_CODES);
            game.codes = codes;
        }
    }
}

/// 전에 본 코드는 처음 본 때를 이어 쓴다. 새 코드 알림이 이때를 본다.
pub fn keep_dates(old: &[RedeemCode], new: Vec<RedeemCode>, now: DateTime) -> Vec<RedeemCode> {
    let since = |code: &str| old.iter().find(|other| other.code == code).and_then(|other| other.added_at);
    new.into_iter().map(|code| RedeemCode { added_at: since(&code.code).or(Some(now)), ..code }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dobongque_core::templates::Templates;

    fn code(text: &str, rewards: &str, verified: bool) -> RedeemCode {
        RedeemCode {
            code: text.into(),
            rewards: rewards.into(),
            verified,
            added_at: None,
            expires_at: None,
            url: None,
            source: None,
        }
    }

    #[test]
    fn 처음_본_때를_이어_쓰고_적은_것을_앞에_둔다() {
        let (first, later) = (DateTime::day(2026, 12, 1), DateTime::day(2026, 12, 2));
        let old = keep_dates(&[], vec![code("A", "", false)], first);
        let new = keep_dates(&old, vec![code("B", "", true), code("A", "모은 것", true)], later);
        assert_eq!(new.iter().map(|code| code.added_at).collect::<Vec<_>>(), [Some(later), Some(first)]);
        let mut codes = Codes {
            found: [("harbor".to_owned(), new)].into(),
            written: [("harbor".to_owned(), vec![code("C", "", false), code("A", "적은 것", false)])].into(),
        };
        let mut games = Templates::built_in().games.clone();
        codes.attach(&mut games);
        let harbor = games.iter().find(|game| game.id == "harbor").unwrap();
        assert_eq!(harbor.codes.iter().map(|code| code.code.as_str()).collect::<Vec<_>>(), ["C", "A", "B"]);
        assert!(harbor.codes[1].verified && harbor.codes[1].rewards == "적은 것");
        assert!(games.iter().all(|game| game.id == "harbor" || game.codes.is_empty()));

        // 합쳐서 한도를 넘으면 다음에 서버가 시작하지 못하므로 모은 것부터 뺀다.
        let many = |name: &str| (0..MAX_CODES).map(|i| code(&format!("{name}{i}"), "", true)).collect::<Vec<_>>();
        codes = Codes {
            found: [("harbor".to_owned(), many("F"))].into(),
            written: [("harbor".to_owned(), many("W")[1..].to_vec())].into(),
        };
        codes.attach(&mut games);
        let harbor = games.iter().find(|game| game.id == "harbor").unwrap();
        dobongque_core::codes::check(&harbor.codes).unwrap();
        assert_eq!((harbor.codes[98].code.as_str(), harbor.codes[99].code.as_str()), ("W99", "F0"));
    }
}
