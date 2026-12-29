//! What Crew keeps under `uploads`, in the four cards of Settings › Storage,
//! and the clearing of it.
//!
//! A file a chat still shows is left unless the user asks for it too. A file
//! here under a day may still sit in a draft, and one of a question, a send or
//! an answer not read yet is about to be, so those are never taken. Nor is a
//! file the user locked (`file_locks`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::protocol::{AnswerDelivery, ChatMessage, StorageCard, StorageReport};

/// Younger than this, a file is kept.
const RECENT: Duration = Duration::from_secs(24 * 60 * 60);

/// The cards, in the order they are drawn.
pub const CARDS: [&str; 4] = ["images", "cards", "attached", "other"];

/// Folders of the Crew home that hold no record naming an upload.
const NOT_RECORDS: [&str; 6] = [
    "uploads",
    "worktrees",
    "remote-work",
    "avatars",
    "cargo-target",
    "bot-target",
];

/// The record of sends not delivered yet, and the folder of each bot's waiting
/// lines and tells. What they name stays.
const HELD_SENDS: &str = "held-sends.json";
const WAITS: &str = "waits";

struct File {
    path: PathBuf,
    /// Its path under `uploads`, as records write it.
    name: String,
    bytes: u64,
    /// When it came to be here (`added`).
    added: SystemTime,
    card: usize,
}

/// Which card `name`, a path under `uploads`, belongs to.
fn card_of(name: &str) -> usize {
    if let Some((folder, _)) = name.split_once('/') {
        return if folder == "asks" { 1 } else { 3 };
    }
    let given = crate::ask_images::strip_stamp(name);
    if given == name {
        // `save_upload` stamps every name, so something else put it here.
        return 3;
    }
    let pasted = given
        .strip_prefix("image_")
        .is_some_and(|ext| ["png", "jpg", "jpeg", "gif", "webp"].contains(&ext));
    let drawn = given.starts_with("drawing-") && given.ends_with("_png");
    if pasted || drawn || given == "regions_png" {
        0
    } else {
        2
    }
}

/// When a file came to be here. A copy keeps its source's modification time,
/// so a file attached today could pass for a month old; the change time is
/// this disk's own.
fn added(path: &Path, modified: SystemTime) -> SystemTime {
    let changed = crate::sys::fs::added_secs(path)
        .map_or(UNIX_EPOCH, |secs| UNIX_EPOCH + Duration::from_secs(secs));
    modified.max(changed)
}

fn files_under(uploads: &Path) -> Vec<File> {
    let mut found = Vec::new();
    crate::ask_images::walk(uploads, &mut found);
    found
        .into_iter()
        .filter_map(|(path, bytes, modified)| {
            // Named with `/` on every system: a card's file is told by its
            // folder (`asks/…`), and a record is searched for it.
            let name = path.strip_prefix(uploads).ok()?.to_str()?.replace('\\', "/");
            let card = card_of(&name);
            let added = added(&path, modified);
            Some(File {
                path,
                name,
                bytes,
                added,
                card,
            })
        })
        .collect()
}

/// What every path a record names a card's file by goes through.
const UPLOADS: &[u8] = b"uploads";

/// Calls `then` with what follows `uploads` and its separator wherever `text`
/// has them. The separator is a `/`, or on Windows a `\`, which a JSON string
/// holds as two.
fn after_uploads(text: &[u8], mut then: impl FnMut(&[u8])) {
    for (at, window) in text.windows(UPLOADS.len()).enumerate() {
        if window != UPLOADS {
            continue;
        }
        let rest = &text[at + UPLOADS.len()..];
        for sep in [&b"/"[..], &b"\\"[..], &b"\\\\"[..]] {
            if let Some(after) = rest.strip_prefix(sep) {
                then(after);
            }
        }
    }
}

/// The ways each file's name may be written in a record: as it is, escaped as
/// inside a JSON string, and as a markdown destination.
struct Names {
    forms: HashMap<Vec<u8>, usize>,
    lengths: Vec<usize>,
}

impl Names {
    fn of(files: &[File]) -> Self {
        let mut forms = HashMap::new();
        for (i, file) in files.iter().enumerate() {
            let quoted = serde_json::to_string(&file.name).unwrap_or_default();
            let inner = quoted
                .get(1..quoted.len().saturating_sub(1))
                .unwrap_or_default();
            let marked = file.name.replace('<', "%3C").replace('>', "%3E");
            for form in [file.name.as_str(), inner, marked.as_str()] {
                forms.insert(form.as_bytes().to_vec(), i);
            }
            if cfg!(windows) {
                // A path written on Windows has `\` between the parts.
                let back = file.name.replace('/', "\\");
                let quoted = serde_json::to_string(&back).unwrap_or_default();
                let inner = quoted.get(1..quoted.len().saturating_sub(1)).unwrap_or_default();
                let marked = back.replace('<', "%3C").replace('>', "%3E");
                for form in [back.as_str(), inner, marked.as_str()] {
                    forms.insert(form.as_bytes().to_vec(), i);
                }
            }
        }
        let mut lengths: Vec<usize> = forms.keys().map(Vec::len).collect();
        lengths.sort_unstable();
        lengths.dedup();
        Self { forms, lengths }
    }

    /// Marks every file `text` names by its path under `uploads`.
    fn find(&self, text: &[u8], found: &mut HashSet<usize>) {
        after_uploads(text, |rest| {
            for &length in &self.lengths {
                let Some(name) = rest.get(..length) else {
                    break;
                };
                if let Some(&file) = self.forms.get(name) {
                    found.insert(file);
                }
            }
        });
    }
}

/// Every record file under the Crew home.
fn records(home: &Path, unread: &mut Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![home.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            // Gone meanwhile: nothing in it names a file any more.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            // Its records are not read, so what they name is not known.
            Err(_) => {
                unread.push(dir);
                continue;
            }
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                let skipped = dir == home
                    && entry
                        .file_name()
                        .to_str()
                        .is_some_and(|name| NOT_RECORDS.contains(&name));
                if !skipped {
                    stack.push(path);
                }
            } else if kind.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ["json", "jsonl", "md"].contains(&ext))
            {
                out.push(path);
            }
        }
    }
    out
}

/// What the user asked to clear.
pub struct Purge<'a> {
    /// One of `CARDS`, or every card.
    pub card: Option<&'a str>,
    /// Also files a chat still shows.
    pub used: bool,
}

/// What each card holds and could clear, after clearing when `purge` is given.
/// `older_than_days` narrows what may be cleared to files that old.
pub fn report(
    purge: Option<Purge>,
    older_than_days: Option<u32>,
) -> Result<StorageReport, String> {
    let home = crate::paths::home_dir();
    // Messages not written to disk yet, a card whose answer the bot has not
    // read in a parked chat too, and the pictures of open questions. Only a
    // row that names a file under `uploads/` can count, so only those are
    // kept: a copy of every row would bring every parked chat back at once.
    let mut messages: Vec<ChatMessage> = Vec::new();
    crate::transcript::for_each_message(|_, message| {
        let names_upload = serde_json::to_vec(message).is_ok_and(|text| {
            let mut named = false;
            after_uploads(&text, |_| named = true);
            named
        });
        if names_upload {
            messages.push(message.clone());
        }
    });
    let kept = crate::file_locks::names(&home)?;
    Ok(report_at(
        &home,
        &messages,
        &kept,
        &crate::ask_images::open_paths(),
        purge,
        older_than_days,
        SystemTime::now(),
    ))
}

/// A line still in a bot's queue, or a card whose answer the bot has not read.
fn unread(message: &ChatMessage) -> bool {
    message.queued
        || message.choice.as_ref().is_some_and(|card| {
            matches!(card.delivery, Some(AnswerDelivery::Held | AnswerDelivery::Queued))
        })
}

fn report_at(
    home: &Path,
    messages: &[ChatMessage],
    kept: &BTreeSet<String>,
    open: &HashSet<PathBuf>,
    purge: Option<Purge>,
    older_than_days: Option<u32>,
    now: SystemTime,
) -> StorageReport {
    let uploads = home.join("uploads");
    let mut files = files_under(&uploads);
    let names = Names::of(&files);
    let mut used = HashSet::new();
    let mut waiting = HashSet::new();
    for message in messages {
        let Ok(text) = serde_json::to_vec(message) else {
            continue;
        };
        names.find(&text, &mut used);
        if unread(message) {
            names.find(&text, &mut waiting);
        }
    }
    let chats = crate::paths::transcripts_dir();
    // Records that could not be read. What they name is not known, so a
    // clean-up takes nothing: a file only they used looked unused, and went.
    let mut unread_records = Vec::new();
    for path in records(home, &mut unread_records) {
        let waits = path == home.join(HELD_SENDS) || path.starts_with(home.join(WAITS));
        let mut find = |text: &[u8]| {
            names.find(text, &mut used);
            if waits {
                names.find(text, &mut waiting);
            }
        };
        if path.starts_with(&chats) {
            // A chat's file is changed in place, and may be tens of MB: read
            // a line at a time, as the writer leaves it. A name sits inside
            // one line's JSON string, so it is found in its line.
            if let Err(err) = crate::transcript::for_each_stored_line(&path, &mut find) {
                if err.kind() != std::io::ErrorKind::NotFound {
                    unread_records.push(path);
                }
            }
        } else {
            match fs::read(&path) {
                Ok(text) => find(&text),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => unread_records.push(path),
            }
        }
    }

    let age = |file: &File| now.duration_since(file.added).unwrap_or_default();
    let cutoff = older_than_days.map(|days| Duration::from_secs(u64::from(days) * 86_400));
    let locked = |i: usize, file: &File| waiting.contains(&i) || open.contains(&file.path);
    let takeable = |i: usize, file: &File| {
        !kept.contains(&file.name)
            && !locked(i, file)
            && age(file) >= RECENT
            && cutoff.is_none_or(|cutoff| age(file) >= cutoff)
    };

    let mut report = StorageReport {
        cards: CARDS
            .iter()
            .map(|id| StorageCard {
                id: (*id).to_string(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    report.unread_records = unread_records.len() as u64;
    let mut gone = HashSet::new();
    if purge.is_some() && !unread_records.is_empty() {
        for path in &unread_records {
            eprintln!("[crew] storage: could not read {}; nothing removed", path.display());
        }
    }
    if let Some(purge) = purge.filter(|_| unread_records.is_empty()) {
        for (i, file) in files.iter().enumerate() {
            let wanted = purge.card.is_none_or(|card| card == CARDS[file.card]);
            if !wanted || !takeable(i, file) || (!purge.used && used.contains(&i)) {
                continue;
            }
            if fs::remove_file(&file.path).is_ok() {
                gone.insert(i);
                report.removed_files += 1;
                report.removed_bytes += file.bytes;
            }
        }
        // A folder that just lost its last file goes too. Not one for another
        // computer's files: one may be on its way into it.
        let remote = uploads.join("remote");
        for &i in &gone {
            let mut dir = files[i].path.parent();
            while let Some(folder) = dir.filter(|dir| *dir != uploads && !dir.starts_with(&remote)) {
                if fs::remove_dir(folder).is_err() {
                    break;
                }
                dir = folder.parent();
            }
        }
    }

    for (i, file) in files.drain(..).enumerate() {
        if gone.contains(&i) {
            continue;
        }
        let card = &mut report.cards[file.card];
        card.files += 1;
        card.bytes += file.bytes;
        if kept.contains(&file.name) {
            card.kept_files += 1;
        } else if takeable(i, &file) {
            if used.contains(&i) {
                card.used_files += 1;
                card.used_bytes += file.bytes;
            } else {
                card.unused_files += 1;
                card.unused_bytes += file.bytes;
            }
        } else if locked(i, &file) {
            card.locked_files += 1;
        } else if age(&file) < RECENT {
            card.recent_files += 1;
        }
    }
    report
}

/// Days a cleared sub bot stays restorable, and days an old
/// `archive/<id>/<stamp>` copy of one is kept. A bot the user archived has no
/// deadline. A mark that cannot be read is not deleted.
pub const SUB_ARCHIVE_DAYS: u64 = 30;

/// Old copies under `archive/<id>/<stamp>` whose `meta.json` says `"sub": true`
/// go once they are `SUB_ARCHIVE_DAYS` old, and a bot's folder left empty with
/// them. Any other archive, a reset's, is left as it is. A cleared sub bot in
/// `archived-groups.json` uses the same number of days and is not one of these
/// folders. How many folders went.
pub fn prune_sub_archives(home: &Path, now_ms: u64) -> usize {
    let keep_ms = SUB_ARCHIVE_DAYS * 86_400_000;
    let mut gone = 0;
    let Ok(bots) = fs::read_dir(home.join("archive")) else {
        return 0;
    };
    for bot in bots.flatten() {
        let Ok(stamps) = fs::read_dir(bot.path()) else {
            continue;
        };
        for stamp in stamps.flatten() {
            let Ok(raw) = fs::read_to_string(stamp.path().join("meta.json")) else {
                continue;
            };
            let Ok(meta) = serde_json::from_str::<serde_json::Value>(&raw) else {
                continue;
            };
            let sub = meta.get("sub").and_then(serde_json::Value::as_bool) == Some(true);
            let at = meta.get("archived_ms").and_then(serde_json::Value::as_u64);
            if sub
                && at.is_some_and(|at| now_ms.saturating_sub(at) >= keep_ms)
                && fs::remove_dir_all(stamp.path()).is_ok()
            {
                gone += 1;
            }
        }
        // Only when nothing is left in it.
        let _ = fs::remove_dir(bot.path());
    }
    gone
}

/// A bot Crew no longer lists, and the name kept with its chat.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ArchivedMention {
    pub id: String,
    pub name: String,
}

/// Names from `archive/<id>/<stamp>/meta.json`. The newest stamp that carries
/// a name other than the id wins, so a later reset (it stores no name) does
/// not hide the one the chat was kept under. Nothing, when no chat was kept.
pub fn archived_mention_names(home: &Path) -> Vec<ArchivedMention> {
    let mut best: HashMap<String, (u64, String, String)> = HashMap::new();
    let Ok(bots) = fs::read_dir(home.join("archive")) else {
        return Vec::new();
    };
    for bot in bots.flatten() {
        let Ok(stamps) = fs::read_dir(bot.path()) else {
            continue;
        };
        let folder = bot.file_name().to_string_lossy().into_owned();
        for stamp_ent in stamps.flatten() {
            let stamp = stamp_ent.file_name().to_string_lossy().into_owned();
            let Ok(raw) = fs::read_to_string(stamp_ent.path().join("meta.json")) else {
                continue;
            };
            let Ok(meta) = serde_json::from_str::<serde_json::Value>(&raw) else {
                continue;
            };
            let id = meta
                .get("agent")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(folder.as_str())
                .to_string();
            let Some(name) = meta
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(&id))
            else {
                continue;
            };
            let at = meta.get("archived_ms").and_then(|v| v.as_u64()).unwrap_or(0);
            let replace = match best.get(&id) {
                Some((old_at, old_stamp, _)) => (at, stamp.as_str()) > (*old_at, old_stamp.as_str()),
                None => true,
            };
            if replace {
                best.insert(id, (at, stamp, name.to_string()));
            }
        }
    }
    let mut out: Vec<ArchivedMention> = best
        .into_iter()
        .map(|(id, (_, _, name))| ArchivedMention { id, name })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60;

    #[test]
    fn a_sub_bots_kept_chat_goes_after_thirty_days_and_nothing_else_does() {
        let home = home("sub-archives");
        let day = 86_400_000u64;
        let now = 100 * day;
        let put = |bot: &str, stamp: &str, meta: serde_json::Value| {
            let dir = home.join("archive").join(bot).join(stamp);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("messages.jsonl"), "").unwrap();
            fs::write(dir.join("meta.json"), meta.to_string()).unwrap();
            dir
        };
        let aged = |days: u64| serde_json::json!({ "sub": true, "archived_ms": now - days * day });
        let old = put("kid", "old", aged(30));
        let young = put("kid", "young", aged(29));
        let lone = put("gone", "old", aged(40));
        // A reset's archive, however old, and one with no time are kept.
        let reset = put("bot", "old", serde_json::json!({ "agent": "bot" }));
        let untimed = put("kid2", "x", serde_json::json!({ "sub": true }));
        assert_eq!(prune_sub_archives(&home, now), 2);
        assert!(!old.exists() && young.exists() && reset.exists() && untimed.exists());
        assert!(!lone.exists() && !lone.parent().unwrap().exists());
        assert_eq!(prune_sub_archives(&home, now), 0);
        assert_eq!(prune_sub_archives(&home.join("nowhere"), now), 0);
        let _ = fs::remove_dir_all(&home);
    }

    /// An older Crew wrote `reason: "24h"`. Naming and the 30-day prune still
    /// read that archive. Nothing special-cases the string.
    #[test]
    fn an_old_sub_chat_marked_24h_is_still_read() {
        let home = home("sub-24h");
        let dir = home.join("archive").join("bot-old").join("1");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("meta.json"),
            r#"{"sub":true,"agent":"bot-old","name":"옛 조사","reason":"24h","archived_ms":1}"#,
        )
        .unwrap();
        assert_eq!(
            archived_mention_names(&home),
            vec![ArchivedMention { id: "bot-old".into(), name: "옛 조사".into() }]
        );
        let day = 86_400_000u64;
        assert_eq!(prune_sub_archives(&home, 1 + 30 * day), 1);
        assert!(!dir.exists());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_kept_chat_names_the_bot_that_is_gone() {
        let home = home("mention-names");
        let put = |bot: &str, stamp: &str, meta: &str| {
            let dir = home.join("archive").join(bot).join(stamp);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("meta.json"), meta).unwrap();
        };
        put(
            "bot-a",
            "2026-01-01",
            r#"{"agent":"bot-a","name":"조사","archived_ms":1}"#,
        );
        put(
            "bot-a",
            "2026-02-01",
            r#"{"agent":"bot-a","name":"정리","archived_ms":2}"#,
        );
        // A later reset stores no name, so the name the chat was kept under stays.
        put("bot-a", "2026-03-01", r#"{"agent":"bot-a","archived_ms":3}"#);
        put(
            "bot-b",
            "2026-01-01",
            r#"{"agent":"bot-b","name":"bot-b","archived_ms":1}"#,
        );
        put("bot-c", "x", r#"{"name":"  "}"#);
        put("bot-d", "bad", "not json");
        put("bot-e", "2026-01-01", r#"{"name":"기록"}"#);
        assert_eq!(
            archived_mention_names(&home),
            vec![
                ArchivedMention { id: "bot-a".into(), name: "정리".into() },
                ArchivedMention { id: "bot-e".into(), name: "기록".into() },
            ]
        );
        assert!(archived_mention_names(&home.join("nowhere")).is_empty());
        let _ = fs::remove_dir_all(&home);
    }

    /// A clock a year ahead, so the time a test sets is later than the change
    /// time the disk gave the file.
    fn now() -> SystemTime {
        static NOW: std::sync::OnceLock<SystemTime> = std::sync::OnceLock::new();
        *NOW.get_or_init(|| SystemTime::now() + Duration::from_secs(365 * DAY))
    }

    fn put(home: &Path, name: &str, len: usize, days: u64) -> PathBuf {
        let path = home.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![b'x'; len]).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(now() - Duration::from_secs(days * DAY))
            .unwrap();
        path
    }

    const STAMP: &str = "uploads/2026-01-01T00-00-00Z";

    fn run(home: &Path, purge: Option<Purge>, older: Option<u32>) -> StorageReport {
        report_at(home, &[], &BTreeSet::new(), &HashSet::new(), purge, older, now())
    }

    fn home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "cw-storage-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn each_upload_goes_to_one_of_four_cards() {
        for (name, card) in [
            ("2026-01-01T00-00-00Z-image_png", 0),
            ("2026-01-01T00-00-00Z-2-image_jpeg", 0),
            ("2026-01-01T00-00-00Z-drawing-1_png", 0),
            ("2026-01-01T00-00-00Z-regions_png", 0),
            ("asks/abc/1.png", 1),
            ("2026-01-01T00-00-00Z-photo_png", 2),
            ("2026-01-01T00-00-00Z-image_zip", 2),
            ("shot.png", 3),
            ("hidden-media/a-b.png", 3),
            ("remote/pc/bot/x.png", 3),
        ] {
            assert_eq!(card_of(name), card, "{name}");
        }
    }

    /// A chat that could not be read named files nobody knew of: they looked
    /// unused, and a clean-up took them. Now it takes nothing, and says why.
    #[cfg(unix)]
    #[test]
    fn a_chat_that_cannot_be_read_keeps_every_file() {
        use std::os::unix::fs::PermissionsExt;
        crate::paths::testing::with_home("storage-unread", || {
            let home = crate::paths::home_dir();
            let only = put(&home, &format!("{STAMP}-image_png"), 10, 40);
            let chats = crate::paths::transcripts_dir();
            fs::create_dir_all(&chats).unwrap();
            let chat = chats.join("bot.jsonl");
            let line = serde_json::json!({ "text": format!("![a]({}) see", only.display()) });
            fs::write(&chat, format!("{line}\n")).unwrap();
            fs::set_permissions(&chat, fs::Permissions::from_mode(0o000)).unwrap();
            if fs::File::open(&chat).is_ok() {
                // Run as root: nothing is unreadable.
                return;
            }
            let all = Purge { card: None, used: false };
            let after = run(&home, Some(all), None);
            assert_eq!(after.unread_records, 1);
            assert_eq!(after.removed_files, 0);
            assert!(only.exists(), "a file the unread chat shows was taken");

            // Read again: the chat shows it, so it stays as used.
            fs::set_permissions(&chat, fs::Permissions::from_mode(0o600)).unwrap();
            let all = Purge { card: None, used: false };
            let after = run(&home, Some(all), None);
            assert_eq!(after.unread_records, 0);
            assert!(only.exists());
        });
    }

    #[test]
    fn a_clean_up_takes_only_what_no_chat_shows_and_is_a_day_old() {
        let _home = crate::paths::testing::temp_home("storage");
        let home = home("unused");
        let shown = put(&home, &format!("{STAMP}-image_png"), 10, 40);
        let lost = put(&home, &format!("{STAMP}-2-image_png"), 20, 40);
        let new = put(&home, &format!("{STAMP}-3-image_png"), 30, 0);
        let queued = put(&home, &format!("{STAMP}-a_txt"), 40, 40);
        // A quote is not a file name on Windows.
        let card_name = if cfg!(windows) { "uploads/asks/c1/my q.png" } else { "uploads/asks/c1/my \"q\".png" };
        let card = put(&home, card_name, 50, 40);
        let loose = put(&home, "uploads/asks/c2/1.png", 60, 2);
        fs::create_dir_all(home.join("transcripts")).unwrap();
        let line = serde_json::json!({ "text": format!("![a]({}) see", shown.display()) });
        let quoted = serde_json::json!({ "path": card.display().to_string() });
        fs::write(
            home.join("transcripts/bot.jsonl"),
            format!("{line}\n{quoted}\n"),
        )
        .unwrap();
        let held = serde_json::json!([{ "text": format!("[a]({})", queued.display()) }]);
        fs::write(home.join("held-sends.json"), held.to_string()).unwrap();

        let before = run(&home, None, None);
        let images = &before.cards[0];
        assert_eq!((images.files, images.bytes), (3, 60));
        assert_eq!((images.used_files, images.unused_files), (1, 1));
        assert_eq!(images.recent_files, 1);
        assert_eq!(before.cards[2].locked_files, 1, "queued");
        assert_eq!(before.cards[1].used_files, 1);
        assert_eq!(before.cards[1].unused_files, 1);

        // Only those 30 days old.
        let old = run(&home, None, Some(30));
        assert_eq!(old.cards[1].unused_files, 0);
        assert_eq!(old.cards[0].unused_files, 1);

        let one = Purge {
            card: Some("cards"),
            used: false,
        };
        let after = run(&home, Some(one), None);
        assert_eq!((after.removed_files, after.removed_bytes), (1, 60));
        assert!(!loose.exists());
        assert!(!loose.parent().unwrap().exists(), "its empty folder");
        assert!(lost.exists(), "another card");

        let all = Purge {
            card: None,
            used: false,
        };
        run(&home, Some(all), None);
        assert!(!lost.exists());
        assert!(shown.exists() && new.exists() && queued.exists() && card.exists());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn used_files_go_only_when_asked_and_an_open_question_keeps_its_own() {
        let _home = crate::paths::testing::temp_home("storage");
        let home = home("used");
        let shown = put(&home, &format!("{STAMP}-image_png"), 10, 40);
        let asked = put(&home, "uploads/asks/c1/1.png", 20, 40);
        fs::write(
            home.join("notes.md"),
            format!("{} {}", shown.display(), asked.display()),
        )
        .unwrap();
        let open = HashSet::from([asked.clone()]);
        let everything = Purge {
            card: None,
            used: true,
        };
        let after = report_at(&home, &[], &BTreeSet::new(), &open, Some(everything), None, now());
        assert_eq!(after.removed_files, 1);
        assert!(!shown.exists());
        assert!(asked.exists());
        assert_eq!(after.cards[1].locked_files, 1);
        assert!(home.join("uploads").is_dir());
        let _ = fs::remove_dir_all(&home);
    }

    /// A card in a parked chat whose answer waits in the bot's queue holds
    /// its file: the chat is read from its file for it, and stays parked.
    #[test]
    fn a_parked_chats_queued_answer_holds_its_file() {
        crate::paths::testing::with_home("storage-parked", || {
            let file = crate::paths::home_dir().join("uploads/asks/c1/1-a.pdf");
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, b"pdf").unwrap();
            let key = format!(
                "storage-parked-{}",
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            );
            let card: crate::protocol::ChoiceCard = serde_json::from_value(serde_json::json!({
                "id": "c1", "state": "answered", "delivery": "queued",
                "questions": [{
                    "question": "q", "options": [],
                    "answer_images": [{ "path": file.display().to_string() }],
                }],
            }))
            .unwrap();
            crate::transcript::attach_choice(&key, None, card);
            crate::transcript::flush();
            assert_eq!(crate::transcript::park(&key, Duration::ZERO), Ok(()));
            let after = report(None, None).unwrap();
            assert_eq!(after.cards[1].locked_files, 1, "the parked chat's card was not read");
            assert!(crate::transcript::is_parked(&key), "the report read the chat in");
            crate::transcript::drop_agent(&key);
        });
    }

    /// Chat files are read for names a line at a time: an upload named in a
    /// parked chat, past a line longer than a read takes in at once, and one
    /// named in the file of a bot put away with its group, after a line that
    /// is cut short, are both found, and the parked chat stays parked.
    #[test]
    fn the_report_finds_an_upload_named_in_a_parked_chat_line_by_line() {
        crate::paths::testing::with_home("storage-lines", || {
            let home = crate::paths::home_dir();
            let parked = put(&home, &format!("{STAMP}-image_png"), 10, 40);
            let away = put(&home, &format!("{STAMP}-2-image_png"), 20, 40);
            let unused = put(&home, &format!("{STAMP}-3-image_png"), 30, 40);
            let key = format!(
                "storage-lines-{}",
                SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
            );
            crate::transcript::push_notice(&key, "bot", &"긴 줄 ".repeat(30_000), None);
            crate::transcript::push_notice(&key, "bot", &format!("![a]({}) 봐요", parked.display()), None);
            crate::transcript::flush();
            assert_eq!(crate::transcript::park(&key, Duration::ZERO), Ok(()));
            let line = |text: String| serde_json::json!({ "id": "m", "role": "user", "from": "user", "text": text, "ts": 0 });
            fs::write(
                crate::paths::transcript_path(&format!("{key}-away")),
                format!(
                    "{}\n{{\"id\":\"cut\",\"te\n{}\n",
                    line("긴 줄 ".repeat(30_000)),
                    line(format!("[b]({})", away.display()))
                ),
            )
            .unwrap();

            let after = report_at(&home, &[], &BTreeSet::new(), &HashSet::new(), None, None, now());
            let images = &after.cards[0];
            assert_eq!((images.used_files, images.unused_files), (2, 1));
            assert!(crate::transcript::is_parked(&key), "the report read the chat in");
            assert!(unused.exists());
            crate::transcript::drop_agent(&key);
        });
    }

    #[test]
    fn what_a_bot_has_not_read_yet_is_never_taken() {
        let _home = crate::paths::testing::temp_home("storage");
        let home = home("unread");
        let held = put(&home, "uploads/asks/c1/1-a.pdf", 10, 40);
        let queued = put(&home, &format!("{STAMP}-a_txt"), 20, 40);
        let waiting = put(&home, &format!("{STAMP}-b_txt"), 30, 40);
        let read = put(&home, "uploads/asks/c2/1-b.pdf", 40, 40);
        let message = |value: serde_json::Value| -> ChatMessage {
            serde_json::from_value(value).unwrap()
        };
        let card = |id: &str, delivery: &str, file: &Path| {
            message(serde_json::json!({
                "id": id, "role": "assistant", "from": "bot", "text": "", "ts": 0,
                "choice": {
                    "id": id, "state": "answered", "delivery": delivery,
                    "questions": [{
                        "question": "q", "options": [],
                        "answer_images": [{ "path": file.display().to_string() }],
                    }],
                },
            }))
        };
        let line = message(serde_json::json!({
            "id": "m", "role": "user", "from": "user", "ts": 0, "queued": true,
            "text": format!("[a]({})", queued.display()),
        }));
        fs::create_dir_all(home.join("waits")).unwrap();
        fs::write(
            home.join("waits/bot.json"),
            serde_json::json!({ "tells": [waiting.display().to_string()] }).to_string(),
        )
        .unwrap();
        let messages = [card("c1", "held", &held), line, card("c2", "read", &read)];
        let everything = Purge {
            card: None,
            used: true,
        };
        let after = report_at(
            &home,
            &messages,
            &BTreeSet::new(),
            &HashSet::new(),
            Some(everything),
            None,
            now(),
        );
        assert!(held.exists() && queued.exists() && waiting.exists());
        assert!(!read.exists());
        assert_eq!(after.removed_files, 1);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_copy_of_an_old_file_is_new_here_and_a_remote_folder_stays() {
        let _home = crate::paths::testing::temp_home("storage");
        let home = home("copy");
        let source = put(&home, "elsewhere/old.pdf", 10, 0);
        fs::File::options()
            .write(true)
            .open(&source)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(90 * DAY))
            .unwrap();
        fs::create_dir_all(home.join("uploads")).unwrap();
        let copy = home.join(format!("{STAMP}-old_pdf"));
        fs::copy(&source, &copy).unwrap();
        let everything = || Purge {
            card: None,
            used: false,
        };
        let soon = SystemTime::now() + Duration::from_secs(60);
        let after = report_at(
            &home,
            &[],
            &BTreeSet::new(),
            &HashSet::new(),
            Some(everything()),
            None,
            soon,
        );
        assert!(copy.exists());
        assert_eq!(after.cards[2].recent_files, 1);

        let remote = put(&home, "uploads/remote/pc/bot/x.png", 10, 40);
        run(&home, Some(everything()), None);
        assert!(!remote.exists());
        assert!(remote.parent().unwrap().is_dir());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_locked_file_stays_whatever_is_asked() {
        let _home = crate::paths::testing::temp_home("storage");
        let home = home("kept");
        let shown = put(&home, &format!("{STAMP}-image_png"), 10, 40);
        let lost = put(&home, &format!("{STAMP}-2-image_png"), 20, 40);
        let kept = BTreeSet::from([
            format!("{}-image_png", &STAMP["uploads/".len()..]),
            format!("{}-2-image_png", &STAMP["uploads/".len()..]),
        ]);
        fs::write(home.join("notes.md"), shown.display().to_string()).unwrap();
        for used in [false, true] {
            let everything = Purge { card: None, used };
            let after = report_at(
                &home,
                &[],
                &kept,
                &HashSet::new(),
                Some(everything),
                None,
                now(),
            );
            assert_eq!(after.removed_files, 0);
            let images = &after.cards[0];
            assert_eq!(images.kept_files, 2);
            assert_eq!((images.used_files, images.unused_files), (0, 0));
        }
        assert!(shown.exists() && lost.exists());
        let _ = fs::remove_dir_all(&home);
    }
}
