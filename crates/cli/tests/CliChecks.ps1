# Windows PowerShell 5.1 호환을 위해 이 파일은 UTF-8 BOM으로 저장한다.
param([string]$Exe = (Join-Path $PSScriptRoot '..\..\..\dist\dq.exe'))
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$file = Join-Path ([IO.Path]::GetTempPath()) ("숙제 확인 " + [guid]::NewGuid() + ".json")
$script:checks = 0

function Assert-HomeworkResult($ok, $description) {
    if (!$ok) { throw "검증 실패 — $description" }
    $script:checks++
}

function Invoke-Homework {
    $raw = & $Exe --data $file @args
    if ($LASTEXITCODE -ne 0) { throw "명령 실패 — $args" }
    $reply = $raw | ConvertFrom-Json
    Assert-HomeworkResult ($null -ne $reply.saved -and $null -ne $reply.dryRun) "응답 형식 $args"
    return $reply
}

function Assert-HomeworkError([string]$command) {
    $before = [IO.File]::ReadAllText($file)
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = $Exe
    $start.Arguments = '--data "' + $file + '" ' + $command
    $start.WorkingDirectory = [IO.Path]::GetDirectoryName($file)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($start)
    $out = $process.StandardOutput.ReadToEnd()
    $err = $process.StandardError.ReadToEnd() | ConvertFrom-Json
    $process.WaitForExit()
    Assert-HomeworkResult ($process.ExitCode -ne 0 -and !$out -and $err.error -match '[가-힣]') "JSON 오류 $command"
    $process.Dispose()
    Assert-HomeworkResult ($before -ceq [IO.File]::ReadAllText($file)) "실패 시 원본 유지 $command"
}

try {
    $help = Invoke-Homework --help
    Assert-HomeworkResult ($help.result.commands.Count -ge 16) '도움말'
    $presets = (Invoke-Homework presets).result
    Assert-HomeworkResult ($presets.Count -eq 3 -and $presets[0].name -ceq '은하 탐험대') '프리셋 목록'
    $preview = Invoke-Homework game-add --name '별빛 여행' --dry-run
    Assert-HomeworkResult ($preview.dryRun -and !$preview.saved -and !(Test-Path -LiteralPath $file)) '새 파일 미리보기'
    $game = (Invoke-Homework game-add --name '별빛 여행' --reset 05:00 --weekday Friday --monthly 12:00 --anchor 2026-12-11).result
    $g = $game.id
    Assert-HomeworkResult ($game.name -ceq '별빛 여행' -and $game.weeklyResetDay -eq 'Friday') '한국어 게임 추가'
    $f = (Invoke-Homework preset-add --preset puzzle).result.id
    $galaxy = (Invoke-Homework preset-add --preset galaxy).result.id
    $edited = (Invoke-Homework game-edit --game $f --reset 01:30).result
    Assert-HomeworkResult ($edited.resetTime -eq '01:30' -and $edited.tasks[1].resetTimeOverride -eq '04:00') '프리셋 수정'
    $moved = (Invoke-Homework game-move --game $galaxy --index 0).result
    Assert-HomeworkResult ($moved.index -eq 0 -and $moved.id -eq $galaxy) '게임 이동'
    $t = (Invoke-Homework task-add --game $g --name '주간 도전' --kind Weekly --target 3).result.id
    $u = (Invoke-Homework task-add --game $g --name '산책' --kind Daily --target 2 --optional true).result.id
    $edit = (Invoke-Homework task-edit --task $t --name '격주 보스 공략' --kind Biweekly --optional true --reset 06:20 --anchor 2026-12-18).result
    Assert-HomeworkResult ($edit.isOptional -and $edit.target -eq 3 -and $edit.kind -eq 'Biweekly') '숙제 수정'
    $move = (Invoke-Homework task-move --task $t --index 0).result
    Assert-HomeworkResult ($move.id -eq $t -and $move.index -eq 0) '숙제 이동'
    $count = (Invoke-Homework count --task $t --value 2).result
    Assert-HomeworkResult ($count.count -eq 2 -and !$count.doneAt) '부분 진행'
    $mark = (Invoke-Homework mark --task $u --done true).result
    Assert-HomeworkResult ($mark.count -eq 2 -and $mark.doneAt) '단건 완료'
    $bulk = (Invoke-Homework mark --game $galaxy --done true).result
    Assert-HomeworkResult ($bulk.changed -eq 9) '게임 완료'
    $pending = (Invoke-Homework status --game $g --undone).result
    Assert-HomeworkResult ($pending[0].tasks.Count -eq 1 -and $pending[0].tasks[0].count -eq 2 -and
        $pending[0].tasks[0].nextReset -and $pending[0].optionalDone -eq 1) '미완료 조회'
    $settings = (Invoke-Homework settings --hide-optional true --reminder 15 --left -3.5 --top 20 --compact true --topmost true --hide-done true).result
    Assert-HomeworkResult ($settings.left -eq -3.5 -and $settings.hideOptional -and $settings.topmost) '설정 변경'
    Assert-HomeworkResult ((Invoke-Homework settings).result.reminderMinutes -eq 15) '설정 조회'
    $all = (Invoke-Homework show).result
    Assert-HomeworkResult ($all.games[0].id -eq $galaxy -and $all.games[1].name -ceq '별빛 여행' -and
        $all.games[1].tasks[0].name -ceq '격주 보스 공략' -and $all.games[1].tasks[0].id -eq $t) '한국어 저장 및 재조회'
    $before = [IO.File]::ReadAllText($file)
    $preview = Invoke-Homework game-remove --game $g --dry-run
    Assert-HomeworkResult ($preview.dryRun -and !$preview.saved -and $before -ceq [IO.File]::ReadAllText($file)) '삭제 미리보기'
    Assert-HomeworkError "count --task $t --value 4"
    Assert-HomeworkError "task-edit --task $t --target 0"
    Assert-HomeworkError "task-edit --task $t --kind 1"
    Assert-HomeworkError "game-edit --game $g --anchor 2026-02-30"
    Assert-HomeworkError "game-edit --game $g --reset 24:00"
    Assert-HomeworkError "game-edit --game $g --reset 03:00 --wrong true"
    Assert-HomeworkError "game-remove --game $g --game $g"
    Assert-HomeworkError "mark --game $g --task $u --done true"
    Assert-HomeworkError "settings --topmost 1"
    $cleared = (Invoke-Homework task-edit --task $t --reset none --anchor none --target 4).result
    Assert-HomeworkResult (!$cleared.resetTimeOverride -and !$cleared.biweeklyAnchor -and $cleared.count -eq 2) '재설정 및 목표 변경'
    $ungrouped = (Invoke-Homework game-edit --game $g --monthly none --anchor none --collapsed true).result
    Assert-HomeworkResult (!$ungrouped.monthlyResetTime -and !$ungrouped.biweeklyAnchor -and $ungrouped.collapsed) '게임 설정 해제'
    $picture = "$file.png"
    [IO.File]::WriteAllBytes($picture, [Convert]::FromBase64String('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=='))
    try {
        $drawn = (Invoke-Homework game-edit --game $g --icon $picture).result
        Assert-HomeworkResult ($drawn.icon.Length -eq 16 -and (Invoke-Homework game-edit --game $g --collapsed false).result.icon -ceq $drawn.icon) '아이콘 올리기'
        Assert-HomeworkError "game-edit --game $g --icon `"$file`""
        Assert-HomeworkResult (!(Invoke-Homework game-edit --game $g --icon none --collapsed true).result.icon) '아이콘 지우기'
    }
    finally { [IO.File]::Delete($picture) }
    # 게임을 실행할 파일. 이 PC에 있는 .exe와 .lnk만 받고, 게임을 지우면 함께 잊는다.
    $program = "$file.게임 1.lnk"
    [IO.File]::WriteAllText($program, '')
    try {
        $launch = (Invoke-Homework game-edit --game $g --launch $program).result
        Assert-HomeworkResult ($launch.launch -ceq $program -and $launch.name -ceq '별빛 여행') '실행 파일 정하기'
        $kept = (Invoke-Homework game-edit --game $g --collapsed true).result
        Assert-HomeworkResult ($kept.launch -ceq $program -and (Invoke-Homework show).result.games[1].launch -ceq $program) '실행 파일 조회'
        foreach ($wrong in @('notepad.exe', '\\localhost\C$\Windows\notepad.exe', 'https://a.b/a.exe', ("$file"), 'C:\no\such\game.exe', 'C:\Windows\notepad.exe /p')) {
            Assert-HomeworkError "game-edit --game $g --launch `"$wrong`""
        }
        Assert-HomeworkError "game-add --name x --launch `"$program`""
        Assert-HomeworkResult (!(Invoke-Homework game-edit --game $g --launch none).result.launch) '실행 파일 지우기'
        Assert-HomeworkResult ((Invoke-Homework game-edit --game $g --launch $program).saved) '실행 파일 다시 정하기'
        # 숙제마다 정하는 매크로도 같은 규칙이다.
        $macro = (Invoke-Homework task-edit --task $t --launch $program).result
        Assert-HomeworkResult ($macro.launch -ceq $program -and $macro.id -ceq $t) '숙제 매크로 정하기'
        $shown = @((Invoke-Homework show).result.games[1].tasks)
        Assert-HomeworkResult (($shown | Where-Object id -eq $t).launch -ceq $program -and
            !($shown | Where-Object id -eq $u).launch) '숙제 매크로 조회'
        foreach ($wrong in @('notepad.exe', '\\localhost\C$\Windows\notepad.exe', "$file", 'C:\no\such\macro.lnk', 'C:\Windows\notepad.exe /p')) {
            Assert-HomeworkError "task-edit --task $t --launch `"$wrong`""
        }
        Assert-HomeworkError "task-add --game $g --name x --launch `"$program`""
        Assert-HomeworkResult (!(Invoke-Homework task-edit --task $t --launch none).result.launch) '숙제 매크로 지우기'
        foreach ($id in @($t, $u)) { [void](Invoke-Homework task-edit --task $id --launch $program) }
    }
    finally { [IO.File]::Delete($program) }
    $important = (Invoke-Homework mark --game $galaxy --done false --important-only).result
    Assert-HomeworkResult ($important.changed -eq 7) '중요만 해제'

    # 리딤코드와 행동력. 코드 목록은 서버에서 받으므로 여기서는 비어 있다.
    Assert-HomeworkResult (@((Invoke-Homework codes --game $galaxy --unused).result).Count -eq 0) '리딤코드 조회'
    $used = Invoke-Homework code-use --game $galaxy --code GIFT2026
    Assert-HomeworkResult ($used.saved -and $used.result.changed -and (Invoke-Homework show).result.games[0].usedCodes[0] -ceq 'GIFT2026') '리딤코드 사용'
    Assert-HomeworkResult (!(Invoke-Homework code-use --game $galaxy --code GIFT2026).saved) '같은 리딤코드'
    Assert-HomeworkResult ((Invoke-Homework code-use --game $galaxy --code GIFT2026 --used false).saved) '리딤코드 되돌리기'
    $stamina = (Invoke-Homework stamina --game $galaxy --count 100 --max 130).result
    Assert-HomeworkResult ($stamina.kind.label -ceq '에너지' -and $stamina.stamina.seconds -eq 360 -and $stamina.stamina.fullAt) '행동력 기록'
    Assert-HomeworkResult ((Invoke-Homework stamina --game $galaxy).result.stamina.max -eq 130) '행동력 조회'
    $less = (Invoke-Homework stamina --game $galaxy --count 60).result.stamina
    Assert-HomeworkResult ($less.count -eq 60 -and $less.max -eq 130 -and $less.at -ceq $stamina.stamina.at) '행동력 쓰기'
    $goal = (Invoke-Homework stamina --game $galaxy --goal 90).result.stamina
    Assert-HomeworkResult ($goal.goalAt -and $goal.goalAt -lt $goal.fullAt) '행동력 목표'
    Assert-HomeworkError "stamina --game $galaxy --goal 131"
    Assert-HomeworkError "stamina --game $f --goal 10"
    Assert-HomeworkError "stamina --game $galaxy --max 0"
    Assert-HomeworkError "stamina --game $g --count 10"
    Assert-HomeworkError "code-use --game $galaxy --code none --used 1"
    Assert-HomeworkResult ($null -eq (Invoke-Homework stamina --game $galaxy --clear).result.stamina) '행동력 지우기'
    Assert-HomeworkResult (!(Invoke-Homework settings --code-alerts false).result.codeAlerts) '리딤코드 알림 끄기'
    $look = (Invoke-Homework settings --hotkey false --opacity 80 --theme light).result
    Assert-HomeworkResult (!$look.hotkey -and $look.opacity -eq 80 -and $look.theme -ceq 'Light') '위젯 모양과 단축키'
    Assert-HomeworkResult ($null -eq $look.language) '고르지 않은 언어'
    Assert-HomeworkResult ((Invoke-Homework settings --language english).result.language -ceq 'English') '언어 고르기'
    Assert-HomeworkResult ($null -eq (Invoke-Homework settings --language none).result.language) '윈도우의 언어 따르기'
    Assert-HomeworkResult ((Invoke-Homework settings --stamina-alert 0).result.staminaMinutes -eq 0) '행동력 미리 알림 끄기'
    foreach ($wrong in @('--stamina-alert -1', '--opacity 59', '--opacity 101', '--opacity 336', '--opacity x', '--theme Blue', '--hotkey 1', '--language French')) {
        Assert-HomeworkError "settings $wrong"
    }
    # 이벤트 달력
    $event = Invoke-Homework event-put --preset galaxy --key ev-winter --name '겨울 이벤트' --start 2026-12-17 --end 2027-01-07 --url https://example.com/notice
    Assert-HomeworkResult ($event.saved -and $event.result.created -and $event.result.task.kind -eq 'Season') '일정 추가'
    $noted = Invoke-Homework task-edit --task $event.result.task.id --note '공략 https://youtu.be/abc'
    Assert-HomeworkResult ($noted.saved -and $noted.result.note -ceq '공략 https://youtu.be/abc') '노트 남기기'
    $filmed = Invoke-Homework task-edit --task $event.result.task.id --video https://youtu.be/xyz
    Assert-HomeworkResult ($filmed.result.video -ceq 'https://youtu.be/xyz' -and $filmed.result.note -ceq $noted.result.note) '영상 링크는 노트와 별개'
    Assert-HomeworkError "task-edit --task $($event.result.task.id) --video youtu.be/xyz"
    $same = Invoke-Homework event-put --preset galaxy --key ev-winter --end 2027-01-07
    Assert-HomeworkResult (!$same.saved -and !$same.result.changed -and $same.result.task.id -eq $event.result.task.id) '같은 일정 재실행'
    Assert-HomeworkResult (@((Invoke-Homework events --month 2027-01).result | Where-Object sourceKey -eq 'ev-winter').Count -eq 1) '달별 일정 조회'
    Assert-HomeworkResult (@((Invoke-Homework events --month 2027-02).result | Where-Object sourceKey -eq 'ev-winter').Count -eq 0) '지난 일정 제외'
    $list = $file + '.events'
    [IO.File]::WriteAllText($list, '{"events":[{"preset":"galaxy","key":"ev-winter","end":"2027-01-14"},{"preset":"harbor","key":"z","name":"없는 게임"}]}')
    $import = Invoke-Homework events-import --file $list
    Assert-HomeworkResult ($import.saved -and $import.result.updated -eq 1 -and $import.result.skipped.Count -eq 1) '일정 가져오기'
    Assert-HomeworkError "task-edit --task $($event.result.task.id) --start 2027-01-14"
    # 끝나는 시각을 따로 정하고, 하루짜리는 그 시각이 있어야 한다.
    $late = (Invoke-Homework event-put --preset galaxy --key ev-winter --end-time 23:59).result.task
    Assert-HomeworkResult ($late.endTimeOverride -ceq '23:59' -and !$late.resetTimeOverride) '종료 시각'
    Assert-HomeworkError 'event-put --preset galaxy --key ev-day --name x --start 2027-01-02 --end 2027-01-02'
    Assert-HomeworkError 'event-put --preset galaxy --key ev-day --name x --start 2027-01-02 --end 2027-01-02 --reset 18:00 --end-time 18:00'
    $day = (Invoke-Homework event-put --preset galaxy --key ev-day --name '방송 보상' --start 2027-01-02 --end 2027-01-02 --reset 18:00 --end-time 22:00).result.task
    $shown = @((Invoke-Homework events --month 2027-01).result | Where-Object sourceKey -eq 'ev-day')
    Assert-HomeworkResult ($shown.Count -eq 1 -and $shown[0].id -eq $day.id) '하루짜리 일정'
    # 달력 앱이 읽는 파일. 숙제 파일은 바꾸지 않는다.
    $calendar = "$file.ics"
    try {
        $tried = Invoke-Homework events-export --ics $calendar --dry-run
        Assert-HomeworkResult ($tried.result.events -ge 1 -and !(Test-Path -LiteralPath $calendar)) '달력 파일 미리보기'
        Assert-HomeworkError "events-export --ics `"$calendar`" --wrong true"
        Assert-HomeworkResult (!(Test-Path -LiteralPath $calendar)) '잘못된 옵션이면 달력 파일을 쓰지 않음'
        $written = Invoke-Homework events-export --ics $calendar --game $galaxy
        $ics = [IO.File]::ReadAllText($calendar)
        Assert-HomeworkResult (!$written.saved -and $ics.StartsWith("BEGIN:VCALENDAR`r`n") -and $ics.Contains("UID:$($day.id)@")) '달력 파일'
        Assert-HomeworkResult ($written.result.events -ge 1 -and @($written.result.skipped).Count -eq 0) '빠진 일정 없음'
        # 있던 달력은 다 쓴 뒤에 바꾼다. 바꾸지 못하면 전의 것이 남는다.
        [IO.File]::WriteAllText($calendar, '이전 달력')
        $held = [IO.File]::Open($calendar, 'Open', 'Read', 'None')
        try { Assert-HomeworkError "events-export --ics `"$calendar`"" } finally { $held.Dispose() }
        Assert-HomeworkResult ([IO.File]::ReadAllText($calendar) -ceq '이전 달력') '쓰지 못하면 이전 달력 유지'
        Assert-HomeworkResult ((Invoke-Homework events-export --ics $calendar --game $galaxy).result.events -eq $written.result.events) '달력 갱신'
        Assert-HomeworkResult ([IO.File]::ReadAllText($calendar).Contains("UID:$($day.id)@")) '갱신한 달력 파일'
        $left = @(Get-ChildItem -LiteralPath ([IO.Path]::GetDirectoryName($calendar)) | Where-Object { $_.Name.StartsWith([IO.Path]::GetFileName($calendar)) })
        Assert-HomeworkResult ($left.Count -eq 1) '쓰다 만 달력 파일을 남기지 않음'
        # 숙제 파일에는 쓰지 않는다. 다른 이름으로 적거나 미리보기를 해도 알아본다.
        $name = [IO.Path]::GetFileName($file)
        [IO.File]::Delete($calendar)
        [void](New-Item -ItemType HardLink -Path $calendar -Value $file)
        foreach ($same in @($file, $file.ToUpperInvariant(), $name, ".\$name", $file.Replace('\', '/'), "\\?\$file", $calendar)) {
            foreach ($mode in @('', ' --dry-run')) { Assert-HomeworkError "events-export --ics `"$same`"$mode" }
        }
        Assert-HomeworkResult ((Invoke-Homework show).result.games[0].id -eq $galaxy) '거부한 뒤에도 숙제 파일을 읽음'
    }
    finally { [IO.File]::Delete($calendar) }
    # 다른 달력의 파일. 고른 분류의 일정을 후보로 보여 주기만 하고, 그대로 묶어 events-import에 넣을 수 있다.
    try {
        [IO.File]::WriteAllText($calendar, (@('BEGIN:VCALENDAR',
            'BEGIN:VEVENT', 'UID:winter@example.com', 'SUMMARY:겨울 축제\, 1부', 'DTSTART:29981216T190000Z', 'DTEND:29990107T145900Z',
            'URL:https://example.com/notice', 'CATEGORIES:Galaxy,Event', 'END:VEVENT',
            'BEGIN:VEVENT', 'UID:weekly', 'SUMMARY:매주 방송', 'DTSTART:29981216T190000Z', 'RRULE:FREQ=WEEKLY', 'CATEGORIES:Galaxy,Event', 'END:VEVENT',
            'BEGIN:VEVENT', 'UID:old', 'SUMMARY:지난 축제', 'DTSTART:20200101T000000Z', 'DTEND:20200108T000000Z', 'CATEGORIES:Galaxy,Event', 'END:VEVENT',
            'BEGIN:VEVENT', 'UID:other', 'SUMMARY:다른 게임', 'DTSTART:29981216T190000Z', 'CATEGORIES:Harbor,Event', 'END:VEVENT',
            'END:VCALENDAR') -join "`r`n"))
        $read = Invoke-Homework events-read --ics $calendar --preset galaxy --category 'Galaxy, Event'
        $found = $read.result
        Assert-HomeworkResult (!$read.saved -and @($found.events).Count -eq 1 -and $found.ended -eq 1 -and ($found.categories -join ',') -ceq 'Event,Galaxy,Harbor') '달력 파일 읽기'
        $winter = $found.events[0]
        Assert-HomeworkResult ($winter.preset -ceq 'galaxy' -and $winter.name -ceq '겨울 축제, 1부' -and "$($winter.start) $($winter.startTime)" -ceq '2998-12-17 04:00' -and
            "$($winter.end) $($winter.endTime)" -ceq '2999-01-07 23:59') '한국 시각의 일정 후보'
        Assert-HomeworkResult (@($found.skipped).Count -eq 1 -and $found.skipped[0].name -ceq '매주 방송' -and $found.skipped[0].reason) '읽지 못한 일정의 까닭'
        $all = (Invoke-Homework events-read --ics $calendar --game $galaxy).result.events
        Assert-HomeworkResult (@($all).Count -eq 2 -and $all[0].game -ceq $galaxy) '분류를 고르지 않으면 모두'
        [IO.File]::WriteAllText($list, (ConvertTo-Json -Depth 5 @{ events = @($found.events) }))
        $import = Invoke-Homework events-import --file $list
        Assert-HomeworkResult ($import.saved -and $import.result.created -eq 1 -and !(Invoke-Homework events-import --file $list).saved) '읽은 후보 넣기'
        Assert-HomeworkResult ((Invoke-Homework task-remove --task $import.result.items[0].id).saved) '넣은 후보 삭제'
        foreach ($wrong in @('', ' --preset none', ' --game none', " --game $galaxy --preset galaxy", ' --preset galaxy --wrong true')) {
            Assert-HomeworkError "events-read --ics `"$calendar`"$wrong"
        }
        foreach ($wrong in @($file, "$calendar.없음")) { Assert-HomeworkError "events-read --ics `"$wrong`" --preset galaxy" }
    }
    finally { [IO.File]::Delete($calendar) }
    # 하루짜리 일정이 있는 게임의 시각을 늦춰 시작보다 먼저 끝나게 하지 않는다.
    $short = (Invoke-Homework task-add --game $g --name '아침 행사' --kind Season --start 2027-01-02 --end 2027-01-02 --end-time 08:00).result.id
    Assert-HomeworkError "game-edit --game $g --name x --reset 09:00"
    Assert-HomeworkError "game-edit --game $g --reset 08:00"
    Assert-HomeworkResult ((Invoke-Homework game-edit --game $g --reset 07:59).result.resetTime -eq '07:59') '뒤집히지 않는 게임 시각'
    # 시즌을 일일로 바꿔도 남은 기간이 막지 않는다. 시즌으로 되돌릴 때는 남은 기간까지 본다.
    $daily = (Invoke-Homework task-edit --task $short --kind Daily --reset 19:00).result
    Assert-HomeworkResult ($daily.kind -eq 'Daily' -and $daily.endTimeOverride -eq '08:00' -and (Invoke-Homework show).result.games.Count -eq 3) '시즌을 일일로'
    Assert-HomeworkError "task-edit --task $short --kind Season"
    Assert-HomeworkResult ((Invoke-Homework task-edit --task $short --kind Season --reset none).result.kind -eq 'Season') '일일을 시즌으로'
    Assert-HomeworkResult ((Invoke-Homework task-remove --task $short).saved) '아침 행사 삭제'
    # 보관한 게임은 따로 고를 때만 보인다.
    $rested = (Invoke-Homework game-edit --game $galaxy --paused true --muted true).result
    Assert-HomeworkResult ($rested.paused -and $rested.muted -and $rested.tasks.Count -gt 0) '게임 보관'
    Assert-HomeworkResult (@((Invoke-Homework status).result | Where-Object id -eq $galaxy).Count -eq 0) '보관한 게임은 집계에서 뺌'
    Assert-HomeworkResult ((Invoke-Homework status --game $galaxy).result[0].paused) '보관한 게임 따로 조회'
    $back = (Invoke-Homework game-edit --game $galaxy --paused false --muted false).result
    Assert-HomeworkResult (!$back.paused -and !$back.muted) '게임 꺼내기'
    Assert-HomeworkError 'event-put --preset galaxy --key new-key --start 2026-12-17'
    Assert-HomeworkError 'events --month 2026-13'

    Assert-HomeworkResult ((Invoke-Homework task-remove --task $u).result.id -eq $u) '숙제 삭제'
    $paths = ([IO.File]::ReadAllText($file) | ConvertFrom-Json).TaskLaunchPaths
    Assert-HomeworkResult ($paths.$t -and !$paths.$u) '지운 숙제의 매크로'
    Assert-HomeworkResult ((Invoke-Homework game-remove --game $g).result.id -eq $g) '게임 삭제'
    Assert-HomeworkResult ((Invoke-Homework show).result.games.Count -eq 2) '삭제 저장'
    Assert-HomeworkResult (![IO.File]::ReadAllText($file).Contains('LaunchPaths')) '지운 게임의 실행 파일'

    # 구버전 및 손상 파일 테스트용 임시 입력
    [IO.File]::WriteAllText($file, '{"Games":[{"PresetId":"harbor","Name":"달빛 항구","Tasks":[{"Name":"주간 보스 3회","Kind":"Weekly"}]}]}')
    $legacy = (Invoke-Homework show).result.games[0]
    $upgrade = Invoke-Homework upgrade --game $legacy.id
    Assert-HomeworkResult ($upgrade.saved -and $upgrade.result.changed -eq 1) '기존 파일 업그레이드'
    $again = Invoke-Homework upgrade
    Assert-HomeworkResult (!$again.saved -and $again.result.changed -eq 0) '업그레이드 재실행'
    $new = (Invoke-Homework show).result.games[0].tasks[0]
    Assert-HomeworkResult ($legacy.tasks[0].id -eq $new.id -and $new.name -ceq '주간 보스' -and $new.target -eq 3) '구버전 ID 유지'
    # 이전 버전이 저장한 파일: 주기를 바꾼 숙제에 남은 기간과, 시작하기 전에 끝나는 일정도 읽는다.
    [IO.File]::WriteAllText($file, '{"Games":[{"Id":"g","Name":"이전 게임","ResetTime":"09:00","Tasks":[' +
        '{"Id":"d","Name":"일일이 된 행사","Kind":"Daily","ResetTimeOverride":"19:00","StartDate":"2027-01-02T00:00:00","EndDate":"2027-01-02T00:00:00","EndTimeOverride":"18:00"},' +
        '{"Id":"r","Name":"뒤집힌 행사","Kind":"Season","StartDate":"2999-01-02T00:00:00","EndDate":"2999-01-02T00:00:00","EndTimeOverride":"08:00"},' +
        '{"Id":"o","Name":"바른 행사","Kind":"Season","StartDate":"2999-01-02T00:00:00","EndDate":"2999-01-02T00:00:00","EndTimeOverride":"10:00"}]}]}')
    Assert-HomeworkResult ((Invoke-Homework show).result.games[0].tasks.Count -eq 3) '남은 기간이 있는 일일 숙제'
    Assert-HomeworkResult (([datetime](Invoke-Homework status).result[0].tasks[0].nextReset).Hour -eq 19) '일일 숙제의 다음 초기화'
    $events = @((Invoke-Homework events).result)
    Assert-HomeworkResult ($events.Count -eq 2 -and ($events | Where-Object id -eq 'r').reversed -and !($events | Where-Object id -eq 'o').reversed) '뒤집힌 일정 표시'
    try {
        $skipped = Invoke-Homework events-export --ics $calendar
        $ics = [IO.File]::ReadAllText($calendar)
        Assert-HomeworkResult ($skipped.result.events -eq 1 -and @($skipped.result.skipped).Count -eq 1 -and $skipped.result.skipped[0].id -eq 'r') '빠진 일정 보고'
        Assert-HomeworkResult ($ics.Contains('UID:o@') -and !$ics.Contains('UID:r@')) '뒤집힌 일정은 달력에서 제외'
    }
    finally { [IO.File]::Delete($calendar) }
    Assert-HomeworkResult ((Invoke-Homework game-edit --game g --name '새 이름').saved) '뒤집힌 일정이 있어도 다른 설정 수정'
    Assert-HomeworkError 'task-edit --task r --end-time 08:59'
    $fixed = (Invoke-Homework task-edit --task r --end-time 09:01).result
    Assert-HomeworkResult ($fixed.endTimeOverride -eq '09:01' -and @((Invoke-Homework events).result | Where-Object reversed).Count -eq 0) '뒤집힌 일정 고치기'
    # 서버 API. 이 파일에는 로그인이 없으므로 보내기 전까지만 본다.
    [IO.File]::WriteAllText($list, '{"name":"새 던전","kind":"Weekly"}')
    $call = Invoke-Homework --dry-run api --method POST --path /api/presets/harbor/tasks --file $list
    Assert-HomeworkResult ($call.dryRun -and !$call.saved -and $call.result.body.name -ceq '새 던전') 'API 미리보기'
    foreach ($wrong in @('--path /api', '--path /health', '--method PUT --path /api/games', '--method POST --path /api/logout')) {
        Assert-HomeworkError "api $wrong"
    }
    foreach ($bad in @('{', 'null', '{}', '{"Games":[null]}', '{"Games":[],"Games":[]}', '{"Games":[],"FutureSetting":true}')) {
        [IO.File]::WriteAllText($file, $bad)
        Assert-HomeworkError 'settings --reminder 0'
    }
    Write-Output "PowerShell $($PSVersionTable.PSVersion) CLI 검증 $script:checks 건 통과"
}
finally {
    [IO.File]::Delete($file)
    [IO.File]::Delete($file + '.events')
}
