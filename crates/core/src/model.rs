//! 저장 파일과 동기화에 쓰는 데이터. 파일에는 이름이 PascalCase로, 동기화에는 camelCase로 들어간다.

use crate::json;
use crate::stamina::Stamina;
use crate::time::DateTime;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::collections::{BTreeMap, HashSet};

/// 파일에 이름으로 적는 열거형. 읽을 때는 대소문자를 가리지 않고, 순서 번호도 받는다.
macro_rules! named_enum {
    ($(#[$meta:meta])* $type:ident { $($variant:ident),+ }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum $type { $($variant),+ }

        impl $type {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub const fn name(self) -> &'static str {
                match self { $(Self::$variant => stringify!($variant)),+ }
            }

            /// 대소문자까지 같은 이름만 받는다.
            pub fn from_name(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.name() == name)
            }
        }

        impl Serialize for $type {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.name())
            }
        }

        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct Name;
                impl de::Visitor<'_> for Name {
                    type Value = $type;
                    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                        f.write_str(concat!(stringify!($type), " 이름"))
                    }
                    fn visit_str<E: de::Error>(self, text: &str) -> Result<$type, E> {
                        $type::ALL.iter().copied().find(|v| v.name().eq_ignore_ascii_case(text.trim()))
                            .ok_or_else(|| E::custom(format!("알 수 없는 값 '{text}'")))
                    }
                    fn visit_u64<E: de::Error>(self, index: u64) -> Result<$type, E> {
                        $type::ALL.get(index as usize).copied()
                            .ok_or_else(|| E::custom(format!("알 수 없는 값 {index}")))
                    }
                }
                deserializer.deserialize_any(Name)
            }
        }
    };
}

named_enum!(TaskKind { Daily, Weekly, Monthly, Biweekly, Season });
named_enum!(
    /// 일요일이 0번이다.
    Weekday { Sunday, Monday, Tuesday, Wednesday, Thursday, Friday, Saturday }
);
named_enum!(
    /// 시즌 숙제의 기간 상태. 기간이 없으면 항상 진행 중이다.
    SeasonPhase { Active, Upcoming, Ended }
);
named_enum!(
    /// 화면 색. 위젯과 휴대폰 화면이 같은 두 벌을 쓴다.
    Theme { Dark, Light }
);
named_enum!(
    /// 위젯 화면의 말 (`lang`).
    Language { Korean, English }
);

impl TaskKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Daily => tr!("일일", "Daily"),
            Self::Weekly => tr!("주간", "Weekly"),
            Self::Monthly => tr!("월간", "Monthly"),
            Self::Biweekly => tr!("격주", "Biweekly"),
            Self::Season => tr!("시즌", "Season"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Task {
    #[serde(alias = "id", deserialize_with = "json::text")]
    pub id: String,
    #[serde(alias = "name", deserialize_with = "json::text")]
    pub name: String,
    #[serde(alias = "kind")]
    pub kind: TaskKind,
    #[serde(alias = "isOptional")]
    pub is_optional: bool,

    /// 이 숙제만 다른 시각에 갱신되는 경우 지정한다 (HH:mm).
    #[serde(alias = "resetTimeOverride")]
    pub reset_time_override: Option<String>,

    /// 격주 초기화가 실제로 일어난 날짜. 시각 부분은 무시한다.
    #[serde(alias = "biweeklyAnchor")]
    pub biweekly_anchor: Option<DateTime>,
    /// 게임과 다른 요일에 갱신되는 주간 숙제의 요일. 주간이 아니면 쓰지 않는다.
    // 아래 둘도 정하지 않은 파일은 이전 버전과 같은 모양으로 저장한다.
    #[serde(alias = "resetWeekday", skip_serializing_if = "Option::is_none")]
    pub reset_weekday: Option<Weekday>,
    /// 1일이 아닌 날에 갱신되는 월간 숙제의 날짜 (1~31). 그 날짜가 없는 달은 말일이다. 월간이 아니면 쓰지 않는다.
    #[serde(alias = "resetDay", skip_serializing_if = "Option::is_none")]
    pub reset_day: Option<i32>,
    /// 초기화보다 먼저 입장이 막히는 숙제가 초기화 몇 분 전에 마감하는지 (`CUTOFF`). 시즌이면 쓰지 않는다.
    #[serde(alias = "cutoffMinutes", skip_serializing_if = "Option::is_none")]
    pub cutoff_minutes: Option<i32>,

    /// 시즌 숙제(이벤트)의 시작일과 종료일. 시각 부분은 무시하고 초기화 시각에 시작하고 끝난다.
    // 기간을 쓰지 않는 파일은 이전 버전과 같은 모양으로 저장한다.
    #[serde(alias = "startDate", skip_serializing_if = "Option::is_none")]
    pub start_date: Option<DateTime>,
    #[serde(alias = "endDate", skip_serializing_if = "Option::is_none")]
    pub end_date: Option<DateTime>,
    /// 시작하는 시각과 다른 때에 끝나는 이벤트의 종료 시각 (HH:mm). 없으면 `reset_time_override`, 그다음 게임의 시각을 쓴다.
    #[serde(alias = "endTimeOverride", skip_serializing_if = "Option::is_none")]
    pub end_time_override: Option<String>,

    /// 밖에서 가져온 일정의 고정 식별자. 같은 게임에서 같은 키로 다시 넣으면 새로 만들지 않고 이 숙제를 고친다.
    #[serde(alias = "sourceKey", skip_serializing_if = "Option::is_none")]
    pub source_key: Option<String>,
    /// 일정의 근거가 된 공지 등의 주소 (http 또는 https).
    #[serde(alias = "sourceUrl", skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// 공략 영상 등의 주소 (http 또는 https). 노트와 따로 두고 따로 연다.
    #[serde(alias = "video", skip_serializing_if = "Option::is_none")]
    pub video: Option<String>,
    /// 영상 링크를 직접 적거나 고치거나 지웠다. 그 뒤로는 템플릿의 링크를 따라가지 않는다. 그럴 때만 저장한다.
    #[serde(alias = "videoEdited", skip_serializing_if = "std::ops::Not::not")]
    pub video_edited: bool,
    /// 직접 남긴 노트. 여러 줄일 수 있고, 안에 적은 웹 주소는 누를 수 있게 보인다 (`note::links`).
    #[serde(alias = "note", skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// 노트를 직접 적거나 고치거나 지웠다. `video_edited`와 같다.
    #[serde(alias = "noteEdited", skip_serializing_if = "std::ops::Not::not")]
    pub note_edited: bool,

    /// 마지막으로 체크한 시각. 이 시각이 직전 초기화 시각보다 이전이면 미완료로 취급한다.
    #[serde(alias = "doneAt")]
    pub done_at: Option<DateTime>,
    /// 항상 1 이상이다.
    #[serde(alias = "target", deserialize_with = "at_least_one")]
    pub target: i32,
    #[serde(alias = "count")]
    pub count: i32,
    #[serde(alias = "countedAt")]
    pub counted_at: Option<DateTime>,
}

fn at_least_one<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i32, D::Error> {
    Ok(i32::deserialize(deserializer)?.max(1))
}

/// `Task::cutoff_minutes`로 정할 수 있는 분.
pub const CUTOFF: std::ops::RangeInclusive<i32> = 1..=720;

/// 위젯이 비쳐 보이는 정도(%). 글자를 읽을 수 있고 잃어버리지 않을 만큼만 옅어진다.
pub const OPACITY: std::ops::RangeInclusive<u8> = 60..=100;

/// 범위를 벗어난 값 때문에 숙제까지 못 읽는 일이 없게 가까운 값으로 읽는다.
fn opacity<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    Ok(i64::deserialize(deserializer)?.clamp((*OPACITY.start()).into(), (*OPACITY.end()).into()) as u8)
}

fn is_solid(opacity: &u8) -> bool {
    opacity == OPACITY.end()
}

/// 행동력을 미리 알리는 기본 시간(분). 넘치기 전에 게임을 켤 여유를 둔다.
pub const STAMINA_MINUTES: i32 = 60;

fn is_usual_stamina(minutes: &i32) -> bool {
    *minutes == STAMINA_MINUTES
}

fn is_dark(theme: &Theme) -> bool {
    *theme == Theme::Dark
}

impl Default for Task {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            kind: TaskKind::Daily,
            is_optional: false,
            reset_time_override: None,
            biweekly_anchor: None,
            reset_weekday: None,
            reset_day: None,
            cutoff_minutes: None,
            start_date: None,
            end_date: None,
            end_time_override: None,
            source_key: None,
            source_url: None,
            video: None,
            video_edited: false,
            note: None,
            note_edited: false,
            done_at: None,
            target: 1,
            count: 0,
            counted_at: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Game {
    #[serde(alias = "id", deserialize_with = "json::text")]
    pub id: String,
    #[serde(alias = "presetId")]
    pub preset_id: Option<String>,
    #[serde(alias = "name", deserialize_with = "json::text")]
    pub name: String,

    /// 일일 초기화 시각 (HH:mm, 현지 시각). 주간 초기화도 같은 시각을 쓴다.
    #[serde(alias = "resetTime", deserialize_with = "json::text")]
    pub reset_time: String,
    #[serde(alias = "weeklyResetDay")]
    pub weekly_reset_day: Weekday,

    /// 월간 초기화 시각. 숙제가 날짜를 따로 정하지 않으면 매월 1일이다. 지정하지 않으면 일일 초기화 시각을 쓴다.
    #[serde(alias = "monthlyResetTime")]
    pub monthly_reset_time: Option<String>,

    /// 게임의 기본 격주 초기화 날짜. 개별 숙제의 기준일이 우선한다.
    #[serde(alias = "biweeklyAnchor")]
    pub biweekly_anchor: Option<DateTime>,
    #[serde(alias = "collapsed")]
    pub collapsed: bool,
    /// 잠시 쉬는 게임. 숙제와 기록은 그대로 두고 화면과 집계, 알림에서만 뺀다. 쉴 때만 저장한다.
    #[serde(alias = "paused", skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    /// 쉬던 게임을 저절로 꺼내는 날. 그날 0시부터 쉬지 않는 것으로 본다 (`Game::is_paused`). 없으면 직접 꺼낼 때까지 쉰다.
    #[serde(alias = "pausedUntil", skip_serializing_if = "Option::is_none")]
    pub paused_until: Option<DateTime>,
    /// 목록에는 두고 알리지 않는 게임. 껐을 때만 저장한다.
    #[serde(alias = "muted", skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// 템플릿에 새로 더한 숙제를 어디까지 보았는지. 그 뒤에 더한 것만 알린다.
    #[serde(alias = "templateSeen", skip_serializing_if = "Option::is_none")]
    pub template_seen: Option<DateTime>,
    /// 이미 넣은 리딤코드.
    #[serde(alias = "usedCodes", skip_serializing_if = "Vec::is_empty")]
    pub used_codes: Vec<String>,
    /// 행동력. 적어 둔 게임에만 있다.
    #[serde(alias = "stamina", skip_serializing_if = "Option::is_none")]
    pub stamina: Option<Stamina>,
    /// 직접 올린 아이콘. Base64로 적은 작은 PNG나 JPEG다 (`icon`). 없으면 템플릿의 그림이나 이름 첫 글자를 쓴다.
    #[serde(alias = "icon", skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(alias = "tasks")]
    pub tasks: Vec<Task>,
}

impl Default for Game {
    fn default() -> Self {
        Self {
            id: String::new(),
            preset_id: None,
            name: String::new(),
            reset_time: "05:00".into(),
            weekly_reset_day: Weekday::Monday,
            monthly_reset_time: None,
            biweekly_anchor: None,
            collapsed: false,
            paused: false,
            paused_until: None,
            muted: false,
            template_seen: None,
            used_codes: Vec::new(),
            stamina: None,
            icon: None,
            tasks: Vec::new(),
        }
    }
}

impl Game {
    /// 지금 쉬는 게임인지. 꺼낼 날이 되면 저장된 `paused`를 고치지 않아도 false다.
    pub fn is_paused(&self, now: DateTime) -> bool {
        self.paused && self.paused_until.is_none_or(|until| now < until.date())
    }

    /// 쉬던 게임이 저절로 돌아오는 때. 쉬지 않거나 날을 정하지 않았으면 None.
    pub fn resume_at(&self, now: DateTime) -> Option<DateTime> {
        self.paused_until.map(DateTime::date).filter(|_| self.is_paused(now))
    }

    /// 알림을 보내고 급하다고 표시해도 되는 게임인지.
    pub fn alerts_at(&self, now: DateTime) -> bool {
        !self.is_paused(now) && !self.muted
    }

    /// 꺼낼 날을 보지 않는다. 지금 시각을 알면 `alerts_at`을 쓴다.
    pub fn alerts(&self) -> bool {
        !self.paused && !self.muted
    }
}

/// 마지막으로 서버와 같았던 때의 게임. 로컬 편집과 함께 원자적으로 저장하며 접속 정보는 포함하지 않는다.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SyncCheckpoint {
    #[serde(alias = "serverId")]
    pub server_id: String,
    #[serde(alias = "games")]
    pub games: Vec<Game>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AppData {
    pub games: Vec<Game>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync_base: Option<SyncCheckpoint>,
    #[serde(serialize_with = "json::number")]
    pub left: Option<f64>,
    #[serde(serialize_with = "json::number")]
    pub top: Option<f64>,
    pub topmost: bool,
    pub hide_done: bool,
    pub hide_optional: bool,
    pub reminder_minutes: i32,
    /// 행동력이 가득 차기 몇 분 전에 미리 알릴지. 0이면 가득 찼을 때만 알린다. 기본값이 아닐 때만 저장한다.
    #[serde(skip_serializing_if = "is_usual_stamina")]
    pub stamina_minutes: i32,
    pub compact: bool,
    /// 위젯이 숙제 목록 대신 이벤트 달력을 보여 주는 중인지. 켰을 때만 저장한다.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub show_calendar: bool,
    /// 위젯이 게임 하나 대신 오늘 할 숙제를 모아 보여 주는 중인지. 켰을 때만 저장한다.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub show_today: bool,
    /// 새 리딤코드가 나와도 알리지 않는다. 껐을 때만 저장한다.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mute_codes: bool,
    /// 단축키로 위젯을 부르지 않는다. 껐을 때만 저장한다.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mute_hotkey: bool,
    /// 위젯의 불투명도(%). 비쳐 보이게 했을 때만 저장한다.
    #[serde(deserialize_with = "opacity", skip_serializing_if = "is_solid")]
    pub opacity: u8,
    /// 화면 색. 밝은 테마를 골랐을 때만 저장한다.
    #[serde(skip_serializing_if = "is_dark")]
    pub theme: Theme,
    /// 화면의 말. 고르지 않았으면 Windows의 표시 언어를 따르고 저장하지 않는다.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    /// 이 PC에서 게임을 실행할 파일 (게임 ID → 경로, `launch`). 밖에서 받은 데이터가 실행 파일을 정하지 못하게
    /// `Game`에 넣지 않고 서버에도 보내지 않는다.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub launch_paths: BTreeMap<String, String>,
    /// 이 PC에서 숙제를 대신 할 매크로의 실행 파일 (숙제 ID → 경로). `launch_paths`와 같은 까닭으로 `Task`에 넣지 않는다.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub task_launch_paths: BTreeMap<String, String>,
}

impl AppData {
    /// 없는 게임과 숙제의 실행 파일을 잊는다. 지워지는 길이 여럿이라 저장할 때마다 부른다.
    pub fn prune_launch_paths(&mut self) {
        let games = &self.games;
        self.launch_paths.retain(|id, _| games.iter().any(|game| game.id == *id));
        if !self.task_launch_paths.is_empty() {
            let tasks: HashSet<&str> = games.iter().flat_map(|game| &game.tasks).map(|task| task.id.as_str()).collect();
            self.task_launch_paths.retain(|id, _| tasks.contains(id.as_str()));
        }
    }
}

impl Default for AppData {
    fn default() -> Self {
        Self {
            games: Vec::new(),
            sync_base: None,
            left: None,
            top: None,
            topmost: false,
            hide_done: false,
            hide_optional: false,
            reminder_minutes: 30,
            stamina_minutes: STAMINA_MINUTES,
            compact: false,
            show_calendar: false,
            show_today: false,
            mute_codes: false,
            mute_hotkey: false,
            opacity: *OPACITY.end(),
            theme: Theme::Dark,
            language: None,
            launch_paths: BTreeMap::new(),
            task_launch_paths: BTreeMap::new(),
        }
    }
}

// 명령줄 도구가 모르는 항목을 조용히 버리지 않고 거부할 때 쓰는 이름표.
pub(crate) const APP_FIELDS: &[&str] = &[
    "Games",
    "SyncBase",
    "Left",
    "Top",
    "Topmost",
    "HideDone",
    "HideOptional",
    "ReminderMinutes",
    "StaminaMinutes",
    "Compact",
    "ShowCalendar",
    "ShowToday",
    "MuteCodes",
    "MuteHotkey",
    "Opacity",
    "Theme",
    "Language",
    "LaunchPaths",
    "TaskLaunchPaths",
];
pub(crate) const GAME_FIELDS: &[&str] = &[
    "Id",
    "PresetId",
    "Name",
    "ResetTime",
    "WeeklyResetDay",
    "MonthlyResetTime",
    "BiweeklyAnchor",
    "Collapsed",
    "Paused",
    "PausedUntil",
    "Muted",
    "TemplateSeen",
    "UsedCodes",
    "Stamina",
    "Icon",
    "Tasks",
];
pub(crate) const TASK_FIELDS: &[&str] = &[
    "Id",
    "Name",
    "Kind",
    "IsOptional",
    "ResetTimeOverride",
    "BiweeklyAnchor",
    "ResetWeekday",
    "ResetDay",
    "CutoffMinutes",
    "StartDate",
    "EndDate",
    "EndTimeOverride",
    "SourceKey",
    "SourceUrl",
    "Video",
    "VideoEdited",
    "Note",
    "NoteEdited",
    "DoneAt",
    "Target",
    "Count",
    "CountedAt",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::{Json, to_file_text, to_wire};

    fn names(text: &str) -> Vec<String> {
        let Json::Object(fields) = Json::parse(text).unwrap() else { panic!() };
        fields.into_iter().map(|(name, _)| name).collect()
    }

    #[test]
    fn 이름표가_실제_항목과_같다() {
        let day = Some(DateTime::day(2026, 12, 21));
        let task = Task {
            reset_weekday: Some(Weekday::Friday),
            reset_day: Some(15),
            cutoff_minutes: Some(20),
            start_date: day,
            end_date: day,
            end_time_override: Some("12:00".into()),
            source_key: Some("k".into()),
            source_url: Some("u".into()),
            video: Some("v".into()),
            video_edited: true,
            note: Some("n".into()),
            note_edited: true,
            ..Task::default()
        };
        let base = Some(SyncCheckpoint { server_id: "s".into(), games: vec![] });
        let data = AppData {
            sync_base: base,
            stamina_minutes: 0,
            show_calendar: true,
            show_today: true,
            mute_codes: true,
            mute_hotkey: true,
            opacity: 80,
            theme: Theme::Light,
            language: Some(Language::English),
            launch_paths: [("g".into(), "C:\\g.exe".into())].into(),
            task_launch_paths: [("t".into(), "C:\\t.lnk".into())].into(),
            ..AppData::default()
        };
        assert_eq!(names(&to_file_text(&task)), TASK_FIELDS);
        assert_eq!(serde_json::from_str::<Task>(&to_wire(&task)).unwrap(), task);
        // 쓰지 않는 항목은 적지 않아 이전 버전과 같은 모양이다.
        let plain = to_file_text(&Game { tasks: vec![Task::default()], ..Game::default() });
        for name in ["ResetWeekday", "ResetDay", "CutoffMinutes", "NoteEdited", "VideoEdited", "Paused"] {
            assert!(!plain.contains(&format!("\"{name}")), "{name}");
        }
        let stamina = Stamina { count: 1, max: 2, seconds: 3, at: DateTime::MIN };
        assert_eq!(names(&to_file_text(&stamina)), crate::stamina::FIELDS);
        let game = Game {
            paused: true,
            paused_until: day,
            muted: true,
            template_seen: day,
            used_codes: vec!["A".into()],
            stamina: Some(stamina),
            icon: Some("i".into()),
            ..Game::default()
        };
        assert_eq!(names(&to_file_text(&game)), GAME_FIELDS);
        assert_eq!(serde_json::from_str::<Game>(&to_wire(&game)).unwrap(), game);
        assert_eq!(names(&to_file_text(&data)), APP_FIELDS);
    }

    #[test]
    fn 파일과_동기화의_이름을_모두_읽는다() {
        let game = Game {
            id: "g".into(),
            name: "게임".into(),
            preset_id: Some("puzzle".into()),
            weekly_reset_day: Weekday::Friday,
            tasks: vec![Task { kind: TaskKind::Biweekly, target: 3, count: 2, ..Task::default() }],
            ..Game::default()
        };
        assert_eq!(serde_json::from_str::<Game>(&to_file_text(&game)).unwrap(), game);
        assert_eq!(serde_json::from_str::<Game>(&to_wire(&game)).unwrap(), game);
        assert!(to_wire(&game).contains(r#""weeklyResetDay":"Friday""#));
    }

    #[test]
    fn 정한_날_0시에_저절로_깨어난다() {
        let back = DateTime::day(2027, 1, 7);
        // 날짜만 쓴다. 시각이 붙어 있어도 그날 0시다.
        let game = Game { paused: true, paused_until: Some(back.plus(9 * crate::time::HOUR)), ..Game::default() };
        let state = |game: &Game, now| (game.is_paused(now), game.alerts_at(now), game.resume_at(now));
        assert_eq!(state(&game, back.plus(-1)), (true, false, Some(back)));
        assert_eq!(state(&game, back), (false, true, None));
        let quiet = Game { muted: true, ..game.clone() };
        assert_eq!(state(&quiet, back), (false, false, None));
        let forever = Game { paused_until: None, ..game.clone() };
        assert_eq!(state(&forever, DateTime::MAX), (true, false, None));
        // 쉬지 않는 게임에 남은 날짜는 아무 일도 하지 않는다.
        assert_eq!(state(&Game { paused: false, ..game }, back.plus(-1)), (false, true, None));
    }

    #[test]
    fn 이전_버전이_받던_값을_받는다() {
        let task: Task = serde_json::from_str(r#"{"Id":null,"Kind":"weekly","Target":-5}"#).unwrap();
        assert_eq!((task.id.as_str(), task.kind, task.target), ("", TaskKind::Weekly, 1));
        let task: Task = serde_json::from_str(r#"{"Kind":4}"#).unwrap();
        assert_eq!(task.kind, TaskKind::Season);
        assert!(serde_json::from_str::<Task>(r#"{"Kind":9}"#).is_err());
        assert!(serde_json::from_str::<Task>(r#"{"DoneAt":"어제"}"#).is_err());
    }
}
