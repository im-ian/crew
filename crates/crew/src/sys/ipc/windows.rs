//! The daemon's named pipe.
//!
//! What this keeps the same as the Unix socket, and where it cannot:
//!
//! * One name per daemon: `\\.\pipe\crew-<128 random bits>`, chosen at `bind`
//!   and written into the file at the socket's path, which sits in the user's
//!   private Crew folder. Another user cannot guess it, so cannot make the
//!   daemon fail to start by taking the name first.
//! * Only the user who runs the daemon can open it. The pipe is made with a
//!   DACL that names that user's SID and nobody else (not even Administrators
//!   or `Everyone`, which the default pipe DACL lets read), and it refuses
//!   clients on other machines.
//! * Only one daemon owns the name: the first instance is created with
//!   `FILE_FLAG_FIRST_PIPE_INSTANCE`, so a second `bind` fails.
//! * A client checks the pipe's owner (a SID the daemon sets when it makes the
//!   pipe) before it sends anything. A pipe made by another user cannot name
//!   this user as its owner, and the daemon's requests carry bots' words and
//!   secrets.
//! * `bind` also writes that file (the pipe's name), so `paths.rs`'s "does it
//!   exist", "is it stale" and "is it still the one I bound" (the file's id)
//!   work unchanged. A pipe has no file of its own to ask.
//! * A pipe cannot be half-closed: `Client::shutdown(Write)` sends an empty
//!   line instead, which the daemon takes as "the caller left" the way it
//!   takes the end of a Unix stream.

use std::ffi::{c_void, OsStr};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA,
    ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY, ERROR_PIPE_NOT_CONNECTED, HANDLE, INVALID_HANDLE_VALUE,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, TokenUser, OWNER_SECURITY_INFORMATION, SECURITY_ATTRIBUTES,
    TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    GetNamedPipeClientProcessId, WaitNamedPipeW,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenProcessToken, WaitForSingleObject, INFINITE,
};

/// Open the pipe so its owner cannot act as this user (`SECURITY_ANONYMOUS`
/// is 0; the flag says the level was chosen on purpose).
const SECURITY_SQOS_PRESENT: u32 = 0x0010_0000;
const SECURITY_ANONYMOUS: u32 = 0;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
/// How long a caller keeps trying while every instance of the pipe is taken
/// (the daemon is between one accept and the next, or many callers arrive at
/// once) before giving up. A Unix socket queues them; a pipe does not.
const BUSY_FOR: Duration = Duration::from_secs(5);

pub(crate) fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// A name for a new pipe that nobody else can know in advance.
fn fresh_pipe_name() -> String {
    let word = || {
        // `RandomState` is seeded by the system, differently each time.
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u32(std::process::id());
        h.finish()
    };
    format!(r"\\.\pipe\crew-{:016x}{:016x}", word(), word())
}

/// The pipe's name, from the file `bind` wrote at the socket's path.
fn read_pipe_name(path: &Path) -> io::Result<String> {
    let text = std::fs::read_to_string(path)?;
    let name = text.trim();
    if name.starts_with(r"\\.\pipe\crew-") && !name.contains(char::is_whitespace) {
        Ok(name.to_string())
    } else {
        // Half written, or not ours: no daemon to be found here.
        Err(io::Error::new(io::ErrorKind::NotFound, "the daemon's pipe name is not there"))
    }
}

// ---------------------------------------------------------------- identity

/// The user's token, as bytes laid out as `TOKEN_USER`.
pub(crate) fn token_user(token: HANDLE) -> Option<Vec<u64>> {
    let mut needed = 0u32;
    // SAFETY: the first call only asks for the size.
    unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed) };
    if needed == 0 {
        return None;
    }
    // Eight-byte units, so the `TOKEN_USER` laid over it is aligned.
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    // SAFETY: `buf` is `needed` bytes, which the call said it writes.
    let ok = unsafe { GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), needed, &mut needed) };
    (ok != 0).then_some(buf)
}

/// The SID of the user a process runs as, or `None` when its token cannot be
/// read (another user's process, a protected one, a higher integrity level).
fn process_user(process: HANDLE) -> Option<Vec<u64>> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `token` is written on success and closed below.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let user = token_user(token);
    // SAFETY: the handle was opened above.
    unsafe { CloseHandle(token) };
    user
}

fn same_sid(a: &[u64], b: &[u64]) -> bool {
    // SAFETY: both buffers came from `token_user`, so each starts with a
    // `TOKEN_USER` whose SID points into the same buffer.
    unsafe {
        let a = &*(a.as_ptr().cast::<TOKEN_USER>());
        let b = &*(b.as_ptr().cast::<TOKEN_USER>());
        EqualSid(a.User.Sid, b.User.Sid) != 0
    }
}

pub(crate) fn my_user() -> io::Result<Vec<u64>> {
    // SAFETY: the pseudo handle of the current process needs no closing.
    process_user(unsafe { GetCurrentProcess() }).ok_or_else(io::Error::last_os_error)
}

/// The security descriptor of the pipe: owned by this user (an elevated
/// process would otherwise own it as Administrators, and callers check the
/// owner), all access for this user, and no one else. `D:P` stops it
/// inheriting anything from a parent.
pub(crate) struct Descriptor(*mut c_void);

// SAFETY: it is plain memory that `LocalFree` releases, and never changes.
unsafe impl Send for Descriptor {}
unsafe impl Sync for Descriptor {}

impl Descriptor {
    pub(crate) fn for_me() -> io::Result<Descriptor> {
        let user = my_user()?;
        let mut text: *mut u16 = std::ptr::null_mut();
        // SAFETY: the SID is inside `user`, and `text` is a `LocalAlloc`ed string.
        if unsafe { ConvertSidToStringSidW((*(user.as_ptr().cast::<TOKEN_USER>())).User.Sid, &mut text) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let sid = unsafe {
            let mut len = 0;
            while *text.add(len) != 0 {
                len += 1;
            }
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            LocalFree(text.cast());
            sid
        };
        let sddl = wide(format!("O:{sid}D:P(A;;GA;;;{sid})"));
        let mut sd: *mut c_void = std::ptr::null_mut();
        // SAFETY: `sddl` is NUL-ended, and `sd` is a `LocalAlloc`ed descriptor.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Descriptor(sd))
    }

    pub(crate) fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0,
            bInheritHandle: 0,
        }
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by the conversion call, freed once.
        unsafe { LocalFree(self.0) };
    }
}

// ----------------------------------------------------------------- caller

/// A connection from the caller's side. A pipe opened for overlapped I/O so
/// a read or a write can run out of time, which a plain file cannot do.
pub struct Client {
    handle: OwnedHandle,
    read_ms: AtomicU64,
    write_ms: AtomicU64,
}

fn ms(limit: Option<Duration>) -> u64 {
    // Zero is "no limit", so a limit shorter than a millisecond is one.
    limit.map_or(0, |d| (d.as_millis() as u64).max(1))
}

/// Open the pipe that belongs to `path`, and refuse it unless this user owns
/// it.
pub fn connect(path: &Path) -> io::Result<Client> {
    let name = wide(read_pipe_name(path)?);
    let give_up = Instant::now() + BUSY_FOR;
    let handle = loop {
        // SAFETY: `name` is NUL-ended. Anonymous impersonation: the daemon
        // learns nothing of this process's identity beyond its pid.
        let h = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
                std::ptr::null_mut(),
            )
        };
        if h != INVALID_HANDLE_VALUE {
            // SAFETY: just opened, owned from here.
            break unsafe { OwnedHandle::from_raw_handle(h as RawHandle) };
        }
        let err = unsafe { GetLastError() };
        // Every instance is taken. Another caller can win the one that frees
        // up, so wait and try again until the time is out.
        let left = give_up.saturating_duration_since(Instant::now());
        if err == ERROR_PIPE_BUSY && !left.is_zero() {
            // SAFETY: `name` is NUL-ended.
            unsafe { WaitNamedPipeW(name.as_ptr(), left.as_millis().clamp(1, 500) as u32) };
            continue;
        }
        return Err(io::Error::from_raw_os_error(err as i32));
    };
    check_owner(&handle)?;
    Ok(Client {
        handle,
        read_ms: AtomicU64::new(0),
        write_ms: AtomicU64::new(0),
    })
}

/// The pipe must be owned by this user. A pipe made by someone else would
/// otherwise be handed the bots' requests. (The owner, not the server's pid:
/// the pid can be reused, and an elevated daemon's token cannot be read.)
fn check_owner(handle: &OwnedHandle) -> io::Result<()> {
    let denied = |why: &str| io::Error::new(io::ErrorKind::PermissionDenied, format!("not talking to this user's daemon: {why}"));
    let mut owner: *mut c_void = std::ptr::null_mut();
    let mut sd: *mut c_void = std::ptr::null_mut();
    // SAFETY: the handle is an open pipe; `owner` points into `sd`, which is
    // freed below.
    let rc = unsafe {
        GetSecurityInfo(
            handle.as_raw_handle() as HANDLE,
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    if rc != 0 || owner.is_null() {
        return Err(denied("the pipe's owner cannot be read"));
    }
    let mine = my_user();
    // SAFETY: both SIDs are valid; `mine` lives through the call.
    let same = mine.map(|me| unsafe { EqualSid(owner, (*(me.as_ptr().cast::<TOKEN_USER>())).User.Sid) != 0 });
    // SAFETY: allocated by `GetSecurityInfo`, freed once.
    unsafe { LocalFree(sd) };
    match same {
        Ok(true) => Ok(()),
        Ok(false) => Err(denied("it belongs to another user")),
        Err(err) => Err(err),
    }
}

/// One overlapped call with a time limit: `start` begins it, and this waits
/// for it, cancelling it when the time runs out.
pub(crate) fn run(handle: &OwnedHandle, limit_ms: u64, start: impl FnOnce(*mut OVERLAPPED) -> i32) -> io::Result<usize> {
    let raw = handle.as_raw_handle() as HANDLE;
    // SAFETY: a manual-reset, unsignalled event, closed below.
    let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    if event.is_null() {
        return Err(io::Error::last_os_error());
    }
    let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
    ov.hEvent = event;
    let result = (|| {
        if start(&mut ov) == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_IO_PENDING {
                return Err(err);
            }
            let wait = if limit_ms == 0 { INFINITE } else { limit_ms.min(u64::from(u32::MAX - 1)) as u32 };
            // SAFETY: the event is open.
            let state = unsafe { WaitForSingleObject(event, wait) };
            if state == WAIT_TIMEOUT {
                // SAFETY: `ov` is the call still in flight. It must be done
                // with before `ov` goes away, so wait for the cancel to land.
                unsafe { CancelIoEx(raw, &ov) };
                let mut n = 0;
                // The call can finish between the wait and the cancel, and
                // then its bytes are real: dropping them would cut a line.
                if unsafe { GetOverlappedResult(raw, &ov, &mut n, 1) } != 0 {
                    return Ok(n as usize);
                }
                let err = unsafe { GetLastError() };
                return Err(if err == ERROR_OPERATION_ABORTED { WAIT_TIMEOUT } else { err });
            }
            if state != WAIT_OBJECT_0 {
                unsafe { CancelIoEx(raw, &ov) };
                let mut n = 0;
                unsafe { GetOverlappedResult(raw, &ov, &mut n, 1) };
                return Err(unsafe { GetLastError() });
            }
        }
        let mut n = 0u32;
        // SAFETY: the call is complete, so this only reads its result.
        if unsafe { GetOverlappedResult(raw, &ov, &mut n, 0) } == 0 {
            return Err(unsafe { GetLastError() });
        }
        Ok(n as usize)
    })();
    // SAFETY: opened above.
    unsafe { CloseHandle(event) };
    result.map_err(|err| {
        if err == WAIT_TIMEOUT {
            io::Error::new(io::ErrorKind::TimedOut, "the daemon did not answer in time")
        } else if err == ERROR_OPERATION_ABORTED {
            io::Error::new(io::ErrorKind::TimedOut, "the call was cancelled")
        } else {
            io::Error::from_raw_os_error(err as i32)
        }
    })
}

impl Client {
    pub fn set_read_timeout(&self, limit: Option<Duration>) -> io::Result<()> {
        self.read_ms.store(ms(limit), Ordering::Relaxed);
        Ok(())
    }

    pub fn set_write_timeout(&self, limit: Option<Duration>) -> io::Result<()> {
        self.write_ms.store(ms(limit), Ordering::Relaxed);
        Ok(())
    }

    /// A pipe has no half-close, so "I will write no more" is an empty line,
    /// which the daemon reads as the caller leaving. Reading stays open.
    pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        if how == Shutdown::Read {
            return Ok(());
        }
        let raw = self.handle.as_raw_handle() as HANDLE;
        let line = b"\n";
        run(&self.handle, self.write_ms.load(Ordering::Relaxed), |ov| {
            // SAFETY: the byte outlives the call, which `run` finishes.
            unsafe { WriteFile(raw, line.as_ptr().cast(), 1, std::ptr::null_mut(), ov) }
        })
        .map(|_| ())
    }
}

impl Read for Client {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let raw = self.handle.as_raw_handle() as HANDLE;
        let len = buf.len().min(u32::MAX as usize) as u32;
        let ptr = buf.as_mut_ptr();
        let got = run(&self.handle, self.read_ms.load(Ordering::Relaxed), |ov| {
            // SAFETY: `ptr` is `len` bytes that outlive the call, which
            // `run` finishes or cancels before it returns.
            unsafe { ReadFile(raw, ptr.cast(), len, std::ptr::null_mut(), ov) }
        });
        match got {
            // The daemon closed its end: the end of the stream.
            Err(err) if matches!(err.raw_os_error(), Some(e) if e as u32 == ERROR_BROKEN_PIPE || e as u32 == ERROR_PIPE_NOT_CONNECTED) => Ok(0),
            other => other,
        }
    }
}

impl Write for Client {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let raw = self.handle.as_raw_handle() as HANDLE;
        let len = buf.len().min(u32::MAX as usize) as u32;
        let ptr = buf.as_ptr();
        let sent = run(&self.handle, self.write_ms.load(Ordering::Relaxed), |ov| {
            // SAFETY: as for the read.
            unsafe { WriteFile(raw, ptr.cast(), len, std::ptr::null_mut(), ov) }
        });
        sent.map_err(|err| match err.raw_os_error() {
            Some(e) if e as u32 == ERROR_NO_DATA || e as u32 == ERROR_BROKEN_PIPE => {
                io::Error::new(io::ErrorKind::BrokenPipe, err)
            }
            _ => err,
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        // A pipe write is complete when the call returns.
        Ok(())
    }
}

// ----------------------------------------------------------------- daemon

/// One connection the daemon accepted.
pub struct Conn {
    pipe: NamedPipeServer,
    /// When it was accepted (`sys::job::now`): a process that began after
    /// this is not the one that connected.
    accepted: u64,
}

impl Conn {
    pub fn into_split(self) -> (tokio::io::ReadHalf<Conn>, WriteHalf) {
        tokio::io::split(self)
    }
}

pub type WriteHalf = tokio::io::WriteHalf<Conn>;

impl AsyncRead for Conn {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.pipe).poll_read(cx, buf)
    }
}

impl AsyncWrite for Conn {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.pipe).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.pipe).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.pipe).poll_shutdown(cx)
    }
}

/// The process on the other end of `conn`.
///
/// The caller may have connected, passed the pipe on and gone, and its pid
/// been given to a new process. A process that began after the connection is
/// not the caller: nobody is named, and nobody is read only. When that
/// happens, or the call itself fails, `miss` names the OS error or the two
/// times. The pid is still none, so the text does not let anyone through.
pub fn peer_pid(conn: &Conn) -> super::Peer {
    let mut pid = 0u32;
    // SAFETY: the handle is an open, connected pipe, and `pid` is written.
    let ok = unsafe { GetNamedPipeClientProcessId(conn.pipe.as_raw_handle() as HANDLE, &mut pid) };
    if ok == 0 {
        // SAFETY: this is the error of the call above, read before anything
        // else replaces it.
        let err = unsafe { GetLastError() };
        return super::Peer {
            pid: None,
            miss: Some(format!("no peer pid: GetNamedPipeClientProcessId failed (os error {err})")),
        };
    }
    match super::super::job::start_time_os(pid) {
        Ok(began) if began <= conn.accepted => super::Peer { pid: Some(pid as i32), miss: None },
        Ok(began) => super::Peer {
            pid: None,
            miss: Some(format!(
                "no peer pid: process {pid} began at {began}, after the connection at {}",
                conn.accepted
            )),
        },
        Err(err) => super::Peer {
            pid: None,
            miss: Some(format!("no peer pid: process {pid} start time unreadable (os error {err})")),
        },
    }
}

/// What the daemon takes connections from.
pub struct Listener {
    name: String,
    descriptor: Descriptor,
    /// The instance waiting for the next caller. Always one, so the name
    /// never has none and a caller never finds the pipe missing.
    next: tokio::sync::Mutex<NamedPipeServer>,
}

fn make(name: &str, descriptor: &Descriptor, first: bool) -> io::Result<NamedPipeServer> {
    let mut attrs = descriptor.attributes();
    let mut options = ServerOptions::new();
    options.first_pipe_instance(first).reject_remote_clients(true);
    // SAFETY: `attrs` points at a descriptor that `descriptor` keeps alive
    // for the call, which copies it.
    unsafe { options.create_with_security_attributes_raw(name, (&mut attrs as *mut SECURITY_ATTRIBUTES).cast()) }
}

impl Listener {
    /// Make the pipe and write its name to the file at `path`. Fails with
    /// `AddrInUse` when the file is already there, like a bind on a Unix
    /// socket.
    pub fn bind(path: impl AsRef<Path>) -> io::Result<Listener> {
        let path = path.as_ref();
        let name = fresh_pipe_name();
        let descriptor = Descriptor::for_me()?;
        let server = make(&name, &descriptor, true)?;
        // Whole or not there: written beside, then linked into place, so a
        // caller never reads half a name.
        let part = path.with_extension(format!("part{}", std::process::id()));
        std::fs::write(&part, &name)?;
        let linked = std::fs::hard_link(&part, path);
        let _ = std::fs::remove_file(&part);
        linked.map_err(|err| {
            if err.kind() == io::ErrorKind::AlreadyExists {
                io::Error::new(io::ErrorKind::AddrInUse, format!("{} is taken", path.display()))
            } else {
                err
            }
        })?;
        Ok(Listener {
            name,
            descriptor,
            next: tokio::sync::Mutex::new(server),
        })
    }

    /// The address half of the pair is only there to match the socket's.
    pub async fn accept(&self) -> io::Result<(Conn, ())> {
        let mut next = self.next.lock().await;
        let accepted;
        // Cancel-safe: dropped before it completes, the instance stays here.
        if let Err(err) = next.connect().await {
            // A failed instance would fail every accept after it.
            *next = make(&self.name, &self.descriptor, false)?;
            return Err(err);
        }
        accepted = super::super::job::now();
        let replacement = make(&self.name, &self.descriptor, false)?;
        Ok((Conn { pipe: std::mem::replace(&mut *next, replacement), accepted }, ()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    /// A folder of its own per test, so each gets its own pipe name.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new() -> Dir {
            static N: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!("crew-pipe-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn socket_in(dir: &Dir) -> std::path::PathBuf {
        dir.0.join("crew.sock")
    }

    #[test]
    fn every_daemon_gets_a_name_of_its_own() {
        let (a, b) = (fresh_pipe_name(), fresh_pipe_name());
        assert_ne!(a, b);
        assert!(a.starts_with(r"\\.\pipe\crew-") && a.len() == r"\\.\pipe\crew-".len() + 32);
    }

    #[test]
    fn a_marker_that_is_not_a_pipe_name_finds_no_daemon() {
        let dir = Dir::new();
        let path = socket_in(&dir);
        for text in ["", "crew", r"\\.\pipe\other-1", "\n"] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(read_pipe_name(&path).unwrap_err().kind(), io::ErrorKind::NotFound, "{text:?}");
        }
        assert_eq!(connect(&dir.0.join("none")).err().unwrap().kind(), io::ErrorKind::NotFound);
    }

    #[tokio::test]
    async fn a_marker_naming_a_pipe_nobody_serves_is_stale() {
        let dir = Dir::new();
        let path = socket_in(&dir);
        std::fs::write(&path, fresh_pipe_name()).unwrap();
        assert_eq!(connect(&path).err().unwrap().kind(), io::ErrorKind::NotFound);
    }

    #[tokio::test]
    async fn leaving_is_an_empty_line_the_daemon_reads() {
        let dir = Dir::new();
        let path = socket_in(&dir);
        let listener = Listener::bind(&path).unwrap();
        let caller = std::thread::spawn({
            let path = path.clone();
            move || {
                let c = connect(&path).unwrap();
                c.shutdown(Shutdown::Write).unwrap();
                c
            }
        });
        let (conn, ()) = listener.accept().await.unwrap();
        let (read, _write) = conn.into_split();
        let mut line = String::new();
        BufReader::new(read).read_line(&mut line).await.unwrap();
        assert_eq!(line, "\n");
        drop(caller.join().unwrap());
    }

    #[tokio::test]
    async fn a_line_goes_both_ways_and_the_caller_is_this_process() {
        let dir = Dir::new();
        let path = socket_in(&dir);
        let listener = Listener::bind(&path).unwrap();
        assert!(path.exists(), "bind leaves the file the rest of Crew looks for");
        let caller = std::thread::spawn({
            let path = path.clone();
            move || {
                let mut c = connect(&path).unwrap();
                c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                c.write_all(b"ping\n").unwrap();
                let mut back = [0u8; 5];
                let mut got = 0;
                while got < back.len() {
                    got += c.read(&mut back[got..]).unwrap();
                }
                back
            }
        });
        let (conn, ()) = listener.accept().await.unwrap();
        let seen = peer_pid(&conn);
        assert_eq!(seen.pid, Some(std::process::id() as i32), "{:?}", seen.miss);
        assert!(seen.miss.is_none());
        let (read, mut write) = conn.into_split();
        let mut line = String::new();
        BufReader::new(read).read_line(&mut line).await.unwrap();
        assert_eq!(line, "ping\n");
        write.write_all(b"pong\n").await.unwrap();
        assert_eq!(&caller.join().unwrap(), b"pong\n");
    }

    /// A pid that belongs to a process created after the accept is not the
    /// caller. The log says the two times; the pid stays none.
    #[tokio::test]
    async fn a_process_newer_than_the_connection_is_not_named() {
        let dir = Dir::new();
        let path = socket_in(&dir);
        let listener = Listener::bind(&path).unwrap();
        let caller = std::thread::spawn({
            let path = path.clone();
            move || {
                let mut c = connect(&path).unwrap();
                c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                c.write_all(b"ping\n").unwrap();
                let mut back = [0u8; 5];
                let mut got = 0;
                while got < back.len() {
                    got += c.read(&mut back[got..]).unwrap();
                }
                back
            }
        });
        let (mut conn, ()) = listener.accept().await.unwrap();
        conn.accepted = 0;
        let seen = peer_pid(&conn);
        assert_eq!(seen.pid, None);
        let miss = seen.miss.expect("a none names why");
        assert!(
            miss.contains("began at") && miss.contains("after the connection at 0"),
            "{miss}"
        );
        let (read, mut write) = conn.into_split();
        let mut line = String::new();
        BufReader::new(read).read_line(&mut line).await.unwrap();
        write.write_all(b"pong\n").await.unwrap();
        assert_eq!(&caller.join().unwrap(), b"pong\n");
    }

    /// A process that has just started and connects at once is still the
    /// caller. Once is not enough: the gap is about one system tick, so the
    /// check is repeated.
    #[tokio::test]
    async fn a_process_that_just_started_is_still_the_caller() {
        if std::env::var("CREW_PIPE_CHILD").is_ok() {
            let path = std::env::var("CREW_PIPE_PATH").expect("path");
            let mut c = connect(Path::new(&path)).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
            c.write_all(b"ping\n").unwrap();
            let mut back = [0u8; 5];
            let mut got = 0;
            while got < back.len() {
                got += c.read(&mut back[got..]).unwrap();
            }
            assert_eq!(&back, b"pong\n");
            return;
        }

        let dir = Dir::new();
        let path = socket_in(&dir);
        let listener = Listener::bind(&path).unwrap();
        for i in 0..8 {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg("sys::ipc::windows::tests::a_process_that_just_started_is_still_the_caller")
                .env("CREW_PIPE_CHILD", "1")
                .env("CREW_PIPE_PATH", &path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let pid = child.id();
            let accepted = tokio::time::timeout(Duration::from_secs(60), listener.accept()).await;
            let (conn, ()) = accepted.unwrap_or_else(|_| panic!("run {i}: the child did not connect")).unwrap();
            let seen = peer_pid(&conn);
            let (read, mut write) = conn.into_split();
            let mut line = String::new();
            BufReader::new(read).read_line(&mut line).await.unwrap();
            write.write_all(b"pong\n").await.unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(
                out.status.success(),
                "run {i}: child {} {}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
            );
            assert_eq!(seen.pid, Some(pid as i32), "run {i}: {:?}", seen.miss);
            assert!(seen.miss.is_none(), "run {i}");
            assert_eq!(line, "ping\n", "run {i}");
        }
    }

    #[tokio::test]
    async fn a_second_daemon_cannot_take_the_name() {
        let dir = Dir::new();
        let path = socket_in(&dir);
        let _first = Listener::bind(&path).unwrap();
        let err = Listener::bind(&path).err().expect("second bind");
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse);
    }

    #[tokio::test]
    async fn several_callers_in_a_row_all_get_in() {
        let dir = Dir::new();
        let path = socket_in(&dir);
        let listener = Listener::bind(&path).unwrap();
        let callers: Vec<_> = (0..5)
            .map(|_| {
                let path = path.clone();
                std::thread::spawn(move || connect(&path).map(|_| ()).is_ok())
            })
            .collect();
        for _ in 0..5 {
            listener.accept().await.unwrap();
        }
        for c in callers {
            assert!(c.join().unwrap());
        }
    }

    #[tokio::test]
    async fn a_silent_daemon_runs_the_read_out_of_time() {
        let dir = Dir::new();
        let path = socket_in(&dir);
        let listener = Listener::bind(&path).unwrap();
        let caller = std::thread::spawn({
            let path = path.clone();
            move || {
                let mut c = connect(&path).unwrap();
                c.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
                let mut b = [0u8; 1];
                c.read(&mut b).unwrap_err().kind()
            }
        });
        let (_conn, ()) = listener.accept().await.unwrap();
        assert_eq!(caller.join().unwrap(), io::ErrorKind::TimedOut);
    }

    #[tokio::test]
    async fn the_end_of_the_daemon_is_the_end_of_the_stream() {
        let dir = Dir::new();
        let path = socket_in(&dir);
        let listener = Listener::bind(&path).unwrap();
        let caller = std::thread::spawn({
            let path = path.clone();
            move || {
                let mut c = connect(&path).unwrap();
                c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                let mut b = [0u8; 1];
                c.read(&mut b).unwrap()
            }
        });
        let (conn, ()) = listener.accept().await.unwrap();
        drop(conn);
        // The runtime has to keep running while the caller waits: closing the
        // pipe finishes when the cancelled read it had pending is handled.
        let end = tokio::task::spawn_blocking(move || caller.join().unwrap()).await.unwrap();
        assert_eq!(end, 0);
    }

    /// The pipe's DACL names this user and no one else.
    #[tokio::test]
    async fn the_pipe_is_open_to_this_user_only() {
        use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
        use windows_sys::Win32::Security::{GetAclInformation, AclSizeInformation, ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION};
        let dir = Dir::new();
        let path = socket_in(&dir);
        let _listener = Listener::bind(&path).unwrap();
        let client = connect(&path).unwrap();
        let mut acl = std::ptr::null_mut();
        let mut sd = std::ptr::null_mut();
        // SAFETY: the handle is an open pipe; `acl` points into `sd`.
        let rc = unsafe {
            GetSecurityInfo(
                client.handle.as_raw_handle() as HANDLE,
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut acl,
                std::ptr::null_mut(),
                &mut sd,
            )
        };
        assert_eq!(rc, 0);
        let mut info: ACL_SIZE_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            GetAclInformation(acl, (&mut info as *mut ACL_SIZE_INFORMATION).cast(), std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32, AclSizeInformation)
        };
        assert_ne!(ok, 0);
        assert_eq!(info.AceCount, 1, "one entry: this user");
        unsafe { LocalFree(sd) };
        // The owner is this user too, which is what `connect` checked.
        check_owner(&client.handle).unwrap();
    }
}
