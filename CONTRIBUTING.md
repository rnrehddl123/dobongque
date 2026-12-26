# 개발 안내

## 빌드와 테스트

Windows 11(64비트), [Rust](https://rustup.rs)(MSVC 툴체인), PowerShell 7이 필요합니다.

```powershell
cargo build --release --locked       # target\release에 실행 파일 세 개
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check

# 웹 화면: Node.js 22 이상과 Chrome이 필요합니다
cargo build -p homework-server
node .\crates\server\tests\WebChecks.mjs .\target\debug\homework-server.exe "C:\Program Files\Google\Chrome\Application\chrome.exe"
```

테스트는 임시 폴더와 루프백 포트만 쓰고 실제 숙제 파일은 건드리지 않습니다.

## 구조

| 폴더 | 내용 |
| --- | --- |
| `crates/core` | 데이터, 초기화 규칙, 저장, 병합, 동기화. 나머지가 모두 이것을 씁니다 |
| `crates/widget` | 위젯 `HomeworkWidget.exe` |
| `crates/cli` | 명령줄 도구 `hw.exe` |
| `crates/server` | 홈 서버 `homework-server`: 계정, 암호화, HTTP API |
| `web` | 휴대폰 화면. 서버 실행 파일 안에 들어갑니다 |

- [동작 규칙과 구조](docs/DESIGN.md)
- [HTTP API](docs/API.md)

실행 파일과 데이터 폴더의 이름에 남은 `HomeworkWidget`, `homework`는 이 프로그램의 예전 이름입니다.

## 지킬 것

- **문구**는 한국어와 영어를 나란히 적습니다: `tr!("한국어", "English")`, 웹은 `tr('한국어', 'English')`. 영어 화면에 한국어가 남으면 테스트가 실패합니다.
- **색과 조작 규칙**은 위젯과 웹이 같습니다. 한쪽을 바꾸면 다른 쪽도 맞춥니다.
- **서버 주소**를 더하거나 고치면 `api.rs`, `guide.rs`, `docs/API.md`를 함께 고칩니다.
- **실제 게임의 이름과 그림**은 저장소에 넣지 않습니다. 예시와 테스트에는 가상의 게임을 씁니다.

## 새 버전 내기

1. `Cargo.toml`의 버전을 올리고 커밋해서 푸시합니다.
2. `.\scripts\release.ps1`을 실행합니다. 실행 파일에 이 PC의 이름이나 폴더가 남지 않았는지 확인하고 `dist\release`에 올릴 파일을 만듭니다.
3. 그 폴더의 파일을 모두 GitHub Releases에 `v버전`으로 올립니다.
