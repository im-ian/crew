//! A line with skills picked into it: the chat shows each `/name`, the bot
//! hears the skill's text in that place.

use super::daemon_tests::{
    ask_secret, eventually, fake_bot_running, headless_status, secret_row, test_id, typed, wait_idle,
};
use super::*;
use crate::protocol::SkillUse;
use std::path::Path;

const SOON: Duration = Duration::from_secs(10);

fn pick(name: &str, at: usize) -> SkillUse {
    // What a window sends as the text is not used.
    SkillUse { name: name.into(), at, body: "not the skill's text".into() }
}

fn skill(name: &str, body: &str) {
    crate::skills::save(name, body, "", None, None, None).unwrap();
}

fn rewrite(name: &str, body: &str) {
    crate::skills::save(name, body, "", None, Some(name), None).unwrap();
}

/// A bot that writes each prompt it gets, ended by a `|`.
fn listening(prefix: &str) -> (String, PathBuf) {
    let bot = test_id(prefix);
    let log = paths::home_dir().join(format!("heard-{bot}"));
    fake_bot_running(&bot, &format!("printf '%s|' \"$last\" >> '{}'", log.display()));
    wait_idle(&bot);
    (bot, log)
}

fn prompts(log: &Path) -> String {
    fs::read_to_string(log).unwrap_or_default()
}

fn hears(bot: &str, log: &Path, what: &str) -> String {
    eventually(SOON, what, || prompts(log).contains(what));
    wait_idle(bot);
    prompts(log)
}

fn request(request: Request) -> Vec<Event> {
    let (shutdown, _) = tokio::sync::watch::channel(false);
    dispatch(request, &shutdown)
}

fn send(bot: &str, text: &str, skills: Vec<SkillUse>) -> Result<(), String> {
    match &request(Request::Send { agent: bot.into(), text: text.into(), steer: false, keep_order: false, id: None, skills })[..] {
        [Event::Ok] => Ok(()),
        [Event::Error { message }] => Err(message.clone()),
        other => panic!("{other:?}"),
    }
}

fn line(bot: &str, text: &str) -> Option<ChatMessage> {
    crate::transcript::messages(bot).into_iter().find(|m| m.role == Role::User && m.text == text)
}

fn texts_kept(row: &ChatMessage) -> Vec<(&str, usize, &str)> {
    row.skills.iter().map(|s| (s.name.as_str(), s.at, s.body.as_str())).collect()
}

#[test]
fn a_picked_skill_shows_its_name_and_is_heard_in_full() {
    paths::testing::with_home("skill-line", || {
        let (bot, log) = listening("skilled");
        skill("daily", "오늘 한 일을 정리해 줘.\n세 줄로.");
        skill("tone", "존댓말로 답해 줘.");
        // A `/daily` typed by hand beside the picked one stays as written.
        send(&bot, "먼저 /daily 해 줘, /tone /daily 말고", vec![pick("tone", 15), pick("daily", 3)]).unwrap();
        let heard = hears(&bot, &log, "존댓말로 답해 줘.");
        assert!(heard.contains("먼저 오늘 한 일을 정리해 줘.\n세 줄로. 해 줘, 존댓말로 답해 줘. /daily 말고"), "{heard}");

        let row = line(&bot, "먼저 /daily 해 줘, /tone /daily 말고").expect("the line as typed");
        assert_eq!(
            texts_kept(&row),
            [("daily", 3, "오늘 한 일을 정리해 줘.\n세 줄로."), ("tone", 15, "존댓말로 답해 줘.")]
        );

        // The line keeps what was sent, whatever happens to the skill.
        rewrite("daily", "내일 할 일");
        crate::skills::remove("tone").unwrap();
        assert_eq!(line(&bot, &row.text).unwrap().skills, row.skills);
        // A new session is told what the last one heard.
        let recap = crate::transcript::recap(&bot).expect("a recap");
        assert!(recap.contains("세 줄로.") && !recap.contains("/tone /daily"), "{recap}");
        remove_agent(&bot).unwrap();
    });
}

#[test]
fn a_skill_the_bot_cannot_use_is_not_sent() {
    paths::testing::with_home("skill-line-no", || {
        let (bot, log) = listening("refused");
        let only = crate::skills::Only { bots: vec!["someone-else".into()], groups: vec![] };
        crate::skills::save("theirs", "남의 것", "", Some(only), None, None).unwrap();
        skill("mine", "내 것");
        std::fs::write(paths::home_dir().join("skills").join("hollow.md"), "").unwrap();

        for (text, picks, name) in [
            ("/theirs", vec![pick("theirs", 0)], "theirs"),
            ("/gone 해 줘", vec![pick("gone", 0)], "gone"),
            ("/hollow", vec![pick("hollow", 0)], "hollow"),
            // Not where the line has it.
            ("해 줘 /mine", vec![pick("mine", 0)], "mine"),
            // Two on the same word.
            ("/mine", vec![pick("mine", 0), pick("mine", 0)], "mine"),
        ] {
            let why = send(&bot, text, picks.clone()).unwrap_err();
            assert!(why.contains(&format!("/{name}")), "{why}");
            assert!(hold_send(&bot, text, None, &picks).is_err(), "{text}");
        }
        assert!(crate::transcript::messages(&bot).iter().all(|m| m.role != Role::User));
        assert!(crate::held::of(&bot).is_empty());
        assert_eq!(prompts(&log), "");
        remove_agent(&bot).unwrap();
    });
}

#[test]
fn a_skill_holding_a_secret_is_not_sent() {
    paths::testing::with_home("skill-line-secret", || {
        let (bot, log) = listening("secretive");
        let value = "hunter2-SKILL-51ce";
        let name = format!("PW_{}", bot.to_ascii_uppercase().replace(|c: char| !c.is_ascii_alphanumeric(), "_"));
        skill("login", &format!("비밀번호는 {value} 야"));
        // Held before the value was a secret.
        hold_send(&bot, "/login", Some("u-before"), &[pick("login", 0)]).unwrap();
        let SecretStart::Opened(card_id, _rx) = ask_secret(&bot, &name) else {
            panic!("a card should open");
        };
        answer_secret(&bot, &secret_row(&bot, &card_id).id, typed(value, "login-7731"), false).unwrap();
        // The sweep that follows a new secret covers the text a line carries.
        crate::held::mask_texts(&crate::secrets::masks());
        let held = serde_json::to_string(&crate::held::of(&bot)).unwrap();
        assert!(held.contains("비밀번호는") && !held.contains(value), "{held}");
        crate::held::forget(&bot);

        let why = send(&bot, "/login", vec![pick("login", 0)]).unwrap_err();
        assert!(why.contains(&name) && !why.contains(value), "{why}");
        assert!(line(&bot, "/login").is_none());
        assert!(!prompts(&log).contains(value));
        remove_agent(&bot).unwrap();
    });
}

#[test]
fn a_skill_that_starts_with_a_command_runs_as_one() {
    paths::testing::with_home("skill-line-command", || {
        let (bot, log) = listening("commanding");
        skill("tidy", "/compact keep the API notes");
        send(&bot, "/tidy", vec![pick("tidy", 0)]).unwrap();
        let heard = hears(&bot, &log, "keep the API notes");
        assert!(heard.starts_with("/compact keep the API notes"), "{heard}");
        remove_agent(&bot).unwrap();
    });
}

#[test]
fn a_waiting_line_is_edited_and_keeps_the_text_it_had() {
    paths::testing::with_home("skill-line-edit", || {
        let (bot, log) = listening("edited");
        skill("daily", "처음 본문");
        skill("tone", "존댓말로");
        headless_status(&bot, AgentStatus::Working);
        send(&bot, "/daily 해 줘", vec![pick("daily", 0)]).unwrap();
        let row = line(&bot, "/daily 해 줘").unwrap();
        assert!(row.queued);
        // Changed while the line waits: the line keeps what it was sent with,
        // and a skill added by the edit is read now.
        rewrite("daily", "나중 본문");
        let edit = |text: &str, skills: Vec<SkillUse>| {
            request(Request::EditQueued { agent: bot.clone(), message_id: row.id.clone(), text: text.into(), skills })
        };
        assert!(matches!(&edit("/gone", vec![pick("gone", 0)])[..], [Event::Error { .. }]));
        // The window's chip came back with the line, so it carries that text.
        let back = SkillUse { name: "daily".into(), at: 2, body: "처음 본문".into() };
        assert!(matches!(&edit("꼭 /daily /tone", vec![back, pick("tone", 9)])[..], [Event::Ok]));
        let edited = line(&bot, "꼭 /daily /tone").unwrap();
        assert_eq!(texts_kept(&edited), [("daily", 2, "처음 본문"), ("tone", 9, "존댓말로")]);

        // One picked again carries the skill as it is now, and is read anew.
        let again = SkillUse { name: "daily".into(), at: 0, body: "나중 본문".into() };
        assert!(matches!(&edit("/daily /tone", vec![again, pick("tone", 7)])[..], [Event::Ok]));
        let repicked = line(&bot, "/daily /tone").unwrap();
        assert_eq!(texts_kept(&repicked), [("daily", 0, "나중 본문"), ("tone", 7, "존댓말로")]);

        headless_status(&bot, AgentStatus::Idle);
        pump_inbox_inner(&bot);
        let heard = hears(&bot, &log, "존댓말로");
        assert!(heard.contains("나중 본문 존댓말로"), "{heard}");
        remove_agent(&bot).unwrap();
    });
}

#[test]
fn a_waiting_line_still_says_the_text_after_a_restart() {
    paths::testing::with_home("skill-line-restart", || {
        let (bot, log) = listening("restarted");
        skill("daily", "재시작 뒤 본문");
        headless_status(&bot, AgentStatus::Working);
        send(&bot, "/daily", vec![pick("daily", 0)]).unwrap();
        crate::skills::remove("daily").unwrap();
        clear_inbox(&bot);
        let agent = configs().lock().unwrap().get(&bot).cloned().unwrap();
        restore_waiting(&Config { agents: vec![agent] });
        headless_status(&bot, AgentStatus::Idle);
        pump_inbox_inner(&bot);
        let heard = hears(&bot, &log, "재시작 뒤 본문");
        assert!(!heard.contains("/daily"), "{heard}");
        remove_agent(&bot).unwrap();
    });
}

#[test]
fn a_held_line_is_sent_with_the_text_of_the_moment_it_was_typed() {
    paths::testing::with_home("skill-line-held", || {
        let (bot, log) = listening("sleeping");
        skill("daily", "잠들기 전 본문");
        hold_send(&bot, "/daily 부탁해", Some("u-skill"), &[pick("daily", 0)]).unwrap();
        rewrite("daily", "깨어난 뒤 본문");
        crate::fallback::clear_limited("claude");
        tick_held();
        let heard = hears(&bot, &log, "부탁해");
        assert!(heard.contains("잠들기 전 본문 부탁해"), "{heard}");
        assert_eq!(texts_kept(&line(&bot, "/daily 부탁해").unwrap()), [("daily", 0, "잠들기 전 본문")]);
        remove_agent(&bot).unwrap();
    });
}

/// A window from before this sends no picks, and its words go as they are.
#[test]
fn a_line_without_picks_is_sent_as_written() {
    paths::testing::with_home("skill-line-old", || {
        let (bot, log) = listening("plain");
        skill("daily", "본문");
        let old: Request = serde_json::from_value(serde_json::json!({
            "type": "send", "agent": bot, "text": "이건 /daily 라고 친 글", "steer": false,
        }))
        .unwrap();
        assert!(matches!(&request(old)[..], [Event::Ok]));
        let heard = hears(&bot, &log, "친 글");
        assert!(heard.contains("이건 /daily 라고 친 글"), "{heard}");
        let row = line(&bot, "이건 /daily 라고 친 글").unwrap();
        assert!(row.skills.is_empty());
        assert!(!serde_json::to_string(&row).unwrap().contains("skills"));
        remove_agent(&bot).unwrap();
    });
}
