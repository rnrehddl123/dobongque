//! 위젯 프로그램. 창, 트레이, 파일, 서버에서 온 일을 `screen`에 전하고 그 결과를 화면에 올린다.
//!
//! 화면 스레드 하나가 모든 상태를 가진다. 기다릴 때는 다음에 할 일이 있는 때까지 잠든다.

use crate::action::{Action, Field, Id, Menu};
use crate::canvas::{Area, Color};
use crate::dialog::Dialog;
use crate::edit::{self, Edit};
use crate::file::File;
use crate::forms::{Form, Outcome, ServerForm};
use crate::info::{GameInfo, Today};
use crate::input::{Input, Key};
use crate::macros::{End, Report};
use crate::menu::{self, Choice, OpenMenu};
use crate::reminder::{self, FillingStamina, Notice, Reminders};
use crate::runner::{self, Running};
use crate::screen::{Request, Screen};
use crate::state::{SyncState, SyncStatus, Update};
use crate::sync::{Link, Login, News, download, log_in};
use crate::text::Fonts;
use crate::theme::{self, Icons};
use crate::tray::{Badge, Tray};
use crate::ui::{Frame, Tools};
use crate::view;
use crate::window::{self, Event, Kind, Surface, WAKE, Window, wide};
use crate::{autostart, font, lang, launch, picture, place, setup};
use dobongque_core::address::Address;
use dobongque_core::client::{Failure, FailureKind, SyncSettings};
use dobongque_core::origin;
use dobongque_core::store::Store;
use dobongque_core::sync::rebase;
use dobongque_core::templates::Templates;
use dobongque_core::time::{MINUTE, SECOND};
use dobongque_core::version::Version;
use dobongque_core::{AppData, DateTime};
use std::borrow::Cow;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Instant;
use windows_sys::Win32::Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Threading::INFINITE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

/// 작업 영역 끝에서 이만큼 안이면 붙인다 (DIP)
const REACH: f32 = 10.0;
/// 설명이 뜨기까지의 시간과, 방금 다른 설명을 보았을 때의 시간 (밀리초)
const TIP_DELAY: u64 = 600;
const NEXT_TIP_DELAY: u64 = 80;
/// 연달아 누른 체크를 한 번에 보낸다 (밀리초)
const SEND_DELAY: u64 = 400;
/// 저장 한 번에 파일 알림이 여러 개 오므로 잠깐 모았다가 본다 (밀리초)
const CHECK_DELAY: u64 = 300;
/// 저장하지 못했을 때 다시 해 보기까지 (밀리초)
const SAVE_RETRY: u64 = 3000;
/// 절전에서 깨어난 뒤 네트워크가 돌아올 때까지 기다리는 시간 (밀리초)
const WAKE_DELAY: u64 = 2000;
/// 창이 화면보다 작아도 이 높이를 넘지 않는다 (DIP). 이전 버전의 프리셋 창과 같다.
const DIALOG_HEIGHT: f32 = 643.0;

/// 그림자까지 직접 그리는 창.
struct Layer {
    window: Window,
    surface: Surface,
    at: (i32, i32),
    /// 창 전체의 불투명도
    alpha: u8,
}

impl Layer {
    fn new(window: Window) -> Self {
        Self { window, surface: Surface::default(), at: (i32::MIN, 0), alpha: 0xFF }
    }

    fn draw(&mut self, frame: &Frame, at: (i32, i32)) {
        let dirty = self.surface.draw(frame, Color::CLEAR);
        if !dirty.is_empty() {
            self.surface.show_on(&self.window, at, dirty, self.alpha);
        } else if at != self.at {
            self.window.move_to(at.0, at.1);
        }
        self.at = at;
    }

    /// 그림은 그대로 두고 불투명도만 바꾼다.
    fn set_alpha(&mut self, alpha: u8) {
        self.alpha = alpha;
        if !self.surface.area().is_empty() {
            self.surface.show_on(&self.window, self.at, self.surface.area(), alpha);
        }
    }
}

/// 화면에 쓰는 불투명도(%)를 Windows의 값으로 바꾼다.
fn alpha(percent: u8) -> u8 {
    (u32::from(percent.min(100)) * 255 / 100) as u8
}

/// 열려 있는 대화 상자. 창이 그림을 빌려 쓰므로 창을 먼저 닫는다.
struct Desk {
    window: Window,
    surface: Surface,
    dialog: Dialog,
    size: (i32, i32),
}

/// 제목 줄을 뺀 창 안쪽이 모니터에 들어가는 가장 큰 높이.
fn dialog_height(window: &Window, scale: f32, work: Area) -> i32 {
    let room = work.h - (window.outer_size(0, 0).1 + (16.0 * scale) as i32);
    room.min((DIALOG_HEIGHT * scale) as i32)
}

/// 브라우저에 넘길 주소. 파일에 손으로 적어 넣은 프로그램이나 폴더의 경로를 실행하지 않게 웹 주소만 받는다.
fn web_address(url: &str) -> Option<String> {
    Address::link(url)?;
    // 따옴표가 있으면 뒤쪽이 브라우저의 다른 실행 옵션으로 읽힐 수 있다.
    Some(url.trim().replace('"', "%22"))
}

/// 입력 칸이 얹혀 있는 자리.
#[derive(Clone, Copy, PartialEq)]
enum Slot {
    Widget,
    Dialog(Field),
}

/// 마우스가 가리키는 자리의 설명.
#[derive(Default)]
struct Tip {
    text: Option<Cow<'static, str>>,
    due: Option<u64>,
    /// 마지막으로 설명이 보이던 때
    seen: Option<u64>,
    layer: Option<Layer>,
}

/// 숙제 파일이 든 폴더가 바뀌기를 기다린다.
struct Watch(HANDLE);

impl Watch {
    fn new(folder: &Path) -> Option<Self> {
        let events = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
        let handle = unsafe { FindFirstChangeNotificationW(wide(&folder.to_string_lossy()).as_ptr(), 0, events) };
        (handle != INVALID_HANDLE_VALUE).then_some(Self(handle))
    }

    /// 다음 변경을 기다린다. 폴더가 없어졌으면 false.
    fn again(&self) -> bool {
        unsafe { FindNextChangeNotification(self.0) != 0 }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe { FindCloseChangeNotification(self.0) };
    }
}

/// 칸의 테두리에서 글자까지의 거리 (DIP)
fn field_pad(field: Field) -> f32 {
    if field == Field::Target { 1.0 } else { 9.0 }
}

enum PendingAccount {
    /// 직접 로그인한 결과는 자동으로 다시 연결해도 유지한다.
    Login(Login),
    /// 파일과 계정이 달랐다는 답은 해당 연결에서만 유효하다.
    Follow(u32, News),
}

pub struct App {
    file: File,
    screen: Screen,
    tools: Tools,
    clock: Instant,
    /// 마지막으로 알림을 확인한 분
    minute: i64,

    tip: Tip,
    menu: Option<(Layer, OpenMenu)>,
    typing: Option<(Slot, Edit)>,
    desk: Option<Desk>,
    tray: Tray,
    /// 마지막으로 트레이 아이콘을 눌러 보이거나 숨긴 때
    toggled: Option<u64>,
    layer: Layer,
    /// 위젯이 있는 모니터의 작업 영역
    work: Area,
    /// 사용자가 놓아둔 자리. 내용이 길어 올려 보일 때도 바꾸지 않는다.
    place: (i32, i32),
    /// 놓을 때 화면 안에 다 들어왔는지. 일부러 걸쳐 둔 위젯은 내용이 늘어도 올리지 않는다.
    fits: bool,
    /// 제목 줄을 끌고 있으면 위젯 왼쪽 위에서 마우스까지의 거리
    grab: Option<(i32, i32)>,
    topmost: bool,
    /// 화면에 올린 뒤에만 단축키를 받는다. 시험에서 만든 위젯이 쓰고 있는 위젯의 단축키를 가로채지 않는다.
    takes_hotkey: bool,
    /// 마지막으로 단축키를 받으려 했는지. 실패해도 켜져 있다.
    listening: bool,
    /// 실행이나 중지 버튼을 마지막으로 누른 때와 그 게임이나 숙제
    pressed: Option<(u64, Id)>,
    /// 돌고 있는 매크로의 프로세스
    running: Option<Running>,

    reminders: Reminders,
    filling: FillingStamina,
    /// 마지막 알림을 누르면 할 일
    noticed: Option<Action>,
    /// 나왔다고 알린 위젯. 위젯을 켤 때마다 버전 하나를 한 번만 알린다.
    told: Option<Version>,
    /// 지금 켜져 있는 실행 파일. 스스로 새 버전으로 바꿀 수 있을 때만 있다.
    program: Option<PathBuf>,
    /// 새 위젯을 받고 있는 연결의 번호
    updating: Option<u32>,
    /// 다 받아서 바꿀 새 위젯. 열린 창이 있으면 닫을 때까지 기다린다.
    received: Option<Vec<u8>>,
    /// 기본 파일을 쓰는 위젯만 자동 실행을 켜고 끈다.
    is_default: bool,
    /// 숙제 파일이 없어서 새로 시작했다.
    is_first: bool,
    /// 이 위젯을 내려받은 서버. 연결한 적이 없으면 연결 창에 채워 둔다.
    origin: Option<String>,

    settings: SyncSettings,
    link: Option<Link>,
    /// 연결할 때마다 올라간다. 끊은 연결에서 늦게 온 소식을 가려낸다.
    link_id: u32,
    /// 매크로가 끝난 뒤 처리할 계정 전환.
    pending_account: Option<PendingAccount>,
    news: Receiver<(u32, News)>,
    reporter: Sender<(u32, News)>,
    /// 서버에 보냈거나 보낼 때를 정해 둔 데이터의 번호
    sent: u64,
    /// 연결할 때의 `State::origin`
    origin_at: u64,

    send_at: Option<u64>,
    check_at: Option<u64>,
    save_at: Option<u64>,
    quitting: bool,
}

impl App {
    pub fn new(store: Store, is_default: bool) -> Result<Self, Box<dyn Error>> {
        let is_first = !store.path().exists();
        let (file, state) = File::open(store, DateTime::now())?;
        theme::set(state.data.theme);
        lang::set(lang::chosen(state.data.language));
        let mut tools = Tools { fonts: Fonts::new()?, icons: Icons::default() };
        let window = Window::new(Kind::Widget, tr!("도봉퀘", "DobongQue"), None)?;

        let unit = window::system_scale();
        let px = |dip: f64| (dip * f64::from(unit)).round() as i32;
        let saved = state.data.left.zip(state.data.top).map(|(left, top)| (px(left), px(top)));
        let side = (view::WIDTH * unit) as i32;
        let near = saved.map_or(Area::default(), |(x, y)| Area::new(x, y, side, side));
        let (work, scale) = window::monitor(near);
        let place = place::start(saved, (view::WIDTH * scale) as i32, work, scale);
        // 자리를 먼저 잡아야 창이 그 모니터의 배율을 따른다.
        window.move_to(place.0, place.1);

        let mut screen = Screen::new(state, scale, work.h - (16.0 * scale) as i32);
        screen.animates = window::animates();
        screen.frame(&mut tools);
        let (reporter, news) = channel();
        let mut app = Self {
            file,
            screen,
            tools,
            clock: Instant::now(),
            minute: 0,
            tip: Tip::default(),
            menu: None,
            typing: None,
            desk: None,
            tray: Tray::new(&window),
            toggled: None,
            layer: Layer::new(window),
            work,
            place,
            fits: true,
            grab: None,
            topmost: false,
            takes_hotkey: false,
            listening: false,
            pressed: None,
            running: None,
            reminders: Reminders::default(),
            filling: FillingStamina(DateTime::now()),
            noticed: None,
            told: None,
            program: std::env::current_exe().ok().filter(|program| setup::can_replace(program)),
            updating: None,
            received: None,
            is_default,
            is_first,
            origin: std::env::current_exe().and_then(|path| origin::read(&path)).ok().flatten(),
            settings: SyncSettings::default(),
            link: None,
            link_id: 0,
            pending_account: None,
            news,
            reporter,
            sent: 0,
            origin_at: 0,
            send_at: None,
            check_at: None,
            save_at: None,
            quitting: false,
        };
        app.settle();
        Ok(app)
    }

    // ───── 기다리기 ─────

    /// 위젯을 보이고 끝낼 때까지 돈다. `show`는 위젯을 한 번 더 실행하면, `quit`은 설치하거나 지우려고 이 위젯을 끝내야 하면 켜지는 이벤트다.
    pub fn run(mut self, show: HANDLE, quit: HANDLE) {
        self.paint();
        self.layer.window.show();
        self.takes_hotkey = true;
        self.settle();
        // 이전 버전이 그대로 적어 둔 토큰을 잠근다. 하지 못했으면 다음에 켤 때 다시 한다.
        let _ = SyncSettings::upgrade(self.file.path());
        self.start_sync();
        if self.is_first {
            self.welcome();
        }
        let (mut watch, mut looked) = (self.watch(), self.minute);
        while !self.quitting {
            let handles = [show, quit, watch.as_ref().map_or(null_mut(), |watch| watch.0)];
            let count = 2 + watch.is_some() as u32;
            let wait = self.wait_time();
            let woken =
                unsafe { MsgWaitForMultipleObjectsEx(count, handles.as_ptr(), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
            self.advance();
            if woken == WAIT_OBJECT_0 {
                self.show();
            } else if woken == WAIT_OBJECT_0 + 1 {
                self.finish_typing(true);
                self.quitting = true;
            } else if woken == WAIT_OBJECT_0 + 2 && count == 3 {
                self.check_at = Some(self.tick() + CHECK_DELAY);
                watch = watch.filter(Watch::again);
            }
            if watch.is_none() && looked != self.minute {
                // 폴더가 없어졌다가 다시 생겼을 수 있다. 1분마다 해 보고, 그동안 바뀐 것도 읽는다.
                (watch, looked) = (self.watch(), self.minute);
                self.check_at = watch.as_ref().map(|_| self.tick()).or(self.check_at);
            }
            self.dispatch();
            while let Ok((id, news)) = self.news.try_recv() {
                self.hear(id, news);
            }
            self.tell_broken();
            self.settle();
            self.replace();
            self.paint();
            if self.screen.is_moving() {
                // 화면이 한 번 그려질 때마다 한 장씩 보여 준다.
                unsafe { DwmFlush() };
            }
        }
        // 결과를 적을 위젯이 없는데 보이지 않는 프로그램만 남아 게임을 조작하지 않게 한다.
        if let Some(running) = &self.running {
            running.stop();
        }
    }

    fn watch(&self) -> Option<Watch> {
        self.file.path().parent().and_then(Watch::new)
    }

    /// 손상된 숙제 파일 대신 빈 목록으로 시작했으면 알린다. 화면의 알림 줄은 곧 사라지므로 트레이로도 남긴다.
    fn tell_broken(&mut self) {
        if !self.tray.is_shown() {
            return;
        }
        let Some(copy) = self.file.broken.take() else { return };
        let title =
            tr!("숙제 파일이 손상되어 새로 시작했어요", "Your task file was damaged, so DobongQue started fresh");
        let name = copy.file_name().unwrap_or_default().to_string_lossy();
        let text = trf!(
            "서버에 연결해 두었으면 숙제를 다시 받아 와요. 원래 내용은 {name}에 남겨 두었어요.",
            "If you're connected to a server, your tasks will sync back. The original file was kept as {name}."
        );
        self.tray.notify(title, &text);
        self.noticed = None;
        self.screen.state.say(title, false);
        self.redraw();
    }

    fn dispatch(&mut self) {
        let mut message = MSG::default();
        while !self.quitting {
            // 트레이 클릭처럼 다른 프로그램이 보낸 메시지는 PeekMessageW가 안에서 창 프로시저에 넘기고 0을 돌려준다.
            // 그래서 꺼낸 메시지가 없어도 줄에 선 일은 처리한다.
            let found = unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) } != 0;
            if !found {
                if !window::has_events() {
                    break;
                }
            } else if message.message == WM_QUIT {
                self.quitting = true;
            } else if !self.intercept(&message) {
                unsafe {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            while let Some((from, event)) = window::next_event() {
                self.advance();
                self.handle(from, event);
                self.settle();
            }
        }
    }

    fn tick(&self) -> u64 {
        self.clock.elapsed().as_millis() as u64
    }

    /// 다음에 할 일이 있는 때까지의 시간 (밀리초). 남은 시간 표시는 매 분 정각에 바뀐다.
    fn wait_time(&self) -> u32 {
        // 그리다가 입력을 끝냈으면 바로 저장하고 다시 그린다.
        if self.screen.is_moving() || self.screen.is_stale() || window::has_events() {
            return 0;
        }
        let minute = (MINUTE - DateTime::now().ticks() % MINUTE) / (SECOND / 1000) + 1;
        let dialog = self.desk.as_ref().and_then(|desk| desk.dialog.next_due());
        let dues = [self.screen.next_due(), dialog, self.tip.due, self.send_at, self.check_at, self.save_at];
        let tick = self.tick();
        let due = dues.into_iter().flatten().map(|due| due.saturating_sub(tick)).min();
        due.map_or(minute as u64, |due| due.min(minute as u64)).min(u64::from(INFINITE - 1)) as u32
    }

    /// 시계를 맞추고 때가 된 일을 한다.
    fn advance(&mut self) {
        let (tick, now) = (self.tick(), DateTime::now());
        self.screen.advance(tick, now);
        if let Some(desk) = &mut self.desk {
            desk.dialog.advance(&mut self.screen.state);
        }
        if now.ticks() / MINUTE != self.minute {
            self.minute = now.ticks() / MINUTE;
            self.remind();
            self.retry_hotkey();
            if let Some(desk) = &mut self.desk {
                desk.dialog.redraw();
            }
        }
        let due = |at: &mut Option<u64>| at.take_if(|at| *at <= tick).is_some();
        if due(&mut self.tip.due) {
            self.show_tip();
        }
        if due(&mut self.save_at) {
            self.save();
        }
        // 다른 프로그램이 쓰는 중이라 읽지 못했으면 다음 알림이 올 때 다시 본다.
        let origin = self.screen.state.origin;
        if due(&mut self.check_at) && self.file.check(&mut self.screen.state).is_ok() {
            // 외부에서 다른 파일로 바뀌었으면 이전 연결이 보내 둔 답을 받지 않도록 바로 끊는다.
            if origin != self.screen.state.origin {
                self.noticed = None;
                let reconnect =
                    self.link.take().is_some() || matches!(self.pending_account, Some(PendingAccount::Follow(..)));
                self.link_id += 1;
                if reconnect {
                    self.start_sync();
                }
            }
            self.redraw();
        }
        if due(&mut self.send_at)
            && let Some(link) = &self.link
        {
            link.send(self.screen.state.version, self.screen.state.data.clone());
        }
    }

    fn redraw(&mut self) {
        self.screen.redraw();
        if let Some(desk) = &mut self.desk {
            desk.dialog.redraw();
        }
    }

    // ───── 창에서 온 일 ─────

    fn handle(&mut self, from: HWND, event: Event) {
        let is = |window: &Window| window.handle() == from;
        match event {
            Event::TrayClicked => self.tray_clicked(),
            Event::Hotkey => self.hotkey_pressed(),
            Event::TrayMenu(x, y) => {
                self.retry_hotkey();
                let autostart = self.is_default.then(autostart::is_on);
                let visible = self.layer.window.is_visible();
                self.open_menu(&Menu::Tray { visible, autostart }, Area::new(x, y, 0, 0));
            }
            Event::NoticeClicked => {
                self.show();
                if let Some(action) = self.noticed.take() {
                    self.screen.perform(action);
                }
            }
            Event::TrayLost => self.tray.forget(),
            Event::Typed(id) => self.typed(id),
            Event::TypingLeft(id) => {
                // 창에서는 다른 프로그램에 다녀와도 이어서 적을 수 있게 그대로 둔다.
                if matches!(&self.typing, Some((Slot::Widget, edit)) if edit.id == id) {
                    self.finish_typing(true);
                }
            }
            _ if is(&self.layer.window) => self.widget_event(event),
            _ if self.menu.as_ref().is_some_and(|(layer, _)| is(&layer.window)) => self.menu_event(event),
            _ if self.desk.as_ref().is_some_and(|desk| is(&desk.window)) => self.dialog_event(event),
            _ => {}
        }
    }

    fn widget_event(&mut self, event: Event) {
        match event {
            Event::Input(input) if self.grab.is_some() => self.drag(input),
            Event::Input(input) => {
                self.screen.handle(input);
                self.screen.frame(&mut self.tools);
                self.point(input);
            }
            Event::Activated(false) => self.hide_tip(),
            Event::Scaled(dpi, x, y) => {
                let (before, now) = (self.screen.scale, dpi as f32 / 96.0);
                self.screen.scale = now;
                if let Some(grab) = &mut self.grab {
                    let keep = |distance: i32| (distance as f32 * now / before) as i32;
                    *grab = (keep(grab.0), keep(grab.1));
                } else {
                    self.place = (x, y);
                }
                self.rearrange();
            }
            Event::Rearranged => self.rearrange(),
            // 잠든 사이 끊긴 연결에서 대답을 기다리지 않고 새로 맞춘다.
            Event::Resumed if self.link.is_some() => self.send_at = Some(self.tick() + WAKE_DELAY),
            Event::Close => self.quitting = true,
            _ => {}
        }
    }

    /// 모니터, 작업 표시줄, 배율이 바뀐 뒤에 자리와 크기를 다시 정한다.
    fn rearrange(&mut self) {
        self.finish_typing(true);
        self.hide_tip();
        self.tray.forget();
        self.screen.animates = window::animates();
        // 창은 아직 이전 배율의 크기다.
        let (w, h) = ((view::WIDTH * self.screen.scale) as i32, self.layer.window.area().h);
        self.work = window::monitor(Area::new(self.place.0, self.place.1, w, h)).0;
        self.screen.max_height = self.work.h - (16.0 * self.screen.scale) as i32;
        if self.grab.is_none() && !place::is_reachable(self.place, w, self.work, self.screen.scale) {
            self.place = place::start(None, w, self.work, self.screen.scale);
        }
        self.redraw();
    }

    fn drag(&mut self, input: Input) {
        let Some(grab) = self.grab else { return };
        match input {
            Input::Move(x, y) => {
                // 좌표는 지금 위젯 자리를 기준으로 온다.
                let now = self.layer.window.area();
                let work = window::monitor(Area::new(now.x + x, now.y + y, 1, 1)).0;
                let to = Area { x: now.x + x - grab.0, y: now.y + y - grab.1, ..now };
                self.place = place::snap(to, work, (REACH * self.screen.scale) as i32);
                self.layer.window.move_to(self.place.0, self.place.1);
                self.layer.at = self.place;
            }
            Input::Up(..) | Input::Lost => {
                self.grab = None;
                let unit = f64::from(window::system_scale());
                let data = &mut self.screen.state.data;
                (data.left, data.top) = (Some(f64::from(self.place.0) / unit), Some(f64::from(self.place.1) / unit));
                self.screen.state.unsaved = true;
                self.work = window::monitor(self.layer.window.area()).0;
                self.screen.max_height = self.work.h - (16.0 * self.screen.scale) as i32;
                self.fits = self.layer.window.area().bottom() <= self.work.bottom();
                self.screen.redraw();
            }
            _ => {}
        }
    }

    fn show(&mut self) {
        // 창을 열어 둔 동안에는 위젯 대신 그 창을 앞으로 꺼낸다.
        if let Some(desk) = &self.desk {
            return desk.window.activate();
        }
        self.settle();
        self.place_widget();
        self.layer.window.activate();
    }

    fn hide(&mut self) {
        self.finish_typing(true);
        self.hide_tip();
        self.layer.window.hide();
    }

    fn toggle(&mut self) {
        if self.layer.window.is_visible() && self.desk.is_none() { self.hide() } else { self.show() }
    }

    /// 두 번 누르면 클릭이 두 번 온다. 나왔다가 바로 숨지 않게 두 번째는 버린다.
    /// 다른 창에 가려 있으면 숨기지 않고 앞으로 꺼낸다.
    fn tray_clicked(&mut self) {
        if self.toggled.is_some_and(|last| self.tick() - last < window::double_click_time()) {
            return;
        }
        if self.layer.window.is_covered() {
            self.show()
        } else {
            self.toggle()
        }
        self.toggled = Some(self.tick());
    }

    /// 숨겼거나 다른 프로그램을 쓰는 중이면 꺼내고, 위젯을 쓰는 중이면 숨긴다. 열어 둔 창은 숨기지 않고 앞으로 꺼낸다.
    fn hotkey_pressed(&mut self) {
        let in_use = self.layer.window.is_visible() && self.layer.window.is_active();
        self.close_menu();
        if in_use && self.desk.is_none() { self.hide() } else { self.show() }
    }

    /// 다른 앱이 쓰고 있던 단축키가 풀렸으면 이제 받는다.
    fn retry_hotkey(&mut self) {
        if self.screen.state.hotkey_taken {
            self.screen.state.hotkey_taken = !self.layer.window.listen(true);
        }
    }

    // ───── 메뉴 ─────

    fn open_menu(&mut self, target: &Menu, anchor: Area) {
        self.finish_typing(true);
        self.hide_tip();
        self.close_menu();
        let rows = menu::rows(&self.screen.state, target);
        let Ok(window) = Window::new(Kind::Menu, "", Some(&self.layer.window)) else { return };
        if rows.is_empty() {
            return;
        }
        let (work, scale) = window::monitor(anchor);
        let mut open = OpenMenu::new(rows, scale);
        let frame = open.frame(&mut self.tools);
        let at = place::below(anchor, (frame.w, frame.h), (menu::MARGIN * scale) as i32, work);
        let mut layer = Layer::new(window);
        layer.draw(frame, at);
        window::set_open_menu(Some(&layer.window));
        layer.window.activate();
        self.menu = Some((layer, open));
    }

    fn close_menu(&mut self) {
        window::set_open_menu(None);
        self.menu = None;
    }

    fn menu_event(&mut self, event: Event) {
        let Some((_, open)) = &mut self.menu else { return };
        let choice = match event {
            Event::Input(input) => open.handle(input),
            Event::Activated(false) | Event::Close => Choice::Close,
            _ => Choice::Stay,
        };
        window::set_cursor(crate::input::Cursor::Arrow);
        match choice {
            Choice::Stay => {}
            Choice::Close => self.close_menu(),
            Choice::Pick(action) => {
                self.close_menu();
                self.screen.perform(action);
            }
        }
    }

    // ───── 설명 ─────

    /// 마우스 모양과 설명을 가리키는 자리에 맞춘다.
    fn point(&mut self, input: Input) {
        let (cursor, text) = match &self.desk {
            Some(desk) => (desk.dialog.cursor(), desk.dialog.tip()),
            None => (self.screen.cursor(), self.screen.tip()),
        };
        match input {
            Input::Move(..) => window::set_cursor(cursor),
            Input::Leave => {}
            // 누르거나 넘기면 설명을 치우고, 다른 자리로 갈 때까지 다시 띄우지 않는다.
            Input::Down(..) | Input::Wheel { .. } | Input::Key(_) => return self.hide_tip(),
            // 핀처럼 누르면 설명이 바뀌는 버튼도 같은 자리로 본다.
            Input::Up(..) => {
                self.tip.text = text;
                return;
            }
            _ => return,
        }
        if text == self.tip.text {
            return;
        }
        self.hide_tip();
        let tick = self.tick();
        let recent = self.tip.seen.is_some_and(|seen| tick < seen + TIP_DELAY);
        self.tip.due = text.as_ref().map(|_| tick + if recent { NEXT_TIP_DELAY } else { TIP_DELAY });
        self.tip.text = text;
    }

    fn hide_tip(&mut self) {
        self.tip.due = None;
        if let Some(layer) = &self.tip.layer
            && layer.window.is_visible()
        {
            layer.window.hide();
            self.tip.seen = Some(self.tick());
        }
    }

    fn show_tip(&mut self) {
        let Some(text) = &self.tip.text else { return };
        if self.menu.is_some() || self.grab.is_some() {
            return;
        }
        let layer = match &mut self.tip.layer {
            Some(layer) => layer,
            empty => {
                let Ok(window) = Window::new(Kind::Tip, "", Some(&self.layer.window)) else { return };
                empty.insert(Layer::new(window))
            }
        };
        let (x, y) = window::pointer();
        let (work, scale) = window::monitor(Area::new(x, y, 1, 1));
        let frame = menu::tip(text, scale, &mut self.tools);
        // 마우스 화살표에 가리지 않게 그 아래에 놓는다.
        let anchor = Area::new(x, y - (4.0 * scale) as i32, 1, (24.0 * scale) as i32);
        let at = place::below(anchor, (frame.w, frame.h), (menu::MARGIN * scale) as i32, work);
        layer.draw(&frame, at);
        layer.window.show();
    }

    // ───── 글자 입력 ─────

    /// 입력 칸으로 가기 전에 가로채는 키. 가로챘으면 true.
    fn intercept(&mut self, message: &MSG) -> bool {
        const LETTER_A: usize = 0x41;
        let Some((slot, edit)) = &self.typing else { return false };
        if message.message != WM_KEYDOWN || message.hwnd != edit.handle() {
            return false;
        }
        if message.wParam == LETTER_A && unsafe { GetKeyState(VK_CONTROL.into()) } < 0 {
            edit.select(true);
            return true;
        }
        let Some(key) = window::key(message.wParam) else { return false };
        // 노트에서는 Enter와 위아래 키가 줄을 바꾸고 옮긴다. 저장은 Ctrl+Enter다.
        let writes = *slot == Slot::Dialog(Field::Note) && matches!(key, Key::Enter | Key::Up | Key::Down);
        if writes && !(key == Key::Enter && unsafe { GetKeyState(VK_CONTROL.into()) } < 0) {
            return false;
        }
        if !matches!(key, Key::Enter | Key::Escape | Key::Tab(_) | Key::Up | Key::Down) {
            return false;
        }
        let slot = *slot;
        self.advance();
        match slot {
            Slot::Widget => self.typing_key(key),
            Slot::Dialog(_) => self.dialog_event(Event::Input(Input::Key(key))),
        }
        self.settle();
        true
    }

    fn typing_key(&mut self, key: Key) {
        let Some((_, edit)) = &self.typing else { return };
        match key {
            Key::Tab(by) => {
                let from = self.screen.typing().cloned();
                self.finish_typing(true);
                self.screen.tab_from(from, by);
            }
            Key::Enter if self.screen.typing() == Some(&Action::TypeName) => {
                self.screen.typed(&edit.text());
                self.screen.perform(Action::AddTyped);
            }
            Key::Up | Key::Down => {
                self.screen.commit(&edit.text());
                self.screen.nudge(if key == Key::Up { 1 } else { -1 });
                if self.screen.typing() != Some(&Action::TypeName) {
                    edit.set_text(&self.screen.typing_text());
                    edit.select(true);
                }
            }
            Key::Escape => self.finish_typing(false),
            _ => self.finish_typing(true),
        }
    }

    fn typed(&mut self, id: u16) {
        let Some((slot, edit)) = &self.typing else { return };
        if edit.id != id {
            return;
        }
        match slot {
            Slot::Widget => self.screen.typed(&edit.text()),
            Slot::Dialog(_) => {
                if let Some(desk) = &mut self.desk {
                    desk.dialog.typed(edit.text());
                }
            }
        }
    }

    /// 위젯의 칸 위에 입력 칸을 얹는다. 이미 그 칸이면 글자만 새로 채운다.
    fn type_on(&mut self, action: Action) {
        if self.screen.typing() == Some(&action)
            && let Some((Slot::Widget, edit)) = &self.typing
        {
            edit.set_text(&self.screen.typing_text());
            return edit.focus(false);
        }
        self.finish_typing(true);
        let numeric = action != Action::TypeName;
        self.screen.set_typing(Some(action));
        let text = self.screen.typing_text();
        let field = if numeric { Field::Target } else { Field::Name };
        match Edit::open(&self.layer.window, false, &self.look(field, self.screen.scale), &text) {
            Ok(mut edit) => {
                if !numeric {
                    edit.set_hint(view::new_task_hint().into());
                }
                edit.set_alpha(self.layer.alpha);
                self.typing = Some((Slot::Widget, edit));
            }
            Err(_) => return self.screen.set_typing(None),
        }
        self.settle();
        self.paint();
        if let Some((_, edit)) = &self.typing {
            edit.focus(numeric);
        }
    }

    /// 그 칸을 그릴 때와 같은 글꼴로 적게 한다.
    fn look(&self, field: Field, scale: f32) -> edit::Look<'_> {
        let centered = field == Field::Target;
        let numeric = field.is_number();
        let (size, weight) = if centered { (12.0, 600) } else { (13.0, 400) };
        edit::Look {
            family: self.tools.fonts.family(),
            size: (size * scale).round() as i32,
            weight,
            centered,
            numeric,
            password: field == Field::Password,
            lines: field == Field::Note,
            limit: field.limit(),
        }
    }

    fn finish_typing(&mut self, keep: bool) {
        let Some((slot, edit)) = self.typing.take() else { return };
        if slot == Slot::Widget {
            if keep {
                self.screen.typed(&edit.text());
                self.screen.commit(&edit.text());
            }
            self.screen.set_typing(None);
        }
    }

    // ───── 대화 상자 ─────

    fn open_form(&mut self, form: Form) {
        if self.desk.is_some() {
            return self.show();
        }
        self.finish_typing(true);
        self.hide_tip();
        if !self.layer.window.is_visible() {
            self.show();
        }
        let Ok(window) = Window::new(Kind::Dialog, form.title(), Some(&self.layer.window)) else { return };
        window.color_title();
        // 위젯이 있는 모니터의 가운데에 놓는다.
        window.move_to(self.work.x + self.work.w / 2, self.work.y + self.work.h / 2);
        let scale = window.dpi() as f32 / 96.0;
        let surface = Surface::default();
        surface.attach(&window);
        let dialog = Dialog::new(form, scale, dialog_height(&window, scale, self.work));
        self.desk = Some(Desk { window, surface, dialog, size: (0, 0) });
        self.paint();
        self.layer.window.enable(false);
        if let Some(desk) = &self.desk {
            desk.window.activate();
        }
        self.settle();
    }

    fn close_form(&mut self) {
        self.finish_typing(false);
        // 위젯을 먼저 살려야 창을 닫을 때 다른 프로그램이 앞으로 나오지 않는다.
        self.layer.window.enable(true);
        self.desk = None;
        self.hide_tip();
        self.screen.redraw();
    }

    fn dialog_event(&mut self, event: Event) {
        let Some(desk) = &mut self.desk else { return };
        let input = match event {
            Event::Input(input) => input,
            Event::Close => Input::Key(Key::Escape),
            Event::Activated(on) => {
                if let (true, Some((_, edit))) = (on, &self.typing) {
                    unsafe { SetFocus(edit.handle()) };
                }
                return;
            }
            Event::Scaled(dpi, ..) => {
                let (scale, work) = (dpi as f32 / 96.0, window::monitor(desk.window.area()).0);
                (desk.dialog.scale, desk.dialog.max_height) = (scale, dialog_height(&desk.window, scale, work));
                desk.dialog.redraw();
                return self.finish_typing(false);
            }
            _ => return,
        };
        let outcome = desk.dialog.handle(input, &mut self.screen.state);
        desk.dialog.frame(&self.screen.state, &mut self.tools);
        self.point(input);
        match outcome {
            Outcome::Stay | Outcome::Focus(_) => {}
            Outcome::Close => self.close_form(),
            Outcome::Replace(form) => {
                self.close_form();
                self.open_form(*form);
            }
            Outcome::OpenUrl(url) => self.open_url(&url),
            Outcome::Copy(text) => self.copy(&text),
            Outcome::Exchange { code, url } => {
                // 코드를 채워 주지 않는 페이지도 있어 붙여 넣을 수 있게 먼저 복사한다.
                self.copy(&code);
                self.open_url(&url);
            }
            Outcome::PickIcon => self.pick_icon(),
            Outcome::PickLaunch => self.pick_launch(),
            Outcome::Connect { url, user, password } => {
                self.pending_account.take_if(|pending| matches!(pending, PendingAccount::Login(_)));
                log_in(url, user, password, self.report());
            }
            Outcome::Disconnect => self.disconnect(),
        }
        self.screen.redraw();
    }

    fn copy(&mut self, text: &str) {
        if !self.layer.window.copy(text) {
            if let Some(desk) = &mut self.desk {
                desk.dialog.copy_failed();
            }
            self.screen.state.say(tr!("복사하지 못했어요. 다시 눌러 주세요", "Couldn't copy. Please try again"), false);
        }
    }

    /// 파일을 고르는 동안 창에서 온 일은 줄에 섰다가 닫은 뒤에 처리한다.
    fn pick_icon(&mut self) {
        let Some(desk) = &mut self.desk else { return };
        let Some(path) = picture::pick(desk.window.handle()) else { return };
        if let Form::Game(form) = &mut desk.dialog.form {
            form.picked(picture::load(&path));
            desk.dialog.redraw();
        }
    }

    fn pick_launch(&mut self) {
        let Some(desk) = &mut self.desk else { return };
        let picked = match &desk.dialog.form {
            Form::Game(form) => launch::pick(&desk.window, form.launch(), launch::Use::Game),
            Form::Task(form) => launch::pick(&desk.window, form.launch(), launch::Use::Task),
            _ => None,
        };
        let Some(picked) = picked else { return };
        match &mut desk.dialog.form {
            Form::Game(form) => form.picked_launch(picked),
            Form::Task(form) => form.picked_launch(picked),
            _ => {}
        }
        desk.dialog.redraw();
    }

    /// 그 게임이나 숙제의 버튼을 방금 눌렀는지. 두 번 누르면 두 번 켜거나, 켜자마자 멈추지 않게 두 번째는 버린다.
    fn just_pressed(&mut self, id: &str) -> bool {
        let (tick, time) = (self.tick(), window::double_click_time());
        let twice = self.pressed.as_ref().is_some_and(|(last, before)| before == id && tick - last < time);
        if !twice {
            self.pressed = Some((tick, id.into()));
        }
        twice
    }

    fn launch(&mut self, id: &str) {
        if self.just_pressed(id) {
            return;
        }
        let state = &mut self.screen.state;
        let Some(path) = state.launch_path(id) else { return };
        match launch::open(&self.layer.window, path) {
            Ok(()) => state.say(tr!("게임을 실행했어요", "Game launched"), false),
            Err(error) => state.say(error, false),
        }
        // 켜는 데 걸린 시간은 빼야 그동안 줄을 선 두 번째 클릭도 거른다.
        self.pressed = Some((self.tick(), id.into()));
        self.screen.redraw();
    }

    /// 숙제의 매크로만 멈추거나 차례에서 뺀다.
    fn stop_task(&mut self, id: &str) {
        if self.screen.state.stop_macro(id) {
            self.stop_running();
        }
        self.redraw();
    }

    /// 돌고 있는 매크로를 멈추고 차례를 비운다.
    fn stop_macros(&mut self) {
        if self.screen.state.stop_macros() {
            self.stop_running();
        }
        self.redraw();
    }

    /// 프로세스를 끝낸다. 결과는 다른 매크로처럼 끝났다는 소식으로 온다.
    fn stop_running(&mut self) {
        if !self.running.as_ref().is_some_and(Running::stop) {
            self.screen.state.stop_failed();
        }
    }

    /// 돌고 있는 매크로가 없으면 다음 차례를 시작하고, 차례가 다 비었으면 어떻게 끝났는지 알린다.
    fn run_next(&mut self) {
        while let Some(next) = self.screen.state.next_macro() {
            let (report, number) = (self.report(), next.number);
            let done = move |end, result| report(News::Macro { number, end, report: result });
            match runner::start(&self.layer.window, &next, self.file.path(), done) {
                Ok(running) => {
                    if let Some(log) = &running.log {
                        self.screen.state.macro_started(log.to_string_lossy().into_owned());
                    }
                    self.running = Some(running);
                }
                Err(why) => self.screen.state.macro_ended(number, End::NotStarted(why), Report::default()),
            }
            // 켜는 데 걸린 시간은 빼야 그동안 줄을 선 두 번째 클릭도 거른다.
            let tick = self.tick();
            self.pressed.iter_mut().for_each(|(last, _)| *last = tick);
            self.redraw();
        }
        // 위젯을 숨겨 두었을 수 있으므로 실패와 여럿의 결과는 윈도우 알림으로도 알린다.
        if let Some(notice) = self.screen.state.macros_over() {
            self.notify(notice);
        }
    }

    fn macro_ended(&mut self, number: u64, end: End, report: Report) {
        // 끝나는 순간에 누른 중지가 다시 실행으로 읽히지 않게 한다.
        if let Some((id, ..)) = self.screen.state.macros.running() {
            self.pressed = Some((self.tick(), id.into()));
        }
        self.running = None;
        self.screen.state.macro_ended(number, end, report);
        self.redraw();
    }

    fn open_log(&mut self, path: &str) {
        if !runner::show(&self.layer.window, path) {
            self.screen.state.say(tr!("로그를 열지 못했어요", "Couldn't open the log"), false);
            self.redraw();
        }
    }
    fn open_url(&mut self, url: &str) {
        let (owner, show) = (self.layer.window.handle(), SW_SHOWNORMAL);
        let done = web_address(url).map_or(0, |url| unsafe {
            ShellExecuteW(owner, w!("open"), wide(&url).as_ptr(), null(), null(), show) as isize
        });
        if done <= 32 {
            self.screen.state.say(tr!("브라우저를 열지 못했어요", "Couldn't open the browser"), false);
            self.screen.redraw();
        }
    }

    // ───── 요청과 저장 ─────

    /// 일을 하나 처리한 뒤마다 부른다. 창이 할 일을 하고 바뀐 것을 저장한다.
    fn settle(&mut self) {
        loop {
            let requests = self.screen.requests();
            if requests.is_empty() {
                break;
            }
            requests.into_iter().for_each(|request| self.fulfil(request));
        }
        if self.screen.state.unsaved && self.save_at.is_none() {
            self.save();
        }
        // 매크로가 숙제 파일을 읽을 수 있으므로 저장한 뒤에 켠다.
        self.run_next();
        if self.link.is_some() && self.origin_at != self.screen.state.origin {
            // 백업을 되돌렸거나 명령줄이 서버와 맞췄다. 보내던 것의 답을 지금 숙제에 얹지 않게 새로 연결한다.
            self.link = None;
            self.link_id += 1;
            self.start_sync();
        }
        if !self.quitting
            && self.desk.is_none()
            && self.typing.is_none()
            && !self.screen.state.macros.is_busy()
            && let Some(pending) = self.pending_account.take()
        {
            match pending {
                PendingAccount::Login(login) => self.hear(self.link_id, News::LoggedIn(Ok(login))),
                PendingAccount::Follow(id, news) => self.hear(id, news),
            }
            // 처음 쓰는 계정이면 템플릿 선택 창을 여는 요청도 바로 처리한다.
            return self.settle();
        }
        if self.link.is_some() && self.sent != self.screen.state.version {
            self.sent = self.screen.state.version;
            self.send_at.get_or_insert(self.tick() + SEND_DELAY);
        }
        if self.topmost != self.screen.state.data.topmost {
            self.topmost = self.screen.state.data.topmost;
            self.layer.window.set_topmost(self.topmost);
        }
        self.apply_look();
        let listens = self.takes_hotkey && !self.screen.state.data.mute_hotkey;
        if self.listening != listens {
            self.listening = listens;
            // 다른 앱이 먼저 쓰고 있어도 창을 띄우지 않고 트레이 메뉴에만 적는다.
            self.screen.state.hotkey_taken = !self.layer.window.listen(listens) && listens;
        } // 다음 입력은 지금 상태로 만든 화면에 맞춰 처리한다.
        self.screen.frame(&mut self.tools);
    }

    /// 테마와 언어, 불투명도가 바뀌었으면 이미 띄운 창까지 모두 맞춘다.
    fn apply_look(&mut self) {
        let data = &self.screen.state.data;
        let (theme, alpha) = (data.theme, alpha(data.opacity));
        if theme::current() != theme {
            theme::set(theme);
            self.close_menu();
            self.hide_tip();
            if let Some(desk) = &mut self.desk {
                desk.window.color_title();
                desk.surface.forget();
            }
            self.redraw();
        }
        let language = lang::chosen(self.screen.state.data.language);
        if lang::current() != language {
            lang::set(language);
            self.close_menu();
            self.hide_tip();
            if let Some(desk) = &self.desk {
                desk.window.set_title(desk.dialog.form.title());
            }
            // 이미 만들어 둔 동기화 설명은 다시 맞추면서 새로 적는다.
            if self.link.is_some() {
                self.send_at = Some(self.tick());
            } else if self.screen.state.sync.state == SyncState::NeedsLogin {
                self.start_sync();
            } else {
                self.screen.state.sync = SyncStatus::off();
            }
            self.redraw();
        }
        if self.layer.alpha != alpha {
            self.layer.set_alpha(alpha);
            if let Some((_, edit)) = &self.typing {
                edit.set_alpha(alpha);
            }
        }
    }

    fn fulfil(&mut self, request: Request) {
        match request {
            Request::MoveWindow => {
                self.grab = self.screen.pointer();
                self.hide_tip();
            }
            Request::HideWindow => self.hide(),
            Request::ToggleWindow => self.toggle(),
            Request::OpenServer => {
                let known = |value: &Option<String>| value.clone().unwrap_or_default();
                let url = self.settings.server_url.clone().or_else(|| self.origin.clone());
                let form = ServerForm::new(&known(&url), &known(&self.settings.user_id));
                self.open_form(Form::Server(form));
            }
            Request::OpenForm(form) => self.open_form(*form),
            Request::OpenUrl(url) => self.open_url(&url),
            Request::Launch(id) => self.launch(&id),
            Request::RunGame(id) if !self.just_pressed(&id) => self.screen.state.queue_game(&id),
            Request::RunTask(id) if !self.just_pressed(&id) => self.screen.state.queue_macro(&id),
            Request::StopTask(id) if !self.just_pressed(&id) => self.stop_task(&id),
            Request::RunGame(_) | Request::RunTask(_) | Request::StopTask(_) => {}
            Request::StopMacros => self.stop_macros(),
            Request::OpenLog(path) => self.open_log(&path),
            // 메뉴에서 이어 여는 메뉴는 고른 줄이 이미 사라졌으므로 마우스 자리에 연다.
            Request::OpenMenu(menu, area) if area == Area::default() => {
                let (x, y) = window::pointer();
                self.open_menu(&menu, Area::new(x, y, 0, 0));
            }
            Request::OpenMenu(menu, area) => {
                let (x, y) = self.layer.at;
                self.open_menu(&menu, Area { x: area.x + x, y: area.y + y, ..area });
            }
            Request::Type(action) => self.type_on(action),
            Request::SetAutostart(on) => {
                if autostart::set(on).is_err() {
                    self.screen
                        .state
                        .say(tr!("자동 실행 설정을 바꾸지 못했어요", "Couldn't change the startup setting"), false);
                }
            }
            Request::Update => self.update(),
            Request::Quit => self.quitting = true,
        }
    }

    fn save(&mut self) {
        let version = self.screen.state.version;
        let origin = self.screen.state.origin;
        if let Err(error) = self.file.save(&mut self.screen.state) {
            self.save_at = Some(self.tick() + SAVE_RETRY);
            self.screen.state.say(trf!("저장하지 못했어요. {error}", "Couldn't save. {error}"), false);
        }
        if origin != self.screen.state.origin {
            self.noticed = None;
        }
        // 밖에서 바뀐 것과 합쳤으면 화면도 달라진다.
        if version != self.screen.state.version || self.save_at.is_some() {
            self.redraw();
        }
    }

    fn remind(&mut self) {
        let state = &self.screen.state;
        let due = self.reminders.check(&state.data, state.now);
        let filling = self.filling.check(&state.data, state.now);
        due.into_iter().chain(filling).for_each(|notice| self.notify(notice));
    }

    fn notify(&mut self, notice: Notice) {
        self.tray.notify(notice.title, &notice.text);
        self.noticed = Some(notice.action);
    }

    // ───── 동기화 ─────

    fn report(&self) -> impl Fn(News) + Send + 'static + use<> {
        let (reporter, id, window) = (self.reporter.clone(), self.link_id, self.layer.window.handle() as isize);
        move |news| {
            // 위젯이 끝났으면 받을 곳이 없다.
            if reporter.send((id, news)).is_ok() {
                unsafe { PostMessageW(window as HWND, WAKE, 0, 0) };
            }
        }
    }

    fn set_sync(&mut self, state: SyncState, tip: impl Into<String>) {
        self.screen.state.sync = SyncStatus { state, tip: tip.into() };
        self.redraw();
    }

    fn start_sync(&mut self) {
        match SyncSettings::load(self.file.path()) {
            Ok(settings) => self.settings = settings,
            Err(failure) => return self.set_sync(SyncState::NeedsLogin, failure.text()),
        }
        let given = |value: &Option<String>| value.clone().filter(|value| !value.trim().is_empty());
        if let Some((url, token)) = given(&self.settings.server_url).zip(given(&self.settings.token)) {
            self.connect(&url, &token);
        }
    }

    fn connect(&mut self, url: &str, token: &str) {
        self.link = None;
        self.link_id += 1;
        self.screen.state.update = None;
        let state = &self.screen.state;
        match Link::open(url, token, self.report()) {
            Ok(link) => {
                link.send(state.version, state.data.clone());
                (self.sent, self.send_at, self.origin_at) = (state.version, None, state.origin);
                self.link = Some(link);
            }
            Err(failure) => self.set_sync(SyncState::NeedsLogin, failure.text()),
        }
    }

    /// 서버의 템플릿을 받아 두고 바로 보여 준다. 저장하지 못하면 다음에 켤 때 다시 받는다.
    fn use_templates(&mut self, templates: Templates) {
        let _ = templates.save(self.file.path());
        let state = &mut self.screen.state;
        let notice = reminder::new_codes(&state.data, &state.templates, &templates, state.now);
        state.templates = Arc::new(templates);
        notice.into_iter().for_each(|notice| self.notify(notice));
        if let Some(desk) = &mut self.desk {
            desk.dialog.renew(&self.screen.state);
        }
        self.redraw();
    }

    /// 서버에 지금 것보다 새 위젯이 있으면 트레이 메뉴에 넣고 알린다. 누르면 스스로 바꾸고, 그럴 수 없으면 받는 웹을 연다.
    fn offer(&mut self, version: Version) {
        let is_newer = Version::parse(env!("CARGO_PKG_VERSION")).is_some_and(|mine| version > mine);
        let server = self.settings.server_url.as_deref().filter(|_| is_newer);
        let replaces = self.program.is_some();
        self.screen.state.update = server.map(|url| Update {
            version,
            url: format!("{}/#widget", url.trim().trim_end_matches('/')),
            replaces,
        });
        let Some(update) = &self.screen.state.update else { return };
        if self.told.replace(version) != Some(version) {
            let how = if replaces {
                tr!("새 버전으로 바꾸고 다시 켜요", "update and restart")
            } else {
                tr!("받는 곳을 열어요", "open the download page")
            };
            let text = trf!(
                "{version} 버전을 받을 수 있어요. 여기를 누르면 {how}.",
                "Version {version} is available. Click here to {how}."
            );
            self.notify(Notice {
                title: tr!("새 위젯이 나왔어요", "A new widget is available"),
                text,
                action: update.action(),
            });
        }
    }

    /// 새 위젯을 받기 시작한다. 이미 받고 있으면 기다린다.
    fn update(&mut self) {
        let account = self.settings.server_url.clone().zip(self.settings.token.clone());
        let Some((url, token)) = account.filter(|_| self.screen.state.update.is_some()) else { return };
        if self.updating != Some(self.link_id) && self.received.is_none() {
            self.updating = Some(self.link_id);
            download(url, token, self.report());
        }
        self.screen.state.say(
            tr!(
                "새 위젯을 받고 있어요. 다 받으면 다시 켜져요",
                "Downloading the new widget. It will restart when ready"
            ),
            false,
        );
        self.redraw();
    }

    fn downloaded(&mut self, result: Result<Vec<u8>, Failure>) {
        self.updating = None;
        match result {
            Ok(program) => {
                self.received = Some(program);
                if self.desk.is_some() {
                    self.screen.state.say(
                        tr!(
                            "새 위젯을 받았어요. 창을 닫으면 바꿔요",
                            "New widget downloaded. Close the dialog to update"
                        ),
                        false,
                    );
                }
            }
            Err(failure) => self
                .screen
                .state
                .say(trf!("새 위젯을 받지 못했어요. {failure}", "Couldn't download the new widget. {failure}"), false),
        }
        self.redraw();
    }

    /// 받아 둔 새 위젯으로 바꾸고 끝낸다. 적던 것과 돌던 매크로를 잃지 않게 열린 창이 없고 다 저장한 뒤에 한다.
    /// 바꾸지 못하면 쓰던 위젯을 그대로 쓰면서 받는 웹을 연다.
    fn replace(&mut self) {
        let busy = self.desk.is_some() || self.typing.is_some() || self.screen.state.macros.is_busy();
        if self.quitting || busy || self.save_at.is_some() {
            return;
        }
        let Some((program, bytes)) = self.program.clone().zip(self.received.take()) else { return };
        match setup::replace(&program, &bytes, std::env::args_os().skip(1)) {
            Ok(()) => {
                // 이어서 켜지는 새 위젯이 단축키를 받는다.
                self.layer.window.listen(false);
                self.quitting = true;
            }
            Err(error) => {
                // 다시 눌러도 같을 것이므로 이제부터는 웹에서 받게 한다.
                self.program = None;
                let url = self.screen.state.update.as_mut().map(|update| {
                    update.replaces = false;
                    update.url.clone()
                });
                url.into_iter().for_each(|url| self.open_url(&url));
                self.screen.state.say(
                    trf!(
                        "위젯을 바꾸지 못했어요. 웹에서 받아 주세요. {error}",
                        "Couldn't update the widget. Please download it from the web. {error}"
                    ),
                    false,
                );
                self.redraw();
            }
        }
    }

    /// 프리텐다드를 받아 설치한다. 설치했으면 `done`을 부른다.
    pub fn install_font(&self, done: impl FnOnce() + Send + 'static) {
        let (report, language) = (self.report(), lang::current());
        thread::spawn(move || {
            // 실패한 이유를 화면과 같은 말로 적는다.
            lang::set(language);
            let result = font::install();
            if result.is_ok() {
                done();
            }
            report(News::Font(result));
        });
    }

    /// 설치한 글꼴로 바로 바꾼다. 적고 있는 입력 칸은 다음에 열 때 바뀐다.
    fn use_font(&mut self, result: Result<(), String>) {
        let text = match result {
            Ok(()) => {
                if let Ok(fonts) = Fonts::new() {
                    self.tools.fonts = fonts;
                }
                if self.tools.fonts.has_pretendard() {
                    tr!("프리텐다드를 설치했어요", "Pretendard is installed").into()
                } else {
                    tr!(
                        "프리텐다드를 설치했어요. 다음에 켤 때 적용돼요",
                        "Pretendard is installed. It applies next time"
                    )
                    .into()
                }
            }
            Err(error) => trf!(
                "프리텐다드를 설치하지 못했어요. 다음에 켤 때 다시 해 볼게요. {error}",
                "Couldn't install Pretendard. It will retry next time. {error}"
            ),
        };
        self.screen.state.say(text, false);
        self.redraw();
    }

    fn use_account(&mut self, settings: SyncSettings) {
        self.pending_account = None;
        self.settings = settings;
        self.keep_settings();
        self.start_sync();
    }

    fn defer_account(&mut self, pending: PendingAccount) {
        self.pending_account = Some(pending);
        self.screen
            .state
            .say(tr!("매크로가 끝나면 계정을 바꿀게요", "Accounts will switch when the macros finish"), false);
        self.redraw();
    }

    /// 처음 켰다. 서버의 웹에서 받은 위젯이면 로그인부터 하게 한다. 새 계정이면 로그인한 뒤에 게임을 고른다.
    fn welcome(&mut self) {
        if self.origin.is_some() && self.link.is_none() {
            self.screen.perform(Action::OpenServer);
        } else {
            self.choose_games();
        }
    }

    /// 비어 있으면 템플릿에서 게임을 고르게 한다.
    fn choose_games(&mut self) {
        if self.screen.state.data.games.is_empty() && self.desk.is_none() {
            self.screen.perform(Action::AddGame);
        }
    }

    /// 이 PC의 숙제를 다른 계정의 것으로 바꾸고 연결한다. 쓰던 것은 따로 보관한다.
    /// 바꾸지 못했으면 연결하지 않은 채 숙제와 설정을 그대로 두고 false.
    fn switch_account(&mut self, login: Login) -> bool {
        // 바꾸다 꺼져도 한 계정의 숙제를 다른 계정의 토큰으로 보내지 않게 토큰부터 지운다.
        let had = !self.screen.state.data.games.is_empty();
        let before = std::mem::take(&mut self.settings);
        self.link = None;
        self.link_id += 1;
        let cleared = SyncSettings { token: None, ..before.clone() }.save(self.file.path()).is_ok();
        if cleared && self.file.switch(&mut self.screen.state, &login.account).is_ok() {
            self.noticed = None;
            let kept = if had {
                tr!(
                    "계정을 바꿨어요. 쓰던 숙제는 이 PC에 보관했어요",
                    "Switched accounts. Your previous tasks were kept on this PC"
                )
            } else {
                tr!("계정을 바꿨어요", "Switched accounts")
            };
            self.screen.state.say(kept, false);
            self.use_account(login.settings);
            return true;
        }
        self.settings = before;
        self.keep_settings();
        self.screen.state.say(
            tr!(
                "파일을 저장하지 못해 계정을 바꾸지 않았어요",
                "Couldn't save the file, so the account wasn't switched"
            ),
            false,
        );
        self.redraw();
        false
    }

    /// 파일의 숙제가 로그인한 계정의 것이 아니었다. 그 계정으로 로그인했을 때처럼 바꾼다.
    fn follow_account(&mut self, account: String, is_new: bool, templates: Option<Templates>) {
        let base = &self.screen.state.data.sync_base;
        if base.as_ref().is_none_or(|base| base.server_id == account) {
            // 소식이 오는 사이에 파일이 바로잡혔다.
            return self.start_sync();
        }
        if let Some(templates) = templates {
            self.use_templates(templates);
        }
        let login = Login { settings: self.settings.clone(), account, is_new, templates: None };
        if !self.switch_account(login) {
            // 다시 연결하면 같은 일이 되풀이된다.
            return self.set_sync(
                SyncState::Offline,
                tr!(
                    "이 PC의 숙제가 로그인한 계정의 것이 아니에요. 파일을 저장하지 못해 바꾸지 않았고, 서버에도 올리지 않았어요",
                    "The tasks on this PC belong to another account. The file couldn't be saved, so nothing was switched or uploaded"
                ),
            );
        }
        if is_new {
            self.choose_games();
        }
    }

    /// 동기화를 끄고 토큰을 지운다. 이 PC의 숙제는 그대로 남는다.
    fn disconnect(&mut self) {
        self.pending_account = None;
        self.link = None;
        self.link_id += 1;
        self.settings.token = None;
        self.keep_settings();
        self.screen.state.update = None;
        self.screen.state.sync = SyncStatus::off();
        self.redraw();
    }

    fn keep_settings(&mut self) {
        if let Err(failure) = self.settings.save(self.file.path()) {
            self.screen.state.say(failure.text(), false);
        }
    }

    fn hear(&mut self, id: u32, news: News) {
        // 글꼴과 매크로는 서버와의 연결과 상관없다.
        if id != self.link_id && !matches!(news, News::Font(_) | News::Macro { .. }) {
            return;
        }
        match news {
            News::Syncing => self.set_sync(SyncState::Syncing, tr!("서버와 맞추는 중…", "Syncing with the server…")),
            News::Synced { version, sent, data, changed } => {
                // 외부 변경이나 백업 복원 직후 도착한 이전 연결의 답은 버린다.
                if self.origin_at != self.screen.state.origin {
                    return;
                }
                let state = &mut self.screen.state;
                let AppData { games, sync_base, .. } = *data;
                if let (Some(current), Some(reply)) = (&state.data.sync_base, &sync_base)
                    && current.server_id != reply.server_id
                {
                    return;
                }
                if version != state.version {
                    // 보낸 뒤에 고친 것을 서버의 답 위에 얹는다. 곧 다시 보내므로 아직 맞추는 중이다.
                    let mine = state.data.games.clone();
                    let server = sync_base.as_ref().map_or("", |base| &base.server_id);
                    let games = if games == sent { Ok(mine) } else { rebase(server, sent, mine, games) };
                    if let Ok(games) = games {
                        state.adopt(games, sync_base);
                        self.redraw();
                    }
                    return;
                }
                if changed {
                    state.adopt(games, sync_base);
                }
                let user = self.settings.user_id.as_deref().filter(|user| !user.is_empty());
                let user = user.map(|user| format!("{user} · ")).unwrap_or_default();
                let url = self.settings.server_url.as_deref().unwrap_or_default();
                let tip = trf!("서버와 동기화됨 · {user}{url}", "Synced · {user}{url}");
                self.set_sync(SyncState::Synced, tip);
            }
            news @ News::WrongAccount { .. } if self.screen.state.macros.is_busy() => {
                // 사용자가 직접 로그인한 계정이 이전 연결의 답보다 우선이다.
                self.link = None;
                if !matches!(self.pending_account, Some(PendingAccount::Login(_))) {
                    self.defer_account(PendingAccount::Follow(id, news));
                }
            }
            News::WrongAccount { account, is_new, templates } => {
                self.follow_account(account, is_new, templates.map(|templates| *templates));
            }
            News::Templates(templates) => self.use_templates(*templates),
            News::Widget(version) => self.offer(version),
            News::Downloaded(result) => self.downloaded(result),
            News::Failed(failure) if failure.kind == FailureKind::Unauthorized => {
                self.link = None;
                self.set_sync(SyncState::NeedsLogin, failure.text());
            }
            News::Failed(failure) => {
                self.set_sync(
                    SyncState::Offline,
                    trf!("{failure} (로컬에서는 계속 쓸 수 있어요)", "{failure} (You can keep using it offline)"),
                );
            }
            News::LoggedIn(Ok(mut login)) => {
                if matches!(&self.desk, Some(desk) if matches!(desk.dialog.form, Form::Server(_))) {
                    self.close_form();
                }
                let data = &self.screen.state.data;
                // 서버에 있는 숙제가 먼저다. 이 PC의 숙제는 원래 그 계정의 것이거나, 연결한 적이 없고 계정도 비어 있을 때만 올린다.
                let keep = match &data.sync_base {
                    Some(base) => base.server_id == login.account,
                    None => login.is_new || data.games.is_empty(),
                };
                if !keep && self.screen.state.macros.is_busy() {
                    return self.defer_account(PendingAccount::Login(login));
                }
                if let Some(templates) = login.templates.take() {
                    self.use_templates(templates);
                }
                let is_new = login.is_new;
                if keep {
                    self.use_account(login.settings);
                } else if !self.switch_account(login) {
                    self.start_sync();
                }
                if is_new {
                    self.choose_games();
                }
            }
            News::Font(result) => self.use_font(result),
            News::Macro { number, end, report } => self.macro_ended(number, end, report),
            News::LoggedIn(Err(failure)) => {
                if let Some(desk) = &mut self.desk
                    && let Form::Server(form) = &mut desk.dialog.form
                {
                    form.failed(failure.text());
                    desk.dialog.redraw();
                } else {
                    self.screen.state.say(failure.text(), false);
                    self.screen.redraw();
                }
            }
        }
    }

    // ───── 그리기 ─────

    fn paint(&mut self) {
        let state = &self.screen.state;
        let games = GameInfo::all(&state.data.games, state.now);
        let badge = Badge::of(Today::of(&games));
        self.tray.update(badge, badge.tip(&games), &mut self.tools);
        if let Some((layer, open)) = &mut self.menu {
            layer.draw(open.frame(&mut self.tools), layer.at);
        }
        if self.layer.window.is_visible() || self.layer.at.0 == i32::MIN {
            self.place_widget();
        }
        self.paint_dialog();
    }

    /// 위젯을 그리고 자리를 맞춘다. 숨겨 둔 위젯을 꺼내기 전에도 부른다.
    fn place_widget(&mut self) {
        let frame = self.screen.frame(&mut self.tools);
        let h = frame.h;
        let (x, mut y) = self.place;
        if self.fits && self.grab.is_none() {
            y = place::fit(y, h, self.work);
        }
        self.layer.draw(frame, (x, y));
        if let Some((Slot::Widget, edit)) = &mut self.typing {
            let Some(area) = self.screen.typing_area() else { return self.finish_typing(true) };
            let field = if self.screen.typing() == Some(&Action::TypeName) { Field::Name } else { Field::Target };
            edit.set_back(self.layer.surface.color(area.x + area.w / 2, area.y + area.h / 2));
            edit.place(area, (field_pad(field) * self.screen.scale) as i32, (x, y));
        }
    }

    fn paint_dialog(&mut self) {
        let Some(desk) = &mut self.desk else { return };
        let frame = desk.dialog.frame(&self.screen.state, &mut self.tools);
        let size = (frame.w, frame.h);
        let dirty = desk.surface.draw(frame, theme::dialog());
        if size != desk.size {
            let (w, h) = desk.window.outer_size(size.0, size.1);
            // 처음에는 가운데에 놓고, 내용이 늘면 왼쪽 위를 지키되 화면을 넘지 않게 한다.
            let mut to = self.work.center(w, h);
            if desk.size != (0, 0) {
                // 위젯과 다른 모니터로 옮겨 두었을 수 있다.
                let now = desk.window.area();
                to = Area::new(now.x, place::fit(now.y, h, window::monitor(now).0), w, h);
            }
            desk.window.set_area(to);
            desk.size = size;
        }
        if !dirty.is_empty() {
            desk.surface.invalidate(&desk.window, dirty);
        }
        self.type_in_dialog();
    }

    /// 창에서 적고 있는 칸에 입력 칸을 맞춘다.
    fn type_in_dialog(&mut self) {
        let Some(desk) = &mut self.desk else { return };
        let Some((field, area)) = desk.dialog.typing() else { return self.finish_typing(false) };
        let (text, scale) = (desk.dialog.form.text(field), desk.dialog.scale);
        let renewed = desk.dialog.take_renewed();
        let opened = !matches!(&self.typing, Some((now, _)) if *now == Slot::Dialog(field));
        if opened {
            self.finish_typing(false);
            let Some(desk) = &self.desk else { return };
            let Ok(edit) = Edit::open(&desk.window, true, &self.look(field, scale), &text) else { return };
            self.typing = Some((Slot::Dialog(field), edit));
        }
        let (Some(desk), Some((_, edit))) = (&self.desk, &mut self.typing) else { return };
        edit.set_hint(desk.dialog.form.hint(field, &self.screen.state));
        edit.set_back(desk.surface.color(area.x + area.w / 2, area.y + area.h / 2));
        edit.place(area, (field_pad(field) * scale) as i32, (0, 0));
        if opened {
            // 노트는 모두 선택해 두면 이어 적으려다 통째로 지우기 쉬우므로 끝에서 시작한다.
            edit.focus(field != Field::Note);
        } else if renewed {
            edit.set_text(&text);
            edit.select(field.is_number());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::FormAction;
    use crate::file::tests::Folder;
    use crate::macros::Phase;
    use dobongque_core::presets::PRESETS;
    use dobongque_core::stamina::Stamina;
    use dobongque_core::{Game, Language, SyncCheckpoint, Task, TaskKind};

    /// 창을 보이거나 트레이에 넣지 않고 만든 위젯.
    fn app(store: &Store) -> App {
        let mut app = App::new(store.clone(), false).unwrap();
        app.place_widget();
        app
    }

    fn send(app: &mut App, event: Event) {
        app.handle(app.layer.window.handle(), event);
        app.settle();
        app.place_widget();
    }

    /// 96dpi 기준의 자리.
    fn at(app: &App, x: f32, y: f32) -> (i32, i32) {
        ((x * app.screen.scale) as i32, (y * app.screen.scale) as i32)
    }

    #[test]
    fn 배율이_바뀌면_크기와_자리를_다시_정한다() {
        let (_folder, store) = Folder::new();
        let mut app = app(&store);
        for dpi in [96, 144, 192, 120] {
            send(&mut app, Event::Scaled(dpi, 100, 40));
            let now = app.layer.window.area();
            assert_eq!((now.x, now.w), (100, (view::WIDTH * dpi as f32 / 96.0) as i32));
            // 배율이 커서 넘치면 그만큼 올라간다.
            assert!(now.y == 40 || now.y < 40 && now.bottom() == app.work.bottom());
            assert!(now.bottom() <= app.work.bottom() && app.screen.max_height < app.work.h);
        }
        // 화면 밖으로 밀려나면 보이는 곳으로 돌아온다.
        app.place = (99_999, 99_999);
        send(&mut app, Event::Rearranged);
        assert!(app.layer.window.area().right() <= app.work.right());
        // 배율이 커지면서 밀려났으면 커진 폭으로 자리를 정한다.
        for dpi in [96, 192] {
            send(&mut app, Event::Scaled(dpi, 99_999, 40));
            assert!(app.layer.window.area().right() <= app.work.right(), "{dpi}");
        }
    }

    #[test]
    fn 창의_배율이_바뀌면_높이의_한도도_바뀐다() {
        let (_folder, store) = Folder::new();
        let mut app = app(&store);
        app.choose_games();
        app.settle();
        let window = app.desk.as_ref().unwrap().window.handle();
        let limits = [96, 192, 96].map(|dpi| {
            app.handle(window, Event::Scaled(dpi, 0, 0));
            app.desk.as_ref().unwrap().dialog.max_height
        });
        assert!(limits[0] == limits[2] && limits[0] < limits[1] && limits[1] < app.work.h, "{limits:?}");
    }

    #[test]
    fn 다른_계정으로_로그인하면_그_계정의_숙제로_바꾼다() {
        let (folder, store) = Folder::new();
        let game = |id: &str| Game { id: id.into(), name: id.into(), ..Game::default() };
        let base = Some(SyncCheckpoint { server_id: "me".into(), games: vec![game("g")] });
        store.save(&mut AppData { games: vec![game("g")], sync_base: base, ..AppData::default() }, None).unwrap();
        let mut app = app(&store);
        let login = |app: &mut App, account: &str, is_new: bool| {
            // 연결할 수 없는 주소라 서버의 대답은 오지 않는다.
            let settings = SyncSettings {
                server_url: Some("http://127.0.0.1:1".into()),
                user_id: Some(account.into()),
                token: Some(format!("token-{account}")),
            };
            app.hear(
                app.link_id,
                News::LoggedIn(Ok(Login { settings, account: account.into(), is_new, templates: None })),
            );
            app.settle();
        };
        let now = |app: &App| {
            let games: Vec<_> = app.screen.state.data.games.iter().map(|g| g.id.clone()).collect();
            (games.join(" "), SyncSettings::load(store.path()).unwrap().token.unwrap())
        };
        // 같은 계정이면 숙제가 그대로다.
        login(&mut app, "me", false);
        assert!(app.desk.is_none() && app.link.is_some() && now(&app) == ("g".into(), "token-me".into()));
        // 다른 계정이면 묻지 않고 비운다. 서버의 것은 첫 동기화 때 온다.
        login(&mut app, "friend", false);
        assert!(app.desk.is_none() && now(&app) == (String::new(), "token-friend".into()));
        login(&mut app, "me", false);
        assert_eq!(now(&app), ("g".into(), "token-me".into()));
        // 빈 계정이면 템플릿에서 고르게 한다.
        login(&mut app, "new", true);
        assert!(
            now(&app).0.is_empty() && matches!(&app.desk, Some(desk) if matches!(desk.dialog.form, Form::Presets(_)))
        );
        app.close_form();

        // 연결한 적 없는 숙제는 계정이 비어 있을 때만 올리고, 아니면 보관한다.
        app.screen.state.adopt(vec![game("mine")], None);
        login(&mut app, "empty", true);
        assert!(app.desk.is_none() && now(&app) == ("mine".into(), "token-empty".into()));
        login(&mut app, "full", false);
        assert!(now(&app) == (String::new(), "token-full".into()));
        assert!(folder.path().join("data.account-local1.json").exists());
    }

    #[test]
    fn 웹_주소만_연다() {
        assert_eq!(web_address("https://example.com@other.example/path"), None);
        assert_eq!(web_address(" https://a.b/c?d=1 ").as_deref(), Some("https://a.b/c?d=1"));
        assert_eq!(web_address("http://a.b/\" --옵션").as_deref(), Some("http://a.b/%22 --옵션"));
        for bad in ["calc.exe", r"C:\x.exe", r"\\host\share\x.exe", "file:///C:/x.exe", "ms-settings:", "", "https://"]
        {
            assert_eq!(web_address(bad), None, "{bad}");
        }
    }

    #[test]
    fn 절전에서_깨면_바로_맞춘다() {
        let (_folder, store) = Folder::new();
        let mut app = app(&store);
        // 연결하지 않았으면 할 일이 없다.
        send(&mut app, Event::Resumed);
        assert_eq!(app.send_at, None);
        app.connect("http://127.0.0.1:1", "token");
        assert!(app.link.is_some() && app.send_at.is_none());
        send(&mut app, Event::Resumed);
        assert!(app.send_at.is_some_and(|at| at <= app.tick() + WAKE_DELAY));
    }

    #[test]
    fn 웹에서_받은_위젯은_그_서버의_연결_창부터_연다() {
        let (_folder, store) = Folder::new();
        let mut app = app(&store);
        let opened = |app: &mut App| {
            app.settle();
            let form = app.desk.as_ref().map(|desk| desk.dialog.form.clone());
            app.close_form();
            form.unwrap()
        };
        // 직접 빌드한 위젯에는 붙은 주소가 없다.
        assert_eq!(app.origin, None);
        app.welcome();
        assert!(matches!(opened(&mut app), Form::Presets(_)));
        app.origin = Some("https://a.b".into());
        app.welcome();
        assert_eq!(opened(&mut app), Form::Server(ServerForm::new("https://a.b", "")));
        // 연결했던 서버가 있으면 그것이 먼저다.
        (app.settings.server_url, app.settings.user_id) = (Some("https://c.d".into()), Some("me".into()));
        app.screen.perform(Action::OpenServer);
        assert_eq!(opened(&mut app), Form::Server(ServerForm::new("https://c.d", "me")));
    }

    #[test]
    fn 새_위젯은_버전마다_한_번만_알린다() {
        let (_folder, store) = Folder::new();
        let mut app = app(&store);
        app.program = None;
        app.settings.server_url = Some("https://a.b/".into());
        let mut hear = |text: &str| {
            app.hear(app.link_id, News::Widget(Version::parse(text).unwrap()));
            let update =
                app.screen.state.update.as_ref().map(|update| (update.version.to_string(), update.url.clone()));
            (update, app.noticed.take())
        };
        // 같거나 오래된 것은 알리지 않는다.
        for old in [env!("CARGO_PKG_VERSION"), "0.0.1"] {
            assert_eq!(hear(old), (None, None));
        }
        let url = "https://a.b/#widget".to_owned();
        let offered = |version: &str| Some((version.to_owned(), url.clone()));
        assert_eq!(hear("99.0.0"), (offered("99.0.0"), Some(Action::OpenLink(url.clone()))));
        assert_eq!(hear("99.0.0"), (offered("99.0.0"), None), "메뉴에는 남기고 다시 알리지 않는다");
        assert_eq!(hear("99.0.1"), (offered("99.0.1"), Some(Action::OpenLink(url.clone()))));
        assert_eq!(hear("0.0.1").0, None, "서버에서 빼면 메뉴에서도 뺀다");
        assert_eq!(web_address(&url), Some(url));
    }

    #[test]
    fn 새_위젯은_누르면_한_번만_받고_창을_닫은_뒤에_바꾼다() {
        let (folder, store) = Folder::new();
        let mut app = app(&store);
        let program = folder.path().join("DobongQue.exe");
        std::fs::write(&program, "쓰던 것").unwrap();
        app.program = Some(program.clone());
        // 연결할 수 없는 주소라 서버의 대답은 오지 않는다.
        (app.settings.server_url, app.settings.token) = (Some("http://127.0.0.1:1".into()), Some("token".into()));
        app.screen.perform(Action::Update);
        app.settle();
        assert_eq!(app.updating, None, "새 위젯이 없으면 받지 않는다");
        app.hear(app.link_id, News::Widget(Version::parse("99.0.0").unwrap()));
        assert_eq!(app.noticed.take(), Some(Action::Update));
        app.screen.perform(Action::Update);
        app.settle();
        assert_eq!(app.updating, Some(app.link_id));
        // 받는 사이에 연 창에서 적던 것을 잃지 않는다.
        app.choose_games();
        app.settle();
        app.hear(app.link_id, News::Downloaded(Ok(b"not a program".to_vec())));
        app.replace();
        assert!(app.received.is_some() && app.updating.is_none());
        app.close_form();
        // 켜지지 않는 파일이면 쓰던 것으로 되돌리고 웹에서 받게 한다. 시험에서 브라우저를 열지 않게 주소를 비운다.
        app.screen.state.update.as_mut().unwrap().url.clear();
        app.replace();
        assert!(!app.quitting && app.received.is_none() && app.program.is_none());
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "쓰던 것");
        assert!(matches!(app.screen.state.update.as_ref().unwrap().action(), Action::OpenLink(_)));
    }

    #[test]
    fn 받은_템플릿을_저장하고_바로_보인다() {
        let (_folder, store) = Folder::new();
        let mut app = app(&store);
        app.choose_games();
        app.settle();
        let games = PRESETS[..2].to_vec();
        let templates = Templates { version: "new".into(), games };
        app.hear(app.link_id, News::Templates(Box::new(templates.clone())));
        app.settle();
        let Some(Desk { dialog, .. }) = &app.desk else { panic!() };
        assert_eq!(dialog.form, Form::Presets(crate::forms::PresetForm::new(&app.screen.state)));
        app.close_form();
        // 다시 켜면 연결되기 전에도 그 템플릿을 쓴다.
        drop(app);
        assert_eq!(*self::app(&store).screen.state.templates, templates);
    }

    #[test]
    fn 행동력_버튼은_떠_있는_입력_칸까지_바꾼다() {
        let (_folder, store) = Folder::new();
        let stamina = Stamina { count: 132, max: 240, seconds: 360, at: DateTime::now() };
        let game = Game { id: "g".into(), name: "게임".into(), stamina: Some(stamina), ..Game::default() };
        store.save(&mut AppData { games: vec![game], ..AppData::default() }, None).unwrap();
        let mut app = app(&store);
        app.screen.perform(Action::OpenStamina("g".into()));
        app.settle();
        let typed = |app: &App| app.typing.as_ref().unwrap().1.text();
        let press = |app: &mut App, action: FormAction| {
            let desk = app.desk.as_mut().unwrap();
            let frame = desk.dialog.frame(&app.screen.state, &mut app.tools);
            let (area, window) = (frame.place(&Action::Form(action)).unwrap(), desk.window.handle());
            for input in [Input::Down(area.x + 3, area.y + 3), Input::Up(area.x + 3, area.y + 3)] {
                app.handle(window, Event::Input(input));
            }
            app.paint();
        };
        assert_eq!(typed(&app), "132");
        press(&mut app, FormAction::Spend(40));
        press(&mut app, FormAction::Spend(20));
        assert_eq!(typed(&app), "72");
        press(&mut app, FormAction::Submit);
        app.settle();
        assert!(app.desk.is_none() && app.typing.is_none());
        assert_eq!(store.reload().unwrap().0.games[0].stamina.as_ref().unwrap().count, 72);
    }

    #[test]
    fn 끌어_놓은_자리를_저장한다() {
        let (_folder, store) = Folder::new();
        let mut app = app(&store);
        app.place = (200, 100);
        app.place_widget();
        let (x, y) = at(&app, 150.0, 35.0);
        send(&mut app, Event::Input(Input::Down(x, y)));
        // 위젯이 따라오므로 다음 좌표는 옮긴 자리를 기준으로 온다.
        for _ in 0..3 {
            send(&mut app, Event::Input(Input::Move(x + 30, y + 20)));
        }
        assert_eq!((app.layer.window.area().x, app.layer.window.area().y), (290, 160));
        // 끌면서 배율이 다른 모니터로 넘어가도 잡은 곳을 놓치지 않는다.
        let scale = app.screen.scale;
        send(&mut app, Event::Scaled((scale * 192.0) as u32, 0, 0));
        send(&mut app, Event::Input(Input::Move(2 * x, 2 * y)));
        assert_eq!((app.layer.window.area().x, app.layer.window.area().y), (290, 160));
        send(&mut app, Event::Input(Input::Up(2 * x, 2 * y)));
        send(&mut app, Event::Input(Input::Move(5, 5)));
        assert_eq!(app.place, (290, 160));
        let (unit, saved) = (f64::from(window::system_scale()), store.reload().unwrap().0);
        assert_eq!((saved.left, saved.top), (Some(290.0 / unit), Some(160.0 / unit)));
        // 다시 켜면 그 자리에서 뜬다.
        drop(app);
        assert_eq!(self::app(&store).place, (290, 160));
    }

    #[test]
    fn 단축키는_숨겼으면_꺼내고_창을_열었으면_숨기지_않는다() {
        let (_folder, store) = Folder::new();
        let mut app = app(&store);
        assert!(!app.takes_hotkey && !app.listening, "시험에서는 진짜 단축키를 쓰지 않는다");
        assert!(!app.layer.window.is_visible());
        send(&mut app, Event::Hotkey);
        assert!(app.layer.window.is_visible());
        app.choose_games();
        app.settle();
        send(&mut app, Event::Hotkey);
        assert!(app.layer.window.is_visible() && app.desk.is_some());
        app.close_form();
        app.hide();
        send(&mut app, Event::Hotkey);
        assert!(app.layer.window.is_visible());
        app.hide();
    }

    #[test]
    fn 단축키를_받지_못해도_조용히_적어_둔다() {
        let (_folder, store) = Folder::new();
        let mut app = app(&store);
        // 이미 누가 쓰고 있으면 이 창도 받지 못하므로 어느 쪽이든 실패한다.
        let other = Window::new(Kind::Widget, "", None).unwrap();
        other.listen(true);
        app.takes_hotkey = true;
        app.settle();
        assert!(app.listening && app.screen.state.hotkey_taken && app.desk.is_none());
        assert_eq!(app.screen.state.toast, None);
        app.screen.perform(Action::ToggleHotkey);
        app.settle();
        assert!(!app.listening && !app.screen.state.hotkey_taken);
        assert!(store.reload().unwrap().0.mute_hotkey);
    }

    #[test]
    fn 테마와_불투명도를_바로_바꾸고_저장한다() {
        let (_folder, store) = Folder::new();
        let mut app = app(&store);
        app.choose_games();
        app.settle();
        app.paint();
        let backs = |app: &App| {
            let desk = app.desk.as_ref().unwrap();
            // 위젯은 가운데 위의 빈 제목 줄, 창은 왼쪽 위 모서리
            let (x, y) = at(app, 150.0, 20.0);
            (app.layer.surface.color(x, y), desk.surface.color(1, 1))
        };
        let dark = backs(&app);
        assert_eq!(dark.1, theme::dialog());
        app.screen.perform(Action::ToggleTheme);
        app.screen.perform(Action::SetOpacity(70));
        app.settle();
        app.paint();
        let light = backs(&app);
        assert!(theme::current() == dobongque_core::Theme::Light && light.1 == theme::dialog() && light.1 != dark.1);
        assert!(light.0 != dark.0 && app.layer.alpha == 178);
        let saved = store.reload().unwrap().0;
        assert_eq!((saved.opacity, saved.theme), (70, dobongque_core::Theme::Light));
        // 명령줄에서 바꿔도 따라가고, 다시 켜도 그대로다.
        let mut theirs = saved;
        theirs.opacity = 100;
        store.save(&mut theirs, None).unwrap();
        app.file.check(&mut app.screen.state).unwrap();
        app.settle();
        assert_eq!(app.layer.alpha, 255);
        drop(app);
        theme::set(dobongque_core::Theme::Dark);
        self::app(&store);
        assert_eq!(theme::current(), dobongque_core::Theme::Light);
    }

    #[test]
    fn 언어를_바로_바꾸고_저장한다() {
        let (_folder, store) = Folder::new();
        let data = AppData { language: Some(Language::Korean), ..AppData::default() };
        store.save(&mut data.clone(), None).unwrap();
        let mut app = app(&store);
        app.choose_games();
        app.settle();
        let sync = |app: &App| app.screen.state.sync.tip.clone();
        assert_eq!(sync(&app), "서버에 연결되어 있지 않아요");
        app.screen.perform(Action::SetLanguage(Language::English));
        app.settle();
        app.paint();
        assert_eq!((lang::current(), sync(&app).as_str()), (Language::English, "Not connected to a server"));
        assert_eq!(app.desk.as_ref().unwrap().dialog.form.title(), "Add game");
        assert_eq!(store.reload().unwrap().0.language, Some(Language::English));
        // 다시 켜도 그대로고, 명령줄에서 바꿔도 따라간다.
        drop(app);
        lang::set(Language::Korean);
        let mut app = self::app(&store);
        assert_eq!(lang::current(), Language::English);
        store.save(&mut data.clone(), None).unwrap();
        app.file.check(&mut app.screen.state).unwrap();
        app.settle();
        assert_eq!(lang::current(), Language::Korean);
    }

    #[test]
    fn 글꼴_소식은_연결이_바뀌어도_듣는다() {
        let (_folder, store) = Folder::new();
        let mut app = app(&store);
        app.link_id += 1;
        app.hear(0, News::Font(Err("이유".into())));
        assert!(app.screen.state.toast.take().unwrap().text.contains("이유"));
        app.hear(0, News::Font(Ok(())));
        assert!(app.screen.state.toast.take().unwrap().text.contains("설치했어요"));
    }

    #[test]
    fn 없는_실행_파일은_이유를_알린다() {
        let (_folder, store) = Folder::new();
        let game = Game { id: "g".into(), name: "게임".into(), ..Game::default() };
        let launch_paths = [("g".to_owned(), r"C:\없는 폴더\게임.exe".to_owned())].into();
        store.save(&mut AppData { games: vec![game], launch_paths, ..AppData::default() }, None).unwrap();
        let mut app = app(&store);
        app.screen.perform(Action::LaunchGame("g".into()));
        app.settle();
        assert!(app.screen.state.toast.as_ref().unwrap().text.contains("찾지 못했어요"));
    }

    /// 게임 하나에 `(이름, 횟수, 명령)`마다 매크로를 건 숙제가 있는 위젯.
    fn macro_app(folder: &Folder, store: &Store, tasks: &[(&str, i32, &str)]) -> App {
        std::fs::create_dir_all(folder.path()).unwrap();
        let task = |id: &str, target| Task { id: id.into(), name: id.into(), target, ..Task::default() };
        let all = tasks.iter().map(|(id, target, _)| task(id, *target)).collect();
        let game = Game { id: "g".into(), name: "게임".into(), tasks: all, ..Game::default() };
        let path = |id: &str, command: &str| {
            runner::tests::shortcut(folder.path(), id, command).to_string_lossy().into_owned()
        };
        let task_launch_paths = tasks.iter().map(|(id, _, command)| (id.to_string(), path(id, command))).collect();
        store.save(&mut AppData { games: vec![game], task_launch_paths, ..AppData::default() }, None).unwrap();
        app(store)
    }

    fn press(app: &mut App, action: Action) {
        app.pressed = None;
        app.screen.perform(action);
        app.settle();
    }

    /// 그 버튼을 누른 것으로 적혀 있는지 보고, 시험이 느려도 방금 누른 것이 되게 한다.
    fn hold(app: &mut App, id: &str) {
        assert_eq!(app.pressed.take().unwrap().1, id);
        app.pressed = Some((app.tick(), id.into()));
    }

    /// 돌던 매크로가 끝났다는 소식을 듣는다.
    fn finish(app: &mut App) {
        let (id, news) = app.news.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        // 그 사이 서버와 다시 연결해도 듣는다.
        app.link_id += 1;
        app.hear(id, news);
        app.settle();
    }

    fn toast(app: &App) -> String {
        app.screen.state.toast.as_ref().map_or(String::new(), |toast| toast.text.clone())
    }

    fn phase(app: &App, id: &str) -> Phase {
        app.screen.state.macros.phase(id)
    }

    #[test]
    fn 매크로_차례가_다_끝나면_계정을_바꾼다() {
        let (folder, store) = Folder::new();
        let mut app = macro_app(&folder, &store, &[("a", 1, "exit 0"), ("b", 1, "exit 0")]);
        let base = |id: &str| Some(SyncCheckpoint { server_id: id.into(), games: vec![] });
        app.screen.state.data.sync_base = base("first");
        app.screen.state.unsaved = true;
        let mut second = app.screen.state.data.clone();
        second.sync_base = base("second");
        second.task_launch_paths.insert("b".into(), r"C:\second\b.exe".into());
        Store::new(folder.path().join("data.account-second.json")).unwrap().save(&mut second, None).unwrap();
        press(&mut app, Action::RunGame("g".into()));
        let login = Login { settings: offline(), account: "second".into(), is_new: false, templates: None };
        app.hear(app.link_id, News::LoggedIn(Ok(login)));
        // 같은 계정에서 동기화 연결만 새로 만들어도 직접 로그인한 요청은 남는다.
        app.link_id += 1;
        app.hear(app.link_id, News::WrongAccount { account: "third".into(), is_new: false, templates: None });
        assert!(app.pending_account.is_some() && toast(&app).contains("매크로가 끝나면"));
        for id in ["a", "b"] {
            assert_eq!(phase(&app, id), Phase::Running);
            assert_eq!(store.reload().unwrap().0.sync_base, base("first"));
            let (link, news) = app.news.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
            app.hear(link, news);
            app.settle();
        }
        assert!(app.pending_account.is_none() && app.screen.state.macros.log("a").is_none());
        assert_eq!(store.reload().unwrap().0, second);
        let old = Store::new(folder.path().join("data.account-first.json")).unwrap().reload().unwrap().0;
        assert!(old.games[0].tasks.iter().all(|task| task.count == 1));
    }

    #[test]
    fn 다른_계정의_파일을_복원하면_이전_알림과_대기열을_비운다() {
        let (folder, store) = Folder::new();
        let mut app = macro_app(&folder, &store, &[("a", 1, "exit 0"), ("b", 1, "exit 0")]);
        app.screen.state.data.sync_base = Some(SyncCheckpoint { server_id: "first".into(), games: vec![] });
        app.screen.state.unsaved = true;
        press(&mut app, Action::RunGame("g".into()));
        app.noticed = Some(Action::OpenLog("old.log".into()));
        let mut second = store.reload().unwrap().0;
        second.sync_base = Some(SyncCheckpoint { server_id: "second".into(), games: vec![] });
        store.save(&mut second, None).unwrap();
        app.check_at = Some(0);
        app.advance();
        assert!(app.noticed.is_none() && app.screen.state.macros.waiting().next().is_none());
        finish(&mut app);
        assert!(app.running.is_none());
        assert_eq!(store.reload().unwrap().0, second);
    }

    #[test]
    fn 연결을_끊으면_매크로_뒤로_미룬_자동_전환을_취소한다() {
        let (folder, store) = Folder::new();
        let mut app = macro_app(&folder, &store, &[("a", 1, "exit 0")]);
        app.screen.state.data.sync_base = Some(SyncCheckpoint { server_id: "first".into(), games: vec![] });
        app.screen.state.unsaved = true;
        press(&mut app, Action::RunGame("g".into()));
        app.hear(app.link_id, News::WrongAccount { account: "second".into(), is_new: false, templates: None });
        assert!(app.pending_account.is_some());
        app.disconnect();
        assert!(app.pending_account.is_none());
        finish(&mut app);
        assert_eq!(app.screen.state.task("a").unwrap().count, 1);
        assert_eq!(store.reload().unwrap().0.sync_base.unwrap().server_id, "first");
    }

    #[test]
    fn 매크로가_성공하면_체크하고_실패하면_알린다() {
        let (folder, store) = Folder::new();
        let mut app = macro_app(&folder, &store, &[("a", 1, "exit 0"), ("b", 3, "exit 5")]);
        press(&mut app, Action::RunTask("a".into()));
        assert!(phase(&app, "a") == Phase::Running && app.running.is_some());
        // 바로 이어 누른 것은 두 번 누른 것으로 보고 멈추지 않는다.
        for action in [Action::RunTask("a".into()), Action::StopTask("a".into())] {
            hold(&mut app, "a");
            app.screen.perform(action);
            app.settle();
        }
        assert_eq!(phase(&app, "a"), Phase::Running);
        app.pressed = None;
        finish(&mut app);
        let saved = |id: &str| {
            let data = store.reload().unwrap().0;
            data.games[0].tasks.iter().find(|task| task.id == id).unwrap().count
        };
        assert!(phase(&app, "a") == Phase::Idle && app.noticed.is_none() && toast(&app).contains("매크로 완료"));
        assert_eq!((saved("a"), saved("b")), (1, 0));
        // 끝나는 순간에 누른 중지는 다시 실행하지 않는다.
        hold(&mut app, "a");
        app.screen.perform(Action::RunTask("a".into()));
        app.settle();
        assert!(app.news.try_recv().is_err() && phase(&app, "a") == Phase::Idle);

        press(&mut app, Action::RunTask("b".into()));
        finish(&mut app);
        let log = app.screen.state.macros.log("b").unwrap().to_owned();
        assert!(toast(&app).contains("종료 코드 5") && app.noticed.take() == Some(Action::OpenLog(log.clone())));
        assert!(std::fs::read_to_string(&log).unwrap().contains("== 종료 코드: 5") && saved("b") == 0);
        app.screen.state.set_task_launch_path("b", Some(r"C:\없는 폴더\매크로.lnk"));
        press(&mut app, Action::RunTask("b".into()));
        assert!(toast(&app).contains("찾지 못했어요") && phase(&app, "b") == Phase::Idle);
        assert_eq!(app.noticed.take(), Some(Action::ShowGame("g".into())));
        // 치운 로그는 열 수 없다고 알린다.
        std::fs::remove_file(&log).unwrap();
        press(&mut app, Action::OpenLog(log));
        assert!(toast(&app).contains("로그를 열지 못했어요"));
    }

    #[test]
    fn 게임의_매크로를_차례로_돌리고_모두_멈춘다() {
        let (folder, store) = Folder::new();
        let wait = "ping -n 60 127.0.0.1";
        // 앞의 것이 끝나야 다음 것이 시작하므로 순서가 파일에 남는다. 저장한 뒤에 켜므로 앞의 체크도 보인다.
        let note = |id: &str, code| format!("echo {id}>>order.txt&exit {code}");
        let (a, b, c) = (note("a", 0), note("b", 1), note("c", 0));
        let tasks = [("a", 1, &*a), ("b", 1, &*b), ("c", 1, &*c), ("d", 1, "exit 0")];
        let mut app = macro_app(&folder, &store, &tasks);
        app.screen.state.check("d");
        press(&mut app, Action::RunGame("g".into()));
        assert_eq!(app.screen.state.macros.running(), Some(("a", 1, 3)));
        (0..3).for_each(|_| finish(&mut app));
        assert_eq!(toast(&app), "매크로 완료: 2건 성공, 1건 실패");
        assert!(app.running.is_none() && app.screen.state.toast.as_ref().unwrap().log.is_some());
        assert!(matches!(app.noticed.take(), Some(Action::OpenLog(_))));
        let order = std::fs::read_to_string(folder.path().join("order.txt")).unwrap();
        assert_eq!(order.split_whitespace().collect::<Vec<_>>(), ["a", "b", "c"]);

        let (folder, store) = Folder::new();
        let mut app = macro_app(&folder, &store, &[("a", 1, wait), ("b", 1, wait), ("c", 1, wait)]);
        press(&mut app, Action::RunGame("g".into()));
        // 새 위젯을 받아 두었어도 도는 동안에는 바꾸지 않는다.
        app.received = Some(Vec::new());
        app.replace();
        assert!(app.received.take().is_some());
        // 도는 것 하나를 멈추면 다음 것이 이어서 돈다.
        press(&mut app, Action::StopTask("a".into()));
        assert_eq!(phase(&app, "a"), Phase::Stopping);
        finish(&mut app);
        assert!(phase(&app, "b") == Phase::Running && toast(&app) == "'a' 매크로를 중지했어요");
        press(&mut app, Action::StopMacros);
        finish(&mut app);
        assert!(!app.screen.state.macros.is_busy() && app.noticed.is_none());
        assert_eq!(toast(&app), "매크로 중지: 0건 성공, 2건 중지, 1건 취소");
    }
    #[test]
    fn 누른_자리의_설명은_다시_띄우지_않는다() {
        let (_folder, store) = Folder::new();
        let task = Task { id: "보스".into(), kind: TaskKind::Weekly, target: 2, ..Task::default() };
        let game = Game { id: "g".into(), name: "게임".into(), tasks: vec![task], ..Game::default() };
        store.save(&mut AppData { games: vec![game], ..AppData::default() }, None).unwrap();
        let mut app = app(&store);
        let row = app.screen.frame(&mut app.tools).place(&Action::Check("보스".into())).unwrap();
        let (x, y) = (row.x + row.w / 4, row.y + row.h / 2);
        send(&mut app, Event::Input(Input::Move(x, y)));
        let before = app.screen.tip();
        assert!(before.is_some() && app.tip.due.is_some());
        for input in [Input::Down(x, y), Input::Up(x, y), Input::Down(x, y), Input::Up(x, y), Input::Move(x + 1, y)] {
            send(&mut app, Event::Input(input));
        }
        // 다 채워서 "누르면 +1"이 빠졌지만 같은 자리다.
        assert!(app.screen.tip() != before && app.tip.due.is_none());
        let pin = at(&app, 283.0, 35.0);
        send(&mut app, Event::Input(Input::Move(pin.0, pin.1)));
        assert!(app.tip.due.is_some());
    }

    #[test]
    fn 아래에_둔_위젯은_내용이_늘면_올라갔다가_돌아온다() {
        let (_folder, store) = Folder::new();
        let games = PRESETS.iter().map(|preset| preset.create_game()).collect();
        store.save(&mut AppData { games, ..AppData::default() }, None).unwrap();
        let mut app = app(&store);
        send(&mut app, Event::Input(Input::Leave));
        app.screen.perform(Action::ToggleCompact);
        send(&mut app, Event::Input(Input::Leave));
        let folded = app.layer.window.area();
        app.place = (folded.x, app.work.bottom() - folded.h - 5);
        app.place_widget();
        let low = app.layer.window.area();
        app.screen.perform(Action::ToggleCompact);
        send(&mut app, Event::Input(Input::Leave));
        let open = app.layer.window.area();
        assert!(open.h > low.h && open.y < low.y && open.bottom() == app.work.bottom());
        app.screen.perform(Action::ToggleCompact);
        send(&mut app, Event::Input(Input::Leave));
        assert_eq!(app.layer.window.area(), low);
    }

    /// 연결할 수 없는 주소라 서버의 대답은 오지 않는다.
    fn offline() -> SyncSettings {
        let text = |text: &str| Some(text.to_owned());
        SyncSettings { server_url: text("http://127.0.0.1:1"), user_id: text("me"), token: text("token") }
    }

    fn named(id: &str) -> Game {
        let task = |id: &str| Task { id: id.into(), name: id.into(), ..Task::default() };
        Game {
            id: id.into(), name: id.into(), tasks: vec![task("하나"), task("둘"), task("셋")], ..Game::default()
        }
    }

    #[test]
    fn 파일이_다른_계정의_것이면_보관하고_그_계정으로_바꾼다() {
        let (folder, store) = Folder::new();
        let base = |id: &str| Some(SyncCheckpoint { server_id: id.into(), games: vec![named("g")] });
        let mut data = AppData { games: vec![named("g")], sync_base: base("old"), ..AppData::default() };
        store.save(&mut data, None).unwrap();
        offline().save(store.path()).unwrap();
        let mut app = app(&store);
        app.start_sync();
        app.screen.state.check("하나");
        app.settle();
        let wrong = |is_new| News::WrongAccount { account: "new".into(), is_new, templates: None };
        // 늦게 온 소식은 버린다.
        app.hear(app.link_id - 1, wrong(false));
        assert_eq!(app.screen.state.data.games.len(), 1);

        // 보관하지 못하면 아무것도 바꾸지 않고, 되풀이하지 않게 다시 연결하지도 않는다.
        let shelf = folder.path().join("data.account-old.json");
        std::fs::create_dir(&shelf).unwrap();
        app.hear(app.link_id, wrong(false));
        assert!(app.link.is_none() && app.screen.state.sync.state == SyncState::Offline);
        assert_eq!(app.screen.state.data.sync_base, base("old"));
        assert_eq!(SyncSettings::load(store.path()).unwrap().token.as_deref(), Some("token"));
        std::fs::remove_dir(&shelf).unwrap();

        app.start_sync();
        app.hear(app.link_id, wrong(true));
        app.settle();
        let state = &app.screen.state;
        assert!(state.data.games.is_empty() && state.data.sync_base.as_ref().unwrap().server_id == "new");
        assert!(app.link.is_some() && matches!(&app.desk, Some(desk) if matches!(desk.dialog.form, Form::Presets(_))));
        assert_eq!(app.settings.token.as_deref(), Some("token"));
        // 보내지 못한 체크까지 보관한다.
        let kept = Store::new(shelf).unwrap().load().unwrap().0;
        assert_eq!((kept.games[0].tasks[0].count, kept.sync_base), (1, base("old")));
        assert!(store.reload().unwrap().0.games.is_empty());

        // 그 사이 파일이 바로잡혔으면 다시 맞추기만 한다.
        app.close_form();
        app.screen.state.adopt(vec![named("n")], base("new"));
        app.hear(app.link_id, wrong(false));
        assert!(app.link.is_some() && app.screen.state.game("n").is_some());
    }

    #[test]
    fn 맞추는_사이에_고친_것을_답_위에_얹는다() {
        let (_folder, store) = Folder::new();
        store.save(&mut AppData { games: vec![named("g")], ..AppData::default() }, None).unwrap();
        let mut app = app(&store);
        app.screen.state.check("하나");
        app.connect("http://127.0.0.1:1", "token");
        let answer = |games: &[Game]| {
            let base = Some(SyncCheckpoint { server_id: "s".into(), games: games.to_vec() });
            Box::new(AppData { games: games.to_vec(), sync_base: base, ..AppData::default() })
        };
        let hear = |app: &mut App, version, sent: &[Game], data: &[Game]| {
            app.hear(app.link_id, News::Synced { version, sent: sent.to_vec(), data: answer(data), changed: true });
            app.settle();
        };
        // 보낸 체크를 되돌리고, 노트를 적고, 숙제를 지웠다. 그 사이 다른 기기는 이름을 바꾸고 하나를 더했다.
        let (version, sent) = (app.screen.state.version, app.screen.state.data.games.clone());
        app.screen.state.undo();
        app.screen.state.update_task("둘", |task| task.note = Some("메모".into()));
        app.screen.state.remove_task("셋");
        let mut remote = sent.clone();
        remote[0].name = "서버".into();
        remote[0].tasks.push(Task { id: "넷".into(), name: "넷".into(), ..Task::default() });
        hear(&mut app, version, &sent, &remote);
        let game = app.screen.state.game("g").unwrap();
        let tasks: Vec<_> = game.tasks.iter().map(|t| (t.id.as_str(), t.count, t.note.as_deref())).collect();
        assert_eq!(tasks, [("하나", 0, None), ("둘", 0, Some("메모")), ("넷", 0, None)]);
        assert!(game.name == "서버" && game.tasks[1].note_edited);
        assert_eq!(app.screen.state.data.sync_base.as_ref().unwrap().games, remote);
        assert_eq!(store.reload().unwrap().0, app.screen.state.data);

        // 다른 기기에서 바꾼 것이 없었으면 되돌리기 기록도 남는다.
        let (version, sent) = (app.screen.state.version, app.screen.state.data.games.clone());
        app.screen.state.check("둘");
        let mine = app.screen.state.data.games.clone();
        hear(&mut app, version, &sent, &sent);
        assert!(app.screen.state.can_undo() && app.screen.state.data.games == mine);
        app.screen.state.undo();
        assert_eq!(app.screen.state.task("둘").unwrap().count, 0);

        // 고친 것이 없으면 전처럼 답을 그대로 받아들인다.
        let (version, sent) = (app.screen.state.version, app.screen.state.data.games.clone());
        hear(&mut app, version, &sent, &remote);
        assert!(app.screen.state.data.games == remote && app.screen.state.sync.state == SyncState::Synced);
    }

    #[test]
    fn 기준점까지_바뀐_파일을_읽으면_새로_연결한다() {
        let (_folder, store) = Folder::new();
        store.save(&mut AppData { games: vec![named("g")], ..AppData::default() }, None).unwrap();
        offline().save(store.path()).unwrap();
        let mut app = app(&store);
        app.start_sync();
        let before = app.link_id;
        // 숙제만 바뀐 것은 이어서 맞춘다.
        let mut theirs = store.reload().unwrap().0;
        theirs.games[0].name = "고침".into();
        store.save(&mut theirs, None).unwrap();
        app.file.check(&mut app.screen.state).unwrap();
        app.settle();
        assert_eq!(app.link_id, before);
        // 백업을 되돌리면 보내던 것의 답을 그 위에 얹지 않는다.
        theirs.sync_base = Some(SyncCheckpoint { server_id: "s".into(), games: vec![] });
        store.save(&mut theirs, None).unwrap();
        app.file.check(&mut app.screen.state).unwrap();
        app.settle();
        assert!(app.link_id > before && app.link.is_some());
        let late = News::Synced { version: 0, sent: vec![], data: Box::default(), changed: true };
        app.hear(before, late);
        assert_eq!(app.screen.state.data.games, theirs.games);
    }
}
