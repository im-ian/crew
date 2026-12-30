//! What a bot started, as one unit: a Job Object per bot.
//!
//! The daemon puts the process it starts for a bot into that bot's job. A
//! job is inherited by everything the process starts itself after that, and
//! no breakaway is allowed, so "is this process in bot X's job" tells what a
//! bot runs, however it detaches from its parent. It is not the whole answer:
//! a bot can ask a process outside the job (the user's `explorer.exe`) to
//! start something, and can start a process with that process as its parent.
//! `caller_windows.rs` says what that leaves open.

use std::collections::HashMap;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
};

struct Job(OwnedHandle);

fn jobs() -> &'static Mutex<HashMap<String, Job>> {
    static JOBS: OnceLock<Mutex<HashMap<String, Job>>> = OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Put `pid` into the job of bot `id`, making the job the first time. `false`
/// when the process could not be opened or added (it is gone already, or a
/// job it is in forbids a second one).
pub fn assign(pid: u32, id: &str) -> bool {
    // SAFETY: the process handle is closed before returning.
    unsafe {
        let process = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut map = jobs().lock().unwrap_or_else(|e| e.into_inner());
        if !map.contains_key(id) {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                CloseHandle(process);
                return false;
            }
            map.insert(id.to_string(), Job(OwnedHandle::from_raw_handle(job as _)));
        }
        let job = map[id].0.as_raw_handle() as HANDLE;
        let ok = AssignProcessToJobObject(job, process) != 0;
        CloseHandle(process);
        ok
    }
}

/// When `pid` started, in 100 ns units since 1601. A pid used again has a
/// later one.
pub fn start_time(pid: u32) -> Option<u64> {
    start_time_os(pid).ok()
}

/// `start_time`, or the OS error when the process cannot be opened or its
/// times cannot be read.
pub fn start_time_os(pid: u32) -> Result<u64, u32> {
    times(pid).map(|[created, ..]| created)
}

/// CPU time `pid` has used so far, itself and not its children.
pub fn cpu_time(pid: u32) -> Option<std::time::Duration> {
    let [_, kernel, user] = times(pid).ok()?;
    Some(std::time::Duration::from_nanos((kernel + user).saturating_mul(100)))
}

/// When `pid` started and its kernel and user time, each in 100 ns units.
fn times(pid: u32) -> Result<[u64; 3], u32> {
    use windows_sys::Win32::Foundation::{GetLastError, FILETIME};
    use windows_sys::Win32::System::Threading::GetProcessTimes;
    let units = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    // SAFETY: the handle is closed before returning, and each out value is a
    // `FILETIME`. The error is read before `CloseHandle`, which would replace it.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(GetLastError());
        }
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exit, mut kernel, mut user) = (zero, zero, zero, zero);
        let ok = GetProcessTimes(process, &mut created, &mut exit, &mut kernel, &mut user);
        let err = if ok == 0 { GetLastError() } else { 0 };
        CloseHandle(process);
        if ok != 0 {
            Ok([units(created), units(kernel), units(user)])
        } else {
            Err(err)
        }
    }
}

/// The time now, as `start_time` counts it.
///
/// `GetSystemTimeAsFileTime` stands still between system ticks, so it can
/// read up to one tick (~15.6 ms) earlier than the real time.
/// `GetProcessTimes` stamps a process more finely. A process that connects
/// inside that gap then looks like it began after the connection, and a stop
/// from it is refused. `GetSystemTimePreciseAsFileTime` (Windows 8) reads the
/// same FILETIME finely. The rule stays `began <= accepted`, with no margin
/// added.
pub fn now() -> u64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    let mut t = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    // SAFETY: writes the one `FILETIME`.
    unsafe { GetSystemTimePreciseAsFileTime(&mut t) };
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

/// The bot whose job `pid` is in, if any.
pub fn bot_of(pid: u32) -> Option<String> {
    // SAFETY: the process handle is closed before returning.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let map = jobs().lock().unwrap_or_else(|e| e.into_inner());
        let found = map.iter().find_map(|(id, job)| {
            let mut inside = 0;
            let ok = IsProcessInJob(process, job.0.as_raw_handle() as HANDLE, &mut inside);
            (ok != 0 && inside != 0).then(|| id.clone())
        });
        CloseHandle(process);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A process that has just been created began at or before a precise
    /// `now`. Repeated so a tick boundary is crossed more than once. A miss
    /// here means the clock `now` reads is still earlier than
    /// `GetProcessTimes`, which is the refusal this function exists to avoid.
    #[test]
    fn a_process_that_just_started_began_before_now() {
        use std::os::windows::process::CommandExt;
        let shell = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into());
        for i in 0..32 {
            let mut child = std::process::Command::new(&shell)
                .args(["/d", "/c", "ping -n 30 127.0.0.1 >nul"])
                .creation_flags(0x0800_0000)
                .spawn()
                .unwrap_or_else(|e| panic!("run {i}: spawn {shell}: {e}"));
            let began = start_time_os(child.id());
            let now = now();
            let _ = child.kill();
            let _ = child.wait();
            let began = began.unwrap_or_else(|e| panic!("run {i}: start time unreadable (os error {e})"));
            assert!(
                began <= now,
                "run {i}: process began at {began}, after the precise now {now}"
            );
        }
    }
}
