//! The messages the user bookmarked, by chat: each row's id and when it was
//! put there, never its words. Kept in `bookmarks.json` in the Crew home and
//! written by the daemon alone, so the window and a paired phone see the same.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::paths;

/// Most bookmarks a chat keeps. A new one past this is refused.
pub const MAX_PER_CHAT: usize = 500;

static LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    /// The row's id in the chat.
    pub id: String,
    /// When it was bookmarked, in ms.
    pub at: u64,
}

pub type Marks = BTreeMap<String, Vec<Mark>>;

fn path() -> PathBuf {
    paths::home_dir().join("bookmarks.json")
}

/// No file is no bookmarks. `Err` for one that is there and does not read:
/// it is not saved over, and nothing is removed on its word.
fn read() -> Result<Marks, String> {
    match fs::read(path()) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(|e| format!("read bookmarks: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Marks::new()),
        Err(e) => Err(format!("read bookmarks: {e}")),
    }
}

fn write(marks: &Marks) -> Result<(), String> {
    fs::create_dir_all(paths::home_dir()).map_err(|e| format!("write bookmarks: {e}"))?;
    let raw = serde_json::to_vec(marks).map_err(|e| e.to_string())?;
    paths::write_atomic(&path(), &raw).map_err(|e| format!("write bookmarks: {e}"))
}

fn change(edit: impl FnOnce(&mut Marks) -> Result<(), String>) -> Result<(), String> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut marks = read()?;
    let before = marks.clone();
    edit(&mut marks)?;
    marks.retain(|_, list| !list.is_empty());
    if marks == before {
        return Ok(());
    }
    write(&marks)
}

/// Every chat's bookmarks, oldest first. `Err` when the file does not read,
/// which is not the same as having none.
pub fn all() -> Result<Marks, String> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    read()
}

/// The bookmarked rows of `chat`, or None when that cannot be told.
pub fn kept(chat: &str) -> Option<HashSet<String>> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut marks = read().ok()?;
    Some(marks.remove(chat).unwrap_or_default().into_iter().map(|m| m.id).collect())
}

/// Bookmark row `id` of `chat`, once, or take the bookmark off.
pub fn set(chat: &str, id: &str, on: bool, now: u64) -> Result<(), String> {
    change(|marks| {
        let list = marks.entry(chat.to_string()).or_default();
        if !on {
            list.retain(|m| m.id != id);
        } else if !list.iter().any(|m| m.id == id) {
            if list.len() >= MAX_PER_CHAT {
                return Err(format!("a chat keeps at most {MAX_PER_CHAT} bookmarks"));
            }
            list.push(Mark { id: id.to_string(), at: now });
        }
        Ok(())
    })
}

/// Drop the bookmarks of rows that are gone from `chat`.
pub fn forget(chat: &str, ids: &HashSet<String>) -> Result<(), String> {
    change(|marks| {
        if let Some(list) = marks.get_mut(chat) {
            list.retain(|m| !ids.contains(&m.id));
        }
        Ok(())
    })
}

/// Forget a chat's bookmarks, as when it is cleared or its bot removed.
pub fn clear(chat: &str) -> Result<(), String> {
    change(|marks| {
        marks.remove(chat);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::testing::with_home;

    fn ids(chat: &str) -> Vec<String> {
        all().unwrap().remove(chat).unwrap_or_default().into_iter().map(|m| m.id).collect()
    }

    #[test]
    fn a_bookmark_is_kept_once_and_taken_off() {
        with_home("bookmarks", || {
            set("dev", "a", true, 1).unwrap();
            set("dev", "b", true, 2).unwrap();
            set("dev", "a", true, 3).unwrap();
            set("qa", "c", true, 4).unwrap();
            assert_eq!(ids("dev"), ["a", "b"]);
            assert_eq!(all().unwrap()["dev"][0].at, 1);
            set("dev", "a", false, 5).unwrap();
            forget("dev", &HashSet::from(["b".to_string()])).unwrap();
            assert!(ids("dev").is_empty());
            assert_eq!(ids("qa"), ["c"]);
            clear("qa").unwrap();
            assert!(all().unwrap().is_empty());
        });
    }

    #[test]
    fn a_chat_keeps_no_more_than_its_limit() {
        with_home("bookmarks-cap", || {
            for i in 0..MAX_PER_CHAT {
                set("dev", &i.to_string(), true, 1).unwrap();
            }
            assert!(set("dev", "one more", true, 1).is_err());
            set("dev", "0", false, 1).unwrap();
            set("dev", "one more", true, 1).unwrap();
        });
    }

    #[test]
    fn a_broken_file_is_not_saved_over() {
        with_home("bookmarks-broken", || {
            fs::write(path(), "{not json").unwrap();
            assert!(all().is_err());
            assert!(kept("dev").is_none());
            assert!(set("dev", "a", true, 1).is_err());
            assert_eq!(fs::read_to_string(path()).unwrap(), "{not json");
        });
    }
}
