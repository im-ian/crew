//! Crew goes down while bots work, and the next one goes on: each piece of
//! work is finished once, and whoever asked for it hears its result once.

use super::answer_tests::{answers, gets, heard, nothing_runs, part, print, prompts_of, reply, starts, team, waits, SOON};
use super::daemon_tests::{assistant_texts, eventually, restart, wait_idle};
use super::*;
use serde_json::{json, Value};

const SENT_ON: &str = "Crew restarted while you were working";
const BY_ITSELF: &str = "No message started this turn.";

/// The daemon goes down, as `shutdown_agents` takes it down. No turn runs then.
fn go_down(bots: &[&String]) {
    let list: Vec<LiveAgent> = bots.iter().map(|id| agents().lock().unwrap().get(*id).cloned().unwrap()).collect();
    going_down::close_chats(&list);
    for id in bots {
        inbox().lock().unwrap().remove(*id);
        headless::halt(&headless_of(id).unwrap());
    }
    // A daemon that is gone has no threads left. Here they outlive it, and one
    // still starting its CLI closes the next daemon's turn of the same number.
    for id in bots {
        let session = headless_of(id).unwrap();
        eventually(SOON, &format!("{id} is still on its turn"), || !headless::turn_busy(&session));
    }
}

/// The next daemon reads the files and starts what waited.
fn come_up(bots: &[&String]) {
    for id in bots {
        going_down::come_back(id);
        prompts().lock().unwrap().remove(*id);
        displaced().lock().unwrap().remove(*id);
        serial_board().lock().unwrap().queues.remove(*id);
        crate::owed_work::forget(id);
    }
    restart(bots);
    for id in bots {
        pump_inbox(id);
    }
}

fn restarts(bots: &[&String]) {
    go_down(bots);
    come_up(bots);
}

fn work(tasks: &[&str]) -> Value {
    let tasks: Vec<Value> = tasks.iter().map(|t| json!({"task_id":t,"description":t})).collect();
    json!({"type":"system","subtype":"background_tasks_changed","tasks":tasks})
}

/// `id` answers its prompt with `text` and leaves `task` running.
fn answers_and_runs(id: &str, text: &str, task: &str) {
    let [init, said, over] = reply(text);
    print(id, &[init, work(&[task]), said, over]);
    eventually(SOON, "the work does not show", || assistant_texts(id).iter().any(|t| t == text) && !agent_busy(id).unwrap());
}

/// `id`'s work ended, and its CLI has begun to answer it by itself: it wrote
/// `half`.
fn begins_by_itself(id: &str, half: &str) {
    let [init, said, _] = reply(half);
    print(id, &[work(&[]), init, said]);
    writes(id, half);
}

/// `id`'s stand-in has printed all it was given. Asked while none runs.
fn all_printed(id: &str) -> bool {
    let home = paths::home_dir();
    let next = fs::read_to_string(home.join(format!("next-{id}"))).unwrap_or_default();
    !home.join(format!("out-{id}.{}", next.trim().parse::<usize>().unwrap_or(0))).exists()
}

/// `id` has written `half` in the turn it is on.
fn writes(id: &str, half: &str) {
    eventually(SOON, &format!("{id} did not write {half:?}"), || {
        agent_busy(id).unwrap() && crate::transcript::messages(id).iter().any(|m| m.text == half)
    });
}

/// A background command ended, Claude was answering it by itself, and Crew went
/// down (2026-12-31). Nothing had a record of that turn: it was not sent on,
/// and the half of a reply it had written went to the lead as the result.
#[test]
fn a_turn_the_cli_opened_by_itself_goes_on_after_a_restart() {
    for for_bot in [true, false] {
        paths::testing::with_home("down-own", || {
            let (_over, [a, b, c]) = team(["a", "b", "c"]);
            if for_bot {
                tell_agent(&a, &b, "CI를 봐 줘").unwrap();
            } else {
                send_agent(&b, "CI를 봐 줘").unwrap();
            }
            gets(&b, "CI를 봐 줘");
            answers_and_runs(&b, "보는 중이에요", "CI 감시");
            if for_bot {
                gets(&a, "보는 중이에요");
                answers(&a, "네");
                wait_idle(&a);
            }
            begins_by_itself(&b, "CI 결과를 읽");
            tell_agent(&b, &c, "참고해 줘").unwrap();
            restarts(&[&a, &b, &c]);

            let asked = gets(&b, SENT_ON);
            assert!(asked.contains(BY_ITSELF) && asked.contains("(CI 감시)"), "{asked}");
            assert!(asked.contains(&if for_bot { format!("goes to @{a}") } else { "goes to the user".into() }), "{asked}");
            assert!(asked.contains("were kept and go out when you finish"), "{asked}");
            assert_eq!(waits(&a, &b), for_bot);
            assert_eq!(heard(&c, "참고해 줘"), 0, "the tell went before its turn was over");
            answers(&b, "CI가 통과했어요");
            gets(&c, "참고해 줘");
            answers(&c, "봤어요");
            gets(&b, "봤어요");
            answers(&b, "끝이에요");
            if for_bot {
                gets(&a, "CI가 통과했어요");
                answers(&a, "고마워요");
                gets(&a, "끝이에요");
                answers(&a, "정말 고마워요");
            }
            nothing_runs(&[&a, &b, &c]);
            assert!(assistant_texts(&b).iter().any(|t| t == "CI 결과를 읽"), "what it wrote left its chat");
            assert_eq!(heard(&a, "CI 결과를 읽"), 0, "half a reply went out as the answer");
            assert_eq!(heard(&a, "CI가 통과했어요"), for_bot as usize);
            assert_eq!(heard(&c, "참고해 줘"), 1);

            // It is over: another restart has nothing to send on.
            let before = prompts_of(&b).len();
            assert!(load_waits(&b).own.is_none() && load_waits(&b).turn.is_none());
            restarts(&[&a, &b, &c]);
            nothing_runs(&[&a, &b, &c]);
            assert_eq!(prompts_of(&b).len(), before, "it ran again");
            part(&[&a, &b, &c]);
        });
    }
}

/// The same for a turn a message started: the half it had written is not the
/// answer, and the answer goes out once.
#[test]
fn half_a_reply_does_not_go_out_as_the_answer() {
    paths::testing::with_home("down-half", || {
        let (_over, [a, b]) = team(["a", "b"]);
        tell_agent(&a, &b, "고쳐 줘").unwrap();
        gets(&b, "고쳐 줘");
        print(&b, &reply("고치는 중이")[..2]);
        writes(&b, "고치는 중이");
        go_down(&[&a, &b]);
        assert!(!crate::transcript::messages(&a).iter().any(|m| m.from == b), "half a reply went out");
        come_up(&[&a, &b]);
        assert!(gets(&b, SENT_ON).contains("고쳐 줘"));
        answers(&b, "고쳤어요");
        gets(&a, "고쳤어요");
        answers(&a, "고마워요");
        nothing_runs(&[&a, &b]);
        assert_eq!(prompts_of(&a).len(), 1);
        assert_eq!(heard(&a, "고치는 중이"), 0);
        assert!(assistant_texts(&b).iter().any(|t| t == "고치는 중이"));
        part(&[&a, &b]);
    });
}

/// A turn is just over as Crew goes down: its reply is written, and the bot
/// that asked is not woken yet. The answer is not lost, and it does not run
/// again. Both kinds of turn, with the asker free or on something else.
#[test]
fn a_turn_that_just_ended_keeps_its_answer() {
    for by_itself in [false, true] {
        for busy in [false, true] {
            paths::testing::with_home("down-ended", || {
                let (_over, [a, b]) = team(["a", "b"]);
                tell_agent(&a, &b, "b의 일").unwrap();
                gets(&b, "b의 일");
                if by_itself {
                    answers_and_runs(&b, "보는 중이에요", "CI 감시");
                    gets(&a, "보는 중이에요");
                    answers(&a, "네");
                    wait_idle(&a);
                }
                if busy {
                    send_agent(&a, "a의 다른 일").unwrap();
                    gets(&a, "a의 다른 일");
                    starts(&a);
                }
                super::owed_tests::slow_end(Some(&b));
                let [init, said, over] = reply("b의 결과");
                if by_itself {
                    print(&b, &[work(&[]), init, said, over]);
                } else {
                    print(&b, &[init, said, over]);
                }
                // Its reply is in the asker's chat, and nothing has woken it.
                eventually(SOON, "the reply did not close", || {
                    crate::transcript::messages(&a).iter().any(|m| m.from == b && m.text.contains("b의 결과"))
                });
                go_down(&[&a, &b]);
                // The daemon is gone now, and only its files are left.
                let kept = load_waits(&a);
                let texts = kept.turn.iter().map(|t| &t.text).chain(kept.wakes.iter().map(|w| &w.text));
                assert_eq!(texts.filter(|t| t.contains("b의 결과")).count(), 1, "by itself {by_itself}, busy {busy}: the answer is lost");
                super::owed_tests::slow_end(None);
                come_up(&[&a, &b]);
                if busy {
                    assert!(gets(&a, SENT_ON).contains("a의 다른 일"));
                    answers(&a, "다른 일도 했어요");
                }
                gets(&a, "b의 결과");
                answers(&a, "고마워요");
                nothing_runs(&[&a, &b]);
                assert_eq!(heard(&b, SENT_ON), 0, "by itself {by_itself}: it ran again");
                let rows = crate::transcript::messages(&a).iter().filter(|m| m.from == b && m.text.contains("b의 결과")).count();
                assert_eq!(rows, 1);
                part(&[&a, &b]);
            });
        }
    }
}

/// Crew goes down at any moment around the end of a turn. Either the answer
/// went out, or the turn is sent on. Never both, and never neither.
#[test]
fn a_turn_is_over_or_cut_off_never_both() {
    paths::testing::with_home("down-race", || {
        let (_over, [a, b]) = team(["a", "b"]);
        for round in 0..12u64 {
            let (ask, first, second) = (format!("일-{round}-물음"), format!("답-{round}-처음"), format!("답-{round}-다시"));
            tell_agent(&a, &b, &ask).unwrap();
            gets(&b, &ask);
            print(&b, &reply(&first));
            std::thread::sleep(Duration::from_millis(round * 6));
            go_down(&[&a, &b]);
            let cut = load_waits(&b).turn.is_some();
            // A stand-in that had not printed the first answer yet does so now.
            let printed = all_printed(&b);
            come_up(&[&a, &b]);
            if cut {
                eventually(SOON, "it was not sent on", || prompts_of(&b).iter().filter(|p| p.contains(&ask)).count() == 2);
                if printed {
                    print(&b, &reply(&second));
                }
            }
            eventually(SOON, "no answer", || heard(&a, &first) + heard(&a, &second) > 0);
            answers(&a, &format!("네 {round}"));
            wait_idle(&a);
            wait_idle(&b);
            // The turn that reads the answer may be cut off too, and goes on
            // with the same prompt: the answer is one row either way.
            let rows = crate::transcript::messages(&a);
            let got = |text: &str| rows.iter().filter(|m| m.from == b && m.text.contains(text)).count();
            assert_eq!(got(&first) + got(&second), 1, "round {round}, cut {cut}");
            let new = prompts_of(&a).iter().filter(|p| (p.contains(&first) || p.contains(&second)) && !p.contains(SENT_ON)).count();
            assert!(new <= 1, "round {round}, cut {cut}: woken {new} times");
            assert_eq!(prompts_of(&b).iter().filter(|p| p.contains(&ask)).count(), 1 + cut as usize, "round {round}");
        }
        part(&[&a, &b]);
    });
}

/// A prompt waited behind the CLI's own turn. Both go on, in that order, each
/// to its own asker.
#[test]
fn a_prompt_behind_the_clis_own_turn_goes_on_after_it() {
    paths::testing::with_home("down-both", || {
        let (_over, [a, b, d]) = team(["a", "b", "d"]);
        tell_agent(&a, &b, "CI를 봐 줘").unwrap();
        gets(&b, "CI를 봐 줘");
        answers_and_runs(&b, "보는 중이에요", "CI 감시");
        gets(&a, "보는 중이에요");
        answers(&a, "네");
        wait_idle(&a);
        // Held at the start: the prompt is taken, and the turn opens first.
        begins_by_itself(&b, "CI 결과를 읽");
        let origin = TurnOrigin::asked_by(&d, None);
        update_waits(&b, |saved| {
            let epoch = saved.epoch;
            saved.turn = Some(SavedTurn { text: "[crew from:d]\nd의 일".into(), msg_id: None, origin, epoch, resumes: 0, after: Vec::new() });
        });
        restarts(&[&a, &b, &d]);
        gets(&b, BY_ITSELF);
        assert_eq!(heard(&b, "d의 일"), 0, "two at once");
        // Cut off once more: neither is lost.
        restarts(&[&a, &b, &d]);
        eventually(SOON, "it was not sent on again", || heard(&b, BY_ITSELF) == 2);
        assert_eq!(heard(&b, "d의 일"), 0);
        answers(&b, "CI가 통과했어요");
        gets(&a, "CI가 통과했어요");
        answers(&a, "고마워요");
        gets(&b, "d의 일");
        answers(&b, "d의 답");
        gets(&d, "d의 답");
        answers(&d, "네");
        nothing_runs(&[&a, &b, &d]);
        assert_eq!([heard(&a, "d의 답"), heard(&d, "CI가 통과했어요")], [0, 0]);
        part(&[&a, &b, &d]);
    });
}

/// What the user stopped, or cut into, does not come back with a restart.
#[test]
fn a_stopped_turn_of_the_clis_own_stays_stopped() {
    for steer in [false, true] {
        paths::testing::with_home("down-stopped", || {
            let (_over, [a, b]) = team(["a", "b"]);
            tell_agent(&a, &b, "CI를 봐 줘").unwrap();
            gets(&b, "CI를 봐 줘");
            answers_and_runs(&b, "보는 중이에요", "CI 감시");
            gets(&a, "보는 중이에요");
            answers(&a, "네");
            begins_by_itself(&b, "CI 결과를 읽");
            assert!(load_waits(&b).own.is_some(), "the turn has no record");
            if steer {
                send_from_user(&b, "그만하고 이것부터", "그만하고 이것부터", true).unwrap();
                gets(&b, "이것부터");
                answers(&b, "했어요");
            } else {
                interrupt_turn(&b).unwrap();
            }
            wait_idle(&b);
            assert!(load_waits(&b).own.is_none(), "a stopped turn kept its record");
            restarts(&[&a, &b]);
            nothing_runs(&[&a, &b]);
            assert_eq!(heard(&b, SENT_ON), 0, "steer {steer}: it came back");
            part(&[&a, &b]);
        });
    }
}
