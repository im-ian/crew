use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::paths;
use crate::protocol::AgentStatus;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusTarget {
    pub kind: String,
    pub id: String,
    /// Ready-made sentence. Used by the native notification and as the UI fallback.
    pub body: String,
    /// `done` | `blocked` | `routine_failed`. The UI renders these in its own language.
    #[serde(default)]
    pub event: String,
    /// Bot name for `done` / `blocked`, routine name for `routine_failed`.
    #[serde(default)]
    pub name: String,
}

/// Fire a desktop notification when a bot finishes or becomes blocked.
/// `no_finish` is a stop, or a turn another bot asked for. Neither is a finish
/// the user should hear about; blocked still is.
pub fn should_notify(prev: AgentStatus, next: AgentStatus, no_finish: bool) -> bool {
    if next == AgentStatus::Blocked && prev != AgentStatus::Blocked {
        return true;
    }
    if no_finish {
        return false;
    }
    prev == AgentStatus::Working && next == AgentStatus::Idle
}

/// A finish that stays quiet under lead-only notifications: the bot is in a
/// group another bot leads. "Needs a look" still notifies, and so does a
/// finish that leaves a question card open: both wait on the user, and the
/// lead cannot answer them in the bot's place.
pub fn quiet_for_lead(next: AgentStatus, lead_only: bool, led_by_another: bool, asking: bool) -> bool {
    lead_only && led_by_another && next != AgentStatus::Blocked && !asking
}

/// Whether a finish of `agent_id` stays quiet right now, with lead-only
/// notifications on. The one rule for both the OS notification and the
/// window's titlebar notice, which reads it as `AgentInfo::finish_quiet`.
pub fn finish_quiet(agent_id: &str, groups: &[crate::groups::SidebarGroup], asking: bool) -> bool {
    quiet_for_lead(
        AgentStatus::Idle,
        true,
        crate::groups::led_by_another(groups, agent_id),
        asking,
    )
}

pub fn notify_body(name: &str, next: AgentStatus, lang: &str) -> String {
    match (next == AgentStatus::Blocked, lang == "en") {
        (true, true) => format!("{name} needs a look"),
        (true, false) => format!("{name} 확인이 필요해요."),
        (false, true) => format!("{name} finished"),
        (false, false) => format!("{name} 작업을 마쳤어요."),
    }
}

pub fn routine_fail_body(routine: &str, lang: &str) -> String {
    if lang == "en" {
        format!("Routine \"{routine}\" failed")
    } else {
        format!("루틴 \"{routine}\" 실행에 실패했어요.")
    }
}

/// Where clicking the notification should land: the bot's chat.
pub fn focus_scope(target: &str) -> (&'static str, &str) {
    ("agent", target)
}

/// A scheduled routine could not start. Same focus + notification path as a status
/// change. `target` is a bot id.
pub fn routine_failed(target: &str, routine: &str) {
    let body = routine_fail_body(routine, &paths::locale());
    let (kind, id) = focus_scope(target);
    write_focus(kind, id, &body, "routine_failed", routine);
    crate::webpush::fan_out(crate::webpush::Notice {
        agent: id.to_string(),
        title: "Crew".into(),
        status: body.clone(),
        preview: None,
        event: "routine_failed",
    });
    if paths::ui_is_live() {
        return;
    }
    notify("Crew", &body);
}

pub fn maybe_status_notify(
    agent_id: &str,
    name: &str,
    prev: AgentStatus,
    next: AgentStatus,
    no_finish: bool,
) {
    if !should_notify(prev, next, no_finish) {
        return;
    }
    // Read only when the setting is on: a frame comes with every status change.
    if next != AgentStatus::Blocked
        && paths::lead_only_notify()
        && finish_quiet(
            agent_id,
            &crate::groups::load().unwrap_or_default(),
            crate::transcript::has_pending_choice(agent_id),
        )
    {
        return;
    }
    let body = notify_body(name, next, &paths::locale());
    let (kind, id) = ("agent", agent_id);
    let event = if next == AgentStatus::Blocked {
        "blocked"
    } else {
        "done"
    };
    write_focus(kind, id, &body, event, name);
    #[cfg(test)]
    said_log().lock().unwrap_or_else(|e| e.into_inner()).push((agent_id.to_string(), event.to_string()));
    // Phones hear the same notices, past the same checks.
    crate::webpush::fan_out(crate::webpush::Notice {
        agent: agent_id.to_string(),
        title: name.to_string(),
        status: body.clone(),
        // A card left waiting says what it decides better than the reply.
        preview: crate::transcript::pending_card_title(agent_id)
            .or_else(|| crate::transcript::last_reply_text(agent_id))
            .as_deref()
            .and_then(crate::webpush::preview_text),
        event,
    });
    if paths::ui_is_live() {
        return;
    }
    notify("Crew", &body);
}

pub fn question_due_body(name: &str, lang: &str) -> String {
    if lang == "en" {
        format!("{name}'s question you put off is back")
    } else {
        format!("{name}의 미뤘던 질문이에요.")
    }
}

/// A question card the user put off is back: told as a new question is.
pub fn question_due(agent_id: &str, name: &str, title: &str) {
    let body = question_due_body(name, &paths::locale());
    write_focus("agent", agent_id, &body, "question", name);
    crate::webpush::fan_out(crate::webpush::Notice {
        agent: agent_id.to_string(),
        title: name.to_string(),
        status: body.clone(),
        preview: crate::webpush::preview_text(title),
        event: "question",
    });
    // Tests never pop a notice on the Mac they run on.
    if cfg!(test) || paths::ui_is_live() {
        return;
    }
    notify("Crew", &body);
}

/// A CLI's sign-in ran out: told once for every bot on it, opening `agent`'s
/// chat, where the line with the login button is.
pub fn login_needed(agent_id: &str, name: &str, body: &str) {
    write_focus("agent", agent_id, body, "login", name);
    crate::webpush::fan_out(crate::webpush::Notice {
        agent: agent_id.to_string(),
        title: name.to_string(),
        status: body.to_string(),
        preview: None,
        event: "login",
    });
    if cfg!(test) || paths::ui_is_live() {
        return;
    }
    notify("Crew", body);
}

pub fn focus_path() -> PathBuf {
    paths::home_dir().join("pending-focus.json")
}

pub fn write_focus(kind: &str, id: &str, body: &str, event: &str, name: &str) {
    write_focus_at(
        &focus_path(),
        &FocusTarget {
            kind: kind.to_string(),
            id: id.to_string(),
            body: body.to_string(),
            event: event.to_string(),
            name: name.to_string(),
        },
    );
}

pub fn write_focus_at(path: &Path, target: &FocusTarget) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(raw) = serde_json::to_string(target) {
        let _ = fs::write(path, raw);
    }
}

pub fn peek_focus() -> Option<FocusTarget> {
    peek_focus_at(&focus_path())
}

pub fn peek_focus_at(path: &Path) -> Option<FocusTarget> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn take_focus() -> Option<FocusTarget> {
    take_focus_at(&focus_path())
}

pub fn take_focus_at(path: &Path) -> Option<FocusTarget> {
    let hit = peek_focus_at(path)?;
    let _ = fs::remove_file(path);
    Some(hit)
}

pub fn notify(title: &str, body: &str) {
    if !paths::notifications_enabled() {
        return;
    }
    let body = crate::secrets::redact(body);
    let script = format!(
        "display notification {} with title {}",
        applescript_str(&body),
        applescript_str(title)
    );
    let _ = Command::new("osascript").args(["-e", &script]).status();
}

fn applescript_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' | '\r' => out.push(' '),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Every notice said, by bot, in order. The focus file keeps only the last,
/// so a second "done" right after the first hid it from a test.
#[cfg(test)]
fn said_log() -> &'static std::sync::Mutex<Vec<(String, String)>> {
    static SAID: std::sync::OnceLock<std::sync::Mutex<Vec<(String, String)>>> = std::sync::OnceLock::new();
    SAID.get_or_init(Default::default)
}

/// How many times `event` was said for `agent`.
#[cfg(test)]
pub(crate) fn times_said(agent: &str, event: &str) -> usize {
    said_log()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(a, e)| a == agent && e == event)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lead_only_quiets_a_led_bots_finish_but_not_a_look_or_a_question() {
        // Off, or a lead / loose bot / group with no lead: as before.
        assert!(!quiet_for_lead(AgentStatus::Idle, false, true, false));
        assert!(!quiet_for_lead(AgentStatus::Idle, true, false, false));
        // A bot another one leads: its finish is quiet.
        assert!(quiet_for_lead(AgentStatus::Idle, true, true, false));
        // Waiting on the user still reaches the user.
        assert!(!quiet_for_lead(AgentStatus::Blocked, true, true, false));
        assert!(!quiet_for_lead(AgentStatus::Idle, true, true, true));
    }

    #[test]
    fn applescript_escapes_quotes() {
        assert_eq!(applescript_str(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(applescript_str("line\nbreak"), "\"line break\"");
    }

    #[test]
    fn notifies_on_finish_and_blocked_only() {
        assert!(should_notify(
            AgentStatus::Working,
            AgentStatus::Idle,
            false
        ));
        assert!(should_notify(
            AgentStatus::Idle,
            AgentStatus::Blocked,
            false
        ));
        assert!(should_notify(
            AgentStatus::Working,
            AgentStatus::Blocked,
            false
        ));
        assert!(should_notify(AgentStatus::Idle, AgentStatus::Blocked, true));
        assert!(!should_notify(
            AgentStatus::Working,
            AgentStatus::Idle,
            true
        ));
        assert!(!should_notify(
            AgentStatus::Blocked,
            AgentStatus::Blocked,
            false
        ));
        assert!(!should_notify(AgentStatus::Idle, AgentStatus::Idle, false));
        assert!(!should_notify(
            AgentStatus::Working,
            AgentStatus::Working,
            false
        ));
    }

    #[test]
    fn bodies_follow_the_language() {
        assert_eq!(notify_body("Ada", AgentStatus::Idle, "en"), "Ada finished");
        assert_eq!(
            notify_body("Ada", AgentStatus::Blocked, "en"),
            "Ada needs a look"
        );
        assert_eq!(
            notify_body("에이다", AgentStatus::Idle, "ko"),
            "에이다 작업을 마쳤어요."
        );
        assert_eq!(routine_fail_body("brief", "en"), "Routine \"brief\" failed");
        assert!(routine_fail_body("brief", "ko").contains("실패"));
    }

    #[test]
    fn focus_scope_is_the_bot() {
        assert_eq!(focus_scope("alpha"), ("agent", "alpha"));
        assert_eq!(focus_scope("#room"), ("agent", "#room"));
        assert_eq!(focus_scope("#"), ("agent", "#"));
    }

    #[test]
    fn focus_file_roundtrips_and_take_consumes() {
        let dir = std::env::temp_dir().join(format!(
            "crew-focus-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pending-focus.json");
        write_focus_at(
            &path,
            &FocusTarget {
                kind: "agent".into(),
                id: "alpha".into(),
                body: "춘식이 작업을 마쳤어요.".into(),
                event: "done".into(),
                name: "춘식이".into(),
            },
        );
        let peek = peek_focus_at(&path).expect("peek");
        assert_eq!(peek.kind, "agent");
        assert_eq!(peek.id, "alpha");
        let taken = take_focus_at(&path).expect("take");
        assert_eq!(taken.id, "alpha");
        assert!(take_focus_at(&path).is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}
