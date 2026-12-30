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
        skills: Default::default(),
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

/// The user's pick as the window makes it: the preview's cutoff sent back.
fn pick(keep: Keep, keys: &[String], now: u64) {
    let cutoff = preview(keys, keep, now).cutoff;
    set(keep, Some(cutoff), keys, now).unwrap();
}

/// Thirty days picked in an earlier run: the automatic rounds remove.
fn keeps_thirty() {
    paths::ensure_home().unwrap();
    std::fs::write(setting_path(), "30").unwrap();
}

/// The clock last taken as right at `at`.
fn looked(at: u64) {
    update_state(|state| *state = State { checked: at, ..State::default() }).unwrap();
}

fn saved_state() -> State {
    state().as_ref().unwrap().1.clone()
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
fn a_missing_setting_keeps_all_and_so_does_one_that_cannot_be_read() {
    with_home("retain-setting", || {
        assert_eq!(setting(), Some(Keep::Forever));
        pick(Keep::Days(7), &[], NOW);
        assert_eq!(setting(), Some(Keep::Days(7)));
        set(Keep::Forever, None, &[], NOW).unwrap();
        assert_eq!(setting(), Some(Keep::Forever));
        for raw in ["", "banana", "0", "31", "-7", "30d"] {
            std::fs::write(setting_path(), raw).unwrap();
            assert_eq!(setting(), None, "{raw:?}");
        }
        std::fs::remove_file(setting_path()).unwrap();
        std::fs::create_dir(setting_path()).unwrap();
        assert_eq!(setting(), None);

        write_chat("retain-unread", &[row("old", days(400))]);
        let done = round(&["retain-unread".into()], |_| Chat::Free, NOW);
        assert!(done.removed.is_empty());
        assert_eq!(file_ids("retain-unread"), ["old"]);
    });
}

#[test]
fn with_nothing_picked_no_round_removes_a_line() {
    with_home("retain-default", || {
        write_chat("retain-default", &[row("old", days(400)), row("new", days(1))]);
        let keys = vec!["retain-default".to_string()];
        let mut looks = Looks::default();
        assert!(!look_until(&mut looks, &keys, NOW, NOW + 2 * DAY));
        assert_eq!(file_ids("retain-default"), ["old", "new"]);
        assert!(!setting_path().exists(), "a round picks nothing");
    });
}

#[test]
fn a_first_pick_of_days_says_what_goes_and_needs_that_cutoff() {
    with_home("retain-first-pick", || {
        write_chat("retain-first-pick", &[row("old", days(45)), row("new", days(1))]);
        let keys = vec!["retain-first-pick".to_string()];
        let found = preview(&keys, Keep::Days(30), NOW);
        assert_eq!((found.rows, found.chats), (1, 1));
        assert!(set(Keep::Days(30), None, &keys, NOW).is_err());
        assert_eq!(setting(), Some(Keep::Forever));
        set(Keep::Days(30), Some(found.cutoff), &keys, NOW).unwrap();
        assert_eq!(setting(), Some(Keep::Days(30)));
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
        keeps_thirty();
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

        assert_eq!(preview(&keys, Keep::Days(30), NOW), Preview { rows: 2, chats: 2, cutoff: days(30) });
        assert_eq!(preview(&keys, Keep::Days(1), NOW), Preview { rows: 7, chats: 3, cutoff: days(1) });
        assert_eq!(preview(&keys, Keep::Forever, NOW), Preview { rows: 0, chats: 0, cutoff: 0 });

        let done = round(&keys, |_| Chat::Free, NOW);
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
        keeps_thirty();
        write_chat("retain-busy", &[row("old", days(45)), row("new", days(1))]);
        let keys = vec!["retain-busy".to_string()];
        let done = round(&keys, |_| Chat::Busy, NOW);
        assert!(done.removed.is_empty());
        assert_eq!(done.busy, ["retain-busy"]);
        assert_eq!(file_ids("retain-busy"), ["old", "new"]);

        set(Keep::Forever, None, &keys, NOW).unwrap();
        assert!(round(&keys, |_| Chat::Free, NOW).removed.is_empty());
        assert_eq!(file_ids("retain-busy"), ["old", "new"]);

        pick(Keep::Days(30), &keys, NOW);
        // A turn open in it: left for later.
        crate::transcript::begin_turn("retain-busy");
        let done = round(&keys, |_| Chat::Free, NOW);
        assert_eq!(done.busy, ["retain-busy"]);
        assert!(done.removed.is_empty());
        // What was confirmed waits for it too.
        assert_eq!(saved_state().asked.unwrap().left.len(), 1);
    });
}

#[test]
fn a_save_that_fails_leaves_the_file_whole_and_the_next_round_takes_the_rows() {
    with_home("retain-crash", || {
        keeps_thirty();
        write_chat("retain-crash", &[row("old", days(45)), row("new", days(1))]);
        // A save cut short leaves its temporary file beside the chat.
        let path = paths::transcript_path("retain-crash");
        std::fs::write(format!("{}.tmp", path.display()), "{\"id\":\"half").unwrap();
        let keys = vec!["retain-crash".to_string()];
        {
            let _fails = crate::transcript::fail_saves(&path);
            round(&keys, |_| Chat::Free, NOW);
            assert_eq!(file_ids("retain-crash"), ["old", "new"]);
        }
        // Stopped here: what a restart reads is the file, whole.
        crate::transcript::forget_for_test("retain-crash");
        let done = round(&keys, |_| Chat::Free, NOW + HOUR);
        assert_eq!(done.removed, [("retain-crash".into(), 1)]);
        assert_eq!(file_ids("retain-crash"), ["new"]);
    });
}

#[test]
fn the_archive_drops_what_went_but_keeps_pins() {
    with_home("retain-archive", || {
        keeps_thirty();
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

        round(&["retain-arch".into()], |_| Chat::Free, NOW);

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
        // Its writer thread saves a moment later, into the next test's home.
        crate::archive_index::forget("retain-arch");
    });
}

#[test]
fn a_big_chat_is_cut_quickly() {
    with_home("retain-big", || {
        keeps_thirty();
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
        let done = round(&["retain-big".into()], |_| Chat::Free, NOW);
        let took = started.elapsed();
        let gone = done.removed[0].1;
        eprintln!("retention: {gone} of 50000 rows, {} MB, in {took:?}", size / 1_000_000);
        assert_eq!(gone, 50_000 - 14_400);
        assert_eq!(file_ids("retain-big").len(), 14_400);
        assert!(took < Duration::from_secs(20), "{took:?}");
    });
}

#[test]
fn a_clock_that_moves_again_while_held_starts_the_day_over() {
    let mut state = State { checked: NOW, ..State::default() };
    assert!(!believe(&mut state, NOW + 10 * DAY, || 0));
    // Two days on by its own account, a moment later: not a day of waiting.
    assert!(!believe(&mut state, NOW + 12 * DAY, || 0));
    assert_eq!(state.held_since, Some(NOW + 12 * DAY));
    // Back by more than a day is a move too.
    assert!(!believe(&mut state, NOW + 10 * DAY, || 0));
    assert_eq!(state.held_since, Some(NOW + 10 * DAY));
    // A day, looked at along the way.
    assert!(!believe(&mut state, NOW + 10 * DAY + 12 * HOUR, || 0));
    assert!(believe(&mut state, NOW + 11 * DAY, || 0));
}

#[test]
fn a_longer_time_picked_while_held_releases_nothing() {
    with_home("retain-lengthen", || {
        keeps_thirty();
        write_chat("retain-lengthen", &[row("old", days(100))]);
        let keys = vec!["retain-lengthen".to_string()];
        looked(NOW);
        assert!(round(&keys, |_| Chat::Free, NOW + 10 * DAY).held);
        for keep in [Keep::Days(90), Keep::Forever] {
            set(keep, None, &keys, NOW + 10 * DAY).unwrap();
            let state = saved_state();
            assert_eq!((state.checked, state.held_since), (NOW, Some(NOW + 10 * DAY)), "{keep:?}");
            assert!(round(&keys, |_| Chat::Free, NOW + 10 * DAY + HOUR).removed.is_empty(), "{keep:?}");
        }
        assert_eq!(file_ids("retain-lengthen"), ["old"]);
    });
}

#[test]
fn a_confirmation_removes_what_was_counted_whatever_the_clock_says_later() {
    with_home("retain-confirm", || {
        write_chat("retain-confirm", &[row("old", days(10)), row("new", days(6))]);
        let keys = vec!["retain-confirm".to_string()];
        looked(NOW);
        let found = preview(&keys, Keep::Days(7), NOW);
        assert_eq!(found.rows, 1);
        // The clock moves a year on before the answer.
        let later = NOW + 400 * DAY;
        set(Keep::Days(7), Some(found.cutoff), &keys, later).unwrap();
        let done = round(&keys, |_| Chat::Free, later);
        assert_eq!(done.removed, [("retain-confirm".into(), 1)]);
        assert_eq!(file_ids("retain-confirm"), ["new"]);
        assert_eq!(cut_of("retain-confirm"), found.cutoff);
        // The clock is no more trusted for it.
        assert!(done.held);
        let state = saved_state();
        assert_eq!((state.checked, state.asked), (NOW, None));
    });
}

#[test]
fn a_shorter_time_needs_the_cutoff_its_preview_gave() {
    with_home("retain-refuse", || {
        keeps_thirty();
        write_chat("retain-refuse", &[row("old", days(10))]);
        let keys = vec!["retain-refuse".to_string()];
        let limit = Keep::Days(7).cutoff(NOW).unwrap();
        for cutoff in [None, Some(limit + 1), Some(NOW)] {
            assert!(set(Keep::Days(7), cutoff, &keys, NOW).is_err(), "{cutoff:?}");
        }
        assert_eq!(setting(), Some(Keep::Days(30)));
        assert_eq!(saved_state().asked, None);
        set(Keep::Days(7), Some(limit), &keys, NOW).unwrap();
        assert_eq!(setting(), Some(Keep::Days(7)));
    });
}

#[test]
fn a_busy_chat_goes_by_the_confirmed_cutoff_later_unless_a_longer_time_is_picked() {
    for (tag, then) in [("later", None), ("longer", Some("30")), ("forever", Some("forever")), ("by-hand", Some("hand"))] {
        with_home(&format!("retain-wait-{tag}"), || {
            let free = format!("retain-free-{tag}");
            let held = format!("retain-held-{tag}");
            for key in [&free, &held] {
                write_chat(key, &[row("old", days(10)), row("new", days(6))]);
            }
            let keys = vec![free.clone(), held.clone()];
            // The clock is held from here on: only the confirmation removes.
            looked(NOW - 100 * DAY);
            pick(Keep::Days(7), &keys, NOW);
            round(&keys, |key| if key == held { Chat::Busy } else { Chat::Free }, NOW);
            assert_eq!(file_ids(&free), ["new"]);
            assert_eq!(file_ids(&held), ["old", "new"]);
            match then {
                Some("hand") => std::fs::write(setting_path(), "forever").unwrap(),
                Some(name) => set(Keep::parse(name).unwrap(), None, &keys, NOW).unwrap(),
                None => {}
            }
            round(&keys, |_| Chat::Free, NOW + 2 * HOUR);
            let kept: &[&str] = if then.is_some() { &["old", "new"] } else { &["new"] };
            assert_eq!(file_ids(&held), kept, "{tag}");
            assert_eq!(saved_state().asked, None, "{tag}");
        });
    }
}

#[test]
fn nothing_goes_while_the_state_cannot_be_saved() {
    with_home("retain-unsaved", || {
        keeps_thirty();
        write_chat("retain-unsaved", &[row("old", days(45)), row("new", days(1))]);
        let keys = vec!["retain-unsaved".to_string()];
        std::fs::create_dir_all(state_path()).unwrap();
        let done = round(&keys, |_| Chat::Free, NOW);
        assert!(done.removed.is_empty() && done.held);
        assert!(set(Keep::Days(7), Some(days(7)), &keys, NOW).is_err());
        assert_eq!(setting(), Some(Keep::Days(30)));
        assert_eq!(file_ids("retain-unsaved"), ["old", "new"]);
    });
}

/// The thread's looks, ten minutes apart at first and then by the hour, until
/// `until`; true when any removed a row.
fn look_until(looks: &mut Looks, keys: &[String], from: u64, until: u64) -> bool {
    let mut at = from;
    let mut removed = false;
    while at <= until {
        removed |= !looks.look(false, || keys.to_vec(), &|_: &str| Chat::Free, at).removed.is_empty();
        at += if at < from + HOUR { HOUR / 6 } else { HOUR };
    }
    removed
}

#[test]
fn a_pc_back_after_days_off_cleans_up_a_day_later() {
    with_home("retain-off", || {
        keeps_thirty();
        write_chat("retain-off", &[row("old", days(45)), row("new", days(6))]);
        let keys = vec!["retain-off".to_string()];
        looked(NOW - 5 * DAY);
        let mut looks = Looks::default();
        assert!(!look_until(&mut looks, &keys, NOW, NOW + 23 * HOUR));
        assert!(look_until(&mut looks, &keys, NOW + DAY, NOW + DAY));
        assert_eq!(file_ids("retain-off"), ["new"]);
    });
}

#[test]
fn a_first_run_holds_for_the_whole_day_though_looks_come_between() {
    with_home("retain-first", || {
        keeps_thirty();
        write_chat("retain-first", &[row("old", days(200))]);
        let keys = vec!["retain-first".to_string()];
        let mut looks = Looks::default();
        assert!(!look_until(&mut looks, &keys, NOW, NOW + 23 * HOUR));
        assert_eq!(saved_state().checked, 0, "the clock was believed early");
        assert!(look_until(&mut looks, &keys, NOW + DAY, NOW + DAY));
    });
}

#[test]
fn a_chat_off_the_roster_is_left_alone_and_its_confirmation_ends() {
    with_home("retain-unlisted", || {
        write_chat("retain-unlisted", &[row("old", days(10))]);
        let keys = vec!["retain-unlisted".to_string()];
        // Only the confirmation could remove: the clock is held.
        looked(NOW - 100 * DAY);
        pick(Keep::Days(7), &keys, NOW);
        assert!(round(&keys, |_| Chat::Busy, NOW).removed.is_empty());
        // Put away while it was busy, or before the daemon ever got to it.
        assert!(round(&[], |_| Chat::Unlisted, NOW + HOUR).removed.is_empty());
        assert!(asked_left().is_empty());
        // Brought back: nothing comes of the old confirmation.
        assert!(round(&keys, |_| Chat::Free, NOW + 2 * HOUR).removed.is_empty());
        assert_eq!(file_ids("retain-unlisted"), ["old"]);
    });
}

#[test]
fn rows_wait_while_a_bot_is_leaving_the_roster() {
    with_home("retain-leaving", || {
        write_chat("retain-leaving", &[row("old", days(10))]);
        let keys = vec!["retain-leaving".to_string()];
        // A confirmation takes the round as far as the removal, held clock or not.
        looked(NOW - 100 * DAY);
        pick(Keep::Days(7), &keys, NOW);
        let listed = std::sync::atomic::AtomicBool::new(true);
        let listed = &listed;
        std::thread::scope(|scope| {
            // As an archive does: held, then off the roster.
            let held = hold();
            let round = scope.spawn(|| {
                let chat = |_: &str| if listed.load(std::sync::atomic::Ordering::SeqCst) { Chat::Free } else { Chat::Unlisted };
                round(&keys, chat, NOW)
            });
            // Without the wait it is done in milliseconds.
            let until = Instant::now() + Duration::from_secs(2);
            while !round.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(!round.is_finished(), "did not wait");
            assert_eq!(file_ids("retain-leaving"), ["old"]);
            listed.store(false, std::sync::atomic::Ordering::SeqCst);
            drop(held);
            assert!(round.join().unwrap().removed.is_empty());
        });
        assert_eq!(file_ids("retain-leaving"), ["old"]);
        assert!(asked_left().is_empty(), "it was not asked about after the wait");
    });
}

#[test]
fn a_look_with_no_bots_does_not_count_as_the_full_one() {
    with_home("retain-nobots", || {
        keeps_thirty();
        write_chat("retain-nobots", &[row("old", days(45))]);
        let keys = vec!["retain-nobots".to_string()];
        looked(NOW);
        let mut looks = Looks::default();
        // The daemon's bots are not on the roster yet.
        assert!(looks.look(false, Vec::new, &|_: &str| Chat::Free, NOW).removed.is_empty());
        let done = looks.look(false, || keys.clone(), &|_: &str| Chat::Free, NOW + HOUR / 6);
        assert_eq!(done.removed, [("retain-nobots".into(), 1)]);
    });
}

#[test]
fn a_message_that_comes_during_the_first_hold_does_not_end_it() {
    let mut state = State::default();
    assert!(!believe(&mut state, NOW, || days(200)));
    // A line written under the same clock: the newest row is not asked again.
    assert!(!believe(&mut state, NOW + HOUR, || NOW + HOUR));
    assert!(!believe(&mut state, NOW + 23 * HOUR, || NOW + 23 * HOUR));
    assert!(believe(&mut state, NOW + DAY, || NOW + DAY));
    assert_eq!(state.newest, None);
    // The clock put right in the meantime is believed at once.
    let mut state = State::default();
    assert!(!believe(&mut state, NOW, || days(200)));
    assert!(believe(&mut state, days(199), || 0));
}

#[test]
fn with_no_chats_the_clock_is_not_looked_at() {
    with_home("retain-none", || {
        assert!(round(&[], |_| Chat::Free, NOW).removed.is_empty());
        assert_eq!(saved_state().checked, 0);
        update_state(|state| *state = State { checked: NOW, held_since: Some(NOW + 10 * DAY), held_seen: NOW + 10 * DAY, ..State::default() }).unwrap();
        round(&[], |_| Chat::Free, NOW + 11 * DAY);
        let state = saved_state();
        assert_eq!((state.checked, state.held_since, state.held_seen), (NOW, Some(NOW + 10 * DAY), NOW + 10 * DAY));
    });
}

#[test]
fn a_bookmarked_row_stays() {
    with_home("retain-bookmarks", || {
        keeps_thirty();
        write_chat("retain-marked", &[row("kept", days(45)), row("old", days(44)), row("new", days(1))]);
        crate::bookmarks::set("retain-marked", "kept", None, true, NOW).unwrap();
        let keys = ["retain-marked".to_string()];
        assert_eq!(preview(&keys, Keep::parse("30").unwrap(), NOW).rows, 1);

        round(&keys, |_| Chat::Free, NOW);

        assert_eq!(file_ids("retain-marked"), ["kept", "new"]);
        // Only a bookmarked row is old now: nothing to take.
        assert!(round(&keys, |_| Chat::Free, NOW).removed.is_empty());
    });
}
