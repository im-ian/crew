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

/// Who is on the other end of a connection.
///
/// `miss` is why `pid` is none, for the daemon log only. It never decides who
/// may stop: a none stays nobody.
pub struct Peer {
    pub pid: Option<i32>,
    pub miss: Option<String>,
}

/// Connect to the daemon that listens at `path`.
#[cfg(unix)]
pub fn connect(path: &Path) -> io::Result<Client> {
    Client::connect(path)
}

/// The process on the other end of `conn`, which the daemon tells a bot from
/// the window by. Unix has no separate error to keep: a missing pid is `miss`
/// none, and the log says only that.
#[cfg(unix)]
pub fn peer_pid(conn: &Conn) -> Peer {
    use std::os::unix::io::AsRawFd;
    Peer { pid: crate::caller::peer_pid(conn.as_raw_fd()), miss: None }
}

#[cfg(windows)]
pub(crate) mod windows;

#[cfg(windows)]
pub use self::windows::{connect, peer_pid, Client, Conn, Listener, WriteHalf};

/// A listener the tests drive from plain threads, the same on both systems:
/// the Unix socket's blocking calls, and a pipe's behind a small runtime.
#[cfg(test)]
pub(crate) mod testing {
    use std::io;
    use std::path::Path;

    /// What the daemon would listen on, taking one caller at a time.
    pub struct TestListener {
        #[cfg(unix)]
        inner: std::os::unix::net::UnixListener,
        #[cfg(windows)]
        rt: std::sync::Arc<tokio::runtime::Runtime>,
        #[cfg(windows)]
        inner: super::Listener,
    }

    /// One caller's connection, read and written a line at a time. Dropping
    /// it hangs up.
    pub struct TestConn {
        #[cfg(unix)]
        reader: std::io::BufReader<std::os::unix::net::UnixStream>,
        #[cfg(unix)]
        writer: std::os::unix::net::UnixStream,
        #[cfg(windows)]
        rt: std::sync::Arc<tokio::runtime::Runtime>,
        #[cfg(windows)]
        reader: tokio::io::BufReader<tokio::io::ReadHalf<super::Conn>>,
        #[cfg(windows)]
        writer: super::WriteHalf,
    }

    #[cfg(unix)]
    impl TestListener {
        pub fn bind(path: &Path) -> io::Result<TestListener> {
            Ok(TestListener { inner: std::os::unix::net::UnixListener::bind(path)? })
        }

        pub fn accept(&self) -> io::Result<TestConn> {
            let (stream, _) = self.inner.accept()?;
            Ok(TestConn { reader: std::io::BufReader::new(stream.try_clone()?), writer: stream })
        }
    }

    #[cfg(unix)]
    impl TestConn {
        /// One line, with its newline; empty when the caller hung up.
        pub fn read_line(&mut self) -> io::Result<String> {
            use std::io::BufRead;
            let mut line = String::new();
            self.reader.read_line(&mut line)?;
            Ok(line)
        }

        pub fn write_line(&mut self, line: &str) -> io::Result<()> {
            use std::io::Write;
            writeln!(self.writer, "{line}")
        }
    }

    #[cfg(windows)]
    impl TestListener {
        pub fn bind(path: &Path) -> io::Result<TestListener> {
            // One worker, so the pipe is served while the test thread is
            // somewhere else.
            let rt = std::sync::Arc::new(
                tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build()?,
            );
            let _guard = rt.enter();
            let inner = super::Listener::bind(path)?;
            Ok(TestListener { rt, inner })
        }

        pub fn accept(&self) -> io::Result<TestConn> {
            let (conn, _) = self.rt.block_on(self.inner.accept())?;
            let (reader, writer) = conn.into_split();
            Ok(TestConn { rt: self.rt.clone(), reader: tokio::io::BufReader::new(reader), writer })
        }
    }

    #[cfg(windows)]
    impl TestConn {
        pub fn read_line(&mut self) -> io::Result<String> {
            use tokio::io::AsyncBufReadExt;
            let mut line = String::new();
            self.rt.block_on(self.reader.read_line(&mut line))?;
            Ok(line)
        }

        pub fn write_line(&mut self, line: &str) -> io::Result<()> {
            use tokio::io::AsyncWriteExt;
            self.rt.block_on(async {
                self.writer.write_all(format!("{line}\n").as_bytes()).await?;
                self.writer.flush().await
            })
        }
    }

    /// A connected pair, as `UnixStream::pair` gave: the caller's end and
    /// the daemon's. Needs a Crew home, whose socket path it takes.
    pub fn pair() -> (super::Client, TestConn) {
        let path = crate::paths::socket_path();
        let listener = TestListener::bind(&path).expect("bind");
        let client = super::connect(&path).expect("connect");
        let daemon = listener.accept().expect("accept");
        (client, daemon)
    }
}
