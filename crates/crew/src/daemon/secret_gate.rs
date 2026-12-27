//! No notes, lesson, rating reason, routine or skill keeps a secret's value
//! through a request to the daemon: `handle_client` asks here before it acts
//! on one, or sends it on to a router. Only the text that
//! comes in is looked at: an append passes whatever the notes already hold,
//! and a save without the line that holds a value goes through.

use crate::protocol::{Request, SkillOp};
use crate::secrets::Held;

/// Which text of a request holds the value.
#[derive(Debug, Clone, Copy)]
enum Field {
    Notes,
    GroupNotes,
    TeamNotes,
    RoutineName,
    RoutinePrompt,
    RoutineSchedule,
    Lesson,
    Reason,
    SkillName,
    SkillAbout,
    SkillBody,
}

fn texts(req: &Request) -> Vec<(Field, &str)> {
    match req {
        Request::SaveNotes { text, .. } => vec![(Field::Notes, text)],
        Request::TeamMemorySet { text, .. } | Request::TeamMemoryAppend { text, .. } => vec![(Field::TeamNotes, text)],
        Request::GroupAdd { memory: Some(text), .. } => vec![(Field::GroupNotes, text)],
        // A schedule in words becomes the name and the prompt. An edited one
        // is kept as cron alone, so `EditRoutine` has none to look at.
        Request::AddRoutine { name, schedule, prompt, .. } => vec![
            (Field::RoutinePrompt, prompt),
            (Field::RoutineName, name),
            (Field::RoutineSchedule, schedule),
        ],
        Request::EditRoutine { name, prompt, .. } => [(Field::RoutinePrompt, prompt), (Field::RoutineName, name)]
            .into_iter()
            .filter_map(|(field, text)| Some((field, text.as_deref()?)))
            .collect(),
        Request::LessonPut { text, .. } => vec![(Field::Lesson, text)],
        Request::FeedbackLesson { text: Some(text), .. } => vec![(Field::Lesson, text)],
        // A thumb up keeps no reason. The quote is the reply's own words.
        Request::FeedbackRate { up: Some(false), reason, .. } => vec![(Field::Reason, reason)],
        Request::Skill { op: SkillOp::Add { name, about, body, .. }, .. } => {
            vec![(Field::SkillBody, body), (Field::SkillName, name), (Field::SkillAbout, about)]
        }
        Request::Skill { op: SkillOp::Edit { rename, about, body, .. }, .. } => {
            [(Field::SkillBody, body), (Field::SkillName, rename), (Field::SkillAbout, about)]
                .into_iter()
                .filter_map(|(field, text)| Some((field, text.as_deref()?)))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Why `req` is not saved, or None when it may be.
pub(super) fn refusal(req: &Request, by_bot: bool) -> Option<String> {
    let (field, held) = texts(req).into_iter().find_map(|(field, text)| {
        let held = crate::secrets::held_in(text).or_else(|| match field {
            // As these are kept: on one line, their spaces single.
            Field::Lesson | Field::Reason | Field::SkillAbout => crate::secrets::held_in(&text.split_whitespace().collect::<Vec<_>>().join(" ")),
            _ => None,
        })?;
        Some((field, held))
    })?;
    let ko = crate::paths::locale() == "ko";
    Some(if by_bot {
        // Neither the secret nor the place: a bot could go on to guess with
        // them.
        match ko {
            true => "시크릿 값이 들어 있어서 저장하지 않았어요. 값을 빼고 다시 저장해 주세요.".into(),
            false => "Not saved: the text holds a secret's value. Take the value out and save it again.".into(),
        }
    } else if matches!(req, Request::LessonPut { .. } | Request::FeedbackRate { .. }) {
        // The window words these itself, beside what is being written.
        format!("{}{}", crate::protocol::SECRET_IN_TEXT, held.name.unwrap_or_default())
    } else {
        say(field, &held, ko)
    })
}

/// The refusal as the user reads it.
fn say(field: Field, held: &Held, ko: bool) -> String {
    let n = held.line;
    if ko {
        let place = match field {
            Field::Notes => format!("{n}번째 줄에"),
            Field::GroupNotes => format!("그룹 메모리 {n}번째 줄에"),
            Field::TeamNotes => format!("팀 공용 메모 {n}번째 줄에"),
            Field::RoutineName => "루틴 이름에".into(),
            Field::RoutinePrompt => format!("프롬프트 {n}번째 줄에"),
            Field::RoutineSchedule => "일정에".into(),
            Field::Lesson => "규칙에".into(),
            Field::Reason => "평가 이유에".into(),
            Field::SkillName => "스킬 이름에".into(),
            Field::SkillAbout => "스킬 설명에".into(),
            Field::SkillBody => format!("스킬 본문 {n}번째 줄에"),
        };
        let what = match &held.name {
            Some(name) => format!("시크릿 {name}의 값이"),
            None => "방금 지우거나 바꾼 시크릿의 값이".into(),
        };
        format!("{place} {what} 있어서 저장하지 않았어요. 값을 빼고 다시 저장해 주세요.")
    } else {
        let place = match field {
            Field::Notes => format!("Line {n}"),
            Field::GroupNotes => format!("Line {n} of the group memory"),
            Field::TeamNotes => format!("Line {n} of the team memory"),
            Field::RoutineName => "The routine's name".into(),
            Field::RoutinePrompt => format!("Line {n} of the prompt"),
            Field::RoutineSchedule => "The schedule".into(),
            Field::Lesson => "The rule".into(),
            Field::Reason => "The reason".into(),
            Field::SkillName => "The skill's name".into(),
            Field::SkillAbout => "The skill's description".into(),
            Field::SkillBody => format!("Line {n} of the skill's text"),
        };
        let what = match &held.name {
            Some(name) => format!("the value of the secret {name}"),
            None => "the value of a secret just deleted or changed".into(),
        };
        format!("{place} holds {what}, so it was not saved. Take the value out and save again.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::{Notes, Save};
    use crate::paths::testing::with_home;

    const VALUE: &str = "zq-gate-value-1";
    const PHRASE: &str = "open zq sesame";

    fn notes(text: &str) -> Request {
        Request::SaveNotes { notes: Notes::Bot { agent: "bot-a".into() }, text: text.into(), how: Save::Append }
    }

    fn lesson(text: &str) -> Request {
        Request::FeedbackLesson { agent: "bot-a".into(), mark: "m1".into(), keep: Some(true), text: Some(text.into()), same: None }
    }

    fn routine(name: &str, schedule: &str, prompt: &str) -> Request {
        Request::AddRoutine {
            agent: "bot-a".into(),
            name: name.into(),
            schedule: schedule.into(),
            prompt: prompt.into(),
            skip_if_running: false,
        }
    }

    fn edit(name: Option<&str>, prompt: Option<&str>) -> Request {
        Request::EditRoutine {
            agent: "bot-a".into(),
            key: "r1".into(),
            name: name.map(Into::into),
            schedule: None,
            prompt: prompt.map(Into::into),
            skip_if_running: Some(true),
        }
    }

    fn rate(up: bool, reason: &str) -> Request {
        Request::FeedbackRate { agent: "bot-a".into(), id: "m1".into(), up: Some(up), reason: reason.into(), quote: "ok".into() }
    }

    fn team(text: &str) -> Request {
        Request::TeamMemoryAppend { alias: None, bot: None, text: text.into() }
    }

    #[test]
    fn the_user_hears_which_secret_and_line_and_a_bot_neither() {
        with_home("secret-gate", || {
            crate::secrets::keep_for_test("KEY", VALUE);
            crate::secrets::keep_for_test("PHRASE", PHRASE);
            let held = format!("first\nsecond {VALUE}\nthird");
            let group = Request::GroupAdd {
                name: "app".into(),
                bots: vec![],
                folder: None,
                lead: None,
                new_lead: None,
                worktree: None,
                memory: Some(held.clone()),
            };
            for (req, place, name) in [
                (notes(&held), "2번째 줄", "KEY"),
                (team(&held), "팀 공용 메모 2번째 줄", "KEY"),
                (
                    Request::TeamMemorySet { alias: None, bot: None, text: held.clone(), version: Some(1) },
                    "팀 공용 메모 2번째 줄",
                    "KEY",
                ),
                // As the masking sees it: an encoded form too.
                (notes("a b\nenEtZ2F0ZS12YWx1ZS0x"), "2번째 줄", "KEY"),
                (group, "그룹 메모리 2번째 줄", "KEY"),
                (routine("daily", "0 9 * * *", &held), "프롬프트 2번째 줄", "KEY"),
                (routine(VALUE, "0 9 * * *", "go"), "루틴 이름", "KEY"),
                (routine("", &format!("매일 9시에 {VALUE}"), ""), "일정", "KEY"),
                (edit(Some(VALUE), None), "루틴 이름", "KEY"),
                (edit(None, Some(&held)), "프롬프트 2번째 줄", "KEY"),
                (lesson(VALUE), "규칙", "KEY"),
                // A lesson is kept on one line with single spaces.
                (lesson("say open   zq\nsesame"), "규칙", "PHRASE"),
            ] {
                let user = refusal(&req, false).unwrap_or_else(|| panic!("kept: {req:?}"));
                assert!(user.contains(place) && user.contains(&format!("시크릿 {name}의")), "{user}");
                assert!(!user.contains(VALUE), "{user}");
                let bot = refusal(&req, true).unwrap();
                assert_eq!(bot, "시크릿 값이 들어 있어서 저장하지 않았어요. 값을 빼고 다시 저장해 주세요.");
            }

            let put = Request::LessonPut { agent: "bot-a".into(), id: None, text: VALUE.into(), keep: true };
            assert_eq!(refusal(&put, false).unwrap(), format!("{}KEY", crate::protocol::SECRET_IN_TEXT));
            for (reason, name) in [(VALUE, "KEY"), ("open   zq  sesame", "PHRASE")] {
                let marked = refusal(&rate(false, reason), false).unwrap();
                assert_eq!(marked, format!("{}{name}", crate::protocol::SECRET_IN_TEXT));
            }
            assert_eq!(refusal(&rate(true, VALUE), false), None);
            assert_eq!(refusal(&rate(false, "too long"), false), None);

            for clean in [notes("a plain note"), routine("daily", "0 9 * * *", "go"), edit(None, None), lesson("short")] {
                assert_eq!(refusal(&clean, false), None, "{clean:?}");
            }

            crate::paths::write_locale("en");
            let user = refusal(&notes(&held), false).unwrap();
            assert!(user.contains("Line 2") && user.contains("secret KEY"), "{user}");
            assert_eq!(
                refusal(&notes(&held), true).unwrap(),
                "Not saved: the text holds a secret's value. Take the value out and save it again."
            );

            // Deleted a moment ago: still masked, so still not kept.
            crate::paths::write_locale("ko");
            crate::secrets::with_store(|s, v| s.forget(&crate::secrets::Scope::All, "KEY", v)).unwrap();
            let user = refusal(&notes(&held), false).unwrap();
            assert!(user.contains("2번째 줄에 방금 지우거나 바꾼 시크릿"), "{user}");
            crate::secrets::drop_late(crate::secrets::after_late());
            assert_eq!(refusal(&notes(&held), false), None);
        });
    }

    #[cfg(unix)]
    #[test]
    fn saves_over_the_socket_are_checked() {
        use std::io::{BufRead, Write};
        with_home("gate-sock", || {
            let path = crate::paths::home_dir().join("s.sock");
            let rt = tokio::runtime::Runtime::new().unwrap();
            let _guard = rt.enter();
            let listener = tokio::net::UnixListener::bind(&path).unwrap();
            let (stop, _) = tokio::sync::watch::channel(false);
            rt.spawn(async move {
                while let Ok((stream, _)) = listener.accept().await {
                    tokio::spawn(super::super::handle_client(stream, stop.clone()));
                }
            });
            let send = |req: Request| -> crate::protocol::Event {
                let mut conn = std::os::unix::net::UnixStream::connect(&path).unwrap();
                writeln!(conn, "{}", req.to_line().unwrap()).unwrap();
                let mut line = String::new();
                std::io::BufReader::new(conn).read_line(&mut line).unwrap();
                serde_json::from_str(&line).unwrap()
            };
            use crate::protocol::Event;
            let shared = |text: &str, how: Save| {
                send(Request::SaveNotes { notes: Notes::Shared { agent: None }, text: text.into(), how })
            };

            // Written before the value was a secret.
            let old = format!("keep\nold {VALUE}\n");
            crate::memory::write_shared(&old).unwrap();
            crate::secrets::keep_for_test("KEY", VALUE);

            assert!(matches!(shared("new line", Save::Append), Event::Ok));
            let now = crate::memory::read_shared();
            assert_eq!(now, format!("{old}new line\n"));
            assert!(matches!(shared(VALUE, Save::Append), Event::Error { .. }));
            // The whole text still holds the old line.
            let Event::Error { message } = shared(&now, Save::Replace { base: now.clone() }) else { panic!() };
            assert!(message.contains("2번째 줄") && message.contains("KEY"), "{message}");
            assert_eq!(crate::memory::read_shared(), now);
            assert!(matches!(shared("keep\n", Save::Replace { base: "stale".into() }), Event::NotesChanged));
            assert!(matches!(shared("keep\n", Save::Replace { base: now }), Event::Ok));
            assert_eq!(crate::memory::read_shared(), "keep\n");

            let put = |text: &str| send(Request::LessonPut { agent: "bot-a".into(), id: None, text: text.into(), keep: true });
            let Event::Error { message } = put(VALUE) else { panic!() };
            assert_eq!(message, format!("{}KEY", crate::protocol::SECRET_IN_TEXT));
            assert!(crate::feedback::get("bot-a").lessons.is_empty());
            assert!(matches!(put("short answers"), Event::Ok));
            assert_eq!(crate::feedback::get("bot-a").lessons.len(), 1);

            let Event::Error { message } = send(rate(false, VALUE)) else { panic!() };
            assert_eq!(message, format!("{}KEY", crate::protocol::SECRET_IN_TEXT));
            assert!(crate::feedback::get("bot-a").marks.is_empty());
            assert!(matches!(send(rate(false, "too long")), Event::Ok));
            assert_eq!(crate::feedback::get("bot-a").marks[0].reason, "too long");

            // Refused before it goes to a router: with none joined, a clean
            // line gets as far as asking which one.
            let Event::Error { message } = send(team(VALUE)) else { panic!() };
            assert!(message.contains("KEY"), "{message}");
            let Event::Error { message } = send(team("a new line")) else { panic!() };
            assert!(message.contains("라우터"), "{message}");
        });
    }

    #[test]
    fn who_may_save() {
        use crate::caller::Caller;
        let put = Request::LessonPut { agent: "bot-b".into(), id: None, text: "x".into(), keep: true };
        for caller in [Caller::Bot("bot-a".into()), Caller::Escaped] {
            assert!(super::super::authorize(&caller, put.clone()).is_err(), "{caller:?}");
            assert!(super::super::authorize(&caller, rate(true, "")).is_err(), "{caller:?}");
            assert!(super::super::authorize(&caller, notes("x")).is_ok(), "{caller:?}");
        }
        assert!(super::super::authorize(&Caller::App, put).is_ok());
    }
}
