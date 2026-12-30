//! What a bot said the user could send next, kept per bot for the composer.
//!
//! A bot ends a reply with `[crew next: <words>]` (`rows::next_say`). The
//! daemon takes the words off as the reply is sealed and keeps the newest one
//! here, so a window and a phone both get it with the bot's info. A reply with
//! no such line clears it, and so does turning the setting off.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

fn store() -> &'static Mutex<HashMap<String, String>> {
    static STORE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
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
        }
    }
}

/// The reply ended with no row of its own to seal: a marker was all of it, or
/// all that came after a question card.
pub fn on_no_reply(agent: &str) {
    if pending().lock().is_ok_and(|m| m.get(agent).is_some_and(|seen| !seen.is_empty())) {
        on_reply(agent, "");
    }
}

/// A new turn starts: the suggestion of the reply before it is spent.
pub fn forget(agent: &str) {
    if let Ok(mut m) = pending().lock() {
        m.remove(agent);
    }
    if let Ok(mut m) = store().lock() {
        m.remove(agent);
    }
}

/// A sealed reply: remember the suggestion it carried (`raw` when its
/// markers are still on it, else what `see` took), or forget the old one.
pub fn on_reply(agent: &str, raw: &str) {
    let seen = pending().lock().ok().and_then(|mut m| m.remove(agent)?.pop());
    let found = crate::rows::next_say(raw)
        .or(seen)
        .filter(|_| crate::paths::next_suggest());
    if let Ok(mut m) = store().lock() {
        match found {
            Some(words) => {
                m.insert(agent.to_string(), words);
            }
            None => {
                m.remove(agent);
            }
        }
    }
}

pub fn of(agent: &str) -> Option<String> {
    if !crate::paths::next_suggest() {
        return None;
    }
    store().lock().ok()?.get(agent).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_reply_decides_and_the_switch_hides_it() {
        crate::paths::testing::with_home("suggest-store", || {
            on_reply("a", "끝냈어요.\n[crew next: 머지해줘]");
            assert_eq!(of("a").as_deref(), Some("머지해줘"));
            on_reply("a", "다른 답이에요.");
            assert_eq!(of("a"), None);
            on_reply("a", "[crew next: 다시]");
            crate::paths::write_next_suggest(false);
            assert_eq!(of("a"), None);
            on_reply("a", "[crew next: 꺼진 뒤]");
            crate::paths::write_next_suggest(true);
            assert_eq!(of("a"), None);
        });
    }

    #[test]
    fn a_suggestion_seen_while_writing_is_kept_at_the_seal() {
        crate::paths::testing::with_home("suggest-seen", || {
            // The row has its markers off by the time it is sealed.
            see("b", "끝냈어요.\n[crew next: 머지해줘]", false);
            see("b", "\n", false);
            on_reply("b", "끝냈어요.");
            assert_eq!(of("b").as_deref(), Some("머지해줘"));
            // A turn with no words does not bring it back.
            forget("b");
            assert_eq!(of("b"), None);
            on_reply("b", "답만 있어요.");
            assert_eq!(of("b"), None);
        });
    }
}
