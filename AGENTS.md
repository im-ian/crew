# Crew 에이전트 안내

코딩하기 전에 **최신 `main`을 받고**, 작업과 맞는 문서를 먼저 읽어요.
문서가 코드보다 우선이에요. 손에 익은 패턴이 문서와 다르면 문서를 따릅니다.

## 문서

| 할 일 | 먼저 읽을 것 |
| --- | --- |
| UI 화면·설정을 만들거나 고침 | [`docs/design.md`](docs/design.md) |
| UI 아이콘을 넣거나 바꿈 | [`docs/icons.md`](docs/icons.md) |
| 휴대폰(웹) 원격을 고침 | [`docs/mobile.md`](docs/mobile.md) |
| 맥에서만 되던 코드(`std::os::unix`·`libc`·경로 등)를 건드림 | [`docs/windows.md`](docs/windows.md) |

## 코드가 있는 곳

- 데스크톱 UI: `crates/crew/ui`
- 데몬·프로토콜: `crates/crew/src`

## 테스트

- UI: `crates/crew/ui`에서 `npm test`
- Rust: 저장소 루트에서 `cargo test`
- push 전 빠른 검사: 클론한 뒤 한 번 `git config core.hooksPath .githooks`. push할 때 바뀐 쪽만 `cargo check --all-targets`·`tsc --noEmit`을 돌리고, 깨지면 push를 막아요(작업 트리 기준, 1~2분). 전체 테스트는 CI가 해요. 급할 때만 `git push --no-verify`로 건너뛰어요.
