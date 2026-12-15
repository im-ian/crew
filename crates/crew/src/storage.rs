//! What Crew keeps under `uploads`, in the four cards of Settings › Storage,
//! and the clearing of it.
//!
//! A file a chat still shows is left unless the user asks for it too. A file
//! under a day old may still sit in a draft, and one of a question or a send
//! still waiting is about to be read, so those are never taken.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::protocol::{StorageCard, StorageReport};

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

/// Records of a send not delivered yet. What they name stays.
const WAITING: [&str; 2] = ["held-sends.json", "answer-hold.json"];

struct File {
    path: PathBuf,
    /// Its path under `uploads`, as records write it.
    name: String,
    bytes: u64,
    modified: SystemTime,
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

fn files_under(uploads: &Path) -> Vec<File> {
    let mut found = Vec::new();
    crate::ask_images::walk(uploads, &mut found);
    found
        .into_iter()
        .filter_map(|(path, bytes, modified)| {
            let name = path.strip_prefix(uploads).ok()?.to_str()?.to_string();
            let card = card_of(&name);
            Some(File {
                path,
                name,
                bytes,
                modified,
                card,
            })
        })
        .collect()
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
        }
        let mut lengths: Vec<usize> = forms.keys().map(Vec::len).collect();
        lengths.sort_unstable();
        lengths.dedup();
        Self { forms, lengths }
    }

    /// Marks every file `text` names by its path under `uploads`.
    fn find(&self, text: &[u8], found: &mut HashSet<usize>) {
        const DIR: &[u8] = b"uploads/";
        for (at, window) in text.windows(DIR.len()).enumerate() {
            if window != DIR {
                continue;
            }
            let rest = &text[at + DIR.len()..];
            for &length in &self.lengths {
                let Some(name) = rest.get(..length) else {
                    break;
                };
                if let Some(&file) = self.forms.get(name) {
                    found.insert(file);
                }
            }
        }
    }
}

/// Every record file under the Crew home.
fn records(home: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![home.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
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
pub fn report(purge: Option<Purge>, older_than_days: Option<u32>) -> StorageReport {
    let home = crate::paths::home_dir();
    // Messages not written to disk yet, and the pictures of open questions.
    let unwritten: Vec<Vec<u8>> = crate::transcript::all_messages()
        .iter()
        .filter_map(|(_, message)| serde_json::to_vec(message).ok())
        .collect();
    report_at(
        &home,
        &unwritten,
        &crate::ask_images::open_paths(),
        purge,
        older_than_days,
        SystemTime::now(),
    )
}

fn report_at(
    home: &Path,
    unwritten: &[Vec<u8>],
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
    for text in unwritten {
        names.find(text, &mut used);
    }
    for path in records(home) {
        let Ok(text) = fs::read(&path) else {
            continue;
        };
        names.find(&text, &mut used);
        let name = path.file_name().and_then(|name| name.to_str());
        if name.is_some_and(|name| WAITING.contains(&name)) {
            names.find(&text, &mut waiting);
        }
    }

    let age = |file: &File| now.duration_since(file.modified).unwrap_or_default();
    let cutoff = older_than_days.map(|days| Duration::from_secs(u64::from(days) * 86_400));
    let locked = |i: usize, file: &File| waiting.contains(&i) || open.contains(&file.path);
    let takeable = |i: usize, file: &File| {
        !locked(i, file)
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
    let mut gone = HashSet::new();
    if let Some(purge) = purge {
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
        // A folder that just lost its last file goes too.
        for &i in &gone {
            let mut dir = files[i].path.parent();
            while let Some(folder) = dir.filter(|dir| *dir != uploads) {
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
        if takeable(i, &file) {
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

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60;

    fn put(home: &Path, name: &str, len: usize, days: u64) -> PathBuf {
        let path = home.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![b'x'; len]).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(days * DAY))
            .unwrap();
        path
    }

    const STAMP: &str = "uploads/2026-01-01T00-00-00Z";

    fn run(home: &Path, purge: Option<Purge>, older: Option<u32>) -> StorageReport {
        report_at(home, &[], &HashSet::new(), purge, older, SystemTime::now())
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

    #[test]
    fn a_clean_up_takes_only_what_no_chat_shows_and_is_a_day_old() {
        let home = home("unused");
        let shown = put(&home, &format!("{STAMP}-image_png"), 10, 40);
        let lost = put(&home, &format!("{STAMP}-2-image_png"), 20, 40);
        let new = put(&home, &format!("{STAMP}-3-image_png"), 30, 0);
        let queued = put(&home, &format!("{STAMP}-a_txt"), 40, 40);
        let card = put(&home, "uploads/asks/c1/my \"q\".png", 50, 40);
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
        let after = report_at(&home, &[], &open, Some(everything), None, SystemTime::now());
        assert_eq!(after.removed_files, 1);
        assert!(!shown.exists());
        assert!(asked.exists());
        assert_eq!(after.cards[1].locked_files, 1);
        assert!(home.join("uploads").is_dir());
        let _ = fs::remove_dir_all(&home);
    }
}
