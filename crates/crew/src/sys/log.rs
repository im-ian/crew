//! Where the program's own output goes.

use std::io::Read;

/// Send this process's stdout and stderr into a pipe, and give back the end
/// that reads it. `None` when that could not be done: the output then goes
/// where it did.
#[cfg(unix)]
pub fn capture_stdio() -> Option<Box<dyn Read + Send>> {
    use std::os::unix::io::FromRawFd;
    let mut pipe = [0; 2];
    if unsafe { libc::pipe(pipe.as_mut_ptr()) } != 0 {
        return None;
    }
    let read_fd = pipe[0];
    let write_fd = pipe[1];
    unsafe {
        let _ = libc::fcntl(read_fd, libc::F_SETFD, libc::FD_CLOEXEC);
        if libc::dup2(write_fd, libc::STDOUT_FILENO) < 0 || libc::dup2(write_fd, libc::STDERR_FILENO) < 0 {
            libc::close(read_fd);
            libc::close(write_fd);
            return None;
        }
        libc::close(write_fd);
    }
    Some(Box::new(unsafe { std::fs::File::from_raw_fd(read_fd) }))
}

#[cfg(windows)]
pub fn capture_stdio() -> Option<Box<dyn Read + Send>> {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
    let (reader, writer) = std::io::pipe().ok()?;
    // The write end stays open for the life of the process: it is stdout.
    let handle = writer.into_raw_handle();
    // SAFETY: the handle is valid and never closed.
    let set = unsafe { SetStdHandle(STD_OUTPUT_HANDLE, handle as _) != 0 && SetStdHandle(STD_ERROR_HANDLE, handle as _) != 0 };
    set.then(|| Box::new(reader) as Box<dyn Read + Send>)
}
