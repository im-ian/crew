//! Giving a Windows child a credential.
//!
//! On a Unix system the daemon hands a helper its credential as an open file
//! with a number (`proc::feed_files`). A Windows child cannot be given a file
//! by number without an inherited handle, and every handle the daemon makes
//! inheritable is open, for a moment, to any other program it starts. So the
//! credential goes through a pipe the child finds by name instead:
//!
//! * One pipe per file: `\\.\pipe\crew-feed-<128 random bits>`, named to the
//!   child in `CREW_FEED_<number>`. The name is only in the child's
//!   environment.
//! * Only this user can open it (the daemon's pipe descriptor: this user's
//!   SID and nobody else), and no client from another machine.
//! * It serves **one** connection, and only if the program that connected is
//!   the child or something the child started (the chain of parents from the
//!   client, each link checked as in `caller_windows`, reaches the child).
//!   Anyone else who connects first is turned away and the pipe is closed:
//!   the credential is not given again.
//!
//!   This keeps out a program that stumbles on the pipe, not a bot that sets
//!   out to read it: the same user can name any of its processes as the
//!   parent of a new one, or read the name from the child's memory. Nothing
//!   that keeps a secret from the same user holds on Windows until bots run
//!   under another token (see `caller_windows`).
//! * Nothing is given after the child has exited, or after a minute.
//! * Standard input (file 0) is the child's own anonymous pipe, which is
//!   written after the child starts.

use std::io::{self, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::Storage::FileSystem::{
    FlushFileBuffers, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_OUTBOUND,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use zeroize::Zeroizing;

use super::ipc::windows::{run, wide, Descriptor};

/// How long a pipe waits for the child to come and read.
const WAIT: Duration = Duration::from_secs(60);
const ERROR_PIPE_CONNECTED: i32 = 535;

/// What `feed_files` made and `after_spawn` finishes.
pub struct Feeder {
    stdin: Option<Zeroizing<Vec<u8>>>,
    pipes: Vec<(OwnedHandle, Zeroizing<Vec<u8>>)>,
    /// Where each pipe is, for tests.
    #[cfg(test)]
    names: Vec<(i32, String)>,
}

/// A name for a new pipe that nobody else can know in advance.
fn fresh_name() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(format!("no random bytes from the system: {e}")))?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!(r"\\.\pipe\crew-feed-{hex}"))
}

fn make(name: &str, descriptor: &Descriptor, size: usize) -> io::Result<OwnedHandle> {
    let mut attrs = descriptor.attributes();
    let wide_name = wide(name);
    // SAFETY: `wide_name` is NUL-ended and `attrs` points at a descriptor
    // that `descriptor` keeps alive; the call copies it.
    let handle = unsafe {
        CreateNamedPipeW(
            wide_name.as_ptr(),
            PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            size.max(512) as u32,
            0,
            0,
            &mut attrs,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a handle just made, owned from here.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle as _) })
}

/// Make a pipe for each file but 0 and name it to the child. Nothing is
/// served until `after_spawn`.
pub fn prepare(cmd: &mut Command, feed: Vec<(i32, Zeroizing<Vec<u8>>)>) -> io::Result<Feeder> {
    let mut feeder = Feeder {
        stdin: None,
        pipes: Vec::new(),
        #[cfg(test)]
        names: Vec::new(),
    };
    if feed.is_empty() {
        return Ok(feeder);
    }
    let descriptor = Descriptor::for_me()?;
    for (target, bytes) in feed {
        if target == 0 {
            cmd.stdin(Stdio::piped());
            feeder.stdin = Some(bytes);
            continue;
        }
        let name = fresh_name()?;
        let pipe = make(&name, &descriptor, bytes.len())?;
        cmd.env(format!("CREW_FEED_{target}"), &name);
        #[cfg(test)]
        feeder.names.push((target, name));
        feeder.pipes.push((pipe, bytes));
    }
    Ok(feeder)
}

impl Feeder {
    /// Start giving once the child is running. Each pipe is served on a
    /// thread of its own; they end on their own.
    pub fn after_spawn(self, child: &mut Child) -> io::Result<()> {
        let pid = child.id();
        if let Some(bytes) = self.stdin {
            if let Some(mut stdin) = child.stdin.take() {
                std::thread::spawn(move || {
                    let _ = stdin.write_all(&bytes);
                });
            }
        }
        let began = super::job::start_time(pid);
        for (pipe, bytes) in self.pipes {
            std::thread::spawn(move || serve(pipe, bytes, pid, began));
        }
        Ok(())
    }

    #[cfg(test)]
    fn name_of(&self, target: i32) -> Option<String> {
        self.names.iter().find(|(t, _)| *t == target).map(|(_, n)| n.clone())
    }
}

/// Whether the process `pid` is gone.
fn exited(pid: u32) -> bool {
    // SAFETY: the handle is closed before returning.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if process.is_null() {
            return true;
        }
        let state = WaitForSingleObject(process, 0);
        CloseHandle(process);
        state == WAIT_OBJECT_0
    }
}

/// Whether `client` is the child or something the child started.
fn from_the_child(client: u32, child: u32, began: Option<u64>) -> bool {
    let Some(began) = began else { return false };
    crate::caller::chain(client).iter().any(|(pid, start)| *pid == child && *start == began)
}

fn serve(pipe: OwnedHandle, bytes: Zeroizing<Vec<u8>>, child: u32, began: Option<u64>) {
    let handle = pipe.as_raw_handle() as HANDLE;
    let deadline = Instant::now() + WAIT;
    loop {
        // SAFETY: the call is started on an open pipe with the overlapped
        // record `run` gives it.
        match run(&pipe, 200, |ov| unsafe { ConnectNamedPipe(handle, ov) }) {
            Ok(_) => break,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_CONNECTED) => break,
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                if Instant::now() >= deadline || exited(child) {
                    return;
                }
            }
            Err(_) => return,
        }
    }
    let mut client = 0u32;
    // SAFETY: a connected pipe, and `client` is written.
    let known = unsafe { GetNamedPipeClientProcessId(handle, &mut client) } != 0;
    if !(known && from_the_child(client, child, began)) {
        // Someone else got there first. The pipe is not offered again.
        unsafe { DisconnectNamedPipe(handle) };
        return;
    }
    let mut done = 0;
    while done < bytes.len() {
        let rest = &bytes[done..];
        // SAFETY: `rest` outlives the call, which `run` waits out.
        let wrote = run(&pipe, 5_000, |ov| unsafe {
            WriteFile(handle, rest.as_ptr(), rest.len() as u32, std::ptr::null_mut(), ov)
        });
        match wrote {
            Ok(0) | Err(_) => break,
            Ok(n) => done += n,
        }
    }
    // The credential is not kept in this process while the flush waits.
    drop(bytes);
    // The pipe is closed only when the reader has taken what is in it:
    // closing earlier would throw the rest away. This ends when the reader
    // closes its end; a reader that stays open and never reads keeps this
    // thread and the pipe until it goes.
    // SAFETY: an open pipe.
    unsafe { FlushFileBuffers(handle) };
    unsafe { DisconnectNamedPipe(handle) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn powershell(script: &str) -> Command {
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
        cmd
    }

    fn run_to_end(mut cmd: Command, feed: Vec<(i32, Zeroizing<Vec<u8>>)>) -> String {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let feeder = prepare(&mut cmd, feed).unwrap();
        let mut child = cmd.spawn().unwrap();
        feeder.after_spawn(&mut child).unwrap();
        let mut out = String::new();
        child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        let mut err = String::new();
        child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
        let _ = child.wait();
        if !err.is_empty() {
            out.push_str(&format!(" [stderr: {err}]"));
        }
        out
    }

    #[test]
    fn a_child_reads_its_file_by_the_name_in_its_environment_and_its_stdin() {
        let out = run_to_end(
            powershell(
                "$n = $env:CREW_FEED_3.Substring(9); \
                 $p = [IO.Pipes.NamedPipeClientStream]::new('.', $n, [IO.Pipes.PipeDirection]::In); $p.Connect(5000); \
                 $a = [IO.StreamReader]::new($p).ReadToEnd(); \
                 $b = [Console]::In.ReadToEnd(); [Console]::Out.Write(\"$a|$b\")",
            ),
            vec![(3, Zeroizing::new(b"cred".to_vec())), (0, Zeroizing::new(b"in".to_vec()))],
        );
        assert_eq!(out, "cred|in");
    }

    #[test]
    fn a_program_that_is_not_the_childs_gets_nothing_and_burns_the_pipe() {
        let mut cmd = powershell("Start-Sleep -Seconds 20");
        let feeder = prepare(&mut cmd, vec![(3, Zeroizing::new(b"cred".to_vec()))]).unwrap();
        let name = feeder.name_of(3).unwrap();
        let mut child = cmd.spawn().unwrap();
        feeder.after_spawn(&mut child).unwrap();
        // This test process is not the child, nor under it.
        let mut got = Vec::new();
        if let Ok(mut file) = std::fs::File::open(&name) {
            let _ = file.read_to_end(&mut got);
        }
        assert!(got.is_empty(), "a stranger was given the credential");
        // The pipe took one client and is closed: no second try.
        std::thread::sleep(Duration::from_millis(500));
        assert!(std::fs::File::open(&name).is_err(), "the pipe was offered again");
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn nothing_is_made_when_nothing_is_to_be_given() {
        let mut cmd = Command::new("cmd");
        let feeder = prepare(&mut cmd, Vec::new()).unwrap();
        assert!(feeder.pipes.is_empty() && feeder.stdin.is_none());
    }
}
