//! Files under `uploads` the user locked: neither Settings › Storage nor the
//! file menu's Trash removes them. Kept in `locked-files.json` in the Crew home, as paths under
//! `uploads`, so the window and a paired phone see the same locks.

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use crate::paths;

/// One writer at a time in this process; the file is whole or not at all for
/// the other (`write_atomic`).
static LOCK: Mutex<()> = Mutex::new(());

fn file(home: &Path) -> PathBuf {
    home.join("locked-files.json")
}

/// The locked names. A list that cannot be read is an error, not no locks: a
/// clean-up must not go on and delete what was locked.
pub fn names(home: &Path) -> Result<BTreeSet<String>, String> {
    let why = |e: String| format!("read the locked files: {e}");
    match fs::read(file(home)) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(|e| why(e.to_string())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(BTreeSet::new()),
        Err(e) => Err(why(e.to_string())),
    }
}

/// `path` as a name under `uploads`; `None` for a file anywhere else.
fn name_of(home: &Path, path: &str) -> Option<String> {
    let written = paths::expand_tilde(path.trim());
    let uploads = home.join("uploads");
    let under = |file: &Path, dir: &Path| {
        let rest = file.strip_prefix(dir).ok()?;
        let plain = rest.components().all(|c| matches!(c, Component::Normal(_)));
        // Named with `/` on every system, as `storage` reads them.
        (plain && !rest.as_os_str().is_empty())
            .then(|| rest.to_str().map(|name| name.replace('\\', "/")))
            .flatten()
    };
    // As written first, so a file already gone can still be unlocked.
    under(&written, &uploads).or_else(|| {
        under(&written.canonicalize().ok()?, &uploads.canonicalize().ok()?)
    })
}

/// Whether `entry`, a file named from its real folder, is locked. A link is
/// the link: one that points at a locked file is not.
pub fn holds(home: &Path, entry: &Path) -> Result<bool, String> {
    let Ok(uploads) = home.join("uploads").canonicalize() else {
        return Ok(false);
    };
    match entry.strip_prefix(&uploads).ok().and_then(Path::to_str) {
        Some(name) => Ok(names(home)?.contains(&name.replace('\\', "/"))),
        None => Ok(false),
    }
}

fn full(home: &Path, names: &BTreeSet<String>) -> Vec<String> {
    let uploads = home.join("uploads");
    names
        .iter()
        .map(|name| {
            name.split('/')
                .fold(uploads.clone(), |path, part| path.join(part))
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

/// The locked files, as full paths.
pub fn list() -> Result<Vec<String>, String> {
    let home = paths::home_dir();
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    Ok(full(&home, &names(&home)?))
}

/// Lock or unlock one of Crew's own files. Returns the locked files after.
pub fn set(path: &str, locked: bool) -> Result<Vec<String>, String> {
    set_at(&paths::home_dir(), path, locked)
}

fn set_at(home: &Path, path: &str, locked: bool) -> Result<Vec<String>, String> {
    let name = name_of(home, path).ok_or("only a file Crew keeps can be locked")?;
    if locked && !home.join("uploads").join(&name).is_file() {
        return Err("that file is not there".into());
    }
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = names(home)?;
    let changed = if locked {
        all.insert(name)
    } else {
        all.remove(&name)
    };
    if changed {
        let raw = serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?;
        paths::write_atomic(&file(home), &raw)
            .map_err(|e| format!("write the locked files: {e}"))?;
    }
    Ok(full(home, &all))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_crews_own_files_lock_and_a_broken_list_is_an_error() {
        let home = std::env::temp_dir().join(format!("cw-locks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join("uploads/asks")).unwrap();
        let kept = home.join("uploads").join("asks").join("1.png");
        let outside = home.join("notes.md");
        fs::write(&kept, "x").unwrap();
        fs::write(&outside, "x").unwrap();
        let text = |p: &Path| p.to_string_lossy().into_owned();

        assert_eq!(set_at(&home, &text(&kept), true).unwrap(), [text(&kept)]);
        assert_eq!(names(&home).unwrap(), BTreeSet::from(["asks/1.png".to_string()]));
        for refused in [
            text(&outside),
            text(&home.join("uploads/../notes.md")),
            text(&home.join("uploads")),
            text(&home.join("uploads/gone.png")),
        ] {
            assert!(set_at(&home, &refused, true).is_err(), "{refused}");
        }
        fs::remove_file(&kept).unwrap();
        assert!(set_at(&home, &text(&kept), false).unwrap().is_empty());

        fs::write(file(&home), "not json").unwrap();
        assert!(names(&home).is_err());
        let _ = fs::remove_dir_all(&home);
    }
}
