# 명령줄 도구 dq.exe

위젯과 같은 숙제 파일을 명령으로 읽고 고친다. 서버에 연결된 위젯이 켜져 있으면 고친 것이 다음 동기화에서 서버에도 전달된다. 서버의 것을 바로 고치려면 `api` 명령으로 [HTTP API](API.md)를 부른다.

## 실행과 결과

명령 형식은 `dq.exe [--data 경로] [--dry-run] 명령 [옵션]`이다. 모든 명령과 옵션은 `dq.exe --help`로도 볼 수 있다.

- `--data`를 적지 않으면 위젯이 쓰는 `%APPDATA%\DobongQue\data.json`을 읽고 고친다. `--dry-run`은 저장하지 않고 결과만 보여 준다.
- 성공 시 종료 코드 0과 stdout의 JSON 한 개를 돌려준다. 실패 시 종료 코드 1과 stderr의 `{"error":"한국어 오류 설명"}`을 돌려준다.
- 파이프에서는 한글이 `\uXXXX` 형태로 이스케이프될 수 있다. `ConvertFrom-Json`으로 읽으면 원문이 복원된다. PowerShell 5.1과 7 모두 같은 방법으로 쓴다.

```json
{"result":{"changed":10},"dryRun":false,"saved":true}
```

`result`는 [명령별 결과](#명령과-결과)다. `saved`는 실제로 숙제 파일을 썼는지를 나타낸다. 조회와 미리보기, 바뀐 것이 없는 `upgrade`, `event-put`, `events-import`, `code-use`와 게임 일괄 체크는 `false`다.

## 예제

위에서부터 차례로 실행할 수 있다. 이 PC의 숙제를 건드리지 않게 먼저 임시 경로를 정하고 다음 함수를 정의한다. 모든 명령은 `crates\cli\tests\CliChecks.ps1`에서 시험한다.

```powershell
$Exe = (Resolve-Path .\dq.exe).Path      # 직접 빌드했으면 .\target\release\dq.exe
$file = Join-Path ([IO.Path]::GetTempPath()) ("숙제 확인 " + [guid]::NewGuid() + ".json")
$calendar = "$file.ics"
$list = "$file.events"
$program = "$env:WINDIR\notepad.exe"     # 실제로는 게임의 .exe나 .lnk
function Invoke-Homework {
    $raw = & $Exe --data $file @args
    if ($LASTEXITCODE -ne 0) { throw "명령 실패 — $args" }
    return ($raw | ConvertFrom-Json)
}
```

### 조회와 추가

순서대로 실행하면 이후 예제에서 쓸 ID가 변수에 들어간다. `--name` 값에 공백이 있으면 따옴표로 묶는다.

```powershell
Invoke-Homework --help
Invoke-Homework presets
Invoke-Homework game-add --name '별빛 여행' --dry-run
$game = (Invoke-Homework game-add --name '별빛 여행' --reset 05:00 --weekday Friday --monthly 12:00 --anchor 2026-12-11).result
$g = $game.id
$f = (Invoke-Homework preset-add --preset puzzle).result.id
$galaxy = (Invoke-Homework preset-add --preset galaxy).result.id
Invoke-Homework game-edit --game $f --reset 01:30
Invoke-Homework game-move --game $galaxy --index 0
$t = (Invoke-Homework task-add --game $g --name '주간 도전' --kind Weekly --target 3).result.id
$u = (Invoke-Homework task-add --game $g --name '산책' --kind Daily --target 2 --optional true).result.id
Invoke-Homework show
```

### 수정과 진행 상황

```powershell
Invoke-Homework task-edit --task $t --name '격주 보스 공략' --kind Biweekly --optional true --reset 06:20 --anchor 2026-12-18
Invoke-Homework task-move --task $t --index 0
Invoke-Homework count --task $t --value 2
Invoke-Homework mark --task $u --done true
Invoke-Homework mark --game $galaxy --done true
Invoke-Homework status --game $g --undone
Invoke-Homework settings --hide-optional true --reminder 15 --left -3.5 --top 20 --compact true --topmost true --hide-done true
Invoke-Homework settings --hotkey false --opacity 80 --theme light
Invoke-Homework settings --language english
Invoke-Homework settings --stamina-alert 0   # 행동력이 가득 차기 전의 알림을 끈다. 가득 찬 때는 그대로 알린다
Invoke-Homework game-edit --game $g --launch $program   # 이 PC에 있는 .exe나 .lnk의 전체 경로
Invoke-Homework game-edit --game $g --launch none
Invoke-Homework task-edit --task $t --launch $program   # 위젯의 숙제 줄에서 실행할 매크로
Invoke-Homework task-edit --task $t --launch none
Invoke-Homework settings
Invoke-Homework task-edit --task $t --reset none --anchor none --target 4
Invoke-Homework game-edit --game $g --monthly none --anchor none --collapsed true
Invoke-Homework mark --game $galaxy --done false --important-only
```

### 이벤트 달력

기간이 있는 시즌 숙제가 위젯과 웹의 달력에 막대로 표시된다. 파일이나 스크립트로 넣는 일정에는 고정 `--key`를 준다. 같은 키로 다시 넣으면 지정한 항목만 고치고 중복을 만들지 않는다.

```powershell
$event = Invoke-Homework event-put --preset galaxy --key ev-winter --name '겨울 이벤트' --start 2026-12-17 --end 2027-01-07 --url https://example.com/notice
Invoke-Homework event-put --preset galaxy --key ev-winter --end-time 23:59   # 끝나는 시각만 다를 때
Invoke-Homework event-put --preset galaxy --key ev-day --name '방송 보상' --start 2027-01-02 --end 2027-01-02 --reset 18:00 --end-time 22:00
Invoke-Homework events --month 2027-01
Invoke-Homework events-export --ics $calendar --game $galaxy   # 달력 앱이 읽는 파일. --undone이면 안 끝낸 것만
```

다른 달력의 `.ics` 파일에서 일정을 골라 넣을 수도 있다. 여기서는 방금 만든 파일을 읽어 다른 게임에 넣는다. 분류가 붙은 달력이면 `--category 'Galaxy,Event'`처럼 적어 고른다. 이름과 기간을 공지와 견주는 순서와 빠지는 일정은 [리딤코드와 일정 모으기](SOURCES.md#일정)에 있다.

```powershell
$found = (Invoke-Homework events-read --ics $calendar --game $g).result   # 후보를 볼 뿐 저장하지 않는다
ConvertTo-Json -Depth 5 @{ events = @($found.events) } | Set-Content -Encoding utf8 -LiteralPath $list
Invoke-Homework events-import --file $list --dry-run
Invoke-Homework events-import --file $list
```

`events-import`의 파일은 다음과 같은 UTF-8 JSON이다. `events-read`의 `events`도 같은 모양이라 그대로 묶어 넣는다.

```json
{"events":[
  {"preset":"galaxy","key":"ev-winter","name":"겨울 이벤트","start":"2026-12-17","end":"2027-01-07","time":"04:00","url":"https://example.com/notice"},
  {"preset":"galaxy","key":"ev-day","name":"방송 보상","start":"2027-01-02","end":"2027-01-02","startTime":"18:00","endTime":"22:00"}
]}
```

- 게임은 `preset`에 프리셋 ID로 적거나, `preset` 대신 `game`에 게임 ID로 적는다. 목록에 없는 게임은 `skipped`로 보고한다.
- 시작하고 끝나는 시각이 다르면 `time` 대신 `startTime`과 `endTime`을 적는다. `time`은 `startTime`의 다른 이름이고 `endTime`이 없으면 끝나는 시각도 같다.
- `optional`, `target`도 받는다. 이미 있는 키면 적지 않은 항목은 그대로 둔다.
- 한 번에 500개까지다. 잘못된 항목이 하나라도 있으면 전체를 저장하지 않는다.

### 리딤코드와 행동력

코드는 서버의 관리자가 적거나 서버가 [모으면](SOURCES.md#리딤코드) 템플릿과 함께 온다. `dq.exe`는 마지막으로 받은 것을 보여 주므로 서버에 연결된 적이 없으면 비어 있다. 코드를 게임에 넣어 주지는 않는다.

```powershell
Invoke-Homework codes --game $galaxy --unused
Invoke-Homework code-use --game $galaxy --code GIFT2026
Invoke-Homework stamina --game $galaxy --count 100 --max 130
Invoke-Homework stamina --game $galaxy --goal 120   # 120까지 차는 때(goalAt)도 함께
Invoke-Homework stamina --game $galaxy --clear
```

### 잠시 쉬기와 게임별 알림

```powershell
Invoke-Homework game-edit --game $galaxy --paused true    # 보관: 숙제와 기록은 두고 화면, 집계, 알림에서 뺀다
Invoke-Homework game-edit --game $galaxy --paused false --muted true   # 꺼내되 알림과 긴급 표시는 끈다
```

### 예전 숙제 옮기기와 삭제

`upgrade`는 예전에 `주간 보스 3회`처럼 1회짜리로 적어 둔 숙제를 목표가 3인 `주간 보스`로 바꾼다. 연결된 모든 게임을 검사하고, `--game`으로 한 게임만 지정할 수 있다. 바꾼 수를 `{"changed":1}`처럼 돌려주며 다시 실행하면 0이다. 새 프리셋으로 만든 게임은 이미 최신 상태다.

```powershell
Invoke-Homework upgrade
Invoke-Homework game-remove --game $g --dry-run
Invoke-Homework task-remove --task $u
Invoke-Homework game-remove --game $g
Remove-Item -LiteralPath $file, $calendar, $list   # 예제에서 만든 임시 파일
```

## 명령과 결과

`[]`는 배열, `?`는 값이 없으면 `null`이거나 아예 빠지는 항목을 뜻한다. 단건 추가·수정 명령은 변경 후의 [객체](#객체)를 반환한다.

### 조회와 설정

| 명령 | 결과와 동작 |
|---|---|
| `--help` | `{usage,data,output,ids,values,gameOptions,taskOptions,events,api,commands[]}` |
| `show` | `{games: Game[],left?,top?,topmost,hideDone,hideOptional,reminderMinutes,staminaMinutes,compact,codeAlerts,hotkey,opacity,theme,language?}`. 저장된 원본 횟수 포함 |
| `status [--game ID] [--undone]` | `[{id,name,paused,muted,done,remaining,optionalDone,optionalRemaining,deadline?,urgent,tasks: Progress[]}]`. 필터는 숙제 목록에만 적용. 보관한 게임은 `--game`으로 고를 때만 나온다 |
| `presets` | `[{id,name,resetTime,weeklyResetDay,tasks,events?,note?,monthlyResetTime?,biweeklyAnchor?,codes?}]`. 마지막으로 서버에서 받은 템플릿이다. 각 숙제에는 ID, 이름, 주기, 부가 여부, 목표, 시각과 기준일 설정이 들어 있고, 이름을 바꿨으면 `formerNames`, 나중에 더했으면 `addedAt`도 있다 |
| `settings` | `{left?,top?,topmost,hideDone,hideOptional,reminderMinutes,staminaMinutes,compact,codeAlerts,hotkey,opacity,theme,language?}`. 인수 없이 조회, [옵션](#설정)을 주면 수정 |

### 게임

| 명령 | 결과와 동작 |
|---|---|
| `preset-add --preset ID` | `Game`. 프리셋의 숙제까지 복사하며 이미 연결된 프리셋은 거부 |
| `game-add --name 이름`, `game-edit --game ID` | `Game`. 직접 추가 시 빈 숙제 목록. [옵션](#게임-옵션) |
| `game-move --game ID --index 순서` | `{id,index}`. 전체 게임 순서 |
| `game-remove --game ID` | `{id}`. 게임과 그 숙제를 모두 삭제 |
| `upgrade [--game ID]` | `{changed}`. 횟수 숙제로 바뀐 항목 수 |

### 숙제와 완료

| 명령 | 결과와 동작 |
|---|---|
| `task-add --game ID --name 이름`, `task-edit --task ID` | `Task`. 부가 여부 변경 시 새 목록의 끝으로 이동. [옵션](#숙제와-일정-옵션) |
| `task-move --task ID --index 순서` | `{id,index}`. 중요 또는 부가 목록 안에서의 순서 |
| `task-remove --task ID` | `{id}` |
| `count --task ID --value 횟수` | `Task`. 현재 횟수를 절대값으로 지정. 0은 해제 |
| `mark --task ID --done true/false` | `Task`. 목표까지 채우거나 0으로 해제 |
| `mark --game ID --done true/false [--important-only]` | `{changed}`. 기본은 부가 포함, 변경한 숙제 수 반환 |

### 일정

| 명령 | 결과와 동작 |
|---|---|
| `events [--game ID] [--month yyyy-MM]` | `[{gameId,gameName,presetId?,id,name,isOptional,phase,startDate?,endDate?,startsAt?,endsAt?,reversed,count,target,done,sourceKey?,sourceUrl?,video?,note?}]`. `phase`는 `Active`, `Upcoming`, `Ended`. `reversed`는 기간을 고쳐야 하는 [뒤집힌 일정](DESIGN.md#초기화와-긴급-표시)이다. 달을 주면 그 달에 걸친 일정만 |
| `event-put --game ID\|--preset ID --key 키` | `{created,changed,task}`. 새 키면 시즌 숙제를 추가하며 `--name`이 필요하다. [옵션](#숙제와-일정-옵션) |
| `events-read --ics 경로 --game ID\|--preset ID [--category '분류,분류']` | `{events: [{game 또는 preset,key,name,start,startTime,end?,endTime?,url?}],ended,skipped: [{name,reason}],categories[]}`. 다른 달력의 iCalendar 파일에서 아직 끝나지 않은 일정을 고른다. 파일에 적힌 것만 읽고 아무것도 저장하지 않는다. `ended`는 이미 끝나서 뺀 수다 |
| `events-import --file 경로` | `{created,updated,unchanged,items: [{key,gameId,id,result}],skipped: [{key,reason}]}`. `result`는 `created`, `updated`, `unchanged` 가운데 하나다. `video`, `note`도 받으며 `null`이면 지운다 |
| `tasks-import --file 경로` | `{created,updated,unchanged,items[],skipped[]}`. 기간이 없는 반복 숙제를 이름 기준으로 한꺼번에 넣거나 고친다. `weekday`, `day`, `cutoff`, `note`, `video` 등을 받으며 하나라도 잘못되면 전체를 저장하지 않는다 |
| `events-export --ics 경로 [--game ID] [--undone]` | `{file,events,skipped[]}`. 진행 중이거나 예정인 일정을 iCalendar 파일로 쓴다. 숙제 파일은 바꾸지 않으므로 `saved`는 `false`다. `skipped`는 시작하기 전에 끝나서 뺀 일정으로 `events`와 같은 모양이다 |

`events-export`는 다 쓴 뒤에 바꾸므로 실패하면 전의 달력이 남는다. **숙제 파일과 같은 파일이면** 상대 경로, 대소문자, 하드 링크로 적어도, `--dry-run`이어도 거부한다(`Store::check_export`).

### 코드, 행동력, 서버

| 명령 | 결과와 동작 |
|---|---|
| `codes [--game ID] [--unused]` | `[{gameId,gameName,used,code,rewards,verified,addedAt?,expiresAt?,url?,source?}]`. 지금 쓸 수 있는 리딤코드. `verified`가 `false`면 되는지 확인되지 않은 것이다. `source`는 서버가 모아 온 사이트의 이름이고 관리자가 적은 코드에는 없다 |
| `code-use --game ID --code 코드 [--used true/false]` | `{game,code,used,changed}`. 썼다고 적거나 되돌린다 |
| `stamina --game ID [--count 값] [--max 값] [--seconds 초] [--goal 값]`, `stamina --game ID --clear` | `{kind:{label,max?,seconds?,spends[]}?,stamina:{count,max,seconds,fullAt,goalAt?,at}?}`. 옵션이 없거나 `--goal`만 있으면 조회. `--goal`은 저장하지 않으며 최대보다 크면 거부한다. 적지 않은 값은 지금 것이나 알려진 것을 쓴다 |
| `api --path 주소 [--method 방법] [--file 본문.json]` | 서버의 응답 그대로. 위젯의 로그인으로 [HTTP API](API.md)를 부른다. `GET`이 아니면 `saved`가 `true`다. `--dry-run`이면 `GET`이 아닌 요청은 보내지 않고 `{method,path,body}`를 보여 주며 알림 수신처의 비밀과 쿼리 토큰을 가린다. 로그인, 비밀번호, 동기화 주소는 부를 수 없다 |

### 객체

- `Game`은 `{id,presetId?,name,resetTime,weeklyResetDay,monthlyResetTime?,biweeklyAnchor?,collapsed,paused?,muted?,templateSeen?,usedCodes?,stamina?,icon?,launch?,tasks: Task[]}`다. `stamina`는 적어 둔 그대로의 `{count,max,seconds,at}`이다. `icon`은 그림이 아니라 그림의 버전이다. `launch`는 이 PC에서 정한 실행 파일의 경로이며 게임이 아니라 PC의 설정에 있던 것을 함께 보여 준다.
- `Task`는 `{id,name,kind,isOptional,resetTimeOverride?,biweeklyAnchor?,startDate?,endDate?,endTimeOverride?,sourceKey?,sourceUrl?,video?,note?,doneAt?,target,count,countedAt?,launch?}`다. `launch`는 이 PC에서 정한 [매크로](MACROS.md)의 경로이며 게임의 `launch`처럼 PC의 설정에 있던 것이다.
- `Progress`는 `{id,name,kind,isOptional,count,target,done,nextReset?,urgent,active,startsAt?,endsAt?}`다. 여기서 `count`는 현재 주기에 유효한 값이다.

## 옵션

수정 시 지정하지 않은 설정은 유지된다. 순서는 0부터 센다. 참과 거짓은 `true`, `false`로 전달한다. 지정 해제를 지원하는 항목에는 `none`을 쓴다. 그 명령에 없는 옵션이나 같은 옵션을 두 번 적으면 저장하지 않고 거부한다.

### 게임 옵션

`game-add`와 `game-edit`에 쓴다.

| 옵션 | 뜻 |
|---|---|
| `--name 이름` | 게임 이름 |
| `--reset HH:mm` | 게임 기본 초기화 시각. 직접 추가의 기본은 05:00이다 |
| `--weekday Monday` | 주간 초기화 요일. 영문으로 적는다. 직접 추가의 기본은 월요일이다 |
| `--monthly HH:mm\|none` | 월간 초기화 시각. 없으면 게임 기본 시각을 쓴다 |
| `--anchor yyyy-MM-dd\|none` | 격주 기준일 |
| `--paused true\|false` | 보관. 화면, 집계, 알림에서 빼고 기록은 둔다 |
| `--paused-until yyyy-MM-dd\|none` | 그날 0시까지 보관하고 저절로 꺼낸다. 오늘보다 뒤의 날짜만 받으며 날짜를 주면 보관도 함께 켜진다 |
| `--muted true\|false` | 알림과 긴급 표시만 끈다 |
| `--icon 그림파일\|none` | 24KB, 512×512픽셀 이하의 PNG나 JPEG만 받고 줄여 주지 않는다 |
| `--preset ID\|none` | 템플릿과 연결만 설정한다. 숙제도 가져오려면 `preset-add`를 쓴다 |
| `--launch 실행파일\|none` | `game-edit`에서만 쓴다. 이 PC에 실제로 있는 `.exe`나 `.lnk`의 전체 경로만 받고 네트워크 경로, 인수, `steam://` 같은 주소는 거부한다 |
| `--collapsed true\|false` | 저장만 하고 지금의 위젯과 웹은 쓰지 않는다 |

### 숙제와 일정 옵션

`task-add`와 `task-edit`에 쓴다. `event-put`은 `--kind`와 `--anchor`를 받지 않고 `--key`를 꼭 적어야 한다.

| 옵션 | 뜻 |
|---|---|
| `--name 이름` | 숙제 이름 |
| `--kind Daily\|Weekly\|Monthly\|Biweekly\|Season` | 주기. 기본은 일일이다 |
| `--optional true\|false` | 부가 숙제인지. 기본은 중요 숙제다 |
| `--target 양의정수` | 목표 횟수. 기본은 1회다. 목표를 직접 바꾸면 현재 횟수를 새 상한까지 유지한다. 1/1을 3회로 바꾸면 1/3이다 |
| `--reset HH:mm\|none` | 이 숙제만의 초기화 시각. 시즌 숙제는 시작하는 시각이다 |
| `--weekday Monday\|none` | 주간 숙제만 따로 정하는 초기화 요일 |
| `--day 1~31\|none` | 월간 숙제만 따로 정하는 초기화 날짜. 그 날짜가 없는 달은 말일이다 |
| `--cutoff 분\|none` | 초기화 1~720분 전에 입장이 막히는 숙제의 마감 시간. 시즌 숙제에는 쓰지 않는다 |
| `--anchor yyyy-MM-dd\|none` | 격주 기준일 |
| `--start yyyy-MM-dd\|none`, `--end yyyy-MM-dd\|none` | 시즌 숙제의 시작일과 종료일 |
| `--end-time HH:mm\|none` | 시즌 숙제가 끝나는 시각. 없으면 시작하는 시각과 같다 |
| `--key 키\|none` | 다시 넣어도 같은 일정인지 알아보는 키. 200자까지 |
| `--url http(s)주소\|none` | 공지처럼 일정의 출처가 되는 주소 |
| `--video http(s)주소\|none` | 영상 링크 |
| `--note 노트\|none` | 노트. 1000자까지 |
| `--launch 실행파일\|none` | `task-edit`에서만 쓴다. 위젯에서 돌릴 [매크로](MACROS.md)이고 받는 경로는 게임의 `--launch`와 같다. 종료 코드 0으로 끝나면 위젯이 1회 완료로 적는다 |

### 설정

`settings`에 쓴다. 이 PC의 위젯에만 적용된다.

| 옵션 | 뜻 |
|---|---|
| `--left 숫자\|none`, `--top 숫자\|none` | 위젯의 위치. 소수점으로 점을 사용한다 |
| `--topmost true\|false` | 항상 위에 표시 |
| `--compact true\|false` | 접기. 게임 아이콘과 오늘 남은 개수만 보인다 |
| `--hide-done true\|false` | 완료한 숙제 숨기기 |
| `--hide-optional true\|false` | 부가 숙제 목록 접기. 모든 게임에 함께 적용한다 |
| `--reminder 분` | 초기화 전 알림. 기본은 30분이고 0이면 꺼진다 |
| `--stamina-alert 분` | 행동력이 가득 차기 전 알림. 기본은 60분이고 0이면 꺼진다 |
| `--code-alerts true\|false` | 새 리딤코드 알림 |
| `--hotkey true\|false` | 단축키 Alt+Shift+H |
| `--opacity 60~100` | 위젯의 불투명도(%) |
| `--theme Dark\|Light` | 테마 |
| `--language Korean\|English\|none` | 화면의 말. `none`은 Windows의 표시 언어를 따른다 |
