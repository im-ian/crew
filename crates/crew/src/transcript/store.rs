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
//! not in the map; a look at its rows reads the file and leaves it parked.
//!
//! A chat's file is only read through `settle`, with `DISK` held: a tail save
//! the last run did not finish, kept in `<chat>.jsonl.redo`, is finished
//! first, as a load finishes it.
//!
//! The order is always `DISK`, then the chats lock, then the dirty list. Only
//! a holder of `DISK` puts a slot in, takes one out or swaps it, so a slot
//! seen with `DISK` held stays as it is until `DISK` is let go. `DISK` is let
//! go before a caller's closure runs. That closure must not call back into
//! the store: neither lock is reentrant, and debug builds check it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::{
    disk, flush_locked, forget_dirty, is_dirty, now_ms, parse_rows, persist, persist_path,
    read_held, redo_path, rows_in, settle, stamp_of, summarize, waits_on_user_row, write_rows,
    Disk, DiskGuard, Rows, Stamp, Summary,
};
use crate::protocol::ChatMessage;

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
    /// The file as the park left it. None once a read finished a save on it
    /// or could not read it: the next read-in takes a new `rev`.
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

/// `key`'s chat read from `path`, with `DISK` held. A parked one comes back
/// with its turn count and last result, and with its `rev` and summary when
/// the file is the one the park left: the same stamp, the same row count,
/// and no save finished on it since.
fn read_in(held: &DiskGuard, key: &str, path: &Path, parked: Option<Parked>) -> AgentChat {
    let read = read_held(held, key, path);
    let Some(parked) = parked else {
        return AgentChat::of(Rows::new(read.rows), read.disk);
    };
    #[cfg(test)]
    {
        *reloads().lock().unwrap().entry(key.to_string()).or_default() += 1;
    }
    let same = !read.recovered
        && read.stamp.is_some()
        && read.stamp == parked.stamp
        && read.rows.len() == parked.rows;
    if !same && parked.stamp.is_some() {
        eprintln!("[crew] {key}: its file changed while it was parked; read anew");
    }
    let rows = if same { Rows::at(read.rows, parked.rev) } else { Rows::new(read.rows) };
    let mut chat = AgentChat::of(rows, read.disk);
    chat.turn_gen = parked.turn_gen;
    chat.sealed_result = parked.sealed_result;
    if same {
        let [ko, en] = parked.summary;
        chat.summary = Some(if crate::paths::locale() == "en" { en } else { ko });
    }
    chat
}

/// `key`'s chat, read from its file first when it is not in memory, or empty
/// when there is no file. `make`: put an empty chat in when there is no
/// file; without it there is nothing to give. `wake`: read a parked chat back
/// in; without it a parked chat is left as it is, and there is nothing to give.
fn reach<R>(key: &str, make: bool, wake: bool, f: impl FnOnce(&mut AgentChat) -> R) -> Option<R> {
    let _inside = Inside::enter();
    {
        let mut map = chats();
        match map.get_mut(key) {
            Some(Slot::Loaded(chat)) => {
                chat.touched = Instant::now();
                return Some(f(chat));
            }
            Some(Slot::Parked(_)) if !wake => return None,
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
                chat.touched = Instant::now();
                return Some(f(chat));
            }
            Some(Slot::Parked(_)) if !wake => return None,
            Some(Slot::Parked(parked)) => Some(parked.clone()),
            None => None,
        }
    };
    // Read and parsed with only DISK held: the roster and every other chat
    // go on. Held until the chat is in, so nobody reads it in twice, and a
    // parked one stays as it was meanwhile.
    let chat = read_in(&held, key, &persist_path(key), parked);
    // A save that could not be finished has rows and no layout: it is a chat.
    if !chat.disk.known && chat.messages.is_empty() && !make {
        return None;
    }
    let mut map = chats();
    map.insert(key.to_string(), Slot::Loaded(chat));
    drop(held);
    let chat = map.get_mut(key).and_then(Slot::loaded).expect("just put in");
    Some(f(chat))
}

/// For a change that may start the chat: a new row, a turn, a card.
pub(super) fn with_loaded<R>(key: &str, f: impl FnOnce(&mut AgentChat) -> R) -> R {
    reach(key, true, true, f).expect("made when missing")
}

/// For a change to rows already there: None when the chat has no rows,
/// neither in memory nor on disk, and then nothing is put in.
pub(super) fn with_existing<R>(key: &str, f: impl FnOnce(&mut AgentChat) -> R) -> Option<R> {
    reach(key, false, true, f)
}

/// Load `key`'s chat if it is not in the map and has a file. One already
/// there, parked too, is kept as it is.
pub(super) fn ensure_loaded(key: &str) {
    reach(key, false, false, |_| ());
}

/// `key`'s rows for a look: `mem` over the chat in memory, under the lock,
/// or else the file's bytes, taken with `DISK` held and let go of before
/// they are parsed. A parked chat stays parked. `Err(None)`: no file, or
/// (`absent` false) the key is no longer in the map.
fn look<R>(key: &str, absent: bool, mem: impl FnOnce(&[ChatMessage]) -> R) -> Result<R, Option<Vec<u8>>> {
    {
        let map = chats();
        if let Some(Slot::Loaded(chat)) = map.get(key) {
            return Ok(mem(&chat.messages));
        }
    }
    let held = disk();
    {
        let map = chats();
        match map.get(key) {
            Some(Slot::Loaded(chat)) => {
                drop(held);
                return Ok(mem(&chat.messages));
            }
            None if !absent => return Err(None),
            _ => {}
        }
    }
    // Taken with the writer held off, so a tail being written in place is
    // never read half done, and one cut short is finished first.
    let settled = settle(&held, &persist_path(key));
    let recovered = settled.as_ref().is_ok_and(|s| s.recovered);
    if recovered || settled.is_err() {
        // Not the file the park left: the next read-in takes a new rev.
        if let Some(Slot::Parked(parked)) = chats().get_mut(key) {
            if parked.stamp.take().is_some() && recovered {
                eprintln!("[crew] {key}: a save cut short was finished on its file while it was parked");
            }
        }
    }
    drop(held);
    Err(settled.ok().map(|s| s.bytes))
}

/// For a read of the rows: in memory under the lock, else from the file,
/// which is then not kept, and a parked chat stays parked. Empty when there
/// is neither.
pub(super) fn with_rows<R>(key: &str, f: impl FnOnce(&[ChatMessage]) -> R) -> R {
    let _inside = Inside::enter();
    let mut f = Some(f);
    match look(key, true, |rows| (f.take().expect("called once"))(rows)) {
        Ok(out) => out,
        Err(bytes) => {
            let rows = bytes.map(|bytes| parse_rows(&bytes).0).unwrap_or_default();
            (f.take().expect("called once"))(&rows)
        }
    }
}

/// `f` over every row of every chat in the map, one chat at a time: a
/// loaded one's under the lock, which is let go between chats, a parked
/// one's read from its file row by row, with no lock held, and left parked.
/// A key not in the map (a bot put away with its group) is not gone over.
pub(super) fn for_each_message(mut f: impl FnMut(&str, &ChatMessage)) {
    let _inside = Inside::enter();
    let keys: Vec<String> = chats().keys().cloned().collect();
    for key in keys {
        let seen = look(&key, false, |rows| rows.iter().for_each(|m| f(&key, m)));
        if let Err(Some(bytes)) = seen {
            rows_in(&bytes).for_each(|(_, m)| f(&key, &m));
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
/// its turn count.
pub(super) fn load(key: &str, path: &Path) {
    // Not from a closure: `flush_locked` below reaches the store itself.
    drop(Inside::enter());
    let held = disk();
    flush_locked(&held, key);
    let _inside = Inside::enter();
    let parked = match chats().get(key) {
        Some(Slot::Parked(parked)) => Some(parked.clone()),
        _ => None,
    };
    let chat = read_in(&held, key, path, parked);
    chats().insert(key.to_string(), Slot::Loaded(chat));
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
/// that needs them reads them back in. Already parked: `Ok`.
///
/// With `DISK` held throughout, so no save, read-in or removal comes between:
/// the chat is looked at, saved (`flush_locked`), its file measured, and the
/// chat looked at again under the chats lock before the swap, since a row or
/// a turn may have come meanwhile. The file must be exactly what the layout
/// says, with no `.redo` beside it. The rows are let go of after both locks.
pub(super) fn park(key: &str, idle: Duration) -> Result<(), Busy> {
    // Not from a closure: `flush_locked` below reaches the store itself.
    drop(Inside::enter());
    let held = disk();
    let path = persist_path(key);
    {
        let _inside = Inside::enter();
        let mut map = chats();
        let chat = match map.get_mut(key) {
            None => return Err(Busy::Absent),
            Some(Slot::Parked(_)) => return Ok(()),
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
            return Ok(());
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
        let parked = Parked::of(chat, stamp);
        std::mem::replace(slot, Slot::Parked(parked))
    };
    drop(held);
    // A big chat's rows take a moment to free: with no lock held.
    drop(rows);
    Ok(())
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
/// how many were parked. `may_park` is the daemon's own say (the bot is not
/// working, nothing waits in its inbox), asked with no store lock held and
/// before `DISK`, since the daemon's locks are taken while it calls in here.
pub(super) fn park_idle(idle: Duration, may_park: impl Fn(&str) -> bool) -> usize {
    idle_keys(idle)
        .into_iter()
        .filter(|key| may_park(key) && park(key, idle).is_ok())
        .count()
}

#[cfg(test)]
fn reloads() -> &'static Mutex<HashMap<String, usize>> {
    static RELOADS: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    RELOADS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// How many times `key`'s chat was read back in after a park.
#[cfg(test)]
pub(super) fn reloads_of(key: &str) -> usize {
    reloads().lock().unwrap().get(key).copied().unwrap_or(0)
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
