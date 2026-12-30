//! Processes: whether one is running, stopping it and what it started, the
//! stop signal the daemon waits for, and what a child is given at start.

use std::process::Command;

/// CPU time `pid` has used so far, itself and not its children. `None` when
/// it is gone or this system does not say.
#[cfg(target_os = "macos")]
#[allow(deprecated)] // libc points at the `mach2` crate for these two.
pub fn cpu_time(pid: u32) -> Option<std::time::Duration> {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let mut base = libc::mach_timebase_info { numer: 0, denom: 0 };
    // SAFETY: both calls fill the struct they are given.
    let failed = unsafe {
        libc::proc_pid_rusage(pid as i32, libc::RUSAGE_INFO_V4, &mut info as *mut _ as *mut libc::rusage_info_t) != 0
            || libc::mach_timebase_info(&mut base) != 0
    };
    if failed || base.denom == 0 {
        return None;
    }
    // The kernel counts in ticks of its own clock, 1 ns only on Intel.
    let ticks = u128::from(info.ri_user_time) + u128::from(info.ri_system_time);
    let nanos = ticks * u128::from(base.numer) / u128::from(base.denom);
    Some(std::time::Duration::from_nanos(nanos as u64))
}

#[cfg(windows)]
pub fn cpu_time(pid: u32) -> Option<std::time::Duration> {
    super::job::cpu_time(pid)
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn cpu_time(_pid: u32) -> Option<std::time::Duration> {
    None
}

/// Starting a process that macOS holds responsible for itself.
///
/// macOS judges what a process may reach (the local network, folders) by the
/// process it holds *responsible* for it: a program started from an app has
/// that app, and so does everything the program starts. The daemon outlives
/// the app that started it, and when that app quits the responsible process
/// of the daemon and of every bot's CLI is gone: they fall back to their own
/// identity, and a CLI that is no Apple program can no longer reach the local
/// network (`EHOSTUNREACH` at once on the same subnet, the internet still
/// works). A daemon started as its own responsible process is attributed to
/// Crew.app, whose program it is, for as long as it runs, and its children
/// follow it.
///
/// The system function that does this is not public. It is looked up once;
/// without it the daemon is started the way it always was.
#[cfg(target_os = "macos")]
pub type Disclaim = unsafe extern "C" fn(*mut libc::posix_spawnattr_t, libc::c_int) -> libc::c_int;

/// `responsibility_spawnattrs_setdisclaim`, when this macOS has it.
#[cfg(target_os = "macos")]
pub fn disclaim_symbol() -> Option<Disclaim> {
    static FUNC: std::sync::OnceLock<Option<Disclaim>> = std::sync::OnceLock::new();
    *FUNC.get_or_init(|| {
        let name = c"responsibility_spawnattrs_setdisclaim";
        // SAFETY: a lookup by name; a found symbol has this signature.
        let ptr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
        (!ptr.is_null()).then(|| unsafe { std::mem::transmute::<*mut libc::c_void, Disclaim>(ptr) })
    })
}

/// Start `cmd`'s program (an absolute path) as its own responsible process,
/// in a group of its own, with no input and its output and errors in `out`.
/// `cmd`'s arguments and environment changes are kept; its other settings
/// are not read. Gives the pid.
#[cfg(target_os = "macos")]
pub fn spawn_disclaimed(disclaim: Disclaim, cmd: &Command, out: &std::fs::File) -> std::io::Result<u32> {
    use std::ffi::{CString, OsString};
    use std::io::{Error, ErrorKind};
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;

    if cmd.get_current_dir().is_some() {
        return Err(Error::new(ErrorKind::Unsupported, "a disclaimed start keeps the folder it is in"));
    }
    let c = |bytes: &[u8]| CString::new(bytes).map_err(|_| Error::new(ErrorKind::InvalidInput, "a NUL byte in a command"));
    let program = c(cmd.get_program().as_bytes())?;
    let mut argv = vec![program.clone()];
    for arg in cmd.get_args() {
        argv.push(c(arg.as_bytes())?);
    }
    let mut env: std::collections::BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    for (key, value) in cmd.get_envs() {
        match value {
            Some(value) => env.insert(key.to_owned(), value.to_owned()),
            None => env.remove(key),
        };
    }
    let mut envp = Vec::with_capacity(env.len());
    for (key, value) in &env {
        let mut line = key.as_bytes().to_vec();
        line.push(b'=');
        line.extend_from_slice(value.as_bytes());
        envp.push(c(&line)?);
    }
    let argv_ptrs: Vec<*mut libc::c_char> = argv.iter().map(|a| a.as_ptr() as *mut _).chain([std::ptr::null_mut()]).collect();
    let envp_ptrs: Vec<*mut libc::c_char> = envp.iter().map(|a| a.as_ptr() as *mut _).chain([std::ptr::null_mut()]).collect();

    struct Attr(libc::posix_spawnattr_t);
    impl Drop for Attr {
        fn drop(&mut self) {
            unsafe { libc::posix_spawnattr_destroy(&mut self.0) };
        }
    }
    struct Actions(libc::posix_spawn_file_actions_t);
    impl Drop for Actions {
        fn drop(&mut self) {
            unsafe { libc::posix_spawn_file_actions_destroy(&mut self.0) };
        }
    }
    let check = |rc: libc::c_int| if rc == 0 { Ok(()) } else { Err(Error::from_raw_os_error(rc)) };

    // SAFETY: the handles are initialised before use and destroyed on every
    // way out; the strings outlive the call.
    unsafe {
        let mut attr = Attr(std::ptr::null_mut());
        check(libc::posix_spawnattr_init(&mut attr.0))?;
        // As `Command` starts a child: no signal blocked, every one at its
        // default, and (`process_group(0)`) a group of its own.
        let mut none: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        let mut all: libc::sigset_t = std::mem::zeroed();
        libc::sigfillset(&mut all);
        check(libc::posix_spawnattr_setsigmask(&mut attr.0, &none))?;
        check(libc::posix_spawnattr_setsigdefault(&mut attr.0, &all))?;
        check(libc::posix_spawnattr_setpgroup(&mut attr.0, 0))?;
        let flags = libc::POSIX_SPAWN_SETSIGMASK | libc::POSIX_SPAWN_SETSIGDEF | libc::POSIX_SPAWN_SETPGROUP;
        check(libc::posix_spawnattr_setflags(&mut attr.0, flags as libc::c_short))?;
        check(disclaim(&mut attr.0, 1))?;

        let mut actions = Actions(std::ptr::null_mut());
        check(libc::posix_spawn_file_actions_init(&mut actions.0))?;
        check(libc::posix_spawn_file_actions_addopen(&mut actions.0, 0, c"/dev/null".as_ptr(), libc::O_RDONLY, 0))?;
        check(libc::posix_spawn_file_actions_adddup2(&mut actions.0, out.as_raw_fd(), 1))?;
        check(libc::posix_spawn_file_actions_adddup2(&mut actions.0, out.as_raw_fd(), 2))?;

        let mut pid: libc::pid_t = 0;
        check(libc::posix_spawn(&mut pid, program.as_ptr(), &actions.0, &attr.0, argv_ptrs.as_ptr(), envp_ptrs.as_ptr()))?;
        Ok(pid as u32)
    }
}

/// `pid` is a process this user can signal. A pid this user may not signal
/// does not count.
#[cfg(unix)]
pub fn is_running(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[cfg(windows)]
pub fn is_running(pid: u32) -> bool {
    process_state(pid) == Some(true)
}

/// `pid` is a process, even one this user may not signal.
#[cfg(unix)]
pub fn exists(pid: u32) -> bool {
    let rc = unsafe { libc::kill(pid as i32, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
pub fn exists(pid: u32) -> bool {
    process_state(pid) != Some(false)
}

/// `Some(true)` for a process that runs, `Some(false)` for one that is gone,
/// `None` for one that is there but may not be asked.
#[cfg(windows)]
fn process_state(pid: u32) -> Option<bool> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: the handle is closed before it goes out of scope, and `code`
    // is the size the call writes.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return if GetLastError() == ERROR_ACCESS_DENIED { None } else { Some(false) };
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        Some(ok != 0 && code == STILL_ACTIVE as u32)
    }
}

/// Ask `pid` to stop and clean up. Windows has no such ask for a program
/// without a window, so it is not made there; the caller's kill follows.
#[cfg(unix)]
pub fn ask_to_stop(pid: u32) {
    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
}

#[cfg(windows)]
pub fn ask_to_stop(_pid: u32) {}

/// Stop `pid` for `crew stop`: the plain stop a program can clean up after,
/// or (`force`) the one it cannot. Windows has only the second, so both end
/// the process there.
#[cfg(unix)]
pub fn terminate(pid: u32, force: bool) {
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    unsafe { libc::kill(pid as libc::pid_t, signal) };
}

#[cfg(windows)]
pub fn terminate(pid: u32, _force: bool) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    // SAFETY: the handle is closed before it goes out of scope.
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !handle.is_null() {
            TerminateProcess(handle, 1);
            CloseHandle(handle);
        }
    }
}

/// Files this process creates from now on are its user's only. The system
/// that started it (launchd, a shell) can hand down a mask that lets another
/// account read a secret or a session.
#[cfg(unix)]
pub fn keep_new_files_private() {
    let _ = unsafe { libc::umask(0o077) };
}

/// Files made under the user's profile are the user's by its access list.
#[cfg(windows)]
pub fn keep_new_files_private() {}

/// The stop signal a service gets from the system: SIGTERM on Unix, the end
/// of the user's session on Windows (`session`). Ctrl-C is separate.
pub struct TerminateSignal {
    #[cfg(unix)]
    signal: Option<tokio::signal::unix::Signal>,
    #[cfg(windows)]
    ending: &'static tokio::sync::Notify,
}

impl TerminateSignal {
    /// What the signal is, for the log.
    #[cfg(unix)]
    pub const NAME: &'static str = "SIGTERM";
    #[cfg(windows)]
    pub const NAME: &'static str = "the Windows session is ending";

    #[cfg(unix)]
    pub fn new() -> Self {
        Self { signal: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok() }
    }

    #[cfg(windows)]
    pub fn new() -> Self {
        Self { ending: super::session::listen() }
    }

    /// The daemon has wound down after the signal. On Windows the session
    /// waits for this before it ends the process.
    #[cfg(unix)]
    pub fn done(&self) {}

    #[cfg(windows)]
    pub fn done(&self) {
        super::session::finished();
    }

    /// Ready when the signal comes. Never ready when it could not be listened for.
    #[cfg(unix)]
    pub async fn recv(&mut self) {
        match self.signal.as_mut() {
            Some(term) => {
                term.recv().await;
            }
            None => std::future::pending::<()>().await,
        }
    }

    /// Ready when the user's session ends: signing out, restarting, shutting
    /// down.
    #[cfg(windows)]
    pub async fn recv(&mut self) {
        self.ending.notified().await
    }
}

/// `cmd`'s process leads a group of its own, so a stop can reach all it
/// started (see `stop_group`).
#[cfg(unix)]
pub fn lead_own_group(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0);
}

#[cfg(windows)]
pub fn lead_own_group(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP;
    cmd.creation_flags(CREATE_NEW_PROCESS_GROUP);
}

/// The group `pid` is in, when it is running.
#[cfg(unix)]
pub fn group_of(pid: u32) -> Option<u32> {
    let pgid = unsafe { libc::getpgid(pid as libc::pid_t) };
    (pgid > 0).then_some(pgid as u32)
}

/// A Windows process does not name a group, so the job `adopt_group` made for
/// it is the group, held by this daemon by the pid it was made for. A job
/// ends with the daemon that made it (see `adopt_group`), so one an earlier
/// daemon made is never found here: there is nothing of it left to reap.
#[cfg(windows)]
pub fn group_of(pid: u32) -> Option<u32> {
    group_jobs().lock().unwrap_or_else(|e| e.into_inner()).contains_key(&pid).then_some(pid)
}

/// Make the job `pid` and what it starts will be in, so a stop can reach all of
/// it. Called right after the spawn, so what `pid` started before it ran
/// stays out. `false` when the process could not be put in a job (it is gone
/// already, or a job it is in forbids a second one); a stop then ends the CLI
/// alone.
///
/// On Windows the job is closed with the daemon: its handle is the only way
/// back to it (a name lasts only as long as a handle does), so a bot a dead
/// daemon left could not be found by the next one. macOS leaves it until the
/// next daemon reaps it; here it goes with the daemon that started it.
#[cfg(unix)]
pub fn adopt_group(_pid: u32) -> bool {
    true
}

#[cfg(windows)]
struct GroupJob(windows_sys::Win32::Foundation::HANDLE);

// SAFETY: a job handle is a kernel handle, usable from any thread.
#[cfg(windows)]
unsafe impl Send for GroupJob {}

#[cfg(windows)]
impl Drop for GroupJob {
    fn drop(&mut self) {
        // SAFETY: made in `adopt_group`, closed once, here.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(windows)]
fn group_jobs() -> &'static std::sync::Mutex<std::collections::HashMap<u32, GroupJob>> {
    static JOBS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u32, GroupJob>>> =
        std::sync::OnceLock::new();
    JOBS.get_or_init(Default::default)
}

#[cfg(windows)]
fn processes_in(job: windows_sys::Win32::Foundation::HANDLE) -> Option<u32> {
    use windows_sys::Win32::System::JobObjects::{
        JobObjectBasicAccountingInformation, QueryInformationJobObject,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    };
    // SAFETY: the out value is the struct the class names, sized as it is.
    unsafe {
        let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
        let ok = QueryInformationJobObject(
            job,
            JobObjectBasicAccountingInformation,
            &mut info as *mut _ as *mut _,
            std::mem::size_of_val(&info) as u32,
            std::ptr::null_mut(),
        );
        (ok != 0).then_some(info.ActiveProcesses)
    }
}

#[cfg(windows)]
pub fn adopt_group(pid: u32) -> bool {
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    };
    // SAFETY: the process handle is closed before returning; the job handle
    // is owned by `GroupJob` from the moment it is made.
    unsafe {
        let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
        if process.is_null() {
            return false;
        }
        let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if raw.is_null() {
            windows_sys::Win32::Foundation::CloseHandle(process);
            return false;
        }
        let job = GroupJob(raw);
        let mut limit: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limit.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let limited = SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            &limit as *const _ as *const _,
            std::mem::size_of_val(&limit) as u32,
        ) != 0;
        let ok = limited && AssignProcessToJobObject(raw, process) != 0;
        windows_sys::Win32::Foundation::CloseHandle(process);
        if ok {
            let mut jobs = group_jobs().lock().unwrap_or_else(|e| e.into_inner());
            // A job whose processes are all gone has nothing to stop; closing
            // it now ends nothing.
            jobs.retain(|_, held| processes_in(held.0) != Some(0));
            jobs.insert(pid, job);
        }
        ok
    }
}

/// Signal every process in `group`: a plain stop, or the one that cannot be
/// caught.
#[cfg(unix)]
pub fn stop_group(group: u32, force: bool) {
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    unsafe {
        libc::killpg(group as libc::pid_t, signal);
    }
}

/// Windows has no plain stop for a group: only the end that cannot be caught.
#[cfg(windows)]
pub fn stop_group(group: u32, force: bool) {
    use windows_sys::Win32::System::JobObjects::TerminateJobObject;
    if !force {
        return;
    }
    if let Some(job) = group_jobs().lock().unwrap_or_else(|e| e.into_inner()).get(&group) {
        // SAFETY: the handle is open as long as it is in the map.
        unsafe { TerminateJobObject(job.0, 1) };
    }
}

/// Whether child `pid` exited, without reaping it.
#[cfg(unix)]
pub fn has_exited(pid: u32) -> bool {
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let rc = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    // With WNOHANG a running child leaves the pid at zero.
    rc != 0 || unsafe { info.si_pid() } != 0
}

/// A Windows group is not asked to stop (`stop_group`), so there is nothing
/// to wait for: the caller goes on to end the job and the child.
#[cfg(windows)]
pub fn has_exited(_pid: u32) -> bool {
    true
}

/// The user's id, as a string a tool such as `lsof -u` takes. Windows has
/// none that those tools know.
#[cfg(unix)]
pub fn user_id() -> Option<String> {
    Some(unsafe { libc::getuid() }.to_string())
}

#[cfg(windows)]
pub fn user_id() -> Option<String> {
    None
}

/// What `feed_files` leaves to do once the child is running. Nothing on
/// Unix, where the files are in the child from the start.
#[cfg(unix)]
pub struct Feeder;

#[cfg(unix)]
impl Feeder {
    pub fn after_spawn(self, _child: &mut std::process::Child) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(windows)]
pub use super::feed::Feeder;

/// Give `cmd`'s child each of `feed` as an open file with that number,
/// holding those bytes and nothing else. They go into pipes made in the
/// child, after the fork: a pipe made here would be open, for a moment, to
/// any other process the daemon starts meanwhile. Call `after_spawn` on the
/// result once the child is started.
#[cfg(unix)]
pub fn feed_files(cmd: &mut Command, feed: Vec<(i32, zeroize::Zeroizing<Vec<u8>>)>) -> std::io::Result<Feeder> {
    use std::os::unix::process::CommandExt;
    if feed.is_empty() {
        return Ok(Feeder);
    }
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            for (target, bytes) in &feed {
                let mut fds = [0; 2];
                if libc::pipe(fds.as_mut_ptr()) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let [read, write] = fds;
                let mut done = 0;
                while done < bytes.len() {
                    let n = libc::write(write, bytes[done..].as_ptr() as *const libc::c_void, bytes.len() - done);
                    if n <= 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    done += n as usize;
                }
                libc::close(write);
                if read != *target {
                    if libc::dup2(read, *target) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    libc::close(read);
                }
            }
            Ok(())
        });
    }
    Ok(Feeder)
}

/// A Windows child cannot be given a file by number. It is given a pipe it
/// finds by name in `CREW_FEED_<number>` instead (see `sys::feed`), and
/// standard input (0) by its own pipe.
#[cfg(windows)]
pub fn feed_files(cmd: &mut Command, feed: Vec<(i32, zeroize::Zeroizing<Vec<u8>>)>) -> std::io::Result<Feeder> {
    super::feed::prepare(cmd, feed)
}

#[cfg(all(test, target_os = "macos"))]
mod disclaim_tests {
    use super::*;

    #[test]
    fn a_disclaimed_start_passes_arguments_the_environment_and_the_log_and_leaves_its_group() {
        let out = std::env::temp_dir().join(format!("crew-disclaim-env-{}", std::process::id()));
        let file = std::fs::File::create(&out).unwrap();
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "echo \"$1|$CREW_DISCLAIM_SET|${CREW_DISCLAIM_GONE-unset}|$(ps -o pgid= -p $$ | tr -d ' ')|$$\"; echo oops >&2", "sh", "an arg"])
            .env("CREW_DISCLAIM_SET", "yes")
            .env_remove("CREW_DISCLAIM_GONE");
        std::env::set_var("CREW_DISCLAIM_GONE", "inherited");
        let pid = spawn_disclaimed(disclaim_symbol().expect("the function"), &cmd, &file).unwrap();
        let mut status = 0;
        // SAFETY: the pid is our child.
        unsafe { libc::waitpid(pid as i32, &mut status, 0) };
        std::env::remove_var("CREW_DISCLAIM_GONE");
        let said = std::fs::read_to_string(&out).unwrap();
        let _ = std::fs::remove_file(&out);
        let mut lines = said.lines();
        let line = lines.next().unwrap();
        let parts: Vec<&str> = line.split('|').collect();
        assert_eq!(&parts[..3], ["an arg", "yes", "unset"], "{said:?}");
        assert_eq!(parts[3], parts[4], "it leads a group of its own: {said:?}");
        assert_eq!(lines.next(), Some("oops"), "its errors go to the log too: {said:?}");
    }

    #[test]
    fn a_program_that_is_not_there_is_an_error_the_caller_can_fall_back_from() {
        let file = std::fs::File::create(std::env::temp_dir().join(format!("crew-disclaim-none-{}", std::process::id()))).unwrap();
        let cmd = Command::new("/nonexistent/crew-daemon");
        let err = spawn_disclaimed(disclaim_symbol().unwrap(), &cmd, &file).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound, "{err}");
    }
}
