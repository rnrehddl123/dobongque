# HTTP API

**로그인한 뒤 `GET /api`부터 읽으면 된다.** 모든 주소와 본문의 보기, 쓸 수 있는 항목을 JSON으로 돌려준다. 내용은 `crates\server\src\guide.rs`에 있다. 주소를 더하거나 고치면 `api.rs`, `guide.rs`, 아래 표를 함께 고친다. 셋이 어긋나면 `cargo test -p homework-server`가 실패한다.

위젯이 로그인된 PC에서는 `hw.exe api [--method 방법] --path 주소 [--file 본문.json]`으로 부른다. 저장된 토큰을 대신 붙이므로 토큰이나 비밀번호를 꺼내 쓰지 않는다. 결과는 다른 명령처럼 `{"result":…,"dryRun":…,"saved":…}`이고 서버의 오류 설명도 stderr의 `error`로 나온다. 다른 곳에서는 `POST /api/login?token=true`로 토큰을 받는다.

## 요청과 응답

- **인증**: `/api`는 로그인 쿠키 또는 `Authorization: Bearer <token>`이 필요하다. 로그인 없이 되는 것은 정적 파일, `GET /health`, `POST /api/login`, `POST /api/signup`이다. `GET /api/calendar.ics`는 로그인 대신 주소의 토큰으로 읽는다. 인증 실패는 401과 `{"error":"로그인이 필요합니다."}` 등 한국어 오류로 응답한다.
- **본문**: 요청 본문이 있을 때는 `Content-Type: application/json`을 보내고 URL이나 로그에 비밀번호와 토큰을 넣지 않는다. 본문은 4MB까지고, 로그인과 가입, 비밀번호 변경은 16KB까지다. 응답은 camelCase JSON이다.
- **항목**: 모르는 필드와 중복 필드는 거부한다. `PATCH`는 제공한 필드만 수정한다. 기준일은 `yyyy-MM-dd`, 시각은 `HH:mm`, nullable 항목 해제는 JSON `null`을 쓴다. 장치별 설정은 서버 API에 없다.
- **답**: 숙제를 고치는 요청은 200 [State](#state)를 반환한다. 템플릿 편집은 고친 템플릿을 반환하고, 관리자가 아니면 403이다. 인증, 알림, 달력 구독, sync는 아래 표에 적은 대로 답한다.
- **버전**: 변경 요청에는 선택적으로 `If-Match: "12"`처럼 화면이 본 revision을 보낼 수 있다. 템플릿을 고칠 때는 State의 `templates` 값을 쓴다. 버전 불일치는 412다. 다시 조회해서 사용자가 의도한 변경인지 확인한다. `POST /api/sync`는 자체 병합을 사용한다.
- **브라우저**: 쿠키로 인증한 변경 요청은 같은 출처의 `Origin` 또는 `Sec-Fetch-Site: same-origin`이 필요하다. 두 헤더 중 하나라도 다른 출처를 가리키면 거부한다. 웹은 `X-Homework-Account`에 State의 `accountId`를 보내고 다른 탭에서 계정이 바뀌면 401을 받는다. 이 값은 계정 구분용이며 인증 토큰을 대신할 수 없다.
- **보관**: 정적 파일은 업데이트 후 옛 스크립트가 남지 않도록 `Cache-Control: no-cache`와 ETag로 보내고 그림만 하루 동안 보관하게 한다. 신뢰하는 프록시가 HTTPS로 전달한 응답에는 1년짜리 HSTS를 설정한다.

## 주소

### 로그인

| 메서드와 경로 | 본문 및 응답 |
|---|---|
| `POST /api/login` | `{"id":"…","password":"…"}` → 204, 30일 HttpOnly·SameSite=Strict 쿠키. HTTPS이면 Secure. 한 주소에서 1분 내 5회, 한 주소에서 한 아이디로 15분 내 10회 실패하면 429와 Retry-After. 실패는 주소(IPv6는 /64)별로만 세므로 다른 주소에서 틀린 것이 계정 주인의 로그인을 막지 않는다. 계정마다 최근 32개 로그인만 유지 |
| `POST /api/login?token=true` | 같은 본문 → 200 `{token,expires}`. 위젯과 스크립트용 180일 bearer 토큰 |
| `POST /api/signup` | `{"id":"…","password":"…"}` → 계정을 만들고 `POST /api/login`과 같은 답. `?token=true`도 같다. 모양이 틀리면 400, 이미 있는 아이디면 409, 너무 잦으면 429, 가입을 받지 않거나 계정이 다 찼으면 403 |
| `POST /api/logout` | 현재 쿠키 또는 bearer를 서버에서 폐기하고 204 |
| `POST /api/password` | `{"current":"…","password":"…"}` → 204. 지금 로그인만 남기고 이 계정의 다른 로그인을 끊는다. 현재 비밀번호가 틀리면 400 |

### 조회

| 메서드와 경로 | 본문 및 응답 |
|---|---|
| `GET /api` | 이 API의 설명서. 주소, 본문의 보기, 항목 |
| `GET /api/state` | 200 [State](#state) |
| `GET /api/state?wait=12` | 버전이 다르면 즉시 State. 같으면 변경 또는 초기화 경계까지 대기하고 약 25초 후에도 같거나 서버가 꺼지는 중이면 204. 응답 후 새 버전으로 반복. `&templates=버전`을 함께 주면 템플릿이 달라져도 답한다 |
| `GET /api/presets`, `GET /api/presets/{presetId}` | 템플릿 배열 또는 하나 |

### 완료와 횟수

| 메서드와 경로 | 본문 및 응답 |
|---|---|
| `POST /api/tasks/{id}/count` | `{"count":2,"requestId":"…"}`. 0부터 목표까지 제한, 0은 해제. `requestId`(선택)가 같으면 한 번만 반영한다 |
| `POST /api/games/{id}/complete` | 중요 숙제만 전부 완료 |
| `POST /api/games/{id}/clear` | 부가와 부분 진행까지 모두 해제 |
| `POST /api/games/{id}/mark` | `{"done":true,"importantOnly":false}`. 기본은 부가 포함 |

### 게임

| 메서드와 경로 | 본문 및 응답 |
|---|---|
| `POST /api/games`, `PATCH /api/games/{id}` | 예시 `{"name":"별빛 여행","resetTime":"05:00","weeklyResetDay":"Friday"}`. 추가 옵션은 `monthlyResetTime`, `biweeklyAnchor`, `collapsed`, `paused`, `pausedUntil`, `muted`, `presetId`, `icon`(Base64로 적은 PNG나 JPEG, `null`이면 지운다) |
| `DELETE /api/games/{id}` | 게임과 그 숙제 삭제 |
| `POST /api/games/{id}/move` | `{"index":0}` |
| `GET /api/games/{id}/icon` | 올린 아이콘 그림. State의 `icon`을 `?v=`로 붙이면 브라우저가 오래 보관한다. 없으면 400 |
| `POST /api/games/{id}/codes` | `{"code":"GIFT2026","used":true}`. 리딤코드를 썼다고 적거나 `false`로 되돌린다 |
| `POST /api/games/{id}/stamina`, `DELETE /api/games/{id}/stamina` | `{"count":120,"max":240,"seconds":360}`. 게임에서 본 행동력을 적거나 지운다. 적지 않은 값은 지금 것이나 알려진 것을 쓴다 |

### 숙제

| 메서드와 경로 | 본문 및 응답 |
|---|---|
| `POST /api/games/{id}/tasks`, `PATCH /api/tasks/{id}` | 예시 `{"name":"주간 보스","kind":"Weekly","optional":true,"target":3}`. 추가 옵션은 `resetTimeOverride`, `biweeklyAnchor`, `resetWeekday`, `resetDay`, `cutoffMinutes`, `startDate`, `endDate`, `endTimeOverride`, `sourceKey`, `sourceUrl`, `video`, `note` |
| `POST /api/tasks/{id}/move` | `{"index":0}`. 중요 또는 부가 목록 안의 순서 |
| `DELETE /api/tasks/{id}` | 숙제 삭제. State에 `removed: [{gameId,index,task}]`를 붙여 반환 |
| `POST /api/tasks/restore` | `{"removed":[…]}`. 위의 `removed`를 그대로 보내면 원래 자리에 새 ID로 되살린다 |

### 일정

| 메서드와 경로 | 본문 및 응답 |
|---|---|
| `POST /api/events` | `events-import`와 같은 본문. State에 처리 결과 `import`를 붙여 반환 |
| `POST /api/events/templates` | **관리자.** 같은 본문을 템플릿의 이벤트로 넣거나 고친다. 게임은 `preset`으로만 정한다. State가 아니라 `{created,updated,unchanged,items,skipped}`를 반환 |
| `POST /api/tasks` | `tasks-import`와 같은 본문. State에 처리 결과 `import`를 붙여 반환 |
| `POST /api/tasks/templates` | **관리자.** 같은 본문을 템플릿의 숙제로 넣거나 고친다. 게임은 `preset`으로만 정한다. `{created,updated,unchanged,items,skipped}`를 반환 |
| `DELETE /api/events/ended` | 끝난 시즌 숙제를 모두 삭제. 보관한 게임의 것은 남긴다. 선택적으로 `?gameId=…`. State에 `removed`를 붙여 반환 |

### 템플릿에서 가져오기

| 메서드와 경로 | 본문 및 응답 |
|---|---|
| `POST /api/presets/{presetId}` | 프리셋으로 게임 추가. 이미 있으면 400. `{"tasks":["숙제 이름",…]}`를 보내면 고른 숙제만 넣고, 게임이 이미 있으면 빠진 숙제만 더한다 |
| `POST /api/games/{id}/dismiss` | 템플릿의 새 숙제 알림을 치운다 |
| `POST /api/upgrade` | 횟수 프리셋 반영. 선택적으로 `?gameId=…` |

### 템플릿 고치기

모두 관리자만 부를 수 있다. 이미 가져간 게임에 어떤 영향을 주는지는 [홈 서버의 템플릿 고치기](SERVER.md#템플릿-고치기)에 있다.

| 메서드와 경로 | 본문 및 응답 |
|---|---|
| `POST /api/presets` | 새 템플릿. `{"name":"별빛 여행","resetTime":"05:00","tasks":[{"name":"주간 보스","kind":"Weekly","target":3}]}` 또는 내 게임을 올리는 `{"gameId":"…","gameRevision":12,"eventKeys":[]}`. 이벤트 공개 범위는 [템플릿 고치기](SERVER.md#템플릿-고치기) 참고 |
| `PATCH /api/presets/{presetId}`, `DELETE /api/presets/{presetId}` | 고칠 수 있는 것은 `name`, `resetTime`, `weeklyResetDay`, `monthlyResetTime`, `biweeklyAnchor`, `note`. 삭제는 204 |
| `POST /api/presets/{presetId}/move`, `POST /api/presets/{presetId}/tasks/{taskId}/move` | `{"index":0}` |
| `POST /api/presets/{presetId}/tasks` | 숙제를 더한다. `name`, `kind`, `optional`, `target`(1~999), `resetTimeOverride`, `biweeklyAnchor`, `resetWeekday`, `resetDay`, `cutoffMinutes`, `sourceUrl`, `video`, `note` |
| `PATCH /api/presets/{presetId}/tasks/{taskId}`, `DELETE /api/presets/{presetId}/tasks/{taskId}` | 템플릿의 숙제를 고치거나 뺀다. ID는 템플릿의 `tasks[].id`이고 이름을 바꿔도 그대로다. 마지막 하나는 뺄 수 없다 |
| `POST /api/presets/{presetId}/events`, `PATCH /api/presets/{presetId}/events/{key}`, `DELETE /api/presets/{presetId}/events/{key}` | 이벤트 하나를 더하거나 고치거나 뺀다. `{"sourceKey":"ev-winter","name":"겨울 이벤트","startDate":"2026-12-17","endDate":"2027-01-07"}`. 추가 옵션은 `resetTimeOverride`, `endTimeOverride`, `optional`, `target`, `sourceUrl`, `video`, `note`. `key`는 `sourceKey`를 URL에 맞게 인코딩한다 |
| `POST /api/presets/{presetId}/codes`, `DELETE /api/presets/{presetId}/codes/{code}` | 리딤코드를 적거나 지운다. `{"code":"GIFT2026","rewards":"젬 ×100","expires":"2026-12-31","url":null,"verified":false}`. `expires`는 쓸 수 있는 마지막 날이다. `verified`의 기본은 `true`이고, 공식 공지에서 본 것이 아니면 `false`로 보낸다. 서버가 모은 코드는 지울 수 없다 |
| `GET /api/codes/status` | [리딤코드를 모으는 곳](SOURCES.md#리딤코드)마다 마지막으로 읽은 결과 `{sources:[{preset,site,count,checkedAt,succeededAt,error}]}`. `site`는 주소에서 사이트 이름만 남긴 것이다. 실패하면 `error`에 까닭이 있고 전에 모은 코드를 그대로 쓴다. 모으지 않으면 빈 배열 |

### 알림과 달력 구독

| 메서드와 경로 | 본문 및 응답 |
|---|---|
| `GET /api/notifications`, `PATCH /api/notifications` | 이 계정의 [외부 알림](SERVER.md#외부-알림) 설정 `{enabled,target:{kind,hint}\|null,resetMinutes,stamina,staminaMinutes,codes,lastSentAt,lastError}`. PATCH는 적은 항목만 고친다. `{"target":{"kind":"ntfy","url":"https://ntfy.sh/주제"},"resetMinutes":60}`. 저장한 주소와 토큰은 돌려주지 않는다 |
| `DELETE /api/notifications` | 받는 곳을 지우고 알림을 끈다. 204 |
| `POST /api/notifications/test` | 지금 한 번 보내 본다. 204. 받는 곳이 거부하거나 답하지 않으면 502, 10초 안에 다시 부르면 429, 서버가 `HW_NOTIFY=off`면 403 |
| `GET /api/calendar` | [달력 구독](SERVER.md#달력-구독) 주소를 만든 때 `{issuedAt}`. 만들지 않았으면 null |
| `POST /api/calendar`, `DELETE /api/calendar` | 주소 `{url}`을 새로 만들거나 끊는다(204). 새로 만들면 전의 주소는 못 쓴다. 주소는 이 답에서만 볼 수 있다 |
| `GET /api/calendar.ics?token=…` | 로그인 없이 읽는 iCalendar 일정. `&gameId=…`로 한 게임만, `&undone=true`로 안 끝낸 것만. 토큰이 틀리면 401 |

### 위젯

| 메서드와 경로 | 본문 및 응답 |
|---|---|
| `GET /api/widget` | 내려받을 수 있는 PC 위젯 `{version,size,sha256}`. 해시는 주소를 붙이기 전의 것이라 받은 파일의 앞 `size`바이트로 견준다. 올려 둔 것이 없으면 404 |
| `GET /api/widget/download` | 그 실행 파일. `HomeworkWidget.exe`라는 이름으로 준다. 파일 끝에 지금 접속한 주소를 붙이므로(`crates\core\src\origin.rs`) 올려 둔 파일과 해시가 다르다 |
| `GET /api/sync[?wait=12]` | 원본 게임 스냅샷 `{serverId,revision,games,periods,notes,videos,icons,pauses,endTimes,resetDays,noteFlags,pauseUntil,cutoffs,templates}`. 대기는 state와 같은 규칙 |
| `POST /api/sync` | Core 클라이언트 전용 `{basis:{serverId,games},games,requestId?,prior?}`. 본문은 16MB까지. 첫 연결은 basis가 null. 병합 후 원본 스냅샷 반환 |

상태와 원본 스냅샷의 용도가 다르므로 `State`를 `/api/sync`로 전송하지 않는다.

## State

```json
{
  "accountId": "example-account", "revision": 12,
  "now": "2026-12-20T04:30:00+09:00",
  "templates": "3f9a0c1d2e4b5a67", "admin": false,
  "games": [{
    "id": "g", "name": "은하 탐험대", "presetId": "galaxy", "paused": false, "pausedUntil": null, "muted": false,
    "resetTime": "04:00", "weeklyResetDay": "Monday", "monthlyResetTime": null, "biweeklyAnchor": null,
    "done": 0, "total": 1,
    "nextDailyReset": "2026-12-21T04:00:00+09:00", "newTasks": [],
    "codes": [{"code": "GIFT2026", "rewards": "", "verified": false, "used": false, "expiresAt": null, "url": "https://example.com/gift", "source": null}],
    "codeHelp": "설정 → 계정 → 교환 코드",
    "stamina": {"count": 100, "max": 135, "seconds": 360, "fullAt": "2026-12-20T08:00:00+09:00", "saved": 90, "at": "2026-12-20T03:30:00+09:00"},
    "staminaKind": {"label": "에너지", "max": null, "seconds": 360, "spends": [12, 24, 36]},
    "icon": null,
    "tasks": [{
      "id": "t", "name": "유적 탐험", "kind": "Weekly", "kindLabel": "주간",
      "optional": false, "target": 3, "count": 1, "done": false,
      "nextReset": "2026-12-21T04:00:00+09:00", "ownReset": true, "resetTimeOverride": null, "endTimeOverride": null, "biweeklyAnchor": null, "resetWeekday": null, "resetDay": null, "cutoffMinutes": null, "deadline": null, "pastCutoff": false,
      "active": true, "dueToday": true, "daysLeft": null, "endingSoon": false, "startsAt": null, "endsAt": null, "reversed": false, "key": null, "url": null, "video": null, "note": null
    }]
  }]
}
```

`State`는 저장 순서를 유지한다. 날짜 계산과 횟수 만료는 서버가 처리한다. 데이터가 실제로 바뀔 때와 초기화 경계를 지날 때 버전(`revision`)이 증가한다.

| 항목 | 뜻 |
|---|---|
| `templates` | 템플릿의 버전. 달라지면 `GET /api/presets`를 다시 읽는다 |
| `admin` | 템플릿을 고칠 수 있는 계정인지 |
| `games[].paused` | 보관한 게임. 목록에 그대로 들어 있으므로 오늘의 합계에서는 빼고 센다 |
| `games[].pausedUntil` | 쉬는 게임이 저절로 돌아오는 날. 쉬지 않거나 정하지 않았으면 null |
| `games[].muted` | 알림을 끈 게임 |
| `games[].done`, `games[].total` | 완료 수와 총수. 중요 숙제 기준이다 |
| `games[].nextDailyReset` | 일일 숙제 중 가장 빠른 초기화. 일일 숙제가 없으면 게임 기본 시각이다 |
| `games[].newTasks` | 그 게임에 알릴 새 숙제의 이름 |
| `games[].codes` | 지금 쓸 수 있는 리딤코드. 이미 쓴 것도 들어 있다 |
| `games[].codes[].url` | 웹에서 넣는 https 페이지. 없으면 null |
| `games[].codes[].source` | 서버가 모아 온 사이트의 이름. 관리자가 적은 것이면 null |
| `games[].codeHelp` | 게임 안에서 코드를 넣는 곳. 알려진 것이 없으면 null |
| `games[].stamina` | `count`는 지금 값, `saved`와 `at`은 적은 값과 때. 적지 않았으면 null |
| `games[].staminaKind` | 그 게임에서 부르는 이름과 알려진 값, 한 번에 쓰는 양(`spends`). 행동력이 없는 게임이면 null |
| `games[].icon` | 올린 아이콘의 버전. 그림은 `GET /api/games/{id}/icon`에서 받는다 |
| `tasks[].nextReset` | 다음 초기화. 기간 없는 시즌은 null |
| `tasks[].ownReset` | 게임의 일일 초기화를 그대로 따르는 일일 숙제만 false |
| `tasks[].resetTimeOverride` | 그 숙제만 따로 둔 초기화 시각(시즌은 시작 시각). 게임 설정을 따르면 null |
| `tasks[].endTimeOverride` | 시즌이 끝나는 시각. 시작 시각과 같으면 null |
| `tasks[].resetWeekday`, `tasks[].resetDay` | 그 숙제만 따로 둔 주간 초기화 요일과 월간 초기화 날짜. 없으면 null |
| `tasks[].cutoffMinutes`, `tasks[].deadline`, `tasks[].pastCutoff` | 초기화 전 입장 마감 시간(분), 마감 시각, 마감 후 초기화 대기 여부 |
| `tasks[].lastRequestId` | 지금 횟수를 적은 요청의 `requestId`. 다른 기기나 버튼이 바꿨으면 생략된다 |
| `tasks[].dueToday` | 오늘까지 해야 하는 숙제인지. 완료 여부와 무관하다 |
| `tasks[].daysLeft` | 진행 중이고 종료일이 있는 시즌 숙제의 남은 날(마지막 날 0). 그 외에는 null |
| `tasks[].endingSoon` | `daysLeft`가 6 이하인지. 완료 여부와 무관하다 |
| `tasks[].reversed` | 시작하기 전에 끝나서 달력에 올리지 않는 일정인지 |
