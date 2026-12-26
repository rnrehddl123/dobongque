//! 저절로 차오르는 행동력. 적어 둔 때의 값과 회복 속도로 지금 값과 가득 차는 때를 계산한다.

use crate::time::{DateTime, MINUTE, SECOND};
use crate::{Game, Invalid, invalid};
use serde::{Deserialize, Serialize};

const MAX: i32 = 9999;
const MAX_SECONDS: i32 = 24 * 60 * 60;
/// 최대의 몇 %부터 곧 찬다고 알려 줄지 (웹의 nearlyFull과 같은 값)
const NEARLY: i64 = 85;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Stamina {
    /// `at`의 값. 물약 등으로 최대를 넘을 수 있고, 넘으면 더 차지 않는다.
    #[serde(alias = "count")]
    pub count: i32,
    #[serde(alias = "max")]
    pub max: i32,
    /// 1이 차는 데 걸리는 초
    #[serde(alias = "seconds")]
    pub seconds: i32,
    /// 게임에서 보고 적은 때. 쓴 만큼 줄여 적었으면 그 직전에 1이 찬 때(`following`)
    #[serde(alias = "at")]
    pub at: DateTime,
}

pub(crate) const FIELDS: &[&str] = &["Count", "Max", "Seconds", "At"];

impl Stamina {
    pub fn check(&self) -> Result<(), Invalid> {
        if !(1..=MAX).contains(&self.max) || !(0..=MAX).contains(&self.count) {
            return invalid(trf!(
                "행동력은 0부터, 최대는 1부터 {MAX}까지 입력하세요.",
                "Stamina must be from 0 and the maximum from 1, both up to {MAX}."
            ));
        }
        if !(1..=MAX_SECONDS).contains(&self.seconds) {
            return invalid(tr!(
                "행동력 1이 차는 시간은 1초부터 24시간까지 입력하세요.",
                "The time per point must be from 1 second to 24 hours."
            ));
        }
        Ok(())
    }

    /// 1이 차는 초. 손으로 고친 파일에는 `check`를 지나지 않은 0이나 음수가 있을 수 있다.
    fn pace(&self) -> i64 {
        self.seconds.max(1).into()
    }

    pub fn now(&self, now: DateTime) -> i32 {
        if self.count >= self.max {
            return self.count;
        }
        let gained = now.since(self.at).max(0) / (self.pace() * SECOND);
        (i64::from(self.count) + gained).min(self.max.into()) as i32
    }

    /// 가득 차는 때. 처음부터 가득이었으면 적은 때다.
    pub fn full_at(&self) -> DateTime {
        let missing = (i64::from(self.max) - i64::from(self.count)).max(0);
        self.at.plus((missing * self.pace()).saturating_mul(SECOND))
    }

    /// `goal`까지 차는 때. 이미 그만큼 있으면 적은 때고, 최대를 넘는 값은 저절로 차지 않으므로 None이다.
    pub fn reaches(&self, goal: i32) -> Option<DateTime> {
        if self.count >= goal {
            return Some(self.at);
        }
        (goal <= self.max).then(|| Self { max: goal, ..self.clone() }.full_at())
    }

    /// `since` 뒤로 `now`까지 알릴 때가 되었는지와 그때. 가득 차기 `minutes`분 전(0이면 없음)과 가득 찬 때에 한 번씩이다.
    /// 둘 다 지났으면 가득 찬 것만 알린다. 적을 때 이미 지난 것은 보고 적은 것이므로 알리지 않는다.
    pub fn alert(&self, minutes: i32, since: DateTime, now: DateTime) -> Option<(Filling, DateTime)> {
        let full = self.full_at();
        let soon = full.plus(-i64::from(minutes) * MINUTE);
        let due = |at: DateTime| at > self.at && at > since && at <= now;
        if full <= now {
            due(full).then_some((Filling::Full, full))
        } else {
            (minutes > 0 && due(soon)).then_some((Filling::Soon, soon))
        }
    }

    pub fn is_full(&self, now: DateTime) -> bool {
        self.now(now) >= self.max
    }

    /// 넘치기 전에 써야 할 만큼 찼는지. 가득 찬 것도 포함한다.
    pub fn is_nearly_full(&self, now: DateTime) -> bool {
        i64::from(self.now(now)) * 100 >= i64::from(self.max) * NEARLY
    }

    /// 찬 정도 (0~1).
    pub fn ratio(&self, now: DateTime) -> f32 {
        (self.now(now) as f32 / self.max.max(1) as f32).clamp(0.0, 1.0)
    }

    /// `old`를 고쳐 적은 것. 쓴 만큼 줄었을 뿐이면 차던 1을 이어서 센다. 처음부터 다시 세면 뺄 때마다 가득 차는 때가 밀린다.
    pub fn following(mut self, old: Option<&Self>) -> Self {
        let spent =
            |old: &&Self| self.seconds == old.seconds && !old.is_full(self.at) && self.count <= old.now(self.at);
        if let Some(old) = old.filter(spent) {
            self.at = self.at.plus(-(self.at.since(old.at).max(0) % (old.pace() * SECOND)));
        }
        self
    }
}

/// 행동력에 대해 알리는 것.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filling {
    /// 곧 가득 찬다.
    Soon,
    Full,
}

/// 게임에서 부르는 이름과 알려진 값. 최대가 계정 레벨에 따라 다르면 비워 둔다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StaminaKind {
    pub label: &'static str,
    pub max: Option<i32>,
    pub seconds: Option<i32>,
    /// 한 번에 쓰는 양. 누르면 지금 값에서 빼는 버튼이 된다.
    pub spends: &'static [i32],
}

/// 행동력이 없는 게임이면 None.
pub fn kind(preset_id: Option<&str>) -> Option<StaminaKind> {
    let (label, max, seconds) = match preset_id.unwrap_or_default() {
        // 최대가 레벨에 따라 다른 게임
        "galaxy" => (tr!("에너지", "Energy"), None, Some(360)),
        "harbor" => (tr!("항해력", "Sail power"), Some(240), Some(360)),
        "puzzle" => return None,
        _ => (tr!("행동력", "Stamina"), None, None),
    };
    let spends: &[i32] = match preset_id.unwrap_or_default() {
        "galaxy" => &[12, 24, 36],
        "harbor" => &[20, 40, 60, 100],
        _ => &[10, 20, 40, 60],
    };
    Some(StaminaKind { label, max, seconds, spends })
}

/// 따로 적지 않은 최대와 회복 시간에 쓸 값. 적어 둔 것이 먼저고, 처음이면 그 게임에서 알려진 것이다.
pub fn defaults(game: &Game) -> (Option<i32>, Option<i32>) {
    let (old, known) = (game.stamina.as_ref(), kind(game.preset_id.as_deref()));
    (
        old.map(|old| old.max).or(known.and_then(|kind| kind.max)),
        old.map(|old| old.seconds).or(known.and_then(|kind| kind.seconds)),
    )
}

/// 1이 차는 시간을 "7:12"처럼 적는다.
pub fn format_pace(seconds: i32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// "7:12"는 7분 12초, "6"은 6분.
pub fn parse_pace(text: &str) -> Option<i32> {
    let number = |text: &str| text.trim().parse::<u16>().ok().map(i32::from);
    let seconds = match text.split_once(':') {
        Some((minutes, seconds)) => number(minutes)? * 60 + number(seconds).filter(|seconds| *seconds < 60)?,
        None => number(text)? * 60,
    };
    (1..=MAX_SECONDS).contains(&seconds).then_some(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::HOUR;

    const NOW: DateTime = DateTime::day(2026, 12, 24).plus(12 * HOUR);

    #[test]
    fn 시간이_지나면_최대까지_찬다() {
        let stamina = Stamina { count: 200, max: 240, seconds: 360, at: NOW };
        assert_eq!((stamina.now(NOW), stamina.now(NOW.plus(6 * MINUTE - 1))), (200, 200));
        assert_eq!((stamina.now(NOW.plus(6 * MINUTE)), stamina.now(NOW.plus(HOUR))), (201, 210));
        assert_eq!(stamina.full_at(), NOW.plus(4 * HOUR));
        assert!(!stamina.is_full(NOW.plus(4 * HOUR - 1)) && stamina.is_full(NOW.plus(4 * HOUR)));
        assert_eq!(stamina.now(NOW.plus(900 * HOUR)), 240);
        assert_eq!(stamina.now(NOW.plus(-HOUR)), 200, "시계가 뒤로 가도 줄지 않는다");
        // 204/240이 85%다.
        let near = |minutes: i64| stamina.is_nearly_full(NOW.plus(minutes * MINUTE));
        assert!(!near(23) && near(24) && near(9999));
        assert_eq!((stamina.ratio(NOW.plus(-HOUR)), stamina.ratio(NOW.plus(900 * HOUR))), (200.0 / 240.0, 1.0));
        let over = Stamina { count: 300, ..stamina };
        assert_eq!((over.now(NOW.plus(HOUR)), over.full_at()), (300, NOW));
        assert_eq!(over.ratio(NOW), 1.0);
    }

    #[test]
    fn 목표까지_차는_때를_안다() {
        let stamina = Stamina { count: 100, max: 240, seconds: 360, at: NOW };
        assert_eq!(stamina.reaches(120), Some(NOW.plus(2 * HOUR)));
        assert_eq!(stamina.reaches(240), Some(stamina.full_at()));
        assert_eq!((stamina.reaches(100), stamina.reaches(241)), (Some(NOW), None));
        assert_eq!(Stamina { count: 300, ..stamina }.reaches(280), Some(NOW));
        for id in ["galaxy", "harbor"] {
            let spends = kind(Some(id)).unwrap().spends;
            assert!((1..=4).contains(&spends.len()) && spends.is_sorted() && spends[0] > 0, "{id}");
        }
    }

    #[test]
    fn 넘치기_전과_가득_찬_때에_한_번씩_알린다() {
        // 두 시간 뒤에 가득 찬다.
        let stamina = Stamina { count: 220, max: 240, seconds: 360, at: NOW };
        let at = |minutes: i64| NOW.plus(minutes * MINUTE);
        let alert = |before, since, now| stamina.alert(before, at(since), at(now)).map(|(what, _)| what);
        assert_eq!((alert(60, 0, 59), alert(60, 59, 60)), (None, Some(Filling::Soon)));
        assert_eq!((alert(60, 60, 61), alert(60, 119, 120)), (None, Some(Filling::Full)));
        assert_eq!(alert(60, 120, 500), None);
        assert_eq!(alert(60, 0, 500), Some(Filling::Full), "잠든 사이 둘 다 지났으면 가득 찬 것만");
        assert_eq!((alert(0, 0, 119), alert(0, 0, 120)), (None, Some(Filling::Full)), "미리 알리지 않음");
        assert_eq!(stamina.alert(60, at(0), at(70)).unwrap().1, at(60));
        // 적을 때 이미 한 시간이 안 남았거나 가득이었으면 보고 적은 것이다.
        let near = Stamina { count: 235, ..stamina.clone() };
        assert_eq!(near.alert(60, at(-90), at(5)), None);
        assert_eq!(near.alert(60, at(-90), at(30)).map(|(what, _)| what), Some(Filling::Full));
        assert_eq!(Stamina { count: 240, ..stamina }.alert(60, at(-90), at(30)), None);
    }

    #[test]
    fn 쓴_만큼_줄이면_차던_것을_이어서_센다() {
        let old = Stamina { count: 200, max: 240, seconds: 360, at: NOW };
        // 210까지 차고 다시 4분이 지났다.
        let now = NOW.plus(HOUR + 4 * MINUTE);
        let write = |count| Stamina { count, at: now, ..old.clone() }.following(Some(&old));
        let spent = write(170);
        assert_eq!((spent.now(now), spent.now(now.plus(2 * MINUTE))), (170, 171));
        assert_eq!(spent.full_at(), old.full_at().plus(40 * 6 * MINUTE), "40을 쓰면 꼭 40만큼 늦어진다");
        assert_eq!(write(210).full_at(), old.full_at(), "그대로 저장하면 달라지지 않는다");
        assert_eq!((write(0).now(now), write(0).at), (0, NOW.plus(HOUR)));

        // 게임에서 새로 본 값이거나, 다 차서 멈춰 있었거나, 회복 속도를 고쳤으면 적은 때부터 센다.
        assert_eq!(write(211).at, now);
        let new = Stamina { count: 0, at: now, ..old.clone() };
        assert_eq!(new.clone().following(None).at, now);
        assert_eq!(new.clone().following(Some(&Stamina { count: 240, ..old.clone() })).at, now);
        assert_eq!(new.clone().following(Some(&Stamina { seconds: 300, ..old.clone() })).at, now);
        // 시계가 뒤로 갔거나 손으로 고친 파일에 0이 있어도 꺼지지 않는다.
        assert_eq!(new.clone().following(Some(&Stamina { at: now.plus(HOUR), ..old.clone() })).at, now);
        let odd = Stamina { seconds: 0, ..new };
        assert_eq!(odd.clone().following(Some(&Stamina { count: 0, max: i32::MAX, ..odd.clone() })).at, now);
    }

    #[test]
    fn 잘못된_값을_거부한다() {
        let good = Stamina { count: 0, max: 1, seconds: 1, at: NOW };
        good.check().unwrap();
        for bad in [
            Stamina { count: -1, ..good.clone() },
            Stamina { count: 10_000, ..good.clone() },
            Stamina { max: 0, ..good.clone() },
            Stamina { seconds: 0, ..good.clone() },
            Stamina { seconds: 86_401, ..good.clone() },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        // 손으로 고친 파일에 이런 값이 있어도 위젯이 꺼지지 않는다.
        for (count, seconds) in [(0, 0), (0, -5), (i32::MIN, i32::MAX)] {
            let bad = Stamina { count, max: i32::MAX, seconds, at: NOW };
            assert!(bad.now(NOW.plus(HOUR)) >= count && bad.full_at() > NOW, "{bad:?}");
        }
        assert!(kind(None).is_some() && kind(Some("puzzle")).is_none());
        let game = |stamina| Game { preset_id: Some("harbor".into()), stamina, ..Game::default() };
        assert_eq!(defaults(&game(None)), (Some(240), Some(360)));
        assert_eq!(defaults(&game(Some(Stamina { max: 300, seconds: 60, ..good }))), (Some(300), Some(60)));
        assert_eq!(defaults(&Game::default()), (None, None));
    }

    #[test]
    fn 회복_시간을_분과_초로_적는다() {
        for (text, seconds) in [("7:12", 432), ("6:00", 360), ("0:30", 30)] {
            assert_eq!((parse_pace(text), format_pace(seconds).as_str()), (Some(seconds), text));
        }
        assert_eq!((parse_pace(" 6 "), parse_pace("1440")), (Some(360), Some(86_400)));
        for bad in ["", "0", "7:60", "-1", "a", "1:2:3", "1441", "99999"] {
            assert_eq!(parse_pace(bad), None, "{bad}");
        }
    }
}
