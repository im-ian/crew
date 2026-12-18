# CLI

CLI도 데스크톱과 같은 데몬, 같은 `agents.json`을 써요. 데몬이 꺼져 있어도 `agent` / `memory` / `routine`의 설정 변경은 파일에 바로 반영돼요. `group add|join|leave`는 데몬이 떠 있으면 데몬이 `groups.json`에 쓰고, 꺼져 있으면 CLI가 바로 써요. 켜져 있는 창은 새 그룹과 옮겨진 봇을 다음 목록 갱신(2초)에서 가져와요. 그 사이 창이 배치를 저장해도, 창이 마지막으로 읽은 배치와 비교해서 창이 건드리지 않은 봇은 데몬이 둔 자리에 남아요. `groups.json`은 `groups.json.lock`으로 한 번에 하나씩만 고쳐요. `tell`, `send`, `reset`, `routine run`처럼 살아 있는 세션이 필요한 명령은 데몬을 띄운 뒤에 실행해요.

봇 세션 안에서 `crew tell`을 실행하면 `CREW_AGENT_ID`가 보낸 사람이 돼요. `routine`은 봇 id를 생략하면 그 봇의 루틴을 가리켜요 (`crew routine edit 아침 …`). 루틴을 바꾸면 그 봇의 루틴이 다음 실행 시각과 함께 출력돼요. 에이전트 프로세스가 데몬을 새로 띄우지는 않아요.

```bash
crew                    # 데스크톱
crew app
crew daemon             # 백그라운드 서버만
crew stop

crew agent list
crew agent list --json
crew agent add review --cli claude --name "리뷰어"
crew agent add --cli claude --name "API 조사" --group <그룹 id>
crew agent add --cli claude --sub --name "API 조사" --task "결제 API 문서 정리" --group <그룹 id>
crew agent add impl --cli grok --cwd ~/Projects/app
crew agent add hack --cli codex
crew agent set grok --name "그록봇 테스터"
crew agent set grok --model grok-4 --effort high --shape circle --color "#ff6a00"
crew agent set review --effort xhigh   # claude: low medium high xhigh max, grok: low~xhigh, agy: none~max
crew agent clone grok --name "Grok 복사본"
crew agent remove shell
crew agent add --cli grok --name "리뷰어"
crew agent add --cli agy --name "안티그래비티"
crew agent add --headless --name "내 봇" --cmd my-ai --print

crew group list
crew group add --name "작업"
crew group add --name "리뷰" --bot review --bot impl
crew group join <그룹 id> review      # 다른 그룹에 있으면 옮겨요
crew group leave review
crew group memory show --group <그룹 id>
crew group memory append 이 그룹은 develop 브랜치에서 일한다   # 봇 세션 안에선 그 봇의 그룹

crew tell grok 이 파일의 테스트를 보강해줘
crew tell review --from grok 방금 패치 리뷰해줘
crew tell --now review 잠깐 멈춰. 브랜치가 바뀌었어
crew tell --fyi review 배포는 금요일에 하지 않는다
crew reconnect          # 봇 세션 안: 턴이 끝나면 자기 CLI를 같은 세션으로 다시 띄워 MCP를 새로 연결
crew tell review <<'EOF'
인자가 없으면 메시지를 stdin에서 읽어요
EOF
crew ask --question "어느 쪽을 고를래?" --option A --option B --option C
crew ask --question "어떤 걸 넣을까?" --option 테스트 --option 문서 --multi
crew ask --question "로그인" --input 아이디 --input 비밀번호
crew ask -q "머지할까요?" -o 네 -o 아니요 -q "릴리즈 이름은?" --input 이름

crew show src/App.tsx:42                    # 채팅 옆에 파일 열기 (봇 세션 안에서)

crew routine add grok --name "아침" --schedule "0 8 * * 1-5" --prompt "오늘 할 일 브리핑"
crew routine add grok --name "아침" --schedule "평일 8시에 브리핑" --prompt "오늘 할 일 브리핑"
crew routine list grok
crew routine edit grok 아침 --schedule "0 9 * * 1-5"
crew routine edit grok 아침 --skip-if-running true   # 이전 실행이 아직 진행 중이면 이번 실행은 건너뛰어요 (add에는 --skip-if-running)
crew routine pause grok 아침
crew routine remove grok 아침
crew routine run grok 아침

crew memory show grok
crew memory set grok 사용자는 한국어로 짧게 답하길 좋아한다
crew memory append grok 이 레포는 워크스페이스 루트가 crew 다

crew share show
crew share append 배포는 develop에서 확인한다
crew share set 팀 규칙만 남긴다

crew remote list                              # 붙어 있는 라우터와 그 위의 원격 봇
crew tell lab/acc_k3j9x0abcd12 이 API 리뷰 부탁해   # 다른 PC의 봇
crew team memory show
crew team memory append 배포는 금요일에 하지 않는다
crew team memory set --remote lab 팀 규칙만 남긴다

crew messages grok
crew reset grok
crew reset grok --drop-routines
```

## `crew agent add`

`--cli grok|claude|codex|agy|gemini|copilot|opencode` 또는 `--cmd …`가 필요해요. `--cmd`를 주면 `--cli`는 무시돼요. `--cmd`는 꼭 맨 끝에 두세요. 그 뒤에 오는 건 `--name` 같은 플래그까지 모두 명령의 인자로 들어가요. 모르는 명령을 대화로 쓰려면 `--headless`를 같이 주세요. 메시지는 그 명령의 마지막 인자로 붙어요. `--headless`가 없으면 모르는 명령은 터미널로 남아요. id를 생략하고 `--name`을 주면 id를 만들어서 `ok <id>`로 출력해요. id를 직접 주면 그 id를 그대로 써요. 작업 폴더를 생략하면 그룹에 넣을 때는 그 그룹의 폴더, 그룹에 폴더가 없거나 그룹 없이 만들면 `/tmp/crew-demo/<id>`가 돼요.

- `--group <그룹 id>`는 만들면서 그 그룹에 넣어요. 사용자는 아무 그룹이나 넣을 수 있어요. 봇이 부르면 생략했을 때도 자기 그룹(`mine`)에 만들고, 다른 그룹에는 만들기 범위가 "모든 그룹"일 때만 만들어요. `mine`은 봇만 써요. 없는 그룹이나 보관한 그룹이면 이유와 할 일을 말하고 아무것도 만들지 않아요.
- `--sub`은 서브 봇으로 만들어요. 봇이 만든 봇은 `--sub`이 없어도 늘 서브 봇이에요. 사용자가 쓰면 `--group` 그룹의 대표 봇이 만든 서브 봇이 되므로 대표 봇이 있는 그룹이 필요해요. `--task "<한 줄>"`은 그 서브 봇이 맡은 일이고 `--sub`과 함께 써요(봇은 생략해도 돼요). 서브 봇 기록은 데몬이 하므로 `--sub`은 데몬이 떠 있어야 해요.

`crew agent list`는 열 순서(id, 이름, 상태, 모델, 노력, 폴더, 명령)가 그대로이고, 서브 봇은 이름 뒤에 `[서브]`(영어면 `[sub]`)가 붙어요. `--json`은 봇마다 `id`, `name`, `status`, `model`, `effort`, `cwd`, `cmd`, `sub`(`made_by`, `made_at`, `task`, `idle_min`), `group`, `task`(팀원이 맡긴 일 한 줄), `waiting`(그 봇이 아직 받지 않은 말 수), `working_min`(Crew가 시작한 턴을 일하는 중이면 시작한 지 몇 분, 쉬는 중이거나 터미널에서 직접 시작한 턴이면 `null`)을 담은 배열을 출력해요. 대표 봇은 서브 봇을 만들지 정할 때 이 값을 봐요.

## `crew group`

`crew group add --name`은 사이드바 그룹을 만들어요. `--bot <id>`를 반복하면 그 봇을 다른 그룹에서 빼 새 그룹에 넣어요. 없는 봇 id는 거절해요. 데몬이 떠 있으면 데몬이 만들어요(봇이 부르면 거절돼요). `crew group join <그룹 id> <봇 id>`는 이미 있는 봇을 그 그룹에 넣어요. 한 봇은 한 그룹에만 있어서 다른 그룹에 있던 봇은 옮겨지고, 그 그룹의 대표 봇이었다면 대표에서 내려와요. 넣는 그룹에 폴더가 있으면 그 폴더가 봇의 작업 폴더가 돼요(창에서 끌어 넣을 때와 같아요). `crew group leave <봇 id>`는 봇을 그룹에서 빼 그룹 없는 봇 맨 아래에 둬요. `crew group list`는 `id`, 이름, 봇 id를 탭으로 나눠 출력해요. `crew group memory show|set|append`는 `--group <id>`의 노트를 다뤄요. 생략하면 `CREW_AGENT_ID` 봇이 있는 그룹이에요.

## 봇이 봇을 만들고 고치고 지울 때

창·폰·터미널에서 쓰는 `crew agent add|clone|set|remove`, `crew reset`, `crew group …`은 그대로예요. 봇이 부르면 규칙은 하나예요: **그룹의 대표 봇**만 자기 그룹에 서브 봇을 만들고(매번 카드로 물어요), 자기가 만든 서브 봇을 고치고 지워요(묻지 않아요). 다른 봇은 봇을 만들거나 고치거나 지울 수 없어요. 데몬은 요청한 봇을 프로세스로 알아내고, 대표인지는 요청할 때마다 `groups.json`의 `lead`로 봐요. 그래서 대표가 바뀌면 바로 따라가요. 이 규칙은 저장된 값으로 바뀌지 않아요(예전 버전이 `perms.json`에 저장한 권한 `perms`는 읽을 때 무시하고, 다음에 파일을 쓸 때 빠져요).

| 요청 | 대표 봇 | 다른 봇(서브 봇 포함) |
| --- | --- | --- |
| `agent add`, 자기 자신 `clone` | 자기 그룹에만, 카드로 물어요 | 못 해요 |
| 남의 `agent set`, 남의 `reset`, `group join`·`leave` | 자기가 만든 서브 봇만, 바로 해요 | 못 해요 |
| `agent remove` | 자기가 만든 서브 봇만, 바로 해요 | 못 해요 |
| 그룹 만들기·보관·되살리기·지우기 | 못 해요 | 못 해요 |

- 자기 프로필을 고치는 `crew agent set`(id 생략)과 자기 `reset`은 늘 돼요.
- `crew group join|leave`로 대표 봇은 자기가 만든 서브 봇을 자기 그룹에 넣거나 그룹에서 빼기만 해요. 대표 봇은 스스로 그룹을 떠날 수 없고, 라우터 대표 봇은 봇이 옮길 수 없어요.
- 서브 봇의 일(`--task`)은 한 줄로 바꾸고 120자까지만 남겨요.
- 데몬이 꺼져 있으면 봇의 `crew group join|leave`와 `crew agent add --group|--sub`은 거절돼요. Crew가 다시 뜬 뒤에 하세요.
- 대표 봇이 만든 봇은 자기 그룹에 들어가고(`--group`으로 다른 그룹을 정하면 거절), 그 봇의 서브 봇이에요. 서브 봇은 봇을 만들거나 루틴을 더할 수 없어요. 서브 봇이 그룹의 대표가 되어도 봇을 만들 수 없어요.
- 봇이 만들 때는 `--cli`로 AI 종류만 골라요(`--cmd`·`--headless`는 거절). `--sub`에 `--cli`가 없으면 부른 봇과 같은 AI로 만들어요. 모델은 만든 봇과 같거나 기본, 노력은 만든 봇 이하이거나 기본, 폴더는 만든 봇의 폴더·그룹 폴더 안이에요. 서브 봇을 고칠 때도 같고, 서브 봇의 폴더를 비울 수는 없어요. 복제는 자기 자신만 되고, 명령은 그 AI의 기본으로 다시 만들고 루틴은 가져가지 않아요.
- 서브 봇은 만든 봇당 3개, 그룹당 8개까지이고, 한 봇은 1분에 하나만 만들어요. 실행 직전에 다시 세요. 이미 있는 봇이나 보관한 그룹의 봇과 같은 id로는 만들 수 없어요. `perms.json`을 읽을 수 없으면 봇은 아무 봇도 만들지 못해요.
- 라우터 대표 봇은 봇이 지울 수 없어요. 일하는 중이거나 받은 일·열린 카드가 있는 봇도 봇이 지울 수 없어요.
- 대표 봇이 서브 봇을 만들면 Crew가 그 봇의 채팅에 카드를 띄우고, 명령은 "카드로 물었어요"를 찍고 `crew ask`처럼 기다려요. 사용자가 허락하면 Crew가 직접 실행하고(그때 대표인지 다시 봐요), 명령이 끝났으면 결과를 그 봇에게 메시지로 알려요. 거절·카드 닫기·사용자의 멈춤·데몬 재시작이면 실행하지 않아요. 같은 요청은 카드 하나로만 물어요. 한 봇이 봇에 관한 카드를 한 번에 3장까지만 열 수 있어요.
- 지우는 중인 봇에게 보내는 `crew tell`은 오류로 돌아와요.
- 봇에게 붙는 지침(공유 메모 노트)에서 서브 봇 만들기 안내는 대표 봇만 받아요(언제 만들지, 매번 카드로 묻는다는 것, 쉬는 시간, 거절되면 다른 길로 돌아가지 말 것). 다른 봇의 지침에는 봇 만들기·지우기 이야기가 없어요. 서브 봇은 자기가 누구의 서브 봇인지와 언제 정리되는지만 받고, 보고는 만든 봇에게만 해요.

### 서브 봇 정리 설정

대표 봇 설정의 **봇 정보** 탭 아래 **서브 봇 정리**에서 바꿔요(창과 폰). 대표가 아닌 봇과 서브 봇에는 이 칸이 없어요. 바꾸는 요청(`SetSubCleanup`)은 창과 폰에서만 되고, 봇이나 터미널은 못 해요. 이 설정은 권한과 상관없어요.

- 이 봇이 만든 서브 봇을 지울 때 대화를 보관할지(`archive_on_remove`, 기본 켬)와 얼마나 쉬면 지울지(`idle_min`, 기본 30분, 10분·30분·1시간·2시간)를 정해요. 쉬는 시간을 바꾸면 이 봇이 이미 만든 서브 봇에도 다음 확인부터 적용돼요.
- `perms.json`의 그 봇 줄에 `cleanup`으로 저장하고, 기본값이면 저장하지 않아요. 예전 버전이 `perms` 안에 저장한 보관·쉬는 시간은 읽어서 이어 써요.

사이드바에서 서브 봇은 만든 봇 바로 아래에 들여써서 보이고 이름 옆에 "서브"가 붙어요. 쉬는 중이면 미리보기 자리에 "쉬는 중 · N분 뒤에 지워요"가 보여요. 오른쪽 클릭 메뉴의 **계속 쓰기**는 서브 표시를 떼서 일반 봇으로 남기고(다시 정리되지 않아요), **지금 지우기**는 확인 뒤 지워요(만든 봇이 보관을 켜 두었으면 대화는 보관해요). 만든 봇이 다른 그룹에 있거나 사라졌으면 들여쓰지 않고 칩만 붙어요.

### 서브 봇 정리

Crew는 서브 봇을 스스로 정리해요. 15초마다 보고, 일하는 중이거나 받은 일·열린 카드·승인 대기·백그라운드 작업·기다리는 팀원·플랜 한도로 미뤄 둔 줄이 있는 서브 봇은 건드리지 않아요.

- 쉬는 시간: 마지막으로 무언가 오간 뒤(대표 봇의 `crew tell`도 쳐요) `idle_min`분(기본 30분, 만든 봇의 서브 봇 정리 설정에서 정해요)이 지나면 지워요.
- 수명: 만든 지 24시간이 지나면 쉬지 않아도 지워요. 일하는 중이면 끝난 뒤에 지워요.
- 만든 봇이 사라지면(지워지거나 그 그룹이 보관되면) 서브 봇이 일을 끝낸 뒤 지워요. 데몬이 켜질 때 없는 봇의 `perms.json` 줄을 지우고, 주인 없는 서브 봇은 첫 확인 때 정리해요.
- 지우기 2분 전에 만든 봇에게 일반 tell로 알려요(턴이 시작돼요). 그 사이에 일을 주면 시계가 다시 시작해요. 데몬이 다시 켜지면 다시 알린 뒤 2분을 기다려요.
- 그룹의 대표 봇이 된 서브 봇과 라우터 대표 봇은 정리하지 않아요.
- 지우기 전에 대화를 `archive/<id>/<시각>/`에 보관해요(`messages.jsonl`, 기억이 있으면 `memory.md`, `meta.json`에 `"sub": true`·만든 봇·일·지운 이유 `idle`/`24h`/`maker gone`/`removed by lead`/`removed by bot`/`removed by user`). 만든 봇의 서브 봇 정리 설정 `archive_on_remove`가 끔이면 보관하지 않아요. 봇·사용자가 `crew agent remove`로 서브 봇을 지울 때도 같아요. 보관하지 못하면 지우지 않고 5분 뒤에 다시 해요. 서브 봇 보관본은 30일 뒤에 지워요(다른 보관본은 그대로예요).
- 정리하면 만든 봇의 채팅에 "서브 봇 'API 조사'를 정리했어요. 대화는 보관해 뒀어요." 한 줄이 남아요(턴은 시작하지 않아요).
- 서브 봇을 만들고 지울 때 명단 갱신은 같은 그룹 봇과 만든 봇에게만 가요.

## `crew remote` · `crew team memory`

원격 봇은 0.6.0부터 쓸 수 있어요. 라우터에 붙는 건 앱의 **+ → 원격 봇 추가**에서 해요. `crew remote list`는 라우터마다 별칭, 주소, 내 이름, 대표 봇, 연결 상태와 팀원들의 원격 봇 id(`<별칭>/<계정 id>`)를 출력해요. 그 id로 `crew tell`하면 그 봇이 자기 PC에서 일하고, 답은 보낸 봇에게 돌아와요.

`crew team memory show|append|set`은 라우터의 팀 공용 메모를 다뤄요. `--remote <별칭>`을 생략하면 대표 봇 세션 안에선 그 봇의 라우터, 아니면 라우터가 하나일 때 그 라우터예요. `set`은 그 사이 다른 사람이 고쳤으면 거절돼요. 데몬과 라우터 연결이 필요해요.

## `crew tell`

받는 봇이 일하는 중이면 그 턴이 끝난 뒤에 전해요. `--now`는 지금 턴을 멈추고 이 말부터 시작하게 해요. 멈춰, 취소, 잠깐처럼 바로 들어야 하는 말에 써요. `--fyi`는 받는 봇이 다음 메시지와 함께 읽는 메모예요. 턴을 시작하지 않고 답도 돌아오지 않아요. 둘은 같이 쓸 수 없어요. 메시지를 생략하면 표준 입력에서 읽어서 heredoc도 돼요.

## `crew show`

텍스트·코드 파일을 채팅 옆에 열어 사용자에게 보여 줘요. `경로:줄`이면 그 줄에서 열려요. 봇은 `--agent`를 생략하면 `CREW_AGENT_ID`의 채팅이에요.

## `crew reconnect`

봇이 자기 CLI를 같은 세션으로 다시 띄워요. 있어야 할 MCP 도구가 목록에 없을 때 한 번 실행하고 턴을 끝내요. 사용자가 도구·MCP·설정을 설치하거나 바꿨다고 하고 확인해 달라고 할 때도, `reconnect`라는 말을 듣지 않아도 그렇게 해요. 지금 턴이 끝나면 Crew가 그 봇의 CLI를 내리고, 다음 턴이 저장된 세션을 이어 다시 띄워요. 그때 디스크의 MCP 설정을 다시 읽어 도구가 연결되고, 봇은 `[crew system]` 메시지를 받아 확인을 이어 가요. 돌고 있는 턴이 없으면 바로 다시 띄워요.

- 봇은 자기 CLI만 다시 띄울 수 있어요. 다른 봇 id를 줘도 자기 것으로 바뀌어요.
- 도구와 관계없는 "확인해줘"나 "봐줘"에는 실행하지 않아요.
- 직전 재연결 노트가 같은 도구가 아직 없다고 했으면 다시 실행하지 않고, 없는 도구만 말해요.
- 서브에이전트나 watch가 돌고 있으면 같이 끝난다고 말하고 실행하지 않아요. 실행해서 CLI가 내려가면, 그때 백그라운드로 돌리던 서브에이전트·감시·셸은 같이 끝나요.
- 턴마다 새로 뜨는 CLI(gemini·copilot·opencode 같은)는 내릴 프로세스가 없어요. 메시지만 보내면 다음 턴에 도구가 다시 연결돼요.
- Crew가 모르는 명령을 터미널에서 돌리는 봇은 이어 띄울 세션이 없어서 이유를 출력하고 거절해요.
- 한 봇에 10분에 3번까지예요. 그 뒤로는 거절하고, 어떤 도구가 없는지 사용자에게 말하라고 안내해요.
- 실행할 때마다 `crew.log`에 한 줄 남아요.

## `crew feedback lesson`

```
crew feedback lesson <mark-id> --keep "<한 줄>" | --avoid "<한 줄>" | --same <lesson-id>
```

사용자가 답에 👍/👎를 남기면 그 봇의 다음 턴에 `[crew system]` 안내가 한 번 붙고, 봇은 이 명령으로 규칙 한 줄(80자 이내)을 남겨요. 같은 말을 하는 줄이 이미 있으면 `--same`으로 횟수만 올려요. 봇은 자기 규칙만 쓸 수 있어요.

- 봇이 읽는 줄은 최대 8개예요. 👍 줄은 3번 모여야 읽어요. 넘치면 약한 줄(횟수 × 최근도, 30일마다 절반, 👎는 2배)부터 비슷한 줄에 합치고, 그래도 넘치면 빼요. 뺀 줄은 지우지 않아서 되돌릴 수 있어요.
- 사용자가 직접 쓰거나 고친 줄, 고정한 줄(최대 3개)은 자동으로 빠지거나 합쳐지지 않아요.
- 봇은 `# Feedback lessons` 블록으로 받아요. 새 세션의 지침에 들어가고, 이어지는 세션에는 바뀐 턴과 압축 다음 턴에만 붙어요. 터미널 봇은 띄울 때만 받고 안내는 받지 않아요.

## `crew ask`

`--question`(`-q`)을 반복하면 한 카드에 여러 질문을 묶어요. 각 `--option`(`-o`), `--input`, `--hint`, `--multi`는 바로 앞 `--question`에 붙어요. 사용자가 비워 둔 질문은 `(답 없음)`으로 돌아와요.

`crew ask`는 답을 최대 9분 기다려요. 그때까지 답이 없으면 표준 오류로 "카드는 아직 열려 있고, 답은 나중에 새 메시지로 온다"는 안내를 남기고 종료 코드 0으로 끝나요. 표준 출력은 비어 있어서 스크립트는 답과 구분할 수 있어요. 카드는 닫히지 않아요. 사용자가 고르면 그 답이 봇에게 새 메시지로 가요. CLI가 시간 제한으로 `crew ask`를 먼저 끊어도 마찬가지예요. 데몬이 카드를 띄웠다는 신호를 보내지 않았거나 연결을 끊으면 실패로 끝나요.

**사용자가 닫은 카드는 그 일의 취소예요.** 기다리던 `crew ask`는 "사용자가 카드를 닫았어요 … 진행하지 마세요. 다시 묻지도 마세요."를 출력하고 종료 코드 1로 끝나고, 명령이 이미 끝났으면 같은 말이 `[crew]` 메시지로 가요. 계정 고르기·도구 확인·시크릿 입력 카드도 같아요.

카드를 닫으면 창이 뜨고, 거기에 남길 말을 적을 수 있어요(비워도 돼요). 말을 남기면 봇에게는 "사용자가 카드를 닫고 이렇게 말했어요: … 이 카드의 질문은 다시 묻지 말고, 이 말에 따라 진행하세요."가 **한 번만** 가요. 기다리던 명령이 있으면 그 출력으로, 없으면 그 말풍선이 곧 봇에게 가는 메시지예요. 남긴 말은 카드 아래 내 말풍선으로 남아요. 봇이 거둔 카드(`crew ask close`)와 턴이 멈춰 닫힌 카드는 이 말을 쓰지 않아요.

**카드를 열어 둔 채 메시지를 보낼 수 있어요.** 확인창 없이 바로 가고 카드는 그대로 열려 있어요. 봇이 `crew ask`로 그 카드를 기다리는 중이면 명령이 "사용자가 메시지를 보냈고 카드는 열려 있다"는 안내를 받고 손을 떼서, 턴이 끝나는 대로 메시지를 읽어요. 끊고 들어가는 보내기(⌘⇧Enter, "바로 보내기" 설정, 줄 선 메시지의 "지금 보내기")도 카드를 닫지 않고, 그 메시지와 함께 카드가 열려 있다고 알려요. 어느 쪽이든 나중 답은 봇에게 메시지로 한 번 가요.

**턴이 끊길 때 카드는 사용자가 멈출 때만 닫혀요.** 정지(정지 버튼이나 "멈춰" 같은 말)와 터미널에서 직접 친 `crew tell --now`가 그래요. 이때는 새 턴을 만들지 않고, 봇의 다음 메시지에 "사용자가 턴을 멈춰서 질문 카드가 닫혔어요"가 붙어요. 다른 봇의 `crew tell --now`, 자동 재시도(응답 없는 resume, 세션 못 엶, 일시 오류, 로그인 필요), 다른 PC의 작업 취소, 데몬 재시작은 카드를 열어 둬요. 기다리던 명령은 손을 떼고, 그 뒤의 답은 봇에게 메시지로 한 번 가요. 계정 고르기·도구 확인 카드도 같아요.
