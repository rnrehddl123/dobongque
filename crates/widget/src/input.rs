//! 마우스와 키. 위젯, 창, 메뉴가 같은 방식으로 누르고 스크롤한다.

use crate::action::Action;
use crate::canvas::Area;
use crate::ui::Frame;

/// 버튼을 누르고 있을 때 되풀이하기까지의 시간과 간격 (밀리초)
pub const REPEAT_DELAY: u64 = 400;
pub const REPEAT_EVERY: u64 = 90;
/// 휠 한 칸의 값과 한 칸에 스크롤하는 거리 (DIP)
pub const NOTCH: i32 = 120;
pub const WHEEL_STEP: f32 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    /// 다음(1) 또는 이전(-1) 자리로
    Tab(i32),
    Enter,
    Space,
    Escape,
    /// Ctrl+Z
    Undo,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Move(i32, i32),
    /// 마우스가 창 밖으로 나갔다.
    Leave,
    Down(i32, i32),
    Up(i32, i32),
    /// 누르고 있는 동안 다른 창이 마우스를 가져갔다.
    Lost,
    RightUp(i32, i32),
    Wheel {
        delta: i32,
        shift: bool,
    },
    Key(Key),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    Arrow,
    Hand,
    Text,
    Vertical,
}

impl Cursor {
    pub fn on(action: &Action) -> Self {
        match action {
            Action::MoveWindow | Action::Scroll => Self::Arrow,
            Action::DragTask(_) => Self::Vertical,
            action if action.types() => Self::Text,
            _ => Self::Hand,
        }
    }
}

/// 왼쪽 버튼을 누르고 있는 자리.
#[derive(Clone, Debug, PartialEq)]
pub struct Press {
    pub action: Action,
    pub area: Area,
    pub start: (i32, i32),
    /// 끌어서 옮기는 중. 놓아도 누른 것으로 치지 않는다.
    pub dragging: bool,
    repeat_at: Option<u64>,
    /// 스크롤 막대를 잡았을 때의 스크롤 위치
    scroll: i32,
}

/// 마우스가 가리키고 누르는 자리와 스크롤.
#[derive(Debug, Default)]
pub struct Hand {
    pub pointer: Option<(i32, i32)>,
    pub press: Option<Press>,
    pub scroll: i32,
    /// 화면을 다시 만들어야 한다.
    pub dirty: bool,
}

impl Hand {
    /// 그릴 때 쓰는 마우스 자리. 누르고 있는 동안에는 다른 자리를 밝히지 않는다.
    pub fn shown(&self) -> Option<(i32, i32)> {
        let pressed = self.press.as_ref().map(|p| p.area);
        self.pointer.filter(|at| pressed.is_none_or(|area| area.contains(*at)))
    }

    pub fn moved(&mut self, frame: &Frame, at: Option<(i32, i32)>) {
        let top = |at: Option<(i32, i32)>| frame.spots.iter().rposition(|s| at.is_some_and(|at| s.area.contains(at)));
        // 밝히는 자리가 달라질 때만 다시 그린다.
        self.dirty |= top(self.pointer) != top(at);
        self.pointer = at;
        if let (Some(press), Some((_, y))) = (&self.press, at)
            && press.action == Action::Scroll
        {
            let by = i64::from(y - press.start.1) * i64::from(frame.content) / i64::from(frame.view.h.max(1));
            self.scroll_to(frame, press.scroll.saturating_add(by as i32));
        }
    }

    /// 누르는 즉시 할 일이면 돌려준다. 나머지는 같은 자리에서 뗄 때 `released`가 돌려준다.
    pub fn pressed(&mut self, frame: &Frame, at: (i32, i32), tick: u64) -> Option<Action> {
        self.pointer = Some(at);
        self.dirty = true;
        let (action, area) = frame.action(at)?;
        let action = action.clone();
        if action.types() || action == Action::MoveWindow {
            return Some(action);
        }
        if action == Action::Scroll {
            // 막대 밖을 눌렀으면 그 자리로 막대를 옮기고 이어서 끈다.
            let (view, content) = (frame.view, i64::from(frame.content.max(1)));
            let thumb = (i64::from(view.h) * i64::from(view.h) / content) as i32;
            let top = view.y + (i64::from(self.scroll) * i64::from(view.h) / content) as i32;
            if !(top..top + thumb).contains(&at.1) {
                let to = i64::from(at.1 - view.y - thumb / 2) * content / i64::from(view.h.max(1));
                self.scroll_to(frame, to as i32);
            }
        }
        let repeats = action.repeats();
        let repeat_at = repeats.then_some(tick + REPEAT_DELAY);
        let now = repeats.then(|| action.clone());
        self.press = Some(Press { action, area, start: at, dragging: false, repeat_at, scroll: self.scroll });
        now
    }

    /// 누른 자리에서 뗐으면 할 일. 다른 창에 마우스를 빼앗겼으면 `at`이 None이다.
    pub fn released(&mut self, at: Option<(i32, i32)>) -> Option<Action> {
        let press = self.press.take()?;
        self.dirty = true;
        let clicked = !press.dragging && press.repeat_at.is_none() && at.is_some_and(|at| press.area.contains(at));
        clicked.then_some(press.action)
    }

    /// 누르고 있는 버튼을 되풀이할 때가 됐으면 할 일. 누른 채로 벗어나면 멈췄다가 돌아오면 이어진다.
    pub fn repeated(&mut self, tick: u64) -> Option<Action> {
        let press = self.press.as_mut()?;
        press.repeat_at.filter(|at| *at <= tick)?;
        press.repeat_at = Some(tick + REPEAT_EVERY);
        self.pointer.is_some_and(|at| press.area.contains(at)).then(|| press.action.clone())
    }

    pub fn next_repeat(&self) -> Option<u64> {
        self.press.as_ref()?.repeat_at
    }

    pub fn wheeled(&mut self, frame: &Frame, delta: i32, scale: f32) {
        let by = delta as f32 / NOTCH as f32 * WHEEL_STEP * scale;
        self.scroll_to(frame, self.scroll - by.round() as i32);
    }

    pub fn scroll_to(&mut self, frame: &Frame, scroll: i32) {
        let scroll = scroll.clamp(0, frame.max_scroll());
        self.dirty |= scroll != self.scroll;
        self.scroll = scroll;
    }

    pub fn cursor(&self, frame: &Frame) -> Cursor {
        let pressed = self.press.as_ref().map(|p| &p.action);
        let action = pressed.or_else(|| Some(frame.action(self.pointer?)?.0));
        action.map_or(Cursor::Arrow, Cursor::on)
    }
}
