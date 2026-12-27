//! Locks on a file, to keep two processes from writing at once.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::Path;

/// Holds an exclusive lock on `path`'s sibling lock file until dropped.
/// The lock file is the name plus `.lock` (`notes.md` → `notes.md.lock`).
/// A lock file that cannot be opened holds nothing, and the write goes on.
pub struct Hold {
    file: Option<File>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            unlock(&file);
        }
    }
}

pub fn hold_beside(path: &Path) -> Hold {
    let Some(name) = path.file_name() else {
        return Hold { file: None };
    };
    let mut lock_name = name.to_os_string();
    lock_name.push(".lock");
    let lock_path = path.with_file_name(lock_name);
    if let Some(parent) = lock_path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(lock_path).ok();
    let file = file.filter(lock_waiting);
    Hold { file }
}

/// Take an exclusive lock on the whole file without waiting. `Ok(false)` is
/// another process having it. Dropping the file lets go.
#[cfg(unix)]
pub fn try_lock(file: &File) -> io::Result<bool> {
    use std::os::unix::io::AsRawFd;
    let mut fl: libc::flock = unsafe { std::mem::zeroed() };
    fl.l_type = libc::F_WRLCK;
    fl.l_whence = libc::SEEK_SET as i16;
    let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &mut fl) };
    if rc == 0 {
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EAGAIN) || err.raw_os_error() == Some(libc::EACCES) {
        Ok(false)
    } else {
        Err(err)
    }
}

#[cfg(windows)]
pub fn try_lock(file: &File) -> io::Result<bool> {
    win::lock(file, win::FAIL_IMMEDIATELY)
}

/// Whether some other process holds a lock `try_lock` could not take. Does
/// not take it.
#[cfg(unix)]
pub fn held_by_other(file: &File) -> bool {
    use std::os::unix::io::AsRawFd;
    let mut fl: libc::flock = unsafe { std::mem::zeroed() };
    fl.l_type = libc::F_WRLCK;
    fl.l_whence = libc::SEEK_SET as i16;
    let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut fl) };
    rc == 0 && fl.l_type != libc::F_UNLCK
}

/// A lock on Windows belongs to the handle that took it, so a second handle
/// to the file finds out by trying, and lets go again.
#[cfg(windows)]
pub fn held_by_other(file: &File) -> bool {
    match win::lock(file, win::FAIL_IMMEDIATELY) {
        Ok(true) => {
            win::unlock(file);
            false
        }
        Ok(false) => true,
        Err(_) => false,
    }
}

/// Wait for an exclusive lock on the file. `false` when it could not be taken.
#[cfg(unix)]
pub fn lock_waiting(file: &File) -> bool {
    use std::os::unix::io::AsRawFd;
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) == 0 }
}

#[cfg(windows)]
pub fn lock_waiting(file: &File) -> bool {
    win::lock(file, 0).unwrap_or(false)
}

/// An exclusive lock without waiting. `false` when another has it.
#[cfg(unix)]
pub fn try_lock_flock(file: &File) -> bool {
    use std::os::unix::io::AsRawFd;
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

#[cfg(windows)]
pub fn try_lock_flock(file: &File) -> bool {
    win::lock(file, win::FAIL_IMMEDIATELY).unwrap_or(false)
}

/// Let go of a lock taken by `lock_waiting` or `try_lock_flock`.
#[cfg(unix)]
pub fn unlock(file: &File) {
    use std::os::unix::io::AsRawFd;
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
}

#[cfg(windows)]
pub fn unlock(file: &File) {
    win::unlock(file);
}

#[cfg(windows)]
mod win {
    use std::fs::File;
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::ERROR_LOCK_VIOLATION;
    use windows_sys::Win32::Storage::FileSystem::{
        LockFileEx, UnlockFileEx, LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY,
    };
    use windows_sys::Win32::System::IO::OVERLAPPED;

    pub const FAIL_IMMEDIATELY: u32 = LOCKFILE_FAIL_IMMEDIATELY;

    /// The whole file, from its first byte to the last that can be named.
    pub fn lock(file: &File, flags: u32) -> io::Result<bool> {
        let mut over: OVERLAPPED = unsafe { std::mem::zeroed() };
        // SAFETY: the handle is open as long as `file` is, and `over` is the
        // size the call reads.
        let ok = unsafe {
            LockFileEx(file.as_raw_handle() as _, flags | LOCKFILE_EXCLUSIVE_LOCK, 0, u32::MAX, u32::MAX, &mut over)
        };
        if ok != 0 {
            return Ok(true);
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) {
            Ok(false)
        } else {
            Err(err)
        }
    }

    pub fn unlock(file: &File) {
        let mut over: OVERLAPPED = unsafe { std::mem::zeroed() };
        // SAFETY: as in `lock`.
        unsafe {
            UnlockFileEx(file.as_raw_handle() as _, 0, u32::MAX, u32::MAX, &mut over);
        }
    }
}
