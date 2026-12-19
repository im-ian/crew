//! One line in `crew.log`, with a time, written in a single `write`.
//!
//! The daemon's stdout and stderr are the log file, and the window appends
//! to that same file. Two processes writing a line in pieces interleave.
//! `install` sends this process's stdout and stderr through a pipe so each
//! line is stamped and written whole. `append` is the same write for a
//! process that does not own the pipe.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::sync::Mutex;
use std::thread;

use crate::paths;

const MAX_LOG: u64 = 1024 * 1024;

static INSTALL: Mutex<bool> = Mutex::new(false);

/// Send stdout and stderr through the stamper. Later calls do nothing.
pub fn install() {
    let mut installed = INSTALL.lock().unwrap_or_else(|err| err.into_inner());
    if *installed {
        return;
    }
    let Some(reader) = crate::sys::log::capture_stdio() else {
        return;
    };
    thread::Builder::new()
        .name("crew-log".into())
        .spawn(move || stamp_loop(reader))
        .ok();
    *installed = true;
}

/// One stamped line, for a process that is not the daemon.
pub fn append(line: &str) {
    let mut file = open_log();
    emit(&mut file, line, MAX_LOG);
}

fn stamp_loop(source: Box<dyn std::io::Read + Send>) {
    let mut reader = BufReader::new(source);
    let mut buf = String::new();
    let mut out = open_log();
    loop {
        buf.clear();
        match reader.read_line(&mut buf) {
            Ok(0) => break,
            Ok(_) => {
                if buf.ends_with('\n') {
                    buf.pop();
                    if buf.ends_with('\r') {
                        buf.pop();
                    }
                }
                emit(&mut out, &buf, MAX_LOG);
            }
            Err(_) => break,
        }
    }
}

fn open_log() -> Option<File> {
    let _ = paths::ensure_home();
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths::log_path())
        .ok()
}

fn emit(file: &mut Option<File>, line: &str, limit: u64) {
    let Some(out) = file.as_mut() else {
        return;
    };
    if line.is_empty() {
        return;
    }
    // A live secret's value never reaches the log (docs/design/secrets.md).
    let line = crate::secrets::redact(line);
    let text = format!("{} {line}\n", stamp());
    let _ = out.write_all(text.as_bytes());
    let big = out.metadata().map(|meta| meta.len() >= limit).unwrap_or(false);
    if !big {
        return;
    }
    *file = None;
    rotate_if_big(limit);
    *file = open_log();
}

/// Rotate the log if the file at its path is full. The window and the CLI
/// append to this file too, and rotate it when they fill it. Then a handle
/// that filled it is on the old log, now `crew.log.1`, and the file at the
/// path is a new, small one: rotating again would delete the old log with
/// the line just written to it. The look and the rotation are made under a
/// lock on `crew.log.lock`, so two that fill it at once rotate it once: the
/// second finds the new, small file.
fn rotate_if_big(limit: u64) {
    let path = paths::log_path();
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("log.lock"))
        .ok();
    // No lock to be had: rotate all the same, as before there was one.
    let locked = lock.as_ref().filter(|file| crate::sys::lock::lock_waiting(file));
    let path_big = fs::metadata(&path).map(|meta| meta.len() >= limit).unwrap_or(false);
    #[cfg(test)]
    tests::before_rotate();
    if path_big {
        rotate();
    }
    if let Some(file) = locked {
        crate::sys::lock::unlock(file);
    }
}

fn rotate() {
    let path = paths::log_path();
    let old = path.with_extension("log.1");
    let _ = fs::remove_file(&old);
    let _ = fs::rename(&path, &old);
}

fn stamp() -> String {
    // A clock that cannot be read stamps as the epoch, as `localtime_r` left
    // an empty `tm` there.
    let tm = crate::sys::time::wall_at(crate::sys::time::now_unix()).unwrap_or(crate::sys::time::Wall {
        year: 1900,
        month: 1,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        weekday: 0,
    });
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        tm.year, tm.month, tm.day, tm.hour, tm.minute, tm.second
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    type Hook = Box<dyn Fn() + Send>;

    /// Run between the look at the log's size and its rotation, once.
    static BEFORE_ROTATE: Mutex<Option<Hook>> = Mutex::new(None);

    pub(super) fn before_rotate() {
        let hook = BEFORE_ROTATE.lock().unwrap_or_else(|err| err.into_inner()).take();
        if let Some(hook) = hook {
            hook();
        }
    }

    /// The window and the daemon fill the log at the same moment: both
    /// looked, found it full, and rotated, and the second rotation deleted
    /// the old log. Now the second waits for the first, finds the new, small
    /// file, and leaves the old log as it is.
    #[test]
    fn two_that_fill_the_log_at_once_rotate_it_once() {
        paths::testing::with_home("log-rotate-race", || {
            let old = paths::log_path().with_extension("log.1");
            let mut daemon = open_log();
            emit(&mut daemon, &"x".repeat(30), 1 << 20);
            let other = std::sync::Arc::new(Mutex::new(None::<thread::JoinHandle<()>>));
            let held = other.clone();
            *BEFORE_ROTATE.lock().unwrap() = Some(Box::new(move || {
                // The window fills it while the daemon is between its look
                // and its rotation.
                let window = thread::spawn(|| {
                    let mut window = open_log();
                    emit(&mut window, &"y".repeat(30), 80);
                });
                thread::sleep(std::time::Duration::from_millis(300));
                *held.lock().unwrap() = Some(window);
            }));
            emit(&mut daemon, "daemon line", 80);
            let window = other.lock().unwrap().take().expect("the window wrote");
            window.join().unwrap();
            let kept = fs::read_to_string(&old).unwrap_or_default();
            assert!(kept.contains(&"x".repeat(30)), "the old log was deleted: {kept:?}");
            assert!(kept.contains("daemon line"), "{kept}");
        });
    }

    #[test]
    fn a_log_line_carries_the_time_and_rotates() {
        paths::testing::with_home("log-line", || {
            append("daemon did not start");
            let text = fs::read_to_string(paths::log_path()).unwrap();
            let line = text.lines().next().expect("line");
            assert!(line.contains("daemon did not start"), "{line}");
            assert!(
                line.as_bytes().get(4) == Some(&b'-') && line.as_bytes().get(7) == Some(&b'-'),
                "{line}"
            );
            assert!(!text.contains('\n') || text.lines().count() == 1, "{text}");

            let mut file = open_log();
            emit(&mut file, &"x".repeat(40), 80);
            emit(&mut file, "after", 80);
            assert!(
                paths::log_path().with_extension("log.1").exists(),
                "a full log is kept once"
            );
            let now = fs::read_to_string(paths::log_path()).unwrap();
            assert!(now.contains("after"), "{now}");
            assert!(!now.contains(&"x".repeat(40)), "{now}");
        });
    }

    /// The daemon's stamper holds the log open while the window appends to
    /// it. When the window's line fills the log and rotates it, the daemon's
    /// next line used to rotate once more and delete the old log with it.
    #[test]
    fn a_rotation_by_another_process_keeps_the_daemons_line() {
        paths::testing::with_home("log-rotated-elsewhere", || {
            let old = paths::log_path().with_extension("log.1");
            let mut daemon = open_log();
            emit(&mut daemon, &"x".repeat(30), 80);
            let mut window = open_log();
            emit(&mut window, &"y".repeat(30), 80);
            assert!(old.exists(), "the window rotated the full log");

            emit(&mut daemon, "daemon line", 80);
            let kept = fs::read_to_string(&old).unwrap();
            assert!(kept.contains("daemon line"), "{kept}");
            assert!(kept.contains(&"x".repeat(30)), "{kept}");

            emit(&mut daemon, "next daemon line", 80);
            let now = fs::read_to_string(paths::log_path()).unwrap();
            assert!(now.contains("next daemon line"), "{now}");
            let kept = fs::read_to_string(&old).unwrap();
            assert!(kept.contains("daemon line"), "the old log stays: {kept}");
        });
    }
}
