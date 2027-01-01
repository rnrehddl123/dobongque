//! 트레이로 알릴 것을 고른다: 초기화가 가까운데 남은 중요 숙제, 차오르는 행동력, 새로 나온 리딤코드. 같은 것은 한 번만 알린다.
//!
//! 무엇을 어떤 말로 알릴지는 서버의 외부 알림과 같은 `dobongque_core::alerts`가 정한다.

use crate::action::{Action, Id};
use dobongque_core::alerts::{self, Alert, listed};
use dobongque_core::stamina::Filling;
use dobongque_core::templates::Templates;
use dobongque_core::{AppData, DateTime};

/// 띄울 알림. 누르면 `action`을 한다.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub title: &'static str,
    pub text: String,
    pub action: Action,
}

/// 누르면 첫 게임을 펼치는 알림. 알릴 것이 없으면 None.
fn notice(title: &'static str, alerts: Vec<Alert>) -> Option<Notice> {
    let action = Action::ShowGame(alerts.first()?.game.id.clone());
    Some(Notice {
        title: alerts::title(title),
        text: listed(alerts.into_iter().map(|alert| alert.line).collect()),
        action,
    })
}

/// 마지막으로 본 뒤에 곧 차게 되었거나 가득 찬 행동력. 위젯을 켜기 전에 이미 지난 것은 화면에만 보인다.
pub struct FillingStamina(pub DateTime);

impl FillingStamina {
    pub fn check(&mut self, data: &AppData, now: DateTime) -> impl Iterator<Item = Notice> + use<> {
        let since = std::mem::replace(&mut self.0, now);
        let of = |what| alerts::staminas(&data.games, what, data.stamina_minutes, since, now);
        [notice(alerts::SOON, of(Filling::Soon)), notice(alerts::FULL, of(Filling::Full))].into_iter().flatten()
    }
}

/// 템플릿을 새로 받았을 때, 내 게임에 전에는 없던 안 쓴 리딤코드가 있으면 알린다.
pub fn new_codes(data: &AppData, before: &Templates, after: &Templates, now: DateTime) -> Option<Notice> {
    if data.mute_codes {
        return None;
    }
    let new = alerts::codes(&data.games, after, now, |game, code| {
        !before.of(game).is_some_and(|preset| preset.codes.iter().any(|old| old.code == code.code))
    });
    // 한 게임뿐이면 그 게임의 코드만 보여 준다.
    let action = Action::OpenCodes(match &new[..] {
        [] => return None,
        [(game, _)] => Some(game.id.clone()),
        _ => None,
    });
    let text = listed(new.iter().map(|(game, codes)| alerts::code_line(game, codes)).collect());
    Some(Notice { title: alerts::title(alerts::CODES), text, action })
}

/// 이미 알린 게임과 그 초기화 시각.
#[derive(Default)]
pub struct Reminders(Vec<(Id, DateTime)>);

impl Reminders {
    pub fn check(&mut self, data: &AppData, now: DateTime) -> Option<Notice> {
        self.0.retain(|(_, reset)| *reset >= now);
        let mut due = alerts::resets(&data.games, data.reminder_minutes, now);
        due.retain(|alert| !self.0.iter().any(|(id, at)| (id, *at) == (&alert.game.id, alert.at)));
        self.0.extend(due.iter().map(|alert| (alert.game.id.clone(), alert.at)));
        notice(alerts::RESET, due)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use dobongque_core::codes::RedeemCode;
    use dobongque_core::stamina::Stamina;
    use dobongque_core::time::{HOUR, MINUTE};
    use dobongque_core::{Game, Task, TaskKind};

    fn game(id: &str, reset: &str, tasks: Vec<Task>) -> Game {
        Game { id: id.into(), name: format!("게임 {id}"), reset_time: reset.into(), tasks, ..Game::default() }
    }

    fn task(kind: TaskKind, optional: bool) -> Task {
        Task { kind, is_optional: optional, ..Task::default() }
    }

    #[test]
    fn 같은_초기화는_한_번만_알린다() {
        let daily = || task(TaskKind::Daily, false);
        let games = vec![
            game("늦음", "05:00", vec![daily()]),
            game("빠름", "04:50", vec![daily(), daily(), task(TaskKind::Weekly, false)]),
            game("부가", "04:50", vec![task(TaskKind::Daily, true)]),
            game("시즌", "04:50", vec![task(TaskKind::Season, false)]),
        ];
        let mut data = AppData { games, reminder_minutes: 30, ..AppData::default() };
        let mut reminders = Reminders::default();
        // 목요일 04:20. 주간은 다음 월요일에 초기화된다.
        let at = |hour, minute| DateTime::day(2026, 12, 24).plus(hour * HOUR + minute * MINUTE);
        assert_eq!(reminders.check(&data, at(4, 19)), None);
        let first = reminders.check(&data, at(4, 20)).unwrap();
        assert_eq!(first.action, Action::ShowGame("빠름".into()));
        assert_eq!(first.text, "게임 빠름: 2개 남음 (30분 뒤 초기화)");
        assert_eq!(reminders.check(&data, at(4, 21)), None);
        assert_eq!(reminders.check(&data, at(4, 35)).unwrap().text, "게임 늦음: 1개 남음 (25분 뒤 초기화)");
        // 다음 날의 초기화는 다시 알린다.
        let tomorrow = at(24 + 4, 40);
        assert_eq!(reminders.check(&data, tomorrow).unwrap().text.lines().count(), 2);
        assert_eq!(reminders.0.len(), 2);
        data.reminder_minutes = 0;
        assert_eq!(Reminders::default().check(&data, tomorrow), None);
    }

    #[test]
    fn 한_게임의_초기화_시각마다_정한_때에_알린다() {
        let own = |time: &str| Task { reset_time_override: Some(time.into()), ..task(TaskKind::Daily, false) };
        let games = vec![game("a", "05:00", vec![task(TaskKind::Daily, false), own("05:10"), own("05:10")])];
        let data = AppData { games, reminder_minutes: 60, ..AppData::default() };
        let mut reminders = Reminders::default();
        let four = DateTime::day(2026, 12, 24).plus(4 * HOUR);
        let told: Vec<_> = (0..70)
            .filter_map(|minute| Some((minute, reminders.check(&data, four.plus(minute * MINUTE))?.text)))
            .collect();
        let expected = [(0, "게임 a: 1개 남음 (1시간 0분 뒤 초기화)"), (10, "게임 a: 2개 남음 (1시간 0분 뒤 초기화)")];
        assert_eq!(told, expected.map(|(minute, text)| (minute, text.to_owned())));
    }

    #[test]
    fn 많으면_줄인다() {
        let games = (0..7).map(|i| game(&i.to_string(), "05:00", vec![task(TaskKind::Daily, false)])).collect();
        let data = AppData { games, reminder_minutes: 60, ..AppData::default() };
        let notice = Reminders::default().check(&data, DateTime::day(2026, 12, 24).plus(4 * HOUR)).unwrap();
        assert_eq!((notice.action, notice.text.lines().last()), (Action::ShowGame("0".into()), Some("외 2건")));
        assert_eq!(notice.text.lines().count(), 6);
    }

    #[test]
    fn 행동력이_차면_한_번_알린다() {
        let now = DateTime::day(2026, 12, 24).plus(12 * HOUR);
        let filled = |id: &str, count| {
            let stamina = Stamina { count, max: 240, seconds: 60, at: now };
            Game { preset_id: Some("harbor".into()), stamina: Some(stamina), ..game(id, "05:00", vec![]) }
        };
        let games = vec![filled("가득", 240), filled("곧", 238), filled("나중", 100), game("없음", "05:00", vec![])];
        let mut data = AppData { games, ..AppData::default() };
        let mut alerts = FillingStamina(now.plus(-MINUTE));
        let mut at = |data: &AppData, minutes: i64| alerts.check(data, now.plus(minutes * MINUTE)).collect::<Vec<_>>();
        // 적을 때 이미 가득이었거나 한 시간이 안 남았으면 그 일은 알리지 않는다.
        assert!(at(&data, 0).is_empty() && at(&data, 1).is_empty());
        let [notice] = &at(&data, 2)[..] else { panic!() };
        assert_eq!((notice.title, notice.text.as_str()), (alerts::FULL, "게임 곧: 항해력 240/240"));
        assert_eq!(notice.action, Action::ShowGame("곧".into()));
        assert!(at(&data, 3).is_empty() && at(&data, 79).is_empty());
        // 가득 차기 한 시간 전에 미리 알린다.
        let [notice] = &at(&data, 80)[..] else { panic!() };
        assert_eq!((notice.title, notice.text.as_str()), (alerts::SOON, "게임 나중: 항해력 180/240 · 1시간 뒤 가득"));
        assert!(at(&data, 81).is_empty());
        // PC가 잠든 사이 찬 것은 깨어나면 알리고, 켜기 전에 찬 것은 알리지 않는다.
        assert_eq!(at(&data, 540).len(), 1);
        assert_eq!(FillingStamina(now.plus(9 * HOUR)).check(&data, now.plus(10 * HOUR)).count(), 0);
        // 미리 알리지 않게 하거나 게임의 알림을 끌 수 있다.
        data.stamina_minutes = 0;
        let early =
            |data: &AppData, to: i64| FillingStamina(now.plus(79 * MINUTE)).check(data, now.plus(to * MINUTE)).count();
        assert_eq!((early(&data, 80), early(&data, 140)), (0, 1));
        data.games[2].muted = true;
        assert_eq!(early(&data, 140), 0);
    }

    #[test]
    fn 새_리딤코드만_알린다() {
        let now = DateTime::day(2026, 12, 24);
        let code = |text: &str| RedeemCode {
            code: text.into(),
            rewards: String::new(),
            verified: false,
            added_at: None,
            expires_at: (text == "ENDED").then_some(now),
            url: None,
            source: None,
        };
        let with = |list: &[(&str, &[&str])]| {
            let mut templates = Templates::built_in().clone();
            for (id, codes) in list {
                let preset = templates.games.iter_mut().find(|preset| preset.id == *id).unwrap();
                preset.codes = codes.iter().map(|text| code(text)).collect();
            }
            templates
        };
        let mine = |id: &str| Game { preset_id: Some(id.into()), ..game(id, "05:00", vec![]) };
        let mut data = AppData { games: vec![mine("harbor"), mine("galaxy")], ..AppData::default() };
        data.games[0].used_codes = vec!["USED".into()];
        let old = with(&[("harbor", &["A"])]);
        let new = with(&[("harbor", &["A", "B", "USED", "ENDED"]), ("puzzle", &["남의것"])]);
        let notice = new_codes(&data, &old, &new, now).unwrap();
        assert_eq!((notice.text.as_str(), notice.action), ("게임 harbor: B", Action::OpenCodes(Some("harbor".into()))));
        assert_eq!(new_codes(&data, &new, &new, now), None);
        let both = with(&[("harbor", &["A", "B"]), ("galaxy", &["C"])]);
        let notice = new_codes(&data, Templates::built_in(), &both, now).unwrap();
        assert_eq!(
            (notice.text.as_str(), notice.action),
            ("게임 harbor: A 외 1개\n게임 galaxy: C", Action::OpenCodes(None))
        );
        data.mute_codes = true;
        assert_eq!(new_codes(&data, &old, &new, now), None);
    }

    #[test]
    fn 입장_마감_전에_알리고_꺼낼_날까지는_조용하다() {
        let day = DateTime::day(2026, 12, 24);
        let at = |minute: i64| day.plus(4 * HOUR + minute * MINUTE);
        let raid = Task { cutoff_minutes: Some(20), ..task(TaskKind::Daily, false) };
        let told = |game: &Game| {
            let data = AppData { games: vec![game.clone()], reminder_minutes: 30, ..AppData::default() };
            let mut reminders = Reminders::default();
            (0..60).filter_map(|minute| Some((minute, reminders.check(&data, at(minute))?.text))).collect::<Vec<_>>()
        };
        // 05:00 초기화, 04:40 마감이므로 04:10에 한 번 알린다.
        let game = game("a", "05:00", vec![raid]);
        let expected = vec![(10, "게임 a: 1개 남음 (30분 뒤 마감)".to_owned())];
        assert_eq!(told(&game), expected);
        let rest = |until| Game { paused: true, paused_until: Some(until), ..game.clone() };
        assert!(told(&rest(day.plus_days(1))).is_empty());
        assert_eq!(told(&rest(day)), expected, "꺼낼 날이 되면 저장된 값을 고치지 않아도 알린다");
    }
}
