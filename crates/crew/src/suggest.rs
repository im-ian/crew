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

/// A sealed reply's raw text: remember its suggestion, or forget the old one.
pub fn on_reply(agent: &str, raw: &str) {
    let found = crate::rows::next_say(raw).filter(|_| crate::paths::next_suggest());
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
}
