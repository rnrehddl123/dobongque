# 리딤코드와 일정 모으기

코드에는 **읽는 방법만 있고 읽을 곳은 없다.** 주소는 서버를 띄우는 사람이 적고, 적지 않으면 아무 데도 접속하지 않는다. 구독이나 연동에 쓰라고 공개된 형식만 읽는다.

| 하는 일 | 읽을 곳 | 결과 | 코드 |
|---|---|---|---|
| [리딤코드 모으기](#리딤코드) | 서버의 `sources.json`에 적은 RSS나 JSON | 한 시간마다 새로 받아 템플릿에 붙인다 | `crates\server\src\collect.rs` |
| [다른 달력에서 일정 고르기](#일정) | 직접 받은 `.ics` 파일 | 후보만 보여 주고 저장하지 않는다 | `crates\core\src\candidates.rs` |
| [다른 형식의 목록](#다른-형식의-목록) | 내 스크립트가 만든 것 | 템플릿이나 내 목록에 넣는다 | `crates\core\src\import.rs`, [HTTP API](API.md) |

## 리딤코드

서버의 데이터 폴더에 `sources.json`을 두고 서버를 다시 켠다. 이 파일은 서버를 켤 때만 읽는다.

```json
{"codes":[
  {"preset":"harbor","format":"rss","url":"https://example.com/harbor/codes/feed.xml"},
  {"preset":"galaxy","format":"json","url":"https://example.com/galaxy.json"}
]}
```

```sh
cd /opt/containers/dobongque
install -m 600 -o 1654 -g 1654 sources.json data/sources.json   # 컨테이너의 사용자가 읽을 수 있어야 한다
docker compose restart dobongque
```

| 항목 | 내용 |
|---|---|
| `preset` | 코드를 붙일 템플릿의 ID. 템플릿 하나에 한 곳만 적는다 |
| `format` | `rss` 또는 `json` |
| `url` | `https` 주소. 아이디와 비밀번호가 든 주소는 받지 않는다 |

파일을 잘못 적으면 서버가 켜지지 않고 까닭을 기록에 남긴다. 이 파일은 암호화하지 않는다. 주소에 토큰이 있으면 비밀번호처럼 다룬다.

### 읽는 형식

**`rss`** 는 코드 목록을 구독용으로 내주는 RSS 2.0이다.

- 항목마다 `<guid>`가 `code:게임:코드` 모양이어야 한다.
- `<category>Unverified</category>`가 있으면 미확인으로 표시한다.
- `<description>`이 `Rewards: 젬 ×100. Source: 출처. Expires Jan 31, 2027, 15:59 UTC.` 모양이면 보상과 기한도 읽고, 기한은 한국 시각으로 바꾼다.

**`json`** 은 직접 관리하는 목록이다. 항목은 [`POST /api/presets/{presetId}/codes`](API.md#템플릿-고치기)와 같고 `code`만 꼭 있으면 된다. `expires`는 쓸 수 있는 마지막 날이다.

```json
{"codes":[{"code":"GIFT2026","rewards":"젬 ×100","expires":"2026-12-31","url":"https://example.com/redeem","verified":true}]}
```

### 모으는 규칙

- **읽는 때**: 서버를 켠 직후와 그 뒤 한 시간마다 읽는다. 한 곳에서 20초, 2MB, 코드 50개까지 받는다. 다른 주소로 보내는 답(리다이렉트)은 따라가지 않는다. 계정이나 숙제에 대한 것은 보내지 않는다.
- **실패와 바뀐 것**: 받지 못했거나 항목 하나라도 모양이 다르면 전에 모은 코드를 그대로 쓴다. 목록에서 사라진 코드와 기한이 지난 코드는 빠진다. 새 코드는 다른 코드처럼 [한 번 알린다](SERVER.md#외부-알림).
- **관리자가 적은 코드**가 먼저다. 같은 코드가 양쪽에 있으면 적은 대로 보이고, 한쪽에서라도 확인했으면 확인한 것으로 본다. 모은 코드는 하나씩 지울 수 없다. `sources.json`에서 그곳을 빼고 서버를 다시 켜면 거기서 모은 코드가 모두 지워진다.
- **출처**: 모은 코드가 있으면 위젯과 웹의 목록 아래에 `코드 출처: example.com`이 붙는다.
- **수집 상태**: 웹의 "템플릿 고치기" → "리딤코드 수집 상태"나 `GET /api/codes/status`에서 곳마다 마지막으로 읽은 때와 실패한 까닭을 본다(관리자). 주소에 토큰이 들어 있을 수 있으므로 화면에는 사이트 이름만 보이고, 서버 기록에도 주소를 남기지 않는다.

## 일정

기간이 틀리면 숙제를 놓치므로 저절로 넣지 않는다. 받아 둔 `.ics` 파일에서 후보를 보고, 공지와 견준 것만 넣는다.

```powershell
$found = (.\dq.exe events-read --ics 받은달력.ics --preset harbor --category 'Harbor,Event' | ConvertFrom-Json).result
$found.events | Format-Table key, name, start, startTime, end, endTime, url
$found.skipped                                     # 읽지 못한 일정과 까닭
$picked = @($found.events | Where-Object key -in 'ev-winter', 'ev-gift')
ConvertTo-Json -Depth 5 @{ events = $picked } | Set-Content -Encoding utf8 events.json
.\dq.exe --dry-run events-import --file events.json
.\dq.exe events-import --file events.json          # 내 목록에
.\dq.exe api --method POST --path /api/events/templates --file events.json   # 관리자는 템플릿에
```

- `--category`에 적은 분류가 모두 붙은 일정만 고른다. 대소문자까지 같아야 하고, 달력에 있는 분류는 `categories`에 나온다. PowerShell에서는 쉼표가 있으면 따옴표로 묶는다.
- 세계시(UTC)와 한국 시각을 읽어 한국 시각으로 적는다. 시간대가 없으면 한국 시각으로 본다. 되풀이되거나 취소된 일정, 다른 시간대, `DURATION`으로 적은 기간은 넣지 않고 `skipped`에 까닭을 적는다. 이미 끝난 것은 `ended`에 수만 센다.
- 끝나는 때가 적혀 있지 않은 일정에는 `end`가 없다. 공지를 보고 채운다. 템플릿에 넣을 때는 꼭 있어야 한다.
- 키는 달력에 적힌 UID다. 달력을 새로 받아 다시 넣어도 늘지 않고 바뀐 것만 고친다. 넣는 파일의 항목은 [이벤트 달력](CLI.md#이벤트-달력)에 있다.

## 다른 형식의 목록

문서가 있는 API처럼 형식이 다른 곳은 그것을 읽는 스크립트를 따로 만들고 결과만 넘긴다. 이 저장소는 고치지 않아도 된다.

- 결과를 위의 `json` 형식으로 만들어 HTTPS로 내주고, 그 주소를 `sources.json`에 적는다.
- 관리자로 로그인한 위젯이 있는 PC에서는 `dq.exe api`로 보내도 된다. 코드는 `POST /api/presets/{presetId}/codes`로 하나씩, 일정은 `POST /api/events/templates`로 한꺼번에 보낸다.

널리 쓰이는 공개 형식이면 `collect.rs`의 `Format`에 이름을 더하고 `Format::read`에서 읽는다. 이 함수는 받은 글만 다루므로 인터넷 없이 시험한다. 모르는 모양은 빈 목록이 아니라 오류로 돌려준다. 그래야 전에 모은 코드가 남는다. 시험에는 가상의 게임과 `example.com`을 쓴다.

## 읽을 곳을 고를 때

주소를 적기 전에 그 사이트에서 다음 세 가지를 본다. 약관과 형식은 바뀌므로 읽기에 자꾸 실패할 때도 다시 본다.

1. **구독이나 연동에 쓰라고 안내하는 주소인가.** RSS, iCalendar, 문서가 있는 API가 여기에 든다.
2. **이용약관이 자동으로 읽는 것을 막지 않는가.** 사전 허락이 필요한 곳이면 먼저 받는다.
3. **다른 사람에게 보여도 되는가.** 모은 코드는 서버의 모든 계정에 보인다.

`rss` 형식의 예로 [GachaFans](https://gachafans.com/feeds)가 있다. 게임마다 `https://gachafans.com/<게임>/codes/feed.xml`을 RSS 리더나 봇에 넣으라고 안내한다. [약관](https://gachafans.com/legal/terms/global)은 지나친 부하를 주거나 접근 제한을 우회하는 자동 요청과 허락 없는 대량 추출을 금지한다(2026-12-31 확인). 이 프로그램과 관계없는 사이트이고, 주소와 조건은 언제든 바뀔 수 있다.

## 넣지 않은 것

| 넣지 않은 것 | 까닭 |
|---|---|
| 게시판, 카페, 커뮤니티의 글을 모으는 기능 | 자동 수집을 약관으로 금지하거나 사전 허락을 받게 하는 곳이 있다. 글의 권리도 쓴 사람에게 있다 |
| 웹 페이지(HTML)에서 글을 뽑아내는 기능 | 구독용으로 내준 것이 아니고 약관으로 막는 곳이 있다. 모양이 바뀌면 틀린 코드나 기간을 읽는다 |
| 앱이나 웹이 안에서만 쓰는 주소를 부르는 기능 | 밖에서 쓰라고 공개한 것이 아니라 이용 조건을 알 수 없다 |
| 게임 파일에서 꺼낸 데이터 | 게임사의 저작물이다 |
| 특정 게임이나 사이트의 주소 목록 | 약관과 주소가 바뀌고, 써도 되는지는 띄우는 사람이 확인해야 한다 |
