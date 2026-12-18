//! Who is on the other end of the daemon's pipe, on Windows.
//!
//! `caller.rs` tells the window from a bot by asking macOS which process is
//! responsible for the one that connected. Windows has nothing the same, and
//! the way to tell them there is built in the next phase (the pipe's client
//! process, and a Job Object around what a bot starts).
//!
//! Until then nobody is known, and nobody who is not known may do more than
//! read: `identify` says `Escaped` for every caller, which is the answer the
//! macOS code gives for a process that cannot be traced to a bot or the
//! window. The daemon cannot take a connection on Windows yet either
//! (`sys::ipc`), so this is the safe side to be on, not a limit anyone meets.

/// The same four answers as on macOS. `Bot` and `Terminal` are not made until
/// the callers can be told apart.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    App,
    Bot(String),
    Escaped,
    Terminal,
}

/// A bot's process is remembered by the macOS code so a request from under it
/// is that bot's. Nothing is remembered here yet.
pub fn note_bot(_pid: u32, _id: &str) {}

/// Who `pid` is. Nobody is known on Windows yet, so everybody is `Escaped`.
pub fn identify(_pid: Option<i32>) -> Caller {
    Caller::Escaped
}
