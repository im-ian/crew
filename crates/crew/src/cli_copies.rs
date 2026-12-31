//! What a bot's CLI was last told of the notes beside its chat: its memory,
//! its lessons and the shared note, each with a copy on disk, and the system
//! prompt file its CLI starts with. The notes are the user's and keep what
//! they say; a copy, like all a CLI is given, holds no secret's value
//! (docs/design/secrets.md).

use std::collections::hash_map::{DefaultHasher, HashMap};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::paths;
use crate::secrets::Masks;

const DIRS: [&str; 4] = ["cli-memory", "cli-lessons", "cli-shared", "cli-prompts"];

/// Held while a copy is written, with the values to mask read under it: one
/// written as a value is saved either has it masked or is gone over after.
fn lock() -> MutexGuard<'static, ()> {
    static WRITING: Mutex<()> = Mutex::new(());
    WRITING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Held while a CLI copy is written or a sweep rewrites one, so the two do
/// not pass through each other.
pub fn writing_lock() -> MutexGuard<'static, ()> {
    lock()
}

/// `raw` masked, when it holds a value. A copy that is JSON is masked string
/// by string, so it stays JSON.
fn masked(masks: &Masks, raw: &str) -> Option<String> {
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(mut json @ serde_json::Value::Object(_)) => masks.redact_json(&mut json).then(|| json.to_string()),
        _ => {
            let mut text = raw.to_string();
            masks.mask(&mut text).then_some(text)
        }
    }
}

/// Writes a copy, masked.
pub fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let _writing = lock();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let masked = masked(&crate::secrets::masks(), text);
    paths::write_atomic(path, masked.as_deref().unwrap_or(text).as_bytes())
}

/// The copies there are lose the values masked now: one written before its
/// value was known has it.
pub fn mask_all() {
    let _writing = lock();
    let masks = crate::secrets::masks();
    if masks.is_empty() {
        return;
    }
    for dir in DIRS.iter().filter_map(|dir| fs::read_dir(paths::home_dir().join(dir)).ok()) {
        for path in dir.flatten().map(|file| file.path()) {
            let Some(text) = fs::read_to_string(&path).ok().and_then(|raw| masked(&masks, &raw)) else { continue };
            if let Err(err) = paths::write_atomic(&path, text.as_bytes()) {
                eprintln!("[crew] {}: {err}", path.display());
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Memory,
    Lessons,
    Shared,
}

/// A note as a turn takes it.
pub struct Note {
    /// What it says, a value in it masked.
    pub text: String,
    raw: u64,
}

fn told() -> &'static Mutex<HashMap<(String, Kind), u64>> {
    static TOLD: OnceLock<Mutex<HashMap<(String, Kind), u64>>> = OnceLock::new();
    TOLD.get_or_init(Mutex::default)
}

/// The session no longer holds what it was told, and no note said so: the
/// next one is not to pass for the same news.
pub fn untell(agent: &str, kind: Kind) {
    if let Ok(mut told) = told().lock() {
        told.remove(&(agent.to_string(), kind));
    }
}

/// What a restart finds: the copies, and nothing of what they were.
#[cfg(test)]
pub fn forget_told() {
    told().lock().unwrap().clear();
}

impl Note {
    /// `raw` for a session that holds `held` of it, or for a new one. When
    /// only the masking changed since it was told (a value was deleted), it is
    /// no news, and reads as the session has it.
    pub fn new(agent: &str, kind: Kind, raw: &str, held: Option<&str>) -> Note {
        let mut hasher = DefaultHasher::new();
        raw.hash(&mut hasher);
        let raw_hash = hasher.finish();
        let same = || told().lock().is_ok_and(|told| told.get(&(agent.to_string(), kind)) == Some(&raw_hash));
        let text = match held {
            Some(held) if same() => held.to_string(),
            _ => crate::secrets::redact(raw).into_owned(),
        };
        Note { text, raw: raw_hash }
    }

    /// The session holds `held` now. Kept in memory only: a mark of a text
    /// with a value in it does not go on the disk.
    pub fn told(&self, agent: &str, kind: Kind, held: Option<&str>) {
        let Ok(mut told) = told().lock() else { return };
        if held == Some(self.text.as_str()) {
            told.insert((agent.to_string(), kind), self.raw);
        } else {
            told.remove(&(agent.to_string(), kind));
        }
    }
}
