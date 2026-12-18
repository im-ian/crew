//! The connection between the daemon and the programs that talk to it: the
//! window, the `crew` command, and the bots' own `crew`.
//!
//! Unix: a socket at `paths::socket_path()`. Windows: a named pipe, which
//! the next phase of the port builds. Until then every Windows body here
//! answers `Unsupported`, so the program compiles and the daemon says why it
//! cannot start instead of failing somewhere else.

use std::io;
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
pub use self::windows::{Client, Conn, Listener, WriteHalf};

#[cfg(windows)]
pub fn connect(_path: &Path) -> io::Result<Client> {
    Err(windows::unsupported())
}

#[cfg(windows)]
pub fn peer_pid(_conn: &Conn) -> Option<i32> {
    None
}

#[cfg(windows)]
mod windows {
    use std::io::{self, Read, Write};
    use std::net::Shutdown;
    use std::path::Path;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use std::time::Duration;
    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

    pub(super) fn unsupported() -> io::Error {
        io::Error::new(io::ErrorKind::Unsupported, "the daemon's pipe is not built on Windows yet")
    }

    /// A connection from the caller's side. A named pipe opened as a file.
    pub struct Client(std::fs::File);

    impl Client {
        /// A pipe opened as a file has no read timeout; none is set.
        pub fn set_read_timeout(&self, _limit: Option<Duration>) -> io::Result<()> {
            Ok(())
        }

        pub fn set_write_timeout(&self, _limit: Option<Duration>) -> io::Result<()> {
            Ok(())
        }

        pub fn shutdown(&self, _how: Shutdown) -> io::Result<()> {
            Ok(())
        }
    }

    impl Read for Client {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl Write for Client {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    /// One connection the daemon accepted.
    pub struct Conn(pub(super) tokio::net::windows::named_pipe::NamedPipeServer);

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

    /// What the daemon takes connections from.
    pub struct Listener {
        _private: (),
    }

    impl Listener {
        pub fn bind(_path: impl AsRef<Path>) -> io::Result<Listener> {
            Err(unsupported())
        }

        /// The address half of the pair is only there to match the socket's.
        pub async fn accept(&self) -> io::Result<(Conn, ())> {
            Err(unsupported())
        }
    }
}
