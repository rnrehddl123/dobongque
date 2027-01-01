//! 에이전트용 명령줄 도구. 결과는 stdout에, 오류는 stderr에 JSON 한 개로 쓴다.

mod api;
mod arguments;
mod help;

use arguments::Arguments;
use dobongque_core::candidates::{self, Owner};
use dobongque_core::json::{Json, to_ascii_wire, to_wire};
use dobongque_core::ops::{GameOptions, TaskOptions, WidgetSettings};
use dobongque_core::stamina::{self, Stamina, StaminaKind};
use dobongque_core::store::{Store, StoreError, decode};
use dobongque_core::templates::Templates;
use dobongque_core::{
    DateTime, Game, Homework, Invalid, Language, Task, TaskKind, Theme, Weekday, codes, icon, import,
};
use serde::Serialize;
use serde_json::json;
use std::error::Error;
use std::io::{IsTerminal, Write, stdout};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args = std::env::args_os().skip(1).map(|arg| arg.to_string_lossy().into_owned()).collect();
    // 받는 쪽이 먼저 닫혀도 이미 끝낸 저장이 실패로 보이지 않게 한다.
    match run(args) {
        Ok(output) => {
            let _ = writeln!(stdout(), "{output}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "{}", to_ascii_wire(&json!({ "error": e.to_string() })));
            ExitCode::FAILURE
        }
    }
}

/// 화면에는 한글을 그대로, 파이프에는 이스케이프해서 쓴다. PowerShell 5의 파이프는 시스템 코드 페이지를 쓸 수 있다.
fn text<T: Serialize>(value: T) -> String {
    if stdout().is_terminal() { to_wire(&value) } else { to_ascii_wire(&value) }
}

/// 이미 만들어진 JSON을 `text`와 같은 모양으로 쓴다. 한글은 글자 값 안에만 있다.
fn escaped(json: String) -> String {
    if stdout().is_terminal() || json.is_ascii() {
        return json;
    }
    let mut units = [0; 2];
    json.chars().fold(String::with_capacity(json.len() * 2), |mut text, c| {
        if c.is_ascii() {
            text.push(c);
        } else {
            c.encode_utf16(&mut units).iter().for_each(|unit| text += &format!("\\u{unit:04x}"));
        }
        text
    })
}

fn run(args: Vec<String>) -> Result<String, Box<dyn Error>> {
    let mut a = Arguments::read(args)?;
    let command = std::mem::take(&mut a.command);
    let store = Store::new(a.data_path.take().map_or_else(Store::default_path, Into::into)).map_err(StoreError::Io)?;
    let (result, saved) = match command.as_str() {
        "--help" => {
            a.finish()?;
            (text(help::HELP), false)
        }
        "presets" => {
            a.finish()?;
            (text(&Templates::load(store.path()).games), false)
        }
        "api" => api::call(&mut a, store.path())?,
        _ => {
            let (mut data, version) = store.load_strict()?;
            let templates = Templates::load(store.path());
            let (result, changed) =
                execute(&command, &mut a, &store, &mut Homework::open_with(&mut data, &templates)?)?;
            a.finish()?;
            let saved = changed && !a.dry_run;
            if saved {
                store.save(&mut data, Some(version))?;
            }
            (result, saved)
        }
    };
    Ok(format!(r#"{{"result":{result},"dryRun":{},"saved":{saved}}}"#, a.dry_run))
}

#[derive(Serialize)]
struct Show {
    games: Vec<Json>,
    #[serde(flatten)]
    settings: WidgetSettings,
}

/// 숙제와 이 PC에서 대신 할 매크로. 실행 파일은 숙제에 저장하지 않으므로 보여 줄 때만 붙인다.
#[derive(Serialize)]
struct ShowTask<'a> {
    #[serde(flatten)]
    task: &'a Task,
    #[serde(skip_serializing_if = "Option::is_none")]
    launch: Option<&'a str>,
}

#[derive(Serialize)]
struct Put<'a> {
    created: bool,
    changed: bool,
    task: ShowTask<'a>,
}

/// 적어 둔 행동력으로 계산한 지금 값.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ShowStamina {
    kind: Option<StaminaKind>,
    stamina: Option<NowStamina>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NowStamina {
    count: i32,
    max: i32,
    seconds: i32,
    full_at: DateTime,
    /// `--goal`까지 차는 때
    #[serde(skip_serializing_if = "Option::is_none")]
    goal_at: Option<DateTime>,
    at: DateTime,
}

fn show_stamina(game: &Game, goal: Option<i32>, now: DateTime) -> Result<String, Invalid> {
    let mine = game.stamina.as_ref();
    let goal_at = goal.and_then(|goal| mine?.reaches(goal));
    if let (Some(goal), None) = (goal, goal_at) {
        return Err(Invalid(match mine {
            Some(mine) => format!("{goal}까지는 저절로 차지 않습니다. '--goal'은 최대 {}까지 입력하세요.", mine.max),
            None => "적어 둔 행동력이 없습니다. '--count'로 먼저 적으세요.".into(),
        }));
    }
    let read = |s: &Stamina| {
        let (count, full_at) = (s.now(now), s.full_at());
        NowStamina { count, max: s.max, seconds: s.seconds, full_at, goal_at, at: s.at }
    };
    Ok(text(ShowStamina { kind: stamina::kind(game.preset_id.as_deref()), stamina: mine.map(read) }))
}

/// 결과의 JSON과, 저장할 것이 있는지.
fn execute(
    command: &str,
    a: &mut Arguments,
    store: &Store,
    ops: &mut Homework,
) -> Result<(String, bool), Box<dyn Error>> {
    let now = DateTime::now();
    Ok(match command {
        "show" => (
            text(Show {
                games: ops.games().iter().map(|game| show_game(ops, game)).collect(),
                settings: ops.settings(),
            }),
            false,
        ),
        "status" => (text(ops.status(now, a.take("--game").as_deref(), a.flag("--undone"))?), false),
        "events" => (text(ops.events(now, a.take("--game").as_deref(), a.month()?)?), false),
        "events-export" => {
            let (path, game, undone) = (a.require("--ics")?, a.take("--game"), a.flag("--undone"));
            let calendar = ops.calendar(now, game.as_deref(), undone)?;
            // 잘못 적은 옵션이 있으면 파일을 쓰기 전에 알린다.
            a.finish()?;
            let failed = |e| match e {
                StoreError::Io(e) => Invalid(format!("달력 파일을 쓸 수 없습니다. {e}")),
                other => Invalid(other.to_string()),
            };
            if a.dry_run {
                store.check_export(path.as_ref()).map_err(failed)?;
            } else {
                store.export(path.as_ref(), calendar.as_bytes()).map_err(failed)?;
            }
            // 시작하기 전에 끝나서 달력에 넣지 못한 일정. 고칠 수 있게 알려 준다.
            let skipped: Vec<_> =
                ops.events(now, game.as_deref(), None)?.into_iter().filter(|e| e.is_skipped(undone)).collect();
            let events = calendar.matches("BEGIN:VEVENT").count();
            (text(json!({ "file": path, "events": events, "skipped": skipped })), false)
        }
        "events-read" => {
            let path = a.require("--ics")?;
            let owner = match (a.take("--game"), a.take("--preset")) {
                (Some(id), None) => Owner::Game(ops.game(&id)?.id.clone()),
                (None, Some(id)) => Owner::Preset(Templates::load(store.path()).find(&id)?.id.clone()),
                _ => return Err("'--game'과 '--preset' 중 하나만 지정하세요.".into()),
            };
            let wanted = a.take("--category").unwrap_or_default();
            let wanted: Vec<_> = wanted.split(',').map(str::trim).filter(|name| !name.is_empty()).collect();
            let bytes = std::fs::read(path).map_err(|e| Invalid(format!("달력 파일을 읽을 수 없습니다. {e}")))?;
            (text(candidates::read(&decode(&bytes)?, &owner, &wanted, now)?), false)
        }
        "event-put" => {
            let game = match (a.take("--game"), a.take("--preset")) {
                (Some(id), None) => id,
                (None, Some(id)) => match ops.preset_game(&id) {
                    Some(game) => game.id.clone(),
                    None => return Err(format!("프리셋 '{id}'에 연결된 게임이 없습니다.").into()),
                },
                _ => return Err("'--game'과 '--preset' 중 하나만 지정하세요.".into()),
            };
            let key = a.require("--key")?;
            let put = ops.put_event(&game, &key, |current| read_event(a, current), now)?;
            let task = show_task(ops, ops.task(&put.task_id)?);
            (text(Put { created: put.created, changed: put.changed, task }), put.changed)
        }
        "events-import" => {
            let result = import::apply(ops, &read_list(a)?, now)?;
            (text(&result), result.created + result.updated > 0)
        }
        "tasks-import" => {
            let result = import::apply_tasks(ops, &read_list(a)?, now)?;
            (text(&result), result.created + result.updated > 0)
        }
        "preset-add" => (text(ops.add_preset(&a.require("--preset")?)?), true),
        "upgrade" => {
            let changed = ops.upgrade(a.take("--game").as_deref())?;
            (text(json!({ "changed": changed })), changed > 0)
        }
        "game-add" => {
            let options = GameOptions::new(a.require("--name")?);
            let id = ops.add_game(read_game(a, options, now)?)?.id.clone();
            (text(show_game(ops, ops.game(&id)?)), true)
        }
        "game-edit" => {
            let id = a.require("--game")?;
            a.require_changes()?;
            let options = read_game(a, ops.game(&id)?.into(), now)?;
            ops.update_game(&id, options)?;
            if let Some(path) = a.take("--launch") {
                ops.set_launch_path(&id, (path != "none").then_some(&path))?;
            }
            (text(show_game(ops, ops.game(&id)?)), true)
        }
        "game-move" => {
            let (id, index) = (a.require("--game")?, a.int("--index", None)?);
            ops.move_game(&id, index)?;
            (text(json!({ "id": id, "index": index })), true)
        }
        "game-remove" => (text(json!({ "id": ops.remove_game(&a.require("--game")?)?.id })), true),
        "task-add" => {
            let (game, name) = (a.require("--game")?, a.require("--name")?);
            let options = read_task(a, TaskOptions::new(name, TaskKind::Daily))?;
            let id = ops.add_task(&game, options)?.id.clone();
            (text(show_task(ops, ops.task(&id)?)), true)
        }
        "task-edit" => {
            let id = a.require("--task")?;
            a.require_changes()?;
            let options = read_task(a, ops.task(&id)?.into())?;
            ops.update_task(&id, options, now)?;
            if let Some(path) = a.take("--launch") {
                ops.set_task_launch_path(&id, (path != "none").then_some(&path))?;
            }
            (text(show_task(ops, ops.task(&id)?)), true)
        }
        "task-move" => {
            let (id, index) = (a.require("--task")?, a.int("--index", None)?);
            ops.move_task(&id, index)?;
            (text(json!({ "id": id, "index": index })), true)
        }
        "task-remove" => (text(json!({ "id": ops.remove_task(&a.require("--task")?)?.task.id })), true),
        "count" => {
            let id = a.require("--task")?;
            ops.set_count(&id, a.int("--value", None)?, now)?;
            (text(show_task(ops, ops.task(&id)?)), true)
        }
        "mark" => {
            let done = a.bool("--done", None)?;
            match a.take("--task") {
                Some(id) => {
                    ops.set_done(&id, done, now)?;
                    (text(show_task(ops, ops.task(&id)?)), true)
                }
                None => {
                    let changed = ops.mark_game(&a.require("--game")?, done, now, a.flag("--important-only"))?;
                    (text(json!({ "changed": changed })), changed > 0)
                }
            }
        }
        "codes" => (text(ops.codes(a.take("--game").as_deref(), a.flag("--unused"), now)?), false),
        "code-use" => {
            let (game, code) = (a.require("--game")?, a.require("--code")?);
            let used = a.bool("--used", Some(true))?;
            let changed = codes::is_used(ops.game(&game)?, &code) != used;
            ops.use_code(&game, &code, used)?;
            (text(json!({ "game": game, "code": code, "used": used, "changed": changed })), changed)
        }
        "stamina" => {
            let id = a.require("--game")?;
            let game = ops.game(&id)?;
            let goal = a.has("--goal").then(|| a.int("--goal", None)).transpose()?;
            if !a.has_options() {
                (show_stamina(game, goal, now)?, false)
            } else if a.flag("--clear") {
                let had = game.stamina.is_some();
                (show_stamina(ops.set_stamina(&id, None)?, goal, now)?, had)
            } else {
                let (old, (max, seconds)) = (game.stamina.as_ref(), stamina::defaults(game));
                let stamina = Stamina {
                    count: a.int("--count", old.map(|old| old.now(now)))?,
                    max: a.int("--max", max)?,
                    seconds: a.int("--seconds", seconds)?,
                    at: now,
                };
                let stamina = stamina.following(old);
                (show_stamina(ops.set_stamina(&id, Some(stamina))?, goal, now)?, true)
            }
        }
        "settings" if !a.has_options() => (text(ops.settings()), false),
        "settings" => {
            let s = ops.settings();
            let settings = WidgetSettings {
                left: a.position("--left", s.left)?,
                top: a.position("--top", s.top)?,
                topmost: a.bool("--topmost", Some(s.topmost))?,
                hide_done: a.bool("--hide-done", Some(s.hide_done))?,
                hide_optional: a.bool("--hide-optional", Some(s.hide_optional))?,
                reminder_minutes: a.int("--reminder", Some(s.reminder_minutes))?,
                stamina_minutes: a.int("--stamina-alert", Some(s.stamina_minutes))?,
                compact: a.bool("--compact", Some(s.compact))?,
                code_alerts: a.bool("--code-alerts", Some(s.code_alerts))?,
                hotkey: a.bool("--hotkey", Some(s.hotkey))?,
                // 범위는 저장할 때 본다. u8에 들어가지 않는 값도 같은 말로 거절하게 한다.
                opacity: a.int("--opacity", Some(s.opacity.into()))?.try_into().unwrap_or(0),
                theme: a.choice("--theme", s.theme, Theme::ALL, Theme::name)?,
                language: a.choice(
                    "--language",
                    s.language,
                    &[None, Some(Language::Korean), Some(Language::English)],
                    |language| language.map_or("none", Language::name),
                )?,
            };
            (text(ops.update_settings(settings)?), true)
        }
        _ => return Err(format!("알 수 없는 명령 '{command}'입니다. --help로 사용법을 확인하세요.").into()),
    })
}

/// 한꺼번에 넣을 일정이나 숙제의 파일
fn read_list(a: &mut Arguments) -> Result<Json, Box<dyn Error>> {
    let bytes = std::fs::read(a.require("--file")?).map_err(StoreError::Io)?;
    Json::parse(&decode(&bytes)?).map_err(|_| "가져올 파일의 JSON 형식을 확인하세요.".into())
}

fn show_task<'a>(ops: &'a Homework, task: &'a Task) -> ShowTask<'a> {
    ShowTask { task, launch: ops.task_launch_path(&task.id) }
}

/// 게임에 저장하지 않는 이 PC의 실행 파일을 게임과 숙제에 붙인다. 아이콘은 길기만 하므로 그림 대신 버전을 보인다.
fn show_game(ops: &Homework, game: &Game) -> Json {
    let shown = Game { icon: game.icon.as_deref().map(icon::version), ..game.clone() };
    let mut shown = Json::parse(&to_wire(&shown)).expect("방금 쓴 JSON이다");
    let attach = |to: &mut Json, path: Option<&str>| {
        if let (Json::Object(fields), Some(path)) = (to, path) {
            fields.push(("launch".into(), Json::String(path.into())));
        }
    };
    if let Json::Object(fields) = &mut shown
        && let Some((_, Json::Array(tasks))) = fields.iter_mut().find(|(name, _)| name == "tasks")
    {
        for (to, task) in tasks.iter_mut().zip(&game.tasks) {
            attach(to, ops.task_launch_path(&task.id));
        }
    }
    attach(&mut shown, ops.launch_path(&game.id));
    shown
}

/// 옵션에는 그림 파일의 경로를 적는다. 적지 않으면 지금 것을 그대로 둔다.
fn read_icon(a: &mut Arguments, now: Option<String>) -> Result<Option<String>, Invalid> {
    let Some(path) = a.take("--icon") else { return Ok(now) };
    if path == "none" {
        return Ok(None);
    }
    let bytes = std::fs::read(&path).map_err(|e| Invalid(format!("아이콘 파일을 읽을 수 없습니다. {e}")))?;
    icon::write(bytes).map(Some)
}

/// 쉬는지와 꺼낼 날. 날을 정하면 쉬게 하고, 꺼내면 날도 지운다.
fn read_pause(a: &mut Arguments, g: &GameOptions, now: DateTime) -> Result<(bool, Option<DateTime>), Invalid> {
    if !a.has("--paused") && !a.has("--paused-until") {
        return Ok((g.paused, g.paused_until));
    }
    let is_over = |day: DateTime| day.date() <= now.date();
    // 꺼낼 날이 지난 게임은 보관 설정을 바꿀 때 쉬지 않는 것으로 보고 고친다 (서버의 `Fields::game`과 같다). 지난 날짜가 남으면
    // 다시 쉬게 해도 바로 깨어나고, 날짜만 지우면 거꾸로 다시 쉬게 된다.
    let was = if g.paused_until.is_some_and(is_over) { (false, None) } else { (g.paused, g.paused_until) };
    let paused = a.has("--paused").then(|| a.bool("--paused", None)).transpose()?;
    if !a.has("--paused-until") {
        return Ok(match paused {
            None => was,
            Some(paused) => (paused, was.1.filter(|_| paused)),
        });
    }
    let until = a.date("--paused-until", None, "'--paused-until' 값")?;
    match (until, paused) {
        (Some(_), Some(false)) => Err(Invalid("'--paused false'와 꺼낼 날을 함께 지정할 수 없습니다.".into())),
        (Some(day), _) if is_over(day) => Err(Invalid("'--paused-until'에는 오늘보다 뒤의 날짜를 입력하세요.".into())),
        (Some(_), _) => Ok((true, until)),
        (None, _) => Ok((paused.unwrap_or(was.0), None)),
    }
}

fn read_game(a: &mut Arguments, g: GameOptions, now: DateTime) -> Result<GameOptions, Invalid> {
    let (paused, paused_until) = read_pause(a, &g, now)?;
    Ok(GameOptions {
        name: a.take("--name").unwrap_or(g.name),
        reset_time: a.take("--reset").unwrap_or(g.reset_time),
        weekly_reset_day: a.choice("--weekday", g.weekly_reset_day, Weekday::ALL, Weekday::name)?,
        monthly_reset_time: a.nullable("--monthly", g.monthly_reset_time),
        biweekly_anchor: a.anchor(g.biweekly_anchor)?,
        collapsed: a.bool("--collapsed", Some(g.collapsed))?,
        paused,
        paused_until,
        muted: a.bool("--muted", Some(g.muted))?,
        preset_id: a.nullable("--preset", g.preset_id),
        icon: read_icon(a, g.icon)?,
    })
}

fn read_task(a: &mut Arguments, t: TaskOptions) -> Result<TaskOptions, Invalid> {
    let kind = a.choice("--kind", t.kind, TaskKind::ALL, TaskKind::name)?;
    let biweekly_anchor = a.anchor(t.biweekly_anchor)?;
    let source_key = a.nullable("--key", t.source_key.clone());
    let days: Vec<_> = std::iter::once(None).chain(Weekday::ALL.iter().copied().map(Some)).collect();
    let reset_weekday = a.choice("--weekday", t.reset_weekday, &days, |day| day.map_or("none", Weekday::name))?;
    let reset_day = a.nullable_int("--day", t.reset_day)?;
    let cutoff_minutes = a.nullable_int("--cutoff", t.cutoff_minutes)?;
    Ok(TaskOptions { kind, biweekly_anchor, reset_weekday, reset_day, cutoff_minutes, source_key, ..read_event(a, t)? })
}

/// 키로 넣는 일정은 주기와 키를 따로 받지 않는다. 새로 만들 때는 시즌 숙제가 된다.
fn read_event(a: &mut Arguments, t: TaskOptions) -> Result<TaskOptions, Invalid> {
    Ok(TaskOptions {
        name: a.take("--name").unwrap_or(t.name),
        is_optional: a.bool("--optional", Some(t.is_optional))?,
        target: a.int("--target", Some(t.target))?,
        reset_time_override: a.nullable("--reset", t.reset_time_override),
        start_date: a.date("--start", t.start_date, "시작일")?,
        end_date: a.date("--end", t.end_date, "종료일")?,
        end_time_override: a.nullable("--end-time", t.end_time_override),
        source_url: a.nullable("--url", t.source_url),
        video: a.nullable("--video", t.video),
        note: a.nullable("--note", t.note),
        ..t
    })
}
