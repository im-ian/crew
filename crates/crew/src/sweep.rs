//! Look through saved files for values that are registered now, then replace
//! the ones the user picked in Crew's own files.
//!
//! The window reads this socket's stream. `client::rpc` keeps only the last
//! event, so progress and the places a value was found would never arrive
//! that way.
//!
//! Closing the settings sheet drops the socket. That is not `SweepCancel`:
//! a search stops, and a mask runs to the end. The sheet sends `SweepCancel`
//! only when the user cancels.
//!
//! A mask holds the same lock as the save it rewrites. Notes under `memory/`
//! share one lock. Other files take the lock of that file only. `agents.json`
//! is masked in memory and saved with the other roster saves. A chat file is
//! masked by the transcript save, under that same lock, not by the disk walk.
//! A reply still being written is tried again at the end and, if it still is,
//! named on `SweepDone` instead of being waited on.
//! Paths on events are masked. `SweepOpen` is how the window shows the file.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use serde_json::Value;

use crate::protocol::{
    Event, Request, SweepHit, SweepMissed, SweepUnknown, SweepUnread, SweepUnscanned,
};
use crate::secrets::{self, Masks, SweepSnap};

const CHUNK: usize = 256 * 1024;
const JSON_MAX: u64 = 32 * 1024 * 1024;
const DEPTH_MAX: u32 = 64;
const HIT_BATCH: usize = 40;
const UNREAD_CAP: usize = 40;
const PROGRESS_EVERY: u32 = 32;

/// Folders the sweep never opens. Always named in the result, so the screen
/// can say they were left alone. A user's repository keeps real values.
const NOT_SCANNED: [&str; 4] = ["worktrees", "remote-work", "cargo-target", "bot-target"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    /// Rewrite after the user confirms. Some files rewrite only text fields.
    Mask,
    /// Say where a value is. Do not write.
    Report,
    /// Say where a value is, and that the original lives on the server.
    /// Do not write: a later sync would put the value back.
    Server,
    /// Do not open.
    Skip,
    /// Do not open, and say so even when the folder is absent.
    Unscanned,
}

/// Every top-level name the Crew home is known to grow. A name that is not
/// here is counted as unknown: looked through, never rewritten. A new
/// `home_dir().join("…")` in production code has to be added here or the
/// home-table test fails.
const HOME: &[(&str, Class)] = &[
    ("agents.json", Class::Mask),
    ("answer-hold.json", Class::Skip),
    ("archive", Class::Mask),
    ("archive-drops.json", Class::Report),
    ("archive-index", Class::Mask),
    ("archived-groups.json", Class::Mask),
    ("auto-approve.json", Class::Skip),
    ("avatars", Class::Skip),
    ("bookmarks.json", Class::Report),
    ("bot-target", Class::Unscanned),
    ("cargo-target", Class::Unscanned),
    ("cargo-target-skip", Class::Skip),
    ("chat-retention", Class::Skip),
    ("chat-retention.state", Class::Skip),
    ("cli-fallback", Class::Skip),
    ("cli-lessons", Class::Mask),
    ("cli-memory", Class::Mask),
    ("cli-prompts", Class::Mask),
    ("cli-recaps", Class::Mask),
    ("cli-sessions", Class::Report),
    ("cli-shared", Class::Mask),
    ("cli-tell", Class::Mask),
    ("crew.lock", Class::Skip),
    ("crew.log", Class::Mask),
    ("crew.log.1", Class::Mask),
    ("crew.log.lock", Class::Skip),
    ("crew.pid", Class::Skip),
    ("crew.sock", Class::Skip),
    ("daemon.version", Class::Skip),
    ("display.json", Class::Skip),
    ("fallback-ai.json", Class::Skip),
    ("feedback.json", Class::Mask),
    ("feedback.lock", Class::Skip),
    ("forwards.json", Class::Report),
    ("group-memory", Class::Mask),
    ("groups.json", Class::Mask),
    ("held-sends.json", Class::Mask),
    ("live-cli.json", Class::Skip),
    ("locale", Class::Skip),
    ("memory", Class::Mask),
    ("memory.lock", Class::Skip),
    ("mobile-devices.json", Class::Skip),
    ("mobile-devices.json.bak", Class::Skip),
    ("mobile-net.json", Class::Skip),
    ("mobile-password.json", Class::Skip),
    ("mobile.json", Class::Skip),
    ("next-suggest", Class::Skip),
    ("notifications", Class::Skip),
    ("notify-lead-only", Class::Skip),
    ("pending-focus.json", Class::Mask),
    ("perms.json", Class::Skip),
    ("pins.json", Class::Report),
    ("plan-usage-agy.json", Class::Skip),
    ("plan-usage-claude.json", Class::Skip),
    ("plan-usage-codex.json", Class::Skip),
    ("plan-usage-grok-empty", Class::Skip),
    ("plan-usage-grok.json", Class::Skip),
    ("push-skip-watching", Class::Skip),
    ("read.json", Class::Skip),
    ("remote-jobs.json", Class::Report),
    ("remote-work", Class::Unscanned),
    ("remotes.json", Class::Report),
    ("roster.md", Class::Mask),
    ("routine_runs", Class::Mask),
    ("secret-sessions", Class::Report),
    ("secrets.enc", Class::Skip),
    ("secrets.json", Class::Skip),
    ("shared.md", Class::Mask),
    ("site-icons", Class::Skip),
    ("skills", Class::Report),
    ("skills.lock", Class::Skip),
    ("team-memory", Class::Server),
    ("templates.json", Class::Mask),
    ("tls", Class::Skip),
    ("transcripts", Class::Mask),
    ("ui-active", Class::Skip),
    ("ui.pid", Class::Skip),
    ("uploads", Class::Mask),
    ("user-name", Class::Skip),
    ("waits", Class::Mask),
    ("webpush-vapid.json", Class::Skip),
    ("worktree", Class::Skip),
    ("worktree-used", Class::Skip),
    ("worktrees", Class::Unscanned),
];

fn class_of(name: &str) -> Option<Class> {
    HOME.iter().find(|(n, _)| *n == name).map(|(_, class)| *class)
}

const SKIP_EXT: &[&str] = &[
    "gz", "zip", "sqlite", "db", "png", "jpg", "jpeg", "gif", "webp", "pdf", "mp4", "mov", "wav", "mp3", "ico",
    "icns", "dmg", "ttf", "otf", "woff", "woff2", "wasm", "so", "dylib", "dll", "exe", "bin",
];

fn skipped_ext(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("");
    SKIP_EXT.iter().any(|e| ext.eq_ignore_ascii_case(e))
}

/// `write_atomic`'s temp, `{name}.{pid}-{n}.tmp`. Left alone so a save in
/// flight is not rewritten under itself.
fn is_temp_name(name: &str) -> bool {
    let Some(rest) = name.strip_suffix(".tmp") else { return false };
    let Some((head, n)) = rest.rsplit_once('-') else { return false };
    let Some((_, pid)) = head.rsplit_once('.') else { return false };
    !pid.is_empty() && !n.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && n.bytes().all(|b| b.is_ascii_digit())
}

static BUSY: AtomicBool = AtomicBool::new(false);
static MASKING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);
static LAST: Mutex<Option<SweepSnap>> = Mutex::new(None);

fn last() -> MutexGuard<'static, Option<SweepSnap>> {
    LAST.lock().unwrap_or_else(|err| err.into_inner())
}

fn cancelled() -> bool {
    CANCEL.load(Ordering::SeqCst)
}

struct BusyFlag;
impl Drop for BusyFlag {
    fn drop(&mut self) {
        MASKING.store(false, Ordering::SeqCst);
        BUSY.store(false, Ordering::SeqCst);
    }
}

struct MaskFlag;
impl Drop for MaskFlag {
    fn drop(&mut self) {
        MASKING.store(false, Ordering::SeqCst);
    }
}

/// The Crew window on this computer. A bot, a terminal, and the phone (its
/// peer is the daemon itself) are refused. `authorize` lets every `App`
/// through, so the phone is refused here.
pub fn allowed(caller: &crate::caller::Caller, peer: Option<i32>) -> Result<(), &'static str> {
    if !matches!(caller, crate::caller::Caller::App) {
        return Err("only the Crew window does that: the user changes it there");
    }
    if peer == Some(std::process::id() as i32) {
        return Err("only the Crew window on this computer does that");
    }
    Ok(())
}

/// Stop before the next file. Closing the sheet is not this.
pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

/// The window's socket closed. A search stops. A mask does not.
pub fn reader_gone() {
    if !MASKING.load(Ordering::SeqCst) {
        CANCEL.store(true, Ordering::SeqCst);
    }
}

/// One sweep at a time, on a thread of its own so the daemon keeps answering.
/// A second request gets an error on its own connection.
pub fn begin(tx: tokio::sync::mpsc::Sender<Event>, req: Request) -> Result<(), String> {
    if !matches!(req, Request::SweepFind | Request::SweepMask { .. }) {
        return Err("sweep runs on the window connection".into());
    }
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err("a sweep is already running".into());
    }
    CANCEL.store(false, Ordering::SeqCst);
    MASKING.store(false, Ordering::SeqCst);
    let tx_err = tx.clone();
    let spawned = thread::Builder::new().name("crew-sweep".into()).spawn(move || {
        let _busy = BusyFlag;
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drive(req, &tx)));
        if ran.is_err() {
            let _ = tx_err.blocking_send(Event::Error { message: "the sweep stopped".into() });
        }
    });
    match spawned {
        Ok(_) => Ok(()),
        Err(err) => {
            BUSY.store(false, Ordering::SeqCst);
            Err(err.to_string())
        }
    }
}

fn drive(req: Request, tx: &tokio::sync::mpsc::Sender<Event>) {
    let mut out = Chan { tx };
    match req {
        Request::SweepFind => search(&mut out, &from_user_home()),
        Request::SweepMask { ticket, ids } => redact_saved(&mut out, ticket, &ids),
        _ => out.event(Event::Error { message: "sweep runs on the window connection".into() }),
    }
}

struct Chan<'a> {
    tx: &'a tokio::sync::mpsc::Sender<Event>,
}

impl Out for Chan<'_> {
    fn progress(&mut self, ev: Event) {
        use tokio::sync::mpsc::error::TrySendError;
        match self.tx.try_send(ev) {
            Ok(()) => {}
            // The window is behind. Dropping one progress is not the sheet closing.
            Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Closed(_)) => {
                if !MASKING.load(Ordering::SeqCst) {
                    CANCEL.store(true, Ordering::SeqCst);
                }
            }
        }
    }
    fn event(&mut self, ev: Event) {
        if self.tx.blocking_send(ev).is_err() && !MASKING.load(Ordering::SeqCst) {
            CANCEL.store(true, Ordering::SeqCst);
        }
    }
}

trait Out {
    fn progress(&mut self, ev: Event);
    fn event(&mut self, ev: Event);
}

/// Where other programs keep chats. Tests pass a temp dir. The real paths are
/// read only from [`from_user_home`], and only when a window asks.
struct AiRoots {
    claude: Option<PathBuf>,
    codex: Option<PathBuf>,
    grok: Option<PathBuf>,
    gemini: Vec<PathBuf>,
    copilot: Option<PathBuf>,
    opencode: Option<PathBuf>,
}

#[cfg(not(test))]
fn from_user_home() -> AiRoots {
    let home = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()).map(PathBuf::from));
    let under = |rel: &str| home.as_ref().map(|h| h.join(rel));
    let env_path = |key: &str| std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    let gemini = match std::env::var("GEMINI_DATA_DIR") {
        Ok(raw) if !raw.trim().is_empty() => raw.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).map(PathBuf::from).collect(),
        _ => under(".gemini/tmp").into_iter().collect(),
    };
    AiRoots {
        claude: env_path("CLAUDE_CONFIG_DIR").or_else(|| under(".claude")),
        codex: env_path("CODEX_HOME").or_else(|| under(".codex")),
        grok: env_path("GROK_HOME").or_else(|| under(".grok")),
        gemini,
        // No documented override. Inventing one would look in the wrong place.
        copilot: under(".copilot"),
        opencode: env_path("XDG_DATA_HOME").map(|p| p.join("opencode")).or_else(|| under(".local/share/opencode")),
    }
}

/// Unit tests pass [`AiRoots`] in. This must not open the user's home.
#[cfg(test)]
fn from_user_home() -> AiRoots {
    panic!("sweep tests pass an AiRoots and do not read the user home");
}

struct Sec<'a> {
    id: &'a str,
    name: &'a str,
    forms: Vec<&'a [u8]>,
}

fn secs_of(snap: &SweepSnap) -> Vec<Sec<'_>> {
    snap.secrets.iter().map(sec_one).collect()
}

fn secs_picked<'a>(snap: &'a SweepSnap, ids: &[String]) -> Vec<Sec<'a>> {
    let mut secs: Vec<Sec<'a>> = ids.iter().filter_map(|id| snap.secrets.iter().find(|s| s.id == *id).map(sec_one)).collect();
    secs.sort_by_key(|s| std::cmp::Reverse(s.forms.iter().map(|f| f.len()).max().unwrap_or(0)));
    secs
}

fn sec_one(secret: &secrets::SweepSecret) -> Sec<'_> {
    let mut forms: Vec<&[u8]> = secret.forms().iter().map(|z| z.as_str().as_bytes()).filter(|f| !f.is_empty()).collect();
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    forms.dedup();
    Sec { id: &secret.id, name: &secret.name, forms }
}

fn overlap_of(secs: &[Sec<'_>], replace: &[&[u8]]) -> usize {
    let from_secs = secs.iter().flat_map(|s| s.forms.iter()).map(|f| f.len());
    let from_replace = replace.iter().map(|f| f.len());
    from_secs.chain(from_replace).max().unwrap_or(1).saturating_sub(1)
}

thread_local! {
    static CHUNK_LEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static WINDOW_MAX: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Tests cancel before the Nth file (1-based). 0 is off.
    static CANCEL_AT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static MASK_FILES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn chunk_len() -> usize {
    let n = CHUNK_LEN.with(|c| c.get());
    if n == 0 { CHUNK } else { n }
}

fn note_window(n: usize) {
    WINDOW_MAX.with(|c| {
        if n > c.get() {
            c.set(n);
        }
    });
}

fn ranges(hay: &[u8], forms: &[&[u8]]) -> Vec<(usize, usize)> {
    secrets::spans(hay, forms)
}

/// How far this window is finished, and how many times each secret starts
/// before that.
///
/// `hold` is set while more of the file is still coming. One value that
/// crosses the cut used to be consumed whole, because the overlap keeps its
/// tail. A run of overlapping values can stick out past that overlap, and
/// the tail was left. The run stays in the window instead, and the next read
/// sees the rest. At the end of the file the run is consumed whole.
fn consume(hay: &[u8], commit: usize, secs: &[Sec<'_>], replace: &[&[u8]], hold: bool) -> (Vec<u64>, usize) {
    let mut counts = vec![0u64; secs.len()];
    let mut all = Vec::new();
    for (si, sec) in secs.iter().enumerate() {
        for (start, end) in ranges(hay, &sec.forms) {
            all.push((si, start, end));
        }
    }
    // A longer secret a picked value sits inside is not counted, but the
    // window still has to keep its whole span or the tail would be left.
    let covers: Vec<(usize, usize)> = ranges(hay, replace);
    let mut consumed = commit.min(hay.len());
    if hold {
        let mut hits: Vec<(usize, usize)> = all.iter().map(|(_, start, end)| (*start, *end)).collect();
        hits.extend_from_slice(&covers);
        if let Some(start) = hold_from(hits, consumed) {
            consumed = start;
        }
    } else {
        loop {
            let mut grew = false;
            for (_, start, end) in &all {
                if *start < consumed && *end > consumed {
                    consumed = *end;
                    grew = true;
                }
            }
            for (start, end) in &covers {
                if *start < consumed && *end > consumed {
                    consumed = *end;
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
    }
    for (si, start, _) in &all {
        if *start < consumed {
            counts[*si] += 1;
        }
    }
    (counts, consumed)
}

/// Where a merged run crosses `commit`, so that run can wait for the next
/// read. Touching runs stay apart, the same rule as [`secrets::spans`].
fn hold_from(mut hits: Vec<(usize, usize)>, commit: usize) -> Option<usize> {
    if hits.is_empty() {
        return None;
    }
    hits.sort_by_key(|hit| hit.0);
    let mut cur = hits[0];
    let mut merged = Vec::new();
    for hit in hits.into_iter().skip(1) {
        if hit.0 < cur.1 {
            cur.1 = cur.1.max(hit.1);
        } else {
            merged.push(cur);
            cur = hit;
        }
    }
    merged.push(cur);
    merged.into_iter().find(|(start, end)| *start < commit && *end > commit).map(|(start, _)| start)
}

fn replace_forms(hay: &[u8], forms: &[&[u8]]) -> (Vec<u8>, u64) {
    let found = secrets::spans(hay, forms);
    if found.is_empty() {
        return (hay.to_vec(), 0);
    }
    (apply_spans(hay, &found), found.len() as u64)
}

fn apply_spans(hay: &[u8], found: &[(usize, usize)]) -> Vec<u8> {
    let mask = secrets::MASK.as_bytes();
    let mut out = Vec::with_capacity(hay.len());
    let mut last = 0;
    for (start, end) in found {
        out.extend_from_slice(&hay[last..*start]);
        out.extend_from_slice(mask);
        last = *end;
    }
    out.extend_from_slice(&hay[last..]);
    out
}

fn all_forms<'a>(secs: &'a [Sec<'a>]) -> Vec<&'a [u8]> {
    let mut forms: Vec<&[u8]> = secs.iter().flat_map(|s| s.forms.iter().copied()).collect();
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    forms.dedup();
    forms
}

/// `raw` with every form replaced by the mask, and how many places that was.
/// `None` when nothing changed. One run of overlapping values is one place.
/// Byte based, so a line that is not UTF-8 keeps the bytes that were not a value.
pub fn mask_bytes(raw: &[u8], forms: &[&[u8]]) -> Option<(Vec<u8>, u64)> {
    let mut forms: Vec<&[u8]> = forms.iter().copied().filter(|f| !f.is_empty()).collect();
    if forms.is_empty() {
        return None;
    }
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    forms.dedup();
    let found = secrets::spans(raw, &forms);
    if found.is_empty() {
        return None;
    }
    Some((apply_spans(raw, &found), found.len() as u64))
}

enum Flow {
    /// `places` is how many runs were rewritten. It is 0 when the file was
    /// not written.
    Done { counts: Vec<u64>, changed: bool, places: u64 },
    /// Opened, or a rewrite was started, and it did not finish.
    Skip,
    /// Left closed on purpose: binary, a link, or not a file we open.
    LeftOut,
    /// Could not be opened. `why` is `busy`, `denied`, or `gone`.
    Unread(&'static str),
    Cancel,
}

/// Read `path` in pieces. `write` replaces `replace` in a temp and renames
/// only when the file changed and the walk was not cancelled. Counts come
/// from `secs` alone, so a longer secret covered only to hide a tail is not
/// a second hit.
fn stream_file(path: &Path, secs: &[Sec<'_>], write: bool, replace: &[&[u8]]) -> Flow {
    if secs.is_empty() && write {
        return Flow::Done { counts: Vec::new(), changed: false, places: 0 };
    }
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) => return unread_flow(&err),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Flow::LeftOut;
    }
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(err) => return unread_flow(&err),
    };
    match has_nul(&mut file) {
        Ok(true) => return Flow::LeftOut,
        Ok(false) => {}
        Err(err) => return unread_flow(&err),
    }
    let overlap = overlap_of(secs, replace);
    let forms = replace;
    let tmp_path = temp_beside(path);
    let mut tmp = if write {
        match create_temp(&tmp_path) {
            Some(file) => Some((file, Tmp(Some(tmp_path.clone())))),
            None => return Flow::Skip,
        }
    } else {
        None
    };
    let mut window = Vec::new();
    let mut buf = vec![0u8; chunk_len()];
    let mut counts = vec![0u64; secs.len()];
    let mut changed = false;
    let mut places = 0u64;
    loop {
        if cancelled() {
            return Flow::Cancel;
        }
        let n = match file.read(&mut buf) {
            Ok(n) => n,
            Err(err) => return unread_flow(&err),
        };
        let eof = n == 0;
        if n > 0 {
            window.extend_from_slice(&buf[..n]);
            note_window(window.len());
        }
        if !eof && window.len() <= overlap {
            continue;
        }
        let commit = if eof { window.len() } else { window.len() - overlap };
        let (add, consumed) = consume(&window, commit, secs, forms, !eof);
        for (i, n) in add.into_iter().enumerate() {
            counts[i] += n;
        }
        if let Some((out, _)) = tmp.as_mut() {
            let (piece, n) = replace_forms(&window[..consumed], &forms);
            if n > 0 {
                changed = true;
                places += n;
            }
            if out.write_all(&piece).is_err() {
                return Flow::Skip;
            }
        }
        window.drain(..consumed);
        if eof {
            break;
        }
    }
    if !write {
        return Flow::Done { counts, changed: false, places: 0 };
    }
    let Some((mut out, mut tmp)) = tmp else {
        return Flow::Done { counts, changed: false, places: 0 };
    };
    if cancelled() {
        return Flow::Cancel;
    }
    if !changed {
        return Flow::Done { counts, changed: false, places: 0 };
    }
    if out.flush().is_err() {
        return Flow::Skip;
    }
    drop(out);
    let tmp_path = tmp.0.take().expect("temp");
    poke_rewrite();
    if fs::rename(&tmp_path, path).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return Flow::Skip;
    }
    Flow::Done { counts, changed: true, places }
}

/// One JSON value per line. A line that parses is masked as JSON, so an
/// escaped value is one value. A line that does not parse is masked as bytes.
fn mask_jsonl(path: &Path, secs: &[Sec<'_>], replace: &[&[u8]], masks: Option<&Masks>) -> Flow {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) => return unread_flow(&err),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Flow::LeftOut;
    }
    let file = match File::open(path) {
        Ok(file) => file,
        Err(err) => return unread_flow(&err),
    };
    let tmp_path = temp_beside(path);
    let Some(mut tmp) = create_temp(&tmp_path) else { return Flow::Skip };
    let mut guard = Tmp(Some(tmp_path.clone()));
    let mut reader = std::io::BufReader::new(file);
    let mut line = Vec::new();
    let mut changed = false;
    let mut places = 0u64;
    let mut counts = vec![0u64; secs.len()];
    loop {
        if cancelled() {
            return Flow::Cancel;
        }
        line.clear();
        let n = match reader.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) => return unread_flow(&err),
        };
        let nl = line.last() == Some(&b'\n');
        let body = if nl { &line[..n - 1] } else { &line[..n] };
        let (add, _) = jsonl_line_counts(body, secs);
        for (i, n) in add.into_iter().enumerate() {
            counts[i] += n;
        }
        let next = mask_line(body, replace, masks);
        let piece: &[u8] = match &next {
            Some((bytes, n)) => {
                places += *n;
                changed = true;
                bytes
            }
            None => body,
        };
        if tmp.write_all(piece).is_err() || (nl && tmp.write_all(b"\n").is_err()) {
            return Flow::Skip;
        }
    }
    if !changed || cancelled() {
        if cancelled() {
            return Flow::Cancel;
        }
        return Flow::Done { counts, changed: false, places: 0 };
    }
    if tmp.flush().is_err() {
        return Flow::Skip;
    }
    drop(tmp);
    let tmp_path = guard.0.take().expect("temp");
    poke_rewrite();
    if fs::rename(&tmp_path, path).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return Flow::Skip;
    }
    Flow::Done { counts, changed: true, places }
}

fn mask_line(body: &[u8], replace: &[&[u8]], masks: Option<&Masks>) -> Option<(Vec<u8>, u64)> {
    if let (Some(masks), Ok(text)) = (masks, std::str::from_utf8(body)) {
        if let Ok(mut value) = serde_json::from_str::<Value>(text) {
            let n = masks.redact_json_counted(&mut value);
            if n == 0 {
                return None;
            }
            return serde_json::to_vec(&value).ok().map(|bytes| (bytes, n));
        }
    }
    mask_bytes(body, replace)
}

fn has_nul(file: &mut File) -> Result<bool, std::io::Error> {
    let mut buf = [0u8; 8192];
    let n = file.read(&mut buf)?;
    file.seek(SeekFrom::Start(0))?;
    Ok(buf[..n].contains(&0))
}

/// `busy` when something else holds the file, `denied` when it cannot be
/// read, `gone` when it disappeared. Anything else is not named: the text
/// of an error can carry a path.
fn why_of(err: &std::io::Error) -> Option<&'static str> {
    match err.kind() {
        std::io::ErrorKind::NotFound => Some("gone"),
        std::io::ErrorKind::PermissionDenied => Some("denied"),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => Some("busy"),
        _ => match err.raw_os_error() {
            Some(11 | 16 | 26 | 32 | 33 | 35) => Some("busy"),
            _ => None,
        },
    }
}

fn unread_flow(err: &std::io::Error) -> Flow {
    match why_of(err) {
        Some(why) => Flow::Unread(why),
        // No reason we can name. Still a file we tried to read, not one we
        // chose to leave closed.
        None => Flow::Skip,
    }
}

struct Tmp(Option<PathBuf>);
impl Drop for Tmp {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

fn temp_beside(path: &Path) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}-{n}.tmp", std::process::id()));
    path.with_file_name(name)
}

fn create_temp(path: &Path) -> Option<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    crate::sys::fs::owner_only(&mut opts);
    crate::sys::fs::refuse_symlink(&mut opts);
    opts.open(path).ok()
}

fn rel_home(home: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(home).unwrap_or(path);
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

fn show_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn display_of(home: &Path, path: &Path) -> String {
    if path.starts_with(home) {
        rel_home(home, path)
    } else {
        show_path(path)
    }
}

/// A path or a folder name with values masked. The real path stays in
/// [`file_number`], so the window can open it without this string.
fn mask_label(text: &str, secs: &[Sec<'_>]) -> String {
    let forms = all_forms(secs);
    match mask_bytes(text.as_bytes(), &forms) {
        Some((bytes, _)) => String::from_utf8(bytes).unwrap_or_else(|_| text.to_string()),
        None => text.to_string(),
    }
}

fn done_now(
    masked_files: u64,
    masked: u64,
    report: u64,
    skipped: u64,
    left_out: u64,
    cancelled: bool,
    missed: Vec<SweepMissed>,
) -> Event {
    Event::SweepDone {
        masked_files,
        masked,
        report_only: report,
        skipped,
        left_out,
        cancelled,
        missed,
    }
}

struct OpenMap {
    ticket: u64,
    next: u64,
    paths: HashMap<PathBuf, u64>,
    ids: HashMap<u64, PathBuf>,
}

fn fresh_opens(ticket: u64) -> OpenMap {
    OpenMap { ticket, next: 1, paths: HashMap::new(), ids: HashMap::new() }
}

static OPENS: std::sync::LazyLock<Mutex<OpenMap>> = std::sync::LazyLock::new(|| Mutex::new(fresh_opens(0)));

fn open_map() -> MutexGuard<'static, OpenMap> {
    OPENS.lock().unwrap_or_else(|err| err.into_inner())
}

fn reset_opens(ticket: u64) {
    *open_map() = OpenMap { ticket, next: 1, paths: HashMap::new(), ids: HashMap::new() };
}

fn clear_opens() {
    reset_opens(0);
}

/// One number per real path, for this find. The same file shares it.
fn file_number(path: &Path) -> u64 {
    let mut map = open_map();
    if let Some(id) = map.paths.get(path) {
        return *id;
    }
    let id = map.next;
    map.next = map.next.saturating_add(1);
    map.paths.insert(path.to_path_buf(), id);
    map.ids.insert(id, path.to_path_buf());
    id
}

/// The real path `file` was given during the find `ticket` names.
pub(crate) fn found_path(ticket: u64, file: u64) -> Result<PathBuf, String> {
    let map = open_map();
    if map.ticket == 0 || map.ticket != ticket {
        return Err("find them first".into());
    }
    map.ids.get(&file).cloned().ok_or_else(|| "find them first".into())
}

/// Shows `file` in the folder. Tests use [`found_path`] and do not call this.
pub(crate) fn reveal_found(ticket: u64, file: u64) -> Result<(), String> {
    let path = found_path(ticket, file)?;
    show_in_folder(&path)
}

/// The explorer argument that selects `path`. The path is always quoted:
/// explorer splits this argument on a comma. `raw_arg` sends that text as written.
#[cfg(any(windows, test))]
fn explorer_select_arg(path: &Path) -> String {
    let shown = path.display().to_string();
    format!("/select,\"{shown}\"")
}

fn show_in_folder(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("explorer")
            .raw_arg(explorer_select_arg(path))
            .status()
            .map_err(|err| err.to_string())?;
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("open").arg("-R").arg(path).status().map_err(|err| err.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
static REWRITE_HOOK: Mutex<Option<Box<dyn FnOnce() + Send>>> = Mutex::new(None);
#[cfg(test)]
static BEFORE_RETRY: Mutex<Option<Box<dyn FnOnce() + Send>>> = Mutex::new(None);

fn poke_rewrite() {
    #[cfg(test)]
    if let Some(hook) = REWRITE_HOOK.lock().unwrap_or_else(|err| err.into_inner()).take() {
        hook();
    }
}

fn poke_retry() {
    #[cfg(test)]
    if let Some(hook) = BEFORE_RETRY.lock().unwrap_or_else(|err| err.into_inner()).take() {
        hook();
    }
}

#[cfg(test)]
fn clear_hooks() {
    *REWRITE_HOOK.lock().unwrap_or_else(|err| err.into_inner()) = None;
    *BEFORE_RETRY.lock().unwrap_or_else(|err| err.into_inner()) = None;
    *MEM_HOOK.lock().unwrap_or_else(|err| err.into_inner()) = None;
    crate::transcript::clear_mask_save_hook();
}

#[cfg(test)]
fn window_max() -> usize {
    WINDOW_MAX.with(|c| c.get())
}

struct Hits {
    batch: Vec<SweepHit>,
}

#[derive(Default)]
struct Stats {
    seen: u64,
    done: u64,
    skipped: u64,
    /// Closed on purpose: a binary, a link, or not a file we open.
    left_out: u64,
    masked_files: u64,
    /// Places rewritten, in memory and on disk.
    places: u64,
    report_files: u64,
    unknown: BTreeMap<String, u64>,
    unscanned: Vec<SweepUnscanned>,
    unread: Vec<SweepUnread>,
    cancelled: bool,
}

/// Words a person wrote on a bot or a routine. The id, the command, the folder
/// and the secret's name stay, so a masked roster still starts. How many
/// places were rewritten.
pub(crate) fn mask_agent_config(cfg: &mut crate::config::AgentConfig, masks: &Masks) -> u64 {
    let mut n = masks.mask_counted(&mut cfg.name);
    n += mask_opt(&mut cfg.title, masks);
    n += mask_opt(&mut cfg.description, masks);
    n += mask_opt(&mut cfg.role, masks);
    for routine in &mut cfg.routines {
        n += masks.mask_counted(&mut routine.name);
        n += masks.mask_counted(&mut routine.prompt);
    }
    n
}

fn mask_opt(text: &mut Option<String>, masks: &Masks) -> u64 {
    match text {
        Some(text) => masks.mask_counted(text),
        None => 0,
    }
}

fn dedup_ids(ids: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for id in ids {
        if !out.iter().any(|have: &String| have == id) {
            out.push(id.clone());
        }
    }
    out
}

#[cfg(test)]
thread_local! {
    static INSTALLED: std::cell::RefCell<Option<HashSet<String>>> = std::cell::RefCell::new(None);
}

struct Roster {
    ids: HashSet<String>,
    cmds: Vec<Vec<String>>,
}

/// Bots already saved. Does not create `agents.json`: loading would write
/// the example roster into an empty home.
fn load_roster() -> Roster {
    let path = crate::paths::agents_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return Roster { ids: HashSet::new(), cmds: Vec::new() };
    };
    let Ok(cfg) = serde_json::from_str::<crate::config::Config>(&raw) else {
        return Roster { ids: HashSet::new(), cmds: Vec::new() };
    };
    Roster {
        ids: cfg.agents.iter().map(|agent| agent.id.clone()).collect(),
        cmds: cfg.agents.into_iter().map(|agent| agent.cmd).collect(),
    }
}

/// The registered bot a Crew path belongs to. Empty for another AI's files
/// and for a folder name that is not a registered id.
fn bot_of(home: &Path, path: &Path, bots: &HashSet<String>) -> String {
    if !path.starts_with(home) {
        return String::new();
    }
    let rel = rel_home(home, path);
    let mut parts = rel.split('/');
    let top = parts.next().unwrap_or("");
    let second = parts.next().unwrap_or("");
    if second.is_empty() {
        return String::new();
    }
    let id = match top {
        "transcripts" => second.strip_suffix(".jsonl").unwrap_or(""),
        "memory" => second.strip_suffix(".md").unwrap_or(second),
        "cli-prompts" => prompt_id(second),
        "archive" | "routine_runs" | "cli-sessions" | "cli-memory" | "cli-lessons" | "cli-shared"
        | "cli-tell" | "cli-recaps" => second,
        _ => "",
    };
    if !id.is_empty() && bots.contains(id) { id.to_string() } else { String::new() }
}

/// `cli-prompts/<id>.md` and `cli-prompts/<id>.turn.md`. A folder name is not
/// an id: those files sit directly under `cli-prompts`.
fn prompt_id(name: &str) -> &str {
    if let Some(id) = name.strip_suffix(".turn.md") {
        return id;
    }
    name.strip_suffix(".md").unwrap_or("")
}

fn cli_used(name: &str, cmds: &[Vec<String>]) -> bool {
    cmds.iter().any(|cmd| cmd.first().is_some_and(|bin| crate::paths::program_stem(bin) == name))
}

fn cli_installed(name: &str) -> bool {
    #[cfg(test)]
    {
        let over = INSTALLED.with(|cell| cell.borrow().clone());
        if let Some(set) = over {
            return set.contains(name);
        }
    }
    crate::paths::resolve_program(name).is_file()
}

/// Files the walk will count as seen. `None` when the count itself is
/// cancelled, so the screen is not given a partial total.
fn count_files(home: &Path, finding: bool, skip: &HashSet<PathBuf>, roots: Option<&AiRoots>) -> Option<u64> {
    let mut n = 0u64;
    if !count_home(home, finding, skip, &mut n) {
        return None;
    }
    if finding {
        if let Some(roots) = roots {
            if !count_roots(roots, &mut n) {
                return None;
            }
        }
    }
    Some(n)
}

fn count_home(home: &Path, finding: bool, skip: &HashSet<PathBuf>, n: &mut u64) -> bool {
    if cancelled() {
        return false;
    }
    let Ok(entries) = list_dir(home) else { return true };
    for path in entries {
        if cancelled() {
            return false;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else { continue };
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if meta.file_type().is_symlink() {
            continue;
        }
        let tree = match class_of(name) {
            Some(Class::Skip | Class::Unscanned) => continue,
            Some(Class::Report) => Tree::Report,
            Some(Class::Server) => Tree::Server,
            Some(Class::Mask) => {
                if !finding && handed(name) {
                    continue;
                }
                Tree::Mask
            }
            None => {
                if !finding {
                    continue;
                }
                Tree::Unknown
            }
        };
        if !count_tree(&path, name, tree, finding, skip, n) {
            return false;
        }
    }
    true
}

fn count_tree(path: &Path, top: &str, tree: Tree, finding: bool, skip: &HashSet<PathBuf>, n: &mut u64) -> bool {
    if cancelled() {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(path) else { return true };
    if meta.file_type().is_symlink() {
        return true;
    }
    if meta.is_dir() {
        let Ok(kids) = list_dir(path) else { return true };
        for kid in kids {
            if !count_tree(&kid, top, tree, finding, skip, n) {
                return false;
            }
        }
        return true;
    }
    if !meta.is_file() {
        return true;
    }
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else { return true };
    if is_temp_name(name) || name.ends_with(".lock") {
        return true;
    }
    let reportish = matches!(tree, Tree::Report | Tree::Server | Tree::Unknown)
        || (top == "uploads" && !name.ends_with("-pasted.txt"));
    // The same order as `one_file`: a report is counted, then an extension
    // we do not open, then a file the memory pass already rewrote.
    if !finding && reportish {
        *n += 1;
        return true;
    }
    if skipped_ext(name) {
        *n += 1;
        return true;
    }
    if !finding && skip.contains(path) {
        return true;
    }
    *n += 1;
    true
}

fn count_roots(roots: &AiRoots, n: &mut u64) -> bool {
    let one = |root: &Option<PathBuf>, keep: fn(&str) -> bool, n: &mut u64| -> bool {
        match root {
            Some(root) => count_ai_many(std::slice::from_ref(root), keep, n),
            None => true,
        }
    };
    one(&roots.claude, keep_claude, n)
        && one(&roots.codex, keep_codex, n)
        && one(&roots.grok, keep_grok, n)
        && count_ai_many(&roots.gemini, keep_gemini, n)
        && one(&roots.copilot, keep_copilot, n)
        && one(&roots.opencode, keep_opencode, n)
}

fn count_ai_many(roots: &[PathBuf], keep: fn(&str) -> bool, n: &mut u64) -> bool {
    for root in roots {
        if !count_ai(root, root, keep, n) {
            return false;
        }
    }
    true
}

fn count_ai(root: &Path, path: &Path, keep: fn(&str) -> bool, n: &mut u64) -> bool {
    if cancelled() {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(path) else { return true };
    if meta.file_type().is_symlink() {
        return true;
    }
    if meta.is_dir() {
        let Ok(kids) = list_dir(path) else { return true };
        for kid in kids {
            if !count_ai(root, &kid, keep, n) {
                return false;
            }
        }
        return true;
    }
    if !meta.is_file() {
        return true;
    }
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else { return true };
    if ai_skip_ext(name) {
        *n += 1;
        return true;
    }
    if keep(&rel_home(root, path)) {
        *n += 1;
    }
    true
}

fn search(out: &mut dyn Out, roots: &AiRoots) {
    // `begin` already cleared a cancel. Clearing again here dropped one that
    // arrived after the request was accepted and before the walk.
    MASK_FILES.with(|c| c.set(0));
    WINDOW_MAX.with(|c| c.set(0));
    *last() = None;
    if cancelled() {
        out.event(done_now(0, 0, 0, 0, 0, true, Vec::new()));
        return;
    }
    out.progress(Event::SweepProgress {
        phase: "find".into(),
        files_seen: 0,
        files_done: 0,
        skipped: 0,
        folder: String::new(),
        files_total: None,
    });
    let snap = secrets::take_sweep_snap();
    reset_opens(snap.ticket);
    let ticket = snap.ticket;
    let mut stats = Stats::default();
    let mut hits = Hits { batch: Vec::new() };
    let skip = HashSet::new();
    let roster = load_roster();
    let files_total = count_files(&crate::paths::home_dir(), true, &skip, Some(roots));
    if cancelled() {
        clear_opens();
        out.event(done_now(0, 0, 0, 0, 0, true, Vec::new()));
        return;
    }
    let outcome = {
        let secs = secs_of(&snap);
        let mut walk = Walk {
            out,
            home: crate::paths::home_dir(),
            secs: &secs,
            finding: true,
            skip: &skip,
            stats: &mut stats,
            hits: &mut hits,
            phase: "find",
            folder: String::new(),
            since: 0,
            ai_unchecked: Vec::new(),
            replace: &[],
            masks: None,
            files_total,
            bots: &roster.ids,
            cmds: &roster.cmds,
        };
        walk.record_unscanned();
        walk.top_level();
        if !walk.stats.cancelled {
            walk.ai(roots);
        }
        walk.progress_now();
        walk.flush_hits();
        Outcome::from_walk(&walk)
    };
    if outcome.cancelled {
        clear_opens();
        out.event(done_now(0, 0, outcome.report, outcome.skipped, outcome.left_out, true, Vec::new()));
        return;
    }
    *last() = Some(snap);
    out.event(Event::SweepFound {
        ticket,
        skipped: outcome.skipped,
        left_out: outcome.left_out,
        unknown: outcome.unknown,
        unscanned: outcome.unscanned,
        ai_unchecked: outcome.ai_unchecked,
        unread: outcome.unread,
    });
}

fn redact_saved(out: &mut dyn Out, ticket: u64, ids: &[String]) {
    // Same as `search`: a cancel that arrived as this started must stay.
    MASK_FILES.with(|c| c.set(0));
    let snap = match last().take() {
        Some(snap) => snap,
        None => {
            out.event(Event::Error { message: "find them first".into() });
            return;
        }
    };
    if snap.ticket != ticket || !secrets::sweep_still(&snap) {
        out.event(Event::Error { message: "the saved secrets changed; find them again".into() });
        return;
    }
    let ids = dedup_ids(ids);
    let masks = match secrets::masks_for(&snap, &ids) {
        Ok(masks) => masks,
        Err(message) => {
            *last() = Some(snap);
            out.event(Event::Error { message });
            return;
        }
    };
    if cancelled() {
        *last() = Some(snap);
        out.event(done_now(0, 0, 0, 0, 0, true, Vec::new()));
        return;
    }
    // Drop the walk before this flag, so the result goes out while a mask is
    // still marked as running. A socket that closes on that result must not
    // be taken for the sheet closing mid-search.
    let _masking = MaskFlag;
    MASKING.store(true, Ordering::SeqCst);
    let mut stats = Stats::default();
    let mem = memory_first(&masks, &mut stats);
    let skip = mem.skip;
    let mut masked_paths = mem.files;
    let needles = masks.needles();
    let replace: Vec<&[u8]> = needles.iter().map(|s| s.as_bytes()).collect();
    let mut hits = Hits { batch: Vec::new() };
    let roster = load_roster();
    out.progress(Event::SweepProgress {
        phase: "mask".into(),
        files_seen: 0,
        files_done: 0,
        skipped: stats.skipped,
        folder: String::new(),
        files_total: None,
    });
    let files_total = if stats.cancelled {
        None
    } else {
        count_files(&crate::paths::home_dir(), false, &skip, None)
    };
    let outcome = {
        let secs = secs_picked(&snap, &ids);
        let mut walk = Walk {
            out,
            home: crate::paths::home_dir(),
            secs: &secs,
            finding: false,
            skip: &skip,
            stats: &mut stats,
            hits: &mut hits,
            phase: "mask",
            folder: String::new(),
            since: 0,
            ai_unchecked: Vec::new(),
            replace: &replace,
            masks: Some(&masks),
            files_total,
            bots: &roster.ids,
            cmds: &roster.cmds,
        };
        if !walk.stats.cancelled {
            walk.top_level();
        }
        walk.progress_now();
        walk.flush_hits();
        Outcome::from_walk(&walk)
    };
    let mut outcome_places = outcome.places;
    let mut masked_files = outcome.masked;
    let mut skipped = outcome.skipped;
    let missed_keys = if outcome.cancelled {
        join_keys([&mem.left, &mem.failed, &mem.busy])
    } else {
        poke_retry();
        let again = crate::transcript::mask_chats(&masks, Some(&mem.busy), cancelled);
        outcome_places += again.places;
        // `again.failed` is named in `missed` below, so it is not a skipped file too.
        skipped += again.skipped;
        for path in again.files {
            if masked_paths.insert(path) {
                masked_files += 1;
            }
        }
        join_keys([&mem.left, &mem.failed, &again.busy])
            .into_iter()
            .chain(again.failed)
            .chain(again.left)
            .fold(Vec::new(), |mut acc, key| {
                if !acc.contains(&key) {
                    acc.push(key);
                }
                acc
            })
    };
    let home = crate::paths::home_dir();
    let secs = secs_picked(&snap, &ids);
    let missed = missed_keys
        .into_iter()
        .map(|key| {
            let path = crate::paths::transcript_path(&key);
            SweepMissed {
                chat: mask_label(&key, &secs),
                path: mask_label(&display_of(&home, &path), &secs),
                file: file_number(&path),
            }
        })
        .collect();
    out.event(done_now(
        masked_files,
        outcome_places,
        outcome.report,
        skipped,
        outcome.left_out,
        outcome.cancelled,
        missed,
    ));
    if outcome.cancelled {
        *last() = Some(snap);
    }
}

struct Outcome {
    cancelled: bool,
    skipped: u64,
    left_out: u64,
    report: u64,
    masked: u64,
    places: u64,
    unknown: Vec<SweepUnknown>,
    unscanned: Vec<SweepUnscanned>,
    ai_unchecked: Vec<String>,
    unread: Vec<SweepUnread>,
}

impl Outcome {
    fn from_walk(walk: &Walk<'_>) -> Self {
        Self {
            cancelled: walk.stats.cancelled,
            skipped: walk.stats.skipped,
            left_out: walk.stats.left_out,
            report: walk.stats.report_files,
            masked: walk.stats.masked_files,
            places: walk.stats.places,
            unknown: walk
                .stats
                .unknown
                .iter()
                .map(|(name, files)| SweepUnknown { name: mask_label(name, walk.secs), files: *files })
                .collect(),
            unscanned: walk.stats.unscanned.clone(),
            ai_unchecked: walk.ai_unchecked.clone(),
            unread: walk.stats.unread.clone(),
        }
    }
}

struct MemPass {
    skip: HashSet<PathBuf>,
    files: HashSet<PathBuf>,
    busy: Vec<String>,
    failed: Vec<String>,
    left: Vec<String>,
}

fn join_keys(groups: [&Vec<String>; 3]) -> Vec<String> {
    let mut out = Vec::new();
    for group in groups {
        for key in group {
            if !out.contains(key) {
                out.push(key.clone());
            }
        }
    }
    out
}

/// Chats first, under the transcript save's lock, then the other files that
/// live in memory too. Each one says which files it rewrote. A size or a
/// mtime is not a mask.
fn memory_first(masks: &Masks, stats: &mut Stats) -> MemPass {
    let mut pass = MemPass {
        skip: HashSet::new(),
        files: HashSet::new(),
        busy: Vec::new(),
        failed: Vec::new(),
        left: Vec::new(),
    };
    if cancelled() {
        stats.cancelled = true;
        return pass;
    }
    // A test writes a row here, while the files are still as the run left
    // them and before a chat is masked.
    poke_mem();
    let chats = crate::transcript::mask_chats(masks, None, cancelled);
    stats.places += chats.places;
    // `failed` is named in `missed`, so it is not a skipped file too.
    // `skipped` stays: a transcript no chat has open, with no name to show.
    stats.skipped += chats.skipped;
    stats.masked_files += chats.files.len() as u64;
    pass.files.extend(chats.files);
    pass.busy = chats.busy;
    pass.failed = chats.failed;
    pass.left = chats.left;
    if !pass.left.is_empty() {
        stats.cancelled = true;
    }
    if cancelled() {
        stats.cancelled = true;
        return pass;
    }
    let (archive_places, archive_files) = crate::archive_index::scrub(masks);
    stats.places += archive_places;
    stats.masked_files += archive_files;
    let (saved, roster_places) = crate::daemon::mask_roster_and_save(masks);
    stats.places += roster_places;
    if saved {
        let home = crate::paths::home_dir();
        pass.skip.insert(home.join("agents.json"));
        pass.skip.insert(crate::paths::roster_path());
        if roster_places > 0 {
            stats.masked_files += 2;
        }
    }
    let (wait_places, wait_files) = crate::daemon::mask_wait_files(masks);
    stats.places += wait_places;
    stats.masked_files += wait_files;
    let (held_places, held_file) = crate::held::mask_texts(masks);
    stats.places += held_places;
    if held_file {
        stats.masked_files += 1;
    }
    match crate::feedback::mask_texts(masks) {
        Ok(n) if n > 0 => {
            stats.places += n;
            stats.masked_files += 1;
        }
        Ok(_) => {}
        Err(_) => stats.skipped += 1,
    }
    let (log_files, log_skipped, log_places) = crate::log::scrub_in_place(masks);
    if log_skipped {
        stats.skipped += 1;
    }
    stats.places += log_places;
    stats.masked_files += log_files;
    if cancelled() {
        stats.cancelled = true;
    }
    pass
}

#[cfg(test)]
static MEM_HOOK: Mutex<Option<Box<dyn FnOnce() + Send>>> = Mutex::new(None);

fn poke_mem() {
    #[cfg(test)]
    if let Some(hook) = MEM_HOOK.lock().unwrap_or_else(|err| err.into_inner()).take() {
        hook();
    }
}

fn list_dir(path: &Path) -> Result<Vec<PathBuf>, std::io::Error> {
    let mut names: Vec<PathBuf> = fs::read_dir(path)?.flatten().map(|ent| ent.path()).collect();
    names.sort();
    Ok(names)
}

fn with_file<T>(top: &str, path: &Path, f: impl FnOnce() -> T) -> T {
    match top {
        "groups.json" => {
            let _hold = crate::groups::hold_file();
            f()
        }
        "cli-memory" | "cli-lessons" | "cli-shared" | "cli-prompts" | "cli-tell" | "cli-recaps" => {
            let _hold = crate::cli_copies::writing_lock();
            f()
        }
        "routine_runs" => crate::routine_log::with_writing(f),
        "transcripts" => {
            let mut slot = None;
            crate::transcript::between_saves(|| slot = Some(f()));
            slot.expect("between saves")
        }
        // The roster save writes both, and locks them together.
        "agents.json" | "roster.md" => crate::config::with_agents_saved(f),
        // One lock for the folder, the same one a note save takes.
        "memory" => {
            let _hold = crate::memory::hold_dir();
            f()
        }
        // The same lock the save of that file takes. One file, not the walk.
        "shared.md" | "group-memory" | "templates.json" | "archived-groups.json" => {
            let _hold = crate::sys::lock::hold_beside(path);
            f()
        }
        _ => f(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tree {
    Mask,
    Report,
    Server,
    Unknown,
}

struct Walk<'a> {
    out: &'a mut dyn Out,
    home: PathBuf,
    secs: &'a [Sec<'a>],
    finding: bool,
    skip: &'a HashSet<PathBuf>,
    stats: &'a mut Stats,
    hits: &'a mut Hits,
    phase: &'static str,
    folder: String,
    since: u64,
    ai_unchecked: Vec<String>,
    /// Forms to write, including a longer secret a picked value sits inside.
    /// Empty while finding: a find does not write.
    replace: &'a [&'a [u8]],
    masks: Option<&'a Masks>,
    /// `None` until the file list has been counted.
    files_total: Option<u64>,
    /// Registered bot ids. A path names a bot only when the id is here.
    bots: &'a HashSet<String>,
    /// Each bot's command, used to see which programs are in use.
    cmds: &'a [Vec<String>],
}

impl Walk<'_> {
    fn record_unscanned(&mut self) {
        for name in NOT_SCANNED {
            let path = self.home.join(name);
            let present = fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir() && !meta.file_type().is_symlink());
            self.stats.unscanned.push(SweepUnscanned { name: (*name).to_string(), present });
        }
    }

    fn top_level(&mut self) {
        let Ok(entries) = list_dir(&self.home) else { return };
        for path in entries {
            if self.stopped() {
                return;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()).map(str::to_string) else { continue };
            let Ok(meta) = fs::symlink_metadata(&path) else { continue };
            if meta.file_type().is_symlink() {
                self.stats.left_out += 1;
                continue;
            }
            self.enter_folder(&name);
            match class_of(&name) {
                Some(Class::Skip | Class::Unscanned) => {}
                Some(Class::Report) => self.walk_tree(&path, &name, Tree::Report),
                Some(Class::Server) => self.walk_tree(&path, &name, Tree::Server),
                Some(Class::Mask) => {
                    if !self.finding && handed(&name) {
                        continue;
                    }
                    self.walk_tree(&path, &name, Tree::Mask);
                }
                None => {
                    if self.finding {
                        self.walk_tree(&path, &name, Tree::Unknown);
                    }
                }
            }
        }
    }

    fn walk_tree(&mut self, path: &Path, top: &str, tree: Tree) {
        if self.stopped() {
            return;
        }
        let Ok(meta) = fs::symlink_metadata(path) else { return };
        if meta.file_type().is_symlink() {
            self.stats.left_out += 1;
            return;
        }
        if meta.is_dir() {
            let kids = match list_dir(path) {
                Ok(kids) => kids,
                Err(err) => {
                    self.note_failed(path, &err);
                    return;
                }
            };
            for kid in kids {
                if self.stopped() {
                    return;
                }
                self.walk_tree(&kid, top, tree);
            }
            return;
        }
        if !meta.is_file() {
            self.stats.left_out += 1;
            return;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else { return };
        if is_temp_name(name) || name.ends_with(".lock") {
            return;
        }
        if tree == Tree::Unknown {
            *self.stats.unknown.entry(top.to_string()).or_default() += 1;
        }
        self.one_file(path, top, tree);
    }

    fn one_file(&mut self, path: &Path, top: &str, tree: Tree) {
        let Some(name) = path.file_name().and_then(|s| s.to_str()).map(str::to_string) else { return };
        if is_temp_name(&name) || name.ends_with(".lock") {
            return;
        }
        let rel = rel_home(&self.home, path);
        // A chat file is masked with its save. A copy, a `.redo`, or a file in
        // a folder under `transcripts/` is named on a find and not written.
        let reportish = matches!(tree, Tree::Report | Tree::Server | Tree::Unknown)
            || (top == "uploads" && !name.ends_with("-pasted.txt"))
            || (top == "transcripts" && !chat_file(&self.home, path));
        if !self.finding && reportish {
            self.stats.report_files += 1;
            self.note_seen();
            self.stats.done += 1;
            return;
        }
        if skipped_ext(&name) {
            self.stats.left_out += 1;
            self.note_seen();
            self.stats.done += 1;
            return;
        }
        if !self.finding && self.skip.contains(path) {
            return;
        }
        if !self.arm_hook() {
            return;
        }
        self.note_seen();
        let kind = if tree == Tree::Server {
            "server"
        } else if reportish {
            "report"
        } else {
            "mask"
        };
        if is_field_file(&rel) && !reportish {
            self.do_json(path, &rel, top);
        } else {
            self.do_text(path, &rel, top, kind);
        }
    }

    fn do_text(&mut self, path: &Path, rel: &str, top: &str, kind: &str) {
        let write = !self.finding;
        let jsonl = path.extension().and_then(|ext| ext.to_str()) == Some("jsonl");
        if !write && jsonl && kind == "mask" {
            self.find_jsonl(path, rel);
            return;
        }
        let flow = if write {
            let owned = path.to_path_buf();
            let top = top.to_string();
            let lock_path = owned.clone();
            let secs = self.secs;
            let replace = self.replace;
            let masks = self.masks;
            let mut slot = Flow::Skip;
            with_file(&top, &lock_path, || {
                let jsonl = owned.extension().and_then(|ext| ext.to_str()) == Some("jsonl");
                slot = if jsonl {
                    mask_jsonl(&owned, secs, replace, masks)
                } else {
                    stream_file(&owned, secs, true, replace)
                };
            });
            slot
        } else {
            stream_file(path, self.secs, false, &[])
        };
        self.take_flow(flow, path, rel, kind);
    }

    fn do_json(&mut self, path: &Path, rel: &str, top: &str) {
        if self.finding {
            self.json_body(path, rel, top);
            return;
        }
        let owned = path.to_path_buf();
        let rel = rel.to_string();
        let top = top.to_string();
        let lock_path = owned.clone();
        // `top` is only the lock key. Passing it into the closure too would
        // borrow it twice.
        with_file(&top, &lock_path, || self.json_body(&owned, &rel, ""));
    }

    fn json_body(&mut self, path: &Path, rel: &str, _top: &str) {
        let len = fs::symlink_metadata(path).map(|meta| meta.len()).unwrap_or(0);
        if len > JSON_MAX {
            if self.finding {
                let flow = stream_file(path, self.secs, false, &[]);
                self.take_flow(flow, path, rel, "report");
            } else {
                self.stats.skipped += 1;
                self.stats.done += 1;
            }
            return;
        }
        let raw = match fs::read(path) {
            Ok(raw) => raw,
            Err(err) => {
                self.note_failed(path, &err);
                self.stats.done += 1;
                return;
            }
        };
        if raw.is_empty() {
            self.stats.done += 1;
            return;
        }
        if raw[..raw.len().min(8192)].contains(&0) {
            self.stats.left_out += 1;
            self.stats.done += 1;
            return;
        }
        let mut value: Value = match serde_json::from_slice(&raw) {
            Ok(value) => value,
            Err(_) => {
                // The find read the whole file, so it is not a skip. A mask
                // cannot rewrite a value it could not parse.
                if self.finding {
                    let counts = tally(&raw, self.secs);
                    self.emit(path, rel, &counts, "report");
                } else {
                    self.stats.skipped += 1;
                }
                self.stats.done += 1;
                return;
            }
        };
        let keys = mask_keys(rel);
        let mut mask_counts = vec![0u64; self.secs.len()];
        let mut report_counts = vec![0u64; self.secs.len()];
        let mut places = 0u64;
        let changed = fold_json(
            &mut value,
            None,
            keys,
            self.secs,
            self.replace,
            !self.finding,
            0,
            &mut mask_counts,
            &mut report_counts,
            &mut places,
        );
        if self.finding {
            cover_raw(&raw, self.secs, &mask_counts, &mut report_counts);
            self.emit(path, rel, &mask_counts, "mask");
            self.emit(path, rel, &report_counts, "report");
        } else if changed {
            match serde_json::to_vec_pretty(&value) {
                Ok(mut bytes) => {
                    bytes.push(b'\n');
                    poke_rewrite();
                    if crate::paths::write_atomic(path, &bytes).is_ok() {
                        self.stats.masked_files += 1;
                        self.stats.places += places;
                    } else {
                        self.stats.skipped += 1;
                    }
                }
                Err(_) => self.stats.skipped += 1,
            }
        }
        self.stats.done += 1;
    }

    fn take_flow(&mut self, flow: Flow, path: &Path, rel: &str, kind: &str) {
        match flow {
            Flow::Cancel => self.stats.cancelled = true,
            Flow::Skip => {
                self.stats.skipped += 1;
                self.stats.done += 1;
            }
            Flow::LeftOut => {
                self.stats.left_out += 1;
                self.stats.done += 1;
            }
            Flow::Unread(why) => {
                self.note_unread(path, why);
                self.stats.done += 1;
            }
            Flow::Done { counts, changed, places } => {
                if self.finding {
                    self.emit(path, rel, &counts, kind);
                }
                if changed {
                    self.stats.masked_files += 1;
                    self.stats.places += places;
                }
                self.stats.done += 1;
            }
        }
    }

    fn ai(&mut self, roots: &AiRoots) {
        if self.stopped() {
            return;
        }
        self.one_ai("claude", roots.claude.as_ref(), keep_claude);
        if self.stopped() {
            return;
        }
        self.one_ai("codex", roots.codex.as_ref(), keep_codex);
        if self.stopped() {
            return;
        }
        self.one_ai("grok", roots.grok.as_ref(), keep_grok);
        if self.stopped() {
            return;
        }
        self.one_ai_many("gemini", &roots.gemini, keep_gemini);
        if self.stopped() {
            return;
        }
        self.one_ai("copilot", roots.copilot.as_ref(), keep_copilot);
        if self.stopped() {
            return;
        }
        self.one_ai("opencode", roots.opencode.as_ref(), keep_opencode);
        if self.stopped() {
            return;
        }
        self.flush_hits();
        if cli_used("agy", self.cmds) || cli_installed("agy") {
            self.ai_unchecked.push("agy".to_string());
            self.enter_folder("agy");
            self.out.event(Event::SweepAi {
                cli: "agy".into(),
                status: "unchecked".into(),
                root: String::new(),
                scanned: 0,
                hits: 0,
                skipped: 0,
                left_out: 0,
            });
        }
    }

    fn one_ai(&mut self, cli: &str, root: Option<&PathBuf>, keep: fn(&str) -> bool) {
        match root {
            Some(root) => self.one_ai_many(cli, std::slice::from_ref(root), keep),
            None => self.one_ai_many(cli, &[], keep),
        }
    }

    fn one_ai_many(&mut self, cli: &str, roots: &[PathBuf], keep: fn(&str) -> bool) {
        self.flush_hits();
        self.enter_folder(cli);
        let root_show = roots.iter().map(|p| mask_label(&show_path(p), self.secs)).collect::<Vec<_>>().join(", ");
        let before = self.stats.skipped;
        let left_before = self.stats.left_out;
        let mut scanned = 0u64;
        let mut hits = 0u64;
        for root in roots {
            if self.stopped() {
                break;
            }
            let Ok(meta) = fs::symlink_metadata(root) else { continue };
            if meta.file_type().is_symlink() {
                self.stats.left_out += 1;
                continue;
            }
            if !meta.is_dir() {
                continue;
            }
            self.walk_ai(root, root, keep, &mut scanned, &mut hits);
        }
        self.flush_hits();
        let skipped = self.stats.skipped.saturating_sub(before);
        let left_out = self.stats.left_out.saturating_sub(left_before);
        self.out.event(Event::SweepAi {
            cli: cli.to_string(),
            status: "files".into(),
            root: root_show,
            scanned,
            hits,
            skipped,
            left_out,
        });
    }

    fn walk_ai(&mut self, root: &Path, path: &Path, keep: fn(&str) -> bool, scanned: &mut u64, hits: &mut u64) {
        if self.stopped() {
            return;
        }
        let Ok(meta) = fs::symlink_metadata(path) else { return };
        if meta.file_type().is_symlink() {
            self.stats.left_out += 1;
            return;
        }
        if meta.is_dir() {
            let kids = match list_dir(path) {
                Ok(kids) => kids,
                Err(err) => {
                    self.note_failed(path, &err);
                    return;
                }
            };
            for kid in kids {
                if self.stopped() {
                    return;
                }
                self.walk_ai(root, &kid, keep, scanned, hits);
            }
            return;
        }
        if !meta.is_file() {
            self.stats.left_out += 1;
            return;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else { return };
        if ai_skip_ext(name) {
            self.stats.left_out += 1;
            self.note_seen();
            self.stats.done += 1;
            return;
        }
        let rel = rel_home(root, path);
        if !keep(&rel) {
            return;
        }
        if !self.arm_hook() {
            return;
        }
        self.note_seen();
        match stream_file(path, self.secs, false, &[]) {
            Flow::Cancel => self.stats.cancelled = true,
            Flow::Skip => {
                self.stats.skipped += 1;
                self.stats.done += 1;
            }
            Flow::LeftOut => {
                self.stats.left_out += 1;
                self.stats.done += 1;
            }
            Flow::Unread(why) => {
                self.note_unread(path, why);
                self.stats.done += 1;
            }
            Flow::Done { counts, .. } => {
                *scanned += 1;
                *hits += counts.iter().sum::<u64>();
                let shown = show_path(path);
                self.emit(path, &shown, &counts, "ai");
                self.stats.done += 1;
            }
        }
    }

    fn find_jsonl(&mut self, path: &Path, rel: &str) {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(err) => {
                self.note_failed(path, &err);
                self.stats.done += 1;
                return;
            }
        };
        let mut reader = std::io::BufReader::new(file);
        let mut line = Vec::new();
        let mut mask_counts = vec![0u64; self.secs.len()];
        let mut report_counts = vec![0u64; self.secs.len()];
        loop {
            if cancelled() {
                self.stats.cancelled = true;
                return;
            }
            line.clear();
            let n = match reader.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Ok(n) => n,
                Err(err) => {
                    self.note_failed(path, &err);
                    self.stats.done += 1;
                    return;
                }
            };
            let nl = line.last() == Some(&b'\n');
            let body = if nl { &line[..n - 1] } else { &line[..n] };
            let (mask_add, report_add) = jsonl_line_counts(body, self.secs);
            for i in 0..mask_counts.len() {
                mask_counts[i] += mask_add[i];
                report_counts[i] += report_add[i];
            }
        }
        self.emit(path, rel, &mask_counts, "mask");
        self.emit(path, rel, &report_counts, "report");
        self.stats.done += 1;
    }

    fn emit(&mut self, real: &Path, shown: &str, counts: &[u64], kind: &str) {
        if !self.finding || counts.iter().all(|n| *n == 0) {
            return;
        }
        let path = mask_label(shown, self.secs);
        let file = file_number(real);
        for (i, n) in counts.iter().copied().enumerate() {
            if n == 0 {
                continue;
            }
            let hit = SweepHit {
                id: self.secs[i].id.to_string(),
                name: self.secs[i].name.to_string(),
                path: path.clone(),
                count: n,
                kind: kind.to_string(),
                file,
                bot: bot_of(&self.home, real, self.bots),
            };
            self.push_hit(hit);
        }
    }

    fn push_hit(&mut self, hit: SweepHit) {
        if hit.count == 0 {
            return;
        }
        self.hits.batch.push(hit);
        if self.hits.batch.len() >= HIT_BATCH {
            self.flush_hits();
        }
    }

    fn flush_hits(&mut self) {
        if self.hits.batch.is_empty() {
            return;
        }
        let hits = std::mem::take(&mut self.hits.batch);
        self.out.event(Event::SweepHits { hits });
    }

    fn note_seen(&mut self) {
        self.stats.seen += 1;
        self.since += 1;
        if self.since >= u64::from(PROGRESS_EVERY) {
            self.progress_now();
        }
    }

    fn enter_folder(&mut self, name: &str) {
        if self.folder != name {
            self.folder = name.to_string();
            self.progress_now();
        }
    }

    fn progress_now(&mut self) {
        self.since = 0;
        self.out.progress(Event::SweepProgress {
            phase: self.phase.to_string(),
            files_seen: self.stats.seen,
            files_done: self.stats.done,
            skipped: self.stats.skipped,
            folder: mask_label(&self.folder, self.secs),
            files_total: self.files_total,
        });
    }

    fn note_failed(&mut self, path: &Path, err: &std::io::Error) {
        match why_of(err) {
            Some(why) => self.note_unread(path, why),
            None => self.stats.skipped += 1,
        }
    }

    fn note_unread(&mut self, path: &Path, why: &str) {
        self.stats.skipped += 1;
        if !self.finding || self.stats.unread.len() >= UNREAD_CAP {
            return;
        }
        let shown = display_of(&self.home, path);
        self.stats.unread.push(SweepUnread {
            path: mask_label(&shown, self.secs),
            why: why.to_string(),
            file: file_number(path),
            bot: bot_of(&self.home, path, self.bots),
        });
    }

    fn stopped(&mut self) -> bool {
        if cancelled() {
            self.stats.cancelled = true;
            true
        } else {
            false
        }
    }

    fn arm_hook(&mut self) -> bool {
        if self.stats.cancelled || cancelled() {
            self.stats.cancelled = true;
            return false;
        }
        let n = MASK_FILES.with(|cell| {
            let n = cell.get().saturating_add(1);
            cell.set(n);
            n
        });
        let at = CANCEL_AT.with(|cell| cell.get());
        if at > 0 && n >= at {
            CANCEL.store(true, Ordering::SeqCst);
            self.stats.cancelled = true;
            return false;
        }
        true
    }
}

/// A `.jsonl` sitting in `transcripts/` itself. That is what `mask_chats`
/// rewrites. One in a folder under it is not.
fn chat_file(home: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(home) else { return false };
    let mut parts = rel.components();
    match (parts.next(), parts.next(), parts.next()) {
        (Some(top), Some(file), None) => {
            top.as_os_str() == "transcripts"
                && file.as_os_str().to_str().is_some_and(|name| name.ends_with(".jsonl"))
        }
        _ => false,
    }
}

fn handed(top: &str) -> bool {
    matches!(
        top,
        "archive-index"
            | "waits"
            | "crew.log"
            | "crew.log.1"
            | "held-sends.json"
            | "feedback.json"
            | "transcripts"
    )
}

fn is_field_file(rel: &str) -> bool {
    matches!(
        rel,
        "agents.json"
            | "groups.json"
            | "archived-groups.json"
            | "templates.json"
            | "pending-focus.json"
            | "feedback.json"
            | "held-sends.json"
    ) || (rel.starts_with("waits/") && rel.ends_with(".json"))
        || (rel.starts_with("archive/") && rel.ends_with("/meta.json"))
}

fn mask_keys(rel: &str) -> &'static [&'static str] {
    if rel == "groups.json" {
        &["name"]
    } else if rel == "templates.json" {
        &["name", "description", "memory", "role"]
    } else if rel == "pending-focus.json" {
        &["body", "name"]
    } else if rel == "feedback.json" {
        &["reason", "quote", "text"]
    } else if rel == "held-sends.json" {
        &["text", "body"]
    } else if rel.starts_with("waits/") && rel.ends_with(".json") {
        &["text", "what", "task"]
    } else if rel.starts_with("archive/") && rel.ends_with("/meta.json") {
        &["name", "task"]
    } else if rel == "agents.json" || rel == "archived-groups.json" {
        &["name", "title", "description", "role", "prompt"]
    } else {
        &[]
    }
}

fn tally(hay: &[u8], secs: &[Sec<'_>]) -> Vec<u64> {
    let mut counts = vec![0u64; secs.len()];
    add_counts(&mut counts, hay, secs);
    counts
}

/// What a JSONL line will rewrite, and what it will only report. A line that
/// parses counts string values as maskable. A key, a number, or any other
/// non-string is report: it is named and not rewritten. Bytes the parsed
/// value does not show are reported too. A line that does not parse is
/// counted as bytes, which is how it is rewritten.
fn jsonl_line_counts(body: &[u8], secs: &[Sec<'_>]) -> (Vec<u64>, Vec<u64>) {
    let mut mask = vec![0u64; secs.len()];
    let mut report = vec![0u64; secs.len()];
    if let Ok(text) = std::str::from_utf8(body) {
        if let Ok(value) = serde_json::from_str::<Value>(text) {
            json_value_counts(&value, secs, &mut mask, &mut report);
            cover_raw(body, secs, &mask, &mut report);
            return (mask, report);
        }
    }
    add_counts(&mut mask, body, secs);
    (mask, report)
}

/// The parsed value's text can differ from the bytes. The difference is
/// reported and not rewritten.
fn cover_raw(raw: &[u8], secs: &[Sec<'_>], mask: &[u64], report: &mut [u64]) {
    for (i, sec) in secs.iter().enumerate() {
        let seen = ranges(raw, &sec.forms).len() as u64;
        let walked = mask[i].saturating_add(report[i]);
        if seen > walked {
            report[i] += seen - walked;
        }
    }
}

fn json_value_counts(value: &Value, secs: &[Sec<'_>], mask: &mut [u64], report: &mut [u64]) {
    match value {
        Value::String(text) => add_counts(mask, text.as_bytes(), secs),
        Value::Array(items) => {
            for item in items {
                json_value_counts(item, secs, mask, report);
            }
        }
        Value::Object(map) => {
            for (key, child) in map {
                add_counts(report, key.as_bytes(), secs);
                json_value_counts(child, secs, mask, report);
            }
        }
        _ => add_counts(report, value.to_string().as_bytes(), secs),
    }
}

fn add_counts(into: &mut [u64], hay: &[u8], secs: &[Sec<'_>]) {
    for (i, sec) in secs.iter().enumerate() {
        into[i] += ranges(hay, &sec.forms).len() as u64;
    }
}

fn fold_json(
    value: &mut Value,
    key: Option<&str>,
    keys: &[&str],
    secs: &[Sec<'_>],
    replace: &[&[u8]],
    write: bool,
    depth: u32,
    mask_counts: &mut [u64],
    report_counts: &mut [u64],
    places: &mut u64,
) -> bool {
    if depth >= DEPTH_MAX {
        if let Ok(text) = serde_json::to_string(value) {
            add_counts(report_counts, text.as_bytes(), secs);
        }
        return false;
    }
    match value {
        Value::String(text) => {
            let maskable = key.is_some_and(|k| keys.contains(&k));
            if maskable {
                add_counts(mask_counts, text.as_bytes(), secs);
            } else {
                add_counts(report_counts, text.as_bytes(), secs);
            }
            if !(write && maskable) {
                return false;
            }
            let Some((next, n)) = mask_bytes(text.as_bytes(), replace) else { return false };
            let Ok(s) = String::from_utf8(next) else { return false };
            *text = s;
            *places += n;
            true
        }
        Value::Array(items) => {
            let mut changed = false;
            for item in items {
                changed = fold_json(item, key, keys, secs, replace, write, depth + 1, mask_counts, report_counts, places) | changed;
            }
            changed
        }
        Value::Object(map) => {
            let mut changed = false;
            let names: Vec<String> = map.keys().cloned().collect();
            for name in names {
                if let Some(child) = map.get_mut(&name) {
                    changed = fold_json(child, Some(&name), keys, secs, replace, write, depth + 1, mask_counts, report_counts, places) | changed;
                }
            }
            changed
        }
        // A number (or anything else that is not a string) is reported and
        // left as it is. Rewriting it would change the type.
        _ => {
            add_counts(report_counts, value.to_string().as_bytes(), secs);
            false
        }
    }
}

fn ai_skip_ext(name: &str) -> bool {
    matches!(ext_of(name).as_str(), "gz" | "zip" | "sqlite" | "db")
}

fn ext_of(name: &str) -> String {
    Path::new(name).extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase()
}

fn keep_claude(rel: &str) -> bool {
    rel == "history.jsonl" || (rel.split('/').next() == Some("projects") && rel.contains('/') && rel.ends_with(".jsonl"))
}

fn keep_codex(rel: &str) -> bool {
    if rel == "history.jsonl" {
        return true;
    }
    let top = rel.split('/').next().unwrap_or("");
    (top == "sessions" || top == "archived_sessions") && rel.contains('/') && rel.ends_with(".jsonl")
}

fn keep_grok(rel: &str) -> bool {
    if rel == "logs/unified.jsonl" {
        return true;
    }
    rel.split('/').next() == Some("sessions")
        && rel.contains('/')
        && matches!(ext_of(rel).as_str(), "json" | "jsonl" | "txt" | "md")
}

fn keep_gemini(rel: &str) -> bool {
    matches!(ext_of(rel).as_str(), "json" | "jsonl") && rel.split('/').any(|part| part == "chats")
}

fn keep_copilot(rel: &str) -> bool {
    if !rel.ends_with(".jsonl") {
        return false;
    }
    if rel == "history-session-state.jsonl" || rel.ends_with("/history-session-state.jsonl") {
        return true;
    }
    let top = rel.split('/').next().unwrap_or("");
    (top == "session-state" || top == "history-session-state") && rel.contains('/')
}

fn keep_opencode(rel: &str) -> bool {
    matches!(ext_of(rel).as_str(), "json" | "jsonl")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caller::Caller;
    use crate::config::AgentConfig;
    use crate::paths::testing::with_home;
    use crate::protocol::Event;
    use std::fs;
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::Ordering;

    const VALUE: &str = "REDFOXTOKEN111AAAA";
    const OTHER: &str = "BLUEDOGTOKEN222BBBB";

    struct Bag {
        events: Vec<Event>,
    }

    impl Out for Bag {
        fn progress(&mut self, ev: Event) {
            self.events.push(ev);
        }
        fn event(&mut self, ev: Event) {
            self.events.push(ev);
        }
    }

    struct Flags;
    impl Flags {
        fn new() -> Self {
            reset_sweep();
            Flags
        }
    }
    impl Drop for Flags {
        fn drop(&mut self) {
            reset_sweep();
        }
    }

    fn reset_sweep() {
        CANCEL.store(false, Ordering::SeqCst);
        MASKING.store(false, Ordering::SeqCst);
        BUSY.store(false, Ordering::SeqCst);
        CANCEL_AT.with(|c| c.set(0));
        MASK_FILES.with(|c| c.set(0));
        CHUNK_LEN.with(|c| c.set(0));
        WINDOW_MAX.with(|c| c.set(0));
        *last() = None;
        clear_opens();
        clear_hooks();
        INSTALLED.with(|cell| *cell.borrow_mut() = Some(std::collections::HashSet::new()));
        // Chats and the roster are one for the process. A finished test's
        // chat has line positions for another home, and a bot it left would
        // be saved over this home's `agents.json`.
        crate::transcript::forget_all_for_test();
        crate::daemon::test_clear_agents();
    }

    fn arm(n: u32) {
        CANCEL_AT.with(|c| c.set(n));
    }

    fn no_ai() -> AiRoots {
        AiRoots { claude: None, codex: None, grok: None, gemini: Vec::new(), copilot: None, opencode: None }
    }

    fn find(roots: &AiRoots) -> Vec<Event> {
        let mut bag = Bag { events: Vec::new() };
        search(&mut bag, roots);
        bag.events
    }

    fn find_home() -> Vec<Event> {
        find(&no_ai())
    }

    fn mask(ticket: u64, ids: &[&str]) -> Vec<Event> {
        let mut bag = Bag { events: Vec::new() };
        let ids: Vec<String> = ids.iter().map(|id| (*id).to_string()).collect();
        redact_saved(&mut bag, ticket, &ids);
        bag.events
    }

    fn hits(events: &[Event]) -> Vec<SweepHit> {
        events
            .iter()
            .filter_map(|ev| match ev {
                Event::SweepHits { hits } => Some(hits.clone()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    fn count_of(events: &[Event], suffix: &str, kind: &str) -> u64 {
        hits(events).into_iter().filter(|hit| hit.path.ends_with(suffix) && hit.kind == kind).map(|hit| hit.count).sum()
    }

    fn places_of(events: &[Event]) -> u64 {
        events
            .iter()
            .find_map(|ev| match ev {
                Event::SweepDone { masked, .. } => Some(*masked),
                _ => None,
            })
            .expect("done")
    }

    fn ticket_of(events: &[Event]) -> u64 {
        events
            .iter()
            .find_map(|ev| match ev {
                Event::SweepFound { ticket, .. } => Some(*ticket),
                _ => None,
            })
            .expect("found")
    }

    fn err_of(events: &[Event]) -> String {
        events
            .iter()
            .find_map(|ev| match ev {
                Event::Error { message } => Some(message.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn assert_clean(events: &[Event], value: &str) {
        for ev in events {
            let text = serde_json::to_string(ev).expect("event");
            assert!(!text.contains(value));
        }
    }

    fn put(home: &Path, rel: &str, body: &str) {
        let path = home.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, body).unwrap();
    }

    fn read(home: &Path, rel: &str) -> String {
        fs::read_to_string(home.join(rel)).unwrap()
    }

    fn keep(name: &str, value: &str) {
        secrets::keep_for_test(name, value);
    }

    fn install(names: &[&str]) {
        INSTALLED.with(|cell| {
            *cell.borrow_mut() = Some(names.iter().map(|name| (*name).to_string()).collect());
        });
    }

    fn put_bot(id: &str, name: &str, value: &str) {
        secrets::with_store(|store, vault| {
            store.put(
                secrets::NewSecret {
                    name: name.into(),
                    about: None,
                    scope: secrets::Scope::Bot(id.into()),
                    storage: secrets::Storage::Memory,
                    keychain: false,
                    domains: Vec::new(),
                    value: zeroize::Zeroizing::new(value.into()),
                    shown: false,
                    account: None,
                    agent: None,
                },
                1,
                vault,
            )
        })
        .unwrap();
    }

    struct Rm(PathBuf);
    impl Drop for Rm {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_value_split_across_two_reads_counts_once() {
        with_home("sweep-split", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let snap = secrets::take_sweep_snap();
            let maxf = snap.secrets.iter().flat_map(|sec| sec.forms().iter()).map(|form| form.len()).max().unwrap();
            drop(snap);
            CHUNK_LEN.with(|c| c.set(maxf - 1 + 64));
            let home = crate::paths::home_dir();
            let mut body = vec![1u8; 60];
            body.extend_from_slice(VALUE.as_bytes());
            body.extend(std::iter::repeat(1u8).take(maxf + 64));
            fs::create_dir_all(home.join("memory")).unwrap();
            fs::write(home.join("memory/split.txt"), body).unwrap();
            let events = find_home();
            assert_eq!(count_of(&events, "memory/split.txt", "mask"), 1);
            assert_clean(&events, VALUE);
        });
    }

    #[test]
    fn a_long_line_stays_in_a_small_window() {
        with_home("sweep-wide", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            fs::create_dir_all(home.join("memory")).unwrap();
            let mut file = fs::File::create(home.join("memory/wide.txt")).unwrap();
            let pad = vec![1u8; 1024 * 1024];
            for _ in 0..4 {
                std::io::Write::write_all(&mut file, &pad).unwrap();
            }
            std::io::Write::write_all(&mut file, VALUE.as_bytes()).unwrap();
            for _ in 0..4 {
                std::io::Write::write_all(&mut file, &pad).unwrap();
            }
            drop(file);
            let events = find_home();
            assert_eq!(count_of(&events, "memory/wide.txt", "mask"), 1);
            let widest = window_max();
            assert!(widest > 200_000 && widest < 1_000_000, "{widest}");
        });
    }

    #[test]
    fn a_json_escaped_value_counts_once() {
        with_home("sweep-esc", || {
            let _flags = Flags::new();
            let value = "pre\"mid\\end\n한ZZZZ";
            keep("ALPHAKEY", value);
            let home = crate::paths::home_dir();
            let written = serde_json::to_string(value).unwrap();
            put(&home, "memory/escaped.txt", &written);
            let events = find_home();
            assert_eq!(count_of(&events, "memory/escaped.txt", "mask"), 1);
            assert_clean(&events, value);
        });
    }

    #[test]
    fn masking_one_secret_leaves_the_other() {
        with_home("sweep-one", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            keep("BETAKEY", OTHER);
            let home = crate::paths::home_dir();
            put(&home, "memory/note.md", &format!("{VALUE}\n{OTHER}\n"));
            let events = find_home();
            assert_eq!(count_of(&events, "memory/note.md", "mask"), 1 + 1);
            assert_clean(&events, VALUE);
            assert_clean(&events, OTHER);
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            let body = read(&home, "memory/note.md");
            assert!(!body.contains(VALUE));
            assert!(body.contains(OTHER));
            assert!(body.contains(secrets::MASK));
        });
    }

    #[test]
    fn the_same_name_in_two_scopes_is_two_ids() {
        with_home("sweep-scope", || {
            let _flags = Flags::new();
            keep("TOKEN", VALUE);
            put_bot("bot1", "TOKEN", OTHER);
            let home = crate::paths::home_dir();
            put(&home, "memory/note.md", &format!("{VALUE} {OTHER}"));
            let events = find_home();
            let found = hits(&events);
            assert!(found.iter().any(|hit| hit.id == "all/TOKEN" && hit.count == 1));
            assert!(found.iter().any(|hit| hit.id == "bot/bot1/TOKEN" && hit.count == 1));
            let _ = mask(ticket_of(&events), &["all/TOKEN"]);
            let body = read(&home, "memory/note.md");
            assert!(!body.contains(VALUE));
            assert!(body.contains(OTHER));
        });
    }

    #[test]
    fn a_mask_needs_the_secrets_from_the_find() {
        with_home("sweep-stale", || {
            let _flags = Flags::new();
            let events = mask(1, &["all/ALPHAKEY"]);
            assert_eq!(err_of(&events), "find them first");

            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "memory/note.md", VALUE);
            let events = find_home();
            let ticket = ticket_of(&events);
            let events = mask(ticket, &[]);
            assert_eq!(err_of(&events), "pick at least one secret");
            assert!(last().is_some());

            let events = mask(ticket, &["all/NO_SUCH"]);
            assert_eq!(err_of(&events), "unknown secret all/NO_SUCH");
            assert!(last().is_some());
            assert_eq!(read(&home, "memory/note.md"), VALUE);

            keep("GAMMAKEY", "GREENHEN3333CCCC");
            let events = mask(ticket, &["all/ALPHAKEY"]);
            assert_eq!(err_of(&events), "the saved secrets changed; find them again");
            assert!(last().is_none());
            assert_eq!(read(&home, "memory/note.md"), VALUE);
        });
    }

    #[test]
    fn words_on_a_bot_are_masked_and_the_command_stays() {
        with_home("sweep-agent", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let snap = secrets::take_sweep_snap();
            let ids: Vec<String> = snap.secrets.iter().map(|sec| sec.id.clone()).collect();
            let masks = secrets::masks_for(&snap, &ids).unwrap();
            let mut cfg: AgentConfig = serde_json::from_str(&format!(
                r#"{{"id":"bot","name":"{VALUE}","cmd":["echo","{VALUE}"],"api_key":"{VALUE}","title":"t {VALUE}","routines":[{{"id":"r","name":"n {VALUE}","prompt":"p {VALUE}","schedule":"0 * * * *"}}]}}"#
            ))
            .unwrap();
            mask_agent_config(&mut cfg, &masks);
            assert_eq!(cfg.name, secrets::MASK);
            assert_eq!(cfg.cmd[1], VALUE);
            assert_eq!(cfg.api_key.as_deref(), Some(VALUE));
            assert_eq!(cfg.title.as_deref(), Some(format!("t {}", secrets::MASK)).as_deref());
            assert_eq!(cfg.routines[0].name, format!("n {}", secrets::MASK));
            assert_eq!(cfg.routines[0].prompt, format!("p {}", secrets::MASK));
            assert_eq!(cfg.id, "bot");
        });
    }

    #[test]
    fn field_files_mask_words_and_keep_the_rest() {
        with_home("sweep-fields", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(
                &home,
                "agents.json",
                &format!(
                    r#"{{"agents":[{{"id":"bot","name":"n {VALUE}","cmd":["echo","{VALUE}"],"api_key":"{VALUE}","title":"t {VALUE}","note":"keep {VALUE}"}}],"extra":"keep {VALUE}"}}"#
                ),
            );
            put(
                &home,
                "groups.json",
                &format!(r#"[{{"id":"g","name":"g {VALUE}","path":"{VALUE}","items":["{VALUE}"]}}]"#),
            );
            put(
                &home,
                "archived-groups.json",
                &format!(
                    r#"[{{"group":{{"id":"g","name":"g {VALUE}","items":[]}},"bots":[{{"id":"b","name":"n {VALUE}","cmd":["{VALUE}"],"title":"t {VALUE}"}}],"archived_at":1}}]"#
                ),
            );
            put(
                &home,
                "archive/bot/1/meta.json",
                &format!(r#"{{"agent":"bot1","name":"{VALUE}","task":"do {VALUE}","reason":"because {VALUE}"}}"#),
            );
            let events = find_home();
            assert!(count_of(&events, "agents.json", "mask") >= 2);
            assert!(count_of(&events, "agents.json", "report") >= 3);
            assert!(count_of(&events, "groups.json", "mask") >= 1);
            assert!(count_of(&events, "groups.json", "report") >= 1);
            assert_eq!(count_of(&events, "archive/bot/1/meta.json", "mask"), 2);
            assert_eq!(count_of(&events, "archive/bot/1/meta.json", "report"), 1);
            let _ = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            let agents: serde_json::Value = serde_json::from_str(&read(&home, "agents.json")).unwrap();
            assert_eq!(agents["agents"][0]["name"], format!("n {}", secrets::MASK));
            assert_eq!(agents["agents"][0]["cmd"][1], VALUE);
            assert_eq!(agents["agents"][0]["api_key"], VALUE);
            assert_eq!(agents["agents"][0]["note"], format!("keep {VALUE}"));
            assert_eq!(agents["extra"], format!("keep {VALUE}"));
            assert_eq!(agents["agents"][0]["id"], "bot");
            let groups: serde_json::Value = serde_json::from_str(&read(&home, "groups.json")).unwrap();
            assert_eq!(groups[0]["name"], format!("g {}", secrets::MASK));
            assert_eq!(groups[0]["path"], VALUE);
            assert_eq!(groups[0]["items"][0], VALUE);
            assert_eq!(groups[0]["id"], "g");
            let archived: serde_json::Value = serde_json::from_str(&read(&home, "archived-groups.json")).unwrap();
            assert_eq!(archived[0]["group"]["name"], format!("g {}", secrets::MASK));
            assert_eq!(archived[0]["bots"][0]["name"], format!("n {}", secrets::MASK));
            assert_eq!(archived[0]["bots"][0]["title"], format!("t {}", secrets::MASK));
            assert_eq!(archived[0]["bots"][0]["cmd"][0], VALUE);
            assert_eq!(archived[0]["bots"][0]["id"], "b");
            let meta: serde_json::Value = serde_json::from_str(&read(&home, "archive/bot/1/meta.json")).unwrap();
            assert_eq!(meta["name"], secrets::MASK);
            assert_eq!(meta["task"], format!("do {}", secrets::MASK));
            assert_eq!(meta["reason"], format!("because {VALUE}"));
            assert_eq!(meta["agent"], "bot1");
        });
    }

    #[test]
    fn waits_mask_the_task_and_leave_a_parked_id() {
        with_home("sweep-waits", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "waits/bot.json", &format!(r#"{{"epoch":1,"parked":["{VALUE}"],"task":"{VALUE}","text":"say {VALUE}"}}"#));
            let events = find_home();
            assert!(count_of(&events, "waits/bot.json", "mask") >= 1);
            assert!(count_of(&events, "waits/bot.json", "report") >= 1);
            let _ = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            let body = read(&home, "waits/bot.json");
            assert!(body.contains(VALUE), "{body}");
            assert!(body.contains(secrets::MASK));
            let saved: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(saved["parked"][0], VALUE);
            assert_eq!(saved["task"], secrets::MASK);
        });
    }

    #[test]
    fn a_report_file_is_named_and_not_rewritten() {
        with_home("sweep-report", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "cli-sessions/bot1", &format!("sess\n{VALUE}\n"));
            put(&home, "uploads/shot.txt", VALUE);
            put(&home, "uploads/1-pasted.txt", VALUE);
            put(&home, "remotes.json", &format!(r#"{{"host":"{VALUE}"}}"#));
            put(&home, "skills/run.sh", &format!("echo {VALUE}\n"));
            put(&home, "secret-sessions/a.json", VALUE);
            let events = find_home();
            assert!(count_of(&events, "cli-sessions/bot1", "report") >= 1);
            assert!(count_of(&events, "uploads/shot.txt", "report") >= 1);
            assert!(count_of(&events, "uploads/1-pasted.txt", "mask") >= 1);
            assert!(count_of(&events, "remotes.json", "report") >= 1);
            assert!(count_of(&events, "skills/run.sh", "report") >= 1);
            assert!(count_of(&events, "secret-sessions/a.json", "report") >= 1);
            let _ = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert_eq!(read(&home, "cli-sessions/bot1"), format!("sess\n{VALUE}\n"));
            assert_eq!(read(&home, "uploads/shot.txt"), VALUE);
            assert!(!read(&home, "uploads/1-pasted.txt").contains(VALUE));
            assert!(read(&home, "remotes.json").contains(VALUE));
            assert!(read(&home, "skills/run.sh").contains(VALUE));
            assert_eq!(read(&home, "secret-sessions/a.json"), VALUE);
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_not_followed() {
        with_home("sweep-link", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            let outside = std::env::temp_dir().join(format!("cw-out-{}-link", std::process::id()));
            let _rm = Rm(outside.clone());
            fs::create_dir_all(&outside).unwrap();
            fs::write(outside.join("secret.txt"), VALUE).unwrap();
            std::os::unix::fs::symlink(&outside, home.join("linked")).unwrap();
            let events = find_home();
            assert!(hits(&events).iter().all(|hit| !hit.path.contains("linked") && !hit.path.contains("secret.txt")));
            let found = events.iter().find_map(|ev| match ev {
                Event::SweepFound { unknown, left_out, .. } => Some((unknown, *left_out)),
                _ => None,
            });
            let (unknown, left_out) = found.unwrap();
            assert!(unknown.iter().all(|row| row.name != "linked"));
            assert!(left_out >= 1);
        });
    }

    #[test]
    fn an_unknown_file_is_counted_and_not_rewritten() {
        with_home("sweep-odd", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "odd-file.txt", VALUE);
            let events = find_home();
            let unknown = events.iter().find_map(|ev| match ev {
                Event::SweepFound { unknown, .. } => Some(unknown.clone()),
                _ => None,
            });
            let unknown = unknown.unwrap();
            assert!(unknown.iter().any(|row| row.name == "odd-file.txt" && row.files == 1));
            assert!(count_of(&events, "odd-file.txt", "report") >= 1);
            let _ = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert_eq!(read(&home, "odd-file.txt"), VALUE);
        });
    }

    #[test]
    fn repo_folders_are_listed_and_not_opened() {
        with_home("sweep-repo", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "worktrees/repo/.env", &format!("TOKEN={VALUE}\n"));
            let events = find_home();
            let unscanned = events.iter().find_map(|ev| match ev {
                Event::SweepFound { unscanned, .. } => Some(unscanned.clone()),
                _ => None,
            });
            let unscanned = unscanned.unwrap();
            assert!(unscanned.iter().any(|row| row.name == "worktrees" && row.present));
            for name in ["remote-work", "cargo-target", "bot-target"] {
                assert!(unscanned.iter().any(|row| row.name == name && !row.present), "{name}");
            }
            assert!(hits(&events).iter().all(|hit| !hit.path.contains("worktrees")));
            let _ = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(read(&home, "worktrees/repo/.env").contains(VALUE));
        });
    }

    #[test]
    fn ai_chats_are_counted_per_file_and_not_rewritten() {
        with_home("sweep-ai", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let ai = std::env::temp_dir().join(format!("cw-ai-{}-sweep", std::process::id()));
            let _rm = Rm(ai.clone());
            let _ = fs::remove_dir_all(&ai);
            let write = |rel: &str, body: &str| {
                let path = ai.join(rel);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, body).unwrap();
            };
            write("claude/history.jsonl", VALUE);
            write("claude/projects/p/subagents/a.jsonl", VALUE);
            write("claude/projects/p/tool-results/b.jsonl", VALUE);
            write("claude/settings.json", VALUE);
            write("codex/history.jsonl", VALUE);
            write("codex/archived_sessions/old.jsonl", VALUE);
            write("codex/sessions/s.jsonl", VALUE);
            write("gemini/hash/chats/session.jsonl", VALUE);
            write("gemini/hash/notes.json", VALUE);
            write("copilot/session-state/x.jsonl", VALUE);
            write("copilot/session-store.db", VALUE);
            write("opencode/session.json", VALUE);
            let roots = AiRoots {
                claude: Some(ai.join("claude")),
                codex: Some(ai.join("codex")),
                grok: None,
                gemini: vec![ai.join("gemini")],
                copilot: Some(ai.join("copilot")),
                opencode: Some(ai.join("opencode")),
            };
            let events = find(&roots);
            assert_eq!(count_of(&events, "history.jsonl", "ai"), 2);
            assert!(count_of(&events, "subagents/a.jsonl", "ai") >= 1);
            assert!(count_of(&events, "tool-results/b.jsonl", "ai") >= 1);
            assert_eq!(count_of(&events, "settings.json", "ai"), 0);
            assert!(count_of(&events, "archived_sessions/old.jsonl", "ai") >= 1);
            assert!(count_of(&events, "chats/session.jsonl", "ai") >= 1);
            assert_eq!(count_of(&events, "notes.json", "ai"), 0);
            assert!(count_of(&events, "session-state/x.jsonl", "ai") >= 1);
            assert_eq!(count_of(&events, "session-store.db", "ai"), 0);
            assert!(count_of(&events, "opencode/session.json", "ai") >= 1);
            let ai_events: Vec<&Event> = events
                .iter()
                .filter(|ev| matches!(ev, Event::SweepAi { .. }))
                .collect();
            assert!(ai_events.iter().any(|ev| matches!(ev, Event::SweepAi { cli, status, scanned, .. } if cli == "grok" && status == "files" && *scanned == 0)));
            assert!(ai_events.iter().all(|ev| !matches!(ev, Event::SweepAi { cli, .. } if cli == "agy")));
            assert!(ai_events.iter().any(|ev| matches!(ev, Event::SweepAi { cli, skipped, left_out, .. } if cli == "copilot" && *skipped == 0 && *left_out >= 1)));
            let unchecked = events.iter().find_map(|ev| match ev {
                Event::SweepFound { ai_unchecked, .. } => Some(ai_unchecked.clone()),
                _ => None,
            });
            assert!(unchecked.unwrap().is_empty());
            assert_eq!(fs::read(ai.join("claude/history.jsonl")).unwrap(), VALUE.as_bytes());
            assert_clean(&events, VALUE);
        });
    }

    #[test]
    fn the_total_arrives_after_the_list_and_masked_counts_places() {
        with_home("sweep-total", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "shared.md", &format!("{VALUE}\n{VALUE}\n"));
            let events = find_home();
            assert!(events.iter().any(|ev| matches!(ev, Event::SweepProgress { phase, files_total: None, .. } if phase == "find")));
            let (done, total) = events.iter().rev().find_map(|ev| match ev {
                Event::SweepProgress { phase, files_done, files_total, .. } if phase == "find" => Some((*files_done, *files_total)),
                _ => None,
            }).expect("progress");
            assert_eq!(total, Some(done));
            assert!(done >= 1);
            let masked = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            let places = masked.iter().find_map(|ev| match ev {
                Event::SweepDone { masked_files, masked, .. } => Some((*masked_files, *masked)),
                _ => None,
            }).expect("done");
            assert_eq!(places, (1, 2));
            assert!(masked.iter().any(|ev| matches!(ev, Event::SweepProgress { phase, files_total: None, .. } if phase == "mask")));
            let (mdone, mtotal) = masked.iter().rev().find_map(|ev| match ev {
                Event::SweepProgress { phase, files_done, files_total, .. } if phase == "mask" => Some((*files_done, *files_total)),
                _ => None,
            }).expect("mask progress");
            assert_eq!(mtotal, Some(mdone));
            let body = read(&home, "shared.md");
            assert!(!body.contains(VALUE));
            assert_eq!(body.matches(secrets::MASK).count(), 2);
            assert_clean(&events, VALUE);
            assert_clean(&masked, VALUE);
        });
    }

    #[test]
    fn a_bot_is_named_only_when_the_path_is_that_bots() {
        with_home("sweep-bot", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            fs::write(
                home.join("agents.json"),
                r#"{"agents":[{"id":"bot1","name":"One","cmd":["grok"]}]}"#,
            )
            .unwrap();
            put(&home, "cli-sessions/bot1", &format!("sess\n{VALUE}\n"));
            put(&home, "cli-sessions/other", &format!("sess\n{VALUE}\n"));
            put(&home, "cli-prompts/bot1.md", &format!("prompt {VALUE}\n"));
            put(&home, "cli-prompts/bot1.turn.md", &format!("turn {VALUE}\n"));
            put(&home, "cli-prompts/other.md", &format!("other {VALUE}\n"));
            put(&home, "transcripts/bot1.jsonl", &format!("{{\"t\":\"{VALUE}\"}}\n"));
            let events = find_home();
            let found = hits(&events);
            let bot = |suffix: &str| {
                found.iter().find(|hit| hit.path.ends_with(suffix)).map(|hit| hit.bot.clone()).unwrap_or_default()
            };
            assert_eq!(bot("cli-sessions/bot1"), "bot1");
            assert_eq!(bot("cli-sessions/other"), "");
            assert_eq!(bot("cli-prompts/bot1.md"), "bot1");
            assert_eq!(bot("cli-prompts/bot1.turn.md"), "bot1");
            assert_eq!(bot("cli-prompts/other.md"), "");
            assert_eq!(bot("transcripts/bot1.jsonl"), "bot1");
            assert_clean(&events, VALUE);
        });
    }

    #[test]
    fn an_unchecked_program_is_named_only_when_used_or_installed() {
        with_home("sweep-agy", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            let unchecked = |events: &[Event]| {
                events.iter().find_map(|ev| match ev {
                    Event::SweepFound { ai_unchecked, .. } => Some(ai_unchecked.clone()),
                    _ => None,
                }).expect("found")
            };
            install(&["agy"]);
            let installed = find_home();
            assert_eq!(unchecked(&installed), vec!["agy".to_string()]);
            assert!(installed.iter().any(|ev| matches!(ev, Event::SweepAi { cli, status, .. } if cli == "agy" && status == "unchecked")));
            install(&[]);
            fs::write(
                home.join("agents.json"),
                r#"{"agents":[{"id":"bot1","name":"One","cmd":["agy"]}]}"#,
            )
            .unwrap();
            let by_bot = find_home();
            assert_eq!(unchecked(&by_bot), vec!["agy".to_string()]);
            fs::write(
                home.join("agents.json"),
                r#"{"agents":[{"id":"bot1","name":"One","cmd":["grok"]}]}"#,
            )
            .unwrap();
            let quiet = find_home();
            assert!(unchecked(&quiet).is_empty());
            assert!(quiet.iter().all(|ev| !matches!(ev, Event::SweepAi { cli, .. } if cli == "agy")));
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_file_we_cannot_read_is_named_without_its_value() {
        use std::os::unix::fs::PermissionsExt;
        with_home("sweep-unread", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            let path = home.join(format!("{VALUE}.txt"));
            fs::write(&path, VALUE).unwrap();
            let mut perms = fs::metadata(&path).unwrap().permissions();
            perms.set_mode(0);
            fs::set_permissions(&path, perms).unwrap();
            struct Open(PathBuf);
            impl Drop for Open {
                fn drop(&mut self) {
                    let Ok(meta) = fs::metadata(&self.0) else { return };
                    let mut perms = meta.permissions();
                    perms.set_mode(0o644);
                    let _ = fs::set_permissions(&self.0, perms);
                }
            }
            let _open = Open(path.clone());
            let events = find_home();
            let unread = events.iter().find_map(|ev| match ev {
                Event::SweepFound { unread, .. } => Some(unread.clone()),
                _ => None,
            }).expect("found");
            let row = unread.iter().find(|row| row.why == "denied").expect("denied");
            assert!(!row.path.contains(VALUE));
            assert!(row.file >= 1);
            assert!(row.bot.is_empty());
            assert_eq!(found_path(ticket_of(&events), row.file).unwrap(), path);
            assert_clean(&events, VALUE);
        });
    }

    #[cfg(unix)]
    #[test]
    fn an_image_is_left_closed_and_a_blocked_file_is_unread() {
        use std::os::unix::fs::PermissionsExt;
        with_home("sweep-left-out", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "uploads/pic.png", "not-a-real-image");
            let blocked = home.join("uploads/blocked.txt");
            put(&home, "uploads/blocked.txt", VALUE);
            let mut perms = fs::metadata(&blocked).unwrap().permissions();
            perms.set_mode(0);
            fs::set_permissions(&blocked, perms).unwrap();
            struct Open(PathBuf);
            impl Drop for Open {
                fn drop(&mut self) {
                    let Ok(meta) = fs::metadata(&self.0) else { return };
                    let mut perms = meta.permissions();
                    perms.set_mode(0o644);
                    let _ = fs::set_permissions(&self.0, perms);
                }
            }
            let _open = Open(blocked);
            let events = find_home();
            let (skipped, left_out, unread) = events
                .iter()
                .find_map(|ev| match ev {
                    Event::SweepFound { skipped, left_out, unread, .. } => Some((*skipped, *left_out, unread.clone())),
                    _ => None,
                })
                .expect("found");
            assert_eq!(left_out, 1);
            assert_eq!(skipped, unread.len() as u64);
            assert_eq!(unread.len(), 1);
            assert_eq!(unread[0].why, "denied");
            assert!(unread[0].path.contains("blocked.txt"));
            assert!(unread.iter().all(|row| !row.path.contains("pic.png")));
            assert_clean(&events, VALUE);
        });
    }

    #[test]
    fn the_phone_cannot_start_a_sweep() {
        let me = std::process::id() as i32;
        let err = allowed(&Caller::App, Some(me)).unwrap_err();
        assert_eq!(err, "only the Crew window on this computer does that");
        assert!(allowed(&Caller::App, Some(me.wrapping_add(1))).is_ok());
        assert_eq!(
            allowed(&Caller::Bot("bot".into()), Some(me.wrapping_add(1))).unwrap_err(),
            "only the Crew window does that: the user changes it there"
        );
        assert!(allowed(&Caller::Terminal, None).is_err());
        assert!(allowed(&Caller::Escaped, None).is_err());
    }

    #[test]
    fn closing_the_sheet_stops_a_search_only() {
        with_home("sweep-gone", || {
            let _flags = Flags::new();
            reader_gone();
            assert!(cancelled());
            CANCEL.store(false, Ordering::SeqCst);
            MASKING.store(true, Ordering::SeqCst);
            reader_gone();
            assert!(!cancelled());
        });
    }

    #[test]
    fn a_cancelled_mask_stops_before_the_next_file() {
        with_home("sweep-stop", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "memory/a.md", VALUE);
            put(&home, "memory/b.md", VALUE);
            let events = find_home();
            let ticket = ticket_of(&events);
            arm(2);
            let events = mask(ticket, &["all/ALPHAKEY"]);
            assert!(events.iter().any(|ev| matches!(ev, Event::SweepDone { cancelled: true, .. })));
            assert!(!read(&home, "memory/a.md").contains(VALUE));
            assert_eq!(read(&home, "memory/b.md"), VALUE);
            assert!(last().is_some());
        });
    }

    #[test]
    fn a_cancelled_find_keeps_no_ticket() {
        with_home("sweep-stop-find", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "memory/a.md", VALUE);
            arm(1);
            let events = find_home();
            assert!(events.iter().any(|ev| matches!(ev, Event::SweepDone { cancelled: true, .. })));
            assert!(events.iter().all(|ev| !matches!(ev, Event::SweepFound { .. } | Event::SweepAi { .. })));
            assert!(last().is_none());
            assert_eq!(read(&home, "memory/a.md"), VALUE);
        });
    }

    #[test]
    fn a_cancel_that_arrives_as_it_starts_is_kept() {
        with_home("sweep-early-cancel", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "memory/a.md", VALUE);
            CANCEL.store(true, Ordering::SeqCst);
            let events = find_home();
            assert!(events.iter().any(|ev| matches!(ev, Event::SweepDone { cancelled: true, .. })));
            assert!(events.iter().all(|ev| !matches!(ev, Event::SweepFound { .. })));
            assert!(last().is_none());
            assert_eq!(read(&home, "memory/a.md"), VALUE);

            CANCEL.store(false, Ordering::SeqCst);
            let events = find_home();
            let ticket = ticket_of(&events);
            CANCEL.store(true, Ordering::SeqCst);
            let events = mask(ticket, &["all/ALPHAKEY"]);
            assert!(events.iter().any(|ev| matches!(ev, Event::SweepDone { cancelled: true, missed, .. } if missed.is_empty())));
            assert!(last().is_some());
            assert_eq!(read(&home, "memory/a.md"), VALUE);
        });
    }

    #[test]
    fn a_save_during_the_rewrite_is_not_lost() {
        with_home("sweep-lock", || {
            let _flags = Flags::new();
            crate::memory::WRITER_AT.store(false, Ordering::SeqCst);
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "shared.md", &format!("{VALUE}\n"));
            let events = find_home();
            let ticket = ticket_of(&events);
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let flag = std::sync::Arc::clone(&done);
            *REWRITE_HOOK.lock().unwrap_or_else(|err| err.into_inner()) = Some(Box::new(move || {
                let flag = std::sync::Arc::clone(&flag);
                let in_thread = std::sync::Arc::clone(&flag);
                std::thread::spawn(move || {
                    let _ = crate::memory::append_shared("FRESHLINE");
                    in_thread.store(true, Ordering::SeqCst);
                });
                let start = std::time::Instant::now();
                while !crate::memory::WRITER_AT.load(Ordering::SeqCst) {
                    if start.elapsed() > std::time::Duration::from_secs(2) {
                        panic!("the save never reached its lock");
                    }
                    std::thread::yield_now();
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
                assert!(!flag.load(Ordering::SeqCst), "a save finished while the file was still locked");
            }));
            let events = mask(ticket, &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            let start = std::time::Instant::now();
            while !done.load(Ordering::SeqCst) {
                if start.elapsed() > std::time::Duration::from_secs(2) {
                    panic!("the save did not finish after the lock");
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let body = read(&home, "shared.md");
            assert!(!body.contains(VALUE), "{body}");
            assert!(body.contains(secrets::MASK), "{body}");
            assert!(body.contains("FRESHLINE"), "{body}");
        });
    }

    struct Planted(&'static str);
    impl Drop for Planted {
        fn drop(&mut self) {
            crate::transcript::flush();
            crate::transcript::test_drop_chat(self.0);
        }
    }

    #[test]
    fn a_reply_still_being_written_is_left_and_tried_once_more() {
        with_home("sweep-busy", || {
            let _flags = Flags::new();
            let _planted = Planted("writing-bot");
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "shared.md", VALUE);
            crate::transcript::test_plant_writing("writing-bot", &format!("done {VALUE}"), &format!("wait {VALUE}"));
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            let missed = events
                .iter()
                .find_map(|ev| match ev {
                    Event::SweepDone { missed, .. } => Some(missed.clone()),
                    _ => None,
                })
                .unwrap();
            assert_eq!(missed.len(), 1);
            assert_eq!(missed[0].chat, "writing-bot");
            assert!(!missed[0].path.contains(VALUE));
            // The reply still being written is left, so it is not a place.
            assert_eq!(places_of(&events), 2);
            let settled = crate::transcript::test_chat_text("writing-bot", 0).unwrap();
            let pending = crate::transcript::test_chat_text("writing-bot", 1).unwrap();
            assert!(!settled.contains(VALUE), "{settled}");
            assert!(settled.contains(secrets::MASK), "{settled}");
            assert!(pending.contains(VALUE), "{pending}");
            assert!(!read(&home, "shared.md").contains(VALUE));
        });
        with_home("sweep-busy-retry", || {
            let _flags = Flags::new();
            let _planted = Planted("writing-bot");
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "shared.md", VALUE);
            crate::transcript::test_plant_writing("writing-bot", &format!("done {VALUE}"), &format!("wait {VALUE}"));
            let events = find_home();
            *BEFORE_RETRY.lock().unwrap_or_else(|err| err.into_inner()) = Some(Box::new(|| {
                crate::transcript::test_finish_writing("writing-bot");
            }));
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            let missed = events
                .iter()
                .find_map(|ev| match ev {
                    Event::SweepDone { missed, cancelled, .. } => Some((missed.clone(), *cancelled)),
                    _ => None,
                })
                .unwrap();
            assert!(!missed.1);
            assert!(missed.0.is_empty(), "{:?}", missed.0);
            // Settled, the file, and the reply that finished before the retry.
            assert_eq!(places_of(&events), 3);
            let pending = crate::transcript::test_chat_text("writing-bot", 1).unwrap();
            assert!(!pending.contains(VALUE), "{pending}");
            assert!(pending.contains(secrets::MASK), "{pending}");
        });
    }

    #[test]
    fn a_picked_value_inside_a_longer_one_masks_the_whole_longer_one() {
        with_home("sweep-cover", || {
            let _flags = Flags::new();
            let long = format!("ZZZZ{VALUE}YYYY");
            keep("ALPHAKEY", VALUE);
            keep("BETAKEY", OTHER);
            keep("LONGKEY", &long);
            let home = crate::paths::home_dir();
            put(&home, "memory/overlap.txt", &format!("{long}\n{OTHER}\n"));
            put(&home, "memory/short.txt", VALUE);
            put(&home, "groups.json", &format!(r#"[{{"id":"g","name":"{long}"}}]"#));
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            let body = read(&home, "memory/overlap.txt");
            assert!(!body.contains(&long), "{body}");
            assert!(!body.contains("YYYY"), "{body}");
            assert!(!body.contains("ZZZZ"), "{body}");
            assert!(!body.contains(VALUE), "{body}");
            assert!(body.contains(OTHER), "{body}");
            assert!(body.contains(secrets::MASK), "{body}");
            assert_eq!(read(&home, "memory/short.txt"), secrets::MASK);
            let groups: serde_json::Value = serde_json::from_str(&read(&home, "groups.json")).unwrap();
            assert_eq!(groups[0]["name"], secrets::MASK);
            assert_eq!(groups[0]["id"], "g");
            assert!(!read(&home, "groups.json").contains("YYYY"));
        });
    }

    #[test]
    fn remote_jobs_are_named_and_team_notes_say_the_server() {
        with_home("sweep-server", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "remote-jobs.json", &format!(r#"{{"job":"{VALUE}"}}"#));
            put(&home, "team-memory/alias.md", &format!("note {VALUE}\n"));
            let events = find_home();
            assert!(count_of(&events, "remote-jobs.json", "report") >= 1);
            assert_eq!(count_of(&events, "remote-jobs.json", "server"), 0);
            assert!(count_of(&events, "team-memory/alias.md", "server") >= 1);
            assert_eq!(count_of(&events, "team-memory/alias.md", "mask"), 0);
            assert_clean(&events, VALUE);
            let _ = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(read(&home, "remote-jobs.json").contains(VALUE));
            assert!(read(&home, "team-memory/alias.md").contains(VALUE));
        });
    }

    #[test]
    fn a_value_in_a_path_is_masked_and_the_number_is_the_real_file() {
        with_home("sweep-path", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            let rel = format!("memory/{VALUE}/note.md");
            put(&home, &rel, &format!("see {VALUE}"));
            put(&home, &format!("{VALUE}.txt"), "odd");
            let events = find_home();
            assert_clean(&events, VALUE);
            let ticket = ticket_of(&events);
            let hit = hits(&events).into_iter().find(|hit| hit.path.ends_with("note.md")).expect("hit");
            assert!(hit.file >= 1);
            assert!(!hit.path.contains(VALUE));
            assert_eq!(found_path(ticket, hit.file).unwrap(), home.join(&rel));
            assert!(found_path(ticket.wrapping_add(1), hit.file).is_err());
            let unknown = events
                .iter()
                .find_map(|ev| match ev {
                    Event::SweepFound { unknown, .. } => Some(unknown.clone()),
                    _ => None,
                })
                .unwrap();
            assert!(unknown.iter().all(|row| !row.name.contains(VALUE)));
            assert!(unknown.iter().any(|row| row.files == 1 && row.name.contains(secrets::MASK)));
        });
    }

    #[test]
    fn a_jsonl_line_is_masked_as_json_and_a_broken_line_as_bytes() {
        with_home("sweep-jsonl", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            let line = format!(r#"{{ "text" : "hello {VALUE}" }}"#);
            put(&home, "transcripts/bot.jsonl", &format!("{line}\nnot json {VALUE}\n"));
            let events = find_home();
            assert!(count_of(&events, "transcripts/bot.jsonl", "mask") >= 1);
            let _ = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            let body = read(&home, "transcripts/bot.jsonl");
            assert!(!body.contains(VALUE), "{body}");
            assert!(body.contains("\"text\":\"hello "), "{body}");
            assert!(!body.contains(" : "), "{body}");
            assert!(body.contains(&format!("not json {}", secrets::MASK)), "{body}");
        });
    }

    #[test]
    fn a_form_that_starts_inside_itself_is_one_span() {
        let hay = b"AAAAA";
        assert_eq!(secrets::spans(hay, &[b"AAAA"]), vec![(0, 5)]);
        assert_eq!(secrets::spans(b"AAAA.AAAA", &[b"AAAA"]), vec![(0, 4), (5, 9)]);
    }

    #[test]
    fn overlapping_values_are_masked_whole_in_either_order() {
        let left = "REDFOXSHARE111AAAA";
        let right = "SHARE111AAAABLUE99";
        let text = "REDFOXSHARE111AAAABLUE99";
        assert_eq!(secrets::spans(text.as_bytes(), &[left.as_bytes(), right.as_bytes()]), vec![(0, text.len())]);
        assert_eq!(secrets::spans(text.as_bytes(), &[right.as_bytes(), left.as_bytes()]), vec![(0, text.len())]);
        with_home("sweep-merge", || {
            let _flags = Flags::new();
            for (first, second) in [(left, right), (right, left)] {
                secrets::clear_for_test();
                keep("LEFTKEY", first);
                keep("RIGHTKEY", second);
                let (masked, n) = secrets::redact_counted(text);
                assert_eq!(n, 1);
                assert_eq!(masked, secrets::MASK);
            }
            secrets::clear_for_test();
            keep("LEFTKEY", left);
            keep("RIGHTKEY", right);
            keep("BETAKEY", OTHER);
            let home = crate::paths::home_dir();
            put(&home, "blank.txt", "hello");
            put(&home, "memory/both.txt", &format!("{text}\n{OTHER}\n"));
            let events = find_home();
            assert_eq!(count_of(&events, "memory/both.txt", "mask"), 1 + 1 + 1);
            let rows = hits(&events);
            let files: Vec<u64> = rows.iter().map(|hit| hit.file).collect();
            assert!(files.iter().all(|file| *file == 1), "{files:?}");
            assert!(rows.iter().any(|hit| hit.id == "all/LEFTKEY" && hit.count == 1));
            assert!(rows.iter().any(|hit| hit.id == "all/RIGHTKEY" && hit.count == 1));
            assert_clean(&events, left);
            assert_clean(&events, right);
            let events = mask(ticket_of(&events), &["all/LEFTKEY", "all/RIGHTKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            // Two secrets, one run of mask.
            assert_eq!(places_of(&events), 1);
            let body = read(&home, "memory/both.txt");
            assert!(!body.contains(left), "{body}");
            assert!(!body.contains(right), "{body}");
            assert!(!body.contains("BLUE99"), "{body}");
            assert!(body.contains(OTHER), "{body}");
            put(&home, "memory/both.txt", &format!("{text}\n{OTHER}\n"));
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/LEFTKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            let body = read(&home, "memory/both.txt");
            assert!(!body.contains(left), "{body}");
            assert!(body.contains("BLUE99"), "{body}");
            assert!(body.contains(OTHER), "{body}");
        });
    }

    #[test]
    fn a_redact_on_another_thread_is_not_counted() {
        with_home("sweep-places", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "shared.md", VALUE);
            let events = find_home();
            let value = VALUE.to_string();
            *REWRITE_HOOK.lock().unwrap_or_else(|err| err.into_inner()) = Some(Box::new(move || {
                let value = value.clone();
                let other = std::thread::spawn(move || {
                    for _ in 0..20 {
                        let _ = secrets::redact(&format!("x {value} y")).into_owned();
                    }
                });
                other.join().unwrap();
            }));
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert_eq!(places_of(&events), 1);
            assert!(!read(&home, "shared.md").contains(VALUE));
        });
    }

    #[test]
    fn five_places_in_a_loaded_chat_are_five() {
        with_home("sweep-five", || {
            let _flags = Flags::new();
            let _planted = Planted("five-bot");
            let five = format!("{VALUE} {VALUE} {VALUE} {VALUE} {VALUE}");
            say("five-bot", &five);
            crate::transcript::flush();
            keep("ALPHAKEY", VALUE);
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert_eq!(places_of(&events), 5);
            let settled = crate::transcript::test_chat_text("five-bot", 0).unwrap();
            assert!(!settled.contains(VALUE), "{settled}");
            assert_eq!(settled.matches(secrets::MASK).count(), 5);
        });
    }

    #[test]
    fn a_roster_in_memory_is_counted_once() {
        with_home("sweep-roster-once", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            let name = format!("n {VALUE}");
            put(
                &home,
                "agents.json",
                &format!(r#"{{"agents":[{{"id":"bot1","name":"{name}","cmd":["echo"]}}]}}"#),
            );
            crate::daemon::test_put_agent(AgentConfig::new("bot1".into(), name, vec!["echo".into()], None));
            struct Gone;
            impl Drop for Gone {
                fn drop(&mut self) {
                    let _ = crate::daemon::test_take_agent("bot1");
                }
            }
            let _gone = Gone;
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert_eq!(places_of(&events), 1);
            let left = crate::daemon::test_take_agent("bot1").expect("bot");
            assert_eq!(left.name, format!("n {}", secrets::MASK));
            assert!(!read(&home, "agents.json").contains(VALUE));
        });
    }

    #[test]
    fn one_merged_mask_in_json_and_in_a_file_is_two_places() {
        with_home("sweep-merge-json", || {
            let _flags = Flags::new();
            let left = "REDFOXSHARE111AAAA";
            let right = "SHARE111AAAABLUE99";
            let text = "REDFOXSHARE111AAAABLUE99";
            keep("LEFTKEY", left);
            keep("RIGHTKEY", right);
            let home = crate::paths::home_dir();
            put(&home, "memory/one.txt", text);
            put(&home, "groups.json", &format!(r#"[{{"id":"g","name":"{text}"}}]"#));
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/LEFTKEY", "all/RIGHTKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert_eq!(places_of(&events), 2);
            assert_eq!(read(&home, "memory/one.txt").matches(secrets::MASK).count(), 1);
            let groups: serde_json::Value = serde_json::from_str(&read(&home, "groups.json")).unwrap();
            assert_eq!(groups[0]["name"], secrets::MASK);
            assert!(!read(&home, "groups.json").contains(left));
            assert!(!read(&home, "groups.json").contains("BLUE99"));
        });
    }

    #[test]
    fn a_lock_file_is_not_an_unknown_name() {
        with_home("sweep-dot-lock", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "agents.json.lock", VALUE);
            put(&home, "shared.md.lock", VALUE);
            put(&home, "memory/note.md", VALUE);
            let events = find_home();
            let unknown = events
                .iter()
                .find_map(|ev| match ev {
                    Event::SweepFound { unknown, .. } => Some(unknown.clone()),
                    _ => None,
                })
                .unwrap();
            assert!(unknown.iter().all(|row| !row.name.ends_with(".lock")), "{unknown:?}");
            assert_eq!(count_of(&events, "note.md", "mask"), 1);
            let _ = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert_eq!(read(&home, "agents.json.lock"), VALUE);
            assert_eq!(read(&home, "shared.md.lock"), VALUE);
            assert!(!read(&home, "memory/note.md").contains(VALUE));
        });
    }

    #[test]
    fn memory_notes_share_one_lock_file() {
        with_home("sweep-memory-lock", || {
            let _flags = Flags::new();
            crate::memory::write("a", "one").unwrap();
            crate::memory::write("b", "two").unwrap();
            let home = crate::paths::home_dir();
            assert!(home.join("memory.lock").is_file());
            assert!(!home.join("memory/a.md.lock").exists());
            assert!(!home.join("memory/b.md.lock").exists());
        });
    }

    #[test]
    fn a_number_in_json_is_reported_and_not_rewritten() {
        with_home("sweep-json-number", || {
            let _flags = Flags::new();
            let number = "111222333444";
            keep("NUMKEY", number);
            let home = crate::paths::home_dir();
            let groups = format!(r#"[{{"id":"g","name":{number}}}]"#);
            let line = format!(r#"{{"n":{number}}}"#);
            put(&home, "groups.json", &groups);
            put(&home, "transcripts/bot.jsonl", &format!("{line}\n"));
            let events = find_home();
            assert_eq!(count_of(&events, "groups.json", "report"), 1);
            assert_eq!(count_of(&events, "groups.json", "mask"), 0);
            assert_eq!(count_of(&events, "transcripts/bot.jsonl", "report"), 1);
            assert_eq!(count_of(&events, "transcripts/bot.jsonl", "mask"), 0);
            let found_skipped = events
                .iter()
                .find_map(|ev| match ev {
                    Event::SweepFound { skipped, .. } => Some(*skipped),
                    _ => None,
                })
                .unwrap();
            assert_eq!(found_skipped, 0);
            let events = mask(ticket_of(&events), &["all/NUMKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert_eq!(places_of(&events), 0);
            assert_eq!(read(&home, "groups.json"), groups);
            assert_eq!(read(&home, "transcripts/bot.jsonl"), format!("{line}\n"));
        });
    }

    #[test]
    fn a_long_number_in_json_is_reported_from_the_bytes() {
        with_home("sweep-json-long-number", || {
            let _flags = Flags::new();
            let number = "111222333444555666777";
            keep("NUMKEY", number);
            let home = crate::paths::home_dir();
            let groups = format!(r#"[{{"id":"g","name":{number}}}]"#);
            let line = format!(r#"{{"n":{number}}}"#);
            put(&home, "groups.json", &groups);
            put(&home, "transcripts/bot.jsonl", &format!("{line}\n"));
            let events = find_home();
            assert_eq!(count_of(&events, "groups.json", "report"), 1);
            assert_eq!(count_of(&events, "groups.json", "mask"), 0);
            assert_eq!(count_of(&events, "transcripts/bot.jsonl", "report"), 1);
            assert_eq!(count_of(&events, "transcripts/bot.jsonl", "mask"), 0);
            let events = mask(ticket_of(&events), &["all/NUMKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert_eq!(places_of(&events), 0);
            let skipped = events
                .iter()
                .find_map(|ev| match ev {
                    Event::SweepDone { skipped, .. } => Some(*skipped),
                    _ => None,
                })
                .unwrap();
            assert_eq!(skipped, 0);
            assert_eq!(read(&home, "groups.json"), groups);
            assert_eq!(read(&home, "transcripts/bot.jsonl"), format!("{line}\n"));
        });
    }

    #[test]
    fn broken_json_is_reported_when_found_and_skipped_when_masking() {
        with_home("sweep-broken-json", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            let raw = format!("{{not json {VALUE}");
            put(&home, "groups.json", &raw);
            let events = find_home();
            assert!(count_of(&events, "groups.json", "report") >= 1);
            assert_eq!(count_of(&events, "groups.json", "mask"), 0);
            let found_skipped = events
                .iter()
                .find_map(|ev| match ev {
                    Event::SweepFound { skipped, .. } => Some(*skipped),
                    _ => None,
                })
                .unwrap();
            assert_eq!(found_skipped, 0);
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert_eq!(read(&home, "groups.json"), raw);
            let masked_skipped = events
                .iter()
                .find_map(|ev| match ev {
                    Event::SweepDone { skipped, .. } => Some(*skipped),
                    _ => None,
                })
                .unwrap();
            assert_eq!(masked_skipped, 1);
        });
    }

    #[test]
    fn an_overlap_across_a_chunk_is_masked_whole() {
        with_home("sweep-chunk-overlap", || {
            let _flags = Flags::new();
            let left = "REDFOXSHARE111AAAA";
            let right = "SHARE111AAAABLUE99";
            let text = "REDFOXSHARE111AAAABLUE99";
            keep("LEFTKEY", left);
            keep("RIGHTKEY", right);
            CHUNK_LEN.with(|c| c.set(64));
            let home = crate::paths::home_dir();
            let mut body = vec![b'x'; 42];
            body.extend_from_slice(text.as_bytes());
            body.extend(std::iter::repeat(b'x').take(200));
            fs::create_dir_all(home.join("memory")).unwrap();
            fs::write(home.join("memory/chunk.txt"), &body).unwrap();
            let events = find_home();
            assert_eq!(count_of(&events, "memory/chunk.txt", "mask"), 2);
            let rows = hits(&events);
            assert!(rows.iter().any(|hit| hit.id == "all/LEFTKEY" && hit.count == 1 && hit.path.ends_with("chunk.txt")));
            assert!(rows.iter().any(|hit| hit.id == "all/RIGHTKEY" && hit.count == 1 && hit.path.ends_with("chunk.txt")));
            let events = mask(ticket_of(&events), &["all/LEFTKEY", "all/RIGHTKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert_eq!(places_of(&events), 1);
            let written = read(&home, "memory/chunk.txt");
            assert!(!written.contains(left), "{written}");
            assert!(!written.contains(right), "{written}");
            assert!(!written.contains("BLUE99"), "{written}");
            assert!(written.contains(secrets::MASK));
        });
    }

    #[test]
    fn a_jsonl_key_is_reported_and_left_in_place() {
        with_home("sweep-jsonl-key", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            let line = format!(r#"{{"{VALUE}":"keep","text":"{VALUE}"}}"#);
            put(&home, "transcripts/bot.jsonl", &format!("{line}\n"));
            let events = find_home();
            assert_eq!(count_of(&events, "transcripts/bot.jsonl", "mask"), 1);
            assert_eq!(count_of(&events, "transcripts/bot.jsonl", "report"), 1);
            let rows = hits(&events);
            assert!(rows.len() >= 2);
            assert!(rows.iter().all(|hit| hit.file == rows[0].file));
            let _ = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            let body = read(&home, "transcripts/bot.jsonl");
            let saved: serde_json::Value = serde_json::from_str(body.lines().next().unwrap()).unwrap();
            assert_eq!(saved[VALUE], "keep");
            assert_eq!(saved["text"], secrets::MASK);
        });
    }

    #[test]
    fn a_windows_folder_open_quotes_a_path_that_has_a_space() {
        let spaced = Path::new("C:/Program Files/Crew/note.txt");
        let shown = spaced.display().to_string();
        assert_eq!(explorer_select_arg(spaced), format!("/select,\"{shown}\""));
        let plain = Path::new("C:/Crew/note.txt");
        let plain_shown = plain.display().to_string();
        assert_eq!(explorer_select_arg(plain), format!("/select,\"{plain_shown}\""));
        let comma = Path::new("C:/Crew/note,1.txt");
        let comma_shown = comma.display().to_string();
        assert_eq!(explorer_select_arg(comma), format!("/select,\"{comma_shown}\""));
    }

    #[test]
    fn a_repeated_value_in_twelve_megabytes_stays_quick() {
        with_home("sweep-12mb", || {
            let _flags = Flags::new();
            let token = VALUE.as_bytes();
            let mut body = Vec::with_capacity(12 << 20);
            while body.len() < 12 << 20 {
                body.extend_from_slice(token);
                body.extend_from_slice(b" pad ");
            }
            let start = std::time::Instant::now();
            let (out, _) = mask_bytes(&body, &[token]).expect("masked");
            let masked_in = start.elapsed();
            assert!(masked_in.as_millis() < 2000, "mask_bytes {masked_in:?}");
            assert!(!out.windows(token.len()).any(|w| w == token));
            let home = crate::paths::home_dir();
            fs::create_dir_all(home.join("memory")).unwrap();
            fs::write(home.join("memory/big.txt"), &body).unwrap();
            let sec = [Sec { id: "all/ALPHAKEY", name: "ALPHAKEY", forms: vec![token] }];
            let start = std::time::Instant::now();
            let flow = stream_file(&home.join("memory/big.txt"), &sec, true, &[token]);
            let streamed = start.elapsed();
            assert!(matches!(flow, Flow::Done { changed: true, .. }), "stream did not mask");
            assert!(streamed.as_millis() < 2000, "stream_file {streamed:?}");
            let written = fs::read(home.join("memory/big.txt")).unwrap();
            assert!(!written.windows(token.len()).any(|w| w == token));
            eprintln!("sweep 12MB mask_bytes {masked_in:?} stream_file {streamed:?}");
        });
    }

    #[test]
    fn the_log_is_rewritten_in_place() {
        with_home("sweep-log", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            put(&home, "crew.log", &format!("hello {VALUE}\n"));
            #[cfg(unix)]
            let ino = fs::metadata(home.join("crew.log")).unwrap().ino();
            let events = find_home();
            let _ = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            let body = read(&home, "crew.log");
            assert!(!body.contains(VALUE));
            assert!(body.contains("hello"));
            assert!(body.contains(secrets::MASK));
            #[cfg(unix)]
            assert_eq!(ino, fs::metadata(home.join("crew.log")).unwrap().ino());
        });
    }

    fn during_mask(f: impl FnOnce() + Send + 'static) {
        *MEM_HOOK.lock().unwrap_or_else(|err| err.into_inner()) = Some(Box::new(f));
    }

    fn park_chat(key: &str) {
        crate::transcript::flush();
        crate::transcript::forget_for_test(key);
        crate::transcript::ensure_loaded(key);
        assert!(crate::transcript::is_parked(key), "{key} stayed loaded");
    }

    fn say(key: &str, text: &str) {
        crate::transcript::push_system(key, "s", text, None);
    }

    fn raw_rows(key: &str, n: usize) {
        for i in 0..n {
            say(key, &format!("old {i} {}", if i == 1 { VALUE } else { "plain" }));
        }
        crate::transcript::flush();
    }

    fn value_in(key: &str) -> usize {
        fs::read(crate::paths::transcript_path(key))
            .map(|bytes| String::from_utf8_lossy(&bytes).matches(VALUE).count())
            .unwrap_or(0)
    }

    /// Rows in memory, rows read back, zero bytes in the file, and the later rows' text.
    fn reread(key: &str) -> (usize, usize, usize, Vec<String>) {
        crate::transcript::flush();
        let mem = crate::transcript::messages(key).len();
        crate::transcript::forget_for_test(key);
        let back = crate::transcript::messages(key);
        let raw = fs::read(crate::paths::transcript_path(key)).unwrap();
        let nuls = raw.iter().filter(|b| **b == 0).count();
        let later = back.iter().filter(|m| m.text.starts_with("LATER")).map(|m| m.text.clone()).collect();
        (mem, back.len(), nuls, later)
    }

    fn masked_files_of(events: &[Event]) -> u64 {
        events
            .iter()
            .find_map(|ev| match ev {
                Event::SweepDone { masked_files, .. } => Some(*masked_files),
                _ => None,
            })
            .expect("done")
    }

    #[test]
    fn a_row_added_during_the_pass_keeps_the_rows_after_it() {
        with_home("sweep-row", || {
            let _flags = Flags::new();
            let _planted = Planted("pp");
            raw_rows("pp", 4);
            park_chat("pp");
            keep("ALPHAKEY", VALUE);
            let events = find_home();
            during_mask(|| {
                say("pp", "new row");
                crate::transcript::flush();
            });
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert_eq!(value_in("pp"), 0);
            say("pp", "LATER ONE");
            crate::transcript::flush();
            say("pp", "LATER TWO");
            let (mem, back, nuls, later) = reread("pp");
            assert_eq!(mem, back);
            assert_eq!(nuls, 0);
            assert_eq!(later, vec!["LATER ONE".to_string(), "LATER TWO".to_string()]);
        });
    }

    #[test]
    fn a_row_added_and_parked_again_does_not_keep_the_value() {
        with_home("sweep-parked-again", || {
            let _flags = Flags::new();
            let _planted = Planted("pp");
            raw_rows("pp", 4);
            park_chat("pp");
            keep("ALPHAKEY", VALUE);
            let events = find_home();
            during_mask(|| {
                say("pp", "new row");
                crate::transcript::flush();
                park_chat("pp");
            });
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            crate::transcript::flush();
            assert_eq!(value_in("pp"), 0);
            assert_eq!(hits(&find_home()).iter().map(|hit| hit.count).sum::<u64>(), 0);
        });
    }

    #[test]
    fn an_unreadable_line_is_masked_and_later_rows_stay() {
        for changed in [false, true] {
            with_home("sweep-odd-line", || {
                let _flags = Flags::new();
                let _planted = Planted("pp");
                raw_rows("pp", 2);
                crate::transcript::forget_for_test("pp");
                let path = crate::paths::transcript_path("pp");
                let mut body = fs::read_to_string(&path).unwrap().replace(VALUE, "gone");
                let row = body.lines().next().unwrap().to_string();
                body.push_str(&row.replace("\"role\":\"", "\"role\":\"later_").replace("old 0 plain", &format!("odd {VALUE}")));
                body.push('\n');
                for i in 0..6 {
                    body.push_str(&row.replace("old 0 plain", &format!("tail {i}")));
                    body.push('\n');
                }
                fs::write(&path, &body).unwrap();
                say("pp", "loaded");
                crate::transcript::flush();
                keep("ALPHAKEY", VALUE);
                let events = find_home();
                if changed {
                    during_mask(|| {
                        say("pp", "busy row");
                        crate::transcript::flush();
                    });
                }
                let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
                assert!(err_of(&events).is_empty(), "{}", err_of(&events));
                let saved = fs::read_to_string(&path).unwrap();
                assert!(!saved.contains(VALUE), "{saved}");
                assert!(saved.contains(&format!("odd {}", secrets::MASK)), "{saved}");
                say("pp", "LATER ONE");
                crate::transcript::flush();
                say("pp", "LATER TWO");
                let (mem, back, nuls, later) = reread("pp");
                assert_eq!(mem, back);
                assert_eq!(nuls, 0, "changed={changed}");
                assert_eq!(later, vec!["LATER ONE".to_string(), "LATER TWO".to_string()]);
            });
        }
    }

    #[test]
    fn a_parked_chat_opened_during_the_pass_keeps_later_rows() {
        for cancel in [false, true] {
            with_home("sweep-open-parked", || {
                let _flags = Flags::new();
                let _planted = Planted("pp");
                raw_rows("pp", 4);
                park_chat("pp");
                let home = crate::paths::home_dir();
                put(&home, "uploads/z-pasted.txt", "x");
                keep("ALPHAKEY", VALUE);
                let events = find_home();
                during_mask(|| crate::transcript::test_load("pp"));
                if cancel {
                    MASK_FILES.with(|cell| cell.set(0));
                    arm(2);
                }
                let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
                CANCEL.store(false, Ordering::SeqCst);
                arm(0);
                assert_eq!(value_in("pp"), 0);
                say("pp", "LATER ONE");
                crate::transcript::flush();
                say("pp", "LATER TWO");
                let (mem, back, nuls, later) = reread("pp");
                assert_eq!(mem, back);
                assert_eq!(nuls, 0, "cancel={cancel}");
                assert_eq!(later, vec!["LATER ONE".to_string(), "LATER TWO".to_string()]);
                let _ = events;
            });
        }
    }

    #[test]
    fn a_file_that_only_grew_is_not_counted_as_masked() {
        with_home("sweep-grew", || {
            let _flags = Flags::new();
            let _qq = Planted("qq");
            say("qq", "nothing here");
            crate::transcript::flush();
            let home = crate::paths::home_dir();
            put(&home, "crew.log", "a line\n");
            put(&home, "shared.md", VALUE);
            keep("ALPHAKEY", VALUE);
            let events = find_home();
            let log_home = home.clone();
            during_mask(move || {
                say("qq", "another");
                crate::transcript::flush();
                fs::write(log_home.join("crew.log"), "a line\nb line\n").unwrap();
            });
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert_eq!(masked_files_of(&events), 1);
            assert!(!read(&home, "shared.md").contains(VALUE));
        });
    }

    #[test]
    fn a_loaded_chat_is_masked_before_the_sweep_says_done() {
        with_home("sweep-before-done", || {
            let _flags = Flags::new();
            let _planted = Planted("pp");
            raw_rows("pp", 4);
            keep("ALPHAKEY", VALUE);
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert_eq!(value_in("pp"), 0);
            say("pp", "LATER ONE");
            let (mem, back, nuls, later) = reread("pp");
            assert_eq!(mem, back);
            assert_eq!(nuls, 0);
            assert_eq!(later, vec!["LATER ONE".to_string()]);
        });
    }

    fn row_texts(key: &str) -> Vec<String> {
        crate::transcript::messages(key).into_iter().map(|row| row.text).collect()
    }

    fn missed_chats(events: &[Event]) -> Vec<String> {
        events
            .iter()
            .find_map(|ev| match ev {
                Event::SweepDone { missed, .. } => Some(missed.iter().map(|row| row.chat.clone()).collect()),
                _ => None,
            })
            .unwrap()
    }

    /// Read straight from the file the mask just wrote, before another save.
    fn file_text(key: &str) -> String {
        fs::read_to_string(crate::paths::transcript_path(key)).unwrap_or_default()
    }

    #[test]
    fn an_unpicked_secret_and_a_secret_field_are_not_in_the_file() {
        with_home("sweep-unpicked", || {
            let _flags = Flags::new();
            let _planted = Planted("pp");
            keep("ALPHAKEY", VALUE);
            keep("BETAKEY", OTHER);
            let typed = "typed-into-the-field";
            say("pp", &format!("see {VALUE} and {OTHER}"));
            assert!(crate::transcript::test_put_secret_input("pp", 0, typed));
            crate::transcript::flush();
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            let file = file_text("pp");
            assert!(!file.contains(VALUE), "{file}");
            assert!(!file.contains(OTHER), "{file}");
            assert!(!file.contains(typed), "{file}");
            let row = crate::transcript::messages("pp").into_iter().next().unwrap();
            assert!(!row.text.contains(VALUE), "{}", row.text);
            assert!(row.text.contains(OTHER), "{}", row.text);
            assert!(row.text.contains(secrets::MASK), "{}", row.text);
            let field = row
                .choice
                .unwrap()
                .questions
                .into_iter()
                .next()
                .unwrap()
                .fields
                .into_iter()
                .find(|field| field.secret)
                .unwrap();
            assert_eq!(field.value, typed);
        });
    }

    #[test]
    fn unsaved_rows_are_still_there_after_a_mask() {
        with_home("sweep-unsaved", || {
            let _flags = Flags::new();
            let _planted = Planted("pp");
            keep("ALPHAKEY", VALUE);
            say("pp", "base");
            say("pp", &format!("has {VALUE}"));
            say("pp", "edit me");
            crate::transcript::flush();
            say("pp", "FRESHROW");
            assert!(crate::transcript::test_set_text("pp", 2, "CHANGED"));
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert!(missed_chats(&events).is_empty(), "{:?}", missed_chats(&events));
            let file = file_text("pp");
            assert!(file.contains("FRESHROW"), "{file}");
            assert!(file.contains("CHANGED"), "{file}");
            assert!(!file.contains("edit me"), "{file}");
            assert!(!file.contains(VALUE), "{file}");
            let mem = row_texts("pp");
            crate::transcript::forget_for_test("pp");
            assert_eq!(row_texts("pp"), mem);
        });
        with_home("sweep-sealed-only", || {
            let _flags = Flags::new();
            let _planted = Planted("pp");
            keep("ALPHAKEY", VALUE);
            say("pp", "base");
            say("pp", "edit me");
            crate::transcript::flush();
            say("pp", "FRESHSEAL");
            assert!(crate::transcript::test_set_text("pp", 1, "CHANGED"));
            crate::transcript::test_set_sealed("pp", &format!("seal {VALUE}"));
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert!(missed_chats(&events).is_empty(), "{:?}", missed_chats(&events));
            assert_eq!(places_of(&events), 0);
            let sealed = crate::transcript::sealed_result("pp", "seal").unwrap();
            assert!(!sealed.contains(VALUE), "{sealed}");
            assert!(sealed.contains(secrets::MASK), "{sealed}");
            let file = file_text("pp");
            assert!(file.contains("FRESHSEAL"), "{file}");
            assert!(file.contains("CHANGED"), "{file}");
            assert!(!file.contains("edit me"), "{file}");
            let mem = row_texts("pp");
            crate::transcript::forget_for_test("pp");
            assert_eq!(row_texts("pp"), mem);
        });
    }

    #[test]
    fn rows_changed_during_the_mask_match_the_file() {
        with_home("sweep-during-rows", || {
            let _flags = Flags::new();
            let _planted = Planted("pp");
            keep("ALPHAKEY", VALUE);
            say("pp", "keep");
            say("pp", &format!("has {VALUE}"));
            say("pp", "edit me");
            say("pp", "drop me");
            say("pp", "tail");
            crate::transcript::flush();
            crate::transcript::on_mask_save(|| {
                let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let flag = std::sync::Arc::clone(&done);
                let worker = std::thread::spawn(move || {
                    crate::transcript::push_system("pp", "s", "ADDED", None);
                    assert!(crate::transcript::test_set_text("pp", 2, "EDITED"));
                    assert!(crate::transcript::test_drop_row("pp", 3));
                    flag.store(true, Ordering::SeqCst);
                });
                let start = std::time::Instant::now();
                while !done.load(Ordering::SeqCst) {
                    if start.elapsed() > std::time::Duration::from_secs(2) {
                        panic!("the other thread did not finish");
                    }
                    std::thread::yield_now();
                }
                worker.join().unwrap();
            });
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert!(missed_chats(&events).is_empty(), "{:?}", missed_chats(&events));
            let mem = row_texts("pp");
            assert_eq!(
                mem,
                vec![
                    "keep".to_string(),
                    format!("has {}", secrets::MASK),
                    "EDITED".to_string(),
                    "tail".to_string(),
                    "ADDED".to_string(),
                ]
            );
            let raw = fs::read(crate::paths::transcript_path("pp")).unwrap();
            assert_eq!(raw.iter().filter(|byte| **byte == 0).count(), 0);
            crate::transcript::forget_for_test("pp");
            assert_eq!(row_texts("pp"), mem);
        });
    }

    #[test]
    fn a_reply_that_finishes_during_the_mask_keeps_its_tail() {
        with_home("sweep-finish-during", || {
            let _flags = Flags::new();
            let _planted = Planted("writing-bot");
            keep("ALPHAKEY", VALUE);
            crate::transcript::test_plant_writing("writing-bot", &format!("done {VALUE}"), &format!("wait {VALUE}"));
            crate::transcript::on_mask_save(|| {
                assert!(crate::transcript::test_extend_pending("writing-bot", " TAILEND"));
            });
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert!(missed_chats(&events).is_empty(), "{:?}", missed_chats(&events));
            let pending = crate::transcript::test_chat_text("writing-bot", 1).unwrap();
            assert!(pending.contains("TAILEND"), "{pending}");
            let file = file_text("writing-bot");
            assert!(file.contains("TAILEND"), "{file}");
            assert!(!file.contains(VALUE), "{file}");
            assert_eq!(file.bytes().filter(|byte| *byte == 0).count(), 0);
            crate::transcript::forget_for_test("writing-bot");
            let back = row_texts("writing-bot");
            assert!(back.iter().any(|text| text.contains("TAILEND")), "{back:?}");
        });
    }

    #[test]
    fn a_cut_save_keeps_its_last_row() {
        with_home("sweep-redo-row", || {
            let _flags = Flags::new();
            let _planted = Planted("parked-redo");
            crate::transcript::push_user("parked-redo", "user", "keep this");
            crate::transcript::push_user("parked-redo", "user", &format!("LASTROW {VALUE}"));
            crate::transcript::cancel_expect("parked-redo");
            crate::transcript::flush();
            park_chat("parked-redo");
            let parked = crate::paths::transcript_path("parked-redo");
            let home = crate::paths::home_dir();
            let orphan = home.join("transcripts/orphan-redo.jsonl");
            fs::write(&orphan, format!("{{\"text\":\"keep\"}}\n{{\"text\":\"LASTROW {VALUE}\"}}\n")).unwrap();
            keep("ALPHAKEY", VALUE);
            let preview = crate::transcript::preview("parked-redo").unwrap_or_default();
            assert!(preview.contains(VALUE), "{preview}");
            let events = find_home();
            assert!(crate::transcript::test_cut_last_line(&parked));
            assert!(crate::transcript::test_cut_last_line(&orphan));
            for path in [&parked, &orphan] {
                let cut = fs::read_to_string(path).unwrap();
                assert!(!cut.contains("LASTROW"), "{cut}");
                let mut redo = path.as_os_str().to_owned();
                redo.push(".redo");
                assert!(PathBuf::from(redo).is_file(), "{}", path.display());
            }
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            let missed = missed_chats(&events);
            assert!(!missed.iter().any(|chat| chat == "parked-redo" || chat == "orphan-redo"), "{missed:?}");
            assert_eq!(places_of(&events), 2);
            for path in [&parked, &orphan] {
                let body = fs::read_to_string(path).unwrap();
                assert!(body.contains("LASTROW"), "{body}");
                assert!(!body.contains(VALUE), "{body}");
                assert!(body.contains(secrets::MASK), "{body}");
                let mut redo = path.as_os_str().to_owned();
                redo.push(".redo");
                assert!(!PathBuf::from(redo).exists(), "{}", path.display());
            }
            let preview = crate::transcript::preview("parked-redo").unwrap_or_default();
            assert!(!preview.contains(VALUE), "{preview}");
        });
    }

    #[test]
    fn a_file_changed_outside_is_left_as_it_is() {
        with_home("sweep-outside", || {
            let _flags = Flags::new();
            let _front = Planted("front");
            let _back = Planted("back");
            let _cut = Planted("cut");
            let _added = Planted("added");
            let mut want = Vec::new();
            for key in ["front", "back", "cut", "added"] {
                say(key, &format!("one {VALUE}"));
                say(key, "two plain");
                say(key, &format!("three {VALUE}"));
                crate::transcript::flush();
                let path = crate::paths::transcript_path(key);
                let saved = fs::read_to_string(&path).unwrap();
                let next = match key {
                    "front" => {
                        format!("{{\"id\":\"x\",\"role\":\"system\",\"text\":\"OUTSIDE front\",\"ts\":1}}\n{saved}")
                    }
                    "back" => {
                        let head = saved.split_once('\n').unwrap().0;
                        format!("{head}\n{{\"id\":\"x\",\"role\":\"system\",\"text\":\"OUTSIDE back\",\"ts\":1}}\n")
                    }
                    "cut" => {
                        let bytes = saved.as_bytes();
                        String::from_utf8(bytes[..bytes.len() / 2].to_vec()).unwrap()
                    }
                    "added" => {
                        format!("{saved}{{\"id\":\"x\",\"role\":\"system\",\"text\":\"OUTSIDE added\",\"ts\":1}}\n")
                    }
                    _ => unreachable!(),
                };
                fs::write(&path, &next).unwrap();
                want.push((key, next, row_texts(key)));
            }
            keep("ALPHAKEY", VALUE);
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert_eq!(places_of(&events), 0);
            let missed = missed_chats(&events);
            for (key, next, rows) in &want {
                assert!(missed.iter().any(|chat| chat == *key), "{key} {missed:?}");
                assert_eq!(row_texts(key), *rows, "{key}");
                assert!(rows.iter().any(|text| text.contains(VALUE)), "{key}");
                assert!(rows.iter().all(|text| !text.contains(secrets::MASK)), "{key}");
                assert_eq!(fs::read_to_string(crate::paths::transcript_path(key)).unwrap(), *next, "{key}");
            }
        });
    }

    #[test]
    fn a_cut_that_cannot_be_finished_is_missed() {
        with_home("sweep-redo-stuck", || {
            let _flags = Flags::new();
            let _planted = Planted("stuck");
            crate::transcript::push_user("stuck", "user", "keep this");
            crate::transcript::push_user("stuck", "user", &format!("LASTROW {VALUE}"));
            crate::transcript::cancel_expect("stuck");
            crate::transcript::flush();
            park_chat("stuck");
            keep("ALPHAKEY", VALUE);
            let path = crate::paths::transcript_path("stuck");
            assert!(crate::transcript::test_cut_last_line(&path));
            let cut = fs::read(&path).unwrap();
            let mut redo = path.as_os_str().to_owned();
            redo.push(".redo");
            let redo = PathBuf::from(redo);
            assert!(redo.is_file());
            let events = find_home();
            let events = {
                let _fail = crate::transcript::fail_saves(&path);
                mask(ticket_of(&events), &["all/ALPHAKEY"])
            };
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert!(missed_chats(&events).iter().any(|chat| chat == "stuck"), "{:?}", missed_chats(&events));
            assert_eq!(fs::read(&path).unwrap(), cut);
            assert!(redo.is_file());
            assert!(!fs::read_to_string(&path).unwrap().contains("LASTROW"));
        });
    }

    /// A chat named in `missed` is not counted again as a skipped file.
    /// A different file that could not be read still is.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_chat_is_missed_and_another_blocked_file_is_skipped() {
        use std::os::unix::fs::PermissionsExt;
        with_home("sweep-missed-skip", || {
            let _flags = Flags::new();
            let _planted = Planted("locked-bot");
            keep("ALPHAKEY", VALUE);
            say("locked-bot", &format!("hello {VALUE}"));
            crate::transcript::flush();
            let home = crate::paths::home_dir();
            let chat = crate::paths::transcript_path("locked-bot");
            let other = home.join("memory/blocked.md");
            put(&home, "memory/blocked.md", "plain note");
            for path in [&chat, &other] {
                let mut perms = fs::metadata(path).unwrap().permissions();
                perms.set_mode(0);
                fs::set_permissions(path, perms).unwrap();
            }
            // Drops before `Planted`, so the chat file can be written again.
            struct Open([PathBuf; 2]);
            impl Drop for Open {
                fn drop(&mut self) {
                    for path in &self.0 {
                        let Ok(meta) = fs::metadata(path) else { continue };
                        let mut perms = meta.permissions();
                        perms.set_mode(0o644);
                        let _ = fs::set_permissions(path, perms);
                    }
                }
            }
            let _open = Open([chat, other]);
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            let (skipped, missed) = events
                .iter()
                .find_map(|ev| match ev {
                    Event::SweepDone { skipped, missed, .. } => Some((*skipped, missed.clone())),
                    _ => None,
                })
                .expect("done");
            assert_eq!(missed.len(), 1, "{missed:?}");
            assert_eq!(missed[0].chat, "locked-bot");
            assert_eq!(skipped, 1);
            assert_clean(&events, VALUE);
        });
    }

    #[test]
    fn a_file_beside_a_chat_is_only_reported() {
        with_home("sweep-beside", || {
            let _flags = Flags::new();
            keep("ALPHAKEY", VALUE);
            let home = crate::paths::home_dir();
            let line = format!("{{\"t\":\"{VALUE}\"}}\n");
            for rel in [
                "transcripts/x.jsonl.redo",
                "transcripts/x.jsonl.bak",
                "transcripts/old/y.jsonl",
                "transcripts/z.jsonl",
            ] {
                put(&home, rel, &line);
            }
            let events = find_home();
            assert_eq!(count_of(&events, "transcripts/x.jsonl.redo", "mask"), 0);
            assert_eq!(count_of(&events, "transcripts/x.jsonl.bak", "mask"), 0);
            assert_eq!(count_of(&events, "transcripts/old/y.jsonl", "mask"), 0);
            assert!(count_of(&events, "transcripts/x.jsonl.redo", "report") >= 1);
            assert!(count_of(&events, "transcripts/x.jsonl.bak", "report") >= 1);
            assert!(count_of(&events, "transcripts/old/y.jsonl", "report") >= 1);
            assert!(count_of(&events, "transcripts/z.jsonl", "mask") >= 1);
            assert_eq!(count_of(&events, "transcripts/z.jsonl", "report"), 0);
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert!(missed_chats(&events).is_empty(), "{:?}", missed_chats(&events));
            assert!(read(&home, "transcripts/x.jsonl.redo").contains(VALUE));
            assert!(read(&home, "transcripts/x.jsonl.bak").contains(VALUE));
            assert!(read(&home, "transcripts/old/y.jsonl").contains(VALUE));
            assert!(!read(&home, "transcripts/z.jsonl").contains(VALUE));
            assert!(read(&home, "transcripts/z.jsonl").contains(secrets::MASK));
        });
    }

    #[test]
    fn a_parked_line_is_one_place() {
        with_home("sweep-parked-place", || {
            let _flags = Flags::new();
            let _planted = Planted("pp");
            crate::transcript::push_user("pp", "user", &format!("hello {VALUE}"));
            crate::transcript::cancel_expect("pp");
            crate::transcript::flush();
            park_chat("pp");
            keep("ALPHAKEY", VALUE);
            let preview = crate::transcript::preview("pp").unwrap_or_default();
            assert!(preview.contains(VALUE), "{preview}");
            let events = find_home();
            let events = mask(ticket_of(&events), &["all/ALPHAKEY"]);
            assert!(err_of(&events).is_empty(), "{}", err_of(&events));
            assert_eq!(places_of(&events), 1);
            let preview = crate::transcript::preview("pp").unwrap_or_default();
            assert!(!preview.contains(VALUE), "{preview}");
            assert!(preview.contains(secrets::MASK), "{preview}");
            assert!(!file_text("pp").contains(VALUE));
        });
    }

    #[test]
    fn every_home_name_the_code_writes_is_classified() {
        let names = scan_home_joins();
        for need in ["transcripts", "agents.json", "waits", "skills", "worktrees", "uploads", "memory", "crew.log"] {
            assert!(names.iter().any(|name| name == need), "missing {need}");
        }
        let unknown: Vec<_> = names.iter().filter(|name| class_of(name).is_none()).cloned().collect();
        assert!(unknown.is_empty(), "{unknown:?}");
        assert_eq!(class_of("crew.log.1"), Some(Class::Mask));
        assert_eq!(class_of("crew.log.lock"), Some(Class::Skip));
        assert_eq!(class_of("memory.lock"), Some(Class::Skip));
        assert_eq!(class_of("remote-jobs.json"), Some(Class::Report));
        assert_eq!(class_of("team-memory"), Some(Class::Server));
        for name in NOT_SCANNED {
            assert_eq!(class_of(name), Some(Class::Unscanned));
        }
    }

    fn scan_home_joins() -> Vec<String> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/main.rs");
        let mut seen = std::collections::HashSet::new();
        let mut queue = vec![root];
        let mut names = Vec::new();
        while let Some(file) = queue.pop() {
            if !seen.insert(file.clone()) {
                continue;
            }
            let Ok(src) = fs::read_to_string(&file) else { continue };
            let tokens = tokenize(&src);
            let (found, mods) = walk_tokens(&tokens);
            names.extend(found);
            let is_root = file.file_stem().and_then(|s| s.to_str()) == Some("main") || file.file_stem().and_then(|s| s.to_str()) == Some("lib");
            for (name, paths) in mods {
                for cand in module_files(&file, is_root, &name, &paths) {
                    if cand.is_file() {
                        queue.push(cand);
                    }
                }
            }
        }
        names.sort();
        names.dedup();
        names
    }

    fn module_files(current: &Path, is_root: bool, name: &str, paths: &[String]) -> Vec<PathBuf> {
        let dir = current.parent().unwrap();
        let stem = current.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let mut out = Vec::new();
        if is_root || stem == "mod" {
            out.push(dir.join(format!("{name}.rs")));
            out.push(dir.join(name).join("mod.rs"));
        } else {
            out.push(dir.join(stem).join(format!("{name}.rs")));
            out.push(dir.join(stem).join(name).join("mod.rs"));
        }
        for path in paths {
            out.push(dir.join(path));
        }
        out
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Tk {
        Ident,
        Str,
        LParen,
        RParen,
        LBrace,
        RBrace,
        Semi,
        Dot,
        Attr,
    }

    struct Tok {
        kind: Tk,
        text: String,
    }

    fn tokenize(src: &str) -> Vec<Tok> {
        let b = src.as_bytes();
        let mut i = 0;
        let mut out = Vec::new();
        while i < b.len() {
            if b[i].is_ascii_whitespace() {
                i += 1;
                continue;
            }
            if b[i] == b'/' && b.get(i + 1) == Some(&b'/') {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                i = skip_block(b, i);
                continue;
            }
            if b[i] == b'#' {
                if let Some((inner, next)) = scan_attr(src, b, i) {
                    out.push(Tok { kind: Tk::Attr, text: inner });
                    i = next;
                    continue;
                }
                i += 1;
                continue;
            }
            if b[i] == b'\'' {
                i = skip_char_or_life(b, i);
                continue;
            }
            if is_ident_start(b[i]) {
                let start = i;
                i += 1;
                while i < b.len() && is_ident_cont(b[i]) {
                    i += 1;
                }
                let word = &src[start..i];
                if let Some((quote, hashes)) = string_open(word, b, i) {
                    let (text, next) = if hashes == usize::MAX {
                        scan_cooked(src, b, quote)
                    } else {
                        scan_raw(src, b, quote, hashes)
                    };
                    out.push(Tok { kind: Tk::Str, text });
                    i = next;
                    continue;
                }
                if word == "r" && b.get(i) == Some(&b'#') && b.get(i + 1).is_some_and(|c| is_ident_start(*c)) {
                    i += 2;
                    while i < b.len() && is_ident_cont(b[i]) {
                        i += 1;
                    }
                    continue;
                }
                out.push(Tok { kind: Tk::Ident, text: word.to_string() });
                continue;
            }
            if b[i] == b'"' {
                let (text, next) = scan_cooked(src, b, i);
                out.push(Tok { kind: Tk::Str, text });
                i = next;
                continue;
            }
            let kind = match b[i] {
                b'(' => Some(Tk::LParen),
                b')' => Some(Tk::RParen),
                b'{' => Some(Tk::LBrace),
                b'}' => Some(Tk::RBrace),
                b';' => Some(Tk::Semi),
                b'.' => Some(Tk::Dot),
                _ => None,
            };
            if let Some(kind) = kind {
                out.push(Tok { kind, text: String::new() });
            }
            i += utf8_width(b[i]);
        }
        out
    }

    fn walk_tokens(tokens: &[Tok]) -> (Vec<String>, Vec<(String, Vec<String>)>) {
        let mut i = 0;
        let mut attrs: Vec<String> = Vec::new();
        let mut names = Vec::new();
        let mut mods = Vec::new();
        let mut depth = 0i32;
        let mut skip_to: Option<i32> = None;
        while i < tokens.len() {
            if let Some(stop) = skip_to {
                match tokens[i].kind {
                    Tk::LBrace => depth += 1,
                    Tk::RBrace => {
                        depth -= 1;
                        if depth == stop {
                            skip_to = None;
                        }
                    }
                    _ => {}
                }
                i += 1;
                continue;
            }
            match tokens[i].kind {
                Tk::Attr => {
                    attrs.push(tokens[i].text.clone());
                    i += 1;
                }
                Tk::LBrace => {
                    if attrs.iter().any(|attr| attr_is_test_only(attr)) {
                        attrs.clear();
                        skip_to = Some(depth);
                        continue;
                    }
                    depth += 1;
                    attrs.clear();
                    i += 1;
                }
                Tk::RBrace => {
                    depth -= 1;
                    attrs.clear();
                    i += 1;
                }
                Tk::Ident if tokens[i].text == "pub" || tokens[i].text == "async" || tokens[i].text == "unsafe" => {
                    if tokens[i].text == "pub" && tokens.get(i + 1).is_some_and(|tok| tok.kind == Tk::LParen) {
                        i = skip_paren(tokens, i + 1);
                    }
                    i += 1;
                }
                Tk::Ident if tokens[i].text == "const" && tokens.get(i + 1).is_some_and(|tok| tok.text == "fn") => {
                    i += 1;
                }
                Tk::Ident if is_item(&tokens[i].text) => {
                    let test_only = attrs.iter().any(|attr| attr_is_test_only(attr));
                    let paths: Vec<String> = attrs.iter().flat_map(|attr| attr_paths(attr)).collect();
                    let word = tokens[i].text.clone();
                    let mod_name = if word == "mod" {
                        tokens.get(i + 1).filter(|tok| tok.kind == Tk::Ident).map(|tok| tok.text.clone()).unwrap_or_default()
                    } else {
                        String::new()
                    };
                    attrs.clear();
                    if test_only {
                        if let Some(at) = find_body(tokens, i, depth) {
                            skip_to = Some(depth);
                            i = at;
                            continue;
                        }
                        i += 1;
                        continue;
                    }
                    if word == "mod" && !mod_name.is_empty() && find_body(tokens, i, depth).is_none() {
                        mods.push((mod_name, paths));
                    }
                    i += 1;
                }
                Tk::Ident if tokens[i].text == "home_dir" => {
                    if let Some(lit) = join_lit(tokens, i) {
                        names.push(lit);
                    }
                    attrs.clear();
                    i += 1;
                }
                Tk::Ident => {
                    attrs.clear();
                    i += 1;
                }
                _ => i += 1,
            }
        }
        (names, mods)
    }

    fn is_item(word: &str) -> bool {
        matches!(word, "fn" | "mod" | "impl" | "struct" | "enum" | "trait" | "const" | "static" | "type" | "use" | "extern")
    }

    fn join_lit(tokens: &[Tok], i: usize) -> Option<String> {
        if tokens.get(i + 1)?.kind != Tk::LParen || tokens.get(i + 2)?.kind != Tk::RParen || tokens.get(i + 3)?.kind != Tk::Dot {
            return None;
        }
        if tokens.get(i + 4)?.kind != Tk::Ident || tokens.get(i + 4)?.text != "join" || tokens.get(i + 5)?.kind != Tk::LParen {
            return None;
        }
        if tokens.get(i + 6)?.kind != Tk::Str {
            return None;
        }
        Some(tokens[i + 6].text.clone())
    }

    fn find_body(tokens: &[Tok], from: usize, depth: i32) -> Option<usize> {
        let mut i = from;
        let mut paren = 0i32;
        let mut brace = depth;
        while i < tokens.len() {
            match tokens[i].kind {
                Tk::LParen => paren += 1,
                Tk::RParen => paren -= 1,
                Tk::LBrace if paren == 0 && brace == depth => return Some(i),
                Tk::LBrace => brace += 1,
                Tk::RBrace => {
                    if brace > 0 {
                        brace -= 1;
                    }
                }
                Tk::Semi if paren == 0 && brace == depth => return None,
                _ => {}
            }
            i += 1;
        }
        None
    }

    fn skip_paren(tokens: &[Tok], open_at: usize) -> usize {
        let mut depth = 0i32;
        let mut i = open_at;
        while i < tokens.len() {
            match tokens[i].kind {
                Tk::LParen => depth += 1,
                Tk::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        return i;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        i.saturating_sub(1)
    }

    fn attr_is_test_only(attr: &str) -> bool {
        let attr = attr.trim();
        if attr == "test" || attr.ends_with("::test") {
            return true;
        }
        let Some(rest) = attr.strip_prefix("cfg(") else { return false };
        let Some(expr) = rest.strip_suffix(')') else { return false };
        expr_is_test_only(expr.trim())
    }

    fn expr_is_test_only(expr: &str) -> bool {
        let expr = expr.trim();
        if expr == "test" {
            return true;
        }
        if let Some(inner) = wrapped(expr, "all") {
            return split_args(inner).iter().any(|part| expr_is_test_only(part));
        }
        if let Some(inner) = wrapped(expr, "any") {
            let parts = split_args(inner);
            return !parts.is_empty() && parts.iter().all(|part| expr_is_test_only(part));
        }
        false
    }

    fn wrapped<'a>(expr: &'a str, name: &str) -> Option<&'a str> {
        let rest = expr.strip_prefix(name)?.trim_start();
        let rest = rest.strip_prefix('(')?;
        rest.strip_suffix(')')
    }

    fn split_args(input: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut depth = 0i32;
        let mut start = 0;
        for (i, ch) in input.char_indices() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    out.push(input[start..i].trim());
                    start = i + 1;
                }
                _ => {}
            }
        }
        let last = input[start..].trim();
        if !last.is_empty() {
            out.push(last);
        }
        out
    }

    fn attr_paths(attr: &str) -> Vec<String> {
        let b = attr.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i + 6 < b.len() {
            let boundary = i == 0 || !b[i - 1].is_ascii_alphanumeric();
            if boundary && b[i..].starts_with(b"path") {
                let mut j = i + 4;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < b.len() && b[j] == b'=' {
                    j += 1;
                    while j < b.len() && b[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < b.len() && b[j] == b'"' {
                        if let Some(end) = attr[j + 1..].find('"') {
                            out.push(attr[j + 1..j + 1 + end].to_string());
                            i = j + 1 + end;
                            continue;
                        }
                    }
                }
            }
            i += 1;
        }
        out
    }

    fn string_open(word: &str, b: &[u8], i: usize) -> Option<(usize, usize)> {
        if !matches!(word, "r" | "br" | "cr" | "b" | "c") {
            return None;
        }
        let raw = matches!(word, "r" | "br" | "cr");
        let mut j = i;
        let mut hashes = 0usize;
        if raw {
            while j < b.len() && b[j] == b'#' {
                hashes += 1;
                j += 1;
            }
        }
        if j < b.len() && b[j] == b'"' {
            return Some((j, if raw { hashes } else { usize::MAX }));
        }
        None
    }

    fn scan_cooked(src: &str, b: &[u8], quote: usize) -> (String, usize) {
        let mut j = quote + 1;
        let mut out = String::new();
        while j < b.len() {
            if b[j] == b'\\' && j + 1 < b.len() {
                let n = b[j + 1];
                match n {
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'\\' | b'\'' | b'"' => out.push(n as char),
                    b'u' => {
                        j += 2;
                        if j < b.len() && b[j] == b'{' {
                            j += 1;
                            let start = j;
                            while j < b.len() && b[j] != b'}' {
                                j += 1;
                            }
                            if let Ok(code) = u32::from_str_radix(&src[start..j.min(src.len())], 16) {
                                if let Some(ch) = char::from_u32(code) {
                                    out.push(ch);
                                }
                            }
                            if j < b.len() && b[j] == b'}' {
                                j += 1;
                            }
                        }
                        continue;
                    }
                    _ => out.push(n as char),
                }
                j += 2;
                continue;
            }
            if b[j] == b'"' {
                return (out, j + 1);
            }
            let w = utf8_width(b[j]);
            out.push_str(&src[j..(j + w).min(src.len())]);
            j += w;
        }
        (out, j)
    }

    fn scan_raw(src: &str, b: &[u8], quote: usize, hashes: usize) -> (String, usize) {
        let mut j = quote + 1;
        let start = j;
        while j < b.len() {
            if b[j] == b'"' {
                let mut k = 0;
                while k < hashes && j + 1 + k < b.len() && b[j + 1 + k] == b'#' {
                    k += 1;
                }
                if k == hashes {
                    return (src[start..j].to_string(), j + 1 + hashes);
                }
            }
            j += 1;
        }
        (String::new(), b.len())
    }

    fn scan_attr(src: &str, b: &[u8], i: usize) -> Option<(String, usize)> {
        let mut j = i + 1;
        if j < b.len() && b[j] == b'!' {
            j += 1;
        }
        if j >= b.len() || b[j] != b'[' {
            return None;
        }
        let inner_at = j + 1;
        let mut depth = 1i32;
        j += 1;
        while j < b.len() && depth > 0 {
            if b[j] == b'"' {
                j = scan_cooked(src, b, j).1;
                continue;
            }
            if is_ident_start(b[j]) {
                let start = j;
                j += 1;
                while j < b.len() && is_ident_cont(b[j]) {
                    j += 1;
                }
                let word = &src[start..j];
                if let Some((quote, hashes)) = string_open(word, b, j) {
                    j = if hashes == usize::MAX { scan_cooked(src, b, quote).1 } else { scan_raw(src, b, quote, hashes).1 };
                    continue;
                }
                continue;
            }
            if b[j] == b'\'' {
                j = skip_char_or_life(b, j);
                continue;
            }
            if b[j] == b'/' && b.get(j + 1) == Some(&b'/') {
                while j < b.len() && b[j] != b'\n' {
                    j += 1;
                }
                continue;
            }
            if b[j] == b'/' && b.get(j + 1) == Some(&b'*') {
                j = skip_block(b, j);
                continue;
            }
            if b[j] == b'[' {
                depth += 1;
            } else if b[j] == b']' {
                depth -= 1;
                if depth == 0 {
                    return Some((src[inner_at..j].to_string(), j + 1));
                }
            }
            j += 1;
        }
        None
    }

    fn skip_block(b: &[u8], i: usize) -> usize {
        let mut j = i + 2;
        let mut depth = 1i32;
        while j < b.len() && depth > 0 {
            if b[j] == b'/' && b.get(j + 1) == Some(&b'*') {
                depth += 1;
                j += 2;
                continue;
            }
            if b[j] == b'*' && b.get(j + 1) == Some(&b'/') {
                depth -= 1;
                j += 2;
                continue;
            }
            j += 1;
        }
        j
    }

    fn skip_char_or_life(b: &[u8], i: usize) -> usize {
        if i + 1 >= b.len() {
            return (i + 1).min(b.len());
        }
        if b[i + 1] == b'\\' {
            let mut j = i + 2;
            if j < b.len() && b[j] == b'u' && b.get(j + 1) == Some(&b'{') {
                j += 2;
                while j < b.len() && b[j] != b'}' {
                    j += 1;
                }
                if j < b.len() {
                    j += 1;
                }
            } else if j < b.len() {
                j += 1;
            }
            if j < b.len() && b[j] == b'\'' {
                return j + 1;
            }
            return i + 1;
        }
        let w = utf8_width(b[i + 1]);
        let j = i + 1 + w;
        if j < b.len() && b[j] == b'\'' {
            return j + 1;
        }
        i + 1
    }

    fn is_ident_start(b: u8) -> bool {
        b.is_ascii_alphabetic() || b == b'_'
    }

    fn is_ident_cont(b: u8) -> bool {
        is_ident_start(b) || b.is_ascii_digit()
    }

    fn utf8_width(b: u8) -> usize {
        if b < 0x80 {
            1
        } else if b < 0xE0 {
            2
        } else if b < 0xF0 {
            3
        } else {
            4
        }
    }
}
