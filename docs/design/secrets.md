# 시크릿 입력 설계

> 상태: 결정됨(2026-11-30, 같은 날 기간 개념을 빼고 계정을 더함), 구현 중. 1단계 데몬 → 2단계 쓰는 도우미 → 3단계 UI(디자이너 시안).

## 목표

- 봇이 비밀번호·토큰·env 값이 필요할 때 사용자가 **카드에 입력**하고, 봇은 그 값을 **보지 않고 쓴다**.
- 값은 대화 내용(transcript), 봇의 컨텍스트, 휴대폰·웹 푸시, 로그, 리모트(라우터) 어디에도 들어가지 않는다.
- 보관한 시크릿은 지울 때까지 남는다. 보관하지 않은 것은 1회용: 요청한 봇만, 메모리에만, 그 턴이 끝나면 지운다.
- 로그인 정보는 계정(사이트 + 아이디 + 비밀번호)으로 묶여 설정에서 목록·추가·수정·삭제한다.
- 예: "깃허브에 로그인해 줘" → 시크릿 카드 → 입력 → Crew가 헤드리스 브라우저로 로그인 → 봇은 "로그인됨"과 세션 파일 경로만 안다.

## 원칙

**값이 봇 컨텍스트에 한 번이라도 들어가면 이미 늦다.** 봇이 받은 것은 모델 제공자(Anthropic·xAI·OpenAI·Google)에게 가고, CLI 자체 세션 파일(`~/.claude/projects/*.jsonl`, Codex rollout 등)에도 남아 Crew가 나중에 지울 수 없다. 그래서 값이 봇에게 갈 길을 만들지 않고, 값을 쓰는 코드는 전부 Crew 것으로 한다. 출력 가리기(•••)는 실수로 섞였을 때의 그물이다.

지금 `crew ask --input`은 라벨이 비밀처럼 보이면(`choice.rs` `looks_secret`) 화면에서만 가리고 봇에게는 원문을 준다(`format_answer`). 시크릿은 이것과 별개의 카드다.

## 정한 것

| 항목 | 결정 |
| --- | --- |
| 쓰는 방법 | **Crew가 직접 쓰는 도우미만**: 헤드리스 로그인 `fill`, `git-credential`, `curl` 헤더 주입. 감싼 명령에 env 주입(우회 가능)과 봇 프로세스 env(`printenv` 한 번이면 노출)는 두지 않는다 |
| 보관 | 카드의 보관 스위치(기본 끔). **끔 = 1회용**: 요청한 봇만, 데몬 메모리에만, 그 턴이 끝나면(또는 Crew가 다시 시작하면) 지움. 설정 목록에 없음. **켬 = 보관**: 항상 Crew 홈 `secrets.enc`(AES-256-GCM, 평문 없음)에, 그 키는 Keychain 항목 하나. **맥 키체인에도 저장**(기본 끔): 시크릿마다 Keychain 사본을 하나 더 둠 |
| 범위 | 보관할 때만 고름. 기본 **이 봇만**, 그룹·모든 봇으로 넓힐 수 있음. 1회용은 요청한 봇만. 리모트 봇(다른 Mac)은 항상 범위 밖, 값은 Mac 밖으로 안 나감 |
| 기간 | **없음.** 만료·보관 기간·최대 기간을 두지 않는다. 보관한 것은 지울 때까지 남는다 |
| 계정 | 사이트(도메인) + 아이디 + 비밀번호. 사용자는 **사이트와 아이디로만** 알아본다: 카드는 "github.com 로그인" + 아이디·비밀번호 칸, 대화 줄은 "🔒 github.com · 저장됨", 설정은 도메인·아이디·비밀번호만. 봇용 이름 둘(`GITHUB_ID`, `GITHUB_PW`)은 내부와 봇 응답에만 있고 화면 어디에도 안 보인다. 설정에서 새로 만든 계정은 사이트에서 이름을 짓는다(`GITHUB_COM_ID`/`GITHUB_COM_PW`, 겹치면 `_2`). 아이디는 다시 보여도 되고, 비밀번호는 다시 못 본다(덮어쓰기만). 봇이 둘 중 한 이름을 지우면 계정째 지운다 |
| 허용 도메인 | `fill`·`curl`은 필수. 처음 보는 도메인이면 확인 카드 |
| 휴대폰 입력 | 허용. Tailscale 안 기존 기기 인증 경로(`/api/invoke`), 값은 데몬 메모리(또는 Keychain)에만 |
| 헤드리스 브라우저 | 이미 깔린 Playwright를 Crew가 실행. 없으면 설치 안내(Crew가 설치하지 않음) |
| 표시 순서 | 환경 값은 카드·기록·목록 모두 **이름(ENV) 먼저, 사람용 설명 뒤**: `API_KEY · 결제 API 키`. 계정은 이름 대신 사이트·아이디 |
| 카드 | 범위·보관 세그먼트는 full-width. 모양은 디자이너 시안 |

## 예외: 대체 AI의 API 키

설정의 대체 AI 순서에 "API 키" 항목(`fallback-ai.json`의 `key`, 시크릿 **이름**만)을 넣으면 그 CLI가 구독 로그인 대신 사용자의 API 키로 돌아야 한다. CLI 자신이 키를 읽어야 해서 위 원칙의 "봇 프로세스 env 주입 없음"을 이 경우에만 깬다. 대호가 허용했다(2026-12-16).

- 키는 **그 AI의 CLI 프로세스**에만 env로 들어간다: claude `ANTHROPIC_API_KEY`, codex `CODEX_API_KEY`(`exec` 전용), grok `XAI_API_KEY`, agy `GEMINI_API_KEY`. 구독 항목, 다른 CLI, 그 봇이 띄운 다른 프로그램에는 없다. 대체 AI 항목은 그 한 턴의 프로세스에만 준다.
- 값은 `secrets.enc`에서만 읽고 `fallback-ai.json`·`agents.json`에는 이름만 남는다. 출력·기록·푸시에서는 기존 가리기가 그대로 적용된다.
- 그 프로세스의 봇이 셸에서 `printenv`를 하면 키가 보이고 모델 제공자에게 갈 수 있다. 이 위험은 감수하기로 했다.
- **새 봇이 키로 시작**: 대체 AI 순서의 맨 위가 키 항목이면 새 봇은 그 CLI·모델·키로 시작한다(`agents.json`의 `api_key`에 시크릿 이름만). 그 봇의 평소 실행(상주 프로세스·헤드리스·터미널)도 그 키를 env로 받고, 키가 바뀌면 상주 프로세스는 새로 뜬다. 기존 봇은 건드리지 않고, 봇의 AI를 바꾸면 키는 떨어진다. 키 봇의 한도는 구독과 따로(`claude#이름`) 기록하고 구독 사용량 창에는 넣지 않는다. 시크릿이 사라졌거나 봇이 더 못 읽으면 구독 로그인으로 몰래 돌지 않고 다음 AI로 넘기며, 갈 곳이 없으면 그 말을 한 줄로 남긴다.
- 키 값은 봇이 볼 수 있는 시크릿 중에서만 고른다(범위 규칙 그대로). 봇이 볼 수 없는 키 항목은 그 봇의 대체 목록에서 빠진다.

## CLI

이름이 앞, 설명은 선택이다. 이름은 env 이름 규칙(`[A-Z_][A-Z0-9_]*`, 64자까지)을 따른다.

```
crew secret request NAME [NAME ...] [--about "설명" ...] [--domain github.com ...]
                         [--scope bot|group|all] [--user NAME_ID] [--new]
crew secret list                     # 이 봇이 쓸 수 있는 시크릿: 이름 · 설명 · (아이디) · 범위 · 보관 위치 (값 없음)
crew secret forget NAME
crew secret fill NAME --url https://github.com/login [--user NAME_USER] [--user-selector …] [--pass-selector …]
crew secret git-credential …         # git credential helper 프로토콜
crew secret curl NAME --header "Authorization: Bearer {NAME}" -- <curl 인자>
```

- `request`는 카드가 닫힐 때까지 기다리고(`crew ask`처럼), 답은 `ok GITHUB_PW ready (this bot, kept until deleted) …`처럼 **값 없이** 온다. 이미 있으면 카드 없이 바로 같은 답.
- 이름 여럿은 한 카드의 여러 줄(KEY는 바꿀 수 없음, 설명·허용 도메인, VALUE 입력). `--about`은 순서대로 이름에 붙는다. 요청하지 않은 이름의 값은 데몬이 받지 않는다(KEY=VALUE 붙여넣기 분해는 창에서).
- `--scope`·`--domain`은 카드의 기본값일 뿐, 사용자가 카드에서 바꾼다. 보관 여부는 봇이 정하지 않는다(카드는 보관 끔에서 시작).
- `--new`는 그 사이트에 계정이 이미 있어도 새 로그인 카드를 연다(아래 "계정이 여러 개일 때").
- `--user NAME_ID`는 값이 하나인 카드를 로그인 카드로 만든다(`--domain` 필수). 봇은 `ok github.com login ready as GITHUB_ID and GITHUB_PW …`를 받는다. 아이디는 보여도 되는 값이라 가리기 대상이 아니다.

## 흐름

```
봇: crew secret request GITHUB_PW --about "GitHub 비밀번호" --domain github.com
  → 데몬이 시크릿 카드를 띄움(데스크톱·휴대폰)
     이름 · 설명 · 허용 도메인 / (아이디) / 값(type=password) / 추가 설정: 보관 스위치 → 범위, 맥 키체인에도 저장
  → 사용자가 입력 → 값은 SecretStore(메모리, 보관하면 secrets.enc, 사본을 고르면 Keychain도)로만
  → 보관했으면 대화에 이벤트 줄 "🔒 github.com 저장됨"(1회용은 줄 없음)
  → 봇: "ok GITHUB_PW 준비됨 …"
봇: crew secret fill GITHUB_PW --url https://github.com/login --user GITHUB_USER
  → 데몬이 범위·도메인 확인 → Playwright로 로그인 → 세션 파일 경로와 결과만 봇에게(가린 뒤)
```

## 계정이 여러 개일 때

한 사이트에 그 봇이 쓸 수 있는 계정이 여럿이면, 어느 것을 쓸지는 봇이 아니라 사용자가 정할 수 있어야 한다.

- **봇이 이름을 대면 묻지 않는다.** `--with NAME`(fill·git), `{{NAME}}`(curl), 이미 있는 이름의 `request`는 지금까지처럼 범위·허용 도메인만 확인한다.
- **`--with`를 빼면** Crew가 그 사이트의 계정을 고른다. 사이트는 fill은 `--url`의 호스트, git은 명령이 가리키는 원격의 호스트(명령에 쓴 URL이나 원격 이름, 없으면 브랜치의 원격·`origin`)다. 그 호스트를 허용하고 아이디·비밀번호 이름이 둘 다 이 봇에게 보이는 계정만 후보다. 없으면 거절, 하나면 그것, 여럿이면 카드다.
- **`request`**(로그인, `--user`)에서 댄 이름이 아직 없고 그 사이트의 계정이 여럿이면 새 카드를 열기 전에 먼저 묻는다. 계정을 고르면 그 계정의 이름으로 "준비됨"을 돌려주고, "새 계정 입력"이면 로그인 카드를 연다. `--new`면 묻지 않고 로그인 카드를 연다.
- **`curl`**은 값 자리에 이름을 써야 하므로 언제나 봇이 지정한다.
- `crew secret list`는 계정이 여럿인 사이트를 끝에 적고, 사용자가 정해 주지 않았으면 `--with`를 빼라고 알린다.

카드(`github.com, 어느 계정으로 할까요?`)는 계정마다 비밀번호 이름, 아이디, 설명을 보여 주고 값은 보여 주지 않는다. 두 번째 물음에서 "이번만"과 "이 계정 기억하기"를 고른다. 이 답은 창(과 휴대폰)에서만 받고, 다른 봇에게 넘기거나 `crew answer`로 답할 수 없다(`ChoiceCard.crew_only`, 도구 확인 카드도 같다). 기다리는 시간과 늦은 답은 도구 확인 카드와 같다: 명령은 8분까지(두 카드가 한 번에 뜨면 합쳐서 8분) 기다리고, 늦게 온 답은 봇에게 메시지로 가며 "기억하기"를 골랐으면 그때도 기억한다.

봇의 셸 도구가 시간 제한으로 `crew secret`을 먼저 끊을 수 있다. 데몬은 기다리는 동안 그 연결을 읽어, 끊기면 기다림을 그만두고 명령을 실행하지 않는다. 그 뒤의 답은 늦은 답과 같이 메시지로 간다. 답을 받은 명령이 결과를 봇에게 전하지 못하고 끊겨도 같다. 메시지는 답 하나에 한 번이고, 같은 카드를 기다리던 다른 명령이 결과를 전했으면 보내지 않는다.

사용자가 카드를 닫으면 취소다(계정·도구 확인·시크릿 입력 카드, `crew ask`도 같다). 기다리는 명령은 그 말로 끝나고, 없으면 메시지로 간다. 닫으면서 말을 남기면 그 말이 같이 가고, 카드 아래 사용자의 말로 남는다.

기억한 선택은 봇 + 사이트 → 계정이고, Crew 홈 `account-picks.enc`(`secrets.enc`의 키로 봉인)에 둔다. 계정의 도메인으로 적으므로 `github.com`을 고르면 `api.github.com`에도 쓴다. 설정 › 시크릿의 "봇마다 정해 둔 계정"에서 "기억 해제"로 거둔다. 기억하기와 기억 해제는 이 선택만 쓰고, 다른 계정의 시크릿은 지우거나 바꾸지 않는다. 계정이나 봇을 지우면 같이 지워지고, 그 계정을 이제 쓸 수 없는 봇에게는 적용하지 않는다.

창은 이 카드를 계정 고르기 모양으로 그린다(`ChoiceCard.account`). 데몬이 사이트, 도구, 기다리는 명령(가린 뒤), 계정마다 아이디·설명·비밀번호 이름·마지막 사용 시각, 명령이 기다림을 그만두는 시각(`until`)을 싣는다. 비밀번호 값은 싣지 않는다. 그 시각이 지나도 카드는 열려 있고, 그때 고르면 봇에게 메시지로 간다.

### 사이트 아이콘

계정 카드와 설정 › 시크릿은 사이트의 파비콘을 보여 주고, 못 받으면 첫 글자 타일을 그린다(`site_icon.rs`, 창 명령 `site_icon`). 그 사이트에만 묻는다: `https://<host>/favicon.ico`, 없으면 첫 페이지가 가리키는 아이콘. 질문 카드의 웹 그림과 같은 curl(공개 주소만, 리디렉션마다 다시 확인, 쿠키·프록시 없음)을 쓰고, 나가는 것은 호스트 이름뿐이다. 계정·시크릿 값은 실리지 않고, 다른 아이콘 서비스도 쓰지 않는다. Crew 홈 `site-icons/`에 30일 두고, 없던 사이트는 3일 뒤 다시 묻는다.

## 값을 쓰는 도우미

> 구현: 2a `crew secret curl …`, `crew secret git --with NAME …`, 2b `crew secret fill --with NAME --url …`.

- **`crew secret fill --with GITHUB_PW --url https://github.com/login [--user NAME_ID] [--user-selector S] [--pass-selector S] [--submit-selector S]`** (구현)
  - `--with`를 빼면 `--url`의 호스트로 계정을 고른다(위 "계정이 여러 개일 때"). `--user`는 `--with`와 같이 쓴다.
  - 아이디는 계정의 것(아니면 `--user` 시크릿)이다. 페이지는 https만 받는다(`localhost`·`127.0.0.1`만 http). 시작 페이지의 호스트가 시크릿의 허용 도메인이어야 브라우저를 띄운다.
  - Playwright는 사용자가 설치한 것을 쓴다. 전역 `playwright`/`playwright-core`(nvm·Homebrew·/usr/local 순, 최신 node 먼저), 또는 `CREW_PLAYWRIGHT`로 지정한 폴더다. **봇 폴더의 node_modules는 보지 않는다**: 봇이 비밀번호를 받아 적는 가짜 `playwright`를 둘 수 있어서다. 모듈과 짝인 Chromium이 없으면 Playwright 캐시의 headless shell로 띄운다. Playwright가 없으면 설치 방법(`npm install -g playwright && npx playwright install chromium`)을 봇에게 알려 주고, Crew가 설치하지는 않는다.
  - 그 폴더들(nvm·Homebrew·Playwright 캐시)은 사용자의 것이라 봇도 바꿀 수 있다. 그래서 node·Playwright·브라우저를 **사용자가 허락한 해시로 고정**한다. node는 파일, Playwright와 브라우저는 폴더 전체(파일마다 이름·실행 비트·내용, 링크는 가리키는 곳)의 sha256이다. 처음 쓸 때나 하나라도 바뀌면 봇 대화에 확인 카드(`이 도구로 로그인할까요?`)를 띄워 경로와 해시를 보여 주고, `crew secret fill`은 답을 8분까지 기다린다. "믿고 쓰기"면 그 해시를 Crew 홈 `secret-fill-tools.enc`(`secrets.enc`의 키로 봉인, 봇이 써 넣은 파일은 열리지 않음)에 고정하고 로그인한다. "쓰지 않기"·닫기면 아무것도 입력하지 않는다. 답이 늦으면 fill은 멈추고, 나중 답은 봇에게 메시지로 간다. 이 카드도 다른 봇에게 넘기거나 `crew answer`로 답할 수 없다.
  - 다른 사용자가 바꿀 수 있는 도구는 쓰지 않는다: 파일·폴더와 그 위 폴더들이 내 것이나 root 것이고, 그룹·다른 사용자 쓰기 권한이 없어야 한다(root의 sticky 폴더는 예외). 폴더 밖을 가리키는 링크도 거부한다. 브라우저는 모듈이 짝으로 적은 headless shell 빌드가 캐시에 있으면 그것, 없으면 최신을 늘 `executablePath`로 지정해 띄운다.
  - 스크립트는 파일로 쓰지 않고 `node -e`로 넘긴다(임시 폴더의 파일은 미리 놓이거나 바뀔 수 있다). 값은 그대로 stdin이다.
  - 남은 한계: 카드 답은 아직 데몬 소켓으로 오므로 같은 사용자로 도는 프로세스가 흉내 낼 수 있다(소켓 신원 작업에서 앱 전용 경로로 옮긴다). 해시를 잰 뒤 실행하기까지의 짧은 틈도 남는다.
  - Crew의 스크립트(`node -e`, 값 없음)가 stdin으로 아이디·비밀번호를 받는다. 헤드리스 Chromium으로 페이지를 열고, 아이디·비밀번호 칸을 찾아(아이디 먼저 받는 두 단계 로그인 포함) 채운 뒤 제출한다. 비밀번호를 치기 직전에 페이지 호스트를 다시 확인한다.
  - 판정
    - 2단계 인증 칸이나 문구가 보이면 `pending`/`needs_2fa`, 캡차면 `pending`/`captcha`.
    - 비밀번호 칸이 남아 있으면 `failed`. 오류 문구(`[role=alert]` 등)가 틀렸다는 뜻이면 `wrong_credentials`, 아니면 `unknown`이고 원문은 `reason_text`.
    - 시간 초과는 `timeout`, 다른 사이트로 가 버리거나 비밀번호 칸이 없으면 `site_error`.
    - 그 밖에는 `ok`.
  - 성공하면 세션(Playwright `storageState`, 쿠키 포함)을 Crew 홈 `secret-sessions`(0700) 안의 `<범위>__<이름>.json`(0600, 봇 폴더 밖)에 두고 경로를 봇에게 알려 준다. 시크릿이 지워질 때(1회용은 턴이 끝날 때) 같이 지운다. 이 파일은 봇이 읽어야 쓸 수 있으니, 쿠키가 봇에게 보이는 것은 막지 못한다.
  - 대화 줄: `login_ok`·`login_failed`·`login_pending`. 사이트·아이디로 남고, `reason`·`reason_text`가 붙는다. `uses[0]`에는 시작 페이지, 명령(`crew secret fill --with …`), 도착한 페이지나 실패 이유가 들어간다.

- **`crew secret curl`** (구현): 봇은 값 자리에 `{{NAME}}`을 쓴다. 예: `crew secret curl -sS -H "Authorization: Bearer {{API_KEY}}" https://api.example.com/v1/me`
  - 받는 옵션은 `-X -H -d --data-raw --data-binary --data-urlencode --json -u -A --max-time --connect-timeout --url -s -S -f -i -I -G --fail-with-body --compressed`, URL 하나뿐이다.
  - `-o`·`-v`·`--trace`·`-K`·`-L`·`-k`·`--libcurl`·`@파일` 데이터처럼 값을 파일에 쓰거나 다른 곳으로 보낼 수 있는 옵션은 거절한다. `-H @파일`·`--data-urlencode 이름@파일`처럼 파일을 읽는 형태도 거절한다. `--data-urlencode 이름=내용`은 내용에 `@`가 있어도 받는다.
  - `{{}}`는 `-H`·`-u`에만 쓴다. 본문(`-d`·`--json` 등)과 URL(쿼리와 호스트 포함)에 넣으면 거절한다: 보낸 내용을 다시 보여 주는 사이트(gist, 이슈, 검색)를 거치면 값이 봇에게 돌아가기 때문이다.
  - https만 받는다(`localhost`·`127.0.0.1`만 http 허용).
  - 쓰인 시크릿마다 허용 도메인에 그 호스트가 있어야 한다(하위 도메인 포함). 없으면 거절하고 설정에서 추가하라고 알린다. `--user` 시크릿(git·fill)도 같은 확인을 거친다.
  - 허용 도메인에는 한 단어(`com`)와 공개 접미사(`github.io`, `co.kr`)를 받지 않는다. 그 아래 모든 사이트로 값이 갈 수 있어서다. `localhost`와 IP 주소는 받는다.
  - 값은 `curl -q -K -`의 stdin 설정으로만 넣는다(따옴표·줄바꿈 이스케이프, 명령줄·환경 변수·파일에 없음). 깨끗한 환경에서 실행한다.
- **`crew secret git --with NAME [--user NAME_ID] clone|fetch|pull|push|ls-remote …`** (구현)
  - `--with`를 빼면 원격의 호스트로 계정을 고른다(위 "계정이 여러 개일 때").
  - 아이디는 `--with`가 계정 비밀번호면 그 계정의 아이디, 아니면 `--user` 시크릿, 둘 다 없으면 `x-access-token`(토큰용)이다.
  - Crew가 git을 직접 돌린다. `-c credential.helper=`로 저장소·전역 helper를 비우고, Crew helper 하나만 둔다. 이 helper는 git이 묻는 호스트(포트 뗌)가 허용 도메인일 때만 fd 3 파이프의 자격 증명을 내준다.
  - git이 띄우는 프로그램은 fd 3을 물려받는다. 그래서 git이 다른 프로그램을 하나도 띄우지 않을 때만 돌린다.
    - 전역·시스템 설정은 읽지 않는다(`GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`). merge 커밋용 `user.name`·`user.email`만 Crew가 읽어 `-c`로 넘긴다. 전역 설정의 LFS 필터도 꺼지므로 LFS 파일은 포인터로 받는다.
    - 실행 전에 저장소 설정(local·worktree, include 포함)을 `git config --list`로 읽어, 안전 목록(`core.bare`, `remote.*.url`, `branch.*.merge`, `user.*` 등)에 없는 키가 하나라도 있으면 돌리지 않고 그 키 이름을 알려 준다. filter·fsmonitor·include·`http.<url>.*`·`url.*.insteadOf`·`remote.*.uploadpack`·`credential.helper`가 여기서 걸린다. 설정이 읽히지 않으면 돌리지 않는다.
    - `-c`로 `core.hooksPath=/dev/null`, `core.fsmonitor=false`, `http.sslVerify=true`, `http.proxy=`, `protocol.allow=never` + `protocol.https.allow=always`(허용 도메인이 `localhost`·`127.0.0.1`뿐일 때만 http도), 서브모듈 재귀 끔.
    - 남는 틈: 확인과 실행 사이에 봇이 설정을 바꾸는 경합. 이건 H1(데몬이 봇을 확인)과 별개로 남는다.
  - 옵션은 명령마다 허용 목록만 받는다(`push -u --force-with-lease --tags`, `fetch --depth --prune`, `clone --depth -b --single-branch` 등). git은 긴 옵션 줄임(`--upl`)과 붙여 쓴 짧은 옵션 값(`-c…`, `-u…`)을 받으므로 거절 목록으로는 막을 수 없다. `-u`는 push에서만 받는다(clone에서는 프로그램 지정). `::`가 든 인자도 거절한다.
- 둘 다 출력(stdout·stderr)은 가린 뒤 봇에게 돌려주고, 종료 코드도 그대로 전한다. 실행은 최대 10분이다.
- 대화 줄: 쓸 때마다 `used` 줄의 `uses[]`에 `running`으로 넣고, 끝나면 `ok`/`failed`, note(실패면 stderr 마지막 줄 또는 `exit N`), 가린 개수를 채운다. 한 턴의 사용은 한 줄에 모이고, 턴이 끝나면 다음 사용은 새 줄이 된다. 계정이면 이름 대신 사이트·아이디로 남는다.

- **`fill`**: Crew가 Playwright 스크립트(Crew 것)를 띄우고 값은 stdin으로 넘긴다(argv·env 아님: `ps`로 안 보이게). 사용자 이름·비밀번호 칸은 `autocomplete="username"`/`"current-password"`, `type=password`로 찾고, 못 찾으면 봇이 준 선택자(비밀 아님)를 쓴다. 로그인 뒤 `storageState`를 봇 worktree 밖 0600 파일로 남기고 그 경로를 돌려준다. 이 파일은 시크릿 `NAME.session`으로 같은 범위·보관 위치를 따르고, 시크릿을 지울 때 같이 지운다. 2단계 인증은 두 번째 시크릿 카드로 받고, 캡차는 "앱에서 계속" 안내.
- **`git-credential`**: git이 묻는 host가 허용 도메인일 때만 답한다.
- **`curl`**: 헤더의 `{NAME}` 자리에 값을 넣어 Crew가 curl을 실행(값은 설정 파일 `-K -`로 stdin). 대상 URL의 host가 허용 도메인이어야 한다. 출력은 가린 뒤 봇에게.
- 도우미 출력·오류는 봇에게 가기 전에 가린다.

## 누출 방지: 가리기

`SecretStore`가 살아 있는 값마다 변형(원문, base64, base64url, URL 인코딩, hex, JSON 이스케이프)을 만들어 두고, 아래 지점에서 `•••`로 바꾼다. 6자 미만 값은 과잉 가리기 때문에 빼고 카드에서 경고한다.

| 지점 | 가릴 수 있나 |
| --- | --- |
| transcript 저장, 도구 카드·스트림 표시 | 예 |
| 보관 색인, 대화 복사본, 봇이 기다리는 줄, 휴대폰으로 보낼 줄, 루틴 기록 | 예 |
| 데스크톱 알림, 웹 푸시 미리보기, 휴대폰 웹 응답 | 예 |
| 리모트·라우터로 가는 대화 | 예(보내기 전에) |
| `crew.log`, 데몬 stderr | 예 |
| 도우미(`fill`·`curl`·`git-credential`) 출력 | 예 |
| 봇에게 주는 지침과 메모(메모리, 공유·그룹 메모리, 레슨, 봇 이름)와 그 사본 | 예. 사용자가 적은 원본은 그대로 둔다 |
| 봇이 실행한 `crew memory show`·`crew share show`·`crew group memory show` | 예(데몬이 읽어서 준다) |
| 봇 CLI 안에서 모델이 받은 도구 출력 | **아니요.** 그래서 값이 출력에 나올 길을 안 만든다 |
| CLI 자체 세션 파일 | **아니요**(남의 파일을 고치지 않는다) |
| 터미널(PTY) 봇 | 화면만 가림 |

가릴 값의 목록(`Masks`)은 저장소와 따로 둔다. 저장소의 잠금은 Keychain 창을 기다릴 수 있어서, 대화를 저장하거나 보여 주는 쪽은 그 잠금을 잡지 않고 목록만 읽는다. 저장 한 번은 시작할 때 읽은 목록을 끝까지 쓴다.

값이 사라질 때(1회용의 턴 끝, 삭제, 새 값으로 덮어쓰기, 계정 수정·삭제, 봇 삭제)는 이 순서를 지킨다.

1. 값은 바로 쓸 수 없게 되지만 가리기 목록에는 10분 더 남는다(`LATE`). 늦게 도착한 줄도 가려진다.
2. 메모리에 있는 대화에서 값(여러 인코딩 포함)을 가리고, 바뀐 대화를 다시 저장한다.
3. 10분 뒤 대화 저장을 잠깐 막고, 메모리를 한 번 더 가린 다음 목록에서 뺀다(`drop_late`). 그 값이 든 답을 아직 쓰는 중이거나 저장소가 바쁘면 다음 차례로 미룬다.

10분이 되는 순간이나 그 뒤에 같은 값이 다시 나오면 가리지 못한다.

봇에게 준 메모는 사본(`cli-memory`, `cli-lessons`, `cli-shared`, `cli-prompts`)을 디스크에 두고, 다음 턴에 달라졌는지 비교한다. 사본은 가려서 쓰고, 값을 새로 저장하거나 데몬이 시작할 때 있던 사본도 가린다(`cli_copies`). 가리기만 달라진 메모는 새 소식이 아니므로 봇에게 다시 보내지 않는다. 그 비교에 쓰는 원문의 해시는 메모리에만 둔다. 압축이나 슬래시로 세션이 접히면 공유·그룹 메모 사본은 지우고, 개인 메모리와 레슨은 세션이 시작한 글로 되돌린다. 다음 턴은 그 시작 글과 다른 지금 글만 다시 알린다.

잠금 순서는 대화 파일(`DISK`) → 대화 → 저장할 대화 목록이다. 저장소의 잠금은 대화 잠금을 잡은 채로 잡지 않는다.

보관 색인은 가린 줄로만 만든다. 값이 사라질 때는 메모리에 없는 색인 파일도 찾아 가린다. 색인의 버전이 오르면 옛 색인 파일을 시작할 때 지우고, 보관을 열 때 대화에서 다시 만든다.

사용자가 알려진 시크릿 값을 일반 메시지에 붙여넣으면 보내기 전에 막고 안내한다. 검사는 데몬이 `Send`·`HoldSend`를 받을 때 한다(`secrets::found_in`).

긴 글을 붙여넣으면 메시지가 아니라 파일로 가므로, `save_paste`가 디스크에 쓰기 전에 데몬에 `SecretCheck`로 같은 검사를 묻는다. 걸리면 파일을 만들지 않고 글을 입력창에 넣으며, 시크릿 이름을 알려 준다. `SecretCheck`는 창만 쓸 수 있다. 봇이 쓰면 값을 맞혀 보는 데 쓸 수 있기 때문이다. 사용자가 고른 파일의 내용은 검사하지 않는다.

## 보관

- 1회용(보관 끔): 데몬 메모리에만, 요청한 봇 범위로. 그 봇의 턴이 끝나면(`turn_ended`) 지우고, Crew가 다시 시작해도 사라진다. 설정 목록에 나오지 않는다. 사라진 값도 위 순서대로 가린다.
- 보관(켬): `secrets.enc`(Crew 홈, 0600). 내용은 `{"v":2, "values":{<범위>/<이름>: 값}, "infos":[시크릿 정보]}`를 AES-256-GCM으로 암호화한 것(앞 12바이트 nonce). 누가(범위)·어디서(도메인)·어느 계정인지는 이 봉인된 정보를 따른다. 평문 `secrets.json`은 목록을 보여 주는 사본일 뿐이라, 봇이 고쳐도 시크릿이 다른 봇이나 다른 사이트로 옮겨 가지 않는다(다르면 로그에 남김). 정보가 없는 예전 파일은 `secrets.json`으로 열고, 다음 저장 때 정보까지 봉인한다. 키는 32바이트 난수로 Keychain(서비스 `Crew Secret`, 계정 `store-key`, 레이블 `Crew · secrets key`)에 있다. 서비스 이름은 Crew 홈마다 다르다. 기본 홈(사용자 DB의 홈 아래 `Library/Application Support/crew`, `$HOME`이 아님)은 늘 쓰던 `Crew Secret`, 다른 홈(`CREW_HOME`)은 `Crew Secret <그 경로 sha256 앞 12자>`다. 그래서 봇이 다른 홈으로 띄운 데몬은 사용자의 키도, 사본도 찾지 못한다. 남는 틈: 봇이 진짜 데몬을 멈추고 기본 홈으로 다시 띄우면 그 데몬은 키를 연다(같은 바이너리라 Keychain이 묻지 않음). 시작 때 Touch ID·암호를 묻지 않기로 해서 이 틈은 그대로 둔다. 키가 없거나 맞지 않으면 열지 않고 로그에 남긴다(값을 지어내지 않음). 보관한 것이 하나도 없으면 파일을 지운다.
- 맥 키체인에도 저장: 보관에 더해 Keychain 항목 하나(위와 같은 서비스, 계정 `<범위>/<이름>`, 레이블 `Crew · NAME`, 이 Mac에만, iCloud 동기화 안 함). 항목의 비밀번호는 값, 메모(comment)에는 이름·설명·범위·도메인(값 없음). 그래서 Crew 홈을 지워도 Crew가 시작할 때 키체인 사본에서 되살린다. 키체인 접근 앱에서 사본을 지우면 Crew는 자기 암호화 사본으로 계속 쓰고, 다음 시작부터 "키체인에도 저장됨"이 꺼진다. 서명이 바뀐 빌드는 macOS가 처음 한 번 키체인 접근을 물을 수 있다.
- 이름·설명·범위·키체인 여부·도메인·(계정의 아이디)·마지막 활동 같은 메타는 `secrets.json`(0600, 비밀 값 없음).
- 봇이 지워지면 그 봇 범위의 시크릿도 지운다.
- 설정 › 시크릿: 보관한 것만. 계정(사이트·아이디·비밀번호)과 환경 값(이름·설명·허용 도메인)으로 나뉜다. 추가, 수정(설명·도메인·범위·키체인 사본, 값 덮어쓰기), 삭제. 비밀 값은 다시 보여 주지 않고, 계정의 아이디는 보인다. 설정에서 한 일은 대화에 남기지 않고 마지막 활동(`last_activity`: saved·updated·used, 시각·봇·도우미·도메인)에만 남긴다.

## 대화에 남는 줄

`ChatMessage.secret_event`(`SecretEvent`, 값 없음): `saved`(카드에서 보관해 저장), `deleted`(봇이 `crew secret forget`), `updated`, `used`(도우미가 씀: 어디에·가린 개수, 같은 턴은 한 줄로), `login_ok`·`login_failed`·`login_pending`(헤드리스 로그인 결과, 이름 대신 사이트). 1회용은 `saved` 없이 `used`/로그인 줄만. 거절(카드 닫기)은 줄 없이 카드 상태로만. `used`와 로그인 줄은 2단계 도우미가 남긴다.

줄의 데이터: 계정 줄은 `site`·`user`(아이디)만, 환경 값 줄은 `names`. `login_failed`·`login_pending`은 `reason`(`wrong_credentials`·`needs_2fa`·`captcha`·`timeout`·`site_error`·`unknown`)과 `reason_text`(사이트 원문, 가린 뒤). `used`와 로그인 줄은 `uses[]`에 한 턴의 사용을 모은다: `{at, how: fill|git|curl, target: "git push github.com" | "curl GET https://…" | 로그인 페이지, command, state: ok|failed|running, note: "HTTP 401"·도착한 페이지·실패 이유, masked}`. `command`는 봇이 쓴 템플릿 그대로다: 값 자리는 `{{NAME}}`이고, 도우미가 실행하는 순간에만 값을 넣으므로 기록에는 값이 들어갈 일이 없다(그래도 기록 전에 한 번 더 가린다).

## 데몬 인터페이스(3단계 UI용)

창 명령(`api.ts`): `secretAnswer`(카드 답·닫기, 줄마다 값), `secretList`(보관한 시크릿·계정 목록), `secretPut`(설정에서 추가·수정, 값 없으면 그대로), `secretUpdate`(키체인 사본 켜고 끄기, 계정은 같이), `secretForget`, `accountPut`(계정 추가·수정, 비밀번호 없으면 그대로), `accountForget`. 휴대폰 웹도 같은 명령(`/api/invoke`). 타입은 `types.ts`의 `SecretCard`·`SecretField`·`SecretEvent`·`SecretInfo`·`AccountInfo`·`SecretStorage`.

## 위험과 완화

| 위험 | 완화 |
| --- | --- |
| 프롬프트 인젝션으로 다른 도메인에 로그인·전송 | 허용 도메인 필수, 처음 보는 도메인은 확인 카드 |
| 카드 속임("GitHub"라 쓰고 딴 데 씀) | 요청한 봇·이름·허용 도메인을 Crew가 쓴 글씨로 표시 |
| 세션 파일(쿠키)을 봇이 읽음 | 봇이 써야 하는 파일이라 완전히는 못 막음. worktree 밖 0600, 시크릿과 같이 삭제, 쿠키 값도 가리기 목록에 |
| 붙여넣기 실수 | 알려진 값이면 보내기 전에 막음. 첨부가 되는 긴 글은 저장하기 전에 막음 |
| 크래시·메모리 | `zeroize`, 로그·크래시 출력에서 제외 |

## 단계

1. 데몬: `SecretStore`(1회용 메모리, 암호화 파일 보관, Keychain 사본, 범위, 계정, 이벤트 줄) + 시크릿 카드 프로토콜 + `crew secret request/list/forget` + 설정용 목록·수정 API + 가리기 지점 전부.
2. 도우미: `fill`(Playwright 실행, 허용 도메인, 세션 파일), `git-credential`, `curl`.
3. UI: 시크릿 카드, 설정 › 시크릿(디자이너 시안).

각 단계에 보안 테스트: 값이 봇 프롬프트·transcript·로그·푸시·디스크 평문에 안 들어감, 변형 가리기, 도메인 확인, 암호화 파일·Keychain 저장·삭제.
