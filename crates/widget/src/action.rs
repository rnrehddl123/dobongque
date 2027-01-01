//! 화면에서 할 수 있는 일. 화면은 자리마다 하나씩 붙이고, 누르면 `screen`이 실행한다.
//!
//! 누르는 사이에 동기화로 목록이 바뀔 수 있으므로 게임과 숙제는 순서가 아니라 ID로 가리킨다.

use dobongque_core::{DateTime, TaskKind};

pub type Id = String;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    // 제목 줄
    /// 누른 채 끌면 위젯이 따라온다.
    MoveWindow,
    HideWindow,
    OpenServer,
    ToggleCalendar,
    ToggleHideDone,
    ToggleTopmost,
    ToggleEditing,
    ToggleCompact,

    // 게임
    ShowToday,
    ShowGame(Id),
    /// 이전(-1) 또는 다음(1) 게임. 달력에서는 달.
    Turn(i32),
    /// 제목 옆 ⋯ 버튼
    OpenGameMenu(Id),
    AddGame,
    /// 템플릿에 있는데 이 게임에는 없는 숙제를 고른다.
    AddFromPreset(Id),
    /// "템플릿에 새 숙제 n개" 알림을 치운다.
    DismissFresh(Id),
    /// 리딤코드 창. 게임을 주지 않으면 모든 게임의 것을 보인다.
    OpenCodes(Option<Id>),
    /// 행동력을 적는 창
    OpenStamina(Id),
    EditGame(Id),
    DeleteGame(Id),
    CompleteGame(Id),
    ClearGame(Id),
    /// 잠시 쉬는 게임을 보관하거나 꺼낸다.
    PauseGame(Id),
    ResumeGame(Id),
    /// 보관한 게임의 목록
    OpenPaused,
    /// 게임 하나의 알림과 급한 표시를 끄거나 켠다.
    ToggleMute(Id),
    /// 이 PC에 정해 둔 실행 파일을 연다.
    LaunchGame(Id),
    /// 매크로가 있는 숙제 중 남은 것을 차례로 돌린다.
    RunGame(Id),
    TogglePeriodic(Id),
    ToggleOptionalList,
    ToggleEndedList,
    /// 끝난 일정을 모두 지운다. 게임을 주지 않으면 모든 게임에서.
    RemoveEnded(Option<Id>),

    // 숙제
    /// 줄을 눌렀을 때: 한 번짜리는 체크를 바꾸고 횟수 숙제는 하나 올린다.
    Check(Id),
    ToggleAll(Id),
    Step(Id, i32),
    TypeCount(Id),
    DragTask(Id),
    NewTask(Id),
    EditTask(Id),
    ToggleImportance(Id),
    DeleteTask(Id),
    /// 공지 주소를 연다.
    OpenUrl(Id),
    /// 영상 링크를 연다.
    OpenVideo(Id),
    /// 노트 아이콘: 링크가 하나면 열고, 여럿이면 고르는 메뉴를, 없으면 수정 창을 연다.
    OpenNote(Id),
    /// 이 PC에 정해 둔 매크로를 돌린다. 다른 것이 돌고 있으면 차례를 기다린다. 성공으로 끝나면 완료로 적는다.
    RunTask(Id),
    /// 이 숙제의 매크로만 멈추거나 차례에서 뺀다.
    StopTask(Id),
    /// 노트에 적은 웹 주소 하나
    OpenLink(String),

    // 편집 중의 숙제 추가 줄
    TypeName,
    SetNewKind(TaskKind),
    ToggleNewOptional,
    StepNewTarget(i32),
    TypeNewTarget,
    AddTyped,

    // 달력
    /// 아이콘 줄의 게임: 그 게임의 일정만 보거나, 다시 누르면 모두 본다.
    FilterCalendar(Id),
    /// 모든 게임의 일정을 다시 본다.
    ShowAllEvents,
    ThisMonth,
    PickDay(DateTime),
    NewEvent,

    // 트레이 메뉴
    ToggleWindow,
    SetAutostart(bool),
    /// 초기화 몇 분 전에 알릴지. 0이면 알리지 않는다.
    SetReminder(i32),
    /// 행동력이 가득 차기 몇 분 전에 미리 알릴지. 0이면 가득 찼을 때만 알린다.
    SetStaminaAlert(i32),
    ToggleCodeAlerts,
    ToggleHotkey,
    /// 위젯의 불투명도(%)
    SetOpacity(u8),
    /// 어두운 테마와 밝은 테마를 바꾼다.
    ToggleTheme,
    SetLanguage(dobongque_core::Language),
    /// 서버에 있는 새 위젯으로 바꾼다.
    Update,
    Quit,

    /// 돌고 있는 매크로의 게임을 펼친다.
    ShowMacro,
    /// 돌고 있는 매크로를 멈추고 기다리는 것도 모두 뺀다.
    StopMacros,
    /// 매크로의 로그나 로그 폴더
    OpenLog(String),

    Undo,
    HideToast,
    /// 스크롤 막대
    Scroll,

    /// 창(대화 상자)의 조작
    Form(FormAction),
}

#[derive(Clone, Debug, PartialEq)]
pub enum FormAction {
    Type(Field),
    Game(Id),
    Kind(TaskKind),
    StepTarget(i32),
    /// 시작일(없으면 오늘)부터 이만큼 뒤로 종료일을 정한다.
    EndAfterWeeks(i64),
    /// 행동력의 지금 값에서 쓴 만큼 뺀다.
    Spend(i32),
    /// 행동력의 지금 값을 0으로, 또는 최대로 한다.
    SpendAll,
    FillUp,
    ToggleOptional,
    OpenUrl,
    OpenVideo,
    /// 노트에 적은 첫 링크
    OpenNote,
    Weekday(dobongque_core::Weekday),
    /// 게임을 쉬게 하거나 꺼낸다. 저장해야 바뀐다.
    TogglePause,
    /// 숙제만의 주간 초기화 요일. 없으면 게임 설정을 따른다.
    TaskWeekday(Option<dobongque_core::Weekday>),
    /// 게임 아이콘으로 쓸 그림 파일을 고른다.
    PickIcon,
    ClearIcon,
    /// 이 PC에서 게임을 실행하거나 숙제를 대신 할 파일을 고른다.
    PickLaunch,
    ClearLaunch,
    TogglePreset(usize),
    /// 게임 하나의 숙제 목록을 펼치거나 접는다.
    OpenPreset(usize),
    /// 게임과 숙제의 순서
    TogglePresetTask(usize, usize),
    TogglePresets,
    CustomGame,
    /// 그 게임의 코드를 복사한다. 이어서 한 번 더 누르면 썼다고 적는다.
    CopyCode(Id, String),
    /// 그 게임의 리딤코드를 썼다고 적거나 되돌린다.
    ToggleCode(Id, String),
    /// 그 게임의 코드를 복사하고 코드를 넣는 웹 페이지를 연다.
    OpenCode(Id, String),
    Delete,
    Disconnect,
    Cancel,
    Submit,
}

/// 글자를 적는 칸.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Target,
    Start,
    End,
    /// 격주 초기화의 기준일. 게임에도 숙제에도 있다.
    Anchor,
    /// 월간 숙제를 초기화하는 날짜(1~31)
    Day,
    Time,
    /// 시즌이 끝나는 시각. 비워 두면 `Time`을 따른다.
    EndTime,
    /// 입장이 초기화 몇 분 전에 마감되는지
    Cutoff,
    /// 게임의 월간 초기화 시각
    Monthly,
    /// 쉬는 게임이 저절로 돌아오는 날
    Return,
    Url,
    Video,
    /// 여러 줄을 적는 칸
    Note,
    Server,
    User,
    Password,
    /// 행동력의 지금 값, 최대, 1이 차는 시간
    Count,
    Max,
    Pace,
    /// 언제 차는지 볼 행동력. 저장하지 않는다.
    Goal,
}

impl Action {
    /// 누르고 있으면 계속 되풀이되는지.
    pub fn repeats(&self) -> bool {
        matches!(self, Self::Step(..) | Self::StepNewTarget(_) | Self::Form(FormAction::StepTarget(_)))
    }

    /// 글자를 적는 자리인지.
    pub fn types(&self) -> bool {
        matches!(self, Self::TypeCount(_) | Self::TypeName | Self::TypeNewTarget | Self::Form(FormAction::Type(_)))
    }
}

/// 오른쪽 클릭이나 ⋯ 버튼으로 여는 메뉴.
#[derive(Clone, Debug, PartialEq)]
pub enum Menu {
    Game(Id),
    /// 보관한 게임을 꺼내는 목록
    Paused,
    Task(Id),
    /// 트레이 아이콘의 메뉴. 자동 실행은 켜고 끌 수 있을 때만 넣는다.
    Tray {
        visible: bool,
        autostart: Option<bool>,
    },
}
