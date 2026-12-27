//! Where the chats live in memory, and the one way to reach them.
//!
//! A chat that is not in memory is read from its file before anything is
//! written to it. Making an empty chat for a key that was simply not loaded,
//! and saving it, put a one-row chat over the whole conversation. Outside this
//! module no code can make an `AgentChat` or reach the map: it asks with one
//! of the functions below.
//!
//! A chat in the map is loaded, with all its rows, or parked: its rows are on
//! disk alone, and the map keeps what the roster and the card lookups ask for
//! (`Parked`). A change to a parked chat reads it back in first, as for a chat
//! not in the map; a look at its rows reads the file and leaves it parked. A
//! parked chat whose file cannot be read stays parked, and the change is
//! dropped (`reach`): its file is the one copy of its rows.
//!
//! A chat's file is only read through `settle`, with `DISK` held: a tail save
//! the last run did not finish, kept in `<chat>.jsonl.redo`, is finished
//! first, as a load finishes it. A look reads it a line at a time once `DISK`
//! is let go, from the file `settle` opened, which no save writes in place
//! until the look is done (`Stored`).
//!
//! The order is always `DISK`, then the chats lock, then the dirty list. Only
//! a holder of `DISK` puts a slot in, takes one out or swaps it, so a slot
//! seen with `DISK` held stays as it is until `DISK` is let go. `DISK` is let
//! go before a caller's closure runs. That closure must not call back into
//! the store: neither lock is reentrant, and debug builds check it.
//!
//! The secrets' lock is not taken under the chats lock: a save of the
//! secrets holds it while it reads the Keychain, which can wait on a dialog.
//! What masks rows goes by the values to mask (`secrets::masks`), which have
//! a lock of their own, held only to copy them.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::{
    disk, flush_locked, forget_dirty, is_dirty, mark_dirty, now_ms, persist, persist_path,
    read_held, redo_path, scan, settle, stamp_of, summarize, waits_on_user_row, write_rows, Disk,
    DiskGuard, ReadIn, Rows, Scan, Scanned, Stamp, Stored, Summary,
};
use crate::protocol::{ChatMessage, Role};

/// A chat in the map.
enum Slot {
    Loaded(AgentChat),
    /// Its rows are on disk alone (`park`).
    Parked(Parked),
}

impl Slot {
    fn loaded(&mut self) -> Option<&mut AgentChat> {
        match self {
            Slot::Loaded(chat) => Some(chat),
            Slot::Parked(_) => None,
        }
    }
}

static CHATS: OnceLock<Mutex<HashMap<String, Slot>>> = OnceLock::new();

fn chats() -> MutexGuard<'static, HashMap<String, Slot>> {
    CHATS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub(super) struct AgentChat {
    pub(super) messages: Rows,
    /// What the channel list shows of this chat, for the rows as they were
    /// at `Summary::rev`.
    pub(super) summary: Option<Summary>,
    pub(super) expecting: bool,
    pub(super) pending_idx: Option<usize>,
    pub(super) last_byte: Instant,
    pub(super) last_emit: Instant,
    pub(super) dirty: bool,
    pub(super) utf8_tail: Vec<u8>,
    /// When set, idle-seal is deferred until `end_turn` (headless tool pauses).
    pub(super) hold: bool,
    /// Injected stdin expected to echo on the PTY; stripped from assistant text.
    pub(super) echo_skip: String,
    /// begin_turn generation so a cancelled turn cannot seal its successor.
    pub(super) turn_gen: u64,
    /// CLI tool-call id -> message id, so repeat events update one card.
    pub(super) tool_ids: HashMap<String, String>,
    /// The bot that asked for the turn in progress, if one did. The rows the
    /// turn adds carry it as their `peer`.
    pub(super) peer: Option<String>,
    /// Codex's earlier messages in the reply row being written, by that row's
    /// id. A row a card starts afresh does not carry them.
    pub(super) codex_said: Option<(String, String)>,
    /// Where, in the reply row being written, the text after the turn's last
    /// tool call or subagent note starts: the result, after the words said
    /// while working. 0 before any.
    pub(super) result_from: usize,
    /// The last sealed reply's result, by that row's id, while it is handed on.
    pub(super) sealed_result: Option<(String, String)>,
    /// Where each row sits in the chat's file, as the writer last left it.
    pub(super) disk: Disk,
    /// When the chat was last read in, reached for a change or a page, or
    /// its turn ended. The roster's reads do not count: they come for every
    /// chat all the time. A chat nobody has been at for a while may be parked.
    pub(super) touched: Instant,
    /// Only this module makes a chat: one made elsewhere is how a chat that
    /// was not loaded came to be saved over its file.
    _made_here: (),
}

impl AgentChat {
    fn of(messages: Rows, disk: Disk) -> Self {
        Self {
            messages,
            summary: None,
            expecting: false,
            pending_idx: None,
            last_byte: Instant::now(),
            last_emit: Instant::now(),
            dirty: false,
            utf8_tail: Vec::new(),
            hold: false,
            echo_skip: String::new(),
            turn_gen: 0,
            tool_ids: HashMap::new(),
            peer: None,
            codex_said: None,
            result_from: 0,
            sealed_result: None,
            disk,
            touched: Instant::now(),
            _made_here: (),
        }
    }
}

/// What a parked chat keeps in the map: what the roster, a card lookup and a
/// late turn thread ask of it, and what lets the next read-in take its `rev`
/// back. A few KB, against the rows' tens of MB.
#[derive(Clone)]
pub(super) struct Parked {
    /// The rows' `rev` when parked. A read-in that finds the file as the park
    /// left it takes it back, so a window that holds it is told `unchanged`.
    rev: u64,
    /// How many rows it had: a read-in that finds another count is another
    /// chat, with a new `rev`.
    rows: usize,
    /// Carried over every read-in: a turn thread that ends late compares it.
    turn_gen: u64,
    /// The channel list's view of it, in Korean and in English. A chat with a
    /// card put off is not parked, so neither goes stale with time.
    pub(super) summary: [Summary; 2],
    /// Every question card's id in it, whatever the card's state, for the
    /// lookups that go over all chats.
    card_ids: Vec<String>,
    pub(super) sealed_result: Option<(String, String)>,
    /// The file as the park left it. None when its lines are not the rows
    /// (`Disk::masked`), or once a read finished a save on it or could not
    /// read it: the next read-in takes a new `rev`.
    stamp: Option<Stamp>,
    /// When it was last touched while loaded.
    #[allow(dead_code)] // For stage 5, which parks the longest-idle first.
    touched: Instant,
}

impl Parked {
    fn of(chat: &AgentChat, stamp: Option<Stamp>) -> Self {
        let rows = &chat.messages;
        let now = now_ms();
        let summary = [false, true].map(|en| match &chat.summary {
            Some(s) if s.rev == rows.rev && s.en == en && now < s.until => s.clone(),
            _ => summarize(rows, rows.rev, en, now),
        });
        let mut card_ids: Vec<String> = rows
            .iter()
            .filter_map(|m| m.choice.as_ref().map(|c| c.id.clone()))
            .collect();
        card_ids.sort_unstable();
        card_ids.dedup();
        Self {
            rev: rows.rev,
            rows: rows.len(),
            turn_gen: chat.turn_gen,
            summary,
            card_ids,
            sealed_result: chat.sealed_result.clone(),
            stamp,
            touched: chat.touched,
        }
    }

    /// A chat a boot parks from one pass over its file, never read in
    /// (`scan`): as a load would leave it, with no turn yet and no result
    /// handed on, under a `rev` of its own.
    fn scanned(scan: Scan) -> Self {
        Self {
            rev: scan.rev,
            rows: scan.rows,
            turn_gen: 0,
            summary: scan.summary,
            card_ids: scan.card_ids,
            sealed_result: None,
            stamp: scan.stamp,
            touched: Instant::now(),
        }
    }
}

/// A chat in the map as a closure sees it: loaded, or parked.
pub(super) enum SlotRef<'a> {
    Loaded(&'a mut AgentChat),
    Parked(&'a Parked),
}

#[cfg(debug_assertions)]
thread_local! {
    static DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Held while a caller's closure runs, so a call back into the store, which
/// would wait forever on the chats lock or on `DISK`, fails loudly in debug
/// builds.
struct Inside;

impl Inside {
    fn enter() -> Self {
        #[cfg(debug_assertions)]
        DEPTH.with(|d| {
            assert_eq!(d.get(), 0, "a transcript store closure called back into the store");
            d.set(d.get() + 1);
        });
        Inside
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        #[cfg(debug_assertions)]
        DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// `key`'s chat as `read_in` read it from its file.
struct ReadBack {
    chat: AgentChat,
    /// Its file is behind it, and it is written whole once it is in
    /// (`ReadIn::unsaved`).
    unsaved: bool,
    /// A parked chat whose file is not the one the park left: it takes a
    /// new `rev`.
    anew: bool,
}

/// The chat read from `path`, with `DISK` held. A parked one comes back
/// with its turn count and last result, and with its `rev` and summary when
/// the file is the one the park left: the same stamp, the same row count,
/// and no save finished on it since.
///
/// `Err`: the file is there and could not be read. What becomes of the chat
/// is the caller's to say: one in the map is left as it is, and one that is
/// not is put in `unread`.
fn read_in(held: &DiskGuard, path: &Path, parked: Option<Parked>) -> std::io::Result<ReadBack> {
    let read = read_held(held, path, parked.as_ref().map(|parked| parked.rows))?;
    let unsaved = read.unsaved;
    let Some(parked) = parked else {
        return Ok(ReadBack::of(read));
    };
    let same = !read.recovered
        && read.stamp.is_some()
        && read.stamp == parked.stamp
        && read.rows.len() == parked.rows;
    // Said once it is in (`put_in`): a chat whose file is gone stays parked.
    let anew = !same && parked.stamp.is_some();
    let rows = if same { Rows::at(read.rows, parked.rev) } else { Rows::new(read.rows) };
    let mut chat = AgentChat::of(rows, read.disk);
    chat.turn_gen = parked.turn_gen;
    chat.sealed_result = parked.sealed_result;
    if same {
        let [ko, en] = parked.summary;
        chat.summary = Some(if crate::paths::locale() == "en" { en } else { ko });
    }
    Ok(ReadBack { chat, unsaved, anew })
}

impl ReadBack {
    /// A chat not in the map, as its file was read.
    fn of(read: ReadIn) -> Self {
        ReadBack { chat: AgentChat::of(Rows::new(read.rows), read.disk), unsaved: read.unsaved, anew: false }
    }
}

/// The chat for a file that is there and could not be read, when the map
/// holds no other copy of it: empty, and not saved while the file cannot be
/// read (`Disk::unread`). Its few rows saved over the file would lose the
/// conversation. Each save tries the file again, and once it reads, this
/// run's rows go after the file's.
fn unread(path: &Path, err: &std::io::Error) -> ReadBack {
    eprintln!("[crew] could not read {}: {err}; its chat is not saved until it reads", path.display());
    let disk = Disk { unread: true, ..Disk::default() };
    ReadBack { chat: AgentChat::of(Rows::default(), disk), unsaved: false, anew: false }
}

/// How many parked chats were read back in since the daemon started, for
/// the line the park round logs.
static RELOADS: AtomicU64 = AtomicU64::new(0);

/// `back` in the map as `key`'s chat, with `DISK` held. One whose file is
/// behind it goes on the dirty list now, and only once it is in: a chat
/// left out of the map is never on it.
fn put_in<'m>(map: &'m mut HashMap<String, Slot>, key: &str, back: ReadBack, path: &Path) -> &'m mut AgentChat {
    if back.anew {
        eprintln!("[crew] {key}: its file changed while it was parked; read anew");
    }
    if let Some(Slot::Parked(_)) = map.insert(key.to_string(), Slot::Loaded(back.chat)) {
        RELOADS.fetch_add(1, Ordering::Relaxed);
        #[cfg(test)]
        {
            *reloads_by_key().lock().unwrap().entry(key.to_string()).or_default() += 1;
        }
    }
    if back.unsaved {
        mark_dirty(key, path);
    }
    map.get_mut(key).and_then(Slot::loaded).expect("just put in")
}

/// `key`'s chat, if parked, takes a new `rev` when it is next read in: its
/// file may not be the one the park left. Whether it had a stamp to forget.
fn forget_stamp(map: &mut HashMap<String, Slot>, key: &str) -> bool {
    match map.get_mut(key) {
        Some(Slot::Parked(parked)) => parked.stamp.take().is_some(),
        _ => false,
    }
}

/// What a use of a chat asks `reach` for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Need {
    /// To change it, and to start it: an empty chat is put in when there is
    /// no file.
    Make,
    /// To change the rows it has: nothing is put in when it has none.
    Rows,
    /// Only that a chat with a file is in the map. One there is left as it
    /// is, a parked one too, and not counted as touched.
    Present,
}

/// What `reach` came to.
enum Reach<R, F> {
    /// The closure ran on the chat.
    Done(R),
    /// No chat to give: no file and none to make, or a parked one left as
    /// it is (`Need::Present`).
    Nothing,
    /// A parked chat whose file could not be read. It stays parked, the
    /// closure did not run, and here it is back.
    Unreadable(F),
}

/// `f` on a chat that `reach` found loaded.
fn reached<R>(chat: &mut AgentChat, need: Need, f: impl FnOnce(&mut AgentChat) -> R) -> R {
    if need != Need::Present {
        chat.touched = Instant::now();
    }
    f(chat)
}

/// `key`'s chat, read from its file first when it is not in memory, or
/// empty when there is no file and `need` is `Make`.
///
/// A parked chat whose file cannot be read stays parked: putting the empty
/// chat of a file not read over it would leave its rows nowhere but in the
/// file, and none of this run's saved after them. A chat not in the map
/// whose file cannot be read is put in empty and never saved (`unread`).
fn reach<R, F: FnOnce(&mut AgentChat) -> R>(key: &str, need: Need, f: F) -> Reach<R, F> {
    let _inside = Inside::enter();
    {
        let mut map = chats();
        match map.get_mut(key) {
            Some(Slot::Loaded(chat)) => return Reach::Done(reached(chat, need, f)),
            Some(Slot::Parked(_)) if need == Need::Present => return Reach::Nothing,
            _ => {}
        }
    }
    let held = disk();
    let parked = {
        let mut map = chats();
        match map.get_mut(key) {
            // Loaded meanwhile: that one.
            Some(Slot::Loaded(chat)) => {
                drop(held);
                return Reach::Done(reached(chat, need, f));
            }
            Some(Slot::Parked(_)) if need == Need::Present => return Reach::Nothing,
            Some(Slot::Parked(parked)) => Some(parked.clone()),
            None => None,
        }
    };
    let was_parked = parked.is_some();
    let path = persist_path(key);
    // Read and parsed with only DISK held: the roster and every other chat
    // go on. Held until the chat is in, so nobody reads it in twice, and a
    // parked one stays as it was meanwhile.
    let back = match read_in(&held, &path, parked) {
        Ok(back) => back,
        Err(err) if was_parked => {
            eprintln!("[crew] could not read {}: {err}; its chat stays parked", path.display());
            forget_stamp(&mut chats(), key);
            return Reach::Unreadable(f);
        }
        Err(err) => unread(&path, &err),
    };
    // No file, or one that could not be read. A save that could not be
    // finished has rows and no layout: it is a chat.
    if !back.chat.disk.known && back.chat.messages.is_empty() && need != Need::Make {
        // A parked one stays parked, its file gone or not as the park left it.
        forget_stamp(&mut chats(), key);
        return Reach::Nothing;
    }
    let mut map = chats();
    let chat = put_in(&mut map, key, back, &path);
    drop(held);
    Reach::Done(f(chat))
}

/// How many times a change reads a parked chat's file before it gives up,
/// and how long it waits after the first try, longer after each: a file
/// that could not be opened (too many files open) often can be a moment on.
const READ_TRIES: u32 = 3;
const READ_WAIT: Duration = Duration::from_millis(50);

/// For a change that may start the chat: a new row, a turn, a card.
///
/// None when the chat is parked and its file cannot be read, a few tries
/// on: the change is dropped, and said loudly. It stays parked, and its
/// file keeps the rows it had, where an empty chat put in its place would
/// have saved none of this run's.
pub(super) fn with_loaded<R>(key: &str, f: impl FnOnce(&mut AgentChat) -> R) -> Option<R> {
    let mut f = f;
    for tried in 1..=READ_TRIES {
        match reach(key, Need::Make, f) {
            Reach::Done(out) => return Some(out),
            Reach::Nothing => unreachable!("an empty chat is made when there is none"),
            Reach::Unreadable(back) => f = back,
        }
        if tried < READ_TRIES {
            std::thread::sleep(READ_WAIT * tried);
        }
    }
    eprintln!("[crew] {key}: its file could not be read {READ_TRIES} times; a change to its chat was dropped");
    None
}

/// A parked chat whose file could not be read (`try_existing`). It stays
/// parked, and what was asked of it was not done.
pub(super) struct Unreadable;

/// For a change to rows already there, or a page of them: `Ok(None)` when
/// the chat has no rows, neither in memory nor on disk, and then nothing is
/// put in. `Unreadable` for a parked chat whose file could not be read.
pub(super) fn try_existing<R>(key: &str, f: impl FnOnce(&mut AgentChat) -> R) -> Result<Option<R>, Unreadable> {
    match reach(key, Need::Rows, f) {
        Reach::Done(out) => Ok(Some(out)),
        Reach::Nothing => Ok(None),
        Reach::Unreadable(_) => Err(Unreadable),
    }
}

/// `try_existing`, with a parked chat whose file could not be read taken as
/// one with no rows: the change is not made, and it stays parked.
pub(super) fn with_existing<R>(key: &str, f: impl FnOnce(&mut AgentChat) -> R) -> Option<R> {
    try_existing(key, f).ok().flatten()
}

/// Put `key`'s chat in the map if it is not there and has a file, as a boot
/// does (`restore`): parked from one pass over the file when nothing in it
/// waits, else read in. One already there is kept as it is, a parked one
/// too, and is not counted as touched: a remote's chat is asked for on every
/// frame it sends, and would never park.
///
/// Locks: `DISK`, then chats, as `reach`.
pub(super) fn ensure_loaded(key: &str) {
    let _inside = Inside::enter();
    if chats().contains_key(key) {
        return;
    }
    let held = disk();
    // Put in meanwhile: that one.
    if !chats().contains_key(key) {
        bring_in(&held, key, &persist_path(key), Need::Present);
    }
}

/// The keys of every chat in the map, loaded or parked.
pub(super) fn keys() -> Vec<String> {
    let _inside = Inside::enter();
    chats().keys().cloned().collect()
}

/// `key`'s rows for a look: `mem` over the chat in memory, under the lock,
/// or else its file, opened with `DISK` held and read a line at a time once
/// it is let go (`Stored`). A parked chat stays parked. `Err(None)`: no
/// file, or (`absent` false) the key is no longer in the map.
fn look<R>(key: &str, absent: bool, mem: impl FnOnce(&[ChatMessage]) -> R) -> Result<R, Option<Stored>> {
    {
        let map = chats();
        if let Some(Slot::Loaded(chat)) = map.get(key) {
            return Ok(mem(&chat.messages));
        }
    }
    let held = disk();
    let hint = {
        let map = chats();
        match map.get(key) {
            Some(Slot::Loaded(chat)) => {
                drop(held);
                return Ok(mem(&chat.messages));
            }
            Some(Slot::Parked(parked)) => Some(parked.rows),
            None if !absent => return Err(None),
            None => None,
        }
    };
    // Opened with the writer held off, so a tail being written in place is
    // never read half done, and one cut short is finished first.
    let path = persist_path(key);
    let settled = settle(&held, &path);
    let recovered = settled.as_ref().is_ok_and(|s| s.recovered);
    // Not the file the park left, or maybe not: the next read-in takes a new rev.
    if (recovered || settled.is_err()) && forget_stamp(&mut chats(), key) && recovered {
        eprintln!("[crew] {key}: a save cut short was finished on its file while it was parked");
    }
    Err(settled.ok().map(|settled| Stored::of(settled, held, &path, hint)))
}

/// A look at `key`'s file stopped short: the rest could not be read. Like a
/// file that could not be opened, the next read-in takes a new `rev`.
fn read_failed(key: &str, err: &std::io::Error) {
    eprintln!("[crew] {key}: its file could not be read to its end: {err}");
    forget_stamp(&mut chats(), key);
}

/// For a read of the rows: in memory under the lock, else from the file,
/// read a line at a time and not kept, and a parked chat stays parked.
/// Empty when there is neither, or the file could not be read to its end.
pub(super) fn with_rows<R>(key: &str, f: impl FnOnce(&[ChatMessage]) -> R) -> R {
    let _inside = Inside::enter();
    let mut f = Some(f);
    match look(key, true, |rows| (f.take().expect("called once"))(rows)) {
        Ok(out) => out,
        Err(stored) => {
            let rows = match stored.map(Stored::rows) {
                Some(Ok(rows)) => rows,
                Some(Err(err)) => {
                    read_failed(key, &err);
                    Vec::new()
                }
                None => Vec::new(),
            };
            (f.take().expect("called once"))(&rows)
        }
    }
}

/// A chat's rows as a read finds them (`with_rows_at`).
pub(super) enum RowsAt<'a> {
    /// In memory, under the chats lock.
    Mem(&'a [ChatMessage]),
    /// Its file's, read a row at a time, each one the read's own.
    File(&'a mut Stored),
}

/// For a read that keeps little of the rows: `f` over the chat in memory,
/// under the lock, or over its file's rows one at a time, none of them kept,
/// and a parked chat stays parked. When there are neither, or the file could
/// not be read to its end, `f` over no rows: what `with_rows` gives. So `f`
/// may run a second time, and what it gave the first time is dropped: it
/// keeps what it finds in what it returns.
///
/// `f` may stop reading the file early: the rest is read, a line at a time
/// and not parsed, so a read that fails past that point still gives no rows.
/// It may run with `DISK` held (`Stored`), and must not reach the store.
pub(super) fn with_rows_at<R>(key: &str, mut f: impl FnMut(RowsAt<'_>) -> R) -> R {
    let _inside = Inside::enter();
    match look(key, true, |rows| f(RowsAt::Mem(rows))) {
        Ok(out) => out,
        Err(None) => f(RowsAt::Mem(&[])),
        Err(Some(mut stored)) => {
            let out = f(RowsAt::File(&mut stored));
            while stored.next_line().is_some() {}
            match stored.finish() {
                Ok(()) => out,
                Err(err) => {
                    drop(out);
                    drop(stored);
                    read_failed(key, &err);
                    f(RowsAt::Mem(&[]))
                }
            }
        }
    }
}

/// `f` over every row of every chat in the map, one chat at a time: a
/// loaded one's under the lock, which is let go between chats, a parked
/// one's read from its file a row at a time, with no lock held (`DISK`
/// only while a `.redo` stays beside it, `Stored`), and left parked. A key
/// not in the map (a bot put away with its group) is not gone over.
///
/// Since `f` may run under either lock, it must not call `flush` or
/// `for_each_stored_line`, or reach the store: neither is reentrant.
pub(super) fn for_each_message(mut f: impl FnMut(&str, &ChatMessage)) {
    let _inside = Inside::enter();
    let keys: Vec<String> = chats().keys().cloned().collect();
    for key in keys {
        let seen = look(&key, false, |rows| rows.iter().for_each(|m| f(&key, m)));
        if let Err(Some(mut stored)) = seen {
            for m in stored.by_ref() {
                f(&key, &m);
            }
            if let Err(err) = stored.finish() {
                drop(stored);
                read_failed(&key, &err);
            }
        }
    }
}

/// The keys of the chats that hold a question card with this id: loaded
/// ones by their rows, parked ones by the ids they kept.
pub(super) fn keys_with_card(card_id: &str) -> Vec<String> {
    let _inside = Inside::enter();
    chats()
        .iter()
        .filter(|(_, slot)| match slot {
            Slot::Loaded(chat) => chat
                .messages
                .iter()
                .any(|m| m.choice.as_ref().is_some_and(|c| c.id == card_id)),
            Slot::Parked(parked) => parked.card_ids.iter().any(|id| id == card_id),
        })
        .map(|(key, _)| key.clone())
        .collect()
}

/// For what only a chat in memory has, or may answer with a default: a
/// turn's state. Nothing is read from disk, and a parked chat is not there.
pub(super) fn with_resident<R>(key: &str, f: impl FnOnce(&mut AgentChat) -> R) -> Option<R> {
    let _inside = Inside::enter();
    let mut map = chats();
    map.get_mut(key).and_then(Slot::loaded).map(f)
}

/// For what a parked chat can answer too, from what it kept: the summary,
/// the last result. Nothing is read from disk.
pub(super) fn with_slot<R>(key: &str, f: impl FnOnce(SlotRef<'_>) -> R) -> Option<R> {
    let _inside = Inside::enter();
    let mut map = chats();
    map.get_mut(key).map(|slot| {
        f(match slot {
            Slot::Loaded(chat) => SlotRef::Loaded(chat),
            Slot::Parked(parked) => SlotRef::Parked(parked),
        })
    })
}

/// `key`'s chat is parked.
pub(super) fn is_parked(key: &str) -> bool {
    with_slot(key, |slot| matches!(slot, SlotRef::Parked(_))).unwrap_or(false)
}

/// The first answer `f` gives, over the chats in memory.
pub(super) fn find_loaded<R>(mut f: impl FnMut(&str, &mut AgentChat) -> Option<R>) -> Option<R> {
    let _inside = Inside::enter();
    let mut map = chats();
    map.iter_mut().find_map(|(key, slot)| f(key, slot.loaded()?))
}

/// `f` over every chat in memory, under one lock.
pub(super) fn for_each_loaded(mut f: impl FnMut(&str, &mut AgentChat)) {
    find_loaded(|key, chat| {
        f(key, chat);
        None::<()>
    });
}

/// What a parked chat keeps of its rows loses the values of `gone`.
/// How many places that rewrote.
pub(super) fn mask_parked(gone: &crate::secrets::Masks) -> u64 {
    let _inside = Inside::enter();
    let mut n = 0u64;
    for slot in chats().values_mut() {
        let Slot::Parked(parked) = slot else { continue };
        let said = parked.summary.iter_mut().flat_map(|s| s.preview.iter_mut().chain(&mut s.ask_title));
        for text in said.chain(parked.sealed_result.iter_mut().map(|(_, result)| result)) {
            n += gone.mask_counted(text);
        }
    }
    n
}

/// Where a chat sits. A sweep masks a loaded one and a parked one differently,
/// and a key that left the map meanwhile is neither.
pub(super) enum Residence {
    Loaded,
    Parked,
    Absent,
}

pub(super) fn residence(key: &str) -> Residence {
    let _inside = Inside::enter();
    match chats().get(key) {
        Some(Slot::Loaded(_)) => Residence::Loaded,
        Some(Slot::Parked(_)) => Residence::Parked,
        None => Residence::Absent,
    }
}

/// One loaded chat as a mask is about to write it. The rows are already
/// masked except the reply still being written. Nothing here is saved, and
/// the chat in the map is not changed yet: the file is written first.
pub(super) struct RowPlan {
    pub rows: Vec<ChatMessage>,
    /// Rows whose text was masked. The reply still being written is never one.
    pub changed: Vec<usize>,
    pub pending: Option<usize>,
    pub known: bool,
    pub end: u64,
    pub starts: Vec<u64>,
    pub unread: bool,
    pub places: u64,
    /// The reply still being written holds a value. It is left in the rows.
    pub held: bool,
    /// The last sealed reply, once a value in it was masked.
    pub sealed: Option<String>,
}

/// `key`'s loaded rows, masked into a plan. None when it is not loaded.
/// The map is not changed.
pub(super) fn plan_mask(key: &str, masks: &crate::secrets::Masks) -> Option<RowPlan> {
    let _inside = Inside::enter();
    let mut map = chats();
    let chat = map.get_mut(key)?.loaded()?;
    let mut finder = masks.finder();
    let pending = chat.pending_idx;
    let mut rows = Vec::with_capacity(chat.messages.len());
    let mut changed = Vec::new();
    let mut places = 0u64;
    let mut held = false;
    for (at, row) in chat.messages.iter().enumerate() {
        if Some(at) == pending {
            if finder.masked_counted(row).is_some() {
                held = true;
            }
            rows.push(row.clone());
            continue;
        }
        match finder.masked_counted(row) {
            Some((masked, n)) => {
                places += n;
                changed.push(at);
                rows.push(masked);
            }
            None => rows.push(row.clone()),
        }
    }
    let mut sealed = None;
    if let Some((_, result)) = chat.sealed_result.as_ref() {
        let mut text = result.clone();
        let n = masks.mask_counted(&mut text);
        if n > 0 {
            places += n;
            sealed = Some(text);
        }
    }
    let disk = &chat.disk;
    Some(RowPlan {
        rows,
        changed,
        pending,
        known: disk.known,
        end: disk.end,
        starts: disk.starts.clone(),
        unread: disk.unread,
        places,
        held,
        sealed,
    })
}

/// The plan is in the chat, and `disk` is where the file now is. A reply
/// still being written stays dirty from that row, so the next save continues
/// it at the new offset. Any other chat is clean: the file is its rows.
pub(super) fn commit_mask(key: &str, plan: &RowPlan, disk: Disk) {
    let _inside = Inside::enter();
    let dirty = {
        let mut map = chats();
        let Some(chat) = map.get_mut(key).and_then(Slot::loaded) else { return };
        for at in &plan.changed {
            if *at < chat.messages.len() {
                chat.messages[*at] = plan.rows[*at].clone();
            }
        }
        if let Some(text) = &plan.sealed {
            if let Some((_, result)) = chat.sealed_result.as_mut() {
                *result = text.clone();
            }
        }
        chat.disk = disk;
        let extra = chat.messages.len() > plan.rows.len();
        if plan.held {
            chat.messages.low = plan.pending.unwrap_or(0);
            true
        } else if extra {
            chat.messages.low = plan.rows.len();
            true
        } else {
            chat.messages.low = usize::MAX;
            false
        }
    };
    if dirty {
        mark_dirty(key, &persist_path(key));
    } else {
        forget_dirty(key);
    }
}

/// A parked chat's file is no longer the rows the park stored. The next
/// read takes a new rev.
pub(super) fn forget_parked_stamp(key: &str) {
    let _inside = Inside::enter();
    if let Some(Slot::Parked(parked)) = chats().get_mut(key) {
        parked.stamp = None;
    }
}

/// A loaded chat with a settled row and a reply still being written.
/// Tests only: nothing else may put a chat in the map.
#[cfg(test)]
pub(super) fn plant_writing(key: &str, settled: &str, pending: &str) {
    let _inside = Inside::enter();
    let row = |id: &str, text: &str| ChatMessage {
        id: id.into(),
        role: Role::Assistant,
        from: "bot".into(),
        text: text.into(),
        ts: 1,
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
    };
    let mut chat = AgentChat::of(
        Rows::new(vec![row("settled", settled), row("pending", pending)]),
        Disk::of(Vec::new(), 0, true),
    );
    chat.pending_idx = Some(1);
    chats().insert(key.to_string(), Slot::Loaded(chat));
}

#[cfg(test)]
pub(super) fn finish_writing(key: &str) {
    let _inside = Inside::enter();
    if let Some(Slot::Loaded(chat)) = chats().get_mut(key) {
        chat.pending_idx = None;
    }
}

#[cfg(test)]
pub(super) fn drop_planted(key: &str) {
    let _inside = Inside::enter();
    chats().remove(key);
}

#[cfg(test)]
pub(super) fn planted_text(key: &str, idx: usize) -> Option<String> {
    let _inside = Inside::enter();
    let map = chats();
    let Slot::Loaded(chat) = map.get(key)? else { return None };
    chat.messages.iter().nth(idx).map(|m| m.text.clone())
}

/// The keys of the chats in memory, for work done one chat at a time.
pub(super) fn loaded_keys() -> Vec<String> {
    let _inside = Inside::enter();
    chats()
        .iter()
        .filter(|(_, slot)| matches!(slot, Slot::Loaded(_)))
        .map(|(key, _)| key.clone())
        .collect()
}

/// `key`'s chat read again from `path`, after what memory has not saved yet
/// is written. A parked chat is read in as a change reads it in, and keeps
/// its turn count. When the file cannot be read, a chat in the map is left
/// as it is, loaded or parked (`reach`).
///
/// For tests only: a change that lands between the save and the read is
/// lost when the read is put in, and a loaded chat's turn starts over. The
/// daemon brings a chat in with `restore` or `ensure_loaded`, which leave
/// one in the map as it is.
#[cfg(test)]
pub(super) fn load(key: &str, path: &Path) {
    // Not from a closure: `flush_locked` below reaches the store itself.
    drop(Inside::enter());
    let held = disk();
    flush_locked(&held, key);
    let _inside = Inside::enter();
    let (there, parked) = match chats().get(key) {
        Some(Slot::Parked(parked)) => (true, Some(parked.clone())),
        Some(Slot::Loaded(_)) => (true, None),
        None => (false, None),
    };
    let back = match read_in(&held, path, parked) {
        Ok(back) => back,
        Err(err) if there => {
            eprintln!("[crew] could not read {}: {err}; its chat is left as it was", path.display());
            forget_stamp(&mut chats(), key);
            return;
        }
        Err(err) => unread(path, &err),
    };
    put_in(&mut chats(), key, back, path);
}

/// What `restore` made of a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restored {
    /// Nothing in it waits: it stays on disk (`Parked`), never read in.
    Parked,
    /// Read in: a row in it waits on the user or the bot. Or it was in
    /// memory already, and is left as it was.
    Loaded,
    /// Read in because a save cut short is not done with: a `.redo` still
    /// beside the file, or a save that could not be finished. Whatever waits
    /// in it.
    Unsettled,
    /// No file, or no rows in it: an empty chat, written whole by its first
    /// save.
    Empty,
    /// A file that could not be read: an empty chat that is not saved until
    /// the file reads (`unread`).
    Unread,
}

/// `key`'s chat as a daemon that starts finds it in `path`. When the map has
/// none, nothing is written first, and the file is looked over once, a line
/// at a time (`scan`): a chat with nothing waiting in it is parked, its rows
/// never in memory; one with a row that waits on the user is read in, since
/// the lookups that find those rows go over chats in memory (a parked chat
/// never has one). One in the map already is left as it is, loaded or
/// parked, and said to be that: memory is never older than its file, and a
/// read put over it would lose a change that landed meanwhile, and start a
/// loaded chat's turn over.
///
/// Locks: `DISK`, then chats, then the dirty list. No daemon lock.
pub(super) fn restore(key: &str, path: &Path) -> Restored {
    let _inside = Inside::enter();
    let held = disk();
    let there = match chats().get(key) {
        Some(Slot::Loaded(_)) => Some(Restored::Loaded),
        Some(Slot::Parked(_)) => Some(Restored::Parked),
        None => None,
    };
    there.unwrap_or_else(|| bring_in(&held, key, path, Need::Make))
}

/// `key`'s chat, not in the map, from its file, with `DISK` held: parked
/// when nothing in it waits, else read in (`restore`). With `need` other than
/// `Make`, a key with no file, or one whose file could not be read, is left
/// out of the map, as `reach` leaves it.
fn bring_in(held: &DiskGuard, key: &str, path: &Path, need: Need) -> Restored {
    let (back, unsettled) = match scan(held, path) {
        Ok(Scanned::Resting(scan)) => {
            chats().insert(key.to_string(), Slot::Parked(Parked::scanned(scan)));
            return Restored::Parked;
        }
        Ok(Scanned::Read(read)) => (ReadBack::of(read), false),
        Ok(Scanned::Unsettled(read)) => (ReadBack::of(read), true),
        Err(err) => (unread(path, &err), false),
    };
    let made = if back.chat.disk.unread {
        Restored::Unread
    } else if unsettled {
        Restored::Unsettled
    } else if back.chat.disk.known || !back.chat.messages.is_empty() {
        Restored::Loaded
    } else {
        Restored::Empty
    };
    if need == Need::Make || matches!(made, Restored::Loaded | Restored::Unsettled) {
        put_in(&mut chats(), key, back, path);
    }
    made
}

/// The chat leaves the map and stays on disk. One not in memory is left as
/// it is: its file is the chat, and nothing is written over it. A parked
/// one is the same: its file is the chat as it left memory.
pub(super) fn unload(key: &str) {
    let _inside = Inside::enter();
    let _disk = disk();
    let removed = chats().remove(key);
    forget_dirty(key);
    let Some(Slot::Loaded(chat)) = removed else {
        return;
    };
    // A chat whose file could not be read is not the conversation.
    if !chat.disk.unread {
        let _ = write_rows(&persist_path(key), &chat.messages);
    }
}

/// The chat and its file are gone. `DISK` is held across the unlink, so a
/// concurrent push cannot write a file that this then deletes.
pub(super) fn drop_key(key: &str, path: &Path) {
    let _inside = Inside::enter();
    let _disk = disk();
    chats().remove(key);
    forget_dirty(key);
    let _ = std::fs::remove_file(redo_path(path));
    if let Err(err) = std::fs::remove_file(path) {
        if err.kind() != std::io::ErrorKind::NotFound {
            // Swallowing this would show an empty chat now and replay the
            // dead conversation on the next daemon start.
            eprintln!("[crew] could not remove {}: {err}", path.display());
        }
    }
}

/// The chat starts over, empty, with `DISK` held by the caller, who empties
/// its file in the same stretch. A parked one too: its file is current.
pub(super) fn clear_held(_held: &DiskGuard, key: &str) {
    let _inside = Inside::enter();
    chats().insert(
        key.to_string(),
        Slot::Loaded(AgentChat::of(Rows::new(Vec::new()), Disk::of(Vec::new(), 0, true))),
    );
}

/// Why a chat was not parked. Nothing was touched: not the chat, not its
/// file, not a `.redo` beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    /// Not in the map.
    Absent,
    /// A turn is on or about to start: a reply being written, a turn held
    /// open, one expected, a bot that asked for it, an echo armed.
    Turn,
    /// Something waits on the user (`waits_on_user_row`).
    Waiting,
    /// Read in, reached for or changed within the idle time asked for.
    Recent,
    /// A change the file does not have: one made since the save, or a save
    /// that failed. The writer's next save, a whole one, catches up.
    Unsaved,
    /// The file is not as the chat's layout says: a row that did not go into
    /// it, a change from outside, or a `.redo` beside it. Parking would
    /// leave the conversation to a file that may not hold it.
    Unsettled,
}

/// Whether `chat` may be parked as far as it alone can tell: no turn,
/// nothing waiting on the user, nobody at it for `idle`.
fn at_rest(chat: &AgentChat, idle: Duration) -> Result<(), Busy> {
    if chat.pending_idx.is_some()
        || chat.hold
        || chat.expecting
        || chat.peer.is_some()
        || !chat.echo_skip.is_empty()
    {
        return Err(Busy::Turn);
    }
    if chat.touched.elapsed() < idle {
        return Err(Busy::Recent);
    }
    if chat.messages.iter().any(waits_on_user_row) {
        return Err(Busy::Waiting);
    }
    Ok(())
}

/// Park `key`'s chat (`Parked`): its rows leave memory, and the next use
/// that needs them reads them back in. `Ok(true)` when this call parked it,
/// `Ok(false)` when it was parked already.
///
/// With `DISK` held throughout, so no save, read-in or removal comes between:
/// the chat is looked at, saved (`flush_locked`), its file measured, and the
/// chat looked at again under the chats lock before the swap, since a row or
/// a turn may have come meanwhile. The file must be exactly what the layout
/// says, with no `.redo` beside it. The rows are let go of after both locks.
pub(super) fn park(key: &str, idle: Duration) -> Result<bool, Busy> {
    // Not from a closure: `flush_locked` below reaches the store itself.
    drop(Inside::enter());
    let held = disk();
    let path = persist_path(key);
    {
        let _inside = Inside::enter();
        let mut map = chats();
        let chat = match map.get_mut(key) {
            None => return Err(Busy::Absent),
            Some(Slot::Parked(_)) => return Ok(false),
            Some(Slot::Loaded(chat)) => chat,
        };
        at_rest(chat, idle)?;
        // Changed with no save asked for (`scrub`): asked for now.
        if chat.messages.low != usize::MAX && !is_dirty(key) {
            persist(key, chat);
        }
    }
    flush_locked(&held, key);
    // Measured with DISK still held: nothing writes the file until the swap.
    let stamp = stamp_of(&path);
    let redo = redo_path(&path).exists();
    let _inside = Inside::enter();
    let rows = {
        let mut map = chats();
        let Some(slot) = map.get_mut(key) else {
            return Err(Busy::Absent);
        };
        let Slot::Loaded(chat) = slot else {
            return Ok(false);
        };
        at_rest(chat, idle)?;
        // A change since the save is in the dirty list (lock order: chats,
        // then dirty, as `persist`), and a save that failed left `low` at 0.
        if is_dirty(key) || chat.messages.low != usize::MAX {
            return Err(Busy::Unsaved);
        }
        let layout = &chat.disk;
        let fits = layout.known
            && !layout.unread
            && layout.starts.len() == chat.messages.len()
            && stamp.is_some_and(|s| s.len == layout.end)
            && !redo;
        if !fits {
            return Err(Busy::Unsettled);
        }
        // A save hid a secret in it: the file is not these rows, and the
        // read-in that finds it takes a new rev, so a window that holds the
        // value is sent the rows again.
        let stamp = if layout.masked { None } else { stamp };
        let parked = Parked::of(chat, stamp);
        std::mem::replace(slot, Slot::Parked(parked))
    };
    drop(held);
    // A big chat's rows take a moment to free: with no lock held.
    drop(rows);
    Ok(true)
}

/// The loaded chats nobody has been at for `idle` and with no turn on: the
/// ones worth trying to park.
fn idle_keys(idle: Duration) -> Vec<String> {
    let _inside = Inside::enter();
    chats()
        .iter()
        .filter(|(_, slot)| match slot {
            Slot::Loaded(chat) => {
                chat.touched.elapsed() >= idle
                    && chat.pending_idx.is_none()
                    && !chat.hold
                    && !chat.expecting
            }
            Slot::Parked(_) => false,
        })
        .map(|(key, _)| key.clone())
        .collect()
}

/// Park every chat nobody has been at for `idle` that `may_park` lets go:
/// how many this call parked, not counting one that something else parked
/// meanwhile. `may_park` is the daemon's own say (the bot is not working,
/// nothing waits in its inbox), asked with no store lock held and before
/// `DISK`, since the daemon's locks are taken while it calls in here.
pub(super) fn park_idle(idle: Duration, may_park: impl Fn(&str) -> bool) -> usize {
    idle_keys(idle)
        .into_iter()
        .filter(|key| may_park(key) && park(key, idle) == Ok(true))
        .count()
}

/// How many chats are in memory and how many are parked.
pub(super) fn counts() -> (usize, usize) {
    let _inside = Inside::enter();
    let map = chats();
    let parked = map.values().filter(|slot| matches!(slot, Slot::Parked(_))).count();
    (map.len() - parked, parked)
}

/// How many parked chats were read back in since the daemon started.
pub(super) fn reloads() -> u64 {
    RELOADS.load(Ordering::Relaxed)
}

#[cfg(test)]
fn reloads_by_key() -> &'static Mutex<HashMap<String, usize>> {
    static BY_KEY: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    BY_KEY.get_or_init(|| Mutex::new(HashMap::new()))
}

/// How many times `key`'s chat was read back in after a park.
#[cfg(test)]
pub(super) fn reloads_of(key: &str) -> usize {
    reloads_by_key().lock().unwrap().get(key).copied().unwrap_or(0)
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SlotKind {
    Loaded,
    Parked,
}

/// How `key` is in the map, if it is.
#[cfg(test)]
pub(super) fn slot_of(key: &str) -> Option<SlotKind> {
    with_slot(key, |slot| match slot {
        SlotRef::Loaded(_) => SlotKind::Loaded,
        SlotRef::Parked(_) => SlotKind::Parked,
    })
}

/// The chat leaves the map with nothing written, as a crash leaves it.
#[cfg(test)]
pub(super) fn forget(key: &str) {
    let _inside = Inside::enter();
    let _disk = disk();
    chats().remove(key);
    forget_dirty(key);
}
