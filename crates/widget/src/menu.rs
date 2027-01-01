//! 오른쪽 클릭, ⋯ 버튼, 트레이 아이콘으로 여는 메뉴와 마우스를 올리고 있으면 뜨는 설명.

use crate::action::{Action, Menu};
use crate::canvas::Area;
use crate::forms::{PresetForm, StaminaForm};
use crate::input::{Input, Key};
use crate::macros::Phase;
use crate::state::State;
use crate::text::Font;
use crate::theme;
use crate::ui::{Align, Frame, Tools, Ui};
use dobongque_core::address::Address;
use dobongque_core::note::Link;
use dobongque_core::{DateTime, Game, Language, Theme, lang};
use std::borrow::Cow;

/// 그림자가 번지는 바깥 여백 (DIP)
pub const MARGIN: f32 = 10.0;
const FONT: Font = Font::new(12.5);

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Item {
        label: Cow<'static, str>,
        action: Action,
        enabled: bool,
        /// 켜고 끄는 항목이면 지금 켜져 있는지
        checked: Option<bool>,
    },
    /// 여럿 중 하나를 고르는 줄
    Choices {
        label: &'static str,
        options: Vec<(&'static str, Action, bool)>,
    },
    Line,
}

fn item(label: impl Into<Cow<'static, str>>, action: Action) -> Row {
    Row::Item { label: label.into(), action, enabled: true, checked: None }
}

/// 켜고 끄는 줄
fn switch(label: impl Into<Cow<'static, str>>, action: Action, on: bool) -> Row {
    Row::Item { label: label.into(), action, enabled: true, checked: Some(on) }
}

/// 보관한 게임이 있을 때만 넣는 줄
fn paused_row(state: &State) -> Option<Row> {
    let count = state.paused().count();
    (count > 0).then(|| item(trf!("보관한 게임 {count}개…", "Paused games ({count})…"), Action::OpenPaused))
}

/// 매크로가 돌 때만 넣는 줄
fn stop_row(state: &State) -> Option<Row> {
    state.macros.is_busy().then(|| item(tr!("매크로 모두 중지", "Stop all macros"), Action::StopMacros))
}

/// 메뉴에 넣을 줄. 연 사이에 대상이 지워졌으면 비어 있다.
pub fn rows(state: &State, menu: &Menu) -> Vec<Row> {
    match menu {
        Menu::Game(id) => {
            let Some(game) = state.game(id) else { return vec![] };
            let mut rows = Vec::new();
            if state.launch_path(id).is_some() {
                rows.push(item(tr!("게임 실행", "Launch game"), Action::LaunchGame(id.clone())));
            }
            if state.has_macros(id) {
                let label = match state.macros_left(id).len() {
                    0 => tr!("매크로 일괄 실행", "Run macros").into(),
                    left => trf!("매크로 일괄 실행 ({left}개)", "Run macros ({left})"),
                };
                rows.push(item(label, Action::RunGame(id.clone())));
            }
            rows.extend(stop_row(state));
            if !rows.is_empty() {
                rows.push(Row::Line);
            }
            rows.extend([
                item(tr!("중요 숙제 모두 완료", "Complete all important tasks"), Action::CompleteGame(id.clone())),
                item(tr!("체크 모두 해제", "Uncheck everything"), Action::ClearGame(id.clone())),
                Row::Item {
                    label: tr!("방금 한 일 되돌리기 (Ctrl+Z)", "Undo last action (Ctrl+Z)").into(),
                    action: Action::Undo,
                    enabled: state.can_undo(),
                    checked: None,
                },
                Row::Line,
                item(tr!("숙제 추가…", "Add task…"), Action::NewTask(id.clone())),
            ]);
            if PresetForm::missing(state, id).is_some() {
                rows.push(item(
                    tr!("템플릿에서 숙제 추가…", "Add tasks from template…"),
                    Action::AddFromPreset(id.clone()),
                ));
            }
            if state.codes(game).next().is_some() {
                rows.push(item(tr!("리딤코드…", "Redeem codes…"), Action::OpenCodes(Some(id.clone()))));
            }
            if StaminaForm::new(state, id).is_some() {
                rows.push(item(tr!("행동력 적기…", "Set stamina…"), Action::OpenStamina(id.clone())));
            }
            rows.extend([
                Row::Line,
                switch(tr!("이 게임 알림", "Alerts for this game"), Action::ToggleMute(id.clone()), !game.muted),
                item(tr!("잠시 쉬기 (보관)", "Pause this game"), Action::PauseGame(id.clone())),
            ]);
            rows.extend(paused_row(state));
            rows.extend([
                Row::Line,
                item(tr!("게임 설정…", "Game settings…"), Action::EditGame(id.clone())),
                item(tr!("게임 삭제…", "Delete game…"), Action::DeleteGame(id.clone())),
            ]);
            rows
        }
        Menu::Paused => {
            let name = |name: &str| {
                if name.chars().count() > 24 {
                    format!("{}…", name.chars().take(23).collect::<String>())
                } else {
                    name.into()
                }
            };
            let resume = |game: &Game| {
                let name = name(&game.name);
                let label = match game.resume_at(state.now).map(DateTime::ymd) {
                    Some((_, month, day)) => {
                        trf!("'{name}' 꺼내기 ({month}/{day} 복귀)", "Resume '{name}' (returns {month}/{day})")
                    }
                    None => trf!("'{name}' 꺼내기", "Resume '{name}'"),
                };
                item(label, Action::ResumeGame(game.id.clone()))
            };
            // 쉬는 게임은 화면에 없어서 게임 메뉴를 열 수 없으므로, 설정과 복귀일은 여기에서 연다.
            let edit = |game: &Game| {
                let name = name(&game.name);
                item(trf!("'{name}' 설정·복귀일…", "'{name}' settings…"), Action::EditGame(game.id.clone()))
            };
            let mut rows: Vec<_> = state.paused().map(resume).collect();
            if !rows.is_empty() {
                rows.push(Row::Line);
                rows.extend(state.paused().map(edit));
            }
            rows
        }
        Menu::Task(id) => {
            let Some(info) = state.task(id) else { return vec![] };
            let importance = if info.task.is_optional {
                tr!("중요 숙제로 옮기기", "Move to important")
            } else {
                tr!("부가 숙제로 옮기기", "Move to optional")
            };
            let mut rows = Vec::new();
            if state.task_launch_path(id).is_some() {
                let (run, stop) = (Action::RunTask(id.clone()), Action::StopTask(id.clone()));
                rows.push(match state.macros.phase(id) {
                    Phase::Idle => item(tr!("매크로 실행", "Run macro"), run),
                    Phase::Waiting(_) => item(tr!("매크로 대기 취소", "Remove macro from queue"), stop),
                    Phase::Running => item(tr!("매크로 중지", "Stop macro"), stop),
                    Phase::Stopping => Row::Item {
                        label: tr!("매크로 중지하는 중…", "Stopping macro…").into(),
                        action: stop,
                        enabled: false,
                        checked: None,
                    },
                });
            }
            rows.extend(
                state
                    .macros
                    .log(id)
                    .map(|log| item(tr!("매크로 로그 열기", "Open macro log"), Action::OpenLog(log.into()))),
            );
            if !rows.is_empty() {
                rows.push(Row::Line);
            }
            rows.extend([
                item(tr!("숙제 수정…", "Edit task…"), Action::EditTask(id.clone())),
                item(importance, Action::ToggleImportance(id.clone())),
            ]);
            if info.task.source_url.is_some() {
                rows.push(item(tr!("공지 열기", "Open notice"), Action::OpenUrl(id.clone())));
            }
            if info.task.video.is_some() {
                rows.push(item(tr!("영상 열기", "Open video"), Action::OpenVideo(id.clone())));
            }
            rows.extend(link_rows(&info.note_links()));
            rows.extend([Row::Line, item(tr!("숙제 삭제", "Delete task"), Action::DeleteTask(id.clone()))]);
            rows
        }
        Menu::Tray { visible, autostart } => {
            let names = [
                (tr!("끄기", "Off"), 0),
                (tr!("15분", "15m"), 15),
                (tr!("30분", "30m"), 30),
                (tr!("1시간", "1h"), 60),
                (tr!("2시간", "2h"), 120),
            ];
            let times = |now: i32, action: fn(i32) -> Action| {
                names.map(|(label, minutes)| (label, action(minutes), minutes == now)).into()
            };
            let opacity = [("100%", 100), ("90%", 90), ("80%", 80), ("70%", 70)]
                .map(|(label, percent)| (label, Action::SetOpacity(percent), percent == state.data.opacity))
                .into();
            // 다른 앱이 먼저 쓰고 있으면 창을 띄우는 대신 여기에만 적는다.
            let hotkey = if state.hotkey_taken && !state.data.mute_hotkey {
                tr!("단축키 Alt+Shift+H (다른 앱이 사용 중)", "Shortcut Alt+Shift+H (used by another app)")
            } else {
                tr!("단축키 Alt+Shift+H", "Shortcut Alt+Shift+H")
            };
            let mut rows = Vec::new();
            if let Some(update) = &state.update {
                let label = if update.replaces {
                    trf!("새 버전 {} 설치", "Install version {}", update.version)
                } else {
                    trf!("새 버전 {} 받기…", "Download version {}…", update.version)
                };
                rows.extend([item(label, update.action()), Row::Line]);
            }
            rows.push(item(if *visible { tr!("숨기기", "Hide") } else { tr!("보이기", "Show") }, Action::ToggleWindow));
            rows.extend(autostart.map(|on| {
                switch(tr!("윈도우 시작 시 실행", "Run when Windows starts"), Action::SetAutostart(!on), on)
            }));
            rows.extend([
                Row::Choices {
                    label: tr!("초기화 전 알림", "Alert before reset"),
                    options: times(state.data.reminder_minutes, Action::SetReminder),
                },
                Row::Choices {
                    label: tr!("행동력이 가득 차기 전 알림", "Alert before stamina is full"),
                    options: times(state.data.stamina_minutes, Action::SetStaminaAlert),
                },
                switch(
                    tr!("새 리딤코드 알림", "New redeem code alerts"),
                    Action::ToggleCodeAlerts,
                    !state.data.mute_codes,
                ),
                switch(hotkey, Action::ToggleHotkey, !state.data.mute_hotkey),
                Row::Choices { label: tr!("불투명도", "Opacity"), options: opacity },
                switch(tr!("밝은 테마", "Light theme"), Action::ToggleTheme, state.data.theme == Theme::Light),
                // 읽을 수 없는 말로 바꿔도 돌아올 수 있게 언어의 이름은 옮기지 않는다.
                Row::Choices {
                    label: "언어 · Language",
                    options: [("한국어", Language::Korean), ("English", Language::English)]
                        .map(|(name, language)| (name, Action::SetLanguage(language), language == lang::current()))
                        .into(),
                },
            ]);
            rows.extend(paused_row(state));
            rows.extend([item(tr!("서버 연결…", "Server connection…"), Action::OpenServer), Row::Line]);
            rows.extend(stop_row(state));
            // 위젯을 끄면 결과를 적을 곳이 없으므로 돌던 매크로도 함께 멈춘다.
            let quit = if state.macros.is_busy() {
                tr!("종료 (매크로 중지)", "Quit (stops the macro)")
            } else {
                tr!("종료", "Quit")
            };
            rows.push(item(quit, Action::Quit));
            rows
        }
    }
}

/// 노트에 적은 링크를 여는 줄. 같은 곳을 여럿 적었으면 번호를 붙여 가린다.
fn link_rows(links: &[Link]) -> Vec<Row> {
    let site = |link: &Link| match Address::parse(link.url) {
        _ if link.youtube => tr!("유튜브", "YouTube").into(),
        Some(address) => address.host.chars().take(30).collect::<String>(),
        None => tr!("링크", "Link").into(),
    };
    let sites: Vec<_> = links.iter().map(site).collect();
    let row = |(i, link): (usize, &Link)| {
        let same = |list: &[String]| list.iter().filter(|site| **site == sites[i]).count();
        let number = if same(&sites) > 1 { format!(" {}", same(&sites[..i]) + 1) } else { String::new() };
        item(trf!("{} 열기{number}", "Open {}{number}", sites[i]), Action::OpenLink(link.url.into()))
    };
    // 메뉴가 화면을 넘지 않을 만큼만 넣는다. 나머지는 수정 창에서 본다.
    links.iter().take(8).enumerate().map(row).collect()
}

/// 메뉴를 조작한 결과.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Stay,
    Close,
    Pick(Action),
}

/// 열려 있는 메뉴.
pub struct OpenMenu {
    rows: Vec<Row>,
    scale: f32,
    /// 마우스나 방향 키가 가리키는 줄
    chosen: Option<Action>,
    frame: Frame,
    dirty: bool,
}

impl OpenMenu {
    pub fn new(rows: Vec<Row>, scale: f32) -> Self {
        Self { rows, scale, chosen: None, frame: Frame::default(), dirty: true }
    }

    pub fn frame(&mut self, tools: &mut Tools) -> &Frame {
        if std::mem::take(&mut self.dirty) {
            self.frame = draw(&self.rows, self.chosen.as_ref(), self.scale, tools);
        }
        &self.frame
    }

    fn choose(&mut self, action: Option<Action>) {
        self.dirty |= self.chosen != action;
        self.chosen = action;
    }

    pub fn handle(&mut self, input: Input) -> Choice {
        let under = |x, y| self.frame.action((x, y)).map(|(action, _)| action.clone());
        match input {
            Input::Move(x, y) => self.choose(under(x, y)),
            Input::Leave => self.choose(None),
            Input::Up(x, y) | Input::RightUp(x, y) => {
                return under(x, y).map_or(Choice::Stay, Choice::Pick);
            }
            Input::Key(Key::Escape) => return Choice::Close,
            Input::Key(Key::Enter | Key::Space) => {
                return self.chosen.clone().map_or(Choice::Stay, Choice::Pick);
            }
            Input::Key(Key::Down | Key::Right | Key::Tab(1)) => self.step(1),
            Input::Key(Key::Up | Key::Left | Key::Tab(_)) => self.step(-1),
            _ => {}
        }
        Choice::Stay
    }

    /// 다음(1)이나 이전(-1) 줄로 간다. 끝에서는 반대편으로 넘어간다.
    fn step(&mut self, by: i32) {
        let stops: Vec<_> = self.frame.spots.iter().filter_map(|s| s.action.as_ref()).collect();
        let count = stops.len() as i32;
        if count == 0 {
            return;
        }
        let now = stops.iter().position(|action| Some(*action) == self.chosen.as_ref());
        let next = now.map_or(if by > 0 { 0 } else { count - 1 }, |now| (now as i32 + by).rem_euclid(count));
        let next = stops[next as usize].clone();
        self.choose(Some(next));
    }
}

/// 메뉴의 판과 그 그림자. 안쪽 크기를 주면 바깥 크기를 돌려준다.
fn sheet(ui: &mut Ui, (w, h): (i32, i32), radius: f32) -> (i32, i32) {
    let margin = ui.px(MARGIN);
    let (body, drop) = (Area::new(margin, margin, w, h), ui.px(1.5));
    ui.shadow(Area::new(body.x + drop, body.y + drop, w, h), radius, MARGIN, 0.4);
    ui.fill(body, radius, theme::popup());
    ui.outline(body, radius, 1.0, theme::popup_edge());
    (w + 2 * margin, h + 2 * margin)
}

fn draw(rows: &[Row], chosen: Option<&Action>, scale: f32, tools: &mut Tools) -> Frame {
    let mut ui = Ui::new(tools, scale, None, None);
    // 켜고 끄는 항목이 있으면 모든 줄의 글자를 체크 표시만큼 들여쓴다.
    let mark = if rows.iter().any(|r| matches!(r, Row::Item { checked: Some(_), .. })) { ui.px(20.0) } else { 0 };
    let (margin, pad, left, right) = (ui.px(MARGIN), ui.px(4.0), ui.px(10.0) + mark, ui.px(20.0));
    let gap = ui.px(4.0);
    let mut w = 0;
    for row in rows {
        let used = match row {
            Row::Item { label, .. } => left + ui.measure(label, FONT) + right,
            Row::Choices { options, .. } => {
                let pills: i32 = options.iter().map(|(label, ..)| ui.pill_width(label, FONT, 8.0) + gap).sum();
                left + pills - gap + ui.px(10.0)
            }
            Row::Line => 0,
        };
        w = w.max(used);
    }

    let first = ui.mark();
    let x = margin + pad;
    let mut y = margin + pad;
    for row in rows {
        match row {
            Row::Item { label, action, enabled, checked } => {
                let area = Area::new(x, y, w, ui.line(12.5) + ui.px(12.0));
                if *enabled && chosen == Some(action) {
                    ui.fill(area, 6.0, theme::hover());
                }
                ui.faded(if *enabled { 1.0 } else { 0.4 }, |ui| {
                    if *checked == Some(true) {
                        let mark = Area { x: x + ui.px(8.0), w: ui.px(16.0), ..area };
                        ui.glyph(mark, "\u{E73E}", 11.0, theme::accent());
                    }
                    ui.text(Area { x: x + left, ..area }, Align::Left, label, FONT, theme::text());
                });
                if *enabled {
                    ui.spot(area, action.clone(), "");
                }
                y = area.bottom();
            }
            Row::Choices { label, options } => {
                let line = Area::new(x + left, y + ui.px(6.0), w - left, ui.line(12.5));
                ui.text(line, Align::Left, label, FONT, theme::sub());
                let mut at = Area::new(line.x, line.bottom() + ui.px(5.0), 0, ui.px(24.0));
                for (label, action, on) in options {
                    at.w = ui.pill_width(label, FONT, 8.0);
                    ui.choice(at, (label, 12.5), *on, action.clone(), "");
                    if chosen == Some(action) {
                        ui.outline(at, 6.0, 1.0, theme::chosen_edge());
                    }
                    at.x = at.right() + gap;
                }
                y = at.bottom() + ui.px(7.0);
            }
            Row::Line => {
                let edge = ui.px(8.0);
                y += ui.px(4.0);
                ui.fill(Area::new(x + edge, y, w - 2 * edge, ui.px(1.0)), 0.0, theme::popup_line());
                y += ui.px(1.0) + ui.px(4.0);
            }
        }
    }
    finish(ui, first, (w + 2 * pad, y + pad - margin), 9.0)
}

/// 내용을 다 쌓은 뒤에야 크기를 알 수 있으므로 판을 나중에 만들어 맨 밑에 끼운다.
fn finish(mut ui: Ui, first: (usize, usize), size: (i32, i32), radius: f32) -> Frame {
    let content = ui.items.split_off(first.0);
    let (w, h) = sheet(&mut ui, size, radius);
    ui.items.extend(content);
    Frame { w, h, items: ui.items, spots: ui.spots, ..Frame::default() }
}

/// 마우스를 올리고 있으면 뜨는 설명. 길면 줄을 바꾼다.
pub fn tip(text: &str, scale: f32, tools: &mut Tools) -> Frame {
    let mut ui = Ui::new(tools, scale, None, None);
    let font = Font::new(12.0);
    let (margin, pad) = (ui.px(MARGIN), (ui.px(9.0), ui.px(6.0)));
    let w = ui.measure(text, font.wrap()).min(ui.px(320.0));
    let first = ui.mark();
    let h = ui.paragraph(margin + pad.0, margin + pad.1, w, text, font, theme::text());
    finish(ui, first, (w + 2 * pad.0, h + 2 * pad.1), 7.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macros::{End, Report};
    use crate::state::Update;
    use crate::ui::tests::tools;
    use dobongque_core::version::Version;
    use dobongque_core::{AppData, DateTime, Task};

    fn state() -> State {
        let task = Task { id: "t".into(), name: "보스".into(), ..Task::default() };
        let game = Game { id: "g".into(), tasks: vec![task], ..Game::default() };
        State::new(AppData { games: vec![game], ..AppData::default() }, DateTime::day(2026, 12, 24))
    }

    fn labels(rows: &[Row]) -> Vec<&str> {
        fn label(row: &Row) -> &str {
            match row {
                Row::Item { label, .. } => label,
                Row::Choices { label, .. } => label,
                Row::Line => "-",
            }
        }
        rows.iter().map(label).collect()
    }

    const TRAY: Menu = Menu::Tray { visible: true, autostart: Some(true) };

    #[test]
    fn 메뉴는_대상에_맞게_보인다() {
        let mut state = state();
        let (game, task) = (Menu::Game("g".into()), Menu::Task("t".into()));
        assert_eq!(labels(&rows(&state, &task)), ["숙제 수정…", "부가 숙제로 옮기기", "-", "숙제 삭제"]);
        state.update_task("t", |t| (t.is_optional, t.source_url) = (true, Some("https://a.b".into())));
        assert_eq!(labels(&rows(&state, &task))[1..3], ["중요 숙제로 옮기기", "공지 열기"]);
        let note = "https://youtu.be/1 https://a.b/2 https://www.youtube.com/watch?v=3";
        state.update_task("t", |t| t.note = Some(note.into()));
        let menu = rows(&state, &task);
        assert_eq!(labels(&menu)[3..], ["유튜브 열기 1", "a.b 열기", "유튜브 열기 2", "-", "숙제 삭제"]);
        assert!(matches!(&menu[4], Row::Item { action: Action::OpenLink(url), .. } if url == "https://a.b/2"));
        state.update_task("t", |t| (t.video, t.note) = (Some("https://youtu.be/1".into()), None));
        assert_eq!(labels(&rows(&state, &task))[2..], ["공지 열기", "영상 열기", "-", "숙제 삭제"]);
        // 매크로는 정해 두었을 때만 맨 위에 보이고, 도는 동안에는 멈추는 줄로 바뀐다.
        state.set_task_launch_path("t", Some(r"C:\t.lnk"));
        let menu = rows(&state, &task);
        assert_eq!(labels(&menu)[..3], ["매크로 실행", "-", "숙제 수정…"]);
        assert!(matches!(&menu[0], Row::Item { action: Action::RunTask(id), enabled: true, .. } if id == "t"));
        assert_eq!(labels(&rows(&state, &game))[..2], ["매크로 일괄 실행 (1개)", "-"]);
        let number = state.start_macro("t").unwrap();
        state.macro_started(r"C:\t.log".into());
        let menu = rows(&state, &task);
        assert_eq!(labels(&menu)[..3], ["매크로 중지", "매크로 로그 열기", "-"]);
        assert!(matches!(&menu[0], Row::Item { action: Action::StopTask(id), .. } if id == "t"));
        assert_eq!(labels(&rows(&state, &game))[1..3], ["매크로 모두 중지", "-"]);
        let tray = rows(&state, &TRAY);
        assert_eq!(labels(&tray)[tray.len() - 3..], ["-", "매크로 모두 중지", "종료 (매크로 중지)"]);
        state.stop_macro("t");
        assert!(matches!(&rows(&state, &task)[0], Row::Item { enabled: false, .. }));
        state.macro_ended(number, End::Unknown, Report::default());
        // 끝난 뒤에도 마지막 로그는 열 수 있다.
        assert_eq!(labels(&rows(&state, &task))[..2], ["매크로 실행", "매크로 로그 열기"]);
        state.set_task_launch_path("t", None);
        assert!(!labels(&rows(&state, &game)).iter().any(|label| label.contains("매크로")));
        let undo = |state: &State| matches!(rows(state, &game)[2], Row::Item { enabled: true, .. });
        assert!(!undo(&state));
        state.check("t");
        assert!(undo(&state) && rows(&state, &game).len() == 12);
        // 실행 파일을 정해 두었을 때만 맨 위에 보인다.
        state.set_launch_path("g", Some(r"C:\a.exe"));
        let launch = rows(&state, &game);
        assert_eq!(labels(&launch)[..3], ["게임 실행", "-", "중요 숙제 모두 완료"]);
        assert!(matches!(&launch[0], Row::Item { action: Action::LaunchGame(id), .. } if id == "g"));
        state.set_launch_path("g", None);
        // 템플릿에서 온 게임에 빠진 숙제가 있으면 더할 수 있다.
        state.update_game("g", |g| g.preset_id = Some("galaxy".into()));
        assert_eq!(labels(&rows(&state, &game))[5], "템플릿에서 숙제 추가…");
        assert_eq!(labels(&rows(&state, &game))[6], "행동력 적기…");
        state.update_game("g", |g| g.preset_id = Some("puzzle".into()));
        assert!(!labels(&rows(&state, &game)).contains(&"행동력 적기…"), "행동력이 없는 게임");
        // 알림을 끄거나 쉬게 하는 것은 삭제와 떨어뜨려 놓는다.
        let last = |state: &State| -> Vec<String> {
            let all = rows(state, &game);
            labels(&all).iter().rev().take(6).rev().map(|label| label.to_string()).collect()
        };
        assert_eq!(last(&state), ["-", "이 게임 알림", "잠시 쉬기 (보관)", "-", "게임 설정…", "게임 삭제…"]);
        let muted = |state: &State| {
            let on = |row: &Row| matches!(row, Row::Item { action: Action::ToggleMute(_), checked: Some(true), .. });
            !rows(state, &game).iter().any(on)
        };
        assert!(!muted(&state) && rows(&state, &Menu::Paused).is_empty());
        state.toggle_mute("g");
        assert!(muted(&state));
        let more = |id: &str, name: &str| Game { id: id.into(), name: name.into(), paused: true, ..Game::default() };
        state.data.games.extend([more("x", "쉬는 게임"), more("y", &"가".repeat(40))]);
        state.data.games[1].paused_until = Some(state.now.date().plus_days(7));
        assert_eq!(last(&state)[1..3], ["잠시 쉬기 (보관)", "보관한 게임 2개…"]);
        assert!(labels(&rows(&state, &TRAY)).contains(&"보관한 게임 2개…"));
        let paused = rows(&state, &Menu::Paused);
        let long = "가".repeat(23);
        let (_, month, day) = state.now.date().plus_days(7).ymd();
        assert_eq!(
            labels(&paused),
            [
                format!("'쉬는 게임' 꺼내기 ({month}/{day} 복귀)"),
                format!("'{long}…' 꺼내기"),
                "-".into(),
                "'쉬는 게임' 설정·복귀일…".into(),
                format!("'{long}…' 설정·복귀일…")
            ]
        );
        assert!(matches!(&paused[0], Row::Item { action: Action::ResumeGame(id), .. } if id == "x"));
        assert!(matches!(&paused[3], Row::Item { action: Action::EditGame(id), .. } if id == "x"));
        state.data.games.truncate(1);
        assert!(
            rows(&state, &Menu::Game("없음".into())).is_empty() && rows(&state, &Menu::Task("없음".into())).is_empty()
        );

        let tray = rows(&state, &TRAY);
        assert_eq!(
            labels(&tray),
            [
                "숨기기",
                "윈도우 시작 시 실행",
                "초기화 전 알림",
                "행동력이 가득 차기 전 알림",
                "새 리딤코드 알림",
                "단축키 Alt+Shift+H",
                "불투명도",
                "밝은 테마",
                "언어 · Language",
                "서버 연결…",
                "-",
                "종료"
            ]
        );
        let Row::Choices { options, .. } = &tray[2] else { panic!() };
        assert_eq!(options.iter().filter(|(.., on)| *on).map(|(label, ..)| *label).collect::<Vec<_>>(), ["30분"]);
        let Row::Choices { options, .. } = &tray[3] else { panic!() };
        assert_eq!((options[0].1.clone(), options[3].2), (Action::SetStaminaAlert(0), true));
        assert!(matches!(tray[1], Row::Item { action: Action::SetAutostart(false), checked: Some(true), .. }));
        let Row::Choices { options, .. } = &tray[6] else { panic!() };
        assert_eq!(
            options.iter().map(|(label, _, on)| (*label, *on)).collect::<Vec<_>>()[..2],
            [("100%", true), ("90%", false)]
        );
        assert_eq!(options[3].1, Action::SetOpacity(70));
        assert!(matches!(tray[5], Row::Item { checked: Some(true), .. }));
        assert!(matches!(tray[7], Row::Item { action: Action::ToggleTheme, checked: Some(false), .. }));
        // 단축키를 다른 앱이 쓰고 있으면 조용히 적어 둔다. 껐으면 알릴 것이 없다.
        state.hotkey_taken = true;
        assert_eq!(labels(&rows(&state, &TRAY))[5], "단축키 Alt+Shift+H (다른 앱이 사용 중)");
        state.toggle_hotkey();
        let off = rows(&state, &TRAY);
        assert!(labels(&off)[5] == "단축키 Alt+Shift+H" && matches!(off[5], Row::Item { checked: Some(false), .. }));
        let other = rows(&state, &Menu::Tray { visible: false, autostart: None });
        assert_eq!(labels(&other)[..2], ["보이기", "초기화 전 알림"]);
        let (version, url) = (Version::parse("9.0.1").unwrap(), "https://a.b/#widget");
        state.update = Some(Update { version, url: url.into(), replaces: false });
        let tray = rows(&state, &TRAY);
        assert_eq!(labels(&tray)[..3], ["새 버전 9.0.1 받기…", "-", "숨기기"]);
        assert!(matches!(&tray[0], Row::Item { action: Action::OpenLink(to), .. } if to == url));
        state.update = Some(Update { version, url: url.into(), replaces: true });
        let tray = rows(&state, &TRAY);
        assert_eq!(labels(&tray)[..2], ["새 버전 9.0.1 설치", "-"]);
        assert!(matches!(&tray[0], Row::Item { action: Action::Update, .. }));
    }

    #[test]
    fn 마우스와_키로_고른다() {
        let (state, mut tools) = (state(), tools());
        let mut menu = OpenMenu::new(rows(&state, &Menu::Game("g".into())), 1.5);
        let frame = menu.frame(&mut tools).clone();
        let area = frame.place(&Action::EditGame("g".into())).unwrap();
        assert!(area.right() < frame.w && area.bottom() < frame.h);
        // 할 수 없는 줄은 눌리지 않는다.
        assert!(frame.place(&Action::Undo).is_none());
        let at = (area.x + 5, area.y + 5);
        assert_eq!(menu.handle(Input::Move(at.0, at.1)), Choice::Stay);
        assert!(menu.dirty && menu.frame(&mut tools).items.len() == frame.items.len() + 1);
        assert_eq!(menu.handle(Input::Up(1, 1)), Choice::Stay);
        assert_eq!(menu.handle(Input::Up(at.0, at.1)), Choice::Pick(Action::EditGame("g".into())));
        let mut press = |key| {
            let choice = menu.handle(Input::Key(key));
            menu.frame(&mut tools);
            choice
        };
        press(Key::Down);
        assert_eq!(press(Key::Enter), Choice::Pick(Action::DeleteGame("g".into())));
        press(Key::Down);
        assert_eq!(press(Key::Enter), Choice::Pick(Action::CompleteGame("g".into())));
        press(Key::Up);
        assert_eq!(
            (press(Key::Space), press(Key::Escape)),
            (Choice::Pick(Action::DeleteGame("g".into())), Choice::Close)
        );
    }

    #[test]
    fn 설명은_길면_줄을_바꾼다() {
        let mut tools = tools();
        let short = tip("편집", 1.0, &mut tools);
        let long = tip(&"오늘 할 숙제가 남아 있어요 ".repeat(6), 1.0, &mut tools);
        assert!(short.w < 100 && long.w <= 320 + 18 + 20 && long.h > short.h + 20);
        assert!(tip("한 줄\n두 줄", 1.0, &mut tools).h > short.h + 10);
        let tray = OpenMenu::new(rows(&state(), &TRAY), 1.0).frame(&mut tools).clone();
        assert!((200..330).contains(&tray.w) && tray.spots.len() == 23, "{}", tray.w);
    }
}
