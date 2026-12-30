//! What a bot said the user could send next, kept per bot for the composer.
//!
//! A bot ends a reply with `[crew next: <words>]` (`rows::next_say`). The
//! daemon takes the words off as the reply is sealed and keeps the newest one
//! here, so a window and a phone both get it with the bot's info. Only a reply
//! the user sees in the bot's chat counts: one with no such line clears it, and
//! one to a teammate leaves it. The user's own words clear it too, and turning
//! the setting off hides it. In memory only: a restart of the daemon starts with none.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// A suggestion, and the message id of the reply that made it: the same words
/// on a later reply are another suggestion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub words: String,
    pub reply: String,
}

fn store() -> &'static Mutex<HashMap<String, Suggestion>> {
    static STORE: OnceLock<Mutex<HashMap<String, Suggestion>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The suggestions of the reply being written, oldest first.
fn pending() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static PENDING: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Text of the reply being written, before its markers are taken off: keep
/// the suggestions until the reply is sealed. `whole` is the reply so far
/// (it replaces what was seen), else it is lines that add to it. A line must
/// be whole here: one cut in two says nothing in either half.
pub fn see(agent: &str, raw: &str, whole: bool) {
    let found = crate::rows::next_says(raw);
    if let Ok(mut m) = pending().lock() {
        let seen = m.entry(agent.to_string()).or_default();
        if whole {
            seen.clear();
        }
        seen.extend(found);
        if seen.is_empty() {
            m.remove(agent);
        }
    }
}

/// `raw`, the end of the reply being written, was taken back.
pub fn unsee(agent: &str, raw: &str) {
    let gone = crate::rows::next_says(raw).len();
    if let Ok(mut m) = pending().lock() {
        if let Some(seen) = m.get_mut(agent) {
            seen.truncate(seen.len().saturating_sub(gone));
            if seen.is_empty() {
                m.remove(agent);
            }
        }
    }
}

/// A new turn starts. What the one before it left half said is gone; the
/// suggestion on offer stays, since a turn for a teammate does not end it.
pub fn begin(agent: &str) {
    if let Ok(mut m) = pending().lock() {
        m.remove(agent);
    }
}

/// The user said something to the bot: what was on offer is spent.
pub fn spend(agent: &str) {
    if let Ok(mut m) = store().lock() {
        m.remove(agent);
    }
}

/// A reply the user sees in the bot's chat is sealed: remember the suggestion
/// it carried (`raw` when its markers are still on it, else what `see` took),
/// or forget the old one. `reply` is its message id.
pub fn on_reply(agent: &str, reply: &str, raw: &str) {
    let seen = pending().lock().ok().and_then(|mut m| m.remove(agent)?.pop());
    let found = crate::rows::next_say(raw)
        .or(seen)
        .filter(|_| crate::paths::next_suggest());
    if let Ok(mut m) = store().lock() {
        match found {
            Some(words) => {
                let reply = reply.to_string();
                m.insert(agent.to_string(), Suggestion { words, reply });
            }
            None => {
                m.remove(agent);
            }
        }
    }
}

/// The reply ended with no row of its own to seal. A marker may still have
/// been all of it, or all that came after a question card; else the turn said
/// nothing, and the suggestion on offer stays. `reply` is an id of its own.
pub fn on_no_reply(agent: &str, reply: &str) {
    if pending().lock().is_ok_and(|m| m.contains_key(agent)) {
        on_reply(agent, reply, "");
    }
}

pub fn of(agent: &str) -> Option<Suggestion> {
    if !crate::paths::next_suggest() {
        return None;
    }
    store().lock().ok()?.get(agent).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(agent: &str) -> Option<String> {
        of(agent).map(|s| s.words)
    }

    #[test]
    fn the_newest_reply_decides_and_the_switch_hides_it() {
        crate::paths::testing::with_home("suggest-store", || {
            on_reply("a", "m1", "끝냈어요.\n[crew next: 머지해줘]");
            assert_eq!(words("a").as_deref(), Some("머지해줘"));
            on_reply("a", "m1", "다른 답이에요.");
            assert_eq!(words("a"), None);
            on_reply("a", "m1", "[crew next: 다시]");
            crate::paths::write_next_suggest(false);
            assert_eq!(words("a"), None);
            on_reply("a", "m1", "[crew next: 꺼진 뒤]");
            crate::paths::write_next_suggest(true);
            assert_eq!(words("a"), None);
        });
    }

    #[test]
    fn a_suggestion_seen_while_writing_is_kept_at_the_seal() {
        crate::paths::testing::with_home("suggest-seen", || {
            // The row has its markers off by the time it is sealed.
            see("b", "끝냈어요.\n[crew next: 머지해줘]", false);
            see("b", "\n", false);
            on_reply("b", "m1", "끝냈어요.");
            assert_eq!(words("b").as_deref(), Some("머지해줘"));
            // A line half said when its turn ended is not the next turn's.
            see("b", "[crew next: 끊긴 말]", false);
            begin("b");
            assert_eq!(words("b").as_deref(), Some("머지해줘"));
            on_no_reply("b", "m2");
            assert_eq!(words("b").as_deref(), Some("머지해줘"));
            spend("b");
            assert_eq!(words("b"), None);
            on_reply("b", "m1", "답만 있어요.");
            assert_eq!(words("b"), None);
        });
    }
}
