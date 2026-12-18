//! What a bot started, as one unit: a Job Object per bot.
//!
//! The daemon puts the process it starts for a bot into that bot's job. A
//! job is inherited by everything the process starts after that, and cannot
//! be left (no breakaway is allowed), so "is this process in bot X's job" is
//! the Windows answer to what macOS gets from process groups and its
//! responsible process: whatever a bot runs, however it detaches from its
//! parent, belongs to the bot.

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
