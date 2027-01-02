//! 숙제 매크로의 차례와 결과. 게임들이 에뮬레이터와 화면을 함께 쓰므로 위젯에서 한 번에 하나만 돌린다.
//!
//! 프로세스는 `runner`가 다루고 여기서는 무엇을 돌릴지와 끝난 뒤 무엇을 적을지만 정한다. 창 없이 시험할 수 있다.

use crate::action::{Action, Id};
use crate::info::Section;
use crate::reminder::Notice;
use crate::state::State;
use dobongque_core::json::Json;
use dobongque_core::stamina::{self, Stamina};
use dobongque_core::{DateTime, clock};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;

/// 매크로가 결과를 알려 주는 줄의 머리. 뒤에 JSON 객체 하나가 온다.
pub(crate) const MARK: &str = "DQ_RESULT:";
/// 매크로가 준 말에서 보여 줄 글자 수
const MESSAGE: usize = 200;

/// 매크로가 끝난 모습.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// 종료 코드
    Code(u32),
    /// 끝나는 때나 종료 코드를 알 수 없다.
    Unknown,
    /// 시작하지 못한 까닭
    NotStarted(&'static str),
}

/// 매크로가 `DQ_RESULT:{...}`로 알려 준 것.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub message: Option<String>,
    /// 게임에서 본 지금 행동력
    pub stamina: Option<i32>,
    /// 잘 끝났지만 숙제를 마친 것은 아니면 false
    pub done: bool,
}

impl Default for Report {
    fn default() -> Self {
        Self { message: None, stamina: None, done: true }
    }
}

impl Report {
    /// 출력에서 마지막 결과 줄을 읽는다. 없거나 잘못 적었으면 종료 코드만 본다.
    pub fn read(output: &str) -> Self {
        output.rsplit(['\n', '\r']).find_map(Self::line).unwrap_or_default()
    }

    pub(crate) fn line(line: &str) -> Option<Self> {
        Self::parse(line.trim().strip_prefix(MARK)?)
    }

    /// 모르는 항목과 모양이 다른 값은 건너뛴다.
    fn parse(text: &str) -> Option<Self> {
        let Ok(Json::Object(fields)) = Json::parse(text.trim()) else { return None };
        let mut report = Self::default();
        for (name, value) in fields {
            match (name.as_str(), value) {
                ("message", Json::String(text)) => {
                    let words: Vec<_> = text.split(|c: char| c.is_whitespace() || c.is_control()).collect();
                    let text = words.into_iter().filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
                    report.message =
                        Some(text.chars().take(MESSAGE).collect()).filter(|text: &String| !text.is_empty());
                }
                // 132.0처럼 적는 언어도 있다.
                ("stamina", Json::Number(number)) => {
                    let whole = number.as_f64().filter(|n| n.fract() == 0.0 && (0.0..1e9).contains(n));
                    report.stamina = whole.map(|n| n as i32);
                }
                ("done", Json::Bool(done)) => report.done = done,
                _ => {}
            }
        }
        Some(report)
    }
}

/// 숙제의 매크로가 지금 어떤지.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    /// 몇 번째로 기다리는지 (1부터)
    Waiting(usize),
    Running,
    Stopping,
}

/// 차례를 기다리는 것.
#[derive(Clone, Debug)]
struct Turn {
    task: Id,
    /// 한꺼번에 넣었다. 기다리는 사이 끝냈거나 입장이 마감된 숙제면 건너뛴다.
    batch: bool,
}

/// 돌고 있는 것.
#[derive(Clone, Debug)]
struct Run {
    number: u64,
    task: Id,
    /// 도는 동안 숙제를 지워도 알릴 수 있게 시작할 때의 이름과 게임을 적어 둔다.
    name: String,
    game: Id,
    /// 시작할 때의 다음 초기화. 이때를 넘겨 끝나면 어느 주기에 한 것인지 알 수 없다.
    until: DateTime,
    stopping: bool,
}

/// 줄이 다 빌 때까지의 결과.
#[derive(Clone, Debug, Default)]
struct Tally {
    succeeded: usize,
    failed: usize,
    /// 끝났지만 완료로 적지 않았다.
    unchecked: usize,
    stopped: usize,
    /// 모두 중지해서 시작하지 않은 수
    cancelled: usize,
    halted: bool,
    /// 하나만 돌렸을 때 띄울 알림
    notice: Option<Notice>,
    /// 실패한 것의 로그
    logs: Vec<String>,
}

impl Tally {
    fn ended(&self) -> usize {
        self.succeeded + self.failed + self.unchecked + self.stopped
    }
}

#[derive(Default)]
pub struct Macros {
    run: Option<Run>,
    turns: VecDeque<Turn>,
    /// 마지막으로 시작한 것의 번호
    last: u64,
    tally: Tally,
    /// 숙제마다 이번에 켠 뒤로 마지막에 남긴 로그
    logs: BTreeMap<Id, String>,
}

impl Macros {
    /// 밖에서 다른 계정 파일로 바꿔도 도는 프로세스는 끝까지 추적한다.
    /// 빈 ID는 어떤 숙제에도 붙지 않아 이전 결과가 새 계정에 들어가지 않는다.
    pub(crate) fn forget_account(&mut self) {
        self.turns.clear();
        self.logs.clear();
        self.tally = Tally::default();
        if let Some(run) = &mut self.run {
            run.task.clear();
            run.game.clear();
            run.name = tr!("이전 계정의 숙제", "Previous account's task").into();
        }
    }

    pub fn is_busy(&self) -> bool {
        self.run.is_some() || !self.turns.is_empty()
    }

    pub fn phase(&self, task: &str) -> Phase {
        match &self.run {
            Some(run) if run.task == task && run.stopping => Phase::Stopping,
            Some(run) if run.task == task => Phase::Running,
            _ => match self.turns.iter().position(|turn| turn.task == task) {
                Some(index) => Phase::Waiting(index + 1),
                None => Phase::Idle,
            },
        }
    }

    /// 돌고 있는 숙제와, 이번에 몇 개 중 몇 번째인지.
    pub fn running(&self) -> Option<(&str, usize, usize)> {
        let index = self.tally.ended() + 1;
        self.run.as_ref().map(|run| (run.task.as_str(), index, index + self.turns.len()))
    }

    pub fn waiting(&self) -> impl Iterator<Item = &str> {
        self.turns.iter().map(|turn| turn.task.as_str())
    }

    pub fn log(&self, task: &str) -> Option<&str> {
        self.logs.get(task).map(String::as_str)
    }

    /// 지웠다 되살린 숙제는 ID가 바뀐다.
    pub fn rename(&mut self, old: &str, new: &str) {
        let ids = self.turns.iter_mut().map(|turn| &mut turn.task).chain(self.run.iter_mut().map(|run| &mut run.task));
        ids.filter(|id| *id == old).for_each(|id| *id = new.into());
        if let Some(log) = self.logs.remove(old) {
            self.logs.insert(new.into(), log);
        }
    }
}

/// 이제 시작할 매크로.
#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    pub number: u64,
    pub name: String,
    pub path: String,
    /// 매크로에 환경 변수로 알려 줄 것
    pub values: Vec<(&'static str, String)>,
}

impl State {
    pub fn has_macros(&self, game: &str) -> bool {
        self.game(game).is_some_and(|game| game.tasks.iter().any(|task| self.task_launch_path(&task.id).is_some()))
    }

    /// 매크로가 있는 숙제 중 지금 할 수 있는데 아직 안 한 것. 화면에 보이는 순서다.
    pub fn macros_left(&self, game: &str) -> Vec<Id> {
        let tasks = self.game(game).map(|game| &game.tasks[..]).unwrap_or_default();
        let open =
            |id: &str| self.task(id).is_some_and(|info| info.is_active() && !info.is_done() && !info.is_closed());
        let mut left: Vec<_> =
            tasks.iter().filter(|task| self.task_launch_path(&task.id).is_some() && open(&task.id)).collect();
        left.sort_by_key(|task| Section::of(task));
        left.into_iter().map(|task| task.id.clone()).collect()
    }

    /// 숙제 하나를 줄 끝에 세운다. 이미 돌거나 기다리고 있으면 그대로 둔다.
    pub fn queue_macro(&mut self, id: &str) {
        if self.task_launch_path(id).is_some() && self.task(id).is_some() && self.macros.phase(id) == Phase::Idle {
            self.macros.turns.push_back(Turn { task: id.into(), batch: false });
        }
    }

    /// 게임의 남은 매크로를 모두 줄 끝에 세운다.
    pub fn queue_game(&mut self, id: &str) {
        let Some(name) = self.game(id).map(|game| game.name.clone()) else { return };
        let left = self.macros_left(id);
        let new: Vec<_> = left.iter().filter(|task| self.macros.phase(task) == Phase::Idle).cloned().collect();
        let text = match (left.len(), new.len()) {
            (0, _) => trf!("{name} · 매크로로 할 숙제가 남아 있지 않아요", "{name} · no macro tasks left to do"),
            (_, 0) => {
                trf!("{name} · 남은 매크로가 이미 차례를 기다려요", "{name} · the remaining macros are already queued")
            }
            (_, count) => trf!("{name} · 매크로 {count}개를 차례로 실행해요", "{name} · running macros: {count}"),
        };
        self.macros.turns.extend(new.into_iter().map(|task| Turn { task, batch: true }));
        self.say(text, false);
    }

    /// 돌고 있는 것이 없으면 다음 차례를 돌려준다. 시작했으면 `macro_started`를, 끝나면 `macro_ended`를 부른다.
    pub fn next_macro(&mut self) -> Option<Start> {
        if self.macros.run.is_some() {
            return None;
        }
        while let Some(Turn { task: id, batch }) = self.macros.turns.pop_front() {
            // 기다리는 사이 지웠거나 매크로를 뺐거나 직접 끝냈을 수 있다.
            let Some((info, path)) = self.task(&id).zip(self.task_launch_path(&id)) else { continue };
            if batch && (info.is_done() || !info.is_active() || info.is_closed()) {
                continue;
            }
            let (game, task) = (info.game, info.task);
            let mut values = vec![("DQ_GAME_ID", game.id.clone()), ("DQ_GAME_NAME", game.name.clone())];
            values.extend(game.preset_id.clone().map(|preset| ("DQ_GAME_PRESET", preset)));
            values.extend([
                ("DQ_TASK_ID", task.id.clone()),
                ("DQ_TASK_NAME", task.name.clone()),
                ("DQ_TASK_KIND", format!("{:?}", task.kind)),
                ("DQ_TASK_COUNT", info.count.to_string()),
                ("DQ_TASK_TARGET", task.target.to_string()),
            ]);
            let number = self.macros.last + 1;
            let start = Start { number, name: task.name.clone(), path: path.to_owned(), values };
            let until = clock::next_reset(game, task, self.now);
            let (name, game) = (task.name.clone(), game.id.clone());
            self.macros.last = number;
            self.macros.run = Some(Run { number, task: id, name, game, until, stopping: false });
            return Some(start);
        }
        None
    }

    /// 로그를 남기기 시작했다.
    pub fn macro_started(&mut self, log: String) {
        if let Some(run) = &self.macros.run {
            self.macros.logs.insert(run.task.clone(), log);
        }
    }

    /// 숙제 하나의 것만 그만둔다. 기다리던 것이면 줄에서 빼고, 돌고 있으면 true다. 그때는 부른 쪽이 프로세스를 끝낸다.
    pub fn stop_macro(&mut self, id: &str) -> bool {
        self.macros.turns.retain(|turn| turn.task != id);
        self.macros
            .run
            .as_mut()
            .filter(|run| run.task == id)
            .is_some_and(|run| !std::mem::replace(&mut run.stopping, true))
    }

    /// 기다리던 것을 모두 빼고, 돌고 있는 것이 있으면 true다.
    pub fn stop_macros(&mut self) -> bool {
        self.macros.tally.cancelled += self.macros.turns.len();
        self.macros.tally.halted = self.macros.is_busy();
        self.macros.turns.clear();
        self.macros.run.as_mut().is_some_and(|run| !std::mem::replace(&mut run.stopping, true))
    }

    /// 프로세스를 끝내지 못했다. 스스로 끝날 때까지 기다린다.
    pub fn stop_failed(&mut self) {
        if let Some(run) = &mut self.macros.run {
            run.stopping = false;
        }
        let text = tr!(
            "매크로를 중지하지 못했어요. 그 프로그램을 직접 닫아 주세요",
            "Couldn't stop the macro. Please close the program yourself"
        );
        self.say(text, false);
    }

    /// 매크로가 끝났다. 종료 코드가 0이면 한 번 한 것으로 적는다.
    /// 실패해도 기다리는 것은 이어서 돌리지만, 끝났는지 알 수 없으면 줄을 비운다. 띄울 알림은 줄이 다 빈 뒤 `macros_over`가 돌려준다.
    pub fn macro_ended(&mut self, number: u64, end: End, report: Report) {
        let Some(run) = self.macros.run.take_if(|run| run.number == number) else { return };
        // 중지를 눌렀어도 종료를 확인하지 못했다면 다음 차례를 시작할 수 없다.
        let stopped = run.stopping && (end != End::Unknown || self.macros.turns.is_empty());
        if stopped && end != End::Code(0) {
            self.macros.tally.stopped += 1;
            let name = self.task(&run.task).map_or(&run.name, |info| &info.task.name);
            return self.say(trf!("'{name}' 매크로를 중지했어요", "Stopped the macro for '{name}'"), false);
        }
        let Some(info) = self.task(&run.task) else {
            // 도는 동안 지운 숙제는 적을 곳이 없다. 아직 돌고 있을 수 있을 때만 줄을 비우고 알린다.
            if end == End::Unknown {
                let text = self.macro_lost(&run.name);
                let log = self.macros.logs.get(&run.task).cloned();
                let game = if self.game(&run.game).is_some() { run.game } else { self.selected.clone() };
                self.tell_macro(text, log, game);
            }
            return;
        };
        let (game, name, target) = (info.game.id.clone(), info.task.name.clone(), info.task.target);
        let (before, done) = (info.count, info.is_done());
        if let Some(count) = report.stamina {
            self.read_stamina(&game, count);
        }
        let message = report.message;
        let tally = &mut self.macros.tally;
        let text = match end {
            End::Code(0) if report.done && self.now < run.until => {
                tally.succeeded += 1;
                // 도는 사이 직접 체크했으면 그대로 둔다. `check`는 한 번짜리 숙제의 체크를 풀어 버린다.
                if !done {
                    self.set_count(&run.task, before + 1);
                }
                let count = self.task(&run.task).map_or(before, |info| info.count);
                let text = match count != before {
                    false => trf!("'{name}' 매크로가 끝났어요", "The macro for '{name}' finished"),
                    true if target > 1 => {
                        trf!("'{name}' 매크로 완료 · {count}/{target}회", "'{name}' done by macro · {count}/{target}")
                    }
                    true => trf!("'{name}' 매크로 완료", "'{name}' done by macro"),
                };
                let text = message.map(|message| format!("{text} · {message}")).unwrap_or(text);
                return self.say(text, count != before);
            }
            End::Code(0) if report.done => {
                tally.unchecked += 1;
                trf!(
                    "'{name}' 매크로가 끝났지만 그 사이 초기화 시각이 지나서 체크하지 않았어요",
                    "The macro for '{name}' finished after the reset, so the task wasn't checked"
                )
            }
            End::Code(0) => {
                tally.unchecked += 1;
                match message {
                    Some(message) => {
                        trf!("'{name}' 아직 안 끝남 · {message}", "'{name}' isn't done yet · {message}")
                    }
                    None => trf!(
                        "'{name}' 매크로가 아직 다 하지 못했다고 해서 체크하지 않았어요",
                        "The macro for '{name}' says it isn't done yet, so the task wasn't checked"
                    ),
                }
            }
            End::Code(code) => {
                tally.failed += 1;
                // 프로그램이 멈추면 아주 큰 수가 온다.
                let code = if code > 0xFFFF { format!("0x{code:X}") } else { code.to_string() };
                match message {
                    Some(message) => trf!(
                        "'{name}' 매크로 실패 (종료 코드 {code}) · {message}",
                        "The macro for '{name}' failed (exit code {code}) · {message}"
                    ),
                    None => trf!(
                        "'{name}' 매크로가 실패했어요 (종료 코드 {code})",
                        "The macro for '{name}' failed (exit code {code})"
                    ),
                }
            }
            End::NotStarted(why) => {
                tally.failed += 1;
                format!("'{name}' · {why}")
            }
            End::Unknown => self.macro_lost(&name),
        };
        let log = self.macros.logs.get(&run.task).filter(|_| !matches!(end, End::NotStarted(_))).cloned();
        if matches!(end, End::Code(code) if code != 0) {
            self.macros.tally.logs.extend(log.clone());
        }
        self.tell_macro(text, log, game);
    }

    /// 끝났는지 알 수 없다. 아직 돌고 있을 수 있는데 이어서 켜면 둘이 함께 돌므로 줄을 비운다.
    fn macro_lost(&mut self, name: &str) -> String {
        let Macros { tally, turns, .. } = &mut self.macros;
        tally.unchecked += 1;
        tally.cancelled += turns.len();
        turns.clear();
        trf!(
            "'{name}' 매크로가 끝났는지 알 수 없어요. 직접 확인해 주세요",
            "Couldn't tell whether the macro for '{name}' finished. Please check it yourself"
        )
    }

    /// 위젯에 바로 보여 주고, 하나만 돌렸으면 `macros_over`가 돌려줄 알림으로도 남긴다.
    fn tell_macro(&mut self, text: String, log: Option<String>, game: Id) {
        self.macros.tally.notice = Some(notice(text.clone(), log.clone(), game));
        self.say_with_log(text, log);
    }

    /// 줄이 다 비었으면 이번에 돌린 것을 정리한다. 여럿이었으면 몇 건이 어떻게 끝났는지 한 번에 알린다.
    pub fn macros_over(&mut self) -> Option<Notice> {
        if self.macros.is_busy() {
            return None;
        }
        let tally = std::mem::take(&mut self.macros.tally);
        if tally.ended() + tally.cancelled < 2 {
            return tally.notice;
        }
        let parts = [
            (tally.succeeded, tr!("성공", "succeeded"), true),
            (tally.failed, tr!("실패", "failed"), false),
            (tally.unchecked, tr!("체크 안 함", "not checked"), false),
            (tally.stopped, tr!("중지", "stopped"), false),
            (tally.cancelled, tr!("취소", "cancelled"), false),
        ];
        let parts = parts.into_iter().filter(|(count, _, always)| *count > 0 || *always);
        let parts: Vec<_> = parts.map(|(count, what, _)| trf!("{count}건 {what}", "{count} {what}")).collect();
        let parts = parts.join(", ");
        let text = if tally.halted {
            trf!("매크로 중지: {parts}", "Macros stopped: {parts}")
        } else {
            trf!("매크로 완료: {parts}", "Macros finished: {parts}")
        };
        // 여럿이 실패했으면 로그가 모여 있는 폴더를 연다.
        let log = match &tally.logs[..] {
            [] => None,
            [log] => Some(log.clone()),
            [log, ..] => Path::new(log).parent().map(|folder| folder.to_string_lossy().into_owned()),
        };
        self.say_with_log(text.clone(), log.clone());
        // 직접 중지했으면 화면을 보고 있다.
        (!tally.halted).then(|| notice(text, log, self.selected.clone()))
    }

    /// 매크로가 본 행동력을 직접 적은 것처럼 적는다. 최대나 회복 시간을 모르는 게임이면 그대로 둔다.
    fn read_stamina(&mut self, id: &str, count: i32) {
        let Some(game) = self.game(id) else { return };
        let (Some(max), Some(seconds)) = stamina::defaults(game) else { return };
        let read = Stamina { count, max, seconds, at: self.now };
        if read.check().is_ok() {
            let read = read.following(game.stamina.as_ref());
            self.set_stamina(id, Some(read));
        }
    }
}

/// 누르면 로그를 열고, 로그가 없으면 게임을 펼치는 알림.
fn notice(text: String, log: Option<String>, game: Id) -> Notice {
    let action = match log {
        Some(path) => Action::OpenLog(path),
        None if game.is_empty() => Action::ShowToday,
        None => Action::ShowGame(game),
    };
    Notice { title: tr!("숙제 매크로", "Task macro"), text, action }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use dobongque_core::time::HOUR;
    use dobongque_core::{AppData, Game, Task, TaskKind};

    const NOW: DateTime = DateTime::day(2026, 12, 24).plus(12 * HOUR);
    const MACRO: Option<&str> = Some(r"C:\매크로.lnk");

    impl State {
        /// 숙제 하나의 매크로를 시작하고 번호를 돌려준다.
        pub fn start_macro(&mut self, id: &str) -> Option<u64> {
            self.queue_macro(id);
            self.next_macro().map(|start| start.number)
        }
    }

    fn task(name: &str, kind: TaskKind, target: i32) -> Task {
        Task { id: name.into(), name: name.into(), kind, target, ..Task::default() }
    }

    fn state() -> State {
        let day = |day| Some(DateTime::day(2026, 12, day));
        let season =
            |name, from, to| Task { start_date: day(from), end_date: day(to), ..task(name, TaskKind::Season, 1) };
        let tasks = vec![
            season("행사", 1, 28),
            season("예정", 27, 30),
            season("지난", 1, 9),
            Task { is_optional: true, ..task("산책", TaskKind::Daily, 2) },
            task("보스", TaskKind::Weekly, 3),
            task("하나", TaskKind::Daily, 1),
            task("둘", TaskKind::Daily, 1),
            task("매크로 없음", TaskKind::Daily, 1),
        ];
        let game =
            Game { id: "a".into(), name: "게임".into(), preset_id: Some("harbor".into()), tasks, ..Game::default() };
        let other = Game {
            id: "b".into(),
            name: "다른".into(),
            tasks: vec![task("셋", TaskKind::Daily, 1)],
            ..Game::default()
        };
        let mut state = State::new(AppData { games: vec![game, other], ..AppData::default() }, NOW);
        for id in ["행사", "예정", "지난", "산책", "보스", "하나", "둘", "셋"] {
            state.set_task_launch_path(id, MACRO);
        }
        state
    }

    fn count(state: &State, id: &str) -> i32 {
        state.task(id).unwrap().count
    }

    fn toast(state: &State) -> &str {
        state.toast.as_ref().map_or("", |toast| &toast.text)
    }

    /// 지금 도는 것을 끝내고 다음 것을 시작한다. 시작한 숙제를 돌려준다.
    fn finish(state: &mut State, end: End) -> Option<String> {
        state.macro_ended(state.macros.last, end, Report::default());
        state.next_macro().map(|start| start.name)
    }

    #[test]
    fn 결과_줄을_읽는다() {
        let read = |text: &str| Report::read(text);
        assert_eq!(read("그냥 글\nDQ_RESULTS:{}\n"), Report::default());
        let all = "시작\r\n  DQ_RESULT: {\"message\":\" 4판\\n돌았어요 \",\"stamina\":12.0,\"done\":false,\"more\":[1]} \r\n끝";
        assert_eq!(read(all), Report { message: Some("4판 돌았어요".into()), stamina: Some(12), done: false });
        // 마지막 줄을 쓰되 잘못 적은 줄은 건너뛴다.
        assert_eq!(read("DQ_RESULT:{\"stamina\":1}\nDQ_RESULT:{\"stamina\":2}\nDQ_RESULT:{깨짐").stamina, Some(2));
        for wrong in [
            "{\"stamina\":1.5}",
            "{\"stamina\":-1}",
            "{\"stamina\":\"3\"}",
            "{\"done\":0}",
            "{\"message\":\"  \"}",
            "[]",
        ] {
            assert_eq!(read(&format!("DQ_RESULT:{wrong}")), Report::default(), "{wrong}");
        }
        let long = format!("DQ_RESULT:{{\"message\":\"{}\"}}", "가".repeat(900));
        assert_eq!(read(&long).message.unwrap().chars().count(), MESSAGE);
    }

    #[test]
    fn 게임의_남은_것만_화면_순서대로_하나씩_돌린다() {
        let mut state = state();
        state.check("둘");
        state.queue_game("a");
        assert_eq!(toast(&state), "게임 · 매크로 4개를 차례로 실행해요");
        let start = state.next_macro().unwrap();
        assert_eq!((start.name.as_str(), start.path.as_str()), ("하나", MACRO.unwrap()));
        assert_eq!(state.next_macro(), None, "한 번에 하나만 돈다");
        assert_eq!(state.macros.running(), Some(("하나", 1, 4)));
        assert_eq!(state.macros.waiting().collect::<Vec<_>>(), ["보스", "산책", "행사"]);
        assert_eq!(
            ["하나", "산책", "둘"].map(|id| state.macros.phase(id)),
            [Phase::Running, Phase::Waiting(2), Phase::Idle]
        );
        // 다시 눌러도 겹쳐 넣지 않고, 다른 게임의 것은 그 뒤에 선다.
        state.queue_game("a");
        assert_eq!(toast(&state), "게임 · 남은 매크로가 이미 차례를 기다려요");
        state.queue_macro("보스");
        state.queue_game("b");
        assert_eq!(state.macros.running(), Some(("하나", 1, 5)));
        // 실패해도 이어서 돌리고, 기다리는 사이 끝냈거나 지운 것은 건너뛴다.
        assert_eq!(finish(&mut state, End::Code(1)).as_deref(), Some("보스"));
        assert!(state.macros_over().is_none());
        state.toggle_all("산책");
        state.remove_task("행사");
        assert_eq!(finish(&mut state, End::Code(0)).as_deref(), Some("셋"));
        assert_eq!((count(&state, "하나"), count(&state, "보스"), count(&state, "산책")), (0, 1, 2));
        assert_eq!(finish(&mut state, End::Code(0)), None);
        let notice = state.macros_over().unwrap();
        assert_eq!(
            (toast(&state), notice.text.as_str()),
            ("매크로 완료: 2건 성공, 1건 실패", "매크로 완료: 2건 성공, 1건 실패")
        );
        assert!(!state.macros.is_busy() && state.macros_over().is_none(), "한 번만 알린다");

        // 남은 것이 없으면 알려 주기만 한다.
        state.queue_game("b");
        assert_eq!(toast(&state), "다른 · 매크로로 할 숙제가 남아 있지 않아요");
        assert!(state.next_macro().is_none() && state.has_macros("b"));
        state.set_task_launch_path("셋", None);
        assert!(!state.has_macros("b") && !state.has_macros("없음"));
    }

    #[test]
    fn 숙제의_정보를_매크로에_알려_준다() {
        let mut state = state();
        state.set_count("보스", 2);
        state.queue_macro("보스");
        let values = state.next_macro().unwrap().values;
        let value = |name: &str| values.iter().find(|(key, _)| *key == name).map(|(_, value)| value.as_str());
        let names =
            ["GAME_ID", "GAME_NAME", "GAME_PRESET", "TASK_ID", "TASK_NAME", "TASK_KIND", "TASK_COUNT", "TASK_TARGET"];
        let all = names.map(|name| value(&format!("DQ_{name}")).unwrap());
        assert_eq!(all, ["a", "게임", "harbor", "보스", "보스", "Weekly", "2", "3"]);
        state.macro_ended(1, End::Code(0), Report::default());
        state.queue_macro("셋");
        assert!(state.next_macro().unwrap().values.iter().all(|(name, _)| *name != "DQ_GAME_PRESET"));
    }

    #[test]
    fn 하나만_빼거나_모두_멈춘다() {
        let mut state = state();
        state.queue_game("a");
        state.next_macro();
        // 기다리던 것은 줄에서만 빠진다.
        assert!(!state.stop_macro("보스") && state.macros.phase("보스") == Phase::Idle);
        // 도는 것 하나를 멈추면 다음 것을 이어서 돌린다.
        assert!(state.stop_macro("하나") && state.macros.phase("하나") == Phase::Stopping);
        assert!(!state.stop_macro("하나"), "한 번만 끝낸다");
        assert_eq!(finish(&mut state, End::Code(1)).as_deref(), Some("둘"));
        assert_eq!((count(&state, "하나"), toast(&state)), (0, "'하나' 매크로를 중지했어요"));
        // 모두 멈추면 남은 것도 비운다.
        assert!(state.stop_macros() && state.macros.running() == Some(("둘", 2, 2)));
        assert_eq!(finish(&mut state, End::Unknown), None);
        assert!(state.macros_over().is_none() && toast(&state) == "매크로 중지: 0건 성공, 2건 중지, 2건 취소");
        assert!(!state.stop_macros() && state.macros_over().is_none());

        // 멈추는 사이 잘 끝났으면 한 것으로 적는다.
        state.queue_macro("하나");
        state.next_macro();
        state.stop_macros();
        finish(&mut state, End::Code(0));
        assert!(count(&state, "하나") == 1 && state.macros_over().is_none() && toast(&state) == "'하나' 매크로 완료");
        // 끝내지 못했으면 계속 돈다.
        state.queue_macro("둘");
        state.next_macro();
        state.stop_macro("둘");
        state.stop_failed();
        assert!(state.macros.phase("둘") == Phase::Running && toast(&state).contains("직접 닫아"));
    }

    #[test]
    fn 매크로가_끝나면_한_번_한_것으로_적는다() {
        let mut state = state();
        let run = |state: &mut State, id: &str, end: End| {
            let number = state.start_macro(id).unwrap();
            state.macro_ended(number, end, Report::default());
            state.macros_over()
        };
        assert_eq!(run(&mut state, "하나", End::Code(0)), None);
        assert_eq!((count(&state, "하나"), toast(&state), state.version), (1, "'하나' 매크로 완료", 1));
        // 이미 끝낸 숙제는 다시 돌려도 체크가 풀리지 않는다.
        assert_eq!(run(&mut state, "하나", End::Code(0)), None);
        assert_eq!((count(&state, "하나"), toast(&state), state.version), (1, "'하나' 매크로가 끝났어요", 1));
        for expected in [1, 2, 3, 3] {
            run(&mut state, "보스", End::Code(0));
            assert_eq!(count(&state, "보스"), expected);
        }
        state.undo();
        assert_eq!(count(&state, "보스"), 2);

        // 실패하면 그대로 두고 알린다.
        let notice = run(&mut state, "산책", End::Code(3)).unwrap();
        assert_eq!((notice.text.as_str(), &notice.action), (toast(&state), &Action::ShowGame("a".into())));
        assert!(notice.text == "'산책' 매크로가 실패했어요 (종료 코드 3)" && count(&state, "산책") == 0);
        assert!(run(&mut state, "산책", End::Code(0xC000_013A)).unwrap().text.contains("0xC000013A"));
        assert!(run(&mut state, "산책", End::Unknown).unwrap().text.contains("알 수 없어요"));
        assert_eq!(run(&mut state, "산책", End::NotStarted("까닭")).unwrap().text, "'산책' · 까닭");
        // 모르는 번호는 흘려보낸다.
        state.macro_ended(999, End::Code(0), Report::default());
        assert!(count(&state, "산책") == 0 && state.start_macro("없음").is_none());

        // 도는 동안 지웠다 되돌리면 새 ID를 따라가고, 지운 채 끝나면 아무 일도 없다.
        let number = state.start_macro("산책").unwrap();
        state.remove_task("산책");
        state.undo();
        let id = state.game("a").unwrap().tasks.iter().find(|task| task.name == "산책").unwrap().id.clone();
        state.macro_ended(number, End::Code(0), Report::default());
        assert!(count(&state, &id) == 1 && state.macros_over().is_none());
        let number = state.start_macro(&id).unwrap();
        state.remove_task(&id);
        state.macro_ended(number, End::Code(3), Report::default());
        assert!(state.macros_over().is_none() && !state.macros.is_busy());

        // 초기화를 넘겨 끝나면 새 주기에 적지 않는다.
        let number = state.start_macro("셋").unwrap();
        state.now = NOW.plus(18 * HOUR);
        state.macro_ended(number, End::Code(0), Report::default());
        assert!(state.macros_over().unwrap().text.contains("초기화 시각이 지나서") && count(&state, "셋") == 0);
    }

    #[test]
    fn 알려_준_결과를_적는다() {
        let mut state = state();
        let run = |state: &mut State, end: End, text: &str| {
            let number = state.start_macro("산책").unwrap();
            state.macro_started(r"C:\기록\산책.log".into());
            state.macro_ended(number, end, Report::read(&format!("DQ_RESULT:{text}")));
            state.macros_over()
        };
        let stamina = |state: &State| state.game("a").unwrap().stamina.as_ref().map(|stamina| stamina.now(state.now));
        assert!(run(&mut state, End::Code(0), r#"{"message":"2판","stamina":40}"#).is_none());
        assert_eq!((toast(&state), stamina(&state)), ("'산책' 매크로 완료 · 1/2회 · 2판", Some(40)));
        // 아직이라고 하면 체크하지 않고, 실패한 까닭은 그대로 보여 준다.
        let notice = run(&mut state, End::Code(0), r#"{"message":"3판 남음","done":false,"stamina":99999}"#).unwrap();
        assert_eq!((notice.text.as_str(), stamina(&state)), ("'산책' 아직 안 끝남 · 3판 남음", Some(40)));
        let notice = run(&mut state, End::Code(6), r#"{"message":"이성 부족","done":true,"stamina":3}"#).unwrap();
        assert_eq!(notice.text, "'산책' 매크로 실패 (종료 코드 6) · 이성 부족");
        assert_eq!((count(&state, "산책"), stamina(&state)), (1, Some(3)));
        // 실패한 알림에서는 로그를 연다.
        assert_eq!(notice.action, Action::OpenLog(r"C:\기록\산책.log".into()));
        assert_eq!(state.toast.as_ref().unwrap().log.as_deref(), state.macros.log("산책"));
        // 최대를 모르는 게임에는 행동력을 적지 않는다.
        let number = state.start_macro("셋").unwrap();
        state.macro_ended(number, End::Code(0), Report::read(r#"DQ_RESULT:{"stamina":5}"#));
        assert!(state.game("b").unwrap().stamina.is_none() && count(&state, "셋") == 1);
    }

    #[test]
    fn 입장이_마감된_숙제는_일괄_실행에서만_뺀다() {
        let mut state = state();
        let tasks = &mut state.data.games[0].tasks;
        tasks.iter_mut().find(|task| task.name == "둘").unwrap().cutoff_minutes = Some(720);
        state.queue_game("a");
        assert_eq!(state.next_macro().unwrap().name, "하나");
        assert_eq!(state.macros.waiting().collect::<Vec<_>>(), ["둘", "보스", "산책", "행사"]);
        // 기다리는 사이 마감되면 건너뛴다.
        state.now = state.task("둘").unwrap().deadline;
        assert!(state.task("둘").unwrap().is_closed());
        assert_eq!(finish(&mut state, End::Code(0)).as_deref(), Some("보스"));
        state.stop_macros();
        finish(&mut state, End::Code(1));
        state.macros_over();
        // 이미 마감된 것은 남은 것으로 세지 않지만 하나만 고르면 돌린다.
        assert_eq!(state.macros_left("a"), ["보스", "산책", "행사"]);
        assert!(state.start_macro("둘").is_some());
    }

    #[test]
    fn 지운_숙제도_끝났는지_모르면_줄을_비우고_알린다() {
        let mut state = state();
        let log = r"C:\기록\하나.log";
        let text = "'하나' 매크로가 끝났는지 알 수 없어요. 직접 확인해 주세요";
        let number = state.start_macro("하나").unwrap();
        state.macro_started(log.into());
        state.remove_task("하나");
        state.macro_ended(number, End::Unknown, Report::default());
        let shown = state.toast.as_ref().unwrap();
        assert_eq!((shown.text.as_str(), shown.log.as_deref()), (text, Some(log)));
        let notice = state.macros_over().unwrap();
        assert_eq!((notice.text.as_str(), notice.action), (text, Action::OpenLog(log.into())));

        // 기다리던 것은 시작하지 않는다.
        state.queue_game("a");
        assert_eq!(state.next_macro().unwrap().name, "둘");
        state.remove_task("둘");
        assert_eq!(finish(&mut state, End::Unknown), None);
        assert!(!state.macros.is_busy());
        assert_eq!(state.macros_over().unwrap().text, "매크로 완료: 0건 성공, 1건 체크 안 함, 3건 취소");

        // 끝난 것을 알면 알리지 않고 이어서 돌린다.
        state.queue_game("a");
        assert_eq!(state.next_macro().unwrap().name, "보스");
        state.remove_task("보스");
        assert_eq!(finish(&mut state, End::Code(3)).as_deref(), Some("산책"));
        assert_eq!(toast(&state), "'보스' 삭제함");
    }

    #[test]
    fn 계정이나_게임이_사라지면_이전_게임을_열지_않는다() {
        let mut s = state();
        let run = s.start_macro("보스").unwrap();
        s.forget_account();
        s.macro_ended(run, End::Unknown, Report::default());
        let alert = s.macros_over().unwrap();
        assert!(!alert.text.contains("보스") && alert.text.contains("이전 계정"));
        assert_eq!(alert.action, Action::ShowGame(s.selected.clone()));
        let run = s.start_macro("보스").unwrap();
        s.remove_game("a");
        s.macro_ended(run, End::Unknown, Report::default());
        assert_eq!(s.macros_over().unwrap().action, Action::ShowGame("b".into()));
    }

    #[test]
    fn 지운_숙제의_중지도_집계한다() {
        let mut state = state();
        state.queue_game("a");
        let run = state.next_macro().unwrap();
        state.stop_macros();
        state.remove_task("하나");
        state.macro_ended(run.number, End::Code(1), Report::default());
        assert!(state.macros_over().is_none());
        assert_eq!(toast(&state), "매크로 중지: 0건 성공, 1건 중지, 4건 취소");
    }

    #[test]
    fn 하나만_중지한_뒤에도_종료가_불확실하면_다음_것을_켜지_않는다() {
        for remove in [false, true] {
            let mut state = state();
            state.queue_game("a");
            let first = state.next_macro().unwrap();
            assert!(state.stop_macro(&first.name));
            if remove {
                state.remove_task(&first.name);
            }
            assert_eq!(finish(&mut state, End::Unknown), None);
            assert!(!state.macros.is_busy());
            assert!(state.macros_over().unwrap().text.contains("4건 취소"));
        }
    }

    #[test]
    fn 지웠다_되돌리면_로그도_새_숙제를_따라간다() {
        let mut state = state();
        let log = r"C:\기록\산책.log";
        let restore = |state: &mut State, id: &str| {
            state.remove_task(id);
            state.undo();
            let tasks = &state.game("a").unwrap().tasks;
            let new = tasks.iter().find(|task| task.name == "산책").unwrap().id.clone();
            assert_ne!(new, id);
            new
        };
        let number = state.start_macro("산책").unwrap();
        state.macro_started(log.into());
        // 도는 동안 되돌리면 실패 알림에서 로그를 연다.
        let id = restore(&mut state, "산책");
        state.macro_ended(number, End::Code(3), Report::default());
        assert_eq!(state.macros_over().unwrap().action, Action::OpenLog(log.into()));
        assert_eq!((state.macros.log("산책"), state.macros.log(&id)), (None, Some(log)));
        // 끝난 뒤에 되돌려도 메뉴에서 로그를 연다.
        let id = restore(&mut state, &id);
        assert_eq!(state.macros.log(&id), Some(log));
    }

    #[test]
    fn 여럿이_실패하면_로그_폴더를_연다() {
        let mut state = state();
        state.queue_game("a");
        for index in 0..2 {
            state.next_macro().unwrap();
            state.macro_started(format!(r"C:\기록\{index}.log"));
            state.macro_ended(state.macros.last, End::Code(1), Report::default());
        }
        state.stop_macros();
        state.macros_over();
        assert_eq!(state.toast.unwrap().log.as_deref(), Some(r"C:\기록"));
    }
}
