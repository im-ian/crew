//! Where a file a bot named by a relative path may really be. A bot writes a
//! path from wherever its shell happened to be, which is not always the folder
//! Crew knows it by. When the path is not under that folder, it is looked for
//! from the folders the chat and the bot's recent tool calls point at.

use std::collections::{HashMap, VecDeque};
use crate::paths::Canonical;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

/// How many recent working folders a bot keeps. Memory only: a restart forgets them.
const RECENT_DIRS: usize = 8;
/// How many of the chat's last messages are read for folders.
const RECENT_MESSAGES: usize = 40;

/// What a search found: the files (absolute, ones `/api/file` may show), and
/// the folders it looked from, home as `~`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Located {
    pub found: Vec<String>,
    pub looked: Vec<String>,
}

fn recent() -> &'static Mutex<HashMap<String, VecDeque<PathBuf>>> {
    static RECENT: OnceLock<Mutex<HashMap<String, VecDeque<PathBuf>>>> = OnceLock::new();
    RECENT.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Keep the folders a tool call of `agent` worked in, newest first.
pub fn note_tool(agent: &str, detail: &str) {
    let dirs = tool_dirs(detail);
    if dirs.is_empty() {
        return;
    }
    let Ok(mut map) = recent().lock() else {
        return;
    };
    let list = map.entry(agent.to_string()).or_default();
    for dir in dirs.into_iter().rev() {
        list.retain(|d| d != &dir);
        list.push_front(dir);
    }
    list.truncate(RECENT_DIRS);
}

pub fn recent_dirs(agent: &str) -> Vec<PathBuf> {
    recent()
        .lock()
        .ok()
        .and_then(|m| m.get(agent).map(|l| l.iter().cloned().collect()))
        .unwrap_or_default()
}

/// The folders a tool call names: a working folder it was given, where the
/// files it read or wrote sit, and where its shell command `cd`s to. Only
/// absolute ones: a relative one has nothing to be read from here.
pub fn tool_dirs(detail: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(detail) else {
        return out;
    };
    for key in ["cwd", "workdir", "working_directory", "target_directory", "dir_path", "directory"] {
        if let Some(dir) = map.get(key).and_then(|v| v.as_str()).and_then(absolute) {
            add(dir);
        }
    }
    for key in ["target_file", "file_path", "path", "notebook_path"] {
        if let Some(path) = map.get(key).and_then(|v| v.as_str()).and_then(absolute) {
            if path.is_dir() {
                add(path);
            } else if let Some(parent) = path.parent() {
                add(parent.to_path_buf());
            }
        }
    }
    if let Some(cmd) = map.get("command").and_then(|v| v.as_str()) {
        for dir in cd_targets(cmd) {
            add(dir);
        }
    }
    out
}

/// `~` expanded, when the result is absolute.
fn absolute(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let p = crate::paths::expand_tilde(raw);
    p.is_absolute().then_some(p)
}

/// The absolute folders a shell command `cd`s into, as it starts a command.
fn cd_targets(cmd: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for part in cmd.split(['\n', ';', '&', '|', '(']) {
        let part = part.trim();
        let Some(rest) = part.strip_prefix("cd ") else {
            continue;
        };
        let rest = rest.trim();
        let dir = if let Some(q) = rest.strip_prefix('"') {
            q.split('"').next().unwrap_or("")
        } else if let Some(q) = rest.strip_prefix('\'') {
            q.split('\'').next().unwrap_or("")
        } else {
            rest.split_whitespace().next().unwrap_or("")
        };
        if let Some(dir) = absolute(dir) {
            out.push(dir);
        }
    }
    out
}

/// The folders a message names: each path in it (absolute, `~`, or relative
/// to `base`) that is a folder, or the folder of one that is a file.
pub fn message_dirs(text: &str, base: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || matches!(c, '`' | '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',')) {
        let word = word.trim_end_matches(['.', ':', ';', '!', '?']);
        let word = strip_line(word);
        // A path on Windows has `\` between its parts.
        let has_separator = word.contains('/') || (cfg!(windows) && word.contains('\\'));
        if !has_separator || word.contains("://") {
            continue;
        }
        let path = if word.starts_with('/') || word.starts_with('~') || Path::new(word).is_absolute() {
            crate::paths::expand_tilde(word)
        } else if let Some(base) = base {
            base.join(word.trim_start_matches("./"))
        } else {
            continue;
        };
        let dir = if path.is_dir() {
            path
        } else if path.is_file() {
            match path.parent() {
                Some(p) => p.to_path_buf(),
                None => continue,
            }
        } else {
            continue;
        };
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

/// `a/b.ts:12` or `a/b.ts:12:4` as `a/b.ts`.
fn strip_line(word: &str) -> &str {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut w = word;
    for _ in 0..2 {
        match w.rsplit_once(':') {
            Some((head, tail)) if digits(tail) => w = head,
            _ => break,
        }
    }
    w
}

/// Every file whose path ends in `rel` under the folders in `bases`, in
/// their order, that `/api/file` may show; and the folders looked from. A
/// folder is searched down a few levels, except the home folder and above
/// it, which only take `rel` straight under them.
pub fn search(rel: &str, bases: &[PathBuf]) -> Located {
    let rel_path = Path::new(rel.trim().trim_start_matches("./"));
    let mut located = Located::default();
    if rel.trim().is_empty() || rel_path.is_absolute() {
        return located;
    }
    let home = user_home().and_then(|h| h.canon().ok());
    let mut seen_dirs: Vec<PathBuf> = Vec::new();
    let mut seen_files: Vec<PathBuf> = Vec::new();
    for base in bases {
        let Ok(dir) = base.canon() else {
            continue;
        };
        if !dir.is_dir() || seen_dirs.contains(&dir) {
            continue;
        }
        seen_dirs.push(dir.clone());
        located.looked.push(tilde(base));
        let straight = dir.join(rel_path);
        let hit = if straight.is_file() {
            Some(straight)
        } else if home.as_ref().is_some_and(|h| h.starts_with(&dir)) {
            None
        } else {
            crate::files::find_under(&dir, rel_path)
        };
        let Some(hit) = hit else { continue };
        let Ok(real) = hit.canon() else { continue };
        if seen_files.contains(&real) {
            continue;
        }
        if crate::web::file_state(&hit) != crate::web::FileState::Exists {
            continue;
        }
        seen_files.push(real);
        // One separator all through: `rel` may have written `/` on Windows.
        located.found.push(hit.components().collect::<PathBuf>().display().to_string());
    }
    located
}

fn user_home() -> Option<PathBuf> {
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .or_else(|| cfg!(windows).then(crate::sys::user_home).flatten())
}

fn tilde(p: &Path) -> String {
    let shown = p.display().to_string();
    match user_home() {
        Some(home) => {
            let home = home.display().to_string();
            match shown.strip_prefix(&home) {
                Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("~{rest}"),
                _ => shown,
            }
        }
        None => shown,
    }
}

/// The folders to look from for `agent`'s file: `base` (where the window
/// read it from), the bot's folders, the folders its last messages name,
/// and where its recent tool calls worked.
pub fn bases_for(agent: &str, base: Option<&Path>, own: &[PathBuf]) -> Vec<PathBuf> {
    let mut bases: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        if !bases.contains(&p) {
            bases.push(p);
        }
    };
    if let Some(base) = base {
        add(base.to_path_buf());
    }
    for dir in own {
        add(dir.clone());
    }
    let messages = crate::transcript::last_rows(agent, RECENT_MESSAGES);
    for msg in messages.iter().rev() {
        for dir in message_dirs(&msg.text, base) {
            add(dir);
        }
    }
    for dir in recent_dirs(agent) {
        add(dir);
    }
    bases
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "crew-locate-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canon().unwrap()
    }

    /// An absolute path that is one on Windows too, where a bare `/srv` is not.
    fn abs(p: &str) -> String {
        if cfg!(windows) { format!("C:{p}") } else { p.to_string() }
    }

    /// `p` with the system's separator, as a search writes a path it found.
    fn plain(p: PathBuf) -> String {
        p.components().collect::<PathBuf>().display().to_string()
    }

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "x").unwrap();
    }

    #[test]
    fn a_tool_call_names_the_folders_it_worked_in() {
        let d = dir("tool");
        touch(&d.join("art/diff.png"));
        let detail = serde_json::json!({ "target_file": d.join("art/diff.png") }).to_string();
        assert_eq!(tool_dirs(&detail), vec![d.join("art")]);
        let detail = serde_json::json!({ "command": format!("cd \"{}\" && ls; cd rel", d.display()), "cwd": abs("/srv/app") }).to_string();
        assert_eq!(tool_dirs(&detail), vec![PathBuf::from(abs("/srv/app")), d.clone()]);
        assert!(tool_dirs("not json").is_empty());
    }

    #[test]
    fn recent_folders_are_newest_first_and_capped() {
        for i in 0..12 {
            note_tool("locate-cap", &serde_json::json!({ "cwd": abs(&format!("/w/{i}")) }).to_string());
        }
        note_tool("locate-cap", &serde_json::json!({ "cwd": abs("/w/3") }).to_string());
        let dirs = recent_dirs("locate-cap");
        assert_eq!(dirs.len(), RECENT_DIRS);
        assert_eq!(dirs[0], PathBuf::from(abs("/w/3")));
        assert_eq!(dirs[1], PathBuf::from(abs("/w/11")));
    }

    #[test]
    fn a_message_names_folders_by_absolute_and_relative_paths() {
        let d = dir("msg");
        touch(&d.join("wt/.claude/artifacts/pr196/Input-xs/diff.png"));
        std::fs::create_dir_all(d.join("plain")).unwrap();
        let text = format!(
            "비교 이미지는 `wt/.claude/artifacts/pr196` 에 있습니다. 원본 `{}:3`, 없는 `nope/x`",
            d.join("plain").display()
        );
        let dirs = message_dirs(&text, Some(&d));
        assert_eq!(dirs, vec![d.join("wt/.claude/artifacts/pr196"), d.join("plain")]);
    }

    #[test]
    fn a_file_outside_the_bots_folder_is_found_from_another_folder() {
        let _home = crate::paths::testing::temp_home("locate");
        let work = dir("work");
        let other = dir("other");
        touch(&other.join("images/a.png"));
        let found = search("images/a.png", &[work.clone(), other.clone()]);
        assert_eq!(found.found, vec![plain(other.join("images/a.png"))]);
        assert_eq!(found.looked.len(), 2);
        // Further down the folder too, by whole parts of the path.
        let deep = dir("deep");
        touch(&deep.join("pkg/ui/images/b.png"));
        let found = search("images/b.png", &[deep.clone()]);
        assert_eq!(found.found, vec![plain(deep.join("pkg/ui/images/b.png"))]);
    }

    #[test]
    fn a_file_in_several_places_is_every_one_of_them_once() {
        let _home = crate::paths::testing::temp_home("locate");
        let a = dir("many-a");
        let b = dir("many-b");
        touch(&a.join("images/a.png"));
        touch(&b.join("images/a.png"));
        let found = search("images/a.png", &[a.clone(), b.clone(), a.clone()]);
        assert_eq!(found.found.len(), 2);
        assert_eq!(found.looked.len(), 2);
    }

    #[test]
    fn a_file_where_files_are_not_shown_is_not_found() {
        let _home = crate::paths::testing::temp_home("locate");
        let d = dir("hidden");
        let session = d.join(".grok/sessions/s1");
        touch(&session.join("images/a.png"));
        let found = search("images/a.png", &[session.clone()]);
        assert!(found.found.is_empty(), "{found:?}");
        assert_eq!(found.looked.len(), 1);
        assert!(search("/etc/hosts", &[d.clone()]).found.is_empty());
    }
}
