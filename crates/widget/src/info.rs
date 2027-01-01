//! 게임과 숙제의 지금 상태를 화면에 적는 말과 색으로 바꾼다.

use crate::canvas::Color;
use crate::theme;
use dobongque_core::clock;
use dobongque_core::lang;
use dobongque_core::note::{self, Link};
use dobongque_core::stamina::Stamina;
pub use dobongque_core::time::format_left as remaining;
use dobongque_core::time::{DAY, HOUR, format_remaining, whole_minutes};
use dobongque_core::{DateTime, Game, SeasonPhase, Task, TaskKind};

/// "12월 24일 (목)"
pub fn long_day(at: DateTime) -> String {
    let (_, month, day) = at.ymd();
    let (month, weekday) = (month_name(month), weekday_name(at.weekday() as usize));
    trf!("{month} {day}일 ({weekday})", "{weekday}, {month} {day}")
}

/// "12월". 영어는 줄여 적는다.
pub fn month_name(month: impl Into<i64>) -> String {
    const NAMES: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let month = month.into();
    if lang::is_english() { NAMES[(month - 1) as usize].into() } else { format!("{month}월") }
}

/// 일요일이 0번이다.
pub fn weekday_name(day: usize) -> &'static str {
    const KOREAN: [&str; 7] = ["일", "월", "화", "수", "목", "금", "토"];
    const ENGLISH: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    tr!(KOREAN, ENGLISH)[day]
}

/// "12월 24일 (목) 05:00"
pub fn moment(at: DateTime) -> String {
    format!("{} {:02}:{:02}", long_day(at), at.hour(), at.minute())
}

/// "132/240 · 3시간 12분 뒤 가득"
pub fn stamina_text(stamina: &Stamina, now: DateTime) -> String {
    let (count, max) = (stamina.now(now), stamina.max);
    if stamina.is_full(now) {
        return trf!("{count}/{max} · 가득 참", "{count}/{max} · full");
    }
    trf!("{count}/{max} · {} 뒤 가득", "{count}/{max} · full in {}", format_remaining(stamina.full_at().since(now)))
}

/// "12월 24일 (목) 18:40에 가득 차요"
pub fn stamina_full(stamina: &Stamina, now: DateTime) -> String {
    if stamina.is_full(now) {
        tr!("가득 찼어요", "It's full").into()
    } else {
        trf!("{}에 가득 차요", "Full at {}", moment(stamina.full_at()))
    }
}

/// 화면에서 숙제를 나눠 담는 구역. 저장하는 순서도 이 순서를 따른다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    Daily,
    /// 주간, 격주, 월간
    Periodic,
    /// 진행률에 넣지 않는 부가 숙제
    Optional,
    /// 시즌 숙제는 중요와 부가를 나누지 않는다.
    Season,
}

impl Section {
    pub fn of(task: &Task) -> Self {
        match task.kind {
            TaskKind::Season => Self::Season,
            _ if task.is_optional => Self::Optional,
            TaskKind::Daily => Self::Daily,
            _ => Self::Periodic,
        }
    }
}

/// 시작하기 전에 끝나는 일정에 적는 말. 웹도 같은 말을 쓴다.
fn wrong_period() -> &'static str {
    tr!("기간 확인", "Check dates")
}

fn wrong_period_tip() -> &'static str {
    tr!(
        "시작하기 전에 끝나서 달력에 표시하지 않아요. 시작 시각이나 종료 시각을 고쳐 주세요.",
        "It ends before it starts, so it isn't on the calendar. Please fix the start or end time."
    )
}

#[derive(Clone, Debug)]
pub struct TaskInfo<'a> {
    pub game: &'a Game,
    pub task: &'a Task,
    pub now: DateTime,
    /// 이번 주기에 한 횟수
    pub count: i32,
    /// 다음에 저절로 바뀌는 때. 없으면 `DateTime::MAX`.
    pub next: DateTime,
    /// 늦어도 이때까지 해야 한다. 입장 마감이 없으면 `next`와 같다.
    pub deadline: DateTime,
    pub phase: SeasonPhase,
    /// 오늘까지 해야 하는 숙제인지 (완료 여부와 무관)
    pub due_today: bool,
    /// 게임의 일일 초기화와 다른 때에 초기화되는지
    own_reset: bool,
    /// 시작하기 전에 끝나게 적혀서 달력에 올리지 않는 일정인지
    pub is_reversed: bool,
    days_left: Option<i32>,
}

impl<'a> TaskInfo<'a> {
    pub fn new(game: &'a Game, task: &'a Task, now: DateTime) -> Self {
        let next = clock::next_reset(game, task, now);
        let deadline = clock::effective_deadline(game, task, now);
        Self {
            game,
            task,
            now,
            count: clock::current_count(game, task, now),
            next,
            deadline,
            phase: clock::phase(game, task, now),
            due_today: clock::is_due_today(game, task, now),
            own_reset: clock::has_own_reset(game, task, now),
            is_reversed: clock::is_reversed(game, task),
            days_left: clock::season_days_left(game, task, now),
        }
    }

    pub fn is_done(&self) -> bool {
        self.count >= self.task.target
    }

    pub fn is_counter(&self) -> bool {
        self.task.target > 1
    }

    pub fn is_active(&self) -> bool {
        self.phase == SeasonPhase::Active
    }

    pub fn is_ended(&self) -> bool {
        self.phase == SeasonPhase::Ended
    }

    /// 아직 시작하지 않은 숙제는 체크할 수 없다. 시작할 때 어차피 풀린다.
    pub fn is_upcoming(&self) -> bool {
        self.phase == SeasonPhase::Upcoming
    }

    /// 입장 마감이 지났는지. 끝냈는지는 보지 않는다.
    fn is_past(&self) -> bool {
        self.deadline < self.next && self.deadline <= self.now
    }

    /// 못 끝낸 채 입장이 마감되어 초기화를 기다리는지. `clock::is_past_cutoff`와 같다.
    pub fn is_closed(&self) -> bool {
        self.is_past() && !self.is_done()
    }

    /// 이 숙제를 두고 다음에 챙길 때. 마감이 지났으면 초기화될 때다. 체크해도 달라지지 않는다.
    pub fn due(&self) -> DateTime {
        if self.is_past() { self.next } else { self.deadline }
    }

    /// 진행률에 넣는, 지금 할 수 있는 숙제
    pub fn is_important(&self) -> bool {
        !self.task.is_optional && self.is_active()
    }

    /// 마감(초기화, 시즌은 종료)이 하루도 안 남았는데 아직 안 한 숙제. 알림을 끈 게임과 이미 마감된 것은 재촉하지 않는다.
    pub fn is_urgent(&self) -> bool {
        let open = self.is_active() && !self.is_done() && !self.is_past();
        self.game.alerts_at(self.now) && self.own_reset && open && self.deadline.since(self.now) < DAY
    }

    /// 일주일 안에 끝나는데 아직 안 한 시즌 숙제 (마지막 날 포함)
    pub fn is_ending_soon(&self) -> bool {
        !self.is_done() && self.days_left.is_some_and(|days| days <= 6)
    }

    /// 곧 끝나는 시즌 숙제의 "D-5". 마지막 날에는 "오늘까지"라고 따로 적는다.
    pub fn days_left(&self) -> Option<String> {
        self.days_left.filter(|days| *days > 0 && self.is_ending_soon()).map(|days| format!("D-{days}"))
    }

    /// 이름 아래에 주기와 남은 시간을 적을지. 일일 구역의 숙제는 카드 위쪽 표시와 같으면 생략한다.
    pub fn shows_tag(&self) -> bool {
        self.task.is_optional || self.own_reset
    }

    pub fn has_period(&self) -> bool {
        self.task.kind == TaskKind::Season && (self.task.start_date.is_some() || self.task.end_date.is_some())
    }

    /// 기간을 고쳐야 열리는 일정. 이미 지난 것은 끝난 일정으로 다룬다.
    pub fn needs_period(&self) -> bool {
        self.is_reversed && !self.is_ended()
    }

    fn left(&self, at: DateTime) -> String {
        remaining(at.since(self.now))
    }

    /// 목록에 적는 남은 시간. 하루 넘게 남았으면 날수만 적고("3일"), 분까지는 마우스를 올리면 보인다.
    fn brief(&self, at: DateTime) -> String {
        let days = whole_minutes(at.since(self.now)) / 1440;
        if days == 0 || self.due_today {
            return self.left(at);
        }
        // 시즌 숙제는 같은 줄의 "D-3"과 날수가 어긋나지 않게 한다.
        trf!("{}일", "{}d", self.days_left.map_or(days, i64::from))
    }

    /// 초기화까지 남은 시간. 끝낸 숙제는 언제 다시 생기는지로 바꿔 말한다.
    pub fn remaining_text(&self) -> String {
        self.remaining_when(self.is_done())
    }

    /// 체크하기 전과 뒤에 적을 말. 체크해도 줄 높이가 바뀌지 않게 둘 다 들어가는지 잰다.
    pub fn remaining_texts(&self) -> [String; 2] {
        [false, true].map(|done| self.remaining_when(done))
    }

    fn remaining_when(&self, done: bool) -> String {
        let season = self.task.kind == TaskKind::Season;
        if self.needs_period() {
            return wrong_period().into();
        }
        match self.phase {
            SeasonPhase::Ended => tr!("종료됨", "Ended").into(),
            SeasonPhase::Upcoming => trf!("{} 뒤 시작", "Starts in {}", self.brief(self.next)),
            SeasonPhase::Active if self.next == DateTime::MAX => if self.has_period() {
                tr!("종료일 없음", "No end date")
            } else {
                tr!("자동 초기화 없음", "No auto reset")
            }
            .into(),
            SeasonPhase::Active if done => {
                let what = if season { tr!("종료", "Ends") } else { tr!("초기화", "Resets") };
                trf!("{} 뒤 {what}", "{what} in {}", self.brief(self.next))
            }
            SeasonPhase::Active if self.is_past() => {
                trf!("입장 마감 · {} 뒤 초기화", "Entry closed · resets in {}", self.left(self.next))
            }
            // 남은 날은 같은 줄의 "D-5"에 있으므로 끝나는 때를 적는다.
            SeasonPhase::Active if self.days_left().is_some() => {
                let (_, month, day) = self.next.ymd();
                trf!(
                    "{month}/{day} {:02}:{:02} 종료",
                    "Ends {month}/{day} {:02}:{:02}",
                    self.next.hour(),
                    self.next.minute()
                )
            }
            SeasonPhase::Active => {
                // 일일 숙제는 늘 오늘까지라 적지 않는다.
                let today = if self.task.kind != TaskKind::Daily && self.due_today {
                    tr!("오늘까지 · ", "Today · ")
                } else {
                    ""
                };
                trf!("{today}{} 남음", "{today}{} left", self.brief(self.deadline))
            }
        }
    }

    pub fn tag_color(&self) -> Color {
        if self.is_urgent() {
            theme::urgent()
        } else if self.is_ending_soon() || self.needs_period() {
            theme::soon()
        } else if self.is_active() && !self.is_closed() {
            theme::kind(self.task.kind)
        } else {
            theme::muted()
        }
    }

    /// 숙제 줄에 마우스를 올리면 보이는 설명
    pub fn reset_tip(&self) -> String {
        let mut tip = if self.needs_period() {
            format!("{}\n{}", self.period_long(), wrong_period_tip())
        } else if self.has_period() {
            let state = match self.phase {
                SeasonPhase::Ended => tr!("기간이 끝났어요", "This period has ended").into(),
                SeasonPhase::Upcoming => trf!(
                    "{} 뒤 시작 · 시작하면 체크가 풀려요",
                    "Starts in {} · it unchecks when it starts",
                    self.left(self.next)
                ),
                SeasonPhase::Active if self.next == DateTime::MAX => {
                    tr!("종료일이 없어요", "There's no end date").into()
                }
                SeasonPhase::Active => trf!("{} 남음", "{} left", self.left(self.next)),
            };
            format!("{}\n{state}", self.period_long())
        } else if self.task.kind == TaskKind::Season {
            tr!("자동으로 초기화되지 않아요 · 새 시즌이 시작되면 체크를 직접 풀어 주세요\n\
             기간을 정하면 달력에 표시되고 시작할 때 체크가 풀려요", "It doesn't reset automatically · uncheck it when a new season starts\nSet dates to show it on the calendar and uncheck it at the start")
                .into()
        } else if self.deadline < self.next && !self.is_past() && !self.is_done() {
            let (until, left) = (moment(self.deadline), self.left(self.deadline));
            trf!(
                "{until}에 입장 마감 · {left} 남음\n{}에 초기화",
                "Entry closes {until} · {left} left\nResets {}",
                moment(self.next)
            )
        } else {
            let left = self.left(self.next);
            let tip = trf!("{}에 초기화 · {left} 남음", "Resets {} · {left} left", moment(self.next));
            if self.is_closed() { tip + tr!("\n입장이 마감됐어요", "\nEntry has closed") } else { tip }
        };
        if self.is_counter() && !self.is_done() && !self.is_upcoming() {
            tip += tr!("\n누르면 +1", "\nClick for +1");
        }
        tip
    }

    /// 영상 아이콘에 마우스를 올리면 보이는 설명
    pub fn video_tip(&self) -> String {
        trf!("{}\n\n누르면 영상 열기", "{}\n\nClick to open the video", self.task.video.as_deref().unwrap_or_default())
    }

    /// 노트에 적은 링크
    pub fn note_links(&self) -> Vec<Link<'a>> {
        self.task.note.as_deref().map(note::links).unwrap_or_default()
    }

    /// 노트 아이콘에 마우스를 올리면 보이는 내용과 누르면 하는 일
    pub fn note_tip(&self) -> String {
        /// 화면을 가릴 만큼 긴 노트는 앞부분만 보인다.
        const SHOWN: usize = 300;
        let text = self.task.note.as_deref().unwrap_or_default();
        let mut tip: String = text.chars().take(SHOWN).collect();
        if tip.len() < text.len() {
            tip.push('…');
        }
        tip + match &self.note_links()[..] {
            [] => tr!("\n\n누르면 고치기", "\n\nClick to edit"),
            [Link { youtube: true, .. }] => tr!("\n\n누르면 유튜브 열기", "\n\nClick to open YouTube"),
            [_] => tr!("\n\n누르면 링크 열기", "\n\nClick to open the link"),
            _ => tr!("\n\n누르면 열 링크 고르기", "\n\nClick to choose a link"),
        }
    }

    // ───── 달력 ─────

    /// 달력에서 차지하는 첫 칸과 마지막 칸. 한쪽이 없으면 그 방향으로 끝없이 이어진다.
    pub fn days(&self) -> (DateTime, DateTime) {
        let start = clock::season_start(self.game, self.task);
        let end = clock::season_end(self.game, self.task);
        // 자정에 끝나는 일정은 전날까지만 칠한다.
        (start.map_or(DateTime::MIN, DateTime::date), end.map_or(DateTime::MAX.date(), |end| end.plus(-1).date()))
    }

    /// "12/17 ~ 1/7". 올해가 아닌 날짜에는 연도를 붙이고, 하루짜리는 날짜를 한 번만 적는다.
    pub fn period(&self) -> String {
        if !self.has_period() {
            return tr!("기간 없음", "No dates").into();
        }
        let day = |date: Option<DateTime>| match date.map(DateTime::ymd) {
            None => String::new(),
            Some((year, month, day)) if year == self.now.ymd().0 => format!("{month}/{day}"),
            Some((year, month, day)) => format!("{}/{month}/{day}", year % 100),
        };
        let (start, end) = (day(self.task.start_date), day(self.task.end_date));
        if start == end { start } else { format!("{start} ~ {end}").trim().into() }
    }

    fn period_long(&self) -> String {
        let text = |at: Option<DateTime>| at.map(moment).unwrap_or_default();
        let (start, end) = (clock::season_start(self.game, self.task), clock::season_end(self.game, self.task));
        format!("{} ~ {}", text(start), text(end)).trim().into()
    }

    /// 달력 목록의 꼬리표: "5일 3시간 남음", "2일 뒤 시작", "완료", "종료".
    pub fn phase_text(&self) -> String {
        let left = || format_remaining(self.next.since(self.now));
        if self.needs_period() {
            return wrong_period().into();
        }
        if self.is_done() {
            return tr!("완료", "Done").into();
        }
        match self.phase {
            SeasonPhase::Ended => tr!("종료", "Ended").into(),
            SeasonPhase::Upcoming => trf!("{} 뒤 시작", "Starts in {}", left()),
            SeasonPhase::Active if self.next != DateTime::MAX => trf!("{} 남음", "{} left", left()),
            SeasonPhase::Active if self.has_period() => tr!("진행 중", "Ongoing").into(),
            SeasonPhase::Active => String::new(),
        }
    }

    /// `game`은 달력에서 이 게임을 칠하는 색.
    pub fn phase_color(&self, game: Color) -> Color {
        if self.needs_period() {
            theme::soon()
        } else if self.is_done() {
            theme::done()
        } else if self.is_urgent() {
            theme::urgent()
        } else if self.is_ending_soon() {
            theme::soon()
        } else if self.is_active() && self.has_period() {
            game
        } else {
            theme::muted()
        }
    }

    pub fn event_tip(&self) -> String {
        let period = if self.has_period() { self.period_long() } else { tr!("기간 없음", "No dates").into() };
        let lines = [
            format!("{} · {}", self.game.name, self.task.name),
            period,
            if self.needs_period() { wrong_period_tip().into() } else { self.phase_text() },
            self.task.source_url.clone().unwrap_or_default(),
        ];
        lines.into_iter().filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
    }
}

/// `GameInfo::deadline`이 되면 일어나는 일.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Due {
    Reset,
    /// 초기화보다 먼저 입장이 막힌다.
    Cutoff,
    /// 남은 것이 모두 입장 마감되어 초기화를 기다린다. 할 수 있는 일이 없다.
    Closed,
}

/// 게임 하나의 숙제 상태를 모두 구한 것.
#[derive(Clone, Debug)]
pub struct GameInfo<'a> {
    pub game: &'a Game,
    pub now: DateTime,
    /// 쉬는 게임까지 센 순서. 달력에서 칠하는 색을 정한다.
    pub index: usize,
    pub tasks: Vec<TaskInfo<'a>>,
    /// 지금 할 수 있는 중요 숙제와 그중 끝낸 것
    pub important: usize,
    pub done: usize,
    /// 그중 오늘까지 해야 하는 것. 배지, 진행률, 기한은 이것만으로 계산한다.
    pub today: usize,
    pub today_done: usize,
    /// 오늘 할 것 중 가장 먼저 마감되거나 초기화되는 때. 아직 할 수 있는 것부터 본다.
    pub deadline: Option<DateTime>,
    pub due: Due,
}

impl<'a> GameInfo<'a> {
    /// 쉬는 게임을 뺀 모든 게임.
    pub fn all(games: &'a [Game], now: DateTime) -> Vec<Self> {
        let shown = games.iter().enumerate().filter(|(_, game)| !game.is_paused(now));
        shown.map(|(index, game)| Self::new(game, index, now)).collect()
    }

    pub fn new(game: &'a Game, index: usize, now: DateTime) -> Self {
        let tasks: Vec<_> = game.tasks.iter().map(|task| TaskInfo::new(game, task, now)).collect();
        let mut info = Self {
            game,
            now,
            index,
            tasks,
            important: 0,
            done: 0,
            today: 0,
            today_done: 0,
            deadline: None,
            due: Due::Reset,
        };
        let mut nearest = None;
        for task in info.tasks.iter().filter(|t| t.is_important()) {
            let (done, today) = (task.is_done() as usize, task.due_today as usize);
            info.important += 1;
            info.done += done;
            info.today += today;
            info.today_done += done & today;
            if today > done {
                let due = match task.deadline < task.next {
                    _ if task.is_closed() => Due::Closed,
                    true => Due::Cutoff,
                    false => Due::Reset,
                };
                let found = (due == Due::Closed, task.due(), due);
                nearest = Some(nearest.map_or(found, |old: (bool, DateTime, Due)| old.min(found)));
            }
        }
        if let Some((_, at, due)) = nearest {
            (info.deadline, info.due) = (Some(at), due);
        }
        info
    }

    pub fn section(&self, section: Section) -> impl Iterator<Item = &TaskInfo<'a>> {
        self.tasks.iter().filter(move |t| Section::of(t.task) == section)
    }

    /// 오늘까지 해야 하는데 아직 안 한 중요 숙제
    pub fn remaining(&self) -> usize {
        self.today - self.today_done
    }

    /// 오늘 할 중요 숙제를 다 했는지 (주간·월간은 남아 있을 수 있다)
    pub fn is_today_done(&self) -> bool {
        self.important > 0 && self.remaining() == 0
    }

    pub fn is_all_done(&self) -> bool {
        self.important > 0 && self.done == self.important
    }

    /// 오늘 할 숙제가 3시간 안에 마감되거나 초기화된다. 알림을 끈 게임과 이미 모두 마감된 게임은 재촉하지 않는다.
    pub fn is_urgent(&self) -> bool {
        let soon = self.deadline.is_some_and(|at| at.since(self.now) < 3 * HOUR);
        self.game.alerts_at(self.now) && self.due != Due::Closed && soon
    }

    /// 오늘 할 것이 남은 게임을 급한 것부터 세우는 순서. 이미 마감된 것은 뒤로 간다.
    pub fn urgency(&self) -> Option<(bool, DateTime)> {
        Some((self.due == Due::Closed, self.deadline?))
    }

    /// 게임 이름 옆에 적는 남은 시간. 할 것이 없으면 비운다.
    pub fn deadline_text(&self) -> String {
        match self.deadline {
            Some(_) if self.due == Due::Closed => tr!("입장 마감", "closed").into(),
            at => at.map(|at| remaining(at.since(self.now))).unwrap_or_default(),
        }
    }

    pub fn ending_soon(&self) -> usize {
        self.section(Section::Season).filter(|t| t.is_ending_soon()).count()
    }

    pub fn progress_text(&self) -> String {
        if self.today == 0 {
            tr!("오늘 없음", "None today").into()
        } else {
            trf!("오늘 {}/{}", "Today {}/{}", self.today_done, self.today)
        }
    }

    pub fn progress(&self) -> f32 {
        ratio(self.today_done, self.today, self.is_today_done())
    }

    /// 일일 숙제 중 가장 먼저 초기화되는 때까지 남은 시간
    pub fn reset_text(&self) -> String {
        let daily = self.tasks.iter().filter(|t| t.task.kind == TaskKind::Daily).map(|t| t.next).min();
        let next = daily.unwrap_or_else(|| clock::next_reset_of(self.game, TaskKind::Daily, self.now));
        trf!("초기화까지 {}", "Resets in {}", remaining(next.since(self.now)))
    }

    /// 실제로 있는 주기만 적는다.
    pub fn periodic_title(&self) -> &'static str {
        let has = |kind| self.section(Section::Periodic).any(|t| t.task.kind == kind);
        match (has(TaskKind::Weekly), has(TaskKind::Biweekly), has(TaskKind::Monthly)) {
            (true, true, true) => tr!("주간 · 격주 · 월간 숙제", "Weekly · Biweekly · Monthly"),
            (true, true, false) => tr!("주간 · 격주 숙제", "Weekly · Biweekly"),
            (false, true, true) => tr!("격주 · 월간 숙제", "Biweekly · Monthly"),
            (true, false, true) => tr!("주간 · 월간 숙제", "Weekly · Monthly"),
            (false, true, false) => tr!("격주 숙제", "Biweekly tasks"),
            (false, false, true) => tr!("월간 숙제", "Monthly tasks"),
            _ => tr!("주간 숙제", "Weekly tasks"),
        }
    }

    /// 아이콘에 마우스를 올리면 보이는 설명
    pub fn tip(&self) -> String {
        let name = &self.game.name;
        let mut tip = if self.important == 0 {
            name.clone()
        } else if self.is_all_done() {
            trf!("{name} · 중요 숙제 완료", "{name} · all important tasks done")
        } else {
            let mut tip = match self.deadline {
                Some(at) => {
                    let left = remaining(at.since(self.now));
                    let when = match self.due {
                        Due::Reset => trf!("{left} 뒤 초기화", "resets in {left}"),
                        Due::Cutoff => trf!("{left} 뒤 입장 마감", "entry closes in {left}"),
                        Due::Closed => trf!("입장 마감 · {left} 뒤 초기화", "entry closed · resets in {left}"),
                    };
                    trf!("{name} · 오늘까지 {}개 남음 · {when}", "{name} · {} left today · {when}", self.remaining())
                }
                None => trf!("{name} · 오늘 할 숙제 완료", "{name} · done for today"),
            };
            let later = self.important - self.done - self.remaining();
            if later > 0 {
                tip += &trf!("\n오늘까지는 아닌 숙제 {later}개 남음", "\n{later} more not due today");
            }
            tip
        };
        let mut soon: Vec<_> = self.section(Section::Season).filter(|t| t.is_ending_soon()).collect();
        soon.sort_by_key(|t| t.next);
        if !soon.is_empty() {
            tip += tr!("\n\n곧 종료되는 시즌 숙제", "\n\nSeason tasks ending soon");
            for task in soon.iter().take(5) {
                let left = task.days_left();
                tip += &format!("\n{} {}", left.as_deref().unwrap_or(tr!("오늘까지", "Today")), task.task.name);
            }
            if soon.len() > 5 {
                tip += &trf!("\n외 {}개", "\n+{} more", soon.len() - 5);
            }
        }
        if self.game.muted {
            tip += tr!("\n알림을 꺼 둔 게임", "\nAlerts are off for this game");
        }
        tip
    }

    /// 아이콘 대신 적는 이름의 첫 글자
    pub fn monogram(&self) -> String {
        monogram(&self.game.name)
    }
}

pub fn monogram(name: &str) -> String {
    name.trim().chars().next().map_or("?".into(), |c| c.to_uppercase().collect())
}

/// 할 것이 없으면 다 했는지에 따라 꽉 차거나 비어 보인다.
pub fn ratio(done: usize, total: usize, finished: bool) -> f32 {
    if total == 0 { finished as u8 as f32 } else { done as f32 / total as f32 }
}

/// 모든 게임을 합친 오늘의 진행.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Today {
    pub done: usize,
    pub total: usize,
    /// 중요 숙제가 있고 오늘 할 것이 남지 않았다.
    pub finished: bool,
    pub urgent: bool,
}

impl Today {
    pub fn of(games: &[GameInfo]) -> Self {
        Self {
            done: games.iter().map(|g| g.today_done).sum(),
            total: games.iter().map(|g| g.today).sum(),
            finished: games.iter().any(|g| g.important > 0) && games.iter().all(|g| g.remaining() == 0),
            urgent: games.iter().any(GameInfo::is_urgent),
        }
    }

    pub fn remaining(self) -> usize {
        self.total - self.done
    }

    pub fn progress(self) -> f32 {
        ratio(self.done, self.total, self.finished)
    }

    /// 영어 앱 이름은 길어서 옆의 단추와 겹치지 않게 수만 적는다.
    pub fn summary(self) -> String {
        if self.total == 0 { String::new() } else { trf!("오늘 {}/{}", "{}/{}", self.done, self.total) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dobongque_core::time::MINUTE;

    fn at(month: u32, day: u32, hour: i64, minute: i64) -> DateTime {
        DateTime::day(2026, month, day).plus(hour * HOUR + minute * MINUTE)
    }

    fn task(name: &str, kind: TaskKind) -> Task {
        Task { name: name.into(), kind, ..Task::default() }
    }

    fn season(name: &str, start: Option<DateTime>, end: Option<DateTime>) -> Task {
        Task { start_date: start, end_date: end, ..task(name, TaskKind::Season) }
    }

    fn done(now: DateTime, task: Task) -> Task {
        Task { done_at: Some(now), ..task }
    }

    #[test]
    fn 남은_시간을_분까지_적는다() {
        for (minutes, expected) in
            [(-5, "1분"), (1, "1분"), (59, "59분"), (60, "1시간 0분"), (192, "3시간 12분"), (1632, "1일 3시간 12분")]
        {
            assert_eq!(remaining(minutes * MINUTE), expected);
        }
        assert_eq!(remaining(MINUTE + 1), "2분");
        assert_eq!(moment(at(12, 24, 5, 0)), "12월 24일 (목) 05:00");
    }

    #[test]
    fn 숙제마다_남은_시간을_다르게_말한다() {
        let now = at(12, 24, 12, 0);
        let game = Game { name: "게임".into(), ..Game::default() };
        let text = |task: &Task| TaskInfo::new(&game, task, now).remaining_text();
        assert_eq!(text(&task("일일", TaskKind::Daily)), "17시간 0분 남음");
        assert_eq!(text(&done(now, task("일일", TaskKind::Daily))), "17시간 0분 뒤 초기화");
        assert_eq!(text(&task("주간", TaskKind::Weekly)), "3일 남음");
        assert_eq!(text(&done(now, task("주간", TaskKind::Weekly))), "3일 뒤 초기화");
        let day = |d| Some(DateTime::day(2026, 12, d));
        assert_eq!(text(&season("끝", day(1), day(24))), "종료됨");
        assert_eq!(text(&season("예정", day(25), None)), "17시간 0분 뒤 시작");
        assert_eq!(text(&season("끝없음", day(1), None)), "종료일 없음");
        assert_eq!(text(&season("없음", None, None)), "자동 초기화 없음");
        assert_eq!(text(&season("오늘", day(1), day(25))), "오늘까지 · 17시간 0분 남음");
        assert_eq!(text(&done(now, season("오늘", day(1), day(25)))), "17시간 0분 뒤 종료");
        assert_eq!(text(&season("모레", day(1), day(27))), "12/27 05:00 종료");
        assert_eq!(text(&done(now, season("모레", day(1), day(27)))), "2일 뒤 종료");
        assert_eq!(text(&season("한참", day(1), Some(DateTime::day(2027, 1, 7)))), "13일 남음");
        assert_eq!(text(&season("먼 예정", day(28), None)), "3일 뒤 시작");
    }

    #[test]
    fn 하루_넘게_남으면_날수만_적는다() {
        let game = Game { name: "게임".into(), ..Game::default() };
        let weekly = task("주간", TaskKind::Weekly);
        // 월요일 05시에 초기화된다. 분까지는 도움말에 남는다.
        let texts = |now: DateTime| {
            let info = TaskInfo::new(&game, &weekly, now);
            (info.remaining_text(), info.reset_tip())
        };
        let tip = |left: &str| format!("12월 28일 (월) 05:00에 초기화 · {left} 남음");
        assert_eq!(texts(at(12, 26, 5, 1)), ("1일 남음".into(), tip("1일 23시간 59분")));
        assert_eq!(texts(at(12, 27, 5, 0)), ("오늘까지 · 1일 0시간 0분 남음".into(), tip("1일 0시간 0분")));
        assert_eq!(texts(at(12, 27, 5, 1)), ("오늘까지 · 23시간 59분 남음".into(), tip("23시간 59분")));

        // "D-n"이 있는 줄에는 날수를 되풀이하지 않고 끝나는 때를 적는다.
        let ending = |time: &str, now: DateTime| {
            let own = Some(time.to_owned());
            let (start, end) = (Some(DateTime::day(2026, 12, 1)), Some(DateTime::day(2026, 12, 28)));
            let task = Task { reset_time_override: own, ..season("행사", start, end) };
            let info = TaskInfo::new(&game, &task, now);
            (info.days_left().unwrap_or_default(), info.remaining_text())
        };
        let pair = |day: &str, text: &str| (day.to_owned(), text.to_owned());
        assert_eq!(ending("07:00", at(12, 24, 12, 0)), pair("D-3", "12/28 07:00 종료"));
        assert_eq!(ending("07:00", at(12, 25, 6, 0)), pair("D-2", "12/28 07:00 종료"));
        assert_eq!(ending("07:00", at(12, 27, 6, 0)), pair("", "오늘까지 · 1일 1시간 0분 남음"));
        assert_eq!(ending("23:00", at(12, 24, 23, 30)), pair("D-4", "12/28 23:00 종료"));
        assert_eq!(ending("23:00", at(12, 28, 4, 0)), pair("D-1", "12/28 23:00 종료"));
    }

    #[test]
    fn 급한_정도에_따라_색이_달라진다() {
        let now = at(12, 24, 12, 0);
        let game = Game::default();
        let day = |d| Some(DateTime::day(2026, 12, d));
        let color = |task: &Task| TaskInfo::new(&game, task, now).tag_color();
        assert_eq!(color(&season("내일", day(1), day(25))), theme::urgent());
        assert_eq!(color(&season("일주일", day(1), day(30))), theme::soon());
        assert_eq!(color(&season("예정", day(25), day(30))), theme::muted());
        assert_eq!(color(&season("없음", None, None)), theme::kind(TaskKind::Season));
        assert_eq!(color(&done(now, season("내일", day(1), day(25)))), theme::kind(TaskKind::Season));
        assert_eq!(color(&task("주간", TaskKind::Weekly)), theme::accent());
        // 게임과 같은 때에 초기화되는 일일 숙제는 카드에 이미 적혀 있다.
        let daily = task("일일", TaskKind::Daily);
        let info = TaskInfo::new(&game, &daily, now);
        assert!(!info.is_urgent() && !info.shows_tag() && info.due_today);
        let own = Task { reset_time_override: Some("20:00".into()), ..daily.clone() };
        assert!(TaskInfo::new(&game, &own, now).is_urgent());
    }

    #[test]
    fn 개별_시각이_기본과_다른_일일_숙제에만_남은_시간을_적는다() {
        let own = |time: &str| Task { reset_time_override: Some(time.into()), ..task("개별", TaskKind::Daily) };
        let now = at(12, 26, 8, 9);
        // 카드 위쪽에는 가장 가까운 초기화를 적는다.
        for (time, head, shown) in [
            ("09:03", "초기화까지 54분", Some("54분 남음")),
            ("18:00", "초기화까지 3시간 54분", Some("9시간 51분 남음")),
            ("12:03", "초기화까지 3시간 54분", None),
        ] {
            let tasks = vec![task("기본", TaskKind::Daily), own(time)];
            let game = Game { reset_time: "12:03".into(), tasks, ..Game::default() };
            let info = GameInfo::new(&game, 0, now);
            assert_eq!(info.reset_text(), head, "{time}");
            let rows: Vec<_> = info.tasks.iter().map(|t| t.shows_tag().then(|| t.remaining_text())).collect();
            assert_eq!(rows, [None, shown.map(str::to_owned)], "{time}");
            assert_eq!(info.tasks.iter().map(TaskInfo::is_urgent).collect::<Vec<_>>(), [false, shown.is_some()]);
        }
    }

    #[test]
    fn 시작하기_전에_끝나는_일정은_고치라고_알린다() {
        let day = Some(DateTime::day(2026, 12, 26));
        let event = Task { end_time_override: Some("08:00".into()), ..season("행사", day, day) };
        let game = Game { name: "게임".into(), reset_time: "09:00".into(), ..Game::default() };
        let info = TaskInfo::new(&game, &event, at(12, 24, 12, 0));
        assert!(info.is_reversed && info.needs_period() && !info.is_active());
        assert_eq!((info.remaining_text(), info.phase_text()), ("기간 확인".into(), "기간 확인".into()));
        assert_eq!((info.tag_color(), info.phase_color(theme::accent())), (theme::soon(), theme::soon()));
        assert!(info.reset_tip().contains("12월 26일 (토) 09:00 ~ 12월 26일 (토) 08:00\n시작하기 전에"));
        assert!(info.event_tip().contains("시작하기 전에 끝나서"));
        // 지난 것은 끝난 일정과 함께 지울 수 있다.
        let past = TaskInfo::new(&game, &event, at(12, 26, 8, 0));
        assert!(past.is_reversed && !past.needs_period() && past.phase_text() == "종료");
    }

    #[test]
    fn 달력에_적는_말() {
        let now = at(12, 24, 12, 0);
        let game = Game { name: "게임".into(), reset_time: "00:00".into(), ..Game::default() };
        let year = |y, m, d| Some(DateTime::day(y, m, d));
        let item =
            Task { source_url: Some("https://a.b".into()), ..season("행사", year(2026, 12, 17), year(2027, 1, 7)) };
        let info = TaskInfo::new(&game, &item, now);
        assert_eq!(info.period(), "12/17 ~ 27/1/7");
        // 자정에 끝나면 전날까지 칠한다.
        assert_eq!(info.days(), (DateTime::day(2026, 12, 17), DateTime::day(2027, 1, 6)));
        assert_eq!(
            info.event_tip(),
            "게임 · 행사\n12월 17일 (목) 00:00 ~ 1월 7일 (목) 00:00\n13일 12시간 남음\nhttps://a.b"
        );
        let open = season("행사", year(2026, 12, 17), None);
        let open = TaskInfo::new(&game, &open, now);
        assert_eq!((open.period(), open.phase_text()), ("12/17 ~".into(), "진행 중".into()));
        assert_eq!(open.days().1, DateTime::MAX.date());
        let short = Task {
            end_time_override: Some("22:00".into()),
            ..season("행사", year(2026, 12, 24), year(2026, 12, 24))
        };
        let short = TaskInfo::new(&game, &short, now);
        assert_eq!((short.period(), short.phase_text()), ("12/24".into(), "10시간 남음".into()));
        assert_eq!(short.days(), (DateTime::day(2026, 12, 24), DateTime::day(2026, 12, 24)));
        let none = season("행사", None, None);
        let none = TaskInfo::new(&game, &none, now);
        assert_eq!(
            (none.period(), none.phase_text(), none.event_tip()),
            ("기간 없음".into(), "".into(), "게임 · 행사\n기간 없음".into())
        );
    }

    #[test]
    fn 격주_숙제의_구역에는_격주를_적는다() {
        let mut game = Game { tasks: vec![task("둘", TaskKind::Biweekly)], ..Game::default() };
        let title = |g: &Game| GameInfo::new(g, 0, at(12, 24, 12, 0)).periodic_title();
        assert_eq!(title(&game), "격주 숙제");
        game.tasks.push(task("셋", TaskKind::Weekly));
        assert_eq!(title(&game), "주간 · 격주 숙제");
        game.tasks.push(task("넷", TaskKind::Monthly));
        assert_eq!(title(&game), "주간 · 격주 · 월간 숙제");
    }

    #[test]
    fn 게임의_진행은_오늘까지_할_중요_숙제로_센다() {
        let now = at(12, 24, 12, 0);
        let optional = Task { is_optional: true, ..task("부가", TaskKind::Daily) };
        let tasks = vec![
            done(now, task("하나", TaskKind::Daily)),
            task("둘", TaskKind::Daily),
            task("주간", TaskKind::Weekly),
            task("월간", TaskKind::Monthly),
            optional,
            season("곧", Some(DateTime::day(2026, 12, 1)), Some(DateTime::day(2026, 12, 28))),
            season("예정", Some(DateTime::day(2026, 12, 28)), None),
        ];
        let game = Game { name: "게임".into(), tasks, ..Game::default() };
        let info = GameInfo::new(&game, 0, now);
        assert_eq!((info.important, info.done, info.today, info.today_done, info.remaining()), (5, 1, 2, 1, 1));
        assert_eq!(info.deadline, Some(at(12, 25, 5, 0)));
        assert_eq!((info.progress_text(), info.progress()), ("오늘 1/2".into(), 0.5));
        assert_eq!((info.periodic_title(), info.ending_soon()), ("주간 · 월간 숙제", 1));
        assert_eq!(info.reset_text(), "초기화까지 17시간 0분");
        assert_eq!(
            info.tip(),
            "게임 · 오늘까지 1개 남음 · 17시간 0분 뒤 초기화\n오늘까지는 아닌 숙제 3개 남음\n\n곧 종료되는 시즌 숙제\nD-3 곧"
        );
        assert!(!info.is_urgent() && GameInfo::new(&game, 0, at(12, 25, 2, 1)).is_urgent());

        let today = Today::of(&[info]);
        assert_eq!((today.summary(), today.remaining(), today.finished), ("오늘 1/2".into(), 1, false));
        let empty = Game { name: " ".into(), ..Game::default() };
        let empty = GameInfo::new(&empty, 0, now);
        assert_eq!((empty.progress_text(), empty.progress(), empty.monogram()), ("오늘 없음".into(), 0.0, "?".into()));
        assert_eq!(monogram(" abc"), "A");
    }

    #[test]
    fn 쉬는_게임은_빼고_알림을_끈_게임은_재촉하지_않는다() {
        let now = at(12, 25, 4, 0);
        let own = Task { reset_time_override: Some("06:00".into()), ..task("둘", TaskKind::Daily) };
        let loud = Game { name: "게임".into(), tasks: vec![task("하나", TaskKind::Daily), own], ..Game::default() };
        let games =
            [Game { paused: true, ..loud.clone() }, Game { muted: true, name: "조용".into(), ..loud.clone() }, loud];
        let infos = GameInfo::all(&games, now);
        assert_eq!(infos.iter().map(|g| (g.index, g.remaining())).collect::<Vec<_>>(), [(1, 2), (2, 2)]);
        assert_eq!(infos.iter().map(GameInfo::is_urgent).collect::<Vec<_>>(), [false, true]);
        assert_eq!(infos.iter().map(|g| g.tasks[1].is_urgent()).collect::<Vec<_>>(), [false, true]);
        assert!(infos[0].tip().ends_with("\n알림을 꺼 둔 게임") && !infos[1].tip().contains("알림"));
        assert!(Today::of(&infos).urgent && !Today::of(&infos[..1]).urgent);
    }
}
