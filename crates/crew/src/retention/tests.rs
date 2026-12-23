use super::*;
use crate::paths::testing::with_home;
use crate::protocol::{
    ApprovalState, ChoiceCard, ChoiceState, ChatMessage, Role, SecretCard, SecretCardState,
};

const NOW: u64 = 1_800_000_000_000; // 2027-01-15

fn row(id: &str, ts: u64) -> ChatMessage {
    ChatMessage {
        id: id.into(),
        role: Role::Assistant,
        from: "bot".into(),
        text: format!("line {id}"),
        ts,
        queued: false,
        peer: None,
        kind: None,
        approval: None,
        choice: None,
        secret: None,
        secret_event: None,
        mention: false,
        answer: false,
        sub: None,
    }
}

fn card(state: ChoiceState, delivery: Option<AnswerDelivery>) -> Box<ChoiceCard> {
    let mut card: ChoiceCard = serde_json::from_value(serde_json::json!({
        "id": "ask-1",
        "questions": [{ "question": "어느 쪽으로 할까요?", "options": [] }],
    }))
    .unwrap();
    card.state = state;
    card.delivery = delivery;
    Box::new(card)
}

fn secret(state: SecretCardState) -> Box<SecretCard> {
    let mut card: SecretCard = serde_json::from_value(serde_json::json!({
        "id": "s-1", "fields": [], "scope": "bot",
    }))
    .unwrap();
    card.state = state;
    Box::new(card)
}

/// `key`'s file written with `rows`, as an earlier run left it.
fn write_chat(key: &str, rows: &[ChatMessage]) {
    let path = paths::transcript_path(key);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text: String = rows.iter().map(|m| serde_json::to_string(m).unwrap() + "\n").collect();
    std::fs::write(path, text).unwrap();
    crate::transcript::forget_for_test(key);
}

fn file_ids(key: &str) -> Vec<String> {
    std::fs::read_to_string(paths::transcript_path(key))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<ChatMessage>(line).unwrap().id)
        .collect()
}

fn days(n: u64) -> u64 {
    NOW - n * DAY
}

#[test]
fn a_row_goes_only_once_older_than_kept_and_with_nothing_waiting_on_it() {
    let cutoff = Keep::Days(30).cutoff(NOW).unwrap();
    assert_eq!(cutoff, days(30));
    assert!(expired(&row("a", cutoff - 1), cutoff));
    assert!(!expired(&row("a", cutoff), cutoff), "exactly 30 days old stays");
    // No believable time.
    assert!(!expired(&row("a", 0), cutoff));
    assert!(!expired(&row("a", FIRST_DAY - 1), cutoff));
    assert!(!expired(&row("a", NOW + 400 * DAY), cutoff));

    let old = days(90);
    let with = |change: fn(&mut ChatMessage)| {
        let mut m = row("a", old);
        change(&mut m);
        expired(&m, cutoff)
    };
    assert!(!with(|m| m.choice = Some(card(ChoiceState::Pending, None))), "a question waiting");
    assert!(with(|m| m.choice = Some(card(ChoiceState::Answered, Some(AnswerDelivery::Read)))));
    assert!(with(|m| m.choice = Some(card(ChoiceState::Closed, None))));
    assert!(!with(|m| m.choice = Some(card(ChoiceState::Answered, Some(AnswerDelivery::Held)))));
    assert!(!with(|m| m.choice = Some(card(ChoiceState::Answered, Some(AnswerDelivery::Queued)))));
    assert!(!with(|m| m.secret = Some(secret(SecretCardState::Pending))));
    assert!(with(|m| m.secret = Some(secret(SecretCardState::Saved))));
    assert!(!with(|m| m.approval = Some(ApprovalState::Pending)));
    assert!(!with(|m| m.queued = true), "not sent yet");
}

#[test]
fn a_missing_setting_keeps_thirty_days_and_one_that_cannot_be_read_keeps_all() {
    with_home("retain-setting", || {
        assert_eq!(setting(), Some(Keep::Days(30)));
        set(Keep::Days(7)).unwrap();
        assert_eq!(setting(), Some(Keep::Days(7)));
        set(Keep::Forever).unwrap();
        assert_eq!(setting(), Some(Keep::Forever));
        for raw in ["", "banana", "0", "31", "-7", "30d"] {
            std::fs::write(setting_path(), raw).unwrap();
            assert_eq!(setting(), None, "{raw:?}");
        }
        std::fs::remove_file(setting_path()).unwrap();
        std::fs::create_dir(setting_path()).unwrap();
        assert_eq!(setting(), None);

        write_chat("retain-unread", &[row("old", days(400))]);
        let done = round(&["retain-unread".into()], |_| false, NOW);
        assert!(done.removed.is_empty());
        assert_eq!(file_ids("retain-unread"), ["old"]);
    });
}

#[test]
fn a_clock_that_jumps_ahead_removes_nothing_until_it_has_held_for_a_day() {
    let mut state = State::default();
    let newest = || days(1);
    // The first look, with recent rows: believed.
    assert!(believe(&mut state, NOW, newest));
    // A month on, with nothing looking in between: held.
    let jumped = NOW + 40 * DAY;
    assert!(!believe(&mut state, jumped, newest));
    assert!(!believe(&mut state, jumped + HOLD - 1, newest));
    assert_eq!(state.checked, NOW);
    assert!(believe(&mut state, jumped + HOLD, newest));
    assert_eq!((state.checked, state.held_since), (jumped + HOLD, None));

    // A wrong clock put right before the day is out: nothing came of it.
    let mut state = State { checked: NOW, ..State::default() };
    assert!(!believe(&mut state, NOW + 400 * DAY, newest));
    assert!(believe(&mut state, NOW + HOUR, newest));
    assert_eq!(state.held_since, None);
    // Jumping again starts the day over.
    assert!(!believe(&mut state, NOW + 400 * DAY, newest));
    assert_eq!(state.held_since, Some(NOW + 400 * DAY));

    // A clock behind the last look is believed: it removes less.
    let mut state = State { checked: NOW, ..State::default() };
    assert!(believe(&mut state, days(100), newest));

    // Before any look, a clock months past the newest row is held too.
    let mut state = State::default();
    assert!(!believe(&mut state, NOW, || days(200)));
    let mut state = State::default();
    assert!(believe(&mut state, NOW, || days(20)));
    let mut state = State::default();
    assert!(believe(&mut state, NOW, || 0), "no rows at all");
}

#[test]
fn a_round_takes_old_rows_from_loaded_and_parked_chats() {
    with_home("retain-round", || {
        let mut waiting = row("ask", days(100));
        waiting.choice = Some(card(ChoiceState::Pending, None));
        let rows = [row("old", days(45)), waiting, row("edge", days(30)), row("new", days(2))];
        write_chat("retain-parked", &rows);
        write_chat("retain-loaded", &rows);
        write_chat("retain-fresh", &[row("new", days(2))]);
        crate::transcript::restore_agent("retain-parked");
        let page = |key| crate::transcript::messages_page(key, None, None, 50, None, None, None).unwrap();
        let before = page("retain-loaded");
        assert_eq!(before.total, 4);
        let keys: Vec<String> = ["retain-parked", "retain-loaded", "retain-fresh"].map(String::from).into();

        assert_eq!(preview(&keys, Keep::Days(30), NOW), (2, 2));
        assert_eq!(preview(&keys, Keep::Days(1), NOW), (7, 3));
        assert_eq!(preview(&keys, Keep::Forever, NOW), (0, 0));

        let done = round(&keys, |_| false, NOW);
        assert_eq!(done.removed, [("retain-parked".into(), 1), ("retain-loaded".into(), 1)]);
        for key in ["retain-parked", "retain-loaded"] {
            assert_eq!(file_ids(key), ["ask", "edge", "new"], "{key}");
            assert_eq!(cut_of(key), days(30));
        }
        assert_eq!(cut_of("retain-fresh"), 0);
        // A window holding the rows before is told they changed.
        let after = crate::transcript::messages_page("retain-loaded", None, None, 50, None, None, Some(&before.rev)).unwrap();
        assert!(!after.unchanged);
        assert_eq!(after.total, 3);
        // Kept across a restart.
        assert_eq!(cut_of("retain-parked"), days(30));
    });
}

#[test]
fn a_busy_bot_waits_and_forever_removes_nothing() {
    with_home("retain-busy", || {
        // `set` reads the real clock, so this one does too.
        let now = now_ms();
        write_chat("retain-busy", &[row("old", now - 45 * DAY), row("new", now - DAY)]);
        let keys = vec!["retain-busy".to_string()];
        let done = round(&keys, |_| true, now);
        assert!(done.removed.is_empty());
        assert_eq!(done.busy, ["retain-busy"]);
        assert_eq!(file_ids("retain-busy"), ["old", "new"]);

        set(Keep::Forever).unwrap();
        assert!(round(&keys, |_| false, now_ms()).removed.is_empty());
        assert_eq!(file_ids("retain-busy"), ["old", "new"]);

        set(Keep::Days(30)).unwrap();
        // A turn open in it: left for later.
        crate::transcript::begin_turn("retain-busy");
        let done = round(&keys, |_| false, now_ms());
        assert_eq!(done.busy, ["retain-busy"]);
        assert!(done.removed.is_empty());
    });
}

#[test]
fn a_save_that_fails_leaves_the_file_whole_and_the_next_round_takes_the_rows() {
    with_home("retain-crash", || {
        write_chat("retain-crash", &[row("old", days(45)), row("new", days(1))]);
        // A save cut short leaves its temporary file beside the chat.
        let path = paths::transcript_path("retain-crash");
        std::fs::write(format!("{}.tmp", path.display()), "{\"id\":\"half").unwrap();
        let keys = vec!["retain-crash".to_string()];
        {
            let _fails = crate::transcript::fail_saves(&path);
            round(&keys, |_| false, NOW);
            assert_eq!(file_ids("retain-crash"), ["old", "new"]);
        }
        // Stopped here: what a restart reads is the file, whole.
        crate::transcript::forget_for_test("retain-crash");
        let done = round(&keys, |_| false, NOW + HOUR);
        assert_eq!(done.removed, [("retain-crash".into(), 1)]);
        assert_eq!(file_ids("retain-crash"), ["new"]);
    });
}

#[test]
fn the_archive_drops_what_went_but_keeps_pins() {
    with_home("retain-archive", || {
        let say = |id: &str, ts: u64, text: &str| ChatMessage { text: text.into(), ..row(id, ts) };
        write_chat(
            "retain-arch",
            &[
                say("a", days(45), "https://github.com/im-ian/crew/pull/1"),
                say("b", days(44), "https://github.com/im-ian/crew/pull/2"),
                say("c", days(43), "https://github.com/im-ian/crew/pull/3"),
                say("d", days(1), "다시: https://github.com/im-ian/crew/pull/3"),
            ],
        );
        crate::archive_index::ensure_built("retain-arch");
        crate::pins::set("retain-arch", "https://github.com/im-ian/crew/pull/2", true).unwrap();

        round(&["retain-arch".into()], |_| false, NOW);

        let page = crate::archive_index::items(&crate::archive_index::Ask {
            agent: "retain-arch".into(),
            tab: "links".into(),
            limit: 50,
            ..Default::default()
        });
        let mut shown: Vec<(String, String)> =
            page.items.iter().chain(&page.pinned).map(|i| (i.key.rsplit('/').next().unwrap().to_string(), i.msg_id.clone())).collect();
        shown.sort();
        assert_eq!(shown, [("2".into(), "b".into()), ("3".into(), "d".into())]);
    });
}

#[test]
fn a_big_chat_is_cut_quickly() {
    with_home("retain-big", || {
        let rows: Vec<ChatMessage> = (0..50_000u64)
            .map(|i| ChatMessage {
                text: "긴 대화의 한 줄이에요. ".repeat(20),
                ..row(&format!("m{i}"), NOW - (50_000 - i) * 3 * 60 * 1000)
            })
            .collect();
        write_chat("retain-big", &rows);
        crate::transcript::restore_agent("retain-big");
        let size = std::fs::metadata(paths::transcript_path("retain-big")).unwrap().len();
        let started = Instant::now();
        let done = round(&["retain-big".into()], |_| false, NOW);
        let took = started.elapsed();
        let gone = done.removed[0].1;
        eprintln!("retention: {gone} of 50000 rows, {} MB, in {took:?}", size / 1_000_000);
        assert_eq!(gone, 50_000 - 14_400);
        assert_eq!(file_ids("retain-big").len(), 14_400);
        assert!(took < Duration::from_secs(20), "{took:?}");
    });
}
