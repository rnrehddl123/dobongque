//! 요청 본문의 항목. 모르는 항목과 겹친 항목을 거부하고, 적지 않은 항목은 지금 값을 유지한다.

use crate::home::request_id;
use dobongque_core::codes::RedeemCode;
use dobongque_core::json::Json;
use dobongque_core::ops::{GameOptions, TaskOptions};
use dobongque_core::stamina::{self, Stamina};
use dobongque_core::{DateTime, Game, Invalid, TaskKind, Weekday};

pub const GAME: &[&str] = &[
    "name",
    "resetTime",
    "weeklyResetDay",
    "monthlyResetTime",
    "biweeklyAnchor",
    "collapsed",
    "paused",
    "pausedUntil",
    "muted",
    "presetId",
    "icon",
];
pub const TASK: &[&str] = &[
    "name",
    "kind",
    "optional",
    "target",
    "resetTimeOverride",
    "biweeklyAnchor",
    "resetWeekday",
    "resetDay",
    "cutoffMinutes",
    "startDate",
    "endDate",
    "endTimeOverride",
    "sourceKey",
    "sourceUrl",
    "video",
    "note",
];
/// 템플릿. 만들 때는 `tasks`도 받는다.
pub const TEMPLATE: &[&str] = &["name", "resetTime", "weeklyResetDay", "monthlyResetTime", "biweeklyAnchor", "note"];
pub const NEW_TEMPLATE: &[&str] =
    &["name", "resetTime", "weeklyResetDay", "monthlyResetTime", "biweeklyAnchor", "note", "tasks"];
/// 템플릿을 조회한 모양 그대로 보낼 수 있게 `isOptional`도 받는다.
pub const TEMPLATE_TASK: &[&str] = &[
    "name",
    "kind",
    "optional",
    "isOptional",
    "target",
    "resetTimeOverride",
    "biweeklyAnchor",
    "resetWeekday",
    "resetDay",
    "cutoffMinutes",
    "sourceUrl",
    "video",
    "note",
];
/// 템플릿의 이벤트. 언제나 시즌 숙제다. 새로 넣을 때만 `sourceKey`를 받는다.
pub const TEMPLATE_EVENT: &[&str] = &[
    "name",
    "optional",
    "isOptional",
    "target",
    "resetTimeOverride",
    "startDate",
    "endDate",
    "endTimeOverride",
    "sourceUrl",
    "video",
    "note",
];

/// 관리자가 적는 리딤코드
pub const CODE: &[&str] = &["code", "rewards", "expires", "url", "verified"];

type Result<T> = std::result::Result<T, Invalid>;

pub struct Fields(Vec<(String, Json)>);

fn bad<T>(key: &str) -> Result<T> {
    Err(Invalid(format!("'{key}' 값을 확인하세요.")))
}

impl Fields {
    pub fn new(body: Json, allowed: &[&str]) -> Result<Self> {
        let Json::Object(fields) = body else { return Err(Invalid("JSON 형식을 확인하세요.".into())) };
        for (i, (name, _)) in fields.iter().enumerate() {
            if !allowed.contains(&name.as_str()) || fields[..i].iter().any(|(other, _)| other == name) {
                let allowed = allowed.join(", ");
                return Err(Invalid(format!(
                    "잘못되었거나 중복된 항목입니다. '{name}'. 쓸 수 있는 항목은 {allowed}입니다."
                )));
            }
        }
        Ok(Self(fields))
    }

    fn get(&self, key: &str) -> Option<&Json> {
        self.0.iter().find(|(name, _)| name == key).map(|(_, value)| value)
    }

    pub fn text(&self, key: &str, fallback: String) -> Result<String> {
        match self.get(key) {
            None => Ok(fallback),
            Some(Json::String(text)) => Ok(text.clone()),
            Some(_) => bad(key),
        }
    }

    /// 글자 목록. 적지 않았으면 None.
    pub fn texts(&self, key: &str) -> Result<Option<Vec<String>>> {
        let Some(value) = self.get(key) else { return Ok(None) };
        let Json::Array(items) = value else { return bad(key) };
        let text = |item: &Json| if let Json::String(text) = item { Ok(text.clone()) } else { bad(key) };
        items.iter().map(text).collect::<Result<_>>().map(Some)
    }

    /// 새 템플릿에 넣을 숙제들. 적지 않았으면 비어 있다.
    pub fn new_tasks(&self) -> Result<Vec<TaskOptions>> {
        let Some(value) = self.get("tasks") else { return Ok(vec![]) };
        let Json::Array(items) = value else { return bad("tasks") };
        let blank = || TaskOptions::new("", TaskKind::Daily);
        items.iter().map(|item| Self::new(item.clone(), TEMPLATE_TASK)?.task(blank())).collect()
    }

    pub fn nullable(&self, key: &str, fallback: Option<String>) -> Result<Option<String>> {
        match self.get(key) {
            None => Ok(fallback),
            Some(Json::Null) => Ok(None),
            Some(_) => self.text(key, String::new()).map(Some),
        }
    }

    /// 안에 든 객체. 적지 않았으면 None.
    pub fn object(&self, key: &str, allowed: &[&str]) -> Result<Option<Self>> {
        self.get(key).map(|value| Self::new(value.clone(), allowed)).transpose()
    }

    pub fn flag(&self, key: &str, fallback: Option<bool>) -> Result<bool> {
        match (self.get(key), fallback) {
            (Some(Json::Bool(value)), _) => Ok(*value),
            (None, Some(fallback)) => Ok(fallback),
            _ => bad(key),
        }
    }

    pub fn number(&self, key: &str, fallback: Option<i32>) -> Result<i32> {
        self.get(key).map_or(fallback, Json::as_i32).map_or_else(|| bad(key), Ok)
    }

    fn nullable_number(&self, key: &str, fallback: Option<i32>) -> Result<Option<i32>> {
        match self.get(key) {
            None => Ok(fallback),
            Some(Json::Null) => Ok(None),
            Some(_) => self.number(key, None).map(Some),
        }
    }

    /// 답을 받지 못하고 다시 보낸 요청을 알아보는 식별자. 적지 않아도 된다.
    pub fn request_id(&self) -> Result<Option<String>> {
        self.nullable("requestId", None)?.as_deref().map(request_id).transpose()
    }

    pub fn revision(&self, key: &str) -> Result<Option<i64>> {
        match self.get(key) {
            None => Ok(None),
            Some(Json::Number(n)) => n.as_i64().filter(|n| *n >= 0).map_or_else(|| bad(key), |n| Ok(Some(n))),
            _ => bad(key),
        }
    }

    fn day(&self, key: &str, fallback: Option<DateTime>) -> Result<Option<DateTime>> {
        match self.get(key) {
            None => Ok(fallback),
            Some(Json::Null) => Ok(None),
            Some(Json::String(text)) => DateTime::parse_day(text).map_or_else(|| bad(key), |day| Ok(Some(day))),
            Some(_) => bad(key),
        }
    }

    /// 적은 날까지 쓸 수 있으므로 다음 날 자정에 끝난다.
    pub fn code(&self) -> Result<RedeemCode> {
        let code = RedeemCode {
            code: self.text("code", String::new())?.trim().into(),
            rewards: self.text("rewards", String::new())?.trim().into(),
            verified: self.flag("verified", Some(true))?,
            added_at: None,
            expires_at: self.day("expires", None)?.map(|day| day.plus_days(1)),
            url: self.nullable("url", None)?,
            source: None,
        };
        code.check().map(|()| code)
    }

    /// `codes`에 든 리딤코드들. 꼭 있어야 한다.
    pub fn codes(&self) -> Result<Vec<RedeemCode>> {
        let Some(Json::Array(items)) = self.get("codes") else { return bad("codes") };
        items.iter().map(|item| Self::new(item.clone(), CODE)?.code()).collect()
    }

    /// 적지 않은 값은 지금 것을, 처음이면 그 게임에서 알려진 것을 쓴다.
    pub fn stamina(&self, game: &Game, now: DateTime) -> Result<Stamina> {
        let (old, (max, seconds)) = (game.stamina.as_ref(), stamina::defaults(game));
        let stamina = Stamina {
            count: self.number("count", old.map(|old| old.now(now)))?,
            max: self.number("max", max)?,
            seconds: self.number("seconds", seconds)?,
            at: now,
        };
        Ok(stamina.following(old))
    }

    fn choice<T>(&self, key: &str, fallback: T, parse: fn(&str) -> Option<T>) -> Result<T> {
        match self.get(key) {
            None => Ok(fallback),
            Some(Json::String(text)) => parse(text).map_or_else(|| bad(key), Ok),
            Some(_) => bad(key),
        }
    }

    fn weekday(&self, key: &str, fallback: Option<Weekday>) -> Result<Option<Weekday>> {
        match self.nullable(key, None)? {
            Some(text) => Weekday::from_name(&text).map_or_else(|| bad(key), |day| Ok(Some(day))),
            None if self.get(key).is_some() => Ok(None),
            None => Ok(fallback),
        }
    }

    /// 정한 날이 지나 이미 돌아온 게임은 보관 설정을 바꿀 때만 쉬지 않는 것으로 보고 고친다. 이름만 바꿀 때
    /// 만료된 값을 건드리면 오프라인에서 새로 정한 복귀일과 충돌할 수 있다.
    pub fn game(&self, mut g: GameOptions, now: DateTime) -> Result<GameOptions> {
        let touches_pause = self.get("paused").is_some() || self.get("pausedUntil").is_some();
        if touches_pause && g.paused_until.is_some_and(|until| until.date() <= now) {
            (g.paused, g.paused_until) = (false, None);
        }
        let paused = self.flag("paused", Some(g.paused))?;
        let until = self.day("pausedUntil", g.paused_until.filter(|_| g.paused))?;
        // 꺼내라고 적었으면 함께 보낸 날짜는 쓰지 않는다.
        let is_taken_out = self.get("paused").is_some() && !paused;
        let paused_until = until.filter(|_| !is_taken_out);
        if self.get("pausedUntil").is_some() && paused_until.is_some_and(|day| day.date() <= now.date()) {
            return Err(Invalid("돌아오는 날은 내일 이후로 입력하세요.".into()));
        }
        Ok(GameOptions {
            name: self.text("name", g.name)?,
            reset_time: self.text("resetTime", g.reset_time)?,
            weekly_reset_day: self.choice("weeklyResetDay", g.weekly_reset_day, Weekday::from_name)?,
            monthly_reset_time: self.nullable("monthlyResetTime", g.monthly_reset_time)?,
            biweekly_anchor: self.day("biweeklyAnchor", g.biweekly_anchor)?,
            collapsed: self.flag("collapsed", Some(g.collapsed))?,
            paused,
            paused_until,
            muted: self.flag("muted", Some(g.muted))?,
            preset_id: self.nullable("presetId", g.preset_id)?,
            icon: self.nullable("icon", g.icon)?,
        })
    }

    pub fn task(&self, t: TaskOptions) -> Result<TaskOptions> {
        Ok(TaskOptions {
            name: self.text("name", t.name)?,
            kind: self.choice("kind", t.kind, TaskKind::from_name)?,
            is_optional: self.flag("optional", Some(self.flag("isOptional", Some(t.is_optional))?))?,
            target: self.number("target", Some(t.target))?,
            reset_time_override: self.nullable("resetTimeOverride", t.reset_time_override)?,
            biweekly_anchor: self.day("biweeklyAnchor", t.biweekly_anchor)?,
            reset_weekday: self.weekday("resetWeekday", t.reset_weekday)?,
            reset_day: self.nullable_number("resetDay", t.reset_day)?,
            cutoff_minutes: self.nullable_number("cutoffMinutes", t.cutoff_minutes)?,
            start_date: self.day("startDate", t.start_date)?,
            end_date: self.day("endDate", t.end_date)?,
            end_time_override: self.nullable("endTimeOverride", t.end_time_override)?,
            source_key: self.nullable("sourceKey", t.source_key)?,
            source_url: self.nullable("sourceUrl", t.source_url)?,
            video: self.nullable("video", t.video)?,
            note: self.nullable("note", t.note)?,
        })
    }
}
