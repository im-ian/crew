# 개발

## 소스에서 빌드해 설치

미리 빌드된 앱 대신 저장소에서 한 번에 빌드해 설치할 수 있어요. 요구사항은 **Rust** stable (`rustup`, rustc 1.95에서 확인), **Node.js** 20+, **Xcode Command Line Tools**예요. Rust는 미리 설치되어 있어야 하고, Node가 없으면 Homebrew로 채운 뒤 릴리스 바이너리를 `~/.local/bin/crew`에 넣어요.

```bash
git clone https://github.com/im-ian/crew.git
cd crew
./scripts/setup-macos.sh
```

이미 켜 둔 셸에서 실행하면 그 PATH의 Rust와 Node를 써요. Rust가 없으면 https://rustup.rs 에서 설치한 뒤 다시 실행해요. 스크립트는 rustup 설치 스크립트를 받아서 실행하지 않아요. Node가 없고 Homebrew가 있으면 `brew install node`로 설치해요. Xcode Command Line Tools가 없으면 설치 창을 띄우고 끝나니, 설치가 끝난 뒤 같은 명령을 다시 실행해요. 바이너리 위치는 `CREW_BIN_DIR`로 바꿀 수 있어요. 릴리스 설치 스크립트가 만들어 둔 `~/.local/bin/crew` 링크가 있으면, 그 링크는 소스 빌드 바이너리로 바뀌어요.

`build.rs`가 `crates/crew/ui`에서 `npm ci`와 `npm run build`를 실행해요. `package-lock.json`이 있어야 하고, 첫 빌드는 Node 의존성 때문에 시간이 좀 더 걸려요.

체크아웃 없이 바이너리만 받으려면:

```bash
cargo install --git https://github.com/im-ian/crew.git --locked crew
```

`cargo install`은 `~/.cargo/bin/crew`에 설치해요. rustup으로 설치했다면 이미 PATH에 잡혀 있어요.

## 개발 실행과 테스트

```bash
cargo run -p crew          # 디버그. UI는 Vite http://127.0.0.1:1420
cargo test -p crew
(cd crates/crew/ui && npm test)
```

원격 봇은 데몬 여러 개와 [crew-router](https://github.com/im-ian/crew-router)를 이 PC 하나에 띄워 끝까지 확인해요. 각 데몬은 자기 `CREW_HOME`을 쓰고, 대표 봇은 받은 줄에 `ACK`로 답하는 작은 스크립트예요. 동시에 묻기, 연달아 묻기, 서로 묻기, 꺼진 PC, 취소, 첫 승인 카드, 위임을 시나리오별로 돌려요.

```bash
cargo build -p crew
python3 scripts/remote-e2e.py --crew target/debug/crew --router ../crew-router/target/release/crew-router
python3 scripts/remote-e2e.py ... --only "위임|멘션" --keep   # 이름에 든 것만, 로그 폴더 남김
```

디버그 빌드는 `ui/dist`가 있으면 프론트엔드를 다시 번들하지 않고 창을 Vite에 연결해요. 릴리스 빌드는 `npm run build`로 `ui/dist`를 만들어요.

화면(`crates/crew/ui`)이나 문서만 고친 PR은 CI의 macOS Rust 검사와 `Windows (x64)`·`Windows (ARM64)` 검사를 건너뛰어요. 러너를 오래 기다리다 취소되는 일이 잦고 Windows 검사 하나에 20분 안팎이 걸리는데, 화면 코드는 Linux의 UI 검사가 확인해요. 필수 검사 `Rust`는 항상 돌아서, 건너뛴 게 맞는지 확인하고 통과시켜요. main에서는 늘 전부 돌려서, 합친 뒤의 CI와 E2E(Windows)가 Windows를 확인해요. Rust 코드가 새 화면 파일을 읽게 되면 `scripts/ci-rust-needed.mjs`의 `RUST_READS`에 넣어야 해요. 빠뜨리면 UI 잡의 스크립트 테스트가 실패해요.

```
crates/crew/src/     Rust: CLI, 데몬, 헤드리스/PTY, Tauri 커맨드
crates/crew/ui/src/  React 19 UI
```

## 창의 보안 설정

- **CSP**(`tauri.conf.json` `app.security.csp`): 스크립트는 앱 번들 것만 돌아요(`script-src 'self'`). `index.html`의 인라인 스크립트는 Tauri가 빌드 때 해시를 넣어 줘요. 그래서 인라인 스크립트를 고치면 다시 빌드해야 하고, `eval`·`new Function`·`onclick=` 같은 이벤트 속성은 쓰지 않아요. 스타일은 KaTeX·스플래시가 style 속성을 써서 `'unsafe-inline'`을 두고, Tauri가 스타일에 nonce를 넣지 않게 했어요(`dangerousDisableAssetCspModification: ["style-src"]`, nonce가 있으면 `'unsafe-inline'`이 무시돼요). 그림·영상은 `asset:`·`data:`·`blob:`·웹 주소, 요청은 `ipc:`·`asset:`·https만 받아요. 새 출처가 필요하면 여기에 더하고 `desktop.rs`의 `the_window_keeps_to_its_csp_and_asset_scope`를 같이 봐요.
- **asset 범위**: 사용자 홈과 임시 폴더예요. 숨김 폴더는 안 맞고(`requireLiteralLeadingDot`), 키체인과 Crew 홈 바로 아래 파일·Crew 자신의 폴더(`tls`, `secret-sessions`, `transcripts` …)는 막아요. Crew 홈에서는 `/api/file`과 같이 `uploads`·`worktrees`·`remote-work`·`avatars`만 보여요. Crew 홈에 새 폴더를 만들면 막을지 정해 deny에 더해요.
- **권한**(`capabilities/default.json`): 창 `main`의 앱 주소에만 줘요. 디버그 빌드는 Vite dev 서버(`127.0.0.1:1420`)에 같은 권한을 실행 중에 더해요(`ui_dev.rs`). 릴리즈 빌드에서는 그 주소에 뜬 페이지가 updater·재시작·시크릿 명령을 못 불러요.

## 패키징과 릴리스

macOS `.app` / `.dmg`는 `./scripts/build-macos.sh`로 만들어요. 서명 키가 없으면 업데이터 아티팩트 없이 호스트 아키텍처 번들만 나와요.

GitHub에 `vX.Y.Z` 태그를 올리면 Release 워크플로가 Apple Silicon·Intel DMG와 업데이터 `latest.json`을 게시해요. `Cargo.toml`, `crates/crew/tauri.conf.json`, `crates/crew/ui/package.json`의 버전이 태그와 같아야 해요. 서명 시크릿을 읽는 작업은 environment `release`에서 기다리고, im-ian이 GitHub에서 승인 버튼을 누른 뒤에 돌아요. 업데이터 키(`TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`)와 Apple Developer ID 서명·공증 시크릿을 넣는 곳, 그리고 키 교체는 [릴리스와 macOS 서명](release.md)에 있어요. 그 시크릿이 없으면 태그 릴리스는 멈춰요. 로컬 `scripts/build-macos.sh`만 키 없이 ad-hoc으로 빌드해요.

README 그림은 `docs/readme/render.sh`로 다시 만들어요. 화면 세 장은 실제 앱을 데모 데이터로 띄워 찍어요(`crates/crew/ui/src/readme.tsx`, Vite 127.0.0.1:1430). 데모 봇이나 대화를 바꾸려면 그 파일을 고쳐요. 상단 그림은 `docs/readme/hero.html`이에요.
