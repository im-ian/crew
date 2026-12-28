//! Lines the user typed for a bot that was asleep, to send once its CLI's
//! plan limit is over.
//!
//! A held line is not in the chat: it joins the chat when it is sent, under
//! the row id the window gave it. The list is kept on disk, so a daemon that
//! restarts while the bot sleeps still hands the line over.

use crate::protocol::{HeldSend, SkillUse};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    agent: String,
    #[serde(flatten)]
    send: HeldSend,
}

static STORE: Mutex<Option<Vec<Entry>>> = Mutex::new(None);

fn path() -> PathBuf {
    crate::paths::home_dir().join("held-sends.json")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn with<R>(f: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
    let mut guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
    let list = guard.get_or_insert_with(|| {
        fs::read_to_string(path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    });
    f(list)
}

/// The held lines lose the picked values. The id and the bot stay.
/// `(places, wrote the file)`. The list changes only after the file does.
pub fn mask_texts(masks: &crate::secrets::Masks) -> (u64, bool) {
    if masks.is_empty() {
        return (0, false);
    }
    with(|list| {
        let mut next = list.clone();
        let mut n = 0u64;
        for entry in &mut next {
            n += masks.mask_counted(&mut entry.send.text);
            for skill in &mut entry.send.skills {
                n += masks.mask_counted(&mut skill.body);
            }
        }
        if n == 0 {
            return (0, false);
        }
        if save(&next) {
            *list = next;
            (n, true)
        } else {
            (0, false)
        }
    })
}

fn save(list: &[Entry]) -> bool {
    let path = path();
    if list.is_empty() {
        return fs::remove_file(&path).is_ok() || !path.exists();
    }
    let Ok(text) = serde_json::to_string_pretty(list) else {
        return false;
    };
    if crate::paths::ensure_home().is_err() {
        return false;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).is_ok() && fs::rename(&tmp, &path).is_ok()
}

/// Keep `text` for `agent`. `id` is the row id the window drew the line under,
/// when it did. A chat only takes an id the window made (`u-…`), so another
/// one is not used.
pub fn add(agent: &str, text: &str, id: Option<&str>, skills: Vec<SkillUse>) -> HeldSend {
    let at = now_ms();
    let id = id
        .filter(|i| i.starts_with("u-"))
        .map(str::to_string)
        .unwrap_or_else(|| format!("u-held-{at}"));
    let send = HeldSend {
        id,
        text: text.to_string(),
        at,
        skills,
    };
    with(|list| {
        list.push(Entry {
            agent: agent.to_string(),
            send: send.clone(),
        });
        save(list);
    });
    send
}

/// Drop one held line. False when it is no longer held.
pub fn cancel(agent: &str, id: &str) -> bool {
    with(|list| {
        let before = list.len();
        list.retain(|e| !(e.agent == agent && e.send.id == id));
        let gone = list.len() != before;
        if gone {
            save(list);
        }
        gone
    })
}

/// `agent`'s held lines, oldest first.
pub fn of(agent: &str) -> Vec<HeldSend> {
    with(|list| {
        list.iter()
            .filter(|e| e.agent == agent)
            .map(|e| e.send.clone())
            .collect()
    })
}

/// Whether `agent` has a held line, or `None` when the store is busy: the
/// caller does not wait on it.
pub fn has_any_try(agent: &str) -> Option<bool> {
    let mut guard = match STORE.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return None,
    };
    let list = guard.get_or_insert_with(|| {
        fs::read_to_string(path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    });
    Some(list.iter().any(|e| e.agent == agent))
}

/// Every held line of a bot that is gone.
pub fn forget(agent: &str) {
    with(|list| {
        let before = list.len();
        list.retain(|e| e.agent != agent);
        if list.len() != before {
            save(list);
        }
    });
}

/// What to do with one bot's held lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// Its CLI is still out of its limit.
    Wait,
    /// The limit is over: hand them over.
    Send,
    /// The bot is gone: drop them.
    Drop,
}

/// The lines whose bot says `Send`, oldest first, taken out of the list. Those
/// of a bot that says `Drop` go too.
pub fn take_due(mut decide: impl FnMut(&str) -> Turn) -> Vec<(String, HeldSend)> {
    with(|list| {
        let mut out = Vec::new();
        let mut kept = Vec::new();
        let mut verdicts: Vec<(String, Turn)> = Vec::new();
        for entry in list.drain(..) {
            let verdict = match verdicts.iter().find(|(a, _)| *a == entry.agent) {
                Some((_, v)) => *v,
                None => {
                    let v = decide(&entry.agent);
                    verdicts.push((entry.agent.clone(), v));
                    v
                }
            };
            match verdict {
                Turn::Wait => kept.push(entry),
                Turn::Send => out.push((entry.agent, entry.send)),
                Turn::Drop => {}
            }
        }
        *list = kept;
        save(list);
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::testing::with_home;

    /// A fresh home, and a store that has not read any file yet.
    fn fresh<R>(tag: &str, f: impl FnOnce() -> R) -> R {
        with_home(tag, || {
            *STORE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            let out = f();
            *STORE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            out
        })
    }

    #[test]
    fn keeps_a_line_until_its_bot_wakes_and_hands_them_over_oldest_first() {
        fresh("held-a", || {
            let a = add("a", "one", Some("u-row-1"), Vec::new());
            add("a", "two", None, Vec::new());
            add("b", "other", None, Vec::new());
            assert_eq!(a.id, "u-row-1");
            assert_eq!(of("a").len(), 2);
            // Still limited: nothing moves.
            assert!(take_due(|_| Turn::Wait).is_empty());
            assert_eq!(of("a").len(), 2);
            // a wakes, b does not.
            let due = take_due(|agent| if agent == "a" { Turn::Send } else { Turn::Wait });
            let texts: Vec<_> = due.iter().map(|(_, h)| h.text.as_str()).collect();
            assert_eq!(texts, ["one", "two"]);
            assert!(of("a").is_empty());
            assert_eq!(of("b").len(), 1);
            forget("b");
            assert!(of("b").is_empty());
        });
    }

    #[test]
    fn a_made_up_id_is_replaced_because_a_chat_only_takes_the_windows() {
        fresh("held-id", || {
            let a = add("a", "x", Some("anything"), Vec::new());
            assert!(a.id.starts_with("u-held-"), "{}", a.id);
            assert_eq!(add("a", "y", Some("u-mine"), Vec::new()).id, "u-mine");
        });
    }

    #[test]
    fn cancel_drops_one_line_and_says_when_it_is_gone() {
        fresh("held-c", || {
            add("c", "keep", Some("u-k"), Vec::new());
            add("c", "drop", Some("u-d"), Vec::new());
            assert!(cancel("c", "u-d"));
            assert!(!cancel("c", "u-d"));
            assert!(!cancel("someone-else", "u-k"));
            let ids: Vec<_> = of("c").into_iter().map(|h| h.id).collect();
            assert_eq!(ids, ["u-k"]);
        });
    }

    #[test]
    fn a_gone_bot_loses_its_lines_without_sending_them() {
        fresh("held-d", || {
            add("d", "never", None, Vec::new());
            assert!(take_due(|_| Turn::Drop).is_empty());
            assert!(of("d").is_empty());
        });
    }

    #[test]
    fn survives_a_restart_and_leaves_no_file_once_empty() {
        fresh("held-e", || {
            add("e", "still here", Some("u-r"), Vec::new());
            assert!(path().is_file());
            // A new daemon reads the file.
            *STORE.lock().unwrap() = None;
            let again = of("e");
            assert_eq!(again.len(), 1);
            assert_eq!(again[0].text, "still here");
            assert!(cancel("e", "u-r"));
            assert!(!path().exists(), "an empty list left its file");
        });
    }
}
