# 쉬는 대화 메모리에서 내리기 설계

> 상태: 제안(2026-12-14), 구현 전. 1단계 단일 경로(동작 변화 없음) → 2단계 내리기·다시 읽기 → 3단계 자동 정리 → 4단계 게으른 부팅 → (선택) 5단계 바이트 상한.
> 줄 번호는 `origin/main` f5bc3821 기준이다. #578(`messages_page`의 `rev`/`unchanged`)과 #580(바뀐 줄부터 저장)이 먼저 들어간다고 보고 쓴다.

## 목표

- 데몬은 설정된 봇 **모두의** 대화 전체를 `CHATS`(`transcript.rs:19`, `chats()` `:125`)에 들고 있다. 지금 이 대화를 메모리에서 내리는 곳은 그룹 보관(`park_agent` `daemon.rs:8803` → `unload_agent` `transcript.rs:196`) 하나뿐이다.
- 쉬는 대화는 메모리에서 내리고, 다시 쓰일 때 디스크에서 읽어 들인다. 사용자 눈에는 아무것도 바뀌지 않는다. 봇 목록 미리보기, 질문 표시, 안 읽음 점, 창 폴링의 `unchanged`가 전과 같아야 한다.
- **잃어버리는 줄이 하나도 없어야 한다.** 이 설계의 절반은 이 조건 때문에 있다.

### "쉬는 대화"

다음을 모두 만족하면 쉬는 대화다.

1. 턴이 없다. 데몬 상태가 `Working`/`Blocked`가 아니고, `AgentChat`에 `pending_idx`·`hold`·`expecting`·`echo_skip`·`utf8_tail`·`peer`·`codex_said`가 비어 있다.
2. 사용자를 기다리는 것이 없다. `Pending` 질문 카드(미룬 카드와 넘긴 카드 포함), 답을 붙잡아 둔 카드(`AnswerDelivery::Held`), `Pending` 승인, `queued` 줄, 열린 시크릿 카드가 없다.
3. 어느 창이나 휴대폰에서도 열려 있지 않다. 열린 대화는 창이 2초마다(일할 때는 200ms) `get_messages_page`로 폴링하므로(`useCrew.ts:2061`) **마지막으로 읽히거나 바뀐 지 N분**이 지났으면 열려 있지 않다고 본다. 휴대폰도 같은 `get_messages_page`를 쓴다(`web_dispatch.rs:200`). N은 10분으로 시작한다.
4. 파일이 따라잡았다. dirty 목록(`transcript.rs:2676`)에 없다.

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
    path: PathBuf,              // 읽어 온 파일. 테스트의 홈이 바뀌어도 같은 파일로 돌아온다
    rev: u64,                   // Rows::rev. 다시 읽어도 그대로 쓴다
    turn_gen: u64,              // 늦게 끝난 턴 스레드가 새 턴을 닫지 않게
    summary_ko: Summary,        // 봇 목록이 읽는 것. 두 언어 모두
    summary_en: Summary,
    card_ids: Vec<String>,      // 이 대화에 있는 모든 카드 id(닫힌 것 포함). 대화를 가로지르는 카드 찾기용
    file_len: u64, file_mtime: SystemTime, // 내릴 때 쓴 파일. 다르면 rev와 요약을 새로 만든다
    touched: Instant,
}
```

`Loaded`의 `AgentChat`에는 `touched: Instant`를 더한다. 읽기(페이지·전체)와 쓰기가 모두 갱신한다.

### 내린 대화가 계속 답하는 것

| 읽는 곳 | 무엇을 | 내린 대화에서 |
| --- | --- | --- |
| `list_agents` `daemon.rs:7657`, `remote::agent_infos` `remote.rs:2552` → `summary` `transcript.rs:375` | preview, last_ts, asking, ask_title | `summary_ko/en`에서 답한다. 읽어 들이지 않는다 |
| `preview` `:501`, `last_ts` `:336`, `has_pending_choice` `:1308`, `pending_card_label` `:1332` → `with_summary` `:360` | 같은 `Summary` | 같다. 내린 대화는 미룬 카드가 없으니(조건 2) `until`=MAX이고, 시간이 지나도 요약이 낡지 않는다 |
| `pending_card_title` `:1336`, `has_pending_question` `:1347`, `pending_choices` `:1851`, `pending_approval` `:2092`, `pending_message_id` `:1803`, `snoozed_choices` `:1293`, `held_choices` `:1836` | 기다리는 것 | 조건 2 덕분에 언제나 없음. 읽어 들이지 않고 빈 값을 돌려준다 |
| `notify::maybe_status_notify` `notify.rs:114` | 위 셋 + `last_reply_text` | `last_reply_text`만 줄이 필요하다. 이건 방금 일을 끝낸 봇이라 거의 언제나 `Loaded`다. 아니면 읽어 들인다 |
| `remote::send_presence` `remote.rs:2158` | `has_pending_choice` | 요약으로 답한다 |
| 창 폴링 `messages_page` `:301` | 페이지 + `rev` | 읽어 들인다(`rev`는 그대로라 같은 토큰이면 `unchanged`) |

### 언제 내리나

- 데몬의 transcript 티커(`spawn_transcript_ticker` `daemon.rs:6344`, 150ms)에서 400번에 한 번(~60초), `transcript::park_idle(IDLE, |key| daemon_may_park(key))`를 부른다.
- `daemon_may_park`은 데몬만 아는 조건을 본다. 상태가 `Working`/`Blocked`가 아니고, inbox가 비었고, `held::of`가 비었다. 로컬 봇이 아닌 리모트 키(`alias/account`)는 진행 중인 job이 없어야 한다.
- 나머지 조건(1의 `AgentChat` 필드, 2, 3의 `touched`, 4)은 `transcript.rs`가 아래 "내리기" 절차 안에서 본다.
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
| `said_since_compact` | `:1210` (`headless.rs:1392`) | 압축 판단이 틀림 |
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
| `push_compact_note` | `:1247` |
| `pin_ask_tool` | `:1393` |
| `attach_choice` | `:1459` |
| `attach_secret` | `:1590` |
| `push_secret_event` | `:1660` |
| `commit_row_as` (`push_user*`·`push_system`·`push_notice`·`push_remote_*`·`push_crew_note`·`push_routine`·`push_crew_line`·`push_answer`) | `:2038` |
| `begin_turn` | `:2169` |
| `archive_and_clear` (일부러 비움) | `:2622` |

`persist`는 dirty 표시만 한다. 그 뒤 writer가 `flush_locked` `:2739` → `write_rows` `:2760`으로 **메모리의 줄로 파일 전체를 덮어쓴다.** 내린 대화에 tell 하나가 오면 12 MB 파일이 한 줄짜리가 된다. 지금도 로드 전의 키(예: 리모트 키가 `ensure_transcript` `remote.rs:1019`보다 먼저 쓰일 때)에 같은 위험이 숨어 있다.

**C2. `map.get_mut(key) else return`: 조용히 아무것도 안 한다. 상태 손실.**

`remove_row` `:989`, `set_text` `:1014`, `reshow_file` `:1103`, `update_secret_event` `:1688`, `set_secret` `:1715`, `set_choice` `:1744`, `close_choice_by_bot` `:1862`, `expect_echo` `:1945`, `set_kind_text` `:1976`, `set_approval` `:2069`, `drop_pending_approval` `:2102`, `set_queued` `:2128`, `cancel_expect` `:2153`, `end_turn_gen` `:2198`, `retract_assistant_tail` `:2216`, `set_codex_message` `:2270`, `set_pending_assistant` `:2305`, `on_pty_bytes` `:2373`, `copy_chat`의 dst `:241-247`.

예를 들어 `set_choice`(`daemon.rs` 17곳)가 내린 대화에서 그냥 돌아오면 카드 답이 사라진다. `remote.rs:1241,1319`의 `set_text`도 리모트 진행 줄을 잃는다.

**C3. 대화를 가로지르는 고침.** `resolve_choice` `:1764`(`daemon.rs:3081`, `remote.rs:573`)는 모든 대화에서 카드 id를 찾는다. `scrub` `:2636`(`secrets.rs:1311`)는 메모리에 있는 대화만 가린다.

**C4. 티커·봉인.** `flush_dirty_all` `:2458`, `maybe_seal_all` `:2492`, `seal_all_now` `:2502`, `maybe_seal` `:2516`, `seal_now` `:2545`. `Loaded`만 돌면 된다. `Parked`는 턴이 없다.

**C5. 생명주기.** `load_key` `:145`/`load_agent` `:186`(`daemon.rs:6023,8865`, `remote.rs:1027`), `unload_agent` `:196`, `drop_key` `:211`, `archive_and_clear` `:2611`.

## '먼저 읽어 들이기' 단일 경로

### 접근자 셋만 둔다

`CHATS`·`Slot`·`AgentChat` 생성을 `transcript/store.rs` 하위 모듈로 옮긴다. `chats()`와 `AgentChat::empty`는 그 모듈 밖에서 보이지 않게 한다. `transcript.rs`의 나머지 코드는 아래 셋으로만 대화를 만진다.

```rust
/// 줄이 필요한 모든 읽기·쓰기. 없으면 DISK 순서를 지켜 디스크에서 읽어 들이고 f를 부른다.
pub(super) fn with_loaded<R>(key: &str, f: impl FnOnce(&mut AgentChat) -> R) -> Option<R>;

/// 줄 없이 답할 수 있는 읽기. Parked면 그 값을, Loaded면 지금 값을 준다. 읽어 들이지 않는다.
pub(super) fn with_resident<R>(key: &str, f: impl FnOnce(Resident<'_>) -> R) -> Option<R>;
//   enum Resident<'a> { Loaded(&'a mut AgentChat), Parked(&'a Parked) }

/// 티커·봉인처럼 메모리에 있는 대화만 도는 것.
pub(super) fn for_each_loaded(f: impl FnMut(&str, &mut AgentChat));
```

`with_loaded`는 이렇게 돈다.

1. `chats` 잠금. `Loaded`면 `touched`를 갱신하고 `f`를 부른 뒤 끝낸다.
2. 아니면 잠금을 놓고 `disk()`를 잡는다. 순서는 DISK → chats이고, `load_key`·`drop_key`·`archive_and_clear`와 같다.
3. `chats`를 다시 잡아 확인한다. 그 사이 누가 읽어 들였으면 1로 간다. 그 사이 `drop_key`가 지웠으면 키가 없으니 4로 간다.
4. **chats 잠금 없이, DISK만 쥐고** 파일을 읽어 파싱한다. 파일이 없으면 빈 줄로 시작한다. 지금 `load_key`가 하는 일과 같다. 경로는 `Parked.path`, 없으면 `persist_path(key)`다.
5. `chats`를 잡고 `Loaded`로 넣는다. `Parked`였으면 `rev`·`turn_gen`·요약을 옮긴다. 단 파일의 len/mtime이 `Parked`에 적힌 것과 다르면 `Rows::new`로 새 rev를 받고 요약은 버린다.
6. `f`를 부른다.

`f` 안에서는 `with_loaded`를 다시 부르지 않는다. `std::sync::Mutex`는 재진입이 안 된다. 지금 함수들이 잠금을 쥔 채 다른 `transcript` 공개 함수를 부르지 않는 구조를 그대로 둔다. 디버그 빌드에서는 thread-local 깊이 카운터로 assert한다.

### 빈 대화를 만들 길을 하나로

- `AgentChat::empty()`는 `store` 안에서만, 4단계의 "파일 없음" 분기와 `archive_and_clear`(DISK를 쥔 채 파일을 비우는 같은 구간)에서만 쓴다. 바깥에서는 `AgentChat`을 만들 수 없게 필드를 비공개로 하고 생성자를 두지 않는다. 그러면 C1의 열 곳은 `with_loaded(key, |chat| …)`로 바뀌는 수밖에 없고, `or_insert_with`는 컴파일되지 않는다.
- 읽기 전용 쿼리가 파일 없는 키를 만나면(예: 모르는 id의 `summary`) 맵에 넣지 않고 기본값을 돌려준다. 지금처럼 맵이 지저분해지지 않는다. 이 동작은 `with_resident`가 `None`을 돌려주는 것으로 표현한다.
- `messages()`는 `with_loaded(key, |c| c.messages.clone())`가 된다. A의 호출자 시그니처는 그대로다. 덤으로 `choice_by_message`처럼 한 줄만 찾는 곳은 클로저 안에서 찾게 바꿔 12 MB 복제를 없앨 수 있다. 같은 PR에서 하지 않아도 된다.

### 대량 읽기는 메모리에 올리지 않는다

`all_messages`(검색, `ask_images`)와 `List|Subscribe`(`daemon.rs:6974`)는 `for_each_message(|key, &ChatMessage|)`로 바꾼다. 이 함수는 `Loaded`는 잠금 아래서, `Parked`는 파일을 한 줄씩 읽어서 넘긴다. 파일은 `write_rows`가 임시 파일 + rename으로 쓰므로 DISK 없이 읽어도 반쪽을 보지 않는다. 검색 한 번이 61개 대화를 모두 메모리에 올리는 일이 없다. `ask_images.rs:560-581`의 "보관한 그룹은 디스크에만" 분기는 이 함수로 합친다.

### 내리기: writer와 dirty 목록

`park(key)` (`park_idle`이 키마다 부름):

1. `disk()`를 잡는다. 지금 쓰는 중인 writer는 여기서 기다린다.
2. `flush_locked(key)`. dirty였으면 지금 줄을 쓴다.
3. `chats`를 잡는다. **다시 확인한다.** `Loaded`인지, 쉬는 대화 조건 1·2·3을 만족하는지, **dirty 목록에 key가 없는지**. `persist`는 chats 잠금을 쥔 채 dirty에 넣는다(`:2697`). 그래서 2와 3 사이에 들어온 쓰기는 여기서 반드시 보이고, 보이면 그만둔다.
4. 요약 두 언어와 `card_ids`를 만들고 파일 len/mtime을 읽은 뒤 `Slot::Parked`로 바꾼다. 줄 `Vec`의 해제는 chats 잠금을 놓은 뒤에 한다. 12 MB 대화의 drop은 ~1~2ms다.

불변식: **`Parked`는 dirty가 아니다.** writer의 `flush_locked`가 `Parked` 키를 만나면 지금처럼 아무것도 쓰지 않고 넘어간다(`map.get`이 `Loaded`만 돌려줌). 디버그 빌드에서는 assert한다.

`unload_agent`(그룹 보관)는 지금처럼 키를 아예 지운다. 봇이 데몬을 떠나기 때문이다. `drop_key`는 `Loaded`/`Parked` 둘 다 지운다. `archive_and_clear`는 `Parked`여도 파일이 최신이므로 그대로 복사하고 빈 `Loaded`로 바꾼다.

### 대화를 가로지르는 카드

- `choice_by_id`, `resolve_choice`: `Loaded`는 지금처럼 찾는다. `Parked`는 `card_ids`에 그 id가 있는 대화만 `with_loaded`로 올려서 찾는다. 닫힌 카드에 늦게 온 `crew answer`나 리모트 답(`remote.rs:573`)이 "카드 없음"으로 바뀌지 않는다.
- `snoozed_choices`, `held_choices`: 조건 2 때문에 `Loaded`만 보면 된다.
- `scrub`: 1회용 시크릿은 그 턴의 봇에게만 있다. 턴 중인 대화는 `Loaded`다. 디스크에는 `write_rows`가 `secrets::active()`일 때 이미 가려서 썼다. 그래서 `Parked`는 볼 필요가 없다. 주석으로 남긴다.

### 리모트 키

`remote::ensure_transcript` `remote.rs:1019`의 `LOADED` 집합은 "한 번 읽었으면 계속 메모리에 있다"는 가정이다. 내리기와 맞지 않으므로 지운다. `with_loaded`가 첫 접근에서 읽는다.

### 바뀐 줄부터 저장하게 되면 (#580)

- **손실 양상이 바뀌지만 위험은 그대로다.** 지금은 `or_insert_with(empty)` 뒤 저장이 파일을 한 줄로 **덮어써서** 바로 드러난다. append-only라면 그 한 줄이 기존 파일 끝에 **붙어서** 파일은 멀쩡해 보인다. 하지만 메모리의 대화는 한 줄짜리다. 창은 한 줄만 보이고, 요약이 틀리고, 다음 전체 다시 쓰기(압축이나 제자리 고침)에서 파일이 잘린다. 더 늦게, 더 찾기 어렵게 터진다. 그래서 단일 경로는 append-only와 상관없이 필요하다.
- append-only가 대화마다 "파일에 이미 쓴 줄 수/바이트"(예: `saved_len`)를 들고 있다면 이렇게 맞춘다. 내릴 때는 `flush_locked` 뒤 `saved_len == len`이어야 하고, 다시 읽을 때는 `saved_len = 파싱한 줄 수`로 시작한다. 제자리 고침을 "같은 id의 새 레코드 덧붙이기"로 저장한다면, 다시 읽는 파서도 부팅과 같은 "마지막 레코드가 이김" 접기를 해야 한다. 이 파서를 `store`의 읽기 하나로 공유한다.
- 내리기 비용이 줄어든다. 지금은 `unload_agent`가 깨끗한 대화도 12 MB를 통째로 다시 쓰지만, `park`는 dirty일 때만 쓰고 append-only면 꼬리만 쓴다.
- 순서: 단일 경로(1단계)를 먼저 넣으면 append-only PR이 `store` 하나만 고치면 된다. 반대 순서여도 1단계가 append PR의 저장 지점을 그대로 감싸면 된다.

## 위험

| 위험 | 어떻게 막나 |
| --- | --- |
| 내린 대화에 쓰기 → 파일이 덮이거나 줄이 사라짐 (C1, C2) | 단일 경로, `AgentChat` 생성자 비공개. 테스트에서 C1·C2의 모든 공개 함수를 내린 대화에 한 번씩 부른다 |
| 내리기와 들어오는 이벤트가 겹침 | DISK → flush → chats 잠금 안에서 dirty 재확인(위 3단계). `with_loaded`는 DISK를 잡고 다시 확인한다. 스트레스 테스트로 확인 |
| 턴 도중 내림 | 조건 1을 chats 잠금 안에서 확인 + 데몬 상태 확인. 늦게 끝난 턴 스레드는 `turn_gen`이 남아 있어 새 턴을 닫지 못한다 |
| 다시 읽기 지연 | 12 MB 파일(10,652줄) 파싱 실측 22~23ms(warm), 첫 회 38ms. 7.5 MB는 12ms. `serde_json::Value`로 쟀고 release 빌드다. `ChatMessage`로 받으면 비슷하거나 빠르다고 보지만 1단계에서 `roster_bench` 같은 `#[ignore]` 벤치로 다시 잰다. 디스크 캐시가 식었으면 수십 ms가 더 든다. 창이 쉬던 대화를 처음 열 때 첫 페이지가 그만큼 늦다. 100ms 안쪽이라 받아들인다. 파싱은 chats 잠금 밖에서 하므로 봇 목록과 다른 봇의 출력은 기다리지 않는다. 다만 DISK를 쥐고 있으니 writer는 그동안 기다린다 |
| 창 폴링의 `unchanged` | `rev_token`(poll-unchanged 브랜치)은 `boot-rev`다. `Parked`가 `rev`를 들고 있다가 다시 읽을 때 그대로 쓰므로, 내리기 전의 토큰이 다시 읽은 뒤에도 `unchanged`를 받는다. 내려 있는 동안 파일을 바꾸는 길은 없다(모든 쓰기가 먼저 읽어 들임). 밖에서 파일을 고친 경우는 len/mtime 비교가 새 rev로 돌린다. 새 rev는 언제나 안전한 쪽이다(창이 페이지 하나를 더 받을 뿐) |
| 요약이 낡음 | `Parked`는 요약을 두 언어로 들고 있어 언어를 바꿔도 61개를 다시 읽지 않는다. 미룬 카드가 있는 대화는 내리지 않으므로 `until` 만료도 없다 |
| 휴대폰·리모트 | 휴대폰은 같은 `get_messages_page` 경로라 따로 할 일이 없다. 앱이 백그라운드에 가면 폴링이 멈추고, N분 뒤 내려가고, 다시 열면 읽힌다. 리모트 봇 대화는 `ensure_transcript`를 지우고 단일 경로로 합친다. 진행 중인 job이 있는 리모트 키는 `daemon_may_park`이 막는다 |
| 대량 읽기가 모두를 올림 | `for_each_message`가 `Parked`는 디스크에서 흘려 읽는다. 보관함의 `get_messages`(팀원 대화)는 올라가지만 N분 뒤 다시 내려간다 |
| 할당자가 메모리를 안 돌려줌 | 3단계에서 footprint를 잰다. 덜 줄면 내린 직후 `malloc_zone_pressure_relief(NULL, 0)`를 한 번 부르는 안을 검토한다 |
| 모두 올라 있다고 가정하는 테스트 | 자동 정리는 데몬 티커에서만 돈다. 테스트는 `park`/`park_idle`을 명시적으로 부를 때만 내린다. `paths::testing::with_home`은 `CREW_HOME`을 전역으로 바꾸므로 `Parked.path`가 원래 파일을 기억한다. 테스트 키는 지금처럼 `unique()`로 만든다 |

## 테스트 계획

모두 `paths::testing::with_home`으로 격리한 `CREW_HOME`에서 돈다(실제 홈에 transcript가 쌓이지 않게).

**`transcript.rs` 단위 테스트**

1. `a_parked_chat_comes_back_whole`: 줄 N개 → `flush` → `park` → `summary`·`has_pending_choice`·`last_ts`는 읽어 들이지 않고 답한다(테스트 전용 `is_loaded(key)`로 확인) → `messages`가 전과 같다. rev도 같다.
2. `a_write_to_a_parked_chat_keeps_the_file`: 표 하나로 C1의 공개 진입점 `push_user`, `push_user_as`, `push_system`, `push_notice`, `push_tool`, `push_subagent`, `push_file`, `push_handoff`, `push_progress`, `push_remote_reply`, `push_crew_note`, `push_compact_note`, `attach_choice`(call_id 포함, `pin_ask_tool` 경로), `attach_secret`, `push_secret_event`, `set_peer`+`begin_turn`을 돈다. 각각 내린 대화에 부르고 `flush`한 뒤 **파일 줄 수 = N+1**, 앞 N줄이 그대로인지 본다. 이 설계의 회귀 테스트다.
3. `a_change_to_a_parked_chat_lands`: C2의 `set_choice`, `set_queued`, `set_text`, `remove_row`, `set_approval`, `set_kind_text`, `update_secret_event`, `close_choice_by_bot`를 내린 대화의 기존 줄에 적용하고, 메모리와 파일에 모두 반영됐는지 본다.
4. `a_busy_chat_stays`: `pending_idx`, `hold`, `queued` 줄, `Pending` 카드, 미룬 카드, `Held` 카드, `Pending` 승인, dirty, 최근 `touched` 각각에서 `park`가 거절한다.
5. `a_card_in_a_parked_chat_is_found`: 닫힌 카드가 있는 대화를 내린 뒤 `choice_by_id`, `resolve_choice`가 찾고, 다른 내린 대화는 올라오지 않는다.
6. `a_removed_parked_chat_stays_removed`: 기존 `a_removed_chat_is_not_written_back` `:3148`의 `Parked` 판. `drop_agent` 뒤 쓰기가 옛 파일을 되살리지 않는다.
7. `a_poll_survives_park`: poll-unchanged의 `a_page_the_asker_holds_comes_back_unchanged`를 늘린다. 페이지 → `park` → 같은 토큰으로 `unchanged`. 파일을 밖에서 고치면 `unchanged`가 아니다.
8. `search_reads_parked_chats`: 내린 대화에만 있는 단어를 `search_corpus`가 찾고, 찾은 뒤에도 `is_loaded`가 false다.

**스트레스 테스트 (`a_park_racing_writes_loses_nothing`)**

- 키 8개, 쓰기 스레드 6개가 각자 무작위 키에 `push_user`(고유 텍스트)와 가끔 `set_queued`/`set_text`를 2,000번 한다.
- 정리 스레드 하나가 `IDLE=0`으로 `park_idle`을 쉬지 않고 돈다. 읽기 스레드 하나가 `messages_page`와 `summary`를 돈다.
- 끝나면 `flush` → 키마다 **파일의 줄 = 메모리의 줄 = 보낸 텍스트 집합**인지(빠짐·중복 없음, 키 안의 순서 보존) 보고, 마지막 `set_text` 값이 남았는지 본다. 같은 테스트에 `drop_agent`를 섞은 변형을 하나 더 둔다.
- 디버그에서 1~2초 안에 끝나는 크기로 맞추고 `#[ignore]` 없이 늘 돌린다. 더 큰 반복판은 `#[ignore]`로 둔다.

**데몬 테스트**

- 부팅(4단계 뒤): 봇 3개의 파일을 써 두고 `restore_transcripts` → `list_agents`의 preview/asking이 맞고 쉬는 대화는 `is_loaded`가 false다. 대기 줄(`queued`)이 있는 봇은 `restore_waiting`이 처리하고 올라 있다.
- tell이 내린 봇에게 감: `tell_fyi`/`deliver` 경로 뒤 파일이 온전하다.

**메모리 측정**

- 실제 크기 데이터는 사용자 transcript 사본 `agents.json`, `groups.json`, `transcripts/`만 임시 홈에 복사해서 쓴다. `cli-sessions`, 대기 파일, inbox는 **복사하지 않는다.** 복사한 데몬이 진짜 CLI 턴을 이어 돌리면 안 된다. 더 안전하게는 봇 `cmd`를 `true`로 바꾼 `agents.json`을 쓴다.
- `CREW_HOME=/tmp/crew-mem crew daemon`으로 띄우고, 각 시점에 `footprint <pid>`(Physical footprint), `vmmap --summary <pid>`(MALLOC 영역), `ps -o rss= -p <pid>`를 적는다.
  1. main 빌드 부팅 직후 (기준선. 실측 ~601 MB)
  2. 이 변경 부팅 직후 (4단계 전에는 1과 같아야 함)
  3. 자동 정리 한 바퀴 뒤 (`IDLE`을 환경 변수로 줄인 테스트 빌드)
  4. 큰 대화 7개를 창에서 연 뒤
  5. 3 상태에서 검색 한 번 뒤 (올라가지 않아야 함)
- 프로세스 밖 변수를 빼려면 `#[ignore] fn park_memory_bench`도 둔다. `CREW_BENCH_TRANSCRIPTS` 디렉터리의 파일을 `load_agent`로 다 올리고 RSS를 적은 뒤, 모두 `park`하고 RSS를 다시 적는다. `roster_bench` `:3169`와 같은 모양이다.
- 결과 표는 3단계 PR 본문에 남긴다.

## 단계

| PR | 내용 | 동작 변화 |
| --- | --- | --- |
| 1 | `transcript/store.rs`: `Slot`(지금은 `Loaded`만), `with_loaded`/`with_resident`/`for_each_loaded`, `AgentChat` 생성자 비공개. C1·C2·B의 모든 함수 변환. `remote::ensure_transcript` 제거. 테스트 2·3의 "로드 안 된 키 + 파일 있음" 판(지금 숨은 위험의 회귀 테스트), 파싱 벤치 | 없음. 로드 전 키에 쓰면 파일을 먼저 읽는다(버그 수정) |
| 2 | `Parked`, `park`/`park_idle`, dirty 재확인, `card_ids` 기반 카드 찾기, `for_each_message`로 검색·`ask_images`·`List` 교체, rev 보존. 테스트 1~8 + 스트레스. 자동 정리는 아직 없음 | 없음(명시적으로 부를 때만 내림) |
| 3 | 데몬 티커에서 60초마다 `park_idle(10분, daemon_may_park)`, `touched` 갱신, 내림/올림 횟수 로그 한 줄. 메모리 측정 결과를 PR 본문에 | 쉬는 대화가 내려감 |
| 4 | 게으른 부팅: 봇마다 읽기 → 그 봇의 `restore_waiting` → 쉬면 바로 `park`. 부팅 정점이 "전체"에서 "가장 큰 파일 하나"로 | 부팅 메모리 정점 감소 |
| 5 (선택) | 3의 실측을 보고, 올라 있는 대화의 추정 바이트(파일 크기 × 2.5) 상한을 둔다. 넘으면 `touched`가 가장 오래된, 조건 1·2를 만족하는 대화부터 내림. 열린 창의 대화(최근 10초 안에 읽힘)는 제외 | 최악의 경우에도 상한 |

1단계는 순수 리팩터라 리뷰 부담이 가장 크고 위험은 가장 작다. 2단계는 `poll-unchanged`(rev 토큰)와 append-only 저장 중 먼저 들어간 것 위에 올린다.
