//! A text or code file a bot shows the user: where `crew show` points, and
//! what the window reads to draw it beside the chat.

use std::fs::File;
use std::io::Read;
use crate::paths::Canonical;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// The most of a file the window reads. A longer one is cut at a line.
pub const MAX_READ: u64 = 1024 * 1024;

/// How much of the start a NUL byte is looked for in, to tell a binary file.
const SNIFF: usize = 8 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TextFile {
    /// Absolute, with `~` expanded.
    pub path: String,
    pub text: String,
    /// The whole file's size in bytes, not only what was read.
    pub size: u64,
    /// Only the first `MAX_READ` bytes are in `text`, up to the last full line.
    pub truncated: bool,
}

/// `path` as `crew show` takes it: `~` expanded and a relative path read from
/// `cwd`, canonicalized. A trailing `:<line>` (or `:<line>:<col>`) is the line
/// to open at, but only when the path without it is the file, so a name that
/// really ends in `:12` is still that file. The line is 1-based.
pub fn resolve_show(raw: &str, cwd: &Path) -> Result<(PathBuf, Option<u32>), String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("show needs a file path".into());
    }
    let whole = absolute(raw, cwd);
    if whole.exists() {
        return file_only(&whole).map(|p| (p, None));
    }
    if let Some((base, line)) = split_line(raw) {
        let path = absolute(base, cwd);
        if path.exists() {
            return file_only(&path).map(|p| (p, Some(line)));
        }
    }
    Err(format!("not found: {}", whole.display()))
}

/// A path written from a folder, not from the root or home.
pub fn is_relative(raw: &str) -> bool {
    let raw = raw.trim();
    !raw.is_empty() && !raw.starts_with('/') && !raw.starts_with('~')
}

/// `raw` without a trailing `:<line>` (or `:<line>:<col>`), and the line.
pub fn split_show_line(raw: &str) -> (&str, Option<u32>) {
    let raw = raw.trim();
    match split_line(raw) {
        Some((base, line)) => (base, Some(line)),
        None => (raw, None),
    }
}

/// What a file row says: the path, and `:<line>` when there is one.
pub fn row_text(path: &Path, line: Option<u32>) -> String {
    match line {
        Some(line) => format!("{}:{line}", path.display()),
        None => path.display().to_string(),
    }
}

fn absolute(raw: &str, cwd: &Path) -> PathBuf {
    let path = crate::paths::expand_tilde(raw);
    if path.is_absolute() {
        path
    } else {
        cwd.join(path)
    }
}

fn file_only(path: &Path) -> Result<PathBuf, String> {
    if path.is_dir() {
        return Err(format!("folder: {}", path.display()));
    }
    path.canon()
        .map_err(|err| format!("not found: {}: {err}", path.display()))
}

/// `base:12` or `base:12:4` as the base and line 12. Line 0 is no line.
fn split_line(raw: &str) -> Option<(&str, u32)> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (head, last) = raw.rsplit_once(':')?;
    if !digits(last) {
        return None;
    }
    let (base, line) = match head.rsplit_once(':') {
        Some((base, line)) if digits(line) => (base, line),
        _ => (head, last),
    };
    let line: u32 = line.parse().ok().filter(|n| *n > 0)?;
    (!base.is_empty()).then_some((base, line))
}

/// Up to `MAX_READ` bytes of a text file. Errors start with `not found: `,
/// `folder: `, `binary: `, or `blocked: `, so the window can say which. Only
/// a file `/api/file` would show is read (see `web::file_allowed`): the
/// window and a phone ask through here, and a hidden or credentials folder,
/// or a place outside the homes and temp folders, is refused before the disk
/// is looked at.
pub fn read_text(raw: &str) -> Result<TextFile, String> {
    let path = crate::paths::expand_tilde(raw.trim());
    if !path.is_absolute() {
        return Err(format!("not found: {}", path.display()));
    }
    if crate::web::file_state(&path) == crate::web::FileState::Blocked {
        return Err(format!("blocked: {}", path.display()));
    }
    // `%20` names the file with a space when the percent spelling is not there.
    let path = crate::web::choose_local_path(&path);
    read_text_capped(&path.to_string_lossy(), MAX_READ)
}

/// `read_text`, and when the file is not at `path`, the first file under
/// `base` whose path ends in `rel`. A bot writes a path from the folder its
/// shell is in, which can be below the one Crew knows: `watch-preview.html`
/// made in `crates/crew/ui` is found from the worktree's root.
pub fn read_text_near(path: &str, base: Option<&str>, rel: Option<&str>) -> Result<TextFile, String> {
    let first = read_text(path);
    let (Err(err), Some(base), Some(rel)) = (&first, base, rel) else {
        return first;
    };
    if !err.starts_with("not found") {
        return first;
    }
    match find_under(&crate::paths::expand_tilde(base), Path::new(rel)) {
        Some(found) => read_text(&found.display().to_string()),
        None => first,
    }
}

/// What a file looks like from outside: enough to tell it changed without
/// reading it. The window asks every second or so while a file is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStamp {
    /// A file is there (a folder, or nothing, is not).
    pub exists: bool,
    pub size: u64,
    /// Last write, in milliseconds since the epoch.
    pub mtime_ms: u64,
}

fn stamp_of(path: &Path) -> FileStamp {
    // One that may not be shown is not there, so its size and time say nothing.
    // Judged before a `%20` is read as a space, so an encoded key folder is
    // not stated by looking up the folder it spells.
    if crate::web::file_state(path) == crate::web::FileState::Blocked {
        return FileStamp::default();
    }
    let path = crate::web::choose_local_path(path);
    if crate::web::file_state(&path) != crate::web::FileState::Exists {
        return FileStamp::default();
    }
    let Ok(meta) = std::fs::metadata(path) else {
        return FileStamp::default();
    };
    if !meta.is_file() {
        return FileStamp::default();
    }
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64);
    FileStamp {
        exists: true,
        size: meta.len(),
        mtime_ms,
    }
}

/// The stamp of the file `read_text_near` would read: at `path`, else the
/// first file under `base` whose path ends in `rel`.
pub fn stamp_near(path: &str, base: Option<&str>, rel: Option<&str>) -> FileStamp {
    let first = stamp_of(&crate::paths::expand_tilde(path.trim()));
    if first.exists {
        return first;
    }
    let (Some(base), Some(rel)) = (base, rel) else {
        return first;
    };
    match find_under(&crate::paths::expand_tilde(base), Path::new(rel)) {
        Some(found) => stamp_of(&found),
        None => first,
    }
}

/// Where a file the window shows is, and whether it may be shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Resolved {
    pub path: String,
    pub state: crate::web::FileState,
}

/// `path` for a file's menu: `~` expanded, and looked for under `base` by
/// `rel` when it is not there, as `stamp_near` does.
pub(crate) fn resolve(path: &str, base: Option<&str>, rel: Option<&str>) -> Resolved {
    let resolved = |path: PathBuf| Resolved {
        state: crate::web::file_state(&path),
        path: path.to_string_lossy().into_owned(),
    };
    let expanded = crate::paths::expand_tilde(path.trim());
    // An encoded key folder stays blocked. It is not searched for under `base`.
    if crate::web::file_state(&expanded) == crate::web::FileState::Blocked {
        return resolved(expanded);
    }
    let first = resolved(crate::web::choose_local_path(&expanded));
    if first.state != crate::web::FileState::Missing {
        return first;
    }
    match (base, rel) {
        (Some(base), Some(rel)) => find_under(&crate::paths::expand_tilde(base), Path::new(rel))
            .map(resolved)
            .unwrap_or(first),
        _ => first,
    }
}

/// `path` as the menu's Finder and Trash take it: a file that may be shown,
/// named from its real folder, so a link is the link and not what it points to.
pub(crate) fn actionable(path: &str) -> Result<PathBuf, String> {
    let expanded = crate::paths::expand_tilde(path.trim());
    let shown = |p: &Path| crate::web::file_state(p) == crate::web::FileState::Exists;
    if crate::web::file_state(&expanded) == crate::web::FileState::Blocked {
        return Err(format!("not a file Crew shows: {}", expanded.display()));
    }
    let written = crate::web::choose_local_path(&expanded);
    let refused = || format!("not a file Crew shows: {}", written.display());
    if !shown(&written) {
        return Err(refused());
    }
    let (Some(dir), Some(name)) = (written.parent(), written.file_name()) else {
        return Err(refused());
    };
    let entry = dir.canon().map_err(|e| e.to_string())?.join(name);
    if !shown(&entry) {
        return Err(refused());
    }
    Ok(entry)
}

/// What `trash` answers for a locked file. The app reads these words to say it
/// in the user's language (`LOCKED_FILE` in `ui/src/fileMenu.ts`).
const LOCKED: &str = "this file is locked";

/// Moves the file at `path` to the Trash, from which the user can put it back.
/// One the user locked stays where it is.
pub(crate) fn trash(path: &str) -> Result<(), String> {
    let entry = actionable(path)?;
    if crate::file_locks::holds(&crate::paths::home_dir(), &entry)? {
        return Err(LOCKED.into());
    }
    move_to_trash(&entry).map(|_| ())
}

/// Where the file went.
#[cfg(all(target_os = "macos", not(test)))]
fn move_to_trash(path: &Path) -> Result<PathBuf, String> {
    mac_trash(path)
}

#[cfg(target_os = "macos")]
fn mac_trash(path: &Path) -> Result<PathBuf, String> {
    use objc2::msg_send;
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::{AnyClass, AnyObject};
    use std::ffi::{CStr, CString};
    use std::os::raw::c_char;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    #[link(name = "Foundation", kind = "framework")]
    extern "C" {}

    let raw = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    let class = |name: &CStr| AnyClass::get(name).ok_or_else(|| "Foundation is not loaded".to_string());
    let (strings, urls, managers) = (class(c"NSString")?, class(c"NSURL")?, class(c"NSFileManager")?);
    autoreleasepool(|_| unsafe {
        let text: Option<Retained<AnyObject>> = msg_send![strings, stringWithUTF8String: raw.as_ptr()];
        let text = text.ok_or_else(|| "the path is not text".to_string())?;
        let url: Option<Retained<AnyObject>> = msg_send![urls, fileURLWithPath: &*text];
        let url = url.ok_or_else(|| "the path has no URL".to_string())?;
        let manager: Retained<AnyObject> = msg_send![managers, defaultManager];
        let mut moved: *mut AnyObject = std::ptr::null_mut();
        let mut failed: *mut AnyObject = std::ptr::null_mut();
        let ok: bool = msg_send![
            &*manager,
            trashItemAtURL: &*url,
            resultingItemURL: &mut moved as *mut *mut AnyObject,
            error: &mut failed as *mut *mut AnyObject
        ];
        if !ok || moved.is_null() {
            let mut why = String::from("macOS could not move it to the Trash");
            if !failed.is_null() {
                let said: Option<Retained<AnyObject>> = msg_send![failed, localizedDescription];
                if let Some(said) = said {
                    let utf8: *const c_char = msg_send![&*said, UTF8String];
                    if !utf8.is_null() {
                        why = CStr::from_ptr(utf8).to_string_lossy().into_owned();
                    }
                }
            }
            return Err(why);
        }
        let utf8: *const c_char = msg_send![moved, fileSystemRepresentation];
        Ok(PathBuf::from(std::ffi::OsString::from_vec(CStr::from_ptr(utf8).to_bytes().to_vec())))
    })
}

/// A test never fills the user's Trash.
#[cfg(test)]
fn move_to_trash(path: &Path) -> Result<PathBuf, String> {
    let bin = crate::paths::home_dir().join("test-trash");
    std::fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
    let to = bin.join(path.file_name().unwrap_or_default());
    std::fs::rename(path, &to).map_err(|e| e.to_string())?;
    Ok(to)
}

#[cfg(not(any(target_os = "macos", test)))]
fn move_to_trash(_path: &Path) -> Result<PathBuf, String> {
    Err("moving to the Trash works on macOS only".into())
}

/// Folders a search for a bot's file does not go into: build output,
/// dependencies, and anything hidden.
const SKIP_DIRS: &[&str] = &["node_modules", "target", "dist", "build"];
/// How deep, and how many entries, a search looks at before it gives up.
const FIND_DEPTH: usize = 6;
const FIND_ENTRIES: usize = 20_000;

/// The shallowest file under `base` whose path ends in `rel`, by whole parts.
pub(crate) fn find_under(base: &Path, rel: &Path) -> Option<PathBuf> {
    if rel.is_absolute() || rel.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return None;
    }
    let rel: PathBuf = rel.components().filter(|c| !matches!(c, std::path::Component::CurDir)).collect();
    if rel.as_os_str().is_empty() {
        return None;
    }
    let mut level = vec![base.to_path_buf()];
    let mut seen = 0usize;
    for _ in 0..=FIND_DEPTH {
        let mut next = Vec::new();
        for dir in level {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                seen += 1;
                if seen > FIND_ENTRIES {
                    return None;
                }
                let path = entry.path();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    if !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_ref()) {
                        next.push(path);
                    }
                } else if path.ends_with(&rel) {
                    return Some(path);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        level = next;
    }
    None
}

fn read_text_capped(raw: &str, cap: u64) -> Result<TextFile, String> {
    let path = crate::paths::expand_tilde(raw.trim());
    let shown = path.display().to_string();
    let meta = std::fs::metadata(&path).map_err(|err| format!("not found: {shown}: {err}"))?;
    if meta.is_dir() {
        return Err(format!("folder: {shown}"));
    }
    let size = meta.len();
    let mut bytes = Vec::with_capacity(size.min(cap) as usize);
    File::open(&path)
        .and_then(|f| f.take(cap).read_to_end(&mut bytes))
        .map_err(|err| format!("not found: {shown}: {err}"))?;
    if bytes[..bytes.len().min(SNIFF)].contains(&0) {
        return Err(format!("binary: {shown}"));
    }
    let truncated = size > bytes.len() as u64;
    if truncated {
        // Cut back to the last full line, which also drops a character the
        // cap split in two.
        match bytes.iter().rposition(|b| *b == b'\n') {
            Some(nl) => bytes.truncate(nl + 1),
            None => {
                let ok = match std::str::from_utf8(&bytes) {
                    Ok(_) => bytes.len(),
                    Err(err) => err.valid_up_to(),
                };
                bytes.truncate(ok);
            }
        }
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("binary: {shown}"))?;
    Ok(TextFile {
        path: shown,
        text,
        size,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder no other test has: the clock alone is not enough, since two
    /// tests starting in the same microsecond got one folder and one test
    /// removed the other's files.
    fn dir() -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "crew-files-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d.canon().unwrap()
    }

    #[test]
    fn a_stamp_changes_when_the_file_is_written_and_goes_when_it_is_removed() {
        let _home = crate::paths::testing::temp_home("files");
        let d = dir();
        let f = d.join("a.txt");
        let path = f.display().to_string();
        assert!(!stamp_near(&path, None, None).exists);
        std::fs::write(&f, "one\n").unwrap();
        let first = stamp_near(&path, None, None);
        assert!(first.exists && first.size == 4 && first.mtime_ms > 0);
        std::fs::write(&f, "one\ntwo\n").unwrap();
        assert_ne!(stamp_near(&path, None, None), first);
        // A folder is not a file.
        assert!(!stamp_near(&d.display().to_string(), None, None).exists);
        std::fs::remove_file(&f).unwrap();
        assert!(!stamp_near(&path, None, None).exists);
    }

    #[test]
    fn a_stamp_finds_the_file_under_base_like_a_read_does() {
        let _home = crate::paths::testing::temp_home("files");
        let d = dir();
        std::fs::create_dir_all(d.join("ui")).unwrap();
        std::fs::write(d.join("ui/watch.html"), "x").unwrap();
        let lost = d.join("watch.html").display().to_string();
        assert!(!stamp_near(&lost, None, None).exists);
        let near = stamp_near(&lost, Some(&d.display().to_string()), Some("watch.html"));
        assert!(near.exists && near.size == 1);
    }

    #[test]
    fn a_trailing_line_is_read_only_when_the_rest_is_the_file() {
        let d = dir();
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(d.join("odd:12"), "x").unwrap();
        let main = d.join("src/main.rs");

        assert_eq!(resolve_show("src/main.rs", &d), Ok((main.clone(), None)));
        assert_eq!(resolve_show("src/main.rs:53", &d), Ok((main.clone(), Some(53))));
        assert_eq!(resolve_show("./src/main.rs:53:7", &d), Ok((main.clone(), Some(53))));
        assert_eq!(
            resolve_show(main.to_str().unwrap(), Path::new("/")),
            Ok((main.clone(), None))
        );
        // The file's own name ends in `:12`.
        assert_eq!(resolve_show("odd:12", &d), Ok((d.join("odd:12"), None)));
        assert_eq!(resolve_show("src/main.rs:0", &d).unwrap_err().split(':').next(), Some("not found"));
        assert!(resolve_show("src/nope.rs:3", &d).unwrap_err().starts_with("not found: "));
        assert!(resolve_show("src", &d).unwrap_err().starts_with("folder: "));
        assert!(resolve_show("  ", &d).is_err());
        assert_eq!(row_text(&main, Some(53)), format!("{}:53", main.display()));
        assert_eq!(row_text(&main, None), main.display().to_string());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn reads_text_and_turns_away_a_folder_or_binary() {
        let _home = crate::paths::testing::temp_home("files");
        let d = dir();
        let text = d.join("a.txt");
        std::fs::write(&text, "하나\n둘\n").unwrap();
        let read = read_text(text.to_str().unwrap()).unwrap();
        assert_eq!(read.text, "하나\n둘\n");
        assert_eq!(read.size, "하나\n둘\n".len() as u64);
        assert!(!read.truncated);

        let bin = d.join("a.bin");
        std::fs::write(&bin, [b'a', 0, b'b']).unwrap();
        assert!(read_text(bin.to_str().unwrap()).unwrap_err().starts_with("binary: "));
        let latin = d.join("latin.txt");
        std::fs::write(&latin, [b'c', 0xe9, b'\n']).unwrap();
        assert!(read_text(latin.to_str().unwrap()).unwrap_err().starts_with("binary: "));
        assert!(read_text(d.to_str().unwrap()).unwrap_err().starts_with("folder: "));
        assert!(read_text(d.join("gone").to_str().unwrap())
            .unwrap_err()
            .starts_with("not found: "));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_long_file_is_cut_at_a_full_line() {
        let d = dir();
        let long = d.join("long.txt");
        std::fs::write(&long, "abc\ndef\nghi\n").unwrap();
        let read = read_text_capped(long.to_str().unwrap(), 6).unwrap();
        assert_eq!(read.text, "abc\n");
        assert_eq!(read.size, 12);
        assert!(read.truncated);

        // One long line: the cut lands inside `한` and backs off to `ab`.
        let one = d.join("one.txt");
        std::fs::write(&one, "ab한글").unwrap();
        let read = read_text_capped(one.to_str().unwrap(), 4).unwrap();
        assert_eq!(read.text, "ab");
        assert!(read.truncated);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A path a bot wrote from a folder below its worktree's root is found
    /// from the root; one that is nowhere stays not found.
    #[test]
    fn a_relative_path_is_looked_for_under_the_work_dir() {
        let _home = crate::paths::testing::temp_home("files");
        let root = dir();
        std::fs::create_dir_all(root.join("crates/crew/ui")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/x")).unwrap();
        std::fs::write(root.join("node_modules/x/watch-preview.html"), "dep").unwrap();
        std::fs::write(root.join("crates/crew/ui/watch-preview.html"), "<html>").unwrap();
        let base = root.display().to_string();
        let guessed = root.join("watch-preview.html").display().to_string();
        let file = read_text_near(&guessed, Some(&base), Some("watch-preview.html")).unwrap();
        assert!(Path::new(&file.path).ends_with("crates/crew/ui/watch-preview.html"), "{}", file.path);
        assert_eq!(file.text, "<html>");
        let file = read_text_near(&guessed, Some(&base), Some("ui/watch-preview.html")).unwrap();
        assert_eq!(file.text, "<html>");
        let none = read_text_near(&root.join("gone.rs").display().to_string(), Some(&base), Some("gone.rs"));
        assert!(none.unwrap_err().starts_with("not found"));
        assert!(read_text_near(&guessed, Some(&base), Some("../watch-preview.html")).is_err());
    }

    /// The menu's Trash and Finder take only a file Crew shows; a link goes as
    /// the link; a file written relative is found under its folder.
    #[cfg(unix)]
    #[test]
    fn a_files_menu_takes_only_a_file_that_may_be_shown() {
        use crate::web::FileState;
        crate::paths::testing::with_home("file-menu", || {
            let work = std::env::temp_dir().join(format!("crew-file-menu-{}", std::process::id()));
            let sub = work.join("sub");
            std::fs::create_dir_all(sub.join(".hidden")).unwrap();
            let text = |p: &Path| p.to_string_lossy().into_owned();
            let file = sub.join("note.txt");
            std::fs::write(&file, "a").unwrap();
            std::fs::write(sub.join(".hidden/key"), "k").unwrap();
            let own = crate::paths::home_dir().join("mobile-devices.json");
            std::fs::write(&own, "{}").unwrap();

            let found = resolve(&text(&work.join("note.txt")), Some(&text(&work)), Some("note.txt"));
            assert_eq!((found.path.as_str(), found.state), (text(&file).as_str(), FileState::Exists));
            assert_eq!(resolve(&text(&work.join("gone")), None, None).state, FileState::Missing);
            assert_eq!(resolve(&text(&own), None, None).state, FileState::Blocked);

            for refused in [sub.join(".hidden/key"), own.clone(), sub.clone(), work.join("gone"), PathBuf::from("/etc/hosts"), PathBuf::from("note.txt")] {
                assert!(trash(&text(&refused)).is_err(), "{}", refused.display());
            }
            assert!(own.exists() && sub.join(".hidden/key").exists());

            let link = work.join("link.txt");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            trash(&text(&link)).unwrap();
            assert!(std::fs::symlink_metadata(&link).is_err() && file.exists());

            trash(&text(&file)).unwrap();
            assert!(!file.exists());
            assert!(trash(&text(&file)).is_err(), "a file that is gone");

            // A locked file stays until it is unlocked; a link to it may go.
            let uploads = crate::paths::home_dir().join("uploads");
            std::fs::create_dir_all(&uploads).unwrap();
            let kept = uploads.join("kept.txt");
            std::fs::write(&kept, "k").unwrap();
            crate::file_locks::set(&text(&kept), true).unwrap();
            assert_eq!(trash(&text(&kept)).unwrap_err(), LOCKED);
            assert!(kept.exists());
            std::os::unix::fs::symlink(&kept, &link).unwrap();
            trash(&text(&link)).unwrap();
            crate::file_locks::set(&text(&kept), false).unwrap();
            trash(&text(&kept)).unwrap();
            assert!(!kept.exists());
            std::fs::remove_dir_all(&work).unwrap();
        });
    }

    /// Run by hand: it goes through the real Trash, and takes its file back out.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn the_real_trash_takes_a_file() {
        let file = std::env::temp_dir().join(format!("crew-trash-check-{}.txt", std::process::id()));
        std::fs::write(&file, "crew").unwrap();
        let moved = mac_trash(&file).unwrap();
        assert!(!file.exists() && moved.exists(), "{}", moved.display());
        assert!(moved.to_string_lossy().contains(".Trash"), "{}", moved.display());
        std::fs::remove_file(moved).unwrap();
    }
}
