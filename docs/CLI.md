# 명령줄 도구 hw.exe

명령 형식은 `hw.exe [--data 경로] [--dry-run] 명령 [옵션]`이다. 성공 시 종료 코드 0과 stdout의 JSON 한 개를 돌려준다. 실패 시 종료 코드 1과 stderr의 `{"error":"한국어 오류 설명"}`을 돌려준다. 파이프에서는 한글이 `\uXXXX` 형태로 이스케이프될 수 있다. `ConvertFrom-Json`으로 읽으면 원문이 복원된다. PowerShell 5.1과 7 모두 같은 방법으로 쓴다.

```json
{"result":{"changed":10},"dryRun":false,"saved":true}
```

`result`는 명령별 결과다. `saved`는 실제로 파일을 썼는지를 나타낸다. 조회, 미리보기, 변경할 항목이 없는 `upgrade`와 게임 일괄 체크는 `false`다.

아래 예제는 `crates\cli\tests\CliChecks.ps1`에서 실행한 명령이다. 먼저 임시 경로를 정하고 다음 함수를 정의한다.

```powershell
$Exe = (Resolve-Path .\target\release\hw.exe).Path
$file = Join-Path ([IO.Path]::GetTempPath()) ("숙제 확인 " + [guid]::NewGuid() + ".json")
function Invoke-Homework {
    $raw = & $Exe --data $file @args
    if ($LASTEXITCODE -ne 0) { throw "명령 실패 — $args" }
    return ($raw | ConvertFrom-Json)
}
```

## 조회와 추가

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

## 수정과 진행 상황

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
Invoke-Homework settings
Invoke-Homework task-edit --task $t --reset none --anchor none --target 4
Invoke-Homework game-edit --game $g --monthly none --anchor none --collapsed true
Invoke-Homework mark --game $galaxy --done false --important-only
```

## 이벤트 달력

기간이 있는 시즌 숙제가 위젯과 웹의 달력에 막대로 표시된다. 파일이나 스크립트로 넣는 일정에는 고정 `--key`를 준다. 같은 키로 다시 넣으면 지정한 항목만 고치고 중복을 만들지 않는다.

```powershell
$event = Invoke-Homework event-put --preset galaxy --key ev-winter --name '겨울 이벤트' --start 2026-12-17 --end 2027-01-07 --url https://example.com/notice
Invoke-Homework event-put --preset galaxy --key ev-winter --end-time 23:59   # 끝나는 시각만 다를 때
Invoke-Homework event-put --preset galaxy --key ev-day --name '방송 보상' --start 2027-01-02 --end 2027-01-02 --reset 18:00 --end-time 22:00
Invoke-Homework events --month 2027-01
Invoke-Homework events-import --file $list
Invoke-Homework events-export --ics $calendar --game $galaxy   # 달력 앱이 읽는 파일. --undone이면 안 끝낸 것만
```

`events-import` 파일은 UTF-8 JSON `{"events":[{"preset":"galaxy","key":"ev-winter","name":"겨울 이벤트","start":"2026-12-17","end":"2027-01-07","time":"04:00","url":"https://…"}]}`이다. 시작하고 끝나는 시각이 다르면 `time` 대신 `"startTime":"04:00","endTime":"23:59"`를 적는다. `time`은 `startTime`의 다른 이름이고 `endTime`이 없으면 끝나는 시각도 같다. `preset` 대신 `game`에 게임 ID를 쓸 수 있고 `optional`, `target`도 받는다. 한 번에 500개까지다. 목록에 없는 게임은 `skipped`로 보고한다. 잘못된 항목이 하나라도 있으면 전체를 저장하지 않는다.

## 리딤코드와 행동력

코드는 서버의 관리자가 적으면 템플릿과 함께 온다. `hw.exe`는 마지막으로 받은 것을 보여 주므로 서버에 연결된 적이 없으면 비어 있다. 코드를 게임에 넣어 주지는 않는다.

```powershell
Invoke-Homework codes --game $galaxy --unused
Invoke-Homework code-use --game $galaxy --code GIFT2026
Invoke-Homework stamina --game $galaxy --count 100 --max 130
Invoke-Homework stamina --game $galaxy --goal 90   # 90까지 차는 때(goalAt)도 함께
Invoke-Homework stamina --game $galaxy --clear
```

## 잠시 쉬기와 게임별 알림

```powershell
Invoke-Homework game-edit --game $galaxy --paused true    # 보관: 숙제와 기록은 두고 화면, 집계, 알림에서 뺀다
Invoke-Homework game-edit --game $galaxy --paused false --muted true   # 꺼내되 알림과 긴급 표시는 끈다
```

## 프리셋 반영과 삭제

`upgrade`는 모든 연결된 게임을 검사한다. `--game`으로 한 게임만 지정할 수 있다. 검증 스크립트의 구버전 이환 예제에서는 `upgrade --game $legacy.id`가 `{"changed":1}`을, 뒤이은 `upgrade`가 `{"changed":0}`을 반환했다. 새 프리셋으로 만든 게임은 이미 최신 상태다.

```powershell
Invoke-Homework upgrade
Invoke-Homework game-remove --game $g --dry-run
Invoke-Homework task-remove --task $u
Invoke-Homework game-remove --game $g
```

## 명령별 `result` 구조

`[]`는 배열, `?`는 값이 없을 때 `null`을 뜻한다. 단건 추가·수정 명령은 변경 후의 객체를 반환한다.

| 명령 | 결과와 동작 |
|---|---|
| `--help` | `{usage,data,output,ids,values,gameOptions,taskOptions,events,commands[]}` |
| `show` | `{games: Game[],left,top,topmost,hideDone,hideOptional,reminderMinutes,staminaMinutes,compact,codeAlerts,hotkey,opacity,theme,language?}`. 저장된 원본 횟수 포함 |
| `status [--game ID] [--undone]` | `[{id,name,paused?,muted?,done,remaining,optionalDone,optionalRemaining,deadline?,urgent,tasks: Progress[]}]`. 필터는 숙제 목록에만 적용. 보관한 게임은 `--game`으로 고를 때만 나온다 |
| `events [--game ID] [--month yyyy-MM]` | `[{gameId,gameName,presetId?,id,name,isOptional,phase,startDate?,endDate?,startsAt?,endsAt?,reversed,count,target,done,sourceKey?,sourceUrl?,video?,note?}]`. `phase`는 `Active`, `Upcoming`, `Ended`. `reversed`는 기간을 고쳐야 하는 [뒤집힌 일정](DESIGN.md#초기화와-긴급-표시)이다. 달을 주면 그 달에 걸친 일정만 |
| `event-put --game ID\|--preset ID --key 키` | `{created,changed,task}`. 새 키면 시즌 숙제를 추가하며 `--name`이 필요하다 |
| `events-import --file 경로` | `{created,updated,unchanged,items[],skipped[]}` |
| `events-export --ics 경로 [--game ID] [--undone]` | `{file,events,skipped[]}`. 진행 중이거나 예정인 일정을 iCalendar 파일로 쓴다. 숙제 파일은 바꾸지 않으므로 `saved`는 `false`다. `skipped`는 시작하기 전에 끝나서 뺀 일정으로 `events`와 같은 모양이다. 다 쓴 뒤에 바꾸므로 실패하면 전의 달력이 남는다. **숙제 파일과 같은 파일이면** 상대 경로, 대소문자, 하드 링크로 적어도, `--dry-run`이어도 거부한다(`Store::check_export`) |
| `presets` | `[{id,name,resetTime,weeklyResetDay,tasks,events?,note?,monthlyResetTime?,biweeklyAnchor?}]`. 마지막으로 서버에서 받은 템플릿이다. 각 숙제에는 ID, 이름, 주기, 부가 여부, 목표, 시각과 기준일 설정이 들어 있다 |
| `codes [--game ID] [--unused]` | 지금 쓸 수 있는 리딤코드. `verified`가 `false`면 되는지 확인되지 않은 것이다 |
| `code-use --game ID --code 코드 [--used true/false]` | `{game,code,used,changed}`. 썼다고 적거나 되돌린다 |
| `stamina --game ID [--count 값] [--max 값] [--seconds 초] [--goal 값]`, `stamina --game ID --clear` | `{kind:{label,max?,seconds?,spends[]}?,stamina:{count,max,seconds,fullAt,goalAt?,at}?}`. 옵션이 없거나 `--goal`만 있으면 조회. `--goal`은 저장하지 않으며 최대보다 크면 거부한다. 적지 않은 값은 지금 것이나 알려진 것을 쓴다 |
| `api --path 주소 [--method 방법] [--file 본문.json]` | 서버의 응답 그대로. 위젯의 로그인으로 [HTTP API](API.md)를 부른다. `GET`이 아니면 `saved`가 `true`다 |
| `preset-add --preset ID` | `Game`. 프리셋의 숙제까지 복사하며 이미 연결된 프리셋은 거부 |
| `upgrade [--game ID]` | `{changed}`. 횟수 숙제로 바뀐 항목 수 |
| `game-add --name 이름`, `game-edit --game ID` | `Game`. 직접 추가 시 빈 숙제 목록 |
| `game-move --game ID --index 순서` | `{id,index}`. 전체 게임 순서 |
| `game-remove --game ID` | `{id}`. 게임과 그 숙제를 모두 삭제 |
| `task-add --game ID --name 이름`, `task-edit --task ID` | `Task`. 부가 여부 변경 시 새 목록의 끝으로 이동 |
| `task-move --task ID --index 순서` | `{id,index}`. 중요 또는 부가 목록 안에서의 순서 |
| `task-remove --task ID` | `{id}` |
| `count --task ID --value 횟수` | `Task`. 현재 횟수를 절대값으로 지정. 0은 해제 |
| `mark --task ID --done true/false` | `Task`. 목표까지 채우거나 0으로 해제 |
| `mark --game ID --done true/false [--important-only]` | `{changed}`. 기본은 부가 포함, 변경한 숙제 수 반환 |
| `settings` | `{left?,top?,topmost,hideDone,hideOptional,reminderMinutes,staminaMinutes,compact,codeAlerts,hotkey,opacity,theme,language?}`. 인수 없이 조회, 옵션을 주면 수정 |

- `Game`은 `{id,presetId?,name,resetTime,weeklyResetDay,monthlyResetTime?,biweeklyAnchor?,collapsed,paused?,muted?,templateSeen?,usedCodes?,stamina?,icon?,launch?,tasks: Task[]}`다. `icon`은 그림이 아니라 그림의 버전이다. `launch`는 이 PC에서 정한 실행 파일의 경로이며 게임이 아니라 PC의 설정에 있던 것을 함께 보여 준다.
- `Task`는 `{id,name,kind,isOptional,resetTimeOverride?,biweeklyAnchor?,startDate?,endDate?,endTimeOverride?,sourceKey?,sourceUrl?,video?,note?,doneAt?,target,count,countedAt?}`다.
- `Progress`는 `{id,name,kind,isOptional,count,target,done,nextReset?,urgent,active,startsAt?,endsAt?}`다. 여기서 `count`는 현재 주기에 유효한 값이다.

## 옵션과 데이터 규칙

- 수정 시 지정하지 않은 설정은 유지된다. 순서는 0부터 센다. 참과 거짓은 `true`, `false`로 전달한다. 지정 해제를 지원하는 항목에는 `none`을 쓴다.
- 게임 추가·수정 옵션은 `--name`, `--reset HH:mm`, `--weekday Monday` 등 영문 요일, `--monthly HH:mm|none`, `--anchor yyyy-MM-dd|none`, `--collapsed`, `--paused`, `--muted`, `--preset ID|none`, `--icon 그림파일|none`이다. 아이콘은 24KB, 512×512픽셀 이하의 PNG나 JPEG만 받고 줄여 주지 않는다. 직접 추가의 기본은 05:00, 월요일이다. `--preset`은 연결만 설정한다. 숙제도 가져오려면 `preset-add`를 쓴다. `--launch 실행파일|none`은 `game-edit`에서만 쓴다. 이 PC에 실제로 있는 `.exe`나 `.lnk`의 전체 경로만 받고 네트워크 경로, 인수, `steam://` 같은 주소는 거부한다.
- 숙제 추가·수정 옵션은 `--name`, `--kind Daily|Weekly|Monthly|Biweekly|Season`, `--optional`, `--target 양의정수`, `--reset HH:mm|none`, `--anchor yyyy-MM-dd|none`, `--start yyyy-MM-dd|none`, `--end yyyy-MM-dd|none`, `--end-time HH:mm|none`(시즌 숙제가 끝나는 시각), `--key 키|none`, `--url http(s)주소|none`, `--video http(s)주소|none`, `--note 노트|none`이다. 기본은 일일, 중요, 목표 1회다. 목표를 직접 바꾸면 현재 횟수를 새 상한까지 유지한다. 1/1을 3회로 바꾸면 1/3이다.
- 설정 옵션은 `--left 숫자|none`, `--top 숫자|none`, `--topmost`, `--hide-done`, `--hide-optional`, `--compact`, `--reminder 분`, `--stamina-alert 분`, `--code-alerts`, `--hotkey`, `--opacity 60~100`, `--theme Dark|Light`, `--language Korean|English|none`이다. `none`은 Windows의 표시 언어를 따른다. 위치는 소수점으로 점을 사용한다. 초기화 전 알림(`--reminder`)은 기본 30분, 행동력이 가득 차기 전 알림(`--stamina-alert`)은 기본 60분이며 0이면 꺼진다.
