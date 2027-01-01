# 개발 안내

## 빌드와 테스트

Windows 11(64비트), [Rust](https://rustup.rs)(MSVC 툴체인), PowerShell 7이 필요합니다.

```powershell
cargo build --release --locked       # target\release에 실행 파일 세 개
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check

# 웹 화면: Node.js 22 이상과 Chrome이 필요합니다
cargo build -p dobongque-server
node .\crates\server\tests\WebChecks.mjs .\target\debug\dobongque-server.exe "C:\Program Files\Google\Chrome\Application\chrome.exe"
```

테스트는 임시 폴더와 루프백 포트만 쓰고 실제 숙제 파일은 건드리지 않습니다.

## 구조

| 폴더 | 내용 |
| --- | --- |
| `crates/core` | 데이터, 초기화 규칙, 저장, 병합, 동기화. 나머지가 모두 이것을 씁니다 |
| `crates/widget` | 위젯 `DobongQue.exe` |
| `crates/cli` | 명령줄 도구 `dq.exe` |
| `crates/server` | 홈 서버 `dobongque-server`: 계정, 암호화, HTTP API |
| `web` | 휴대폰 화면. 서버 실행 파일 안에 들어갑니다 |
| `docs` | 문서와 README에 쓰는 그림. 앱과 트레이 아이콘은 `crates/widget/icon`에 따로 있습니다 |
| `scripts` | 나눠 줄 실행 파일을 만들고 검사합니다 |

고치기 전에 볼 문서입니다.

- [동작 규칙과 구조](docs/DESIGN.md): 초기화 계산, 화면을 다루는 규칙, 위젯의 짜임새, 동기화
- [숙제 매크로](docs/MACROS.md): 차례와 중지, 스크립트 연동 규약
- [HTTP API](docs/API.md): 서버의 주소와 응답
- [리딤코드와 일정 모으기](docs/SOURCES.md): 읽는 형식과 넣지 않은 것

2.12.0까지는 이름에 `HomeworkWidget`, `homework`, `hw`를 썼습니다. 예전 데이터 폴더는 처음 켤 때 새 이름으로 옮깁니다. 서버의 암호화 키를 만드는 `"homework/"`(`vault.rs`)와 달력 일정의 UID `@homework-widget`(`ics.rs`)은 바꾸면 저장된 데이터가 열리지 않거나 일정이 겹치므로 그대로 둡니다.

## 지킬 것

- **문구**는 한국어와 영어를 나란히 적습니다: `tr!("한국어", "English")`, 웹은 `tr('한국어', 'English')`. 영어 화면에 한국어가 남으면 테스트가 실패합니다.
- **색과 조작 규칙**은 위젯과 웹이 같습니다. 한쪽을 바꾸면 다른 쪽도 맞춥니다.
- **서버 주소**를 더하거나 고치면 `api.rs`, `guide.rs`, `docs/API.md`를 함께 고칩니다.
- **실제 게임의 이름과 그림**은 저장소에 넣지 않습니다. 예시와 테스트에는 가상의 게임을 씁니다.
- **자료를 모아 올 주소**도 넣지 않습니다. 저장소에는 공개된 형식을 읽는 방법만 두고, 주소는 서버의 `sources.json`에 적습니다. [넣지 않은 것과 까닭](docs/SOURCES.md#넣지-않은-것)

## 새 버전 내기

1. `Cargo.toml`의 버전을 올리고 커밋해서 푸시합니다.
2. `.\scripts\release.ps1`을 실행합니다. 실행 파일에 이 PC의 이름이나 폴더가 남지 않았는지 확인하고 `dist\release`에 올릴 파일을 만듭니다.
3. 그 폴더의 파일을 모두 GitHub Releases에 `v버전`으로 올립니다.
