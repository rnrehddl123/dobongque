use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Help {
    usage: &'static str,
    data: &'static str,
    output: &'static str,
    ids: &'static str,
    values: &'static str,
    game_options: &'static str,
    task_options: &'static str,
    events: &'static str,
    api: &'static str,
    commands: &'static [&'static str],
}

pub const HELP: Help = Help {
    usage: "dq [--data 경로] [--dry-run] 명령 [옵션]  |  dq --help",
    data: r"기본 경로는 %APPDATA%\DobongQue\data.json입니다. --dry-run은 저장 없이 결과를 보여 줍니다.",
    output: "성공 시 stdout의 {result,dryRun,saved}, 오류 시 stderr의 {error}와 종료 코드 1. PowerShell에서는 \
             ConvertFrom-Json으로 읽으세요.",
    ids: "show 또는 status에서 받은 게임·숙제 id를 사용하세요. --preset은 presets의 id입니다.",
    values: "시각은 한국 현지 HH:mm, 기준일은 yyyy-MM-dd, 참·거짓은 true|false, 순서는 0부터입니다. none은 지정 해제입니다.",
    game_options: "--name 이름 --reset 시각 --weekday Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday \
                   --monthly 시각|none --anchor 기준일|none --collapsed true|false --preset 프리셋ID|none \
                   --paused true|false (보관: 화면·집계·알림에서 빼고 기록은 둠) \
                   --paused-until yyyy-MM-dd|none (그날 0시까지만 보관하고 저절로 꺼냄. 날짜를 주면 --paused true와 같고 오늘보다 \
                   뒤여야 함. none은 직접 꺼낼 때까지) --muted true|false (알림과 긴급 표시만 끔) \
                   --icon 그림파일|none (24KB, 512×512픽셀 이하의 PNG나 JPEG)",
    task_options: "--name 이름 --kind Daily|Weekly|Monthly|Biweekly|Season --optional true|false --target 양의정수 \
                   --reset 시각|none --anchor 기준일|none --start 시작일|none --end 종료일|none --end-time 종료시각|none \
                   --weekday Monday~Sunday|none (주간 숙제만 다른 요일에 초기화) \
                   --day 1~31|none (월간 숙제만 1일이 아닌 날에 초기화. 그 날짜가 없는 달은 말일) \
                   --cutoff 분|none (초기화 1~720분 전에 입장이 막히는 숙제. 시즌에는 쓰지 않음) \
                   --key 일정키|none \
                   --url 출처주소|none --video 영상링크|none --note 노트|none",
    events: "시즌 숙제에 --start, --end를 주면 이벤트 달력에 표시됩니다. 시작일과 종료일의 초기화 시각(--reset 우선, 없으면 \
             게임 기본 시각)에 시작하고 끝납니다. 끝나는 시각이 다르면 --end-time을 주고, 시작일과 종료일이 같은 하루짜리는 \
             시작보다 늦은 --end-time이 꼭 있어야 합니다. 게임 기본 시각을 바꿔 하루짜리 일정이 시작하기 전에 끝나게 되는 것도 거부합니다. 시작 시각 전의 체크는 새 시즌에 반영하지 않습니다. 조사하거나 자동으로 모은 일정은 \
             고정 키로 event-put 또는 events-import를 쓰면 다시 넣어도 중복되지 않습니다.",
    api: "서버가 있으면 api 명령으로 모든 기기의 숙제와 모두가 함께 쓰는 템플릿을 바로 고칩니다. 위젯의 로그인을 쓰므로 토큰이 \
          필요 없습니다. 먼저 'dq api --path /api'로 주소와 본문의 보기를 읽으세요. 본문은 UTF-8 JSON 파일로 줍니다.",
    commands: &[
        "show  전체 설정·게임·숙제와 마지막 저장 횟수",
        "status [--game ID] [--undone]  현재 횟수·중요/부가 진행률·다음 초기화·긴급 여부·시즌 기간. 보관한 게임은 --game으로 고를 때만",
        "events [--game ID] [--month yyyy-MM]  시즌 숙제의 기간·상태(Active|Upcoming|Ended)·키·출처. 달을 주면 그 달에 걸친 것만. reversed가 true면 시작하기 전에 끝나므로 기간을 고쳐야 함",
        "events-export --ics 경로 [--game ID] [--undone]  진행 중이거나 예정인 일정을 달력 앱이 읽는 iCalendar 파일로 씀. 숙제 파일에는 쓸 수 없고, 시작하기 전에 끝나서 뺀 일정은 skipped로 보고",
        "event-put --game ID|--preset 프리셋ID --key 일정키 [--name 이름] [--start 시작일|none] [--end 종료일|none] \
         [--reset 시각|none] [--end-time 종료시각|none] [--url 주소|none] [--video 영상링크|none] [--note 노트|none] [--optional true|false] [--target 양의정수]  키가 있으면 지정한 항목만 수정, \
         없으면 시즌 숙제 추가(--name 필요)",
        "events-read --ics 경로 --game ID|--preset 프리셋ID [--category '분류,분류']  다른 달력의 iCalendar 파일에서 아직 끝나지 않은 \
         일정을 골라 보여 줌. 저장하지 않음. 분류를 적으면 모두 붙은 것만, 고를 이름은 categories에. 읽지 못한 것은 까닭과 함께 \
         skipped로. events를 공지와 견준 뒤 {\"events\":[…]}로 묶어 events-import에 넣음",
        "events-import --file 경로  UTF-8 JSON {\"events\":[{\"preset\"|\"game\",\"key\",\"name\",\"start\",\"end\",\
         \"startTime\",\"endTime\",\"url\",\"video\",\"note\",\"optional\",\"target\"}]}을 한꺼번에 반영. 적지 않은 항목은 그대로 둠. 없는 게임은 skipped로 보고",
        "tasks-import --file 경로  UTF-8 JSON {\"tasks\":[{\"preset\"|\"game\",\"name\",\"kind\",\"optional\",\"target\",\"time\",\
         \"weekday\",\"day\",\"cutoff\",\"anchor\",\"url\",\"video\",\"note\"}]}을 한꺼번에 반영. 게임에 같은 이름의 숙제가 있으면 적은 항목만 \
         고치고 없으면 추가(kind 필요). null은 지정 해제. 하나라도 잘못되면 아무것도 저장하지 않음",
        "presets  템플릿(프리셋) 목록과 숙제. 서버에서 마지막으로 받은 것",
        "preset-add --preset 프리셋ID  숙제까지 복사",
        "upgrade [--game ID]  기존 이름 또는 새 이름이 일치하는 목표 1 숙제에 횟수 적용",
        "game-add --name 이름 [게임 옵션]  빈 게임 추가 (기본 05:00, 월요일, --preset은 연결만 함)",
        "game-edit --game ID 게임옵션... [--launch 실행파일|none]  지정한 항목만 변경. --launch는 위젯의 실행 버튼이 열 파일로, \
         이 PC에 있는 .exe나 .lnk의 전체 경로만 받고 서버에 보내지 않음",
        "game-move --game ID --index 순서",
        "game-remove --game ID  숙제까지 삭제",
        "task-add --game ID --name 이름 [숙제 옵션]  기본은 일일·중요·1회",
        "task-edit --task ID 숙제옵션... [--launch 실행파일|none]  목표 변경 시 이번 주기의 횟수 유지, 새 목표 초과분 제외. 요일이나 날짜를 함께 바꾸면 새 주기로 셈. \
         --launch는 위젯의 숙제 줄에 생기는 실행 버튼이 열 매크로로, 종료 코드 0으로 끝나면 위젯이 1회 완료로 적음. 이 PC에 있는 .exe나 .lnk의 \
         전체 경로만 받고 서버에 보내지 않음",
        "task-move --task ID --index 순서  중요 또는 부가 목록 안에서 이동",
        "task-remove --task ID",
        "count --task ID --value 횟수  0부터 목표까지, 0은 해제",
        "mark --task ID --done true|false  완료 또는 해제",
        "mark --game ID --done true|false [--important-only]  기본은 부가 포함",
        "codes [--game ID] [--unused]  지금 쓸 수 있는 리딤코드. 서버에서 마지막으로 받은 것. verified가 false면 되는지 확인되지 않음",
        "code-use --game ID --code 코드 [--used true|false]  썼다고 적거나 되돌림. 게임에 넣어 주지는 않음",
        "stamina --game ID [--count 지금값] [--max 최대] [--seconds 1이 차는 초] | [--clear]  옵션 없이 조회. 적지 않은 값은 \
         지금 것이나 그 게임에서 알려진 것. --goal 값을 함께 주면 그만큼 차는 때를 goalAt으로 보여 줌",
        "settings [--left 숫자|none] [--top 숫자|none] [--topmost true|false] [--hide-done true|false] \
         [--hide-optional true|false] [--compact true|false] [--reminder 분] [--stamina-alert 분] [--code-alerts true|false] \
         [--hotkey true|false] [--opacity 60~100] [--theme Dark|Light] [--language Korean|English|none]  이 PC의 위젯 설정. 옵션 없이 조회, 알림 0분은 끄기, \
         --stamina-alert는 행동력이 가득 차기 몇 분 전에 미리 알릴지, \
         --language none은 Windows의 표시 언어를 따름, 단축키는 Alt+Shift+H",
        "api --path /api/... [--method GET|POST|PATCH|DELETE] [--file 본문.json]  서버 API 호출. --dry-run은 GET이 아니면 \
         보내지 않고 보여 줌. 알림을 받는 곳의 주소와 토큰, 비밀번호는 가림",
    ],
};
