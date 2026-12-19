//! What differs between the systems Crew runs on.
//!
//! The rest of Crew asks for what it wants ("a file only its owner can
//! read", "is this pid still running") and does not say how. Each module here
//! has the Unix body, which is what Crew has always run, and the Windows body,
//! side by side with the same signature. A caller never needs a `cfg`.
//!
//! The Unix bodies are the code that used to sit at the call sites, moved
//! as it was.

#[cfg(windows)]
pub mod acl;
pub mod fs;
#[cfg(windows)]
pub mod feed;
pub mod ipc;
#[cfg(windows)]
pub mod job;
pub mod lock;
pub mod log;
pub mod proc;
#[cfg(windows)]
pub mod session;
pub mod time;

use std::path::PathBuf;

/// The user's home folder from the system's user database, not `$HOME`,
/// which a caller sets.
#[cfg(unix)]
pub fn user_home() -> Option<PathBuf> {
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buf = vec![0 as libc::c_char; 4096];
    let mut out: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: every pointer is to a buffer of the given size, owned here.
    let rc = unsafe { libc::getpwuid_r(libc::getuid(), &mut pwd, buf.as_mut_ptr(), buf.len(), &mut out) };
    if rc != 0 || out.is_null() || pwd.pw_dir.is_null() {
        return None;
    }
    let dir = unsafe { std::ffi::CStr::from_ptr(pwd.pw_dir) };
    use std::os::unix::ffi::OsStrExt;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(dir.to_bytes())))
}

/// Windows has no user database to ask apart from the environment of the
/// session, which `USERPROFILE` comes from.
#[cfg(windows)]
pub fn user_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
}

/// Where Crew keeps its files when `CREW_HOME` does not say.
#[cfg(unix)]
pub fn default_home_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join("Library/Application Support/crew")
}

#[cfg(windows)]
pub fn default_home_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(user_home)
        .unwrap_or_else(std::env::temp_dir);
    base.join("crew")
}
