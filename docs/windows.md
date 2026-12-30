# 윈도우

Crew를 Windows 11(x64·ARM64)에서 돌리려고 단계별로 만들고 있어요. 지금은 **데몬이 뜨고 `crew` 명령에 답하는** 단계예요. CI의 `Windows` 잡(x64·ARM64)이 데몬을 실제로 띄워 보고, 실패하면 다른 체크처럼 PR을 막아요. 화면(`crates/crew/ui`)이나 문서만 고친 PR은 이 잡을 건너뛰어요. 러너를 기다리다 취소되는 일이 잦고 오래 걸리기 때문이에요. 합친 뒤 main의 CI와 E2E(Windows)가 확인해요([개발 문서](development.md)). 봇 실행(pty·셸)과 AI CLI는 아직이에요.

## 구조

맥(유닉스)에 묶인 호출은 `crates/crew/src/sys/` 뒤에 있어요. 호출하는 쪽은 "소유자만 읽는 파일", "이 pid가 살아 있나"처럼 원하는 것만 말하고, 모듈마다 `#[cfg(unix)]` 본문(예전부터 쓰던 코드를 그대로 옮긴 것)과 `#[cfg(windows)]` 본문이 같은 시그니처로 나란히 있어요. 그래서 호출하는 쪽에 `cfg`가 필요 없어요.

| 모듈 | 맡는 것 |
| --- | --- |
| `sys::fs` | 파일 권한, 파일 식별(`file_id`), 오프셋 읽기, 다른 사용자가 바꿀 수 있는지 |
| `sys::proc` | pid 확인, 종료 요청, 프로세스 그룹, 종료 신호, 자식에게 번호 붙은 파일 주기 |
| `sys::lock` | 파일 잠금(데몬 락, 그룹 파일, cargo 락) |
| `sys::time` | 이 기기 시간대의 벽시계 시간 |
| `sys::log` | stdout·stderr를 파이프로 돌리기 |
| `sys::session` | (윈도우 전용) 로그오프·재부팅·종료를 듣는 보이지 않는 창. `sys::proc`의 종료 신호가 이걸 기다려요 |
| `sys::ipc` | 데몬과 `crew`·창이 이야기하는 연결. 윈도우는 named pipe(`\\.\pipe\crew-<무작위>`, 같은 사용자만 열 수 있는 DACL, 원격 거부, 열 때 파이프 소유자 확인). `crew.sock` 자리에는 파이프 이름이 든 파일을 둬서 "있나·내가 만든 건가" 검사가 그대로 돌아요 |

`caller.rs`는 맥 전용이라 그대로 두고, 윈도우에서는 `caller_windows.rs`가 대신 들어가요(모두 "읽기만"으로 취급).

`sys::acl`(윈도우 전용)은 `secret_login`이 "남이 못 바꾸는 파일인가"를 물을 때(`sys::fs::changeable_by_others`) 접근 목록(DACL)을 읽어 답해요. 맥의 소유자·mode 비트 검사와 같은 뜻이에요.

- 소유자가 이 사용자·SYSTEM·Administrators·TrustedInstaller 가 아니면 바꿀 수 있다고 봐요. DACL이 없으면(모두에게 열림) 바꿀 수 있다고 봐요.
- 이 넷과 이 사용자 말고 다른 대상에게 쓰기·삭제·목록 바꾸기·소유자 바꾸기를 **허용**하는 항목이 있으면 바꿀 수 있다고 봐요. 거부 항목은 읽지 않아요(바꿀 수 있다는 쪽으로만 틀려요). 폴더 자체에 안 걸리는 자식용 항목(`INHERIT_ONLY_ACE`)은 건너뛰어요.
- 폴더에 파일·폴더를 **추가**만 허용하는 항목은 바꿀 수 있다고 보지 않아요(맥의 `/tmp`처럼 `C:\`도 그래요).
- 읽지 못하는 항목 종류나 목록은 바꿀 수 있다고 봐요. 의심스러우면 거절해요.
- 링크는 맥처럼 사용자가 가리킨 것이라 보고 따로 보지 않아요.

같은 모듈의 `make_private`는 맥의 `chmod 0700/0600`에 해당해요(`sys::fs::make_dir_private`·`make_file_private`·`close_dir_to_others`). 이 사용자와 SYSTEM에게만 전체 권한을 주는 **보호된**(부모 항목을 안 받는) DACL을 걸고, 폴더는 안의 것에도 내려가요. 이미 이 사용자·SYSTEM·Administrators·TrustedInstaller 말고는 읽을 수 없으면 아무것도 바꾸지 않아서, 보통의 프로필 아래 `CREW_HOME`은 손대지 않아요. 프로필 밖(예: `D:\crew`, 드라이브 루트가 `Users`에 주는 권한을 물려받는 곳)은 이 DACL로 닫혀요. `owner_only`(새 파일)는 `OpenOptions`에 DACL을 실을 수 없어서 폴더 것을 물려받아요. 비밀을 두는 폴더는 먼저 닫는 순서예요. 남은 한계: 파일을 만든 뒤 닫는 `make_file_private` 사이의 짧은 틈(TLS 키는 이미 닫힌 폴더 안), Administrators는 닫지 않아요(소유권을 가져올 수 있으므로).

비밀값을 번호 붙은 파일로 주는 일은 `sys::feed`가 해요(위 `secret_tools` 문단).

## 데몬 락과 `crew.sock` 세대

- 데몬은 시작할 때 `sys::lock`으로 데몬 락 파일을 잡아요. 윈도우는 `LockFileEx`라 프로세스가 죽으면 OS가 풀어 줘요. 한 사용자에 데몬이 하나만 떠요.
- `crew.sock`은 윈도우에서 파이프 이름이 든 일반 파일이에요. 맥은 이 파일의 inode가 "어느 데몬이 만든 소켓인가"를 가르고, 윈도우는 `sys::fs::file_id`(볼륨 일련번호+파일 인덱스)가 같은 일을 해요. 데몬이 다시 뜨면 파일이 새로 만들어져 번호가 바뀌어요.
- `crew stop`은 데몬에 종료를 요청하고, 안 끝나면 `sys::proc::terminate`로 끝내요. 스모크(`scripts/windows-smoke.ps1`)가 시작→요청→`crew stop`→표식 제거까지 매번 확인해요.

## 로그오프·재부팅·종료

- user32를 불러온 프로세스(Tauri로 만든 `crew.exe`)는 콘솔의 CTRL_LOGOFF·CTRL_SHUTDOWN 이벤트를 받지 못해요. 대신 최상위 창으로 `WM_QUERYENDSESSION`·`WM_ENDSESSION`을 받아요.
- 그래서 데몬은 `sys::session`에서 보이지 않는 창을 하나 둬요. 메시지 전용 창(`HWND_MESSAGE`)은 브로드캐스트를 받지 못해서 쓰지 않아요. 한 번도 보이지 않고 `WS_EX_TOOLWINDOW`라 작업 표시줄과 Alt+Tab에 나오지 않아요.
- `WM_ENDSESSION`이 오면 맥의 SIGTERM과 같은 길로 끝나요. 대화를 먼저 저장(`transcript::flush`)하고, 그다음 봇을 멈추고 `crew.pid`를 지워요. 창은 그동안(최대 20초) 응답을 붙잡아 두고, 데몬이 다 끝나면(`TerminateSignal::done`) 놓아요.

## 맥에서 윈도우 컴파일 확인

```bash
rustup target add x86_64-pc-windows-msvc aarch64-pc-windows-msvc   # 처음 한 번
./scripts/windows-check.sh                      # x64
./scripts/windows-check.sh aarch64-pc-windows-msvc
```

링크는 하지 않아요. Rust 코드가 윈도우에서 컴파일되는지만 봐요. 실행은 CI의 `Windows` 잡이 해요.

## 윈도우 파일을 건드릴 때

- 유닉스 전용 호출(`std::os::unix`, `libc::kill`, `flock` 같은 것)은 호출하는 곳에 쓰지 말고 `sys` 모듈에 함수를 만들어요.
- 일을 마치면 위 스크립트로 두 타깃이 컴파일되는지 봐요.
- 윈도우 앱 설정은 `crates/crew/tauri.windows.conf.json`에 있어요(맥 설정을 덮어씀).

## 테스트

유닉스 소켓·pty·셸 스크립트·`libc`에 기대는 테스트는 `#[cfg(unix)]`로 맥·리눅스에서만 돌아요. CI의 `Windows` 잡은 나머지를 모두 실행해요(`cargo test`, 990개 넘게 통과).

**가짜 CLI(`fake_claude`·`fake_one_shot_bot`)는 윈도우에서도 돌아요.** `write_fake_cli`가 같은 `sh` 스크립트를 쓰고, 윈도우에서는 npm이 CLI를 만드는 모양으로 감싸요. `claude.cmd`가 node로 `claude.js`를 띄우고, 그 스크립트가 Git for Windows의 `sh.exe`로 본문을 돌려요. 이름이 `claude.cmd`라 제품 코드의 판정(`paths::program_stem`)은 그대로 쓰고, 줄바꿈이 든 시스템 프롬프트는 `paths::cli_launch`가 npm 셸을 풀어 node 스크립트를 바로 띄우는 길로 가요(진짜 npm CLI와 같은 길이에요). 인자는 `sh`의 명령줄이 아니라 파일로 넘겨요. msys의 `sh`가 순수 ASCII 인자를 8,190바이트쯤에서 잘라서, 그보다 긴 봇 프롬프트가 깨졌어요. 이 장치가 필요한 러너에는 Git for Windows와 node가 있어요.

윈도우에서 실패해 `#[cfg_attr(windows, ignore = "windows port: …")]`로 건너뛰는 테스트가 남아 있어요. `grep -rn 'windows port:' crates/crew/src`로 찾아요. 이유는 크게 세 가지예요.

- **git의 줄바꿈·`HOME`:** 워크트리 테스트가 `\r\n`과 `HOME`을 가정해요.
- **파일 시각 바꾸기:** 테스트 도우미가 파일을 덧붙이기 전용으로 열어 접근이 거부돼요.
- **stop이 자식까지 끝냄:** 봇 CLI는 띄운 직후 Job Object에 들어가고(`sys::proc::adopt_group`), stop은 그 Job을 끝내요(`stop_group`). Job은 kill-on-close라 데몬이 끝나면 같이 끝나요. 이름 붙인 Job은 핸들이 닫히면 이름도 사라져서, 죽은 데몬이 남긴 봇을 다음 데몬이 찾을 길이 없기 때문이에요. 맥은 다음 데몬이 `reap_orphaned_clis`로 끝내니 끝나는 때만 달라요.

**비밀값을 쓰는 git·curl(`secret_tools`):** 윈도우에서는 System32의 `curl.exe`와 Git for Windows의 `git.exe`를 정해진 자리에서 찾고(`PATH`로 찾지 않아요), 환경은 비우고 Git·System32 폴더만 `PATH`에 둬요. 맥의 `cat <&3`(3번 파일) 자리는 `CREW_FEED_3`이 가리키는 이름 붙은 파이프를 PowerShell `NamedPipeClientStream`으로 읽어요(`sys::feed`: 이 사용자만, 연결 한 번, git의 자식인 프로세스만). git의 https는 시스템 설정의 CA 파일을 안 읽으니 `http.sslBackend=schannel`로 윈도우 인증서 저장소를 써요.

하나를 고치면 그 테스트의 `ignore`를 지워요.

경로는 `paths::Canonical::canon()`으로 판정해요. 윈도우의 `canonicalize`가 돌려주는 `\\?\C:\…`(verbatim) 접두사를 벗겨서, 사용자가 쓰는 `C:\…`와 허용 폴더(`file_roots`)를 같은 모양으로 견줘요. 기록 속 경로(`uploads/…`, `/asks/…`)는 `/`와 `\`(JSON 안에서는 `\\`)를 모두 알아봐요.
데몬이 윈도우에서 돌게 되면, 이 표시를 하나씩 풀고 `sys`를 거치게 바꿔요.
`./scripts/windows-check.sh x86_64-pc-windows-msvc --tests`로 맥에서도 같은 컴파일을 볼 수 있어요.

## 데스크톱이 없는 머신에서 `crew stop`

Windows는 `explorer.exe` 아래에서 시작된 프로세스만 "사용자의 터미널"로 알아봐요. 러너처럼 데스크톱이 없는 머신에서는 `CREW_TRUSTED_SHELL`에 셸 실행 파일의 전체 경로를 넣고 데몬을 시작하면 그 셸도 같은 대접을 받아요(`scripts/windows-smoke.ps1`이 이렇게 해요). 데몬은 `GITHUB_ACTIONS=true`인 CI 러너에서만 이 값을 읽어요. 사용자 기기에서는 환경 변수로 신뢰를 넓힐 수 없어요.

## 앱을 띄우는 E2E 스모크

`E2E (Windows)` 워크플로(`.github/workflows/e2e-windows.yml`)가 윈도우 x64 러너에서 릴리즈 빌드 앱을 실제로 띄워요. 릴리즈 빌드로 15분쯤 걸려서 PR마다 돌리지 않고, `main`에 푸시될 때와 수동 실행(`workflow_dispatch`)에서만 돌아요. 결과 스크린샷은 `e2e-windows` 아티팩트로 남아요. 로컬에서는 `node scripts/e2e/windows-e2e.mjs target\release\crew.exe`(관리자 권한 PowerShell)로 같은 걸 돌려요.

`scripts/e2e/windows-e2e.mjs`가 확인하는 것: "Crew" 창이 뜸 → 화면이 로드됨 → 데몬이 붙어 봇 목록이 나옴 → 가짜 `claude`(npm 모양의 `claude.cmd`→node) 봇에 메시지를 보냄 → 답이 화면에 나옴. `CREW_HOME`은 임시 폴더로 격리해요.

**tauri-driver를 쓰지 않아요.** tauri-driver가 쓰는 msedgedriver는 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` 환경변수로 앱의 WebView2에 디버그 포트를 열게 하는데, 이 앱은 WebView2 인자를 코드에서 정해 두어 그 환경변수가 먹지 않아요(러너에서 확인: 세션이 `DevToolsActivePort`를 못 찾음). 같은 인자를 주는 레지스트리 정책(`HKLM\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments`, 값 이름 `crew.exe`)은 먹어서, 그걸로 연 포트에 Chrome DevTools Protocol로 직접 붙어요. 정책은 끝나면 지워요(러너는 관리자 권한).

앱을 릴리즈로 빌드하는 이유: 디버그 빌드는 Vite 개발 서버 주소(`127.0.0.1:1420`)를 열어요.
