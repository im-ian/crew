//! Who is on the other end of the daemon's pipe, on Windows.
//!
//! A request says which bot it is from, but a bot runs the same `crew` as the
//! window and can write any name: the daemon looks at the process instead.
//! macOS has the process the system holds responsible; Windows has not, so
//! the same four answers come from other facts, in this order:
//!
//! - A bot: a process in the bot's Job Object (`sys::job`), or under a
//!   process the daemon started for a bot by its parent chain.
//! - Escaped: a process the daemon itself started (what a bot leaves in a
//!   repository for the daemon to run, say a git hook), or one whose parents
//!   cannot be followed back to the user's shell (`explorer.exe`) because one
//!   is gone or its pid was used again. It may only read.
//! - The window: Crew's own program with no arguments.
//! - A terminal: anything else that reaches the shell, like `crew` typed in a
//!   console.
//!
//! What this does not stop, and cannot on Windows without running the bots
//! under another token (a restricted token or another account, a change to how
//! they are started): a bot is the same user, at the same level, as the window
//! and the user's shell. It can start a process with `explorer.exe` or the
//! window as its parent (`PROC_THREAD_ATTRIBUTE_PARENT_PROCESS`), which is then
//! in no job and looks like theirs, or ask `explorer.exe` to start one. This
//! tells apart a bot that acts through what it was given, and one that
//! stumbles out of its job; it does not hold against a bot that sets out to be
//! the user. (macOS has the same kind of limit with `open`, narrower because
//! the system names the responsible process.)

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// The same four answers as on macOS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    App,
    Bot(String),
    Escaped,
    Terminal,
}

/// A process the daemon started for a bot, by pid, with its start time so a
/// pid used again by another process is not taken for it.
fn bots() -> &'static Mutex<HashMap<u32, (u64, String)>> {
    static BOTS: OnceLock<Mutex<HashMap<u32, (u64, String)>>> = OnceLock::new();
    BOTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Remember that `pid` was started for bot `id`: in its job, and in the list
/// the parent chain is read against. Entries of processes gone are dropped as
/// new ones come.
pub fn note_bot(pid: u32, id: &str) {
    let Some(start) = start_time(pid) else { return };
    if !crate::sys::job::assign(pid, id) {
        eprintln!("[crew] caller: {id}'s process {pid} could not be put in its job; it is told apart by its parent chain only");
    }
    let mut map = bots().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|p, (s, _)| start_time(*p) == Some(*s));
    map.insert(pid, (start, id.to_string()));
}

fn bot_of(pid: u32, start: u64) -> Option<String> {
    let map = bots().lock().unwrap_or_else(|e| e.into_inner());
    map.get(&pid).filter(|(s, _)| *s == start).map(|(_, id)| id.clone())
}

/// A process handle that closes itself.
struct Process(HANDLE);

impl Process {
    fn open(pid: u32) -> Option<Process> {
        // SAFETY: the handle is owned by the value from here.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        (!h.is_null()).then_some(Process(h))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: opened in `open`, closed once.
        unsafe { CloseHandle(self.0) };
    }
}

fn start_time(pid: u32) -> Option<u64> {
    crate::sys::job::start_time(pid)
}

fn exe_path(pid: u32) -> Option<PathBuf> {
    let process = Process::open(pid)?;
    let mut buf = vec![0u16; 4096];
    let mut len = buf.len() as u32;
    // SAFETY: `len` is the room in `buf`, and is set to what was written.
    let ok = unsafe { QueryFullProcessImageNameW(process.0, 0, buf.as_mut_ptr(), &mut len) };
    (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
}

/// The arguments of a process after its program, as the system split them.
fn args(pid: u32) -> Option<Vec<String>> {
    use windows_sys::Wdk::System::Threading::NtQueryInformationProcess;
    use windows_sys::Win32::Foundation::{LocalFree, UNICODE_STRING};
    use windows_sys::Win32::UI::Shell::CommandLineToArgvW;
    /// `ProcessCommandLineInformation`.
    const COMMAND_LINE: i32 = 60;
    let process = Process::open(pid)?;
    // The text follows the `UNICODE_STRING` that points at it. Eight-byte
    // units, so the struct laid over the start is aligned.
    let mut buf = vec![0u64; 4096];
    let mut got = 0u32;
    // SAFETY: `buf` is the size given; the call writes at most that.
    let status = unsafe {
        NtQueryInformationProcess(process.0, COMMAND_LINE, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut got)
    };
    if status != 0 {
        return None;
    }
    // SAFETY: the call filled `buf` with a `UNICODE_STRING` and its text.
    let text = unsafe {
        let s = &*(buf.as_ptr().cast::<UNICODE_STRING>());
        if s.Buffer.is_null() {
            return None;
        }
        let mut v = std::slice::from_raw_parts(s.Buffer, (s.Length / 2) as usize).to_vec();
        v.push(0);
        v
    };
    let mut argc = 0;
    // SAFETY: `text` is NUL-ended; the array is freed below.
    let argv = unsafe { CommandLineToArgvW(text.as_ptr(), &mut argc) };
    if argv.is_null() {
        return None;
    }
    let all: Vec<String> = (0..argc as usize)
        .map(|i| unsafe {
            let p = *argv.add(i);
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
        })
        .collect();
    // SAFETY: allocated by the call above.
    unsafe { LocalFree(argv.cast()) };
    Some(all.into_iter().skip(1).collect())
}

/// Every process now, as pid to its parent's pid.
fn parents() -> HashMap<u32, u32> {
    let mut map = HashMap::new();
    // SAFETY: the snapshot is closed below, and `entry` is the size it needs.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return map;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut entry) != 0;
        while more {
            map.insert(entry.th32ProcessID, entry.th32ParentProcessID);
            more = Process32NextW(snap, &mut entry) != 0;
        }
        CloseHandle(snap);
    }
    map
}

/// Why `walk` stopped. The chain it returns is the same one `chain` always
/// returned: a link that does not hold is not added.
enum Stop {
    /// `start_time` of the caller itself failed, so nothing was followed.
    StartUnreadable { pid: u32 },
    /// The process is not in the snapshot, so its parent pid is unknown.
    /// A snapshot that failed is empty and looks the same from the chain alone.
    ParentMissing { after: u32, snapshot_empty: bool },
    ParentStartUnreadable { after: u32, parent: u32 },
    ParentZeroOrSelf { after: u32, parent: u32 },
    ParentStartedLater { after: u32, parent: u32, child: u64, parent_start: u64 },
    LongerThan64 { after: u32 },
}

impl Stop {
    fn text(&self) -> String {
        match self {
            Stop::StartUnreadable { pid } => format!("start unreadable for {pid}"),
            Stop::ParentMissing { after, snapshot_empty: true } => {
                format!("parent not in the snapshot (after {after}, snapshot empty)")
            }
            Stop::ParentMissing { after, snapshot_empty: false } => {
                format!("parent not in the snapshot (after {after})")
            }
            Stop::ParentStartUnreadable { after, parent } => {
                format!("parent start unreadable (after {after}, parent {parent})")
            }
            Stop::ParentZeroOrSelf { after, parent } => {
                format!("parent is 0 or itself (after {after}, parent {parent})")
            }
            Stop::ParentStartedLater { after, parent, child, parent_start } => {
                let exe = exe_path(*parent).map(|p| p.display().to_string()).unwrap_or_else(|| "?".into());
                format!(
                    "parent started later (after {after}, parent {parent}:{exe}, child start {child}, parent start {parent_start})"
                )
            }
            Stop::LongerThan64 { after } => format!("longer than 64 (after {after})"),
        }
    }
}

struct Walk {
    chain: Vec<(u32, u64)>,
    stop: Stop,
}

/// `pid` and the processes above it, and where that walk stopped.
///
/// Each process is shown to be the parent that really started the one below
/// it: it exists, and did not begin after it. Windows keeps the parent's pid
/// after the parent is gone, and the pid can be given to another program, so
/// a link that does not hold ends the chain.
fn walk(pid: u32) -> Walk {
    let parents = parents();
    let snapshot_empty = parents.is_empty();
    let Some(mut start) = start_time(pid) else {
        return Walk { chain: Vec::new(), stop: Stop::StartUnreadable { pid } };
    };
    let mut chain = Vec::new();
    let mut at = pid;
    for _ in 0..64 {
        chain.push((at, start));
        let Some(&up) = parents.get(&at) else {
            return Walk { chain, stop: Stop::ParentMissing { after: at, snapshot_empty } };
        };
        let Some(up_start) = start_time(up) else {
            return Walk { chain, stop: Stop::ParentStartUnreadable { after: at, parent: up } };
        };
        // A process started in the same clock tick as its parent has the
        // same time (the tick is a few milliseconds); only a later parent is
        // a pid used again.
        if up == 0 || up == at {
            return Walk { chain, stop: Stop::ParentZeroOrSelf { after: at, parent: up } };
        }
        if up_start > start {
            return Walk {
                chain,
                stop: Stop::ParentStartedLater { after: at, parent: up, child: start, parent_start: up_start },
            };
        }
        at = up;
        start = up_start;
    }
    let after = chain.last().map(|(pid, _)| *pid).unwrap_or(pid);
    Walk { chain, stop: Stop::LongerThan64 { after } }
}

/// `pid` and the processes above it, each shown to be the parent that really
/// started the one below it.
pub(crate) fn chain(pid: u32) -> Vec<(u32, u64)> {
    walk(pid).chain
}

/// Where a refused `crew stop` lost the way back to the user's shell, for the
/// daemon log. It does not decide who may stop; `identify` already did.
pub fn stop_chain_note(pid: Option<i32>) -> String {
    let Some(pid) = pid.and_then(|p| u32::try_from(p).ok()).filter(|p| *p != 0) else {
        return "no peer pid (the pipe named none, or the process began after the connection)".into();
    };
    let walk = walk(pid);
    let shown: Vec<String> = walk
        .chain
        .iter()
        .take(12)
        .map(|(at, _)| {
            let exe = exe_path(*at).map(|p| p.display().to_string()).unwrap_or_else(|| "?".into());
            format!("{at}:{exe}")
        })
        .collect();
    let extra = walk.chain.len().saturating_sub(12);
    let chain = if shown.is_empty() {
        "(empty)".to_string()
    } else if extra > 0 {
        format!("{}, +{extra}", shown.join(", "))
    } else {
        shown.join(", ")
    };
    let me = std::process::id();
    let daemon_in_chain = walk.chain.iter().skip(1).any(|(at, _)| *at == me);
    let shell = walk.chain.iter().skip(1).any(|(at, _)| is_shell(*at));
    let job = crate::sys::job::bot_of(pid).unwrap_or_else(|| "none".into());
    let noted = walk
        .chain
        .iter()
        .find_map(|(at, start)| bot_of(*at, *start))
        .unwrap_or_else(|| "none".into());
    format!(
        "chain: {chain}; stop: {}; daemon in chain: {}; shell: {}; trusted shell: {}; job: {job}; noted bot: {noted}",
        walk.stop.text(),
        yes_no(daemon_in_chain),
        yes_no(shell),
        trusted_shell_note(),
    )
}

fn yes_no(yes: bool) -> &'static str {
    if yes { "yes" } else { "no" }
}

/// What `is_shell` would treat as the user's shell on this machine, said so a
/// later log can tell a missing path from a path that did not match.
fn trusted_shell_note() -> String {
    let on_a_runner = std::env::var_os("GITHUB_ACTIONS").is_some_and(|v| v == "true");
    if !on_a_runner {
        return "off (not a runner)".into();
    }
    match std::env::var_os("CREW_TRUSTED_SHELL") {
        None => "unset".into(),
        Some(value) => {
            let path = PathBuf::from(&value);
            if path.is_absolute() {
                path.display().to_string()
            } else {
                format!("not absolute ({})", path.display())
            }
        }
    }
}

/// The shell of the user's own session: Windows' `explorer.exe`, by its path
/// (a copy under another folder is not it).
fn is_shell(pid: u32) -> bool {
    let Some(path) = exe_path(pid) else { return false };
    let same = |shell: &std::path::Path| path.to_string_lossy().eq_ignore_ascii_case(&shell.to_string_lossy());
    if windows_dir().map(|d| d.join("explorer.exe")).is_some_and(|s| same(&s)) {
        return true;
    }
    // A machine with no desktop (a CI runner) has no `explorer.exe`: the
    // program that started the daemon says which shell is the user's. The
    // daemon reads this from its own environment, and only on a CI runner
    // (`GITHUB_ACTIONS`): a user's machine has `explorer.exe`, and nothing a
    // bot can set in the environment turns this on there.
    trusted_shell().as_deref().is_some_and(same)
}

/// `CREW_TRUSTED_SHELL`: the full path of a program to treat like
/// `explorer.exe`, read once when the daemon starts, and only on a GitHub
/// Actions runner. Whoever can set the daemon's environment (any process of
/// this user can write the user's environment for the next login) can make a
/// program count as the user's terminal with it, so a real machine does not
/// honour it at all.
fn trusted_shell() -> &'static Option<PathBuf> {
    static SHELL: OnceLock<Option<PathBuf>> = OnceLock::new();
    SHELL.get_or_init(|| {
        let on_a_runner = std::env::var_os("GITHUB_ACTIONS").is_some_and(|v| v == "true");
        on_a_runner
            .then(|| std::env::var_os("CREW_TRUSTED_SHELL").map(PathBuf::from).filter(|p| p.is_absolute()))
            .flatten()
    })
}

/// The system's own Windows folder, not what the environment of this process
/// says.
fn windows_dir() -> Option<PathBuf> {
    use windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW;
    let mut buf = vec![0u16; 260];
    // SAFETY: the length is the room in `buf`; the call returns what it wrote.
    let n = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (n > 0 && n < buf.len()).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..n])))
}

/// The window's program: Crew's own, started with no arguments.
fn is_window_program(pid: u32) -> bool {
    let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    let it = exe_path(pid).and_then(|p| p.canonicalize().ok());
    me.is_some() && me == it && args(pid).is_some_and(|a| a.is_empty())
}

/// Who `pid` is, as the daemon sees it.
pub fn identify(pid: Option<i32>) -> Caller {
    let Some(pid) = pid.and_then(|p| u32::try_from(p).ok()).filter(|p| *p != 0) else {
        return Caller::Escaped;
    };
    // The daemon itself: the phone's requests, already checked by web.rs.
    if pid == std::process::id() {
        return Caller::App;
    }
    // In a bot's job: whatever it started, however it was left.
    if let Some(id) = crate::sys::job::bot_of(pid) {
        return Caller::Bot(id);
    }
    let chain = chain(pid);
    // Under a bot's process.
    for (at, start) in &chain {
        if let Some(id) = bot_of(*at, *start) {
            return Caller::Bot(id);
        }
    }
    // A process the daemon started: a bot's doing, left for it to run. Read
    // only, like a process that has left its bot on macOS.
    let me = std::process::id();
    if chain.iter().skip(1).any(|(at, _)| *at == me) {
        return Caller::Escaped;
    }
    // The window is the window wherever it was started from: it restarts
    // itself and is started by the updater, so its parent may be gone.
    if is_window_program(pid) {
        return Caller::App;
    }
    // Anything else is the user's own only if it came from their shell.
    if chain.iter().skip(1).any(|(at, _)| is_shell(*at)) {
        Caller::Terminal
    } else {
        Caller::Escaped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    const WAIT: &str = "ping -n 30 127.0.0.1 >nul";

    fn cmd(script: &str) -> Child {
        Command::new("cmd")
            .args(["/c", script])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }

    fn is_ping(pid: u32) -> bool {
        exe_path(pid).is_some_and(|e| e.to_string_lossy().to_lowercase().ends_with("ping.exe"))
    }

    /// A `ping` whose parent is `root`, once there is one (a console host can
    /// be a child of `cmd` too).
    fn child_of(root: &Child) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some((child, _)) = parents().into_iter().find(|(p, up)| *up == root.id() && is_ping(*p)) {
                return child;
            }
            assert!(Instant::now() < deadline, "a process under cmd");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn end(mut root: Child) {
        let _ = root.kill();
        let _ = root.wait();
    }

    #[test]
    fn a_bots_process_and_what_it_starts_are_that_bot() {
        // A first ping, then a second one that starts after the bot is noted.
        let root = cmd(&format!("ping -n 3 127.0.0.1 >nul & {WAIT}"));
        let first = child_of(&root);
        note_bot(root.id(), "bot-job");
        assert_eq!(identify(Some(root.id() as i32)), Caller::Bot("bot-job".into()));
        // Already running when the job was made: found by its parent.
        assert_eq!(identify(Some(first as i32)), Caller::Bot("bot-job".into()));
        // Started later: in the job itself, with no parent needed.
        let deadline = Instant::now() + Duration::from_secs(15);
        let second = loop {
            let found = parents().into_iter().find(|(p, up)| *up == root.id() && *p != first && is_ping(*p));
            if let Some((p, _)) = found {
                break p;
            }
            assert!(Instant::now() < deadline, "the second ping");
            std::thread::sleep(Duration::from_millis(100));
        };
        assert_eq!(crate::sys::job::bot_of(second), Some("bot-job".into()));
        assert_eq!(identify(Some(second as i32)), Caller::Bot("bot-job".into()));
        end(root);
    }

    #[test]
    fn this_process_is_the_daemon_and_a_stranger_is_no_bot() {
        assert_eq!(identify(Some(std::process::id() as i32)), Caller::App);
        let root = cmd(WAIT);
        let child = child_of(&root);
        for pid in [root.id(), child] {
            assert!(!matches!(identify(Some(pid as i32)), Caller::Bot(_)));
        }
        end(root);
    }

    /// What the daemon starts (here, this test process stands for the daemon)
    /// may read and no more, whatever it says it is.
    #[test]
    fn a_process_the_daemon_started_may_only_read() {
        let root = cmd(WAIT);
        let child = child_of(&root);
        assert_eq!(identify(Some(root.id() as i32)), Caller::Escaped);
        assert_eq!(identify(Some(child as i32)), Caller::Escaped);
        end(root);
    }

    #[test]
    fn no_pid_is_nobody() {
        assert_eq!(identify(None), Caller::Escaped);
        assert_eq!(identify(Some(0)), Caller::Escaped);
        assert_eq!(identify(Some(-5)), Caller::Escaped);
        let note = stop_chain_note(None);
        assert!(note.contains("no peer pid"), "{note}");
    }

    #[test]
    fn a_pid_used_again_is_not_the_bot() {
        let root = cmd(WAIT);
        note_bot(root.id(), "bot-reuse");
        let start = start_time(root.id()).unwrap();
        assert_eq!(bot_of(root.id(), start), Some("bot-reuse".into()));
        // The same pid with another start is another process.
        assert_eq!(bot_of(root.id(), start + 1), None);
        end(root);
    }

    #[test]
    fn a_process_args_are_read() {
        let root = cmd(WAIT);
        assert_eq!(args(root.id()), Some(vec!["/c".to_string(), WAIT.to_string()]));
        end(root);
    }

    #[test]
    fn a_chain_goes_up_through_parents_that_began_earlier() {
        let root = cmd(WAIT);
        let child = child_of(&root);
        let up = chain(child);
        assert_eq!(up[0].0, child);
        assert!(up.len() >= 2, "the chain goes up from the ping");
        assert_eq!(up[1].0, root.id());
        assert!(up.windows(2).all(|w| w[1].1 <= w[0].1), "no parent started after its child");
        let note = stop_chain_note(Some(child as i32));
        assert!(note.contains(&child.to_string()), "{note}");
        assert!(note.contains(&root.id().to_string()), "{note}");
        assert!(
            note.contains("parent not in the snapshot")
                || note.contains("parent start unreadable")
                || note.contains("parent started later")
                || note.contains("parent is 0 or itself")
                || note.contains("longer than 64")
                || note.contains("start unreadable"),
            "{note}"
        );
        end(root);
    }

    #[test]
    fn the_shell_is_known_by_its_path() {
        let me = std::process::id();
        assert!(!is_shell(me));
        // explorer.exe itself runs on a desktop session; a runner may have none.
        let explorer = parents().keys().copied().find(|p| exe_path(*p).is_some_and(|e| e.ends_with("explorer.exe")));
        if let Some(p) = explorer {
            assert!(is_shell(p));
        }
    }
}
