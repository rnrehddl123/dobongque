//! 관리자가 적은 리딤코드. 템플릿과 따로 저장하고, 보낼 때 붙인다.

use homework_core::codes::RedeemCode;
use homework_core::presets::GamePreset;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 템플릿 ID별 코드.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Codes {
    pub written: BTreeMap<String, Vec<RedeemCode>>,
}

impl Codes {
    pub fn attach(&self, games: &mut [GamePreset]) {
        for game in games {
            game.codes = self.written.get(&game.id).cloned().unwrap_or_default();
        }
    }
}
