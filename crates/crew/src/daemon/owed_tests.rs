//! Whose reply the result of background work is, run against a stand-in
//! Claude: each line it prints is written by the test, so the test says when a
//! task ends and what the CLI does about it. The bots that ask answer by
//! themselves.

use super::daemon_tests::{
    assistant_texts, eventually, fake_acp, fake_codex, end_watch, test_id, wait_idle, watch_of, write_fake_cli,
};
use super::*;
use serde_json::{json, Value};
use std::cell::Cell;

/// Longer than the CLI gets to answer by itself in a test.
const LATER: Duration = Duration::from_millis(900);
const SOON: Duration = Duration::from_secs(10);
/// Words of the request for a report.
const ASKED: &str = "may not have reached them";
/// The same, for work the user gave.
const ASKED_FOR_USER: &str = "the user may not have read its result";

/// A bot whose turns take this long to wind up once it is free again, as they
/// may on a loaded computer.
static SLOW_END: Mutex<Option<String>> = Mutex::new(None);

pub(super) fn slow_end(id: Option<&str>) {
    *SLOW_END.lock().unwrap_or_else(|e| e.into_inner()) = id.map(str::to_string);
}

pub(super) fn end_slowly(id: &str) {
    if SLOW_END.lock().is_ok_and(|slow| slow.as_deref() == Some(id)) {
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// The bot that does the work, on a CLI the test speaks for.
struct Worker {
    id: String,
    said: Cell<usize>,
    read: Cell<usize>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = fs::write(paths::home_dir().join("over"), "");
    }
}

fn ask_log(id: &str) -> PathBuf {
    paths::home_dir().join(format!("in-{id}"))
}

/// The prompts `id`'s CLI got.
fn prompts_of(id: &str) -> Vec<String> {
    fs::read_to_string(ask_log(id))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|v| v.pointer("/message/content")?.as_str().map(str::to_string))
        .collect()
}

fn heard(id: &str, what: &str) -> usize {
    prompts_of(id).iter().filter(|p| p.contains(what)).count()
}

impl Worker {
    fn new(askers: &[&String]) -> Worker {
        crate::login::forget("claude");
        paths::write_notifications_enabled(false);
        crate::transcript::set_seal_hook(on_assistant_sealed);
        let home = paths::home_dir();
        let id = test_id("worker");
        let script = r#"cd '{HOME}' || exit 1
if [ "$CREW_AGENT_ID" = '{WORKER}' ]; then
  ( i=$(cat next 2>/dev/null || echo 0)
    while [ ! -e over ]; do
      if [ -e "out.$i" ]; then cat "out.$i"; i=$((i+1)); echo $i > next; else sleep 0.02; fi
    done ) &
  while IFS= read -r line; do
    printf '%s\n' "$line" >> "in-$CREW_AGENT_ID"
    case "$line" in *'"subtype":"interrupt"'*) printf '%s\n' '{"type":"result","subtype":"success","result":""}' ;; esac
  done
  kill $!
else
  while IFS= read -r line; do
    printf '%s\n' "$line" >> "in-$CREW_AGENT_ID"
    case "$line" in *'"type":"user"'*)
      printf '%s\n' '{"type":"system","subtype":"init","session_id":"a1"}' '{"type":"assistant","message":{"content":[{"type":"text","text":"noted"}]}}' '{"type":"result","subtype":"success","result":"noted"}' ;;
    esac
  done
fi
"#
        .replace("{HOME}", &home.display().to_string())
        .replace("{WORKER}", &id);
        let bin = write_fake_cli(&home, "claude", &script).display().to_string();
        for bot in askers.iter().copied().chain([&id]) {
            insert_spawned_agent(AgentConfig::new(
                bot.clone(),
                bot.clone(),
                vec![bin.clone()],
                Some(home.display().to_string()),
            ))
            .unwrap();
        }
        Worker { id, said: Cell::new(0), read: Cell::new(0) }
    }

    fn print(&self, lines: &[Value]) {
        let home = paths::home_dir();
        let n = self.said.replace(self.said.get() + 1);
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        fs::write(home.join("out.tmp"), text).unwrap();
        fs::rename(home.join("out.tmp"), home.join(format!("out.{n}"))).unwrap();
    }

    /// Waits for the next prompt, which has to hold `what`.
    fn gets(&self, what: &str) {
        let n = self.read.replace(self.read.get() + 1);
        eventually(SOON, &format!("no prompt with {what:?}"), || prompts_of(&self.id).len() > n);
        let got = prompts_of(&self.id)[n].clone();
        assert!(got.contains(what), "expected {what:?}, got {got:?}");
    }

    fn gets_nothing_more(&self, case: &str) {
        std::thread::sleep(LATER);
        let got = prompts_of(&self.id);
        let more: Vec<String> = got.iter().skip(self.read.get()).map(|p| p.chars().rev().take(300).collect::<String>().chars().rev().collect()).collect();
        assert!(more.is_empty(), "{case}: more prompts: {more:#?}");
    }

    /// A whole reply, for the prompt it got or of its own.
    fn answers(&self, text: &str) {
        self.print(&[init(), says(text), result(text)]);
    }

    /// Answers the prompt it got and leaves `tasks` running.
    fn answers_and_runs(&self, text: &str, tasks: &[&str]) {
        self.print(&[init(), running(tasks), says(text), result(text)]);
    }

    fn sealed(&self, text: &str) {
        eventually(SOON, &format!("{text:?} was not said"), || {
            self.said(text) && !agent_busy(&self.id).unwrap_or(true)
        });
    }

    fn said(&self, text: &str) -> bool {
        assistant_texts(&self.id).iter().any(|t| t == text)
    }

    fn close(self, askers: &[&String]) {
        for id in askers.iter().copied().chain([&self.id]) {
            if known_agent(id) {
                let _ = halt_turn(id, true);
                wait_idle(id);
                remove_agent(id).unwrap();
            }
        }
    }
}

/// The turns `id`'s CLI has open, a stopped one it has not ended among them.
fn headless_turns(id: &str) -> usize {
    match agents().lock().unwrap().get(id) {
        Some(LiveAgent::Headless(session)) => headless::open_turns(session),
        _ => 0,
    }
}

fn init() -> Value {
    json!({"type":"system","subtype":"init","session_id":"w1"})
}

fn says(text: &str) -> Value {
    json!({"type":"assistant","message":{"content":[{"type":"text","text":text}]}})
}

fn result(text: &str) -> Value {
    json!({"type":"result","subtype":"success","result":text})
}

fn running(tasks: &[&str]) -> Value {
    let tasks: Vec<Value> = tasks.iter().map(|t| json!({"task_id":t,"description":t})).collect();
    json!({"type":"system","subtype":"background_tasks_changed","tasks":tasks})
}

/// `asker` hears `text` once, as a reply of `worker`'s.
fn hears_once(asker: &str, worker: &str, text: &str) {
    eventually(SOON, &format!("{text:?} did not reach the bot that asked"), || heard(asker, text) > 0);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(heard(asker, text), 1, "{text:?} came twice");
    let got = prompts_of(asker).into_iter().find(|p| p.contains(text)).unwrap();
    assert!(got.contains(&format!("from:{worker}]")), "{got}");
}

/// Background work goes on while another message runs, however that one comes
/// in. The result goes to the bot that asked for it, and each answer only to
/// whoever it answers.
#[test]
fn a_result_goes_to_the_bot_that_asked_whatever_ran_in_between() {
    for subagent in [false, true] {
        for way in ["send", "steer", "tell", "now"] {
            paths::testing::with_home("owed-between", || {
                let [lead, other] = ["lead", "other"].map(test_id);
                let worker = Worker::new(&[&lead, &other]);
                let id = worker.id.clone();
                tell_agent(&lead, &id, "CI 봐줘").unwrap();
                worker.gets("CI 봐줘");
                if subagent {
                    worker.print(&[
                        init(),
                        json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"kid","name":"Agent","input":{"prompt":"CI","description":"CI 감시","run_in_background":true}}]}}),
                        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"kid","content":"Async agent launched successfully."}]}}),
                        running(&["CI 감시"]),
                        says("보고 있어요"),
                        result("보고 있어요"),
                    ]);
                } else {
                    worker.answers_and_runs("보고 있어요", &["CI 감시"]);
                }
                hears_once(&lead, &id, "보고 있어요");
                assert_eq!(heard(&lead, "[crew progress from:"), 1, "{way}: the work still runs");
                assert!(waiting_map().get(&lead).is_some_and(|on| on.contains(&id)), "{way}: the asker stopped waiting");

                match way {
                    "send" => send_agent(&id, "이것도").unwrap(),
                    "steer" => send_from_user(&id, "이것도", "이것도", true).unwrap(),
                    "tell" => drop(tell_with(&other, &id, "이것도", false).unwrap()),
                    _ => drop(tell_with(&other, &id, "이것도", true).unwrap()),
                }
                // A subagent out does not hold the message, no more than a
                // shell does.
                worker.gets("이것도");
                worker.answers("이건 했어요");
                eventually(SOON, &format!("{way}: no answer in between"), || worker.said("이건 했어요"));
                // In one go, as Claude does: it answers right after the end.
                worker.print(&[
                    json!({"type":"system","subtype":"task_notification","task_id":"CI 감시","tool_use_id":"kid","status":"completed","summary":"CI"}),
                    running(&[]),
                    init(),
                    says("CI 통과했어요"),
                    result("CI 통과했어요"),
                ]);
                hears_once(&lead, &id, "CI 통과했어요");
                if matches!(way, "tell" | "now") {
                    hears_once(&other, &id, "이건 했어요");
                    assert_eq!(heard(&other, "[crew progress from:"), 0, "{way}: its answer is whole");
                }
                worker.gets_nothing_more(way);
                assert_eq!(heard(&lead, "이건 했어요"), 0, "{way}: someone else's answer");
                assert_eq!(heard(&other, "CI 통과했어요"), 0, "{way}: someone else's result");
                assert_eq!(heard(&lead, "[crew handoff from:"), 1, "{way}");
                worker.close(&[&lead, &other]);
            });
        }
    }
}

/// Claude answered and only a background subagent is left. The bot rests,
/// still shows the work, and a new message goes to the same process at once.
/// Nothing is said to be done, and nothing is closed, until the subagent is.
#[test]
fn a_message_goes_to_claude_while_its_subagent_runs() {
    paths::testing::with_home("sub-idle-send", || {
        let worker = Worker::new(&[]);
        let id = worker.id.clone();
        paths::write_notifications_enabled(true);
        let done = || crate::notify::times_said(&id, "done");
        send_agent(&id, "찾아줘").unwrap();
        worker.gets("찾아줘");
        worker.print(&[
            init(),
            json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"kid","name":"Agent","input":{"prompt":"찾아줘","run_in_background":true}}]}}),
            running(&["찾기"]),
            says("맡겼어요"),
            result("맡겼어요"),
        ]);
        worker.sealed("맡겼어요");
        assert_eq!(watch_of(&id), ["찾기"], "the work is not shown");
        let session = match agents().lock().unwrap().get(&id) {
            Some(LiveAgent::Headless(session)) => std::sync::Arc::clone(session),
            _ => panic!("no session"),
        };
        assert!(!crate::headless::release_idle(&session), "closed under its subagent");

        send_agent(&id, "그동안 이것도").unwrap();
        worker.gets("그동안 이것도");
        worker.answers("그것도 했어요");
        worker.sealed("그것도 했어요");
        assert_eq!(watch_of(&id), ["찾기"]);
        assert_eq!(done(), 0, "done was said while the subagent runs");

        // The CLI's own reply to the report, open when the next message comes.
        worker.print(&[
            json!({"type":"system","subtype":"task_notification","task_id":"찾기","tool_use_id":"kid","status":"completed","summary":"찾았어요"}),
            running(&[]),
            init(),
            says("찾았"),
        ]);
        eventually(SOON, "the report's turn did not start", || agent_busy(&id).unwrap());
        send_agent(&id, "하나 더").unwrap();
        worker.gets_nothing_more("the report's turn still runs");
        worker.print(&[result("찾았")]);
        worker.gets("하나 더");
        worker.answers("마지막이에요");
        worker.sealed("마지막이에요");
        assert_eq!(assistant_texts(&id), ["맡겼어요", "그것도 했어요", "찾았", "마지막이에요"]);
        assert!(watch_of(&id).is_empty());
        worker.close(&[]);
    });
}

/// A routine that skips while its last run goes on still does once that run
/// only waits on its subagent, whatever the bot was told in between.
#[test]
fn a_routine_still_runs_while_its_subagent_does() {
    paths::testing::with_home("sub-routine", || {
        let worker = Worker::new(&[]);
        let id = worker.id.clone();
        assert!(!fire_routine_with(&id, "점검", "check-a", true).unwrap());
        worker.gets("check-a");
        worker.print(&[
            init(),
            json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"kid","name":"Agent","input":{"prompt":"CI","run_in_background":true}}]}}),
            running(&["CI"]),
            says("맡겼어요"),
            result("맡겼어요"),
        ]);
        worker.sealed("맡겼어요");
        send_agent(&id, "그동안 이것도").unwrap();
        worker.gets("그동안 이것도");
        worker.answers("그것도 했어요");
        worker.sealed("그것도 했어요");
        assert!(routine_running(&id, "점검"));
        assert!(!routine_running(&id, "다른 일"));
        assert!(fire_routine_with(&id, "점검", "check-b", true).unwrap(), "a second run started");
        worker.print(&[
            json!({"type":"system","subtype":"task_notification","task_id":"CI","tool_use_id":"kid","status":"completed","summary":"CI"}),
            running(&[]),
        ]);
        eventually(SOON, "the run never ended", || !routine_running(&id, "점검"));
        worker.close(&[]);
    });
}

/// Claude reads the end of a task inside another bot's turn and says nothing
/// of it. The bot is asked once to report it to the one that waits, for all
/// that ended together, and the user's chat shows no such request.
#[test]
fn a_result_read_in_someone_elses_turn_is_reported_once() {
    paths::testing::with_home("owed-inside", || {
        let [lead, other] = ["lead", "other"].map(test_id);
        let worker = Worker::new(&[&lead, &other]);
        let id = worker.id.clone();
        tell_agent(&lead, &id, "둘 다 봐줘").unwrap();
        worker.gets("둘 다 봐줘");
        worker.answers_and_runs("보고 있어요", &["CI 감시", "배포 감시"]);
        hears_once(&lead, &id, "보고 있어요");
        tell_agent(&other, &id, "이것도").unwrap();
        worker.gets("이것도");
        worker.print(&[init(), running(&["배포 감시"]), running(&[])]);
        worker.print(&[says("이건 했어요"), result("이건 했어요")]);
        hears_once(&other, &id, "이건 했어요");

        worker.gets(ASKED);
        let asked = prompts_of(&id).pop().unwrap();
        assert!(asked.contains("[crew system]") && asked.contains(&format!("@{lead}")), "{asked}");
        assert!(asked.contains("CI 감시") && asked.contains("배포 감시"), "{asked}");
        assert!(waiting_map().get(&lead).is_some_and(|on| on.contains(&id)), "it waits on the turn that reports");
        worker.answers("둘 다 끝났어요");
        hears_once(&lead, &id, "둘 다 끝났어요");
        worker.gets_nothing_more("");
        assert_eq!(heard(&other, "둘 다 끝났어요"), 0);
        assert!(!crate::transcript::messages(&id).iter().any(|m| m.text.contains(ASKED)));
        assert!(!waiting_map().contains_key(&lead));

        worker.close(&[&lead, &other]);
    });
}

/// A dev server never ends. The bot that asked for it shows as waiting, and
/// its finish is held, only until the bot that runs it takes another message.
/// What the work brings after that still comes, and wakes it once.
#[test]
fn work_that_never_ends_does_not_hold_the_askers_finish() {
    for reported in [false, true] {
        paths::testing::with_home("owed-finish", || {
            let [lead, other] = ["lead", "other"].map(test_id);
            let worker = Worker::new(&[&lead, &other]);
            let id = worker.id.clone();
            let waits = |asker: &str| waiting_map().get(asker).is_some_and(|on| on.contains(&id));
            let done = |asker: &str| crate::notify::times_said(asker, "done");
            // The daemon's status ticker.
            let ready = std::cell::RefCell::new(HashSet::new());
            let tick = || release_held_finishes(&mut ready.borrow_mut());
            let ticks = || {
                (0..8).for_each(|_| {
                    tick();
                    std::thread::sleep(Duration::from_millis(100));
                })
            };

            tell_agent(&lead, &id, "서버 띄워줘").unwrap();
            worker.gets("서버 띄워줘");
            worker.answers_and_runs("서버 띄웠어요", &["개발 서버"]);
            hears_once(&lead, &id, "서버 띄웠어요");
            wait_idle(&lead);
            ticks();
            assert!(waits(&lead), "it waits on the work until another message comes");
            assert_eq!(done(&lead), 0, "done was said while it waits");

            // Another bot's message, whose own answer is whole.
            tell_agent(&other, &id, "이것도").unwrap();
            worker.gets("이것도");
            assert!(!waits(&lead), "another message ends the wait");
            worker.answers("했어요");
            hears_once(&other, &id, "했어요");
            for asker in [&lead, &other] {
                eventually(SOON, "done was never said", || {
                    tick();
                    done(asker) > 0
                });
            }
            ticks();
            assert_eq!((done(&lead), done(&other)), (1, 1), "said once each");
            assert!(!waits(&lead) && !waits(&other), "the server still runs, and nobody waits on it");

            // It ends after all.
            if reported {
                send_agent(&id, "하나 더").unwrap();
                worker.gets("하나 더");
                worker.print(&[init(), running(&[]), says("더 했어요"), result("더 했어요")]);
                worker.gets(ASKED);
                worker.answers("서버가 꺼졌어요");
            } else {
                let off = "서버가 꺼졌어요";
                worker.print(&[running(&[]), init(), says(off), result(off)]);
            }
            hears_once(&lead, &id, "서버가 꺼졌어요");
            worker.gets_nothing_more("");
            assert_eq!(prompts_of(&lead).len(), 2, "woken once for each reply");
            assert_eq!(prompts_of(&other).len(), 1);
            eventually(SOON, "the result's own turn was not said", || {
                tick();
                done(&lead) == 2
            });
            assert!(!waits(&lead));
            worker.close(&[&lead, &other]);
        });
    }
}

/// The answer goes out before the turn has wound up. The bot that asked waits
/// on what still runs all that time too, or it would be said to be done.
#[test]
fn the_asker_waits_on_running_work_while_the_turn_winds_up() {
    paths::testing::with_home("owed-winds-up", || {
        let lead = test_id("lead");
        let worker = Worker::new(&[&lead]);
        let id = worker.id.clone();
        *SLOW_END.lock().unwrap() = Some(id.clone());
        tell_agent(&lead, &id, "서버 띄워줘").unwrap();
        worker.gets("서버 띄워줘");
        worker.answers_and_runs("서버 띄웠어요", &["개발 서버"]);
        eventually(SOON, "the turn did not end", || {
            let busy = agent_busy(&id).unwrap_or(true);
            assert!(waiting_map().get(&lead).is_some_and(|on| on.contains(&id)), "it stopped waiting");
            !busy
        });
        *SLOW_END.lock().unwrap() = None;
        hears_once(&lead, &id, "서버 띄웠어요");
        worker.close(&[&lead]);
    });
}

/// The bot that asked speaks again before its first work ends, and the answer
/// to that says nothing of the work. It is still reported. What ended in the
/// turn that started it is not: the answer to that turn is its result.
#[test]
fn work_that_ends_while_the_same_bot_is_answered_is_reported() {
    for same_turn in [false, true] {
        paths::testing::with_home("owed-same", || {
            let lead = test_id("lead");
            let worker = Worker::new(&[&lead]);
            let id = worker.id.clone();
            tell_agent(&lead, &id, "CI 봐줘").unwrap();
            worker.gets("CI 봐줘");
            if same_turn {
                worker.print(&[init(), running(&["CI 감시"]), running(&[]), says("CI 통과했어요"), result("CI 통과했어요")]);
                hears_once(&lead, &id, "CI 통과했어요");
            } else {
                worker.answers_and_runs("보고 있어요", &["CI 감시"]);
                hears_once(&lead, &id, "보고 있어요");
                tell_agent(&lead, &id, "이것도").unwrap();
                worker.gets("이것도");
                worker.print(&[init(), running(&[]), says("이건 했어요"), result("이건 했어요")]);
                hears_once(&lead, &id, "이건 했어요");
                worker.gets(ASKED);
                let asked = prompts_of(&id).pop().unwrap();
                assert!(asked.contains("CI 감시") && asked.contains("If you already told them"), "{asked}");
                worker.answers("CI 통과했어요");
                hears_once(&lead, &id, "CI 통과했어요");
            }
            worker.gets_nothing_more("");
            assert_eq!(prompts_of(&lead).len(), if same_turn { 1 } else { 3 }, "woken once for each reply");
            worker.close(&[&lead]);
        });
    }
}

/// Work of the user's, or of a routine, ends inside another bot's turn, whose
/// answer the user does not read. The bot says it once in its own chat. Not
/// when the user's own turn saw the end, or a reply in the chat told it.
#[test]
fn the_users_work_that_ends_in_a_bots_turn_is_told_in_the_chat() {
    for case in ["user", "routine", "users-turn", "merged", "stopped"] {
        paths::testing::with_home("owed-user", || {
            let lead = test_id("lead");
            let worker = Worker::new(&[&lead]);
            let id = worker.id.clone();
            if case == "routine" {
                submit_delivery(&id, "배포 봐줘", true, None, TurnOrigin::routine("아침")).unwrap();
            } else {
                send_agent(&id, "배포 봐줘").unwrap();
            }
            worker.gets("배포 봐줘");
            worker.answers_and_runs("보고 있어요", &["배포 감시"]);
            worker.sealed("보고 있어요");
            if case == "stopped" {
                interrupt_turn(&id).unwrap();
            }
            if case == "users-turn" {
                send_agent(&id, "이것도").unwrap();
            } else {
                tell_agent(&lead, &id, "이것도").unwrap();
            }
            worker.gets("이것도");
            if case == "merged" {
                // In one go, as Claude does: it gets a moment to answer, no more.
                let both = "CI와 배포 둘 다 끝";
                worker.print(&[
                    init(),
                    running(&["CI 감시"]),
                    says("이건 했어요"),
                    result("이건 했어요"),
                    running(&[]),
                    init(),
                    says(both),
                    result(both),
                ]);
                worker.sealed(both);
                worker.gets(ASKED);
                assert!(!prompts_of(&id).pop().unwrap().contains("배포 감시"));
                worker.answers("CI 통과했어요");
                hears_once(&lead, &id, "CI 통과했어요");
            } else {
                worker.print(&[init(), running(&[]), says("이건 했어요"), result("이건 했어요")]);
            }
            worker.sealed("이건 했어요");
            if matches!(case, "user" | "routine") {
                worker.gets(ASKED_FOR_USER);
                assert!(prompts_of(&id).pop().unwrap().contains("배포 감시"));
                worker.answers_and_runs("배포 끝났어요", &["배포 다시"]);
                worker.sealed("배포 끝났어요");
                let row = crate::transcript::messages(&id).into_iter().find(|m| m.text == "배포 끝났어요").unwrap();
                assert_eq!(row.peer, None, "it is in the bot's own chat");
                // What a report leaves is not asked for again.
                tell_agent(&lead, &id, "하나 더").unwrap();
                worker.gets("하나 더");
                worker.print(&[init(), running(&[]), says("더 했어요"), result("더 했어요")]);
                hears_once(&lead, &id, "더 했어요");
            }
            worker.gets_nothing_more(case);
            assert_eq!(heard(&lead, "배포 끝났어요"), 0, "{case}: the user's result");
            worker.close(&[&lead]);
        });
    }
}

/// A bot on another PC asks this PC's representative. Its request ends with
/// the first answer, so what the work brings later goes in a tell, and is
/// never taken for the answer to the next request.
#[test]
fn a_late_result_for_another_pc_goes_in_a_tell() {
    for own_reply in [false, true] {
        paths::testing::with_home("owed-remote", || {
            let worker = Worker::new(&[]);
            let id = worker.id.clone();
            let alias = format!("owed{own_reply}");
            let wire = std::cell::RefCell::new(crate::remote::test_rep(&alias, &id));
            let lee = format!("{alias}/acc_lee000000000");
            let ask = |job: &str, text: &str| crate::remote::test_tell(&alias, &id, "acc_lee000000000", job, text);
            let sent = std::cell::RefCell::new(Vec::<Value>::new());
            let frames = |kind: &str| {
                sent.borrow_mut().extend(std::iter::from_fn(|| wire.borrow_mut().try_recv().ok()));
                sent.borrow().iter().filter(|f| f["type"] == kind).cloned().collect::<Vec<_>>()
            };
            ask("job1", "CI 봐줘");
            worker.gets("CI 봐줘");
            worker.answers_and_runs("보고 있어요", &["CI 감시"]);
            worker.sealed("보고 있어요");
            eventually(SOON, "the first request did not end", || frames("done").len() == 1);

            if own_reply {
                // The next request waits while the CLI tells how the first ended.
                worker.print(&[running(&[]), init()]);
                eventually(SOON, "no turn of its own", || agent_busy(&id).unwrap());
                ask("job2", "이것도");
                worker.print(&[says("CI 통과했어요"), result("CI 통과했어요")]);
                worker.gets("이것도");
                assert_eq!(frames("done").len(), 1, "the next request ended unanswered");
                worker.answers("이건 했어요");
            } else {
                ask("job2", "이것도");
                worker.gets("이것도");
                worker.print(&[init(), running(&[]), says("이건 했어요"), result("이건 했어요")]);
            }
            worker.gets(ASKED);
            let asked = prompts_of(&id).pop().unwrap();
            assert!(asked.contains(&format!("crew tell {lee} ")) && asked.contains("CI 감시"), "{asked}");
            tell_with(&id, &lee, "CI 결과: 통과", false).unwrap();
            worker.answers("알렸어요");
            worker.sealed("알렸어요");
            worker.gets_nothing_more("");
            let replies: Vec<(Value, Value)> =
                frames("reply").into_iter().map(|f| (f["id"].clone(), f["text"].clone())).collect();
            assert_eq!(replies, [(json!("job1"), json!("보고 있어요")), (json!("job2"), json!("이건 했어요"))]);
            let done: Vec<Value> = frames("done").into_iter().map(|f| f["id"].clone()).collect();
            assert_eq!(done, [json!("job1"), json!("job2")]);
            let tells = frames("tell");
            assert_eq!(tells.len(), 1, "{tells:?}");
            assert_eq!(tells[0]["text"], "CI 결과: 통과");
            crate::remote::drop_test_link(&alias);
            worker.close(&[]);
        });
    }
}

/// The next message comes in the moment the bot is free, while the end of its
/// last turn is still being wound up. That end leaves the new turn alone: its
/// answer reaches the bot that asked, here or on another PC.
#[test]
fn a_turn_that_starts_as_the_last_one_ends_wakes_the_bot_that_asked() {
    paths::testing::with_home("owed-tail", || {
        let lead = test_id("lead");
        let worker = Worker::new(&[&lead]);
        let id = worker.id.clone();
        *SLOW_END.lock().unwrap() = Some(id.clone());
        for n in 1..=3 {
            tell_agent(&lead, &id, &format!("질문 {n}")).unwrap();
            worker.gets(&format!("질문 {n}"));
            worker.answers(&format!("답 {n}"));
            worker.sealed(&format!("답 {n}"));
        }
        for n in 1..=3 {
            hears_once(&lead, &id, &format!("답 {n}"));
        }
        *SLOW_END.lock().unwrap() = None;
        worker.close(&[&lead]);
    });
}

/// The same, for a bot on another PC.
#[test]
fn a_turn_that_starts_as_the_last_one_ends_answers_another_pc() {
    paths::testing::with_home("owed-tail-far", || {
        let worker = Worker::new(&[]);
        let id = worker.id.clone();
        let wire = std::cell::RefCell::new(crate::remote::test_rep("owedtail", &id));
        *SLOW_END.lock().unwrap() = Some(id.clone());
        for n in 1..=3 {
            crate::remote::test_tell("owedtail", &id, "acc_lee000000000", &format!("job{n}"), &format!("질문 {n}"));
            worker.gets(&format!("질문 {n}"));
            worker.answers(&format!("답 {n}"));
            worker.sealed(&format!("답 {n}"));
        }
        *SLOW_END.lock().unwrap() = None;
        let sent = std::cell::RefCell::new(Vec::<Value>::new());
        let frames = |kind: &str| {
            sent.borrow_mut().extend(std::iter::from_fn(|| wire.borrow_mut().try_recv().ok()));
            sent.borrow().iter().filter(|f| f["type"] == kind).cloned().collect::<Vec<_>>()
        };
        eventually(SOON, "not every request ended", || frames("done").len() == 3);
        let replies: Vec<Value> = frames("reply").into_iter().map(|f| f["text"].clone()).collect();
        assert_eq!(replies, ["답 1", "답 2", "답 3"]);
        crate::remote::drop_test_link("owedtail");
        worker.close(&[]);
    });
}

/// Work left by the turn that reports gets no report of its own.
#[test]
fn a_report_does_not_bring_another() {
    paths::testing::with_home("owed-chain", || {
        let [lead, other] = ["lead", "other"].map(test_id);
        let worker = Worker::new(&[&lead, &other]);
        let id = worker.id.clone();
        tell_agent(&lead, &id, "봐줘").unwrap();
        worker.gets("봐줘");
        worker.answers_and_runs("보고 있어요", &["CI 감시"]);
        worker.sealed("보고 있어요");
        send_agent(&id, "이것도").unwrap();
        worker.gets("이것도");
        worker.print(&[init(), running(&[]), says("했어요"), result("했어요")]);
        worker.gets(ASKED);
        worker.answers_and_runs("다시 보고 있어요", &["CI 다시"]);
        worker.sealed("다시 보고 있어요");
        send_agent(&id, "하나 더").unwrap();
        worker.gets("하나 더");
        worker.print(&[init(), running(&[]), says("또 했어요"), result("또 했어요")]);
        worker.sealed("또 했어요");
        worker.gets_nothing_more("");
        worker.close(&[&lead, &other]);
    });
}

/// Two bots' tasks end almost together. Claude opens a turn that says nothing
/// and answers both in one reply, which is nobody's. Each bot gets a report.
#[test]
fn results_for_two_bots_in_one_reply_are_reported_to_each() {
    paths::testing::with_home("owed-merged", || {
        let [lead, other] = ["lead", "other"].map(test_id);
        let worker = Worker::new(&[&lead, &other]);
        let id = worker.id.clone();
        tell_agent(&lead, &id, "CI 봐줘").unwrap();
        worker.gets("CI 봐줘");
        worker.answers_and_runs("CI 보는 중", &["CI 감시"]);
        hears_once(&lead, &id, "CI 보는 중");
        tell_agent(&other, &id, "배포 봐줘").unwrap();
        worker.gets("배포 봐줘");
        worker.answers_and_runs("배포 보는 중", &["CI 감시", "배포 감시"]);
        hears_once(&other, &id, "배포 보는 중");

        let both = "CI와 배포 둘 다 끝";
        worker.print(&[
            running(&["배포 감시"]),
            init(),
            running(&[]),
            result(""),
            init(),
            says(both),
            result(both),
        ]);
        worker.sealed("CI와 배포 둘 다 끝");
        for _ in 0..2 {
            worker.gets(ASKED);
            let asked = prompts_of(&id).pop().unwrap();
            let ci = asked.contains(&format!("@{lead}"));
            assert_eq!((asked.contains("CI 감시"), asked.contains("배포 감시")), (ci, !ci), "{asked}");
            worker.answers(if ci { "CI 결과예요" } else { "배포 결과예요" });
        }
        hears_once(&lead, &id, "CI 결과예요");
        hears_once(&other, &id, "배포 결과예요");
        worker.gets_nothing_more("");
        assert_eq!(heard(&lead, "배포 결과예요") + heard(&other, "CI 결과예요"), 0);
        assert_eq!(heard(&lead, "둘 다 끝") + heard(&other, "둘 다 끝"), 0);
        worker.close(&[&lead, &other]);
    });
}

/// The report waits behind what is already in line and cuts no turn.
#[test]
fn a_report_waits_its_turn() {
    paths::testing::with_home("owed-line", || {
        let [lead, other] = ["lead", "other"].map(test_id);
        let worker = Worker::new(&[&lead, &other]);
        let id = worker.id.clone();
        tell_agent(&lead, &id, "봐줘").unwrap();
        worker.gets("봐줘");
        worker.answers_and_runs("보고 있어요", &["CI 감시"]);
        worker.sealed("보고 있어요");
        tell_agent(&other, &id, "첫째").unwrap();
        worker.gets("첫째");
        send_agent(&id, "둘째").unwrap();
        tell_agent(&other, &id, "셋째").unwrap();
        worker.print(&[init(), running(&[]), says("첫째 끝"), result("첫째 끝")]);
        worker.gets("둘째");
        worker.print(&[init()]);
        std::thread::sleep(LATER);
        assert!(agent_busy(&id).unwrap(), "the turn was cut");
        // Asked for after the report was: it comes after it, on its own.
        tell_agent(&lead, &id, "넷째").unwrap();
        worker.print(&[says("둘째 끝"), result("둘째 끝")]);
        worker.gets("셋째");
        worker.answers("셋째 끝");
        worker.gets(ASKED);
        assert!(!prompts_of(&id).pop().unwrap().contains("넷째"));
        worker.answers("CI 끝");
        worker.gets("넷째");
        worker.answers("넷째 끝");
        hears_once(&lead, &id, "CI 끝");
        hears_once(&lead, &id, "넷째 끝");
        hears_once(&other, &id, "셋째 끝");
        worker.gets_nothing_more("");
        worker.close(&[&lead, &other]);
    });
}

/// No report is asked for once nobody needs it. A `--fyi` is no report.
#[test]
fn no_report_when_nobody_waits_for_it() {
    for case in ["stopped", "stopped-after", "reset", "asker-gone", "worker-gone", "told", "told-while-asked", "fyi", "endless"] {
        paths::testing::with_home("owed-none", || {
            let [lead, other] = ["lead", "other"].map(test_id);
            let worker = Worker::new(&[&lead, &other]);
            let id = worker.id.clone();
            tell_agent(&lead, &id, "봐줘").unwrap();
            worker.gets("봐줘");
            if case == "stopped" {
                worker.print(&[init(), running(&["CI 감시"])]);
                eventually(SOON, "the task was not seen", || crate::owed_work::running_for(&id, &lead).is_some());
                interrupt_turn(&id).unwrap();
                // A CLI that is slow to end the stopped turn is started again,
                // and the next message with it: not what this is about.
                eventually(SOON, "the stopped turn did not end", || headless_turns(&id) == 0);
            } else {
                worker.answers_and_runs("보고 있어요", &["CI 감시"]);
                worker.sealed("보고 있어요");
            }
            match case {
                "stopped-after" => interrupt_turn(&id).unwrap(),
                "reset" => {
                    reset_agent(&id, false).unwrap();
                    worker.gets_nothing_more(case);
                    worker.close(&[&lead, &other]);
                    return;
                }
                _ => {}
            }
            send_agent(&id, "이것도").unwrap();
            worker.gets("이것도");
            if case != "endless" {
                worker.print(&[init(), running(&[])]);
                eventually(SOON, "the end was not seen", || crate::owed_work::running_for(&id, &lead).is_none());
            } else {
                worker.print(&[init()]);
            }
            match case {
                "asker-gone" => remove_agent(&lead).unwrap(),
                "told" => drop(tell_with(&id, &lead, "CI 끝났어요", false).unwrap()),
                "fyi" => drop(tell_fyi(&id, &lead, "CI 끝났어요").unwrap()),
                _ => {}
            }
            if case == "told-while-asked" {
                // The request already waits in line when the bot tells.
                send_agent(&id, "하나 더").unwrap();
                worker.print(&[says("했어요"), result("했어요")]);
                worker.gets("하나 더");
                worker.print(&[init()]);
                let waits = || inbox().lock().unwrap().get(&id).is_some_and(|q| q.iter().any(|item| item.report));
                eventually(SOON, "no request in line", waits);
                tell_with(&id, &lead, "CI 끝났어요", false).unwrap();
                worker.print(&[says("더 했어요"), result("더 했어요")]);
            } else {
                worker.print(&[says("했어요"), result("했어요")]);
            }
            if case.starts_with("told") {
                // The bot that was told answers, as a tell is answered.
                worker.gets("noted");
                worker.answers("네");
                worker.sealed("네");
            } else {
                worker.sealed("했어요");
            }
            if case == "worker-gone" {
                remove_agent(&id).unwrap();
                // It may have been asked just before it went.
                worker.read.set(prompts_of(&id).len());
            }
            if case == "fyi" {
                worker.gets(ASKED);
                worker.answers("CI 끝");
                hears_once(&lead, &id, "CI 끝");
            }
            worker.gets_nothing_more(case);
            worker.close(&[&lead, &other]);
        });
    }
}

/// grok and codex, whose watch ends after the user had a turn of their own:
/// the reply they start then is still for the bot that asked.
#[test]
fn grok_and_codex_results_go_to_the_bot_that_asked() {
    for cli in ["grok", "codex"] {
        paths::testing::with_home("owed-other-cli", || {
            crate::transcript::set_seal_hook(on_assistant_sealed);
            let lead = test_id("lead");
            let other = Worker::new(&[&lead]);
            let bot = test_id("maker");
            if cli == "grok" {
                fake_acp(&bot, "grok", &["--always-approve"]);
            } else {
                fake_codex(&bot);
            }
            tell_agent(&lead, &bot, "watch").unwrap();
            hears_once(&lead, &bot, "CI 끝나면 알려줄게요");
            eventually(SOON, "the watch was not shown", || watch_of(&bot) == ["Watch PR 12 CI"]);
            wait_idle(&bot);
            send_agent(&bot, "hello").unwrap();
            eventually(SOON, "the user got no answer", || {
                assistant_texts(&bot).iter().any(|t| t.starts_with("answer 2"))
            });
            wait_idle(&bot);
            end_watch();
            hears_once(&lead, &bot, "CI 통과했어요");
            assert_eq!(heard(&lead, "answer 2"), 0, "{cli}: the user's answer went to the bot");
            std::thread::sleep(LATER);
            assert_eq!(heard(&lead, "[crew "), 2, "{cli}: more than the two replies");
            other.close(&[&lead, &bot]);
        });
    }
}
