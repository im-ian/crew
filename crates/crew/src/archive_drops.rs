//! Entries a user took out of a bot's archive because the file was gone.
//! The transcript still mentions the path; this list is what keeps the row
//! off the sheet. Kept per bot in `archive-drops.json`, so the window and a
//! paired phone hide the same rows.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::paths;

/// Most dropped rows a bot keeps. Past this a clear is refused, not trimmed.
pub const MAX_DROPS: usize = 5000;
/// Longest key, in characters. A key is a path, not a document.
const KEY_MAX: usize = 2000;

static LOCK: Mutex<()> = Mutex::new(());

fn path() -> PathBuf {
    paths::home_dir().join("archive-drops.json")
}

type Drops = BTreeMap<String, Vec<String>>;

fn read() -> Drops {
    fs::read_to_string(path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn write(drops: &Drops) -> Result<(), String> {
    if drops.is_empty() {
        return match fs::remove_file(path()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("write archive drops: {e}")),
        };
    }
    fs::create_dir_all(paths::home_dir()).map_err(|e| format!("write archive drops: {e}"))?;
    let raw = serde_json::to_vec_pretty(drops).map_err(|e| e.to_string())?;
    paths::write_atomic(&path(), &raw).map_err(|e| format!("write archive drops: {e}"))
}

/// The bot's dropped archive keys, oldest first.
pub fn get(agent: &str) -> Vec<String> {
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    read().remove(agent).unwrap_or_default()
}

/// Remember `keys` for `agent`. A key already dropped is left where it is.
/// Returns the bot's dropped keys after.
pub fn add(agent: &str, keys: &[String]) -> Result<Vec<String>, String> {
    if agent.trim().is_empty() {
        return Err("a drop needs a bot".into());
    }
    let mut clean = Vec::new();
    for key in keys {
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        if key.chars().count() > KEY_MAX || key.chars().any(char::is_control) {
            return Err("that key cannot be dropped".into());
        }
        if !clean.iter().any(|had: &String| had == key) {
            clean.push(key.to_string());
        }
    }
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = read();
    if clean.is_empty() {
        return Ok(all.remove(agent).unwrap_or_default());
    }
    let mine = all.entry(agent.to_string()).or_default();
    let extra = clean.iter().filter(|key| !mine.iter().any(|had| had == *key)).count();
    if mine.len() + extra > MAX_DROPS {
        return Err(format!("a bot keeps at most {MAX_DROPS} dropped archive entries"));
    }
    for key in clean {
        if !mine.iter().any(|had| had == &key) {
            mine.push(key);
        }
    }
    let now = mine.clone();
    write(&all)?;
    Ok(now)
}

/// Forget all of a bot's dropped rows, as when the bot is removed.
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
    fn dropped_rows_are_kept_once_and_another_bots_stay() {
        with_home("archive-drops", || {
            assert!(get("dev").is_empty());
            assert_eq!(add("dev", &["/tmp/a.png".into(), "/tmp/a.png".into()]).unwrap(), vec!["/tmp/a.png"]);
            let now = add("dev", &["/tmp/notes.md".into()]).unwrap();
            assert_eq!(now, vec!["/tmp/a.png", "/tmp/notes.md"]);
            add("qa", &["/tmp/b.png".into()]).unwrap();
            assert_eq!(get("dev"), now);
            assert_eq!(get("qa"), vec!["/tmp/b.png"]);
            // A blank key in the batch is skipped, not an error.
            assert_eq!(add("dev", &["  ".into()]).unwrap(), now);
        });
    }

    #[test]
    fn clearing_a_bot_forgets_its_rows_and_the_last_one_removes_the_file() {
        with_home("archive-drops-clear", || {
            add("dev", &["/tmp/a.png".into()]).unwrap();
            add("qa", &["/tmp/b.png".into()]).unwrap();
            clear("dev").unwrap();
            assert!(get("dev").is_empty());
            assert_eq!(get("qa"), vec!["/tmp/b.png"]);
            clear("nobody").unwrap();
            assert!(path().exists());
            clear("qa").unwrap();
            assert!(!path().exists(), "an empty drop file is not left behind");
        });
    }

    #[test]
    fn a_bad_key_is_refused_and_the_list_is_left() {
        with_home("archive-drops-bad", || {
            assert!(add("", &["/tmp/a".into()]).is_err());
            assert!(add("dev", &["a\nb".into()]).is_err());
            assert!(add("dev", &["x".repeat(KEY_MAX + 1)]).is_err());
            assert!(get("dev").is_empty(), "a refused batch writes nothing");
        });
    }
}
