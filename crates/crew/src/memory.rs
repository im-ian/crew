use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::paths;

pub fn read(agent_id: &str) -> String {
    read_path(&paths::memory_path(agent_id))
}

pub fn write(agent_id: &str, text: &str) -> anyhow::Result<()> {
    write_path(&paths::memory_path(agent_id), text)
}

pub fn read_shared() -> String {
    read_path(&paths::shared_memory_path())
}

pub fn write_shared(text: &str) -> anyhow::Result<()> {
    write_path(&paths::shared_memory_path(), text)
}

/// Writes the shared notes only if they still read `base`, so the settings
/// can't drop a note a bot added while they were open. Blank notes remove the
/// file, as the group notes do.
pub fn write_shared_if_unchanged(base: &str, text: &str) -> anyhow::Result<bool> {
    let path = paths::shared_memory_path();
    let _hold = hold(&path);
    if read_path(&path) != base {
        return Ok(false);
    }
    if text.trim().is_empty() {
        let _ = fs::remove_file(&path);
    } else {
        write_path_unlocked(&path, text)?;
    }
    Ok(true)
}

pub fn append_shared(text: &str) -> anyhow::Result<()> {
    append_path(&paths::shared_memory_path(), text)
}

/// A group's notes. The user edits them in the group settings, and a bot in
/// the group with `crew group memory`.
pub fn read_group(group_id: &str) -> String {
    read_path(&paths::group_memory_path(group_id))
}

pub fn write_group(group_id: &str, text: &str) -> anyhow::Result<()> {
    let path = paths::group_memory_path(group_id);
    let _hold = hold(&path);
    write_group_held(&path, text)
}

/// Writes `text` only if the notes still read `base`, so the settings dialog
/// can't drop a note a bot added while it was open.
pub fn write_group_if_unchanged(group_id: &str, base: &str, text: &str) -> anyhow::Result<bool> {
    let path = paths::group_memory_path(group_id);
    let _hold = hold(&path);
    if read_path(&path) != base {
        return Ok(false);
    }
    write_group_held(&path, text)?;
    Ok(true)
}

pub fn append_group(group_id: &str, text: &str) -> anyhow::Result<()> {
    append_path(&paths::group_memory_path(group_id), text)
}

pub fn remove_group(group_id: &str) {
    let path = paths::group_memory_path(group_id);
    let _hold = hold(&path);
    let _ = fs::remove_file(path);
}

/// The name and notes of `folder`, the group a bot sits in. Notes are blank
/// while it has none.
pub fn group_notes(folder: Option<&crate::groups::SidebarGroup>) -> Option<(String, String)> {
    let folder = folder?;
    Some((folder.name.clone(), read_group(&folder.id)))
}

/// Notes to show, by whose they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "of", rename_all = "snake_case")]
pub enum Notes {
    Bot { agent: String },
    /// The shared notes with the teammate list, as `agent` has them.
    Shared { agent: Option<String> },
    Group { group: String },
}

/// How new notes go in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "how", rename_all = "snake_case")]
pub enum Save {
    /// Over what is there.
    Set,
    Append,
    /// Over what is there, only if it still reads `base`.
    Replace { base: String },
}

/// Saves notes. False when a `Replace` found them changed.
pub fn save(notes: &Notes, text: &str, how: &Save) -> anyhow::Result<bool> {
    match (notes, how) {
        (Notes::Bot { agent }, Save::Set) => write(agent, text)?,
        (Notes::Bot { agent }, Save::Append) => append(agent, text)?,
        (Notes::Bot { .. }, Save::Replace { .. }) => anyhow::bail!("a bot's memory is set or appended"),
        (Notes::Shared { .. }, Save::Set) => write_shared(text)?,
        (Notes::Shared { .. }, Save::Append) => append_shared(text)?,
        (Notes::Shared { .. }, Save::Replace { base }) => return write_shared_if_unchanged(base, text),
        (Notes::Group { group }, Save::Set) => write_group(group, text)?,
        (Notes::Group { group }, Save::Append) => append_group(group, text)?,
        (Notes::Group { group }, Save::Replace { base }) => return write_group_if_unchanged(group, base, text),
    }
    Ok(true)
}

/// What the `show` commands print.
pub fn shown(notes: &Notes) -> anyhow::Result<String> {
    let id = match notes {
        Notes::Bot { agent } => return Ok(read(agent)),
        Notes::Group { group } => return Ok(read_group(group)),
        Notes::Shared { agent } => agent.as_deref(),
    };
    let cfg = crate::config::Config::load()?;
    let agent = id.and_then(|id| cfg.agents.iter().find(|a| a.id == id));
    // Read once, so the teammate list and the group notes name one group.
    let folder = id.and_then(crate::groups::folder_of);
    let mut text = crate::config::shared_memory_body(agent, &cfg.agents, &read_shared(), folder.as_ref());
    if id.is_some() {
        text.push_str(&crate::config::group_memory_section(group_notes(folder.as_ref()).as_ref()));
    }
    Ok(text)
}

fn read_path(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn hold(path: &Path) -> crate::sys::lock::Hold {
    let dir = crate::paths::memory_dir();
    if path.starts_with(&dir) {
        return hold_dir();
    }
    crate::sys::lock::hold_beside(path)
}

/// One lock for every note under `memory/`. A save and a sweep share it.
pub(crate) fn hold_dir() -> crate::sys::lock::Hold {
    crate::sys::lock::hold_beside(&crate::paths::memory_dir())
}

fn write_group_held(path: &Path, text: &str) -> anyhow::Result<()> {
    if text.trim().is_empty() {
        let _ = fs::remove_file(path);
        return Ok(());
    }
    write_path_unlocked(path, text)
}

fn write_path(path: &Path, text: &str) -> anyhow::Result<()> {
    let _hold = hold(path);
    write_path_unlocked(path, text)
}

fn write_path_unlocked(path: &Path, text: &str) -> anyhow::Result<()> {
    ensure_parent(path)?;
    // A bot's turn or `crew memory append` may read it mid-write.
    paths::write_atomic(path, text.as_bytes())?;
    Ok(())
}

/// Past this many characters a bot is asked to make its memory shorter. All
/// of it is in its context, so a long one crowds out the work.
const LONG: usize = 10_000;

/// What a bot hears after it saved a memory of `text`, when that is long. The
/// save stands, and nothing is cut.
pub fn long_notice(text: &str) -> Option<String> {
    let chars = text.chars().count();
    if chars <= LONG {
        return None;
    }
    let digits = chars.to_string();
    let grouped: String = digits
        .chars()
        .enumerate()
        .flat_map(|(at, digit)| (at > 0 && (digits.len() - at) % 3 == 0).then_some(',').into_iter().chain([digit]))
        .collect();
    Some(format!(
        "Saved. Your memory is now {grouped} characters, and all of it is in your context in every new session and after every compact. Move progress notes to a file, keep only its path, and drop finished work: `crew memory show`, then `crew memory set`."
    ))
}

pub fn append(agent_id: &str, text: &str) -> anyhow::Result<()> {
    append_path(&paths::memory_path(agent_id), text)
}

fn append_path(path: &Path, text: &str) -> anyhow::Result<()> {
    let add = text.trim_end();
    if add.is_empty() {
        return Ok(());
    }
    #[cfg(test)]
    WRITER_AT.store(true, std::sync::atomic::Ordering::SeqCst);
    let _hold = hold(path);
    ensure_parent(path)?;
    // Append in place rather than read and rewrite: bots append on their own,
    // sometimes several at once, and a rewrite from a stale or failed read
    // dropped the other notes.
    let mut file = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(path)?;
    let mut line = String::new();
    if file.metadata()?.len() > 0 {
        let mut last = [0u8];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        if last[0] != b'\n' {
            line.push('\n');
        }
    }
    line.push_str(add);
    line.push('\n');
    file.write_all(line.as_bytes())?;
    Ok(())
}

pub fn copy(src: &str, dst: &str) -> anyhow::Result<()> {
    let from = paths::memory_path(src);
    if !from.exists() {
        return Ok(());
    }
    let to = paths::memory_path(dst);
    if src == dst || from == to {
        return Ok(());
    }
    ensure_parent(&to)?;
    let _hold = hold(&to);
    fs::copy(&from, &to)?;
    Ok(())
}

pub fn remove(agent_id: &str) {
    let path = paths::memory_path(agent_id);
    let _hold = hold(&path);
    let _ = fs::remove_file(path);
}

/// Set by a test just before a note save takes its file lock.
#[cfg(test)]
pub static WRITER_AT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn ensure_parent(path: &Path) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_long_memory_is_spoken_of() {
        // Characters, not bytes: a Korean one is three.
        assert!(super::long_notice(&"가".repeat(super::LONG)).is_none());
        let notice = super::long_notice(&"가".repeat(super::LONG + 1)).unwrap();
        assert!(notice.starts_with("Saved. Your memory is now 10,001 characters,"), "{notice}");
        let notice = super::long_notice(&"a".repeat(1_234_567)).unwrap();
        assert!(notice.contains(" 1,234,567 characters"), "{notice}");
    }

    use super::*;
    use crate::paths::testing::with_home;

    fn with_home_dir<R>(f: impl FnOnce() -> R) -> R {
        with_home("memory", f)
    }

    #[test]
    fn write_read_append_copy_remove() {
        with_home_dir(|| {
            assert!(read("alpha").is_empty());
            write("alpha", "one").unwrap();
            assert_eq!(read("alpha"), "one");
            append("alpha", "two").unwrap();
            assert_eq!(read("alpha"), "one\ntwo\n");
            copy("alpha", "beta").unwrap();
            assert_eq!(read("beta"), "one\ntwo\n");
            remove("alpha");
            assert!(read("alpha").is_empty());
            assert_eq!(read("beta"), "one\ntwo\n");
            copy("missing", "gamma").unwrap();
            assert!(read("gamma").is_empty());
        });
    }

    #[test]
    fn concurrent_appends_keep_every_note() {
        with_home_dir(|| {
            write("alpha", "keep me").unwrap();
            std::thread::scope(|s| {
                for t in 0..8 {
                    s.spawn(move || {
                        for i in 0..25 {
                            append("alpha", &format!("note {t}-{i}")).unwrap();
                        }
                    });
                }
            });
            // Racing over "keep me" having no newline can leave a blank line;
            // what matters is that no note is lost.
            let text = read("alpha");
            let notes = text.lines().filter(|l| !l.is_empty()).count();
            assert_eq!(notes, 1 + 8 * 25, "{text}");
            assert!(text.starts_with("keep me\n"));
        });
    }

    #[test]
    fn path_is_under_memory_dir() {
        with_home_dir(|| {
            let p = paths::memory_path("grok");
            assert!(p.ends_with("memory/grok.md"));
            write("weird/id", "x").unwrap();
            assert!(paths::memory_path("weird/id").ends_with("memory/weird_id.md"));
            assert_eq!(read("weird/id"), "x");
        });
    }

    #[test]
    fn shared_notes_are_not_a_bots_memory() {
        with_home_dir(|| {
            write("alpha", "mine").unwrap();
            write_shared("team").unwrap();
            append_shared("also").unwrap();
            assert_eq!(read("alpha"), "mine");
            assert_eq!(read_shared(), "team\nalso\n");
            remove("alpha");
            assert_eq!(read_shared(), "team\nalso\n");
        });
    }

    #[test]
    fn settings_save_shared_notes_only_over_what_they_loaded() {
        with_home_dir(|| {
            write_shared("one\n").unwrap();
            let loaded = read_shared();
            // A bot adds a line while the settings are open.
            append_shared("two").unwrap();
            assert!(!write_shared_if_unchanged(&loaded, "mine").unwrap());
            assert_eq!(read_shared(), "one\ntwo\n");
            let loaded = read_shared();
            assert!(write_shared_if_unchanged(&loaded, "mine").unwrap());
            assert_eq!(read_shared(), "mine");
            // Blank notes remove the file, and a blank file reads the same.
            assert!(write_shared_if_unchanged("mine", "  \n").unwrap());
            assert!(!paths::shared_memory_path().exists());
            assert!(write_shared_if_unchanged("", "fresh").unwrap());
            assert_eq!(read_shared(), "fresh");
        });
    }

    #[test]
    fn group_notes_follow_the_bots_group() {
        with_home_dir(|| {
            let groups = vec![crate::groups::SidebarGroup {
                id: "g1".into(),
                name: "app".into(),
                collapsed: false,
                items: vec!["agent:alpha".into()],
                path: None,
                lead: None,
                worktree: crate::groups::WorktreeChoice::On,
            }];
            crate::groups::save(&groups).unwrap();
            assert_eq!(
                group_notes(crate::groups::folder_of("alpha").as_ref()),
                Some(("app".into(), String::new()))
            );
            write_group("g1", "ship on fridays").unwrap();
            assert_eq!(read_group("g1"), "ship on fridays");
            assert_eq!(
                group_notes(crate::groups::folder_of("alpha").as_ref()),
                Some(("app".into(), "ship on fridays".into()))
            );
            assert_eq!(group_notes(crate::groups::folder_of("beta").as_ref()), None);
            write_group("g1", "  ").unwrap();
            assert!(!paths::group_memory_path("g1").exists());
            append_group("g1", "bot note").unwrap();
            assert!(!write_group_if_unchanged("g1", "", "user edit").unwrap());
            assert!(write_group_if_unchanged("g1", "bot note\n", "both").unwrap());
            assert_eq!(read_group("g1"), "both");
            remove_group("g1");
            assert!(read_group("g1").is_empty());
        });
    }

    #[test]
    fn reset_archive_leaves_memory() {
        with_home_dir(|| {
            write("alpha", "keep me").unwrap();
            let dir = paths::home_dir().join("archive-test");
            crate::transcript::archive_and_clear("alpha", &dir).unwrap();
            assert_eq!(read("alpha"), "keep me");
        });
    }

    #[test]
    fn grok_spawn_injects_memory_into_rules() {
        with_home_dir(|| {
            write("alpha", "remember the red balloon").unwrap();
            let c = crate::config::AgentConfig::new(
                "alpha".into(),
                "Alpha".into(),
                vec!["grok".into(), "--always-approve".into()],
                None,
            );
            let argv = c.spawn_cmd(false);
            let i = argv.iter().position(|a| a == "--rules").expect("--rules");
            let rules = argv.get(i + 1).map(|s| s.as_str()).unwrap_or("");
            assert!(rules.contains("remember the red balloon"), "{rules}");
            assert!(rules.contains("crew tell"), "{rules}");
            let claude = crate::config::AgentConfig::new(
                "alpha".into(),
                "Alpha".into(),
                vec!["claude".into()],
                None,
            )
            .spawn_cmd(false);
            assert_eq!(claude[1], "--append-system-prompt");
            assert!(claude[2].contains("remember the red balloon"));
        });
    }
}
