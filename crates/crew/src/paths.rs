use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Context;

pub fn home_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("CREW_HOME") {
        return PathBuf::from(dir);
    }
    crate::sys::default_home_dir()
}

/// The Crew home, made if missing, and open to its owner only: chats, keys,
/// sessions and logs under it are the user's, whatever mode each file got.
/// Not a umask: that would reach the files bots make in the user's folders.
pub fn ensure_home() -> anyhow::Result<PathBuf> {
    let dir = home_dir();
    fs::create_dir_all(&dir)?;
    crate::sys::fs::close_dir_to_others(&dir);
    Ok(dir)
}

/// `canonicalize` that, on Windows, hands back the path as a user writes it
/// (`C:\Users\me`), not the verbatim form (`\\?\C:\Users\me`). A verbatim
/// path never starts with a root written the usual way, so a check of where a
/// file is would turn every real file away. On other systems it is plain
/// `canonicalize`.
pub trait Canonical {
    fn canon(&self) -> std::io::Result<PathBuf>;
}

impl Canonical for Path {
    fn canon(&self) -> std::io::Result<PathBuf> {
        self.canonicalize().map(strip_verbatim)
    }
}

impl Canonical for PathBuf {
    fn canon(&self) -> std::io::Result<PathBuf> {
        self.as_path().canon()
    }
}

/// `\\?\C:\x` as `C:\x` and `\\?\UNC\srv\share` as `\\srv\share`; any other
/// path as it is.
pub fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        let b = rest.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            return PathBuf::from(rest);
        }
    }
    path
}

pub fn socket_path() -> PathBuf {
    home_dir().join("crew.sock")
}

pub fn agents_path() -> PathBuf {
    home_dir().join("agents.json")
}

pub fn groups_path() -> PathBuf {
    home_dir().join("groups.json")
}

pub fn locale_path() -> PathBuf {
    home_dir().join("locale")
}

/// Language for daemon-side strings (desktop notifications, CLI labels).
/// The desktop app mirrors its UI language here. Korean when unset.
pub fn locale() -> String {
    match fs::read_to_string(locale_path()) {
        Ok(s) if s.trim() == "en" => "en".into(),
        _ => "ko".into(),
    }
}

pub fn write_locale(locale: &str) {
    let value = if locale.trim() == "en" { "en" } else { "ko" };
    let _ = fs::create_dir_all(home_dir());
    let _ = fs::write(locale_path(), value);
}

pub fn notifications_path() -> PathBuf {
    home_dir().join("notifications")
}

/// Desktop notifications. On when unset, so an older install keeps alerting.
pub fn notifications_enabled() -> bool {
    match fs::read_to_string(notifications_path()) {
        Ok(s) if s.trim() == "off" => false,
        _ => true,
    }
}

pub fn write_notifications_enabled(on: bool) {
    let _ = fs::create_dir_all(home_dir());
    let _ = fs::write(notifications_path(), if on { "on" } else { "off" });
}

pub fn lead_only_notify_path() -> PathBuf {
    home_dir().join("notify-lead-only")
}

/// In a sidebar group with a lead, only the lead's finishes notify. Off when
/// unset, so every bot keeps notifying as before.
pub fn lead_only_notify() -> bool {
    match fs::read_to_string(lead_only_notify_path()) {
        Ok(s) => s.trim() == "on",
        Err(_) => false,
    }
}

pub fn write_lead_only_notify(on: bool) {
    let _ = fs::create_dir_all(home_dir());
    let _ = fs::write(lead_only_notify_path(), if on { "on" } else { "off" });
}

pub fn push_skip_watching_path() -> PathBuf {
    home_dir().join("push-skip-watching")
}

/// Web notifications to phones stay quiet while the Mac's Crew window is in
/// front. On when unset, so an older install keeps today's behavior.
pub fn push_skip_watching() -> bool {
    match fs::read_to_string(push_skip_watching_path()) {
        Ok(s) if s.trim() == "off" => false,
        _ => true,
    }
}

pub fn write_push_skip_watching(on: bool) {
    let _ = fs::create_dir_all(home_dir());
    let _ = fs::write(push_skip_watching_path(), if on { "on" } else { "off" });
}

pub fn suggest_path() -> PathBuf {
    home_dir().join("next-suggest")
}

/// Whether a bot ends its replies with a line saying what the user could send
/// next, which the composer offers as a suggestion. On when unset.
pub fn next_suggest() -> bool {
    match fs::read_to_string(suggest_path()) {
        Ok(s) => s.trim() != "off",
        Err(_) => true,
    }
}

pub fn write_next_suggest(on: bool) {
    let _ = fs::create_dir_all(home_dir());
    let _ = fs::write(suggest_path(), if on { "on" } else { "off" });
}

pub fn answer_hold_path() -> PathBuf {
    home_dir().join("answer-hold.json")
}

/// The waits a sent answer can be held for, in seconds.
pub const ANSWER_HOLD_SECS: [u64; 3] = [3, 5, 10];

/// Whether an answer to a question card waits before it goes on, so the user
/// can take it back, and for how long. `secs` is kept while this is off.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AnswerHold {
    pub enabled: bool,
    pub secs: u64,
}

impl Default for AnswerHold {
    fn default() -> Self {
        Self {
            enabled: true,
            secs: 10,
        }
    }
}

impl AnswerHold {
    /// How long an answer waits. Zero sends it at once.
    pub fn wait(self) -> std::time::Duration {
        std::time::Duration::from_secs(if self.enabled { self.secs } else { 0 })
    }
}

/// On for ten seconds when unset. A length Crew does not offer reads as ten.
pub fn answer_hold() -> AnswerHold {
    let mut hold: AnswerHold = fs::read_to_string(answer_hold_path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    if !ANSWER_HOLD_SECS.contains(&hold.secs) {
        hold.secs = AnswerHold::default().secs;
    }
    hold
}

pub fn write_answer_hold(hold: AnswerHold) {
    let _ = fs::create_dir_all(home_dir());
    if let Ok(json) = serde_json::to_string(&hold) {
        let _ = fs::write(answer_hold_path(), json);
    }
}

pub fn worktree_path() -> PathBuf {
    home_dir().join("worktree")
}

/// The old app-wide switch, when `$CREW_HOME/worktree` is still there.
/// `None` on an install that never wrote one.
pub fn legacy_worktree_setting() -> Option<bool> {
    match fs::read_to_string(worktree_path()) {
        Ok(s) => Some(s.trim() == "on"),
        Err(_) => None,
    }
}

/// What a group with no choice was following. Off when the file is missing,
/// so the one-time copy does not turn an older install on.
pub fn worktrees_enabled() -> bool {
    legacy_worktree_setting().unwrap_or(false)
}

pub fn write_worktrees_enabled(on: bool) {
    let _ = fs::create_dir_all(home_dir());
    let _ = fs::write(worktree_path(), if on { "on" } else { "off" });
}

pub fn user_name_path() -> PathBuf {
    home_dir().join("user-name")
}

/// Longest name kept, in characters. A name is a word or two, not a note.
const USER_NAME_MAX: usize = 40;

/// What the user is called, as one trimmed line, or `None` when unset.
pub fn clean_user_name(name: &str) -> Option<String> {
    let line = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let line: String = line
        .chars()
        .filter(|c| !c.is_control())
        .take(USER_NAME_MAX)
        .collect();
    let line = line.trim();
    (!line.is_empty()).then(|| line.to_string())
}

/// The name the user set in Settings › Display. The desktop app mirrors it
/// here so a bot's instructions can call the user by it. `None` when unset.
pub fn user_name() -> Option<String> {
    clean_user_name(&fs::read_to_string(user_name_path()).ok()?)
}

/// An empty name removes the file, so bots go back to "the user".
pub fn write_user_name(name: &str) {
    match clean_user_name(name) {
        Some(name) => {
            let _ = fs::create_dir_all(home_dir());
            let _ = fs::write(user_name_path(), name);
        }
        None => {
            let _ = fs::remove_file(user_name_path());
        }
    }
}

pub fn display_prefs_path() -> PathBuf {
    home_dir().join("display.json")
}

/// How the laptop's window shows chat: its fonts, text size, letter spacing,
/// line height, and font weight. The window mirrors them here so a paired
/// phone can show chat the same way.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DisplayPrefs {
    pub font: String,
    pub code_font: String,
    pub font_size: String,
    /// em. Empty is the face's own spacing.
    pub letter_spacing: String,
    /// A multiplier of the font size. Empty is the chat's own line height.
    pub line_height: String,
    /// 400–600. Empty is 400, Regular.
    pub font_weight: String,
    /// From `user-name`, not this file: the name has its own.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
}

/// Longest font list kept. A font list is a line, not a document.
const DISPLAY_FIELD_MAX: usize = 200;

fn display_field(value: &str) -> String {
    value.chars().filter(|c| !c.is_control()).take(DISPLAY_FIELD_MAX).collect()
}

/// What the window last mirrored, with the name the user goes by. Defaults
/// when the window never wrote it.
pub fn display_prefs() -> DisplayPrefs {
    let mut prefs: DisplayPrefs = fs::read_to_string(display_prefs_path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    prefs.user_name = user_name();
    prefs
}

pub fn write_display_prefs(prefs: &DisplayPrefs) {
    let kept = DisplayPrefs {
        font: display_field(&prefs.font),
        code_font: display_field(&prefs.code_font),
        font_size: display_field(&prefs.font_size),
        letter_spacing: display_field(&prefs.letter_spacing),
        line_height: display_field(&prefs.line_height),
        font_weight: display_field(&prefs.font_weight),
        user_name: None,
    };
    let _ = fs::create_dir_all(home_dir());
    if let Ok(raw) = serde_json::to_string(&kept) {
        let _ = fs::write(display_prefs_path(), raw);
    }
}

pub fn pid_path() -> PathBuf {
    home_dir().join("crew.pid")
}

pub fn ui_pid_path() -> PathBuf {
    home_dir().join("ui.pid")
}

pub fn write_ui_pid() {
    let _ = fs::write(ui_pid_path(), format!("{}\n", std::process::id()));
}

pub fn clear_ui_pid() {
    let _ = fs::remove_file(ui_pid_path());
}

pub fn ui_is_live() -> bool {
    let raw = match fs::read_to_string(ui_pid_path()) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let pid: i32 = match raw.trim().parse() {
        Ok(n) if n > 0 => n,
        _ => return false,
    };
    crate::sys::proc::is_running(pid as u32)
}

fn window_active_path() -> PathBuf {
    home_dir().join("ui-active")
}

/// The desktop window says whether it is the one in front.
pub fn write_window_active(active: bool) {
    let _ = fs::write(window_active_path(), if active { "1\n" } else { "0\n" });
}

/// The Mac's window is open and in front: the user is looking at Crew there,
/// so a phone need not ring too.
pub fn window_active() -> bool {
    ui_is_live() && fs::read_to_string(window_active_path()).is_ok_and(|s| s.trim() == "1")
}

pub fn log_path() -> PathBuf {
    home_dir().join("crew.log")
}

/// The user's home for `~`: `HOME`, else on Windows the profile folder
/// (Windows sets no `HOME`), else `/tmp`.
fn tilde_home() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home);
    }
    if cfg!(windows) {
        if let Some(home) = crate::sys::user_home() {
            return home;
        }
    }
    PathBuf::from("/tmp")
}

pub fn expand_tilde(path: &str) -> PathBuf {
    // `~\x` is how a Windows user writes it.
    let rest = path
        .strip_prefix("~/")
        .or_else(|| cfg!(windows).then(|| path.strip_prefix("~\\")).flatten());
    if let Some(rest) = rest {
        return tilde_home().join(rest);
    }
    if path == "~" {
        return tilde_home();
    }
    PathBuf::from(path)
}

/// What a program is called without where it is: the file name in lower case,
/// and on every system without the extension Windows gives an executable
/// (`claude.exe`, `codex.cmd`), so the same CLI is the same name everywhere.
pub fn program_stem(raw: &str) -> String {
    let name = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(raw)
        .to_ascii_lowercase();
    for ext in WINDOWS_EXECUTABLES {
        if let Some(stem) = name.strip_suffix(ext) {
            if !stem.is_empty() {
                return stem.to_string();
            }
        }
    }
    name
}

/// The extensions Windows runs as a program, in the order a bare name is tried.
const WINDOWS_EXECUTABLES: [&str; 4] = [".exe", ".cmd", ".bat", ".com"];

pub fn resolve_program(name: &str) -> PathBuf {
    let expanded = expand_tilde(name);
    if expanded.is_absolute() || expanded.components().count() > 1 {
        return expanded;
    }
    let extra = extra_bin_dirs();
    let path = std::env::var("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = extra;
    dirs.extend(std::env::split_paths(&path));
    find_program(name, &dirs).unwrap_or_else(|| PathBuf::from(name))
}

/// The first runnable file called `name` in `dirs`.
fn find_program(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in dirs {
        // Windows runs `claude.exe` for `claude`, and an npm CLI is a `.cmd`.
        // These come before the bare name: npm also writes an extensionless
        // `sh` shim (`%APPDATA%\npm\codex`) that Windows cannot run
        // (os error 193).
        if cfg!(windows) && Path::new(name).extension().is_none() {
            for ext in WINDOWS_EXECUTABLES {
                let candidate = dir.join(format!("{name}{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// The program and leading arguments that run `argv0` for a bot.
///
/// On Windows an npm CLI is a `.cmd` shim, and Rust refuses to run a `.cmd`
/// with an argument cmd.exe cannot carry safely (a newline, which a system
/// prompt has). The shim only starts node on a script, so start that instead.
/// A shim that cannot be read stays as it is.
pub fn cli_launch(argv0: &str) -> (PathBuf, Vec<String>) {
    let program = resolve_program(argv0);
    if cfg!(windows) {
        let is_shim = program
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        if is_shim {
            if let Ok(text) = std::fs::read_to_string(&program) {
                let dir = program.parent().unwrap_or(Path::new("."));
                if let Some(target) = npm_shim_target(&text, dir) {
                    return target;
                }
            }
        }
    }
    (program, Vec::new())
}

/// What an npm `.cmd` shim runs, read from its last line: `"%_prog%"
/// "%dp0%\node_modules\pkg\bin\cli.js" %*` starts a script with node (the
/// `node.exe` next to the shim, else `node` on PATH), and a shim whose line
/// holds only an `.exe` starts that. `dir` is the shim's folder (`%dp0%`).
fn npm_shim_target(text: &str, dir: &Path) -> Option<(PathBuf, Vec<String>)> {
    let line = text.lines().rev().find(|l| l.contains("%*"))?;
    let quoted: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
    let target = quoted
        .iter()
        .rev()
        .find_map(|q| q.strip_prefix("%dp0%").or_else(|| q.strip_prefix("%~dp0")))?;
    let target = target.trim_start_matches(['\\', '/']).replace('\\', "/");
    let path = dir.join(&target);
    let ext = Path::new(&target)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "js" | "mjs" | "cjs" => {
            let local_node = dir.join("node.exe");
            let node = if local_node.is_file() {
                local_node
            } else {
                resolve_program("node")
            };
            Some((node, vec![path.to_string_lossy().into_owned()]))
        }
        "exe" => Some((path, Vec::new())),
        _ => None,
    }
}

pub fn extra_bin_dirs() -> Vec<PathBuf> {
    if cfg!(windows) {
        // Where the AI CLIs put themselves: npm's folder, a user install, cargo.
        let home = tilde_home();
        let mut dirs = vec![home.join(".local").join("bin"), home.join(".cargo").join("bin")];
        dirs.extend(std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("npm")));
        dirs.extend(std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join("Programs")));
        return dirs;
    }
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()));
    vec![
        home.join(".grok/bin"),
        home.join(".local/bin"),
        home.join(".cargo/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/bin"),
        PathBuf::from("/usr/bin"),
    ]
}

pub fn crew_bin_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            return Some(parent.to_path_buf());
        }
    }
    let arg0 = std::env::args_os().next()?;
    let p = PathBuf::from(arg0);
    let parent = p.parent()?;
    if parent.as_os_str().is_empty() {
        None
    } else {
        Some(parent.to_path_buf())
    }
}

pub fn enriched_path() -> String {
    let mut dirs = Vec::new();
    if let Some(dir) = crew_bin_dir() {
        dirs.push(dir);
    }
    dirs.extend(extra_bin_dirs());
    if let Ok(path) = std::env::var("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        let key = dir.display().to_string();
        if seen.insert(key) {
            out.push(dir);
        }
    }
    std::env::join_paths(out)
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|_| std::env::var("PATH").unwrap_or_default())
}

pub fn remove_stale_socket() {
    let sock = socket_path();
    if sock.exists() {
        let _ = fs::remove_file(&sock);
    }
}

/// Which file the socket path points at, as the kernel sees it. Two daemons
/// can end up with a socket each — one unlinks the other's and binds its own —
/// and the one that was unlinked has no other way to notice: its listener
/// still works, nothing connects to it, and the path now names somebody else.
pub fn socket_identity() -> Option<(u64, u64)> {
    crate::sys::fs::file_id(&socket_path())
}

pub fn is_socket_live() -> bool {
    let sock = socket_path();
    if !sock.exists() {
        return false;
    }
    crate::sys::ipc::connect(&sock).is_ok()
}

pub fn write_pid(pid: u32) -> anyhow::Result<()> {
    ensure_home()?;
    fs::write(pid_path(), pid.to_string())?;
    Ok(())
}

pub fn read_pid() -> Option<u32> {
    fs::read_to_string(pid_path()).ok()?.trim().parse().ok()
}

pub fn remove_pid() {
    let _ = fs::remove_file(pid_path());
}

/// `pid` is still a process. `0` is not a daemon: `kill(0, 0)` asks about
/// the whole group and would look alive.
pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    crate::sys::proc::exists(pid)
}

pub fn lock_path() -> PathBuf {
    home_dir().join("crew.lock")
}

/// The exclusive lock `daemon::run` holds for its whole life. Dropping the
/// file releases it. A second open of this path in the same process would
/// drop the lock on close, so only another process may ask `daemon_lock_held`.
pub struct DaemonLock {
    _file: File,
}

/// Take the daemon lock without waiting. `None` means another process has it.
pub fn try_daemon_lock() -> anyhow::Result<Option<DaemonLock>> {
    ensure_home()?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .open(lock_path())
        .with_context(|| format!("open {}", lock_path().display()))?;
    // On Windows `daemon_lock_held` asks by taking the lock for an instant,
    // so a refusal can be a probe and not a daemon: look again before
    // calling it a running one. A daemon holds it for good.
    let tries = if cfg!(windows) { 6 } else { 1 };
    for attempt in 1..=tries {
        match crate::sys::lock::try_lock(&file) {
            Ok(true) => return Ok(Some(DaemonLock { _file: file })),
            Ok(false) if attempt < tries => std::thread::sleep(Duration::from_millis(25)),
            Ok(false) => return Ok(None),
            Err(err) => return Err(err).context("lock crew.lock"),
        }
    }
    Ok(None)
}

/// Whether some other process holds `crew.lock`. Does not take the lock.
pub fn daemon_lock_held() -> bool {
    let Ok(file) = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .open(lock_path())
    else {
        return false;
    };
    crate::sys::lock::held_by_other(&file)
}

/// A daemon has the lock, so a start should wait for the socket instead of
/// spawning another one. The lock is taken before the pid is written and let
/// go only when the process ends, so it is the whole answer. The pid file is
/// not: one a daemon left behind (a crash, a power cut, Windows ending it at
/// a log-off) can name another program after a restart, and a start then
/// waited thirty seconds on it and failed.
pub fn daemon_coming_up() -> bool {
    daemon_lock_held()
}

/// The pid of the daemon running now: the pid file, while a daemon holds the
/// lock. One left behind by a daemon that is gone names no daemon, and may
/// name another program.
pub fn daemon_pid() -> Option<u32> {
    read_pid().filter(|pid| *pid != 0 && daemon_lock_held())
}

/// What a wait on a starting daemon found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waited {
    /// The socket accepts connections.
    Live,
    /// Nobody holds the lock or a live pid any more, and no socket came up:
    /// the holder was a daemon on its way out.
    Gone,
    TimedOut,
}

/// Poll until the socket is up, or the daemon that seemed to be starting has
/// gone without opening one, or `timeout` runs out.
pub fn wait_for_socket_or_exit(timeout: Duration) -> Waited {
    let deadline = Instant::now() + timeout;
    loop {
        if is_socket_live() {
            return Waited::Live;
        }
        if !daemon_coming_up() {
            // One more look: it may have bound just as it let go of nothing.
            return if is_socket_live() { Waited::Live } else { Waited::Gone };
        }
        if Instant::now() >= deadline {
            return if is_socket_live() { Waited::Live } else { Waited::TimedOut };
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Poll until the socket accepts a connection, or `timeout` runs out.
pub fn wait_for_socket(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if is_socket_live() {
            return true;
        }
        if Instant::now() >= deadline {
            return is_socket_live();
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub fn daemon_version_path() -> PathBuf {
    home_dir().join("daemon.version")
}

pub fn write_daemon_version(version: &str) -> anyhow::Result<()> {
    ensure_home()?;
    fs::write(daemon_version_path(), format!("{version}\n"))?;
    Ok(())
}

pub fn read_daemon_version() -> Option<String> {
    let raw = fs::read_to_string(daemon_version_path()).ok()?;
    let version = raw.trim();
    if version.is_empty() {
        None
    } else {
        Some(version.to_string())
    }
}

pub fn remove_daemon_version() {
    let _ = fs::remove_file(daemon_version_path());
}

/// True when the live daemon was started by this same package version.
pub fn daemon_version_matches(current: &str) -> bool {
    read_daemon_version().as_deref() == Some(current)
}

pub fn create_cwd(path: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(path)?;
    Ok(())
}

pub fn safe_agent_id(id: &str) -> String {
    let s: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() {
        "agent".into()
    } else {
        s
    }
}

/// Write `bytes` to a new file `<stamp>-<name>` in `dir`, never over another.
/// Pasted pictures are all `image.png` and the stamp counts seconds, so two in
/// one second would share a name: the later one is `<stamp>-2-<name>`.
pub fn write_new_file(
    dir: &Path,
    stamp: &str,
    name: &str,
    bytes: &[u8],
) -> std::io::Result<PathBuf> {
    use std::io::Write;
    for n in 1u32.. {
        let path = if n == 1 {
            dir.join(format!("{stamp}-{name}"))
        } else {
            dir.join(format!("{stamp}-{n}-{name}"))
        };
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                // A half-written file would keep the name taken for nothing.
                if let Err(err) = file.write_all(bytes) {
                    let _ = fs::remove_file(&path);
                    return Err(err);
                }
                return Ok(path);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    unreachable!("ran out of names in {}", dir.display())
}

/// One path segment, so a download name cannot leave `dir`.
pub fn download_file_name(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim();
    let clean: String = base
        .chars()
        .map(|c| if c.is_control() { '_' } else { c })
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        "download".into()
    } else {
        clean
    }
}

fn split_download_name(name: &str) -> (String, Option<String>) {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => {
            (stem.to_string(), Some(ext.to_string()))
        }
        _ => (name.to_string(), None),
    }
}

/// A new file in `dir` under `name`. A taken name gets ` 2` before the
/// extension, so a second save of the same picture does not replace the first.
pub fn create_fresh_file(dir: &Path, name: &str) -> std::io::Result<(PathBuf, File)> {
    let name = download_file_name(name);
    let (stem, ext) = split_download_name(&name);
    for n in 1u32..10_000 {
        let file_name = if n == 1 {
            name.clone()
        } else if let Some(ext) = &ext {
            format!("{stem} {n}.{ext}")
        } else {
            format!("{stem} {n}")
        };
        let path = dir.join(&file_name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::other(format!(
        "ran out of names in {}",
        dir.display()
    )))
}

pub fn utc_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (y, mo, d, h, mi, s) = secs_to_utc(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}-{mi:02}-{s:02}Z")
}

fn secs_to_utc(mut secs: u64) -> (i32, u32, u32, u32, u32, u32) {
    let s = (secs % 60) as u32;
    secs /= 60;
    let mi = (secs % 60) as u32;
    secs /= 60;
    let h = (secs % 24) as u32;
    let mut days = secs / 24;
    let mut y = 1970i32;
    loop {
        let len = if is_leap(y) { 366 } else { 365 };
        if days < len {
            break;
        }
        days -= len;
        y += 1;
    }
    let months = [
        31,
        if is_leap(y) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut mo = 1u32;
    for mlen in months {
        if days < mlen as u64 {
            break;
        }
        days -= mlen as u64;
        mo += 1;
    }
    (y, mo, days as u32 + 1, h, mi, s)
}

fn is_leap(y: i32) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

pub fn archive_agent_dir(agent_id: &str, stamp: &str) -> PathBuf {
    home_dir()
        .join("archive")
        .join(safe_agent_id(agent_id))
        .join(stamp)
}

/// A new folder for `agent_id`'s kept chat, made here and by no one else:
/// one taken already in the same second gets a number after it, so two
/// keepings never write into one folder.
pub fn new_archive_dir(agent_id: &str, stamp: &str) -> std::io::Result<PathBuf> {
    let first = archive_agent_dir(agent_id, stamp);
    if let Some(parent) = first.parent() {
        fs::create_dir_all(parent)?;
    }
    for n in 0..100 {
        let dir = if n == 0 {
            first.clone()
        } else {
            archive_agent_dir(agent_id, &format!("{stamp}-{n}"))
        };
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::other(format!(
        "ran out of names in {}",
        first.display()
    )))
}

pub fn transcripts_dir() -> PathBuf {
    home_dir().join("transcripts")
}

pub fn transcript_path(agent_id: &str) -> PathBuf {
    // A bot on another PC is `<alias>/<account>`. Its file is apart from any
    // local id that flattens to the same name.
    if let Some((alias, account)) = agent_id.split_once('/') {
        return transcripts_dir().join(format!(
            "remote~{}~{}.jsonl",
            safe_agent_id(alias),
            safe_agent_id(account)
        ));
    }
    transcripts_dir().join(format!("{}.jsonl", safe_agent_id(agent_id)))
}

/// Epoch, parked user lines, and bot-to-bot tells that have not been accepted.
/// The inbox itself dies with the process. This file is only those waits.
pub fn waits_path(agent_id: &str) -> PathBuf {
    home_dir()
        .join("waits")
        .join(format!("{}.json", safe_agent_id(agent_id)))
}

pub fn roster_path() -> PathBuf {
    home_dir().join("roster.md")
}

/// Team notes. The live teammate list is not stored here; it is written in
/// when the prompt or `crew share show` is built.
pub fn shared_memory_path() -> PathBuf {
    home_dir().join("shared.md")
}

pub fn memory_dir() -> PathBuf {
    home_dir().join("memory")
}

pub fn memory_path(agent_id: &str) -> PathBuf {
    memory_dir().join(format!("{}.md", safe_agent_id(agent_id)))
}

/// Notes the user keeps for one sidebar group, by group id.
pub fn group_memory_path(group_id: &str) -> PathBuf {
    home_dir()
        .join("group-memory")
        .join(format!("{}.md", safe_agent_id(group_id)))
}

/// A new file at `path`, mode 0600. A symlink already there is not followed
/// and not removed: the open fails and the other end stays as it was.
pub fn write_created(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    crate::sys::fs::owner_only(&mut opts);
    crate::sys::fs::refuse_symlink(&mut opts);
    let mut file = opts.open(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

/// Whole or not at all, for a file another process may read mid-write. One
/// temp name per write, since daemon threads write too. The temp name is not
/// followed if it is a symlink.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}-{n}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    write_created(&tmp, data)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

pub fn cli_sessions_dir() -> PathBuf {
    home_dir().join("cli-sessions")
}

pub fn cli_session_path(agent_id: &str) -> PathBuf {
    cli_sessions_dir().join(safe_agent_id(agent_id))
}

pub fn cli_memory_path(agent_id: &str) -> PathBuf {
    home_dir().join("cli-memory").join(safe_agent_id(agent_id))
}

/// The system prompt a Claude bot's CLI reads at start
/// (`config::prompt_off_command_line`).
pub fn cli_prompt_path(agent_id: &str) -> PathBuf {
    home_dir().join("cli-prompts").join(format!("{}.md", safe_agent_id(agent_id)))
}

/// The turn's own prompt for a CLI that reads it from a file
/// (`config::prompt_off_argv`).
pub fn cli_turn_prompt_path(agent_id: &str) -> PathBuf {
    home_dir().join("cli-prompts").join(format!("{}.turn.md", safe_agent_id(agent_id)))
}

/// `cli_memory_path` for the feedback lessons.
pub fn cli_lessons_path(agent_id: &str) -> PathBuf {
    home_dir().join("cli-lessons").join(safe_agent_id(agent_id))
}

/// The shared memory note this bot's CLI session was last given.
pub fn cli_shared_path(agent_id: &str) -> PathBuf {
    home_dir().join("cli-shared").join(safe_agent_id(agent_id))
}

/// A teammate's tell this bot was on when the session compacted, so the next
/// prompt can repeat it. Absent once a later turn has it and did not compact.
pub fn cli_tell_path(agent_id: &str) -> PathBuf {
    home_dir().join("cli-tell").join(safe_agent_id(agent_id))
}

pub fn cli_recap_path(agent_id: &str) -> PathBuf {
    home_dir().join("cli-recaps").join(safe_agent_id(agent_id))
}

#[cfg(test)]
pub(crate) mod testing {
    use std::fs;
    use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
    use std::path::PathBuf;
    use std::sync::{Mutex, MutexGuard};

    static LOCK: Mutex<()> = Mutex::new(());

    /// `CREW_HOME` is a fresh temp dir while this lives; see `temp_home`.
    pub struct TempHome {
        dir: PathBuf,
        old: Option<String>,
        _lock: MutexGuard<'static, ()>,
    }

    /// Point `CREW_HOME` at a fresh temp dir until the guard is dropped.
    /// Serialised across the suite, since the env var is process-wide: a test
    /// that reads or writes the Crew home without this (or `with_home`) uses
    /// the home of whichever test runs beside it, which goes when that one
    /// ends. Take it on the test's first line, so all the rest drops before it.
    pub fn temp_home(tag: &str) -> TempHome {
        let lock = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Short on purpose: tests bind a socket in here, and macOS caps a
        // unix path at 104 bytes counting the temp dir in front of it.
        let dir = std::env::temp_dir().join(format!(
            "cw-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() % 1_000_000)
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp home");
        let old = std::env::var("CREW_HOME").ok();
        std::env::set_var("CREW_HOME", &dir);
        TempHome { dir, old, _lock: lock }
    }

    impl Drop for TempHome {
        fn drop(&mut self) {
            if std::thread::panicking() {
                // Caught: a panic that left a drop here would end the process.
                let _ = catch_unwind(crate::daemon::clean_after_failed_test);
            }
            // The secrets are this home's.
            crate::secrets::clear_for_test();
            match self.old.take() {
                Some(v) => std::env::set_var("CREW_HOME", v),
                None => std::env::remove_var("CREW_HOME"),
            }
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    /// Run `f` in a `temp_home`.
    pub fn with_home<R>(tag: &str, f: impl FnOnce() -> R) -> R {
        let home = temp_home(tag);
        let result = catch_unwind(AssertUnwindSafe(f));
        if result.is_err() {
            // A test that failed did not get to its clean-up. Its bots live on
            // in this process, and the tests after it would share it with them.
            crate::daemon::clean_after_failed_test();
        }
        drop(home);
        match result {
            Ok(r) => r,
            Err(panic) => resume_unwind(panic),
        }
    }
}

#[cfg(test)]
mod tests {

    const CODEX_SHIM: &str = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n  SET PATHEXT=%PATHEXT:;.JS;=;%\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js\" %*\r\n";

    #[test]
    fn an_npm_shim_is_read_as_node_on_its_script() {
        let dir = Path::new("/npm");
        let (prog, args) = npm_shim_target(CODEX_SHIM, dir).unwrap();
        assert_eq!(program_stem(prog.to_str().unwrap()), "node");
        assert_eq!(args, vec![dir.join("node_modules/@openai/codex/bin/codex.js").to_string_lossy().into_owned()]);
    }

    #[test]
    fn an_npm_shim_with_node_next_to_it_uses_that_node() {
        let dir = std::env::temp_dir().join(format!("crew-shim-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("node.exe"), b"").unwrap();
        let (prog, _) = npm_shim_target(CODEX_SHIM, &dir).unwrap();
        assert_eq!(prog, dir.join("node.exe"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_shim_that_starts_an_exe_runs_the_exe() {
        let text = "@echo off\r\n\"%~dp0\\bin\\tool.exe\" %*\r\n";
        let (prog, args) = npm_shim_target(text, Path::new("/n")).unwrap();
        assert_eq!(prog, Path::new("/n").join("bin/tool.exe"));
        assert!(args.is_empty());
    }

    /// Rust will not run a `.cmd` with a newline in an argument; the shim's
    /// script, started directly, takes it. Needs node, which the runners have.
    #[cfg(windows)]
    #[test]
    fn a_shim_runs_with_a_multi_line_argument() {
        let dir = std::env::temp_dir().join(format!("crew-shim-run-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("node_modules").join("fake")).unwrap();
        std::fs::write(
            dir.join("node_modules").join("fake").join("cli.js"),
            "process.stdout.write(process.argv[2]);",
        )
        .unwrap();
        let shim = dir.join("fakecli.cmd");
        std::fs::write(
            &shim,
            "@ECHO off\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\fake\\cli.js\" %*\r\n",
        )
        .unwrap();
        let (program, lead) = cli_launch(shim.to_str().unwrap());
        let out = std::process::Command::new(&program)
            .args(&lead)
            .arg("line one\nline \"two\"")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "line one\nline \"two\"");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_shim_that_is_not_npms_is_left_alone() {
        assert!(npm_shim_target("@echo off\r\nfoo.exe %*\r\n", Path::new("/n")).is_none());
        assert!(npm_shim_target("@echo off\r\necho hi\r\n", Path::new("/n")).is_none());
        assert!(npm_shim_target("\"%dp0%\\run.py\" %*", Path::new("/n")).is_none());
    }
    use super::*;

    /// npm writes an extensionless `sh` shim next to `codex.cmd`; Windows
    /// cannot run it (os error 193), so the `.cmd` is the program.
    #[cfg(windows)]
    #[test]
    fn a_bare_name_finds_its_windows_extension_before_an_npm_sh_shim() {
        let dir = std::env::temp_dir().join(format!("crew-resolve-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("codex"), "#!/bin/sh\n").unwrap();
        std::fs::write(dir.join("codex.cmd"), "@echo off\r\n").unwrap();
        std::fs::write(dir.join("only"), "#!/bin/sh\n").unwrap();
        let dirs = [dir.clone()];
        assert_eq!(find_program("codex", &dirs), Some(dir.join("codex.cmd")));
        assert_eq!(find_program("only", &dirs), Some(dir.join("only")), "nothing better is the bare file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_program_is_the_same_name_with_or_without_windows_extension() {
        for raw in ["claude", "claude.exe", "Claude.CMD", "/usr/local/bin/claude"] {
            assert_eq!(program_stem(raw), "claude", "{raw}");
        }
        if cfg!(windows) {
            assert_eq!(program_stem(r"C:\Users\me\AppData\Roaming\npm\Claude.CMD"), "claude");
        }
        assert_eq!(program_stem("codex.cmd"), "codex");
        assert_eq!(program_stem(".exe"), ".exe", "a bare extension is the name");
        assert_eq!(program_stem("agy"), "agy");
    }

    #[test]
    fn a_tilde_is_the_home() {
        let home = tilde_home();
        assert_eq!(expand_tilde("~"), home);
        assert_eq!(expand_tilde("~/a/b"), home.join("a/b"));
        assert_eq!(expand_tilde("x/~/y"), PathBuf::from("x/~/y"));
    }

    #[test]
    fn a_verbatim_path_is_written_the_usual_way() {
        assert_eq!(strip_verbatim(PathBuf::from(r"\\?\C:\Users\me")), PathBuf::from(r"C:\Users\me"));
        assert_eq!(strip_verbatim(PathBuf::from(r"\\?\UNC\srv\share\a")), PathBuf::from(r"\\srv\share\a"));
        // A device path is not a drive: it stays.
        assert_eq!(strip_verbatim(PathBuf::from(r"\\?\pipe\x")), PathBuf::from(r"\\?\pipe\x"));
        assert_eq!(strip_verbatim(PathBuf::from("/usr/bin")), PathBuf::from("/usr/bin"));
    }

    /// The Crew home is its owner's alone, even when it was made open.
    #[cfg(unix)]
    #[test]
    fn the_home_is_open_to_its_owner_only() {
        testing::with_home("home-mode", || {
            use std::os::unix::fs::PermissionsExt;
            let dir = home_dir();
            fs::create_dir_all(&dir).unwrap();
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
            ensure_home().unwrap();
            assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        });
    }

    /// Two pastes in one second keep both pictures.
    #[test]
    fn a_new_file_never_writes_over_another() {
        let dir = std::env::temp_dir().join(format!(
            "crew-new-file-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        let stamp = "2026-11-13T02-00-00Z";
        let a = write_new_file(&dir, stamp, "image_png", b"first").unwrap();
        let b = write_new_file(&dir, stamp, "image_png", b"second").unwrap();
        let c = write_new_file(&dir, stamp, "image_png", b"third").unwrap();
        assert_eq!(a, dir.join("2026-11-13T02-00-00Z-image_png"));
        assert_eq!(b, dir.join("2026-11-13T02-00-00Z-2-image_png"));
        assert_eq!(c, dir.join("2026-11-13T02-00-00Z-3-image_png"));
        assert_eq!(fs::read(&a).unwrap(), b"first");
        assert_eq!(fs::read(&b).unwrap(), b"second");
        assert_eq!(fs::read(&c).unwrap(), b"third");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_download_keeps_its_name_and_does_not_replace_one() {
        let dir = std::env::temp_dir().join(format!(
            "crew-download-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(download_file_name("../x/사진.png"), "사진.png");
        assert_eq!(download_file_name(".."), "download");
        let (a, file) = create_fresh_file(&dir, "../x/사진.png").unwrap();
        drop(file);
        assert_eq!(a, dir.join("사진.png"));
        let (b, file) = create_fresh_file(&dir, "사진.png").unwrap();
        drop(file);
        assert_eq!(b, dir.join("사진 2.png"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// A planted symlink is left alone. The bytes go to a new 0600 file.
    #[cfg(unix)]
    #[test]
    fn a_private_write_does_not_follow_a_symlink() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = std::env::temp_dir().join(format!(
            "crew-nofollow-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        let stolen = dir.join("stolen");
        fs::write(&stolen, b"keep").unwrap();
        let link = dir.join("link");
        symlink(&stolen, &link).unwrap();
        assert!(write_created(&link, b"new").is_err());
        assert_eq!(fs::read(&stolen).unwrap(), b"keep");
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        let dest = dir.join("out");
        write_atomic(&dest, b"one").unwrap();
        write_atomic(&dest, b"two").unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"two");
        assert_eq!(fs::metadata(&dest).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = fs::remove_dir_all(&dir);
    }

    /// The whole orphan check rests on this telling one socket from the next
    /// at the same path — a comparison on the path alone would never fire.
    #[cfg(unix)]
    #[test]
    fn a_rebound_socket_is_a_different_socket() {
        testing::with_home("ident", || {
            ensure_home().expect("home");
            assert_eq!(socket_identity(), None, "nothing bound yet");

            let first = std::os::unix::net::UnixListener::bind(socket_path()).expect("bind");
            let before = socket_identity().expect("bound");

            assert_eq!(socket_identity(), Some(before), "same socket, same answer");

            // What the losing daemon in the race has done to us.
            remove_stale_socket();
            assert_eq!(socket_identity(), None, "unlinked");
            let second = std::os::unix::net::UnixListener::bind(socket_path()).expect("rebind");
            assert_ne!(
                socket_identity(),
                Some(before),
                "a new socket at the same path is not ours"
            );

            drop(first);
            drop(second);
        });
    }

    #[test]
    fn locale_defaults_to_korean_and_only_accepts_known_tags() {
        testing::with_home("locale", || {
            assert_eq!(locale(), "ko");
            write_locale("en");
            assert_eq!(locale(), "en");
            write_locale("ko");
            assert_eq!(locale(), "ko");
            write_locale("  en\n");
            assert_eq!(locale(), "en");
            write_locale("klingon");
            assert_eq!(
                locale(),
                "ko",
                "an unknown tag falls back, it does not stick"
            );
            fs::write(locale_path(), "en").unwrap();
            assert_eq!(locale(), "en");
        });
    }

    #[test]
    fn user_name_is_one_trimmed_line_and_empty_removes_it() {
        testing::with_home("username", || {
            assert_eq!(user_name(), None);
            write_user_name("  민수 \n");
            assert_eq!(user_name().as_deref(), Some("민수"));
            write_user_name("Kim\nLee\t Park");
            assert_eq!(user_name().as_deref(), Some("Kim Lee Park"));
            write_user_name(&"가".repeat(100));
            assert_eq!(user_name().map(|n| n.chars().count()), Some(USER_NAME_MAX));
            write_user_name("   ");
            assert_eq!(user_name(), None);
            assert!(!user_name_path().exists(), "an empty name leaves no file");
        });
    }

    #[test]
    fn display_prefs_round_trip_with_the_name_from_its_own_file() {
        testing::with_home("display", || {
            assert_eq!(display_prefs(), DisplayPrefs::default());
            write_user_name("민수");
            write_display_prefs(&DisplayPrefs {
                font: "Pretendard".into(),
                code_font: "D2Coding,\nJetBrains Mono".into(),
                font_size: "17".into(),
                letter_spacing: "0.04".into(),
                line_height: "1.8".into(),
                font_weight: "500".into(),
                user_name: Some("not kept here".into()),
            });
            let prefs = display_prefs();
            assert_eq!(prefs.font, "Pretendard");
            assert_eq!(prefs.code_font, "D2Coding,JetBrains Mono");
            assert_eq!(prefs.font_size, "17");
            assert_eq!(prefs.letter_spacing, "0.04");
            assert_eq!(prefs.line_height, "1.8");
            assert_eq!(prefs.font_weight, "500");
            assert_eq!(prefs.user_name.as_deref(), Some("민수"));
            let raw = fs::read_to_string(display_prefs_path()).unwrap();
            assert!(!raw.contains("userName"), "{raw}");
            // A file from before letter spacing, line height, and weight still loads.
            fs::write(display_prefs_path(), r#"{"font":"A","fontSize":"large"}"#).unwrap();
            let old = display_prefs();
            assert_eq!(old.font, "A");
            assert_eq!(old.font_size, "large");
            assert_eq!(old.letter_spacing, "");
            assert_eq!(old.line_height, "");
            assert_eq!(old.font_weight, "");
            fs::write(display_prefs_path(), "not json").unwrap();
            assert_eq!(display_prefs().font, "");
        });
    }

    #[test]
    fn next_suggest_is_on_until_turned_off() {
        testing::with_home("next-suggest", || {
            assert!(next_suggest());
            write_next_suggest(false);
            assert!(!next_suggest());
            write_next_suggest(true);
            assert!(next_suggest());
        });
    }

    #[test]
    fn the_answer_hold_is_ten_seconds_until_the_user_changes_it() {
        testing::with_home("answer-hold", || {
            let secs = |s| std::time::Duration::from_secs(s);
            assert_eq!(answer_hold().wait(), secs(10));
            write_answer_hold(AnswerHold { enabled: true, secs: 3 });
            assert_eq!(answer_hold().wait(), secs(3));
            // Off sends at once and keeps the length for next time.
            write_answer_hold(AnswerHold { enabled: false, secs: 5 });
            assert_eq!(answer_hold().wait(), secs(0));
            assert_eq!(answer_hold().secs, 5);
            fs::write(answer_hold_path(), r#"{"enabled":true,"secs":600}"#).unwrap();
            assert_eq!(answer_hold().wait(), secs(10));
            fs::write(answer_hold_path(), "broken").unwrap();
            assert_eq!(answer_hold(), AnswerHold::default());
        });
    }

    #[test]
    fn push_skip_watching_defaults_on_and_only_off_disables_it() {
        testing::with_home("push-skip-watching", || {
            assert!(push_skip_watching());
            write_push_skip_watching(false);
            assert!(!push_skip_watching());
            write_push_skip_watching(true);
            assert!(push_skip_watching());
            fs::write(push_skip_watching_path(), "off\n").unwrap();
            assert!(!push_skip_watching());
            fs::write(push_skip_watching_path(), "yes").unwrap();
            assert!(push_skip_watching());
        });
    }

    #[test]
    fn lead_only_notify_defaults_off_and_only_on_enables_it() {
        testing::with_home("leadnote", || {
            assert!(!lead_only_notify());
            write_lead_only_notify(true);
            assert!(lead_only_notify());
            write_lead_only_notify(false);
            assert!(!lead_only_notify());
            fs::write(lead_only_notify_path(), "on\n").unwrap();
            assert!(lead_only_notify());
            fs::write(lead_only_notify_path(), "yes").unwrap();
            assert!(!lead_only_notify());
        });
    }

    #[test]
    fn notifications_default_on_and_only_off_disables_them() {
        testing::with_home("notify", || {
            assert!(notifications_enabled());
            write_notifications_enabled(false);
            assert!(!notifications_enabled());
            write_notifications_enabled(true);
            assert!(notifications_enabled());
            fs::write(notifications_path(), "off\n").unwrap();
            assert!(!notifications_enabled());
            fs::write(notifications_path(), "nope").unwrap();
            assert!(notifications_enabled());
        });
    }

    #[test]
    fn worktrees_default_off_and_only_on_enables_them() {
        testing::with_home("worktree", || {
            assert_eq!(legacy_worktree_setting(), None);
            assert!(!worktrees_enabled());
            write_worktrees_enabled(true);
            assert_eq!(legacy_worktree_setting(), Some(true));
            assert!(worktrees_enabled());
            write_worktrees_enabled(false);
            assert_eq!(legacy_worktree_setting(), Some(false));
            assert!(!worktrees_enabled());
            fs::write(worktree_path(), "on\n").unwrap();
            assert!(worktrees_enabled());
            fs::write(worktree_path(), "yes").unwrap();
            assert!(!worktrees_enabled());
        });
    }

    #[test]
    fn daemon_version_roundtrip_and_match() {
        testing::with_home("daemon-version", || {
            assert!(
                !daemon_version_matches("0.1.0"),
                "a missing file is treated as a stale daemon"
            );
            write_daemon_version("0.1.0").unwrap();
            assert!(daemon_version_matches("0.1.0"));
            assert!(!daemon_version_matches("0.2.0"));
            remove_daemon_version();
            assert!(!daemon_version_matches("0.1.0"));
        });
    }

    #[test]
    fn a_dead_pid_is_not_a_daemon_coming_up() {
        testing::with_home("pid-alive", || {
            assert!(pid_alive(std::process::id()));
            assert!(!pid_alive(0));
            let mut child = std::process::Command::new("sleep")
                .arg("30")
                .spawn()
                .expect("sleep");
            let pid = child.id();
            assert!(pid_alive(pid));
            child.kill().expect("kill");
            child.wait().expect("wait");
            assert!(!pid_alive(pid));
            write_pid(pid).unwrap();
            assert!(!daemon_coming_up());
        });
    }

    /// A pid file left by a daemon that is gone can name a program that runs
    /// now (its pid used again after a restart). With nobody holding the lock
    /// it names no daemon: a start does not wait on it, and `crew stop` does
    /// not end it.
    #[test]
    fn a_left_pid_naming_another_program_is_no_daemon() {
        testing::with_home("pid-reused", || {
            write_pid(std::process::id()).unwrap();
            assert!(pid_alive(std::process::id()));
            assert!(!daemon_coming_up(), "a live program under a left pid file");
            assert_eq!(daemon_pid(), None);
        });
    }

    /// The lock is per process. Opening `crew.lock` again in the holder and
    /// closing that fd releases every lock this process has, so the probe is
    /// a child. The holder must not call `daemon_lock_held` while it holds it.
    #[test]
    fn a_second_process_cannot_take_the_daemon_lock() {
        match std::env::var("CREW_LOCK_PROBE").ok().as_deref() {
            Some("held") => {
                let held = daemon_lock_held();
                let got = try_daemon_lock().ok().flatten();
                assert!(
                    held && got.is_none(),
                    "want held, held={held} got={}",
                    got.is_some()
                );
                println!("held");
                return;
            }
            Some("free") => {
                let held = daemon_lock_held();
                let got = try_daemon_lock().ok().flatten();
                assert!(
                    !held && got.is_some(),
                    "want free, held={held} got={}",
                    got.is_some()
                );
                println!("free");
                return;
            }
            _ => {}
        }
        testing::with_home("daemon-lock", || {
            let lock = try_daemon_lock().expect("lock").expect("first lock");
            let home = home_dir();
            let out = lock_probe(&home, "held");
            assert!(
                out.status.success(),
                "held probe {}: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                String::from_utf8_lossy(&out.stdout).contains("held"),
                "{}",
                String::from_utf8_lossy(&out.stdout)
            );
            drop(lock);
            let out = lock_probe(&home, "free");
            assert!(
                out.status.success(),
                "free probe {}: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                String::from_utf8_lossy(&out.stdout).contains("free"),
                "{}",
                String::from_utf8_lossy(&out.stdout)
            );
        });
    }

    fn lock_probe(home: &std::path::Path, mode: &str) -> std::process::Output {
        std::process::Command::new(std::env::current_exe().expect("exe"))
            .arg("--exact")
            .arg("paths::tests::a_second_process_cannot_take_the_daemon_lock")
            .arg("--nocapture")
            .env("CREW_LOCK_PROBE", mode)
            .env("CREW_HOME", home)
            .output()
            .expect("child")
    }

    #[cfg(unix)]
    #[test]
    fn wait_for_socket_sees_a_listener() {
        testing::with_home("sock-wait", || {
            assert!(!wait_for_socket(Duration::from_millis(80)));
            let listener = std::os::unix::net::UnixListener::bind(socket_path()).expect("bind");
            assert!(wait_for_socket(Duration::from_secs(2)));
            drop(listener);
        });
    }
}
