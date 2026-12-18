//! The connection between the daemon and the programs that talk to it: the
//! window, the `crew` command, and the bots' own `crew`.
//!
//! Unix: a socket at `paths::socket_path()`. Windows: a named pipe whose
//! name comes from that path (`windows.rs`), plus a small file at the path
//! itself so the rest of Crew can keep asking "is the socket there, and is it
//! still the one I bound" the way it does on Unix.

#[cfg(unix)]
use std::io;
#[cfg(unix)]
use std::path::Path;

/// The caller's end, in a program that does not run an async runtime.
#[cfg(unix)]
pub use std::os::unix::net::UnixStream as Client;

/// What the daemon listens on, and one connection it accepted.
#[cfg(unix)]
pub use tokio::net::{UnixListener as Listener, UnixStream as Conn};

/// The half of a `Conn` that is written to.
#[cfg(unix)]
pub type WriteHalf = tokio::net::unix::OwnedWriteHalf;

/// Connect to the daemon that listens at `path`.
#[cfg(unix)]
pub fn connect(path: &Path) -> io::Result<Client> {
    Client::connect(path)
}

/// The process on the other end of `conn`, which the daemon tells a bot from
/// the window by.
#[cfg(unix)]
pub fn peer_pid(conn: &Conn) -> Option<i32> {
    use std::os::unix::io::AsRawFd;
    crate::caller::peer_pid(conn.as_raw_fd())
}

#[cfg(windows)]
pub(crate) mod windows;

#[cfg(windows)]
pub use self::windows::{connect, peer_pid, Client, Conn, Listener, WriteHalf};
