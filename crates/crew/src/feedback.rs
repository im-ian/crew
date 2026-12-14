//! What the user thought of a bot's replies: a thumbs up or down on a reply,
//! with an optional reason on a down. Kept per bot in `feedback.json` in the
//! Crew home, so the window and a paired phone see the same marks. The raw
//! marks stay here; only the short lessons drawn from them reach the bot
//! (docs/design/feedback.md).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::paths;

/// Most marks a bot keeps. Past this the oldest goes: they are history, and
/// the lessons already hold what they taught.
pub const MAX_ITEMS: usize = 500;
/// Longest reason, in characters: one line.
pub const REASON_MAX: usize = 80;
/// Longest quote of the reply kept beside a mark, in characters.
const QUOTE_MAX: usize = 160;
/// Longest message id; ids are short, this only bounds what a caller sends.
const ID_MAX: usize = 200;

static LOCK: Mutex<()> = Mutex::new(());

/// One mark on one reply.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Mark {
    /// The reply's message id.
    pub id: String,
    /// Thumbs up (true) or down (false).
    pub up: bool,
    /// Why, for a down: the picked reasons and the typed line, as one line.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// The start of the reply, so the list reads without the chat.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quote: String,
    /// When it was left, in milliseconds.
    pub ts: i64,
    /// The lesson it went into, once one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lesson: Option<String>,
}

/// A bot's marks, newest last, and the lessons drawn from them.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct BotFeedback {
    #[serde(default)]
    pub marks: Vec<Mark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lessons: Vec<Lesson>,
}

/// A line the bot reads: one thing to keep doing or to avoid.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Lesson {
    pub id: String,
    /// Keep doing it (true) or avoid it (false).
    pub keep: bool,
    pub text: String,
    /// How many marks it stands for.
    pub count: u32,
    /// The newest of those marks, in milliseconds.
    pub last: i64,
    /// Pinned by the user: never merged or dropped on its own.
    #[serde(default)]
    pub pinned: bool,
    /// Written or changed by the user: never dropped on its own.
    #[serde(default)]
    pub own: bool,
    /// Pushed out to stay within the limit: kept to be put back, not read by the bot.
    #[serde(default)]
    pub dropped: bool,
}

impl BotFeedback {
    fn is_empty(&self) -> bool {
        self.marks.is_empty() && self.lessons.is_empty()
    }
}

type All = BTreeMap<String, BotFeedback>;

fn path() -> PathBuf {
    paths::home_dir().join("feedback.json")
}

fn read() -> All {
    fs::read_to_string(path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn write(all: &All) -> Result<(), String> {
    if all.is_empty() {
        return match fs::remove_file(path()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("write feedback: {e}")),
        };
    }
    fs::create_dir_all(paths::home_dir()).map_err(|e| format!("write feedback: {e}"))?;
    let raw = serde_json::to_vec_pretty(all).map_err(|e| e.to_string())?;
    paths::write_atomic(&path(), &raw).map_err(|e| format!("write feedback: {e}"))
}

/// Runs `f` on one bot's feedback under the lock, and saves what it leaves.
pub(crate) fn update<T>(
    agent: &str,
    f: impl FnOnce(&mut BotFeedback) -> Result<T, String>,
) -> Result<T, String> {
    if agent.trim().is_empty() {
        return Err("feedback needs a bot".into());
    }
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = read();
    let mine = all.entry(agent.to_string()).or_default();
    let out = f(mine)?;
    if mine.is_empty() {
        all.remove(agent);
    }
    write(&all)?;
    Ok(out)
}

/// A bot's marks and lessons.
pub fn get(agent: &str) -> BotFeedback {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    read().remove(agent).unwrap_or_default()
}

fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(max).collect()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Leaves, changes or takes back the mark on one reply. `up: None` takes it
/// back. A reason is kept only on a down. Returns the bot's feedback after.
pub fn rate(
    agent: &str,
    id: &str,
    up: Option<bool>,
    reason: &str,
    quote: &str,
) -> Result<BotFeedback, String> {
    let id = id.trim();
    if id.is_empty() || id.chars().count() > ID_MAX || id.chars().any(char::is_control) {
        return Err("that reply cannot be marked".into());
    }
    if reason.chars().count() > REASON_MAX * 3 {
        return Err(format!("a reason is one line of up to {REASON_MAX} characters"));
    }
    update(agent, |mine| {
        let at = mine.marks.iter().position(|m| m.id == id);
        match (up, at) {
            (None, Some(i)) => {
                mine.marks.remove(i);
            }
            (None, None) => {}
            (Some(up), at) => {
                let reason = if up { String::new() } else { one_line(reason, REASON_MAX) };
                let quote = one_line(quote, QUOTE_MAX);
                match at {
                    Some(i) => {
                        let m = &mut mine.marks[i];
                        // A new side is a new mark: what it taught before no longer holds.
                        if m.up != up {
                            m.lesson = None;
                            m.ts = now_ms();
                        }
                        m.up = up;
                        m.reason = reason;
                        if !quote.is_empty() {
                            m.quote = quote;
                        }
                    }
                    None => {
                        mine.marks.push(Mark { id: id.to_string(), up, reason, quote, ts: now_ms(), lesson: None });
                        if mine.marks.len() > MAX_ITEMS {
                            let extra = mine.marks.len() - MAX_ITEMS;
                            mine.marks.drain(..extra);
                        }
                    }
                }
            }
        }
        Ok(mine.clone())
    })
}

/// Forget a bot's feedback, as when the bot is removed.
pub fn clear(agent: &str) -> Result<(), String> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = read();
    if all.remove(agent).is_some() {
        write(&all)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::testing::with_home;

    #[test]
    fn a_mark_is_left_changed_and_taken_back() {
        with_home("feedback-rate", || {
            assert!(get("dev").marks.is_empty());
            let fb = rate("dev", "m1", Some(true), "ignored on an up", "PR #612 올렸어요.").unwrap();
            assert_eq!(fb.marks.len(), 1);
            assert!(fb.marks[0].up);
            assert_eq!(fb.marks[0].reason, "", "an up keeps no reason");
            assert_eq!(fb.marks[0].quote, "PR #612 올렸어요.");
            // Switching to a down keeps one mark, with the reason on one line.
            let fb = rate("dev", "m1", Some(false), "너무 길어요 ·\n결론부터", "").unwrap();
            assert_eq!(fb.marks.len(), 1);
            assert!(!fb.marks[0].up);
            assert_eq!(fb.marks[0].reason, "너무 길어요 · 결론부터");
            assert_eq!(fb.marks[0].quote, "PR #612 올렸어요.", "an empty quote keeps the old one");
            // Another bot's marks are its own.
            rate("qa", "m1", Some(true), "", "").unwrap();
            assert_eq!(get("dev").marks.len(), 1);
            // Taking it back removes it; taking back nothing is no error.
            assert!(rate("dev", "m1", None, "", "").unwrap().marks.is_empty());
            assert!(rate("dev", "m1", None, "", "").unwrap().marks.is_empty());
            assert_eq!(get("qa").marks.len(), 1);
        });
    }

    #[test]
    fn a_reason_and_a_quote_are_cut_to_one_line() {
        with_home("feedback-cut", || {
            let long = "가".repeat(REASON_MAX + 20);
            let fb = rate("dev", "m1", Some(false), &long, &"x".repeat(400)).unwrap();
            assert_eq!(fb.marks[0].reason.chars().count(), REASON_MAX);
            assert_eq!(fb.marks[0].quote.chars().count(), QUOTE_MAX);
            assert!(rate("dev", "m2", Some(false), &"y".repeat(REASON_MAX * 3 + 1), "").is_err());
        });
    }

    #[test]
    fn a_bad_mark_is_refused_and_the_oldest_goes_past_the_limit() {
        with_home("feedback-bad", || {
            assert!(rate("", "m1", Some(true), "", "").is_err());
            assert!(rate("dev", " ", Some(true), "", "").is_err());
            assert!(rate("dev", "a\nb", Some(true), "", "").is_err());
            for i in 0..=MAX_ITEMS {
                rate("dev", &format!("m{i}"), Some(true), "", "").unwrap();
            }
            let fb = get("dev");
            assert_eq!(fb.marks.len(), MAX_ITEMS);
            assert_eq!(fb.marks[0].id, "m1", "the oldest went");
        });
    }

    #[test]
    fn clearing_a_bot_forgets_it_and_the_last_one_removes_the_file() {
        with_home("feedback-clear", || {
            rate("dev", "m1", Some(true), "", "").unwrap();
            rate("qa", "m1", Some(true), "", "").unwrap();
            clear("dev").unwrap();
            assert!(get("dev").marks.is_empty());
            assert!(path().exists());
            rate("qa", "m1", None, "", "").unwrap();
            assert!(!path().exists(), "no empty file is left behind");
            fs::write(path(), "{not json").unwrap();
            assert!(get("dev").marks.is_empty(), "a broken file reads as none");
        });
    }
}
