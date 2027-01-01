//! 위젯 화면을 창 없이 PNG로 찍는다. 이전 버전의 그림과 비교하거나 배치를 바꾼 뒤 확인할 때 쓴다.
//!
//! `cargo run -p dobongque-widget --example shots -- 데이터파일 출력폴더 [배율] [시각] [en]`. `en`을 붙이면 영어 화면을 찍는다.

use dobongque_core::codes::RedeemCode;
use dobongque_core::ops::TaskOptions;
use dobongque_core::stamina::Stamina;
use dobongque_core::store::Store;
use dobongque_core::templates::Templates;
use dobongque_core::{DateTime, Language, TaskKind, Theme};
use dobongque_widget::action::{Action, Field, FormAction, Menu};
use dobongque_widget::canvas::{Area, Canvas, Color};
use dobongque_widget::forms::{CodesForm, Form, GameForm, PresetForm, RemoveForm, ServerForm, StaminaForm, TaskForm};
use dobongque_widget::input::{Input, Key};
use dobongque_widget::lang;
use dobongque_widget::menu::{self, OpenMenu};
use dobongque_widget::state::{State, SyncState, SyncStatus};
use dobongque_widget::text::Fonts;
use dobongque_widget::theme::{self, Icons};
use dobongque_widget::tray::Badge;
use dobongque_widget::ui::{Frame, Tools};
use dobongque_widget::view::{self, Look};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

struct Shots {
    tools: Tools,
    folder: PathBuf,
    scale: f32,
}

impl Shots {
    fn save(&self, frame: &Frame, name: &str, back: Color) {
        let mut pixels = vec![0u32; (frame.w * frame.h) as usize];
        Canvas::new(&mut pixels, frame.w, frame.h).draw(&frame.items, Area::new(0, 0, frame.w, frame.h), back);
        self.write(&pixels, (frame.w, frame.h), name);
        println!("{name}: {:.1} x {:.1}", frame.w as f32 / self.scale, frame.h as f32 / self.scale);
    }

    fn write(&self, pixels: &[u32], (w, h): (i32, i32), name: &str) {
        let bytes: Vec<u8> = pixels
            .iter()
            .flat_map(|p| {
                let [b, g, r, a] = p.to_le_bytes();
                let plain = |c: u8| if a == 0 { 0 } else { (c as u32 * 255 / a as u32).min(255) as u8 };
                [plain(r), plain(g), plain(b), a]
            })
            .collect();
        let file = std::fs::File::create(self.folder.join(format!("{name}.png"))).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(&bytes).unwrap();
    }

    fn look(&self) -> Look<'static> {
        Look { scale: self.scale, max_height: (896.0 * self.scale) as i32, ..Look::default() }
    }

    fn take(&mut self, state: &State, name: &str) {
        self.take_with(state, name, self.look());
    }

    fn take_with(&mut self, state: &State, name: &str, look: Look) {
        let frame = view::widget(state, &look, &mut self.tools);
        self.save(&frame, name, Color::CLEAR);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data, folder, rest @ ..] = &args[..] else { panic!("데이터파일 출력폴더 [배율] [시각] [en]") };
    let scale = rest.first().map_or(1.5, |s| s.parse().unwrap());
    let now = rest.get(1).map_or(DateTime::day(2026, 12, 24).plus(255 * 10_000_000), |s| DateTime::parse(s).unwrap());
    if rest.get(2).is_some_and(|language| language == "en") {
        lang::set(Language::English);
    }
    std::fs::create_dir_all(folder).unwrap();
    let tools = Tools { fonts: Fonts::new().unwrap(), icons: Icons::default() };
    let mut shots = Shots { tools, folder: Path::new(folder).into(), scale };

    let (data, ..) = Store::new(data).unwrap().load().unwrap();
    let mut state = State::new(data, now);
    let start = state.selected.clone();
    let ids: Vec<String> = state.data.games.iter().map(|g| g.id.clone()).collect();
    for (i, id) in ids.iter().enumerate() {
        state.show_game(id);
        shots.take(&state, &format!("game-{i}"));
    }
    state.show_game(&start);
    state.toggle_periodic(start.clone());
    shots.take(&state, "periodic-folded");
    state.toggle_periodic(start.clone());
    state.say("'주간 보스' 0회 → 3회", true);
    shots.take(&state, "toast");
    state.toast = None;
    state.toggle_hide_done();
    shots.take(&state, "hide-done");
    state.toggle_hide_done();
    state.toggle_optional_list();
    shots.take(&state, "hide-optional");
    state.toggle_optional_list();
    state.set_editing(true);
    for (i, id) in ids.iter().take(2).enumerate() {
        state.show_game(id);
        shots.take(&state, &format!("edit-{i}"));
    }
    state.set_editing(false);
    state.toggle_compact();
    shots.take(&state, "compact");
    state.toggle_compact();
    state.toggle_calendar();
    shots.take(&state, "calendar");
    let end = Look { scroll: 9999, ..shots.look() };
    shots.take_with(&state, "calendar-end", end);
    // 시즌 숙제가 있는 게임의 일정만 본 모습
    let season = |id: &&String| state.game(id).unwrap().tasks.iter().any(|t| t.start_date.is_some());
    let filtered = ids.iter().find(season).unwrap_or(&start).clone();
    state.filter_calendar(&filtered);
    shots.take(&state, "calendar-filter");
    state.show_all_events();
    state.pick_day(now.date());
    shots.take(&state, "calendar-day");
    state.turn_month(1);
    shots.take(&state, "calendar-next");
    state.toggle_calendar();
    state.show_today();
    state.sync = SyncStatus { state: SyncState::Synced, tip: String::new() };
    shots.take(&state, "today");
    let end = Look { scroll: 9999, ..shots.look() };
    shots.take_with(&state, "today-end", end);
    state.show_game(&start);
    state.shows_ended = true;
    shots.take(&state, "ended");
    if let Some(preset) = state.game(&start).and_then(|game| game.preset_id.clone()) {
        let mut templates = Templates::built_in().clone();
        templates.add_task(&preset, TaskOptions::new("새 던전", TaskKind::Weekly), now).unwrap();
        state.templates = Arc::new(templates);
        shots.take(&state, "fresh");
        state.templates = Arc::new(Templates::built_in().clone());
    }

    // 행동력과 리딤코드를 붙인 모습
    let mut extra = State::new(state.data.clone(), now);
    let mut templates = Templates::built_in().clone();
    let code = |text: &str, rewards: &str, checked: bool| RedeemCode {
        code: text.into(),
        rewards: rewards.into(),
        verified: checked,
        added_at: None,
        expires_at: checked.then_some(now.date().plus_days(8)),
        url: checked.then(|| "https://example.com".into()),
        source: checked.then(|| "example.com".into()),
    };
    for (i, preset) in templates.games.iter_mut().enumerate().filter(|(i, _)| i % 2 == 0) {
        preset.codes = vec![
            code("WELCOMEGIFT", "젬 ×50, 상급 경험치 책 ×2, 장비 강화석 ×3, 한정 꾸미기 상자 ×1", true),
            code(&format!("CODE{i}"), "젬 ×100", false),
            code("USEDCODE2026", "", false),
        ];
    }
    extra.templates = Arc::new(templates);
    for (i, id) in ids.iter().enumerate() {
        let count = [238, 100, 240][i % 3];
        extra.set_stamina(id, (i % 4 != 3).then_some(Stamina { count, max: 240, seconds: 432, at: now }));
        if i % 4 == 0 {
            extra.toggle_code(id, "USEDCODE2026");
        }
        if i < 4 {
            extra.show_game(id);
            shots.take(&extra, &format!("extra-{i}"));
        }
    }
    extra.show_today();
    let end = Look { scroll: 9999, ..shots.look() };
    shots.take_with(&extra, "extra-today", end);
    let mut goal = Form::Stamina(StaminaForm::new(&extra, &ids[0]).unwrap());
    goal.set_text(Field::Count, "100".into());
    goal.set_text(Field::Goal, "180".into());
    for (name, form) in [
        ("stamina-goal", goal),
        ("codes-all", Form::Codes(CodesForm::new(&extra, None))),
        ("codes-one", Form::Codes(CodesForm::new(&extra, Some(ids[0].clone())))),
        ("stamina", Form::Stamina(StaminaForm::new(&extra, &ids[0]).unwrap())),
    ] {
        let look = Look { max_height: (643.0 * scale) as i32, ..shots.look() };
        let frame = form.draw(&extra, &look, &mut shots.tools);
        shots.save(&frame, name, theme::dialog());
    }

    // 마우스를 올린 모습
    let frame = view::widget(&state, &shots.look(), &mut shots.tools);
    let first = state.game(&start).unwrap().tasks[0].id.clone();
    let check = Action::Check(first);
    let row = frame.place(&check).unwrap();
    shots.take_with(&state, "keyboard", Look { focus: Some(&check), ..shots.look() });
    let look = Look { pointer: Some((row.x + 90, row.y + 9)), ..shots.look() };
    shots.take_with(&state, "hover", look);

    let weekly = state.data.games.iter().flat_map(|g| &g.tasks).find(|t| t.kind == TaskKind::Weekly && t.target > 1);
    let season = state.data.games.iter().flat_map(|g| &g.tasks).find(|t| t.start_date.is_some());
    let (weekly, season) = (weekly.unwrap().id.clone(), season.unwrap().id.clone());
    state.day = Some(now.date());
    let mut few = State::new(state.data.clone(), now);
    // 마지막 템플릿은 아직 가져가지 않은 것으로 둔다.
    let last = Templates::built_in().games.len() - 1;
    let unused = Templates::built_in().games[last].id.clone();
    few.data.games.retain(|game| game.preset_id.as_ref() != Some(&unused));
    // 숙제가 빠진 게임을 펼치고 새 게임에서는 일부만 고른 모습
    few.data.games[0].tasks.truncate(4);
    let mut open = Form::Presets(PresetForm::new(&few));
    for action in [FormAction::TogglePreset(0), FormAction::TogglePresetTask(0, 1), FormAction::OpenPreset(0)] {
        open.act(&action, &mut few);
    }
    state.set_launch_path(&start, Some(r"C:\Games\게임 실행기.lnk"));
    shots.take(&state, "launch");
    // 매크로를 정한 숙제와 그중 돌고 있는 것
    let tasks: Vec<String> = state.game(&start).unwrap().tasks.iter().map(|task| task.id.clone()).collect();
    for id in &tasks {
        state.set_task_launch_path(id, Some(r"C:\Macros\숙제 매크로.lnk"));
    }
    shots.take(&state, "macro");
    state.queue_game(&start);
    state.next_macro().unwrap();
    state.toast = None;
    shots.take(&state, "macro-running");
    let stop = view::widget(&state, &shots.look(), &mut shots.tools).place(&Action::StopMacros).unwrap();
    let text = "'거래소 정리' 매크로 실패 (종료 코드 6) · 에뮬레이터에 연결하지 못했어요";
    state.say_with_log(text, Some(r"C:\a.log".into()));
    shots.take_with(&state, "macro-failed", Look { pointer: Some((stop.x + 3, stop.y + 3)), ..shots.look() });
    state.toggle_compact();
    shots.take(&state, "macro-compact");
    state.toggle_compact();
    state.macros = Default::default();
    state.toast = None; // 하루짜리 이벤트. 날짜와 시각이 칸에 다 들어가는지 본다.
    let mut event = Form::Task(TaskForm::event(&state));
    for (field, text) in [
        (Field::Name, "크리스마스 접속 보상"),
        (Field::Start, "2026-12-25"),
        (Field::Time, "10:00"),
        (Field::End, "2026-12-25"),
        (Field::EndTime, "23:59"),
    ] {
        event.set_text(field, text.into());
    }
    let forms = [
        ("task-day", event),
        ("task-weekly", Form::Task(TaskForm::edit(&state, &weekly).unwrap())),
        ("task-season", Form::Task(TaskForm::edit(&state, &season).unwrap())),
        ("task-new", Form::Task(TaskForm::add(&start))),
        ("task-event", Form::Task(TaskForm::event(&state))),
        ("game-new", Form::Game(GameForm::add())),
        ("preset", Form::Presets(PresetForm::new(&few))),
        ("server", Form::Server(ServerForm::new("", ""))),
        ("game-edit", Form::Game(GameForm::edit(&state, &start).unwrap())),
        ("preset-open", open),
        ("remove", Form::Remove(RemoveForm::new(&state, &start).unwrap())),
    ];
    for (name, form) in forms {
        let look = Look { max_height: (643.0 * scale) as i32, ..shots.look() };
        let frame = form.draw(&state, &look, &mut shots.tools);
        shots.save(&frame, name, theme::dialog());
    }

    // 두 게임을 보관하고 하나는 알림을 끈 모습
    let mut resting = State::new(state.data.clone(), now);
    ids.iter().filter(|id| **id != start).take(2).for_each(|id| resting.pause_game(id));
    resting.toggle_mute(&start);
    shots.take(&resting, "paused");
    let tray = Menu::Tray { visible: true, autostart: Some(true) };
    for (name, target) in [
        ("menu-game", Menu::Game(start.clone())),
        ("menu-task", Menu::Task(season)),
        ("menu-tray", tray),
        ("menu-paused", Menu::Paused),
    ] {
        let mut open = OpenMenu::new(menu::rows(&resting, &target), scale);
        // 방향 키로 고른 줄이 어떻게 보이는지도 함께 찍는다.
        for _ in 0..3 {
            open.frame(&mut shots.tools);
            open.handle(Input::Key(Key::Down));
        }
        let frame = open.frame(&mut shots.tools).clone();
        shots.save(&frame, name, Color::CLEAR);
    }
    ids.iter().for_each(|id| resting.pause_game(id));
    resting.toast = None;
    shots.take(&resting, "paused-all");
    let text = "겨울 이벤트 미션\n주간 · 3회 · 12/29(화) 05:00 초기화\n오늘까지 하지 않으면 다음 주기로 넘어가요. 길면 이렇게 줄을 바꿔요.";
    let tip = menu::tip(text, scale, &mut shots.tools);
    shots.save(&tip, "tip", Color::CLEAR);
    for (name, badge) in [
        ("tray-calm", Badge::Left { count: 7, urgent: false }),
        ("tray-urgent", Badge::Left { count: 23, urgent: true }),
        ("tray-done", Badge::Done),
    ] {
        let size = (16.0 * scale) as i32;
        let pixels = badge.picture(size, &mut shots.tools);
        shots.write(&pixels, (size, size), name);
    }

    // 밝은 테마
    theme::set(Theme::Light);
    state.data.theme = Theme::Light;
    state.show_month(now);
    state.show_game(&start);
    shots.take(&state, "light-game");
    shots.take_with(&state, "light-hover", look);
    state.set_editing(true);
    shots.take(&state, "light-edit");
    state.set_editing(false);
    state.say("'주간 보스' 0회 → 3회", true);
    state.show_today();
    shots.take(&state, "light-today");
    state.toast = None;
    shots.take_with(&extra, "light-extra-today", end);
    state.toggle_calendar();
    shots.take(&state, "light-calendar");
    state.filter_calendar(&filtered);
    shots.take(&state, "light-calendar-filter");
    state.toggle_calendar();
    for (name, form) in [
        ("light-game-edit", Form::Game(GameForm::edit(&state, &start).unwrap())),
        ("light-task", Form::Task(TaskForm::edit(&state, &weekly).unwrap())),
        ("light-preset", Form::Presets(PresetForm::new(&few))),
        ("light-codes", Form::Codes(CodesForm::new(&extra, None))),
    ] {
        let look = Look { max_height: (643.0 * scale) as i32, ..shots.look() };
        let drawn = if name == "light-codes" { &extra } else { &state };
        let frame = form.draw(drawn, &look, &mut shots.tools);
        shots.save(&frame, name, theme::dialog());
    }
    for (name, target) in [
        ("light-menu-game", Menu::Game(start)),
        ("light-menu-tray", Menu::Tray { visible: true, autostart: Some(true) }),
    ] {
        let frame = OpenMenu::new(menu::rows(&state, &target), scale).frame(&mut shots.tools).clone();
        shots.save(&frame, name, Color::CLEAR);
    }
    let tip = menu::tip(text, scale, &mut shots.tools);
    shots.save(&tip, "light-tip", Color::CLEAR);
    theme::set(Theme::Dark);

    let count = 200;
    let begun = Instant::now();
    for _ in 0..count {
        std::hint::black_box(view::widget(&state, &shots.look(), &mut shots.tools));
    }
    let build = begun.elapsed() / count;
    let mut pixels = vec![0u32; (frame.w * frame.h) as usize];
    let begun = Instant::now();
    for _ in 0..20 {
        let all = Area::new(0, 0, frame.w, frame.h);
        Canvas::new(&mut pixels, frame.w, frame.h).draw(&frame.items, all, Color::CLEAR);
    }
    println!("배치 {build:?}, 전체 그리기 {:?}", begun.elapsed() / 20);
}
