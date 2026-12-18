//! The daemon's named pipe.
//!
//! What this keeps the same as the Unix socket, and where it cannot:
//!
//! * One name per `CREW_HOME`: `\\.\pipe\crew-<hash of the path>`.
//! * Only the user who runs the daemon can open it. The pipe is made with a
//!   DACL that names that user's SID and nobody else (not even Administrators
//!   or `Everyone`, which the default pipe DACL lets read), and it refuses
//!   clients on other machines.
//! * Only one daemon owns the name: the first instance is created with
//!   `FILE_FLAG_FIRST_PIPE_INSTANCE`, so a second `bind` fails.
//! * A client checks who owns the other end before it sends anything. Another
//!   user's program could have made a pipe of the same name first, and the
//!   daemon's requests carry bots' words and secrets.
//! * `bind` also writes a small file at the socket's path, so `paths.rs`'s
//!   "does it exist", "is it stale" and "is it still the one I bound" (the
//!   file's id) work unchanged. A pipe has no file of its own to ask.
//! * A pipe cannot be half-closed: `Client::shutdown` does nothing, and the
//!   daemon hears that a caller left when the caller's end closes.

use std::ffi::{c_void, OsStr};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA,
    ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY, ERROR_PIPE_NOT_CONNECTED, HANDLE, INVALID_HANDLE_VALUE,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    GetNamedPipeClientProcessId, GetNamedPipeServerProcessId, WaitNamedPipeW,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenProcess, OpenProcessToken, WaitForSingleObject, INFINITE,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

/// Open the pipe so its owner cannot act as this user (`SECURITY_ANONYMOUS`
/// is 0; the flag says the level was chosen on purpose).
const SECURITY_SQOS_PRESENT: u32 = 0x0010_0000;
const SECURITY_ANONYMOUS: u32 = 0;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
/// How long a caller waits for a pipe that has no free instance (the daemon
/// is between one accept and the next) before giving up.
const BUSY_WAIT_MS: u32 = 2000;

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// `\\.\pipe\crew-<hash>` for the socket path `path`. The same path always
/// gives the same name, and two `CREW_HOME`s never share one.
pub(crate) fn pipe_name(path: &Path) -> String {
    // FNV-1a over the path as Windows compares it (case does not matter).
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let text = path.to_string_lossy().to_lowercase().replace('/', "\\");
    for b in text.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!(r"\\.\pipe\crew-{hash:016x}")
}

// ---------------------------------------------------------------- identity

/// The user's token, as bytes laid out as `TOKEN_USER`.
fn token_user(token: HANDLE) -> Option<Vec<u8>> {
    let mut needed = 0u32;
    // SAFETY: the first call only asks for the size.
    unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed) };
    if needed == 0 {
        return None;
    }
    let mut buf = vec![0u8; needed as usize];
    // SAFETY: `buf` is `needed` bytes, which the call said it writes.
    let ok = unsafe { GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), needed, &mut needed) };
    (ok != 0).then_some(buf)
}

/// The SID of the user a process runs as, or `None` when its token cannot be
/// read (another user's process, a protected one, a higher integrity level).
fn process_user(process: HANDLE) -> Option<Vec<u8>> {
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

fn same_sid(a: &[u8], b: &[u8]) -> bool {
    // SAFETY: both buffers came from `token_user`, so each starts with a
    // `TOKEN_USER` whose SID points into the same buffer.
    unsafe {
        let a = &*(a.as_ptr().cast::<TOKEN_USER>());
        let b = &*(b.as_ptr().cast::<TOKEN_USER>());
        EqualSid(a.User.Sid, b.User.Sid) != 0
    }
}

fn my_user() -> io::Result<Vec<u8>> {
    // SAFETY: the pseudo handle of the current process needs no closing.
    process_user(unsafe { GetCurrentProcess() }).ok_or_else(io::Error::last_os_error)
}

/// The security descriptor of the pipe: this user, all access, and no one
/// else. `D:P` stops it inheriting anything from a parent.
struct Descriptor(*mut c_void);

// SAFETY: it is plain memory that `LocalFree` releases, and never changes.
unsafe impl Send for Descriptor {}
unsafe impl Sync for Descriptor {}

impl Descriptor {
    fn for_me() -> io::Result<Descriptor> {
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
        let sddl = wide(format!("D:P(A;;GA;;;{sid})"));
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

    fn attributes(&self) -> SECURITY_ATTRIBUTES {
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

/// Open the pipe that belongs to `path`, and refuse it unless the program on
/// the other end is run by this user.
pub fn connect(path: &Path) -> io::Result<Client> {
    let name = wide(pipe_name(path));
    let mut waited = false;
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
        if err == ERROR_PIPE_BUSY && !waited {
            waited = true;
            // SAFETY: `name` is NUL-ended.
            unsafe { WaitNamedPipeW(name.as_ptr(), BUSY_WAIT_MS) };
            continue;
        }
        return Err(io::Error::from_raw_os_error(err as i32));
    };
    check_server(&handle)?;
    Ok(Client {
        handle,
        read_ms: AtomicU64::new(0),
        write_ms: AtomicU64::new(0),
    })
}

/// The pipe's owner must be this user. A pipe of the same name made first by
/// someone else would otherwise be handed the bots' requests.
fn check_server(handle: &OwnedHandle) -> io::Result<()> {
    let denied = |why: &str| io::Error::new(io::ErrorKind::PermissionDenied, format!("not talking to this user's daemon: {why}"));
    let mut pid = 0u32;
    // SAFETY: the handle is an open pipe, and `pid` is written.
    if unsafe { GetNamedPipeServerProcessId(handle.as_raw_handle() as HANDLE, &mut pid) } == 0 {
        return Err(denied("the pipe's owner is unknown"));
    }
    // SAFETY: opens a handle that is closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(denied("its process cannot be opened"));
    }
    let theirs = process_user(process);
    // SAFETY: opened above.
    unsafe { CloseHandle(process) };
    let theirs = theirs.ok_or_else(|| denied("its user cannot be read"))?;
    if same_sid(&theirs, &my_user()?) {
        Ok(())
    } else {
        Err(denied("it belongs to another user"))
    }
}

/// One overlapped call with a time limit: `start` begins it, and this waits
/// for it, cancelling it when the time runs out.
fn run(handle: &OwnedHandle, limit_ms: u64, start: impl FnOnce(*mut OVERLAPPED) -> i32) -> io::Result<usize> {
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
                unsafe { GetOverlappedResult(raw, &ov, &mut n, 1) };
                return Err(WAIT_TIMEOUT);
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

    /// A pipe has no half-close; the daemon hears of the end when this
    /// `Client` is dropped.
    pub fn shutdown(&self, _how: Shutdown) -> io::Result<()> {
        Ok(())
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
pub struct Conn(NamedPipeServer);

impl Conn {
    pub fn into_split(self) -> (tokio::io::ReadHalf<Conn>, WriteHalf) {
        tokio::io::split(self)
    }
}

pub type WriteHalf = tokio::io::WriteHalf<Conn>;

impl AsyncRead for Conn {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl AsyncWrite for Conn {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

/// The process on the other end of `conn`.
pub fn peer_pid(conn: &Conn) -> Option<i32> {
    let mut pid = 0u32;
    // SAFETY: the handle is an open, connected pipe, and `pid` is written.
    let ok = unsafe { GetNamedPipeClientProcessId(conn.0.as_raw_handle() as HANDLE, &mut pid) };
    (ok != 0).then_some(pid as i32)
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
    /// Take the pipe's name and write the file at `path`. Fails with
    /// `AddrInUse` when a daemon already has the name or the file exists,
    /// like a bind on a Unix socket.
    pub fn bind(path: impl AsRef<Path>) -> io::Result<Listener> {
        let path = path.as_ref();
        let name = pipe_name(path);
        let descriptor = Descriptor::for_me()?;
        let server = make(&name, &descriptor, true).map_err(|err| {
            // A second first instance is refused as "access denied".
            if err.kind() == io::ErrorKind::PermissionDenied {
                io::Error::new(io::ErrorKind::AddrInUse, format!("{name} is taken: {err}"))
            } else {
                err
            }
        })?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?
            .write_all(std::process::id().to_string().as_bytes())?;
        Ok(Listener {
            name,
            descriptor,
            next: tokio::sync::Mutex::new(server),
        })
    }

    /// The address half of the pair is only there to match the socket's.
    pub async fn accept(&self) -> io::Result<(Conn, ())> {
        let mut next = self.next.lock().await;
        // Cancel-safe: dropped before it completes, the instance stays here.
        next.connect().await?;
        let replacement = make(&self.name, &self.descriptor, false)?;
        Ok((Conn(std::mem::replace(&mut *next, replacement)), ()))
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
    fn a_name_belongs_to_one_path() {
        let a = pipe_name(Path::new(r"C:\Users\a\crew\crew.sock"));
        assert_eq!(a, pipe_name(Path::new(r"c:\users\a\crew\crew.sock")));
        assert_ne!(a, pipe_name(Path::new(r"C:\Users\b\crew\crew.sock")));
        assert!(a.starts_with(r"\\.\pipe\crew-"));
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
        assert_eq!(peer_pid(&conn), Some(std::process::id() as i32));
        let (read, mut write) = conn.into_split();
        let mut line = String::new();
        BufReader::new(read).read_line(&mut line).await.unwrap();
        assert_eq!(line, "ping\n");
        write.write_all(b"pong\n").await.unwrap();
        assert_eq!(&caller.join().unwrap(), b"pong\n");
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
    }
}
