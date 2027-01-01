//! 화면의 말 고르기. 고른 적이 없으면 Windows의 표시 언어를 따른다. 한국어가 아니면 영어다.

use dobongque_core::Language;
pub use dobongque_core::lang::{current, set};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

/// 고른 언어. `None`은 고르지 않은 것이다.
pub fn chosen(language: Option<Language>) -> Language {
    language.unwrap_or_else(|| of_windows(unsafe { GetUserDefaultUILanguage() }))
}

fn of_windows(id: u16) -> Language {
    // 아래 10비트가 지역을 뺀 언어다.
    const KOREAN: u16 = 0x12;
    if id & 0x3FF == KOREAN { Language::Korean } else { Language::English }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{Field, FormAction, Menu};
    use crate::forms::{CodesForm, Form, GameForm, PresetForm, RemoveForm, ServerForm, StaminaForm, TaskForm};
    use crate::macros::{End, Report};
    use crate::menu::{self, OpenMenu};
    use crate::state::{State, SyncStatus, Update};
    use crate::ui::{Frame, Tools};
    use crate::view::{self, Look};
    use dobongque_core::codes::RedeemCode;
    use dobongque_core::stamina::Stamina;
    use dobongque_core::templates::Templates;
    use dobongque_core::time::{DAY, HOUR};
    use dobongque_core::version::Version;
    use dobongque_core::{AppData, DateTime, Game, Task, TaskKind};
    use std::collections::HashSet;
    use std::sync::Arc;

    /// 이름을 모두 영어로 적은 숙제. 한국어가 보이면 위젯이 적은 것이다.
    fn english_state(now: DateTime) -> State {
        let mut templates = Templates::built_in().clone();
        for (i, game) in templates.games.iter_mut().enumerate() {
            (game.name, game.note) = (format!("Game {i}"), None);
            game.tasks.iter_mut().enumerate().for_each(|(i, task)| task.name = format!("Task {i}"));
            game.events.clear();
            let code = |code: &str, verified| RedeemCode {
                code: code.into(),
                rewards: "Gems x100".into(),
                verified,
                added_at: None,
                expires_at: verified.then_some(now.date().plus_days(8)),
                url: verified.then(|| "https://example.com".into()),
                source: verified.then(|| "example.com".into()),
            };
            game.codes = vec![code("ONE", true), code("TWO", false)];
        }
        let task = |id: &str, kind, target| Task { id: id.into(), name: id.into(), kind, target, ..Task::default() };
        let day = |by: i64| Some(now.date().plus_days(by));
        let season =
            |id: &str, from, to| Task { start_date: day(from), end_date: day(to), ..task(id, TaskKind::Season, 1) };
        let tasks = vec![
            task("daily", TaskKind::Daily, 1),
            task("weekly", TaskKind::Weekly, 3),
            task("monthly", TaskKind::Monthly, 1),
            Task { biweekly_anchor: day(-3), ..task("biweekly", TaskKind::Biweekly, 1) },
            Task { is_optional: true, ..task("optional", TaskKind::Daily, 1) },
            Task {
                note: Some("https://youtu.be/a https://example.com".into()),
                source_url: Some("https://example.com".into()),
                video: Some("https://youtu.be/a".into()),
                source_key: Some("key".into()),
                ..season("active", -3, 4)
            },
            season("ending", -3, 1),
            season("upcoming", 3, 9),
            season("ended", -9, -2),
            Task { end_date: None, ..season("open", -3, 0) },
            Task {
                reset_time_override: Some("10:00".into()),
                end_time_override: Some("09:00".into()),
                ..season("reversed", 2, 2)
            },
            task("undated", TaskKind::Season, 1),
        ];
        let stamina = Stamina { count: 100, max: 240, seconds: 432, at: now };
        let first = Game {
            id: "g".into(),
            name: "First".into(),
            preset_id: Some(templates.games[0].id.clone()),
            tasks,
            stamina: Some(stamina),
            ..Game::default()
        };
        let second = Game { id: "h".into(), name: "Second".into(), stamina: None, tasks: Vec::new(), ..first.clone() };
        let mut state = State::new(AppData { games: vec![first, second], ..AppData::default() }, now);
        state.templates = Arc::new(templates);
        state.sync = SyncStatus::off();
        state
    }

    fn copy(state: &State) -> State {
        let mut copy = State::new(state.data.clone(), state.now);
        (copy.templates, copy.sync, copy.hotkey_taken) =
            (state.templates.clone(), state.sync.clone(), state.hotkey_taken);
        copy
    }

    #[test]
    fn 영어_화면에_한국어가_남지_않는다() {
        set(Language::English);
        let now = DateTime::day(2026, 12, 24).plus(12 * HOUR);
        let mut state = english_state(now);
        let mut tools = crate::ui::tests::tools();
        let mut seen: HashSet<String> = HashSet::new();
        let look = Look { scale: 1.0, max_height: 4000, ..Look::default() };
        // 글꼴은 오래된 글자를 버리므로 화면마다 모은다.
        let note = |frame: &Frame, tools: &Tools, seen: &mut HashSet<String>| {
            seen.extend(frame.spots.iter().map(|spot| spot.tip.to_string()));
            seen.extend(tools.fonts.drawn().map(str::to_owned));
        };

        let mut views = vec![copy(&state)];
        let mut show = |change: &dyn Fn(&mut State)| {
            let mut changed = copy(&state);
            change(&mut changed);
            views.push(changed);
        };
        show(&|s| s.show_game("h"));
        show(&|s| s.show_today());
        show(&|s| s.set_editing(true));
        show(&|s| s.toggle_compact());
        show(&|s| s.toggle_calendar());
        show(&|s| (s.toggle_calendar(), s.pick_day(now.date())).1);
        show(&|s| (s.toggle_calendar(), s.filter_calendar("g"), s.turn_month(4)).2);
        show(&|s| s.shows_ended = true);
        show(&|s| s.complete_game("g"));
        show(&|s| (s.complete_game("g"), s.show_today()).1);
        show(&|s| s.clear_game("g"));
        show(&|s| s.step("weekly", 1));
        show(&|s| _ = s.remove_task("daily"));
        show(&|s| s.remove_ended(None));
        show(&|s| s.pause_game("h"));
        show(&|s| (s.pause_game("h"), s.pause_game("g")).1);
        show(&|s| s.data.games.clear());
        show(&|s| (s.toggle_code("g", "ONE"), s.toggle_code("g", "TWO")).1);
        show(&|s| _ = s.set_stamina("g", Some(Stamina { count: 240, max: 240, seconds: 432, at: now })));
        show(&|s| s.now = now.plus(16 * HOUR + DAY));
        show(&|s| s.set_task_launch_path("weekly", Some(r"C:\Macros\weekly.lnk")));
        // 매크로가 끝날 때마다 다른 말을 한다.
        for (id, late, end, result) in [
            ("weekly", 0, End::Code(0), ""),
            ("daily", 0, End::Code(0), r#"{"message":"Done"}"#),
            ("daily", 40 * DAY, End::Code(0), ""),
            ("daily", 0, End::Code(0), r#"{"done":false}"#),
            ("daily", 0, End::Code(0), r#"{"done":false,"message":"2 left"}"#),
            ("daily", 0, End::Code(1), ""),
            ("daily", 0, End::Code(1), r#"{"message":"No device"}"#),
            ("daily", 0, End::Unknown, ""),
        ] {
            show(&|s| {
                s.set_task_launch_path(id, Some(r"C:\Macros\task.lnk"));
                let number = s.start_macro(id).unwrap();
                s.macro_started(r"C:\task.log".into());
                s.now = s.now.plus(late);
                s.macro_ended(number, end.clone(), Report::read(&format!("DQ_RESULT:{result}")));
            });
        }
        // 여럿을 돌리는 동안과 멈추는 중, 모두 끝난 뒤
        for step in 0..8 {
            show(&|s| {
                for id in ["weekly", "daily", "optional"] {
                    s.set_task_launch_path(id, Some(r"C:\Macros\task.lnk"));
                }
                s.queue_game("g");
                let number = s.next_macro().unwrap().number;
                match step {
                    1 => s.queue_game("g"),
                    2 => _ = s.stop_macros(),
                    3 => s.stop_failed(),
                    4 => _ = s.remove_task("daily"),
                    5 => {
                        for id in ["weekly", "daily", "optional"] {
                            s.set_count(id, 9);
                        }
                        s.queue_game("g");
                    }
                    6 => {
                        s.macro_ended(number, End::Unknown, Report::default());
                        s.macros_over();
                    }
                    7 => {
                        s.stop_macros();
                        s.macro_ended(number, End::Code(1), Report::default());
                        s.macros_over();
                    }
                    _ => {}
                }
            });
        }
        show(&|s| {
            s.set_task_launch_path("daily", Some(r"C:\Macros\task.lnk"));
            s.start_macro("daily");
            s.stop_macro("daily");
        });
        for state in &views {
            note(&view::widget(state, &look, &mut tools), &tools, &mut seen);
            seen.extend(state.toast.iter().map(|toast| toast.text.clone()));
            let games = crate::info::GameInfo::all(&state.data.games, state.now);
            seen.insert(crate::tray::Badge::of(crate::info::Today::of(&games)).tip(&games));
        }

        state.hotkey_taken = true;
        state.set_launch_path("g", Some(r"C:\Games\game.exe"));
        let mut busy = copy(&state);
        busy.pause_game("h");
        busy.set_task_launch_path("active", Some(r"C:\Macros\task.lnk"));
        busy.set_task_launch_path("optional", Some(r"C:\Macros\task.lnk"));
        busy.start_macro("active").unwrap();
        busy.macro_started(r"C:\task.log".into());
        busy.queue_macro("optional");
        let version = Version::parse("99.0.0").unwrap();
        for replaces in [true, false] {
            busy.update = Some(Update { version, url: String::new(), replaces });
            let tray = Menu::Tray { visible: replaces, autostart: Some(true) };
            for target in
                [Menu::Game("g".into()), Menu::Task("active".into()), Menu::Task("optional".into()), Menu::Paused, tray]
            {
                note(&OpenMenu::new(menu::rows(&busy, &target), 1.0).frame(&mut tools).clone(), &tools, &mut seen);
            }
        }

        let edit = |id: &str| Form::Task(TaskForm::edit(&state, id).unwrap());
        let mut forms: Vec<Form> = state.data.games[0].tasks.iter().map(|task| edit(&task.id)).collect();
        forms.extend([
            Form::Task(TaskForm::add("g")),
            Form::Task(TaskForm::event(&state)),
            Form::Game(GameForm::add()),
            Form::Game(GameForm::edit(&state, "g").unwrap()),
            Form::Remove(RemoveForm::new(&state, "g").unwrap()),
            Form::Presets(PresetForm::new(&state)),
            Form::Codes(CodesForm::new(&state, None)),
            Form::Codes(CodesForm::new(&state, Some("g".into()))),
            Form::Stamina(StaminaForm::new(&state, "g").unwrap()),
            Form::Server(ServerForm::new("", "")),
            Form::Server(ServerForm::new("https://example.com", "me")),
        ]);
        let mut open = Form::Presets(PresetForm::new(&state));
        open.act(&FormAction::OpenPreset(2), &mut state);
        forms.push(open);
        let fields = [
            Field::Name,
            Field::Target,
            Field::Start,
            Field::End,
            Field::Anchor,
            Field::Time,
            Field::EndTime,
            Field::Url,
            Field::Video,
            Field::Note,
            Field::Server,
            Field::User,
            Field::Password,
            Field::Count,
            Field::Max,
            Field::Pace,
            Field::Goal,
        ];
        for form in forms {
            seen.insert(form.title().into());
            seen.extend(fields.map(|field| form.hint(field, &state)));
            note(&form.draw(&state, &look, &mut tools), &tools, &mut seen);
            // 칸마다 잘못 적었을 때와 비웠을 때의 까닭도 본다.
            for (field, wrong) in fields.iter().flat_map(|field| [(*field, "?"), (*field, "")]) {
                let (mut form, mut state) = (form.clone(), copy(&state));
                form.set_text(field, wrong.into());
                form.act(&FormAction::Submit, &mut state);
                note(&form.draw(&state, &look, &mut tools), &tools, &mut seen);
                seen.extend(state.toast.map(|toast| toast.text));
            }
        }
        set(Language::Korean);

        let korean = |text: &&String| text.chars().any(|c| ('가'..='힣').contains(&c));
        let mut left: Vec<_> =
            seen.iter().filter(korean).filter(|text| !["언어 · Language", "한국어"].contains(&text.as_str())).collect();
        left.sort();
        assert!(left.is_empty(), "{left:#?}");
        assert!(seen.len() > 400 && seen.contains("한국어"), "{}", seen.len());
    }

    #[test]
    fn 고르지_않으면_윈도우를_따른다() {
        let languages = [0x0412, 0x0409, 0x0411].map(of_windows);
        assert_eq!(languages, [Language::Korean, Language::English, Language::English]);
        assert_eq!(chosen(Some(Language::English)), Language::English);
    }
}
