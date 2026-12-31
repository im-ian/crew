use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::paths;
use crate::protocol::{
    SkillUse,
    ApprovalState, ChatMessage, ChoiceCard, ChoiceState, Event, MessageKind, Role,
};
use crate::rows::{is_crew_marker_line, strip_crew_markers};

mod store;
use store::{AgentChat, RowsAt, SlotRef};

const EMIT_INTERVAL: Duration = Duration::from_millis(60);
const SEAL_IDLE: Duration = Duration::from_millis(650);
const EXPECT_TIMEOUT: Duration = Duration::from_millis(2000);

static ID_SEQ: AtomicU64 = AtomicU64::new(1);
static SEAL_HOOK: OnceLock<fn(&str, &ChatMessage)> = OnceLock::new();

pub fn set_seal_hook(hook: fn(&str, &ChatMessage)) {
    let _ = SEAL_HOOK.set(hook);
}

/// A chat's rows. Every change gives the rows a new `rev`, so what the
/// channel list quotes from them (`Summary`) is worked out again only after a
/// change, not on every refresh. Each change also keeps the lowest row it
/// touched, so the writer saves from there on and not the whole file: the
/// methods below say which row they change, and a change through `DerefMut`,
/// which cannot say, counts from the first.
struct Rows {
    list: Vec<ChatMessage>,
    rev: u64,
    /// The first row changed since the writer last took it. `usize::MAX`:
    /// none.
    low: usize,
}

impl Default for Rows {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

/// Unique across chats and over a reset, so a summary never matches rows it
/// was not taken from.
static ROWS_REV: AtomicU64 = AtomicU64::new(1);

impl Rows {
    fn new(list: Vec<ChatMessage>) -> Self {
        Self::at(list, Self::fresh_rev())
    }

    /// A `rev` no rows had before: for new rows, and for a chat a boot
    /// parks without reading it in (`scan`).
    fn fresh_rev() -> u64 {
        ROWS_REV.fetch_add(1, Ordering::Relaxed)
    }

    /// Rows read back in that are the ones `rev` named: a parked chat whose
    /// file is as the park left it.
    fn at(list: Vec<ChatMessage>, rev: u64) -> Self {
        Self { list, rev, low: usize::MAX }
    }

    /// Row `at` is about to change.
    fn touch(&mut self, at: usize) {
        self.rev = Self::fresh_rev();
        self.low = self.low.min(at);
    }

    /// Where the writer saves from, and from now on nothing is changed.
    fn take_low(&mut self) -> usize {
        std::mem::replace(&mut self.low, usize::MAX)
    }

    fn push(&mut self, m: ChatMessage) {
        self.touch(self.list.len());
        self.list.push(m);
    }

    fn insert(&mut self, at: usize, m: ChatMessage) {
        self.touch(at);
        self.list.insert(at, m);
    }

    fn remove(&mut self, at: usize) -> ChatMessage {
        self.touch(at);
        self.list.remove(at)
    }

    fn last_mut(&mut self) -> Option<&mut ChatMessage> {
        let at = self.list.len().checked_sub(1)?;
        self.touch(at);
        self.list.last_mut()
    }

    fn get_mut(&mut self, at: usize) -> Option<&mut ChatMessage> {
        if at >= self.list.len() {
            return None;
        }
        self.touch(at);
        self.list.get_mut(at)
    }

    /// The last row `hit` picks, to change.
    fn rfind_mut(&mut self, hit: impl Fn(&ChatMessage) -> bool) -> Option<&mut ChatMessage> {
        let at = self.list.iter().rposition(hit)?;
        self.touch(at);
        Some(&mut self.list[at])
    }

    /// `change` on every row; it says whether it changed the row. Only the
    /// rows it changed count as changed.
    fn each_mut(&mut self, mut change: impl FnMut(&mut ChatMessage) -> bool) {
        let mut first = None;
        for (at, m) in self.list.iter_mut().enumerate() {
            if change(m) && first.is_none() {
                first = Some(at);
            }
        }
        if let Some(at) = first {
            self.touch(at);
        }
    }

    /// `change` on the list, which keeps the rows above `from` as they are.
    fn change_from(&mut self, from: usize, change: impl FnOnce(&mut Vec<ChatMessage>)) {
        self.touch(from);
        change(&mut self.list);
    }
}

impl<I: std::slice::SliceIndex<[ChatMessage]>> std::ops::Index<I> for Rows {
    type Output = I::Output;
    fn index(&self, at: I) -> &I::Output {
        &self.list[at]
    }
}

impl std::ops::IndexMut<usize> for Rows {
    fn index_mut(&mut self, at: usize) -> &mut ChatMessage {
        self.touch(at);
        &mut self.list[at]
    }
}

impl std::ops::Deref for Rows {
    type Target = Vec<ChatMessage>;
    fn deref(&self) -> &Vec<ChatMessage> {
        &self.list
    }
}

impl std::ops::DerefMut for Rows {
    fn deref_mut(&mut self) -> &mut Vec<ChatMessage> {
        self.touch(0);
        &mut self.list
    }
}

impl<'a> IntoIterator for &'a Rows {
    type Item = &'a ChatMessage;
    type IntoIter = std::slice::Iter<'a, ChatMessage>;
    fn into_iter(self) -> Self::IntoIter {
        self.list.iter()
    }
}

/// The chat's file as the writer left it: where each row's line starts, and
/// where the file ends. A new chat, or one whose file was not read, has no
/// layout, and its first save writes the whole file.
#[derive(Default)]
struct Disk {
    known: bool,
    starts: Vec<u64>,
    end: u64,
    /// The file ends with a newline, so a line added after starts on its own.
    clean_end: bool,
    /// The file is there but could not be read (no permission, too many
    /// open files): the chat in memory is not the conversation, and saving
    /// it would put its few rows over the file. It is not saved until the
    /// file reads: each save tries it again (`take_in_reread`).
    unread: bool,
    /// A line in the file is not its row as memory holds it: a save masked
    /// a live secret in it, or cleared a value typed into a secret field
    /// (`line_of`). Read back, the file gives other rows. Only a whole
    /// save that hides nothing, or a read, clears it.
    masked: bool,
}

impl Disk {
    fn of(starts: Vec<u64>, end: u64, clean_end: bool) -> Self {
        Self { known: true, starts, end, clean_end, unread: false, masked: false }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn new_id() -> String {
    let n = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{}-{n}", now_ms())
}

fn persist_path(key: &str) -> std::path::PathBuf {
    paths::transcript_path(key)
}

/// How much of a chat file a read a line at a time takes in at once, beside
/// the line it is on.
const READ_BUF: usize = 64 * 1024;

/// A line longer than this gives its room back once it is read: one pasted
/// 3 MB log does not keep 3 MB for every line after it.
const LONG_LINE: usize = 1024 * 1024;

/// One line of a chat file as its row. A line that does not read as one
/// (empty, cut short, not JSON, not UTF-8) is none: it is skipped, and stays
/// in the file until a save rewrites from above it. Every read of a chat
/// file, whole or a line at a time, goes through here, so each counts the
/// same rows.
pub(crate) fn row_of(line: &[u8]) -> Option<ChatMessage> {
    let text = std::str::from_utf8(line).ok()?.trim();
    if text.is_empty() {
        return None;
    }
    serde_json::from_str(text).ok()
}

/// A chat file's lines, read one at a time, each with where it starts, and
/// the rows among them (`row_of`). Only the line being read is held, beside
/// the reader's own buffer: a 12 MB chat is never one 12 MB block.
struct RowStream<R> {
    read: R,
    line: Vec<u8>,
    /// Where the next line starts. At the end of the stream, the file's length.
    end: u64,
    /// The last byte read: whether the file ends with a newline.
    last: Option<u8>,
    /// A read that failed. The stream ends there, and `finish` says so.
    failed: Option<std::io::Error>,
}

impl<R: BufRead> RowStream<R> {
    fn new(read: R) -> Self {
        Self { read, line: Vec::new(), end: 0, last: None, failed: None }
    }

    /// The next line, with its newline when it has one, and where it
    /// starts. None at the end, and once a read failed.
    fn next_line(&mut self) -> Option<(u64, &[u8])> {
        if self.failed.is_some() {
            return None;
        }
        self.line.clear();
        if self.line.capacity() > LONG_LINE {
            self.line.shrink_to(READ_BUF);
        }
        match self.read.read_until(b'\n', &mut self.line) {
            Ok(0) => None,
            Ok(n) => {
                #[cfg(test)]
                tests::note_line_room(self.line.capacity());
                let start = self.end;
                self.end += n as u64;
                self.last = self.line.last().copied();
                Some((start, &self.line))
            }
            Err(err) => {
                self.failed = Some(err);
                None
            }
        }
    }

    /// The file ends with a newline, or is empty.
    fn clean_end(&self) -> bool {
        self.last.is_none_or(|b| b == b'\n')
    }

    /// Whether every line was read, and if not, why.
    fn finish(&mut self) -> std::io::Result<()> {
        self.failed.take().map_or(Ok(()), Err)
    }
}

impl<R: BufRead> Iterator for RowStream<R> {
    type Item = (u64, ChatMessage);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let (start, line) = self.next_line()?;
            if let Some(row) = row_of(line) {
                return Some((start, row));
            }
        }
    }
}

/// Every row of a stream, with the file's layout. Room for `hint` rows is
/// taken at once: a parked chat knows how many it has.
fn gather<R: BufRead>(lines: &mut RowStream<R>, hint: usize) -> std::io::Result<(Vec<ChatMessage>, Disk)> {
    let mut rows = Vec::with_capacity(hint);
    let mut starts = Vec::with_capacity(hint);
    for (start, row) in lines.by_ref() {
        starts.push(start);
        rows.push(row);
    }
    lines.finish()?;
    Ok((rows, Disk::of(starts, lines.end, lines.clean_end())))
}

/// A chat file's rows, from bytes already in memory, with the file's layout:
/// the lines a read a line at a time finds.
fn parse_rows(bytes: &[u8]) -> (Vec<ChatMessage>, Disk) {
    gather(&mut RowStream::new(bytes), 0).expect("bytes in memory are read whole")
}

/// A chat file as a save or a read found it: how long, when last written,
/// and which file (a whole save puts a new one in place).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    len: u64,
    mtime: SystemTime,
    ino: u64,
}

impl Stamp {
    fn of(meta: &fs::Metadata) -> Option<Self> {
        #[cfg(unix)]
        let ino = std::os::unix::fs::MetadataExt::ino(meta);
        #[cfg(not(unix))]
        let ino = 0;
        Some(Self { len: meta.len(), mtime: meta.modified().ok()?, ino })
    }
}

fn stamp_of(path: &Path) -> Option<Stamp> {
    fs::metadata(path).ok().as_ref().and_then(Stamp::of)
}

/// A chat file as `settle` leaves it to be read.
enum Body {
    /// The file, open, as the last save left it. `redo_left`: a `.redo` is
    /// still beside it, its removal failed, and the next read would finish
    /// that save again, in place.
    File { file: fs::File, redo_left: bool },
    /// A save cut short that could not be finished: the chat as it is to be,
    /// which the file is not yet. The `.redo` stays until it is written whole.
    Unsaved(Vec<u8>),
}

/// A chat file ready to be read, and which file it is.
struct Settled {
    body: Body,
    stamp: Option<Stamp>,
    /// A save cut short was finished on the file first, or tried: the file
    /// is not the one the last save in this run left.
    recovered: bool,
}

/// What finishing a cut-short tail save did.
enum Recovery {
    /// No `.redo`, or one that did not fit and was dropped: the file is as it was.
    Nothing,
    /// The rows were put back in the file.
    Done,
    /// They could not be: the chat as it is to be, and the `.redo` stays.
    Pending(Vec<u8>),
    /// They could not be, and the file could not be read to hand the chat
    /// on either: the `.redo` stays, and the read fails with this.
    Failed(std::io::Error),
}

/// A chat file as the writer leaves it between saves, opened with `DISK`
/// held: a tail save the last run did not finish is finished first
/// (`recover_tail`), so the file is what the last save meant to leave.
/// Every read of a chat file goes through here.
///
/// It does not hold rows still only in memory. Read once `DISK` is let go,
/// the open file has to be pinned (`Stored`): a save may come meanwhile.
///
/// A cut save that can be neither finished nor handed on is an error, as a
/// file that cannot be opened is: the file may be cut at the save, and the
/// `.redo` is the one copy of the rows after it. Read as the whole chat, the
/// next save would put its own `.redo` over that one.
fn settle(held: &DiskGuard, path: &Path) -> std::io::Result<Settled> {
    let recovered = match recover_tail(held, path) {
        // The save could not be finished: the chat as it is to be is not the
        // file yet, and the `.redo` stays until it is written whole.
        Recovery::Pending(whole) => {
            #[cfg(test)]
            tests::note_whole_read();
            return Ok(Settled { body: Body::Unsaved(whole), stamp: None, recovered: true });
        }
        Recovery::Failed(err) => return Err(err),
        Recovery::Done => true,
        Recovery::Nothing => false,
    };
    let file = fs::File::open(path)?;
    let stamp = file.metadata().ok().as_ref().and_then(Stamp::of);
    let redo_left = redo_path(path).exists();
    Ok(Settled { body: Body::File { file, redo_left }, stamp, recovered })
}

/// A chat's file read as a load reads it.
struct ReadIn {
    rows: Vec<ChatMessage>,
    disk: Disk,
    stamp: Option<Stamp>,
    recovered: bool,
    /// A save cut short could not be finished: `rows` are what it meant to
    /// leave and the file is behind them. Once the chat is in the map it goes
    /// on the dirty list, and is written whole before anything else goes
    /// over the `.redo` (`store::put_in`).
    unsaved: bool,
}

/// A chat's file read as a load reads it (`settle`), a line at a time and
/// with `DISK` held throughout, with where each row's line starts. `hint`:
/// how many rows it is thought to hold, room for them taken at once. No
/// file: no rows, and no layout. A file that is there and could not be read,
/// or not to its end, is an error, and what becomes of its chat is the
/// caller's to say (`store::read_in`).
fn read_held(held: &DiskGuard, path: &Path, hint: Option<usize>) -> std::io::Result<ReadIn> {
    match settle(held, path) {
        Ok(settled) => read_settled(path, settled, hint),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(ReadIn::none()),
        Err(err) => Err(err),
    }
}

impl ReadIn {
    /// No file yet: no rows, and the first save writes it whole.
    fn none() -> Self {
        ReadIn { rows: Vec::new(), disk: Disk::default(), stamp: None, recovered: false, unsaved: false }
    }
}

/// The rows of a file `settle` left to be read, read to its end with `DISK`
/// still held (`read_held`).
fn read_settled(path: &Path, settled: Settled, hint: Option<usize>) -> std::io::Result<ReadIn> {
    match settled {
        Settled { body: Body::Unsaved(bytes), .. } => {
            #[cfg(test)]
            tests::note_whole_read();
            let (mut rows, _) = parse_rows(&bytes);
            retire_false_pickers(&mut rows);
            Ok(ReadIn { rows, disk: Disk::default(), stamp: None, recovered: true, unsaved: true })
        }
        Settled { body: Body::File { file, .. }, stamp, recovered } => {
            #[cfg(test)]
            let file = tests::reads_as(path, file);
            #[cfg(not(test))]
            let _ = path;
            let mut lines = RowStream::new(BufReader::with_capacity(READ_BUF, file));
            let (mut rows, disk) = gather(&mut lines, hint.unwrap_or(0))?;
            retire_false_pickers(&mut rows);
            Ok(ReadIn { rows, disk, stamp, recovered, unsaved: false })
        }
    }
}

/// What a boot's pass over a chat file found, a line at a time and never the
/// whole file: what a chat parked without being read in keeps
/// (`store::Parked`). Its rows are counted as a read-in counts them
/// (`row_of`), so the read-in that finds the same file takes `rev` back.
struct Scan {
    rows: usize,
    rev: u64,
    /// In Korean and in English, both taken at `rev`.
    summary: [Summary; 2],
    /// Every question card's id, whatever its state: sorted, once each.
    card_ids: Vec<String>,
    /// A row waits on the user or the bot (`waits_on_user_row`).
    waits: bool,
    /// The open file's, taken after a save cut short was finished on it.
    stamp: Option<Stamp>,
}

/// What a boot makes of a chat file (`scan`).
enum Scanned {
    /// Nothing in it waits on anything: it may stay on disk.
    Resting(Scan),
    /// Read in, as a load reads it: no file, or a row that waits.
    Read(ReadIn),
    /// Read in, as a load reads it, because `settle` did not leave the file
    /// as a save left it: not looked over for what waits.
    Unsettled(ReadIn),
}

/// A chat file looked over at boot, with `DISK` held: once, a line at a time,
/// as a load reads it (`settle`, then `row_of` on each line), with no row
/// kept. One with a row that waits (`waits_on_user_row`) is read in after
/// all, from the same open file: the lookups that find those rows go over
/// chats in memory. So is one `settle` did not leave as a save left it: a
/// save cut short that could not be finished (`Body::Unsaved`), or a `.redo`
/// still beside it, which a park would refuse (`Busy::Unsettled`).
///
/// `Err`: the file is there and could not be read, or not to its end. What
/// becomes of the chat is the caller's to say, as for `read_held`.
fn scan(held: &DiskGuard, path: &Path) -> std::io::Result<Scanned> {
    let settled = match settle(held, path) {
        Ok(settled) => settled,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Scanned::Read(ReadIn::none())),
        Err(err) => return Err(err),
    };
    match settled {
        Settled { body: Body::File { file, redo_left: false }, stamp, recovered } => {
            let scan = scan_file(path, &file, stamp)?;
            if !scan.waits {
                return Ok(Scanned::Resting(scan));
            }
            use std::io::Seek;
            (&file).seek(std::io::SeekFrom::Start(0))?;
            let settled = Settled { body: Body::File { file, redo_left: false }, stamp, recovered };
            read_settled(path, settled, Some(scan.rows)).map(Scanned::Read)
        }
        settled => read_settled(path, settled, None).map(Scanned::Unsettled),
    }
}

/// `scan`'s pass over an open chat file. The summary is worked out as for
/// rows in memory (`SummaryFold`, `preview_from_end`): the fold over each row
/// as it is read, the quote from the rows at the end, read again
/// (`row_again`).
fn scan_file(path: &Path, file: &fs::File, stamp: Option<Stamp>) -> std::io::Result<Scan> {
    #[cfg(test)]
    let read = tests::reads_as(path, file.try_clone()?);
    #[cfg(not(test))]
    let read = {
        let _ = path;
        file
    };
    let mut lines = RowStream::new(BufReader::with_capacity(READ_BUF, read));
    let mut fold = SummaryFold::new(now_ms());
    let (mut ts, mut starts) = (Vec::new(), Vec::new());
    let mut card_ids = Vec::new();
    let mut waits = false;
    for (start, m) in lines.by_ref() {
        fold.row(&m);
        waits |= waits_on_user_row(&m);
        if let Some(card) = &m.choice {
            card_ids.push(card.id.clone());
        }
        ts.push(m.ts);
        starts.push(start);
    }
    lines.finish()?;
    let end = lines.end;
    card_ids.sort_unstable();
    card_ids.dedup();
    // Both languages quote the same rows: each is read once.
    let mut again: HashMap<usize, Option<ChatMessage>> = HashMap::new();
    let mut failed = None;
    let rev = Rows::fresh_rev();
    let summary = [false, true].map(|en| {
        let preview = preview_from_end(
            ts.len(),
            |i| ts[i],
            |i| {
                for j in [i.checked_sub(1), Some(i)].into_iter().flatten() {
                    if let std::collections::hash_map::Entry::Vacant(slot) = again.entry(j) {
                        match row_again(file, &starts, end, j) {
                            Ok(row) => {
                                slot.insert(row);
                            }
                            Err(err) => {
                                failed.get_or_insert(err);
                                return None;
                            }
                        }
                    }
                }
                let prev = i.checked_sub(1).and_then(|j| again[&j].as_ref());
                preview_line(again[&i].as_ref()?, prev, en)
            },
        );
        fold.summary(rev, en, preview)
    });
    if let Some(err) = failed {
        return Err(err);
    }
    Ok(Scan { rows: ts.len(), rev, summary, card_ids, waits, stamp })
}

/// Row `i` of a file a pass laid out (`starts`, `end`), read again from
/// where its line starts to its newline, a piece at a time: what lies after
/// it (lines that are not rows, up to the next row or the end of the file)
/// is not read.
fn row_again(file: &fs::File, starts: &[u64], end: u64, i: usize) -> std::io::Result<Option<ChatMessage>> {
    const PIECE: u64 = 4 * 1024;
    let mut at = starts[i];
    let to = starts.get(i + 1).copied().unwrap_or(end);
    let mut line = Vec::new();
    while at < to {
        let from = line.len();
        line.resize(from + PIECE.min(to - at) as usize, 0);
        let n = loop {
            match crate::sys::fs::read_at(file, &mut line[from..], at) {
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                read => break read?,
            }
        };
        line.truncate(from + n);
        if let Some(nl) = line[from..].iter().position(|b| *b == b'\n') {
            line.truncate(from + nl + 1);
            break;
        }
        // The end of the file: a last row with no newline, as a pass reads it.
        if n == 0 {
            break;
        }
        at += n as u64;
    }
    Ok(row_of(&line))
}

/// The chat files a read has open (`Pin`), and how many reads each.
fn reading() -> std::sync::MutexGuard<'static, HashMap<PathBuf, usize>> {
    static READING: OnceLock<Mutex<HashMap<PathBuf, usize>>> = OnceLock::new();
    READING.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// A read's hold on the chat file it has open, read with `DISK` let go:
/// while there is one, no save writes the file in place (`pinned`). Let go
/// of when dropped, so a read that fails or panics lets go too.
struct Pin(PathBuf);

impl Pin {
    /// Taken with `DISK` held, so every save after it sees it.
    fn new(_held: &DiskGuard, path: &Path) -> Self {
        *reading().entry(path.to_path_buf()).or_default() += 1;
        Pin(path.to_path_buf())
    }
}

impl Drop for Pin {
    fn drop(&mut self) {
        let mut reading = reading();
        if let Some(reads) = reading.get_mut(&self.0) {
            *reads -= 1;
            if *reads == 0 {
                reading.remove(&self.0);
            }
        }
    }
}

/// A read has `path` open with `DISK` let go (`Pin`): a save writes a new
/// file and puts it in its place (`write_rows`), and never writes this one
/// in place, so the read sees the file as one save left it.
fn pinned(_held: &DiskGuard, path: &Path) -> bool {
    reading().contains_key(path)
}

/// A chat file opened by `settle`, to be read a line at a time once `DISK`
/// is let go: pinned, so no save writes it in place until it is dropped. A
/// read of a 12 MB chat holds a line and a 64 KB buffer, never the file.
pub(super) struct Stored {
    lines: RowStream<Box<dyn BufRead>>,
    /// How many rows it is thought to hold (`Parked`): room for them is
    /// taken at once.
    hint: usize,
    // Let go of in this order: the file, then the pin, then `DISK`.
    _pin: Option<Pin>,
    /// Kept while the read goes on when a `.redo` is still beside the file:
    /// the next read would finish its save again, in place.
    _held: Option<DiskGuard>,
}

impl Stored {
    /// `settled`, at `path`, to be read with `held` let go of: pinned, or,
    /// with a `.redo` left beside it, read with `held` kept.
    fn of(settled: Settled, held: DiskGuard, path: &Path, hint: Option<usize>) -> Self {
        let hint = hint.unwrap_or(0);
        match settled.body {
            Body::Unsaved(bytes) => {
                #[cfg(test)]
                tests::note_whole_read();
                Stored { lines: RowStream::new(Box::new(std::io::Cursor::new(bytes))), hint, _pin: None, _held: None }
            }
            Body::File { file, redo_left } => {
                #[cfg(test)]
                let file = tests::reads_as(path, file);
                let lines = RowStream::new(Box::new(BufReader::with_capacity(READ_BUF, file)) as Box<dyn BufRead>);
                if redo_left {
                    let _ = say_redo_left(path);
                    Stored { lines, hint, _pin: None, _held: Some(held) }
                } else {
                    Stored { lines, hint, _pin: Some(Pin::new(&held, path)), _held: None }
                }
            }
        }
    }

    /// The next line, with its newline when it has one.
    fn next_line(&mut self) -> Option<&[u8]> {
        self.lines.next_line().map(|(_, line)| line)
    }

    /// Whether every line was read, and if not, why.
    pub(super) fn finish(&mut self) -> std::io::Result<()> {
        self.lines.finish()
    }

    /// Every row, and the file let go of.
    pub(super) fn rows(mut self) -> std::io::Result<Vec<ChatMessage>> {
        let mut rows = Vec::with_capacity(self.hint);
        rows.extend(self.lines.by_ref().map(|(_, row)| row));
        self.lines.finish()?;
        Ok(rows)
    }
}

impl Iterator for Stored {
    type Item = ChatMessage;

    fn next(&mut self) -> Option<ChatMessage> {
        self.lines.next().map(|(_, row)| row)
    }
}

/// A look found a `.redo` still beside `path` and reads it with saves held
/// off (`Stored::of`). Said once a minute at most for each file: a search
/// looks at every chat, and would say it every time. Whether it was said.
fn say_redo_left(path: &Path) -> bool {
    const EVERY: Duration = Duration::from_secs(60);
    static SAID: OnceLock<Mutex<HashMap<PathBuf, Instant>>> = OnceLock::new();
    let now = Instant::now();
    {
        let mut said = SAID.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        if said.get(path).is_some_and(|at| now.duration_since(*at) < EVERY) {
            return false;
        }
        said.retain(|_, at| now.duration_since(*at) < EVERY);
        said.insert(path.to_path_buf(), now);
    }
    eprintln!("[crew] {}: a .redo is still beside it; read with saves held off", path.display());
    true
}

/// `f` over each line of a chat file, with its newline when it has one, as
/// the writer leaves it between saves: opened with the writer held off
/// (`settle`), then read a line at a time from the open file, which no save
/// writes in place meanwhile (`Stored`). For a pass that looks for words in
/// the lines and needs no rows.
///
/// `f` may run with `DISK` held: when a `.redo` stays beside the file (its
/// removal failed), the read holds the writer off to its end instead of
/// pinning the file. So `f` must not save or read a chat file itself, not
/// `flush`, not `for_each_stored_line`, not a look at a parked chat: `DISK`
/// is not reentrant, and that would wait forever (debug builds panic).
pub fn for_each_stored_line(path: &Path, mut f: impl FnMut(&[u8])) -> std::io::Result<()> {
    let held = disk();
    let settled = settle(&held, path)?;
    let mut stored = Stored::of(settled, held, path, None);
    while let Some(line) = stored.next_line() {
        f(line);
    }
    stored.finish()
}

/// `agent`'s chat read again from its file, after what memory has not saved
/// yet is written (`store::load`), for tests only. A boot and a group brought
/// back use `restore_agent`, which leaves a chat with nothing waiting on
/// disk, and one in memory as it is.
#[cfg(test)]
pub fn load_agent(agent: &str) {
    store::load(agent, &paths::transcript_path(agent));
}

pub use store::Restored;

/// `agent`'s chat as a daemon that starts finds it: when nothing in it waits
/// on anything, parked from one pass over its file, its rows never read in
/// (`scan`); when something does, read in. One in the map already is left as
/// it is, loaded or parked (`store::restore`).
pub fn restore_agent(agent: &str) -> Restored {
    store::restore(agent, &paths::transcript_path(agent))
}

/// The chat leaves memory with nothing written, as a crash or a daemon that
/// stops leaves it: the next `restore_agent` finds only its file.
#[cfg(test)]
pub(crate) fn forget_for_test(key: &str) {
    store::forget(key);
}

/// Every chat leaves memory with nothing written (`store::forget_all`).
#[cfg(test)]
pub(crate) fn forget_all_for_test() {
    store::forget_all();
}

/// Reads a parked chat back in, without adding a row.
#[cfg(test)]
pub(crate) fn test_load(key: &str) {
    store::with_existing(key, |_| ());
}

pub fn drop_agent(agent: &str) {
    drop_key(agent, &paths::transcript_path(agent));
    crate::archive_index::forget(agent);
}

/// The chat leaves memory and stays on disk, as when a bot is put away with its
/// group. `load_agent` brings it back.
pub fn unload_agent(agent: &str) {
    store::unload(agent);
}

pub use store::Busy;

/// Park `key`'s chat: its rows leave memory and stay on disk, and the map
/// keeps only what the channel list, the card lookups and a late turn thread
/// ask of it. The next use that needs its rows reads them back in, and a
/// window that held a page of it is told `unchanged` when nothing changed. A
/// look at its rows (`messages`, `find_last`, a search) reads the file and
/// leaves it parked. Refused, with nothing touched, while it is busy
/// (`Busy`), or when nobody was at it for less than `idle`.
///
/// Not the daemon's `park_agent`, which puts a bot away with its group: that
/// one takes the chat out of the map altogether (`unload_agent`), and the bot
/// out of the daemon. A parked chat's bot is still there, and so is its chat.
#[cfg_attr(not(test), allow(dead_code))] // The daemon parks with `park_idle`.
pub fn park(key: &str, idle: Duration) -> Result<(), Busy> {
    store::park(key, idle).map(|_| ())
}

/// `park` every chat nobody was at for `idle` that `may_park` lets go: the
/// daemon's own say, asked before any transcript lock is taken. How many
/// this call parked: one parked already, or by another caller meanwhile, is
/// not counted.
pub fn park_idle(idle: Duration, may_park: impl Fn(&str) -> bool) -> usize {
    store::park_idle(idle, may_park)
}

/// How many chats the daemon holds in memory, and how many are parked.
pub fn chat_counts() -> (usize, usize) {
    store::counts()
}

/// How many parked chats were read back in since the daemon started.
pub fn reloads() -> u64 {
    store::reloads()
}

#[cfg(test)]
pub(crate) fn reloads_of(key: &str) -> usize {
    store::reloads_of(key)
}

#[cfg(test)]
pub(crate) fn is_parked(key: &str) -> bool {
    store::is_parked(key)
}

/// Removal is final: forget the chat and its file, so an id reused by a
/// later agent of the same name does not inherit the old session.
///
/// The path is passed in rather than derived, so this agrees with
/// `load_agent` on where a key's file lives.
fn drop_key(key: &str, path: &Path) {
    store::drop_key(key, path);
}

/// Put `key`'s chat in the map if it is not there, from its file: parked
/// when nothing in it waits, as a boot leaves it, else read in. One in
/// memory, or parked, is kept as it is, and a key with no file is not given
/// an empty chat.
pub fn ensure_loaded(key: &str) {
    store::ensure_loaded(key);
}

/// `dst` takes `src`'s chat, for a clone that brings the conversation along.
/// What still waits on the original stays with it: a queued line is not the
/// copy's to send, and an open card or approval is not the copy's to answer.
pub fn copy_chat(src: &str, dst: &str) {
    let masks = crate::secrets::masks();
    let rows = store::with_rows_at(src, |rows| {
        rows.picked(|m| {
            !m.queued
                && !m.choice.as_ref().is_some_and(|c| c.state == ChoiceState::Pending)
                && !m.secret.as_ref().is_some_and(|c| c.state == crate::protocol::SecretCardState::Pending)
                && m.approval != Some(ApprovalState::Pending)
        })
    });
    if rows.is_empty() {
        return;
    }
    // Out of every chat for a moment, where `scrub` does not find them.
    let mut finder = masks.finder();
    let rows: Vec<ChatMessage> = rows.into_iter().map(|m| finder.masked(&m).unwrap_or(m)).collect();
    // A bot that has not written yet may have no chat open. One whose file
    // could not be read gets no copy (`store::with_loaded` says so).
    store::with_loaded(dst, |chat| {
        // Older than anything the copy has said: they go first.
        let mut all = rows;
        all.append(&mut chat.messages);
        *chat.messages = all;
        persist(dst, chat);
    });
}

/// How far above the tail an unread line still opens with the chat. Older
/// than this, the chat opens on the tail and the rest comes by scrolling up.
pub const UNREAD_REACH: usize = 200;
/// Rows kept above a row asked for by id, so it does not open at the top edge.
const NEED_MARGIN: usize = 20;

/// Where a page of `rows` starts: from `start` when the window already has
/// one (an earlier start it loaded older rows into), else the last `tail`;
/// moved up to hold the row `need` and the rows newer than `since_ts`.
/// A card that still waits, above this start, is named on the page
/// (`waiting_before`) and is not pulled into it.
pub fn page_start(
    rows: &[ChatMessage],
    start: Option<usize>,
    tail: usize,
    need: Option<&str>,
    since_ts: Option<u64>,
) -> usize {
    let total = rows.len();
    let tail_start = total.saturating_sub(tail.max(1));
    let mut from = match start {
        Some(s) if s <= total => s.min(tail_start),
        _ => tail_start,
    };
    if let Some(i) = need.and_then(|id| rows.iter().position(|m| m.id == id)) {
        from = from.min(i.saturating_sub(NEED_MARGIN));
    }
    if let Some(ts) = since_ts.filter(|t| *t > 0) {
        if let Some(i) = rows.iter().position(|m| m.ts > ts) {
            from = from.min(i.saturating_sub(1).max(total.saturating_sub(UNREAD_REACH)));
        }
    }
    from
}

/// Cards still waiting on the user whose row is above `from`. The page names
/// them so the window can keep the card without loading every row up to it.
fn waiting_before(rows: &[ChatMessage], from: usize) -> Vec<ChatMessage> {
    let end = from.min(rows.len());
    rows[..end].iter().filter(|m| card_waits_on_user(m)).cloned().collect()
}

/// A card the user still has to answer, however old, put off or handed on:
/// a question, a secret, an approval. A reply's trailing list that was stored
/// as a question is not one (`false_prose_picker`).
fn card_waits_on_user(m: &ChatMessage) -> bool {
    (m.choice.as_ref().is_some_and(|c| c.state == ChoiceState::Pending) && !false_prose_picker(m))
        || m.secret.as_ref().is_some_and(|c| c.state == crate::protocol::SecretCardState::Pending)
        || m.approval == Some(ApprovalState::Pending)
}

/// A reply sealed with its own row id as the card id, whose line is not a
/// question. `finish_pending` is what gives a parsed list that id. A `crew ask`
/// or a CLI question tool uses another id, so those stay questions.
fn false_prose_picker(m: &ChatMessage) -> bool {
    let Some(card) = m.choice.as_deref() else {
        return false;
    };
    if card.state != ChoiceState::Pending || card.id != m.id {
        return false;
    }
    if card.handed_to.is_some() || card.routed.is_some() || card.for_bot.is_some() || card.crew_only {
        return false;
    }
    let Some(q) = card.questions.first() else {
        return false;
    };
    card.questions.len() == 1 && q.fields.is_empty() && !crate::choice::looks_like_ask(&q.question)
}

/// A stored false picker is not left open: the chip would stay on asking, and
/// a click would answer a question nobody asked. The row is not marked changed,
/// so a later save still appends. The file line stays until a whole rewrite,
/// and the next read closes it again.
fn retire_false_pickers(rows: &mut [ChatMessage]) {
    for m in rows {
        if !false_prose_picker(m) {
            continue;
        }
        let Some(card) = m.choice.as_mut() else {
            continue;
        };
        card.state = ChoiceState::Closed;
        card.closed_by_bot = Some(crate::protocol::BotClosed {
            reason: "답글에 적힌 목록이라 질문이 아니에요.".into(),
        });
    }
}

/// A row something still waits on: a card the user has to answer
/// (`card_waits_on_user`, which a page names when it sits above the start),
/// an answer held back from the bot, or a line not sent yet. A chat with one
/// stays loaded: the lookups that find these go over chats in memory.
pub(crate) fn waits_on_user_row(m: &ChatMessage) -> bool {
    card_waits_on_user(m)
        || m.queued
        || m.choice.as_ref().is_some_and(|c| c.delivery == Some(crate::protocol::AnswerDelivery::Held))
}

/// A page of a chat (see [`page_start`]), up to `end` when given, its start,
/// and how many rows the chat has.
/// Only the page is copied out of the lock.
/// A page of a chat, and what names its rows as they are now.
#[derive(Debug, Default)]
pub struct Page {
    pub messages: Vec<ChatMessage>,
    pub start: usize,
    pub total: usize,
    pub rev: String,
    /// The rows are the ones `known` named: nothing was copied.
    pub unchanged: bool,
    /// Cards still waiting above `start`. Empty when `unchanged`.
    pub waiting: Vec<ChatMessage>,
}

/// What a `rev` is called outside the daemon. The count starts again with
/// each daemon, so the token carries this one's start: a window that holds a
/// token from the daemon before never takes a new chat for the one it had.
fn rev_token(rev: u64) -> String {
    static BOOT: OnceLock<String> = OnceLock::new();
    let boot = BOOT.get_or_init(|| {
        let micros = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros())
            .unwrap_or(0);
        format!("{micros:x}{:x}", std::process::id())
    });
    format!("{boot}-{rev}")
}

/// A window polls the end of the chat it shows several times a second while
/// its bot works. When `known` names the rows as they are, the answer says so
/// and copies none of them: the same 200 rows went to it again and again.
///
/// `Err` for a parked chat whose file could not be read: it stays parked,
/// and the window keeps the rows it shows rather than being told the chat is
/// empty. The next poll reads it again.
pub fn messages_page(
    agent: &str,
    start: Option<usize>,
    end: Option<usize>,
    tail: usize,
    need: Option<&str>,
    since_ts: Option<u64>,
    known: Option<&str>,
) -> Result<Page, String> {
    // The window keeps polling the chat it shows: that one is read in.
    let page = store::try_existing(agent, |chat| {
        let rows = &chat.messages;
        let rev = rev_token(rows.rev);
        if known == Some(rev.as_str()) {
            return Page { total: rows.len(), rev, unchanged: true, ..Page::default() };
        }
        let to = end.map_or(rows.len(), |e| e.min(rows.len()));
        let from = page_start(rows, start, tail, need, since_ts).min(to);
        Page {
            messages: rows[from..to].to_vec(),
            start: from,
            total: rows.len(),
            rev,
            unchanged: false,
            waiting: waiting_before(rows, from),
        }
    });
    match page {
        Ok(page) => Ok(page.unwrap_or_default()),
        Err(store::Unreadable) => Err(format!("could not read {agent}'s chat from its file; try again")),
    }
}

/// What `pick` takes from the newest row it takes anything from, looked for
/// under the lock from the end: only that is copied, not the chat.
pub fn find_last<T>(agent: &str, mut pick: impl FnMut(&ChatMessage) -> Option<T>) -> Option<T> {
    store::with_rows(agent, |rows| rows.iter().rev().find_map(&mut pick))
}

/// A row `hit` picks is in the chat. Looked for newest first in memory; a
/// parked chat's file is read a row at a time, and none is kept.
pub fn any_row(agent: &str, hit: impl Fn(&ChatMessage) -> bool) -> bool {
    store::with_rows_at(agent, |rows| match rows {
        RowsAt::Mem(rows) => rows.iter().rev().any(&hit),
        RowsAt::File(stored) => stored.any(|m| hit(&m)),
    })
}

/// How many rows of `agent`'s chat `hit` picks. A parked chat stays parked.
pub fn count_rows(agent: &str, hit: impl Fn(&ChatMessage) -> bool) -> usize {
    store::with_rows_at(agent, |rows| match rows {
        RowsAt::Mem(rows) => rows.iter().filter(|m| hit(m)).count(),
        RowsAt::File(stored) => stored.filter(|m| hit(m)).count(),
    })
}

/// The newest time on any row of `agent`'s chat, read from its file when it
/// is not in memory (`last_ts` answers 0 for one that is not); 0 with no row.
pub fn latest_ts(agent: &str) -> u64 {
    store::with_rows_at(agent, |rows| match rows {
        RowsAt::Mem(rows) => rows.iter().map(|m| m.ts).max(),
        RowsAt::File(stored) => stored.map(|m| m.ts).max(),
    })
    .unwrap_or(0)
}

/// A chat with a turn on or about to start: no row is taken from under it.
pub struct Answering;

/// Take the rows `gone` picks out of `key`'s chat and save it, the whole file
/// through a temporary one, so a crash leaves it as it was or as it is now.
/// How many went.
pub fn remove_rows(key: &str, gone: impl Fn(&ChatMessage) -> bool) -> Result<usize, Answering> {
    let removed = store::with_existing(key, |chat| {
        if chat.pending_idx.is_some() || chat.hold || chat.expecting || chat.peer.is_some() || !chat.echo_skip.is_empty() {
            return Err(Answering);
        }
        // A file that could not be read is not this chat: leave it be.
        let first = chat.messages.iter().position(&gone).filter(|_| !chat.disk.unread);
        let Some(first) = first else {
            return Ok(0);
        };
        let before = chat.messages.len();
        chat.messages.change_from(first, |list| list.retain(|m| !gone(m)));
        let rows = &chat.messages;
        chat.tool_ids.retain(|_, id| rows.iter().any(|m| m.id == *id));
        // Not a tail written in place: the next save writes it all.
        chat.disk = Disk::default();
        persist(key, chat);
        Ok(before - chat.messages.len())
    })
    .unwrap_or(Ok(0))?;
    if removed > 0 {
        let held = disk();
        flush_locked(&held, key);
    }
    Ok(removed)
}

/// The lines of `agent`'s chat still marked waiting to go out, oldest
/// first, each with whether the bot answered the user below it (a reply of
/// its own, not one to another bot). For a boot, which sends them again, and
/// a bot put away, whose lines are let go of: one pass, and only those rows
/// copied. A parked chat has none (it would not have parked), and its file
/// is not read.
pub fn queued_rows(agent: &str) -> Vec<(ChatMessage, bool)> {
    if store::is_parked(agent) {
        // Reads the whole file: in tests only, not in every debug build.
        #[cfg(test)]
        assert!(!any_row(agent, |m| m.queued), "{agent} was parked with a line waiting");
        return Vec::new();
    }
    store::with_rows(agent, |rows| {
        let mut answered = false;
        let mut out = Vec::new();
        for m in rows.iter().rev() {
            if m.queued {
                out.push((m.clone(), answered));
            }
            answered |= m.role == Role::Assistant && m.peer.is_none();
        }
        out.reverse();
        out
    })
}

/// The chat's last `n` rows. A parked chat's file is read a row at a time,
/// and only the last `n` are kept.
pub fn last_rows(agent: &str, n: usize) -> Vec<ChatMessage> {
    store::with_rows_at(agent, |rows| match rows {
        RowsAt::Mem(rows) => rows[rows.len().saturating_sub(n)..].to_vec(),
        RowsAt::File(stored) => {
            let mut last = std::collections::VecDeque::with_capacity(n.min(stored.hint));
            for m in stored {
                if last.len() == n {
                    if n == 0 {
                        continue;
                    }
                    last.pop_front();
                }
                last.push_back(m);
            }
            last.into()
        }
    })
}

/// The rows with these ids, or None when the chat could not be read.
pub fn rows_by_id(agent: &str, ids: &std::collections::HashSet<&str>) -> Option<std::collections::HashMap<String, ChatMessage>> {
    store::rows_by_id(agent, ids)
}

/// Picture quotes in this chat, oldest first, including rows the window has
/// not loaded. A reply still being written is left out. A parked chat is read
/// a row at a time.
pub fn picture_quotes(agent: &str) -> Vec<crate::protocol::PictureQuote> {
    scan_final_rows(agent, |row| {
        let found = crate::rows::picture_quotes_of(std::slice::from_ref(row));
        (!found.is_empty()).then_some(found)
    })
    .into_iter()
    .flatten()
    .collect()
}

/// Every row of the chat, copied out of memory, or for a parked chat taken
/// as its file is read: one copy, not the read and a copy of it.
pub fn messages(agent: &str) -> Vec<ChatMessage> {
    store::with_rows_at(agent, |rows| match rows {
        RowsAt::Mem(rows) => rows.to_vec(),
        RowsAt::File(stored) => {
            let mut out = Vec::with_capacity(stored.hint);
            out.extend(stored);
            out
        }
    })
}

/// What `pick` takes from each row of the chat, oldest first. A reply still
/// being written is left out: its text is not what it will be. A parked chat's
/// file is read a row at a time, and none is kept.
pub fn scan_final_rows<T>(agent: &str, mut pick: impl FnMut(&ChatMessage) -> Option<T>) -> Vec<T> {
    let loaded = store::with_resident(agent, |chat| {
        let writing = chat.pending_idx;
        let rows = chat.messages.iter().enumerate();
        rows.filter(|(at, _)| Some(*at) != writing).filter_map(|(_, m)| pick(m)).collect::<Vec<T>>()
    });
    if let Some(found) = loaded {
        return found;
    }
    store::with_rows_at(agent, |rows| {
        let mut out = Vec::new();
        match rows {
            RowsAt::Mem(rows) => out.extend(rows.iter().filter_map(&mut pick)),
            RowsAt::File(stored) => out.extend(stored.filter_map(|m| pick(&m))),
        }
        out
    })
}

/// The earliest time among the rows with these ids, looked for where the
/// rows are: nothing but the times is copied.
pub fn earliest_ts(agent: &str, ids: &[String]) -> Option<u64> {
    store::with_rows_at(agent, |rows| {
        let mut earliest = None::<u64>;
        rows.for_each(|m| {
            if ids.iter().any(|id| id == &m.id) {
                earliest = Some(earliest.map_or(m.ts, |at| at.min(m.ts)));
            }
        });
        earliest
    })
}

impl RowsAt<'_> {
    /// `f` over each row, oldest first.
    fn for_each(self, mut f: impl FnMut(&ChatMessage)) {
        match self {
            RowsAt::Mem(rows) => rows.iter().for_each(f),
            RowsAt::File(stored) => stored.for_each(|m| f(&m)),
        }
    }

    /// The rows `keep` picks, oldest first, as their own: copied out of
    /// memory, or taken as the file is read.
    fn picked(self, mut keep: impl FnMut(&ChatMessage) -> bool) -> Vec<ChatMessage> {
        match self {
            RowsAt::Mem(rows) => rows.iter().filter(|m| keep(m)).cloned().collect(),
            RowsAt::File(stored) => {
                let mut out = Vec::with_capacity(stored.hint);
                out.extend(stored.filter(|m| keep(m)));
                out
            }
        }
    }
}

/// When this chat last got something for the user. An exchange another bot
/// asked for is not, unless it left a card the user has to answer. Newest by
/// time, not by place: a reply being written stays above rows that land
/// meanwhile, and can finish after them.
///
/// Scans under the lock. Cloning the transcript here only to read `ts` copied
/// every message each time the channel list refreshed.
pub fn last_ts(key: &str) -> u64 {
    with_summary(key, None, |s| s.last_ts).unwrap_or(0)
}

/// When anything last came into `key`'s chat, a teammate's line and the
/// bot's own work too (which `last_ts` leaves out), by its newest rows.
/// `None` for a chat parked (nothing came since it was) or not in memory:
/// no file is read.
pub fn newest_row_ts(key: &str) -> Option<u64> {
    store::with_slot(key, |slot| match slot {
        SlotRef::Loaded(chat) => Some(
            chat.messages
                .iter()
                .rev()
                .take(8)
                .map(|m| m.ts)
                .max()
                .unwrap_or(0),
        ),
        SlotRef::Parked(_) => None,
    })
    .flatten()
}

/// What the channel list shows of one chat: its quote, when it last got news,
/// and the card waiting on the user. Taken in one pass, and kept until the
/// rows change, so the roster, which the window and phones ask for often,
/// holds the chats lock only to copy it. Working it out for every chat on
/// every refresh held the lock for seconds, and every bot's output waited.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub preview: Option<String>,
    pub last_ts: u64,
    pub asking: bool,
    pub ask_title: Option<String>,
    /// The rows this was taken from (`Rows::rev`), in which language, and
    /// until when: a card put off until then comes back to wait on the user.
    rev: u64,
    en: bool,
    until: u64,
}

/// `key`'s summary, worked out again when its rows changed, the language is
/// another (`en`, None for either), or a card put off has come back. A
/// parked chat answers from the two it kept, and stays parked.
fn with_summary<R>(key: &str, en: Option<bool>, f: impl FnOnce(&Summary) -> R) -> Option<R> {
    store::with_slot(key, |slot| match slot {
        SlotRef::Loaded(chat) => {
            let now = now_ms();
            let fresh = chat.summary.as_ref().is_some_and(|s| {
                s.rev == chat.messages.rev && en.is_none_or(|en| en == s.en) && now < s.until
            });
            if !fresh {
                let en = en.unwrap_or_else(|| crate::paths::locale() == "en");
                chat.summary = Some(summarize(&chat.messages, chat.messages.rev, en, now));
            }
            chat.summary.as_ref().map(f)
        }
        // What is asked with no language (the time, the card) is the same in
        // both, so the locale is not read for it.
        SlotRef::Parked(parked) => Some(f(&parked.summary[usize::from(en.unwrap_or(false))])),
    })
    .flatten()
}

/// The channel list's view of `agent`'s chat (`Summary`).
pub fn summary(agent: &str, en: bool) -> Summary {
    with_summary(agent, Some(en), Summary::clone).unwrap_or_default()
}

fn summarize(rows: &[ChatMessage], rev: u64, en: bool, now: u64) -> Summary {
    let mut fold = SummaryFold::new(now);
    rows.iter().for_each(|m| fold.row(m));
    let preview = preview_from_end(
        rows.len(),
        |i| rows[i].ts,
        |i| preview_line(&rows[i], i.checked_sub(1).map(|j| &rows[j]), en),
    );
    fold.summary(rev, en, preview)
}

/// What a summary takes from a chat's rows in order, one row at a time: when
/// it last got news, and the card waiting on the user. `summarize` folds the
/// rows in memory, and a boot's pass over a chat file folds its lines
/// (`scan`), so the two cannot come to different summaries.
struct SummaryFold {
    now: u64,
    last_ts: u64,
    /// The newest card waiting on the user, by what it is called.
    card: Option<Option<String>>,
    /// When the first card put off comes back.
    until: u64,
}

impl SummaryFold {
    fn new(now: u64) -> Self {
        Self { now, last_ts: 0, card: None, until: u64::MAX }
    }

    fn row(&mut self, m: &ChatMessage) {
        if is_news(m) {
            self.last_ts = self.last_ts.max(m.ts);
        }
        // A list stored as a question is not waiting, including in a parked
        // chat that has not been read in and closed yet.
        if false_prose_picker(m) {
            return;
        }
        let Some(c) = m.choice.as_ref() else { return };
        if c.state == ChoiceState::Pending && c.handed_to.is_none() {
            match c.snoozed_until {
                Some(t) if t > self.now => self.until = self.until.min(t),
                _ => self.card = Some(card_label(c)),
            }
        }
    }

    /// The summary of the rows folded, quoting `preview` (`preview_from_end`).
    fn summary(&self, rev: u64, en: bool, preview: Option<String>) -> Summary {
        Summary {
            preview,
            last_ts: self.last_ts,
            asking: self.card.is_some(),
            ask_title: self.card.clone().flatten().map(|label| {
                if label.chars().count() > 120 {
                    label.chars().take(119).collect::<String>() + "…"
                } else {
                    label
                }
            }),
            rev,
            en,
            until: self.until,
        }
    }
}

/// What the channel list quotes of `n` rows: the newest row by time the
/// thread quotes, the later one on a tie. `ts_at(i)` is row `i`'s time, and
/// `quote_at(i)` what the list can quote of it (`preview_line`). From the
/// end, a row no newer than the one found cannot win, so only the few rows
/// written out of order are looked at closely: a pass over a file reads
/// those rows again, and no others.
fn preview_from_end(
    n: usize,
    ts_at: impl Fn(usize) -> u64,
    mut quote_at: impl FnMut(usize) -> Option<String>,
) -> Option<String> {
    let mut best: Option<u64> = None;
    let mut preview = None;
    for i in (0..n).rev() {
        let ts = ts_at(i);
        if best.is_some_and(|best| ts <= best) {
            continue;
        }
        if let Some(line) = quote_at(i) {
            best = Some(ts);
            preview = Some(line);
        }
    }
    preview
}

/// The bot's last message in its own chat, as words: a balloon the thread
/// draws for the user (`in_the_chat`), not a question card, whose fields may
/// hold what the user typed.
pub fn last_reply_text(agent: &str) -> Option<String> {
    store::with_rows(agent, |rows| {
        rows.iter()
            .enumerate()
            .rev()
            .find(|(i, m)| {
                m.role == crate::protocol::Role::Assistant
                    && m.choice.is_none()
                    && in_the_chat(m, i.checked_sub(1).map(|j| &rows[j]))
                    && !m.text.trim().is_empty()
            })
            .map(|(_, m)| m.text.clone())
    })
}

/// Whether the thread draws this row in the conversation with the user, as a
/// balloon of the bot's or of the user's own: what the channel list and a
/// phone's notification may quote. Not here:
///
/// - a tool call, an approval, a file shown, or a compact note;
/// - a note between bots (a `crew tell` it sent, one it received, a handoff
///   or a progress report) and a talk with its subagent, which the thread
///   folds into one "○○와 대화했어요" line;
/// - a turn another bot asked for, which reads beside the chat;
/// - Crew's own lines and any other system row;
/// - a line still waiting to go out, and a card's answer, which the card shows;
/// - an echo or leaked envelope the thread hides.
///
/// `is_news` is the unread dot's rule and is wider on purpose: a note the user
/// has not seen is news. Quoting one under a bot's name says the bot said it.
fn in_the_chat(msg: &ChatMessage, prev: Option<&ChatMessage>) -> bool {
    if msg.queued
        || msg.answer
        || msg.peer.is_some()
        || msg.kind.is_some()
        || msg.approval.is_some()
        || !matches!(msg.role, Role::User | Role::Assistant)
    {
        return false;
    }
    matches!(
        crate::rows::classify_row(msg, prev, &[]),
        crate::rows::RowClass::User | crate::rows::RowClass::Assistant
    )
}

/// Said in this chat, not in a side chat. A turn another bot asked for answers
/// that bot, and the thread folds it beside the chat; a card on it still waits
/// on the user.
fn is_for_user(msg: &ChatMessage) -> bool {
    msg.peer.is_none() || msg.choice.is_some() || msg.approval.is_some()
}

/// Something the user would come back to read. A tool call is work, not a
/// message, and the thread hides it by default; a subagent's note is folded
/// away too. Either one lit the unread dot on a chat with nothing new in it.
/// A card on a tool call still waits on the user.
fn is_news(msg: &ChatMessage) -> bool {
    if !is_for_user(msg)
        || is_subagent_note(msg)
        || matches!(msg.kind, Some(MessageKind::Compact | MessageKind::File))
    {
        return false;
    }
    msg.kind != Some(MessageKind::Tool) || msg.choice.is_some() || msg.approval.is_some()
}

/// The bot that asked for the turn starting here, or None for the user's own
/// and once a turn ends. Returns what it replaces, for a delivery that did not
/// go out.
pub fn set_peer(agent: &str, peer: Option<String>) -> Option<String> {
    // A parked chat has no peer (it would not have parked): nothing to clear,
    // and nothing to read it back in for.
    if peer.is_none() && store::is_parked(agent) {
        return None;
    }
    store::with_loaded(agent, |chat| std::mem::replace(&mut chat.peer, peer)).flatten()
}

pub fn preview(agent: &str) -> Option<String> {
    // The newest thing the thread shows in the conversation with the user: a
    // balloon of the bot's or the user's, or a question card waiting there.
    // A row that still has nothing to quote is skipped, so the balloon before
    // it stays up.
    let en = crate::paths::locale() == "en";
    with_summary(agent, Some(en), |s| s.preview.clone()).flatten()
}

/// What the channel list can quote from one row (`in_the_chat`). A card is
/// quoted by its title: "질문: …". Tool arguments and a bare JSON dump are not a
/// sentence. A reply is several balloons; the list quotes the last one.
fn preview_line(msg: &ChatMessage, prev: Option<&ChatMessage>, en: bool) -> Option<String> {
    if let Some(card) = &msg.choice {
        // A card on a tool call still waits on the user; one with nothing to
        // ask has nothing to quote.
        if msg.queued || msg.answer {
            return None;
        }
        let title = card_label(card)?;
        let label = if en { "Question" } else { "질문" };
        return Some(clip_preview(&format!("{label}: {title}")));
    }
    if !in_the_chat(msg, prev) {
        return None;
    }
    let (mut shown, forwards) = crate::rows::display_parts(msg);
    if let (true, Some(first)) = (shown.is_empty(), forwards.first()) {
        let label = if en { "Forwarded message" } else { "전달한 메시지" };
        shown = format!("{label}: {}", first.text);
    }
    // The user's own row is one balloon, so it still starts at the beginning.
    let t = if msg.role == Role::User {
        one_line(&shown)
    } else {
        quote_last_balloon(&shown)
    };
    if t.is_empty() || (msg.role != Role::User && is_raw_payload(&t)) {
        return None;
    }
    Some(clip_preview(&t))
}

fn clip_preview(t: &str) -> String {
    let clipped: String = t.chars().take(48).collect();
    if t.chars().count() > 48 {
        format!("{clipped}…")
    } else {
        clipped
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The last balloon worth quoting. A JSON value may contain a blank line, so
/// it is not one balloon; that value is still not a sentence.
fn quote_last_balloon(text: &str) -> String {
    if is_raw_payload(&one_line(text)) {
        return String::new();
    }
    let parts = balloons(text);
    let mut end = parts.len();
    while end > 0 {
        if let Some(start) = json_suffix(&parts[..end]) {
            end = start;
            continue;
        }
        let line = one_line(&parts[end - 1]);
        if line.is_empty() {
            end -= 1;
            continue;
        }
        return line;
    }
    String::new()
}

/// Where a trailing JSON object or array starts. Blank lines split one value
/// into several balloons, and the tail of that value is not itself JSON.
fn json_suffix(parts: &[String]) -> Option<usize> {
    let mut found = None;
    for start in (0..parts.len()).rev() {
        if is_raw_payload(&one_line(&parts[start..].join("\n\n"))) {
            found = Some(start);
        }
    }
    found
}

/// Balloons of one reply, matching `splitBubbles` in `ui/src/bubbles.ts`.
/// A blank line starts a balloon. A fence stays with the line above it.
/// A one-line heading stays with the paragraph under it. A balloon that is
/// only a rule or link definitions is dropped.
fn balloons(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut lines: Vec<&str> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut gap = false;
    for line in text.split('\n') {
        if let Some(open) = fence {
            if fence_closes(line, open) {
                fence = None;
            }
        } else if line.trim().is_empty() {
            gap = true;
        } else {
            let open = fence_opens(line);
            // A heading is the name of the paragraph under it, so the blank
            // line between them does not start a balloon.
            if gap && open.is_none() && !is_label_block(&lines) {
                push_balloon(&mut parts, &lines);
                lines.clear();
            }
            gap = false;
            if let Some(open) = open {
                fence = Some(open);
            }
        }
        lines.push(line);
    }
    push_balloon(&mut parts, &lines);
    if parts.is_empty() {
        let whole = text.trim();
        if !whole.is_empty() {
            parts.push(whole.to_string());
        }
    }
    parts
}

/// `Format:`, `**Summary**`, and `## Issues` name the next paragraph.
/// `Severity: bug` does not.
fn is_label_block(lines: &[&str]) -> bool {
    let mut any = false;
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !is_label_line(line) {
            return false;
        }
        any = true;
    }
    any
}

fn is_label_line(line: &str) -> bool {
    is_atx_heading(line) || is_wrapped_bold(line) || is_colon_label(line)
}

fn is_atx_heading(line: &str) -> bool {
    let rest = line.trim_start_matches('#');
    let n = line.len() - rest.len();
    (1..=6).contains(&n)
        && rest.starts_with(|c: char| c.is_whitespace())
        && !rest.trim().is_empty()
}

fn is_wrapped_bold(line: &str) -> bool {
    let inner = line
        .strip_prefix("**")
        .and_then(|s| s.strip_suffix("**"))
        .or_else(|| line.strip_prefix("__").and_then(|s| s.strip_suffix("__")));
    match inner {
        Some(inner) => !inner.is_empty() && !inner.contains('*') && !inner.contains('_'),
        None => false,
    }
}

fn is_colon_label(line: &str) -> bool {
    let Some(body) = line.strip_suffix(':') else {
        return false;
    };
    !body.is_empty() && !body.contains(':')
}

fn push_balloon(parts: &mut Vec<String>, lines: &[&str]) {
    let piece = lines.join("\n");
    let piece = piece.trim();
    if piece.is_empty() || is_rule(piece) || piece.split('\n').all(is_link_def) {
        return;
    }
    parts.push(piece.to_string());
}

fn fence_opens(line: &str) -> Option<(char, usize)> {
    let rest = line.trim_start_matches([' ', '\t']);
    let (mark, n) = mark_run(rest)?;
    // A ``` line with another backtick on it is inline code, not a fence.
    if mark == '`' && rest[n..].contains('`') {
        return None;
    }
    Some((mark, n))
}

fn fence_closes(line: &str, open: (char, usize)) -> bool {
    let rest = line.trim_start_matches([' ', '\t']);
    let Some((mark, n)) = mark_run(rest) else {
        return false;
    };
    mark == open.0 && n >= open.1 && rest[n..].chars().all(char::is_whitespace)
}

fn mark_run(rest: &str) -> Option<(char, usize)> {
    let mark = rest.chars().next()?;
    if mark != '`' && mark != '~' {
        return None;
    }
    let n = rest.chars().take_while(|c| *c == mark).count();
    (n >= 3).then_some((mark, n))
}

fn is_rule(piece: &str) -> bool {
    if piece.contains('\n') {
        return false;
    }
    let b = piece.as_bytes();
    let mut i = 0;
    while i < b.len() && i < 3 && b[i] == b' ' {
        i += 1;
    }
    if i >= b.len() {
        return false;
    }
    let mark = b[i];
    if !matches!(mark, b'-' | b'*' | b'_') {
        return false;
    }
    let mut marks = 0;
    while i < b.len() {
        if b[i] == mark {
            marks += 1;
        } else if b[i] != b' ' && b[i] != b'\t' {
            return false;
        }
        i += 1;
    }
    marks >= 3
}

fn is_link_def(line: &str) -> bool {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() && i < 3 && b[i] == b' ' {
        i += 1;
    }
    if i >= b.len() || b[i] != b'[' || b.get(i + 1) == Some(&b'^') {
        return false;
    }
    let Some(rel) = line[i + 1..].find(']') else {
        return false;
    };
    if rel == 0 {
        return false;
    }
    let Some(after) = line[i + 1 + rel + 1..].strip_prefix(':') else {
        return false;
    };
    after
        .trim_start_matches([' ', '\t'])
        .chars()
        .next()
        .is_some_and(|c| !c.is_whitespace())
}

fn is_raw_payload(text: &str) -> bool {
    let t = text.trim();
    if !(t.starts_with('{') || t.starts_with('[')) {
        return false;
    }
    matches!(
        serde_json::from_str::<serde_json::Value>(t),
        Ok(serde_json::Value::Object(_)) | Ok(serde_json::Value::Array(_))
    )
}

/// Characters of chat a CLI that joins mid-conversation reads before its first turn.
const RECAP_BUDGET: usize = 12_000;

/// The chat so far as `who: text` lines, oldest first, for a bot that moved
/// to another CLI. Tool rows and subagent notes are left out, and the newest
/// messages win when it runs long. None when there is nothing to read.
pub fn recap(agent: &str) -> Option<String> {
    recap_rows(agent, |_| true, false)
}

/// The chat before the rows in `skip`, which this turn is already sending.
/// Empty falls back to dropping only the last row, which is that message when
/// it has no id here. A prompt-mode CLI has no session, so the turn sends this
/// and then the new message.
pub fn prior_recap_excluding(agent: &str, skip: &[String]) -> Option<String> {
    recap_rows(agent, |m| !skip.iter().any(|id| id == &m.id), skip.is_empty())
}

/// The chat from `since_ms` on, without the rows in `skip`: what another AI
/// answered while the bot's own CLI was out of its limit.
pub fn recap_since(agent: &str, since_ms: i64, skip: &[String]) -> Option<String> {
    recap_rows(agent, |m| (m.ts as i64) >= since_ms && !skip.iter().any(|id| id == &m.id), false)
}

/// The recap (`recap_of`) of the rows `keep` picks; with `prior`, without
/// the newest row said when it is not the bot's (`recap_newest_first`).
///
/// Made where the rows are, and nothing else is copied: a chat in memory is
/// read newest first under the lock, only as far back as the recap reaches;
/// a parked chat's file a row at a time, keeping only the newest rows a
/// recap can reach (`RecapTail`). It used to copy the whole chat, once or
/// twice, on every prompt-mode turn.
///
/// The values to mask are copied first (`secrets::masks`), and gone by to the
/// end, whatever comes and goes meanwhile.
fn recap_rows(agent: &str, keep: impl Fn(&ChatMessage) -> bool, prior: bool) -> Option<String> {
    let masks = crate::secrets::masks();
    store::with_rows_at(agent, |rows| match rows {
        RowsAt::Mem(rows) => recap_newest_first(rows.iter().rev().filter(|m| keep(m)), prior, &masks),
        RowsAt::File(stored) => {
            let mut tail = RecapTail::default();
            stored.filter(|m| keep(m)).for_each(|m| tail.push(m, &masks));
            recap_newest_first(tail.rows.iter().rev().map(|(m, _)| m), prior, &masks)
        }
    })
}

/// `recap_of` over rows given newest first. With `prior`, the newest row
/// said (not queued, not work) is left out when it is not the bot's: the
/// message this turn sends. The rows after it are queued or work, which a
/// recap leaves out anyway.
fn recap_newest_first<'a>(rows: impl Iterator<Item = &'a ChatMessage>, prior: bool, masks: &crate::secrets::Masks) -> Option<String> {
    let mut newest = prior;
    recap_of(rows.filter(move |m| {
        if newest && !m.queued && !is_work(m) {
            newest = false;
            return m.role == Role::Assistant;
        }
        true
    }), masks)
}

/// A row as a recap quotes it: who said it, and what, with a live secret
/// masked the same way a saved transcript line is: the next CLI reads this
/// file. None for a row a recap leaves out: queued, work, or nothing shown.
fn recap_said<'m>(msg: &'m ChatMessage, masks: &crate::secrets::Masks) -> Option<(&'m str, String)> {
    if msg.queued || is_work(msg) {
        return None;
    }
    let (words, forwards) = if msg.skills.is_empty() {
        crate::rows::display_parts(msg)
    } else {
        // A new session reads the skill's words, as the one before did.
        crate::rows::display_parts(&ChatMessage { text: msg.heard().into_owned(), ..msg.clone() })
    };
    // What was forwarded stays marked as such, not as the user's own words.
    let shown = forwards
        .iter()
        .map(|f| format!("(forwarded by the user for reference, said by {}) {}", f.from, f.text.trim()))
        .chain((!words.is_empty()).then_some(words))
        .collect::<Vec<_>>()
        .join("\n\n");
    let masked = match masks.redact(&shown) {
        std::borrow::Cow::Owned(text) => Some(text),
        std::borrow::Cow::Borrowed(_) => None,
    };
    let text = masked.unwrap_or(shown);
    if text.is_empty() {
        return None;
    }
    let who = if msg.role == Role::Assistant {
        "assistant"
    } else {
        &msg.from
    };
    Some((who, text))
}

/// How much of the budget `who: text` takes: its characters.
fn recap_len(who: &str, text: &str) -> usize {
    who.chars().count() + ": ".len() + text.chars().count()
}

/// The recap of rows given newest first: the newest that fit the budget, oldest first.
fn recap_of<'a>(newest_first: impl Iterator<Item = &'a ChatMessage>, masks: &crate::secrets::Masks) -> Option<String> {
    let mut lines = Vec::new();
    let mut used = 0;
    let mut cut = false;
    for msg in newest_first {
        let Some((who, text)) = recap_said(msg, masks) else {
            continue;
        };
        let len = recap_len(who, &text);
        if used + len > RECAP_BUDGET {
            // The newest message alone is too long: its end is what comes next.
            if lines.is_empty() {
                let tail: String = text.chars().skip(len - RECAP_BUDGET).collect();
                lines.push(format!("{who}: (start left out) {tail}"));
            }
            cut = true;
            break;
        }
        used += len;
        lines.push(format!("{who}: {text}"));
    }
    if lines.is_empty() {
        return None;
    }
    if cut {
        lines.push("(earlier messages left out)".into());
    }
    lines.reverse();
    Some(lines.join("\n\n"))
}

/// The newest rows a recap can reach, kept from a pass over a chat oldest
/// first, each with how much of the budget it takes (`recap_len`): the rows
/// a recap may quote, the one past them that tells it earlier ones were left
/// out, and the newest row said, which `prior` may leave out.
///
/// Rows a recap never quotes (queued, work) are not kept, and one with
/// nothing shown only while it is the newest. The oldest goes once the rows
/// after it, the newest aside, are over the budget: a recap with or without
/// the newest stops before it. So it holds what the budget quotes and two
/// rows more, never the chat.
#[derive(Default)]
struct RecapTail {
    rows: std::collections::VecDeque<(ChatMessage, usize)>,
    /// The lengths of the rows kept, together.
    used: usize,
}

impl RecapTail {
    fn push(&mut self, m: ChatMessage, masks: &crate::secrets::Masks) {
        if m.queued || is_work(&m) {
            return;
        }
        // Not quoted, and no longer the newest row said.
        if self.rows.back().is_some_and(|(_, len)| *len == 0) {
            self.rows.pop_back();
        }
        let len = recap_said(&m, masks).map_or(0, |(who, text)| recap_len(who, &text));
        self.used += len;
        self.rows.push_back((m, len));
        while self.rows.len() > 2 {
            let oldest = self.rows[0].1;
            let newest = self.rows[self.rows.len() - 1].1;
            if self.used - oldest - newest <= RECAP_BUDGET {
                break;
            }
            self.used -= oldest;
            self.rows.pop_front();
        }
    }
}

pub fn push_user(agent: &str, from: &str, text: &str) -> ChatMessage {
    push_role(agent, Role::User, from, text, true, None, None)
}

/// A line the user typed, under the id the window already drew it with. An id
/// that is not the window's kind, or one this chat already has, gets a fresh
/// one.
pub fn push_user_as(agent: &str, from: &str, text: &str, id: Option<&str>) -> ChatMessage {
    let Some(id) = id.filter(|id| client_row_id(id)) else {
        return push_user(agent, from, text);
    };
    let mut msg = new_row(Role::User, from, text, None, None);
    msg.id = id.to_string();
    commit_row_as(agent, msg, true, true)
}

/// `push_user_as` for a line with skills picked into it: the row shows each
/// `/name` and keeps the text sent for it.
pub fn push_user_picked(agent: &str, text: &str, id: Option<&str>, skills: Vec<SkillUse>) -> ChatMessage {
    let mut msg = new_row(Role::User, "user", text, None, None);
    let given = id.filter(|id| client_row_id(id));
    if let Some(id) = given {
        msg.id = id.to_string();
    }
    msg.skills = skills.into();
    commit_row_as(agent, msg, true, given.is_some())
}

/// The window's ids start `u-`, which `new_id` never does, so one of these
/// can only meet another one.
fn client_row_id(id: &str) -> bool {
    id.len() <= 64
        && id.strip_prefix("u-").is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

/// `peer` is the bot that asked for the turn this row starts, if one did.
pub fn push_system(agent: &str, from: &str, text: &str, peer: Option<String>) -> ChatMessage {
    push_role(
        agent,
        Role::System,
        from,
        text,
        true,
        infer_system_kind(from),
        peer,
    )
}

/// System row that must not open a turn, e.g. a "sent to other session" receipt.
/// `peer` is the bot that asked for the turn it was sent from, if one did.
pub fn push_notice(agent: &str, from: &str, text: &str, peer: Option<String>) -> ChatMessage {
    push_role(
        agent,
        Role::System,
        from,
        text,
        false,
        Some(MessageKind::Sent),
        peer,
    )
}

/// What a bot on another PC said, in its chat here. `peer` is the local bot
/// that asked, if one did. The words came over the network, so no turn runs.
pub fn push_remote_reply(key: &str, from: &str, text: &str, peer: Option<String>) -> ChatMessage {
    push_role(key, Role::Assistant, from, text, false, None, peer)
}

/// A local bot's tell to a bot on another PC, in that bot's chat here. It
/// reads as received from `from`, as it would in a local bot's chat, but it
/// opens no turn: the bot answers on its own PC. Stored as sent, it read as
/// that bot's own words to `from`, and the side chat lost its replies.
pub fn push_remote_tell(key: &str, from: &str, text: &str, peer: Option<String>) -> ChatMessage {
    push_role(
        key,
        Role::System,
        from,
        text,
        false,
        Some(MessageKind::Received),
        peer,
    )
}

/// Crew's own line in a chat, such as why a remote bot's job ended. It opens
/// no turn and asks nobody.
pub fn push_crew_note(key: &str, text: &str) -> ChatMessage {
    push_role(
        key,
        Role::System,
        "crew",
        text,
        false,
        Some(MessageKind::Received),
        None,
    )
}

pub fn push_handoff(agent: &str, from: &str, text: &str) -> ChatMessage {
    push_role(
        agent,
        Role::System,
        from,
        text,
        false,
        Some(MessageKind::Handoff),
        None,
    )
}

/// A teammate's reply while its background work still runs. Like a handoff
/// row, marked as progress, not the result.
pub fn push_progress(agent: &str, from: &str, text: &str) -> ChatMessage {
    push_role(
        agent,
        Role::System,
        from,
        text,
        false,
        Some(MessageKind::Progress),
        None,
    )
}

/// Take back a row `agent` never heard: a handoff a tell went out in place of,
/// or a tell that did not go out in place of its reply.
pub fn remove_row(agent: &str, id: &str) {
    store::with_existing(agent, |chat| {
        let Some(idx) = chat.messages.iter().rposition(|m| m.id == id) else {
            return;
        };
        chat.messages.remove(idx);
        // A reply `agent` is still writing sits after it.
        if let Some(p) = chat.pending_idx.filter(|&p| p > idx) {
            chat.pending_idx = Some(p - 1);
        }
        persist(agent, chat);
    });
}

/// Whether row `id` is a line the user wrote: typed, or a question card's
/// answer.
pub fn is_user_line(agent: &str, id: &str) -> bool {
    find_last(agent, |m| (m.id == id).then(|| m.role == Role::User && m.from == "user"))
        .unwrap_or(false)
}

#[cfg(test)]
pub fn text_of(agent: &str, id: &str) -> Option<String> {
    find_last(agent, |m| (m.id == id).then(|| m.text.clone()))
}

/// `id`'s new text, persisted and pushed to the window.
pub fn set_text(agent: &str, id: &str, text: &str) {
    rewrite(agent, id, |m| m.text = text.to_string());
}

/// `set_text` for a line the user rewrote, with the skills it now holds.
pub fn set_line(agent: &str, id: &str, text: &str, skills: Vec<SkillUse>) {
    rewrite(agent, id, |m| {
        m.text = text.to_string();
        m.skills = skills.into();
        crate::forwards::note(agent, m);
    });
}

fn rewrite(agent: &str, id: &str, change: impl FnOnce(&mut ChatMessage)) {
    let msg = store::with_existing(agent, |chat| {
        let m = chat.messages.rfind_mut(|m| m.id == id)?;
        change(m);
        let msg = m.clone();
        persist(agent, chat);
        Some(msg)
    });
    if let Some(msg) = msg.flatten() {
        emit(agent, msg);
    }
}

/// One row per tool call. `call_id` is the CLI's id for the call: later events
/// for the same id fill the same card in instead of stacking another row.
pub fn push_tool(agent: &str, call_id: Option<&str>, name: &str, detail: &str) -> ChatMessage {
    crate::locate::note_tool(agent, detail);
    let pinned_ask = is_pinned_ask(agent, call_id);
    if crate::choice::is_ask_tool(name) || pinned_ask {
        if let Some(card) = crate::choice::from_tool_detail(detail) {
            return attach_choice(agent, call_id, card);
        }
        pin_ask_tool(agent, call_id);
        if detail.is_empty() {
            return ChatMessage {
                id: String::new(),
                role: Role::System,
                from: name.to_string(),
                text: String::new(),
                ts: now_ms(),
                queued: false,
                peer: None,
                kind: Some(MessageKind::Tool),
                approval: None,
                choice: None,
                secret: None,
                secret_event: None,
                mention: false,
                answer: false,
                sub: None,
                skills: Default::default(),
            };
        }
        // Unrecognised payload: still show a tool row so the turn isn't silent.
    } else if name.is_empty() {
        if let Some(card) = crate::choice::from_tool_detail(detail) {
            return attach_choice(agent, call_id, card);
        }
    }
    push_in_turn(agent, call_id, name, detail, MessageKind::Tool)
}

/// A note between a bot and its subagent: the prompt (`to:sub:…`) or the
/// report (`sub:…`). A later report under the same `key` replaces the first.
pub fn push_subagent(agent: &str, key: &str, from: &str, text: &str) -> ChatMessage {
    let kind = if from.starts_with("to:") {
        MessageKind::Sent
    } else {
        MessageKind::Received
    };
    push_in_turn(agent, Some(key), from, text, kind)
}

/// A subagent starting, or ending the way `state` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubChange {
    Start { id: String, kind: String, what: String },
    End { id: String, state: crate::protocol::SubState, report: Option<String> },
}

/// What of a report the record keeps: it is shown in a list, and the whole
/// report is in the note row.
const SUB_REPORT_KEPT: usize = 4000;
/// What of it the header's list gets, which is polled.
const SUB_REPORT_LISTED: usize = 1200;

fn live_subs() -> &'static Mutex<HashMap<String, Vec<crate::protocol::SubAgent>>> {
    static SUBS: OnceLock<Mutex<HashMap<String, Vec<crate::protocol::SubAgent>>>> = OnceLock::new();
    SUBS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max).collect();
    format!("{}…", cut.trim_end())
}

/// The subagents of `agent`'s CLI that run now and the ones that ended since
/// its last turn began, for its header.
pub fn subagents_of(agent: &str) -> Vec<crate::protocol::SubAgent> {
    live_subs()
        .lock()
        .ok()
        .and_then(|map| map.get(agent).cloned())
        .unwrap_or_default()
        .into_iter()
        .map(|mut sub| {
            sub.report = sub.report.map(|r| clip_chars(&r, SUB_REPORT_LISTED));
            sub
        })
        .collect()
}

/// Record how a subagent stands: on the row that handed it its work, so the
/// thread keeps it, and in the header's list. A call the row of which is not
/// there (the chat was cleared) is kept in the list alone.
pub fn track_subagent(agent: &str, change: &SubChange) {
    use crate::protocol::{SubAgent, SubState};
    let now = now_ms();
    let (id, sub) = match change {
        SubChange::Start { id, kind, what } => (
            id.as_str(),
            SubAgent {
                id: id.clone(),
                kind: kind.clone(),
                what: what.trim().to_string(),
                state: SubState::Running,
                since: now,
                until: None,
                report: None,
            },
        ),
        SubChange::End { id, state, report } => {
            let known = live_subs()
                .lock()
                .ok()
                .and_then(|map| map.get(agent).and_then(|l| l.iter().find(|s| s.id == *id).cloned()));
            let mut sub = known.unwrap_or_else(|| {
                // Its row in the chat is the record when the list lost it,
                // after a restart.
                find_last(agent, |m| m.sub.as_ref().filter(|s| s.id == *id).map(|s| (**s).clone()))
                    .unwrap_or(SubAgent {
                        id: id.clone(),
                        kind: String::new(),
                        what: String::new(),
                        state: SubState::Running,
                        since: now,
                        until: None,
                        report: None,
                    })
            });
            sub.state = *state;
            sub.until = Some(now);
            sub.report = report
                .as_ref()
                .map(|r| r.trim())
                .filter(|r| !r.is_empty())
                .map(|r| clip_chars(r, SUB_REPORT_KEPT));
            (id.as_str(), sub)
        }
    };
    if let Ok(mut map) = live_subs().lock() {
        let list = map.entry(agent.to_string()).or_default();
        match list.iter_mut().find(|s| s.id == id) {
            Some(slot) => *slot = sub.clone(),
            None => list.push(sub.clone()),
        }
    }
    let mut changed = None;
    store::with_loaded(agent, |chat| {
        let started_here = chat.tool_ids.get(id).cloned();
        // Only that row is saved again: `iter_mut` would count every row as
        // changed and write the whole file on each subagent event.
        if let Some(row) = chat.messages.rfind_mut(|m| {
            m.sub.as_ref().is_some_and(|s| s.id == id)
                || (m.kind == Some(MessageKind::Sent) && started_here.as_deref() == Some(m.id.as_str()))
        }) {
            row.sub = Some(Box::new(sub.clone()));
            changed = Some(row.clone());
        }
        if changed.is_some() {
            persist(agent, chat);
        }
    });
    if let Some(row) = changed {
        emit(agent, row);
    }
    crate::daemon::emit_agent_frame(agent);
}

/// End a subagent that still runs, with no report. One that already ended, or
/// left the list with its CLI, is left as it is.
pub fn finish_subagent(agent: &str, id: &str, state: crate::protocol::SubState) {
    let running = live_subs()
        .lock()
        .ok()
        .is_some_and(|map| map.get(agent).is_some_and(|l| l.iter().any(|s| s.id == id && !s.state.ended())));
    if running {
        track_subagent(agent, &SubChange::End { id: id.to_string(), state, report: None });
    }
}

/// The CLI is gone, and what it still ran with it: those subagents ended
/// without a word, and the list is emptied.
pub fn end_subagents(agent: &str) {
    let running: Vec<String> = live_subs()
        .lock()
        .ok()
        .and_then(|map| map.get(agent).cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|s| !s.state.ended())
        .map(|s| s.id)
        .collect();
    for id in running {
        track_subagent(
            agent,
            &SubChange::End { id, state: crate::protocol::SubState::Stopped, report: None },
        );
    }
    let had = live_subs()
        .lock()
        .ok()
        .and_then(|mut map| map.remove(agent))
        .is_some_and(|l| !l.is_empty());
    if had {
        crate::daemon::emit_agent_frame(agent);
    }
}

/// A new turn starts: what ended in the last one leaves the list, and what
/// still runs stays.
fn forget_ended_subagents(agent: &str) {
    if let Ok(mut map) = live_subs().lock() {
        if let Some(list) = map.get_mut(agent) {
            list.retain(|s| !s.state.ended());
            if list.is_empty() {
                map.remove(agent);
            }
        }
    }
}

/// How the turn went, not what was said: a tool call, a subagent note, a
/// compact, or a file shown beside the chat. A recap of the chat leaves these out.
fn is_work(msg: &ChatMessage) -> bool {
    matches!(
        msg.kind,
        Some(MessageKind::Tool | MessageKind::Compact | MessageKind::File)
    ) || is_subagent_note(msg)
}

/// A file the bot showed with `crew show`, in the turn it ran in: above the
/// reply still being written. `text` is the path, with `:<line>` when there is one.
///
/// The same file again on the same card (file rows with only tool calls
/// between them, as the window draws them) adds no row: the one there gets a
/// new time, and the window opens it again. A bot that retries `crew show`
/// after a failed answer left the file on the card twice.
pub fn push_file(agent: &str, text: &str) -> ChatMessage {
    reshow_file(agent, text)
        .unwrap_or_else(|| push_in_turn(agent, None, agent, text, MessageKind::File))
}

/// `text` already on the card a new file row would join: that row, touched.
fn reshow_file(agent: &str, text: &str) -> Option<ChatMessage> {
    let msg = store::with_existing(agent, |chat| {
        let end = chat
            .pending_idx
            .unwrap_or(chat.messages.len())
            .min(chat.messages.len());
        let idx = chat.messages[..end]
            .iter()
            .rev()
            .take_while(|m| matches!(m.kind, Some(MessageKind::File | MessageKind::Tool)))
            .position(|m| m.kind == Some(MessageKind::File) && m.text == text)
            .map(|back| end - 1 - back)?;
        let row = &mut chat.messages[idx];
        row.ts = now_ms().max(row.ts + 1);
        let msg = row.clone();
        persist(agent, chat);
        Some(msg)
    })
    .flatten()?;
    emit(agent, msg.clone());
    Some(msg)
}

/// A bot's talk with its own subagent. Like a tool call, it is how the bot
/// did its work, not something said to the user.
fn is_subagent_note(msg: &ChatMessage) -> bool {
    let from = msg.from.strip_prefix("to:").unwrap_or(&msg.from);
    from.starts_with("sub:")
}

/// A row from inside a turn, above the reply still being written, which stays
/// one bubble for the whole turn. Later events for the same `call_id` fill the
/// same row in instead of stacking another.
fn push_in_turn(
    agent: &str,
    call_id: Option<&str>,
    from: &str,
    text: &str,
    kind: MessageKind,
) -> ChatMessage {
    let mut msg = ChatMessage {
        id: new_id(),
        role: Role::System,
        from: from.to_string(),
        text: text.to_string(),
        ts: now_ms(),
        queued: false,
        peer: None,
        kind: Some(kind),
        approval: None,
        choice: None,
        secret: None,
        secret_event: None,
        mention: false,
        answer: false,
        sub: None,
        skills: Default::default(),
    };
    let kept = store::with_loaded(agent, |chat| {
        let call_id = call_id.filter(|id| !id.is_empty());
        let known = call_id
            .and_then(|id| chat.tool_ids.get(id).cloned())
            .and_then(|mid| chat.messages.iter().rposition(|m| m.id == mid));
        if let Some(idx) = known {
            let row = &mut chat.messages[idx];
            if !from.is_empty() {
                row.from = from.to_string();
            }
            if !text.is_empty() {
                row.text = text.to_string();
            }
            msg = row.clone();
        } else {
            msg.peer = chat.peer.clone();
            if let Some(id) = call_id {
                chat.tool_ids.insert(id.to_string(), msg.id.clone());
            }
            // Work started: what the reply said so far was said while working.
            if matches!(kind, MessageKind::Tool | MessageKind::Sent | MessageKind::Received) {
                chat.result_from = chat
                    .pending_idx
                    .and_then(|idx| chat.messages.get(idx))
                    .map_or(0, |row| row.text.len());
            }
            insert_in_turn(chat, msg.clone());
        }
        persist(agent, chat);
    });
    // Dropped with its chat's file unreadable: no window is shown a row
    // that is nowhere.
    if kept.is_some() {
        emit(agent, msg.clone());
    }
    msg
}

/// Above the reply still being written, or last when there is none.
fn insert_in_turn(chat: &mut AgentChat, msg: ChatMessage) {
    if let Some(idx) = chat.pending_idx {
        chat.messages.insert(idx, msg);
        chat.pending_idx = Some(idx + 1);
    } else {
        chat.messages.push(msg);
    }
}

/// The bot said something in its chat at or after `since` (ms): a compact
/// that finished then did not cut the turn off before its reply.
pub fn said_since(agent: &str, since: u64) -> bool {
    any_row(agent, |m| m.ts >= since && m.role == Role::Assistant && !m.text.trim().is_empty())
}

fn choice_question(q: &crate::protocol::ChoiceQuestion) -> &str {
    q.question.trim()
}

/// True when every question on `next` is already pending on `open`.
/// The short header chip is not the question.
fn same_pending_question(
    open: &crate::protocol::ChoiceCard,
    next: &crate::protocol::ChoiceCard,
) -> bool {
    // A copy of a bot's question is that bot's: two bots asking the same
    // words are two cards, or the second one's answer goes to the first.
    if open.state != ChoiceState::Pending || open.for_bot != next.for_bot {
        return false;
    }
    let have: Vec<&str> = open
        .questions
        .iter()
        .map(choice_question)
        .filter(|t| !t.is_empty())
        .collect();
    let want: Vec<&str> = next
        .questions
        .iter()
        .map(choice_question)
        .filter(|t| !t.is_empty())
        .collect();
    !want.is_empty() && want.iter().all(|t| have.iter().any(|h| h == t))
}

/// Open, not put off until later, and not handed to another bot: the user
/// is being asked now.
pub fn waiting_on_user(card: &ChoiceCard) -> bool {
    card.state == ChoiceState::Pending
        && !card.snoozed_until.is_some_and(|until| until > now_ms())
        && card.handed_to.is_none()
}

/// Question cards the user put off, by chat and row, with when each comes back.
pub fn snoozed_choices() -> Vec<(String, String, u64)> {
    let mut out = Vec::new();
    store::for_each_loaded(|key, chat| {
        out.extend(chat.messages.iter().filter_map(|m| {
            let card = m.choice.as_ref().filter(|c| c.state == ChoiceState::Pending)?;
            Some((key.to_string(), m.id.clone(), card.snoozed_until?))
        }));
    });
    out
}

/// A card is open and waiting for the user's answer.
pub fn has_pending_choice(agent: &str) -> bool {
    with_summary(agent, None, |s| s.asking).unwrap_or(false)
}

/// The title of the newest card in `agent`'s chat still waiting for the user,
/// when it has one (`crew ask --title`).
/// What a card is called: what it decides (`crew ask --title`), else its
/// first question's own heading, else that question. One line. The channel
/// list and the window's titlebar notice name a card by this.
pub fn card_label(card: &ChoiceCard) -> Option<String> {
    let first = card.questions.first();
    [
        card.title.as_deref(),
        first.and_then(|q| q.header.as_deref()),
        first.map(|q| q.question.as_str()),
    ]
    .into_iter()
    .flatten()
    .map(one_line)
    .find(|t| !t.is_empty())
}

/// `card_label` of the newest card in `agent`'s chat still waiting for the
/// user, cut to a length a notice can hold.
pub fn pending_card_label(agent: &str) -> Option<String> {
    with_summary(agent, None, |s| s.ask_title.clone()).flatten()
}

pub fn pending_card_title(agent: &str) -> Option<String> {
    store::with_resident(agent, |chat| {
        chat.messages.iter().rev().find_map(|m| {
            m.choice
                .as_ref()
                .filter(|c| waiting_on_user(c))
                .and_then(|c| c.title.clone())
        })
    })
    .flatten()
}

/// The user already has this question open, so another ask must not add a card.
pub fn has_pending_question(agent: &str, question: &str) -> bool {
    let want = question.trim();
    if want.is_empty() {
        return false;
    }
    store::with_resident(agent, |chat| {
        chat.messages.iter().any(|m| {
            m.choice.as_ref().is_some_and(|c| {
                c.state == ChoiceState::Pending
                    && c.questions.iter().any(|q| choice_question(q) == want)
            })
        })
    })
    .unwrap_or(false)
}

/// Attach a picker to the in-flight assistant row, or open a new one.
fn is_pinned_ask(agent: &str, call_id: Option<&str>) -> bool {
    let Some(id) = call_id.filter(|s| !s.is_empty()) else {
        return false;
    };
    store::with_resident(agent, |chat| {
        chat.tool_ids
            .get(id)
            .and_then(|mid| chat.messages.iter().find(|m| &m.id == mid))
            .is_some_and(|m| m.choice.is_some() || m.role == Role::Assistant && m.kind.is_none())
    })
    .unwrap_or(false)
}

fn pin_ask_tool(agent: &str, call_id: Option<&str>) {
    let Some(id) = call_id.filter(|s| !s.is_empty()) else {
        return;
    };
    store::with_loaded(agent, |chat| {
        if chat.tool_ids.contains_key(id) {
            return;
        }
        if let Some(idx) = chat.pending_idx {
            chat.tool_ids
                .insert(id.to_string(), chat.messages[idx].id.clone());
            return;
        }
        let m = ChatMessage {
            id: new_id(),
            role: Role::Assistant,
            from: agent.to_string(),
            text: String::new(),
            ts: now_ms(),
            queued: false,
            peer: chat.peer.clone(),
            kind: None,
            approval: None,
            choice: None,
            secret: None,
            secret_event: None,
            mention: false,
            answer: false,
            sub: None,
            skills: Default::default(),
        };
        chat.messages.push(m.clone());
        chat.pending_idx = Some(chat.messages.len() - 1);
        pin_queued_below_reply(chat);
        let Some(idx) = chat.pending_idx else {
            return;
        };
        chat.tool_ids
            .insert(id.to_string(), chat.messages[idx].id.clone());
    });
}

pub fn attach_choice(agent: &str, call_id: Option<&str>, mut card: ChoiceCard) -> ChatMessage {
    if card.id.is_empty() {
        card.id = call_id
            .filter(|id| !id.is_empty())
            .map(|id| format!("{agent}:{id}"))
            .unwrap_or_else(new_id);
    }
    let (msg, send) = store::with_loaded(agent, |chat| {
        let call_id = call_id.filter(|id| !id.is_empty());
        let known = call_id
            .and_then(|id| chat.tool_ids.get(id).cloned())
            .and_then(|mid| chat.messages.iter().rposition(|m| m.id == mid));
        let known_free = known.filter(|&idx| {
            chat.messages
                .get(idx)
                .and_then(|m| m.choice.as_ref())
                .map(|c| c.questions.is_empty() || c.id == card.id)
                .unwrap_or(true)
        });
        let pending = chat.pending_idx.filter(|&idx| {
            chat.messages
                .get(idx)
                .map(|row| {
                    row.choice
                        .as_ref()
                        .map(|c| c.questions.is_empty() || c.id == card.id)
                        .unwrap_or(true)
                })
                .unwrap_or(false)
        });
        let idx = known_free.or(pending);
        // A later turn has a fresh assistant row. The open card is on the
        // earlier message, so reuse that instead of painting a second one.
        let open = chat.messages.iter().rposition(|m| {
            m.choice
                .as_ref()
                .is_some_and(|c| same_pending_question(c, &card))
        });
        if let Some(open) = open {
            if known_free != Some(open) {
                if let Some(id) = call_id {
                    let mid = chat.messages[open].id.clone();
                    chat.tool_ids.insert(id.to_string(), mid);
                }
                // Already shown: nothing new to send.
                return (chat.messages[open].clone(), false);
            }
        }
        let out = if let Some(idx) = idx {
            let row = &mut chat.messages[idx];
            let keep = row
                .choice
                .as_ref()
                .map(|c| c.state == ChoiceState::Pending)
                .unwrap_or(true);
            if keep {
                if let Some(existing) = row.choice.as_ref() {
                    card.id = existing.id.clone();
                }
                row.choice = Some(Box::new(card));
            }
            if let Some(id) = call_id {
                chat.tool_ids.insert(id.to_string(), row.id.clone());
            }
            if chat.pending_idx == Some(idx) {
                close_at_card(agent, chat, idx);
            }
            chat.messages[idx].clone()
        } else {
            let m = ChatMessage {
                id: new_id(),
                role: Role::Assistant,
                from: agent.to_string(),
                text: String::new(),
                ts: now_ms(),
                queued: false,
                peer: chat.peer.clone(),
                kind: None,
                approval: None,
                choice: Some(Box::new(card)),
                secret: None,
                secret_event: None,
                mention: false,
                answer: false,
                sub: None,
                skills: Default::default(),
            };
            chat.messages.push(m.clone());
            if let Some(id) = call_id {
                chat.tool_ids.insert(id.to_string(), m.id.clone());
            }
            m
        };
        persist(agent, chat);
        (out, true)
    })
    // Its chat's file could not be read: a row with no card, which the
    // asker takes for a card that did not open.
    .unwrap_or_else(|| (new_row(Role::Assistant, agent, "", None, None), false));
    if send {
        emit(agent, msg.clone());
    }
    msg
}

/// The card ends the row it was asked on. The turn goes on after the answer,
/// and what the bot says then starts a row below the card instead of growing
/// the one above it, so the card stays where it was asked.
fn close_at_card(agent: &str, chat: &mut AgentChat, idx: usize) {
    settle_held_line(agent, chat);
    chat.messages[idx].text = strip_crew_markers(&chat.messages[idx].text)
        .trim_end()
        .to_string();
    chat.pending_idx = None;
    chat.dirty = false;
    chat.expecting = true;
}

/// A secret card, on the row the bot is writing or on a row of its own.
/// One already waiting for the same name is given back instead.
pub fn attach_secret(agent: &str, mut card: crate::protocol::SecretCard) -> ChatMessage {
    use crate::protocol::SecretCardState;
    if card.id.is_empty() {
        card.id = new_id();
    }
    let (msg, send) = store::with_loaded(agent, |chat| {
        if let Some(open) = chat.messages.iter().rev().find(|m| {
            m.secret
                .as_ref()
                .is_some_and(|c| c.state == SecretCardState::Pending && c.fields == card.fields)
        }) {
            // Already shown: nothing new to send.
            return (open.clone(), false);
        }
        let pending = chat.pending_idx.filter(|&idx| {
            chat.messages
                .get(idx)
                .is_some_and(|row| row.choice.is_none() && row.secret.is_none())
        });
        let out = if let Some(idx) = pending {
            chat.messages[idx].secret = Some(Box::new(card));
            close_at_card(agent, chat, idx);
            chat.messages[idx].clone()
        } else {
            let m = ChatMessage {
                id: new_id(),
                role: Role::Assistant,
                from: agent.to_string(),
                text: String::new(),
                ts: now_ms(),
                queued: false,
                peer: chat.peer.clone(),
                kind: None,
                approval: None,
                choice: None,
                secret: Some(Box::new(card)),
                secret_event: None,
                mention: false,
                answer: false,
                sub: None,
                skills: Default::default(),
            };
            chat.messages.push(m.clone());
            m
        };
        persist(agent, chat);
        (out, true)
    })
    // Its chat's file could not be read: a row with no card, which the
    // asker takes for a card that did not open.
    .unwrap_or_else(|| (new_row(Role::Assistant, agent, "", None, None), false));
    if send {
        emit(agent, msg.clone());
    }
    msg
}

/// A line about a secret (saved, deleted, used, a login), a row of its own.
/// `text` is what an older window shows; the event is what this one shows.
pub fn push_secret_event(agent: &str, event: crate::protocol::SecretEvent) -> ChatMessage {
    let what = event.site.clone().unwrap_or_else(|| event.names.join(", "));
    let text = format!("🔒 {what} · {}", event.kind);
    let mut msg = new_row(Role::System, "crew", &text, None, None);
    msg.secret_event = Some(Box::new(event));
    let kept = store::with_loaded(agent, |chat| {
        msg.peer = chat.peer.clone();
        chat.messages.push(msg.clone());
        persist(agent, chat);
    });
    // Dropped with its chat's file unreadable: not shown either.
    if kept.is_some() {
        emit(agent, msg.clone());
    }
    msg
}

/// Change a secret line in place: a use joins the turn's line.
pub fn update_secret_event(
    key: &str,
    message_id: &str,
    change: impl FnOnce(&mut crate::protocol::SecretEvent),
) -> bool {
    let msg = store::with_existing(key, |chat| {
        let m = chat.messages.rfind_mut(|m| m.id == message_id)?;
        change(m.secret_event.as_mut()?);
        let out = m.clone();
        persist(key, chat);
        Some(out)
    });
    let Some(msg) = msg.flatten() else {
        return false;
    };
    emit_row(key, msg);
    true
}

pub fn set_secret(key: &str, message_id: &str, card: crate::protocol::SecretCard) {
    let msg = store::with_existing(key, |chat| {
        let m = chat.messages.rfind_mut(|m| m.id == message_id)?;
        m.secret = Some(Box::new(card));
        let out = m.clone();
        persist(key, chat);
        Some(out)
    });
    if let Some(msg) = msg.flatten() {
        emit_row(key, msg);
    }
}

pub fn secret_by_message(key: &str, message_id: &str) -> Option<ChatMessage> {
    find_last(key, |m| (m.id == message_id && m.secret.is_some()).then(|| m.clone()))
}

pub fn set_choice(key: &str, message_id: &str, card: ChoiceCard) {
    let msg = store::with_existing(key, |chat| {
        let m = chat.messages.rfind_mut(|m| m.id == message_id)?;
        m.choice = Some(Box::new(card));
        let out = m.clone();
        persist(key, chat);
        Some(out)
    });
    if let Some(msg) = msg.flatten() {
        emit_row(key, msg);
    }
}

pub fn resolve_choice(
    agent: &str,
    choice_id: &str,
    answers: &[Vec<String>],
    values: &[Vec<String>],
    others: &[String],
    closed: bool,
) -> Option<ChoiceCard> {
    let mut updated: Option<ChoiceCard> = None;
    let mut emit_rows: Vec<(String, ChatMessage)> = Vec::new();
    // The asker's own chat holds the card, and the readers (`choice_by_message`,
    // `close_pending_choices`) find it on disk when it is not in memory: put
    // it in the map, parked with its card ids or read in, so `keys_with_card`
    // finds it and the answer lands where they found the card.
    store::ensure_loaded(agent);
    // The chats that hold the card first, then each one changed on its own:
    // a parked one is read back in for it, which a walk under one lock could
    // not do. The asker's own last, so the card given back is the one it asked.
    let mut keys = store::keys_with_card(choice_id);
    keys.sort_by_key(|key| key == agent);
    for key in keys {
        store::with_existing(&key, |chat| {
            let mut dirty = false;
            chat.messages.each_mut(|m| {
                let Some(card) = m.choice.as_deref_mut() else {
                    return false;
                };
                if card.id != choice_id {
                    return false;
                }
                if m.from != agent && key != agent {
                    return false;
                }
                crate::choice::apply_answers(card, answers, values, others, closed);
                updated = Some(card.clone());
                emit_rows.push((key.clone(), m.clone()));
                dirty = true;
                true
            });
            if dirty {
                persist(&key, chat);
            }
        });
    }
    for (key, msg) in emit_rows {
        emit_row(&key, msg);
    }
    updated
}

pub fn pending_message_id(agent: &str) -> Option<String> {
    store::with_resident(agent, |chat| {
        chat.messages.get(chat.pending_idx?).map(|m| m.id.clone())
    })
    .flatten()
}

pub fn choice_by_message(key: &str, message_id: &str) -> Option<ChatMessage> {
    find_last(key, |m| (m.id == message_id && m.choice.is_some()).then(|| m.clone()))
}

/// The question card with this id, in whichever chat it is: the chat, the
/// card's row, and the card.
pub fn choice_by_id(card_id: &str) -> Option<(String, String, ChoiceCard)> {
    let mut found: Vec<(String, String, ChoiceCard, bool)> = Vec::new();
    // A parked chat that holds it is read from its file and stays parked.
    for key in store::keys_with_card(card_id) {
        store::with_rows(&key, |rows| {
            found.extend(rows.iter().filter_map(|m| {
                let card = m.choice.as_deref().filter(|c| c.id == card_id)?;
                Some((key.clone(), m.id.clone(), card.clone(), m.from == key))
            }));
        });
    }
    // The asker's own chat, where the card was asked, before any copy.
    found.sort_by_key(|f| !f.3);
    found.into_iter().next().map(|(key, row, card, _)| (key, row, card))
}

/// Question cards whose answer was still held, by chat and row.
pub fn held_choices() -> Vec<(String, String)> {
    let mut out = Vec::new();
    store::for_each_loaded(|key, chat| {
        out.extend(chat.messages.iter().filter_map(|m| {
            let card = m.choice.as_ref()?;
            (card.delivery == Some(crate::protocol::AnswerDelivery::Held)).then(|| (key.to_string(), m.id.clone()))
        }));
    });
    out
}

/// `agent`'s question cards that nobody has answered, oldest first.
pub fn pending_choices(agent: &str) -> Vec<ChoiceCard> {
    // A parked chat has no card waiting (it would not have parked): its file
    // is not read. A boot asks this of every bot.
    if store::is_parked(agent) {
        return Vec::new();
    }
    // Only the cards are copied: a stop asks this, and used to copy the chat.
    store::with_rows_at(agent, |rows| {
        let mut open = Vec::new();
        rows.for_each(|m| {
            if let Some(card) = m.choice.as_deref().filter(|c| c.state == ChoiceState::Pending) {
                open.push(card.clone());
            }
        });
        open
    })
}

/// The bot that asked takes its card back: it is closed, with the reason it
/// gave. Only a card in `agent`'s own chat that is still waiting; `None`
/// when there is none.
pub fn close_choice_by_bot(agent: &str, choice_id: &str, reason: &str) -> Option<ChoiceCard> {
    // A parked chat has no card waiting (it would not have parked).
    if store::is_parked(agent) {
        return None;
    }
    let mut closed: Option<(ChoiceCard, ChatMessage)> = None;
    store::with_existing(agent, |chat| {
        chat.messages.each_mut(|m| {
            let Some(card) = m.choice.as_deref_mut() else {
                return false;
            };
            if card.id != choice_id || card.state != ChoiceState::Pending {
                return false;
            }
            card.state = ChoiceState::Closed;
            card.closed_by_bot = Some(crate::protocol::BotClosed {
                reason: reason.to_string(),
            });
            closed = Some((card.clone(), m.clone()));
            true
        });
        if closed.is_some() {
            persist(agent, chat);
        }
    });
    let (card, msg) = closed?;
    emit_row(agent, msg);
    Some(card)
}

pub fn close_pending_choices(agent: &str) -> Vec<String> {
    // A parked chat has no card waiting (it would not have parked).
    if store::is_parked(agent) {
        return Vec::new();
    }
    // Only the ids are copied.
    let ids: Vec<String> = store::with_rows_at(agent, |rows| {
        let mut ids = Vec::new();
        rows.for_each(|m| {
            if let Some(card) = m.choice.as_deref().filter(|c| c.state == ChoiceState::Pending) {
                ids.push(card.id.clone());
            }
        });
        ids
    });
    for id in &ids {
        let _ = resolve_choice(agent, id, &[], &[], &[], true);
    }
    ids
}

/// `f` over every row of every chat the daemon holds, by its key: a loaded
/// one's from memory, a parked one's from its file, row by row, leaving it
/// parked. A chat not held (a bot put away with its group) is not gone over.
/// For a pass over everything that keeps little of it: collecting every row
/// would bring every parked chat back into memory at once.
///
/// `f` runs under the chats lock for a loaded chat, and may run with `DISK`
/// held for a parked one whose `.redo` stays beside its file (`Stored`). So
/// `f` must not reach the transcripts again: not `flush`, not
/// `for_each_stored_line`, not a look or a change at any chat. Neither lock
/// is reentrant, and that would wait forever (debug builds panic).
pub fn for_each_message(f: impl FnMut(&str, &ChatMessage)) {
    store::for_each_message(f);
}

/// `f` over every row of every chat in memory, one chat at a time. A parked
/// chat is neither gone over nor read: for what only a chat that may be at
/// work holds, a card waiting on the user (it would not have parked).
pub fn for_each_loaded_message(mut f: impl FnMut(&str, &ChatMessage)) {
    for key in store::loaded_keys() {
        store::with_resident(&key, |chat| chat.messages.iter().for_each(|m| f(&key, m)));
    }
}

/// The keys of the chats the daemon holds, loaded or parked.
pub fn held_keys() -> std::collections::HashSet<String> {
    store::keys().into_iter().collect()
}

pub fn push_routine(agent: &str, name: &str, text: &str) -> ChatMessage {
    push_role(
        agent,
        Role::System,
        name,
        text,
        true,
        Some(MessageKind::Routine),
        None,
    )
}

fn infer_system_kind(from: &str) -> Option<MessageKind> {
    if from.starts_with("to:") {
        Some(MessageKind::Sent)
    } else if from.starts_with('#') {
        Some(MessageKind::Received)
    } else {
        Some(MessageKind::Received)
    }
}

/// Record injected PTY/prompt text so local echo is not stored as assistant output.
pub fn expect_echo(agent: &str, text: &str) {
    let mut t = normalize_text(text);
    if !t.is_empty() && !t.ends_with('\n') {
        t.push('\n');
    }
    // A change that a turn then reads: a parked chat is read back in for it.
    store::with_loaded(agent, |chat| chat.echo_skip = t);
}

fn push_role(
    agent: &str,
    role: Role,
    from: &str,
    text: &str,
    expect: bool,
    kind: Option<MessageKind>,
    peer: Option<String>,
) -> ChatMessage {
    let msg = new_row(role, from, text, kind, peer);
    commit_row(agent, msg, expect)
}

/// A tell that the chat shows as Crew's one line, not as the words the bot
/// reads: the row `shown`, which the delivery goes with.
pub fn push_tell_line(agent: &str, shown: &str) -> ChatMessage {
    push_role(agent, Role::System, "crew", shown, true, Some(MessageKind::Received), None)
}

/// Crew's own line of `kind`. It opens no turn.
pub fn push_crew_line(agent: &str, text: &str, kind: MessageKind) -> ChatMessage {
    push_role(agent, Role::System, "crew", text, false, Some(kind), None)
}

/// Row `id` becomes `kind` and reads `text`, persisted and pushed to the window.
pub fn set_kind_text(agent: &str, id: &str, kind: MessageKind, text: &str) {
    let msg = store::with_existing(agent, |chat| {
        let m = chat.messages.rfind_mut(|m| m.id == id)?;
        m.kind = Some(kind);
        m.text = text.to_string();
        let msg = m.clone();
        persist(agent, chat);
        Some(msg)
    });
    if let Some(msg) = msg.flatten() {
        emit(agent, msg);
    }
}

/// A question card's answer, going on to the bot as the user's line. The card
/// already shows it, so the thread does not draw this row again.
pub fn push_answer(agent: &str, text: &str) -> ChatMessage {
    let mut msg = new_row(Role::User, "user", text, None, None);
    msg.answer = true;
    commit_row(agent, msg, true)
}

fn new_row(
    role: Role,
    from: &str,
    text: &str,
    kind: Option<MessageKind>,
    peer: Option<String>,
) -> ChatMessage {
    ChatMessage {
        id: new_id(),
        role,
        from: from.to_string(),
        text: text.to_string(),
        ts: now_ms(),
        queued: false,
        peer,
        kind,
        approval: None,
        choice: None,
        secret: None,
        secret_event: None,
        mention: false,
        answer: false,
        sub: None,
        skills: Default::default(),
    }
}

fn commit_row(agent: &str, msg: ChatMessage, expect: bool) -> ChatMessage {
    commit_row_as(agent, msg, expect, false)
}

/// `given_id`: the id came from outside, so it may already be in this chat.
fn commit_row_as(agent: &str, mut msg: ChatMessage, expect: bool, given_id: bool) -> ChatMessage {
    let sealed = store::with_loaded(agent, |chat| {
        if given_id && chat.messages.iter().any(|m| m.id == msg.id) {
            msg.id = new_id();
        }
        // A headless turn still answering keeps its reply and its stream.
        // Sealing here split the reply around this row, and a row that
        // expects no turn left the rest of the reply nowhere to go.
        let sealed = if chat.hold {
            None
        } else {
            finish_pending(agent, chat)
        };
        chat.messages.push(msg.clone());
        // After the seal: a terminal's reply ends as the user writes again.
        if msg.role == Role::User && msg.from == "user" {
            crate::suggest::spend(agent);
        }
        if !chat.hold {
            chat.expecting = expect;
            chat.dirty = false;
            chat.last_byte = Instant::now();
        }
        persist(agent, chat);
        sealed
    });
    // Dropped with its chat's file unreadable: no window is shown a row
    // that is nowhere.
    let Some(sealed) = sealed else {
        return msg;
    };
    if let Some(sealed) = sealed {
        emit_sealed(agent, sealed);
    }
    crate::forwards::note(agent, &msg);
    emit(agent, msg.clone());
    msg
}

pub fn set_approval(agent: &str, id: &str, state: ApprovalState) {
    let msg = store::with_existing(agent, |chat| {
        let m = chat.messages.rfind_mut(|m| m.id == id)?;
        if m.approval == Some(state) {
            return None;
        }
        m.approval = Some(state);
        let out = m.clone();
        persist(agent, chat);
        Some(out)
    });
    if let Some(msg) = msg.flatten() {
        emit(agent, msg);
    }
}

pub fn pending_approval(agent: &str) -> Option<ChatMessage> {
    find_last(agent, |m| (m.approval == Some(ApprovalState::Pending)).then(|| m.clone()))
}

/// The bot moved on without an allow or a deny: a new turn started, or it was
/// stopped. The card holds nothing back any more, and a click on it later
/// would answer a question nobody is waiting on.
pub fn drop_pending_approval(agent: &str) {
    // A parked chat has no approval waiting (it would not have parked): a
    // stop does not read it back in for nothing.
    if store::is_parked(agent) {
        return;
    }
    let rows: Vec<ChatMessage> = store::with_existing(agent, |chat| {
        let mut rows = Vec::new();
        chat.messages.each_mut(|m| {
            if m.approval != Some(ApprovalState::Pending) {
                return false;
            }
            m.approval = None;
            rows.push(m.clone());
            true
        });
        if !rows.is_empty() {
            persist(agent, chat);
        }
        rows
    })
    .unwrap_or_default();
    for row in rows {
        emit(agent, row);
    }
}

pub fn set_queued(agent: &str, id: &str, queued: bool) {
    let msg = store::with_existing(agent, |chat| {
        let idx = chat.messages.iter().rposition(|m| m.id == id)?;
        if chat.messages[idx].queued == queued {
            return None;
        }
        // Kept in the file so a restart can put a waiting line back. Callers
        // often hold the inbox lock; this only writes the chat, which it
        // already has.
        chat.messages[idx].queued = queued;
        persist(agent, chat);
        Some(chat.messages[idx].clone())
    });
    if let Some(msg) = msg.flatten() {
        emit(agent, msg);
    }
}

pub fn cancel_expect(agent: &str) {
    store::with_resident(agent, |chat| {
        // A delivery that failed on a bot mid-turn: the stream is that turn's.
        if chat.hold {
            return;
        }
        chat.expecting = false;
        chat.echo_skip.clear();
    });
}

pub fn begin_turn(agent: &str) -> u64 {
    forget_ended_subagents(agent);
    crate::suggest::begin(agent);
    store::with_loaded(agent, |chat| {
        chat.turn_gen = chat.turn_gen.wrapping_add(1);
        chat.tool_ids.clear();
        // A tool call after the last turn sealed must not mark where this
        // turn's result starts.
        chat.result_from = 0;
        chat.held_line.clear();
        chat.only_error = false;
        chat.expecting = true;
        chat.hold = true;
        chat.last_byte = Instant::now();
        chat.turn_gen
    })
    // Its chat's file could not be read, and the turn has no chat to go in.
    // A turn that begins counts from 1, so ending this one closes no other.
    .unwrap_or_default()
}

pub fn end_turn(agent: &str) {
    end_turn_gen(agent, None);
}

/// Seal this turn only. `Some(gen)` is a no-op if a newer `begin_turn` already
/// started, so a cancelled headless thread cannot drop the successor's output.
pub fn end_turn_gen(agent: &str, gen: Option<u64>) {
    if let Some(g) = gen {
        let skip = store::with_resident(agent, |c| c.turn_gen != g).unwrap_or(true);
        if skip {
            return;
        }
    }
    store::with_resident(agent, |chat| chat.hold = false);
    seal_now(agent);
}

/// The turn said nothing but the error it ended on, which shows as its reply.
pub fn on_turn_error(agent: &str, text: &str) {
    store::with_resident(agent, |chat| chat.only_error = true);
    on_assistant_delta(agent, text);
}

pub fn on_assistant_delta(agent: &str, chunk: &str) {
    if chunk.is_empty() {
        return;
    }
    on_pty_bytes(agent, chunk.as_bytes());
}

/// Take `tail` back off the end of the reply being written: the words of a
/// model response the CLI then asked again from the start. The row goes out
/// again with them gone. Nothing changes when the row does not end with them.
pub fn retract_assistant_tail(agent: &str, tail: &str) -> bool {
    let tail = normalize_text(&strip_ansi(tail));
    let (body, held) = crate::rows::split_unsettled(&tail, true);
    let cleaned = strip_crew_markers(&format!("{body}{}", crate::rows::settled(held)));
    let cleaned = cleaned.trim_end();
    let msg = store::with_resident(agent, |chat| {
        settle_held_line(agent, chat);
        crate::suggest::unsee(agent, &tail);
        if cleaned.trim().is_empty() {
            return None;
        }
        let idx = chat.pending_idx?;
        let text = chat.messages[idx].text.trim_end();
        let kept = text.strip_suffix(cleaned)?.trim_end().to_string();
        chat.messages[idx].text = kept;
        chat.messages[idx].ts = now_ms();
        chat.last_emit = Instant::now();
        chat.dirty = false;
        Some(chat.messages[idx].clone())
    })
    .flatten();
    let Some(msg) = msg else {
        return false;
    };
    emit(agent, msg);
    true
}

/// A queued follow-up lands before the first token of the reply. Keep it
/// under that reply, or the next token draws the bot's chat beneath it.
fn pin_queued_below_reply(chat: &mut AgentChat) {
    let Some(pending) = chat.pending_idx else {
        return;
    };
    if pending >= chat.messages.len() {
        return;
    }
    if !chat.messages[..pending].iter().any(|m| m.queued) {
        return;
    }
    let id = chat.messages[pending].id.clone();
    let queued: Vec<_> = chat.messages.iter().filter(|m| m.queued).cloned().collect();
    // Rows above the first queued one stay where they are.
    let first = chat.messages.iter().position(|m| m.queued).unwrap_or(0);
    chat.messages.change_from(first, |list| {
        list.retain(|m| !m.queued);
        list.extend(queued);
    });
    chat.pending_idx = chat.messages.iter().rposition(|m| m.id == id);
}

/// One of Codex's messages, whole. codex-cli sends a progress line ("I'll run
/// the tests.") and the answer as separate messages in one turn. A new one goes
/// under what the reply row says so far; an update to the message being written
/// replaces only that message.
pub fn set_codex_message(agent: &str, text: &str, new_message: bool) {
    let said = store::with_resident(agent, |chat| {
        if new_message {
            settle_held_line(agent, chat);
        }
        match chat.pending_idx {
            Some(idx) => {
                let row = chat.messages[idx].id.clone();
                if new_message {
                    let so_far = chat.messages[idx].text.clone();
                    chat.codex_said = Some((row, so_far.clone()));
                    so_far
                } else {
                    match &chat.codex_said {
                        Some((id, so_far)) if *id == row => so_far.clone(),
                        _ => String::new(),
                    }
                }
            }
            None => {
                chat.codex_said = None;
                String::new()
            }
        }
    });
    let Some(said) = said else {
        return;
    };
    if said.trim().is_empty() {
        set_pending_assistant(agent, text);
    } else {
        set_pending_assistant(agent, &format!("{said}\n\n{text}"));
    }
}

pub fn set_pending_assistant(agent: &str, text: &str) {
    let msg = store::with_resident(agent, |chat| {
        if !chat.expecting && chat.pending_idx.is_none() {
            return None;
        }
        let cleaned = normalize_text(&strip_ansi(text));
        let cleaned = strip_prefix_echo(&chat.echo_skip, &cleaned);
        let (body, held) = crate::rows::split_unsettled(&cleaned, true);
        let had_marker = body.lines().any(is_crew_marker_line);
        crate::suggest::see(agent, body, true);
        chat.held_line = held.to_string();
        let cleaned = strip_crew_markers(body);
        if cleaned.is_empty() || (had_marker && is_inbound_echo(chat, &cleaned)) {
            return None;
        }
        chat.last_byte = Instant::now();
        if let Some(idx) = chat.pending_idx {
            chat.messages[idx].text = cleaned;
            chat.messages[idx].ts = now_ms();
            pin_queued_below_reply(chat);
            let Some(idx) = chat.pending_idx else {
                return None;
            };
            if chat.last_emit.elapsed() >= EMIT_INTERVAL {
                chat.last_emit = Instant::now();
                chat.dirty = false;
                Some(chat.messages[idx].clone())
            } else {
                chat.dirty = true;
                None
            }
        } else {
            open_reply(agent, chat, cleaned);
            pin_queued_below_reply(chat);
            let Some(idx) = chat.pending_idx else {
                return None;
            };
            chat.last_emit = Instant::now();
            chat.dirty = false;
            Some(chat.messages[idx].clone())
        }
    })
    .flatten();
    if let Some(msg) = msg {
        emit(agent, msg);
    }
}

/// The row of the reply being written, with `text` as its first words.
fn open_reply(agent: &str, chat: &mut AgentChat, text: String) {
    let row = new_row(Role::Assistant, agent, &text, None, chat.peer.clone());
    chat.messages.push(row);
    chat.pending_idx = Some(chat.messages.len() - 1);
}

/// Nothing more comes on the line that was held back: a marker is taken, and
/// the bot's own words go on the row.
fn settle_held_line(agent: &str, chat: &mut AgentChat) {
    let held = std::mem::take(&mut chat.held_line);
    crate::suggest::see(agent, &held, false);
    let words = crate::rows::settled(&held);
    match chat.pending_idx {
        _ if words.is_empty() => {}
        Some(idx) => chat.messages[idx].text.push_str(words),
        None => open_reply(agent, chat, words.to_string()),
    }
}

pub fn on_pty_bytes(agent: &str, bytes: &[u8]) {
    let msg = store::with_resident(agent, |chat| {
        if !chat.expecting && chat.pending_idx.is_none() {
            return None;
        }
        chat.utf8_tail.extend_from_slice(bytes);
        let data = std::mem::take(&mut chat.utf8_tail);
        let (raw, rest) = decode_utf8_keep_tail(&data);
        chat.utf8_tail = rest;
        chat.last_byte = Instant::now();
        let raw = normalize_text(&strip_ansi(&raw));
        let raw = consume_echo(&mut chat.echo_skip, &raw);
        if raw.is_empty() {
            return None;
        }
        // The line the row ends on: this piece goes on with it.
        let line = chat
            .pending_idx
            .map_or("", |idx| chat.messages[idx].text.rsplit('\n').next().unwrap_or(""))
            .to_string();
        let raw = std::mem::take(&mut chat.held_line) + &raw;
        let (body, held) = crate::rows::split_unsettled(&raw, line.trim().is_empty());
        chat.held_line = held.to_string();
        // The markers go off the row as it is written, so the suggestion is
        // taken here and not when the reply is sealed.
        let lines = format!("{line}{body}");
        crate::suggest::see(agent, &lines, false);
        let had_marker = lines.lines().any(is_crew_marker_line);
        let cleaned = strip_crew_markers(&lines);
        if body.is_empty() || cleaned.is_empty() || (had_marker && is_inbound_echo(chat, &cleaned)) {
            return None;
        }
        if let Some(idx) = chat.pending_idx {
            let text = &mut chat.messages[idx].text;
            text.truncate(text.len() - line.len());
            text.push_str(&cleaned);
            let combined = text.clone();
            if combined.is_empty() || (had_marker && is_inbound_echo(chat, &combined)) {
                if had_marker && is_inbound_echo(chat, &combined) {
                    chat.messages[idx].text.clear();
                }
                return None;
            }
            chat.messages[idx].ts = now_ms();
            pin_queued_below_reply(chat);
            let Some(idx) = chat.pending_idx else {
                return None;
            };
            if chat.last_emit.elapsed() >= EMIT_INTERVAL {
                chat.last_emit = Instant::now();
                chat.dirty = false;
                Some(chat.messages[idx].clone())
            } else {
                chat.dirty = true;
                None
            }
        } else {
            open_reply(agent, chat, cleaned);
            pin_queued_below_reply(chat);
            let Some(idx) = chat.pending_idx else {
                return None;
            };
            chat.last_emit = Instant::now();
            chat.dirty = false;
            Some(chat.messages[idx].clone())
        }
    })
    .flatten();
    if let Some(msg) = msg {
        emit(agent, msg);
    }
}

pub fn tick() {
    flush_dirty_all();
    maybe_seal_all();
}

fn flush_dirty_all() {
    for agent in store::loaded_keys() {
        let msg = store::with_resident(&agent, |chat| {
            if !chat.dirty {
                return None;
            }
            let Some(idx) = chat.pending_idx else {
                chat.dirty = false;
                return None;
            };
            if chat.last_emit.elapsed() < EMIT_INTERVAL {
                return None;
            }
            chat.last_emit = Instant::now();
            chat.dirty = false;
            Some(chat.messages[idx].clone())
        })
        .flatten();
        if let Some(msg) = msg {
            emit(&agent, msg);
        }
    }
}

pub fn maybe_seal_all() {
    for agent in store::loaded_keys() {
        maybe_seal(&agent);
    }
}

pub fn seal_all_now() {
    for agent in store::loaded_keys() {
        seal_now(&agent);
    }
}

pub fn seal_agent(agent: &str) {
    seal_now(agent);
}

fn maybe_seal(agent: &str) {
    let emitted = store::with_resident(agent, |chat| {
        if chat.hold {
            return None;
        }
        if chat.pending_idx.is_none() && chat.held_line.is_empty() {
            if chat.expecting && chat.last_byte.elapsed() > EXPECT_TIMEOUT {
                chat.expecting = false;
                chat.echo_skip.clear();
            }
            return None;
        }
        if chat.last_byte.elapsed() < SEAL_IDLE {
            return None;
        }
        finish_pending(agent, chat)
    })
    .flatten();
    if let Some(msg) = emitted {
        emit_sealed(agent, msg);
    }
}

fn seal_now(agent: &str) {
    let emitted = store::with_resident(agent, |chat| finish_pending(agent, chat)).flatten();
    if let Some(msg) = emitted {
        emit_sealed(agent, msg);
    }
}

/// The user has said what comes next already, and it waits for its turn: the
/// reply that ends before it has nothing to suggest.
fn users_line_waits(chat: &AgentChat) -> bool {
    chat.messages.iter().any(|m| m.queued && m.role == Role::User)
}

fn finish_pending(agent: &str, chat: &mut AgentChat) -> Option<ChatMessage> {
    chat.hold = false;
    let result_from = std::mem::take(&mut chat.result_from);
    chat.sealed_result = None;
    settle_held_line(agent, chat);
    let only_error = std::mem::take(&mut chat.only_error);
    let Some(idx) = chat.pending_idx.take() else {
        if chat.peer.is_none() && !users_line_waits(chat) {
            crate::suggest::on_no_reply(agent, &new_id());
        }
        chat.expecting = false;
        chat.dirty = false;
        chat.echo_skip.clear();
        return None;
    };
    chat.dirty = false;
    chat.echo_skip.clear();
    // A reply just came: it is read soon, so the chat stays in memory a while.
    chat.touched = Instant::now();
    if result_from > 0 {
        if let Some(tail) = chat.messages[idx].text.get(result_from..) {
            let tail = strip_crew_markers(tail).trim().to_string();
            chat.sealed_result = Some((chat.messages[idx].id.clone(), tail));
        }
    }
    // Before the markers go: the suggestion rides on one of them. A reply to a
    // teammate shows beside the chat, and an error is no reply: neither says
    // anything to the user.
    if chat.messages[idx].peer.is_none() && !only_error && !users_line_waits(chat) {
        crate::suggest::on_reply(agent, &chat.messages[idx].id, &chat.messages[idx].text);
    }
    chat.messages[idx].text = strip_crew_markers(&chat.messages[idx].text)
        .trim_end()
        .to_string();
    chat.expecting = false;
    if chat.messages[idx].choice.is_none() {
        let (rest, parsed) = crate::choice::split_from_text(&chat.messages[idx].text);
        if let Some(mut card) = parsed {
            if card.id.is_empty() {
                card.id = chat.messages[idx].id.clone();
            }
            chat.messages[idx].choice = Some(Box::new(card));
            chat.messages[idx].text = rest;
        }
    }
    if chat.messages[idx].text.is_empty() && chat.messages[idx].choice.is_none() {
        chat.messages.remove(idx);
        persist(agent, chat);
        return None;
    }
    persist(agent, chat);
    Some(chat.messages[idx].clone())
}

/// The result of the reply row `id` just sealed: its text after the turn's
/// last tool call or subagent note. None when the turn did no such work
/// after it began to speak, so the whole reply is the result.
pub fn sealed_result(agent: &str, id: &str) -> Option<String> {
    store::with_slot(agent, |slot| {
        let sealed = match slot {
            SlotRef::Loaded(chat) => &chat.sealed_result,
            SlotRef::Parked(parked) => &parked.sealed_result,
        };
        let (row, tail) = sealed.as_ref()?;
        (row == id).then(|| tail.clone())
    })
    .flatten()
}

pub fn archive_and_clear(agent: &str, archive_dir: &Path) -> anyhow::Result<()> {
    seal_now(agent);
    let held = disk();
    // Rows a failed save left only in memory would be missing from the copy,
    // and gone once cleared.
    if !flush_locked(&held, agent) {
        anyhow::bail!("{agent}'s chat could not be saved, so it was not archived");
    }
    let src = paths::transcript_path(agent);
    fs::create_dir_all(archive_dir)?;
    if src.exists() {
        fs::copy(&src, archive_dir.join("messages.jsonl"))?;
    } else {
        fs::write(archive_dir.join("messages.jsonl"), "")?;
    }
    store::clear_held(&held, agent);
    forget_dirty(agent);
    if let Some(parent) = src.parent() {
        fs::create_dir_all(parent)?;
    }
    let _ = fs::remove_file(redo_path(&src));
    // A new file, not this one emptied: a read may have it open (`Pin`).
    match fs::remove_file(&src) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
        _ => {}
    }
    fs::write(src, "")?;
    // What the old chat brought up is not this chat's.
    crate::archive_index::forget(agent);
    Ok(())
}

/// The chats in memory lose the values of `gone`, which are not masked for
/// long any more: a row that holds one is masked in place, and its chat saved
/// again. One chat at a time, so none waits on the others. False when a reply
/// still being written holds one: where it is taken up from counts in its
/// text, so it is left for later.
pub fn scrub(gone: &crate::secrets::Masks) -> bool {
    scrub_busy(gone).0.is_empty()
}

#[cfg(test)]
pub fn test_plant_writing(key: &str, settled: &str, pending: &str) {
    store::plant_writing(key, settled, pending);
}

#[cfg(test)]
pub fn test_finish_writing(key: &str) {
    store::finish_writing(key);
}

#[cfg(test)]
pub fn test_drop_chat(key: &str) {
    store::drop_planted(key);
}

#[cfg(test)]
pub fn test_chat_text(key: &str, idx: usize) -> Option<String> {
    store::planted_text(key, idx)
}

/// Runs once, with `DISK` held and the chats lock free, after a loaded chat's
/// rows are masked and before its save copies them. Must not wait on `DISK`.
#[cfg(test)]
static MASK_SAVE_HOOK: Mutex<Option<Box<dyn FnOnce() + Send>>> = Mutex::new(None);

#[cfg(test)]
pub fn on_mask_save(f: impl FnOnce() + Send + 'static) {
    *MASK_SAVE_HOOK.lock().unwrap_or_else(|err| err.into_inner()) = Some(Box::new(f));
}

#[cfg(test)]
pub fn clear_mask_save_hook() {
    *MASK_SAVE_HOOK.lock().unwrap_or_else(|err| err.into_inner()) = None;
}

#[cfg(test)]
fn poke_mask_save() {
    if let Some(hook) = MASK_SAVE_HOOK.lock().unwrap_or_else(|err| err.into_inner()).take() {
        hook();
    }
}

/// Row `idx` reads `text` now, and the chat is saved from there.
#[cfg(test)]
pub fn test_set_text(key: &str, idx: usize, text: &str) -> bool {
    store::with_resident(key, |chat| {
        let row = chat.messages.get_mut(idx)?;
        row.text = text.to_string();
        persist(key, chat);
        Some(())
    })
    .flatten()
    .is_some()
}

/// Row `idx` is gone. A reply still being written keeps a true index.
#[cfg(test)]
pub fn test_drop_row(key: &str, idx: usize) -> bool {
    store::with_resident(key, |chat| {
        if idx >= chat.messages.len() {
            return false;
        }
        chat.messages.remove(idx);
        if let Some(pending) = chat.pending_idx {
            if pending == idx {
                chat.pending_idx = None;
            } else if pending > idx {
                chat.pending_idx = Some(pending - 1);
            }
        }
        persist(key, chat);
        true
    })
    .unwrap_or(false)
}

/// The loaded chat's sealed result, not saved by itself.
#[cfg(test)]
pub fn test_set_sealed(key: &str, text: &str) {
    store::with_resident(key, |chat| {
        chat.sealed_result = Some(("seal".into(), text.to_string()));
    });
}

/// A secret input on row `idx`, typed as `value`.
#[cfg(test)]
pub fn test_put_secret_input(key: &str, idx: usize, value: &str) -> bool {
    let input = format!("password: {value}");
    let Ok(card) = crate::choice::card_from_cli("which", &[], &[input], None) else {
        return false;
    };
    store::with_resident(key, |chat| {
        let row = chat.messages.get_mut(idx)?;
        row.choice = Some(Box::new(card));
        persist(key, chat);
        Some(())
    })
    .flatten()
    .is_some()
}

/// The file's last line is cut into a `.redo`, as a tail save that stopped
/// after the cut. The file keeps its identity, so the next read can finish it.
#[cfg(test)]
pub fn test_cut_last_line(path: &Path) -> bool {
    let original = match fs::read(path) {
        Ok(bytes) if !bytes.is_empty() => bytes,
        _ => return false,
    };
    let at = match original[..original.len() - 1].iter().rposition(|b| *b == b'\n') {
        Some(i) => i + 1,
        None => 0,
    };
    if at >= original.len() {
        return false;
    }
    let Ok(tail) = std::str::from_utf8(&original[at..]) else {
        return false;
    };
    let log = redo_log(path, at as u64, tail);
    if fs::OpenOptions::new().write(true).open(path).and_then(|f| f.set_len(at as u64)).is_err() {
        return false;
    }
    fs::write(redo_path(path), log).is_ok()
}

/// The reply still being written gains `extra` and is finished.
#[cfg(test)]
pub fn test_extend_pending(key: &str, extra: &str) -> bool {
    store::with_resident(key, |chat| {
        let idx = chat.pending_idx?;
        let row = chat.messages.get_mut(idx)?;
        row.text.push_str(extra);
        chat.pending_idx = None;
        persist(key, chat);
        Some(())
    })
    .flatten()
    .is_some()
}

/// `scrub`, the chats whose reply is still being written, and how many places
/// were actually rewritten. A row still being written is left, and is not
/// part of that count.
pub fn scrub_busy(gone: &crate::secrets::Masks) -> (Vec<String>, u64) {
    let mut finder = gone.finder();
    let mut busy = Vec::new();
    let mut places = 0u64;
    // A chat not in memory, parked ones too, was written with its values
    // masked already.
    for key in store::loaded_keys() {
        let held = store::with_resident(&key, |chat| {
            let writing = chat.pending_idx;
            let (mut at, mut changed) = (0, false);
            let mut held = false;
            chat.messages.each_mut(|m| {
                let here = at;
                at += 1;
                let Some((masked, n)) = finder.masked_counted(m) else { return false };
                if Some(here) == writing {
                    held = true;
                    return false;
                }
                *m = masked;
                places += n;
                changed = true;
                true
            });
            if let Some((_, result)) = chat.sealed_result.as_mut() {
                places += gone.mask_counted(result);
            }
            if changed {
                persist(&key, chat);
            }
            held
        });
        if held == Some(true) {
            busy.push(key);
        }
    }
    places += store::mask_parked(gone);
    (busy, places)
}

/// What masking the chats rewrote. `files` are the transcripts whose bytes
/// changed. `busy` still have a reply being written. `failed` could not be
/// read or written. `left` were not started, because the sweep stopped.
pub struct MaskedChats {
    pub places: u64,
    pub files: Vec<PathBuf>,
    pub busy: Vec<String>,
    pub failed: Vec<String>,
    pub left: Vec<String>,
    /// A transcript no chat has open could not be read or written.
    pub skipped: u64,
}

/// Masks each chat under the same lock as its save (`DISK`). Rows are masked
/// in place and written by that save. Lines that are not rows are masked
/// after it, and only the row offsets move. A layout that does not match the
/// file is left as it is and the chat is `failed`. A cancel finishes the chat
/// already started and leaves the rest in `left`. `only` limits the pass to
/// those keys: the retry of a reply that was still being written.
pub fn mask_chats(masks: &crate::secrets::Masks, only: Option<&[String]>, stop: impl Fn() -> bool) -> MaskedChats {
    let mut out = MaskedChats {
        places: 0,
        files: Vec::new(),
        busy: Vec::new(),
        failed: Vec::new(),
        left: Vec::new(),
        skipped: 0,
    };
    if only.is_none() {
        // The channel list keeps a copy of a parked chat. It is masked, and
        // it is not a line of the file.
        let _ = store::mask_parked(masks);
    }
    let mut keys = match only {
        Some(keys) => keys.to_vec(),
        None => store::keys(),
    };
    keys.sort();
    keys.dedup();
    let mut known = HashSet::new();
    for key in &keys {
        known.insert(persist_path(key));
    }
    let mut stopped = false;
    for (at, key) in keys.iter().enumerate() {
        if stop() {
            out.left.extend(keys[at..].iter().cloned());
            stopped = true;
            break;
        }
        match mask_one(masks, key) {
            One::Places { places, path } => {
                out.places += places;
                if let Some(path) = path {
                    out.files.push(path);
                }
            }
            One::Busy { places, path } => {
                out.places += places;
                if let Some(path) = path {
                    out.files.push(path);
                }
                out.busy.push(key.clone());
            }
            One::Failed => out.failed.push(key.clone()),
            One::Skip => {}
        }
    }
    if !stopped && only.is_none() {
        let mut orphans = orphan_transcripts(&known);
        orphans.sort();
        for path in orphans {
            if stop() {
                break;
            }
            match mask_orphan(masks, &path) {
                Orphan::Places(places) if places > 0 => {
                    out.places += places;
                    out.files.push(path);
                }
                Orphan::Places(_) => {}
                Orphan::Miss => {
                    if let Some(key) = orphan_key(&path) {
                        out.failed.push(key);
                    } else {
                        out.skipped += 1;
                    }
                }
                Orphan::Skip => out.skipped += 1,
            }
        }
    }
    out
}

enum One {
    /// Masked, and the reply is done. `path` when the file bytes changed.
    Places { places: u64, path: Option<PathBuf> },
    /// The reply still being written was left in place.
    Busy { places: u64, path: Option<PathBuf> },
    Failed,
    Skip,
}

fn mask_one(masks: &crate::secrets::Masks, key: &str) -> One {
    let held = disk();
    match store::residence(key) {
        store::Residence::Absent => One::Skip,
        store::Residence::Parked => mask_parked_file(&held, masks, key),
        store::Residence::Loaded => mask_loaded(&held, masks, key),
    }
}

/// Rows masked in place, then `flush_locked`. A reply still being written is
/// left, and the chat is busy. Lines that are not rows are masked after the
/// save. When the chat knows its file, offsets that are not that file's lines
/// fail the chat before a row changes, and the file is left as it is.
fn mask_loaded(held: &DiskGuard, masks: &crate::secrets::Masks, key: &str) -> One {
    let path = persist_path(key);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => return One::Failed,
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return One::Failed,
    }
    let before = fs::read(&path).unwrap_or_default();
    let Some(masked) = store::with_resident(key, |chat| {
        if chat.disk.unread {
            return None;
        }
        // The save below writes from these offsets: a file they are not for is not touched.
        if chat.disk.known {
            let heads: HashSet<u64> = split_lines(&before).iter().map(|(at, _)| *at).collect();
            if before.len() as u64 != chat.disk.end || !chat.disk.starts.iter().all(|at| heads.contains(at)) {
                return None;
            }
        }
        let writing = chat.pending_idx;
        let mut finder = masks.finder();
        let mut row_places = 0u64;
        let mut changed = false;
        let mut at = 0usize;
        chat.messages.each_mut(|row| {
            let here = at;
            at += 1;
            let Some((masked, n)) = finder.masked_counted(row) else { return false };
            if Some(here) == writing {
                return false;
            }
            *row = masked;
            row_places += n;
            changed = true;
            true
        });
        if let Some((_, result)) = chat.sealed_result.as_mut() {
            let _ = masks.mask_counted(result);
        }
        Some((row_places, changed))
    }) else {
        return One::Skip;
    };
    let Some((row_places, changed)) = masked else { return One::Failed };
    if changed {
        mark_dirty(key, &path);
    }
    // The chats lock is free and `DISK` is held, so a test can change rows
    // before the save copies them. It must not wait on `DISK`.
    #[cfg(test)]
    poke_mask_save();
    if !flush_locked(held, key) {
        return One::Failed;
    }
    let other = match mask_other_lines(masks, key, &path) {
        Ok(n) => n,
        Err(()) => return One::Failed,
    };
    // A sealed result is not a line of the file, so it is not a place.
    let places = row_places + other;
    let after = fs::read(&path).unwrap_or_default();
    // A save of rows that were already waiting is not a mask of the file.
    let path = ((row_places > 0 && before != after) || other > 0).then_some(path);
    let busy = store::with_resident(key, |chat| match chat.pending_idx {
        Some(idx) => {
            let mut finder = masks.finder();
            chat.messages.get(idx).is_some_and(|row| finder.masked_counted(row).is_some())
        }
        None => false,
    })
    .unwrap_or(false);
    if busy {
        One::Busy { places, path }
    } else {
        One::Places { places, path }
    }
}

fn mask_parked_file(held: &DiskGuard, masks: &crate::secrets::Masks, key: &str) -> One {
    let path = persist_path(key);
    let settled = match file_settled(held, &path) {
        Ok(ready) => ready,
        Err(()) => return One::Failed,
    };
    if !settled {
        return One::Failed;
    }
    match mask_lines(masks, &path) {
        Ok((places, true)) => {
            store::forget_parked_stamp(key);
            One::Places { places, path: Some(path) }
        }
        Ok((places, false)) => One::Places { places, path: None },
        Err(()) => One::Failed,
    }
}

/// A transcript no chat has open.
enum Orphan {
    /// Masked. `0` when the file did not change.
    Places(u64),
    /// A cut save is not finished. The file is left as it is.
    Miss,
    /// The file could not be read or written.
    Skip,
}

/// A transcript no chat has open. Its lines are masked once `settle` has
/// left the file as the last save meant. A cut save that is not finished is
/// not written over.
fn mask_orphan(masks: &crate::secrets::Masks, path: &Path) -> Orphan {
    let held = disk();
    let settled = match file_settled(&held, path) {
        Ok(ready) => ready,
        Err(()) => return Orphan::Skip,
    };
    if !settled {
        return Orphan::Miss;
    }
    match mask_lines(masks, path) {
        Ok((places, true)) => Orphan::Places(places),
        Ok((_, false)) => Orphan::Places(0),
        Err(()) => Orphan::Skip,
    }
}

/// `Ok(true)` when `path` is a plain file and `settle` left it as the last
/// save meant, with no `.redo` beside it. `Ok(false)` when that save is not
/// finished: nothing is written over the file. `Err` when it is not a plain
/// file. A symlink is not opened, so `settle` does not follow it.
fn file_settled(held: &DiskGuard, path: &Path) -> Result<bool, ()> {
    let meta = fs::symlink_metadata(path).map_err(|_| ())?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(());
    }
    Ok(matches!(
        settle(held, path),
        Ok(Settled { body: Body::File { redo_left: false, .. }, .. })
    ))
}

fn orphan_key(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let stem = name.strip_suffix(".jsonl")?;
    (!stem.is_empty()).then(|| stem.to_string())
}

fn orphan_transcripts(known: &HashSet<PathBuf>) -> Vec<PathBuf> {
    let Ok(dir) = fs::read_dir(paths::transcripts_dir()) else { return Vec::new() };
    dir.flatten()
        .map(|ent| ent.path())
        .filter(|path| {
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else { return false };
            name.ends_with(".jsonl")
                && !name.ends_with(".jsonl.redo")
                && !name.ends_with(".jsonl.tmp")
                && !name.ends_with(".lock")
                && !known.contains(path)
        })
        .collect()
}

/// Lines whose start is not one of `disk.starts`, masked in the file. The
/// row offsets, the end, and whether the file ends on a newline move with
/// them. The rows, `low` and the dirty list stay. `Err` when the offsets
/// are not this file's lines: nothing is written over it.
fn mask_other_lines(masks: &crate::secrets::Masks, key: &str, path: &Path) -> Result<u64, ()> {
    let Some((known, starts, end)) = store::with_resident(key, |chat| {
        (chat.disk.known, chat.disk.starts.clone(), chat.disk.end)
    }) else {
        return Ok(0);
    };
    let original = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return Err(()),
    };
    if !layout_fits(known, &starts, end, &original) {
        return Err(());
    }
    let row_at: HashSet<u64> = starts.iter().copied().collect();
    let mut expect = starts.iter().copied();
    let mut bytes = Vec::with_capacity(original.len());
    let mut new_starts = Vec::with_capacity(starts.len());
    let mut places = 0u64;
    for (start, line) in split_lines(&original) {
        if row_at.contains(&start) {
            if expect.next() != Some(start) {
                return Err(());
            }
            new_starts.push(bytes.len() as u64);
            bytes.extend_from_slice(line);
            continue;
        }
        let body = line_body(line);
        match mask_one_line(body, masks) {
            Some((masked, n)) => {
                places += n;
                bytes.extend_from_slice(&masked);
                if line.last() == Some(&b'\n') {
                    bytes.push(b'\n');
                }
            }
            None => bytes.extend_from_slice(line),
        }
    }
    if expect.next().is_some() || new_starts.len() != starts.len() {
        return Err(());
    }
    if bytes == original {
        return Ok(0);
    }
    if !write_whole(path, &bytes) {
        return Err(());
    }
    let end = bytes.len() as u64;
    let clean_end = bytes.last().is_none_or(|b| *b == b'\n');
    store::with_resident(key, |chat| {
        chat.disk.starts = new_starts;
        chat.disk.end = end;
        chat.disk.clean_end = clean_end;
    });
    Ok(places)
}

/// The offsets still name lines of `file`. An empty layout over no file does.
/// A file shorter than `end`, or one the chat was never written as, does not.
fn layout_fits(known: bool, starts: &[u64], end: u64, file: &[u8]) -> bool {
    if starts.is_empty() && end == 0 && file.is_empty() {
        return true;
    }
    if !known || (file.len() as u64) < end {
        return false;
    }
    !starts.iter().any(|start| *start > end)
}

fn split_lines(file: &[u8]) -> Vec<(u64, &[u8])> {
    let mut out = Vec::new();
    let mut start = 0u64;
    let mut at = 0usize;
    while at < file.len() {
        if file[at] == b'\n' {
            at += 1;
            out.push((start, &file[start as usize..at]));
            start = at as u64;
        } else {
            at += 1;
        }
    }
    if start < file.len() as u64 {
        out.push((start, &file[start as usize..]));
    }
    out
}

fn line_body(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\n").unwrap_or(line)
}

/// Every line of `path`, masked. `(places, wrote)`.
fn mask_lines(masks: &crate::secrets::Masks, path: &Path) -> Result<(u64, bool), ()> {
    let meta = fs::symlink_metadata(path).map_err(|_| ())?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(());
    }
    let original = fs::read(path).map_err(|_| ())?;
    let mut bytes = Vec::with_capacity(original.len());
    let mut places = 0u64;
    for (_start, line) in split_lines(&original) {
        let body = line_body(line);
        match mask_one_line(body, masks) {
            Some((masked, n)) => {
                places += n;
                bytes.extend_from_slice(&masked);
                if line.last() == Some(&b'\n') {
                    bytes.push(b'\n');
                }
            }
            None => bytes.extend_from_slice(line),
        }
    }
    if bytes == original {
        return Ok((0, false));
    }
    if !write_whole(path, &bytes) {
        return Err(());
    }
    Ok((places, true))
}

fn mask_one_line(body: &[u8], masks: &crate::secrets::Masks) -> Option<(Vec<u8>, u64)> {
    if let Ok(text) = std::str::from_utf8(body) {
        if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(text) {
            let n = masks.redact_json_counted(&mut value);
            if n == 0 {
                return None;
            }
            return serde_json::to_vec(&value).ok().map(|bytes| (bytes, n));
        }
    }
    let needles = masks.needles();
    let forms: Vec<&[u8]> = needles.iter().map(|s| s.as_bytes()).collect();
    crate::sweep::mask_bytes(body, &forms)
}

fn write_whole(path: &Path, bytes: &[u8]) -> bool {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    if fs::write(&tmp, bytes).is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    if let Err(err) = fs::remove_file(redo_path(path)) {
        if err.kind() != std::io::ErrorKind::NotFound {
            let _ = fs::remove_file(&tmp);
            return false;
        }
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    true
}

/// Runs `f` with no save of a chat under way: those that were are out, and the
/// next waits for it.
pub fn between_saves(f: impl FnOnce()) {
    let _held = disk();
    f();
}

fn redact_secrets(m: &mut ChatMessage) {
    let Some(card) = m.choice.as_mut() else {
        return;
    };
    for q in &mut card.questions {
        for f in &mut q.fields {
            if f.secret {
                f.value.clear();
            }
        }
    }
}

/// `m` as a line of its file, its newline last, in `line`, which is cleared
/// first. The values in `masks`, taken once for a whole save with `DISK`
/// held (`secrets::drop_late` holds it too), never reach the disk
/// (docs/design/secrets.md), and a value typed into a secret field is
/// cleared. Whether either made the line other than the row
/// (`Disk::masked`); None when it does not serialize, and the row gets no
/// line.
fn line_of(m: &ChatMessage, masks: &crate::secrets::Masks, line: &mut Vec<u8>) -> Option<bool> {
    line.clear();
    if line.capacity() > LONG_LINE {
        line.shrink_to(READ_BUF);
    }
    // Only a card with an answer typed into a secret field is copied to
    // clear it.
    let cleared = holds_secret(m);
    let copy;
    let m = if cleared {
        let mut stored = m.clone();
        redact_secrets(&mut stored);
        copy = stored;
        &copy
    } else {
        m
    };
    let hid = if !masks.is_empty() {
        let mut v = serde_json::to_value(m).ok()?;
        let hid = masks.redact_json(&mut v);
        serde_json::to_writer(&mut *line, &v).ok()?;
        hid
    } else {
        serde_json::to_writer(&mut *line, m).ok()?;
        false
    };
    line.push(b'\n');
    Some(cleared || hid)
}

/// Chats whose file is behind their rows, each with the file it goes to,
/// taken when the change was made: a test's home may be another by then.
fn dirty() -> &'static (Mutex<HashMap<String, PathBuf>>, Condvar) {
    static DIRTY: OnceLock<(Mutex<HashMap<String, PathBuf>>, Condvar)> = OnceLock::new();
    DIRTY.get_or_init(|| (Mutex::new(HashMap::new()), Condvar::new()))
}

/// Held across every write, copy, read and unlink of a chat's file, so the
/// writer never puts back a file a removal just took away.
static DISK: Mutex<()> = Mutex::new(());

/// How long changes gather before the writer saves them: a turn's tool calls
/// come many a second.
const WRITE_DELAY: Duration = Duration::from_millis(200);

#[cfg(debug_assertions)]
thread_local! {
    static DISK_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `DISK`, held. Functions that need it held take one as proof.
struct DiskGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Drop for DiskGuard {
    fn drop(&mut self) {
        #[cfg(debug_assertions)]
        DISK_HELD.with(|held| held.set(false));
    }
}

/// `DISK` is not reentrant: taken again on the thread that holds it, it would
/// wait forever. Debug builds fail loudly instead.
fn disk() -> DiskGuard {
    #[cfg(debug_assertions)]
    DISK_HELD.with(|held| assert!(!held.get(), "DISK taken again on the thread that holds it"));
    let lock = DISK.lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(debug_assertions)]
    DISK_HELD.with(|held| held.set(true));
    DiskGuard { _lock: lock }
}

/// The longest a chat whose saves keep failing waits for its next try.
const SAVE_BACKOFF_MOST: Duration = Duration::from_secs(30);

/// Chats whose last save failed, and when each is tried again: twice as
/// long after each failure, from `WRITE_DELAY` up to `SAVE_BACKOFF_MOST`.
/// Tried every `WRITE_DELAY` instead, a file that cannot be written (a full
/// disk, no permission) was written over and over, five times a second, for
/// as long as it lasted. Other chats are saved as before meanwhile.
#[derive(Default)]
struct Backoff(HashMap<String, (u32, Instant)>);

impl Backoff {
    /// `key` may be tried at `now`.
    fn due(&self, key: &str, now: Instant) -> bool {
        self.0.get(key).is_none_or(|(_, at)| *at <= now)
    }

    /// When the first of `keys` may be tried.
    fn next<'k>(&self, keys: impl IntoIterator<Item = &'k String>, now: Instant) -> Option<Instant> {
        keys.into_iter().map(|key| self.0.get(key).map_or(now, |(_, at)| *at)).min()
    }

    fn saved(&mut self, key: &str) {
        self.0.remove(key);
    }

    fn failed(&mut self, key: &str, now: Instant) {
        let failures = self.0.get(key).map_or(0, |(n, _)| *n) + 1;
        let wait = WRITE_DELAY.saturating_mul(1 << failures.min(10)).min(SAVE_BACKOFF_MOST);
        self.0.insert(key.to_string(), (failures, now + wait));
    }

    /// Only chats still waiting for a save are kept: one dropped meanwhile
    /// starts afresh.
    fn keep(&mut self, dirty: &HashMap<String, PathBuf>) {
        self.0.retain(|key, _| dirty.contains_key(key));
    }
}

/// The writer thread: saves each chat whose file is behind a moment after
/// it changed, and one whose save failed later each time (`Backoff`).
/// `flush` saves them all at once, failing or not.
fn write_loop() {
    let mut backoff = Backoff::default();
    loop {
        {
            let (set, ready) = dirty();
            let mut set = set.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                let now = Instant::now();
                match backoff.next(set.keys(), now) {
                    Some(at) if at <= now => break,
                    Some(at) => set = ready.wait_timeout(set, at - now).unwrap_or_else(|e| e.into_inner()).0,
                    None => set = ready.wait(set).unwrap_or_else(|e| e.into_inner()),
                }
            }
        }
        std::thread::sleep(WRITE_DELAY);
        let keys: Vec<String> = match dirty().0.lock() {
            Ok(set) => set.keys().cloned().collect(),
            Err(_) => continue,
        };
        let now = Instant::now();
        for key in keys {
            if !backoff.due(&key, now) {
                continue;
            }
            let held = disk();
            // Looked at with DISK held, so `hold_saves`, which waits for
            // DISK, knows no save of the chat is under way once it returns.
            #[cfg(test)]
            if held_elsewhere(&key) {
                continue;
            }
            if flush_locked(&held, &key) {
                backoff.saved(&key);
            } else {
                backoff.failed(&key, Instant::now());
            }
        }
        if let Ok(set) = dirty().0.lock() {
            backoff.keep(&set);
        }
    }
}

/// `agent`'s file is to catch up with its rows. The writer thread saves it a
/// moment later, outside the chats lock. Writing the whole file here, under
/// that lock, on every tool call held every other chat and the roster up
/// for as long as a big transcript took to write, many times a second.
fn persist(agent: &str, _chat: &AgentChat) {
    static WRITER: OnceLock<()> = OnceLock::new();
    WRITER.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("crew-transcript-writer".into())
            .spawn(write_loop);
    });
    let (set, ready) = dirty();
    if let Ok(mut set) = set.lock() {
        set.insert(agent.to_string(), persist_path(agent));
        ready.notify_one();
    }
}

/// Save every chat whose file is behind, now. For the daemon on its way
/// down, and for tests that read a file.
pub fn flush() {
    // A write the writer thread has begun took its chat off the dirty list
    // already, and holds `DISK` from then until the file is out. So the list
    // is read with `DISK` held: a chat not on it then has nothing left to
    // write. Waiting for `DISK` and reading the list after letting it go
    // missed a write begun in between, and this returned with that file
    // still behind (the daemon then exited on it). Held only for the copy of
    // the keys: each save below takes it again, and reads and parks of other
    // chats go on between them.
    let keys: Vec<String> = {
        let _held = disk();
        #[cfg(test)]
        tests::before_flush_list();
        match dirty().0.lock() {
            Ok(set) => set.keys().cloned().collect(),
            Err(_) => return,
        }
    };
    for key in keys {
        let held = disk();
        #[cfg(test)]
        if held_elsewhere(&key) {
            continue;
        }
        flush_locked(&held, &key);
    }
}

/// Rewriting from a row this far up, or higher, writes the file whole,
/// through a temporary one, as cheaply as in place and safer.
fn rewrites_whole(from: usize, on_disk: usize) -> bool {
    from == 0 || (on_disk - from) * 2 > on_disk
}

/// What a save writes: the whole file, or the rows from `from` on, written
/// over the file from byte `at`.
enum Save {
    Whole(Vec<ChatMessage>),
    Tail { from: usize, at: u64, newline: bool, rows: Vec<ChatMessage> },
}

/// `chat`, put in empty because its file could not be read, and that file
/// as it reads now: the file's rows first, then the rows this run added,
/// which the save that follows writes after them.
fn take_in_reread(path: &Path, chat: &mut AgentChat, read: ReadIn) {
    let had = read.rows.len();
    eprintln!(
        "[crew] {} reads now; its {had} rows go before the {} this run added",
        path.display(),
        chat.messages.len()
    );
    let ReadIn { mut rows, disk, .. } = read;
    rows.append(&mut chat.messages.list);
    chat.messages.list = rows;
    chat.messages.touch(had);
    chat.pending_idx = chat.pending_idx.map(|idx| idx + had);
    chat.disk = disk;
}

/// `flush` for one chat, with `DISK` held. Only the rows changed since the
/// last save are copied, under the chats lock, and they are written after it
/// is let go: new rows go on the end of the file, and a row changed above
/// them is written again with everything after it. Writing the whole file on
/// every change wrote hundreds of MB a minute while bots worked.
/// `false` when the save was tried and failed.
fn flush_locked(held: &DiskGuard, key: &str) -> bool {
    let mut noted = Vec::new();
    let saved = flush_rows(held, key, &mut noted);
    // What the rows just saved bring up joins the bot's archive. A reply
    // still being written is not among them: it comes with its seal.
    if !noted.is_empty() {
        crate::archive_index::note(key, &noted);
    }
    saved
}

/// `flush_locked`, giving in `noted` the rows it saved that may bring up a
/// link or a file.
fn flush_rows(held: &DiskGuard, key: &str, noted: &mut Vec<ChatMessage>) -> bool {
    let Some(path) = dirty().0.lock().ok().and_then(|mut set| set.remove(key)) else {
        return true;
    };
    #[cfg(test)]
    tests::pause_after_take();
    // A read has the file open: what would go in place goes to a new file.
    let pinned = pinned(held, &path);
    // A chat whose file could not be read when it came in: the file is
    // tried again on each save, so one failed read (too many files open, a
    // file locked a moment) does not leave the chat unsaved all run.
    let mut reread = store::with_resident(key, |chat| chat.disk.unread)
        .unwrap_or(false)
        .then(|| read_held(held, &path, None));
    // Still unreadable, with rows this run added: they wait for the next
    // try, as a save that failed does.
    let mut stuck = false;
    let save = store::with_resident(key, |chat| {
        let mut low = chat.messages.take_low();
        if chat.disk.unread {
            match reread.take() {
                Some(Ok(read)) => {
                    take_in_reread(&path, chat, read);
                    low = chat.messages.take_low();
                }
                // Its file is the conversation; these rows are not.
                _ => {
                    stuck = !chat.messages.is_empty();
                    return None;
                }
            }
        }
        *noted = chat
            .messages
            .iter()
            .enumerate()
            .skip(low)
            .filter(|(at, m)| Some(*at) != chat.pending_idx && crate::archive_index::worth_reading(m))
            .map(|(_, m)| m.clone())
            .collect();
        let on_disk = chat.disk.starts.len();
        let from = low.min(on_disk);
        if !chat.disk.known || rewrites_whole(from, on_disk) || chat.messages.len() < on_disk {
            Some(Save::Whole(chat.messages.list.clone()))
        } else if from == on_disk && chat.messages.len() == on_disk {
            None
        } else if pinned {
            Some(Save::Whole(chat.messages.list.clone()))
        } else {
            let at = chat.disk.starts.get(from).copied().unwrap_or(chat.disk.end);
            let newline = from == on_disk && !chat.disk.clean_end;
            Some(Save::Tail { from, at, newline, rows: chat.messages.list[from..].to_vec() })
        }
    });
    // A change reads a parked chat back in first, `park` takes only a chat
    // with nothing left to save, and a read puts a chat on the list only
    // once it is in (`store::put_in`): a parked one is never on it.
    debug_assert!(save.is_some() || !store::is_parked(key), "{key} was parked with a save to make");
    if stuck {
        mark_dirty(key, &path);
        return false;
    }
    let Some(save) = save.flatten() else { return true };
    let (from, written) = match save {
        Save::Whole(rows) => (0, write_rows(&path, &rows)),
        Save::Tail { from, at, newline, rows } => (from, write_tail(&path, at, newline, &rows)),
    };
    let saved = written.is_some();
    let kept = store::with_resident(key, |chat| match written {
        Some(written) => {
            let mut layout = std::mem::take(&mut chat.disk);
            // A tail save leaves the lines above it as they were, a masked
            // one too.
            let masked = written.masked || (from > 0 && layout.masked);
            layout.starts.truncate(from);
            layout.starts.extend(written.starts);
            chat.disk = Disk { masked, ..Disk::of(layout.starts, written.end, true) };
        }
        None => {
            // Not saved: the next save writes it all again.
            chat.disk = Disk::default();
            chat.messages.low = 0;
        }
    });
    // Not saved, and the chat is still there: it waits for the next save.
    if kept.is_some() && !saved {
        if let Ok(mut set) = dirty().0.lock() {
            set.insert(key.to_string(), path);
        }
    }
    saved
}

fn forget_dirty(key: &str) {
    if let Ok(mut set) = dirty().0.lock() {
        set.remove(key);
    }
}

/// `key`'s file, at `path`, is behind its rows, which are in the map: the
/// next save writes them.
fn mark_dirty(key: &str, path: &Path) {
    if let Ok(mut set) = dirty().0.lock() {
        set.insert(key.to_string(), path.to_path_buf());
    }
}

/// `key`'s file is behind its rows: a save is asked for and not made yet.
fn is_dirty(key: &str) -> bool {
    dirty().0.lock().map_or(true, |set| set.contains_key(key))
}

/// Rows as a file's lines (`stored_lines`).
struct Lines {
    text: String,
    /// Where each row's line starts.
    starts: Vec<u64>,
    /// A line is not its row as memory holds it (`Disk::masked`).
    masked: bool,
}

/// What a save wrote: where each row's line starts, where the file ends,
/// and whether a line is not its row as memory holds it (`Disk::masked`).
struct Written {
    starts: Vec<u64>,
    end: u64,
    masked: bool,
}

/// `rows` as the file's lines (`line_of`), from byte `base`, with where
/// each one starts: what a tail save writes, twice (`write_tail`).
fn stored_lines(rows: &[ChatMessage], base: u64) -> Lines {
    let mut out = Vec::new();
    let mut starts = Vec::with_capacity(rows.len());
    let mut masked = false;
    let masks = crate::secrets::masks();
    let mut line = Vec::new();
    for m in rows {
        if let Some(hid) = line_of(m, &masks, &mut line) {
            masked |= hid;
            starts.push(base + out.len() as u64);
            out.extend_from_slice(&line);
        }
    }
    // JSON is UTF-8 throughout.
    let text = String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    Lines { text, starts, masked }
}

fn holds_secret(m: &ChatMessage) -> bool {
    m.choice.as_ref().is_some_and(|card| {
        card.questions
            .iter()
            .any(|q| q.fields.iter().any(|f| f.secret && !f.value.is_empty()))
    })
}

/// The whole file at once, through a temporary file, so a reader or a crash
/// never finds half of it. Where each row starts, and the end, once written.
fn write_rows(path: &Path, rows: &[ChatMessage]) -> Option<Written> {
    #[cfg(test)]
    if save_fails(path) {
        return None;
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let masks = crate::secrets::masks();
    let Ok(written) = fs::File::create(&tmp).and_then(|file| put_rows(file, rows, &masks)) else {
        let _ = fs::remove_file(&tmp);
        return None;
    };
    // The rows a save left half done are in the new file already: a `.redo`
    // still there when the file is replaced would be put over it. If it
    // cannot be removed, the file is left as it is.
    if let Err(err) = fs::remove_file(redo_path(path)) {
        if err.kind() != std::io::ErrorKind::NotFound {
            let _ = fs::remove_file(&tmp);
            return None;
        }
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
        return None;
    }
    Some(written)
}

/// How much of a whole save gathers before it goes to the file.
const WRITE_BUF: usize = 64 * 1024;

/// `rows` as a file's lines (`line_of`), the same bytes `stored_lines` makes,
/// written to `file` a line at a time: a 12 MB chat is never one 12 MB
/// string, only a line and the writer's buffer.
fn put_rows(file: fs::File, rows: &[ChatMessage], masks: &crate::secrets::Masks) -> std::io::Result<Written> {
    use std::io::Write;
    let mut out = std::io::BufWriter::with_capacity(WRITE_BUF, file);
    let mut starts = Vec::with_capacity(rows.len());
    let (mut end, mut masked) = (0u64, false);
    let mut line = Vec::new();
    for m in rows {
        if let Some(hid) = line_of(m, masks, &mut line) {
            masked |= hid;
            starts.push(end);
            out.write_all(&line)?;
            end += line.len() as u64;
        }
    }
    out.flush()?;
    Ok(Written { starts, end, masked })
}

/// Where the rows a tail save is about to write are kept until they are in
/// the file.
/// Which file it is, so a `.redo` is never put over another one: a whole save
/// puts a new file in its place. 0 when the system does not say.
fn file_id(path: &Path) -> u64 {
    fs::metadata(path).map(|meta| id_of(&meta)).unwrap_or(0)
}

fn id_of(meta: &fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        std::os::unix::fs::MetadataExt::ino(meta)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        0
    }
}

/// What a `.redo` holds: where the rows go, how long they are, and which file
/// they go in, then the rows.
fn redo_log(path: &Path, at: u64, out: &str) -> Vec<u8> {
    let mut log = format!("{at} {} {}\n", out.len(), file_id(path)).into_bytes();
    log.extend_from_slice(out.as_bytes());
    log
}

fn redo_path(path: &Path) -> PathBuf {
    let mut redo = path.as_os_str().to_owned();
    redo.push(".redo");
    PathBuf::from(redo)
}

/// `bytes` over the file from byte `at` on: it is cut there and they go after.
fn put_tail(path: &Path, at: u64, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut file = fs::OpenOptions::new().write(true).create(true).truncate(false).open(path)?;
    file.set_len(at)?;
    #[cfg(test)]
    if save_fails(path) {
        return Err(std::io::Error::other("a save made to fail"));
    }
    file.seek(SeekFrom::Start(at))?;
    file.write_all(bytes)
}

/// The rows from byte `at` on, written over the file from there. The file is
/// changed in place, so the new rows are first put in a file of their own,
/// `<chat>.jsonl.redo`, and the next read of the chat finishes the write if it
/// was cut short (the daemon died, the disk filled): nothing above `at` is
/// ever touched, and nothing from `at` on is lost. If the new rows cannot be
/// put away, the file is not touched at all.
fn write_tail(path: &Path, at: u64, newline: bool, rows: &[ChatMessage]) -> Option<Written> {
    use std::io::Write;
    let base = at + u64::from(newline);
    let Lines { text: mut out, starts, masked } = stored_lines(rows, base);
    if newline {
        out.insert(0, '\n');
    }
    let redo = redo_path(path);
    let log = redo_log(path, at, &out);
    let kept = fs::File::create(&redo).and_then(|mut f| {
        f.write_all(&log)?;
        f.sync_data()
    });
    if kept.is_err() {
        let _ = fs::remove_file(&redo);
        return None;
    }
    put_tail(path, at, out.as_bytes()).ok()?;
    // A `.redo` that stayed would be put over the rows saved after this one.
    // The file has them already; the save counts as failed, and the next one
    // writes the whole file, which does not go on while the `.redo` is there.
    match fs::remove_file(&redo) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => return None,
        _ => {}
    }
    let end = at + out.len() as u64;
    Some(Written { starts, end, masked })
}

/// Finish a tail save the last run did not: put the rows kept in the `.redo`
/// file where they belong. A `.redo` that was itself cut short, or is for
/// another file than this one, is dropped, and the file is as the save found
/// it. When the rows cannot be put in the file now, the `.redo` stays and the
/// chat as it is to be (the file as far as the save, and the rows) is returned,
/// or why the file could not be read for that either. The file is read whole
/// only for that: its length is enough otherwise.
fn recover_tail(held: &DiskGuard, path: &Path) -> Recovery {
    let redo = redo_path(path);
    // Only a `.redo` that is not there is none. One that is there and could
    // not be read, or a file that could not be looked at to see whether the
    // `.redo` is for it, fails the read and the `.redo` stays: taken for
    // none, the next save would put its own over the one copy of the rows
    // after the cut.
    let read = fs::read(&redo);
    #[cfg(test)]
    let read = tests::look_fails(path, LOOK_REDO).map_or(read, Err);
    let log = match redo_from(read) {
        Ok(Some(log)) => log,
        Ok(None) => return Recovery::Nothing,
        Err(err) => return Recovery::Failed(err),
    };
    #[cfg(test)]
    tests::note_whole_read();
    let parsed = (|| -> std::io::Result<Option<(u64, &[u8])>> {
        let Some((at, len, id, body)) = redo_head(&log) else { return Ok(None) };
        let meta = fs::metadata(path);
        #[cfg(test)]
        let meta = tests::look_fails(path, LOOK_FILE).map_or(meta, Err);
        // No file for it: a `.redo` left from a chat that is gone.
        let Some(meta) = redo_from(meta)? else { return Ok(None) };
        let fits = body.len() == len
            && meta.len() >= at
            && match (id, id_of(&meta)) {
                // The file the save was for.
                (id, now) if id != 0 && now != 0 => id == now,
                // The system gives no identity: what follows the cut has to be
                // what the save wrote, as far as it got.
                _ => body.starts_with(&file_from(path, at, body.len() + 1)?),
            };
        Ok(fits.then_some((at, body)))
    })();
    let parsed = match parsed {
        Ok(parsed) => parsed,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Recovery::Failed(std::io::Error::other(err)),
        Err(err) => return Recovery::Failed(err),
    };
    let mut done = Recovery::Nothing;
    if let Some((at, body)) = parsed {
        // No tail save is made on a file a read has open, so none is cut
        // short under one. Should one be there all the same, it is not put
        // in place under the read: the chat is handed on whole instead.
        let pinned = pinned(held, path);
        debug_assert!(!pinned, "a .redo beside {} while a read has it open", path.display());
        if pinned || put_tail(path, at, body).is_err() {
            // Not now: keep the `.redo`, and hand the chat on.
            return match file_head(path, at) {
                Ok(mut whole) => {
                    whole.extend_from_slice(body);
                    Recovery::Pending(whole)
                }
                // Nor that: the read fails, and the `.redo` stays for the
                // next one. Not as "no file", which would start the chat
                // afresh, and its first save would put the `.redo` away.
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Recovery::Failed(std::io::Error::other(err)),
                Err(err) => Recovery::Failed(err),
            };
        }
        done = Recovery::Done;
    }
    #[cfg(test)]
    if tests::redo_stays(path) {
        return done;
    }
    let _ = fs::remove_file(&redo);
    done
}

/// What a `look-fails` seam makes fail in `recover_tail`: the read of the
/// `.redo`, or the look at the file it is for.
#[cfg(test)]
const LOOK_REDO: u64 = 0;
#[cfg(test)]
const LOOK_FILE: u64 = 1;

/// What `recover_tail` read or looked at: `None` when it is not there.
fn redo_from<T>(read: std::io::Result<T>) -> std::io::Result<Option<T>> {
    match read {
        Ok(found) => Ok(Some(found)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// A `.redo`'s first line, and the rows after it: where the cut is, how
/// long the rows are, and the identity of the file the save was for. `None`
/// when it is not one a save wrote.
fn redo_head(log: &[u8]) -> Option<(u64, usize, u64, &[u8])> {
    let nl = log.iter().position(|b| *b == b'\n')?;
    let head = std::str::from_utf8(&log[..nl]).ok()?;
    let mut parts = head.split(' ');
    let at = parts.next()?.parse::<u64>().ok()?;
    let len = parts.next()?.parse::<usize>().ok()?;
    let id = parts.next()?.parse::<u64>().ok()?;
    Some((at, len, id, &log[nl + 1..]))
}

/// The first `at` bytes of a file, for a save that has to be handed on whole.
fn file_head(path: &Path, at: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    #[cfg(test)]
    tests::note_whole_read();
    #[cfg(test)]
    if let Some(err) = tests::head_fails(path) {
        return Err(err);
    }
    let mut head = Vec::new();
    fs::File::open(path)?.take(at).read_to_end(&mut head)?;
    if head.len() as u64 != at {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    Ok(head)
}

/// Up to `most` bytes of a file from byte `at` on.
fn file_from(path: &Path, at: u64, most: usize) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    #[cfg(test)]
    tests::note_whole_read();
    let mut file = fs::File::open(path)?;
    file.seek(SeekFrom::Start(at))?;
    let mut tail = Vec::new();
    file.take(most as u64).read_to_end(&mut tail)?;
    Ok(tail)
}

/// Saves to the paths in here fail, for tests: a tail save after it cut the
/// file, a whole save before it wrote anything.
#[cfg(test)]
fn failing_saves() -> &'static Mutex<std::collections::HashSet<PathBuf>> {
    static FAILING: OnceLock<Mutex<std::collections::HashSet<PathBuf>>> = OnceLock::new();
    FAILING.get_or_init(Default::default)
}

#[cfg(test)]
fn save_fails(path: &Path) -> bool {
    failing_saves().lock().unwrap().contains(path)
}

/// Saves to `path` fail until this is dropped.
#[cfg(test)]
pub(crate) struct FailingSaves(PathBuf);

#[cfg(test)]
impl Drop for FailingSaves {
    fn drop(&mut self) {
        failing_saves().lock().unwrap().remove(&self.0);
    }
}

#[cfg(test)]
pub(crate) fn fail_saves(path: &Path) -> FailingSaves {
    failing_saves().lock().unwrap().insert(path.to_path_buf());
    FailingSaves(path.to_path_buf())
}

/// Chats only one test thread saves, for tests that look at a chat not
/// saved yet. The writer thread saves a moment after a change, and so does
/// another test's `flush`, and a busy runner let one of them come between
/// the change and the look: the chat was saved, or a save was under way
/// (the chat off the dirty list while it tried), and the test saw it saved.
/// The holding thread's own `flush` and park still save it.
#[cfg(test)]
fn save_holds() -> &'static Mutex<HashMap<String, std::thread::ThreadId>> {
    static HELD: OnceLock<Mutex<HashMap<String, std::thread::ThreadId>>> = OnceLock::new();
    HELD.get_or_init(Default::default)
}

/// Another thread holds `key`'s saves: this one leaves it alone.
#[cfg(test)]
fn held_elsewhere(key: &str) -> bool {
    save_holds().lock().unwrap().get(key).is_some_and(|by| *by != std::thread::current().id())
}

/// Only this thread saves `key` until this is dropped.
#[cfg(test)]
struct SavesHeld(String);

#[cfg(test)]
impl Drop for SavesHeld {
    fn drop(&mut self) {
        save_holds().lock().unwrap().remove(&self.0);
    }
}

/// Hold other threads' saves off `key`, waiting out one already under way:
/// they look with DISK held, so once DISK is had here none is.
#[cfg(test)]
fn hold_saves(key: &str) -> SavesHeld {
    save_holds().lock().unwrap().insert(key.to_string(), std::thread::current().id());
    drop(disk());
    SavesHeld(key.to_string())
}

fn emit(agent: &str, message: ChatMessage) {
    let _ = crate::daemon::events().send(Event::Message {
        agent: agent.to_string(),
        message,
    });
}

fn emit_row(key: &str, message: ChatMessage) {
    emit(key, message);
}

fn emit_sealed(agent: &str, message: ChatMessage) {
    emit(agent, message.clone());
    if let Some(hook) = SEAL_HOOK.get() {
        hook(agent, &message);
    }
}

fn decode_utf8_keep_tail(buf: &[u8]) -> (String, Vec<u8>) {
    match std::str::from_utf8(buf) {
        Ok(s) => (s.to_string(), Vec::new()),
        Err(e) => {
            let valid = e.valid_up_to();
            let s = String::from_utf8_lossy(&buf[..valid]).into_owned();
            if e.error_len().is_some() {
                let rest_start = (valid + 1).min(buf.len());
                let (more, tail) = decode_utf8_keep_tail(&buf[rest_start..]);
                (format!("{s}\u{fffd}{more}"), tail)
            } else {
                (s, buf[valid..].to_vec())
            }
        }
    }
}

fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for n in chars.by_ref() {
                        if n.is_ascii_alphabetic() || n == '~' {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(n) = chars.next() {
                        if n == '\u{07}' {
                            break;
                        }
                        if n == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }
        if matches!(c, '\u{07}' | '\u{08}' | '\u{00}') {
            continue;
        }
        out.push(c);
    }
    out
}

fn normalize_text(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

fn last_inbound_text(chat: &AgentChat) -> Option<std::borrow::Cow<'_, str>> {
    chat.messages.iter().enumerate().rev().find_map(|(i, m)| {
        if chat.pending_idx == Some(i) || m.role == Role::Assistant {
            None
        } else {
            Some(m.heard())
        }
    })
}

fn is_inbound_echo(chat: &AgentChat, text: &str) -> bool {
    let inbound = last_inbound_text(chat);
    let Some(src) = inbound.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let mut any = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        any = true;
        if line != src {
            return false;
        }
    }
    any
}

fn common_prefix_bytes(a: &str, b: &str) -> usize {
    let mut len = 0;
    for (ca, cb) in a.chars().zip(b.chars()) {
        if ca != cb {
            break;
        }
        len += ca.len_utf8();
    }
    len
}

fn strip_prefix_echo(echo: &str, incoming: &str) -> String {
    if echo.is_empty() {
        return incoming.to_string();
    }
    if incoming.starts_with(echo) {
        incoming[echo.len()..].to_string()
    } else {
        incoming.to_string()
    }
}

fn consume_echo(pending: &mut String, incoming: &str) -> String {
    if pending.is_empty() {
        return incoming.to_string();
    }
    if incoming.is_empty() {
        return String::new();
    }
    let n = common_prefix_bytes(pending, incoming);
    if n == 0 || (n < pending.len() && n < incoming.len()) {
        pending.clear();
        return incoming.to_string();
    }
    if n == pending.len() {
        pending.clear();
        return incoming[n..].to_string();
    }
    pending.replace_range(..n, "");
    String::new()
}

#[cfg(test)]
mod tests {
    thread_local! {
        /// Chat files, or more of one than a line, taken into one buffer on
        /// this thread instead of read a line at a time: `file_head`,
        /// `file_from`, a `.redo` read, a save handed on whole wherever it is
        /// made or read (`Body::Unsaved`), and the file a read is handed
        /// (`reads_as`) read to its end or more than `READ_BUF` at once.
        static WHOLE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// The most room one line of a read a line at a time took on this thread.
        static LINE_ROOM: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    pub(super) fn note_whole_read() {
        WHOLE_READS.with(|n| n.set(n.get() + 1));
    }

    pub(super) fn note_line_room(room: usize) {
        LINE_ROOM.with(|most| most.set(most.get().max(room)));
    }

    /// How many chat files this thread read whole, and the most room a line
    /// took, since the last call.
    fn reads_since() -> (usize, usize) {
        (WHOLE_READS.with(|n| n.replace(0)), LINE_ROOM.with(|most| most.replace(0)))
    }

    /// What a test makes go wrong for one path, until the guard is dropped:
    /// `redo-stays`, a `.redo` `recover_tail` cannot remove; `read-fails`, a
    /// read a line at a time that fails after this many bytes; `head-fails`,
    /// a `file_head` that fails (`head_fails`); `look-fails`, a `.redo` that
    /// cannot be read or a file that cannot be looked at (`look_fails`).
    fn seams() -> &'static Mutex<HashMap<(&'static str, PathBuf), u64>> {
        static SEAMS: OnceLock<Mutex<HashMap<(&'static str, PathBuf), u64>>> = OnceLock::new();
        SEAMS.get_or_init(Default::default)
    }

    struct Seam(&'static str, PathBuf);

    impl Drop for Seam {
        fn drop(&mut self) {
            seams().lock().unwrap().remove(&(self.0, self.1.clone()));
        }
    }

    fn seam(kind: &'static str, path: &Path, value: u64) -> Seam {
        seams().lock().unwrap().insert((kind, path.to_path_buf()), value);
        Seam(kind, path.to_path_buf())
    }

    fn seam_of(kind: &'static str, path: &Path) -> Option<u64> {
        seams().lock().unwrap().get(&(kind, path.to_path_buf())).copied()
    }

    pub(super) fn redo_stays(path: &Path) -> bool {
        seam_of("redo-stays", path).is_some()
    }

    /// The error `file_head` fails with, under a `head-fails` seam: 1 for a
    /// file not found, anything else for another error.
    pub(super) fn head_fails(path: &Path) -> Option<std::io::Error> {
        seam_of("head-fails", path).map(|kind| match kind {
            1 => std::io::ErrorKind::NotFound.into(),
            _ => std::io::Error::other("a read made to fail"),
        })
    }

    /// The error `recover_tail` fails with, under a `look-fails` seam whose
    /// value is `which`: `LOOK_REDO` or `LOOK_FILE`.
    pub(super) fn look_fails(path: &Path, which: u64) -> Option<std::io::Error> {
        (seam_of("look-fails", path) == Some(which)).then(|| std::io::Error::other("a look made to fail"))
    }

    /// A chat file as a read is handed it (`reads_as`). Read to its end, or
    /// more of it at once than a read a line at a time asks for (`READ_BUF`),
    /// it counts as read whole. Under a `read-fails` seam it fails after
    /// `left` more bytes.
    struct Handed {
        read: fs::File,
        left: Option<u64>,
    }

    impl std::io::Read for Handed {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if buf.len() > READ_BUF {
                note_whole_read();
            }
            let room = match self.left {
                Some(0) => return Err(std::io::Error::other("a read made to fail")),
                Some(left) => buf.len().min(usize::try_from(left).unwrap_or(usize::MAX)),
                None => buf.len(),
            };
            let n = self.read.read(&mut buf[..room])?;
            if let Some(left) = &mut self.left {
                *left -= n as u64;
            }
            Ok(n)
        }

        // `BufReader`, `Box` and `&mut` hand these on to here.
        fn read_to_end(&mut self, buf: &mut Vec<u8>) -> std::io::Result<usize> {
            note_whole_read();
            let mut chunk = [0; 8 * 1024];
            let mut read = 0;
            loop {
                match self.read(&mut chunk) {
                    Ok(0) => return Ok(read),
                    Ok(n) => {
                        buf.extend_from_slice(&chunk[..n]);
                        read += n;
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(err) => return Err(err),
                }
            }
        }

        fn read_to_string(&mut self, buf: &mut String) -> std::io::Result<usize> {
            let mut bytes = Vec::new();
            let read = self.read_to_end(&mut bytes)?;
            buf.push_str(std::str::from_utf8(&bytes).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))?);
            Ok(read)
        }
    }

    thread_local! {
        /// Run once by `flush` on this thread, with `DISK` held, just before
        /// it reads the dirty list.
        static BEFORE_FLUSH_LIST: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
        /// How long a save on this thread waits between taking its chat off
        /// the dirty list and writing it: a writer caught mid-save.
        static PAUSE_AFTER_TAKE: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
    }

    pub(super) fn before_flush_list() {
        if let Some(hook) = BEFORE_FLUSH_LIST.with(|hook| hook.borrow_mut().take()) {
            hook();
        }
    }

    pub(super) fn pause_after_take() {
        let pause = PAUSE_AFTER_TAKE.with(|pause| pause.get());
        if !pause.is_zero() {
            std::thread::sleep(pause);
        }
    }

    /// A save the writer thread has begun when `flush` is called: it took the
    /// chat off the dirty list, and is still writing. `flush` used to read the
    /// list then, find nothing, and return with the file behind its rows. The
    /// daemon on its way down then exited on a save cut short. Now `flush`
    /// reads the list only while no save is under way, so it either saves the
    /// chat itself or waits for the one under way to end.
    #[test]
    fn a_flush_waits_for_a_save_the_writer_has_begun() {
        crate::paths::testing::with_home("flush-writer", || {
            let (key, _) = resting_chat("flushwriter", 3);
            let path = paths::transcript_path(&key);
            push_user(&key, "user", "막 쓰는 줄");
            assert!(is_dirty(&key));
            let writer = std::sync::Arc::new(Mutex::new(None::<std::thread::JoinHandle<()>>));
            let handle = writer.clone();
            let (mine, watch) = (key.clone(), key.clone());
            BEFORE_FLUSH_LIST.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    // The writer thread begins a save of the chat: it takes
                    // it off the list and is slow to write it.
                    let saving = std::thread::spawn(move || {
                        PAUSE_AFTER_TAKE.with(|pause| pause.set(Duration::from_millis(600)));
                        let held = disk();
                        flush_locked(&held, &mine);
                    });
                    *handle.lock().unwrap() = Some(saving);
                    // Until it has taken the chat, or a moment: with DISK
                    // held here it cannot begin.
                    let until = Instant::now() + Duration::from_millis(300);
                    while is_dirty(&watch) && Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }));
            });
            flush();
            let (on_disk, _) = read_rows(&path);
            assert_eq!(
                on_disk.last().map(|m| m.text.as_str()),
                Some("막 쓰는 줄"),
                "flush returned with the file behind"
            );
            writer.lock().unwrap().take().expect("the writer began").join().unwrap();
            saved_matches(&key);
            drop_agent(&key);
        });
    }

    /// `file` as a read takes it in.
    pub(super) fn reads_as(path: &Path, file: fs::File) -> Box<dyn std::io::Read> {
        Box::new(Handed { read: file, left: seam_of("read-fails", path) })
    }

    /// A read has `path` open (`Pin`).
    fn pinned_now(path: &Path) -> bool {
        reading().contains_key(path)
    }

    /// This thread holds `DISK`.
    #[cfg(debug_assertions)]
    fn disk_held_here() -> bool {
        DISK_HELD.with(|held| held.get())
    }

    /// A chat file's bytes as a read of its lines finds them.
    fn read_stored(path: &Path) -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        for_each_stored_line(path, |line| bytes.extend_from_slice(line))?;
        Ok(bytes)
    }

    fn rows(n: usize) -> Vec<ChatMessage> {
        (0..n)
            .map(|i| {
                serde_json::from_value(serde_json::json!({
                    "id": format!("m{i}"), "role": "assistant", "from": "a", "text": "", "ts": 1000 + i as u64,
                }))
                .unwrap()
            })
            .collect()
    }

    #[test]
    fn a_page_is_the_end_of_the_chat() {
        let all = rows(1000);
        assert_eq!(page_start(&all, None, 200, None, None), 800);
        // Short chats come whole.
        assert_eq!(page_start(&rows(50), None, 200, None, None), 0);
        // A window that loaded older rows keeps them; one past the end falls back.
        assert_eq!(page_start(&all, Some(600), 200, None, None), 600);
        assert_eq!(page_start(&all, Some(5000), 200, None, None), 800);
        // A later start never cuts the last `tail` rows.
        assert_eq!(page_start(&all, Some(950), 200, None, None), 800);
    }

    #[test]
    fn a_waiting_card_above_the_tail_is_named_not_loaded() {
        let mut all = rows(1000);
        all[10].secret = Some(Box::new(crate::protocol::SecretCard {
            id: "s".into(),
            fields: Vec::new(),
            login: false,
            user: None,
            scope: "bot".into(),
            group: None,
            storage: "memory".into(),
            keychain: false,
            state: crate::protocol::SecretCardState::Pending,
            short: Vec::new(),
            close_row: None,
        }));
        assert_eq!(page_start(&all, None, 200, None, None), 800);
        let waiting = waiting_before(&all, 800);
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].id, "m10");
    }

    #[test]
    fn a_page_reaches_back_for_what_it_must_show() {
        let mut all = rows(1000);
        // A row asked for by id, with some rows above it.
        assert_eq!(page_start(&all, None, 200, Some("m100"), None), 80);
        assert_eq!(page_start(&all, None, 200, Some("gone"), None), 800);
        // Unread lines older than the last page: the chat opens on the tail.
        assert_eq!(page_start(&all, None, 200, None, Some(1000 + 500)), 800);
        assert_eq!(page_start(&all, None, 200, None, Some(0)), 800);
        // A boundary already inside the last page stays in it.
        assert_eq!(page_start(&all, None, 200, None, Some(1000 + 850)), 800);
        let long = rows(5000);
        assert_eq!(page_start(&long, None, 200, None, Some(1)), 4800);
        // A card still waiting is named above the tail, not pulled into the page.
        all[30].choice = Some(serde_json::from_value(serde_json::json!({"id": "c", "questions": [], "state": "pending"})).unwrap());
        assert_eq!(page_start(&all, None, 200, None, None), 800);
        assert!(waiting_before(&all, 800).iter().any(|m| m.id == "m30"));
        all[30].choice = Some(serde_json::from_value(serde_json::json!({"id": "c", "questions": [], "state": "answered"})).unwrap());
        assert!(waiting_before(&all, 800).is_empty());
        assert_eq!(page_start(&all, None, 200, None, None), 800);
    }

    use super::*;

    #[test]
    fn picture_quotes_follow_the_rows_that_remain() {
        crate::paths::testing::with_home("picture-quotes", || {
            let key = "picquotes";
            let note = "image 10x10\n1: x=1 y=2 w=3 h=4\nmarked: /tmp/m.png";
            let sent = format!("[crew reply:p from:picture]\n/tmp/a.png\n\n{note}\n\n봐");
            let row = push_user(key, "user", &sent);
            let waiting = push_user(key, "user", &format!("[crew reply:q from:picture]\n/tmp/b.png\n\n{note}"));
            set_queued(key, &waiting.id, true);
            push_system(key, "crew", &sent, None);
            let paths = || picture_quotes(key).into_iter().map(|q| q.path).collect::<Vec<_>>();
            assert_eq!(paths(), vec!["/tmp/a.png".to_string()]);
            let edited = "image 10x10\n2: x=0 y=0 w=4 h=4\nmarked: /tmp/m2.png";
            set_line(
                key,
                &row.id,
                &format!("[crew reply:p from:picture]\n/tmp/a.png\n\n{edited}\n\n고쳤어"),
                Vec::new(),
            );
            let now = picture_quotes(key);
            assert_eq!(now.len(), 1);
            assert!(now[0].note.contains("2: x=0"), "{}", now[0].note);
            // Cancel drops the row, so the next read does not find it.
            remove_row(key, &row.id);
            assert!(picture_quotes(key).is_empty());
            let again = push_user(key, "user", &sent);
            assert_eq!(picture_quotes(key).len(), 1);
            // Retention removes the row. The scan has nothing left to read.
            cancel_expect(key);
            assert_eq!(remove_rows(key, |m| m.id == again.id).ok(), Some(1));
            assert!(picture_quotes(key).is_empty(), "kept after retention");
            push_user(key, "user", &sent);
            cancel_expect(key);
            assert!(remove_rows(key, |_| true).is_ok(), "still answering");
            assert!(picture_quotes(key).is_empty(), "kept after the chat was deleted");
            push_user("otherbot", "user", &sent);
            assert!(picture_quotes(key).is_empty());
            assert_eq!(picture_quotes("otherbot").len(), 1);
        });
    }

    /// A chat file's rows as they are on disk, read as they lie: no writer
    /// held off, no cut save finished.
    fn read_rows(path: &Path) -> (Vec<ChatMessage>, Disk) {
        fs::read(path).map(|bytes| parse_rows(&bytes)).unwrap_or_default()
    }

    /// `chats` transcripts of `rows` rows each, about 1 KB a row like a real
    /// one, loaded from their files. Their keys.
    fn big_chats(tag: &str, chats: usize, rows: usize) -> Vec<String> {
        let body = "작업한 내용을 정리했어요. ".repeat(20);
        (0..chats)
            .map(|c| {
                let key = format!("{tag}-{c}");
                let mut out = String::new();
                for i in 0..rows {
                    let (role, kind) = match i % 3 {
                        0 => ("user", serde_json::Value::Null),
                        1 => ("assistant", serde_json::Value::Null),
                        _ => ("system", serde_json::json!("tool")),
                    };
                    let row = serde_json::json!({
                        "id": format!("{key}-{i}"), "role": role, "from": "a",
                        "text": format!("{body}\n\n{i}번째 줄이에요. {body}"),
                        "ts": 1_000 + i as u64, "kind": kind,
                    });
                    out.push_str(&row.to_string());
                    out.push('\n');
                }
                let path = paths::transcript_path(&key);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, out).unwrap();
                load_agent(&key);
                key
            })
            .collect()
    }

    /// How long the channel list's read of every chat takes while `busy` of
    /// them make tool calls as fast as they can: (slowest, median) in ms, and
    /// how many tool calls went in meanwhile.
    fn roster_under_load(keys: &[String], busy: usize, rounds: usize) -> (u128, u128, usize) {
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        let stop = Arc::new(AtomicBool::new(false));
        let workers: Vec<_> = keys[..busy]
            .iter()
            .map(|key| {
                let (key, stop) = (key.clone(), stop.clone());
                std::thread::spawn(move || {
                    let mut n = 0;
                    while !stop.load(Ordering::Relaxed) {
                        push_tool(&key, Some(&format!("call-{n}")), "Bash", "cargo test");
                        n += 1;
                        // Hundreds a second per bot: far more than a CLI makes.
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    n
                })
            })
            .collect();
        let mut took = Vec::new();
        for _ in 0..rounds {
            let started = Instant::now();
            for key in keys {
                std::hint::black_box((
                    preview(key),
                    last_ts(key),
                    has_pending_choice(key),
                    pending_card_label(key),
                ));
            }
            took.push(started.elapsed().as_millis());
            std::thread::sleep(Duration::from_millis(20));
        }
        stop.store(true, Ordering::Relaxed);
        let pushed = workers.into_iter().map(|w| w.join().unwrap()).sum();
        took.sort();
        (*took.last().unwrap(), took[took.len() / 2], pushed)
    }

    /// The roster stays quick with big chats while bots work: it used to wait
    /// on each tool call writing its bot's whole file under the chats lock,
    /// and read every row of every chat on every refresh.
    #[test]
    fn the_roster_stays_quick_beside_big_busy_chats() {
        crate::paths::testing::with_home("roster", || {
            let keys = big_chats("roster", 6, 4_000);
            let (slowest, median, pushed) = roster_under_load(&keys, 3, 20);
            eprintln!("roster: slowest {slowest} ms, median {median} ms, {pushed} tool calls");
            assert!(slowest < 300, "the roster took {slowest} ms");
            assert!(pushed > 0);
        });
    }

    /// Closing cards in a big chat does not hold the roster up either: a
    /// card's answer used to write that chat's whole file under the lock.
    #[test]
    fn the_roster_stays_quick_while_cards_close_in_big_chats() {
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        crate::paths::testing::with_home("cards", || {
            let keys = big_chats("cards", 4, 4_000);
            let stop = Arc::new(AtomicBool::new(false));
            let closer = {
                let (key, stop) = (keys[0].clone(), stop.clone());
                std::thread::spawn(move || {
                    let mut n = 0;
                    while !stop.load(Ordering::Relaxed) {
                        let card: ChoiceCard = serde_json::from_value(serde_json::json!({
                            "id": "", "title": "배포할까요?", "questions": [], "state": "pending",
                        }))
                        .unwrap();
                        let row = attach_choice(&key, None, card);
                        let id = row.choice.map(|c| c.id).unwrap_or_default();
                        resolve_choice(&key, &id, &[], &[], &[], true);
                        n += 1;
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    n
                })
            };
            let mut slowest = 0;
            for _ in 0..20 {
                let started = Instant::now();
                for key in &keys {
                    std::hint::black_box((preview(key), last_ts(key), has_pending_choice(key)));
                }
                slowest = slowest.max(started.elapsed().as_millis());
                std::thread::sleep(Duration::from_millis(20));
            }
            stop.store(true, Ordering::Relaxed);
            let closed = closer.join().unwrap();
            eprintln!("roster beside cards: slowest {slowest} ms, {closed} cards closed");
            assert!(slowest < 300, "the roster took {slowest} ms");
            assert!(closed > 0);
        });
    }

    /// The roster's copy of a chat is taken again once a card put off comes
    /// back, though no row changed, and once a row changes.
    #[test]
    fn the_roster_sees_a_card_come_back_and_a_new_row() {
        crate::paths::testing::with_home("summary", || {
            let key = unique("summary");
            // Far enough off that a loaded machine still reads the card as put
            // off, and waited for by the condition, not a fixed sleep.
            let until = now_ms() + 1500;
            let row = serde_json::json!({
                "id": "card", "role": "assistant", "from": "a", "text": "", "ts": 1_000,
                "choice": {"id": "c", "title": "배포할까요?", "questions": [], "state": "pending", "snoozed_until": until},
            });
            let path = paths::transcript_path(&key);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, format!("{row}\n")).unwrap();
            load_agent(&key);
            assert!(!has_pending_choice(&key), "put off for now");
            assert_eq!(summary(&key, false).ask_title, None);
            let deadline = Instant::now() + Duration::from_secs(10);
            while !has_pending_choice(&key) {
                assert!(Instant::now() < deadline, "the card did not come back");
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(now_ms() >= until, "back before it was due");
            assert_eq!(pending_card_label(&key).as_deref(), Some("배포할까요?"));
            assert_eq!(preview(&key).as_deref(), Some("질문: 배포할까요?"));
            assert_eq!(summary(&key, true).preview.as_deref(), Some("Question: 배포할까요?"));
            push_user(&key, "user", "지금 볼게요");
            let after = summary(&key, false);
            assert_eq!(after.preview.as_deref(), Some("지금 볼게요"));
            assert!(after.last_ts > 1_000);
            drop_agent(&key);
        });
    }

    /// A poll that names the rows it holds gets no rows back until one
    /// changes; any change, an edit in place too, names them anew.
    #[test]
    fn a_page_the_asker_holds_comes_back_unchanged() {
        crate::paths::testing::with_home("page-rev", || {
            let key = unique("pagerev");
            push_user(&key, "user", "첫 줄");
            push_user(&key, "user", "둘째 줄");
            let first = messages_page(&key, None, None, 200, None, None, None).expect("a page");
            assert_eq!(first.messages.len(), 2);
            assert!(!first.unchanged);
            let again = messages_page(&key, None, None, 200, None, None, Some(&first.rev)).expect("a page");
            assert!(again.unchanged);
            assert!(again.messages.is_empty());
            assert_eq!((again.total, again.rev.as_str()), (2, first.rev.as_str()));
            // Another chat's token, or one from before, is not this one.
            let stale = messages_page(&key, None, None, 200, None, None, Some("old-1")).expect("a page");
            assert!(!stale.unchanged && stale.messages.len() == 2);
            push_user(&key, "user", "셋째 줄");
            let grown = messages_page(&key, None, None, 200, None, None, Some(&first.rev)).expect("a page");
            assert!(!grown.unchanged);
            assert_eq!(grown.messages.len(), 3);
            assert_ne!(grown.rev, first.rev);
            let id = grown.messages[0].id.clone();
            set_queued(&key, &id, true);
            let edited = messages_page(&key, None, None, 200, None, None, Some(&grown.rev)).expect("a page");
            assert!(!edited.unchanged, "an edit in place kept the old rev");
            drop_agent(&key);
        });
    }

    /// The file as read back, and the rows in memory, are the same.
    fn saved_matches(key: &str) {
        flush();
        let (on_disk, _) = read_rows(&paths::transcript_path(key));
        let held = messages(key);
        let ids = |rows: &[ChatMessage]| rows.iter().map(|m| (m.id.clone(), m.text.clone(), m.queued)).collect::<Vec<_>>();
        assert_eq!(ids(&on_disk), ids(&held));
    }

    fn inode(key: &str) -> u64 {
        crate::sys::fs::file_id(&paths::transcript_path(key)).unwrap().1
    }

    /// New rows go on the end of the file the chat already has, and a row
    /// changed near the end is written again from there: the file is not
    /// replaced. A change far up writes it whole, and it reads back the same
    /// every time.
    #[test]
    fn a_save_adds_to_the_file_and_rewrites_only_from_a_change() {
        crate::paths::testing::with_home("append-save", || {
            let key = unique("append");
            let ids: Vec<String> = (0..40).map(|i| push_user(&key, "user", &format!("줄 {i}")).id).collect();
            saved_matches(&key);
            let first = inode(&key);
            for i in 40..45 {
                push_user(&key, "user", &format!("줄 {i}"));
            }
            saved_matches(&key);
            assert_eq!(inode(&key), first, "new rows replaced the file");
            set_queued(&key, &ids[38], true);
            saved_matches(&key);
            assert_eq!(inode(&key), first, "a change near the end replaced the file");
            remove_row(&key, &ids[39]);
            saved_matches(&key);
            set_queued(&key, &ids[2], true);
            saved_matches(&key);
            assert_ne!(inode(&key), first, "a change at the top is written whole");
            // What is read back is the chat, and saves go on from it.
            load_agent(&key);
            push_user(&key, "user", "다시 읽은 뒤");
            saved_matches(&key);
            drop_agent(&key);
        });
    }

    /// A file cut short in the middle of a line, as a crash leaves it, reads
    /// as the rows before that line, and the next save starts on a line of its
    /// own.
    #[test]
    fn a_half_line_at_the_end_is_skipped_and_saves_go_on() {
        crate::paths::testing::with_home("half-line", || {
            let key = unique("halfline");
            for i in 0..3 {
                push_user(&key, "user", &format!("줄 {i}"));
            }
            flush();
            let path = paths::transcript_path(&key);
            let mut bytes = fs::read(&path).unwrap();
            bytes.extend_from_slice(br#"{"id":"cut","role":"user","te"#);
            fs::write(&path, bytes).unwrap();
            load_agent(&key);
            assert_eq!(messages(&key).len(), 3);
            push_user(&key, "user", "넷째");
            saved_matches(&key);
            assert_eq!(read_rows(&path).0.len(), 4);
            drop_agent(&key);
        });
    }

    /// Rows added, changed and removed anywhere, saved at random moments,
    /// always read back as the chat in memory.
    #[test]
    fn any_mix_of_changes_reads_back_as_the_chat() {
        crate::paths::testing::with_home("append-mix", || {
            let key = unique("mix");
            let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
            let mut next = |n: usize| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % n as u64) as usize
            };
            let mut ids: Vec<String> = Vec::new();
            for step in 0..400 {
                match next(10) {
                    0..=4 => ids.push(push_user(&key, "user", &format!("줄 {step}")).id),
                    5 | 6 if !ids.is_empty() => {
                        let at = ids.len() - 1 - next(ids.len().min(6));
                        set_queued(&key, &ids[at], step % 2 == 0);
                    }
                    7 if !ids.is_empty() => {
                        let at = next(ids.len());
                        set_queued(&key, &ids[at], step % 3 == 0);
                    }
                    8 if ids.len() > 1 => {
                        let at = next(ids.len());
                        remove_row(&key, &ids.remove(at));
                    }
                    _ => flush(),
                }
            }
            saved_matches(&key);
            load_agent(&key);
            saved_matches(&key);
            drop_agent(&key);
        });
    }

    /// After each kind of change, a restart (the chat leaves memory and is
    /// read back from the file) brings back exactly the chat that was held:
    /// a row in the middle made longer or shorter, the last row changed, a row
    /// removed from the middle, from the end and from the start.
    #[test]
    fn a_restart_reads_back_each_kind_of_change() {
        crate::paths::testing::with_home("restart-each", || {
            let key = unique("restart");
            let mut ids: Vec<String> = (0..30).map(|i| push_user(&key, "user", &format!("줄 {i}")).id).collect();
            let restart = |key: &str| {
                let held: Vec<_> = messages(key).iter().map(|m| (m.id.clone(), m.text.clone(), m.queued)).collect();
                unload_agent(key);
                assert!(not_in_memory(key), "the chat stayed in memory");
                load_agent(key);
                let back: Vec<_> = messages(key).iter().map(|m| (m.id.clone(), m.text.clone(), m.queued)).collect();
                assert_eq!(held, back);
            };
            restart(&key);
            set_text(&key, &ids[15], &"길게 ".repeat(50));
            restart(&key);
            set_text(&key, &ids[27], "짧게");
            restart(&key);
            set_text(&key, &ids[29], &"끝 줄을 바꿈 ".repeat(20));
            restart(&key);
            remove_row(&key, &ids.remove(12));
            restart(&key);
            remove_row(&key, &ids.pop().unwrap());
            restart(&key);
            remove_row(&key, &ids.remove(0));
            restart(&key);
            // Saves go on from what was read back, and the file holds one line per row.
            push_user(&key, "user", "재시작 뒤 새 줄");
            set_queued(&key, &ids[ids.len() - 2], true);
            restart(&key);
            saved_matches(&key);
            let file = fs::read_to_string(paths::transcript_path(&key)).unwrap();
            assert_eq!(file.lines().count(), messages(&key).len());
            drop_agent(&key);
        });
    }

    /// A tail save the daemon did not finish, whether it died with the rows
    /// only in the `.redo` file, with the file cut and half written, or with
    /// the file done and the `.redo` not yet removed, is finished by the next
    /// read: the chat comes back with the new rows and nothing above them lost.
    #[test]
    fn a_tail_save_cut_short_is_finished_by_the_next_read() {
        crate::paths::testing::with_home("redo-cut", || {
            let key = unique("redo");
            let ids: Vec<String> = (0..30).map(|i| push_user(&key, "user", &format!("줄 {i}"))).map(|m| m.id).collect();
            flush();
            let path = paths::transcript_path(&key);
            let redo = redo_path(&path);
            let before = read_rows(&path);
            let (rows, layout) = before;
            // The save that is cut: row 28 changes, and rows 28 and 29 are to be written from there.
            set_queued(&key, &ids[28], true);
            let mut want = rows.clone();
            want[28].queued = true;
            let at = layout.starts[28];
            let out = stored_lines(&want[28..], at).text;
            let original = fs::read(&path).unwrap();
            let cases: [(&str, Vec<u8>); 3] = [
                // Died after the file was cut, before any new row went in.
                ("cut", original[..at as usize].to_vec()),
                // Died in the middle of the first new line.
                ("half", [&original[..at as usize], &out.as_bytes()[..out.len() / 2]].concat()),
                // Died after the file was done, before the .redo was removed.
                ("done", [&original[..at as usize], out.as_bytes()].concat()),
            ];
            for (name, file) in cases {
                unload_agent(&key);
                fs::write(&path, &file).unwrap();
                fs::write(&redo, redo_log(&path, at, &out)).unwrap();
                load_agent(&key);
                let back = messages(&key);
                assert_eq!(back.len(), 30, "{name}");
                assert!(back[28].queued && !back[27].queued, "{name}");
                assert_eq!(back.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids, "{name}");
                assert!(!redo.exists(), "{name}: the .redo stayed");
                saved_matches(&key);
            }
            // A .redo that was itself cut short is dropped, and the file is as it was.
            unload_agent(&key);
            let intact = fs::read(&path).unwrap();
            let log = redo_log(&path, at, &out);
            fs::write(&redo, &log[..log.len() - 5]).unwrap();
            load_agent(&key);
            assert_eq!(fs::read(&path).unwrap(), intact);
            assert!(!redo.exists());
            assert_eq!(messages(&key).len(), 30);
            drop_agent(&key);
        });
    }

    /// A whole save puts a stale `.redo` away: it must not be put over the new
    /// file by a later read.
    #[test]
    fn a_whole_save_leaves_no_redo_behind() {
        crate::paths::testing::with_home("redo-stale", || {
            let key = unique("redostale");
            for i in 0..10 {
                push_user(&key, "user", &format!("줄 {i}"));
            }
            flush();
            let path = paths::transcript_path(&key);
            fs::write(redo_path(&path), "0 3\nabc").unwrap();
            let first = messages(&key)[0].id.clone();
            set_queued(&key, &first, true);
            saved_matches(&key);
            assert!(!redo_path(&path).exists());
            load_agent(&key);
            assert_eq!(messages(&key).len(), 10);
            drop_agent(&key);
        });
    }

    /// A reader that takes the writer's turn never sees a file half written:
    /// every read is whole lines that parse, while rows near the end are
    /// changed and added over and over.
    #[test]
    fn a_read_during_saves_never_sees_half_a_row() {
        crate::paths::testing::with_home("read-during", || {
            let key = unique("readduring");
            let ids: Vec<String> = (0..60).map(|i| push_user(&key, "user", &format!("줄 {i} {}", "가".repeat(200)))).map(|m| m.id).collect();
            flush();
            let path = paths::transcript_path(&key);
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let reader = {
                let (path, stop) = (path.clone(), stop.clone());
                std::thread::spawn(move || {
                    let mut reads = 0;
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        let bytes = read_stored(&path).unwrap();
                        assert!(bytes.is_empty() || bytes.ends_with(b"\n"), "a read ended in half a line");
                        for line in bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
                            serde_json::from_slice::<ChatMessage>(line).expect("a half row");
                        }
                        reads += 1;
                    }
                    reads
                })
            };
            for step in 0..300 {
                if step % 3 == 0 {
                    push_user(&key, "user", &format!("新 {step}"));
                } else {
                    set_text(&key, &ids[58 + step % 2], &format!("바꿈 {step} {}", "나".repeat(50 + step)));
                }
                flush();
            }
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            assert!(reader.join().unwrap() > 0);
            saved_matches(&key);
            drop_agent(&key);
        });
    }

    /// The log of a tail save over `path` from row `from` on, with `rows`
    /// as they are to be, as `write_tail` keeps it.
    fn tail_log(path: &Path, at: u64, rows: &[ChatMessage]) -> (Vec<u8>, String) {
        let out = stored_lines(rows, at).text;
        (redo_log(path, at, &out), out)
    }

    /// A `.redo` left over from a save is never put over a file that a whole
    /// save has written since: the rows after it would sit at other offsets.
    #[test]
    fn an_old_redo_is_not_put_over_a_file_written_whole_since() {
        crate::paths::testing::with_home("redo-old", || {
            let key = unique("redoold");
            let ids: Vec<String> = (0..30).map(|i| push_user(&key, "user", &format!("줄 {i}"))).map(|m| m.id).collect();
            flush();
            let path = paths::transcript_path(&key);
            let (rows, layout) = read_rows(&path);
            let mut changed = rows.clone();
            changed[28].queued = true;
            let (old_log, _) = tail_log(&path, layout.starts[28], &changed[28..]);
            // A whole save moves every row after the first.
            set_text(&key, &ids[0], &"길게 ".repeat(40));
            flush();
            unload_agent(&key);
            assert_ne!(read_rows(&path).1.starts[28], layout.starts[28]);
            let file = fs::read(&path).unwrap();
            fs::write(redo_path(&path), &old_log).unwrap();
            load_agent(&key);
            assert_eq!(fs::read(&path).unwrap(), file, "an old .redo changed the file");
            assert_eq!(messages(&key).len(), 30);
            assert!(!messages(&key)[28].queued);
            assert!(!redo_path(&path).exists());
            drop_agent(&key);
        });
    }

    /// A whole save that cannot put the `.redo` away does not replace the
    /// file: an old `.redo` is never left beside a newer file.
    #[test]
    fn a_whole_save_that_cannot_remove_the_redo_fails() {
        crate::paths::testing::with_home("redo-stuck", || {
            let key = unique("redostuck");
            let ids: Vec<String> = (0..10).map(|i| push_user(&key, "user", &format!("줄 {i}"))).map(|m| m.id).collect();
            flush();
            let path = paths::transcript_path(&key);
            let first = inode(&key);
            // Not a file: removing it fails.
            fs::create_dir_all(redo_path(&path).join("held")).unwrap();
            set_text(&key, &ids[0], "바뀐 첫 줄");
            flush();
            assert_eq!(inode(&key), first, "the file was replaced beside a .redo");
            assert_eq!(messages(&key)[0].text, "바뀐 첫 줄");
            fs::remove_dir_all(redo_path(&path)).unwrap();
            flush();
            saved_matches(&key);
            assert_ne!(inode(&key), first);
            drop_agent(&key);
        });
    }

    /// A save that cannot be finished when the chat is read leaves the chat
    /// whole in memory, not cut at the save, and the next save does not write
    /// over the `.redo` that still holds the rows.
    #[cfg(unix)]
    #[test]
    fn a_save_that_cannot_be_finished_is_read_from_the_redo() {
        use std::os::unix::fs::PermissionsExt;
        crate::paths::testing::with_home("redo-unfinished", || {
            let key = unique("redounfinished");
            let ids: Vec<String> = (0..30).map(|i| push_user(&key, "user", &format!("줄 {i}"))).map(|m| m.id).collect();
            flush();
            let path = paths::transcript_path(&key);
            let (rows, layout) = read_rows(&path);
            let mut want = rows.clone();
            want[28].queued = true;
            let at = layout.starts[28];
            let original = fs::read(&path).unwrap();
            let redo = redo_path(&path);
            // The daemon died with the file cut, and the file cannot be written now.
            unload_agent(&key);
            fs::write(&path, &original[..at as usize]).unwrap();
            let (log, _) = tail_log(&path, at, &want[28..]);
            fs::write(&redo, &log).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
            load_agent(&key);
            let back = messages(&key);
            assert_eq!(back.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids, "rows were lost");
            assert!(back[28].queued);
            // What a reader of the file sees is the chat too.
            let seen = read_stored(&path).unwrap();
            assert_eq!(seen.split(|b| *b == b'\n').filter(|l| !l.is_empty()).count(), 30);
            // Saves go on: the file is written whole, and the .redo goes with it.
            push_user(&key, "user", "그 뒤 새 줄");
            flush();
            saved_matches(&key);
            assert_eq!(read_rows(&path).0.len(), 31);
            assert!(!redo.exists());
            drop_agent(&key);
        });
    }

    /// The same, when the whole save cannot be written either: the `.redo` is
    /// left as it was, and the rows are kept in memory until a save works.
    #[cfg(unix)]
    #[test]
    fn a_failed_save_after_an_unfinished_one_keeps_the_redo() {
        use std::os::unix::fs::PermissionsExt;
        crate::paths::testing::with_home("redo-twice", || {
            let key = unique("redotwice");
            for i in 0..30 {
                push_user(&key, "user", &format!("줄 {i}"));
            }
            flush();
            let path = paths::transcript_path(&key);
            let (rows, layout) = read_rows(&path);
            let mut want = rows.clone();
            want[28].queued = true;
            let at = layout.starts[28];
            let original = fs::read(&path).unwrap();
            let redo = redo_path(&path);
            unload_agent(&key);
            fs::write(&path, &original[..at as usize]).unwrap();
            let (log, _) = tail_log(&path, at, &want[28..]);
            fs::write(&redo, &log).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
            // No room for a whole save either: its temporary file cannot be made.
            let mut tmp = path.as_os_str().to_owned();
            tmp.push(".tmp");
            fs::create_dir_all(PathBuf::from(&tmp)).unwrap();
            load_agent(&key);
            push_user(&key, "user", "새 줄");
            flush();
            assert_eq!(fs::read(&redo).unwrap(), log, "the .redo was written over");
            assert_eq!(messages(&key).len(), 31);
            let seen = read_stored(&path).unwrap();
            assert_eq!(seen.split(|b| *b == b'\n').filter(|l| !l.is_empty()).count(), 30);
            fs::remove_dir_all(PathBuf::from(&tmp)).unwrap();
            flush();
            saved_matches(&key);
            assert_eq!(read_rows(&path).0.len(), 31);
            assert!(!redo.exists());
            drop_agent(&key);
        });
    }

    /// What a save costs beside a big chat: a new row added a hundred times,
    /// each saved, against writing the whole file once. Run with
    /// `cargo test --release save_bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn save_bench() {
        crate::paths::testing::with_home("save-bench", || {
            let key = unique("savebench");
            let text = "가".repeat(400);
            for i in 0..10_000 {
                push_user(&key, "user", &format!("{i} {text}"));
            }
            flush();
            let path = paths::transcript_path(&key);
            let size = fs::metadata(&path).unwrap().len();
            let rows = messages(&key);
            let started = Instant::now();
            let _ = write_rows(&path, &rows);
            let whole = started.elapsed();
            load_agent(&key);
            let started = Instant::now();
            for i in 0..100 {
                push_user(&key, "user", &format!("새 줄 {i}"));
                flush();
            }
            let tails = started.elapsed();
            let grew = fs::metadata(&path).unwrap().len() - size;
            eprintln!(
                "file {:.1} MB; whole write {:?}; 100 saves of a new row {:?} ({:?} each), {} bytes written in all (was {:.0} MB)",
                size as f64 / 1e6,
                whole,
                tails,
                tails / 100,
                grew,
                size as f64 * 100.0 / 1e6,
            );
            saved_matches(&key);
            drop_agent(&key);
        });
    }

    /// A chat removed before the writer got to it stays removed: the writer
    /// does not put its file back.
    #[test]
    fn a_removed_chat_is_not_written_back() {
        crate::paths::testing::with_home("unwritten", || {
            let key = unique("unwritten");
            push_user(&key, "user", "곧 지울 봇");
            let path = paths::transcript_path(&key);
            drop_agent(&key);
            std::thread::sleep(WRITE_DELAY * 3);
            flush();
            assert!(!path.exists(), "the writer wrote a removed chat back");
            // One that stays is written within a moment, whole.
            push_user(&key, "user", "새 봇");
            std::thread::sleep(WRITE_DELAY * 3);
            let saved = fs::read_to_string(&path).unwrap_or_default();
            assert_eq!(saved.lines().count(), 1, "{saved}");
            drop_agent(&key);
        });
    }

    /// The real size: `cargo test --release roster_bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn roster_bench() {
        crate::paths::testing::with_home("rbench", || {
            let keys = big_chats("rbench", 8, 10_000);
            let (slowest, median, pushed) = roster_under_load(&keys, 4, 30);
            eprintln!("roster bench: slowest {slowest} ms, median {median} ms, {pushed} tool calls");
        });
    }

    fn file_lines(key: &str) -> Vec<String> {
        fs::read_to_string(paths::transcript_path(key))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }

    fn rows_on_disk(key: &str) -> Vec<ChatMessage> {
        file_lines(key).iter().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    fn not_in_memory(key: &str) -> bool {
        store::with_resident(key, |_| ()).is_none()
    }

    fn a_card(q: &str) -> ChoiceCard {
        crate::choice::card_from_cli(q, &["A".to_string(), "B".to_string()], &[], None).unwrap()
    }

    fn a_secret_card() -> crate::protocol::SecretCard {
        crate::protocol::SecretCard {
            id: String::new(),
            fields: vec![crate::protocol::SecretField {
                name: "TOKEN".into(),
                about: None,
                domains: Vec::new(),
            }],
            login: false,
            user: None,
            scope: "bot".into(),
            group: None,
            storage: "memory".into(),
            keychain: false,
            state: crate::protocol::SecretCardState::Pending,
            short: Vec::new(),
            close_row: None,
        }
    }

    fn a_secret_event() -> crate::protocol::SecretEvent {
        crate::protocol::SecretEvent {
            kind: "saved".into(),
            names: vec!["TOKEN".into()],
            site: None,
            user: None,
            scope: Some("all".into()),
            keychain: false,
            at: 1,
            detail: None,
            masked: None,
            reason: None,
            reason_text: None,
            uses: Vec::new(),
        }
    }

    /// A chat put away with `n` rows: on disk, not in memory.
    fn put_away(tag: &str, n: usize) -> (String, Vec<String>) {
        let key = unique(tag);
        for i in 0..n {
            push_user(&key, "user", &format!("줄 {i}"));
        }
        unload_agent(&key);
        let lines = file_lines(&key);
        assert_eq!(lines.len(), n);
        assert!(not_in_memory(&key));
        (key, lines)
    }

    /// Every way a row is added to a chat, by name: each adds one row.
    fn row_adds() -> Vec<(&'static str, fn(&str))> {
        vec![
            ("push_user", |k| {
                push_user(k, "user", "새 줄");
            }),
            ("push_user_as", |k| {
                push_user_as(k, "user", "새 줄", Some("u-client-1"));
            }),
            ("push_system", |k| {
                push_system(k, "crew", "새 줄", None);
            }),
            ("push_notice", |k| {
                push_notice(k, "to:pm", "새 줄", None);
            }),
            ("push_answer", |k| {
                push_answer(k, "A");
            }),
            ("push_routine", |k| {
                push_routine(k, "아침", "새 줄");
            }),
            ("push_crew_line", |k| {
                push_crew_line(k, "새 줄", MessageKind::Received);
            }),
            ("push_tool", |k| {
                push_tool(k, Some("call-1"), "Bash", "ls");
            }),
            ("push_subagent", |k| {
                push_subagent(k, "sub-1", "sub:helper", "보고");
            }),
            ("push_file", |k| {
                push_file(k, "/tmp/a.txt");
            }),
            ("push_handoff", |k| {
                push_handoff(k, "bot-x", "끝났어요");
            }),
            ("push_progress", |k| {
                push_progress(k, "bot-x", "하는 중");
            }),
            ("push_remote_reply", |k| {
                push_remote_reply(k, k, "답", None);
            }),
            ("push_remote_tell", |k| {
                push_remote_tell(k, "repc", "물음", None);
            }),
            ("push_crew_note", |k| {
                push_crew_note(k, "메모");
            }),
            ("attach_choice", |k| {
                attach_choice(k, None, a_card("어느 쪽?"));
            }),
            ("attach_choice with a call", |k| {
                attach_choice(k, Some("call-9"), a_card("어느 쪽?"));
            }),
            ("attach_secret", |k| {
                attach_secret(k, a_secret_card());
            }),
            ("push_secret_event", |k| {
                push_secret_event(k, a_secret_event());
            }),
            ("set_peer, then a turn", |k| {
                set_peer(k, Some("bot-x".into()));
                begin_turn(k);
                on_assistant_delta(k, "답이에요");
                end_turn(k);
            }),
            ("begin_turn", |k| {
                begin_turn(k);
                on_assistant_delta(k, "답이에요");
                end_turn(k);
            }),
        ]
    }

    /// A row added to a chat that is not in memory goes after the rows in its
    /// file. Every way in used to start an empty chat and save it over them.
    #[test]
    fn a_row_for_a_chat_not_in_memory_goes_after_its_file() {
        crate::paths::testing::with_home("put-away-add", || {
            for (what, add) in row_adds() {
                let (key, before) = put_away("put-away-add", 3);
                add(&key);
                assert_eq!(messages(&key).len(), 4, "{what}: the chat in memory");
                flush();
                let after = file_lines(&key);
                assert_eq!(after.len(), 4, "{what}: {after:?}");
                assert_eq!(after[..3], before[..], "{what}: the rows on disk changed");
                drop_agent(&key);
            }
            // A copy's rows go first, above the ones in the file.
            let src = unique("put-away-src");
            push_user(&src, "user", "원본 줄");
            let (dst, before) = put_away("put-away-add", 3);
            copy_chat(&src, &dst);
            assert_eq!(messages(&dst).len(), 4, "copy_chat: the chat in memory");
            flush();
            let after = file_lines(&dst);
            assert_eq!(after.len(), 4, "copy_chat: {after:?}");
            assert_eq!(after[1..], before[..], "copy_chat: the rows on disk changed");
            drop_agent(&src);
            drop_agent(&dst);
        });
    }

    /// A change to a row of a chat that is not in memory lands, in memory and
    /// in its file. It used to do nothing.
    #[test]
    fn a_change_to_a_chat_not_in_memory_lands() {
        crate::paths::testing::with_home("put-away-change", || {
            let key = unique("put-away-change");
            let text = push_user(&key, "user", "원래").id;
            let kind = push_system(&key, "crew", "원래", None).id;
            let gone = push_user(&key, "user", "지울 줄").id;
            let queued = push_user(&key, "user", "기다림").id;
            let tool = push_tool(&key, None, "Bash", "ls").id;
            let card = attach_choice(&key, None, a_card("하나?"));
            let other = attach_choice(&key, None, a_card("둘?"));
            let event = push_secret_event(&key, a_secret_event()).id;
            let other_id = other.choice.as_ref().unwrap().id.clone();
            let mut closed = card.choice.as_deref().cloned().unwrap();
            closed.state = ChoiceState::Closed;

            let changes: Vec<Box<dyn Fn()>> = vec![
                Box::new(|| set_text(&key, &text, "고친 말")),
                Box::new(|| set_kind_text(&key, &kind, MessageKind::Compact, "접음")),
                Box::new(|| remove_row(&key, &gone)),
                Box::new(|| set_queued(&key, &queued, true)),
                Box::new(|| set_approval(&key, &tool, ApprovalState::Pending)),
                Box::new(|| set_choice(&key, &card.id, closed.clone())),
                Box::new(|| {
                    assert!(close_choice_by_bot(&key, &other_id, "됐어요").is_some());
                }),
                Box::new(|| {
                    assert!(update_secret_event(&key, &event, |ev| ev.kind = "used".into()));
                }),
            ];
            for change in &changes {
                unload_agent(&key);
                assert!(not_in_memory(&key));
                change();
            }
            flush();
            for rows in [messages(&key), rows_on_disk(&key)] {
                let row = |id: &str| rows.iter().find(|m| m.id == id).cloned();
                assert_eq!(row(&text).unwrap().text, "고친 말");
                let k = row(&kind).unwrap();
                assert_eq!((k.kind, k.text.as_str()), (Some(MessageKind::Compact), "접음"));
                assert!(row(&gone).is_none());
                assert!(row(&queued).unwrap().queued);
                assert_eq!(row(&tool).unwrap().approval, Some(ApprovalState::Pending));
                assert_eq!(row(&card.id).unwrap().choice.unwrap().state, ChoiceState::Closed);
                let other = row(&other.id).unwrap().choice.unwrap();
                assert_eq!(other.state, ChoiceState::Closed);
                assert!(other.closed_by_bot.is_some());
                assert_eq!(row(&event).unwrap().secret_event.unwrap().kind, "used");
            }
            drop_agent(&key);
        });
    }

    /// Asking about a chat that has no rows anywhere does not make one.
    #[test]
    fn a_question_about_an_unknown_chat_makes_none() {
        crate::paths::testing::with_home("unknown-chat", || {
            let key = unique("unknown-chat");
            assert!(messages(&key).is_empty());
            assert_eq!(messages_page(&key, None, None, 50, None, None, None).expect("a page").total, 0);
            assert!(find_last(&key, |m| Some(m.id.clone())).is_none());
            assert_eq!(summary(&key, false), Summary::default());
            assert!(!has_pending_choice(&key));
            set_text(&key, "x", "y");
            set_queued(&key, "x", true);
            assert!(close_choice_by_bot(&key, "x", "why").is_none());
            ensure_loaded(&key);
            assert!(not_in_memory(&key));
            assert!(!paths::transcript_path(&key).exists());
        });
    }

    /// A read of a chat not in memory reads its file and leaves it there.
    #[test]
    fn a_read_of_a_chat_not_in_memory_does_not_load_it() {
        crate::paths::testing::with_home("read-put-away", || {
            let (key, _) = put_away("read-put-away", 2);
            assert_eq!(messages(&key).len(), 2);
            assert_eq!(last_rows(&key, 1)[0].text, "줄 1");
            assert_eq!(find_last(&key, |m| Some(m.text.clone())).as_deref(), Some("줄 1"));
            assert!(not_in_memory(&key));
            // A page is where the window keeps polling: that one loads it.
            assert_eq!(messages_page(&key, None, None, 50, None, None, None).expect("a page").total, 2);
            assert!(!not_in_memory(&key));
            drop_agent(&key);
        });
    }

    /// `DISK` taken again on the thread that holds it fails loudly in a debug
    /// build, instead of waiting forever.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "DISK taken again")]
    fn disk_taken_twice_on_one_thread_panics() {
        let _held = disk();
        let _again = disk();
    }

    /// Putting away a chat that is not in memory writes nothing: its file is
    /// the chat, and an empty one must not go over it.
    #[test]
    fn an_unload_of_a_chat_not_in_memory_writes_nothing() {
        crate::paths::testing::with_home("unload-away", || {
            let (key, before) = put_away("unload-away", 2);
            let first = inode(&key);
            unload_agent(&key);
            flush();
            assert_eq!(file_lines(&key), before);
            assert_eq!(inode(&key), first, "the file was written again");
            assert!(not_in_memory(&key));
            drop_agent(&key);
        });
    }

    /// A chat file that is there but cannot be read is not taken for no
    /// file: a row for that chat does not get saved over the conversation.
    #[cfg(unix)]
    #[test]
    fn a_row_for_a_chat_whose_file_cannot_be_read_does_not_go_over_it() {
        use std::os::unix::fs::PermissionsExt;
        crate::paths::testing::with_home("unread-file", || {
            let (key, before) = put_away("unread-file", 3);
            let path = paths::transcript_path(&key);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
            if fs::read(&path).is_ok() {
                // Root reads anything: nothing to show.
                fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
                drop_agent(&key);
                return;
            }
            push_user(&key, "user", "새 줄");
            flush();
            unload_agent(&key);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            assert_eq!(file_lines(&key), before, "the file was saved over");
            drop_agent(&key);
        });
    }

    /// A card in a chat not in memory is answered where the readers find it:
    /// `close_pending_choices` closes the cards it names, in the file too.
    #[test]
    fn a_card_in_a_chat_not_in_memory_is_closed_where_it_was_found() {
        crate::paths::testing::with_home("put-away-card", || {
            let key = unique("put-away-card");
            push_user(&key, "user", "질문해 줘");
            let card = attach_choice(&key, None, a_card("어느 쪽?"));
            let id = card.choice.as_ref().unwrap().id.clone();
            flush();
            unload_agent(&key);
            assert!(not_in_memory(&key));
            assert_eq!(close_pending_choices(&key), vec![id.clone()]);
            flush();
            let state = |rows: Vec<ChatMessage>| {
                rows.into_iter()
                    .find_map(|m| m.choice.filter(|c| c.id == id))
                    .map(|c| c.state)
            };
            assert_ne!(state(messages(&key)), Some(ChoiceState::Pending));
            assert_ne!(state(read_rows(&paths::transcript_path(&key)).0), Some(ChoiceState::Pending));
            drop_agent(&key);
        });
    }

    /// A chat not in memory whose last tail save was cut short, with the rows
    /// it was writing in the `.redo` file, is read whole: by a look, which
    /// still leaves it out of memory, and by a change, which reads it in. The
    /// save is finished first, as a load finishes it.
    #[test]
    fn a_chat_not_in_memory_with_a_cut_tail_save_is_read_whole() {
        crate::paths::testing::with_home("redo-put-away", || {
            let key = unique("redoaway");
            let ids: Vec<String> = (0..30).map(|i| push_user(&key, "user", &format!("줄 {i}")).id).collect();
            flush();
            let path = paths::transcript_path(&key);
            let redo = redo_path(&path);
            let (rows, layout) = read_rows(&path);
            // The save that was cut: row 28 changed, and rows 28 and 29 were
            // to be written from there.
            let mut want = rows;
            want[28].queued = true;
            let at = layout.starts[28];
            let out = stored_lines(&want[28..], at).text;
            let original = fs::read(&path).unwrap();
            let cases: [(&str, Vec<u8>); 2] = [
                // Died after the file was cut, before any new row went in.
                ("cut", original[..at as usize].to_vec()),
                // Died in the middle of the first new line.
                ("half", [&original[..at as usize], &out.as_bytes()[..out.len() / 2]].concat()),
            ];
            let same = |rows: &[ChatMessage], name: &str| {
                assert_eq!(rows.iter().take(30).map(|m| m.id.clone()).collect::<Vec<_>>(), ids, "{name}");
                assert!(rows[28].queued && !rows[27].queued, "{name}");
            };
            for (name, file) in cases {
                let cut = || {
                    unload_agent(&key);
                    fs::write(&path, &file).unwrap();
                    // Named for the file as it is now: the unload wrote it anew.
                    fs::write(&redo, redo_log(&path, at, &out)).unwrap();
                    assert!(not_in_memory(&key));
                };

                // A look.
                cut();
                let seen = messages(&key);
                assert_eq!(seen.len(), 30, "{name}: a look");
                same(&seen, name);
                assert!(not_in_memory(&key), "{name}: a look kept the chat");
                assert!(!redo.exists(), "{name}: a look left the .redo");
                same(&read_rows(&path).0, name);

                // A row added.
                cut();
                push_user(&key, "user", "새 줄");
                let held = messages(&key);
                assert_eq!(held.len(), 31, "{name}: a row added");
                same(&held, name);
                saved_matches(&key);

                // A row changed.
                cut();
                set_text(&key, &ids[5], "고친 말");
                let held = messages(&key);
                assert_eq!(held.len(), 30, "{name}: a row changed");
                assert_eq!(held[5].text, "고친 말", "{name}");
                same(&held, name);
                saved_matches(&key);
                assert!(!redo.exists(), "{name}: the .redo stayed");
            }
            drop_agent(&key);
        });
    }

    const PARKED: Option<store::SlotKind> = Some(store::SlotKind::Parked);
    const LOADED: Option<store::SlotKind> = Some(store::SlotKind::Loaded);

    fn slot_of(key: &str) -> Option<store::SlotKind> {
        store::slot_of(key)
    }

    /// Rows compared whole: every field, as the file would hold them.
    fn as_json(rows: &[ChatMessage]) -> Vec<serde_json::Value> {
        rows.iter().map(|m| serde_json::to_value(m).unwrap()).collect()
    }

    /// A chat of `n` lines the user wrote, saved, with no turn on: one that
    /// parks. Its row ids.
    fn resting_chat(tag: &str, n: usize) -> (String, Vec<String>) {
        let key = unique(tag);
        let ids = (0..n).map(|i| push_user(&key, "user", &format!("줄 {i}")).id).collect();
        // A user's line expects a turn, and none comes here.
        cancel_expect(&key);
        flush();
        (key, ids)
    }

    fn park_now(key: &str) {
        assert_eq!(park(key, Duration::ZERO), Ok(()), "{key} did not park");
        assert_eq!(slot_of(key), PARKED);
    }

    fn page_of(key: &str, known: Option<&str>) -> Page {
        messages_page(key, None, None, 200, None, None, known).expect("a page")
    }

    /// The rows from the one a cut tail save was writing on, as the cases of
    /// `a_tail_save_cut_short_is_finished_by_the_next_read`: the file as it
    /// was, the `.redo` that changes row `at` to `text`, and where that row
    /// starts.
    fn cut_save(key: &str, at: usize, text: &str) -> (Vec<u8>, Vec<u8>, usize, String) {
        let path = paths::transcript_path(key);
        let original = fs::read(&path).unwrap();
        let (mut want, layout) = read_rows(&path);
        want[at].text = text.to_string();
        let from = layout.starts[at];
        let out = stored_lines(&want[at..], from).text;
        // Named for the file as it is: the callers write it in place.
        let log = redo_log(&path, from, &out);
        (original, log, from as usize, out)
    }

    /// A parked chat answers the channel list from what it kept, in both
    /// languages, without being read in. Read back in, it is the chat it was:
    /// the rows, the rev a window holds (its poll is `unchanged`), the turn
    /// count and the last result. A turn thread that ends late after that
    /// does not close the next turn.
    #[test]
    fn a_parked_chat_comes_back_as_it_left() {
        crate::paths::testing::with_home("park-back", || {
            let (key, _) = resting_chat("parkback", 3);
            begin_turn(&key);
            on_assistant_delta(&key, "살펴볼게요. ");
            push_tool(&key, Some("c1"), "Bash", "ls");
            on_assistant_delta(&key, "다 됐어요.");
            end_turn(&key);
            let reply = find_last(&key, |m| (m.role == Role::Assistant).then(|| m.id.clone())).unwrap();
            assert_eq!(sealed_result(&key, &reply).as_deref(), Some("다 됐어요."));
            let gen = store::with_resident(&key, |c| c.turn_gen).unwrap();
            let rows = as_json(&messages(&key));
            let page = page_of(&key, None);
            let (ko, en) = (summary(&key, false), summary(&key, true));
            assert!(ko.preview.is_some() && ko.last_ts > 0);
            park_now(&key);

            // The channel list, and what a handoff asks, without reading it in.
            assert_eq!(summary(&key, false), ko);
            assert_eq!(summary(&key, true), en);
            assert_eq!(preview(&key), ko.preview);
            assert_eq!(last_ts(&key), ko.last_ts);
            assert!(!has_pending_choice(&key));
            assert_eq!(pending_card_label(&key), None);
            assert_eq!(sealed_result(&key, &reply).as_deref(), Some("다 됐어요."));
            assert_eq!(slot_of(&key), PARKED);
            assert_eq!(store::reloads_of(&key), 0);

            // Back: the same rows, under the rev the window holds.
            let again = page_of(&key, Some(&page.rev));
            assert!(again.unchanged, "the rev was not taken back");
            assert_eq!(again.total, rows.len());
            assert_eq!(slot_of(&key), LOADED);
            assert_eq!(store::reloads_of(&key), 1);
            assert_eq!(as_json(&messages(&key)), rows);
            assert_eq!(store::with_resident(&key, |c| c.turn_gen), Some(gen));
            assert_eq!(sealed_result(&key, &reply).as_deref(), Some("다 됐어요."));
            assert_eq!((summary(&key, false), summary(&key, true)), (ko, en));

            // A turn thread from before the park ends late: the next turn goes on.
            park_now(&key);
            let next = begin_turn(&key);
            assert_eq!(next, gen + 1);
            on_assistant_delta(&key, "새 답");
            end_turn_gen(&key, Some(gen));
            assert!(pending_message_id(&key).is_some(), "an old turn closed the new one");
            end_turn_gen(&key, Some(next));
            assert!(pending_message_id(&key).is_none());
            drop_agent(&key);
        });
    }

    /// Every look at a parked chat's rows reads its file and leaves it
    /// parked, and what has nothing to do in a chat with no turn and no card
    /// waiting does not read it in either.
    #[test]
    fn a_look_at_a_parked_chat_leaves_it_parked() {
        crate::paths::testing::with_home("park-look", || {
            let key = unique("parklook");
            let said = push_user(&key, "user", "안녕").id;
            begin_turn(&key);
            on_assistant_delta(&key, "반가워요");
            end_turn(&key);
            let secret = attach_secret(&key, a_secret_card());
            let mut saved = secret.secret.as_deref().cloned().unwrap();
            saved.state = crate::protocol::SecretCardState::Saved;
            set_secret(&key, &secret.id, saved);
            let card = attach_choice(&key, None, a_card("어느 쪽?"));
            let card_id = card.choice.as_ref().unwrap().id.clone();
            resolve_choice(&key, &card_id, &[], &[], &[], true);
            cancel_expect(&key);
            flush();
            let rows = as_json(&messages(&key));
            park_now(&key);

            let last = rows.last().unwrap()["id"].as_str().unwrap().to_string();
            assert_eq!(find_last(&key, |m| Some(m.id.clone())), Some(last));
            assert!(any_row(&key, |m| m.id == said));
            assert_eq!(last_rows(&key, 2).len(), 2);
            assert_eq!(text_of(&key, &said).as_deref(), Some("안녕"));
            assert!(is_user_line(&key, &said));
            assert_eq!(last_reply_text(&key).as_deref(), Some("반가워요"));
            assert!(secret_by_message(&key, &secret.id).is_some());
            assert!(choice_by_message(&key, &card.id).is_some());
            assert!(pending_approval(&key).is_none());
            assert!(pending_choices(&key).is_empty());
            assert!(recap(&key).is_some_and(|r| r.contains("반가워요")));
            assert!(said_since(&key, 0));
            assert_eq!(as_json(&messages(&key)), rows);
            let mut seen = Vec::new();
            for_each_message(|k, m| {
                if k == key {
                    seen.push(serde_json::to_value(m).unwrap());
                }
            });
            assert_eq!(seen, rows);
            // Nothing to do in a parked chat, so nothing read in.
            ensure_loaded(&key);
            assert_eq!(set_peer(&key, None), None);
            assert!(close_choice_by_bot(&key, &card_id, "됐어요").is_none());
            assert!(pending_card_title(&key).is_none());
            assert!(!has_pending_question(&key, "어느 쪽?"));
            assert!(pending_message_id(&key).is_none());
            cancel_expect(&key);
            drop_pending_approval(&key);
            end_turn_gen(&key, Some(1));
            end_turn(&key);
            seal_agent(&key);
            maybe_seal_all();
            assert_eq!(slot_of(&key), PARKED);
            assert_eq!(store::reloads_of(&key), 0);
            drop_agent(&key);
        });
    }

    /// A row added to a parked chat goes after the rows in its file, by every
    /// way in: read back in first, the new row is a tail save, so the file
    /// is the same file with one more line.
    #[test]
    fn a_row_for_a_parked_chat_goes_after_its_file() {
        crate::paths::testing::with_home("park-add", || {
            for (what, add) in row_adds() {
                let (key, _) = resting_chat("parkadd", 3);
                park_now(&key);
                let before = file_lines(&key);
                let file = inode(&key);
                add(&key);
                assert_eq!(slot_of(&key), LOADED, "{what}");
                assert_eq!(messages(&key).len(), 4, "{what}: the chat in memory");
                flush();
                let after = file_lines(&key);
                assert_eq!(after.len(), 4, "{what}: {after:?}");
                assert_eq!(after[..3], before[..], "{what}: the rows on disk changed");
                assert_eq!(inode(&key), file, "{what}: the file was written whole");
                drop_agent(&key);
            }
            // A copy's rows go first, above the ones in the file.
            let src = unique("park-src");
            push_user(&src, "user", "원본 줄");
            let (dst, _) = resting_chat("parkadd", 3);
            park_now(&dst);
            let before = file_lines(&dst);
            copy_chat(&src, &dst);
            flush();
            let after = file_lines(&dst);
            assert_eq!(after.len(), 4, "copy_chat: {after:?}");
            assert_eq!(after[1..], before[..], "copy_chat: the rows on disk changed");
            drop_agent(&src);
            drop_agent(&dst);
        });
    }

    /// A change to a row of a parked chat lands, in memory and in its file,
    /// and the chat is the same read again after a restart.
    #[test]
    fn a_change_to_a_parked_chat_lands() {
        crate::paths::testing::with_home("park-change", || {
            let key = unique("parkchange");
            let text = push_user(&key, "user", "원래").id;
            let kind = push_system(&key, "crew", "원래", None).id;
            let gone = push_user(&key, "user", "지울 줄").id;
            let queued = push_user(&key, "user", "기다림").id;
            let tool = push_tool(&key, None, "Bash", "ls").id;
            let card = attach_choice(&key, None, a_card("하나?"));
            let card_id = card.choice.as_ref().unwrap().id.clone();
            resolve_choice(&key, &card_id, &[], &[], &[], true);
            let event = push_secret_event(&key, a_secret_event()).id;
            cancel_expect(&key);
            let mut retitled = *choice_by_message(&key, &card.id).unwrap().choice.unwrap();
            retitled.title = Some("다시 붙인 제목".into());

            let changes: Vec<(&str, Box<dyn Fn()>)> = vec![
                ("set_text", Box::new(|| set_text(&key, &text, "고친 말"))),
                ("set_kind_text", Box::new(|| set_kind_text(&key, &kind, MessageKind::Compact, "접음"))),
                ("remove_row", Box::new(|| remove_row(&key, &gone))),
                ("set_choice", Box::new(|| set_choice(&key, &card.id, retitled.clone()))),
                ("update_secret_event", Box::new(|| {
                    assert!(update_secret_event(&key, &event, |ev| ev.kind = "used".into()));
                })),
                ("set_approval", Box::new(|| set_approval(&key, &tool, ApprovalState::Denied))),
                // Last: a line waits now, and the chat stays in memory.
                ("set_queued", Box::new(|| set_queued(&key, &queued, true))),
            ];
            for (what, change) in &changes {
                park_now(&key);
                change();
                assert_eq!(slot_of(&key), LOADED, "{what}");
            }
            assert_eq!(park(&key, Duration::ZERO), Err(Busy::Waiting));

            // The same in memory, in the file, and read back after a restart.
            flush();
            let held = as_json(&messages(&key));
            assert_eq!(held, as_json(&read_rows(&paths::transcript_path(&key)).0));
            unload_agent(&key);
            load_agent(&key);
            assert_eq!(as_json(&messages(&key)), held);
            let rows = messages(&key);
            let row = |id: &str| rows.iter().find(|m| m.id == id).cloned();
            assert_eq!(row(&text).unwrap().text, "고친 말");
            let k = row(&kind).unwrap();
            assert_eq!((k.kind, k.text.as_str()), (Some(MessageKind::Compact), "접음"));
            assert!(row(&gone).is_none());
            assert!(row(&queued).unwrap().queued);
            assert_eq!(row(&tool).unwrap().approval, Some(ApprovalState::Denied));
            assert_eq!(row(&card.id).unwrap().choice.unwrap().title.as_deref(), Some("다시 붙인 제목"));
            assert_eq!(row(&event).unwrap().secret_event.unwrap().kind, "used");
            drop_agent(&key);
        });
    }

    /// A parked chat whose file cannot be read when a change comes stays
    /// parked: the change is dropped, loudly, after a few tries, and no empty
    /// chat is put over it, to keep this run's rows from its file. A page of
    /// it is an error, not an empty chat. Once the file reads again, the next
    /// change reads it in and lands after its rows, a later one lands too,
    /// and the chat parks again.
    #[cfg(unix)]
    #[test]
    fn a_parked_chat_whose_file_cannot_be_read_stays_parked() {
        use std::os::unix::fs::PermissionsExt;
        crate::paths::testing::with_home("park-unread", || {
            let (key, ids) = resting_chat("parkunread", 3);
            let page = page_of(&key, None);
            park_now(&key);
            let path = paths::transcript_path(&key);
            let before = file_lines(&key);
            let mode = |m| fs::set_permissions(&path, fs::Permissions::from_mode(m)).unwrap();
            mode(0o000);
            if fs::read(&path).is_ok() {
                // Root reads anything: nothing to show.
                mode(0o644);
                drop_agent(&key);
                return;
            }
            let lost = push_user(&key, "user", "못 들어간 줄");
            set_text(&key, &ids[0], "못 고친 말");
            load_agent(&key);
            ensure_loaded(&key);
            assert_eq!(slot_of(&key), PARKED, "a chat not read was put over the parked one");
            assert!(!is_dirty(&key));
            let unread = messages_page(&key, None, None, 200, None, None, Some(&page.rev));
            assert!(unread.is_err(), "{unread:?}");
            flush();
            mode(0o644);
            assert_eq!(file_lines(&key), before, "the file changed");

            // The read that failed may have been anywhere: the rows come anew.
            let back = page_of(&key, Some(&page.rev));
            assert!(!back.unchanged);
            assert_eq!(back.messages.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids);
            let landed = push_user(&key, "user", "들어간 줄");
            assert_eq!(slot_of(&key), LOADED);
            flush();
            let after = file_lines(&key);
            assert_eq!(after.len(), 4, "{after:?}");
            assert_eq!(after[..3], before[..], "the rows on disk changed");
            let rows = messages(&key);
            assert_eq!(rows.last().map(|m| m.id.clone()), Some(landed.id));
            assert!(rows.iter().all(|m| m.id != lost.id && m.text != "못 고친 말"));

            let later = push_user(&key, "user", "그다음 줄");
            cancel_expect(&key);
            flush();
            assert_eq!(rows_on_disk(&key).last().map(|m| m.id.clone()), Some(later.id));
            saved_matches(&key);
            park_now(&key);
            drop_agent(&key);
        });
    }

    /// A save that clears a value typed into a secret field leaves a file
    /// that is not the rows in memory, and a tail save after it leaves that
    /// line as it is. A parked chat read back in from that file takes a new
    /// rev, so a window that holds the value is sent the rows the daemon
    /// holds now. Read in, memory is the file: the next park keeps the rev.
    #[test]
    fn a_parked_chat_saved_with_a_secret_hidden_comes_back_with_a_new_rev() {
        crate::paths::testing::with_home("park-masked", || {
            let (key, _) = resting_chat("parkmasked", 2);
            let mut card = a_card("암호는?");
            card.state = ChoiceState::Answered;
            card.questions[0].fields.push(crate::protocol::ChoiceField {
                id: "pw".into(),
                label: "암호".into(),
                value: "hunter2".into(),
                secret: true,
                spec: Default::default(),
            });
            let row = attach_choice(&key, None, card).id;
            flush();
            push_user(&key, "user", "고마워");
            cancel_expect(&key);
            flush();
            let typed = |page: &Page| {
                let m = page.messages.iter().find(|m| m.id == row).unwrap();
                m.choice.as_ref().unwrap().questions[0].fields[0].value.clone()
            };
            let page = page_of(&key, None);
            assert_eq!(typed(&page), "hunter2");
            park_now(&key);

            let back = page_of(&key, Some(&page.rev));
            assert!(!back.unchanged, "the window keeps a value the daemon no longer holds");
            assert_ne!(back.rev, page.rev);
            assert_eq!(typed(&back), "");
            park_now(&key);
            assert!(page_of(&key, Some(&back.rev)).unchanged);
            drop_agent(&key);
        });
    }

    /// `ensure_loaded`, which a remote's chat gets on every frame, does not
    /// count as someone at a loaded chat, and leaves a parked one parked. A
    /// page does count.
    #[test]
    fn ensure_loaded_does_not_keep_a_chat_from_parking() {
        crate::paths::testing::with_home("park-ensure", || {
            let idle = Duration::from_secs(1);
            let (key, _) = resting_chat("parkensure", 2);
            std::thread::sleep(idle + Duration::from_millis(50));
            ensure_loaded(&key);
            assert_eq!(park(&key, idle), Ok(()));
            ensure_loaded(&key);
            assert_eq!(slot_of(&key), PARKED);
            page_of(&key, None);
            assert_eq!(park(&key, idle), Err(Busy::Recent));
            drop_agent(&key);
        });
    }

    /// What the channel list and the daemon's checks read does not count as
    /// someone at a chat: the summary, a look at its rows, a search. A page,
    /// a new row, a change to one and a turn that ends do.
    #[test]
    fn only_a_real_use_keeps_a_chat_from_parking() {
        crate::paths::testing::with_home("park-touch", || {
            let idle = Duration::from_secs(1);
            let rest = || std::thread::sleep(idle + Duration::from_millis(50));
            let (key, ids) = resting_chat("parktouch", 3);
            rest();
            summary(&key, false);
            summary(&key, true);
            preview(&key);
            last_ts(&key);
            has_pending_choice(&key);
            pending_card_label(&key);
            find_last(&key, |m| Some(m.id.clone()));
            messages(&key);
            text_of(&key, &ids[0]);
            for_each_message(|_, _| ());
            ensure_loaded(&key);
            assert_eq!(park(&key, idle), Ok(()), "a look kept it in memory");

            let uses: Vec<(&str, Box<dyn Fn(&str) + '_>)> = vec![
                ("a page", Box::new(|k| drop(page_of(k, None)))),
                ("a new row", Box::new(|k| drop(push_crew_note(k, "메모")))),
                ("a change", Box::new(|k| set_text(k, &ids[1], "고침"))),
            ];
            for (what, used) in uses {
                // Read in now, and nobody at it since.
                page_of(&key, None);
                rest();
                used(&key);
                assert_eq!(park(&key, idle), Err(Busy::Recent), "{what}");
                flush();
                rest();
                assert_eq!(park(&key, idle), Ok(()), "{what}");
            }

            // A turn that ends: its reply is read soon.
            begin_turn(&key);
            on_assistant_delta(&key, "답");
            rest();
            end_turn(&key);
            flush();
            assert_eq!(park(&key, idle), Err(Busy::Recent), "a turn that ended");
            drop_agent(&key);
        });
    }

    /// `park_idle` counts what it parked, not a chat parked by another
    /// caller between its look and its park. The read back in is counted.
    #[test]
    fn park_idle_counts_only_what_it_parked() {
        crate::paths::testing::with_home("park-count", || {
            let (first, _) = resting_chat("parkcount", 2);
            let (second, _) = resting_chat("parkcount", 2);
            let ours = |key: &str| key == first || key == second;
            // `first` is parked by somebody else as this round comes to it.
            let parked = park_idle(Duration::ZERO, |key| {
                if key == first {
                    park(key, Duration::ZERO).unwrap();
                }
                ours(key)
            });
            assert_eq!(parked, 1);
            assert_eq!((slot_of(&first), slot_of(&second)), (PARKED, PARKED));
            assert_eq!(park_idle(Duration::ZERO, ours), 0);

            let before = reloads();
            page_of(&first, None);
            assert!(reloads() > before);
            assert_eq!(store::reloads_of(&first), 1);
            let (loaded, held) = chat_counts();
            assert!(loaded >= 1 && held >= 1, "{loaded} in memory, {held} parked");
            drop_agent(&first);
            drop_agent(&second);
        });
    }

    /// A `.redo` that cannot be finished and leaves a parked chat no rows:
    /// the change finds none, the chat stays parked, and nothing is put on
    /// the dirty list for a chat that is not in memory.
    #[cfg_attr(windows, ignore = "windows port: redo handling reads differently")]
    #[test]
    fn an_unfinished_redo_with_no_rows_leaves_a_parked_chat_off_the_dirty_list() {
        crate::paths::testing::with_home("park-redo-empty", || {
            let (key, ids) = resting_chat("parkredoempty", 2);
            park_now(&key);
            let path = paths::transcript_path(&key);
            fs::write(redo_path(&path), redo_log(&path, 0, "")).unwrap();
            let fails = fail_saves(&path);
            set_text(&key, &ids[0], "고친 말");
            assert_eq!(slot_of(&key), PARKED);
            assert!(!is_dirty(&key));
            assert!(redo_path(&path).exists());
            // A parked chat on the dirty list fails an assert here.
            flush();
            drop(fails);
            drop_agent(&key);
        });
    }

    /// A cut save that can be neither finished (its file cannot be written)
    /// nor handed on (the file's start cannot be read either) fails the
    /// read, as a file that cannot be opened does, and the `.redo` keeps its
    /// rows: a chat not in memory comes up empty and is not saved, a parked
    /// one stays parked, and a look gives no rows. The cut file is never
    /// taken for the whole chat, so no save puts its own `.redo` over that
    /// one. Once the file can be written, the next read finishes the save,
    /// and the next save of the chat that came up empty puts its rows after.
    /// A file not found is no exception: it is not taken for a new chat.
    #[test]
    fn a_cut_save_that_can_be_neither_finished_nor_read_keeps_its_redo() {
        crate::paths::testing::with_home("redo-head-fails", || {
            for (name, kind) in [("an error", 0), ("not found", 1)] {
                let (key, ids) = resting_chat("redoheadfails", 10);
                let path = paths::transcript_path(&key);
                let redo = redo_path(&path);
                // Put away first: putting it away writes a new file, and the
                // `.redo` names the file it is for.
                unload_agent(&key);
                let (original, log, at, _) = cut_save(&key, 8, "되살린 줄");
                let cut = || {
                    fs::write(&path, &original[..at]).unwrap();
                    fs::write(&redo, &log).unwrap();
                };
                let both_fail = || (fail_saves(&path), seam("head-fails", &path, kind));
                let kept = |what: &str| {
                    assert_eq!(fs::read(&redo).ok().as_ref(), Some(&log), "{name}, {what}: the .redo was written over");
                    assert_eq!(fs::read(&path).unwrap(), &original[..at], "{name}, {what}: the file was written");
                };
                let finished = |what: &str| {
                    let back = messages(&key);
                    assert_eq!(back.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids, "{name}, {what}");
                    assert_eq!(back[8].text, "되살린 줄", "{name}, {what}");
                    assert!(!redo.exists(), "{name}, {what}: the .redo stayed");
                    saved_matches(&key);
                };

                // Not in memory: read in empty, and never saved.
                cut();
                {
                    let _fail = both_fail();
                    load_agent(&key);
                    assert!(messages(&key).is_empty(), "{name}: the cut file was read as the chat");
                    push_notice(&key, "user", "그 뒤 새 줄", None);
                    flush();
                }
                kept("not in memory");
                // It reads now: the save finishes the cut one, and this run's
                // row goes after it.
                load_agent(&key);
                let back = messages(&key);
                assert_eq!(back.len(), ids.len() + 1, "{name}: this run's row was lost");
                assert_eq!(back.last().unwrap().text, "그 뒤 새 줄", "{name}");
                assert_eq!(back[..ids.len()].iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids, "{name}");
                assert_eq!(back[8].text, "되살린 줄", "{name}");
                assert!(!redo.exists(), "{name}: the .redo stayed");
                saved_matches(&key);

                // Parked: it stays parked, a change is dropped, a look gives
                // nothing, and a page is an error.
                park_now(&key);
                cut();
                {
                    let _fail = both_fail();
                    push_notice(&key, "user", "못 들어간 줄", None);
                    set_text(&key, &ids[0], "못 고친 말");
                    assert!(messages(&key).is_empty(), "{name}: a look read the cut file");
                    assert!(for_each_stored_line(&path, |_| {}).is_err(), "{name}: the lines of the cut file");
                    assert!(messages_page(&key, None, None, 200, None, None, None).is_err(), "{name}: a page");
                    assert_eq!(slot_of(&key), PARKED, "{name}");
                    assert!(!is_dirty(&key), "{name}");
                    flush();
                }
                kept("parked");
                finished("parked");
                drop_agent(&key);
            }
        });
    }

    /// A chat with a turn on, something waiting on the user, or someone at
    /// it lately is not parked, and is left as it was. Changes not saved yet
    /// are no reason: the park saves them first. A card whose answer waits
    /// in the bot's queue is none either: the storage card reads it from the
    /// file.
    #[test]
    fn a_busy_chat_stays_loaded() {
        crate::paths::testing::with_home("park-busy", || {
            assert_eq!(park(&unique("parkabsent"), Duration::ZERO), Err(Busy::Absent));
            let card = |json: serde_json::Value| -> ChoiceCard { serde_json::from_value(json).unwrap() };
            let later = now_ms() + 3_600_000;
            type Make = Box<dyn Fn(&str, &[String])>;
            let cases: Vec<(&str, Result<(), Busy>, Make)> = vec![
                ("a reply being written", Err(Busy::Turn), Box::new(|k, _| {
                    begin_turn(k);
                    on_assistant_delta(k, "쓰는 중");
                })),
                ("a turn expected", Err(Busy::Turn), Box::new(|k, _| {
                    push_user(k, "user", "해 줘");
                })),
                ("a bot asked for it", Err(Busy::Turn), Box::new(|k, _| {
                    set_peer(k, Some("bot-x".into()));
                })),
                ("an echo armed", Err(Busy::Turn), Box::new(|k, _| expect_echo(k, "안녕?"))),
                ("a queued line", Err(Busy::Waiting), Box::new(|k, ids| set_queued(k, &ids[1], true))),
                ("a question", Err(Busy::Waiting), Box::new(|k, _| {
                    attach_choice(k, None, a_card("어느 쪽?"));
                })),
                ("a question put off", Err(Busy::Waiting), Box::new(move |k, ids| {
                    set_choice(k, &ids[1], card(serde_json::json!({
                        "id": "c", "questions": [], "state": "pending", "snoozed_until": later,
                    })));
                })),
                ("a question handed on", Err(Busy::Waiting), Box::new(move |k, ids| {
                    set_choice(k, &ids[1], card(serde_json::json!({
                        "id": "c", "questions": [], "state": "pending", "handed_to": "bot-x",
                    })));
                })),
                ("an answer held back", Err(Busy::Waiting), Box::new(move |k, ids| {
                    set_choice(k, &ids[1], card(serde_json::json!({
                        "id": "c", "questions": [], "state": "answered", "delivery": "held",
                    })));
                })),
                ("an approval", Err(Busy::Waiting), Box::new(|k, ids| set_approval(k, &ids[1], ApprovalState::Pending))),
                ("a secret asked for", Err(Busy::Waiting), Box::new(|k, _| {
                    attach_secret(k, a_secret_card());
                })),
                ("an answer queued for the bot", Ok(()), Box::new(move |k, ids| {
                    set_choice(k, &ids[1], card(serde_json::json!({
                        "id": "c", "questions": [], "state": "answered", "delivery": "queued",
                    })));
                })),
                ("a row not saved yet", Ok(()), Box::new(|k, _| {
                    push_notice(k, "to:pm", "보냄", None);
                })),
            ];
            for (what, want, make) in cases {
                let (key, ids) = resting_chat("parkbusy", 3);
                make(&key, &ids);
                let held = as_json(&messages(&key));
                assert_eq!(park(&key, Duration::ZERO), want, "{what}");
                if want.is_ok() {
                    assert_eq!(slot_of(&key), PARKED, "{what}");
                    assert_eq!(as_json(&read_rows(&paths::transcript_path(&key)).0), held, "{what}: not saved");
                } else {
                    assert_eq!(slot_of(&key), LOADED, "{what}");
                    assert_eq!(as_json(&messages(&key)), held, "{what}: the chat changed");
                }
                drop_agent(&key);
            }

            // Someone was at it within the time asked for.
            let (key, _) = resting_chat("parkbusy", 3);
            assert_eq!(park(&key, Duration::from_secs(3600)), Err(Busy::Recent));
            assert_eq!(slot_of(&key), LOADED);
            drop_agent(&key);

            // A change with no save asked for: saved by the park.
            let (key, _) = resting_chat("parkbusy", 3);
            push_notice(&key, "crew", "앞의 말", None);
            flush();
            store::with_resident(&key, |chat| chat.messages.last_mut().unwrap().text = "바꾼 말".into());
            assert!(!is_dirty(&key));
            park_now(&key);
            let on_disk = read_rows(&paths::transcript_path(&key)).0;
            assert_eq!(on_disk.last().unwrap().text, "바꾼 말");
            drop_agent(&key);
        });
    }

    /// Park leaves a `.redo` alone, and the file with it. One beside a saved
    /// chat (a remove that failed after a save, or a read-in that could not
    /// finish it) is refused as unsettled, as is a change made to the file
    /// from outside. A save that failed, which leaves a `.redo` and the file
    /// cut, is refused as unsaved. Once the writer's next save, a whole one,
    /// puts the `.redo` away, the chat parks, and reads back as it was.
    #[test]
    fn park_refuses_while_a_redo_waits() {
        use std::io::Write;
        crate::paths::testing::with_home("park-redo", || {
            let (key, ids) = resting_chat("parkredo", 10);
            let path = paths::transcript_path(&key);
            let redo = redo_path(&path);
            let bytes = fs::read(&path).unwrap();

            fs::write(&redo, "0 3\nabc").unwrap();
            assert_eq!(park(&key, Duration::ZERO), Err(Busy::Unsettled));
            assert_eq!(slot_of(&key), LOADED);
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert_eq!(fs::read(&redo).unwrap(), b"0 3\nabc");
            fs::remove_file(&redo).unwrap();

            fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"{}\n").unwrap();
            assert_eq!(park(&key, Duration::ZERO), Err(Busy::Unsettled));
            assert_eq!(slot_of(&key), LOADED);
            fs::write(&path, &bytes).unwrap();

            {
                // The writer, or another test's flush, would try the failing
                // save too, and while it tried, the chat was off the dirty list.
                let _saves = hold_saves(&key);
                let _failing = fail_saves(&path);
                set_text(&key, &ids[8], "끝에서 둘째 줄을 고침");
                let held = as_json(&messages(&key));
                assert_eq!(park(&key, Duration::ZERO), Err(Busy::Unsaved));
                assert!(redo.exists(), "the failed save left no .redo");
                assert!(is_dirty(&key));
                assert_eq!(slot_of(&key), LOADED);
                assert_eq!(as_json(&messages(&key)), held);
            }
            let held = as_json(&messages(&key));
            flush();
            assert!(!redo.exists(), "the whole save left the .redo");
            park_now(&key);
            assert_eq!(as_json(&messages(&key)), held);
            assert_eq!(as_json(&page_of(&key, None).messages), held);
            drop_agent(&key);
        });
    }

    /// A parked chat whose file got a cut tail save and its `.redo` meanwhile
    /// (as if the daemon died while saving it) is read back in with the save
    /// finished, under a new rev: the file is not the one it left. A `.redo`
    /// that was itself cut short is dropped, the file is as it was, and so is
    /// the rev.
    #[test]
    fn a_parked_chat_with_a_stale_redo_reloads_what_the_redo_finishes() {
        crate::paths::testing::with_home("park-stale-redo", || {
            let (key, ids) = resting_chat("parkstale", 30);
            let path = paths::transcript_path(&key);
            let redo = redo_path(&path);
            let (original, log, at, out) = cut_save(&key, 28, "되살린 줄");
            let cases: [(&str, Vec<u8>); 3] = [
                ("cut", original[..at].to_vec()),
                ("half", [&original[..at], &out.as_bytes()[..out.len() / 2]].concat()),
                ("done", [&original[..at], out.as_bytes()].concat()),
            ];
            for (name, file) in cases {
                fs::write(&path, &original).unwrap();
                load_agent(&key);
                let page = page_of(&key, None);
                park_now(&key);
                fs::write(&path, &file).unwrap();
                fs::write(&redo, &log).unwrap();
                let back = page_of(&key, Some(&page.rev));
                assert!(!back.unchanged, "{name}: the rev of the file before was taken back");
                assert_eq!(back.messages.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids, "{name}");
                assert_eq!(back.messages[28].text, "되살린 줄", "{name}");
                assert!(!redo.exists(), "{name}: the .redo stayed");
                saved_matches(&key);
            }
            fs::write(&path, &original).unwrap();
            load_agent(&key);
            let page = page_of(&key, None);
            park_now(&key);
            fs::write(&redo, &log[..log.len() - 5]).unwrap();
            let back = page_of(&key, Some(&page.rev));
            assert!(back.unchanged, "a .redo cut short changed the rev");
            assert!(!redo.exists());
            assert_eq!(fs::read(&path).unwrap(), original);
            drop_agent(&key);
        });
    }

    /// A look at a parked chat whose file got a cut tail save and its `.redo`
    /// finishes the save before it reads, as a read-in does, and leaves the
    /// chat parked. The read-in after takes a new rev.
    #[test]
    fn a_look_at_a_parked_chat_finishes_its_redo() {
        crate::paths::testing::with_home("park-look-redo", || {
            let (key, ids) = resting_chat("parklookredo", 30);
            let path = paths::transcript_path(&key);
            let redo = redo_path(&path);
            let (original, log, at, _) = cut_save(&key, 28, "되살린 줄");
            let page = page_of(&key, None);
            park_now(&key);
            let cut = || {
                fs::write(&path, &original[..at]).unwrap();
                fs::write(&redo, &log).unwrap();
            };

            cut();
            let seen = messages(&key);
            assert_eq!(seen.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids);
            assert_eq!(seen[28].text, "되살린 줄");
            assert!(!redo.exists(), "a look left the .redo");
            assert_eq!(slot_of(&key), PARKED);

            cut();
            let mut texts = Vec::new();
            for_each_message(|k, m| {
                if k == key {
                    texts.push(m.text.clone());
                }
            });
            assert_eq!(texts.len(), 30);
            assert_eq!(texts[28], "되살린 줄");
            assert!(!redo.exists(), "a pass over every chat left the .redo");
            assert_eq!(slot_of(&key), PARKED);

            let back = page_of(&key, Some(&page.rev));
            assert!(!back.unchanged, "the rev of the file before was taken back");
            assert_eq!(back.messages[28].text, "되살린 줄");
            saved_matches(&key);
            drop_agent(&key);
        });
    }

    /// A file a crash left with half a line at its end parks as it is, and
    /// comes back with the same rows under the same rev; the next row starts
    /// a line of its own.
    #[test]
    fn a_parked_chat_with_a_half_line_comes_back_the_same() {
        crate::paths::testing::with_home("park-half", || {
            let (key, _) = resting_chat("parkhalf", 3);
            let path = paths::transcript_path(&key);
            let mut bytes = fs::read(&path).unwrap();
            bytes.extend_from_slice(br#"{"id":"cut","role":"user","te"#);
            fs::write(&path, bytes).unwrap();
            load_agent(&key);
            let page = page_of(&key, None);
            park_now(&key);
            let back = page_of(&key, Some(&page.rev));
            assert!(back.unchanged);
            assert_eq!(back.total, 3);
            push_user(&key, "user", "넷째");
            saved_matches(&key);
            assert_eq!(read_rows(&path).0.len(), 4);
            drop_agent(&key);
        });
    }

    /// A chat file's rows as a read of its whole bytes found them, before a
    /// read went a line at a time: where each starts, the row, the file's
    /// length, and whether it ends with a newline. What a stream is held to.
    fn whole_read(bytes: &[u8]) -> (Vec<u64>, Vec<serde_json::Value>, u64, bool) {
        let mut at = 0u64;
        let (starts, rows) = bytes
            .split_inclusive(|b| *b == b'\n')
            .filter_map(|line| {
                let start = at;
                at += line.len() as u64;
                let text = std::str::from_utf8(line).ok()?.trim();
                if text.is_empty() {
                    return None;
                }
                let row = serde_json::from_str::<ChatMessage>(text).ok()?;
                Some((start, serde_json::to_value(row).unwrap()))
            })
            .unzip();
        (starts, rows, bytes.len() as u64, bytes.last().is_none_or(|b| *b == b'\n'))
    }

    fn laid_out(rows: &[ChatMessage], layout: &Disk) -> (Vec<u64>, Vec<serde_json::Value>, u64, bool) {
        (layout.starts.clone(), as_json(rows), layout.end, layout.clean_end)
    }

    fn row_line(id: &str, text: &str) -> String {
        serde_json::json!({ "id": id, "role": "user", "from": "user", "text": text, "ts": 1 }).to_string()
    }

    /// A chat of `n` rows of about 4 KB each, saved, with no turn on: its file
    /// is longer than a read takes in at once (`READ_BUF`). Its row ids.
    fn long_resting_chat(tag: &str, n: usize) -> (String, Vec<String>) {
        let key = unique(tag);
        let pad = "가".repeat(1300);
        let ids = (0..n).map(|i| push_notice(&key, "user", &format!("줄 {i} {pad}"), None).id).collect();
        flush();
        (key, ids)
    }

    /// Read a line at a time, a chat file is laid out as a read of its whole
    /// bytes laid it out: the same rows starting at the same bytes, the same
    /// end, and the same word on its last newline. Lines that are not rows
    /// (blank, cut short, not JSON, not UTF-8) are skipped alike, a line that
    /// ends in CRLF is a row, and a 3 MB line is one row. Each way in counts
    /// the same: bytes in memory, a read across many small buffers, a read-in,
    /// a look, and the lines.
    #[test]
    fn a_streamed_read_lays_out_the_file_as_a_whole_read_does() {
        crate::paths::testing::with_home("stream-layout", || {
            let a = row_line("a", "첫 줄");
            let b = row_line("b", "둘째 줄");
            let long = row_line("long", &"긴 줄 ".repeat(400_000));
            let cases: Vec<(&str, Vec<u8>)> = vec![
                ("empty", Vec::new()),
                ("only a newline", b"\n".to_vec()),
                ("whole", format!("{a}\n{b}\n").into_bytes()),
                ("half a last line", format!("{a}\n{b}\n{{\"id\":\"cut\",\"role\":\"user\",\"te").into_bytes()),
                ("no last newline", format!("{a}\n{b}").into_bytes()),
                ("blank lines", format!("\n\n{a}\n   \n\t\n{b}\n\n").into_bytes()),
                ("not JSON", format!("{a}\nnot a row\n{{\"id\":7}}\n{b}\n").into_bytes()),
                ("not UTF-8", [format!("{a}\n").as_bytes(), b"{\"id\":\"x\xff\"}\n", format!("{b}\n").as_bytes()].concat()),
                ("CRLF", format!("{a}\r\n{b}\r\n").into_bytes()),
                ("a 3 MB line", format!("{a}\n{long}\n{b}\n").into_bytes()),
            ];
            let dir = paths::home_dir().join("layouts");
            fs::create_dir_all(&dir).unwrap();
            fs::create_dir_all(paths::transcripts_dir()).unwrap();
            for (name, bytes) in cases {
                let want = whole_read(&bytes);
                let path = dir.join(format!("{}.jsonl", name.replace(' ', "-")));
                fs::write(&path, &bytes).unwrap();

                let (rows, layout) = parse_rows(&bytes);
                assert_eq!(laid_out(&rows, &layout), want, "{name}: bytes in memory");

                // A buffer far smaller than a line: every line is read across refills.
                let mut lines = RowStream::new(BufReader::with_capacity(7, fs::File::open(&path).unwrap()));
                let (rows, layout) = gather(&mut lines, 0).unwrap();
                assert_eq!(laid_out(&rows, &layout), want, "{name}: a small buffer");

                let read = read_held(&disk(), &path, Some(2)).unwrap();
                assert_eq!(laid_out(&read.rows, &read.disk), want, "{name}: a read-in");

                let held = disk();
                let settled = settle(&held, &path).unwrap();
                let rows = Stored::of(settled, held, &path, None).rows().unwrap();
                assert_eq!(as_json(&rows), want.1, "{name}: a look");

                let mut seen = Vec::new();
                for_each_stored_line(&path, |line| seen.extend_from_slice(line)).unwrap();
                assert_eq!(seen, bytes, "{name}: the lines");

                // A chat not in memory with that file.
                let key = unique("layout");
                fs::write(paths::transcript_path(&key), &bytes).unwrap();
                assert_eq!(as_json(&messages(&key)), want.1, "{name}: a chat not in memory");
                assert!(not_in_memory(&key));
                drop_agent(&key);
            }
        });
    }

    /// A line longer than a read takes in at once is still one row, read
    /// whole, and a parked chat with one comes back the same, under its rev.
    /// A line of megabytes gives its room back once the next is read.
    #[test]
    fn a_line_longer_than_the_read_buffer_is_one_row() {
        crate::paths::testing::with_home("stream-long-line", || {
            let (key, _) = resting_chat("streamlong", 3);
            let wide = "넓은 줄 ".repeat(READ_BUF);
            let huge = "아주 긴 줄 ".repeat(LONG_LINE / 4);
            push_notice(&key, "user", &wide, None);
            push_notice(&key, "user", &huge, None);
            push_notice(&key, "user", "끝", None);
            flush();
            let rows = as_json(&messages(&key));
            let page = page_of(&key, None);
            park_now(&key);

            assert_eq!(as_json(&messages(&key)), rows, "a look");
            let mut texts = Vec::new();
            for_each_message(|k, m| {
                if k == key {
                    texts.push(m.text.clone());
                }
            });
            assert_eq!(texts.len(), 6);
            assert!(texts[3] == wide && texts[4] == huge, "a long row was not read whole");
            assert_eq!(slot_of(&key), PARKED);
            let back = page_of(&key, Some(&page.rev));
            assert!(back.unchanged, "a read-in did not count the rows a look counted");
            assert_eq!(as_json(&messages(&key)), rows);

            let path = paths::transcript_path(&key);
            let mut lines = RowStream::new(BufReader::with_capacity(READ_BUF, fs::File::open(&path).unwrap()));
            let (mut after_huge, mut was_huge) = (None, false);
            while let Some((_, line)) = lines.next_line() {
                let len = line.len();
                if was_huge {
                    after_huge = Some(lines.line.capacity());
                }
                was_huge = len > LONG_LINE;
            }
            assert!(after_huge.is_some_and(|room| room <= LONG_LINE), "the long line kept its room: {after_huge:?}");
            drop_agent(&key);
        });
    }

    /// A look at a parked chat, and at a chat only on disk, reads its file a
    /// line at a time: no file is taken into one buffer anywhere on the way
    /// (`WHOLE_READS`), and no line takes more room than a row or two does,
    /// against files of a megabyte.
    #[test]
    fn a_look_at_a_parked_chat_reads_no_file_whole() {
        crate::paths::testing::with_home("stream-no-whole", || {
            let (key, _) = long_resting_chat("streamwhole", 250);
            park_now(&key);
            let path = paths::transcript_path(&key);
            let size = fs::metadata(&path).unwrap().len() as usize;
            let (away, _) = long_resting_chat("streamwholeaway", 250);
            unload_agent(&away);
            let away_path = paths::transcript_path(&away);
            reads_since();

            assert_eq!(messages(&key).len(), 250);
            assert_eq!(messages(&away).len(), 250);
            let mut rows = 0;
            for_each_message(|k, _| rows += usize::from(k == key));
            assert_eq!(rows, 250);
            let mut lines = 0;
            for_each_stored_line(&path, |_| lines += 1).unwrap();
            for_each_stored_line(&away_path, |_| lines += 1).unwrap();
            assert_eq!(lines, 500);

            let (whole, room) = reads_since();
            assert_eq!(whole, 0, "a file was read whole");
            assert!(room > 0 && room < size / 16, "a line took {room} bytes of room, against a file of {size}");
            assert_eq!(slot_of(&key), PARKED);
            assert_eq!(store::reloads_of(&key), 0);
            assert!(not_in_memory(&away));

            // The count sees a file a read is handed read whole.
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut BufReader::new(reads_as(&path, fs::File::open(&path).unwrap())), &mut bytes).unwrap();
            assert_eq!(bytes.len(), size);
            assert_eq!(reads_since().0, 1, "a whole read was not counted");
            drop_agent(&key);
            drop_agent(&away);
        });
    }

    /// Runs `read` on this thread and `save` on another: the save is made
    /// while the read waits where it first calls the `pause` it is given,
    /// and the read goes on once the save is done. What the read gave.
    fn read_across<R>(read: impl FnOnce(&mut dyn FnMut()) -> R, save: impl FnOnce() + Send + 'static) -> R {
        use std::sync::{Arc, Barrier};
        let (begun, saved) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
        let saver = {
            let (begun, saved) = (begun.clone(), saved.clone());
            std::thread::spawn(move || {
                begun.wait();
                // The read waits for this: a save that panics lets it go too.
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(save));
                saved.wait();
                if let Err(panic) = done {
                    std::panic::resume_unwind(panic);
                }
            })
        };
        let paused = std::cell::Cell::new(false);
        let mut pause = || {
            if !paused.replace(true) {
                begun.wait();
                saved.wait();
            }
        };
        let out = read(&mut pause);
        let waited = paused.get();
        // A read that never paused lets the save go after it, not wait forever.
        pause();
        if let Err(panic) = saver.join() {
            std::panic::resume_unwind(panic);
        }
        assert!(waited, "the read never came to where it waits for the save");
        out
    }

    /// Runs `look` on this thread, and `save` on another once the look has
    /// read its first row of `key`, the look waiting until the save is done.
    /// The rows the look saw of `key`, as JSON.
    fn look_across(key: &str, save: impl FnOnce() + Send + 'static) -> Vec<serde_json::Value> {
        read_across(
            |pause| {
                let mut seen = Vec::new();
                for_each_message(|k, m| {
                    if k != key {
                        return;
                    }
                    if seen.is_empty() {
                        pause();
                    }
                    seen.push(serde_json::to_value(m).unwrap());
                });
                seen
            },
            save,
        )
    }

    /// A save that comes while a look reads a parked chat's file, line by
    /// line, goes to a new file: the look sees every row of the file it
    /// opened and nothing of the save, though most of the file was still to
    /// be read, and the new file holds the rows and the change, with no
    /// `.redo` left. With the look done, saves go in place again.
    #[test]
    fn a_save_during_a_streamed_read_goes_to_a_new_file() {
        crate::paths::testing::with_home("stream-save", || {
            let (key, ids) = long_resting_chat("streamsave", 40);
            let path = paths::transcript_path(&key);
            let rows = as_json(&messages(&key));
            park_now(&key);
            let file = inode(&key);
            let seen = {
                let (key, ids) = (key.clone(), ids.clone());
                look_across(&key.clone(), move || {
                    push_notice(&key, "user", "읽는 동안 새 줄", None);
                    set_text(&key, &ids[38], "읽는 동안 고친 줄");
                    flush();
                })
            };
            assert_eq!(seen, rows, "the look saw the save");
            assert_ne!(inode(&key), file, "the file was written in place under the look");
            assert!(!redo_path(&path).exists());
            let on_disk = read_rows(&path).0;
            assert_eq!(on_disk.len(), 41);
            assert_eq!(as_json(&on_disk[..38]), rows[..38]);
            assert_eq!(on_disk[38].text, "읽는 동안 고친 줄");
            assert_eq!(on_disk[40].text, "읽는 동안 새 줄");
            saved_matches(&key);

            let file = inode(&key);
            push_notice(&key, "user", "그 뒤", None);
            set_text(&key, &ids[39], "그 뒤 고친 줄");
            flush();
            assert_eq!(inode(&key), file, "a save with no look on was written whole");
            saved_matches(&key);
            drop_agent(&key);
        });
    }

    /// Emptying a chat while a look reads its file leaves the look every row
    /// of the file it opened: the chat starts over on a new, empty file.
    #[test]
    fn archive_and_clear_leaves_a_streamed_read_its_rows() {
        crate::paths::testing::with_home("stream-clear", || {
            let (key, _) = long_resting_chat("streamclear", 40);
            let path = paths::transcript_path(&key);
            let bytes = fs::read(&path).unwrap();
            let rows = as_json(&messages(&key));
            park_now(&key);
            let dir = paths::home_dir().join("archive-stream");
            let seen = {
                let (key, dir) = (key.clone(), dir.clone());
                look_across(&key.clone(), move || archive_and_clear(&key, &dir).unwrap())
            };
            assert_eq!(seen, rows, "the look lost rows to the emptying");
            assert_eq!(fs::read(dir.join("messages.jsonl")).unwrap(), bytes);
            assert_eq!(fs::metadata(&path).unwrap().len(), 0);
            assert!(messages(&key).is_empty());
            push_notice(&key, "user", "새로", None);
            flush();
            assert_eq!(file_lines(&key).len(), 1);
            drop_agent(&key);
        });
    }

    /// A `.redo` that cannot be removed once its save is finished would be
    /// finished again, in place, by the next read: a look that finds one
    /// beside the file reads it with `DISK` held to the end, so no save or
    /// read comes under it. With none, a look lets `DISK` go and pins the
    /// file instead.
    #[cfg(debug_assertions)]
    #[test]
    fn a_redo_that_stays_after_settle_keeps_disk_held_for_the_read() {
        crate::paths::testing::with_home("stream-redo-stays", || {
            let (key, ids) = resting_chat("redostays", 30);
            let path = paths::transcript_path(&key);
            let redo = redo_path(&path);
            let (original, log, at, _) = cut_save(&key, 28, "되살린 줄");
            park_now(&key);
            fs::write(&path, &original[..at]).unwrap();
            fs::write(&redo, &log).unwrap();
            {
                let _stays = seam("redo-stays", &path, 0);
                let (mut held, mut texts) = (Vec::new(), Vec::new());
                for_each_message(|k, m| {
                    if k == key {
                        held.push((disk_held_here(), pinned_now(&path)));
                        texts.push(m.text.clone());
                    }
                });
                assert_eq!(texts.len(), 30);
                assert_eq!(texts[28], "되살린 줄");
                assert!(held.iter().all(|h| *h == (true, false)), "a look beside a .redo let DISK go");
                assert!(redo.exists());
                let mut lines = Vec::new();
                for_each_stored_line(&path, |_| lines.push((disk_held_here(), pinned_now(&path)))).unwrap();
                assert_eq!(lines.len(), 30);
                assert!(lines.iter().all(|h| *h == (true, false)));
                assert!(!disk_held_here(), "DISK stayed held after the look");
                assert_eq!(slot_of(&key), PARKED);
            }
            // It can go now: the next look removes it, and reads with DISK let go.
            let mut held = Vec::new();
            for_each_message(|k, _| {
                if k == key {
                    held.push((disk_held_here(), pinned_now(&path)));
                }
            });
            assert_eq!(held.len(), 30);
            assert!(held.iter().all(|h| *h == (false, true)));
            assert!(!redo.exists());
            assert!(!pinned_now(&path));
            let back = messages(&key);
            assert_eq!(back.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids);
            assert_eq!(back[28].text, "되살린 줄");
            drop_agent(&key);
        });
    }

    /// A `.redo` stuck beside a file is said once a minute at most for that
    /// file, however many looks find it.
    #[test]
    fn a_stuck_redo_is_said_once_a_minute_for_each_file() {
        let (one, other) = (PathBuf::from(unique("/said/one")), PathBuf::from(unique("/said/other")));
        assert!(say_redo_left(&one));
        assert!(!say_redo_left(&one));
        assert!(!say_redo_left(&one));
        assert!(say_redo_left(&other));
    }

    /// A look that cannot read its file to the end, or whose caller panics
    /// part way, lets go of the file: saves go in place again. A look that
    /// stopped short gives no rows, and the next read-in takes a new rev.
    #[test]
    fn a_streamed_read_that_fails_or_panics_lets_go_of_its_file() {
        crate::paths::testing::with_home("stream-fails", || {
            let (key, _) = long_resting_chat("streamfails", 40);
            let path = paths::transcript_path(&key);
            let page = page_of(&key, None);
            park_now(&key);
            {
                let _fails = seam("read-fails", &path, 10_000);
                assert!(messages(&key).is_empty(), "a look that stopped short gave rows");
                assert!(!pinned_now(&path));
                let mut seen = 0;
                for_each_message(|k, _| seen += usize::from(k == key));
                assert!(seen > 0 && seen < 40, "{seen} rows before the read failed");
                assert!(!pinned_now(&path));
                assert!(for_each_stored_line(&path, |_| {}).is_err());
                assert!(!pinned_now(&path));
            }
            let gave_up = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                for_each_message(|k, _| assert_ne!(k, key, "a reader gave up"));
            }));
            assert!(gave_up.is_err());
            assert!(!pinned_now(&path), "a panic kept the file pinned");
            let gave_up = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = for_each_stored_line(&path, |_| panic!("a reader gave up"));
            }));
            assert!(gave_up.is_err());
            assert!(!pinned_now(&path));
            assert_eq!(slot_of(&key), PARKED);

            assert!(!page_of(&key, Some(&page.rev)).unchanged, "a look that stopped short kept the rev");
            let file = inode(&key);
            push_notice(&key, "user", "그 뒤", None);
            flush();
            assert_eq!(inode(&key), file, "a save after the look was written whole");
            saved_matches(&key);
            drop_agent(&key);
        });
    }

    /// About 3 KB a row: the rows a race's save writes again are several
    /// times what a read takes in at once (`READ_BUF`).
    fn race_pad() -> &'static str {
        static PAD: OnceLock<String> = OnceLock::new();
        PAD.get_or_init(|| "가".repeat(1000))
    }

    fn race_said(i: usize) -> String {
        format!("{i} {}", race_pad())
    }

    fn race_changed(i: usize) -> String {
        format!("{i} 고침 {}", race_pad())
    }

    /// How many of the race's newest rows are not changed yet: each save
    /// changes the row this far up, a little longer, so every row after the
    /// change moves.
    const RACE_FRESH: usize = 60;

    /// Whether `texts` are the race's chat when it had `n` rows: each in its
    /// place, all changed but the newest `RACE_FRESH`.
    fn the_race_at(texts: &[String], n: usize) -> Result<(), String> {
        if texts.len() != n {
            return Err(format!("{} rows, not {n}", texts.len()));
        }
        let want = |i: usize| if i < n - RACE_FRESH { race_changed(i) } else { race_said(i) };
        match texts.iter().enumerate().find(|(i, text)| **text != want(*i)) {
            Some((i, text)) => Err(format!("row {i} of {n}: {}", text.chars().take(20).collect::<String>())),
            None => Ok(()),
        }
    }

    /// A save in the middle of a look a line at a time, in the rows it
    /// writes again, over and over: each round the look stops right after
    /// the first row the save changes, with more of the file still to read
    /// than a read takes in at once, and a save adds a row, changes that
    /// one (a tail save that moves every row after it) and parks the chat.
    /// The look, of the file's lines or of the parked chat's rows, sees
    /// every line whole and every row as the file was when it began, and
    /// the save goes to a new file. Written in place under the look, the
    /// rest of the read would come from other bytes: this fails every round
    /// if `pinned` says no. No `.redo` is left.
    #[test]
    fn read_stored_racing_park_sees_whole_files() {
        const FIRST: usize = 200;
        const ROUNDS: usize = 6;
        // Every round changes one of the first rows.
        const _: () = assert!(ROUNDS <= FIRST - RACE_FRESH);
        crate::paths::testing::with_home("stream-race", || {
            let key = unique("streamrace");
            let ids: Vec<String> = (0..FIRST).map(|i| push_notice(&key, "a", &race_said(i), None).id).collect();
            for (i, id) in ids.iter().enumerate().take(FIRST - RACE_FRESH) {
                set_text(&key, id, &race_changed(i));
            }
            flush();
            park_now(&key);
            let path = paths::transcript_path(&key);
            // Without the pin, the save is a tail save, and the look is in
            // the middle of what it writes, short of the end.
            let (_, layout) = read_rows(&path);
            assert!(!rewrites_whole(FIRST - RACE_FRESH, FIRST));
            assert!(layout.end - layout.starts[FIRST - RACE_FRESH + 1] > 2 * READ_BUF as u64);
            for round in 0..ROUNDS {
                let n = FIRST + round;
                let from = n - RACE_FRESH;
                assert_eq!(slot_of(&key), PARKED, "round {round}");
                let file = inode(&key);
                let save = {
                    let (key, id) = (key.clone(), ids[from].clone());
                    move || {
                        push_notice(&key, "a", &race_said(n), None);
                        set_text(&key, &id, &race_changed(from));
                        flush();
                        let _ = park(&key, Duration::ZERO);
                    }
                };
                let (what, texts) = if round % 2 == 0 {
                    let texts = read_across(
                        |pause| {
                            let mut texts = Vec::new();
                            for_each_stored_line(&path, |line| {
                                assert!(line.ends_with(b"\n"), "round {round}: half a line");
                                texts.push(row_of(line).expect("a line that is not a row").text);
                                if texts.len() == from + 1 {
                                    pause();
                                }
                            })
                            .unwrap();
                            texts
                        },
                        save,
                    );
                    ("the file's lines", texts)
                } else {
                    let texts = read_across(
                        |pause| {
                            let mut texts = Vec::new();
                            for_each_message(|k, m| {
                                if k == key {
                                    texts.push(m.text.clone());
                                    if texts.len() == from + 1 {
                                        pause();
                                    }
                                }
                            });
                            texts
                        },
                        save,
                    );
                    ("a parked chat's rows", texts)
                };
                the_race_at(&texts, n).unwrap_or_else(|e| panic!("round {round}, {what}: {e}"));
                assert_ne!(inode(&key), file, "round {round}: the file was written in place under the look");
                assert!(!redo_path(&path).exists(), "round {round}: a .redo was left");
            }
            let texts: Vec<String> = messages(&key).into_iter().map(|m| m.text).collect();
            the_race_at(&texts, FIRST + ROUNDS).unwrap();
            saved_matches(&key);
            drop_agent(&key);
        });
    }

    /// A tail save that failed leaves the file cut and the rows in a `.redo`.
    /// If the daemon then dies, the next read-in finishes the save: the chat
    /// is the one memory held.
    #[test]
    fn a_failed_save_then_crash_is_finished_on_reload() {
        crate::paths::testing::with_home("park-crash", || {
            let (key, ids) = resting_chat("parkcrash", 10);
            let path = paths::transcript_path(&key);
            {
                let _failing = fail_saves(&path);
                set_text(&key, &ids[8], "저장하지 못한 말");
                flush();
            }
            let held = as_json(&messages(&key));
            assert!(redo_path(&path).exists());
            assert!(read_rows(&path).0.len() < 10, "the failed save did not cut the file");
            store::forget(&key);
            assert_eq!(slot_of(&key), None);
            assert_eq!(as_json(&page_of(&key, None).messages), held);
            assert!(!redo_path(&path).exists());
            saved_matches(&key);
            drop_agent(&key);
        });
    }

    /// A question card in a parked chat is found by its id without reading
    /// the chat in, the asker's own before a copy. Answering it reads in the
    /// chats that hold it, and no other.
    #[test]
    fn a_card_in_a_parked_chat_is_found_without_loading_it() {
        crate::paths::testing::with_home("park-card", || {
            let asker = unique("parkasker");
            push_user(&asker, "user", "물어봐 줘");
            let card = attach_choice(&asker, None, a_card("어느 쪽?"));
            let id = card.choice.as_ref().unwrap().id.clone();
            resolve_choice(&asker, &id, &[vec!["A".into()]], &[], &[], false);
            cancel_expect(&asker);
            let copy = unique("parkcopy");
            copy_chat(&asker, &copy);
            let (other, _) = resting_chat("parkother", 2);
            flush();
            for key in [&asker, &copy, &other] {
                park_now(key);
            }

            let (key, row, found) = choice_by_id(&id).expect("the card was not found");
            assert_eq!((key.as_str(), row.as_str()), (asker.as_str(), card.id.as_str()));
            assert_eq!(found.id, id);
            assert!(choice_by_id("no-such-card").is_none());
            for key in [&asker, &copy, &other] {
                assert_eq!(slot_of(key), PARKED, "{key}");
            }

            let closed = resolve_choice(&asker, &id, &[], &[], &[], true).expect("not answered");
            assert_eq!(closed.state, ChoiceState::Closed);
            assert_eq!(slot_of(&asker), LOADED);
            assert_eq!(slot_of(&copy), LOADED, "the copy's card was not answered");
            assert_eq!(slot_of(&other), PARKED, "a chat without the card was read in");
            flush();
            for key in [&asker, &copy] {
                let state = read_rows(&paths::transcript_path(key))
                    .0
                    .into_iter()
                    .find_map(|m| m.choice.filter(|c| c.id == id))
                    .map(|c| c.state);
                assert_eq!(state, Some(ChoiceState::Closed), "{key}");
            }
            for key in [&asker, &copy, &other] {
                drop_agent(key);
            }
        });
    }

    /// A Codex reply keeps the messages it joined, and a terminal keeps the
    /// bytes of a character cut in two: both are for the turn, and a chat
    /// whose turn ended parks with them let go.
    #[test]
    fn a_codex_chat_parks_after_its_turn() {
        crate::paths::testing::with_home("park-codex", || {
            let (key, _) = resting_chat("parkcodex", 2);
            begin_turn(&key);
            set_codex_message(&key, "테스트를 돌릴게요.", true);
            set_codex_message(&key, "다 통과했어요.", true);
            on_pty_bytes(&key, &[0xEA]);
            end_turn(&key);
            let left = store::with_resident(&key, |c| (c.codex_said.is_some(), c.utf8_tail.len())).unwrap();
            assert_eq!(left, (true, 1), "the turn left nothing behind to let go");
            let rows = as_json(&messages(&key));
            park_now(&key);
            ensure_loaded(&key);
            assert_eq!(as_json(&page_of(&key, None).messages), rows);
            let left = store::with_resident(&key, |c| (c.codex_said.is_some(), c.utf8_tail.len())).unwrap();
            assert_eq!(left, (false, 0));
            drop_agent(&key);
        });
    }

    /// An echo armed on a parked chat reads it in and is kept there, for the
    /// turn the typed line starts.
    #[test]
    fn an_echo_armed_on_a_parked_chat_is_kept() {
        crate::paths::testing::with_home("park-echo", || {
            let (key, _) = resting_chat("parkecho", 2);
            park_now(&key);
            expect_echo(&key, "안녕?");
            assert_eq!(slot_of(&key), LOADED);
            assert_eq!(store::with_resident(&key, |c| c.echo_skip.clone()).as_deref(), Some("안녕?\n"));
            assert_eq!(park(&key, Duration::ZERO), Err(Busy::Turn));
            drop_agent(&key);
        });
    }

    /// Taking a parked chat out of the map writes nothing: its file is the
    /// chat (a group put away). Removing one removes its file, and a later
    /// row does not bring the old ones back. Emptying one keeps a copy of the
    /// file it had. Loading one keeps its turn count.
    #[test]
    fn a_parked_chat_goes_and_comes_back_whole() {
        crate::paths::testing::with_home("park-life", || {
            let (key, _) = resting_chat("parklife", 4);
            let bytes = fs::read(paths::transcript_path(&key)).unwrap();
            let file = inode(&key);
            park_now(&key);
            unload_agent(&key);
            flush();
            assert_eq!(slot_of(&key), None);
            assert_eq!(fs::read(paths::transcript_path(&key)).unwrap(), bytes);
            assert_eq!(inode(&key), file, "the file was written again");
            load_agent(&key);
            assert_eq!(messages(&key).len(), 4);

            begin_turn(&key);
            end_turn(&key);
            let gen = store::with_resident(&key, |c| c.turn_gen).unwrap();
            park_now(&key);
            load_agent(&key);
            assert_eq!(slot_of(&key), LOADED);
            assert_eq!(store::with_resident(&key, |c| c.turn_gen), Some(gen));

            park_now(&key);
            let dir = paths::home_dir().join("archive-test");
            archive_and_clear(&key, &dir).unwrap();
            assert_eq!(fs::read(dir.join("messages.jsonl")).unwrap(), bytes);
            assert_eq!(slot_of(&key), LOADED);
            assert!(messages(&key).is_empty());

            push_user(&key, "user", "다시");
            cancel_expect(&key);
            flush();
            park_now(&key);
            drop_agent(&key);
            assert_eq!(slot_of(&key), None);
            assert!(!paths::transcript_path(&key).exists());
            push_user(&key, "user", "새 봇");
            flush();
            assert_eq!(file_lines(&key).len(), 1);
            drop_agent(&key);
        });
    }

    // A boot parks a chat with nothing waiting in it from one pass over its
    // file, its rows never read in (`restore_agent`).

    /// `key`'s chat as a daemon that starts again finds it: saved, gone from
    /// memory, and restored from its file.
    fn restart(key: &str) -> Restored {
        flush();
        store::forget(key);
        restore_agent(key)
    }

    /// The rows a chat restored as `key` was given, and the rev its first
    /// page names.
    fn restored_rows(key: &str) -> (Vec<serde_json::Value>, String) {
        let page = page_of(key, None);
        (as_json(&page.messages), page.rev)
    }

    /// The waiting kinds a scan looks for, and the ones it does not.
    const RESTING_PICKS: [usize; 12] = [0, 1, 2, 3, 4, 5, 7, 9, 10, 16, 17, 19];
    const WAITING_PICKS: [usize; 8] = [6, 8, 11, 12, 13, 14, 15, 18];

    /// Row `i` of a made-up chat at `ts`, of the kind `pick` names: each kind
    /// a summary weighs, and each kind of row that waits on the user.
    fn made_up_row(i: usize, pick: usize, ts: u64, now: u64) -> ChatMessage {
        let mut m: ChatMessage = serde_json::from_value(serde_json::json!({
            "id": format!("r{i}"), "role": "assistant", "from": "bot", "text": format!("답 {i}"), "ts": ts,
        }))
        .unwrap();
        let card = |state: ChoiceState| {
            let mut card = a_card(&format!("질문 {i}?"));
            // Ids come again: a chat's card ids are kept once each.
            card.id = format!("card-{}", i % 7);
            card.state = state;
            card
        };
        let tool = |m: &mut ChatMessage| {
            m.role = Role::System;
            m.from = "Bash".into();
            m.kind = Some(MessageKind::Tool);
            m.text = "ls".into();
        };
        let user = |m: &mut ChatMessage| {
            m.role = Role::User;
            m.from = "user".into();
            m.text = format!("사용자 말 {i}");
        };
        match pick {
            0 => user(&mut m),
            1 => m.text = format!("첫 문단 {i}\n\n둘째 문단 {i}"),
            2 => m.text = "{\"raw\": 1, \"list\": [1, 2]}".into(),
            3 => m.text = format!("정리했어요 {i}\n\n{{\n  \"a\": 1\n}}"),
            4 => tool(&mut m),
            5 => m.peer = Some("bot-x".into()),
            6 => {
                user(&mut m);
                m.queued = true;
            }
            7 => {
                user(&mut m);
                m.answer = true;
                m.text = "A".into();
            }
            8 => m.choice = Some(Box::new(card(ChoiceState::Pending))),
            9 => m.choice = Some(Box::new(card(ChoiceState::Closed))),
            10 => m.choice = Some(Box::new(card(ChoiceState::Answered))),
            11 => {
                let mut c = card(ChoiceState::Pending);
                c.snoozed_until = Some(now + 3_600_000);
                m.choice = Some(Box::new(c));
            }
            12 => {
                let mut c = card(ChoiceState::Pending);
                c.snoozed_until = Some(1_000);
                m.choice = Some(Box::new(c));
            }
            13 => {
                let mut c = card(ChoiceState::Pending);
                c.handed_to = Some("bot-y".into());
                m.choice = Some(Box::new(c));
            }
            14 => {
                let mut c = card(ChoiceState::Answered);
                c.delivery = Some(crate::protocol::AnswerDelivery::Held);
                m.choice = Some(Box::new(c));
            }
            15 => {
                tool(&mut m);
                m.approval = Some(ApprovalState::Pending);
            }
            16 => {
                m.role = Role::System;
                m.from = "crew".into();
                m.kind = Some(MessageKind::Received);
            }
            17 => {
                m.role = Role::System;
                m.from = "sub:helper".into();
                m.kind = Some(MessageKind::Received);
            }
            18 => m.secret = Some(Box::new(a_secret_card())),
            _ => {
                m.role = Role::System;
                m.from = "crew".into();
            }
        }
        m
    }

    /// A boot's pass over a file sums its rows up exactly as the rows in
    /// memory are summed up (`summarize`), in both languages: over made-up
    /// chats with rows out of order by time and at the same time, cards in
    /// every state (waiting, closed, put off and back, handed, held), tool,
    /// side-chat, queued and answer rows, replies that are raw JSON or end in
    /// it, replies of several balloons, and lines that are not rows between
    /// them. It counts the rows, keeps every card id once, and says whether a
    /// row waits on the user.
    #[test]
    fn a_scanned_summary_is_the_summary_of_the_rows() {
        crate::paths::testing::with_home("scan-summary", || {
            let dir = paths::home_dir().join("scans");
            fs::create_dir_all(&dir).unwrap();
            let now = now_ms();
            let mut seed = 0x2545_f491_4f6c_dd1du64;
            let mut next = move |n: usize| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % n as u64) as usize
            };
            let (mut resting, mut waiting, mut quoted) = (0, 0, 0);
            for c in 0..300 {
                let only_resting = c % 2 == 0;
                let n = next(40);
                let mut ts = 5_000u64;
                let mut out = Vec::new();
                for i in 0..n {
                    ts = match next(6) {
                        0 => ts,                            // the same time
                        1 => ts.saturating_sub(next(50) as u64), // written out of order
                        _ => ts + 1 + next(20) as u64,
                    };
                    let pick = if only_resting {
                        RESTING_PICKS[next(RESTING_PICKS.len())]
                    } else {
                        next(20)
                    };
                    out.extend_from_slice(serde_json::to_string(&made_up_row(i, pick, ts, now)).unwrap().as_bytes());
                    out.push(b'\n');
                    match next(12) {
                        0 => out.extend_from_slice(b"\n"),
                        1 => out.extend_from_slice(b"not a row\n"),
                        _ => {}
                    }
                }
                if next(5) == 0 {
                    out.extend_from_slice(b"{\"id\":\"cut\",\"role\":\"user\",\"te");
                }
                let path = dir.join(format!("{c}.jsonl"));
                fs::write(&path, &out).unwrap();

                let file = fs::File::open(&path).unwrap();
                let stamp = file.metadata().ok().as_ref().and_then(Stamp::of);
                let scan = scan_file(&path, &file, stamp).unwrap();
                let (rows, _) = parse_rows(&out);
                for en in [false, true] {
                    assert_eq!(scan.summary[usize::from(en)], summarize(&rows, scan.rev, en, now), "chat {c}, en {en}");
                }
                let mut ids: Vec<String> = rows.iter().filter_map(|m| m.choice.as_ref().map(|c| c.id.clone())).collect();
                ids.sort_unstable();
                ids.dedup();
                assert_eq!(scan.card_ids, ids, "chat {c}");
                assert_eq!(scan.rows, rows.len(), "chat {c}");
                assert_eq!(scan.waits, rows.iter().any(waits_on_user_row), "chat {c}");
                assert_eq!(scan.stamp, stamp, "chat {c}");
                if scan.waits {
                    waiting += 1;
                } else {
                    resting += 1;
                }
                quoted += usize::from(scan.summary[0].preview.is_some());
            }
            assert!(resting > 100 && waiting > 100, "{resting} resting, {waiting} waiting");
            assert!(quoted > 150, "only {quoted} quoted anything");
        });
    }

    /// A row read again for a boot's summary (`row_again`) is read from its
    /// start to its newline, a piece at a time, and no further: not the
    /// lines after it that are not rows, up to the next row or the end of
    /// the file. So an end past what the file holds is never reached.
    #[test]
    fn a_row_read_again_stops_at_its_newline() {
        crate::paths::testing::with_home("row-again", || {
            let mut both = rows(2);
            both[0].text = "긴 줄 ".repeat(3_000);
            both[1].text = "끝 줄".into();
            let line = |m: &ChatMessage| serde_json::to_string(m).unwrap() + "\n";
            let first = line(&both[0]);
            let not_rows = "줄이 아닌 줄\n".repeat(1_000);
            let bytes = format!("{first}{not_rows}{}", line(&both[1]));
            let path = paths::transcripts_dir().join("row-again.jsonl");
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, &bytes).unwrap();
            let file = fs::File::open(&path).unwrap();
            let starts = [0, (first.len() + not_rows.len()) as u64];
            let past = bytes.len() as u64 + (1 << 20);
            for (i, row) in both.iter().enumerate() {
                let again = row_again(&file, &starts, past, i).unwrap().expect("not a row");
                assert_eq!(serde_json::to_value(&again).unwrap(), serde_json::to_value(row).unwrap(), "row {i}");
            }
            // Row 0 alone: what follows it, to an end past the file, is not read.
            assert!(row_again(&file, &starts[..1], past, 0).unwrap().is_some());
        });
    }

    /// A boot's pass counts the rows a read-in finds, whatever lines are not
    /// rows: so the read-in of a chat parked at boot takes back the rev it
    /// was given, and a window's next poll is `unchanged`.
    #[test]
    fn a_scan_counts_the_rows_a_read_in_finds() {
        crate::paths::testing::with_home("scan-count", || {
            let a = row_line("a", "첫 줄");
            let b = row_line("b", "둘째 줄");
            let long = row_line("long", &"긴 줄 ".repeat(400_000));
            let cases: Vec<(&str, Vec<u8>)> = vec![
                ("only a newline", b"\n".to_vec()),
                ("whole", format!("{a}\n{b}\n").into_bytes()),
                ("half a last line", format!("{a}\n{b}\n{{\"id\":\"cut\",\"role\":\"user\",\"te").into_bytes()),
                ("no last newline", format!("{a}\n{b}").into_bytes()),
                ("blank lines", format!("\n\n{a}\n   \n\t\n{b}\n\n").into_bytes()),
                ("not JSON", format!("{a}\nnot a row\n{{\"id\":7}}\n{b}\n").into_bytes()),
                ("not UTF-8", [format!("{a}\n").as_bytes(), b"{\"id\":\"x\xff\"}\n", format!("{b}\n").as_bytes()].concat()),
                ("CRLF", format!("{a}\r\n{b}\r\n").into_bytes()),
                ("a 3 MB line", format!("{a}\n{long}\n{b}\n").into_bytes()),
            ];
            fs::create_dir_all(paths::transcripts_dir()).unwrap();
            for (name, bytes) in cases {
                let key = unique("scancount");
                let path = paths::transcript_path(&key);
                fs::write(&path, &bytes).unwrap();
                let read = read_held(&disk(), &path, None).unwrap();
                let Scanned::Resting(scan) = scan(&disk(), &path).unwrap() else {
                    panic!("{name}: a resting chat was read in");
                };
                assert_eq!(scan.rows, read.rows.len(), "{name}");

                assert_eq!(restore_agent(&key), Restored::Parked, "{name}");
                let page = page_of(&key, None);
                assert_eq!(as_json(&page.messages), as_json(&read.rows), "{name}");
                assert_eq!(slot_of(&key), LOADED, "{name}");
                assert_eq!(store::reloads_of(&key), 1, "{name}");
                assert!(page_of(&key, Some(&page.rev)).unchanged, "{name}: the rev was not taken back");
                assert_eq!(fs::read(&path).unwrap(), bytes, "{name}: the file changed");
                drop_agent(&key);
            }
        });
    }

    /// A chat with nothing waiting in it is parked at restore from one pass
    /// over its file, a line at a time: never read in, no file read whole.
    /// The roster reads it in both languages as it would the chat in memory.
    #[test]
    fn a_resting_chat_is_parked_at_restore_without_being_read_in() {
        crate::paths::testing::with_home("restore-rest", || {
            let key = unique("restorerest");
            push_user(&key, "user", "안녕");
            begin_turn(&key);
            on_assistant_delta(&key, "살펴볼게요.\n\n다 됐어요.");
            push_tool(&key, Some("c1"), "Bash", "ls");
            end_turn(&key);
            let card = attach_choice(&key, None, a_card("어느 쪽?"));
            let card_id = card.choice.as_ref().unwrap().id.clone();
            resolve_choice(&key, &card_id, &[vec!["A".into()]], &[], &[], false);
            cancel_expect(&key);
            let (ko, en) = (summary(&key, false), summary(&key, true));
            let rows = as_json(&messages(&key));
            assert!(ko.preview.is_some() && ko.last_ts > 0);

            reads_since();
            assert_eq!(restart(&key), Restored::Parked);
            assert_eq!(reads_since().0, 0, "the file was read whole");
            assert_eq!(slot_of(&key), PARKED);
            assert_eq!(store::reloads_of(&key), 0);
            assert_eq!(summary(&key, false).preview, ko.preview);
            assert_eq!(summary(&key, true).preview, en.preview);
            assert_eq!(last_ts(&key), ko.last_ts);
            assert!(!has_pending_choice(&key));
            assert_eq!(pending_card_label(&key), None);
            assert!(pending_choices(&key).is_empty());
            assert!(queued_rows(&key).is_empty());
            assert_eq!(slot_of(&key), PARKED, "a question about it read it in");
            assert_eq!(store::reloads_of(&key), 0);

            assert_eq!(as_json(&messages(&key)), rows);
            assert_eq!(slot_of(&key), PARKED, "a look read it in");
            drop_agent(&key);
        });
    }

    /// A chat with any row that waits on the user or the bot is read in at
    /// restore, one case for each kind: a line to send, a card waiting, put
    /// off or handed on, an answer held back, an approval and a secret card
    /// waiting. The lookups that find those go over chats in memory only.
    #[test]
    fn a_chat_with_something_waiting_is_loaded_at_restore() {
        crate::paths::testing::with_home("restore-waiting", || {
            let now = now_ms();
            for pick in WAITING_PICKS {
                let key = unique("restorewaiting");
                let rows: Vec<ChatMessage> = (0..5).map(|i| made_up_row(i, RESTING_PICKS[i], 1_000 + i as u64, now)).collect();
                let mut rows = rows;
                rows.push(made_up_row(5, pick, 2_000, now));
                assert!(waits_on_user_row(&rows[5]), "pick {pick}");
                let text: String = rows.iter().map(|m| serde_json::to_string(m).unwrap() + "\n").collect();
                fs::create_dir_all(paths::transcripts_dir()).unwrap();
                fs::write(paths::transcript_path(&key), &text).unwrap();
                assert_eq!(restore_agent(&key), Restored::Loaded, "pick {pick}");
                assert_eq!(slot_of(&key), LOADED, "pick {pick}");
                assert_eq!(as_json(&messages(&key)), as_json(&rows), "pick {pick}");
                assert_eq!(park(&key, Duration::ZERO), Err(Busy::Waiting), "pick {pick}");
                drop_agent(&key);
            }
        });
    }

    /// A chat parked at restore reads back in with the rev it was given: a
    /// window's second page is `unchanged`, and so is one after the chat
    /// parks and reads in again.
    #[test]
    fn a_restored_chat_reads_back_in_with_the_rev_it_was_given() {
        crate::paths::testing::with_home("restore-rev", || {
            let (key, _) = resting_chat("restorerev", 4);
            assert_eq!(restart(&key), Restored::Parked);
            let (rows, rev) = restored_rows(&key);
            assert_eq!(rows.len(), 4);
            assert!(page_of(&key, Some(&rev)).unchanged);
            assert!(page_of(&key, Some(&rev)).unchanged);
            park_now(&key);
            assert!(page_of(&key, Some(&rev)).unchanged, "a park lost the rev");
            assert_eq!(store::reloads_of(&key), 2);
            // A daemon that starts again gives it another.
            assert_eq!(restart(&key), Restored::Parked);
            let again = page_of(&key, Some(&rev));
            assert!(!again.unchanged);
            assert_eq!(as_json(&again.messages), rows);
            drop_agent(&key);
        });
    }

    /// A row added to a chat parked at restore goes after the rows in its
    /// file, by every way in: read in first, the new row is a tail save, and
    /// the file is the same file with one more line.
    #[test]
    fn a_row_for_a_restored_chat_goes_after_its_file() {
        crate::paths::testing::with_home("restore-add", || {
            for (what, add) in row_adds() {
                let (key, _) = resting_chat("restoreadd", 3);
                assert_eq!(restart(&key), Restored::Parked, "{what}");
                let before = file_lines(&key);
                let file = inode(&key);
                add(&key);
                assert_eq!(slot_of(&key), LOADED, "{what}");
                assert_eq!(messages(&key).len(), 4, "{what}: the chat in memory");
                flush();
                let after = file_lines(&key);
                assert_eq!(after.len(), 4, "{what}: {after:?}");
                assert_eq!(after[..3], before[..], "{what}: the rows on disk changed");
                assert_eq!(inode(&key), file, "{what}: the file was written whole");
                drop_agent(&key);
            }
            // A copy's rows go first, above the ones in the file.
            let src = unique("restore-src");
            push_user(&src, "user", "원본 줄");
            let (dst, _) = resting_chat("restoreadd", 3);
            assert_eq!(restart(&dst), Restored::Parked);
            let before = file_lines(&dst);
            copy_chat(&src, &dst);
            flush();
            let after = file_lines(&dst);
            assert_eq!(after.len(), 4, "copy_chat: {after:?}");
            assert_eq!(after[1..], before[..], "copy_chat: the rows on disk changed");
            drop_agent(&src);
            drop_agent(&dst);
        });
    }

    /// A change to a row of a chat parked at restore lands, in memory and in
    /// its file, and the chat is the same after the next restart.
    #[test]
    fn a_change_to_a_restored_chat_lands() {
        crate::paths::testing::with_home("restore-change", || {
            let key = unique("restorechange");
            let text = push_user(&key, "user", "원래").id;
            let kind = push_system(&key, "crew", "원래", None).id;
            let gone = push_user(&key, "user", "지울 줄").id;
            let queued = push_user(&key, "user", "기다림").id;
            let tool = push_tool(&key, None, "Bash", "ls").id;
            let card = attach_choice(&key, None, a_card("하나?"));
            let card_id = card.choice.as_ref().unwrap().id.clone();
            resolve_choice(&key, &card_id, &[], &[], &[], true);
            let event = push_secret_event(&key, a_secret_event()).id;
            cancel_expect(&key);
            let mut retitled = *choice_by_message(&key, &card.id).unwrap().choice.unwrap();
            retitled.title = Some("다시 붙인 제목".into());

            let changes: Vec<(&str, Box<dyn Fn()>)> = vec![
                ("set_text", Box::new(|| set_text(&key, &text, "고친 말"))),
                ("set_kind_text", Box::new(|| set_kind_text(&key, &kind, MessageKind::Compact, "접음"))),
                ("remove_row", Box::new(|| remove_row(&key, &gone))),
                ("set_choice", Box::new(|| set_choice(&key, &card.id, retitled.clone()))),
                ("resolve_choice", Box::new(|| {
                    assert!(resolve_choice(&key, &card_id, &[], &[], &[], true).is_some());
                })),
                ("update_secret_event", Box::new(|| {
                    assert!(update_secret_event(&key, &event, |ev| ev.kind = "used".into()));
                })),
                ("set_approval", Box::new(|| set_approval(&key, &tool, ApprovalState::Denied))),
                // Last: a line waits now, and the chat is read in at restore.
                ("set_queued", Box::new(|| set_queued(&key, &queued, true))),
            ];
            for (what, change) in &changes {
                assert_eq!(restart(&key), Restored::Parked, "{what}");
                change();
                assert_eq!(slot_of(&key), LOADED, "{what}");
            }
            flush();
            let held = as_json(&messages(&key));
            assert_eq!(held, as_json(&read_rows(&paths::transcript_path(&key)).0));
            assert_eq!(restart(&key), Restored::Loaded, "a line waits in it");
            assert_eq!(as_json(&messages(&key)), held);
            let rows = messages(&key);
            let row = |id: &str| rows.iter().find(|m| m.id == id).cloned();
            assert_eq!(row(&text).unwrap().text, "고친 말");
            let k = row(&kind).unwrap();
            assert_eq!((k.kind, k.text.as_str()), (Some(MessageKind::Compact), "접음"));
            assert!(row(&gone).is_none());
            assert!(row(&queued).unwrap().queued);
            assert_eq!(row(&tool).unwrap().approval, Some(ApprovalState::Denied));
            assert_eq!(row(&card.id).unwrap().choice.unwrap().title.as_deref(), Some("다시 붙인 제목"));
            assert_eq!(row(&event).unwrap().secret_event.unwrap().kind, "used");
            drop_agent(&key);
        });
    }

    /// Restored, written to, saved and restored again, a chat is the same:
    /// every row, and the page a window is given.
    #[test]
    fn a_restored_chat_reads_back_the_same_after_a_restart() {
        crate::paths::testing::with_home("restore-again", || {
            let (key, ids) = resting_chat("restoreagain", 30);
            let writes: Vec<(&str, Box<dyn Fn()>)> = vec![
                ("a new row", Box::new(|| {
                    push_notice(&key, "user", "새 줄", None);
                })),
                ("a row near the end", Box::new(|| set_text(&key, &ids[28], &"끝 줄을 바꿈 ".repeat(20)))),
                ("a row far up", Box::new(|| set_text(&key, &ids[2], &"길게 ".repeat(50)))),
                ("a row out", Box::new(|| remove_row(&key, &ids[10]))),
                ("a turn", Box::new(|| {
                    begin_turn(&key);
                    on_assistant_delta(&key, "답이에요");
                    end_turn(&key);
                })),
            ];
            for (what, write) in &writes {
                assert_eq!(restart(&key), Restored::Parked, "{what}");
                write();
                flush();
                let held = as_json(&messages(&key));
                let page = page_of(&key, None);
                assert_eq!(restart(&key), Restored::Parked, "{what}");
                assert_eq!(as_json(&messages(&key)), held, "{what}");
                let back = page_of(&key, None);
                assert_eq!(as_json(&back.messages), as_json(&page.messages), "{what}");
                assert_eq!((back.start, back.total), (page.start, page.total), "{what}");
                saved_matches(&key);
            }
            drop_agent(&key);
        });
    }

    /// A tail save the last daemon did not finish is finished by the restore
    /// before its pass: the chat parks with the rows the save meant to leave,
    /// and the `.redo` is gone. One that was itself cut short is dropped, and
    /// the file is parked as it is.
    #[test]
    fn a_restore_finishes_a_cut_tail_save_first() {
        crate::paths::testing::with_home("restore-redo", || {
            let (key, ids) = resting_chat("restoreredo", 30);
            let path = paths::transcript_path(&key);
            let redo = redo_path(&path);
            unload_agent(&key);
            let (original, log, at, out) = cut_save(&key, 28, "되살린 줄");
            let cases: [(&str, Vec<u8>); 3] = [
                ("cut", original[..at].to_vec()),
                ("half", [&original[..at], &out.as_bytes()[..out.len() / 2]].concat()),
                ("done", [&original[..at], out.as_bytes()].concat()),
            ];
            for (name, file) in cases {
                store::forget(&key);
                fs::write(&path, &file).unwrap();
                fs::write(&redo, &log).unwrap();
                assert_eq!(restore_agent(&key), Restored::Parked, "{name}");
                assert!(!redo.exists(), "{name}: the .redo stayed");
                assert_eq!(slot_of(&key), PARKED, "{name}");
                let back = messages(&key);
                assert_eq!(back.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids, "{name}");
                assert_eq!(back[28].text, "되살린 줄", "{name}");
                let (rows, rev) = restored_rows(&key);
                assert_eq!(rows.len(), 30, "{name}");
                assert!(page_of(&key, Some(&rev)).unchanged, "{name}");
                saved_matches(&key);
                assert_eq!(read_rows(&path).0[28].text, "되살린 줄", "{name}");
                // As it was before the next case.
                set_text(&key, &ids[28], "줄 28");
                flush();
            }
            // A .redo cut short itself is dropped: the file is as it was.
            store::forget(&key);
            let intact = fs::read(&path).unwrap();
            let (_, log, _, _) = cut_save(&key, 28, "되살린 줄");
            fs::write(&redo, &log[..log.len() - 5]).unwrap();
            assert_eq!(restore_agent(&key), Restored::Parked);
            assert_eq!(fs::read(&path).unwrap(), intact);
            assert!(!redo.exists());
            assert_eq!(messages(&key).len(), 30);
            drop_agent(&key);
        });
    }

    /// A `.redo` the restore finds for another file (one written whole since)
    /// is dropped, not put over the file, and the chat parks as the file is.
    #[test]
    fn a_restore_drops_a_redo_for_another_file() {
        crate::paths::testing::with_home("restore-redo-old", || {
            let (key, ids) = resting_chat("restoreredoold", 30);
            let path = paths::transcript_path(&key);
            let (rows, layout) = read_rows(&path);
            let mut changed = rows.clone();
            changed[28].queued = true;
            let (old_log, _) = tail_log(&path, layout.starts[28], &changed[28..]);
            // A whole save moves every row after the first, to a new file.
            set_text(&key, &ids[0], &"길게 ".repeat(40));
            flush();
            let file = fs::read(&path).unwrap();
            fs::write(redo_path(&path), &old_log).unwrap();
            assert_eq!(restart(&key), Restored::Parked);
            assert_eq!(fs::read(&path).unwrap(), file, "an old .redo changed the file");
            assert!(!redo_path(&path).exists());
            let back = messages(&key);
            assert_eq!(back.len(), 30);
            assert!(back.iter().all(|m| !m.queued));
            drop_agent(&key);
        });
    }

    /// A cut save the restore cannot finish is read in from the `.redo`, and
    /// written whole by the next save, which takes the `.redo` away. One it
    /// cannot finish, nor read the file to hand on, is read in empty and
    /// never saved, the `.redo` and the cut file kept for the next try. One
    /// whose `.redo` cannot be removed is read in, never parked with it
    /// beside its file.
    #[test]
    fn a_restore_that_cannot_finish_a_save_loads_it_and_writes_it_whole() {
        crate::paths::testing::with_home("restore-redo-fails", || {
            let (key, ids) = resting_chat("restoreredofails", 10);
            let path = paths::transcript_path(&key);
            let redo = redo_path(&path);
            unload_agent(&key);
            // The file cut where a save of row 8 was cut short, and its
            // `.redo`, named for the file as it is now: the file before the
            // cut, the `.redo`, and where the cut is.
            let cut = || {
                let (original, log, at, _) = cut_save(&key, 8, "되살린 줄");
                store::forget(&key);
                fs::write(&path, &original[..at]).unwrap();
                fs::write(&redo, &log).unwrap();
                (original, log, at)
            };
            let finished = |what: &str| {
                let back = messages(&key);
                assert_eq!(back.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids, "{what}");
                assert_eq!(back[8].text, "되살린 줄", "{what}");
            };

            // Not finished: read in from the `.redo`, and written whole.
            cut();
            let saves = hold_saves(&key);
            {
                let _fail = fail_saves(&path);
                assert_eq!(restore_agent(&key), Restored::Unsettled);
            }
            assert_eq!(slot_of(&key), LOADED);
            assert!(is_dirty(&key), "a chat its file is behind is not saved");
            assert!(redo.exists());
            finished("not finished");
            drop(saves);
            let file = inode(&key);
            flush();
            assert!(!redo.exists(), "the whole save left the .redo");
            assert_ne!(inode(&key), file, "not written whole");
            saved_matches(&key);
            finished("written whole");

            // Neither finished nor handed on: empty, never saved, all kept.
            for (name, kind) in [("an error", 0), ("not found", 1)] {
                let (original, log, at) = cut();
                {
                    let _fail = (fail_saves(&path), seam("head-fails", &path, kind));
                    assert_eq!(restore_agent(&key), Restored::Unread, "{name}");
                    assert!(messages(&key).is_empty(), "{name}: the cut file was read as the chat");
                    push_notice(&key, "user", "그 뒤 새 줄", None);
                    flush();
                }
                assert_eq!(fs::read(&redo).ok().as_ref(), Some(&log), "{name}: the .redo was written over");
                assert_eq!(fs::read(&path).unwrap(), &original[..at], "{name}: the file was written");
                store::forget(&key);
                assert_eq!(restore_agent(&key), Restored::Parked, "{name}");
                finished(name);
                assert!(!redo.exists(), "{name}");
            }

            // Finished, and its `.redo` cannot be removed: read in.
            cut();
            {
                let _stays = seam("redo-stays", &path, 0);
                assert_eq!(restore_agent(&key), Restored::Unsettled);
                assert!(redo.exists());
            }
            assert_eq!(slot_of(&key), LOADED);
            finished("its .redo stays");
            assert_eq!(park(&key, Duration::ZERO), Err(Busy::Unsettled));
            drop_agent(&key);
        });
    }

    /// A `.redo` that is there and cannot be read, or one beside a file that
    /// cannot be looked at, is not taken for none: the read fails, the
    /// `.redo` and the cut file stay as they are, and the next read that can
    /// finishes the save.
    #[test]
    fn a_redo_that_cannot_be_read_is_kept() {
        crate::paths::testing::with_home("redo-look-fails", || {
            for (name, which) in [("the .redo", LOOK_REDO), ("the file", LOOK_FILE)] {
                let (key, ids) = resting_chat("redolookfails", 10);
                let path = paths::transcript_path(&key);
                let redo = redo_path(&path);
                let (original, log, at, _) = cut_save(&key, 8, "되살린 줄");
                store::forget(&key);
                fs::write(&path, &original[..at]).unwrap();
                fs::write(&redo, &log).unwrap();
                {
                    let _fails = seam("look-fails", &path, which);
                    assert_eq!(restore_agent(&key), Restored::Unread, "{name}");
                    flush();
                }
                assert_eq!(fs::read(&redo).ok().as_ref(), Some(&log), "{name}: the .redo was dropped");
                assert_eq!(fs::read(&path).unwrap(), &original[..at], "{name}: the file was written");
                store::forget(&key);
                assert_eq!(restore_agent(&key), Restored::Parked, "{name}");
                let back = messages(&key);
                assert_eq!(back.iter().map(|m| m.id.clone()).collect::<Vec<_>>(), ids, "{name}");
                assert_eq!(back[8].text, "되살린 줄", "{name}");
                assert!(!redo.exists(), "{name}: the .redo stayed");
                drop_agent(&key);
            }
        });
    }

    /// A chat whose file cannot be read at restore (no permission, or a read
    /// that fails part way) is read in empty and never saved over its file.
    /// Each save tries the file again: once it reads, the rows this run
    /// added go after its own, and none is lost.
    #[cfg(unix)]
    #[test]
    fn a_restore_of_a_file_it_cannot_read_never_saves_over_it() {
        use std::os::unix::fs::PermissionsExt;
        crate::paths::testing::with_home("restore-unread", || {
            let (key, mut ids) = resting_chat("restoreunread", 3);
            let path = paths::transcript_path(&key);
            let before = fs::read(&path).unwrap();
            let mode = |m| fs::set_permissions(&path, fs::Permissions::from_mode(m)).unwrap();
            let ids_of = |key: &str| messages(key).iter().map(|m| m.id.clone()).collect::<Vec<_>>();
            let push = |ids: &mut Vec<String>, text: &str| {
                push_user(&key, "user", text);
                ids.push(messages(&key).last().expect("pushed").id.clone());
            };
            store::forget(&key);
            mode(0o000);
            if fs::read(&path).is_ok() {
                // Root reads anything: nothing to show.
                mode(0o644);
                drop_agent(&key);
                return;
            }
            assert_eq!(restore_agent(&key), Restored::Unread);
            assert_eq!(slot_of(&key), LOADED);
            push(&mut ids, "못 들어간 줄");
            flush();
            mode(0o644);
            assert_eq!(fs::read(&path).unwrap(), before, "the file changed while it could not be read");
            // It reads now: the next save puts this run's rows after its own.
            push(&mut ids, "들어간 줄");
            flush();
            assert!(fs::read(&path).unwrap().starts_with(&before), "the file's rows were written over");
            assert_eq!(ids_of(&key), ids);
            store::forget(&key);
            assert_eq!(restore_agent(&key), Restored::Parked);
            assert_eq!(ids_of(&key), ids, "this run's rows were lost");

            // A read that fails part way through, at restore and at the save
            // after it.
            let before = fs::read(&path).unwrap();
            store::forget(&key);
            {
                let _fails = seam("read-fails", &path, 10);
                assert_eq!(restore_agent(&key), Restored::Unread);
                push(&mut ids, "또 못 들어간 줄");
                flush();
                assert_eq!(fs::read(&path).unwrap(), before, "the file changed while it could not be read");
            }
            push(&mut ids, "또 들어간 줄");
            flush();
            store::forget(&key);
            assert_eq!(restore_agent(&key), Restored::Parked);
            assert_eq!(ids_of(&key), ids, "this run's rows were lost");
            drop_agent(&key);
        });
    }

    /// A key with no file is restored as an empty chat in memory, written
    /// whole by its first save.
    #[test]
    fn a_restore_with_no_file_gives_an_empty_chat_written_whole() {
        crate::paths::testing::with_home("restore-none", || {
            let key = unique("restorenone");
            assert_eq!(restore_agent(&key), Restored::Empty);
            assert_eq!(slot_of(&key), LOADED);
            assert!(messages(&key).is_empty());
            assert!(!paths::transcript_path(&key).exists());
            push_user(&key, "user", "첫 줄");
            flush();
            assert_eq!(file_lines(&key).len(), 1);
            drop_agent(&key);
        });
    }

    /// A restore of a chat in the map already leaves it as it is, and says
    /// which it is: a loaded one keeps what memory has not saved yet, unsaved,
    /// and its turn; a parked one stays parked, its file not read in.
    #[test]
    fn a_restore_leaves_a_chat_in_the_map_as_it_is() {
        crate::paths::testing::with_home("restore-loaded", || {
            let (key, _) = resting_chat("restoreloaded", 3);
            // Unsaved until the test says: the restore is what must not save it.
            let saves = hold_saves(&key);
            push_user(&key, "user", "아직 저장 안 된 줄");
            cancel_expect(&key);
            let gen = begin_turn(&key);
            assert!(is_dirty(&key));
            assert_eq!(restore_agent(&key), Restored::Loaded);
            assert_eq!(slot_of(&key), LOADED);
            assert_eq!(messages(&key).len(), 4);
            assert!(is_dirty(&key), "what memory had was saved");
            assert_eq!(file_lines(&key).len(), 3, "the restore wrote the chat");
            assert_eq!(
                store::with_resident(&key, |c| (c.turn_gen, c.expecting)),
                Some((gen, true)),
                "the turn started over"
            );
            end_turn(&key);
            drop(saves);

            park_now(&key);
            assert_eq!(restore_agent(&key), Restored::Parked);
            assert_eq!(slot_of(&key), PARKED);
            assert_eq!(store::reloads_of(&key), 0, "the parked chat was read in");
            assert_eq!(messages(&key).len(), 4);
            drop_agent(&key);
        });
    }

    /// A restore of a chat in memory while another thread writes to it loses
    /// none of the lines: nothing read from the file is put over memory.
    #[test]
    fn a_restore_of_a_chat_being_written_loses_nothing() {
        crate::paths::testing::with_home("restore-racing", || {
            const LINES: usize = 300;
            let (key, _) = resting_chat("restoreracing", 3);
            // The writer stops at a few lines until one more restore is done, so
            // restores land between its lines however the threads are scheduled.
            // A failed restore drops the sender, which lets the writer go on.
            let (restored, restore_done) = std::sync::mpsc::channel();
            let writer = {
                let key = key.clone();
                std::thread::spawn(move || {
                    for i in 0..LINES {
                        if i % 100 == 50 {
                            while restore_done.try_recv().is_ok() {}
                            let _ = restore_done.recv();
                        }
                        push_notice(&key, "user", &format!("쓰는 줄 {i}"), None);
                    }
                })
            };
            let mut restores = 0;
            while !writer.is_finished() {
                assert_eq!(restore_agent(&key), Restored::Loaded);
                restores += 1;
                let _ = restored.send(());
            }
            writer.join().unwrap();
            assert!(restores >= LINES / 100, "only {restores} restores while it was written");
            assert_eq!(messages(&key).len(), 3 + LINES, "a line written during a restore was lost");
            flush();
            assert_eq!(file_lines(&key).len(), 3 + LINES);
            drop_agent(&key);
        });
    }

    /// A card in a chat parked at restore is found by its id, and answered
    /// where it is: the asker's chat is read in for it, and no other.
    #[test]
    fn a_card_in_a_restored_chat_is_found_without_loading_it() {
        crate::paths::testing::with_home("restore-card", || {
            let asker = unique("restoreasker");
            push_user(&asker, "user", "물어봐 줘");
            let card = attach_choice(&asker, None, a_card("어느 쪽?"));
            let id = card.choice.as_ref().unwrap().id.clone();
            resolve_choice(&asker, &id, &[vec!["A".into()]], &[], &[], false);
            cancel_expect(&asker);
            let (other, _) = resting_chat("restoreother", 2);
            for key in [&asker, &other] {
                assert_eq!(restart(key), Restored::Parked);
            }

            let (key, row, found) = choice_by_id(&id).expect("the card was not found");
            assert_eq!((key.as_str(), row.as_str()), (asker.as_str(), card.id.as_str()));
            assert_eq!(found.state, ChoiceState::Answered);
            assert_eq!(slot_of(&asker), PARKED);

            let closed = resolve_choice(&asker, &id, &[], &[], &[], true).expect("not answered");
            assert_eq!(closed.state, ChoiceState::Closed);
            assert_eq!(slot_of(&asker), LOADED);
            assert_eq!(slot_of(&other), PARKED, "a chat without the card was read in");
            flush();
            let state = read_rows(&paths::transcript_path(&asker))
                .0
                .into_iter()
                .find_map(|m| m.choice.filter(|c| c.id == id))
                .map(|c| c.state);
            assert_eq!(state, Some(ChoiceState::Closed));
            for key in [&asker, &other] {
                drop_agent(key);
            }
        });
    }

    /// A chat not in the map that is asked for (a remote member's, when its
    /// link connects) is put in as a boot puts it in: parked from one pass
    /// over its file when nothing waits in it, read in when a card waits.
    #[test]
    fn ensure_loaded_parks_a_resting_chat_it_puts_in() {
        crate::paths::testing::with_home("ensure-restore", || {
            let (rest, _) = resting_chat("ensurerest", 3);
            let asks = unique("ensureasks");
            push_user(&asks, "user", "물어봐 줘");
            attach_choice(&asks, None, a_card("어느 쪽?"));
            cancel_expect(&asks);
            let rows = as_json(&messages(&rest));
            flush();
            for key in [&rest, &asks] {
                store::forget(key);
            }

            reads_since();
            ensure_loaded(&rest);
            assert_eq!(reads_since().0, 0, "the file was read whole");
            assert_eq!(slot_of(&rest), PARKED);
            assert_eq!(store::reloads_of(&rest), 0);
            assert_eq!(as_json(&messages(&rest)), rows);
            ensure_loaded(&asks);
            assert_eq!(slot_of(&asks), LOADED);
            assert!(has_pending_choice(&asks));
            for key in [&rest, &asks] {
                drop_agent(key);
            }
        });
    }

    /// A card answered in a chat not in the map lands in it: the asker's
    /// chat, parked for it with its card ids, is found by the card's id and
    /// read in for the change.
    #[test]
    fn a_card_answered_in_a_chat_not_in_the_map_lands_in_it() {
        crate::paths::testing::with_home("ensure-card", || {
            let asker = unique("ensureasker");
            push_user(&asker, "user", "물어봐 줘");
            let card = attach_choice(&asker, None, a_card("어느 쪽?"));
            let id = card.choice.as_ref().unwrap().id.clone();
            resolve_choice(&asker, &id, &[vec!["A".into()]], &[], &[], false);
            cancel_expect(&asker);
            flush();
            store::forget(&asker);

            let closed = resolve_choice(&asker, &id, &[], &[], &[], true).expect("not answered");
            assert_eq!(closed.state, ChoiceState::Closed);
            assert_eq!(slot_of(&asker), LOADED);
            flush();
            let state = read_rows(&paths::transcript_path(&asker))
                .0
                .into_iter()
                .find_map(|m| m.choice.filter(|c| c.id == id))
                .map(|c| c.state);
            assert_eq!(state, Some(ChoiceState::Closed));
            drop_agent(&asker);
        });
    }

    /// What a boot takes: every chat file in `CREW_BENCH_TRANSCRIPTS` (a copy
    /// of a real `transcripts` folder, never the live one), or eight made-up
    /// chats of 10,000 rows, restored as a boot restores them, then read in
    /// whole as a boot read them before. The process's resident size and,
    /// on macOS, its footprint and what malloc holds allocated after each,
    /// and how long each took. Run with
    /// `CREW_BENCH_TRANSCRIPTS=<copy> cargo test --release boot_memory_bench
    /// -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn boot_memory_bench() {
        fn rss_mb() -> f64 {
            let out = std::process::Command::new("ps")
                .args(["-o", "rss=", "-p", &std::process::id().to_string()])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().parse::<f64>().unwrap_or(0.0) / 1024.0
        }
        /// macOS's `footprint` of this process ("77 MB"), and its peak.
        fn footprint() -> String {
            std::process::Command::new("footprint")
                .arg(std::process::id().to_string())
                .output()
                .ok()
                .and_then(|out| {
                    let text = String::from_utf8_lossy(&out.stdout).into_owned();
                    let size = |word: &str| -> Option<String> {
                        let at = text.find(word)?;
                        Some(text[at + word.len()..].split('(').next()?.trim().lines().next()?.trim().to_string())
                    };
                    Some(format!("{} (peak {})", size("Footprint:")?, size("Peak:").unwrap_or_else(|| "?".into())))
                })
                .unwrap_or_else(|| "?".into())
        }
        /// What malloc holds allocated, as `vmmap` counts it: the
        /// ALLOCATED column of its MALLOC ZONE total ("129.1M").
        fn allocated() -> String {
            std::process::Command::new("vmmap")
                .args(["--summary", &std::process::id().to_string()])
                .output()
                .ok()
                .and_then(|out| {
                    let text = String::from_utf8_lossy(&out.stdout).into_owned();
                    // The zone table's own header, not the region rows that
                    // point to it ("see MALLOC ZONE table below").
                    let zones = &text[text.find("\nMALLOC ZONE")?..];
                    let total = zones.lines().find(|l| l.starts_with("TOTAL"))?;
                    Some(total.split_whitespace().nth(6)?.to_string())
                })
                .unwrap_or_else(|| "?".into())
        }
        crate::paths::testing::with_home("bootbench", || {
            let keys: Vec<String> = match std::env::var("CREW_BENCH_TRANSCRIPTS") {
                Ok(dir) => {
                    let into = paths::transcripts_dir();
                    fs::create_dir_all(&into).unwrap();
                    let mut keys = Vec::new();
                    for entry in fs::read_dir(dir).unwrap().flatten() {
                        let path = entry.path();
                        if path.extension().is_none_or(|e| e != "jsonl") {
                            continue;
                        }
                        let key = format!("bootbench-{}", path.file_stem().unwrap().to_string_lossy());
                        fs::copy(&path, paths::transcript_path(&key)).unwrap();
                        keys.push(key);
                    }
                    keys
                }
                Err(_) => {
                    let keys = big_chats("bootbench", 8, 10_000);
                    keys.iter().for_each(|k| store::forget(k));
                    keys
                }
            };
            let bytes: u64 = keys.iter().map(|k| fs::metadata(paths::transcript_path(k)).unwrap().len()).sum();
            let before = (rss_mb(), footprint(), allocated());
            let started = Instant::now();
            let restored: Vec<Restored> = keys.iter().map(|k| restore_agent(k)).collect();
            let restore_took = started.elapsed();
            let parked = restored.iter().filter(|r| **r == Restored::Parked).count();
            let after_restore = (rss_mb(), footprint(), allocated());
            for key in &keys {
                store::forget(key);
            }
            let started = Instant::now();
            keys.iter().for_each(|k| load_agent(k));
            let load_took = started.elapsed();
            let after_load = (rss_mb(), footprint(), allocated());
            eprintln!(
                "boot bench: {} chats, {:.1} MB of files. Before: RSS {:.0} MB, footprint {}, allocated {}. \
                 Restore ({parked} parked) in {restore_took:?}: RSS {:.0} MB, footprint {}, allocated {}. \
                 Load all in {load_took:?}: RSS {:.0} MB, footprint {}, allocated {}.",
                keys.len(),
                bytes as f64 / 1e6,
                before.0,
                before.1,
                before.2,
                after_restore.0,
                after_restore.1,
                after_restore.2,
                after_load.0,
                after_load.1,
                after_load.2,
            );
            for key in &keys {
                store::forget(key);
            }
        });
    }

    /// Parks race writes and looks. Writers add rows to eight chats, and now
    /// and then change one of their own or mark it queued and back; one
    /// thread parks every chat it can, over and over; one reads pages, the
    /// summary and every row. With `drops`, a chat is now and then removed
    /// whole. With `streams`, rows are about 1 KB, so a file is longer than a
    /// read takes in at once, and one more thread reads each chat's file a
    /// line at a time and its rows as a look does: every line whole and a
    /// row, and the rows the first of the chat's, in order. At the end each
    /// chat, in memory and in its file, holds every row each writer sent
    /// since the last removal, once, in the order it sent them, with its last
    /// text, and no `.redo` is left. With `restores`, each chat starts from a
    /// file of twenty rows a boot restores, and one more thread restarts a
    /// chat now and then, as a daemon that stops and starts again: saved, out
    /// of memory, and restored from its file while the writers go on; those
    /// twenty rows stay first, as they were.
    fn parks_race_writes(tag: &str, drops: bool, streams: bool, restores: bool) {
        use std::hash::Hasher;
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        use std::sync::{Arc, RwLock};
        const KEYS: usize = 8;
        const WRITERS: usize = 6;
        let keys: Arc<Vec<String>> = Arc::new((0..KEYS).map(|k| unique(&format!("{tag}{k}"))).collect());
        // What each writer sent to each chat, in order: the row and its text now.
        let sent: Arc<Vec<Vec<Mutex<Vec<(String, String)>>>>> = Arc::new(
            (0..KEYS).map(|_| (0..WRITERS).map(|_| Mutex::new(Vec::new())).collect()).collect(),
        );
        // Held to write, and taken whole to remove a chat with what it was sent.
        let gates: Arc<Vec<RwLock<()>>> = Arc::new((0..KEYS).map(|_| RwLock::new(())).collect());
        let stop = Arc::new(AtomicBool::new(false));
        // Each writer's rows come in the order it sent them: ids count up.
        let in_order = |rows: &[ChatMessage]| {
            for w in 0..WRITERS {
                let seq: Vec<u64> = rows
                    .iter()
                    .filter(|m| m.from == format!("w{w}"))
                    .map(|m| m.id.rsplit('-').next().unwrap().parse().unwrap())
                    .collect();
                assert!(seq.windows(2).all(|p| p[0] < p[1]), "w{w}'s rows out of order or twice: {seq:?}");
            }
        };

        let pad: Arc<str> = if streams { "가".repeat(300).into() } else { "".into() };
        // What each chat's file held before a boot restored it.
        let first: Vec<Vec<(String, String)>> = keys
            .iter()
            .map(|key| {
                if !restores {
                    return Vec::new();
                }
                let rows: Vec<(String, String)> = (0..20)
                    .map(|i| {
                        let text = format!("처음 {i}");
                        (push_notice(key, "orig", &text, None).id, text)
                    })
                    .collect();
                flush();
                store::forget(key);
                assert_eq!(restore_agent(key), Restored::Parked, "{key}");
                rows
            })
            .collect();
        // The ids of rows in order, as one number: a prefix of a chat's ids
        // has the hash its rows had after that many.
        fn ids_hash<'a>(ids: impl IntoIterator<Item = &'a str>) -> u64 {
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            for id in ids {
                hash.write(id.as_bytes());
                hash.write_u8(0xff);
            }
            hash.finish()
        }

        // How far the race got, read while it runs: parks, removals,
        // restarts, restarts that came back parked.
        let progress: Arc<[AtomicUsize; 4]> = Arc::new(Default::default());
        // Writes are paced by parks, not by the clock: a writer that is more
        // than this many writes a park ahead waits for the next park. A slow
        // disk (a Windows runner saved a pinned chat whole, 70,000 writes to
        // 17 parks in 30 s) then still sees parks race the writes, and the
        // files stay the size the race needs. A fast one never waits (about
        // 25 writes a park).
        const WRITES_PER_PARK: usize = 100;
        let written = Arc::new(AtomicUsize::new(0));
        let writers: Vec<_> = (0..WRITERS)
            .map(|w| {
                let (keys, sent, gates, stop, pad) = (keys.clone(), sent.clone(), gates.clone(), stop.clone(), pad.clone());
                let (progress, written) = (progress.clone(), written.clone());
                std::thread::spawn(move || {
                    let mut seed = 0x9e37_79b9_7f4a_7c15u64 ^ ((w as u64 + 1) * 0x2545_f491);
                    let mut next = move |n: usize| {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        (seed % n as u64) as usize
                    };
                    let mut n = 0usize;
                    while !stop.load(Ordering::Relaxed) {
                        let k = next(KEYS);
                        let gate = gates[k].read().unwrap();
                        let mut mine = sent[k][w].lock().unwrap();
                        match next(10) {
                            0 | 1 if !mine.is_empty() => {
                                let at = mine.len() - 1 - next(mine.len().min(3));
                                let text = format!("w{w}-{n} 고침{pad}");
                                set_text(&keys[k], &mine[at].0, &text);
                                mine[at].1 = text;
                            }
                            2 if !mine.is_empty() => {
                                let id = mine.last().unwrap().0.clone();
                                set_queued(&keys[k], &id, true);
                                set_queued(&keys[k], &id, false);
                            }
                            _ => {
                                let text = format!("w{w}-{n}{pad}");
                                let id = push_notice(&keys[k], &format!("w{w}"), &text, None).id;
                                mine.push((id, text));
                            }
                        }
                        drop((mine, gate));
                        n += 1;
                        written.fetch_add(1, Ordering::Relaxed);
                        // A bot at work makes a few changes a second, not
                        // thousands: a pause now and then lets a park in.
                        std::thread::sleep(Duration::from_micros(200 + next(2_000) as u64));
                        while !stop.load(Ordering::Relaxed)
                            && written.load(Ordering::Relaxed) > (progress[0].load(Ordering::Relaxed) + 1) * WRITES_PER_PARK
                        {
                            std::thread::sleep(Duration::from_millis(1));
                        }
                    }
                    n
                })
            })
            .collect();
        let parker = {
            let (keys, stop, progress) = (keys.clone(), stop.clone(), progress.clone());
            std::thread::spawn(move || {
                let mut parked = 0;
                while !stop.load(Ordering::Relaxed) {
                    // Only this test's chats: others in the map are not ours to park.
                    let now = park_idle(Duration::ZERO, |key| keys.iter().any(|k| k == key));
                    parked += now;
                    progress[0].fetch_add(now, Ordering::Relaxed);
                    std::thread::yield_now();
                }
                parked
            })
        };
        let reader = {
            let (keys, stop) = (keys.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut reads = 0;
                while !stop.load(Ordering::Relaxed) {
                    for key in keys.iter() {
                        in_order(&messages_page(key, None, None, 50, None, None, None).expect("a page").messages);
                        std::hint::black_box(summary(key, false));
                        in_order(&messages(key));
                    }
                    let mut rows: HashMap<String, Vec<ChatMessage>> = HashMap::new();
                    for_each_message(|key, m| {
                        if keys.iter().any(|k| k == key) {
                            rows.entry(key.to_string()).or_default().push(m.clone());
                        }
                    });
                    rows.values().for_each(|rows| in_order(rows));
                    reads += 1;
                }
                reads
            })
        };
        // Each view a look a line at a time gave: which chat, how many rows,
        // and the hash of their ids.
        let streamer = streams.then(|| {
            let (keys, stop) = (keys.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut views: Vec<(usize, usize, u64)> = Vec::new();
                while !stop.load(Ordering::Relaxed) {
                    for (k, key) in keys.iter().enumerate() {
                        let mut lines = Vec::new();
                        let read = for_each_stored_line(&paths::transcript_path(key), |line| {
                            assert!(line.ends_with(b"\n"), "{key}: half a line");
                            lines.push(row_of(line).unwrap_or_else(|| panic!("{key}: a line that is not a row")));
                            // Taking its time, as a search does, so saves come mid-read.
                            if lines.len() % 40 == 0 {
                                std::thread::sleep(Duration::from_micros(300));
                            }
                        });
                        if read.is_ok() {
                            in_order(&lines);
                            views.push((k, lines.len(), ids_hash(lines.iter().map(|m| m.id.as_str()))));
                        }
                        let rows = messages(key);
                        in_order(&rows);
                        views.push((k, rows.len(), ids_hash(rows.iter().map(|m| m.id.as_str()))));
                    }
                }
                views
            })
        });
        // Restarts one chat after another, as a daemon that stops and starts
        // again: saved, out of memory and restored with no writer at it
        // (a daemon that starts has none yet), while the other chats are
        // written, parked and read. A look may read it in meanwhile, and the
        // restore then leaves it as it is.
        let restorer = restores.then(|| {
            let (keys, gates, stop, progress) = (keys.clone(), gates.clone(), stop.clone(), progress.clone());
            std::thread::spawn(move || {
                let (mut restarts, mut parked) = (0, 0);
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                    let k = restarts % KEYS;
                    let _gate = gates[k].write().unwrap();
                    flush();
                    store::forget(&keys[k]);
                    let back = usize::from(restore_agent(&keys[k]) == Restored::Parked);
                    parked += back;
                    restarts += 1;
                    progress[2].fetch_add(1, Ordering::Relaxed);
                    progress[3].fetch_add(back, Ordering::Relaxed);
                }
                (restarts, parked)
            })
        });
        let dropper = drops.then(|| {
            let (keys, sent, gates, stop, progress) =
                (keys.clone(), sent.clone(), gates.clone(), stop.clone(), progress.clone());
            std::thread::spawn(move || {
                let mut dropped = 0;
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(40));
                    let k = dropped % KEYS;
                    let _gate = gates[k].write().unwrap();
                    drop_agent(&keys[k]);
                    for mine in &sent[k] {
                        mine.lock().unwrap().clear();
                    }
                    dropped += 1;
                    progress[1].fetch_add(1, Ordering::Relaxed);
                }
                dropped
            })
        });

        // At least 1.2 s, and on until each racer has had its turns: a
        // loaded machine gives the threads fewer, and the race is what is
        // tested, not how fast it runs. The writers wait for the parks, so
        // the turns come; the two minutes only end a race that hangs.
        let started = Instant::now();
        let enough = || {
            let got = |i: usize| progress[i].load(Ordering::Relaxed);
            let reloads: usize = keys.iter().map(|k| store::reloads_of(k)).sum();
            got(0) > 20
                && reloads > 20
                && (!drops || got(1) > 5)
                && (!restores || (got(2) > 20 && got(3) > 5))
        };
        std::thread::sleep(Duration::from_millis(1200));
        while !enough() && started.elapsed() < Duration::from_secs(120) {
            std::thread::sleep(Duration::from_millis(50));
        }
        stop.store(true, Ordering::Relaxed);
        let written: usize = writers.into_iter().map(|w| w.join().unwrap()).sum();
        let parked = parker.join().unwrap();
        let reads = reader.join().unwrap();
        let dropped = dropper.map(|d| d.join().unwrap());
        let restarted = restorer.map(|r| r.join().unwrap());
        let views = streamer.map(|s| s.join().unwrap());
        flush();

        let reloads: usize = keys.iter().map(|k| store::reloads_of(k)).sum();
        let streamed = views.as_ref().map(Vec::len);
        eprintln!("{tag}: {written} writes, {parked} parks, {reloads} reloads, {reads} reads, {dropped:?} removals, {streamed:?} streamed views, {restarted:?} restarts (parked)");
        assert!(parked > 20, "only {parked} parks");
        assert!(reloads > 20, "only {reloads} reloads");
        assert!(dropped.is_none_or(|d| d > 5));
        assert!(restarted.is_none_or(|(all, parked)| all > 20 && parked > 5), "{restarted:?}");
        let row = |m: &ChatMessage| (m.id.clone(), m.text.clone(), m.queued);
        for (k, key) in keys.iter().enumerate() {
            let on_disk = read_rows(&paths::transcript_path(key)).0;
            let held = store::with_existing(key, |chat| chat.messages.to_vec()).unwrap_or_default();
            assert_eq!(held.iter().map(row).collect::<Vec<_>>(), on_disk.iter().map(row).collect::<Vec<_>>(), "{key}: the file is not the chat");
            assert!(held.iter().all(|m| !m.queued), "{key}: a line left queued");
            let held_first: Vec<(String, String)> = held.iter().take(first[k].len()).map(|m| (m.id.clone(), m.text.clone())).collect();
            assert_eq!(held_first, first[k], "{key}: the rows its file had");
            let mut total = first[k].len();
            for (w, mine) in sent[k].iter().enumerate() {
                let mine = mine.lock().unwrap();
                let theirs: Vec<(String, String)> = held
                    .iter()
                    .filter(|m| m.from == format!("w{w}"))
                    .map(|m| (m.id.clone(), m.text.clone()))
                    .collect();
                assert_eq!(theirs, *mine, "{key}: w{w}'s rows");
                total += mine.len();
            }
            assert_eq!(held.len(), total, "{key}: rows nobody sent");
            assert!(!redo_path(&paths::transcript_path(key)).exists(), "{key}: a .redo was left");
            if let Some(views) = &views {
                // Rows only come after the ones there: each view is the first rows.
                let mut hash = std::collections::hash_map::DefaultHasher::new();
                let mut prefix = vec![hash.finish()];
                for m in &held {
                    hash.write(m.id.as_bytes());
                    hash.write_u8(0xff);
                    prefix.push(hash.finish());
                }
                for (_, len, seen) in views.iter().filter(|(of, ..)| *of == k) {
                    assert_eq!(prefix.get(*len), Some(seen), "{key}: a look saw rows that are not its first {len}");
                }
            }
            drop_agent(key);
        }
    }

    #[test]
    fn a_park_racing_writes_loses_nothing() {
        crate::paths::testing::with_home("park-race", || parks_race_writes("parkrace", false, false, false));
    }

    #[test]
    fn a_park_racing_writes_and_removals_loses_nothing() {
        crate::paths::testing::with_home("park-race-drop", || parks_race_writes("parkracedrop", true, false, false));
    }

    #[test]
    fn a_park_racing_writes_and_streamed_reads_loses_nothing() {
        crate::paths::testing::with_home("park-race-stream", || parks_race_writes("parkracestream", false, true, false));
    }

    /// Restores race writes, parks and looks: a chat restarted while it is
    /// written to, parked and read loses no row, and keeps no row twice.
    #[test]
    fn a_restore_racing_writes_loses_nothing() {
        crate::paths::testing::with_home("restore-race", || parks_race_writes("restorerace", false, false, true));
    }

    /// What the reads and the save that copied a whole chat cost on the
    /// largest chat file in `CREW_BENCH_TRANSCRIPTS` (a copy of a real
    /// `transcripts` folder, never the live one), or a made-up chat of
    /// 30,000 rows: one step a run, named by `CREW_BENCH_STEP`, so each
    /// starts from a fresh process.
    ///
    /// - `save`: a whole save of it, loaded (`flush` with every row changed).
    /// - `recap`: a prompt-mode turn's recap of it, loaded, then `recap`.
    /// - `recap-parked`: the same, parked.
    /// - `stop`: a stop's look at its open cards and their closing, with one
    ///   card open at its end.
    ///
    /// Prints how long the step took, the most malloc held in use above
    /// where it started (sampled every 250 µs), the process's footprint at
    /// its peak during the step above where it started, and the footprint
    /// after it. Run with `CREW_BENCH_TRANSCRIPTS=<copy> CREW_BENCH_STEP=save
    /// cargo test --release copies_bench -- --ignored --nocapture`.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn copies_bench() {
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc;
        extern "C" {
            fn proc_reset_footprint_interval(pid: libc::c_int) -> libc::c_int;
        }
        /// The footprint now, and its peak since the last reset.
        fn footprint() -> (f64, f64) {
            let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
            let pid = std::process::id() as libc::c_int;
            let ok = unsafe {
                libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, &mut info as *mut _ as *mut libc::rusage_info_t)
            };
            assert_eq!(ok, 0);
            (info.ri_phys_footprint as f64 / 1e6, info.ri_interval_max_phys_footprint as f64 / 1e6)
        }
        fn in_use() -> u64 {
            let mut stats: libc::malloc_statistics_t = unsafe { std::mem::zeroed() };
            unsafe { libc::malloc_zone_statistics(std::ptr::null_mut(), &mut stats) };
            stats.size_in_use as u64
        }
        /// `step` timed, with the most malloc held in use above the start
        /// and the footprint's peak above the start, then the footprint after.
        fn measure<R>(what: &str, step: impl FnOnce() -> R) -> R {
            let stop = Arc::new(AtomicBool::new(false));
            let start = in_use();
            let most = Arc::new(AtomicU64::new(start));
            let sampler = {
                let (stop, most) = (stop.clone(), most.clone());
                std::thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        most.fetch_max(in_use(), Ordering::Relaxed);
                        std::thread::sleep(Duration::from_micros(250));
                    }
                })
            };
            std::thread::sleep(Duration::from_millis(5));
            let (before, _) = footprint();
            unsafe { proc_reset_footprint_interval(std::process::id() as libc::c_int) };
            let started = Instant::now();
            let out = step();
            let took = started.elapsed();
            let (after, peak) = footprint();
            most.fetch_max(in_use(), Ordering::Relaxed);
            stop.store(true, Ordering::Relaxed);
            sampler.join().unwrap();
            let held = most.load(Ordering::Relaxed).saturating_sub(start) as f64 / 1e6;
            eprintln!(
                "copies bench: {what} in {:.1} ms, malloc in use peak +{held:.1} MB, \
                 footprint peak +{:.1} MB, footprint {before:.0} -> {after:.0} MB",
                took.as_secs_f64() * 1e3,
                peak - before,
            );
            out
        }
        crate::paths::testing::with_home("copiesbench", || {
            let key = "copiesbench-big".to_string();
            let path = paths::transcript_path(&key);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            match std::env::var("CREW_BENCH_TRANSCRIPTS") {
                Ok(dir) => {
                    let biggest = fs::read_dir(dir)
                        .unwrap()
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
                        .max_by_key(|p| fs::metadata(p).map(|m| m.len()).unwrap_or(0))
                        .expect("a chat file");
                    fs::copy(&biggest, &path).unwrap();
                }
                Err(_) => {
                    let made = big_chats("copiesbench-made", 1, 30_000).remove(0);
                    flush();
                    store::forget(&made);
                    fs::rename(paths::transcript_path(&made), &path).unwrap();
                }
            }
            let bytes = fs::metadata(&path).unwrap().len();
            let step = std::env::var("CREW_BENCH_STEP").unwrap_or_else(|_| "save".into());
            if step == "recap-parked" {
                let restored = restore_agent(&key);
                assert_eq!(restored, Restored::Parked, "something waits in the biggest chat");
            } else {
                load_agent(&key);
            }
            let rows = store::with_resident(&key, |chat| chat.messages.len());
            eprintln!(
                "copies bench: {step}, {:.1} MB file, {rows:?} rows in memory, footprint {:.0} MB, malloc in use {:.1} MB",
                bytes as f64 / 1e6,
                footprint().0,
                in_use() as f64 / 1e6,
            );
            // Let the reading settle.
            std::thread::sleep(Duration::from_millis(200));
            match step.as_str() {
                "save" => {
                    store::with_resident(&key, |chat| chat.messages.touch(0));
                    mark_dirty(&key, &path);
                    measure("whole save", flush);
                }
                "recap" | "recap-parked" => {
                    let last = find_last(&key, |m| Some(m.id.clone())).into_iter().collect::<Vec<_>>();
                    let prior = measure("prompt-mode recap", || prior_recap_excluding(&key, &last));
                    let whole = measure("recap", || recap(&key));
                    eprintln!(
                        "copies bench: recaps of {} and {} chars",
                        prior.map_or(0, |r| r.chars().count()),
                        whole.map_or(0, |r| r.chars().count())
                    );
                    if step == "recap-parked" {
                        assert_eq!(store::slot_of(&key), Some(store::SlotKind::Parked));
                    }
                }
                "stop" => {
                    let row = attach_choice(&key, None, a_card("계속할까요?"));
                    let card = row.choice.expect("a card");
                    cancel_expect(&key);
                    flush();
                    std::thread::sleep(Duration::from_millis(200));
                    let closed = measure("stop", || {
                        let open: Vec<String> = pending_choices(&key).iter().map(|c| c.id.clone()).collect();
                        let closed = close_pending_choices(&key);
                        assert_eq!(open, closed);
                        closed
                    });
                    assert!(closed.contains(&card.id));
                }
                other => panic!("no step {other}"),
            }
            drop_agent(&key);
        });
    }

    /// What parking saves: every chat file in `CREW_BENCH_TRANSCRIPTS` (a copy
    /// of a real `transcripts` folder, never the live one), or eight made-up
    /// chats of 10,000 rows, loaded, then parked, with the process's resident
    /// size and, on macOS, its footprint after each. Freed pages macOS has not
    /// taken back yet stay in the resident size; the footprint leaves them
    /// out. Run with `CREW_BENCH_TRANSCRIPTS=<copy> cargo test --release
    /// park_memory_bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn park_memory_bench() {
        fn rss_mb() -> f64 {
            let out = std::process::Command::new("ps")
                .args(["-o", "rss=", "-p", &std::process::id().to_string()])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().parse::<f64>().unwrap_or(0.0) / 1024.0
        }
        /// macOS's `footprint` of this process, as it says it ("77 MB").
        fn footprint() -> String {
            std::process::Command::new("footprint")
                .arg(std::process::id().to_string())
                .output()
                .ok()
                .and_then(|out| {
                    let text = String::from_utf8_lossy(&out.stdout).into_owned();
                    let at = text.find("Footprint:")?;
                    let size = text[at + "Footprint:".len()..].split('(').next()?.trim().to_string();
                    Some(size)
                })
                .unwrap_or_else(|| "?".into())
        }
        crate::paths::testing::with_home("pmbench", || {
            let before = rss_mb();
            let keys: Vec<String> = match std::env::var("CREW_BENCH_TRANSCRIPTS") {
                Ok(dir) => {
                    let into = paths::transcripts_dir();
                    fs::create_dir_all(&into).unwrap();
                    let mut keys = Vec::new();
                    for entry in fs::read_dir(dir).unwrap().flatten() {
                        let path = entry.path();
                        if path.extension().is_none_or(|e| e != "jsonl") {
                            continue;
                        }
                        let key = format!("pmbench-{}", path.file_stem().unwrap().to_string_lossy());
                        fs::copy(&path, paths::transcript_path(&key)).unwrap();
                        load_agent(&key);
                        keys.push(key);
                    }
                    keys
                }
                Err(_) => big_chats("pmbench", 8, 10_000),
            };
            let bytes: u64 = keys.iter().map(|k| fs::metadata(paths::transcript_path(k)).unwrap().len()).sum();
            let loaded = rss_mb();
            let loaded_fp = footprint();
            let started = Instant::now();
            let parked = keys.iter().filter(|k| park(k, Duration::ZERO).is_ok()).count();
            let took = started.elapsed();
            let after = rss_mb();
            let after_fp = footprint();
            eprintln!(
                "park bench: {} chats, {:.1} MB of files; RSS {before:.0} MB before, {loaded:.0} MB loaded, {after:.0} MB after parking {parked} in {took:?}; footprint {loaded_fp} loaded, {after_fp} parked",
                keys.len(),
                bytes as f64 / 1e6,
            );
            for key in &keys {
                unload_agent(key);
            }
        });
    }

    /// How long a big chat takes to read in:
    /// `cargo test --release parse_bench -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn parse_bench() {
        crate::paths::testing::with_home("pbench", || {
            let keys = big_chats("pbench", 1, 10_000);
            let path = paths::transcript_path(&keys[0]);
            let size = fs::metadata(&path).unwrap().len();
            let mut times = Vec::new();
            for _ in 0..7 {
                let at = Instant::now();
                let (rows, _) = read_rows(&path);
                times.push(at.elapsed().as_secs_f64() * 1000.0);
                assert_eq!(rows.len(), 10_000);
            }
            let first = times[0];
            times.sort_by(|a, b| a.partial_cmp(b).unwrap());
            eprintln!(
                "parse bench: {:.1} MB, first {first:.1} ms, median {:.1} ms",
                size as f64 / 1e6,
                times[times.len() / 2]
            );
            drop_agent(&keys[0]);
        });
    }

    fn unique(prefix: &str) -> String {
        format!(
            "{prefix}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        )
    }

    fn file_rows(agent: &str) -> Vec<ChatMessage> {
        messages(agent)
            .into_iter()
            .filter(|m| m.kind == Some(MessageKind::File))
            .collect()
    }

    /// `crew show` retried after a failed answer: each try is a tool call
    /// and then the file. The card keeps one row, touched each time.
    #[test]
    fn showing_the_same_file_again_on_its_card_adds_no_row() {
        crate::paths::testing::with_home("transcript-reshow", || {
            let agent = &unique("reshow");
            push_user(agent, "user", "show me the preview");
            let show = |call: &str| {
                let cmd = r#"{"command":"crew show /tmp/a.html"}"#;
                push_tool(agent, Some(call), "Bash", cmd);
                push_file(agent, "/tmp/a.html")
            };
            let first = show("c1");
            let again = show("c2");
            let third = show("c3");
            let rows = file_rows(agent);
            assert_eq!(rows.len(), 1, "{rows:?}");
            assert_eq!(again.id, first.id);
            assert_eq!(third.id, first.id);
            assert!(again.ts > first.ts && third.ts > again.ts, "touched");
            assert_eq!(rows[0].ts, third.ts);
            // Kept on disk the same way.
            flush();
            let saved = std::fs::read_to_string(paths::transcript_path(agent)).expect("saved");
            assert_eq!(saved.matches("\"kind\":\"file\"").count(), 1, "{saved}");
            drop_agent(agent);
        });
    }

    #[test]
    fn another_file_or_a_later_card_still_gets_its_own_row() {
        crate::paths::testing::with_home("transcript-reshow-new", || {
            let agent = &unique("reshow-new");
            push_user(agent, "user", "show both");
            push_file(agent, "/tmp/a.html");
            push_file(agent, "/tmp/b.html");
            // Another line of the same file is another place to open.
            push_file(agent, "/tmp/a.html:12");
            assert_eq!(file_rows(agent).len(), 3);
            // A new card, after the user spoke: the file is shown anew.
            push_user(agent, "user", "and again");
            push_file(agent, "/tmp/a.html");
            let rows = file_rows(agent);
            assert_eq!(rows.len(), 4);
            assert_eq!(rows[3].text, "/tmp/a.html");
            drop_agent(agent);
        });
    }

    #[test]
    fn strip_csi_and_cr() {
        let raw = "\u{1b}[31mhello\u{1b}[0m\r\nworld\r";
        assert_eq!(normalize_text(&strip_ansi(raw)), "hello\nworld\n");
    }

    #[test]
    fn dropping_an_agent_deletes_its_transcript_file() {
        crate::paths::testing::with_home("transcript-drop", || {
            // Unique like every other id in this module: `CHATS` is
            // process-wide and the suite runs in parallel.
            let agent = &format!(
                "drop-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            push_user(agent, "user", "old session");
            flush();
            let path = paths::transcript_path(agent);
            assert!(path.exists(), "transcript should persist");
            drop_agent(agent);
            assert!(!path.exists(), "a removed agent must not leave its file");
            // A later agent reusing the id starts empty.
            load_agent(agent);
            assert!(messages(agent).is_empty());
            drop_agent(agent);
        });
    }

    /// The recap of `rows` as `recap`, `prior_recap_excluding` and
    /// `recap_since` make it of a chat in memory.
    fn recap_in(rows: &[ChatMessage], keep: impl Fn(&ChatMessage) -> bool, prior: bool) -> Option<String> {
        recap_newest_first(rows.iter().rev().filter(|m| keep(m)), prior, &crate::secrets::masks())
    }

    #[test]
    fn recap_reads_the_chat_without_tool_rows_and_keeps_the_newest() {
        let row = |role, from: &str, text: &str, kind| ChatMessage {
            id: new_id(),
            role,
            from: from.into(),
            text: text.into(),
            ts: 0,
            queued: false,
            peer: None,
            kind,
            approval: None,
            choice: None,
            secret: None,
            secret_event: None,
            mention: false,
            answer: false,
            sub: None,
            skills: Default::default(),
        };
        let msgs = vec![
            row(
                Role::System,
                "user",
                "review this",
                Some(MessageKind::Received),
            ),
            row(Role::Assistant, "bot", "", Some(MessageKind::Tool)),
            row(Role::Assistant, "bot", "looks fine", None),
        ];
        assert_eq!(
            recap_in(&msgs, |_| true, false).as_deref(),
            Some("user: review this\n\nassistant: looks fine")
        );
        let prior = vec![
            row(Role::User, "user", "first", None),
            row(Role::Assistant, "bot", "answer", None),
            row(Role::User, "user", "second", None),
        ];
        assert_eq!(
            recap_in(&prior, |_| true, true).as_deref(),
            Some("user: first\n\nassistant: answer")
        );
        assert_eq!(recap_in(&prior[2..], |_| true, true), None);
        let handoff = row(
            Role::System,
            "bob",
            "done",
            Some(MessageKind::Handoff),
        );
        let second = row(Role::User, "user", "second", None);
        let third = row(Role::User, "user", "third", None);
        let joined = vec![
            row(Role::User, "user", "first", None),
            row(Role::Assistant, "bot", "answer", None),
            handoff.clone(),
            second.clone(),
            third.clone(),
        ];
        let skip = vec![handoff.id, second.id, third.id];
        assert_eq!(
            recap_in(&joined, |m| !skip.contains(&m.id), false).as_deref(),
            Some("user: first\n\nassistant: answer")
        );
        assert_eq!(recap_in(&msgs[1..2], |_| true, false), None);

        let long = "x".repeat(RECAP_BUDGET);
        let msgs = vec![
            row(Role::System, "user", "first", None),
            row(Role::Assistant, "bot", &long, None),
        ];
        let recap = recap_in(&msgs, |_| true, false).unwrap();
        assert!(recap.starts_with("(earlier messages left out)\n\nassistant: (start left out) x"));
        assert!(!recap.contains("first"));

        // One message over the budget keeps its end, where a report concludes.
        let report = format!("{}the conclusion", "y".repeat(RECAP_BUDGET));
        let msgs = vec![row(Role::Assistant, "bot", &report, None)];
        let recap = recap_in(&msgs, |_| true, false).unwrap();
        assert!(recap.ends_with("the conclusion"), "{recap}");
        assert!(recap.contains("assistant: (start left out) y"));
    }

    #[test]
    fn last_ts_tracks_latest_message() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "ts-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        assert_eq!(last_ts(&agent), 0);
        let msg = push_user(&agent, "user", "hi");
        assert_eq!(last_ts(&agent), msg.ts);
        assert!(msg.ts > 0);
        drop_agent(&agent);
    }

    /// A bot at work only runs tools. Nothing it said is new, so the dot stays
    /// off until a card on one of those calls waits on the user.
    #[test]
    fn a_tool_call_alone_leaves_the_chat_read() {
        crate::paths::testing::with_home("tool-read", || {
            let agent = "tool-read";
            let seen = push_user(agent, "user", "hi");
            std::thread::sleep(Duration::from_millis(5));
            let tool = push_tool(agent, Some("c1"), "Bash", "{\"command\":\"ls\"}");
            assert!(tool.ts > seen.ts);
            assert_eq!(last_ts(agent), seen.ts, "a tool call is not news");

            set_approval(agent, &tool.id, ApprovalState::Pending);
            assert_eq!(last_ts(agent), tool.ts, "a card waiting on the user is news");
            drop_agent(agent);
        });
    }

    /// 빵셔틀 only answered 가위바위보. That answer is 가위바위보's news, so
    /// 빵셔틀's own chat stays read and every row of it is tagged with the asker.
    #[test]
    fn another_bots_turn_leaves_the_chat_read() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "peer-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        let seen = push_user(&agent, "user", "안녕");
        push_system(&agent, "rival", "가위바위보 한 판", Some("rival".into()));
        set_peer(&agent, Some("rival".into()));
        on_assistant_delta(&agent, "보");
        seal_now(&agent);
        // The turn ends before its tell back goes out.
        set_peer(&agent, None);
        push_notice(&agent, "to:rival", "보", Some("rival".into()));
        assert_eq!(last_ts(&agent), seen.ts);
        let rows = messages(&agent);
        assert!(rows[1..].iter().all(|m| m.peer.as_deref() == Some("rival")));

        let reply = rows.iter().find(|m| m.role == Role::Assistant).unwrap();
        set_approval(&agent, &reply.id, ApprovalState::Pending);
        assert_eq!(
            last_ts(&agent),
            reply.ts,
            "a card waiting on the user is news"
        );

        let typed = push_user(&agent, "user", "누가 이겼어?");
        assert_eq!(typed.peer, None, "what the user typed is news");
        on_assistant_delta(&agent, "내가 이겼어");
        seal_now(&agent);
        assert!(last_ts(&agent) >= typed.ts);
        assert!(messages(&agent).last().is_some_and(|m| m.peer.is_none()));
        drop_agent(&agent);
    }

    #[test]
    fn tool_events_sharing_a_call_id_stay_one_row() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "tool-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        begin_turn(&agent);
        let opened = push_tool(&agent, Some("call-1"), "Read", "");
        push_tool(&agent, Some("call-1"), "", "{\"file_path\":\"/tmp/a.rs\"}");
        push_tool(&agent, Some("call-2"), "Bash", "{\"command\":\"ls\"}");
        let rows: Vec<_> = messages(&agent)
            .into_iter()
            .filter(|m| m.kind == Some(MessageKind::Tool))
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, opened.id);
        assert_eq!(rows[0].from, "Read");
        assert!(rows[0].text.contains("/tmp/a.rs"));
        assert_eq!(rows[1].from, "Bash");
        // A new turn must not fold into the previous turn's card.
        begin_turn(&agent);
        push_tool(&agent, Some("call-1"), "Read", "{}");
        assert_eq!(
            messages(&agent)
                .iter()
                .filter(|m| m.kind == Some(MessageKind::Tool))
                .count(),
            3
        );
        drop_agent(&agent);
    }

    fn sub_agent_id(tag: &str) -> String {
        format!(
            "{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        )
    }

    /// The row that hands a subagent its work keeps how it stood, and the
    /// header's list follows it until the next turn begins.
    #[test]
    fn a_subagents_row_keeps_how_it_ended() {
        let _home = crate::paths::testing::temp_home("transcript");
        use crate::protocol::SubState;
        let agent = sub_agent_id("subrec");
        drop_agent(&agent);
        begin_turn(&agent);
        push_subagent(&agent, "t1", "to:sub:t1:Explore", "find it");
        track_subagent(&agent, &SubChange::Start { id: "t1".into(), kind: "Explore".into(), what: "Find it".into() });
        push_subagent(&agent, "t2", "to:sub:t2:general-purpose", "do it");
        track_subagent(&agent, &SubChange::Start { id: "t2".into(), kind: "general-purpose".into(), what: String::new() });
        let live = subagents_of(&agent);
        assert_eq!(live.len(), 2);
        assert!(live.iter().all(|s| s.state == SubState::Running));
        track_subagent(&agent, &SubChange::End { id: "t1".into(), state: SubState::Done, report: Some("It is here.".into()) });
        let rows = messages(&agent);
        let first = rows[0].sub.as_ref().expect("the record is on its row");
        assert_eq!((first.kind.as_str(), first.what.as_str(), first.state), ("Explore", "Find it", SubState::Done));
        assert_eq!(first.report.as_deref(), Some("It is here."));
        assert!(first.until.is_some_and(|u| u >= first.since));
        assert_eq!(rows[1].sub.as_ref().map(|s| s.state), Some(SubState::Running));
        // The CLI went away with one still running: it is stopped, not running.
        end_subagents(&agent);
        assert!(subagents_of(&agent).is_empty());
        let rows = messages(&agent);
        assert_eq!(rows[1].sub.as_ref().map(|s| s.state), Some(SubState::Stopped));
        assert_eq!(rows[0].sub.as_ref().map(|s| s.state), Some(SubState::Done));
        drop_agent(&agent);
    }

    /// A chat whose save failed waits twice as long each time, up to a cap,
    /// and the next save that works ends the wait. Others are not held up.
    #[test]
    fn a_failing_save_waits_longer_each_time() {
        let mut backoff = Backoff::default();
        let now = Instant::now();
        let key = "bot".to_string();
        let other = "other".to_string();
        assert!(backoff.due(&key, now));
        let mut waits = Vec::new();
        for _ in 0..12 {
            backoff.failed(&key, now);
            let at = backoff.next([&key], now).unwrap();
            assert!(!backoff.due(&key, now));
            assert!(backoff.due(&key, at));
            waits.push(at - now);
        }
        assert_eq!(waits[0], WRITE_DELAY * 2);
        assert_eq!(waits[1], WRITE_DELAY * 4);
        assert!(waits.windows(2).all(|w| w[1] >= w[0]), "{waits:?}");
        assert_eq!(*waits.last().unwrap(), SAVE_BACKOFF_MOST);
        // Another chat is due at once.
        assert_eq!(backoff.next([&key, &other], now), Some(now));
        backoff.saved(&key);
        assert!(backoff.due(&key, now));
        // One no longer waiting for a save is forgotten.
        backoff.failed(&key, now);
        backoff.keep(&HashMap::new());
        assert!(backoff.due(&key, now));
    }

    /// A subagent's start and end change only its row: the save writes from
    /// there, and the file is not written whole on each event.
    #[test]
    fn a_subagent_event_saves_only_its_row() {
        use crate::protocol::SubState;
        crate::paths::testing::with_home("sub-tail", || {
            let (agent, _) = resting_chat("subtail", 20);
            begin_turn(&agent);
            push_subagent(&agent, "t1", "to:sub:t1:Explore", "find it");
            flush();
            let file = inode(&agent);
            track_subagent(&agent, &SubChange::Start { id: "t1".into(), kind: "Explore".into(), what: "Find it".into() });
            flush();
            track_subagent(&agent, &SubChange::End { id: "t1".into(), state: SubState::Done, report: Some("It is here.".into()) });
            flush();
            assert_eq!(inode(&agent), file, "a subagent event wrote the file whole");
            saved_matches(&agent);
            end_subagents(&agent);
            drop_agent(&agent);
        });
    }

    /// A failed one is on the list too, and the next turn drops what ended.
    #[test]
    fn a_new_turn_drops_the_subagents_that_ended() {
        let _home = crate::paths::testing::temp_home("transcript");
        use crate::protocol::SubState;
        let agent = sub_agent_id("subturn");
        drop_agent(&agent);
        begin_turn(&agent);
        for id in ["a", "b"] {
            push_subagent(&agent, id, &format!("to:sub:{id}:Explore"), "go");
            track_subagent(&agent, &SubChange::Start { id: id.into(), kind: "Explore".into(), what: String::new() });
        }
        track_subagent(&agent, &SubChange::End { id: "a".into(), state: SubState::Failed, report: None });
        let list = subagents_of(&agent);
        assert_eq!(list.iter().find(|s| s.id == "a").map(|s| s.state), Some(SubState::Failed));
        begin_turn(&agent);
        let list = subagents_of(&agent);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "b", "what still runs stays");
        end_subagents(&agent);
        drop_agent(&agent);
    }

    #[test]
    fn subagent_notes_sit_above_the_reply_they_came_in() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "sub-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        begin_turn(&agent);
        on_assistant_delta(&agent, "I'll ask.");
        let peer = "sub:toolu_1:Explore";
        let sent = push_subagent(&agent, "toolu_1", &format!("to:{peer}"), "find the parser");
        let got = push_subagent(&agent, "toolu_1/report", peer, "It is in headless.rs.");
        assert_eq!(
            preview(&agent).as_deref(),
            Some("I'll ask."),
            "not news to the user"
        );
        on_assistant_delta(&agent, " Found it.");
        // A later report for the same call takes the first one's place.
        let again = push_subagent(&agent, "toolu_1/report", peer, "It moved to parse.rs.");
        assert_eq!(again.id, got.id);
        let rows = messages(&agent);
        assert_eq!(rows.len(), 3, "the reply stays one bubble");
        assert_eq!(rows[0].id, sent.id);
        assert_eq!(rows[0].kind, Some(MessageKind::Sent));
        assert_eq!(rows[1].id, got.id);
        assert_eq!(rows[1].kind, Some(MessageKind::Received));
        assert_eq!(rows[1].text, "It moved to parse.rs.");
        assert_eq!(rows[2].role, Role::Assistant);
        assert_eq!(rows[2].text, "I'll ask. Found it.");
        drop_agent(&agent);
    }

    /// A compact leaves no line in the chat. What the bot said after it is
    /// read from the time it finished.
    #[test]
    fn what_was_said_after_a_compact_is_read_by_time() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "compact-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        push_user(&agent, "user", "keep going");
        begin_turn(&agent);
        on_assistant_delta(&agent, "Picking up where we were.");
        let at = now_ms() + 1;
        assert!(!said_since(&agent, at + 60_000), "nothing was said after the compact");
        std::thread::sleep(std::time::Duration::from_millis(3));
        on_assistant_delta(&agent, " Done.");
        assert!(said_since(&agent, at), "the reply went on after the compact");
        end_turn(&agent);
        let rows = messages(&agent);
        assert_eq!(rows.len(), 2, "no compact line in the chat");
        drop_agent(&agent);
    }

    #[test]
    fn pending_assistant_reuses_id_before_seal() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "stream-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        push_user(&agent, "user", "hi");
        on_pty_bytes(&agent, b"hel");
        let first = messages(&agent);
        assert_eq!(first.last().unwrap().role, Role::Assistant);
        assert_eq!(first.last().unwrap().text, "hel");
        let id = first.last().unwrap().id.clone();
        on_pty_bytes(&agent, b"lo");
        let second = messages(&agent);
        assert_eq!(second.last().unwrap().id, id);
        assert_eq!(second.last().unwrap().text, "hello");
        seal_now(&agent);
        let sealed = messages(&agent);
        assert_eq!(sealed.last().unwrap().id, id);
        assert_eq!(sealed.last().unwrap().text, "hello");
        drop_agent(&agent);
    }

    /// The bot's `[crew next: …]` line is taken off the row as it is written,
    /// and the suggestion is still there when the reply is sealed.
    #[test]
    fn a_bots_next_line_reaches_the_suggestion_through_the_seal() {
        crate::paths::testing::with_home("next-through-seal", || {
            let agent = "nextseal";
            drop_agent(agent);
            push_user(agent, "user", "hi");
            begin_turn(agent);
            on_pty_bytes(agent, "끝냈어요.\n[crew next: 머지해줘]".as_bytes());
            assert_eq!(messages(agent).last().unwrap().text, "끝냈어요.");
            seal_now(agent);
            assert_eq!(messages(agent).last().unwrap().text, "끝냈어요.");
            assert_eq!(suggested(agent).as_deref(), Some("머지해줘"));
            // The user's next line spends it, and a turn with no words does
            // not bring it back.
            push_user(agent, "user", "다음");
            assert_eq!(suggested(agent), None);
            begin_turn(agent);
            seal_now(agent);
            assert_eq!(suggested(agent), None);
            drop_agent(agent);
        });
    }

    fn suggested(agent: &str) -> Option<String> {
        crate::suggest::of(agent).map(|s| s.words)
    }

    /// What `pieces` leave: every text the row and the channel list showed on
    /// the way, the sealed text, and the suggestion.
    fn written_in(pieces: &[&[u8]]) -> (Vec<String>, String, Option<String>) {
        let agent = "nextpieces";
        drop_agent(agent);
        push_user(agent, "user", "hi");
        begin_turn(agent);
        let mut shown = Vec::new();
        for piece in pieces {
            on_pty_bytes(agent, piece);
            shown.push(messages(agent).last().map(|m| m.text.clone()).unwrap_or_default());
            shown.extend(preview(agent));
        }
        end_turn(agent);
        let rows = messages(agent);
        let text = rows.last().filter(|m| m.role == Role::Assistant).map(|m| m.text.clone()).unwrap_or_default();
        let next = suggested(agent);
        drop_agent(agent);
        (shown, text, next)
    }

    /// A CLI streams a reply a few letters at a time. The marker line comes in
    /// pieces, or as a piece of its own, wherever they are cut.
    #[test]
    fn a_next_line_in_pieces_is_the_suggestion_and_never_shows() {
        crate::paths::testing::with_home("next-pieces", || {
            let whole = "끝냈어요.\n\n[crew next: 머지해줘]";
            let bytes = whole.as_bytes();
            // Every place it can be cut in two, inside a letter too.
            for cut in 1..bytes.len() {
                let (shown, text, next) = written_in(&[&bytes[..cut], &bytes[cut..]]);
                assert!(shown.iter().all(|t| !t.contains('[')), "cut at {cut}: {shown:?}");
                assert_eq!((text.as_str(), next.as_deref()), ("끝냈어요.", Some("머지해줘")), "cut at {cut}");
            }
            // A byte, and a letter, at a time.
            let single: Vec<&[u8]> = bytes.chunks(1).collect();
            let letters: Vec<String> = whole.chars().map(String::from).collect();
            let letters: Vec<&[u8]> = letters.iter().map(|c| c.as_bytes()).collect();
            for pieces in [single, letters] {
                let (shown, text, next) = written_in(&pieces);
                assert!(shown.iter().all(|t| !t.contains('[')), "{shown:?}");
                assert_eq!((text.as_str(), next.as_deref()), ("끝냈어요.", Some("머지해줘")));
            }
        });
    }

    #[test]
    fn what_comes_after_a_next_line_does_not_lose_it() {
        crate::paths::testing::with_home("next-after", || {
            let cases: [(&[&str], &str, Option<&str>); 9] = [
                (&["끝.\n[crew ne", "xt: 머지해줘]\n"], "끝.", Some("머지해줘")),
                (&["끝.\n[crew next: 머지해줘]", "\n", "\n"], "끝.", Some("머지해줘")),
                (&["끝.\r\n[crew next: 머지", "해줘]\r\n"], "끝.", Some("머지해줘")),
                (&["하나.\n[crew next: 머지", "해줘]\n둘."], "하나.\n둘.", Some("머지해줘")),
                (&["[crew next: 하나]\n글\n[crew", " next: 둘]"], "글", Some("둘")),
                (&["끝.\n[crew next: a[0]", "을 고쳐줘]"], "끝.", Some("a[0]을 고쳐줘")),
                // Nothing but the line: there is no reply to show.
                (&["[crew next: 머지", "해줘]"], "", Some("머지해줘")),
                // More on the same line: it is no marker, and it is not lost.
                (&["끝.\n[crew next: 머지해줘]", " 라고 써요."], "끝.\n[crew next: 머지해줘] 라고 써요.", None),
                // Cut off in the middle, as by a stop.
                (&["끝.\n[crew next: 머", "지"], "끝.", None),
            ];
            for (pieces, text, next) in cases {
                let bytes: Vec<&[u8]> = pieces.iter().map(|p| p.as_bytes()).collect();
                let (_, got, said) = written_in(&bytes);
                assert_eq!((got.as_str(), said.as_deref()), (text, next), "{pieces:?}");
            }
        });
    }

    /// Words in brackets are the bot's own. They show as they come, but for a
    /// start that may still be Crew's.
    #[test]
    fn words_in_brackets_are_not_held_back() {
        crate::paths::testing::with_home("next-brackets", || {
            for text in [
                "[x] 할 일",
                "글\n[메모] 이건 본문",
                "글\n[crew 팀] 소개",
                "글\n[crewmate] 이름",
                "글 [crew next: 머지해줘] 는 표시예요",
                "`[crew next: 머지해줘]`",
                "끝나는 글자가 [",
                "글\n[crew",
                "글\n[crew fr",
            ] {
                let letters: Vec<String> = text.chars().map(String::from).collect();
                let pieces: Vec<&[u8]> = letters.iter().map(|c| c.as_bytes()).collect();
                let (_, got, next) = written_in(&pieces);
                assert_eq!((got.as_str(), next), (text, None));
            }
            let agent = "nextlive";
            drop_agent(agent);
            push_user(agent, "user", "hi");
            begin_turn(agent);
            on_assistant_delta(agent, "글\n[메");
            assert_eq!(messages(agent).last().unwrap().text, "글\n[메", "shown at once");
            on_assistant_delta(agent, "모]\n[crew 팀");
            assert_eq!(messages(agent).last().unwrap().text, "글\n[메모]\n[crew 팀");
            end_turn(agent);
            drop_agent(agent);
        });
    }

    /// grok takes a failed try back and answers again. The suggestion of the
    /// words that went goes with them, however much of its line had come.
    #[test]
    fn a_suggestion_goes_with_the_words_taken_back() {
        crate::paths::testing::with_home("next-retract", || {
            for (kept, tail, again, next) in [
                ("살펴볼게요.\n", "틀린 답\n[crew next: 틀린 말]", "맞는 답", None),
                ("살펴볼게요.\n", "틀린 답\n[crew next: 틀", "맞는 답\n[crew next: 맞는 말]", Some("맞는 말")),
                ("먼저.\n[crew next: 먼저 한 말]\n", "틀린 답\n[crew next: 틀린 말]", "맞는 답", Some("먼저 한 말")),
            ] {
                let agent = "nextretract";
                drop_agent(agent);
                push_user(agent, "user", "hi");
                begin_turn(agent);
                on_assistant_delta(agent, kept);
                let (one, two) = tail.split_at(tail.find("next").unwrap());
                on_assistant_delta(agent, one);
                on_assistant_delta(agent, two);
                assert!(retract_assistant_tail(agent, tail), "{tail}");
                assert!(!messages(agent).last().unwrap().text.contains("틀린"), "{tail}");
                on_assistant_delta(agent, "\n");
                on_assistant_delta(agent, again);
                end_turn(agent);
                let text = messages(agent).last().unwrap().text.clone();
                assert!(text.ends_with("맞는 답") && !text.contains("crew"), "{text}");
                assert_eq!(suggested(agent).as_deref(), next, "{tail}");
                drop_agent(agent);
            }
        });
    }

    /// Codex sends the message so far, whole, each time. A question card ends
    /// the row it was asked on, and the line may be all that comes after it.
    #[test]
    fn a_next_line_in_a_growing_message_and_after_a_card() {
        crate::paths::testing::with_home("next-codex", || {
            let agent = "nextcodex";
            drop_agent(agent);
            push_user(agent, "user", "hi");
            begin_turn(agent);
            set_codex_message(agent, "살펴볼게요.", true);
            for (i, text) in ["끝", "끝.\n[crew ne", "끝.\n[crew next: 머지", "끝.\n[crew next: 머지해줘]"].into_iter().enumerate() {
                set_codex_message(agent, text, i == 0);
                assert!(!messages(agent).last().unwrap().text.contains('['), "{text}");
            }
            end_turn(agent);
            assert_eq!(messages(agent).last().unwrap().text, "살펴볼게요.\n\n끝.");
            assert_eq!(suggested(agent).as_deref(), Some("머지해줘"));
            drop_agent(agent);

            push_user(agent, "user", "hi");
            begin_turn(agent);
            on_assistant_delta(agent, "골라 주세요.");
            attach_choice(agent, None, a_card("어느 쪽으로 할까요?"));
            on_assistant_delta(agent, "\n\n[crew next: ");
            on_assistant_delta(agent, "A로 해줘]");
            end_turn(agent);
            assert_eq!(suggested(agent).as_deref(), Some("A로 해줘"));
            assert!(messages(agent).iter().all(|m| !m.text.contains("crew next")));
            drop_agent(agent);
        });
    }

    /// A terminal's reply ends by falling silent. A line held back then is not
    /// left for the next reply.
    #[test]
    fn a_held_line_does_not_reach_the_next_reply() {
        crate::paths::testing::with_home("next-idle", || {
            for (piece, text, next) in [("[", "[", None), ("[crew next: 머지해줘]", "", Some("머지해줘"))] {
                let agent = "nextidle";
                drop_agent(agent);
                push_user(agent, "user", "hi");
                on_pty_bytes(agent, piece.as_bytes());
                store::with_resident(agent, |chat| chat.last_byte = Instant::now() - SEAL_IDLE * 2);
                maybe_seal(agent);
                let last = messages(agent).last().map(|m| m.text.clone()).unwrap_or_default();
                assert_eq!(last, if text.is_empty() { "hi" } else { text });
                assert_eq!(suggested(agent).as_deref(), next);
                assert!(store::with_resident(agent, |chat| chat.held_line.is_empty()).unwrap());
                drop_agent(agent);
            }
        });
    }

    /// The other marker lines come in pieces too. A CLI that repeats the line
    /// it was sent does not show it as its answer.
    #[test]
    fn other_marker_lines_in_pieces_do_not_show() {
        crate::paths::testing::with_home("marker-pieces", || {
            for marker in ["[crew from:user]", "[crew routine:아침]", "[crew system]", "[crew channel:room from:alpha]"] {
                let whole = format!("{marker}\n답이에요.");
                let letters: Vec<String> = whole.chars().map(String::from).collect();
                let pieces: Vec<&[u8]> = letters.iter().map(|c| c.as_bytes()).collect();
                let (shown, text, next) = written_in(&pieces);
                assert!(shown.iter().all(|t| !t.contains('[')), "{marker}: {shown:?}");
                assert_eq!((text.as_str(), next), ("답이에요.", None), "{marker}");
            }
            // The user's line is "hi".
            let (_, text, _) = written_in(&[b"[crew fr", b"om:user]\nhi"]);
            assert_eq!(text, "", "an echo in pieces was taken for the answer");
        });
    }

    #[test]
    fn hold_skips_idle_seal_until_end_turn() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "hold-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        push_user(&agent, "user", "hi");
        begin_turn(&agent);
        on_assistant_delta(&agent, "hel");
        store::with_resident(&agent, |c| c.last_byte = Instant::now() - Duration::from_secs(5)).unwrap();
        maybe_seal(&agent);
        let mid = messages(&agent);
        assert_eq!(mid.last().unwrap().text, "hel");
        on_assistant_delta(&agent, "lo");
        end_turn(&agent);
        let sealed = messages(&agent);
        assert_eq!(sealed.last().unwrap().text, "hello");
        drop_agent(&agent);
    }

    /// A teammate's reply or the user's follow-up can land while this bot is
    /// still answering. Sealing there split the reply around the row, handed
    /// the first half on as the whole answer, and a row that expects no turn
    /// (the teammate's reply) left the rest of the answer nowhere to go.
    #[test]
    fn a_row_landing_mid_turn_leaves_the_reply_whole() {
        crate::paths::testing::with_home("mid-turn", || {
            let agent = format!(
                "midturn-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            push_user(&agent, "user", "first");
            let turn = begin_turn(&agent);
            on_assistant_delta(&agent, "one");
            push_handoff(&agent, "peer", "their answer");
            on_assistant_delta(&agent, " two");
            push_user(&agent, "user", "follow-up");
            on_assistant_delta(&agent, " three");
            end_turn_gen(&agent, Some(turn));
            let rows: Vec<(Role, String)> = messages(&agent)
                .into_iter()
                .map(|m| (m.role, m.text))
                .collect();
            assert_eq!(
                rows,
                [
                    (Role::User, "first".to_string()),
                    (Role::Assistant, "one two three".to_string()),
                    (Role::System, "their answer".to_string()),
                    (Role::User, "follow-up".to_string()),
                ]
            );
            drop_agent(&agent);
        });
    }

    /// A reply still being written stays above the rows that land meanwhile,
    /// so the last row is not the newest news once the reply finishes.
    #[test]
    fn a_reply_finishing_above_newer_rows_is_the_latest() {
        crate::paths::testing::with_home("latest", || {
            let agent = format!(
                "latest-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            push_user(&agent, "user", "hi");
            let turn = begin_turn(&agent);
            on_assistant_delta(&agent, "working on it");
            let note = push_handoff(&agent, "peer", "their answer");
            std::thread::sleep(Duration::from_millis(5));
            on_assistant_delta(&agent, ", done");
            end_turn_gen(&agent, Some(turn));
            assert!(last_ts(&agent) > note.ts, "the unread dot missed it");
            assert_eq!(preview(&agent).as_deref(), Some("working on it, done"));
            drop_agent(&agent);
        });
    }

    /// A follow-up sent while the bot is still answering stays under that
    /// reply. The first tokens used to land after it and shove it upward.
    #[test]
    fn a_queued_follow_up_stays_below_the_reply() {
        crate::paths::testing::with_home("pin-queued", || {
            let n = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let before = format!("pin-before-{n}");
            push_user(&before, "user", "first");
            begin_turn(&before);
            let follow = push_user(&before, "user", "follow-up");
            set_queued(&before, &follow.id, true);
            on_assistant_delta(&before, "one");
            let rows: Vec<(Role, String, bool)> = messages(&before)
                .into_iter()
                .map(|m| (m.role, m.text, m.queued))
                .collect();
            assert_eq!(
                rows,
                [
                    (Role::User, "first".into(), false),
                    (Role::Assistant, "one".into(), false),
                    (Role::User, "follow-up".into(), true),
                ]
            );
            on_assistant_delta(&before, " two");
            let again: Vec<(Role, String)> = messages(&before)
                .into_iter()
                .map(|m| (m.role, m.text))
                .collect();
            assert_eq!(
                again,
                [
                    (Role::User, "first".into()),
                    (Role::Assistant, "one two".into()),
                    (Role::User, "follow-up".into()),
                ]
            );

            let after = format!("pin-after-{n}");
            push_user(&after, "user", "first");
            begin_turn(&after);
            on_assistant_delta(&after, "one");
            let follow = push_user(&after, "user", "follow-up");
            set_queued(&after, &follow.id, true);
            on_assistant_delta(&after, " two");
            let rows: Vec<(Role, String, bool)> = messages(&after)
                .into_iter()
                .map(|m| (m.role, m.text, m.queued))
                .collect();
            assert_eq!(
                rows,
                [
                    (Role::User, "first".into(), false),
                    (Role::Assistant, "one two".into(), false),
                    (Role::User, "follow-up".into(), true),
                ]
            );
            drop_agent(&before);
            drop_agent(&after);
        });
    }

    /// The channel list quotes the last sentence. A command's arguments are
    /// newer while the call runs, and used to show up as `{ "command": ...`.
    #[test]
    fn a_tool_call_stays_out_of_the_channel_preview() {
        crate::paths::testing::with_home("preview-tool", || {
            let n = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let agent = format!("preview-tool-{n}");
            push_user(&agent, "user", "이 버그 고쳐줘");
            begin_turn(&agent);
            on_assistant_delta(&agent, "고쳐 보겠습니다.");
            std::thread::sleep(Duration::from_millis(5));
            push_tool(
                &agent,
                Some("call-1"),
                "run_terminal_command",
                "{\n  \"command\": \"cargo test -p crew\"\n}",
            );
            assert_eq!(preview(&agent).as_deref(), Some("고쳐 보겠습니다."));

            let only = format!("preview-only-{n}");
            push_user(&only, "user", "확인해줘");
            std::thread::sleep(Duration::from_millis(5));
            begin_turn(&only);
            push_tool(
                &only,
                Some("call-2"),
                "run_terminal_command",
                "{\n  \"command\": \"ls\"\n}",
            );
            assert_eq!(preview(&only).as_deref(), Some("확인해줘"));

            let dumped = format!("preview-dump-{n}");
            push_user(&dumped, "user", "상태 알려줘");
            std::thread::sleep(Duration::from_millis(5));
            begin_turn(&dumped);
            on_assistant_delta(&dumped, "{\n  \"command\": \"echo hi\"\n}");
            assert_eq!(preview(&dumped).as_deref(), Some("상태 알려줘"));

            let ask = format!("preview-ask-{n}");
            push_user(&ask, "user", "골라");
            std::thread::sleep(Duration::from_millis(5));
            begin_turn(&ask);
            push_tool(
                &ask,
                Some("call-q"),
                "AskUserQuestion",
                r#"{"questions":[{"question":"어느 쪽을 고를래?","options":[{"label":"A"},{"label":"B"}]}]}"#,
            );
            assert_eq!(preview(&ask).as_deref(), Some("질문: 어느 쪽을 고를래?"));

            // An approval stuck on the command payload must not blank the list.
            let gated = format!("preview-gate-{n}");
            push_user(&gated, "user", "실행해도 될까");
            begin_turn(&gated);
            on_assistant_delta(&gated, "이 명령을 실행할까?");
            std::thread::sleep(Duration::from_millis(5));
            let tool = push_tool(
                &gated,
                Some("call-3"),
                "run_terminal_command",
                "{\n  \"command\": \"rm -rf build\"\n}",
            );
            set_approval(&gated, &tool.id, ApprovalState::Pending);
            assert_eq!(preview(&gated).as_deref(), Some("이 명령을 실행할까?"));

            // A blank line inside the payload is still JSON, not a sentence.
            let gated_gap = format!("preview-gate-gap-{n}");
            push_user(&gated_gap, "user", "이전 문장");
            begin_turn(&gated_gap);
            on_assistant_delta(&gated_gap, "이 명령을 실행할까?");
            std::thread::sleep(Duration::from_millis(5));
            let gapped = push_tool(
                &gated_gap,
                Some("call-4"),
                "run_terminal_command",
                "{\n  \"command\": \"rm\",\n\n  \"yes\": true\n}",
            );
            set_approval(&gated_gap, &gapped.id, ApprovalState::Pending);
            assert_eq!(preview(&gated_gap).as_deref(), Some("이 명령을 실행할까?"));

            drop_agent(&agent);
            drop_agent(&only);
            drop_agent(&dumped);
            drop_agent(&ask);
            drop_agent(&gated);
            drop_agent(&gated_gap);
        });
    }

    /// A message waiting to send is not the channel list's line. The one already
    /// in the chat stays, and the waiting text shows once it goes out.
    /// What the list quotes is what the thread shows in the conversation with
    /// the user. A `crew tell` the bot sent, a note it got back, a handoff or
    /// progress report, a talk with its subagent, a routine's line and Crew's
    /// own lines are how the bot worked: the thread folds them or draws them
    /// as notices, so quoting one under the bot's name said something it never
    /// said to the user. The phone's notification quotes the same rows.
    #[test]
    fn notes_between_bots_and_crews_own_lines_stay_out_of_the_channel_preview() {
        crate::paths::testing::with_home("preview-notes", || {
            let n = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let agent = format!("preview-notes-{n}");
            let pause = || std::thread::sleep(Duration::from_millis(5));
            push_user(&agent, "user", "확인할 것 정리해 줘");
            begin_turn(&agent);
            on_assistant_delta(&agent, "아직 확인이 필요한 것이 네 가지 있습니다.");
            end_turn(&agent);
            pause();

            // Everything the bot did around that answer, each newer than it.
            push_system(&agent, "to:dev", "PR #12를 리뷰해 줘. 먼저 테스트를 돌리고 아래를 확인해.", None);
            pause();
            push_system(&agent, "dev", "리뷰 끝났어요. 두 건 고쳤어요.", None);
            pause();
            push_handoff(&agent, "dev", "넘깁니다: 결과 원문 전체");
            pause();
            push_progress(&agent, "dev", "아직 작업 중이에요.");
            pause();
            push_subagent(&agent, "sub-1", "to:sub:reviewer", "서브에이전트에게 준 지시");
            pause();
            push_subagent(&agent, "sub-1", "sub:reviewer", "서브에이전트가 돌려준 결과");
            pause();
            push_routine(&agent, "standup", "아침 루틴을 돌려요");
            pause();
            push_system(&agent, "crew", "Claude 한도 문제로 Gemini를 사용해 이어 진행할게요.", None);
            assert_eq!(
                preview(&agent).as_deref(),
                Some("아직 확인이 필요한 것이 네 가지 있습니다."),
                "a row the thread folds was quoted"
            );
            assert_eq!(
                last_reply_text(&agent).as_deref(),
                Some("아직 확인이 필요한 것이 네 가지 있습니다."),
                "the phone's notification quoted another row than the list"
            );

            // What the user then says, or the bot answers, is newer and shown.
            pause();
            push_user(&agent, "user", "첫 번째부터 해 줘");
            assert_eq!(preview(&agent).as_deref(), Some("첫 번째부터 해 줘"));
            pause();
            begin_turn(&agent);
            on_assistant_delta(&agent, "네, 시작합니다.");
            end_turn(&agent);
            assert_eq!(preview(&agent).as_deref(), Some("네, 시작합니다."));
            assert_eq!(last_reply_text(&agent).as_deref(), Some("네, 시작합니다."));

            // A bot with notes and nothing said to the user quotes nothing.
            let quiet = format!("preview-notes-only-{n}");
            push_system(&quiet, "to:dev", "혼자 보낸 지시", None);
            push_handoff(&quiet, "dev", "받은 결과");
            assert_eq!(preview(&quiet), None);
            assert_eq!(last_reply_text(&quiet), None);

            drop_agent(&agent);
            drop_agent(&quiet);
        });
    }

    /// A question card is quoted by its title (the card's, else the question's
    /// heading), not by the whole question.
    #[test]
    fn a_question_card_is_quoted_by_its_title() {
        crate::paths::testing::with_home("preview-card-title", || {
            let n = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let agent = format!("preview-card-{n}");
            push_user(&agent, "user", "골라");
            std::thread::sleep(Duration::from_millis(5));
            begin_turn(&agent);
            push_tool(
                &agent,
                Some("call-card"),
                "AskUserQuestion",
                r#"{"questions":[{"header":"진행 방식","question":"어느 쪽으로 진행할까요? 아래에서 하나를 고르세요.","options":[{"label":"A"},{"label":"B"}]}]}"#,
            );
            assert_eq!(preview(&agent).as_deref(), Some("질문: 진행 방식"));
            // The titlebar notice names the card the same way, without "질문:".
            assert_eq!(pending_card_label(&agent).as_deref(), Some("진행 방식"));
            // A title the bot gave the card (`crew ask --title`) says more.
            let (id, mut card) = messages(&agent)
                .into_iter()
                .rev()
                .find_map(|m| m.choice.map(|c| (m.id, *c)))
                .expect("the card");
            card.title = Some("미리보기 규칙 정하기".into());
            set_choice(&agent, &id, card);
            assert_eq!(preview(&agent).as_deref(), Some("질문: 미리보기 규칙 정하기"));
            assert_eq!(pending_card_label(&agent).as_deref(), Some("미리보기 규칙 정하기"));
            // A title the notice cannot hold is cut, with the rest left out.
            let (id, mut card) = messages(&agent)
                .into_iter()
                .rev()
                .find_map(|m| m.choice.map(|c| (m.id, *c)))
                .expect("the card");
            card.title = Some("가".repeat(200));
            set_choice(&agent, &id, card);
            let cut = pending_card_label(&agent).unwrap();
            assert_eq!(cut.chars().count(), 120);
            assert!(cut.ends_with('…'));
            // The card's fields may hold what the user typed: not read aloud.
            assert_eq!(last_reply_text(&agent), None);
            drop_agent(&agent);
        });
    }

    #[test]
    fn a_queued_message_stays_out_of_the_channel_preview() {
        crate::paths::testing::with_home("preview-queued", || {
            let n = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let waiting = format!("preview-queued-{n}");
            push_user(&waiting, "user", "이전 이야기");
            begin_turn(&waiting);
            on_assistant_delta(&waiting, "여기까지 했습니다.");
            end_turn(&waiting);
            std::thread::sleep(Duration::from_millis(5));
            let queued = push_user(&waiting, "user", "이어서 해줘");
            set_queued(&waiting, &queued.id, true);
            assert_eq!(preview(&waiting).as_deref(), Some("여기까지 했습니다."));
            set_queued(&waiting, &queued.id, false);
            assert_eq!(preview(&waiting).as_deref(), Some("이어서 해줘"));

            let held_only = format!("preview-queued-only-{n}");
            let held = push_user(&held_only, "user", "아직 보내지 않음");
            set_queued(&held_only, &held.id, true);
            assert_eq!(preview(&held_only), None);

            drop_agent(&waiting);
            drop_agent(&held_only);
        });
    }

    /// A reply to a turn another bot asked for sits in the side chat, so the
    /// list keeps the line said in this chat.
    #[test]
    fn a_side_chat_reply_stays_out_of_the_channel_preview() {
        crate::paths::testing::with_home("preview-peer", || {
            let n = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let agent = format!("preview-peer-{n}");
            push_user(&agent, "user", "버그 고쳐줘");
            begin_turn(&agent);
            on_assistant_delta(&agent, "고쳐 보겠습니다.");
            end_turn(&agent);
            std::thread::sleep(Duration::from_millis(5));
            push_system(&agent, "rival", "PR 올리면 알려줘", Some("rival".into()));
            set_peer(&agent, Some("rival".into()));
            begin_turn(&agent);
            on_assistant_delta(&agent, "PR #119는 머지되었습니다.");
            seal_now(&agent);
            set_peer(&agent, None);
            assert_eq!(preview(&agent).as_deref(), Some("고쳐 보겠습니다."));

            std::thread::sleep(Duration::from_millis(5));
            push_user(&agent, "user", "작업 중이야?");
            assert_eq!(preview(&agent).as_deref(), Some("작업 중이야?"));

            drop_agent(&agent);
        });
    }

    /// A local bot asked a bot on another PC, twice. In that bot's chat here
    /// the asks read as received from the local bot, so the side chat shows
    /// who said what, and no turn waits on this PC.
    #[test]
    fn a_tell_to_a_remote_bot_reads_as_received_in_its_chat() {
        crate::paths::testing::with_home("remote-tell", || {
            let n = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let rid = format!("lab/acc_{n}");
            for (ask, answer) in [("Q1", "ACK Q1"), ("Q2", "ACK Q2")] {
                push_remote_tell(&rid, "repc", ask, Some("repc".into()));
                assert!(
                    !store::with_resident(&rid, |c| c.expecting).unwrap(),
                    "the answer comes over the network, not from a turn here"
                );
                push_remote_reply(&rid, &rid, answer, Some("repc".into()));
            }
            let rows = messages(&rid);
            let asks: Vec<_> = rows.iter().filter(|m| m.role == Role::System).collect();
            assert_eq!(asks.len(), 2, "{rows:?}");
            for m in asks {
                assert_eq!(m.from, "repc");
                assert_eq!(m.kind, Some(MessageKind::Received));
                assert_eq!(m.peer.as_deref(), Some("repc"));
                assert_eq!(
                    crate::rows::classify_row(m, None, &[]),
                    crate::rows::RowClass::Received
                );
            }
            drop_agent(&rid);
        });
    }

    /// A heading names the paragraph under it. The blank line between them
    /// does not open a balloon. A later paragraph still does.
    #[test]
    fn a_heading_stays_with_the_paragraph_under_it() {
        let text = "\
Format:

**Summary**

설명입니다.

## Issues

**Issue 1 -- Severity:** bug
- File: path

Severity must be one of: bug.";
        assert_eq!(
            super::balloons(text),
            vec![
                "Format:\n\n**Summary**\n\n설명입니다.".to_string(),
                "## Issues\n\n**Issue 1 -- Severity:** bug\n- File: path".to_string(),
                "Severity must be one of: bug.".to_string(),
            ]
        );
        assert_eq!(
            super::balloons("본문.\n\n## 끝"),
            vec!["본문.".to_string(), "## 끝".to_string()]
        );
        assert_eq!(
            super::balloons("Severity: bug\n\n다음"),
            vec!["Severity: bug".to_string(), "다음".to_string()]
        );
    }

    /// A turn is one row split into balloons. The list was quoting the first.
    #[test]
    fn the_channel_preview_quotes_the_last_balloon() {
        crate::paths::testing::with_home("preview-balloon", || {
            let n = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let agent = format!("preview-balloon-{n}");
            push_user(&agent, "user", "올려줘");
            begin_turn(&agent);
            on_assistant_delta(
                &agent,
                "각 변경을 나눠 PR로 올리겠습니다.\n\n리뷰 두 건이 끝났습니다.",
            );
            assert_eq!(preview(&agent).as_deref(), Some("리뷰 두 건이 끝났습니다."));

            let ruled = format!("preview-rule-{n}");
            push_user(&ruled, "user", "나눠줘");
            begin_turn(&ruled);
            on_assistant_delta(&ruled, "위\n\n---\n\n아래\n\n* * *");
            assert_eq!(preview(&ruled).as_deref(), Some("아래"));

            let fenced = format!("preview-fence-{n}");
            push_user(&fenced, "user", "보여줘");
            begin_turn(&fenced);
            on_assistant_delta(&fenced, "이거 봐.\n\n```\nout\n```\n\n끝났어요.");
            assert_eq!(preview(&fenced).as_deref(), Some("끝났어요."));

            let glued = format!("preview-glued-{n}");
            push_user(&glued, "user", "실행해줘");
            begin_turn(&glued);
            on_assistant_delta(&glued, "먼저 볼게요.\n\n`echo hi`\n\n```\nhi\n```");
            assert_eq!(preview(&glued).as_deref(), Some("`echo hi` ``` hi ```"));

            let inline = format!("preview-inline-{n}");
            push_user(&inline, "user", "감싸줘");
            begin_turn(&inline);
            on_assistant_delta(&inline, "```a``` 는 코드\n\n끝");
            assert_eq!(preview(&inline).as_deref(), Some("끝"));

            let long = format!("preview-long-{n}");
            push_user(&long, "user", "길게");
            begin_turn(&long);
            let tail = "가".repeat(50);
            on_assistant_delta(&long, &format!("앞선 말풍선입니다.\n\n{tail}"));
            let clipped: String = tail.chars().take(48).collect();
            assert_eq!(
                preview(&long).as_deref(),
                Some(format!("{clipped}…").as_str())
            );

            // One paragraph stays one balloon, sentences included.
            let whole = format!("preview-whole-{n}");
            push_user(&whole, "user", "상태");
            begin_turn(&whole);
            on_assistant_delta(&whole, "확인했어요.\n이제 고칠게요.");
            assert_eq!(
                preview(&whole).as_deref(),
                Some("확인했어요. 이제 고칠게요.")
            );

            // A blank line is legal inside JSON, so the tail is not a balloon.
            let dumped = format!("preview-json-gap-{n}");
            push_user(&dumped, "user", "상태 알려줘");
            begin_turn(&dumped);
            on_assistant_delta(&dumped, "{\n  \"a\": 1,\n\n  \"b\": 2\n}");
            assert_eq!(preview(&dumped).as_deref(), Some("상태 알려줘"));
            let empty = format!("preview-json-empty-{n}");
            push_user(&empty, "user", "비어 있어");
            begin_turn(&empty);
            on_assistant_delta(&empty, "{\n\n}");
            assert_eq!(preview(&empty).as_deref(), Some("비어 있어"));
            let mixed = format!("preview-json-mix-{n}");
            push_user(&mixed, "user", "고쳐줘");
            begin_turn(&mixed);
            on_assistant_delta(
                &mixed,
                "고쳐 보겠습니다.\n\n{\n  \"a\": 1,\n\n  \"b\": 2\n}",
            );
            assert_eq!(preview(&mixed).as_deref(), Some("고쳐 보겠습니다."));

            drop_agent(&agent);
            drop_agent(&ruled);
            drop_agent(&fenced);
            drop_agent(&glued);
            drop_agent(&inline);
            drop_agent(&long);
            drop_agent(&whole);
            drop_agent(&dumped);
            drop_agent(&empty);
            drop_agent(&mixed);
        });
    }

    /// A delivery that fails while a turn is under way is not that turn's. It
    /// switched the turn's stream off, and the whole reply was lost.
    #[test]
    fn a_failed_delivery_leaves_the_turn_in_flight_alone() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "inflight-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let turn = begin_turn(&agent);
        cancel_expect(&agent);
        on_assistant_delta(&agent, "still here");
        end_turn_gen(&agent, Some(turn));
        assert_eq!(
            messages(&agent).last().map(|m| m.text.as_str()),
            Some("still here")
        );
        drop_agent(&agent);
    }

    #[test]
    fn cancelled_end_turn_does_not_drop_successor_output() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "stale-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        push_user(&agent, "user", "first");
        let g1 = begin_turn(&agent);
        on_assistant_delta(&agent, "old");
        end_turn(&agent);
        assert_eq!(messages(&agent).last().unwrap().text, "old");
        push_user(&agent, "user", "second");
        let g2 = begin_turn(&agent);
        end_turn_gen(&agent, Some(g1));
        on_assistant_delta(&agent, "new reply");
        end_turn_gen(&agent, Some(g2));
        let sealed = messages(&agent);
        let last = sealed.last().unwrap();
        assert_eq!(last.role, Role::Assistant);
        assert_eq!(last.text, "new reply");
        drop_agent(&agent);
    }

    #[test]
    fn jsonl_roundtrip_shape() {
        let msg = ChatMessage {
            id: "a".into(),
            role: Role::System,
            from: "alpha".into(),
            text: "hi".into(),
            ts: 9,
            queued: false,
            peer: None,
            kind: None,
            approval: None,
            choice: None,
            secret: None,
            secret_event: None,
            mention: false,
            answer: false,
            sub: None,
            skills: Default::default(),
        };
        let line = serde_json::to_string(&msg).unwrap();
        assert!(!line.contains("queued"), "{line}");
        assert!(!line.contains("mention"), "{line}");
        let back: ChatMessage = serde_json::from_str(&line).unwrap();
        assert_eq!(back.from, "alpha");
        assert_eq!(back.role, Role::System);
        assert!(!back.queued);
        assert!(!back.mention);
        let old = r#"{"id":"a","role":"system","from":"alpha","text":"hi","ts":9}"#;
        let legacy: ChatMessage = serde_json::from_str(old).unwrap();
        assert!(!legacy.mention);
    }

    #[test]
    fn push_notice_does_not_expect_a_turn() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "notice-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        let msg = push_notice(&agent, "to:pm", "hello", None);
        assert_eq!(msg.role, Role::System);
        assert_eq!(msg.from, "to:pm");
        assert_eq!(msg.text, "hello");
        assert!(!msg.mention);
        assert!(!store::with_resident(&agent, |c| c.expecting).unwrap());
        drop_agent(&agent);
    }

    /// The window draws a sent line before the daemon has it. The row keeps
    /// that id, unless it is not a plain token or the chat already has it.
    #[test]
    fn a_user_line_keeps_the_id_the_window_drew_it_with() {
        crate::paths::testing::with_home("push-user-as", || {
            let agent = "push-user-as-bot";
            drop_agent(agent);
            let first = push_user_as(agent, "user", "안녕", Some("u-1700000000000-1-ab12"));
            assert_eq!(first.id, "u-1700000000000-1-ab12");
            assert_eq!(messages(agent).last().unwrap().id, first.id);

            let again = push_user_as(agent, "user", "안녕", Some("u-1700000000000-1-ab12"));
            assert_ne!(again.id, first.id, "a chat never holds one id twice");

            let long = format!("u-{}", "x".repeat(63));
            for bad in ["", "u-", "u-has space", "u-../x", "1700000000000-7", &long] {
                let row = push_user_as(agent, "user", "다른 글", Some(bad));
                assert_ne!(row.id, bad);
            }
            let plain = push_user_as(agent, "user", "그냥", None);
            assert!(!plain.id.is_empty());
            let ids: std::collections::HashSet<_> =
                messages(agent).into_iter().map(|m| m.id).collect();
            assert_eq!(ids.len(), messages(agent).len());
            drop_agent(agent);
        });
    }

    #[test]
    fn set_queued_toggles_in_memory() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "queued-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        let msg = push_system(&agent, "alpha", "wait", None);
        assert!(!msg.queued);
        set_queued(&agent, &msg.id, true);
        assert!(messages(&agent).last().unwrap().queued);
        let line = serde_json::to_string(&{
            let mut stored = messages(&agent).last().unwrap().clone();
            stored.queued = false;
            stored
        })
        .unwrap();
        assert!(!line.contains("queued"), "{line}");
        set_queued(&agent, &msg.id, false);
        assert!(!messages(&agent).last().unwrap().queued);
        drop_agent(&agent);
    }

    #[test]
    fn strip_crew_marker_lines() {
        let raw = "[crew from:user]\n안녕?\n[crew from:user]\n안녕?";
        assert_eq!(strip_crew_markers(raw), "안녕?\n안녕?");
        assert_eq!(strip_crew_markers("[crew from:user]\n"), "");
        assert_eq!(
            strip_crew_markers("[crew channel:room from:alpha]\nhello"),
            "hello"
        );
        assert_eq!(
            strip_crew_markers("[crew system]\nTeammates: a"),
            "Teammates: a"
        );
        assert_eq!(
            strip_crew_markers("keep\n[crew from:x]\nthis"),
            "keep\nthis"
        );
    }

    #[test]
    fn deltas_starting_with_a_newline_keep_it() {
        let _home = crate::paths::testing::temp_home("transcript");
        // grok streams "\n\n" as its own chunk; swallowing it flattened whole
        // replies into one line and broke every ``` fence in them.
        assert_eq!(strip_crew_markers("\n"), "\n");
        assert_eq!(strip_crew_markers("\n\n**ls -1**"), "\n\n**ls -1**");
        let agent = format!(
            "nl-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        push_user(&agent, "user", "hi");
        on_assistant_delta(&agent, "```sh");
        on_assistant_delta(&agent, "\n");
        on_assistant_delta(&agent, "ls -1\n```");
        assert_eq!(messages(&agent).last().unwrap().text, "```sh\nls -1\n```");
        drop_agent(&agent);
    }

    #[test]
    fn consume_echo_skips_injected_envelope() {
        let mut pending = "[crew from:user]\n안녕?\n".to_string();
        assert_eq!(consume_echo(&mut pending, "[crew from:"), "");
        assert_eq!(pending, "user]\n안녕?\n");
        assert_eq!(consume_echo(&mut pending, "user]\n안녕?\nhello"), "hello");
        assert!(pending.is_empty());
    }

    #[test]
    fn envelope_echo_is_not_stored_as_assistant() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "echo-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        push_system(&agent, "user", "안녕?", None);
        expect_echo(&agent, "[crew from:user]\n안녕?");
        on_pty_bytes(
            &agent,
            "[crew from:user]\n안녕?\n[crew from:user]\n안녕?".as_bytes(),
        );
        seal_now(&agent);
        let msgs = messages(&agent);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].role, Role::System);
        assert_eq!(msgs[0].text, "안녕?");
        drop_agent(&agent);
    }

    /// "I gave the lead three options:" plus a numbered list is the reply, not
    /// a question card. One already stored that way does not keep the bot
    /// asking, and opening the chat closes it.
    #[test]
    fn a_report_of_options_does_not_keep_the_bot_asking() {
        crate::paths::testing::with_home("false-picker", || {
            let agent = "false-picker-bot";
            drop_agent(agent);
            begin_turn(agent);
            on_assistant_delta(
                agent,
                "Done.\n\nI gave the lead three options:\n1. I fix the test myself.\n2. Wait for the Windows port.\n3. Re-run CI once more.\n",
            );
            seal_agent(agent);
            assert!(!has_pending_choice(agent), "a new reply");
            let text = messages(agent).last().unwrap().text.clone();
            assert!(text.contains("three options:"), "{text}");
            assert!(text.contains("1. I fix the test myself."), "{text}");
            drop_agent(agent);

            let path = crate::paths::transcript_path(agent);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let line = r#"{"id":"m1","role":"assistant","from":"false-picker-bot","text":"Done.","ts":1,"choice":{"id":"m1","questions":[{"question":"I gave the lead three options:","options":[{"id":"1","label":"1","description":"fix it"},{"id":"2","label":"2","description":"wait"},{"id":"3","label":"3","description":"rerun"}]}],"state":"pending"}}"#;
            std::fs::write(&path, format!("{line}\n")).unwrap();
            assert_eq!(restore_agent(agent), Restored::Parked);
            assert!(!summary(agent, false).asking, "parked");
            // Opening the chat reads it in and closes the card. A look at the
            // parked file does not, and does not rewrite the line.
            load_agent(agent);
            let row = messages(agent).pop().unwrap();
            let card = row.choice.expect("the list stays on the row");
            assert_eq!(card.state, ChoiceState::Closed);
            assert_eq!(
                card.closed_by_bot.as_ref().map(|c| c.reason.as_str()),
                Some("답글에 적힌 목록이라 질문이 아니에요.")
            );
            assert!(!has_pending_choice(agent));

            let real = "real-picker-bot";
            let real_path = crate::paths::transcript_path(real);
            let asked = r#"{"id":"m2","role":"assistant","from":"real-picker-bot","text":"","ts":2,"choice":{"id":"m2","questions":[{"question":"Which one?","options":[{"id":"1","label":"1","description":"red"},{"id":"2","label":"2","description":"blue"}]}],"state":"pending"}}"#;
            std::fs::write(&real_path, format!("{asked}\n")).unwrap();
            assert_eq!(restore_agent(real), Restored::Loaded);
            assert!(summary(real, false).asking, "a real question still asks");
            drop_agent(agent);
            drop_agent(real);
        });
    }

    #[test]
    fn ask_tool_becomes_a_choice_not_a_tool_row() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "ask-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        begin_turn(&agent);
        on_assistant_delta(&agent, "이렇게 고를 수 있어.");
        push_tool(
            &agent,
            Some("call-q"),
            "ask_user_question",
            r#"{"questions":[{"question":"어느 쪽을 고를래?","options":[{"label":"A"},{"label":"B"},{"label":"C"}]}]}"#,
        );
        let msgs = messages(&agent);
        let last = msgs.last().unwrap();
        assert_eq!(last.role, Role::Assistant);
        assert_ne!(last.kind, Some(MessageKind::Tool));
        let card = last.choice.as_ref().expect("choice");
        assert_eq!(card.questions[0].question, "어느 쪽을 고를래?");
        assert_eq!(card.questions[0].options.len(), 3);
        let resolved = resolve_choice(&agent, &card.id, &[vec!["C".into()]], &[], &[], false).unwrap();
        assert_eq!(resolved.state, crate::protocol::ChoiceState::Answered);
        assert_eq!(
            crate::choice::format_answer(&resolved),
            "어느 쪽을 고를래? → C"
        );
        drop_agent(&agent);
    }

    #[test]
    fn choice_stays_where_it_was_asked() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "ask-at-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        begin_turn(&agent);
        let ask = |q: &str| {
            crate::choice::card_from_cli(q, &["A".to_string(), "B".to_string()], &[], None)
                .unwrap()
        };
        on_assistant_delta(&agent, "질문 전 한 줄.");
        let first = attach_choice(&agent, None, ask("어느 쪽?"));
        on_assistant_delta(&agent, "\n\n답을 받고 이어서.");
        let second = attach_choice(&agent, None, ask("하나 더?"));
        on_assistant_delta(&agent, "끝.");
        end_turn(&agent);
        let msgs = messages(&agent);
        let rows: Vec<(&str, Option<&str>)> = msgs
            .iter()
            .map(|m| {
                (
                    m.text.trim(),
                    m.choice.as_ref().map(|c| c.questions[0].question.as_str()),
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                ("질문 전 한 줄.", Some("어느 쪽?")),
                ("답을 받고 이어서.", Some("하나 더?")),
                ("끝.", None),
            ]
        );
        assert_eq!(msgs[0].id, first.id);
        assert_eq!(msgs[1].id, second.id);
        drop_agent(&agent);
    }

    /// codex-cli 0.167 says what it will do and then answers, as two messages.
    /// The answer goes under the first; a card between them starts a row that
    /// does not repeat what the row above said.
    #[test]
    fn codex_messages_join_in_their_row() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "codex-join-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        begin_turn(&agent);
        set_codex_message(&agent, "테스트를 돌려 볼게요.", true);
        set_codex_message(&agent, "다 통과했어요.", true);
        set_codex_message(&agent, "다 통과했어요. 12개예요.", false);
        let card =
            crate::choice::card_from_cli("머지할까요?", &["네".to_string(), "아니요".to_string()], &[], None)
                .unwrap();
        attach_choice(&agent, None, card);
        set_codex_message(&agent, "머지했어요.", true);
        end_turn(&agent);
        let msgs = messages(&agent);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].text, "테스트를 돌려 볼게요.\n\n다 통과했어요. 12개예요.");
        assert_eq!(msgs[1].text, "머지했어요.");
        drop_agent(&agent);
    }

    #[test]
    fn codex_text_after_a_card_starts_a_new_row() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "ask-codex-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        begin_turn(&agent);
        set_pending_assistant(&agent, "배포에 대해 하나 물어볼게요.");
        let card =
            crate::choice::card_from_cli("어느 쪽?", &["A".to_string(), "B".to_string()], &[], None)
                .unwrap();
        attach_choice(&agent, None, card);
        set_pending_assistant(&agent, "알겠어요, 스테이징을 되돌릴게요.");
        end_turn(&agent);
        let msgs = messages(&agent);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].text, "배포에 대해 하나 물어볼게요.");
        assert!(msgs[0].choice.is_some());
        assert_eq!(msgs[1].text, "알겠어요, 스테이징을 되돌릴게요.");
        assert!(msgs[1].choice.is_none());
        drop_agent(&agent);
    }

    #[test]
    fn sealed_lettered_list_becomes_a_choice() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "list-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        push_user(&agent, "user", "hi");
        on_assistant_delta(&agent, "어느 쪽을 고를래?\nA. A\nB. B\nC. C");
        seal_now(&agent);
        let last = messages(&agent).last().cloned().unwrap();
        assert!(last.text.is_empty(), "{}", last.text);
        let card = last.choice.expect("choice");
        assert_eq!(card.questions[0].question, "어느 쪽을 고를래?");
        assert_eq!(card.questions[0].options.len(), 3);
        drop_agent(&agent);
    }

    #[test]
    fn ask_tool_name_then_args_become_a_choice() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "ask2-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        begin_turn(&agent);
        on_assistant_delta(&agent, "고를 수 있어.");
        push_tool(&agent, Some("call-q"), "AskUserQuestion", "");
        push_tool(
            &agent,
            Some("call-q"),
            "",
            r#"{"questions":[{"question":"어느 쪽을 고를래?","options":[{"label":"A"},{"label":"B"},{"label":"C"}]}]}"#,
        );
        let last = messages(&agent).last().cloned().unwrap();
        assert_eq!(last.role, Role::Assistant);
        assert_ne!(last.kind, Some(MessageKind::Tool));
        assert_eq!(
            last.choice.as_ref().unwrap().questions[0].question,
            "어느 쪽을 고를래?"
        );
        drop_agent(&agent);
    }

    #[test]
    fn a_second_ask_with_the_same_question_stays_one_card() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "ask-same-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        begin_turn(&agent);
        on_assistant_delta(&agent, "진행해도 되는지 알려 주세요.");
        let detail = |label: &str| {
            format!(
                r#"{{"questions":[{{"question":"어떻게 할까요?","options":[{{"label":"{label}"}},{{"label":"그대로 둔다"}}]}}]}}"#
            )
        };
        push_tool(
            &agent,
            Some("call-1"),
            "ask_user_question",
            &detail("지운다 (Recommended)"),
        );
        push_tool(&agent, Some("call-2"), "ask_user_question", &detail("지운다"));
        let cards: Vec<_> = messages(&agent)
            .into_iter()
            .filter(|m| m.choice.is_some())
            .collect();
        assert_eq!(cards.len(), 1);
        let q = &cards[0].choice.as_ref().unwrap().questions[0];
        assert_eq!(q.question, "어떻게 할까요?");
        // The first card stays; its "(Recommended)" became the mark.
        assert_eq!(q.options[0].label, "지운다");
        assert!(q.options[0].recommended);
        assert!(has_pending_question(&agent, "어떻게 할까요?"));
        drop_agent(&agent);
    }

    #[test]
    fn a_header_chip_does_not_decide_the_question() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "ask-header-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        begin_turn(&agent);
        push_tool(
            &agent,
            Some("call-1"),
            "ask_user_question",
            r#"{"questions":[{"header":"Pick","question":"어느 쪽을 고를래?","options":[{"label":"A"},{"label":"B"}]}]}"#,
        );
        push_tool(
            &agent,
            Some("call-2"),
            "ask_user_question",
            r#"{"questions":[{"header":"Pick","question":"이름을 뭐로 할까?","options":[{"label":"가"},{"label":"나"}]}]}"#,
        );
        let questions: Vec<_> = messages(&agent)
            .into_iter()
            .filter_map(|m| m.choice)
            .map(|c| c.questions[0].question.clone())
            .collect();
        assert_eq!(
            questions,
            vec!["어느 쪽을 고를래?".to_string(), "이름을 뭐로 할까?".to_string()]
        );
        push_tool(
            &agent,
            Some("call-3"),
            "ask_user_question",
            r#"{"questions":[{"header":"Other","question":"어느 쪽을 고를래?","options":[{"label":"C"},{"label":"D"}]}]}"#,
        );
        let n = messages(&agent)
            .into_iter()
            .filter(|m| m.choice.is_some())
            .count();
        assert_eq!(n, 2);
        drop_agent(&agent);
    }

    #[test]
    fn a_later_turn_reuses_the_open_question() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "ask-later-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        begin_turn(&agent);
        on_assistant_delta(&agent, "진행해도 되는지 알려 주세요.");
        push_tool(
            &agent,
            Some("call-1"),
            "ask_user_question",
            r#"{"question":"어떻게 할까요?","options":[{"label":"지운다"},{"label":"그대로 둔다"}]}"#,
        );
        end_turn(&agent);
        begin_turn(&agent);
        on_assistant_delta(&agent, "다시 물어볼게요.");
        push_tool(
            &agent,
            Some("call-2"),
            "ask_user_question",
            r#"{"question":"어떻게 할까요?","options":[{"label":"다른 답"},{"label":"그대로 둔다"}]}"#,
        );
        let cards: Vec<_> = messages(&agent)
            .into_iter()
            .filter(|m| m.choice.is_some())
            .collect();
        assert_eq!(cards.len(), 1);
        assert_eq!(
            cards[0].choice.as_ref().unwrap().questions[0].options[0].label,
            "지운다"
        );
        drop_agent(&agent);
    }

    #[test]
    fn a_different_question_opens_its_own_card() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "ask-diff-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        begin_turn(&agent);
        push_tool(
            &agent,
            Some("call-1"),
            "ask_user_question",
            r#"{"question":"어느 쪽을 고를래?","options":[{"label":"A"},{"label":"B"}]}"#,
        );
        push_tool(
            &agent,
            Some("call-2"),
            "ask_user_question",
            r#"{"question":"이름을 뭐로 할까?","options":[{"label":"가"},{"label":"나"}]}"#,
        );
        let n = messages(&agent)
            .into_iter()
            .filter(|m| m.choice.is_some())
            .count();
        assert_eq!(n, 2);
        drop_agent(&agent);
    }

    #[test]
    fn ask_tool_fields_become_a_choice() {
        let _home = crate::paths::testing::temp_home("transcript");
        let agent = format!(
            "ask-in-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        drop_agent(&agent);
        begin_turn(&agent);
        push_tool(
            &agent,
            Some("call-in"),
            "AskUserQuestion",
            r#"{"question":"로그인","fields":[{"label":"아이디"},{"label":"비밀번호","type":"password"}]}"#,
        );
        let last = messages(&agent).last().cloned().unwrap();
        let card = last.choice.as_ref().expect("choice");
        assert_eq!(card.questions[0].question, "로그인");
        assert!(card.questions[0].options.is_empty());
        assert_eq!(card.questions[0].fields.len(), 2);
        assert!(card.questions[0].fields[1].secret);
        let resolved = resolve_choice(
            &agent,
            &card.id,
            &[],
            &[vec!["ada".into(), "s3cret".into()]], &[],
            false,
        )
        .unwrap();
        assert_eq!(resolved.state, crate::protocol::ChoiceState::Answered);
        assert_eq!(
            crate::choice::format_answer(&resolved),
            "로그인\n아이디: ada\n비밀번호: s3cret"
        );
        drop_agent(&agent);
    }

    /// What the reads and the save changed in idle-unload stage 5a-2 made
    /// before it, from the whole chat copied out and the whole file built as
    /// one string. Kept as they were, to hold the new ones to the same bytes.
    mod before {
        use super::super::*;

        pub(super) fn recap(rows: &[ChatMessage]) -> Option<String> {
            recap_of(rows)
        }

        pub(super) fn prior_recap_excluding(rows: &[ChatMessage], skip: &[String]) -> Option<String> {
            excluding(rows, skip)
        }

        pub(super) fn recap_since(rows: &[ChatMessage], since_ms: i64, skip: &[String]) -> Option<String> {
            let kept: Vec<ChatMessage> = rows
                .to_vec()
                .into_iter()
                .filter(|m| (m.ts as i64) >= since_ms && !skip.iter().any(|id| id == &m.id))
                .collect();
            recap_of(&kept)
        }

        fn excluding(msgs: &[ChatMessage], skip: &[String]) -> Option<String> {
            if skip.is_empty() {
                return prior_of(msgs);
            }
            let kept: Vec<ChatMessage> = msgs
                .iter()
                .filter(|m| !skip.iter().any(|id| id == &m.id))
                .cloned()
                .collect();
            recap_of(&kept)
        }

        fn prior_of(msgs: &[ChatMessage]) -> Option<String> {
            let mut end = msgs.len();
            if let Some(last) = msgs.iter().rposition(|m| !m.queued && !is_work(m)) {
                if msgs[last].role != Role::Assistant {
                    end = last;
                }
            }
            recap_of(&msgs[..end])
        }

        fn recap_of(msgs: &[ChatMessage]) -> Option<String> {
            let mut lines = Vec::new();
            let mut used = 0;
            let mut cut = false;
            for msg in msgs.iter().rev() {
                if msg.queued || is_work(msg) {
                    continue;
                }
                let shown = crate::rows::display_text(msg);
                let text = crate::secrets::redact(&shown);
                if text.is_empty() {
                    continue;
                }
                let who = if msg.role == Role::Assistant {
                    "assistant"
                } else {
                    &msg.from
                };
                let line = format!("{who}: {text}");
                let len = line.chars().count();
                if used + len > RECAP_BUDGET {
                    if lines.is_empty() {
                        let tail: String = text.chars().skip(len - RECAP_BUDGET).collect();
                        lines.push(format!("{who}: (start left out) {tail}"));
                    }
                    cut = true;
                    break;
                }
                used += len;
                lines.push(line);
            }
            if lines.is_empty() {
                return None;
            }
            if cut {
                lines.push("(earlier messages left out)".into());
            }
            lines.reverse();
            Some(lines.join("\n\n"))
        }

        fn stored_line(m: &ChatMessage, masking: bool) -> serde_json::Result<(String, bool)> {
            if !masking {
                return serde_json::to_string(m).map(|line| (line, false));
            }
            let mut v = serde_json::to_value(m)?;
            let hid = crate::secrets::redact_json(&mut v);
            serde_json::to_string(&v).map(|line| (line, hid))
        }

        /// The file's text, where each line starts, and whether a line is
        /// not its row.
        pub(super) fn stored_lines(rows: &[ChatMessage], base: u64, masking: bool) -> (String, Vec<u64>, bool) {
            let mut out = String::new();
            let mut starts = Vec::with_capacity(rows.len());
            let mut masked = false;
            for m in rows {
                let cleared = holds_secret(m);
                let line = if cleared {
                    let mut stored = m.clone();
                    redact_secrets(&mut stored);
                    stored_line(&stored, masking)
                } else {
                    stored_line(m, masking)
                };
                if let Ok((line, hid)) = line {
                    masked |= cleared || hid;
                    starts.push(base + out.len() as u64);
                    out.push_str(&line);
                    out.push('\n');
                }
            }
            (out, starts, masked)
        }
    }

    /// A live secret, for as long as the guard is held: rows that hold its
    /// value are masked in a recap and on disk. Its value is in no other
    /// test's rows.
    struct LiveSecret(&'static str);

    impl LiveSecret {
        fn new(name: &'static str, value: &str) -> Self {
            crate::secrets::with_store(|s, v| {
                s.put(
                    crate::secrets::NewSecret {
                        name: name.into(),
                        about: None,
                        scope: crate::secrets::Scope::All,
                        storage: crate::secrets::Storage::Saved,
                        keychain: false,
                        domains: Vec::new(),
                        value: zeroize::Zeroizing::new(value.into()),
                        shown: false,
                        account: None,
                        agent: None,
                    },
                    1,
                    v,
                )
                .map(|_| ())
            })
            .unwrap();
            assert!(crate::secrets::active());
            LiveSecret(name)
        }
    }

    impl Drop for LiveSecret {
        fn drop(&mut self) {
            let _ = crate::secrets::with_store(|s, v| s.forget(&crate::secrets::Scope::All, self.0, v));
        }
    }

    const RECAP_SECRET: &str = "zq-recap-secret-0042";

    /// A row of a made-up chat for a recap: of any kind `made_up_row` makes,
    /// or a subagent's note, by the user, the bot or another bot, with words
    /// of any length, from none to more than a recap holds, now and then with
    /// a live secret in them. Only kinds nothing waits on when `resting`.
    fn recap_row(i: usize, next: &mut impl FnMut(usize) -> usize, ts: u64, resting: bool) -> ChatMessage {
        let pick = if resting { RESTING_PICKS[next(RESTING_PICKS.len())] } else { next(21) };
        let mut m = made_up_row(i, pick, ts, 10_000);
        if next(15) == 0 {
            m.role = Role::System;
            m.from = "sub:helper".into();
        }
        if next(10) == 0 {
            m.role = Role::User;
            m.from = format!("bot-{}", next(3));
        }
        let words = |n: usize| "말 하나, ".chars().cycle().take(n).collect::<String>();
        m.text = match next(12) {
            0 => String::new(),
            1 => "  \n ".into(),
            2 => words(RECAP_BUDGET - 3 + next(10)),
            3 | 4 => words(500 + next(3_500)),
            5 => format!("{} {RECAP_SECRET} {}", words(next(300)), words(next(300))),
            6 => format!("{RECAP_SECRET}"),
            _ => format!("{} {i}", words(1 + next(120))),
        };
        m
    }

    /// `rows` as the bytes of a chat file.
    fn lines_of(rows: &[ChatMessage]) -> Vec<u8> {
        rows.iter().flat_map(|m| (serde_json::to_string(m).unwrap() + "\n").into_bytes()).collect()
    }

    /// What `recap`, `prior_recap_excluding` and `recap_since` give for a
    /// chat, over every way they are asked in a turn.
    fn recaps_of(key: &str, asks: &[(Vec<String>, i64)]) -> Vec<[Option<String>; 3]> {
        asks.iter()
            .map(|(skip, since)| [recap(key), prior_recap_excluding(key, skip), recap_since(key, *since, skip)])
            .collect()
    }

    /// The recaps of a chat are the same bytes, line for line, as they were
    /// made from the whole chat copied out, wherever the chat is: in memory
    /// (read newest first under the lock), parked, or not in the map (read
    /// from the file a row at a time, keeping only what a recap reaches). Over
    /// made-up chats of every kind of row, with words of every length around
    /// the budget, live secrets that change a row's length, and each way a
    /// turn asks: no rows to skip (the last line the user said is left out),
    /// the rows this turn sends, and from a time on. A parked chat stays
    /// parked and is not read in.
    #[test]
    fn a_recap_is_the_same_wherever_the_chat_is() {
        crate::paths::testing::with_home("recap-same", || {
            let _live = LiveSecret::new("RECAP_SAME_TEST", RECAP_SECRET);
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            let mut next = move |n: usize| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % n.max(1) as u64) as usize
            };
            let (mut parked, mut cut, mut prior_cut) = (0, 0, 0);
            for c in 0..60 {
                let key = unique(&format!("recapsame{c}"));
                let n = next(90);
                let mut ts = 5_000u64;
                let rows: Vec<ChatMessage> = (0..n)
                    .map(|i| {
                        ts += next(3) as u64;
                        recap_row(i, &mut next, ts, c % 2 == 0)
                    })
                    .collect();
                let path = paths::transcript_path(&key);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, lines_of(&rows)).unwrap();
                let ids: Vec<String> = rows.iter().map(|m| m.id.clone()).collect();
                let pick = |next: &mut dyn FnMut(usize) -> usize| ids.get(next(ids.len() + 1)).cloned().unwrap_or_else(|| "gone".into());
                let mut asks = vec![(Vec::new(), 0), (ids.last().cloned().into_iter().collect(), 0)];
                let skip: Vec<String> = (0..1 + next(3)).map(|_| pick(&mut next)).collect();
                let since = rows.get(next(n + 1)).map_or(i64::MAX, |m| m.ts as i64);
                asks.push((skip, since));
                let want: Vec<[Option<String>; 3]> = asks
                    .iter()
                    .map(|(skip, since)| {
                        [before::recap(&rows), before::prior_recap_excluding(&rows, skip), before::recap_since(&rows, *since, skip)]
                    })
                    .collect();
                cut += usize::from(want[0][0].as_deref().is_some_and(|r| r.starts_with("(earlier messages left out)")));
                prior_cut += usize::from(want[0][1].as_deref().is_some_and(|r| r.starts_with("(earlier messages left out)")));

                // Not in the map: read from the file, and not put in.
                store::forget(&key);
                assert_eq!(recaps_of(&key, &asks), want, "chat {c}, from its file");
                assert_eq!(slot_of(&key), None, "chat {c}: a recap put it in the map");
                // Parked at a boot, when nothing in it waits.
                if restore_agent(&key) == Restored::Parked {
                    parked += 1;
                    let (before_reads, _) = reads_since();
                    assert_eq!(recaps_of(&key, &asks), want, "chat {c}, parked");
                    assert_eq!(slot_of(&key), PARKED, "chat {c}");
                    assert_eq!(store::reloads_of(&key), 0, "chat {c}: a recap read it in");
                    assert_eq!(reads_since().0, 0, "chat {c}: a recap read the file whole ({before_reads} before)");
                }
                // In memory.
                store::forget(&key);
                load_agent(&key);
                assert_eq!(slot_of(&key), LOADED);
                assert_eq!(recaps_of(&key, &asks), want, "chat {c}, in memory");
                drop_agent(&key);
            }
            assert!(parked > 10 && cut > 10 && prior_cut > 10, "{parked} parked, {cut} cut, {prior_cut} cut before the last line");
        });
    }

    /// A save of the secrets holds their lock while it reads the Keychain,
    /// maybe behind a dialog. No recap, page or save of a chat waits on it.
    #[test]
    fn a_save_of_the_secrets_holds_up_no_chat() {
        crate::paths::testing::with_home("recap-secrets-wait", || {
            let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            let (a, b) = (format!("recap-wait-a-{n}"), format!("recap-wait-b-{n}"));
            for id in [&a, &b] {
                load_agent(id);
                push_user(id, "u", "hello");
            }
            let _live = LiveSecret::new("HELD_UP_TEST", RECAP_SECRET);
            let held = crate::secrets::hold_store();
            let (tx, rx) = std::sync::mpsc::channel();
            {
                let (a, b) = (a.clone(), b.clone());
                std::thread::spawn(move || {
                    let quoted = recap(&a);
                    push_user(&b, "u", RECAP_SECRET);
                    flush();
                    let _ = tx.send((quoted, messages(&b).len(), fs::read_to_string(paths::transcript_path(&b)).unwrap()));
                });
            }
            let did = rx.recv_timeout(std::time::Duration::from_secs(5));
            drop(held);
            let (quoted, rows, on_disk) = did.expect("a chat waited on the secrets");
            assert_eq!(quoted.as_deref(), Some("u: hello"));
            assert_eq!(rows, 2);
            assert!(!on_disk.contains(RECAP_SECRET));
            drop_agent(&a);
            drop_agent(&b);
        });
    }

    fn secret_of(name: &str, value: &str, scope: crate::secrets::Scope, storage: crate::secrets::Storage) -> crate::secrets::NewSecret {
        crate::secrets::NewSecret {
            name: name.into(),
            about: None,
            scope,
            storage,
            keychain: false,
            domains: Vec::new(),
            value: zeroize::Zeroizing::new(value.into()),
            shown: false,
            account: None,
            agent: None,
        }
    }

    fn keep_secret(name: &str, value: &str) {
        crate::secrets::keep_for_test(name, value);
    }

    fn one_off(name: &str, value: &str, bot: &str) {
        let new = secret_of(name, value, crate::secrets::Scope::Bot(bot.into()), crate::secrets::Storage::Memory);
        crate::secrets::with_store(|s, v| s.put(new, 1, v)).unwrap();
    }

    /// Whether any file of this test's home holds `value`.
    fn in_a_file(value: &str) -> Vec<PathBuf> {
        let (mut found, mut dirs) = (Vec::new(), vec![paths::home_dir()]);
        while let Some(dir) = dirs.pop() {
            for path in fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
                if path.is_dir() {
                    dirs.push(path);
                } else if fs::read(&path).is_ok_and(|b| String::from_utf8_lossy(&b).contains(value)) {
                    found.push(path);
                }
            }
        }
        found
    }

    /// A turn that ends while its chat is being saved: the save goes by the
    /// values it began with, to its last row.
    #[test]
    fn a_turn_that_ends_during_a_save_leaves_no_value_in_the_file() {
        crate::paths::testing::with_home("mask-save", || {
            for round in 0..12u64 {
                let key = unique(&format!("masksave{round}"));
                for _ in 0..150 {
                    push_user(&key, "user", &"가 ".repeat(700));
                }
                push_user(&key, "user", &format!("값 {RECAP_SECRET}"));
                cancel_expect(&key);
                one_off("ONCE", RECAP_SECRET, &key);
                let saving = std::thread::spawn(flush);
                std::thread::sleep(Duration::from_micros(300 * round));
                assert_eq!(crate::secrets::end_turn(&key), ["ONCE"]);
                crate::secrets::drop_late(crate::secrets::after_late());
                saving.join().unwrap();
                // As a crash right here would leave it, and once saved again.
                assert_eq!(in_a_file(RECAP_SECRET), Vec::<PathBuf>::new(), "round {round}, as saved");
                flush();
                assert_eq!(in_a_file(RECAP_SECRET), Vec::<PathBuf>::new(), "round {round}");
                drop_agent(&key);
            }
        });
    }

    /// A value is masked until the saves that may hold it are out.
    #[test]
    fn a_value_is_masked_until_the_saves_under_way_are_out() {
        crate::paths::testing::with_home("mask-wait", || {
            let key = unique("maskwait");
            one_off("ONCE", RECAP_SECRET, &key);
            crate::secrets::end_turn(&key);
            let saving = disk();
            let dropping = std::thread::spawn(|| crate::secrets::drop_late(crate::secrets::after_late()));
            std::thread::sleep(Duration::from_millis(200));
            assert_eq!(crate::secrets::redact(RECAP_SECRET), crate::secrets::MASK);
            drop(saving);
            dropping.join().unwrap();
            assert_eq!(crate::secrets::redact(RECAP_SECRET), RECAP_SECRET);
        });
    }

    /// A row that comes with the value as it stops being masked loses it too.
    #[test]
    fn a_row_that_comes_as_a_value_is_dropped_is_masked() {
        crate::paths::testing::with_home("mask-drop", || {
            let key = unique("maskdrop");
            push_user(&key, "user", "첫 줄");
            one_off("ONCE", RECAP_SECRET, &key);
            crate::secrets::end_turn(&key);
            let saving = disk();
            let dropping = std::thread::spawn(|| crate::secrets::drop_late(crate::secrets::after_late()));
            std::thread::sleep(Duration::from_millis(200));
            push_user(&key, "user", &format!("늦게 온 {RECAP_SECRET}"));
            cancel_expect(&key);
            drop(saving);
            dropping.join().unwrap();
            assert_eq!(crate::secrets::redact(RECAP_SECRET), RECAP_SECRET, "dropped");
            // The whole file again.
            store::with_resident(&key, |chat| {
                chat.messages[0].text = "바꾼 말".into();
                persist(&key, chat);
            });
            flush();
            assert_eq!(in_a_file(RECAP_SECRET), Vec::<PathBuf>::new());
            assert_eq!(in_a_file("늦게 온").len(), 1);
            drop_agent(&key);
        });
    }

    /// The store's lock held by a save of the secrets: a value waits for the
    /// next round, and the saves of the chats do not wait at all.
    #[test]
    fn a_busy_store_leaves_a_value_masked_for_the_next_round() {
        crate::paths::testing::with_home("mask-busy", || {
            let key = unique("maskbusy");
            one_off("ONCE", RECAP_SECRET, &key);
            crate::secrets::end_turn(&key);
            let store = crate::secrets::hold_store();
            std::thread::spawn(|| crate::secrets::drop_late(crate::secrets::after_late())).join().unwrap();
            assert_eq!(crate::secrets::redact(RECAP_SECRET), crate::secrets::MASK);
            drop(store);
            crate::secrets::drop_late(crate::secrets::after_late());
            assert_eq!(crate::secrets::redact(RECAP_SECRET), RECAP_SECRET);
        });
    }

    /// Deleted, written over, or gone with its bot: what the chat said before
    /// is masked in memory by then, so a later save of the whole file is too.
    #[test]
    fn a_value_that_went_does_not_come_back_with_a_whole_save() {
        use crate::secrets::{with_store, Scope, Storage};
        crate::paths::testing::with_home("mask-gone", || {
            let bot = unique("maskgone");
            type Goes = Box<dyn Fn(&str)>;
            let ways: Vec<(&str, Goes)> = vec![
                ("deleted", Box::new(|_| assert!(with_store(|s, v| s.forget(&Scope::All, "KEPT", v)).unwrap()))),
                ("written over", Box::new(|_| keep_secret("KEPT", "zq-another-value-0044"))),
                ("taken out by a change that then failed", Box::new(|_| {
                    let failed = with_store(|s, v| {
                        s.forget(&Scope::All, "KEPT", v)?;
                        anyhow::bail!("no") as anyhow::Result<()>
                    });
                    assert!(failed.is_err());
                })),
                ("gone with its bot", Box::new(|bot| {
                    let _ = with_store(|s, v| {
                        s.forget(&Scope::All, "KEPT", v)?;
                        s.put(secret_of("OWN", RECAP_SECRET, Scope::Bot(bot.into()), Storage::Saved), 1, v)?;
                        Ok(())
                    });
                    with_store(|s, v| {
                        s.forget_bot(bot, v);
                        Ok(())
                    })
                    .unwrap();
                })),
            ];
            for (how, go) in ways {
                let key = unique("maskgone");
                let first = push_user(&key, "user", "첫 줄").id;
                push_user(&key, "user", &format!("값 {RECAP_SECRET} 과 \"{RECAP_SECRET}\""));
                cancel_expect(&key);
                keep_secret("KEPT", RECAP_SECRET);
                flush();
                assert_eq!(in_a_file(RECAP_SECRET), Vec::<PathBuf>::new(), "{how}, before");
                go(&bot);
                assert_eq!(in_a_file(RECAP_SECRET), Vec::<PathBuf>::new(), "{how}, right after");
                crate::secrets::drop_late(crate::secrets::after_late());
                assert_eq!(crate::secrets::redact(RECAP_SECRET), RECAP_SECRET, "{how}");
                set_text(&key, &first, "고친 첫 줄");
                flush();
                assert_eq!(in_a_file(RECAP_SECRET), Vec::<PathBuf>::new(), "{how}, saved whole");
                assert_eq!(messages(&key)[1].text, "값 ••• 과 \"•••\"");
                drop_agent(&key);
            }
        });
    }

    /// What was said before the value was known is in the file as it was
    /// said. The value going takes it out of there too.
    #[test]
    fn a_value_said_before_it_was_known_leaves_the_file_when_it_goes() {
        crate::paths::testing::with_home("mask-before", || {
            let key = unique("maskbefore");
            push_user(&key, "user", RECAP_SECRET);
            cancel_expect(&key);
            flush();
            one_off("ONCE", RECAP_SECRET, &key);
            crate::secrets::end_turn(&key);
            flush();
            assert_eq!(in_a_file(RECAP_SECRET), Vec::<PathBuf>::new());
            drop_agent(&key);
        });
    }

    /// Background work can say a one-off value after its turn. Such a row is
    /// masked as it is written, and in memory by the time the value is not
    /// looked for any more. Kept meanwhile, the value is not for use.
    #[test]
    fn a_row_that_comes_after_its_turn_is_masked_too() {
        crate::paths::testing::with_home("mask-late", || {
            let key = unique("masklate");
            let first = push_user(&key, "user", "첫 줄").id;
            one_off("ONCE", RECAP_SECRET, &key);
            crate::secrets::end_turn(&key);
            assert!(crate::secrets::read_store(|s| s.visible(&key, None)).is_empty());
            push_user(&key, "user", &format!("늦은 줄 {RECAP_SECRET}"));
            cancel_expect(&key);
            flush();
            assert_eq!(in_a_file(RECAP_SECRET), Vec::<PathBuf>::new());
            // Not due yet.
            crate::secrets::drop_late(Instant::now());
            assert_eq!(crate::secrets::redact(RECAP_SECRET), crate::secrets::MASK);
            crate::secrets::drop_late(crate::secrets::after_late());
            assert_eq!(crate::secrets::redact(RECAP_SECRET), RECAP_SECRET);
            set_text(&key, &first, "고친 첫 줄");
            flush();
            assert_eq!(in_a_file(RECAP_SECRET), Vec::<PathBuf>::new());
            drop_agent(&key);
        });
    }

    /// A reply being written keeps its text as it is, since where it goes on
    /// is counted in it: its value is masked until the reply is done.
    #[test]
    fn a_value_in_a_reply_being_written_is_masked_until_it_is_done() {
        crate::paths::testing::with_home("mask-writing", || {
            let key = unique("maskwriting");
            begin_turn(&key);
            on_assistant_delta(&key, &format!("값은 {RECAP_SECRET}"));
            one_off("ONCE", RECAP_SECRET, &key);
            crate::secrets::end_turn(&key);
            crate::secrets::drop_late(crate::secrets::after_late());
            assert_eq!(crate::secrets::redact(RECAP_SECRET), crate::secrets::MASK);
            on_assistant_delta(&key, " 이에요");
            end_turn(&key);
            crate::secrets::drop_late(crate::secrets::after_late());
            assert_eq!(crate::secrets::redact(RECAP_SECRET), RECAP_SECRET);
            assert_eq!(messages(&key).last().unwrap().text, "값은 ••• 이에요");
            flush();
            assert_eq!(in_a_file(RECAP_SECRET), Vec::<PathBuf>::new());
            drop_agent(&key);
        });
    }

    /// A parked chat and a copy of a chat hold none either.
    #[test]
    fn a_parked_chat_and_a_copy_lose_a_value_that_went() {
        crate::paths::testing::with_home("mask-copy", || {
            let (src, _) = resting_chat("maskcopy", 2);
            push_user(&src, "user", &format!("값 {RECAP_SECRET}"));
            cancel_expect(&src);
            flush();
            keep_secret("KEPT", RECAP_SECRET);
            let copy = unique("maskcopied");
            copy_chat(&src, &copy);
            assert_eq!(messages(&copy).last().unwrap().text, "값 •••");
            store::with_resident(&src, |chat| chat.sealed_result = Some(("x".into(), RECAP_SECRET.into())));
            park_now(&src);
            crate::secrets::with_store(|s, v| s.forget(&crate::secrets::Scope::All, "KEPT", v)).unwrap();
            assert_eq!(slot_of(&src), PARKED);
            assert_eq!(sealed_result(&src, "x").as_deref(), Some(crate::secrets::MASK));
            crate::secrets::drop_late(crate::secrets::after_late());
            flush();
            assert!(in_a_file(RECAP_SECRET).iter().all(|p| *p == paths::transcript_path(&src)));
            drop_agent(&src);
            drop_agent(&copy);
        });
    }

    /// The archive is read from rows as the chat's file has them, live value
    /// or not, and loses one it took in before the value was known.
    #[test]
    fn the_archive_index_holds_no_value() {
        crate::paths::testing::with_home("mask-index", || {
            let value = "sunflowers";
            let say = |key: &str, text: &str| {
                begin_turn(key);
                on_assistant_delta(key, text);
                end_turn(key);
                flush();
                crate::archive_index::flush();
            };
            let key = unique("maskindex");
            say(&key, "https://github.com/plain/app/pull/1");
            assert_eq!(in_a_file("plain/app/pull/1").len(), 2, "the chat and its index");
            // Taken in before it was known.
            say(&key, &format!("https://github.com/{value}/early/pull/2"));
            keep_secret("KEPT", value);
            say(&key, &format!("https://github.com/{value}/late/pull/3 와 `/tmp/{value}/notes.md`"));
            // Read from the chat, as a sheet opened for the first time does.
            crate::archive_index::forget(&key);
            crate::archive_index::ensure_built(&key);
            crate::archive_index::flush();
            let index = paths::home_dir().join("archive-index");
            assert!(in_a_file(value).iter().all(|p| !p.starts_with(&index)), "built");

            let other = unique("maskindex");
            crate::secrets::with_store(|s, v| s.forget(&crate::secrets::Scope::All, "KEPT", v)).unwrap();
            crate::secrets::drop_late(crate::secrets::after_late());
            say(&other, &format!("https://github.com/{value}/early/pull/2"));
            assert!(in_a_file(value).iter().any(|p| p.starts_with(&index)));
            keep_secret("KEPT", value);
            crate::secrets::with_store(|s, v| s.forget(&crate::secrets::Scope::All, "KEPT", v)).unwrap();
            flush();
            crate::archive_index::flush();
            assert_eq!(in_a_file(value), Vec::<PathBuf>::new(), "gone");

            // An index that is a file only, as after a restart.
            crate::secrets::drop_late(crate::secrets::after_late());
            say(&other, &format!("https://github.com/{value}/early/pull/4 https://github.com/plain/app/pull/5"));
            crate::archive_index::forget_memory(&other);
            keep_secret("KEPT", value);
            crate::secrets::with_store(|s, v| s.forget(&crate::secrets::Scope::All, "KEPT", v)).unwrap();
            flush();
            crate::archive_index::flush();
            assert_eq!(in_a_file(value), Vec::<PathBuf>::new(), "gone, not in memory");
            assert!(in_a_file("plain/app/pull/5").iter().any(|p| p.starts_with(&index)), "the rest of it stays");
            drop_agent(&key);
            drop_agent(&other);
        });
    }

    /// The rows a pass over a file keeps for a recap (`RecapTail`) give the
    /// recap all the rows give, over many more made-up chats than a file test
    /// makes, many longer than the budget; and they are a few, never the chat.
    #[test]
    fn a_recap_of_a_file_keeps_only_the_rows_it_can_reach() {
        let _home = crate::paths::testing::temp_home("transcript");
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        // Live for the whole test: the home is this one's own until it ends,
        // so the copy (`masks`) and the old recap mask the same.
        let _live = LiveSecret::new("RECAP_TAIL_TEST", RECAP_SECRET);
        let masks = crate::secrets::masks();
        for c in 0..2_000 {
            let n = next(if c % 10 == 0 { 600 } else { 60 });
            let rows: Vec<ChatMessage> = (0..n).map(|i| recap_row(i, &mut next, 5_000 + i as u64, false)).collect();
            for prior in [false, true] {
                let mut tail = RecapTail::default();
                rows.iter().cloned().for_each(|m| tail.push(m, &masks));
                let got = recap_newest_first(tail.rows.iter().rev().map(|(m, _)| m), prior, &masks);
                let want = if prior { before::prior_recap_excluding(&rows, &[]) } else { before::recap(&rows) };
                assert_eq!(got, want, "chat {c}, prior {prior}");
                // What the budget quotes (each row at least ": y", from
                // nobody), and two more.
                assert!(tail.rows.len() <= RECAP_BUDGET / 3 + 2, "chat {c}: {} rows kept", tail.rows.len());
            }
        }
        // Ten thousand short rows: about as many as fit, not the chat.
        let mut tail = RecapTail::default();
        for i in 0..10_000 {
            let mut m = made_up_row(i, 1, i as u64, 0);
            m.text = format!("{i:0>95}");
            tail.push(m, &masks);
        }
        assert!(tail.rows.len() < 130, "{} rows kept", tail.rows.len());
    }

    /// The reads that now keep only what they give back (the last rows, a
    /// row looked for, the earliest time of some rows, every row, the cards
    /// still open, a copy for a cloned bot) give what they gave from the
    /// whole chat, wherever it is: in memory, parked, or only in its file.
    /// A parked chat stays parked.
    #[test]
    fn the_reads_that_keep_little_give_what_the_whole_chat_gave() {
        crate::paths::testing::with_home("keep-little", || {
            let mut seed = 0x1234_5678_9abc_def1u64;
            let mut next = move |n: usize| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed % n.max(1) as u64) as usize
            };
            let mut parked = 0;
            for c in 0..40 {
                let key = unique(&format!("keeplittle{c}"));
                let n = next(60);
                let rows: Vec<ChatMessage> = (0..n)
                    .map(|i| {
                        let pick = if c % 2 == 0 { RESTING_PICKS[next(RESTING_PICKS.len())] } else { next(20) };
                        made_up_row(i, pick, 5_000 + next(100) as u64, 10_000)
                    })
                    .collect();
                let path = paths::transcript_path(&key);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, lines_of(&rows)).unwrap();
                let ids: Vec<String> = (0..3).map(|_| rows.get(next(n + 1)).map_or("gone".into(), |m| m.id.clone())).collect();
                let open: Vec<ChoiceCard> = rows
                    .iter()
                    .filter_map(|m| m.choice.as_deref().filter(|c| c.state == ChoiceState::Pending).cloned())
                    .collect();
                let copied = |rows: &[ChatMessage]| {
                    as_json(
                        &rows
                            .iter()
                            .filter(|m| {
                                !m.queued
                                    && !m.choice.as_ref().is_some_and(|c| c.state == ChoiceState::Pending)
                                    && !m.secret.as_ref().is_some_and(|c| c.state == crate::protocol::SecretCardState::Pending)
                                    && m.approval != Some(ApprovalState::Pending)
                            })
                            .cloned()
                            .collect::<Vec<_>>(),
                    )
                };
                let check = |at: &str, pending: bool| {
                    for k in [0, 1, 8, n, n + 5] {
                        assert_eq!(as_json(&last_rows(&key, k)), as_json(&rows[n.saturating_sub(k)..]), "chat {c}, {at}: last {k}");
                    }
                    assert_eq!(as_json(&messages(&key)), as_json(&rows), "chat {c}, {at}: every row");
                    for id in &ids {
                        assert_eq!(any_row(&key, |m| &m.id == id), rows.iter().any(|m| &m.id == id), "chat {c}, {at}: {id}");
                    }
                    let earliest = rows.iter().filter(|m| ids.contains(&m.id)).map(|m| m.ts).min();
                    assert_eq!(earliest_ts(&key, &ids), earliest, "chat {c}, {at}");
                    if pending {
                        let got = serde_json::to_value(pending_choices(&key)).unwrap();
                        assert_eq!(got, serde_json::to_value(&open).unwrap(), "chat {c}, {at}: open cards");
                    }
                    // A clone's copy of it.
                    let dst = unique(&format!("keeplittle{c}-copy"));
                    copy_chat(&key, &dst);
                    assert_eq!(as_json(&messages(&dst)), copied(&rows), "chat {c}, {at}: the copy");
                    drop_agent(&dst);
                };
                store::forget(&key);
                check("in its file", true);
                assert_eq!(slot_of(&key), None, "chat {c}: a read put it in the map");
                if restore_agent(&key) == Restored::Parked {
                    parked += 1;
                    reads_since();
                    // A parked chat has no open card: not asked.
                    check("parked", false);
                    assert_eq!(slot_of(&key), PARKED, "chat {c}");
                    assert_eq!(store::reloads_of(&key), 0, "chat {c}: a read read it in");
                    assert_eq!(reads_since().0, 0, "chat {c}: a read read the file whole");
                }
                store::forget(&key);
                load_agent(&key);
                check("in memory", true);
                drop_agent(&key);
            }
            assert!(parked > 10, "{parked} parked");
        });
    }

    /// A read of a file that fails past the rows a read wanted gives no rows,
    /// as a read that kept every row gave: a row looked for and found before
    /// the failure is not found, and a recap is none.
    #[test]
    fn a_read_that_fails_gives_no_rows_even_past_what_it_wanted() {
        crate::paths::testing::with_home("keep-little-fails", || {
            let key = unique("keeplittlefails");
            let rows: Vec<ChatMessage> = (0..50).map(|i| made_up_row(i, 1, 5_000 + i as u64, 0)).collect();
            let path = paths::transcript_path(&key);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let bytes = lines_of(&rows);
            fs::write(&path, &bytes).unwrap();
            store::forget(&key);
            let first = &rows[0].id;
            assert!(any_row(&key, |m| &m.id == first));
            let _fails = seam("read-fails", &path, (bytes.len() / 2) as u64);
            assert!(!any_row(&key, |m| &m.id == first));
            assert!(last_rows(&key, 3).is_empty());
            assert!(messages(&key).is_empty());
            assert_eq!(earliest_ts(&key, &[first.clone()]), None);
            assert_eq!(recap(&key), None);
            assert_eq!(slot_of(&key), None);
        });
    }

    /// The cards still open in a parked chat: none, and the chat stays
    /// parked and is not read. A stop asks this of the bot it stops.
    #[test]
    fn pending_choices_of_a_parked_chat_leaves_it_parked() {
        crate::paths::testing::with_home("pending-parked", || {
            let (key, _) = resting_chat("pendingparked", 30);
            park_now(&key);
            reads_since();
            assert!(pending_choices(&key).is_empty());
            assert!(close_pending_choices(&key).is_empty());
            assert_eq!(slot_of(&key), PARKED);
            assert_eq!(store::reloads_of(&key), 0);
            assert_eq!(reads_since().0, 0);
            drop_agent(&key);
        });
    }

    /// A chat read in takes room for its rows and their places in the file
    /// once, exactly: a parked one knows how many it has, and so does a boot
    /// that reads in a chat something waits on. Every row of a parked chat,
    /// copied out, is exactly as long as its rows too.
    #[test]
    fn a_read_in_takes_exactly_the_room_its_rows_need() {
        crate::paths::testing::with_home("exact-room", || {
            let room = |key: &str| {
                store::with_resident(key, |chat| {
                    (chat.messages.len(), chat.messages.list.capacity(), chat.disk.starts.capacity())
                })
                .unwrap()
            };
            let (key, _) = resting_chat("exactroom", 37);
            park_now(&key);
            assert_eq!(messages(&key).capacity(), 37);
            page_of(&key, None);
            assert_eq!(room(&key), (37, 37, 37), "read back in");
            // A boot that reads in a chat with a line waiting to go out.
            let waiting = unique("exactroomwaiting");
            for i in 0..21 {
                push_user(&waiting, "user", &format!("줄 {i}"));
            }
            let last = push_user(&waiting, "user", "보낼 줄");
            set_queued(&waiting, &last.id, true);
            cancel_expect(&waiting);
            flush();
            store::forget(&waiting);
            assert_eq!(restore_agent(&waiting), Restored::Loaded);
            assert_eq!(room(&waiting), (22, 22, 22), "read in at a boot");
            drop_agent(&key);
            drop_agent(&waiting);
        });
    }

    /// Rows of every kind a save writes, for the save's golden tests: every
    /// kind `made_up_row` makes, a card with a value typed into a secret
    /// field (cleared on disk), words with a live secret (masked while it is
    /// live), words that JSON escapes, and one line longer than a read takes
    /// in at once.
    fn rows_to_save() -> Vec<ChatMessage> {
        let mut rows: Vec<ChatMessage> = (0..20).map(|pick| made_up_row(pick, pick, 5_000 + pick as u64, 10_000)).collect();
        let mut card = a_card("암호는?");
        card.state = ChoiceState::Answered;
        card.questions[0].fields.push(crate::protocol::ChoiceField {
            id: "pw".into(),
            label: "암호".into(),
            value: "hunter2".into(),
            secret: true,
            spec: Default::default(),
        });
        let mut typed = made_up_row(20, 10, 5_020, 10_000);
        typed.choice = Some(Box::new(card));
        rows.push(typed);
        let mut live = made_up_row(21, 1, 5_021, 10_000);
        live.text = format!("토큰은 {RECAP_SECRET} 이에요");
        rows.push(live);
        let mut escaped = made_up_row(22, 0, 5_022, 10_000);
        escaped.text = "따옴표 \" 역슬래시 \\ 줄\n바꿈\t탭 \u{1} 😀".into();
        rows.push(escaped);
        let mut long = made_up_row(23, 1, 5_023, 10_000);
        long.text = "긴 줄 ".repeat(LONG_LINE / 4);
        rows.push(long);
        rows.push(made_up_row(24, 0, 5_024, 10_000));
        rows
    }

    /// A whole save writes the file a line at a time, and writes the bytes
    /// it wrote when it built the file as one string: the same lines, the
    /// same places, the same end, and `masked` the same, with masking on and
    /// off, a typed secret cleared, and a live one masked. A tail save's
    /// lines are the same too.
    #[test]
    fn a_whole_save_streams_the_same_bytes() {
        crate::paths::testing::with_home("save-stream", || {
            let rows = rows_to_save();
            let path = paths::home_dir().join("golden.jsonl");
            let check = |what: &str, masking: bool, want_masked: bool| {
                let masks = if masking { crate::secrets::masks() } else { Default::default() };
                let (text, starts, masked) = before::stored_lines(&rows, 0, masking);
                assert_eq!(masked, want_masked, "{what}");
                let written = put_rows(fs::File::create(&path).unwrap(), &rows, &masks).unwrap();
                assert!(fs::read(&path).unwrap() == text.as_bytes(), "{what}: the file");
                assert_eq!(written.starts, starts, "{what}: where the lines start");
                assert_eq!(written.end, text.len() as u64, "{what}: the end");
                assert_eq!(written.masked, masked, "{what}: masked");
                let tail = stored_lines(&rows[5..], 777);
                let (tail_text, tail_starts, tail_masked) = before::stored_lines(&rows[5..], 777, crate::secrets::active());
                assert!(tail.text == tail_text, "{what}: a tail save's lines");
                assert_eq!((tail.starts, tail.masked), (tail_starts, tail_masked), "{what}: a tail save");
            };
            // The typed secret is cleared, masking on or off.
            check("no masking", false, true);
            {
                let _live = LiveSecret::new("SAVE_STREAM_OTHER", "zq-not-in-a-row-0043");
                check("masking, nothing live in the rows", true, true);
            }
            {
                let _live = LiveSecret::new("SAVE_STREAM_TEST", RECAP_SECRET);
                check("masking a live secret", true, true);
                let (text, _, _) = before::stored_lines(&rows, 0, true);
                assert!(!text.contains(RECAP_SECRET) && !text.contains("hunter2"));
            }
            // Without the typed secret, masking is all that leaves a line
            // other than its row.
            let plain: Vec<ChatMessage> = rows.iter().filter(|m| !holds_secret(m)).cloned().collect();
            let (_, _, masked) = before::stored_lines(&plain, 0, false);
            assert!(!masked);
            assert!(!put_rows(fs::File::create(&path).unwrap(), &plain, &Default::default()).unwrap().masked);

            // A chat's whole save, end to end, is those bytes.
            let key = unique("savestream");
            for m in &rows {
                push_user(&key, "user", &m.text);
            }
            cancel_expect(&key);
            flush();
            let held = messages(&key);
            set_text(&key, &held[0].id, "고친 첫 줄");
            flush();
            let held = messages(&key);
            let (text, _, _) = before::stored_lines(&held, 0, crate::secrets::active());
            assert!(fs::read(paths::transcript_path(&key)).unwrap() == text.as_bytes(), "the chat's file");
            drop_agent(&key);
        });
    }
}
