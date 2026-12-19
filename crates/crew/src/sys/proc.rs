//! Processes: whether one is running, stopping it and what it started, the
//! stop signal the daemon waits for, and what a child is given at start.

use std::process::Command;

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

/// The stop signal a service gets from the system (SIGTERM on Unix). Ctrl-C
/// is separate.
pub struct TerminateSignal {
    #[cfg(unix)]
    signal: Option<tokio::signal::unix::Signal>,
}

impl TerminateSignal {
    #[cfg(unix)]
    pub fn new() -> Self {
        Self { signal: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok() }
    }

    #[cfg(windows)]
    pub fn new() -> Self {
        Self {}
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

    /// A Windows service is stopped by the service manager, which is not
    /// listened for yet.
    #[cfg(windows)]
    pub async fn recv(&mut self) {
        std::future::pending::<()>().await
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
/// it is the group. It is found by its name, which is the pid it was made for:
/// a daemon that started after the one that made it finds it the same way,
/// as long as something in it still runs.
#[cfg(windows)]
pub fn group_of(pid: u32) -> Option<u32> {
    let job = open_group_job(pid)?;
    // SAFETY: opened just above, closed once.
    unsafe { windows_sys::Win32::Foundation::CloseHandle(job) };
    Some(pid)
}

/// Make the job `pid` and what it starts will be in, so a stop can reach all of
/// it. A Windows job has no kill-on-close: bots outlive a daemon that dies, as
/// they do on macOS, and the next daemon ends them (`reap_orphaned_clis`).
/// Called right after the spawn, so what `pid` started before it ran stays out.
/// `false` when the process could not be put in a job (it is gone already, or a
/// job it is in forbids a second one); a stop then ends the CLI alone.
#[cfg(unix)]
pub fn adopt_group(_pid: u32) -> bool {
    true
}

#[cfg(windows)]
pub fn adopt_group(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    };
    let name = group_job_name(pid);
    // SAFETY: each handle opened here is closed before returning. The job
    // lives on in its processes, and by its name, with no handle held.
    unsafe {
        let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
        if process.is_null() {
            return false;
        }
        let job = CreateJobObjectW(std::ptr::null(), name.as_ptr());
        let ok = !job.is_null() && AssignProcessToJobObject(job, process) != 0;
        if !job.is_null() {
            CloseHandle(job);
        }
        CloseHandle(process);
        ok
    }
}

#[cfg(windows)]
fn group_job_name(pid: u32) -> Vec<u16> {
    format!("Local\\crew-cli-{pid}\0").encode_utf16().collect()
}

#[cfg(windows)]
fn open_group_job(pid: u32) -> Option<windows_sys::Win32::Foundation::HANDLE> {
    use windows_sys::Win32::System::JobObjects::OpenJobObjectW;
    // JOB_OBJECT_TERMINATE: windows-sys has no name for the job access rights.
    const JOB_OBJECT_TERMINATE: u32 = 0x0008;
    let name = group_job_name(pid);
    // SAFETY: `name` ends in a nul; the handle is the caller's to close.
    let job = unsafe { OpenJobObjectW(JOB_OBJECT_TERMINATE, 0, name.as_ptr()) };
    (!job.is_null()).then_some(job)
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
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::TerminateJobObject;
    if !force {
        return;
    }
    if let Some(job) = open_group_job(group) {
        // SAFETY: opened just above, closed once.
        unsafe {
            {
                use windows_sys::Win32::System::JobObjects::{JobObjectBasicAccountingInformation, QueryInformationJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION};
                let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = std::mem::zeroed();
                let ok = QueryInformationJobObject(job, JobObjectBasicAccountingInformation, &mut info as *mut _ as *mut _, std::mem::size_of_val(&info) as u32, std::ptr::null_mut());
                eprintln!("[crew-debug] job {group}: ok={ok} active={} total={}", info.ActiveProcesses, info.TotalProcesses);
            }
            TerminateJobObject(job, 1);
            CloseHandle(job);
        }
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
