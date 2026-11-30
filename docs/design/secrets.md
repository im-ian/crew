# 시크릿 입력 설계

> 상태: 결정됨(2026-11-30, 같은 날 기간 개념을 빼고 계정을 더함), 구현 중. 1단계 데몬 → 2단계 쓰는 도우미 → 3단계 UI(디자이너 시안).

## 목표

- 봇이 비밀번호·토큰·env 값이 필요할 때 사용자가 **카드에 입력**하고, 봇은 그 값을 **보지 않고 쓴다**.
- 값은 대화 내용(transcript), 봇의 컨텍스트, 휴대폰·웹 푸시, 로그, 리모트(라우터) 어디에도 들어가지 않는다.
- 보관한 시크릿은 지울 때까지 남는다. 보관하지 않은 것은 Crew가 다시 시작하면 사라진다(1회용).
- 로그인 정보는 계정(사이트 + 아이디 + 비밀번호)으로 묶여 설정에서 목록·추가·수정·삭제한다.
- 예: "깃허브에 로그인해 줘" → 시크릿 카드 → 입력 → Crew가 헤드리스 브라우저로 로그인 → 봇은 "로그인됨"과 세션 파일 경로만 안다.

## 원칙

**값이 봇 컨텍스트에 한 번이라도 들어가면 이미 늦다.** 봇이 받은 것은 모델 제공자(Anthropic·xAI·OpenAI·Google)에게 가고, CLI 자체 세션 파일(`~/.claude/projects/*.jsonl`, Codex rollout 등)에도 남아 Crew가 나중에 지울 수 없다. 그래서 값이 봇에게 갈 길을 만들지 않고, 값을 쓰는 코드는 전부 Crew 것으로 한다. 출력 가리기(•••)는 실수로 섞였을 때의 그물이다.

지금 `crew ask --input`은 라벨이 비밀처럼 보이면(`choice.rs` `looks_secret`) 화면에서만 가리고 봇에게는 원문을 준다(`format_answer`). 시크릿은 이것과 별개의 카드다.

## 정한 것

| 항목 | 결정 |
| --- | --- |
| 쓰는 방법 | **Crew가 직접 쓰는 도우미만**: 헤드리스 로그인 `fill`, `git-credential`, `curl` 헤더 주입. 감싼 명령에 env 주입(우회 가능)과 봇 프로세스 env(`printenv` 한 번이면 노출)는 두지 않는다 |
| 보관 | 카드·설정에서 고른다. **보관 안 함**(기본): 데몬 메모리, Crew가 다시 시작하면 사라짐(1회용). **보관**: Crew 홈 `secrets.enc`(AES-256-GCM, 평문 없음)에, 그 키는 Keychain 항목 하나. **키체인에 기억하기**: 시크릿마다 Keychain 항목 |
| 범위 | 기본 **이 봇만**. 그룹·모든 봇으로 넓힐 수 있음. 리모트 봇(다른 Mac)은 항상 범위 밖, 값은 Mac 밖으로 안 나감 |
| 기간 | **없음.** 만료·보관 기간·최대 기간을 두지 않는다. 보관한 것은 지울 때까지 남는다 |
| 계정 | 사이트(도메인) + 아이디 + 비밀번호. 이름 둘(`GITHUB_ID`, `GITHUB_PW`)이 한 묶음으로 범위·보관 위치를 같이 따른다. 아이디는 다시 보여도 되고, 비밀번호는 다시 못 본다(덮어쓰기만) |
| 허용 도메인 | `fill`·`curl`은 필수. 처음 보는 도메인이면 확인 카드 |
| 휴대폰 입력 | 허용. Tailscale 안 기존 기기 인증 경로(`/api/invoke`), 값은 데몬 메모리(또는 Keychain)에만 |
| 헤드리스 브라우저 | 이미 깔린 Playwright를 Crew가 실행. 없으면 설치 안내(Crew가 설치하지 않음) |
| 표시 순서 | 카드·기록·목록 모두 **이름(ENV) 먼저, 사람용 설명 뒤**: `GITHUB_PW · GitHub 비밀번호` |
| 카드 | 범위·보관 세그먼트는 full-width. 모양은 디자이너 시안 |

## CLI

이름이 앞, 설명은 선택이다. 이름은 env 이름 규칙(`[A-Z_][A-Z0-9_]*`, 64자까지)을 따른다.

```
crew secret request NAME [--about "설명"] [--domain github.com ...] [--scope bot|group|all]
                         [--user NAME_ID]
crew secret list                     # 이 봇이 쓸 수 있는 시크릿: 이름 · 설명 · (아이디) · 범위 · 보관 위치 (값 없음)
crew secret forget NAME
crew secret fill NAME --url https://github.com/login [--user NAME_USER] [--user-selector …] [--pass-selector …]
crew secret git-credential …         # git credential helper 프로토콜
crew secret curl NAME --header "Authorization: Bearer {NAME}" -- <curl 인자>
```

- `request`는 카드가 닫힐 때까지 기다리고(`crew ask`처럼), 답은 `ok GITHUB_PW ready (this bot, kept until deleted) …`처럼 **값 없이** 온다. 이미 있으면 카드 없이 바로 같은 답.
- `--scope`·`--domain`은 카드의 기본값일 뿐, 사용자가 카드에서 바꾼다. 보관 위치는 봇이 정하지 않는다(카드는 보관 안 함에서 시작).
- `--user NAME_ID`는 같은 카드에 아이디 칸을 하나 더 둔다. 사이트가 있으면 둘이 계정이 된다. 아이디는 보여도 되는 값이라 가리기 대상이 아니다.

## 흐름

```
봇: crew secret request GITHUB_PW --about "GitHub 비밀번호" --domain github.com
  → 데몬이 시크릿 카드를 띄움(데스크톱·휴대폰)
     이름 · 설명 / (아이디) / 값(type=password) / 범위 / 보관(안 함·보관·키체인) / 허용 도메인
  → 사용자가 입력 → 값은 SecretStore(메모리, 보관하면 secrets.enc 또는 Keychain)로만
  → transcript: "🔒 GITHUB_PW · GitHub 비밀번호 입력됨"
  → 봇: "ok GITHUB_PW 준비됨 …"
봇: crew secret fill GITHUB_PW --url https://github.com/login --user GITHUB_USER
  → 데몬이 범위·도메인 확인 → Playwright로 로그인 → 세션 파일 경로와 결과만 봇에게(가린 뒤)
```

## 값을 쓰는 도우미

- **`fill`**: Crew가 Playwright 스크립트(Crew 것)를 띄우고 값은 stdin으로 넘긴다(argv·env 아님: `ps`로 안 보이게). 사용자 이름·비밀번호 칸은 `autocomplete="username"`/`"current-password"`, `type=password`로 찾고, 못 찾으면 봇이 준 선택자(비밀 아님)를 쓴다. 로그인 뒤 `storageState`를 봇 worktree 밖 0600 파일로 남기고 그 경로를 돌려준다. 이 파일은 시크릿 `NAME.session`으로 같은 범위·보관 위치를 따르고, 시크릿을 지울 때 같이 지운다. 2단계 인증은 두 번째 시크릿 카드로 받고, 캡차는 "앱에서 계속" 안내.
- **`git-credential`**: git이 묻는 host가 허용 도메인일 때만 답한다.
- **`curl`**: 헤더의 `{NAME}` 자리에 값을 넣어 Crew가 curl을 실행(값은 설정 파일 `-K -`로 stdin). 대상 URL의 host가 허용 도메인이어야 한다. 출력은 가린 뒤 봇에게.
- 도우미 출력·오류는 봇에게 가기 전에 가린다.

## 누출 방지: 가리기

`SecretStore`가 살아 있는 값마다 변형(원문, base64, base64url, URL 인코딩, hex, JSON 이스케이프)을 만들어 두고, 아래 지점에서 `•••`로 바꾼다. 6자 미만 값은 과잉 가리기 때문에 빼고 카드에서 경고한다.

| 지점 | 가릴 수 있나 |
| --- | --- |
| transcript 저장, 도구 카드·스트림 표시 | 예 |
| 데스크톱 알림, 웹 푸시 미리보기, 휴대폰 웹 응답 | 예 |
| 리모트·라우터로 가는 대화 | 예(보내기 전에) |
| `crew.log`, 데몬 stderr | 예 |
| 도우미(`fill`·`curl`·`git-credential`) 출력 | 예 |
| 봇 CLI 안에서 모델이 받은 도구 출력 | **아니요.** 그래서 값이 출력에 나올 길을 안 만든다 |
| CLI 자체 세션 파일 | **아니요**(남의 파일을 고치지 않는다) |
| 터미널(PTY) 봇 | 화면만 가림 |

사용자가 알려진 시크릿 값을 일반 메시지에 붙여넣으면 보내기 전에 막고 안내한다.

## 보관

- 보관 안 함: 데몬 메모리에만. Crew가 다시 시작하면 사라진다.
- 보관: `secrets.enc`(Crew 홈, 0600). 내용은 `{<범위>/<이름>: 값}`을 AES-256-GCM으로 암호화한 것(앞 12바이트 nonce). 키는 32바이트 난수로 Keychain(서비스 `Crew Secret`, 계정 `store-key`) 항목 하나에 있다. 키가 없거나 맞지 않으면 열지 않고 로그에 남긴다(값을 지어내지 않음). 보관한 것이 하나도 없으면 파일을 지운다.
- 키체인에 기억하기: Keychain(서비스 `Crew Secret`, 계정 `<범위>/<이름>`) 항목마다 하나.
- 이름·설명·범위·보관 위치·도메인·(계정의 아이디) 같은 메타는 `secrets.json`(0600, 비밀 값 없음). 데몬이 시작할 때 이것과 `secrets.enc`·Keychain에서 되살린다.
- 봇이 지워지면 그 봇 범위의 시크릿도 지운다.
- 설정 › 시크릿: 시크릿과 계정 목록, 추가, 수정(설명·도메인·범위·보관 위치, 값 덮어쓰기), 삭제. 비밀 값은 다시 보여 주지 않는다. 계정의 아이디는 보인다.
- 사용 기록: 이름·봇·시각·도우미·도메인만 남기고 값은 남기지 않는다.

## 데몬 인터페이스(3단계 UI용)

창 명령(`api.ts`): `secretAnswer`(카드 답·닫기), `secretList`(시크릿·계정 목록), `secretPut`(설정에서 추가·수정, 값 없으면 그대로), `secretUpdate`(보관 위치 바꾸기, 계정은 같이), `secretForget`, `accountPut`(계정 추가·수정, 비밀번호 없으면 그대로), `accountForget`. 휴대폰 웹도 같은 명령(`/api/invoke`). 타입은 `types.ts`의 `SecretCard`·`SecretInfo`·`AccountInfo`·`SecretStorage`.

## 위험과 완화

| 위험 | 완화 |
| --- | --- |
| 프롬프트 인젝션으로 다른 도메인에 로그인·전송 | 허용 도메인 필수, 처음 보는 도메인은 확인 카드 |
| 카드 속임("GitHub"라 쓰고 딴 데 씀) | 요청한 봇·이름·허용 도메인을 Crew가 쓴 글씨로 표시 |
| 세션 파일(쿠키)을 봇이 읽음 | 봇이 써야 하는 파일이라 완전히는 못 막음. worktree 밖 0600, 시크릿과 같이 삭제, 쿠키 값도 가리기 목록에 |
| 붙여넣기 실수 | 알려진 값이면 보내기 전에 막음 |
| 크래시·메모리 | `zeroize`, 로그·크래시 출력에서 제외 |

## 단계

1. 데몬: `SecretStore`(메모리, 암호화 파일 보관, Keychain 항목, 범위, 계정) + 시크릿 카드 프로토콜 + `crew secret request/list/forget` + 설정용 목록·수정 API + 가리기 지점 전부.
2. 도우미: `fill`(Playwright 실행, 허용 도메인, 세션 파일), `git-credential`, `curl`.
3. UI: 시크릿 카드, 설정 › 시크릿(디자이너 시안).

각 단계에 보안 테스트: 값이 봇 프롬프트·transcript·로그·푸시·디스크 평문에 안 들어감, 변형 가리기, 도메인 확인, 암호화 파일·Keychain 저장·삭제.
