# 쉬는 대화 메모리에서 내리기 설계

> 상태: 제안(2026-12-14). 1단계 단일 경로는 구현됨(`transcript/store.rs`). 메모리에 없는 대화에 쓰면 파일을 먼저 읽는 것 말고는 동작이 같다. 2단계 내리기·다시 읽기 → 3단계 자동 정리 → 4단계 게으른 부팅 → (선택) 5단계 바이트 상한. 2단계 계획은 검토를 거쳐 아래에 반영했다. 2단계(`Slot::Parked`, `transcript::park`/`park_idle`, 다시 읽기, 줄 없이 읽기)도 구현됨. 3단계(데몬 티커가 60초마다 `park_idle`)도 구현됨(park-ticker). 쉬는 대화가 실제로 내려간다. 5b단계(채팅 파일을 한 줄씩 읽기, 읽는 파일은 제자리에서 쓰지 않음)도 구현됨(stream-read). 4단계의 훑기가 같은 줄 세기를 쓰도록 4단계보다 먼저 넣었다. 4단계(부팅이 쉬는 대화를 파일 한 번 훑어 내린 채로 올림, (b)안)도 구현됨(lazy-boot). 5a-1단계(줄의 카드 필드 3개를 `Box`로, #682)와 5a-2단계(자주 도는 길에서 대화 통째 복사를 없앰, fewer-copies)도 구현됨.
> 아래 줄 번호는 `origin/main` f5bc3821 기준이라 낡았다. 새로 쓰는 곳은 `파일:함수` 이름으로 적는다. #578(`messages_page`의 `rev`/`unchanged`)과 #580(바뀐 줄부터 저장)은 main에 들어갔다.

## 목표

- 데몬은 설정된 봇 **모두의** 대화 전체를 `CHATS`(`transcript.rs:19`, `chats()` `:125`)에 들고 있다. 지금 이 대화를 메모리에서 내리는 곳은 그룹 보관(`daemon.rs:park_agent` → `transcript::unload`) 하나뿐이다.
- 쉬는 대화는 메모리에서 내리고, 다시 쓰일 때 디스크에서 읽어 들인다. 사용자 눈에는 아무것도 바뀌지 않는다. 봇 목록 미리보기, 질문 표시, 안 읽음 점, 창 폴링의 `unchanged`가 전과 같아야 한다.
- **잃어버리는 줄이 하나도 없어야 한다.** 이 설계의 절반은 이 조건 때문에 있다.

### "쉬는 대화"

다음을 모두 만족하면 쉬는 대화다.

1. 턴이 없다. 데몬 상태가 `Working`/`Blocked`가 아니고, `AgentChat`의 `pending_idx`가 없고 `hold`·`expecting`이 꺼져 있고 `peer`가 없고 `echo_skip`이 비어 있다. `codex_said`와 `utf8_tail`은 조건이 아니다. 내릴 때 버린다.
2. 사용자를 기다리는 것이 없다. `Pending` 질문 카드(미룬 카드와 넘긴 카드 포함), 답을 붙잡아 둔 카드(`AnswerDelivery::Held`), `Pending` 승인, `queued` 줄, `Pending` 시크릿 카드가 없다. 이 목록은 `waits_on_user_row(m)` 한 함수로 쓰고 `page_start`와 내리기가 함께 쓴다. `Queued` 전달 상태의 카드는 막지 않는다(저장 카드가 파일에서 읽는다).
3. 어느 창이나 휴대폰에서도 열려 있지 않다. 열린 대화는 창이 2초마다(일할 때는 200ms) `get_messages_page`로 폴링하므로(`useCrew.ts:2061`) **마지막으로 읽히거나 바뀐 지 N분**이 지났으면 열려 있지 않다고 본다. 휴대폰도 같은 `get_messages_page`를 쓴다(`web_dispatch.rs:200`). N은 10분으로 시작한다.
4. 파일이 따라잡았다. 저장 대기(dirty·`low`)가 없고, 파일 레이아웃(`Disk`)이 줄 수와 맞고, 내리기 직전 파일 길이가 `Disk.end`와 같고, `.redo`가 없다. 자세한 확인은 "내리기" 절.

### 예상 절감 (실측 기반)

| 항목 | 값 |
| --- | --- |
| 설정된 봇 | 61 |
| JSONL 합계 / 줄 | 165 MB / 176k |
| `CHATS`가 차지하는 live heap | ~416 MB (JSONL의 약 2.5배) / 데몬 footprint ~601 MB |
| 큰 파일 순위 | 1개 12 MB(7%), 10개 77.5 MB(47%), 20개 119 MB(72%). 중앙값 1.9 MB |
| 최근 30분 안에 바뀐 파일(mtime) | 7개, 31.6 MB. 6시간이면 10개 39.5 MB, 24시간이면 15개 68.7 MB |

N=10~30분이면 메모리에 남는 대화는 대략 7개, 31.6 MB × 2.5 ≈ **80 MB**다. 내린 대화마다 남기는 것(아래 `Parked`)은 수 KB라 61개 합쳐도 1 MB가 안 된다. **live heap 416 → ~80 MB, 줄어드는 양 ~330 MB**, footprint는 ~600 → ~270~300 MB로 본다. 마지막 수치는 할당자가 돌려주는 만큼만 맞는다(macOS malloc은 작은 문자열 영역이 조각나면 일부를 쥐고 있다). 그래서 3단계 PR에서 실측한다(테스트 계획 참고). 최악의 경우, 즉 N분 안에 모든 봇이 바쁘면 지금과 같다. 그 경우를 막는 것이 5단계다.

## 방법

### 맵의 값: `Slot`

```rust
enum Slot {
    Loaded(AgentChat),   // 지금과 같음
    Parked(Parked),      // 줄은 디스크에만
}

struct Parked {
    rev: u64,                   // Rows::rev. 같은 파일이면 다시 읽어도 그대로 쓴다
    rows: usize,                // 줄 수. 다시 읽은 뒤 맞는지 본다
    turn_gen: u64,              // 늦게 끝난 턴 스레드가 새 턴을 닫지 않게. 언제나 이어받는다
    summary: [Summary; 2],      // 봇 목록이 읽는 것. ko, en
    card_ids: Vec<String>,      // 이 대화의 모든 카드 id(닫힌 것 포함). 대화를 가로지르는 카드 찾기용
    sealed_result: Option<(String, String)>, // 내려도 `sealed_result`가 답하게
    stamp: Option<Stamp>,       // 내릴 때 파일의 len·mtime·ino. None이면 다음에 새 rev(저장이 시크릿을 가렸거나, 읽기가 redo를 끝냈거나 못 읽었을 때)
    touched: Instant,
}
struct Stamp { len: u64, mtime: SystemTime, ino: u64 } // Whole 저장은 rename이라 ino도 본다
```

`Parked`에 `path`는 두지 않는다. 다시 읽을 때 `persist_path(key)`를 쓰고 stamp도 그 경로에서 잰다. 테스트가 홈을 바꾼 경우는 `Disk.end != len`으로 걸러 내리지 않는다. `Loaded`의 `AgentChat`에는 `touched: Instant`를 더한다. `reach`를 거치는 쓰기와 페이지, 다시 읽기, 턴이 끝나 답이 봉인될 때(`finish_pending`) 갱신한다. `ensure_loaded`는 이미 올라 있는 대화의 `touched`를 갱신하지 않는다. 리모트가 프레임마다 부르니, 갱신하면 리모트 대화는 영영 내려가지 않는다. `with_summary`와 줄 읽기(`with_rows`)는 갱신하지 않는다. 줄 읽기는 내린 대화도 파일에서 읽으니 대화를 붙잡아 둘 까닭이 없고, 데몬이 자주 부르는 `find_last` 같은 확인이 쉬는 대화를 영영 못 내리게 하면 안 된다.

### 내린 대화가 계속 답하는 것

| 읽는 곳 | 무엇을 | 내린 대화에서 |
| --- | --- | --- |
| `list_agents` `daemon.rs:7657`, `remote::agent_infos` `remote.rs:2552` → `summary` `transcript.rs:375` | preview, last_ts, asking, ask_title | `summary`에서 답한다. 읽어 들이지 않는다 |
| `preview` `:501`, `last_ts` `:336`, `has_pending_choice` `:1308`, `pending_card_label` `:1332` → `with_summary` `:360` | 같은 `Summary` | 같다. 내린 대화는 미룬 카드가 없으니(조건 2) `until`=MAX이고, 시간이 지나도 요약이 낡지 않는다 |
| `pending_card_title` `:1336`, `has_pending_question` `:1347`, `pending_choices` `:1851`, `pending_approval` `:2092`, `pending_message_id` `:1803`, `snoozed_choices` `:1293`, `held_choices` `:1836` | 기다리는 것 | 조건 2 덕분에 언제나 없음. 읽어 들이지 않고 빈 값을 돌려준다 |
| `notify::maybe_status_notify` `notify.rs:114` | 위 셋 + `last_reply_text` | `last_reply_text`만 줄이 필요하다. 이건 방금 일을 끝낸 봇이라 거의 언제나 `Loaded`다. 아니면 읽어 들인다 |
| `remote::send_presence` `remote.rs:2158` | `has_pending_choice` | 요약으로 답한다 |
| 창 폴링 `messages_page` `:301` | 페이지 + `rev` | 읽어 들인다(`rev`는 그대로라 같은 토큰이면 `unchanged`) |

### 언제 내리나

- 데몬의 transcript 티커(`daemon.rs:spawn_transcript_ticker`, 150ms)가 틱을 세어(`ParkClock`) 400번에 한 번(~60초) `park_round`를 부른다. 스레드를 따로 두지 않는다. `park_round`는 `transcript::park_idle(IDLE, daemon_may_park)`를 부른다. `IDLE`은 10분(`PARK_IDLE`)이다.
- 환경 변수 `CREW_PARK_IDLE_SECS`(초)가 숫자면 `IDLE` 대신 쓴다. 메모리 측정과 테스트용이고 설정이 아니다. 앱이 띄운 데몬에는 없다. 숫자가 아니면 무시한다.
- `daemon_may_park(key)`은 데몬만 아는 조건을 본다. 상태가 `Working`/`Blocked`가 아니고(headless는 `turn_running`도), inbox와 재시작 뒤 되살린 tell(`recovered_tells`)에 그 봇 몫이 없고, `held::of`가 비었다. 리모트 키(`alias/account`)는 이 PC가 보낸 tell이 아직 돌아오지 않았으면(`remote::has_job`, `jobs.out`) 내리지 않는다. 답 줄이 오는 중이기 때문이다.
- `daemon_may_park`은 chats도 DISK도 쥐지 않은 채 불린다(`park_idle`이 그렇게 부른다). 데몬 잠금(`agents`, 봇의 `inner`, `inbox`, `held`, remote `state`)은 하나씩 잡고 다음 것을 잡기 전에 놓는다. 그래서 순서는 언제나 데몬 잠금 → DISK → chats이고, 티커가 데몬 잠금을 쥔 채 DISK를 기다리는 일은 없다. 바로 잡히지 않는 잠금은 `try_lock`이 실패한 것으로 보고 "바쁨"으로 친다. 모든 대화를 저장하는 티커가 봇 잠금을 기다리지 않게 하려는 것이다. 다음 바퀴가 다시 묻는다.
- 나머지 조건(1의 `AgentChat` 필드, 2, 3의 `touched`, 4)은 `transcript.rs`가 아래 "내리기" 절차 안에서 본다.
- 한 바퀴가 하나라도 내렸거나 지난 바퀴 뒤 다시 읽은 대화가 있으면 로그 한 줄을 남긴다. `[crew] chats: N parked, M read back in since the last round; L in memory, P parked`. `park_idle`은 이번 호출이 내린 것만 센다(`store::park`가 `Ok(true)`를 돌려준 것. 이미 내려 있던 것은 `Ok(false)`). 다시 읽기는 `put_in`이 `Parked` 슬롯을 `Loaded`로 바꿀 때 센다(`transcript::reloads`).
- 처음에는 **시간 기준만** 둔다. LRU·바이트 상한은 5단계에서 실측을 보고 정한다.

### 언제 다시 읽나

줄이 필요한 모든 접근에서 다시 읽는다. 따로 "열기" 신호를 두지 않는다. 창이 대화를 열면 `get_messages_page`가 오고, 그 호출이 읽어 들인다. 봇에게 tell이 오면 `push_*`가 읽어 들인다. 판단은 아래 단일 경로 한 곳에서 한다.

## 바뀌는 호출 경로

`chats()`를 만지는 곳은 모두 `transcript.rs` 안에 있다. 밖에서는 `transcript::` 함수만 부른다. 그래서 **바꿀 곳은 `transcript.rs`의 함수들이고, 호출자는 대부분 그대로다.** 지금 "맵에 없음"이 무엇을 뜻하는지가 문제다. 아래 세 부류는 내린 대화를 만나면 각각 다르게 틀린다.

### A. 줄 전체를 읽음 (내린 대화면 빈 대화로 보임)

`messages()` `transcript.rs:321`은 대화 전체를 복제한다. 맵에 없으면 `[]`를 돌려준다.

| 호출자 | 위치 | 내린 대화에서 지금 코드로 생기는 일 |
| --- | --- | --- |
| `copy_chat` | `transcript.rs:230` | 복제가 대화를 못 가져감 |
| `recap`/`prior_recap_excluding`/`recap_since` | `:782/790/796` (호출: `headless.rs:870,1200,1213,1248,1801`, `daemon.rs:8608,9064`) | 다른 CLI로 넘길 요약이 비어 문맥을 잃음 |
| `said_since` | `transcript.rs` (`headless.rs`) | 압축 판단이 틀림 |
| `choice_by_message` | `:1810` (`daemon.rs:3043,3202,3244,3257,3329,3372,3412`) | 카드 답·되돌리기·미루기가 "카드 없음" |
| `pending_choices`/`close_pending_choices` | `:1851/1889` | 조건 2로 안전 |
| `park_unheard_again` | `daemon.rs:1110` | 같은 안내를 두 번 넣음 |
| `late_answer`, `last_answer_row`, `close_notice` | `daemon.rs:1255,1291,1361` | 늦은 답의 행을 못 찾음 |
| `ask_close` | `daemon.rs:2893` | |
| `reopen_card_of_answer` | `daemon.rs:3272` | |
| `remember_tell` | `daemon.rs:5547` | tell 저장 판단이 틀림 |
| `restore_waiting` | `daemon.rs:5800` | 부팅. 4단계 참고 |
| `dispatch` `List \| Subscribe` | `daemon.rs:6974` | 모든 봇의 전체 줄을 보냄. 트리 안에 `Subscribe`를 보내는 클라이언트는 없다 |
| `messages_agent` (`get_messages`) | `daemon.rs:7743` | 보관함(`ArchivePane.tsx:101-103`)이 팀원 대화를 통째로 읽음 |
| `send_user_line` | `daemon.rs:7808` | |
| `park_agent` | `daemon.rs:8805` | 기다리던 줄 취소를 못 함 |
| `run_on_fallback` | `headless.rs:1753` | |
| `bases_for` | `locate.rs:248` | 파일 위치 추측이 약해짐 |
| `all_messages` | `transcript.rs:1908` (`daemon.rs:5255` 검색, `ask_images.rs:554`) | 검색에서 빠짐. `ask_images`는 이미 디스크도 읽음 |

### B. 페이지·요약·한 줄을 읽음 (맵에 없으면 빈 값)

`messages_page` `:301`, `with_summary` `:360`(→ `summary`/`preview`/`last_ts`/`has_pending_choice`/`pending_card_label`), `last_reply_text` `:422`, `text_of` `:1007`, `pending_card_title` `:1336`, `has_pending_question` `:1347`, `is_pinned_ask` `:1367`, `secret_by_message` `:1734`, `pending_message_id` `:1803`, `pending_approval` `:2092`, `sealed_result` `:2605`, `end_turn_gen`의 gen 비교 `:2189`.

대화를 가로지르는 것: `snoozed_choices` `:1293`, `choice_by_id` `:1819`(`daemon.rs:2263,2525,3671`), `held_choices` `:1836`.

### C. 덧붙임·고침

**C1. `entry(key).or_insert_with(AgentChat::empty)`: 빈 대화를 새로 만들고 저장한다. 데이터 손실.**

| 함수 | 줄 |
| --- | --- |
| `set_peer` | `:496` |
| `push_in_turn` (`push_tool`·`push_subagent`·`push_file`·`push_handoff` 등) | `:1160` |
| `pin_ask_tool` | `:1393` |
| `attach_choice` | `:1459` |
| `attach_secret` | `:1590` |
| `push_secret_event` | `:1660` |
| `commit_row_as` (`push_user*`·`push_system`·`push_notice`·`push_remote_*`·`push_crew_note`·`push_routine`·`push_crew_line`·`push_answer`) | `:2038` |
| `begin_turn` | `:2169` |
| `archive_and_clear` (일부러 비움) | `:2622` |

`persist`는 dirty 표시만 한다. 그 뒤 writer가 `flush_locked`로 저장하는데, 파일 레이아웃을 모르는 대화는 `write_rows`로 **메모리의 줄로 파일 전체를 덮어쓴다.** 내린 대화에 tell 하나가 오면 12 MB 파일이 한 줄짜리가 된다. 1단계 전에는 로드 전의 키(예: 리모트 키가 `ensure_transcript`보다 먼저 쓰일 때)에도 같은 위험이 숨어 있었다.

**C2. `map.get_mut(key) else return`: 조용히 아무것도 안 한다. 상태 손실.**

`remove_row` `:989`, `set_text` `:1014`, `reshow_file` `:1103`, `update_secret_event` `:1688`, `set_secret` `:1715`, `set_choice` `:1744`, `close_choice_by_bot` `:1862`, `expect_echo` `:1945`, `set_kind_text` `:1976`, `set_approval` `:2069`, `drop_pending_approval` `:2102`, `set_queued` `:2128`, `cancel_expect` `:2153`, `end_turn_gen` `:2198`, `retract_assistant_tail` `:2216`, `set_codex_message` `:2270`, `set_pending_assistant` `:2305`, `on_pty_bytes` `:2373`, `copy_chat`의 dst `:241-247`.

예를 들어 `set_choice`(`daemon.rs` 17곳)가 내린 대화에서 그냥 돌아오면 카드 답이 사라진다. `remote.rs:1241,1319`의 `set_text`도 리모트 진행 줄을 잃는다.

**C3. 대화를 가로지르는 고침.** `resolve_choice` `:1764`(`daemon.rs:3081`, `remote.rs:573`)는 모든 대화에서 카드 id를 찾는다. `scrub` `:2636`(`secrets.rs:1311`)는 메모리에 있는 대화만 가린다.

**C4. 티커·봉인.** `flush_dirty_all` `:2458`, `maybe_seal_all` `:2492`, `seal_all_now` `:2502`, `maybe_seal` `:2516`, `seal_now` `:2545`. `Loaded`만 돌면 된다. `Parked`는 턴이 없다.

**C5. 생명주기.** `load_key` `:145`/`load_agent` `:186`(`daemon.rs:6023,8865`, `remote.rs:1027`), `unload_agent` `:196`, `drop_key` `:211`, `archive_and_clear` `:2611`.

## '먼저 읽어 들이기' 단일 경로 (1단계, 구현됨)

`CHATS`·`Slot`·`AgentChat` 생성은 `transcript/store.rs`로 옮겼다. `chats()`와 `AgentChat::of`는 그 모듈 밖에서 보이지 않는다. `AgentChat`은 비공개 필드(`_made_here`)가 있어 밖에서 만들 수 없다. `transcript.rs`의 나머지는 아래 함수로만 대화를 만진다. 그래서 C1의 `or_insert_with(empty)`는 컴파일되지 않는다.

### 어떤 일에 어떤 함수

| 함수 | 쓰는 일 | 없을 때 |
| --- | --- | --- |
| `with_loaded(key, f)` | 새 줄·턴·카드처럼 대화를 **시작할 수 있는** 변경(C1) | 파일을 읽고, 파일도 없으면 빈 대화를 만든다. 내린 대화의 파일을 몇 번 시도해도 못 읽으면 `None`이고 변경을 버린다(아래 "다시 읽기") |
| `with_existing(key, f)` | 이미 있는 줄의 고침(C2) | 파일을 읽는다. 줄이 없으면 `None`이고 아무것도 넣지 않는다. 내린 대화의 파일을 못 읽어도 `None`이다. 둘을 가려야 하는 페이지는 `try_existing`을 쓴다 |
| `with_rows(key, f)` | 줄 읽기(A). `f`는 `&[ChatMessage]` | 파일을 읽되 **메모리에 두지 않는다**. 없으면 빈 줄 |
| `with_resident(key, f)` | 턴 상태, 요약처럼 메모리에 있는 대화만 답하는 것(B) | 읽지 않는다. `None` |
| `find_loaded` / `for_each_loaded` / `loaded_keys` | 대화를 가로지르는 훑기. 티커·봉인·`scrub`·카드 id 찾기 | 메모리에 있는 것만 돈다 |
| `load` / `unload` / `drop_key` / `clear_held` / `ensure_loaded` | 생명주기(C5) | 아래 |

턴 상태 함수(`end_turn_gen`, `cancel_expect`, `on_pty_bytes`, `set_pending_assistant` 등)가 `with_resident`를 쓰는 이유는 **메모리에 없는 대화에는 턴이 없기 때문이다.** 읽어 들여서 할 일이 없고, 읽어 들이면 쉬는 대화를 깨우기만 한다. `expect_echo`는 지금 `with_resident`지만, 에코를 기다리게 만드는 변경이라 2단계에서 `with_loaded`로 옮긴다(내린 대화에 걸면 올라온 뒤 건다). `with_rows`가 읽은 파일은 버리므로 큰 파일을 훑는 읽기(`text_of`, `last_reply_text`, 검색)가 메모리를 늘리지 않는다.

### `reach`가 도는 순서

`with_loaded`·`with_existing`·`ensure_loaded`는 `reach`를 부른다.

1. `chats` 잠금. 있으면 `f`를 부르고 끝낸다.
2. 아니면 잠금을 놓고 `disk()`를 잡는다. 순서는 언제나 DISK → chats다(`load`·`drop_key`·`clear_held`와 같다).
3. `chats`를 다시 잡아 확인한다. 그 사이 누가 읽어 들였으면 그것을 쓴다.
4. DISK만 쥐고 `read_held`로 읽는다. `read_held`는 `settle`을 거친다. `settle`은 `recover_tail`로 지난번에 끊긴 꼬리 저장을 먼저 끝내고(`.redo`, 아래), 그다음에 파일을 읽는다. 파싱도 DISK 아래서 한다. 같은 키를 두 번 읽지 않게 하려고 대화를 넣을 때까지 DISK를 쥔다. 끝내지 못한 저장의 줄로 올라온 대화는 맵에 넣은 뒤에야 dirty에 올린다(`put_in`). 넣지 않은 대화가 dirty에 남는 일은 없다.
5. 파일이 없으면 `with_loaded`는 빈 대화를 넣고, `with_existing`은 `None`이다.
6. DISK를 놓은 뒤 `f`를 부른다.

`with_rows`는 다르다. `settle`까지만 DISK 아래서 한다. `settle`이 연 파일을 고정(`Pin`)한 뒤 DISK를 놓고, **그다음에** 한 줄씩 읽어 파싱해서 `f`를 부른다. DISK를 쥔 채 파싱하면 writer가 12 MB 파싱(~22ms) 내내 기다리고, `f`가 `for_each_stored_line`·`flush`를 부르면 교착한다. 자세한 것은 "줄 단위로 읽기".

### DISK 가드와 재진입 assert

- `disk()`는 `DiskGuard`를 돌려준다. `settle`과 `flush_locked`는 `&DiskGuard`를 받아 DISK를 쥐었다는 증거로 삼는다. `std::sync::Mutex`는 재진입이 안 되므로, 디버그 빌드에서 같은 스레드가 DISK를 두 번 잡으면 `disk()`가 assert로 죽는다(thread-local `DISK_HELD`).
- 스토어의 클로저(`f`)는 스토어를 다시 부르지 못한다. `Inside`가 thread-local 깊이를 세어 디버그에서 assert한다. 둘 다 교착 대신 테스트에서 바로 죽게 하려는 것이다. 릴리스에서는 비용이 없다.

### 생명주기

- `load(key, path)`: 메모리에 아직 안 쓴 것을 `flush_locked`로 쓴 뒤 `read_held`로 다시 읽는다. 파일을 못 읽으면 맵에 있던 대화(`Loaded`든 `Parked`든)를 그대로 둔다.
- `unload(key)`: `Loaded`일 때만 지우고 `write_rows`한다. 메모리에 없는 키는 파일이 곧 대화이므로 아무것도 쓰지 않는다. 2단계에서 `Parked`도 쓰지 않고 지우기만 한다(빈 파일을 쓰는 데이터 손실을 막는다).
- `drop_key`: DISK를 쥔 채 슬롯, dirty, `.redo`, 파일을 지운다.
- 파일이 있는데 읽지 못하면(권한, 열린 파일 수 초과) 파일 없음으로 치지 않는다. `read_held`는 오류를 돌려주고, 무엇을 할지는 맵을 보고 정한다. 맵에 슬롯이 **없는** 대화만 `Disk.unread`를 켠 빈 대화로 들어가고, 이번 실행에서 저장하지 않는다(`flush_locked`, `unload` 모두). 다른 사본이 없으니 몇 줄짜리 메모리 대화가 파일을 덮는 것보다 이번 실행의 새 줄을 잃는 편이 낫다. 슬롯이 있으면(내린 대화, `load`의 올라 있는 대화) 그대로 둔다(아래 "다시 읽기").
- `resolve_choice`는 묻는 봇의 대화를 먼저 `ensure_loaded`한다. 카드를 찾는 쪽(`choice_by_message`, `close_pending_choices`)이 파일에서 찾은 카드에 답이 닿게 하려는 것이다. 4단계부터 맵에 없던 쉬는 대화는 `card_ids`를 든 채 내려 들어오고, `keys_with_card`가 찾아 바꿀 때 읽어 들인다.
- `clear_held(&DiskGuard, key)`: `archive_and_clear`가 파일을 비우는 같은 구간에서 빈 `Loaded`를 넣는다. 빈 대화를 만드는 두 번째이자 마지막 길이다.
- `ensure_loaded(key)`: 슬롯이 없고 파일이 있으면 부팅과 같은 길로 넣는다(4단계부터, 쉬면 내린 채, 기다리는 것이 있으면 읽어 들임). 슬롯이 이미 있으면(2단계의 `Parked` 포함) 건드리지 않는다. `touched`도 갱신하지 않는다. `remote::ensure_transcript`는 `LOADED` 집합을 없애고 이 함수만 부른다. 1단계에서 끝났다.

### 파일 읽기는 DISK 없이 못 한다

"`write_rows`가 tmp + rename이라 DISK 없이 읽어도 반쪽을 보지 않는다"는 이제 틀리다. 꼬리 저장(`write_tail`)은 파일을 **제자리에서** 자르고 쓴다. 그래서 채팅 파일을 읽는 길은 모두 DISK 아래서 `settle`을 거친다. `settle`은 끊긴 꼬리 저장을 끝내고 파일을 **열어서** 돌려준다. 다시 읽기(`read_held`)는 DISK를 쥔 채 끝까지 읽는다. 들여다보기(`with_rows`·`for_each_message`)와 `for_each_stored_line`(저장 카드, `ask_images`가 쓴다)은 그 경로를 고정하고 DISK를 놓은 뒤 열린 파일을 읽는다. 고정된 경로는 어떤 저장도 제자리에서 쓰지 않는다("줄 단위로 읽기"). 그래서 읽기가 보는 것은 저장 하나가 남긴 파일 그대로이고, 끊긴 꼬리 저장은 끝나 있다. 아직 메모리에만 있는 줄과, 읽는 사이 그 경로에 새 파일이 들어왔는지는 보장하지 않는다.

### 내리기: 2단계 `park(key, idle)`

`Parked`는 dirty가 아니고 `.redo`도 없어야 한다. `park_idle`은 먼저 chats만 쥐고 후보(올라 있고, `touched`가 `idle`보다 오래됐고, `pending_idx`·`hold`·`expecting`이 없는 대화)를 모은다. 그다음 키마다 잠금 없이 `may_park`(데몬 조건)을 묻고 `park`를 부른다. `may_park`은 DISK 밖에서, chats 밖에서 불린다. `park(key, idle)`은:

1. `disk()`를 잡는다. 끝날 때까지 쥔다. 슬롯을 넣고 빼고 바꾸는 것은 모두 DISK를 쥔 쪽이라, 그동안 슬롯은 그대로다.
2. chats를 쥐고 사전 확인: `Loaded`인지(`Parked`면 `Ok`, 없으면 `Absent`), 조건 1·3·2 순서(2는 줄 전체를 훑으니 마지막). `low != MAX`인데 dirty에 없으면(`scrub`이 `persist` 없이 고친 경우) `persist`를 부른다.
3. chats를 놓고 `flush_locked`(`flush()`는 DISK를 또 잡으니 쓰지 않는다). 아직 DISK 아래서 `stamp_of(path)`와 `.redo` 유무를 잰다.
4. chats를 잡고 **다시 확인한다.** 하나라도 어긋나면 내리지 않는다.
   - 슬롯이 아직 `Loaded`이고 조건 1·2·3이 아직 맞다(그 사이 push나 턴이 왔을 수 있다).
   - 키가 dirty에 없다(chats → dirty 순서, `persist`와 같다). 있으면 `Unsaved`.
   - `low == MAX`. 저장이 실패하면 `low = 0`이 된다. 아니면 `Unsaved`.
   - `disk.known`이고 `disk.starts.len() == messages.len()`. 아니면 `Unsettled`. 저장이 실패했거나, 직렬화에 실패해 줄이 빠진 경우다.
   - `stamp.len == disk.end`. 아니면 `Unsettled`. 밖에서 파일을 고쳤거나, 끝나지 않은 redo를 `read_stored`가 끝낸 경우다.
   - `.redo`가 없다. 있으면 `Unsettled`.
5. `Parked`를 만들어 슬롯을 바꾼다(요약 두 언어, `card_ids`, 줄 수, `turn_gen`, `sealed_result`, `stamp`). chats를 놓고, DISK를 놓고, 줄 `Vec`을 해제한다. 12 MB 대화의 drop은 ~1~2ms다.

실패한 저장 뒤에는 redo와 잘린 파일이 **유일한 충돌 복구본**이다. 내리기는 거절하고 redo를 건드리지 않는다(적용·삭제·고쳐 쓰기 모두 안 한다). writer의 다음 Whole 저장이 redo를 지운 뒤 다음 `park_idle` 바퀴에서 내린다. 성공한 저장 뒤에 남은 redo는 낡은 것(지우기 실패)일 수도, 로드 때 복구가 실패한 것일 수도 있고 둘을 구분할 수 없어 마찬가지로 둔다. 레이아웃이 안 맞을 때 메모리로 다시 쓰는 수리도 하지 않는다. redo나 복구된 파일에 있는 줄을 지울 수 있기 때문이다.

`Busy`는 `Absent`·`Turn`·`Waiting`·`Recent`·`Unsaved`·`Unsettled`다. 이미 `Parked`면 `Ok`다. `may_park`이 거절한 키는 `park_idle`이 `park`를 부르지 않고 넘긴다(따로 `Busy`를 두지 않는다). 저장이 실패하면 `Unsaved`, 남은 `.redo`나 어긋난 레이아웃은 `Unsettled`다. `unload`(그룹 보관)는 키를 아예 지우고, `drop_key`는 둘 다 지운다. `archive_and_clear`는 `Parked`여도 파일이 최신이므로 복사하고 빈 `Loaded`로 바꾼다. `load_agent`(테스트 전용)가 `Parked`를 만나면 아래 다시 읽기 경로를 타서 `turn_gen`을 잇는다.

### 다시 읽기: `reach`의 `Parked` 분기

1. DISK를 잡고 슬롯이 아직 `Parked`인지 확인한다.
2. `recover_tail(path)`. 이제 줄을 되돌려 썼으면 `true`를 돌려준다.
3. `read_rows`와 `stamp_of`. 파싱은 DISK 아래서 한다(밖에서 하면 `drop_key`와 경합해 DISK를 한 번 더 잡고 재확인해야 한다).
4. `reuse = !recovered && now == parked.stamp && rows.len() == parked.rows`.
5. `Loaded`로 넣는다. `reuse`면 `Rows::at(rows, parked.rev)`(`low = MAX`)와 현재 언어 요약을 쓰고, 아니면 `Rows::new`와 요약 없음. `turn_gen`과 `sealed_result`는 **언제나** 잇는다(늦은 턴 스레드가 gen을 비교한다). `disk`는 새 레이아웃, `touched = now`.
6. DISK를 놓은 **뒤에** `f`를 부른다.

**파일을 못 읽을 때**(`NotFound` 말고 권한, 열린 파일 수 초과 등): 슬롯은 `Parked`로 둔다. 읽지 못한 빈 대화를 그 위에 넣으면 `unread`라 이번 실행의 줄이 하나도 저장되지 않고, 파일만 남은 줄과 메모리의 새 줄이 갈라진다. `reach`는 `Unreadable`을 돌려주고 `stamp`를 지운다(실패한 읽기가 어디까지 갔는지 모르니 다음 다시 읽기는 새 rev).

- `with_existing`은 `None`이다. 고침은 일어나지 않는다.
- `with_loaded`는 50ms, 100ms를 쉬며 세 번까지 읽는다(열린 파일 수 초과는 금방 풀린다). 그래도 못 읽으면 그 변경 하나를 버리고 크게 로그를 남긴 뒤 `None`이다. 호출자는 반환형마다 정한다. 줄을 넣는 함수(`commit_row_as`, `push_in_turn`, `push_secret_event`)는 만든 줄을 돌려주되 창에 보내지 않는다. 어디에도 없는 줄을 창이 보이면 안 된다. `attach_choice`·`attach_secret`는 카드 없는 줄을 돌려주고, 데몬은 그것을 "카드를 열지 못함" 오류로 받는다(묻는 봇이 영영 기다리지 않는다). `begin_turn`은 0을 돌려준다. 시작한 턴의 gen은 1부터라 0으로 끝내도 다른 턴을 닫지 않는다. `set_peer`·`copy_chat`·`pin_ask_tool`·`expect_echo`는 아무것도 하지 않는다.
- `messages_page`는 `Err`다(`try_existing`). 데몬은 `Event::Error`로 답하고, 창의 폴링은 오류를 삼키고 보이던 줄을 그대로 둔다. 빈 페이지(`total` 0, `rev` "")를 주면 창이 잠깐 빈 대화를 보인다.
- `load`도 같다. 슬롯을 그대로 두고 `stamp`를 지운다.
- 줄 없이 읽기(`with_rows`)는 전처럼 빈 줄을 본다. 읽기일 뿐 아무것도 잃지 않는다.

### 줄 없이 읽기

- `Parked`를 읽는 `with_rows`·`for_each_message`·`keys_with_card` 조회는 chats를 놓고 DISK를 잡아 슬롯을 다시 확인한 뒤(그 사이 올라왔으면 메모리에서 답한다) `settle`로 파일을 열어 고정하고, DISK를 놓은 뒤 한 줄씩 읽어 파싱한다. 읽다가 파일 끝까지 못 읽으면(I/O 오류) `with_rows`는 예전처럼 빈 줄을 보고 `Parked.stamp`를 지운다. `settle`이 `recovered`를 알리면 읽기는 `Parked.stamp`를 `None`으로 만들어 다음 다시 읽기가 새 rev를 받게 한다.
- **메모리에 없는 키**(보관한 그룹의 봇, 첫 사용 전 리모트 키, 4단계의 게으른 부팅)에도 `.redo`가 진짜일 수 있다. 지난 데몬이 저장 중에 죽은 경우다. 읽기가 DISK 아래서 먼저 끝내야 나중의 로드와 어긋나지 않는다. 그래서 `read_rows`나 `fs::read`를 `settle` 없이 쓰는 곳은 `transcript`에 없어야 한다.
- 짧은 길: `set_peer(None)`, `close_choice_by_bot`, `drop_pending_approval`은 `store::is_parked`를 먼저 보고 바로 돌아온다. 카드도 턴도 없다(`drop_pending_approval`은 사용자 중지와 그룹 보관이 부르니, 막지 않으면 내린 대화가 그때마다 올라온다). `end_turn_gen`, `seal_now`/`maybe_seal`, `pending_card_title`, `has_pending_question`, `is_pinned_ask`는 `with_resident`라 `Parked`를 보지 않고 바로 돌아온다.
- `with_slot`은 `Parked`를 받을 수 있는 `with_summary`, `sealed_result`용이다. `end_turn_gen`은 `with_resident` 그대로다. 내린 대화에는 진행 중인 턴이 없어서 gen을 비교할 일이 없다.

### 대화를 가로지르는 카드

- `choice_by_id`는 `with_rows`로, `resolve_choice`는 **두 단계**로 간다. 먼저 키를 모은다(`Loaded`의 줄 + `Parked`의 `card_ids`). 그다음 키마다 `with_existing`을 부른다. 한 잠금 아래서 읽기를 하지 않아 `Parked`가 찾던 도중 올라와도 안전하다.
- 카드 id는 유일하지 않다(`copy_chat`). `m.from == key` 우선과 `m.from != agent && key != agent` 필터를 그대로 둔다.
- `snoozed_choices`, `held_choices`: 조건 2 때문에 `Loaded`만 보면 된다.
- `scrub`: 1회용 시크릿은 턴 중인 `Loaded`에만 있고, 디스크에는 이미 가려서 썼다. `Parked`는 볼 필요가 없다. 주석으로 남긴다.

### 대량 읽기

- `all_messages`(검색)와 `storage::report`는 `for_each_message(|key, &ChatMessage|)`로 바꿨다. 키 목록을 먼저 떠 두고 대화마다 잠금을 따로 잡는다. `Loaded`는 chats 아래서 줄을 넘기고, `Parked`는 DISK 아래서 `settle`로 연 파일을 DISK를 놓은 뒤 한 줄씩 읽어 넘긴다. 파일 크기만 한 버퍼는 없다. 한 대화를 넘기는 동안 다른 대화의 쓰기는 기다리지 않는다. 검색은 콜백 안에서 `search::NewestHits`에 줄을 넘긴다. `search`와 같은 판정(목록에 있는 봇의 대화, `message_matches`, 질의는 한 번만 소문자로)으로 거르고, 종류(말·도구 카드)마다 가장 새 100개만 힙에 남긴다. 같은 시각이면 먼저 온 줄을 남겨 `search`의 안정 정렬과 같은 것을 고른다. 남은 줄은 온 순서대로 `search`에 넘겨 결과와 순서가 전과 같다(`search_corpus`가 모든 줄을 한 슬라이스로 모으면 힙이 잠깐 되살아나고, 맞는 줄을 모두 복사해도 넓은 질의에서는 수십 MB다).
- 저장 카드(`storage.rs`)는 `unread`에 `Queued` 전달 상태의 카드를 센다. 내린 대화에도 그런 카드가 있을 수 있어서 `for_each_message`를 쓴다. 직렬화한 줄에 `uploads/`가 있는 줄만 모은다(`Names::find`가 찾는 접두와 같다). 홈 아래 레코드를 훑을 때 채팅 파일은 `for_each_stored_line`으로 한 줄씩 본다. 이름은 한 줄의 JSON 문자열 안에 있으니 줄마다 찾아도 결과가 같다.
- `ask_images`의 `open_paths`는 `Loaded`의 줄만 메모리에서 본다(`for_each_loaded_message`). `Parked`는 `Pending` 카드가 없으니 파일을 읽지 않는다. 카드를 넣으려면 먼저 올라온다. 디스크 훑기는 파일 이름에서 키를 먼저 구해 맵에 있는(`Loaded`·`Parked`, `held_keys`) 키는 읽지 않는다. **디스크 훑기는 메모리에 없는 키(보관한 그룹)를 위해 남긴다.** 디스크 훑기도 `for_each_stored_line`으로 한 줄씩 읽고, `/asks/`가 있는 줄만 `row_of`로 파싱한다(전에는 파일 전체를 읽고 lossy UTF-8 사본을 하나 더 만들었다).
- `List|Subscribe`와 `Messages`는 `messages()`를 그대로 쓴다. 1단계 뒤에는 내린 파일을 올리지 않고 읽는다. 5a-2 뒤에는 올라 있는 대화만 복사하고, 내린 대화는 파일에서 읽은 줄을 그대로 돌려준다(읽은 `Vec`을 한 번 더 복사하지 않는다).

## 줄 단위로 읽기 (5b, stream-read)

`settle`은 파일을 `read_to_end`로 크기만 한 버퍼 하나에 읽었다. 12 MB 파일이면 Malloc Large 12 MB이고, 그 위에서 파싱한 줄 `Vec`까지 함께 살아 있었다. 다시 읽기, 검색, 저장 카드, `ask_images` 훑기 때마다 그랬다. xzone은 풀린 큰 블록을 `Malloc Large (empty)`로 쥐고 있는다. 3단계 측정에서 검색 한 번 뒤 늘어난 12 MB도 이 버퍼로 봤다. 아래 측정을 보면 읽는 비용은 이 변경으로 사라졌다. 맞는 줄이 많은 검색은 그와 따로 메모리를 쓴다.

### 줄 하나, 줄 나누기 하나

- `row_of(line)`: 한 줄을 줄 하나로. `from_utf8` → `trim` → 빈 줄은 없음 → `serde_json::from_str`. 반쪽 줄, JSON이 아닌 줄, UTF-8이 아닌 줄은 건너뛴다. 전의 `rows_in` 본문 그대로다.
- `RowStream<R: BufRead>`: 줄 버퍼 하나를 `read_until(b'\n')`로 다시 쓰며 `(줄 시작 바이트, ChatMessage)`를 낸다. 끝나면 `end`(파일 길이)와 `clean_end`(개행으로 끝나는지)를 안다. 1 MiB보다 긴 줄을 읽은 뒤에는 버퍼를 64 KiB로 줄인다. 파일은 64 KiB `BufReader`로 읽는다.
- 메모리의 바이트(`parse_rows`, 끝내지 못한 저장의 `Pending` 바이트)도 같은 `RowStream`으로 읽는다. 그래서 줄 나누기와 줄 판단이 어디서나 하나다. 다시 읽기의 줄 수, 들여다보기의 줄 수, 4단계 훑기의 줄 수가 같다(`Parked.rows`와 다시 읽은 줄 수를 비교하는 rev 재사용이 이것에 기댄다).
- 읽기 오류는 기억했다가 `finish`가 돌려준다. 다시 읽기는 오류로 끝난다. 끝까지 못 읽은 파일을 온전한 대화로 받으면 다음 꼬리 저장이 그 자리에서 파일을 잘라 버린다.

### 읽는 쪽

- `settle`은 `Body::File { file, redo_left }` 또는 `Body::Unsaved(bytes)`를 돌려준다. `Unsaved`는 끝내지 못한 저장(`Recovery::Pending`)뿐이다. 끝내지도 넘기지도 못한 저장(`Recovery::Failed`)은 읽기 오류다.
- 다시 읽기(`read_held`)는 DISK를 쥔 채 끝까지 읽는다. 줄 `Vec`과 `starts`는 `Parked.rows`만큼 미리 잡는다.
- 들여다보기(`look` → `Stored`)와 `for_each_stored_line`: DISK 아래서 `settle`하고, 경로를 `READING`에 올린 뒤(`Pin`, 경로별 참조 수) DISK를 놓고 열린 fd를 읽는다. `Pin`은 drop할 때 내려온다. 읽다가 오류가 나도, `f`가 panic해도 풀린다. `Stored`의 필드는 파일, 고정, DISK 순으로 놓인다.
- `settle` 뒤에도 `.redo`가 남아 있으면(지우기 실패) 그 읽기는 고정하지 않고 DISK를 끝까지 쥔다. 다음 읽기의 `recover_tail`이 같은 저장을 제자리에서 다시 끝낼 것이기 때문이다. 드문 경우라 DISK를 쥐는 비용을 받아들인다. 그래서 `for_each_message`·`for_each_stored_line`의 `f`는 DISK 아래서 돌 수 있고, 그 안에서 `flush`·`for_each_stored_line`·들여다보기를 부르면 안 된다(두 함수의 문서 주석). 이 경우의 로그는 검색마다 남지 않게 파일마다 1분에 한 번만 남긴다.
- `with_rows`는 다 읽은 뒤 DISK·고정을 놓고 `f`를 부른다. `for_each_message`는 줄마다 `f`를 부른다(`.redo`가 남은 경우만 DISK 아래).
- `read_stored`는 `for_each_stored_line(path, FnMut(&[u8]))`이 됐다. 줄은 개행을 붙인 채 넘긴다.

### 쓰는 쪽: 고정된 경로는 제자리에서 쓰지 않는다

채팅 파일을 제자리에서 바꾸는 곳은 DISK 아래의 세 곳뿐이다. 고정된 경로에서는 모두 새 파일로 간다.

- `flush_locked`: 꼬리 저장이 될 것을 전체 저장(`write_rows`, tmp + rename)으로 바꾼다. 읽는 fd는 옛 inode를 그대로 끝까지 본다. 레이아웃은 전체 저장의 것(`from = 0`)이라 `Disk`의 starts·end·`clean_end`·`masked`가 맞다. inode가 바뀌니 다음 꼬리 저장의 `.redo` 헤더도 새 inode를 적고, `park`의 `stamp`도 새 파일을 잰다.
- `archive_and_clear`: 언제나 파일을 지우고 새로 만든다. 전처럼 `fs::write(src, "")`로 제자리에서 비우지 않는다.
- `recover_tail`: 고정된 경로에는 꼬리 저장이 없으니 `.redo`도 생기지 않는다. 그래도 있으면 `debug_assert`하고, 제자리에 쓰지 않고 `Pending`(파일 앞부분 + redo 본문)으로 넘긴다. `.redo`는 전체 저장이 지울 때까지 남는다(#668 규칙).
- `recover_tail`은 파일을 통째로 읽지 않는다. 길이와 inode는 metadata로 본다. inode가 없을 때만 `file[at..]`을 redo 본문 길이 + 1만큼 읽는다. 파일 앞부분은 `Pending`일 때만 읽는다.
- 비용: 읽는 동안 온 저장은 꼬리 대신 전체 저장을 한 번 치른다. 내린 대화의 줄은 다시 읽은 뒤에야 바뀌므로 드물다.

### 측정

3단계(#671)와 같은 방법으로 쟀다. 실제 홈에서 `agents.json`·`groups.json`·`transcripts/`만 임시 홈에 복사했다(봇 62개, 파일 877개 172 MB, 191k 줄). 봇 `cmd`는 `/usr/bin/true`, `CREW_PARK_IDLE_SECS=1`, release 빌드, xzone 켜짐. main(f79de6e6)과 이 변경을 번갈아 두 번씩 돌렸다. 값은 footprint(MB)이고, 괄호 안은 `vmmap` MALLOC allocated(MB)다.

| 시점 | main | 5b |
| --- | --- | --- |
| 부팅 직후 (정점) | 466, 467 (465.8, 정점 466) | 432, 433 (455.2, 정점 432) |
| 한 바퀴 뒤 61개 내림 | 110, 126 (34.7) | 124, 87 (34.7) |
| 그 상태에서 "작업" 검색 한 번 | 68, 147 (34.7) | 151, 119 (34.7) |
| 큰 대화 7개 페이지를 연 뒤 | 164, 192 (158.4) | 172, 168 (146.9, 148.4) |
| 다음 바퀴가 6개를 다시 내린 뒤 | 121, 230 (34.7) | 214, 168 (34.7) |

- 부팅: footprint와 정점이 34 MB 낮다. 부팅은 아직 모든 대화를 읽고(4단계 전), 읽을 때마다 생기던 파일 크기 버퍼(가장 큰 것 12 MB)가 없어졌다. `Malloc Large` dirty는 178 → 162 MB, `Malloc Large (empty)`는 42 → 24 MB다.
- 큰 대화 7개를 연 뒤 allocated가 10~11 MB 적다. 다시 읽을 때 줄 `Vec`과 `starts`를 `Parked.rows`만큼 미리 잡으니 두 배씩 늘리다 남는 자리가 없다.
- 한 바퀴 뒤, 검색 뒤, 다시 내린 뒤의 footprint는 같은 바이너리끼리도 최대 110 MB 흔들린다. 재는 동안 시스템이 메모리에 쫓겨 페이지를 압축했다(`vmmap` SWAPPED 최대 130 MB). 이 세 줄의 allocated는 두 바이너리 모두 34.7 MB다. footprint 차이는 이 변경 때문이 아니다.
- 검색의 읽는 비용은 맞는 줄이 없는 검색으로 따로 쟀다(모든 파일을 끝까지 읽는다). 한 바퀴 뒤와 비교해 main은 +3, +14 MB였다(`Malloc Large (empty)` +0, +14 MB). 5b는 0, +1 MB였다(`Malloc Large (empty)` 그대로).
- "작업"은 191k 줄 중 10,251줄(JSON 22 MB)에 맞는다. 이 측정 때 `search_corpus`는 맞은 줄을 모두 복제해 둔 뒤에야 종류별 100개로 잘랐다. 그래서 두 검색을 합친 증가는 main +23, +27 MB, 5b +23, +31 MB로 같다. 이 몫은 5b가 줄이는 것이 아니다. 이제는 읽으면서 종류별로 가장 새 100개만 남긴다(`NewestHits`, 위 "대량 읽기"). 결과가 전과 같은지는 `the_newest_hits_are_what_every_hit_gives`(search.rs)와 `a_search_keeping_the_newest_hits_finds_what_keeping_every_hit_did`(daemon.rs)가 종류마다 100개가 넘는 적중으로 본다.

## 게으른 부팅 (4단계, lazy-boot)

부팅(`restore_transcripts`)은 설정된 봇마다 `load_agent`로 대화를 통째로 읽어 들였다. 그래서 부팅 정점은 모든 대화가 메모리에 오른 크기였고(5b 측정에서 footprint 432 MB), 쉬는 대화는 1분 뒤 첫 정리 바퀴에야 내려갔다. 계획에는 두 안이 있었다. (a)는 봇마다 읽어 들이고 `restore_waiting` 뒤 쉬면 바로 `park`한다. 정점은 가장 큰 대화 하나로 줄지만 모든 파일을 파싱해 줄 `Vec`을 만들었다 버린다. (b)는 파일을 한 번 한 줄씩 훑어 `Parked`를 바로 만든다. 줄 `Vec<ChatMessage>`는 만들지 않는다. (b)를 넣었다. 이제 `restore_transcripts`는 봇마다 `transcript::restore_agent` → `store::restore(key, path)`를 부른다.

### 훑기: `scan`

- DISK 아래서 `settle`로 파일을 연다(끊긴 꼬리 저장은 먼저 끝난다). `RowStream`과 `row_of`로 한 줄씩 읽는다. 다시 읽기와 같은 줄 세기라 `Parked.rows`는 나중에 다시 읽은 줄 수와 같다. 그래서 `read_in`의 rev 재사용이 맞고, 창의 첫 페이지는 부팅 rev를 받으며 그 뒤 폴링은 `unchanged`다.
- 줄마다 `SummaryFold`에 넘긴다(`last_ts`, 기다리는 카드와 그 제목, 미룬 카드의 `until`). `summarize`도 같은 `SummaryFold`와 `preview_from_end`를 쓴다. 그래서 훑기의 요약은 메모리 대화의 요약과 규칙이 하나다. 미리보기는 끝에서부터 찾으므로 훑기는 줄마다 `ts`와 시작 바이트만 남긴다. 다 읽은 뒤 후보 줄과 그 앞 줄만 `read_exact_at`으로 다시 읽는다(`row_again`). 줄 시작부터 4 KB씩 읽다가 첫 줄바꿈에서 멈추므로, 뒤에 붙은 줄 아닌 줄이나 파일 끝까지는 읽지 않는다. 요약은 두 언어로 만든다.
- 그 밖에 `card_ids`(정렬, 중복 없음), `waits`(`waits_on_user_row`에 맞는 줄이 있는지), `stamp`(연 fd의 fstat, `settle`이 재는 것과 같다)를 모은다. `rev`는 `Rows::fresh_rev()`이고 두 요약의 `rev`도 같다. `turn_gen` 0, `sealed_result` 없음은 로드가 주던 값과 같다.

### 파일 상태마다

| 파일 | 부팅 결과(`Restored`) |
| --- | --- |
| 맵에 이미 슬롯이 있음 | 슬롯을 그대로 두고 그 종류를 돌려준다(`Loaded`/`Parked`). 아무것도 쓰거나 읽지 않는다. 메모리는 파일보다 늦지 않다. 다시 읽어 덮으면 그사이 온 쓰기를 잃고, 올라 있는 대화의 턴 상태와 `turn_gen`이 처음으로 돌아간다 |
| 파일 없음 | 빈 `Loaded`(`Empty`). 전과 같다 |
| 열기·읽기 오류, 끝내지도 넘기지도 못한 저장(`Recovery::Failed`) | `unread`로 표시한 빈 대화(`Unread`). 이번 실행에서 저장하지 않고 `.redo`는 그대로 둔다 |
| `.redo`를 끝냄(`Done`), 다른 파일의 낡은 `.redo`를 버림 | 끝낸 파일을 훑는다. rev는 언제나 새것이다 |
| 끝내지 못한 저장(`Pending`) | 그 저장의 줄로 읽어 들이고 dirty다. 레이아웃이 없으니 통째로 쓴다(`Unsettled`) |
| `settle` 뒤에도 `.redo`가 남음(지우기 실패) | 읽어 들인다(`Restored::Unsettled`). 정리는 `Busy::Unsettled`로 거절한다 |
| 기다리는 줄이 있음 | 같은 fd를 처음으로 되감아 DISK 아래서 한 번 더 읽어 들인다(`Loaded`). 두 번 읽는 것은 기다리는 대화 몇 개뿐이다 |
| 그 밖 | `Slot::Parked(Parked::scanned(scan))`(`Parked`) |

**불변식: 내린 대화에는 기다리는 것이 없다.** 정리(`park`)가 지키던 것을 부팅도 지킨다. 그래서 올라 있는 대화만 보는 조회(`restore_waiting`, `release_held_answers`/`held_choices`, `rearm_snoozes`/`snoozed_choices`, `pending_choices`)가 부팅 직후에도 맞다.

잠금은 DISK → chats → dirty다. 데몬 잠금은 쥐지 않는다. 훑기는 DISK를 쥔 채 파일 끝까지 읽는다. 부팅은 한 스레드라 기다리는 쪽이 없다.

### 부팅 순서와 호출자

- `restore_transcripts`: 봇마다 `restore_agent`를 부르고 `[crew] boot: N parked, M loaded (waiting), S loaded (save cut short), U unread in T ms`를 남긴 뒤 `restore_waiting`을 부른다. `.redo`나 끝내지 못한 저장 때문에 읽어 들인 대화(`Unsettled`)는 기다리는 대화와 따로 센다.
- `restore_waiting`은 대화를 복제하지 않는다. `transcript::queued_rows(id)`가 올라 있는 대화를 한 번 거꾸로 훑어 `(queued 줄, 그 아래 봇이 사용자에게 답했는지)`만 준다. 내린 대화는 빈 목록이고, 테스트 빌드만 파일을 읽어 queued 줄이 없는지 확인한다(`#[cfg(test)]`). 디버그 빌드마다 내린 대화를 통째로 읽지 않게 하려고서다. `settle_waiting_rows`도 같은 함수를 쓴다. 다시 보내는 줄과 고르는 기준은 전과 같다.
- `pending_choices`·`close_pending_choices`는 내린 대화면 바로 빈 목록이다. 부팅의 `manage::close_leftover_cards`가 봇마다 부르므로, 막지 않으면 내린 대화를 모두 통째로 읽는다(`messages`).
- `restore_archived_group`(보관한 그룹 복원)도 `restore_agent`를 쓴다. 쉬는 봇은 내린 채 돌아온다.
- `store::load`/`load_agent`(쓰고 다시 읽기)는 이제 부르는 곳이 테스트뿐이라 `#[cfg(test)]`다.
- `ensure_loaded`(리모트 링크가 붙을 때 멤버마다 부름)도 맵에 없는 키를 같은 길(`bring_in`, `Need::Present`)로 넣는다. 쉬는 멤버의 대화는 내린 채 들어온다. 파일이 없거나 못 읽으면 전처럼 맵에 넣지 않는다. `resolve_choice`가 묻는 봇의 대화를 `ensure_loaded`하면 `card_ids`로 찾고, 바꿀 때 읽어 들인다.

### 부팅 직후 맞는지 본 곳

| 쓰는 곳 | 부팅이 내린 대화에서 |
| --- | --- |
| 봇 목록 미리보기·asking·ask_title(`list_agents`, 리모트 `agent_infos`), 안 읽음 점(`last_ts`) | 훑기의 두 언어 요약 |
| `has_pending_choice`·`pending_card_label`(알림, 리모트 presence, 데몬의 질문 확인) | 요약. 기다리는 카드가 없다 |
| `pending_card_title`·`has_pending_question`·`is_pinned_ask`·`pending_message_id`·`last_reply_text` | `with_resident`는 없음(맞다), 마지막 답은 파일에서 |
| 검색, 저장 카드, `storage::report` | `for_each_message`가 파일을 한 줄씩 |
| `choice_by_id`·`resolve_choice`·`keys_with_card`, `remote::start`의 저장된 job 카드 | `card_ids` |
| `restore_waiting`, 끊긴 턴 이어 보내기, `restart_watch_wake` | `queued_rows`는 빈 목록, 줄을 넣는 쪽은 읽어 들인다 |
| `release_held_answers`·`rearm_snoozes`·`close_leftover_cards` | 올라 있는 대화만 본다. 기다리는 대화는 올라 있다 |
| `pump_inbox_inner`, `release_boot_tells` | 줄을 넣는 쪽은 읽어 들인다 |
| `messages_page`(창·휴대폰) | 다시 읽기가 부팅 rev를 잇는다 |
| `ask_images` | 올라 있는 대화의 줄만 메모리에서, 디스크 훑기는 맵에 있는 키를 건너뛴다 |
| `scrub`, 저장·봉인 티커, `end_turn_gen`, `sealed_result` | 올라 있는 대화만. `turn_gen` 0과 `sealed_result` 없음은 로드와 같다 |
| `park_agent`/`unload`, `copy_chat`·`recap`·`last_rows`·`find_last` | `Parked`를 이미 다룬다(`with_rows`, 5a-2 뒤에는 `find_last` 말고 `with_rows_at`) |

### 측정

3단계·5b와 같은 방법으로 쟀다. 실제 홈에서 `agents.json`·`groups.json`·`transcripts/`만 임시 홈에 복사했다(봇 62개, 파일 877개 173 MB). 봇 `cmd`는 `/usr/bin/true`이고 작업 폴더는 임시 홈 안, 루틴은 비우고, 그룹 worktree와 알림은 껐다. `CREW_PARK_IDLE_SECS=1`, release 빌드다. main(e8314322)과 이 변경(c9cb1e6d)을 번갈아 두 번씩 돌리고, 그 뒤 5b(3897ac65)를 두 번 돌렸다(사이에 이 변경을 한 번 더). 값은 footprint(MB)이고 괄호 안은 `vmmap` MALLOC allocated(MB)다. 재는 동안 데몬의 SWAPPED는 언제나 0이었고 시스템 swap 사용량도 그대로였다.

| 시점 | main | 5b | 4 (이 변경) |
| --- | --- | --- | --- |
| 부팅 5초 뒤 | 469, 465 (466.3) | 445, 443 (455.6) | 59, 58, 60 (26.3) |
| 부팅 정점(`Physical footprint (peak)`) | 479, 476 | 454, 452 | 59, 58, 60 |
| 첫 정리 바퀴 뒤 | 131, 140 (33.5) | 128, 126 (33.5) | 59, 58, 60 (25.7) |
| 그 상태에서 "작업" 검색 한 번 | 164, 167 (33.5) | 128, 127 (33.5) | 60, 59, 61 (25.7) |
| 큰 대화 7개 페이지를 연 뒤 | 209, 209 (157.4) | 152, 158 (145.6, 140.4) | 147, 146, 154 (129.1) |

- 부팅 로그는 `[crew] boot: 61 parked, 1 loaded (waiting), 0 unread in 333~345 ms`다. 정점이 452~479 MB에서 58~60 MB로 내려갔다. 부팅 직후가 곧 정리 바퀴 뒤의 상태라 첫 바퀴에 내릴 것이 없다. MALLOC dirty는 405~423 MB → 41~44 MB, RSS는 454~480 MB → 69~72 MB다. 전에는 정리 바퀴 뒤에도 RSS가 291~302 MB로 남았다(macOS의 RSS는 돌려준 페이지를 OS가 가져가기 전까지 센다).
- 정리 바퀴 뒤에도 allocated가 33.5 → 25.7 MB로 7.8 MB 적고, footprint는 126~140 → 58~60 MB다. 전에는 부팅이 모든 대화를 올렸다 내린 자리가 `Malloc Small`(dirty 47~54 MB)과 `Malloc Large (empty)`(26~37 MB)로 남았다.
- 검색은 5b와 같다(+0~1 MB). main의 +27~33 MB는 5b가 없앤 몫이다.
- 큰 대화 7개를 연 뒤 allocated가 5b보다 11~16 MB 적다. 그중 7.8 MB는 위에서 본, 통째 부팅이 남긴 몫이다. 나머지는 따로 따지지 않았다.
- 벤치 `boot_memory_bench`(release, 같은 복사본의 파일 877개 178.6 MB, 설정에 없는 봇의 대화 포함): 모두 `restore_agent`로 들이면 420 ms에 footprint 34 MB였다(698개 내림, 나머지는 대부분 오래된 대화에 `Pending` 카드나 승인이 남아 읽어 들임). 모두 `load_agent`로 읽으면 382 ms에 397 MB였다. 줄을 모두 파싱하는 것은 같아서 걸리는 시간은 비슷하다.

### 테스트

- `transcript.rs`: `a_row_read_again_stops_at_its_newline`(줄 뒤의 줄 아닌 줄과 파일 끝 너머의 `end`를 읽지 않음), `a_scanned_summary_is_the_summary_of_the_rows`(만든 대화 300개, 요약이 쓰는 줄 종류 모두와 JSON 아닌 줄·반쪽 마지막 줄, 두 언어), `a_scan_counts_the_rows_a_read_in_finds`, `a_resting_chat_is_parked_at_restore_without_being_read_in`(통째 읽기 0번), `a_chat_with_something_waiting_is_loaded_at_restore`(기다리는 종류마다), `a_restored_chat_reads_back_in_with_the_rev_it_was_given`, `a_row_for_a_restored_chat_goes_after_its_file`, `a_change_to_a_restored_chat_lands`, `a_restored_chat_reads_back_the_same_after_a_restart`, `a_restore_finishes_a_cut_tail_save_first`, `a_restore_drops_a_redo_for_another_file`, `a_restore_that_cannot_finish_a_save_loads_it_and_writes_it_whole`(`fail_saves`, `head-fails`, `redo-stays`), `a_restore_of_a_file_it_cannot_read_never_saves_over_it`(`chmod 000`, `read-fails`), `a_restore_with_no_file_gives_an_empty_chat_written_whole`, `a_restore_leaves_a_chat_in_the_map_as_it_is`(올라 있는 대화는 안 쓴 줄·dirty·턴 그대로, 내린 대화는 다시 읽기 0번), `a_restore_of_a_chat_being_written_loses_nothing`(다른 스레드가 300줄을 쓰는 동안 계속 `restore_agent`), `a_card_in_a_restored_chat_is_found_without_loading_it`, `ensure_loaded_parks_a_resting_chat_it_puts_in`, `a_card_answered_in_a_chat_not_in_the_map_lands_in_it`.
- 스트레스 `a_restore_racing_writes_loses_nothing`: `parks_race_writes`에 재시작 스레드를 더한다. 키마다 원래 줄 20개를 두고 시작하고, 5ms마다 키 하나의 쓰기를 막은 채 `flush` → 슬롯 버리기 → `restore_agent`를 한다. 끝에 파일 = 메모리 = 보낸 텍스트이고 원래 줄이 앞에 있다. 재시작마다 쓰기를 막는 것은 실제 부팅에 쓰는 쪽이 없기 때문이다. 버린 뒤 읽기가 먼저 대화를 올리면 `restore`는 그 슬롯을 그대로 둔다. 전에는 `load`로 가서 쓰고 다시 읽는 사이에 온 쓰기를 잃었다.
- `daemon.rs`: `a_park_round_parks_a_resting_bot_and_its_chat_stays_whole`를 뒤집었다(부팅 뒤 바로 `Parked`, 다시 읽은 횟수 0, 첫 페이지가 다시 읽고 둘째 페이지는 `unchanged`). `boot_parks_resting_chats_and_the_roster_reads_the_same`(두 언어 봇 목록이 메모리 대화와 같음, `close_leftover_cards` 뒤에도 다시 읽기 0번), `the_unread_dot_after_boot_matches_the_loaded_chat`, `a_search_right_after_boot_finds_words_only_in_parked_chats`, `boot_restores_waiting_lines_and_prunes_a_parked_chats_waits`, `a_tell_to_a_bot_parked_at_boot_keeps_its_chat_whole`, `boot_sends_a_cut_off_turn_on_from_a_chat_parked_at_boot`, `held_answers_and_snoozes_come_back_after_a_lazy_boot`, `a_restored_group_brings_its_resting_bots_back_parked`(내렸던 봇과 올라 있던 봇 모두 복원 뒤 `Parked`, 다시 읽기 0번, 줄 수 그대로). 재시작을 흉내 내던 부팅 테스트들은 `restore_transcripts` 전에 `stop_chats`(저장하고 슬롯 버리기)를 불러 진짜 부팅처럼 빈 맵에서 시작한다.
- `remote.rs`: `presence_after_boot_reads_the_parked_summary`, `a_member_chat_is_parked_when_its_link_connects`.

## 대화 통째 복사 줄이기 (5a-2, fewer-copies)

5a-1(#682)이 줄 하나를 1016 B에서 136 B로 줄인 뒤에도, 자주 도는 길 몇 곳이 대화를 통째로 복사했다. `messages()`(`with_rows(.., to_vec)`)로 대화 전체를 복제해 몇 줄만 보고 버렸고, 전체 저장은 줄 복사본에 더해 파일 크기의 `String`을 만들었다. 이 메모리는 잠깐 쓰고 풀지만 xzone이 쥐고 있는다(F5). 이 변경은 그런 곳이 읽을 곳에서 필요한 것만 가져가게 한다. 결과는 바이트 단위로 같다.

### 읽는 곳에서 읽기: `store::with_rows_at`

- 클로저가 `RowsAt::Mem(&[ChatMessage])`(올라 있는 대화, chats 잠금 아래) 또는 `RowsAt::File(&mut Stored)`(내린 대화나 맵에 없는 키의 파일, DISK를 놓고 한 줄씩, 줄은 읽는 쪽 것)를 받는다. 내린 대화는 내린 채로 남는다.
- 파일도 대화도 없거나 파일을 끝까지 못 읽으면 `Mem(&[])`로 한 번 더 부르고 처음 값은 버린다. `with_rows`가 보던 "빈 줄"과 같다. 그래서 클로저는 찾은 것을 돌려주는 값에만 담는다.
- 클로저가 일찍 멈춰도(`any_row`) 나머지는 파싱 없이 줄만 끝까지 읽는다. 멈춘 뒤에서 읽기가 실패해도 전처럼 빈 줄이다.
- 클로저는 DISK 아래서 돌 수 있고(`.redo`가 남은 경우, `Stored`) 스토어를 다시 부르면 안 된다. `for_each_message`와 같다.

### 바뀐 곳 (자주 도는 순)

| 곳 | 언제 | 전 | 후 |
| --- | --- | --- | --- |
| `prior_recap_excluding`·`recap_since`·`recap` | 프롬프트 모드 턴마다(`headless` 두 곳), agy가 새 세션을 열 때, 폴백 턴, 멈춘 세션을 버릴 때, CLI를 바꾸거나 봇을 복제할 때 | 대화 통째 복사 1번, 건너뛸 id가 있거나 시각으로 거르면 거른 복사 1번 더. 내린 대화는 파일에서 읽은 `Vec` + 그 복사 | 올라 있으면 복사 없음. 잠금 아래 끝에서부터 예산(12,000자)이 닿는 데까지만 본다. 내린 대화는 줄을 하나씩 읽고 리캡이 닿을 수 있는 줄만 남긴다(`RecapTail`) |
| 전체 저장(`write_rows`) | 처음 저장, 위쪽 줄이 바뀜(`rewrites_whole`), 줄이 줄어듦(빈 답 줄 지우기, 대기 줄 취소), 고정된 경로 | 줄 복사 + 파일 크기 `String` | 줄 복사 + 64 KB 버퍼 |
| `pending_choices`·`close_pending_choices` | 사용자 중지(`close_stopped_cards`가 둘 다), `let_go_asks`, 채우기 신뢰·계정 카드, 서브 봇 `busy`(15초 티커가 할 일이 있을 때), 부팅의 `close_leftover_cards` | 올라 있으면 대화 통째 복사(중지 한 번에 두 번) | 열린 카드만, 닫기는 id만 |
| 폴백 턴의 시작 시각(`earliest_ts`) | 폴백 턴마다 | 대화 통째 복사 | 시각만 |
| `last_rows` | 서브 봇을 처음 볼 때(재시작 뒤 티커), `locate_file` | 내린 대화는 파일 전체 `Vec` | n줄짜리 고리 |
| `any_row`(`said_since` 등) | compact 끝 확인 등 | 올라 있으면 복사 없음, 내린 대화는 `Vec` | 내린 대화는 한 줄씩, 하나도 남기지 않음 |
| `copy_chat` | 봇 복제 | 내린 원본은 `Vec` + 거른 복사 | 내린 원본은 읽은 줄을 그대로 |
| `messages()` | `Subscribe`·`Messages` 요청(창의 오류 복구, 보관 창) | 내린 대화는 `Vec` + 복사 | 내린 대화는 읽은 줄을 그대로 |
| `park_agent` | 그룹 보관 | 대화 통째 복사 | 대기 줄만(`queued_rows`) |

`find_last`·`last_reply_text`·`choice_by_id`는 그대로 `with_rows`다. 올라 있는 대화는 복사하지 않고, 내린 대화만 읽은 줄을 `Vec`에 모은다. 복사는 아니다.

### 리캡

- 규칙은 하나다. `recap_said`(누가, 무엇을, 살아 있는 시크릿을 가린 뒤)와 `recap_len`(문자 수)을 `recap_of`와 `RecapTail`이 함께 쓴다. `recap_of`는 최신부터 받는 반복자 위에서 전과 같은 일을 한다. `prior`(건너뛸 id가 없을 때)는 최신의 "말한 줄"(queued도 작업 줄도 아님)이 봇 것이 아니면 빼는 필터다. 전의 `prior_of`는 그 줄부터 끝까지 잘랐지만 그 뒤의 줄은 queued나 작업 줄이라 리캡이 어차피 건너뛴다.
- 올라 있는 대화는 chats 잠금 아래서 거꾸로 돈다. 살아 있는 시크릿 값은 그 전에 한 번 복사해 둔다(`secrets::masks`). secrets 저장은 자기 잠금을 쥔 채 키체인을 읽고, 그때 키체인 대화상자가 뜰 수 있다. chats 잠금 아래서 secrets 잠금을 잡으면 그동안 모든 대화가 멈춘다(리뷰에서 다른 대화 읽기 697 ms를 쟀다). 그래서 chats 잠금 아래서는 secrets 잠금을 잡지 않는다. 저장은 전부터 DISK → secrets 순이다.
- 내린 대화의 `RecapTail`: 줄마다 길이를 재고 앞에서부터 버린다. 맨 앞 줄은 그 뒤 줄들(최신 한 줄은 빼고)의 길이 합이 예산을 넘으면 버린다. 길이는 0 이상이라 거꾸로 도는 리캡은 그 줄까지 가지 않는다. 최신 줄을 뺀 합으로 재는 것은 `prior`가 그 줄을 빼도 같게 하려는 것이다. 리캡이 건너뛰는 줄(queued, 작업 줄)은 담지 않고, 보일 글이 없는 줄은 최신일 때만 둔다(`prior`가 볼 수 있으니). 그래서 예산만큼의 줄과 두 줄만 남는다.

### 전체 저장

- `line_of(m, masking, line)`이 줄 하나를 만든다. 비밀 칸에 친 값을 지우고, 시크릿을 가릴 때는 `Value`로 거쳐 가린다. 전의 `stored_line`과 `stored_lines` 본문 그대로다. `put_rows`는 이 줄을 64 KB `BufWriter`로 임시 파일에 바로 쓴다. 줄 시작, 끝, `masked`는 전과 같다. 임시 파일, `.redo` 지우기, rename 순서도 같다.
- 꼬리 저장은 줄을 `.redo`와 본 파일에 두 번 쓰므로 `stored_lines`가 전처럼 만든다(같은 `line_of`).
- 줄 복사(`Save::Whole(list.clone())`)는 남는다. 쓰기를 chats 잠금 밖에서 하려고서다. 계획의 "끝 줄만 지운 저장은 자르기만 하는 꼬리 저장으로"는 `.redo` 규칙을 건드려서 이 변경에 넣지 않았다.

### 정확한 자리

다시 읽기는 `Parked.rows`만큼, 부팅이 기다리는 대화를 읽어 들일 때는 훑기의 줄 수만큼 줄 `Vec`과 `starts`를 미리 잡는다(5b, 4단계). 내린 대화의 `messages()`도 같은 수로 잡는다. 맵에 없는 키를 처음 읽거나 `.redo` 때문에 읽어 들이는 경우만 수를 모른다.

### 측정

`copies_bench`(release, `#[ignore]`)로 쟀다. 실제 홈의 `transcripts/`만 임시 폴더에 복사하고(파일 877개 175 MB), 가장 큰 파일(12.4 MB, 11,043줄)을 테스트 홈에 넣어 한 단계마다 새 프로세스로 돌렸다. 데몬의 요청으로는 이 길들(빈 답 줄 지우기 같은 전체 저장, 프롬프트 모드 턴, 열린 카드가 있는 중지)을 CLI 없이 부를 수 없어서 프로세스 안에서 쟀다. box-cards(aa6c8955)와 이 변경을 번갈아 두 번씩 돌렸다. "malloc 정점"은 단계 시작 때보다 늘어난 malloc in-use의 최댓값(250 µs마다 표본)이고, footprint 정점은 `proc_reset_footprint_interval` 뒤의 interval max다. 올라 있는 대화의 malloc in-use는 15.4 MB였다. 시스템 swap은 재기 전후 모두 10.4 GB를 쓰고 있었고 재는 동안 늘지 않았다.

| 단계 | box-cards: 시간 / malloc 정점 / footprint 정점 | 이 변경 |
| --- | --- | --- |
| 전체 저장(올라 있음) | 25.6, 26.9 ms / +30.3, +30.3 MB / +29.9, +30.0 MB | 20.9, 15.8 ms / +14.6, +14.6 MB / +15.3, +14.9 MB |
| 프롬프트 모드 리캡(올라 있음, 마지막 줄 건너뜀) | 11.0, 11.1 ms / +28.2, +28.4 MB / +30.9, +30.8 MB | 0.2, 0.1 ms / 0.0, 0.0 MB / 0.0, +0.1 MB |
| `recap`(올라 있음) | 4.1, 4.1 ms / +14.0, +14.1 MB | 0.0, 0.0 ms / 0.0, 0.0 MB |
| 프롬프트 모드 리캡(내림) | 59.8, 58.5 ms / +28.3, +28.7 MB / +30.7, +30.9 MB | 56.6, 62.6 ms / +0.2, +0.2 MB / +0.2, +0.5 MB |
| `recap`(내림) | 56.2, 54.1 ms / +28.5, +28.1 MB | 55.0, 56.4 ms / +0.2, +0.2 MB |
| 중지(열린 카드 하나, `pending_choices` + `close_pending_choices`) | 8.8, 8.2 ms / +13.9, +13.5 MB / +15.3, +15.3 MB | 0.2, 0.2 ms / 0.0, 0.0 MB / 0.0, 0.0 MB |

- 전체 저장은 파일 크기 `String`(12.4 MB)이 빠져 정점이 절반이 됐다. 남은 +14.6 MB는 줄 복사다. 저장 뒤 footprint는 50~51 MB에서 36 MB다.
- 올라 있는 대화의 리캡과 중지는 대화 크기와 상관없이 복사가 없다. 리캡 길이(11,977자, 11,850자)도 두 바이너리가 같다. 바이트가 같은지는 아래 테스트가 본다.
- 내린 대화의 리캡은 줄을 모두 파싱하는 시간은 그대로이고, 대화 두 벌(`Vec`과 복사)이 0.2 MB로 줄었다.

### 테스트

- `a_recap_is_the_same_wherever_the_chat_is`: 만든 대화 60개(줄 종류 모두, 서브 에이전트 메모, 다른 봇의 말, 빈 글, 예산 근처와 넘는 글, 살아 있는 시크릿으로 길이가 바뀌는 글)에서 세 리캡을 턴이 묻는 세 방식(건너뛸 것 없음, 마지막 줄, 임의의 id와 시각)으로 부른다. 테스트에 남긴 옛 코드(`before`)의 바이트와 같은지 메모리, 내림, 맵에 없음 세 곳에서 본다. 내린 대화는 그대로 내려 있고 다시 읽기·통째 읽기 0번이다.
- `a_recap_of_a_file_keeps_only_the_rows_it_can_reach`: 만든 대화 2,000개에서 `RecapTail`의 리캡이 옛 리캡과 같고(`prior` 둘 다), 남긴 줄이 예산/4 + 2를 넘지 않는다. 짧은 줄 10,000개에서 130줄 미만이다.
- `the_reads_that_keep_little_give_what_the_whole_chat_gave`: `last_rows`(0, 1, 8, 전체, 넘침), `messages`, `any_row`, `earliest_ts`, `pending_choices`, `copy_chat`이 대화 전체로 계산한 값과 같다. 메모리, 내림, 맵에 없음 세 곳.
- `a_read_that_fails_gives_no_rows_even_past_what_it_wanted`: 파일 중간에서 읽기가 실패하면(`read-fails`) 첫 줄을 찾은 `any_row`도 거짓, 나머지도 비었다.
- `pending_choices_of_a_parked_chat_leaves_it_parked`, `a_read_in_takes_exactly_the_room_its_rows_need`(다시 읽기, 부팅의 읽어 들이기, 내린 대화의 `messages()` 모두 capacity = len).
- `a_whole_save_streams_the_same_bytes`: 모든 줄 종류, 비밀 칸에 친 값, 살아 있는 시크릿, JSON이 이스케이프하는 글, 1 MiB가 넘는 줄로 가리기 꺼짐·켜짐·살아 있는 시크릿 세 경우에 파일 바이트, 줄 시작, 끝, `masked`가 옛 `stored_lines`와 같다. 꼬리 저장의 줄도 같고, 실제 대화의 전체 저장도 같은 바이트를 쓴다.

## 바뀐 줄부터 저장 (#580, main에 있음)

내리기·다시 읽기는 #580의 저장 방식(지금 코드) 위에 선다.

### 파일 레이아웃: `Disk`

대화마다 `Disk { known, starts, end, clean_end }`를 든다. `starts[i]`는 i번째 줄이 파일에서 시작하는 바이트이고, `end`는 파일 끝, `clean_end`는 끝이 개행인지다. 읽을 때(`parse_rows`)와 저장할 때 맞춘다. 레이아웃을 모르는 대화(새 대화, 읽지 못한 파일, 저장 실패 뒤)의 첫 저장은 전체다.

### `low`와 저장 두 가지

- `Rows.low`는 마지막 저장 뒤 바뀐 가장 낮은 줄이다. `push`는 끝에, 고침은 그 줄에 걸린다. `flush_locked`만 `take_low`로 가져간다. `AgentChat.dirty`는 이벤트 쏘는 간격 조절용이고 저장 목록이 아니다.
- **Whole**(`write_rows`): 임시 파일에 한 줄씩(64 KB 버퍼) 쓰고 rename한다. 새 inode이고 `.redo`를 지운다. 5a-2 전에는 파일 전체를 `String` 하나로 만든 뒤 썼다.
- **Tail**(`write_tail`): 줄 `low`부터 끝까지를 `<chat>.jsonl.redo`에 `"{at} {len}\n"` + 바이트로 쓰고 fsync한 뒤, 본 파일을 `set_len(at)`로 자르고 **제자리에** 쓰고, redo를 지운다. 락 밖으로 복사하는 것은 바뀐 줄뿐이다.
- 저장은 언제나 DISK 아래다(`flush_locked`).

### `.redo`와 `recover_tail`

- 꼬리 저장이 중간에 끊기면 본 파일은 `at`에서 잘렸거나 반만 쓰였을 수 있고 redo가 남는다. 다음 읽기(`settle`)가 `recover_tail`로 끝낸다. redo가 온전하면(본문 길이가 맞고 파일이 `at` 이상) 적용하고, 깨졌으면 버린다.
- `put_tail`이 실패하면 redo는 남고 `disk = default`, `low = 0`이 되어 키가 다시 dirty로 간다. 다음 저장은 Whole이고 redo를 지운다.
- #668이 남은 두 위험을 닫았다. `.redo` 헤더가 파일 id(inode)를 들고 있어 다른 파일의 낡은 redo는 버린다. 전체 저장은 파일을 바꾸기 전에 `.redo`를 지우고, 못 지우면 실패한다. 로드 때 복구가 실패하면 대화는 그 저장의 줄로 올라오고 레이아웃 없이 dirty가 되어 통째로 쓰인다(`read_held`가 알리고, 맵에 넣을 때 `put_in`이 dirty에 올린다). 그 전에는 어떤 저장도 `.redo`를 덮지 않는다.
- 복구도 실패하고 그 저장의 줄을 넘기려고 파일 앞부분을 읽는 것(`file_head`)도 실패하면 `recover_tail`은 `Recovery::Failed`를 돌려주고, `settle`은 그 오류를 돌려준다. 파일을 못 여는 것과 같다. 맵에 없는 대화는 `unread`로 올라와 저장되지 않고, 내린 대화는 내린 채로 남고, 들여다보기는 읽기 오류다. `.redo`는 다음 시도까지 남는다. 전에는 `Nothing`으로 넘어가 `put_tail`이 자른 파일을 온전한 대화로 읽었고, 다음 꼬리 저장이 제 `.redo`로 그 `.redo`를 덮어 줄이 사라졌다. "파일 없음"(`NotFound`)도 다른 오류로 바꿔 돌려준다. 그대로 두면 새 대화로 시작해 첫 전체 저장이 `.redo`를 지운다.

### 이 설계에서 달라지는 것

- 내리기 비용이 줄어든다. `unload`는 깨끗한 대화도 전체를 쓰지만, `park`는 `flush_locked`만 부르고 꼬리만 쓴다.
- 손실의 위험은 그대로다. 로드 전 키에 빈 대화를 만들고 저장하면 한 줄짜리가 파일을 덮거나, 레이아웃이 어긋난 채 꼬리가 쓰인다. 단일 경로가 필요한 이유는 같다.

## 위험

| 위험 | 어떻게 막나 |
| --- | --- |
| 내린 대화에 쓰기 → 파일이 덮이거나 줄이 사라짐 (C1, C2) | 단일 경로, `AgentChat` 생성 비공개. C1·C2의 모든 공개 함수를 내린 대화에 한 번씩 부르는 테스트 |
| 내리기와 들어오는 이벤트가 겹침 | DISK → flush → chats 안에서 위 3단계 재확인. 스트레스 테스트 |
| 저장이 실패한 대화를 내림 | `low`·dirty·`disk.known`·`.redo`를 확인해 거절(`Unsaved`/`Unsettled`) |
| 턴 도중 내림 | 조건 1을 chats 안에서 다시 확인 + 데몬 상태. 늦은 턴 스레드는 `turn_gen`을 이어받아 새 턴을 못 닫는다 |
| 다시 읽기 지연 | 12 MB(10,652줄) 파싱 22~23ms(warm), 첫 회 38ms, 7.5 MB는 12ms(`serde_json::Value`, release). 1단계 파싱 벤치로 `ChatMessage`로 다시 잰다. 식은 디스크 캐시면 수십 ms가 더 든다. 100ms 안쪽이라 받아들인다. 다시 읽기는 파싱 동안 DISK를 쥐어 writer가 기다리지만 봇 목록과 다른 대화는 안 기다린다 |
| 창 폴링의 `unchanged` | `Parked`가 `rev`를 들고 있다가 `stamp`가 같을 때만 다시 쓴다. 밖에서 파일을 고쳤거나 redo를 끝냈으면 새 rev다(창이 페이지 하나를 더 받을 뿐, 안전한 쪽) |
| 파일이 메모리와 다름(시크릿 가림) | `stored_lines`는 살아 있는 시크릿을 가리고, 카드의 시크릿 칸에 친 값을 지운다. 그렇게 쓴 줄이 있으면 `Disk.masked`를 켠다. 꼬리 저장은 위 줄을 그대로 두니 켠 채로 두고, 아무것도 가리지 않은 전체 저장이나 다시 읽기만 끈다. 켜져 있으면 `park`는 `stamp: None`으로 내려 다시 읽을 때 새 rev가 된다. 같은 rev면 창이 데몬에 더는 없는 값을 계속 보인다 |
| 내린 대화의 파일을 못 읽음 | 슬롯을 `Parked`로 둔다. `with_loaded`는 몇 번 다시 읽고, 그래도 안 되면 변경 하나를 버리고 로그를 남긴다. 페이지는 오류다("다시 읽기" 절) |
| 요약이 낡음 | 요약을 두 언어로 들고 있다. 미룬 카드가 있는 대화는 내리지 않아 `until` 만료도 없다 |
| 휴대폰·리모트 | 휴대폰은 같은 `get_messages_page`라 할 일이 없다. 리모트 봇은 `ensure_transcript`가 `ensure_loaded`로 줄었다. 링크가 붙을 때 맵에 없는 멤버의 쉬는 대화는 부팅처럼 내린 채 들어온다. 진행 중인 job이 있는 리모트 키는 `daemon_may_park`이 막는다 |
| 대량 읽기가 모두를 올림 | `for_each_message`가 `Parked`를 파일에서 한 줄씩 흘려 읽는다. 파일 크기만 한 버퍼도 없다. 보관함의 `get_messages`는 `messages()`로 파일을 읽을 뿐 대화를 올리지 않는다 |
| 읽는 동안 저장이 파일을 바꿈 | 읽는 경로를 고정(`Pin`)하면 저장은 새 파일을 써서 바꿔 넣고, `archive_and_clear`는 새 파일을 만든다. 지우지 못한 `.redo`가 옆에 있으면 그 읽기는 DISK를 끝까지 쥔다 |
| 할당자가 메모리를 안 돌려줌 | 3단계에서 쟀다(아래 "메모리 측정"). 작은 블록이 있던 페이지는 macOS가 스스로 reclaimable로 돌려서 footprint에서 빠진다. `malloc_zone_pressure_relief(NULL, 0)`는 벤치에서 0바이트를 돌려줬고 데몬 측정에서도 차이가 잡음 안이라 넣지 않았다. 남는 것은 큰 블록(Malloc Large) 캐시다. 큰 대화를 읽었다 다시 내리면 할당은 33 MB로 돌아가도 footprint는 그대로다(+~45 MB). 4·5단계에서 본다 |
| 모두 올라 있다고 가정하는 테스트 | 자동 정리는 데몬 티커에서만 돈다. 테스트는 `park`/`park_idle`을 부를 때만 내린다. 키는 `unique()`, 홈은 `with_home` |

## 테스트 계획

모두 `paths::testing::with_home`의 격리된 `CREW_HOME`에서 돈다. 테스트 전용으로 `slot_of(key)`와 `fail_saves(path)`(그 경로의 `put_tail`·`write_rows`를 실패시키는 가드)를 둔다.

**`transcript.rs` 단위 테스트**

1. 한 바퀴: 줄 N개 → `flush` → `park` → `summary`·`has_pending_choice`·`last_ts`가 `slot_of == Parked`인 채로 두 언어로 답한다 → 다시 읽으면 줄과 rev가 같다.
2. C1 데이터 손실: `push_user`, `push_user_as`, `push_system`, `push_notice`, `push_tool`, `push_subagent`, `push_file`, `push_handoff`, `push_progress`, `push_remote_reply`, `push_crew_note`, `push_routine`, `push_crew_line`, `push_answer`, `attach_choice`(call_id 포함), `attach_secret`, `push_secret_event`, `set_peer`+`begin_turn`을 내린 대화에 부르고 `flush`한다. 파일 줄 수 = N+1이고 앞 N줄이 그대로다. 꼬리 저장이면 inode가 같고 전체 저장이면 다르다.
3. C2: `set_choice`, `set_queued`, `set_text`, `remove_row`, `set_approval`, `set_kind_text`, `update_secret_event`, `close_choice_by_bot`가 내린 대화의 기존 줄에 걸려 메모리와 파일에 반영된다.
4. 재시작 동치: `a_restart_reads_back_each_kind_of_change`를 unload/load 대신 park/reload로. 단계마다 줄이 같고 rev가 이어지고 폴링이 `unchanged`다.
5. `Busy` 표: 변종마다 한 건씩. `Turn`(`pending_idx`, `hold`, `peer`), `Waiting`(`queued`, `Pending`·미룬·`Held` 카드, `Pending` 승인, `Pending` 시크릿 카드. `Queued` 전달 카드는 **막지 않음**), `Recent`, `Unsaved`, `Unsettled`, `Absent`. dirty만으로는 거절하지 않는다. 내리기가 flush한 뒤 내린다. 그 사이 바뀐 것과 저장 실패만 거절한다.
6. 긁힌 대화: `low != MAX`이고 dirty가 아닌 대화는 `persist` 뒤 내려간다.
7. 카드 찾기: 닫힌 카드를 `choice_by_id`/`resolve_choice`가 찾고 다른 내린 대화는 안 올라온다. 복사한 대화의 같은 카드 id는 묻은 쪽이 받는다.
8. 생명주기: `drop_agent` 뒤 쓰기가 파일을 되살리지 않는다(`a_removed_chat_is_not_written_back`). `archive_and_clear`가 현재 파일을 복사한다. `ensure_loaded`는 아무것도 안 하고, 올라 있는 대화의 `touched`도 그대로 둔다(`ensure_loaded_does_not_keep_a_chat_from_parking`). 요약·줄 읽기·검색도 `touched`를 갱신하지 않고, 페이지·새 줄·고침·끝난 턴은 갱신한다(`only_a_real_use_keeps_a_chat_from_parking`). 내린 대화의 파일을 `chmod 000`으로 못 읽게 하면 `push_user`·`set_text`·`load_agent`·`ensure_loaded` 뒤에도 `Parked`이고 dirty가 아니며 페이지는 오류다. 권한을 돌리면 다음 줄이 파일 뒤에 붙고 그다음 줄도 붙으며 다시 내려간다(`a_parked_chat_whose_file_cannot_be_read_stays_parked`). `load_agent`가 `turn_gen`을 잇는다. 보관한 그룹의 내린 봇은 `unload` 뒤 파일 바이트가 그대로이고 복원 뒤 줄이 같다.
9. 폴링: `a_page_the_asker_holds_comes_back_unchanged`를 늘린다. 밖에서 고치면 새 rev, 낡은 redo를 끝낸 다시 읽기도 새 rev. 시크릿 칸 값을 지우고 쓴 대화(그 뒤 꼬리 저장 포함)도 새 rev이고, 다시 읽은 뒤 내리면 rev가 이어진다(`a_parked_chat_saved_with_a_secret_hidden_comes_back_with_a_new_rev`).
10. 늦은 턴: `end_turn_gen(옛 gen)`이 내림·다시 읽기 뒤 새 턴을 닫지 않는다. Codex 대화는 `codex_said`/`utf8_tail`을 버리고 내려간다.
11. 줄 읽기: `find_last`/`any_row`/`last_rows`/`text_of`/`is_user_line`이 `Parked`를 올리지 않는다. 검색이 내린 대화에만 있는 단어를 찾고, 저장 카드가 `Queued` 카드 이미지를 세고, 끝에 반쪽 줄이 있는 파일을 내려도 같은 줄·rev로 돌아온다.

**`.redo` 전용 테스트**

12. 내리기가 redo를 존중한다. (a) 저장된 대화 옆에 손으로 쓴 `.redo`: `Unsettled`이고 파일·redo 그대로. (b) `fail_saves` 뒤 끝에서 두 번째 줄을 `set_text`(꼬리 저장)하고 내리기: `Unsaved`, redo가 있고 키가 dirty이고 메모리 그대로. (c) 가드를 풀고 `flush()`: Whole 저장이 redo를 지우고 내리기가 되고, 다시 읽으면 (b) 전의 줄이다.
13. 내린 대화 옆의 낡은 redo(`a_tail_save_cut_short_is_finished_by_the_next_read`의 끊긴·반쪽·끝난 경우): `with_loaded`가 복구된 줄을 주고 redo가 사라지며 rev는 **이어지지 않는다**. 깨진 redo는 버려지고 파일은 그대로이며 rev는 이어진다.
14. 메모리에 없는 키(파일 + redo)를 `find_last`·`with_rows`·`for_each_message`·`read_stored`가 읽으면 각각 복구된 줄을 보고 redo가 사라지며 `slot_of == None`이다. `Parked` 키는 `Parked`인 채 다음 다시 읽기가 새 rev를 받는다.
15. `read_stored_racing_park_sees_whole_files`(5b): 줄 하나가 약 3 KB인 200줄 대화를 내려 두고 여섯 바퀴를 돈다. 바퀴마다 읽기(짝수 바퀴는 `for_each_stored_line`, 홀수 바퀴는 내린 대화의 `for_each_message`)가 저장이 다시 쓸 첫 줄(끝에서 60번째)을 읽은 자리에서 멈춘다. 이때 남은 파일은 한 번에 읽어 들이는 양(`READ_BUF`)의 두 배보다 길다. 그동안 다른 스레드가 push → 그 줄을 `set_text`(뒤의 줄이 모두 밀리는 꼬리 저장) → `flush` → `park(K, 0)`을 한다. `look_across`처럼 배리어 두 개(`read_across`)로 순서를 정한다. 읽기는 모든 줄이 온전하고 파싱되며 읽기를 시작할 때의 파일과 줄 수·내용이 똑같아야 하고, 저장은 새 inode로 가며, `.redo`가 남지 않는다. 고정을 끄면(`pinned`가 언제나 false) 저장이 읽는 파일을 제자리에서 고쳐 매번 실패한다. 줄 읽기는 "줄이 아닌 줄"로, 줄 단위 들여다보기는 밀린 줄로 실패한다(각각 10번 돌려 10번 실패). 전의 시간 경합 판은 8번 중 2번만 실패했다.
16. 스트레스 `a_park_racing_writes_loses_nothing`: 키 8개, 쓰기 6개가 키마다 무작위로 `push_user`(고유 텍스트)와 가끔 `set_queued`/`set_text`를 2,000번, 정리 스레드는 `idle = 0`으로 쉬지 않고 `park_idle`, 읽기 스레드는 `messages_page`와 `summary`. 끝에 `flush` 후 키마다 파일 줄 = 메모리 줄 = 보낸 텍스트(빠짐·중복 없음, 순서 보존), 마지막 `set_text`가 남음. `drop_agent` 섞은 변형과, 무작위로 `fail_saves`를 거는 변형(성공한 내리기에는 redo가 없었고, 해제·`flush` 뒤 `transcripts_dir`에 `.redo`가 없다). 1~2초 안에 끝나게 맞추고 큰 판은 `#[ignore]`.
17. `a_failed_save_then_crash_is_finished_on_reload`: `fail_saves`로 꼬리 저장이 실패해 잘린 파일과 redo가 남는다. 테스트 전용 `forget(key)`로 쓰지 않고 슬롯을 버린다(충돌). `with_loaded`가 `recover_tail`로 끝내고 줄이 실패한 스냅샷과 같다.
18. 끝내지 못한 redo가 내린 대화에 줄을 하나도 남기지 않으면 고침은 줄을 못 찾고, 대화는 `Parked`이며 dirty에 오르지 않는다. 그래서 `flush_locked`의 "내린 대화에 저장할 것" assert가 서지 않는다(`an_unfinished_redo_with_no_rows_leaves_a_parked_chat_off_the_dirty_list`).
19. 끊긴 저장을 끝내지도(`fail_saves`) 파일 앞부분을 읽지도(`head-fails` 이음새, 보통 오류와 `NotFound` 둘 다) 못하면: 메모리에 없는 10줄 대화는 빈 채로 올라오고, 새 줄과 `flush` 뒤에도 `.redo`와 잘린 파일이 그대로다. 내린 대화는 내린 채이고 dirty가 아니며, 들여다보기는 빈 줄, `for_each_stored_line`과 페이지는 오류다. 이음새를 풀면 다음 읽기가 저장을 끝내 10줄이 된다(`a_cut_save_that_can_be_neither_finished_nor_read_keeps_its_redo`).

**줄 단위로 읽기(5b) 테스트**

- `a_streamed_read_lays_out_the_file_as_a_whole_read_does`: 반쪽 마지막 줄, 끝 개행 없음, 빈 줄, JSON 아닌 줄, UTF-8 아닌 줄, CRLF, 3 MB 줄. 전의 통째 읽기(`split_inclusive`)를 기준으로 바이트(`parse_rows`), 7바이트 버퍼, 다시 읽기, 들여다보기, 줄, 메모리에 없는 대화가 같은 줄·starts·end·`clean_end`를 낸다.
- `a_line_longer_than_the_read_buffer_is_one_row`: 64 KiB보다 긴 줄과 3 MB 줄이 한 줄로 읽히고, 내린 대화가 같은 rev로 돌아온다. 긴 줄 다음 줄을 읽으면 버퍼가 1 MiB 아래로 준다.
- `a_look_at_a_parked_chat_reads_no_file_whole`: 1 MB짜리 내린 대화와 메모리에 없는 대화를 `with_rows`·`for_each_message`·`for_each_stored_line`이 읽는 동안 통째 읽기 0번, 한 줄 버퍼는 파일의 1/16 아래. 테스트 빌드는 바이트를 한 버퍼에 담는 길을 모두 센다. `file_head`·`file_from`·`.redo` 읽기, `Body::Unsaved`를 만드는 `settle`과 받는 `read_held`·`Stored::of`, 그리고 읽기가 받은 파일(`reads_as`, `Stored::of`와 `read_held` 둘 다)의 `read_to_end`·`read_to_string`과 `READ_BUF`보다 큰 한 번의 읽기다. `Stored::of`가 파일을 `read_to_end`로 읽고 메모리에서 흘리게 바꾸면 이 테스트가 실패한다.
- `a_save_during_a_streamed_read_goes_to_a_new_file`: 읽기가 첫 줄에서 멈춘 사이 새 줄과 끝 근처 고침을 저장한다. 읽기는 저장 전의 줄을 그대로 보고, 파일은 새 inode에 `.redo`가 없고 옛 줄 + 고침 + 새 줄이다. 읽기가 끝나면 다시 꼬리 저장(같은 inode).
- `archive_and_clear_leaves_a_streamed_read_its_rows`: 같은 방식으로 읽는 사이 비워도 읽기는 줄을 모두 받는다.
- `a_redo_that_stays_after_settle_keeps_disk_held_for_the_read`(디버그 빌드): `.redo` 지우기를 실패시키는 시험 이음새로, 남은 `.redo` 옆 읽기는 DISK를 쥐고 고정하지 않는다. 이음새를 풀면 `.redo`가 지워지고 고정해서 읽는다.
- `a_streamed_read_that_fails_or_panics_lets_go_of_its_file`: 읽기를 1만 바이트 뒤 실패시키거나 `f`가 panic해도 고정이 풀리고, 뒤의 저장은 같은 inode다. 끝까지 못 읽은 들여다보기 뒤 다시 읽기는 새 rev.
- `read_stored_racing_park_sees_whole_files`(위 15번), 스트레스 `a_park_racing_writes_and_streamed_reads_loses_nothing`(`parks_race_writes`에 1 KB 줄과 한 줄씩 읽는 스레드: 모든 줄이 온전하고, 본 id가 마지막 id의 앞부분이며, 끝에 파일 = 메모리 = 보낸 텍스트, `.redo` 없음).
- `the_report_finds_an_upload_named_in_a_parked_chat_line_by_line`(storage.rs), `an_archived_bots_waiting_card_images_are_found_line_by_line`(ask_images.rs).

**데몬·메모리**

- 부팅(4단계, 구현됨): 봇들의 파일을 써 두고 슬롯을 버린 뒤 `restore_transcripts` → 두 언어 `list_agents`의 preview/asking/안 읽음이 메모리 대화와 같고 쉬는 대화는 `Parked`이며 다시 읽은 횟수가 0이다. `queued`가 있는 봇은 올라 있고 `restore_waiting`이 전처럼 처리한다. 내린 봇에게 tell이 가도 파일이 온전하다. 테스트 이름은 위 "게으른 부팅" 절에 있다.
- 사용자 transcript 사본 `agents.json`, `groups.json`, `transcripts/`만 임시 홈에 복사한다. `cli-sessions`, 대기 파일, inbox는 **복사하지 않는다**(진짜 CLI 턴을 이으면 안 된다). 더 안전하게는 봇 `cmd`를 `true`로 바꾼다.
- `CREW_HOME=/tmp/crew-mem crew daemon`으로 띄우고 `footprint <pid>`, `vmmap --summary <pid>`, `ps -o rss= -p <pid>`를 적는다. (1) main 부팅 직후(기준선 ~601 MB), (2) 이 변경 부팅 직후(4단계 전에는 같아야 함), (3) 자동 정리 한 바퀴 뒤(`IDLE`을 줄인 테스트 빌드), (4) 큰 대화 7개를 연 뒤, (5) 3 상태에서 검색 한 번 뒤(올라가지 않아야 함).
- `#[ignore] fn park_memory_bench`: `CREW_BENCH_TRANSCRIPTS`의 파일을 모두 올려 RSS와 footprint를 적고 모두 `park`해 다시 적는다(`roster_bench`와 같은 모양). macOS의 RSS는 돌려준 페이지를 OS가 가져가기 전까지 세므로 footprint를 함께 본다. 결과 표는 3단계 PR 본문에 남긴다.
- 3단계 결과(봇 62개, 그 대화 파일 176.7 MB, `CREW_PARK_IDLE_SECS=1`, footprint): main 부팅 458 MB, 이 변경 부팅 457 MB, 한 바퀴 뒤 130 MB(61개 내림, 1개는 데몬이 막음), 그 상태에서 검색 뒤 142 MB(다시 읽은 대화 0), 큰 대화 7개를 연 뒤 176 MB, 다음 바퀴가 6개를 다시 내린 뒤 176 MB. 벤치(파일 877개 176.9 MB): footprint 387 → 78 MB, RSS 395 → 250 MB.

## 단계

| PR | 내용 | 동작 변화 |
| --- | --- | --- |
| 1 (끝, c737c730) | `transcript/store.rs`: `Slot`(`Loaded`만), `with_loaded`/`with_existing`/`with_rows`/`with_resident`/`find_loaded`/`for_each_loaded`/`loaded_keys`, 생명주기, `AgentChat` 생성 비공개, `settle`, `DiskGuard`와 재진입 assert. `remote::ensure_transcript`는 `ensure_loaded`만 부름 | 없음. 로드 전 키에 쓰면 파일을 먼저 읽는다(버그 수정) |
| 2a (끝, park-idle) | `recover_tail -> bool`, `settle`이 `stamp`·`recovered`를 돌려줌, `parse_rows`, `stamp_of`, `read_stored`를 `settle` 위로. `with_rows`는 DISK 밖에서 파싱(이미 됨) | 없음 |
| 2b (끝, park-idle) | `Slot::Parked`와 모든 match 분기: `unload`·`drop_key`·`archive_and_clear`·`load_agent`·`ensure_loaded`·`flush_locked`/티커/봉인 건너뛰기, `reach`의 다시 읽기, `with_slot`, `begin_turn`이 `result_from`을 초기화하지 않는 잠재 버그 수정 | 없음(`Parked`를 만드는 곳이 아직 없음) |
| 2c (끝, park-idle) | `park`(위 5단계 전부)·`Busy`·`waits_on_user_row`·`park_idle`. `park_idle`은 `may_park`를 DISK 밖에서 부름 | 없음(명시 호출만) |
| 2d (끝, park-idle) | 읽기: `for_each_message`, `keys_with_card`와 두 단계 `resolve_choice`/`choice_by_id`, `with_summary`·짧은 길. 호출자: `ask_images`, 저장 카드, 검색 | 없음 |
| 2e (끝, park-idle) | 테스트 1~14·16·17 + 스트레스(`drop_agent` 변형 포함), 이 문서 갱신. 15번(`read_stored` 경합)과 `fail_saves`를 무작위로 거는 스트레스 변형은 3단계로 미룬다 | 없음 |
| 3 (끝, park-ticker) | 데몬 티커에서 60초마다 `park_idle(10분, daemon_may_park)`, 내림/올림 횟수 로그, `CREW_PARK_IDLE_SECS`, 메모리 측정을 PR 본문에. 2e에서 미룬 15번은 5b에 들어갔고, `fail_saves`를 무작위로 거는 스트레스 변형은 아직 없다 | 쉬는 대화가 내려감 |
| 5b (끝, stream-read) | 줄 단위로 읽기: `row_of`·`RowStream`, `settle`이 연 파일을 돌려줌, 들여다보기는 경로를 고정하고 DISK 밖에서 읽음, 고정된 경로의 저장은 전체 저장, `archive_and_clear`는 새 파일, `recover_tail`은 파일을 통째로 읽지 않음, `read_stored` → `for_each_stored_line`. 4단계의 훑기가 같은 줄 세기를 쓰도록 먼저 넣었다 | 없음. 읽기마다 생기던 파일 크기 버퍼가 사라짐 |
| 4 (끝, lazy-boot) | 게으른 부팅((b)안): 봇마다 파일을 한 번 한 줄씩 훑어(`scan`) 기다리는 것이 없으면 `Parked`를 바로 만든다. 기다리는 대화, 끝내지 못한 저장, 남은 `.redo`, 못 읽는 파일만 전처럼. `store::restore`/`restore_agent`, `SummaryFold`·`preview_from_end`를 `summarize`와 나눔, `queued_rows`, `pending_choices`의 짧은 길, 보관 그룹 복원, `ensure_loaded`도 같은 길 | 부팅 정점이 "전체"에서 "올라 있는 대화 + 훑는 파일의 줄 하나"로 |
| 5a-1 (끝, #682) | `ChatMessage`의 `choice`·`secret`·`secret_event`를 `Box`로. 디스크와 전송 JSON은 바이트 단위로 같다 | 없음. 줄 하나가 1016 B → 136 B |
| 5a-2 (끝, fewer-copies) | `store::with_rows_at`. 리캡, 열린 카드, 폴백 시작 시각, `last_rows`, `any_row`, `copy_chat`, `messages`, `park_agent`가 읽는 곳에서 필요한 것만 가져감. 전체 저장은 한 줄씩 | 없음. 프롬프트 모드 턴·중지·전체 저장의 대화 크기만 한 순간 할당이 사라짐 |
| 5 (선택) | 3의 실측을 보고 올라 있는 대화의 추정 바이트(파일 × 2.5) 상한. 넘으면 `touched`가 가장 오래된 쉬는 대화부터 내림. 최근 10초 안에 읽힌 대화는 제외 | 최악의 경우에도 상한 |

`park`는 데몬의 `park_agent`와 이름이 겹치지만 그대로 둔다. `transcript::park`는 대화 줄만 메모리에서 내리고 봇은 그대로 둔다. `park_agent`는 그룹을 보관할 때 봇을 데몬에서 내보내고 대화도 맵에서 지운다(`unload_agent`). 두 함수의 문서 주석에 차이를 적었다.
