//! Where the answer goes when a bot on another bot's work asks a third. Every
//! bot runs on a stand-in Claude that prints what the test writes for it, so
//! the test says who answers what, and when.

use super::daemon_tests::{assistant_texts, eventually, restart, test_id, wait_idle, write_fake_cli};
use super::*;
use serde_json::{json, Value};

pub(super) const SOON: Duration = Duration::from_secs(10);

/// Stops the stand-ins, also when the test fails.
pub(super) struct Over;

impl Drop for Over {
    fn drop(&mut self) {
        let _ = fs::write(paths::home_dir().join("over"), "");
    }
}

/// Bots called `names`, idle. A stand-in prints nothing before it has a prompt:
/// one that is stopped as it starts must not take what the next is to say.
pub(super) fn team<const N: usize>(names: [&str; N]) -> (Over, [String; N]) {
    crate::login::forget("claude");
    paths::write_notifications_enabled(false);
    crate::transcript::set_seal_hook(on_assistant_sealed);
    let home = paths::home_dir();
    let script = r#"cd '{HOME}' || exit 1
me=$CREW_AGENT_ID
says() {
  while [ ! -e over ]; do
    i=$(cat "next-$me" 2>/dev/null || echo 0)
    if [ -e "out-$me.$i" ]; then
      echo "$$ says $i" >> "log-$me"
      echo $((i+1)) > "next-$me.new"; mv "next-$me.new" "next-$me"; cat "out-$me.$i"
    else sleep 0.02; fi
  done
}
speaks=
echo "$$ starts" >> "log-$me"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "in-$me"
  echo "$$ reads a line" >> "log-$me"
  [ -n "$speaks" ] || { says & speaks=$!; }
  case "$line" in *'"subtype":"interrupt"'*) printf '%s\n' '{"type":"result","subtype":"error_during_execution","is_error":true}' ;; esac
done
[ -z "$speaks" ] || kill $speaks
"#
    .replace("{HOME}", &home.display().to_string());
    let bin = write_fake_cli(&home, "claude", &script).display().to_string();
    let ids = names.map(test_id);
    for id in &ids {
        let cwd = Some(home.display().to_string());
        insert_spawned_agent(AgentConfig::new(id.clone(), id.clone(), vec![bin.clone()], cwd)).unwrap();
    }
    (Over, ids)
}

pub(super) fn part(bots: &[&String]) {
    for id in bots {
        if known_agent(id) {
            let _ = halt_turn(id, true);
        }
    }
    for id in bots {
        clear_inbox(id);
        if known_agent(id) {
            remove_agent(id).unwrap();
        }
    }
}

pub(super) fn prompts_of(id: &str) -> Vec<String> {
    fs::read_to_string(paths::home_dir().join(format!("in-{id}")))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|v| v.pointer("/message/content")?.as_str().map(str::to_string))
        .collect()
}

pub(super) fn heard(id: &str, what: &str) -> usize {
    prompts_of(id).iter().filter(|p| p.contains(what)).count()
}

/// Waits until `id` has been given a prompt with `what`, and returns it.
pub(super) fn gets(id: &str, what: &str) -> String {
    eventually(SOON, &format!("{id} got no prompt with {what:?}"), || heard(id, what) > 0);
    prompts_of(id).into_iter().rfind(|p| p.contains(what)).unwrap()
}

pub(super) fn print(id: &str, lines: &[Value]) {
    let home = paths::home_dir();
    let n = (0..).find(|n| !home.join(format!("out-{id}.{n}")).exists()).unwrap();
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    fs::write(home.join("out.tmp"), text).unwrap();
    fs::rename(home.join("out.tmp"), home.join(format!("out-{id}.{n}"))).unwrap();
}

pub(super) fn reply(text: &str) -> [Value; 3] {
    [
        json!({"type":"system","subtype":"init","session_id":"t1"}),
        json!({"type":"assistant","message":{"content":[{"type":"text","text":text}]}}),
        json!({"type":"result","subtype":"success","result":text}),
    ]
}

/// `id` starts on the prompt it got, and says nothing yet.
pub(super) fn starts(id: &str) {
    print(id, &reply("")[..1]);
    let session = headless_of(id).unwrap();
    eventually(SOON, &format!("{id} did not start"), || {
        session.inner.lock().unwrap().in_flight.as_ref().is_some_and(|flight| flight.got_output)
    });
}

/// `id` answers the prompt it got, and its turn is over.
pub(super) fn answers(id: &str, text: &str) {
    print(id, &reply(text));
    let until = Instant::now() + super::daemon_tests::patience(SOON);
    while !assistant_texts(id).iter().any(|t| t == text) {
        assert!(Instant::now() < until, "{id} never said {text:?}\n{}", state_of(id));
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Where `id` and its stand-in are, for a failure on a machine out of reach.
fn state_of(id: &str) -> String {
    let home = paths::home_dir();
    let names = |start: &str| -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&home)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| name.starts_with(&format!("{start}-{id}")))
            .collect();
        names.sort();
        names
    };
    let session = headless_of(id).unwrap();
    let turn = session.inner.lock().map(|i| {
        let flight = i.in_flight.as_ref().map(|f| (f.got_output, f.worked, f.resumed));
        format!("{:?}, turn running {}, generation {}, in flight (output, worked, resumed) {flight:?}", i.status, i.turn_running(), i.generation)
    });
    format!(
        "  stand-in {:?}\n  bot: {turn:?}, open turns {}, origin {:?}\n  cut off {}, file {}\n  to say {:?}, next {:?}\n  prompts {:#?}\n  chat {:#?}",
        fs::read_to_string(home.join(format!("log-{id}"))).unwrap_or_default(),
        headless::open_turns(&session),
        get_origin(id),
        is_cut_off(id),
        serde_json::to_string(&load_waits(id)).unwrap_or_default(),
        names("out"),
        fs::read_to_string(home.join(format!("next-{id}"))).ok(),
        prompts_of(id).iter().map(|p| p.chars().rev().take(120).collect::<String>().chars().rev().collect::<String>()).collect::<Vec<_>>(),
        crate::transcript::messages(id).iter().map(|m| format!("{:?} {:?} {} {:?}", m.role, m.kind, m.from, m.text)).collect::<Vec<_>>(),
    )
}

/// `id` runs `crew tell` to each of `asks` in the turn it is on, then says
/// `text`.
pub(super) fn asks(id: &str, asks: &[(&String, &str)], text: &str) {
    for (to, what) in asks {
        tell_agent(id, to, what).unwrap();
    }
    answers(id, text);
}

pub(super) fn waits(asker: &str, bot: &str) -> bool {
    waiting_map().get(asker).is_some_and(|on| on.iter().any(|b| b == bot))
}

/// The bots come to rest, and stay so.
pub(super) fn nothing_runs(bots: &[&String]) {
    // A reply shows in the chat before its turn is over, long before on a
    // slow machine.
    eventually(SOON, "the bots did not come to rest", || {
        bots.iter().all(|id| {
            !agent_busy(id).unwrap() && inbox_is_empty(id) && waiting_map().get(*id).is_none()
        })
    });
    std::thread::sleep(Duration::from_millis(700));
    for id in bots {
        assert!(!agent_busy(id).unwrap(), "{id} still works");
        assert!(inbox().lock().unwrap().get(*id).is_none_or(|q| q.is_empty()), "{id} has more to do");
        assert!(waiting_map().get(*id).is_none(), "{id} waits on {:?}", waiting_map().get(*id));
    }
}

/// The user, a, b, c. The answer goes to b, which asked. a waits on b all
/// along, hears a progress report, and then the result, once.
#[test]
fn an_answer_goes_to_the_bot_that_asked_and_its_result_to_the_one_above() {
    paths::testing::with_home("answers-chain", || {
        let (_over, [a, b, c]) = team(["a", "b", "c"]);
        send_agent(&a, "일을 해 줘").unwrap();
        gets(&a, "일을 해 줘");
        asks(&a, &[(&b, "b의 일")], "맡겼어요");
        gets(&b, "b의 일");
        asks(&b, &[(&c, "c에게 물음")], "물어봤어요");
        let report = gets(&a, "물어봤어요");
        assert!(report.contains(&format!("[crew progress from:{b}]")), "{report}");
        assert!(report.contains(&format!("asked @{c} for this and is waiting")), "{report}");
        answers(&a, "기다릴게요");
        gets(&c, "c에게 물음");
        wait_idle(&a);
        assert!(waits(&b, &c) && waits(&a, &b), "{:?}", waiting_map());

        answers(&c, "c의 답");
        assert!(gets(&b, "c의 답").contains(&format!("[crew handoff from:{c}]")));
        assert!(waits(&a, &b) && !waits(&b, &c), "{:?}", waiting_map());
        answers(&b, "b의 결과");
        assert!(gets(&a, "b의 결과").contains(&format!("[crew handoff from:{b}]")));
        answers(&a, "다 했어요");
        nothing_runs(&[&a, &b, &c]);
        assert_eq!(heard(&a, "c의 답"), 0, "a got the answer to b's question");
        assert_eq!(heard(&a, "b의 결과"), 1);
        assert_eq!(heard(&a, "[crew handoff from:"), 1, "a got more than one result");
        assert_eq!([prompts_of(&b).len(), prompts_of(&c).len()], [2, 1]);
        part(&[&a, &b, &c]);
    });
}

/// b asks two at once. Each answer wakes it, and what it says after the first
/// is a progress report. Two answers that wait together are the same.
#[test]
fn a_bot_that_asked_two_reports_once_both_have_answered() {
    for together in [false, true] {
        paths::testing::with_home("answers-two", || {
            let (_over, [a, b, c, d]) = team(["a", "b", "c", "d"]);
            tell_agent(&a, &b, "b의 일").unwrap();
            gets(&b, "b의 일");
            tell_agent(&b, &c, "c에게").unwrap();
            tell_agent(&b, &d, "d에게").unwrap();
            if together {
                // Both answer before b's turn is over: `--now` goes at once.
                tell_with(&b, &c, "c에게 지금", true).unwrap();
                tell_with(&b, &d, "d에게 지금", true).unwrap();
                gets(&c, "c에게 지금");
                gets(&d, "d에게 지금");
                answers(&c, "c의 답");
                answers(&d, "d의 답");
                eventually(SOON, "the answers do not wait for b", || inbox().lock().unwrap().get(&b).is_some_and(|q| q.len() == 2));
                answers(&b, "물어봤어요");
                gets(&b, "c의 답");
            } else {
                answers(&b, "물어봤어요");
                gets(&c, "c에게");
                gets(&d, "d에게");
                answers(&c, "c의 답");
                gets(&b, "c의 답");
            }
            gets(&a, "물어봤어요");
            answers(&a, "네");
            assert!(waits(&a, &b), "{:?}", waiting_map());
            answers(&b, "하나 왔어요");
            if !together {
                answers(&d, "d의 답");
            }
            gets(&b, "d의 답");
            answers(&b, "둘 다 왔어요");
            assert!(gets(&a, "둘 다 왔어요").contains(&format!("[crew handoff from:{b}]")));
            answers(&a, "받았어요");
            nothing_runs(&[&a, &b, &c, &d]);
            let kinds: Vec<_> = crate::transcript::messages(&a).into_iter().filter(|m| m.from == b).filter_map(|m| m.kind).collect();
            use crate::protocol::MessageKind::{Handoff, Progress};
            assert_eq!(kinds, [Progress, Progress, Handoff], "together {together}");
            part(&[&a, &b, &c, &d]);
        });
    }
}

/// a and b ask each other, and a, b, c ask round. Every question is answered
/// once and it stops there.
#[test]
fn bots_that_ask_each_other_come_to_an_end() {
    paths::testing::with_home("answers-ring", || {
        let (_over, [a, b, c]) = team(["a", "b", "c"]);
        // b asks back: to the bot whose work it is, that is its report.
        tell_agent(&a, &b, "첫 물음").unwrap();
        gets(&b, "첫 물음");
        asks(&b, &[(&a, "되물음")], "a에게 되물었어요");
        gets(&a, "되물음");
        answers(&a, "되물음의 답");
        nothing_runs(&[&a, &b]);
        assert_eq!([prompts_of(&a).len(), prompts_of(&b).len()], [1, 1], "a's words went back to b by themselves");

        tell_agent(&a, &b, "a가 b에게").unwrap();
        gets(&b, "a가 b에게");
        asks(&b, &[(&c, "b가 c에게")], "b 하나");
        gets(&a, "b 하나");
        answers(&a, "a 하나");
        gets(&c, "b가 c에게");
        asks(&c, &[(&a, "c가 a에게")], "c 하나");
        gets(&b, "c 하나");
        answers(&b, "b 둘");
        gets(&a, "c가 a에게");
        answers(&a, "a의 답");
        gets(&c, "a의 답");
        answers(&c, "c의 답");
        gets(&b, "c의 답");
        answers(&b, "b의 답");
        gets(&a, "b의 답");
        answers(&a, "끝났어요");
        nothing_runs(&[&a, &b, &c]);
        for (id, what) in [(&c, "a의 답"), (&b, "c의 답"), (&a, "b의 답")] {
            assert_eq!(heard(id, what), 1, "{what}");
            assert!(gets(id, what).contains("[crew handoff from:"), "{what} is the result");
        }
        part(&[&a, &b, &c]);
    });
}

/// c's answer never comes, for whatever reason. b is woken once, and a gets
/// b's result. When b asked for the user, it is not woken for it.
#[test]
fn an_answer_that_will_not_come_wakes_the_bot_that_asked() {
    for how in ["stopped", "failed", "silent", "removed", "reset", "cancelled", "unheard", "cut by another"] {
        for for_bot in [true, false] {
            paths::testing::with_home("answers-lost", || {
                let (_over, [a, b, c, d]) = team(["a", "b", "c", "d"]);
                if how == "cancelled" {
                    send_agent(&c, "먼저 할 일").unwrap();
                    gets(&c, "먼저 할 일");
                }
                if for_bot {
                    tell_agent(&a, &b, "b의 일").unwrap();
                } else {
                    send_agent(&b, "b의 일").unwrap();
                }
                gets(&b, "b의 일");
                asks(&b, &[(&c, "c에게 물음")], "물어봤어요");
                wait_idle(&b);
                if for_bot {
                    gets(&a, "물어봤어요");
                    answers(&a, "기다릴게요");
                    wait_idle(&a);
                }
                let mut why = "";
                match how {
                    "cancelled" => {
                        eventually(SOON, "the question does not wait", || waits(&b, &c));
                        let row = crate::transcript::queued_rows(&c)[0].0.id.clone();
                        cancel_queued(&c, &row).unwrap();
                        why = "대기 중이던 메시지가 취소됐어요.";
                    }
                    _ => drop(gets(&c, "c에게 물음")),
                }
                match how {
                    "stopped" => {
                        starts(&c);
                        interrupt_turn(&c).unwrap();
                        why = "사용자가 봇의 턴을 중단했어요.";
                    }
                    "failed" => {
                        print(&c, &[json!({"type":"result","subtype":"error_during_execution","is_error":true,"num_turns":1,"result":"boom"})]);
                        why = "답 없이 실패했어요: boom";
                    }
                    "silent" => {
                        let [init, _, _] = reply("");
                        print(&c, &[init, json!({"type":"result","subtype":"success","result":""})]);
                        why = "봇이 아무 말 없이 턴을 끝냈어요.";
                    }
                    "removed" => {
                        remove_agent(&c).unwrap();
                        why = "봇이 삭제됐어요.";
                    }
                    "reset" => {
                        reset_agent(&c, false).unwrap();
                        why = "봇의 대화가 초기화됐어요.";
                    }
                    "unheard" => {
                        let session = headless_of(&c).unwrap();
                        headless::ring_first_output_watch(&session);
                        why = "봇이 응답하지 않았어요.";
                    }
                    "cut by another" => {
                        starts(&c);
                        tell_with(&d, &c, "이것부터", true).unwrap();
                        gets(&c, "이것부터");
                        answers(&c, "d에게 답");
                        gets(&d, "d에게 답");
                        answers(&d, "받았어요");
                        why = "봇의 턴을 중단했어요.";
                    }
                    _ => {}
                }
                if for_bot {
                    let told = gets(&b, why);
                    assert!(waits(&a, &b), "{how}: {:?}", waiting_map());
                    assert!(how == "failed" || told.contains(&format!("Your reply goes to @{a}.")), "{how}: {told}");
                    answers(&b, "c 없이 했어요");
                    assert!(gets(&a, "c 없이 했어요").contains(&format!("[crew handoff from:{b}]")), "{how}");
                    answers(&a, "고마워요");
                }
                if how == "cancelled" {
                    answers(&c, "먼저 한 일");
                }
                std::thread::sleep(Duration::from_millis(500));
                assert_eq!(prompts_of(&b).len(), if for_bot { 2 } else { 1 }, "{how}, for a bot: {for_bot}");
                assert!(!waits(&a, &b), "{how}: a still waits");
                assert!(!for_bot || !waits(&b, &c), "{how}: b still waits");
                part(&[&a, &b, &c, &d]);
            });
        }
    }
}

/// The user had a stop all of it, and it tells b and c so, one after the other.
/// c's stop still tells b that no answer comes, once, and not to go on with
/// work it was told to stop.
#[test]
fn a_stop_passed_down_does_not_set_the_middle_going_again() {
    // Where b is with that line when its own stop comes after c's.
    for order in ["b first", "c first, b done", "c first, b on it", "c first, b silent"] {
        paths::testing::with_home("answers-stop-all", || {
            let (_over, [a, b, c]) = team(["a", "b", "c"]);
            tell_agent(&a, &b, "b의 일").unwrap();
            gets(&b, "b의 일");
            asks(&b, &[(&c, "c에게 물음")], "물어봤어요");
            gets(&a, "물어봤어요");
            answers(&a, "기다릴게요");
            gets(&c, "c에게 물음");
            starts(&c);
            wait_idle(&a);
            wait_idle(&b);
            let no_answer = || {
                let told = gets(&b, "답을 받을 수 없어요");
                assert!(told.contains(&format!("{} 봇의 턴을 중단했어요.", crate::ko_particle::subject(&a))), "{told}");
                assert!(told.contains("If you were told since then to stop that work"), "{told}");
            };
            let stop = |id: &String| {
                tell_with(&a, id, "멈춰 주세요", true).unwrap();
                gets(id, "멈춰 주세요");
            };
            let expected: &[&str] = match order {
                "b first" => {
                    stop(&b);
                    answers(&b, "b 멈췄어요");
                    wait_idle(&b);
                    stop(&c);
                    no_answer();
                    answers(&b, "멈춘 그대로예요");
                    &["b의 일", "멈춰 주세요", "답을 받을 수 없어요"]
                }
                _ => {
                    stop(&c);
                    no_answer();
                    match order {
                        "c first, b done" => {
                            answers(&b, "c 없이 할게요");
                            wait_idle(&b);
                        }
                        "c first, b on it" => starts(&b),
                        _ => {}
                    }
                    stop(&b);
                    answers(&b, "b 멈췄어요");
                    // It had not begun on the line: that goes again, after.
                    if order == "c first, b silent" {
                        eventually(SOON, "the line was lost", || heard(&b, "답을 받을 수 없어요") == 2);
                        answers(&b, "멈춘 그대로예요");
                        &["b의 일", "답을 받을 수 없어요", "멈춰 주세요", "답을 받을 수 없어요"]
                    } else {
                        &["b의 일", "답을 받을 수 없어요", "멈춰 주세요"]
                    }
                }
            };
            answers(&c, "c 멈췄어요");
            // One reply to each prompt a gets: it has answered the first.
            let answered = std::cell::Cell::new(1);
            eventually(SOON, "a did not hear both stopped", || {
                if prompts_of(&a).len() > answered.get() {
                    answered.set(answered.get() + 1);
                    print(&a, &reply(&format!("네 {}", answered.get())));
                }
                heard(&a, "c 멈췄어요") == 1 && !agent_busy(&a).unwrap()
            });
            nothing_runs(&[&a, &b, &c]);
            let got = prompts_of(&b);
            assert_eq!(got.len(), expected.len(), "{order}: {got:#?}");
            for (prompt, what) in got.iter().zip(expected) {
                assert!(prompt.contains(what), "{order}: expected {what:?}, got {prompt}");
            }
            part(&[&a, &b, &c]);
        });
    }
}

/// The user stopped b, idle after it asked or still in the turn that asked.
/// Neither c's answer nor that none comes starts b again: it reads so with its
/// next message, also after a restart. What it asks after the stop is as ever.
#[test]
fn work_the_user_stopped_is_not_set_going_by_a_lost_answer() {
    for in_turn in [false, true] {
        for how in ["stopped", "failed", "silent", "removed", "answered"] {
            paths::testing::with_home("answers-user-stop", || {
                let (_over, [a, b, c]) = team(["a", "b", "c"]);
                tell_agent(&a, &b, "b의 일").unwrap();
                gets(&b, "b의 일");
                if in_turn {
                    starts(&b);
                    tell_agent(&b, &c, "c에게 물음").unwrap();
                } else {
                    asks(&b, &[(&c, "c에게 물음")], "물어봤어요");
                    gets(&a, "물어봤어요");
                    answers(&a, "기다릴게요");
                    wait_idle(&a);
                    wait_idle(&b);
                    gets(&c, "c에게 물음");
                }
                interrupt_turn(&b).unwrap();
                wait_idle(&b);
                gets(&c, "c에게 물음");
                let line = match how {
                    "stopped" => {
                        starts(&c);
                        interrupt_turn(&c).unwrap();
                        "사용자가 봇의 턴을 중단했어요."
                    }
                    "failed" => {
                        print(&c, &[json!({"type":"result","subtype":"error_during_execution","is_error":true,"num_turns":1,"result":"boom"})]);
                        "답 없이 실패했어요: boom"
                    }
                    "silent" => {
                        let [init, _, _] = reply("");
                        print(&c, &[init, json!({"type":"result","subtype":"success","result":""})]);
                        "봇이 아무 말 없이 턴을 끝냈어요."
                    }
                    "removed" => {
                        remove_agent(&c).unwrap();
                        "봇이 삭제됐어요."
                    }
                    _ => {
                        answers(&c, "c의 답");
                        "c의 답"
                    }
                };
                let rows = || crate::transcript::messages(&b).iter().filter(|m| m.text.contains(line)).count();
                eventually(SOON, "b's chat does not say so", || rows() == 1);
                // The line shows a moment before c's turn is over, and until
                // then a waits, and a restart would send that turn on.
                eventually(SOON, "c's turn never ended", || load_waits(&c).turn.is_none() && !waits(&a, &b));
                std::thread::sleep(Duration::from_millis(500));
                assert_eq!(prompts_of(&b).len(), 1, "{how}, in turn {in_turn}: b was started again");
                if how == "answered" {
                    // It is not lost with a restart, and starts nothing then.
                    restart(&[&a, &b, &c]);
                    pump_inbox(&b);
                    std::thread::sleep(Duration::from_millis(500));
                    assert_eq!(prompts_of(&b).len(), 1, "in turn {in_turn}: the restart started b");
                }
                send_agent(&b, "다음 말").unwrap();
                let next = gets(&b, "다음 말");
                assert_eq!(next.matches(line).count(), 1, "{how}: {next}");
                assert!(!next.contains("finish it"), "{how}: {next}");
                answers(&b, "알겠어요");
                wait_idle(&b);
                assert_eq!(prompts_of(&b).len(), 2, "{how}");
                assert_eq!(rows(), 1, "{how}: said twice");
                if how == "answered" {
                    // What it asks from now on wakes it as before.
                    tell_agent(&a, &b, "b의 새 일").unwrap();
                    gets(&b, "b의 새 일");
                    asks(&b, &[(&c, "c에게 새 물음")], "새로 물어봤어요");
                    gets(&c, "c에게 새 물음");
                    answers(&c, "c의 새 답");
                    let woken = gets(&b, "c의 새 답");
                    assert!(woken.contains(&format!("[crew handoff from:{c}]")) && !woken.contains(line), "{woken}");
                }
                part(&[&a, &b, &c]);
            });
        }
    }
}

/// The user gave b the work, and stopped it. c's answer wakes it, as it always
/// did: the user is in that chat.
#[test]
fn an_answer_for_the_users_own_work_wakes_a_stopped_bot() {
    paths::testing::with_home("answers-user-work", || {
        let (_over, [b, c]) = team(["b", "c"]);
        send_agent(&b, "b의 일").unwrap();
        gets(&b, "b의 일");
        asks(&b, &[(&c, "c에게 물음")], "물어봤어요");
        gets(&c, "c에게 물음");
        wait_idle(&b);
        interrupt_turn(&b).unwrap();
        answers(&c, "c의 답");
        assert!(gets(&b, "c의 답").contains(&format!("[crew handoff from:{c}]")));
        answers(&b, "네");
        nothing_runs(&[&b, &c]);
        part(&[&b, &c]);
    });
}

/// The bot in the middle goes while it waits. The one above it hears so when
/// it is on another bot's work itself.
#[test]
fn a_bot_removed_while_it_waits_lets_go_of_the_one_above() {
    paths::testing::with_home("answers-middle", || {
        let (_over, [top, a, b, c]) = team(["top", "a", "b", "c"]);
        tell_agent(&top, &a, "a의 일").unwrap();
        gets(&a, "a의 일");
        asks(&a, &[(&b, "b의 일")], "a 하나");
        gets(&top, "a 하나");
        answers(&top, "네");
        gets(&b, "b의 일");
        asks(&b, &[(&c, "c의 일")], "b 하나");
        gets(&a, "b 하나");
        answers(&a, "a 둘");
        gets(&c, "c의 일");
        wait_idle(&a);
        assert!(waits(&top, &a) && waits(&a, &b) && waits(&b, &c), "{:?}", waiting_map());
        remove_agent(&b).unwrap();
        gets(&a, "봇이 삭제됐어요.");
        answers(&a, "b 없이 했어요");
        gets(&top, "b 없이 했어요");
        answers(&top, "알겠어요");
        answers(&c, "늦은 답");
        nothing_runs(&[&top, &a, &c]);
        part(&[&top, &a, &c]);
    });
}

/// `--now` and `--fyi` on the way, and an answer that leaves work running.
#[test]
fn a_question_that_cuts_in_and_an_answer_with_work_left() {
    paths::testing::with_home("answers-ways", || {
        let (_over, [a, b, c]) = team(["a", "b", "c"]);
        tell_agent(&a, &b, "b의 일").unwrap();
        gets(&b, "b의 일");
        tell_with(&b, &c, "지금 봐 줘", true).unwrap();
        gets(&c, "지금 봐 줘");
        tell_fyi(&c, &b, "참고할 말").unwrap();
        let work = |tasks: Value| json!({"type":"system","subtype":"background_tasks_changed","tasks":tasks});
        let [init, said, over] = reply("보는 중");
        print(&c, &[init, work(json!([{"task_id":"ci","description":"CI"}])), said, over]);
        answers(&b, "물어봤어요");
        let first = gets(&b, "보는 중");
        assert!(first.contains(&format!("[crew progress from:{c}]")) && first.contains("참고할 말"), "{first}");
        answers(&b, "c가 보는 중이래요");
        gets(&a, "물어봤어요");
        answers(&a, "네");
        wait_idle(&b);
        assert!(waits(&a, &b) && waits(&b, &c), "{:?}", waiting_map());

        // The work ends, and c says so by itself.
        let [init, said, over] = reply("CI 통과했어요");
        print(&c, &[work(json!([])), init, said, over]);
        assert!(gets(&b, "CI 통과했어요").contains(&format!("[crew handoff from:{c}]")));
        answers(&b, "다 됐어요");
        assert!(gets(&a, "다 됐어요").contains(&format!("[crew handoff from:{b}]")));
        answers(&a, "고마워요");
        nothing_runs(&[&a, &b, &c]);
        assert_eq!(heard(&a, "CI 통과했어요"), 0);
        part(&[&a, &b, &c]);
    });
}

/// c answers and leaves a dev server running, which never ends. b's result
/// still reaches a at once, and a does not wait for good.
#[test]
fn work_that_never_ends_keeps_nobody_waiting() {
    paths::testing::with_home("answers-server", || {
        let (_over, [a, b, c]) = team(["a", "b", "c"]);
        tell_agent(&a, &b, "b의 일").unwrap();
        gets(&b, "b의 일");
        asks(&b, &[(&c, "서버를 켜 줘")], "부탁했어요");
        gets(&a, "부탁했어요");
        answers(&a, "네");
        gets(&c, "서버를 켜 줘");
        let [init, said, over] = reply("켰어요");
        print(&c, &[init, json!({"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"dev","description":"npm run dev"}]}), said, over]);
        gets(&b, "켰어요");
        answers(&b, "서버가 켜졌어요");
        gets(&a, "서버가 켜졌어요");
        answers(&a, "고마워요");
        wait_idle(&a);
        send_agent(&c, "다른 일").unwrap();
        gets(&c, "다른 일");
        answers(&c, "다른 일도 했어요");
        nothing_runs(&[&a, &b]);
        part(&[&a, &b, &c]);
    });
}

/// Crew restarts with a question waiting, with one being worked on, and with
/// the answer waiting for the bot that asked. Each goes on to the same bot.
#[test]
fn a_restart_keeps_where_the_answer_goes() {
    paths::testing::with_home("answers-restart", || {
        let (_over, [a, b, c]) = team(["a", "b", "c"]);
        let up = TurnOrigin::asked_by(&a, None);
        let asked = TurnOrigin::asked_by(&b, Some(up.clone()));
        let answer = asked.answered_by(&c);
        assert_eq!(targeting::waiting_asker(&answer, &b).as_deref(), Some(a.as_str()));

        // It waits in c's inbox.
        headless_working(&c, true);
        let (tell, _) = post_tell(&b, &c, "c에게 물음", Some(up.clone()));
        let asked = TurnOrigin { asked_at: tell.origin.asked_at, ..asked };
        assert!(asked.asked_at > 0);
        assert_eq!(tell.origin, asked);
        submit_delivery(&c, &tell.text, true, tell.msg_id, tell.origin).unwrap();
        // c's earlier answer waits in b's.
        headless_working(&b, true);
        submit_delivery(&b, "[crew handoff from:c]\nc의 답", true, None, answer.clone()).unwrap();
        restart(&[&a, &b, &c]);
        let waiting = |id: &str| inbox().lock().unwrap().get(id).map(|q| q.iter().map(|i| i.origin.clone()).collect::<Vec<_>>()).unwrap_or_default();
        assert_eq!(waiting(&c), std::slice::from_ref(&asked));
        assert_eq!(waiting(&b), std::slice::from_ref(&answer));
        assert!(waits(&a, &b) && waits(&b, &c), "{:?}", waiting_map());

        // A turn under way, cut off by the restart.
        for item in clear_inbox(&c) {
            unmark(&c, &item);
        }
        record_turn(&c, "c에게 물음", "c에게 물음", None, &asked, serial_epoch(&c));
        restart(&[&c]);
        assert_eq!(waiting(&c), std::slice::from_ref(&asked));

        headless_working(&c, false);
        headless_working(&b, false);
        for id in [&b, &c] {
            pump_inbox(id);
        }
        gets(&c, "c에게 물음");
        gets(&b, "c의 답");
        answers(&b, "하나 왔어요");
        gets(&a, "하나 왔어요");
        answers(&a, "네");
        answers(&c, "c의 새 답");
        gets(&b, "c의 새 답");
        assert!(load_waits(&b).wakes.is_empty(), "an answer it has heard waits again");
        answers(&b, "b의 결과");
        gets(&a, "b의 결과");
        answers(&a, "네");
        part(&[&a, &b, &c]);
    });
}

/// A routine's turn asks: the answer comes back to that bot, which answers in
/// its own chat.
#[test]
fn an_answer_for_a_routine_comes_back_to_its_bot() {
    paths::testing::with_home("answers-routine", || {
        let (_over, [a, b, c]) = team(["a", "b", "c"]);
        fire_routine_with(&a, "점검", "점검해 줘", false).unwrap();
        gets(&a, "점검해 줘");
        asks(&a, &[(&b, "b의 일")], "맡겼어요");
        gets(&b, "b의 일");
        asks(&b, &[(&c, "c의 일")], "물어봤어요");
        gets(&a, "물어봤어요");
        answers(&a, "기다릴게요");
        gets(&c, "c의 일");
        answers(&c, "c의 답");
        gets(&b, "c의 답");
        answers(&b, "b의 결과");
        gets(&a, "b의 결과");
        answers(&a, "점검 끝");
        nothing_runs(&[&a, &b, &c]);
        part(&[&a, &b, &c]);
    });
}

/// A teammate on another PC asked the representative, which asked b, which
/// asked c. Their request stays open until b's result is in, and ends once.
#[test]
fn a_request_from_another_pc_stays_open_until_the_result() {
    paths::testing::with_home("answers-remote", || {
        let (_over, [rep, b, c]) = team(["rep", "b", "c"]);
        let alias = format!("ans{}", now_ms_u64());
        let mut rx = crate::remote::test_rep(&alias, &rep);
        let mut sent = move || -> Vec<(String, String)> {
            std::iter::from_fn(|| rx.try_recv().ok())
                .filter(|f| ["reply", "done"].iter().any(|t| f["type"] == *t))
                .map(|f| (f["type"].as_str().unwrap().into(), f["text"].as_str().unwrap_or("").to_string()))
                .collect()
        };
        crate::remote::test_tell(&alias, &rep, "acc_lee000000000", "job-1", "대표의 일");
        gets(&rep, "대표의 일");
        asks(&rep, &[(&b, "b의 일")], "맡겼어요");
        gets(&b, "b의 일");
        asks(&b, &[(&c, "c의 일")], "물어봤어요");
        gets(&rep, "물어봤어요");
        answers(&rep, "b가 하는 중이에요");
        wait_idle(&rep);
        gets(&c, "c의 일");
        answers(&c, "c의 답");
        gets(&b, "c의 답");
        assert!(!sent().iter().any(|(kind, _)| kind == "done"), "their request ended with b still on it");
        answers(&b, "b의 결과");
        gets(&rep, "b의 결과");
        answers(&rep, "다 됐어요");
        let all = std::cell::RefCell::new(Vec::new());
        let sent = std::cell::RefCell::new(sent);
        eventually(SOON, "their request never ended", || {
            all.borrow_mut().extend((sent.borrow_mut())());
            all.borrow().iter().any(|(kind, _)| kind == "done")
        });
        let all = all.into_inner();
        assert_eq!(all.last().unwrap().0, "done", "{all:?}");
        assert!(all.contains(&("reply".into(), "다 됐어요".into())), "{all:?}");
        assert_eq!(all.iter().filter(|(kind, _)| kind == "done").count(), 1);
        crate::remote::drop_test_link(&alias);
        part(&[&rep, &b, &c]);
    });
}

/// `id` counts as working, so what comes for it waits.
fn headless_working(id: &str, yes: bool) {
    headless::set_status(&headless_of(id).unwrap(), if yes { AgentStatus::Working } else { AgentStatus::Idle });
}
