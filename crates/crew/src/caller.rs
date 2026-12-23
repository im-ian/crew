//! Who is on the other end of the daemon's socket. A request says which bot
//! it is from, but a bot runs the same `crew` as the window and can write any
//! name: the daemon looks at the process instead.
//!
//! - The window: Crew's own program with no arguments, which macOS says is
//!   responsible for itself (a program a bot starts has Crew as its
//!   responsible process, whatever it forks or however it is re-parented).
//! - A bot: a process under one the daemon started for a bot, or in its
//!   process group. Its requests are its own, whatever they say.
//! - Escaped: Crew is its responsible process, but it is under no bot (a bot's
//!   process left to launchd). Nothing it says can be trusted, so it may only
//!   read.
//! - A terminal: anything else of the user's, like `crew` typed in Terminal.
//!   It speaks for the user, but Settings are the window's alone.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    App,
    Bot(String),
    Escaped,
    Terminal,
}

/// A process the daemon started for a bot, by pid, with its start time so a
/// pid used again by another process is not taken for it.
fn bots() -> &'static Mutex<HashMap<i32, (u64, String)>> {
    static BOTS: OnceLock<Mutex<HashMap<i32, (u64, String)>>> = OnceLock::new();
    BOTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Remember that `pid` was started for bot `id`. Entries of processes gone
/// are dropped as new ones come.
pub fn note_bot(pid: u32, id: &str) {
    let pid = pid as i32;
    let Some(info) = info(pid) else { return };
    let mut map = bots().lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|p, (start, _)| info_of_matches(*p, *start));
    map.insert(pid, (info.start, id.to_string()));
}

fn info_of_matches(pid: i32, start: u64) -> bool {
    info(pid).is_some_and(|i| i.start == start)
}

fn bot_of(pid: i32, start: u64) -> Option<String> {
    let map = bots().lock().unwrap_or_else(|e| e.into_inner());
    map.get(&pid).filter(|(s, _)| *s == start).map(|(_, id)| id.clone())
}

#[derive(Debug, Clone, Copy)]
struct Info {
    ppid: i32,
    pgid: i32,
    /// Microseconds since the epoch.
    start: u64,
}

fn info(pid: i32) -> Option<Info> {
    if pid <= 0 {
        return None;
    }
    let mut bsd: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let got = unsafe {
        libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, &mut bsd as *mut _ as *mut libc::c_void, size)
    };
    (got == size).then(|| Info {
        ppid: bsd.pbi_ppid as i32,
        pgid: bsd.pbi_pgid as i32,
        start: bsd.pbi_start_tvsec * 1_000_000 + bsd.pbi_start_tvusec,
    })
}

fn exe_path(pid: i32) -> Option<std::path::PathBuf> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr() as *mut libc::c_void, buf.len() as u32) };
    (n > 0).then(|| {
        buf.truncate(n as usize);
        std::path::PathBuf::from(String::from_utf8_lossy(&buf).into_owned())
    })
}

/// A process's arguments after its program.
fn args(pid: i32) -> Option<Vec<String>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    let ok = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) };
    if ok != 0 || size < 4 {
        return None;
    }
    let mut buf = vec![0u8; size];
    let ok = unsafe {
        libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr() as *mut libc::c_void, &mut size, std::ptr::null_mut(), 0)
    };
    if ok != 0 || size < 4 {
        return None;
    }
    buf.truncate(size);
    let argc = i32::from_ne_bytes(buf[..4].try_into().ok()?) as usize;
    // argc, the program's path, padding, then argv[0..argc], then the environment.
    let mut parts = buf[4..].split(|b| *b == 0).filter(|s| !s.is_empty());
    parts.next()?;
    let argv: Vec<String> = parts.take(argc).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
    Some(argv.into_iter().skip(1).collect())
}

/// The process macOS holds responsible for `pid`: the app that started it,
/// through every fork. A private function of the system, looked up once; when
/// it is not there the daemon says so and goes by the process tree alone.
pub(crate) fn responsible(pid: i32) -> Option<i32> {
    type Responsible = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;
    static FUNC: OnceLock<Option<Responsible>> = OnceLock::new();
    let func = FUNC.get_or_init(|| {
        let name = c"responsibility_get_pid_responsible_for_pid";
        let ptr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
        if ptr.is_null() {
            eprintln!("[crew] caller: macOS gives no responsible process here; bots are told apart by the process tree only");
            None
        } else {
            Some(unsafe { std::mem::transmute::<*mut libc::c_void, Responsible>(ptr) })
        }
    });
    let func = (*func)?;
    let r = unsafe { func(pid) };
    (r > 0).then_some(r)
}

/// The pid on the other end of a unix socket.
pub fn peer_pid(fd: std::os::fd::RawFd) -> Option<i32> {
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    let ok = unsafe {
        libc::getsockopt(fd, libc::SOL_LOCAL, libc::LOCAL_PEERPID, &mut pid as *mut _ as *mut libc::c_void, &mut len)
    };
    (ok == 0 && pid > 0).then_some(pid)
}

/// The window's program: Crew's own, started with no arguments (macOS once
/// added a `-psn_…` one).
fn is_window_program(pid: i32) -> bool {
    let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    let it = exe_path(pid).and_then(|p| p.canonicalize().ok());
    let same = me.is_some() && me == it;
    same && args(pid).is_some_and(|a| a.iter().all(|x| x.starts_with("-psn_")))
}

/// Who `pid` is, as the daemon sees it.
pub fn identify(pid: Option<i32>) -> Caller {
    identify_from(std::process::id() as i32, pid)
}

/// Where a refused `crew stop` lost the caller, for the daemon log.
/// macOS does not decide a terminal by a parent chain; the pid is what the
/// next log can be looked up from. It does not decide who may stop.
pub fn stop_chain_note(pid: Option<i32>) -> String {
    match pid {
        None => "no peer pid".into(),
        Some(pid) => format!("peer {pid}"),
    }
}

/// `identify`, as the daemon `me` would.
fn identify_from(me: i32, pid: Option<i32>) -> Caller {
    let Some(pid) = pid else {
        return Caller::Escaped;
    };
    // The daemon itself: the phone's requests, already checked by web.rs.
    if pid == me {
        return Caller::App;
    }
    // Under a bot's process, or in its group.
    let mut at = pid;
    for _ in 0..64 {
        let Some(i) = info(at) else { break };
        if let Some(id) = bot_of(at, i.start) {
            return Caller::Bot(id);
        }
        if i.ppid <= 1 || i.ppid == me {
            break;
        }
        at = i.ppid;
    }
    if let Some(i) = info(pid) {
        if let Some(g) = info(i.pgid) {
            if let Some(id) = bot_of(i.pgid, g.start) {
                return Caller::Bot(id);
            }
        }
    }
    let window = is_window_program(pid);
    match (responsible(pid), responsible(me)) {
        (Some(r), _) if r == pid && window => Caller::App,
        (Some(r), Some(mine)) if r == mine => Caller::Escaped,
        (Some(_), _) => {
            // `tauri dev`: the window is started from a terminal.
            if cfg!(debug_assertions) && window {
                Caller::App
            } else {
                Caller::Terminal
            }
        }
        (None, _) => {
            if window && info(pid).is_some_and(|i| i.ppid == 1 || cfg!(debug_assertions)) {
                Caller::App
            } else {
                Caller::Terminal
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A child of a bot's process, and a grandchild, are that bot; a process
    /// that is not is not.
    #[test]
    fn a_process_under_a_bots_is_that_bot() {
        use std::process::Command;
        let mut root = Command::new("/bin/sh").args(["-c", "sleep 5 & wait"]).spawn().unwrap();
        note_bot(root.id(), "bot-under");
        // The sleep under it.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut child = None;
        while child.is_none() && std::time::Instant::now() < deadline {
            let out = Command::new("/usr/bin/pgrep").args(["-P", &root.id().to_string()]).output().unwrap();
            child = String::from_utf8_lossy(&out.stdout).lines().next().and_then(|l| l.trim().parse::<i32>().ok());
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let child = child.expect("the sleep under the bot");
        assert_eq!(identify(Some(child)), Caller::Bot("bot-under".into()));
        assert_eq!(identify(Some(root.id() as i32)), Caller::Bot("bot-under".into()));
        // This test's own process is no bot.
        assert_eq!(identify(Some(std::process::id() as i32)), Caller::App, "the daemon itself");
        let _ = root.kill();
        let _ = root.wait();
    }

    /// A shell started as its own responsible process, with a `sleep` under it.
    /// Gives both pids and a way to read what the shell said.
    #[cfg(target_os = "macos")]
    fn disclaimed_shell(tag: &str, script: &str) -> (u32, i32, std::path::PathBuf) {
        let out = std::env::temp_dir().join(format!("crew-disclaim-{tag}-{}", std::process::id()));
        let file = std::fs::File::create(&out).unwrap();
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", script]);
        let disclaim = crate::sys::proc::disclaim_symbol().expect("this macOS has the function");
        let pid = crate::sys::proc::spawn_disclaimed(disclaim, &cmd, &file).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let child = loop {
            let said = std::fs::read_to_string(&out).unwrap_or_default();
            if let Some(n) = said.lines().next().and_then(|l| l.trim().parse::<i32>().ok()) {
                break n;
            }
            assert!(std::time::Instant::now() < deadline, "the shell said nothing: {said:?}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        (pid, child, out)
    }

    #[cfg(target_os = "macos")]
    fn end(pid: i32) {
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }

    /// The point of starting the daemon this way: it answers for itself, and
    /// whatever it starts answers to it, for as long as it runs, whichever
    /// app started it.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_process_started_as_its_own_responsible_one_is_what_its_children_answer_to() {
        let (daemon, child, out) = disclaimed_shell("kids", "sleep 30 & echo $!; wait");
        assert_eq!(responsible(daemon as i32), Some(daemon as i32), "it answers for itself");
        assert_eq!(responsible(child), Some(daemon as i32), "its child answers to it");
        // Without a living responsible process a child answers for itself,
        // which is what a daemon whose app has quit left every bot with.
        end(daemon as i32);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while responsible(child) == Some(daemon as i32) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(responsible(child), Some(child), "the daemon's end leaves the child on its own");
        end(child);
        let _ = std::fs::remove_file(out);
    }

    /// `identify` tells a bot's runaway process from a user's terminal by
    /// whose responsibility it is under: the daemon's, or another's.
    #[cfg(target_os = "macos")]
    #[test]
    fn under_a_daemon_that_is_responsible_for_itself_a_stray_process_is_escaped_not_a_terminal() {
        let (daemon, stray, out) = disclaimed_shell("stray", "sleep 30 & echo $!; wait");
        let mut other = std::process::Command::new("/bin/sleep").arg("30").spawn().unwrap();
        // The daemon's own descendant that no bot owns.
        assert_eq!(identify_from(daemon as i32, Some(stray)), Caller::Escaped);
        // A process that is not under the daemon's responsibility, like a
        // `crew` typed in a terminal, speaks for the user.
        assert_eq!(identify_from(daemon as i32, Some(other.id() as i32)), Caller::Terminal);
        let _ = other.kill();
        let _ = other.wait();
        end(daemon as i32);
        end(stray);
        let _ = std::fs::remove_file(out);
    }

    #[test]
    fn a_stop_note_without_a_pid_says_so() {
        assert!(stop_chain_note(None).contains("no peer pid"));
        assert!(stop_chain_note(Some(7)).contains("peer 7"));
    }

    #[test]
    fn the_peer_of_a_socket_is_known() {
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        use std::os::fd::AsRawFd;
        assert_eq!(peer_pid(a.as_raw_fd()), Some(std::process::id() as i32));
    }

    #[test]
    fn a_process_args_are_read() {
        let mut child = std::process::Command::new("/bin/sleep").arg("3").spawn().unwrap();
        assert_eq!(args(child.id() as i32), Some(vec!["3".to_string()]));
        let _ = child.kill();
        let _ = child.wait();
    }
}
