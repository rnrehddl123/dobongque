# 홈 서버

PC 위젯과 휴대폰이 같은 목록을 쓰게 하는 서버다. 먼저 [Docker로 설치](#docker로-설치)하고, 띄운 뒤에 [계정](#계정과-암호화), [템플릿](#템플릿-고치기), [알림](#외부-알림), [달력 구독](#달력-구독)을 정한다. 리딤코드와 일정을 모으는 방법은 [따로](SOURCES.md) 있다.

서버가 연결된 상태에서 여러 기기를 한 번에 바꾸려면 [HTTP API](API.md)를 사용한다. CLI는 PC의 파일을 수정한다. 위젯이 실행 중이면 다음 동기화에서 그 변경이 서버에도 전달된다. 서버의 파일은 버전과 삭제 기록이 있는 암호화된 전용 형식이다. 여기에 `dq --data`를 사용하거나 PC 파일을 덮어쓰지 않는다.

## Docker로 설치

Docker Engine과 Compose v2가 있는 x86_64 리눅스 호스트를 기준으로 한다. 이미지에는 정적으로 묶은 실행 파일 하나만 들어 있고 셸이 없다. 서버 인스턴스는 하나만 실행한다. 종료 신호(SIGTERM, Ctrl+C)를 받으면 새 연결을 받지 않고, 처리하던 요청은 5초까지 기다린 뒤 끝난다.

1. 호스트에서 `sudo install -d -m 755 /opt/containers/dobongque`를 실행한다. 이 경로에 저장소의 `Cargo.toml`, `Cargo.lock`, `crates/`, `web/`, `Dockerfile`, `.dockerignore`, `compose.yaml`, `.env.example`을 같은 구조로 복사한다. `target/`, 기존 `.env`와 개인 데이터는 복사하지 않는다.
2. 처음 설치할 때만 다음 명령을 실행한다. root 셸을 기준으로 한다. `.env`가 있으면 새로 생성하지 않는다.

```sh
cd /opt/containers/dobongque
umask 077
install -d -m 700 -o 1654 -g 1654 data
if [ ! -e .env ]; then
  key=$(openssl rand -hex 32) || exit 1
  sed "s/^DQ_DATA_KEY=.*/DQ_DATA_KEY=$key/" .env.example > .env
  unset key
fi
chmod 600 .env
docker compose config --quiet
docker compose build
docker compose run --rm dobongque user add 아이디
docker compose up -d
docker compose ps
curl -fsS http://127.0.0.1:8080/health
```

3. `docker compose ps`에서 `healthy`를 확인한다. `/health`는 공개 상태 확인용이며 `{"status":"ok"}`를 반환한다. `curl -i http://127.0.0.1:8080/api/state`는 인증 없이 401이어야 한다. 장애 시 `docker compose logs --tail=100 dobongque`로 점검한다.
4. `.env`의 키를 암호 관리자에 따로 보관한다. 키가 출력되는 `docker compose config` 결과를 공유하지 않는다.
5. 위젯의 트레이 메뉴 "서버 연결…"에 서버 주소, 아이디, 비밀번호를 넣는다. 계정이 비어 있으면 PC의 게임을 올리고, 계정에 게임이 있으면 서버의 것으로 바꾼다. 휴대폰에서는 같은 주소의 루트 페이지에 접속해 로그인한다.

### 설정

| `.env` 키 | 의미 |
|---|---|
| `DQ_DATA_KEY` | 필수. 64자리 16진수. 비어 있거나 저장된 데이터와 맞지 않으면 시작을 거부한다. **잃어버리면 데이터를 열 수 없다** |
| `DQ_BIND` | 기본 `127.0.0.1`. 호스트 내부에서만 접근 가능하다. 사설망에서 쓰려면 호스트의 LAN IP로 바꾼다. 이때 호스트 확인용 curl 주소도 해당 IP로 바꾼다 |
| `DQ_PORT` | 호스트 포트. 기본 8080, 컨테이너 내부 8080 |
| `DQ_DATA_PATH` | 호스트 데이터 디렉터리. 예제는 `/opt/containers/dobongque/data`. UID/GID 1654가 쓸 수 있어야 한다. 이 키를 생략하면 Compose의 `dobongque-data` 볼륨을 사용한다 |
| `DQ_TRUSTED_PROXY` | 기본 빈 값. TLS 프록시를 쓸 때 서버가 직접 보는 프록시 IP 한 개만 지정한다 |
| `DQ_SIGNUP` | 기본 켜짐. `off`면 웹에서 회원가입을 받지 않는다 |
| `DQ_CLIENT_PATH` | 웹에서 내려받을 위젯을 둔 호스트 폴더. 기본은 `compose.yaml` 옆의 `client`. 서버는 읽기만 한다 |
| `DQ_NOTIFY` | 기본 켜짐. `off`면 [외부 알림](#외부-알림)을 보내지 않는다. 계정이 정한 설정은 그대로 남는다 |

`.env`를 바꾼 뒤에는 `docker compose up -d`를 실행한다. 컨테이너 없이 직접 실행할 때는 `DQ_DATA_DIR`(기본 `server-data`), `DQ_LISTEN`(기본 `127.0.0.1:8080`), `DQ_DATA_KEY`, `DQ_TRUSTED_PROXY`, `DQ_NOTIFY`, `DQ_SIGNUP`, `DQ_CLIENT_DIR`(위젯을 둔 폴더) 환경 변수를 쓴다.

### HTTPS로 공개하기

**인터넷 공개 전 HTTPS를 먼저 구성한다.** 서버는 사설망과 VPN 밖에서 암호화하지 않은 HTTP로 들어온 요청을 403으로 막고, 위젯과 `dq.exe`도 그런 주소로 비밀번호와 토큰을 보내지 않는다. 공유기에서 8080을 인터넷에 직접 열지 않는다. 외부에서는 HTTPS 프록시의 443만 포워딩하거나 VPN을 쓴다. 공유기 포트를 열지 않고 공개하려면 Tailscale Funnel 같은 HTTPS 터널을 프록시로 두어도 된다. [OWASP 세션 보호 지침](https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html)

같은 호스트에 TLS 프록시를 둘 때는 다음 순서로 한다.

1. `DQ_BIND=127.0.0.1`을 유지하고 프록시가 `http://127.0.0.1:8080`으로 전달하게 한다. 프록시 읽기 시간 제한은 40초 이상으로 둔다.
2. 프록시가 원래 `Host`(비표준 포트 포함)를 유지하고 `X-Forwarded-Proto`와 `X-Forwarded-For`를 실제 스킴과 클라이언트 주소로 덮어쓰게 한다.
   - **두 헤더가 모두 없으면 프록시와 같은 주소에서 바로 온 요청으로 보고 HTTP도 받으므로**, 프록시가 두 헤더를 꼭 보내게 한다.
   - 둘 중 하나라도 있으면 프록시를 거친 요청으로 보고, 실제 주소를 알 수 없으면 사설망으로 봐주지 않는다.
3. `DQ_TRUSTED_PROXY`에 서버가 보는 프록시의 주소를 적는다. 서버는 지정된 프록시 한 홉만 신뢰한다. Docker 브리지에서 호스트 프록시의 주소는 브리지 게이트웨이로 보일 수 있다. `docker inspect --format '{{range .NetworkSettings.Networks}}{{.Gateway}}{{end}}' "$(docker compose ps -q dobongque)"`로 확인한다.
4. `docker compose up -d`를 실행하고 HTTPS 로그인 응답의 `Set-Cookie`에 `Secure`가 있는지 점검한다.

### 백업과 복구

백업에는 데이터 폴더와 `DQ_DATA_KEY`가 **모두** 필요하다. 키는 데이터와 다른 곳에 보관한다. 서버는 파일을 한 번에 바꿔 쓰므로 켜 둔 채로 복사해도 된다. `sessions.enc`는 로그인 정보라 뺀다.

```sh
cd /opt/containers/dobongque
install -d -m 700 backups
tar -C data -czf "backups/dobongque-$(date +%Y%m%d-%H%M%S).tgz" --exclude=sessions.enc --exclude=accounts.lock .
```

복구는 다음 순서로 한다. 예전 백업 이후의 삭제 기록도 되돌아간다.

1. 모든 위젯 동기화를 일시 중지하고 `docker compose stop dobongque`로 서버를 정지한다.
2. 현재 `data`를 먼저 백업해 비운 뒤 root로 `tar -C data -xzf backups/선택한파일.tgz`를 실행하면 소유자와 권한까지 돌아온다.
3. `docker compose up -d` 후 `/health`를 확인하고 다시 로그인한다. 재연결 전에 PC 쪽 미전송 편집을 확인한다.

### 업데이트

데이터와 `.env`를 유지하고 파일만 새로 복사해 `docker compose build --pull && docker compose up -d`를 실행한다. 위젯보다 [서버를 먼저 바꾼다](DESIGN.md#보내고-받기).

#### 2.12.0 이하에서 올라올 때

2.13.0에서 서비스와 환경 변수의 이름이 `homework`, `HW_*`에서 `dobongque`, `DQ_*`로 바뀌었다. 새 파일을 복사하기 **전에** 먼저 [백업](#백업과-복구)하고 옛 이름의 컨테이너를 내린다. 그대로 두면 포트를 계속 잡고 있다.

```sh
cd /opt/containers/homework
docker compose down
mv /opt/containers/homework /opt/containers/dobongque
cd /opt/containers/dobongque
sed -i -e 's/^HW_/DQ_/' -e 's#containers/homework/#containers/dobongque/#' .env
```

그다음 새 파일을 복사하고 빌드해서 켠다. `DQ_DATA_KEY`의 값은 바꾸지 않는다. 데이터 경로를 적지 않고 Compose 볼륨을 썼다면 `docker volume ls`로 옛 볼륨의 이름을 확인해 `compose.yaml`의 `dobongque-data:` 아래에 `name: 옛이름`을 적는다. 적지 않으면 빈 데이터로 시작한다. 내려받기 폴더의 위젯은 `DobongQue-버전.exe`라는 이름만 인식한다. 웹에서는 한 번 다시 로그인한다.

## 계정과 암호화

숙제는 계정마다 따로 저장한다. 계정은 웹의 "회원가입"에서 누구나 만들고, 관리는 아래 명령으로만 한다. 관리 화면은 두지 않는다. 명령은 서버가 켜져 있어도 되고 재시작할 필요도 없다.

```sh
docker compose run --rm dobongque user add 아이디       # 비밀번호를 만들어 한 번만 보여 준다
docker compose run --rm dobongque user list
docker compose run --rm dobongque user reset 아이디     # 비밀번호를 새로 만들고 모든 기기의 로그인을 끊는다
docker compose run --rm dobongque user admin 아이디     # 템플릿을 고칠 수 있게 한다. 빼려면 뒤에 --off
docker compose run --rm dobongque user remove 아이디    # 계정과 그 숙제를 지운다. 되돌릴 수 없다
```

- **가입**: 가입한 계정은 관리자가 아니다. 가입 요청은 한 시간에 한 주소에서 10번, 전체에서 30번까지 받고, 계정이 100개면 더 받지 않는다. `user add`에는 한도가 없다. 가입하면 서버 기록에 `가입: 아이디`가 남는다. 가입을 막으려면 `.env`에 `DQ_SIGNUP=off`를 적고 `docker compose up -d`를 실행한다.
- **비밀번호**: 명령의 결과는 `{"id":"…","password":"…"}` 같은 JSON이다. 비밀번호가 들어 있으므로 기록이나 대화에 남기지 않는다. 받은 사람이 웹의 `⋯` 메뉴 "비밀번호 바꾸기"에서 바꾼다. 바꾸면 다른 기기의 로그인이 모두 끊긴다. 비밀번호를 잊은 사람은 `user reset`으로 새로 만들어 준다.
- **글자**: 아이디는 영문이나 숫자로 시작하는 2\~32자이며 그 뒤에는 `.`, `_`, `-`도 쓴다. 대소문자를 구분하지 않는다. 비밀번호는 8\~128자다.

### 데이터 폴더

| 파일 | 내용 |
|---|---|
| `accounts.enc` | 계정. 비밀번호는 Argon2id 해시만 남긴다 |
| `sessions.enc` | 로그인. 토큰은 해시만 남긴다 |
| `user-*.enc` | 계정마다의 숙제 |
| `templates.enc`, `templates_log.enc`, `codes.enc` | 템플릿, 템플릿 변경 기록, 리딤코드 |
| `notify-*.enc` | 알림을 받는 곳 |
| `calendars.enc` | 달력 주소의 해시 |
| `sources.json` | [리딤코드를 모을 곳](SOURCES.md#리딤코드). 사람이 고치는 파일이라 암호화하지 않는다 |

`.enc` 파일은 `DQ_DATA_KEY`로 암호화한다(XChaCha20-Poly1305). 파일을 옮기거나 한 바이트라도 바꾸면 열리지 않는다. 암호화는 디스크나 백업이 새는 경우를 막는다. 키를 가진 서버 관리자는 내용을 열 수 있다.

## 템플릿 고치기

템플릿은 서버의 `templates.enc`에 있고 관리자 계정(`user admin 아이디`)만 고친다. 웹 화면이나 [API](API.md#템플릿-고치기)로 고친다. 위젯이 관리자 계정으로 연결된 PC에서는 토큰을 다룰 필요 없이 `dq.exe api`를 쓴다.

```powershell
.\dq.exe api --path /api                    # 모든 주소, 본문의 보기, 항목 설명
.\dq.exe api --path /api/presets/harbor     # 템플릿 하나. tasks[].id가 숙제 ID다
Set-Content -Encoding utf8 body.json '{"name":"새 던전","kind":"Weekly","target":2}'
.\dq.exe --dry-run api --method POST --path /api/presets/harbor/tasks --file body.json   # 보내지 않고 확인
.\dq.exe api --method POST --path /api/presets/harbor/tasks --file body.json
```

**고친 것이 가는 곳**

- 이미 가져간 게임은 새로 더한 숙제를 알리고, 템플릿 숙제의 노트·영상 링크가 바뀌면 사용자가 직접 고치지 않은 항목에 함께 반영된다. 반영에 실패한 계정은 `templates_log.enc` 기록을 바탕으로 다음 저장이나 열기 때 이어서 반영한다. 이름은 지우고 다시 만들지 말고 `PATCH`로 바꾼다. 그래야 전의 이름을 `formerNames`에 남겨 새 숙제로 알리지 않는다.
- 위젯은 받은 템플릿을 `data.json` 옆의 `data.templates.json`에 두고 연결이 끊겨도 쓴다. 켤 때마다 한 번은 새로 받고, 그 뒤에는 버전이 달라질 때만 받는다. `dq.exe`의 `presets`와 `preset-add`도 이 파일을 읽는다. 손으로 고치지 않는다. 연결된 적이 없으면 `presets.rs`의 것을 쓴다.
- 관리자가 처음 고칠 때까지는 `crates\core\src\presets.rs`의 것을 쓴다. 한 번 고친 뒤에는 이 파일을 바꿔 배포해도 서버의 템플릿은 그대로다.
- `upgrade`는 항상 `presets.rs`만 본다. 거기서 횟수 숙제인 이름을 템플릿에서 1회로 낮추면 위젯이 시작할 때 다시 횟수로 바뀐다. 그럴 때는 이름도 바꾼다.

**내 게임, 이벤트, 리딤코드 올리기**

- 내 게임을 올리려면 `POST /api/presets`에 `{"gameId":"…","gameRevision":12,"eventKeys":[]}`처럼 보낸다. `gameRevision`은 미리 본 State의 `revision`이며 달라지면 412다. 템플릿은 이름 첫 글자로 보인다. 내 게임에 올린 아이콘은 템플릿으로 올려도 따라가지 않는다.
- `eventKeys`에 고른 키를 적으면 해당 일정의 노트와 링크까지 공개한다. 빈 배열은 일정을 빼며, **생략하면 구버전 호환을 위해 키와 종료일이 있는 일정도 함께 공유한다.** 웹에서는 기본으로 아무 일정도 선택하지 않는다. 키가 없는 일정은 올리지 않는다.
- 이벤트는 `events-import`와 같은 파일을 `POST /api/events/templates`로 보내 한꺼번에 넣거나 고친다. 종료일이 있어야 하고, 이미 끝난 것은 `skipped`로 돌려준다. 내 목록은 따로 `events-import`로 넣거나 새 숙제 알림에서 가져온다. 다른 달력의 `.ics` 파일에서 고르는 방법은 [일정](SOURCES.md#일정)에 있다.
- 리딤코드는 웹의 "템플릿 고치기"에서 적는다. 구독용으로 공개된 목록이 있으면 [`sources.json`](SOURCES.md#리딤코드)에 적어 서버가 한 시간마다 모으게 한다.

## 외부 알림

위젯이 꺼져 있어도 서버가 계정마다 정한 한 곳으로 알림을 보낸다(`crates\server\src\notify.rs`). 웹의 "휴대폰 알림"이나 `PATCH /api/notifications`로 정한다. 1분마다 확인하고 다음 세 가지를 보낸다. 규칙은 위젯과 같은 `crates\core\src\alerts.rs`에 있다.

| 설정 | 보내는 때 |
|---|---|
| `resetMinutes` | 안 한 중요 숙제가 초기화되거나 입장 마감되기 몇 분 전(0~1440). 게임과 마감·초기화 시각마다 한 번. 이미 마감된 숙제는 빼며, 기본 60, 0이면 끔 |
| `stamina`, `staminaMinutes` | 행동력이 가득 찼을 때와 그 몇 분 전. 기본 켜짐, 60. `staminaMinutes`가 0이면 가득 찼을 때만 |
| `codes` | 내 게임의 안 쓴 새 리딤코드. 기본 켜짐 |

받는 곳(`target`)은 다음 가운데 하나다.

| 받는 곳 | `target` |
|---|---|
| 디스코드 | `{"kind":"discord","url":"웹훅 주소"}` |
| 텔레그램 | `{"kind":"telegram","token":"봇 토큰","chat":"대화 ID나 @채널"}` |
| ntfy | `{"kind":"ntfy","url":"https://ntfy.sh/주제"}` |

- 디스코드와 텔레그램은 공식 주소로만, ntfy는 직접 띄운 서버도 되지만 인터넷에서 접속되는 https 주소만 받는다. 사설망, 루프백 주소는 저장할 때와 보내기 직전에 이름을 찾은 결과로 막고 리다이렉트는 따라가지 않는다.
- 주소와 토큰은 `notify-*.enc`에만 있다. API, 웹 화면, 서버 기록에는 `디스코드 웹훅 …5678`처럼 가린 것만 나온다. 기록이나 대화에 원문을 남기지 않는다.
- 같은 일은 한 번만 보내고 보낸 기록은 48시간 둔다. 받는 곳을 정하거나 끈 것을 켜면 그때부터의 일만 알린다. 기준 시각은 행동력과 리딤코드가 따로라서 한쪽을 켜도 다른 쪽이 기다리던 알림은 남는다.
- 하나를 보낼 때마다 설정을 다시 읽으므로, 끊거나 주소를 바꾸거나 끈 뒤에는 전의 주소나 그 종류로 새로 보내지 않는다. 전 주소에서 실패한 것은 새 주소를 쉬게 하지 않는다.
- 보내지 못하면 간격을 늘려 다시 해 보고 까닭을 `lastError`에 적는다. 서버가 꺼져 있던 사이의 행동력은 6시간, 새 코드는 24시간까지 늦게라도 알린다.
- 보관하거나 알림을 끈 게임은 보내지 않는다. 복귀일을 정해 보관한 게임은 그날 00:00부터 다시 알린다. PC 위젯의 알림 설정과는 따로다. 둘 다 켜 두면 PC와 휴대폰에 각각 온다.
- 계정을 지우면 설정도 지운다. 서버 전체에서 끄려면 `DQ_NOTIFY=off`다.

## 달력 구독

구글 달력이나 휴대폰의 달력 앱이 일정을 읽기 전용으로 가져가는 주소다(`crates\server\src\feeds.rs`). 웹의 "달력 구독"이나 `POST /api/calendar`로 만든다.

- 달력 앱은 로그인할 수 없으므로 주소에 토큰이 들어 있고, **그 주소를 아는 사람은 누구나 일정을 볼 수 있다.** 비밀번호처럼 다루고 기록이나 대화에 남기지 않는다. 앞에 프록시를 두면 접속 기록에 주소가 남지 않는지 확인한다.
- 이 토큰으로는 일정을 읽기만 한다. 서버에는 해시만 있어 다시 보여 주지 못하며, 새로 만들거나 끊으면 전의 주소는 바로 못 쓴다.
- 진행 중이거나 예정인 일정만 주고, 시작하기 전에 끝나는 뒤집힌 일정은 뺀다. 보관한 게임은 `gameId`로 고를 때만 준다.
- PC에서는 `dq.exe events-export --ics 경로`로 같은 내용을 파일로 만든다.
