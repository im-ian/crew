//! The messages the user bookmarked, by chat: each row's id, which part of it
//! and when it was put there, never its words. Kept in `bookmarks.json` in the Crew home and
//! written by the daemon alone, so the window and a paired phone see the same.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::paths;
use crate::protocol::BookmarkPart;

/// Most bookmarks a chat keeps. A new one past this is refused.
pub const MAX_PER_CHAT: usize = 500;

static LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    /// The row's id in the chat.
    pub id: String,
    /// When it was bookmarked, in ms.
    pub at: u64,
    /// None for the message's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<BookmarkPart>,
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

/// Bookmark `part` of row `id` of `chat`, once, or take that bookmark off.
pub fn set(chat: &str, id: &str, part: Option<&BookmarkPart>, on: bool, now: u64) -> Result<(), String> {
    change(|marks| {
        let list = marks.entry(chat.to_string()).or_default();
        let same = |m: &Mark| m.id == id && m.part.as_ref() == part;
        if !on {
            list.retain(|m| !same(m));
        } else if !list.iter().any(same) {
            if list.len() >= MAX_PER_CHAT {
                return Err(format!("a chat keeps at most {MAX_PER_CHAT} bookmarks"));
            }
            list.push(Mark { id: id.to_string(), at: now, part: part.cloned() });
        }
        Ok(())
    })
}

/// Drop the bookmarks of `chat` whose row or part is gone.
pub fn forget(chat: &str, gone: &[Mark]) -> Result<(), String> {
    change(|marks| {
        if let Some(list) = marks.get_mut(chat) {
            list.retain(|m| !gone.contains(m));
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
            set("dev", "a", None, true, 1).unwrap();
            set("dev", "b", None, true, 2).unwrap();
            set("dev", "a", None, true, 3).unwrap();
            set("qa", "c", None, true, 4).unwrap();
            assert_eq!(ids("dev"), ["a", "b"]);
            assert_eq!(all().unwrap()["dev"][0].at, 1);
            set("dev", "a", None, false, 5).unwrap();
            let b = all().unwrap()["dev"].iter().find(|m| m.id == "b").unwrap().clone();
            forget("dev", &[b]).unwrap();
            assert!(ids("dev").is_empty());
            assert_eq!(ids("qa"), ["c"]);
            clear("qa").unwrap();
            assert!(all().unwrap().is_empty());
        });
    }

    #[test]
    fn a_part_of_a_message_is_its_own_bookmark() {
        with_home("bookmarks-part", || {
            // As a file written before parts were kept.
            fs::write(path(), r#"{"dev":[{"id":"a","at":1}]}"#).unwrap();
            assert_eq!(all().unwrap()["dev"][0].part, None);
            let shot = BookmarkPart::Image { path: "/tmp/a.png".into() };
            set("dev", "a", Some(&shot), true, 2).unwrap();
            set("dev", "a", Some(&BookmarkPart::Card), true, 3).unwrap();
            assert_eq!(all().unwrap()["dev"].len(), 3);
            set("dev", "a", None, false, 4).unwrap();
            set("dev", "a", Some(&shot), false, 4).unwrap();
            assert_eq!(all().unwrap()["dev"][0].part, Some(BookmarkPart::Card));
            assert!(kept("dev").unwrap().contains("a"));
        });
    }

    #[test]
    fn a_chat_keeps_no_more_than_its_limit() {
        with_home("bookmarks-cap", || {
            for i in 0..MAX_PER_CHAT {
                set("dev", &i.to_string(), None, true, 1).unwrap();
            }
            assert!(set("dev", "one more", None, true, 1).is_err());
            set("dev", "0", None, false, 1).unwrap();
            set("dev", "one more", None, true, 1).unwrap();
        });
    }

    #[test]
    fn a_broken_file_is_not_saved_over() {
        with_home("bookmarks-broken", || {
            fs::write(path(), "{not json").unwrap();
            assert!(all().is_err());
            assert!(kept("dev").is_none());
            assert!(set("dev", "a", None, true, 1).is_err());
            assert_eq!(fs::read_to_string(path()).unwrap(), "{not json");
        });
    }
}
