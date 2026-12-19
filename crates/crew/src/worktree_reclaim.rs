//! Disk an idle bot's worktree can give back.
//!
//! `worktree::sweep_build_caches` already takes Cargo's `target/`. This adds
//! two later steps, on the same timer:
//!
//! - After a day unused, the folders an install or build makes again
//!   (`node_modules`, `dist`, ...) are deleted, when git ignores them.
//! - After a week unused, or once its bot is deleted, the whole worktree is
//!   removed, only when nothing in it would be lost. Its branches stay, and the
//!   bot's next turn makes the worktree again at the same path.
//!
//! Anything that cannot be judged is kept.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use crate::paths;
use crate::worktree::{self, RemovedCache};

/// Unused this long, the rebuildable folders go.
const IDLE_FOLDERS: Duration = Duration::from_secs(24 * 60 * 60);

/// Unused this long, the whole worktree may go.
const IDLE_WORKTREE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Folders an install or a build makes again. `target` has its own sweep.
const FOLDERS: [&str; 5] = ["node_modules", "dist", ".next", "out", ".venv"];

/// Ignored entries that do not keep a worktree, besides `FOLDERS`. Any other
/// ignored file (`.env`, local config, data) may be the only copy.
const ALSO_DISPOSABLE: [&str; 7] = [
    "target",
    ".build",
    "__pycache__",
    ".pytest_cache",
    ".turbo",
    "coverage",
    ".DS_Store",
];

/// Why each worktree was last kept, so crew.log says it once and not every run.
static KEPT: Mutex<Option<HashMap<PathBuf, String>>> = Mutex::new(None);

fn used_stamp(key: &str, bot: &str) -> PathBuf {
    paths::home_dir().join("worktree-used").join(key).join(bot)
}

/// Where a removed worktree was, so it comes back there.
fn head_record(key: &str, bot: &str) -> PathBuf {
    paths::home_dir()
        .join("worktree-used")
        .join(key)
        .join(format!("{bot}.head"))
}

/// The branch (`refs/heads/..`) or commit the worktree at `dir` was on when it
/// was removed. Asked once.
pub fn take_head(dir: &Path) -> Option<String> {
    let bot = dir.file_name()?.to_str()?;
    let key = dir.parent()?.file_name()?.to_str()?;
    let path = head_record(key, bot);
    let head = fs::read_to_string(&path).ok()?;
    let _ = fs::remove_file(path);
    Some(head.trim().to_string())
}

/// git's folder for the linked worktree at `root`.
fn admin_dir(root: &Path) -> Option<PathBuf> {
    let link = fs::read_to_string(root.join(".git")).ok()?;
    Some(PathBuf::from(link.strip_prefix("gitdir:")?.trim()))
}

/// A turn is using `root`, a worktree under `$CREW_HOME/worktrees`.
pub fn mark_used(root: &Path) {
    let (Some(bot), Some(key)) = (root.file_name(), root.parent().and_then(Path::file_name)) else {
        return;
    };
    let (Some(key), Some(bot)) = (key.to_str(), bot.to_str()) else {
        return;
    };
    let path = used_stamp(key, bot);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(file) = fs::OpenOptions::new().create(true).write(true).truncate(false).open(&path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

/// The later of the last turn and the last git write. A worktree from before
/// the stamp existed only has the second. `None` when neither can be read.
fn last_used(root: &Path, key: &str, bot: &str) -> Option<SystemTime> {
    let admin = admin_dir(root)?;
    [
        used_stamp(key, bot),
        admin.join("HEAD"),
        admin.join("index"),
        admin.join("logs").join("HEAD"),
    ]
    .iter()
    .filter_map(|path| fs::metadata(path).and_then(|meta| meta.modified()).ok())
    .max()
}

/// What is running on this machine, for "is something using this folder".
struct Running {
    /// Working directories and loaded program files.
    paths: Vec<PathBuf>,
    commands: Vec<String>,
}

impl Running {
    /// `None` when either list cannot be read.
    fn now() -> Option<Self> {
        let uid = crate::sys::proc::user_id()?;
        let lsof = if Path::new("/usr/sbin/lsof").exists() {
            "/usr/sbin/lsof"
        } else {
            "lsof"
        };
        // lsof exits 1 when it could not look into some process, and still
        // lists the rest, so the output decides.
        let open = Command::new(lsof)
            .args(["-w", "-a", "-u", &uid, "-d", "cwd,txt", "-Fn"])
            .output()
            .ok()?;
        let ps = Command::new("ps")
            .args(["-axww", "-o", "command="])
            .output()
            .ok()?;
        if open.stdout.is_empty() || !ps.status.success() {
            return None;
        }
        Some(Self {
            paths: String::from_utf8_lossy(&open.stdout)
                .lines()
                .filter_map(|line| line.strip_prefix('n'))
                .map(PathBuf::from)
                .collect(),
            commands: String::from_utf8_lossy(&ps.stdout)
                .lines()
                .map(str::to_string)
                .collect(),
        })
    }

    fn inside(&self, dir: &Path) -> bool {
        let real = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        let below = [
            format!("{}/", dir.display()),
            format!("{}/", real.display()),
        ];
        self.paths
            .iter()
            .any(|path| path.starts_with(dir) || path.starts_with(&real))
            || self
                .commands
                .iter()
                .any(|line| below.iter().any(|prefix| line.contains(prefix)))
    }
}

/// `busy` is the bots in a turn or waiting on background work; `known` is
/// every bot there is, or `None` when that list could not be read. `exists`
/// says whether a bot (its folder name) is one there is now: `known` was read
/// before this sweep, and a bot made since must not lose its worktree.
pub fn sweep(
    busy: &HashSet<String>,
    known: Option<&HashSet<String>>,
    exists: &dyn Fn(&str) -> bool,
) -> Vec<RemovedCache> {
    let mut running = None;
    sweep_at(busy, known, exists, SystemTime::now(), &mut |dir| match running
        .get_or_insert_with(Running::now)
    {
        Some(running) => running.inside(dir),
        None => true,
    })
}

fn sweep_at(
    busy: &HashSet<String>,
    known: Option<&HashSet<String>>,
    exists: &dyn Fn(&str) -> bool,
    now: SystemTime,
    in_use: &mut dyn FnMut(&Path) -> bool,
) -> Vec<RemovedCache> {
    let dirs = |ids: &HashSet<String>| -> HashSet<String> {
        ids.iter().map(|id| paths::safe_agent_id(id)).collect()
    };
    let busy = dirs(busy);
    let known = known.map(dirs);
    let mut removed = Vec::new();
    let Ok(repos) = fs::read_dir(paths::home_dir().join("worktrees")) else {
        return removed;
    };
    for repo in repos.flatten() {
        let Some(key) = repo.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Ok(bots) = fs::read_dir(repo.path()) else {
            continue;
        };
        for entry in bots.flatten() {
            let root = entry.path();
            let Some(bot) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            // A linked worktree has a `.git` file. Nothing else is touched.
            if busy.contains(&bot) || bot.starts_with('.') || !root.join(".git").is_file() {
                continue;
            }
            let deleted = known.as_ref().is_some_and(|known| !known.contains(&bot));
            reclaim(&root, &key, &bot, deleted, exists, now, in_use, &mut removed);
        }
    }
    removed
}

fn reclaim(
    root: &Path,
    key: &str,
    bot: &str,
    deleted: bool,
    exists: &dyn Fn(&str) -> bool,
    now: SystemTime,
    in_use: &mut dyn FnMut(&Path) -> bool,
    removed: &mut Vec<RemovedCache>,
) {
    let idle = || {
        last_used(root, key, bot)
            .and_then(|used| now.duration_since(used).ok())
            .unwrap_or_default()
    };
    if !deleted && idle() < IDLE_FOLDERS {
        return;
    }
    let mut moved = Vec::new();
    // Outside the worktree, so a leftover does not read as a change in it.
    let Some(aside_in) = root.parent() else {
        return;
    };
    // Also takes the list of what is running, which can be slow, before the lock.
    let root_in_use = in_use(root);
    {
        // A turn takes this lock to open its worktree, and marks it used.
        let _guard = worktree::prepare_lock();
        // Read again now that no turn opens its worktree: the list the sweep
        // began with is old, and a bot made since is not deleted.
        let deleted = deleted && !exists(bot);
        let idle = idle();
        if !deleted && idle < IDLE_FOLDERS {
            return;
        }
        for dir in rebuildable(root) {
            if !in_use(&dir) {
                if let Some(aside) = worktree::move_aside(&dir, aside_in) {
                    moved.push((dir, aside));
                }
            }
        }
        if deleted || idle >= IDLE_WORKTREE {
            let taken = if root_in_use {
                Err("a process is running in it".to_string())
            } else {
                removable(root).and_then(|()| take_worktree(root, key, bot, aside_in))
            };
            match taken {
                Ok(aside) => {
                    eprintln!("[crew] removed idle worktree {}", root.display());
                    let _ = fs::remove_file(used_stamp(key, bot));
                    moved.push((root.to_path_buf(), aside));
                }
                Err(why) => note_kept(root, why),
            }
        }
    }
    // Deleting is the slow part, so a turn does not wait for it.
    for (dir, aside) in moved {
        let bytes = worktree::dir_size(&aside);
        match fs::remove_dir_all(&aside) {
            Ok(()) => removed.push(RemovedCache { path: dir, bytes }),
            Err(err) => eprintln!("[crew] idle folder {}: {err}", aside.display()),
        }
    }
}

fn note_kept(root: &Path, why: String) {
    let mut kept = KEPT.lock().unwrap_or_else(|err| err.into_inner());
    let kept = kept.get_or_insert_with(HashMap::new);
    if kept.get(root) != Some(&why) {
        eprintln!("[crew] kept idle worktree {}: {why}", root.display());
        kept.insert(root.to_path_buf(), why);
    }
}

/// Git in `dir`, without refreshing the index: that write would count as use.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|err| err.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Whether a git repository sits in `dir` or below. Its edits and commits are
/// its own, so nothing around it can say they are saved.
fn holds_repository(dir: &Path) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            return true;
        };
        for entry in entries.flatten() {
            if entry.file_name() == ".git" {
                return true;
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                stack.push(entry.path());
            }
        }
    }
    false
}

/// The `FOLDERS` in `root` that git ignores and tracks nothing inside.
fn rebuildable(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            // `file_type` does not follow a link, so a linked folder is left.
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name == ".git" || name == "target" || entry.path().join(".git").exists() {
                continue;
            }
            if FOLDERS.contains(&name) {
                found.push(entry.path());
            } else if !name.starts_with('.') {
                // A hidden folder is some tool's own cache, and part of one
                // is not safe to take.
                stack.push(entry.path());
            }
        }
    }
    found.retain(|dir| {
        let Some(path) = dir.strip_prefix(root).ok().and_then(Path::to_str) else {
            return false;
        };
        git(root, &["check-ignore", "-q", path]).is_ok()
            && git(root, &["ls-files", "--", path]).is_ok_and(|tracked| tracked.is_empty())
            && !holds_repository(dir)
    });
    found
}

fn disposable(path: &str) -> bool {
    let path = path.trim_end_matches('/');
    let name = path.rsplit('/').next().unwrap_or(path);
    FOLDERS.contains(&name)
        || ALSO_DISPOSABLE.contains(&name)
        || name.ends_with(".tsbuildinfo")
        || name.ends_with(".pyc")
        // Tauri writes these again on every build.
        || path.contains("permissions/autogenerated/")
}

/// The branch the repository's work ends up on.
fn default_branch(root: &Path) -> Option<String> {
    if let Ok(head) = git(root, &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"]) {
        return Some(head.trim().to_string());
    }
    [
        "refs/remotes/origin/main",
        "refs/remotes/origin/master",
        "refs/heads/main",
        "refs/heads/master",
    ]
    .into_iter()
    .find(|name| git(root, &["rev-parse", "-q", "--verify", name]).is_ok())
    .map(str::to_string)
}

/// Whether the default branch already has everything `HEAD` does. A squash
/// merge leaves `HEAD` outside its history, so a merge that would change
/// nothing counts too.
fn landed(root: &Path) -> bool {
    let Some(base) = default_branch(root) else {
        return false;
    };
    if git(root, &["merge-base", "--is-ancestor", "HEAD", &base]).is_ok() {
        return true;
    }
    let merged = git(root, &["merge-tree", "--write-tree", &base, "HEAD"]);
    let tree = git(root, &["rev-parse", &format!("{base}^{{tree}}")]);
    match (merged, tree) {
        (Ok(merged), Ok(tree)) => merged.lines().next() == Some(tree.trim()),
        _ => false,
    }
}

/// `Err` says why the worktree stays.
fn removable(root: &Path) -> Result<(), String> {
    // `matching` lists an ignored file by name even when its folder holds
    // nothing else, so `out/.env` does not pass as `out/`.
    let status = git(
        root,
        &[
            "status",
            "--porcelain",
            "-z",
            "--ignored=matching",
            "--untracked-files=normal",
        ],
    )?;
    for entry in status.split('\0').filter(|entry| !entry.is_empty()) {
        let Some(path) = entry.strip_prefix("!! ") else {
            return Err("it has uncommitted or untracked files".into());
        };
        if !disposable(path) {
            return Err(format!("it has an ignored file to keep: {path}"));
        }
    }
    // Edits git was told to overlook do not show in the status.
    let hidden = git(root, &["ls-files", "-v"])?;
    if hidden
        .lines()
        .any(|line| line.starts_with(|c: char| c.is_ascii_lowercase() || c == 'S'))
    {
        return Err("it has files git was told not to check".into());
    }
    if admin_dir(root).is_none_or(|admin| admin.join("locked").exists()) {
        return Err("it is locked".into());
    }
    if !landed(root) {
        return Err("its commits are not all on the default branch".into());
    }
    let entries = fs::read_dir(root).map_err(|err| err.to_string())?;
    for entry in entries.flatten() {
        let dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if dir && entry.file_name() != ".git" && holds_repository(&entry.path()) {
            return Err("it holds another git repository".into());
        }
    }
    Ok(())
}

/// Take the worktree off git's list and move it into `aside_in`. One rename,
/// unlike `git worktree remove`, which can stop halfway and leave a folder that
/// is neither a worktree nor empty.
fn take_worktree(root: &Path, key: &str, bot: &str, aside_in: &Path) -> Result<PathBuf, String> {
    let admin = admin_dir(root)
        .filter(|admin| admin.parent().is_some_and(|dir| dir.ends_with("worktrees")))
        .ok_or("git's folder for it is not where expected")?;
    let head = git(root, &["symbolic-ref", "-q", "HEAD"])
        .or_else(|_| git(root, &["rev-parse", "HEAD"]))?;
    let record = head_record(key, bot);
    if let Some(parent) = record.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    fs::write(&record, head).map_err(|err| err.to_string())?;
    let aside = worktree::move_aside(root, aside_in).ok_or("it could not be moved")?;
    if let Err(err) = fs::remove_dir_all(&admin) {
        eprintln!("[crew] worktree entry {}: {err}", admin.display());
    }
    Ok(aside)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60;

    fn run(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "user.name=Crew",
                "-c",
                "user.email=crew@example.com",
            ])
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn write(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn repo() -> PathBuf {
        let root = paths::home_dir().join("repo");
        fs::create_dir_all(&root).unwrap();
        run(&root, &["init", "-q", "-b", "main"]);
        write(
            root.join(".gitignore"),
            "node_modules/\ndist/\n.env\ntarget/\n.build/\n",
        );
        write(root.join("app/out/kept.txt"), "tracked\n");
        run(&root, &["add", "-A"]);
        run(&root, &["commit", "-q", "-m", "init"]);
        root
    }

    fn tree(repo: &Path, bot: &str) -> PathBuf {
        let dir = paths::home_dir().join("worktrees").join("repo-1").join(bot);
        let path = dir.to_str().unwrap();
        run(repo, &["worktree", "add", "-q", "-b", bot, path]);
        write(dir.join("node_modules/pkg/index.js"), "x");
        write(dir.join("app/dist/bundle.js"), "x");
        write(dir.join(".build/out/state"), "x");
        dir
    }

    fn ids(names: &[&str]) -> HashSet<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn after(secs: u64, busy: &[&str], known: &[&str]) -> Vec<RemovedCache> {
        sweep_at(
            &ids(busy),
            Some(&ids(known)),
            &|_| false,
            SystemTime::now() + Duration::from_secs(secs),
            &mut |_| false,
        )
    }

    #[test]
    fn a_day_unused_gives_back_only_the_ignored_folders() {
        paths::testing::with_home("reclaim-folders", || {
            let repo = repo();
            let idle = tree(&repo, "idle");
            let busy = tree(&repo, "busy");
            let known = ["idle", "busy"];

            assert!(after(DAY - 60, &["busy"], &known).is_empty());
            assert!(idle.join("node_modules").exists());

            let removed = after(DAY + 60, &["busy"], &known);
            assert_eq!(removed.len(), 2);
            assert!(!idle.join("node_modules").exists());
            assert!(!idle.join("app/dist").exists());
            assert!(idle.join("app/out/kept.txt").exists(), "tracked");
            assert!(idle.join(".build/out/state").exists(), "inside a cache");
            assert!(busy.join("node_modules").exists());
        });
    }

    #[test]
    fn a_folder_something_runs_from_stays() {
        paths::testing::with_home("reclaim-running", || {
            let repo = repo();
            let dir = tree(&repo, "bot");
            let modules = dir.join("node_modules");
            let removed = sweep_at(
                &ids(&[]),
                None,
                &|_| false,
                SystemTime::now() + Duration::from_secs(8 * DAY),
                &mut |path| path == modules || path == dir,
            );
            assert_eq!(removed.len(), 1);
            assert!(modules.exists());
            assert!(dir.join(".git").exists());
        });
    }

    #[test]
    fn a_week_unused_removes_a_worktree_with_nothing_to_lose() {
        paths::testing::with_home("reclaim-tree", || {
            let repo = repo();
            let clean = tree(&repo, "clean");
            let squashed = tree(&repo, "squashed");
            let changed = tree(&repo, "changed");
            let secret = tree(&repo, "secret");
            let ahead = tree(&repo, "ahead");
            let hidden = tree(&repo, "hidden");

            write(squashed.join("feature.txt"), "done\n");
            run(&squashed, &["add", "-A"]);
            run(&squashed, &["commit", "-q", "-m", "feature"]);
            run(&repo, &["merge", "-q", "--squash", "squashed"]);
            run(&repo, &["commit", "-q", "-m", "feature (#1)"]);

            write(changed.join("note.txt"), "draft\n");
            write(secret.join(".env"), "KEY=1\n");
            write(ahead.join("wip.txt"), "wip\n");
            run(&ahead, &["add", "-A"]);
            run(&ahead, &["commit", "-q", "-m", "wip"]);
            run(
                &hidden,
                &["update-index", "--skip-worktree", "app/out/kept.txt"],
            );
            write(hidden.join("app/out/kept.txt"), "local\n");

            let known = ["clean", "squashed", "changed", "secret", "ahead", "hidden"];
            after(6 * DAY, &[], &known);
            assert!(clean.exists(), "not a week yet");

            after(8 * DAY, &[], &known);
            assert!(!clean.exists());
            assert!(!squashed.exists());
            assert!(changed.join("note.txt").exists());
            assert!(secret.join(".env").exists());
            assert!(ahead.join("wip.txt").exists());
            assert!(hidden.join("app/out/kept.txt").exists());
            run(&repo, &["rev-parse", "--verify", "-q", "refs/heads/clean"]);
        });
    }

    #[cfg_attr(windows, ignore = "windows port: mtime helper opens append-only")]
    #[test]
    fn a_deleted_bot_does_not_wait_and_a_turn_counts_as_use() {
        paths::testing::with_home("reclaim-deleted", || {
            let repo = repo();
            let gone = tree(&repo, "gone");
            let live = tree(&repo, "live");
            after(0, &[], &["live"]);
            assert!(!gone.exists());
            assert!(live.join("node_modules").exists());

            // Old git writes, then a turn.
            let admin = fs::read_to_string(live.join(".git")).unwrap();
            let admin = PathBuf::from(admin.strip_prefix("gitdir:").unwrap().trim());
            let old = SystemTime::now() - Duration::from_secs(30 * DAY);
            for name in ["HEAD", "index", "logs/HEAD"] {
                fs::File::open(admin.join(name))
                    .unwrap()
                    .set_modified(old)
                    .unwrap();
            }
            mark_used(&live);
            after(60, &[], &["live"]);
            assert!(live.join("node_modules").exists());
        });
    }

    #[cfg_attr(windows, ignore = "windows port: mtime helper opens append-only")]
    #[test]
    fn a_bot_made_after_the_list_was_read_keeps_its_worktree() {
        paths::testing::with_home("reclaim-new-bot", || {
            let repo = repo();
            let fresh = tree(&repo, "fresh");
            let gone = tree(&repo, "gone");
            // The list the sweep began with has neither; one has been made since.
            sweep_at(
                &ids(&[]),
                Some(&ids(&["other"])),
                &|bot| bot == "fresh",
                SystemTime::now(),
                &mut |_| false,
            );
            assert!(fresh.join(".git").exists(), "its worktree was taken");
            assert!(!gone.exists());
        });
    }

    #[test]
    fn a_secret_or_another_repository_inside_is_kept() {
        paths::testing::with_home("reclaim-nested", || {
            let repo = repo();
            write(
                repo.join(".gitignore"),
                "node_modules/\ndist/\n.env\n.venv/\n",
            );
            run(&repo, &["commit", "-q", "-am", "ignore"]);
            let secret = tree(&repo, "secret");
            let nested = tree(&repo, "nested");
            let venv = tree(&repo, "venv");
            write(secret.join("out/.env"), "KEY=1\n");
            let lib = nested.join("lib");
            fs::create_dir_all(&lib).unwrap();
            run(&lib, &["init", "-q"]);
            write(lib.join("dist/x.js"), "edited");
            let src = venv.join(".venv/src/pkg");
            fs::create_dir_all(&src).unwrap();
            run(&src, &["init", "-q"]);

            after(8 * DAY, &[], &["secret", "nested", "venv"]);
            assert!(secret.join("out/.env").exists());
            assert!(lib.join("dist/x.js").exists());
            assert!(src.join(".git").exists());
        });
    }

    #[test]
    fn a_removed_worktree_comes_back_where_it_was() {
        paths::testing::with_home("reclaim-back", || {
            let repo = repo();
            let first = worktree::place_for("bot", &repo).cwd;
            run(&first, &["switch", "-q", "-c", "feature"]);
            after(8 * DAY, &[], &["bot"]);
            assert!(!first.exists());

            let again = worktree::place_for("bot", &repo).cwd;
            assert_eq!(again, first);
            let branch = git(&again, &["branch", "--show-current"]).unwrap();
            assert_eq!(branch.trim(), "feature");
        });
    }

    #[test]
    fn something_running_is_seen_by_folder_and_command_line() {
        let running = Running {
            paths: vec![PathBuf::from("/w/bot/app")],
            commands: vec!["node /w/other/node_modules/.bin/vite".into()],
        };
        assert!(running.inside(Path::new("/w/bot")));
        assert!(running.inside(Path::new("/w/other/node_modules")));
        assert!(!running.inside(Path::new("/w/bo")));
        assert!(!running.inside(Path::new("/w/other/dist")));
    }
}
