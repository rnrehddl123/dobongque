//! 웹 화면과 에이전트가 보는 상태. 날짜 계산과 횟수 만료를 서버가 끝내서 보낸다.

use crate::accounts::Account;
use crate::home::Database;
use dobongque_core::codes::{self, RedeemCode};
use dobongque_core::icon;
use dobongque_core::import::ImportResult;
use dobongque_core::json::to_wire;
use dobongque_core::removed::Removed;
use dobongque_core::stamina::{self, Stamina, StaminaKind};
use dobongque_core::templates::Templates;
use dobongque_core::{DateTime, Game, Task, TaskKind, Weekday, clock};
use serde::{Serialize, Serializer};

/// 한국 시각에 +09:00을 붙인다.
#[derive(Clone, Copy)]
pub struct Korean(pub DateTime);

impl Serialize for Korean {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&format_args!("{}+09:00", self.0))
    }
}

/// 상태에 붙여 돌려주는 처리 결과.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Import(ImportResult),
    /// 지운 숙제. 그대로 `POST /api/tasks/restore`에 보내면 되살아난다.
    Removed(Vec<Removed>),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct State<'a> {
    account_id: &'a str,
    revision: i64,
    now: Korean,
    /// 템플릿의 버전. 달라졌으면 `GET /api/presets`를 다시 읽는다.
    templates: &'a str,
    /// 템플릿을 고칠 수 있는 계정인지
    admin: bool,
    games: Vec<GameState<'a>>,
    #[serde(flatten)]
    outcome: Option<&'a Outcome>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GameState<'a> {
    id: &'a str,
    name: &'a str,
    preset_id: Option<&'a str>,
    reset_time: &'a str,
    weekly_reset_day: Weekday,
    monthly_reset_time: Option<&'a str>,
    biweekly_anchor: Option<DateTime>,
    done: usize,
    total: usize,
    next_daily_reset: Korean,
    /// 잠시 쉬는 게임. 오늘의 집계와 알림에서 빠진다.
    paused: bool,
    /// 쉬는 게임이 저절로 돌아오는 날. 쉬지 않거나 정하지 않았으면 null
    paused_until: Option<DateTime>,
    /// 목록에는 두고 알리지 않는 게임
    muted: bool,
    /// 이 게임을 가져간 뒤 템플릿에 더해진 숙제의 이름
    new_tasks: Vec<&'a str>,
    /// 지금 쓸 수 있는 리딤코드. 이미 쓴 것도 들어 있다.
    codes: Vec<CodeState<'a>>,
    /// 게임 안에서 코드를 넣는 곳. 모르면 null
    code_help: Option<&'static str>,
    /// 적어 두지 않았으면 null
    stamina: Option<StaminaState>,
    /// 이 게임에서 부르는 이름과 알려진 값. 행동력이 없는 게임이면 null
    stamina_kind: Option<StaminaKind>,
    /// 올린 아이콘의 버전. 그림은 `GET /api/games/{id}/icon`에서 받는다. 올리지 않았으면 null
    icon: Option<String>,
    tasks: Vec<TaskState<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CodeState<'a> {
    code: &'a str,
    rewards: &'a str,
    verified: bool,
    used: bool,
    expires_at: Option<Korean>,
    /// 코드를 넣는 웹 페이지. 게임 안에서만 넣으면 null
    url: Option<String>,
    /// 서버가 모아 온 사이트의 이름. 관리자가 적은 것이면 null
    source: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StaminaState {
    /// 지금 값. `saved`는 적어 둔 값, `at`은 그 값을 세기 시작한 때다.
    count: i32,
    max: i32,
    seconds: i32,
    full_at: Korean,
    saved: i32,
    at: Korean,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskState<'a> {
    id: &'a str,
    name: &'a str,
    kind: TaskKind,
    kind_label: &'static str,
    optional: bool,
    target: i32,
    count: i32,
    done: bool,
    next_reset: Option<Korean>,
    /// 게임의 일일 초기화를 그대로 따르는 일일 숙제만 false다. 화면은 그런 숙제에 남은 시간을 따로 적지 않는다.
    own_reset: bool,
    /// 이 숙제만 따로 둔 초기화 시각(HH:mm). 게임 설정을 따르면 null
    reset_time_override: Option<&'a str>,
    biweekly_anchor: Option<DateTime>,
    /// 이 숙제만 따로 둔 주간 초기화 요일과 월간 초기화 날짜. 게임 설정이나 매월 1일을 따르면 null
    reset_weekday: Option<Weekday>,
    reset_day: Option<i32>,
    /// 초기화보다 몇 분 먼저 입장이 막히는지. 그대로 초기화까지 할 수 있으면 null
    cutoff_minutes: Option<i32>,
    /// 입장이 막히는 시각. 지난 뒤에도 초기화될 때까지 그대로다. `cutoffMinutes`가 없으면 null
    deadline: Option<Korean>,
    /// 못 끝낸 채 입장이 막혀 초기화를 기다리는지
    past_cutoff: bool,
    /// 시작 전이거나 끝난 시즌 숙제는 false이고 집계에서 빠진다.
    active: bool,
    due_today: bool,
    days_left: Option<i32>,
    ending_soon: bool,
    starts_at: Option<Korean>,
    ends_at: Option<Korean>,
    /// 끝나는 시각만 따로 둔 것(HH:mm). 시작하는 시각과 같으면 null
    end_time_override: Option<&'a str>,
    /// 시작하기 전에 끝나서 달력에 올리지 않는 일정. 기간을 고쳐야 한다.
    reversed: bool,
    key: Option<&'a str>,
    url: Option<&'a str>,
    /// 공략 영상 등의 주소
    video: Option<&'a str>,
    /// 직접 남긴 노트. 여러 줄일 수 있다.
    note: Option<&'a str>,
    /// 지금 횟수를 적은 요청의 `requestId`. 그 뒤에 다른 기기나 버튼이 횟수를 바꿨으면 없다.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_request_id: Option<&'a str>,
}

pub fn state(db: &Database, templates: &Templates, account: &Account, outcome: Option<&Outcome>) -> String {
    let now = DateTime::now_in_korea();
    let state = |g| GameState {
        new_tasks: templates.fresh(&db.games, g).iter().map(|t| t.name.as_str()).collect(),
        codes: templates.codes(g, now).map(|code| code_state(g, code)).collect(),
        ..game_state(db, g, now)
    };
    let games = db.games.iter().map(state).collect();
    to_wire(&State {
        account_id: account.uid(),
        revision: db.revision,
        now: Korean(now),
        templates: &templates.version,
        admin: account.admin,
        games,
        outcome,
    })
}

fn game_state<'a>(db: &'a Database, g: &'a Game, now: DateTime) -> GameState<'a> {
    let request = |t: &Task| db.task_count_ops.get(&t.id).map(String::as_str);
    let task = |t| TaskState { last_request_id: request(t), ..task_state(g, t, now) };
    let tasks: Vec<_> = g.tasks.iter().map(task).collect();
    let main = || tasks.iter().filter(|t| !t.optional && t.active);
    let daily = g.tasks.iter().filter(|t| t.kind == TaskKind::Daily).map(|t| clock::next_reset(g, t, now)).min();
    GameState {
        id: &g.id,
        name: &g.name,
        preset_id: g.preset_id.as_deref(),
        reset_time: &g.reset_time,
        weekly_reset_day: g.weekly_reset_day,
        monthly_reset_time: g.monthly_reset_time.as_deref(),
        biweekly_anchor: g.biweekly_anchor,
        done: main().filter(|t| t.done).count(),
        total: main().count(),
        next_daily_reset: Korean(daily.unwrap_or_else(|| clock::next_reset_of(g, TaskKind::Daily, now))),
        paused: g.is_paused(now),
        paused_until: g.resume_at(now),
        muted: g.muted,
        new_tasks: vec![],
        codes: vec![],
        code_help: codes::how_to_enter(g.preset_id.as_deref()),
        stamina: g.stamina.as_ref().map(|s| stamina_state(s, now)),
        stamina_kind: stamina::kind(g.preset_id.as_deref()),
        icon: g.icon.as_deref().map(icon::version),
        tasks,
    }
}

fn code_state<'a>(g: &Game, code: &'a RedeemCode) -> CodeState<'a> {
    CodeState {
        code: &code.code,
        rewards: &code.rewards,
        verified: code.verified,
        used: codes::is_used(g, &code.code),
        expires_at: code.expires_at.map(Korean),
        url: codes::redeem_url(g.preset_id.as_deref(), code),
        source: code.source.as_deref(),
    }
}

fn stamina_state(s: &Stamina, now: DateTime) -> StaminaState {
    let (full_at, at) = (Korean(s.full_at()), Korean(s.at));
    StaminaState { count: s.now(now), max: s.max, seconds: s.seconds, full_at, saved: s.count, at }
}

fn task_state<'a>(g: &Game, t: &'a Task, now: DateTime) -> TaskState<'a> {
    let count = clock::current_count(g, t, now);
    let next = clock::next_reset(g, t, now);
    // 시즌 숙제는 끝나는 시각이 곧 마감이라 입장 마감을 쓰지 않는다.
    let closes = t.cutoff_minutes.is_some() && t.kind != TaskKind::Season && next != DateTime::MAX;
    TaskState {
        id: &t.id,
        name: &t.name,
        kind: t.kind,
        kind_label: t.kind.label(),
        optional: t.is_optional,
        target: t.target,
        count,
        done: count >= t.target,
        next_reset: (next != DateTime::MAX).then_some(Korean(next)),
        own_reset: clock::has_own_reset(g, t, now),
        reset_time_override: t.reset_time_override.as_deref(),
        biweekly_anchor: t.biweekly_anchor,
        reset_weekday: t.reset_weekday,
        reset_day: t.reset_day,
        cutoff_minutes: t.cutoff_minutes,
        deadline: closes.then(|| Korean(clock::effective_deadline(g, t, now))),
        past_cutoff: clock::is_past_cutoff(g, t, now),
        active: clock::is_active(g, t, now),
        due_today: clock::is_due_today(g, t, now),
        days_left: clock::season_days_left(g, t, now),
        ending_soon: clock::is_ending_soon(g, t, now),
        starts_at: clock::season_start(g, t).map(Korean),
        ends_at: clock::season_end(g, t).map(Korean),
        end_time_override: t.end_time_override.as_deref(),
        reversed: clock::is_reversed(g, t),
        key: t.source_key.as_deref(),
        url: t.source_url.as_deref(),
        video: t.video.as_deref(),
        note: t.note.as_deref(),
        last_request_id: None,
    }
}
