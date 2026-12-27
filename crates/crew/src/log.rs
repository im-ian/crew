//! One line in `crew.log`, with a time, written in a single `write`.
//!
//! The daemon's stdout and stderr are the log file, and the window appends
//! to that same file. Two processes writing a line in pieces interleave.
//! `install` sends this process's stdout and stderr through a pipe so each
//! line is stamped and written whole. `append` is the same write for a
//! process that does not own the pipe.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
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

/// Each line written to stdout or stderr, stamped, until the pipe closes.
/// A line that is not UTF-8 (a tool's output, cut in the middle of a
/// character) is written with U+FFFD for what does not read: taken as an
/// error, it ended the loop, and nothing after it reached the log while the
/// pipe filled and blocked whoever wrote to it.
fn stamp_loop(source: Box<dyn std::io::Read + Send>) {
    let mut reader = BufReader::new(source);
    let mut buf = Vec::new();
    let mut out = open_log();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {
                if buf.ends_with(b"\n") {
                    buf.pop();
                    if buf.ends_with(b"\r") {
                        buf.pop();
                    }
                }
                emit(&mut out, &String::from_utf8_lossy(&buf), MAX_LOG);
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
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
    // One lock around the write and the rotation. A second lock in this
    // process would wait on itself: flock is not re-entrant. The sweep scrubs
    // the same file under this lock, so it never renames an inode a writer
    // still has open.
    let lock = log_lock();
    let locked = lock.as_ref().filter(|file| crate::sys::lock::lock_waiting(file));
    let _ = out.write_all(text.as_bytes());
    let big = out.metadata().map(|meta| meta.len() >= limit).unwrap_or(false);
    if big {
        // Drop the handle before the rename. On Windows a file still open
        // under this name cannot be renamed. The lock stays held.
        *file = None;
        let path = paths::log_path();
        let path_big = fs::metadata(&path).map(|meta| meta.len() >= limit).unwrap_or(false);
        #[cfg(test)]
        tests::before_rotate();
        if path_big {
            rotate();
        }
        *file = open_log();
    }
    if let Some(file) = locked {
        crate::sys::lock::unlock(file);
    }
}

fn log_lock() -> Option<File> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(paths::log_path().with_extension("log.lock"))
        .ok()
}

/// A sweep rewrites `crew.log` and `crew.log.1` in place. Renaming the live
/// log would drop lines a process still has open on the old inode. `(files,
/// skipped, places)`: files is how many logs were rewritten, skipped when a
/// log is too large to rewrite here, and places is how many runs were rewritten.
pub fn scrub_in_place(masks: &crate::secrets::Masks) -> (u64, bool, u64) {
    if masks.is_empty() {
        return (0, false, 0);
    }
    let lock = log_lock();
    let locked = lock.as_ref().filter(|file| crate::sys::lock::lock_waiting(file));
    let path = paths::log_path();
    let (a, skip_a, na) = scrub_one(&path, masks);
    let (b, skip_b, nb) = scrub_one(&path.with_extension("log.1"), masks);
    if let Some(file) = locked {
        crate::sys::lock::unlock(file);
    }
    (u64::from(a) + u64::from(b), skip_a || skip_b, na.saturating_add(nb))
}

const LOG_SCRUB_MAX: u64 = 16 * 1024 * 1024;

fn scrub_one(path: &std::path::Path, masks: &crate::secrets::Masks) -> (bool, bool, u64) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return (false, false, 0);
    };
    if meta.file_type().is_symlink() {
        return (false, false, 0);
    }
    if meta.len() > LOG_SCRUB_MAX {
        return (false, true, 0);
    }
    let Ok(mut file) = OpenOptions::new().read(true).write(true).open(path) else {
        return (false, true, 0);
    };
    let mut raw = Vec::new();
    if file.read_to_end(&mut raw).is_err() {
        return (false, true, 0);
    }
    let needles = masks.needles();
    let forms: Vec<&[u8]> = needles.iter().map(|s| s.as_bytes()).collect();
    let Some((next, n)) = crate::sweep::mask_bytes(&raw, &forms) else {
        return (false, false, 0);
    };
    if file.seek(SeekFrom::Start(0)).is_err() || file.write_all(&next).is_err() || file.set_len(next.len() as u64).is_err() {
        return (false, true, 0);
    }
    (true, false, n)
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

    /// A line that is not UTF-8 is written with what does read, and the
    /// lines after it still reach the log.
    #[test]
    fn a_line_that_is_not_utf8_does_not_stop_the_log() {
        paths::testing::with_home("log-not-utf8", || {
            let input: &[u8] = b"before\nbad \xff\xfe line\r\nafter\n";
            stamp_loop(Box::new(std::io::Cursor::new(input.to_vec())));
            let text = fs::read_to_string(paths::log_path()).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines.len(), 3, "{text}");
            assert!(lines[0].ends_with(" before"), "{text}");
            assert!(lines[1].ends_with(" bad \u{fffd}\u{fffd} line"), "{text}");
            assert!(lines[2].ends_with(" after"), "{text}");
        });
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
