# 도봉퀘 (DobongQue)

모바일 게임의 일일·주간·월간 숙제와 남은 시간을 한눈에 보여 주는 Windows 위젯입니다. 휴대폰에서도 보고 싶으면 직접 띄우는 홈 서버를 붙여 여러 기기에서 같은 목록을 쓸 수 있습니다. 모두 Rust로 만들었습니다.

*A Windows desktop widget (with an optional self-hosted server and mobile web UI) for tracking daily, weekly and monthly tasks across mobile games. The UI is available in Korean and English; the documentation is in Korean.*

<p>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/banner-light.svg">
  <img src="docs/images/banner-light.svg" width="880" alt="도봉퀘: 오늘 할 게임 숙제를 한눈에. 연필과 숙제 두루마리를 든 도봉산 마스코트가 웃고 있습니다.">
</picture>
</p>

| 오늘 모아보기 | 게임별 숙제 | 일정 달력 | 밝은 테마 |
|---|---|---|---|
| ![오늘 할 숙제를 모아 본 화면](docs/images/today.png) | ![게임 하나의 숙제 목록](docs/images/game.png) | ![이벤트 달력](docs/images/calendar.png) | ![밝은 테마](docs/images/light.png) |

그림 속 게임은 모두 가상입니다. 이 프로그램은 특정 게임이나 게임사와 관계가 없습니다.

## 할 수 있는 일

- **숙제 관리**: 일일, 주간, 격주, 월간, 기간이 있는 시즌 숙제. 게임과 숙제마다 초기화 시각을 따로 정합니다.
- **오늘 모아보기**: 오늘 안에 해야 하는 것만 급한 게임부터 보여 줍니다.
- **일정 달력**: 이벤트 기간을 막대로 보고, `.ics` 파일이나 구독 주소로 다른 달력 앱에 보냅니다. 다른 달력의 `.ics` 파일에서 [일정을 골라 넣을](docs/SOURCES.md#일정) 수도 있습니다.
- **행동력**: 본 값을 한 번 적으면 가득 차는 때를 계산해 미리 알려 줍니다.
- **리딤코드**: 서버 관리자가 적거나 [구독용 목록에서 모은](docs/SOURCES.md#리딤코드) 코드를 모두가 보고, 썼는지 표시합니다.
- **숙제 매크로**: 숙제에 이 PC의 프로그램이나 스크립트를 걸어 위젯에서 돌리고, 성공하면 저절로 체크합니다. [연결하는 방법](docs/MACROS.md)
- **알림**: PC는 트레이, 휴대폰은 디스코드·텔레그램·ntfy로 받습니다.
- **동기화**: 홈 서버에 연결하면 PC와 휴대폰이 같은 목록을 씁니다. 연결이 끊겨도 위젯은 그대로 쓸 수 있습니다.
- **명령줄 도구 `dq.exe`**: 모든 명령이 JSON으로 답해서 스크립트로 다루기 쉽습니다.

서버 없이 위젯만 써도 됩니다. 이때 데이터는 `%APPDATA%\DobongQue\data.json`에만 저장됩니다.

## 설치

[Releases](../../releases/latest)에서 `DobongQue-버전.exe`를 받아 원하는 폴더에 두고 실행합니다. Windows 11(64비트)에서 확인했고, 관리자 권한은 필요 없습니다. 윈도우를 켤 때 함께 실행하려면 트레이 메뉴에서 고릅니다.

코드 서명이 없어서 "Windows의 PC 보호" 화면이 뜰 수 있습니다. 그때는 **추가 정보**를 누르고 **실행**을 누르면 됩니다.

- `dq.exe`는 명령줄 도구입니다. 위젯과 같은 버전을 쓰세요. [사용법](docs/CLI.md)
- 홈 서버는 이 저장소를 받아 Docker로 띄웁니다. [설치 방법](docs/SERVER.md)
- 글꼴 Pretendard가 없으면 처음 켤 때 받을지 묻습니다.

## 내 게임 넣기

처음 들어 있는 `은하 탐험대`, `달빛 항구`, `오늘의 퍼즐`은 쓰는 법을 보여 주는 가상의 예시입니다. 실제로 하는 게임은 다음 중 편한 방법으로 넣으세요.

1. **위젯이나 웹에서 직접 추가**: 게임 추가 창에서 이름과 초기화 시각을 적고 숙제를 더합니다. 아이콘 그림도 올릴 수 있습니다.
2. **서버의 템플릿으로 올리기**: 관리자 계정이 웹에서 올리면 그 서버의 모든 계정이 골라 쓸 수 있습니다.
3. **소스에 넣기**: [`presets.rs`](crates/core/src/presets.rs)의 목록을 고치고 다시 빌드합니다. 행동력의 이름과 최대치는 [`stamina.rs`](crates/core/src/stamina.rs), 코드를 넣는 곳은 [`codes.rs`](crates/core/src/codes.rs)에 있습니다. 예시 게임을 기준으로 쓴 테스트가 있으므로, 예시를 지우면 테스트도 함께 고쳐야 합니다.

리딤코드를 모아 올 주소도 들어 있지 않습니다. 구독이나 연동용으로 공개된 목록의 주소를 [직접 적으면](docs/SOURCES.md#리딤코드) 서버가 한 시간마다 읽어 옵니다.

게임 아이콘과 그림은 각 게임사의 저작물입니다. 포크한 저장소나 배포 파일에 넣을 때는 사용 조건을 확인하세요.

## 문서

| 문서 | 내용 |
|---|---|
| [홈 서버](docs/SERVER.md) | Docker로 설치, HTTPS, 백업, 계정, 템플릿, 휴대폰 알림, 달력 구독 |
| [리딤코드와 일정 모으기](docs/SOURCES.md) | 모으는 방법, 읽을 곳을 고르는 기준, 넣지 않은 것과 까닭 |
| [명령줄 도구](docs/CLI.md) | `dq.exe`의 예제, 명령별 결과, 옵션 |
| [숙제 매크로](docs/MACROS.md) | 매크로를 거는 방법, 일괄 실행, 스크립트와 주고받는 값 |
| [HTTP API](docs/API.md) | 서버의 모든 주소와 응답 |
| [동작 규칙과 구조](docs/DESIGN.md) | 초기화 계산, 화면을 다루는 규칙, 동기화 |
| [개발 안내](CONTRIBUTING.md) | 빌드와 테스트, 지킬 것, 새 버전 내기 |

## 빌드

Rust(MSVC 툴체인)가 필요합니다.

```powershell
cargo build --release --locked      # target\release\DobongQue.exe
cargo test --workspace
```

코드의 구조와 시험하는 방법, 나눠 줄 실행 파일을 만드는 방법은 [CONTRIBUTING.md](CONTRIBUTING.md)에 있습니다.

## 라이선스

[MIT](LICENSE). 함께 빌드되는 라이브러리의 라이선스는 [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt)에 있습니다. 실행 파일을 나눠 줄 때는 이 두 파일을 함께 넣어 주세요.
