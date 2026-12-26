//! 게임과 숙제의 ID.

use crate::model::Game;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// 32자리 소문자 16진수 ID.
pub fn new_id() -> String {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).expect("운영체제 난수를 쓸 수 있어야 한다");
    hex(&bytes)
}

/// 이미 ID를 확인한 목록에 한 건만 더할 때는 기존 ID를 다시 배정하지 않는다.
pub(crate) fn fresh_id(games: &[Game]) -> String {
    loop {
        let id = new_id();
        if !games.iter().any(|g| g.id == id || g.tasks.iter().any(|t| t.id == id)) {
            return id;
        }
    }
}

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    bytes.iter().flat_map(|b| [DIGITS[(b >> 4) as usize] as char, DIGITS[(b & 15) as usize] as char]).collect()
}

/// ID가 없거나 앞의 것과 겹치는 항목에만 새 ID를 붙인다.
/// 원문을 주면 저장 전의 구버전 파일도 여러 프로세스에서 같은 ID로 조회할 수 있다.
pub(crate) fn ensure_ids(games: &mut [Game], source: Option<&str>) {
    let valid = |id: &str| !id.trim().is_empty();
    {
        let mut used = HashSet::new();
        if games
            .iter()
            .all(|g| valid(&g.id) && used.insert(&g.id) && g.tasks.iter().all(|t| valid(&t.id) && used.insert(&t.id)))
        {
            return;
        }
    }

    let prefix = source.map(|text| hex(&Sha256::digest(text)[..12]));
    let mut used = HashSet::new();
    let mut sequence = 0u32;
    let mut unique = |id: &mut String| {
        while !valid(id) || used.contains(id.as_str()) {
            *id = match &prefix {
                None => new_id(),
                Some(prefix) => {
                    let id = format!("{prefix}{sequence:08x}");
                    sequence += 1;
                    id
                }
            };
        }
        used.insert(id.clone());
    };
    for game in games {
        unique(&mut game.id);
        game.tasks.iter_mut().for_each(|t| unique(&mut t.id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Task;

    #[test]
    fn 겹치거나_빈_항목에만_새로_붙인다() {
        let task = |id: &str| Task { id: id.into(), ..Task::default() };
        let game = Game { id: "g".into(), tasks: vec![task("a"), task("a"), task(" "), task("g")], ..Game::default() };
        let mut first = [game.clone()];
        let mut second = [game];
        ensure_ids(&mut first, Some("원문"));
        ensure_ids(&mut second, Some("원문"));
        assert_eq!(first, second);
        let ids: Vec<_> = first[0].tasks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids[0], "a");
        assert!(ids[1].ends_with("00000000") && ids[2].ends_with("00000001") && ids[3].ends_with("00000002"));
        assert!(ids[1..].iter().all(|id| id.len() == 32));
        let (a, b) = (new_id(), new_id());
        assert!(a.len() == 32 && a != b);
    }
}
