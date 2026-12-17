//! Where the chats live in memory, and the one way to reach them.
//!
//! A chat that is not in memory is read from its file before anything is
//! written to it. Making an empty chat for a key that was simply not loaded,
//! and saving it, put a one-row chat over the whole conversation. Outside this
//! module no code can make an `AgentChat` or reach the map: it asks with one
//! of the functions below.
//!
//! A chat's file is only read through `settle`, with `DISK` held: a tail save
//! the last run did not finish, kept in `<chat>.jsonl.redo`, is finished
//! first, as a load finishes it.
//!
//! The order is always `DISK`, then the chats lock, as in `load`, `drop_key`
//! and `clear_held`. `DISK` is let go before a caller's closure runs. That
//! closure must not call back into the store: neither lock is reentrant, and
//! debug builds check it.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use super::{
    disk, flush_locked, forget_dirty, parse_rows, persist_path, read_held, redo_path, settle,
    write_rows, Disk, DiskGuard, Rows, Summary,
};
use crate::protocol::ChatMessage;

/// A chat in the map. Only loaded for now; an idle chat that keeps only its
/// summary is the next stage.
enum Slot {
    Loaded(AgentChat),
}

impl Slot {
    fn chat(&mut self) -> &mut AgentChat {
        match self {
            Slot::Loaded(chat) => chat,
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
    /// Only this module makes a chat: one made elsewhere is how a chat that
    /// was not loaded came to be saved over its file.
    _made_here: (),
}

impl AgentChat {
    fn of(messages: Vec<ChatMessage>, disk: Disk) -> Self {
        Self {
            messages: Rows::new(messages),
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
            _made_here: (),
        }
    }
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

/// `key`'s chat, read from its file first when it is not in memory, or empty
/// when there is no file. `make`: put an empty chat in when there is no
/// file; without it there is nothing to give.
fn reach<R>(key: &str, make: bool, f: impl FnOnce(&mut AgentChat) -> R) -> Option<R> {
    let _inside = Inside::enter();
    {
        let mut map = chats();
        if let Some(slot) = map.get_mut(key) {
            return Some(f(slot.chat()));
        }
    }
    let held = disk();
    {
        // Loaded meanwhile: that one.
        let mut map = chats();
        if let Some(slot) = map.get_mut(key) {
            drop(held);
            return Some(f(slot.chat()));
        }
    }
    // Read and parsed with only DISK held: the roster and every other chat
    // go on. Held until the chat is in, so nobody reads it in twice.
    let (rows, layout) = read_held(&held, key, &persist_path(key));
    // No file and nothing to make. A save that could not be finished has
    // rows and no layout: it is a chat.
    if !layout.known && rows.is_empty() && !make {
        return None;
    }
    let mut map = chats();
    let slot = map
        .entry(key.to_string())
        .or_insert_with(|| Slot::Loaded(AgentChat::of(rows, layout)));
    drop(held);
    Some(f(slot.chat()))
}

/// For a change that may start the chat: a new row, a turn, a card.
pub(super) fn with_loaded<R>(key: &str, f: impl FnOnce(&mut AgentChat) -> R) -> R {
    reach(key, true, f).expect("made when missing")
}

/// For a change to rows already there: None when the chat has no rows,
/// neither in memory nor on disk, and then nothing is put in.
pub(super) fn with_existing<R>(key: &str, f: impl FnOnce(&mut AgentChat) -> R) -> Option<R> {
    reach(key, false, f)
}

/// Load `key`'s chat if it is not in memory and has a file. One already
/// there is kept as it is.
pub(super) fn ensure_loaded(key: &str) {
    reach(key, false, |_| ());
}

/// For a read of the rows: in memory under the lock, else from the file,
/// which is then not kept. Empty when there is neither.
pub(super) fn with_rows<R>(key: &str, f: impl FnOnce(&[ChatMessage]) -> R) -> R {
    let _inside = Inside::enter();
    {
        let map = chats();
        if let Some(Slot::Loaded(chat)) = map.get(key) {
            return f(&chat.messages);
        }
    }
    let bytes = {
        let held = disk();
        {
            let map = chats();
            if let Some(Slot::Loaded(chat)) = map.get(key) {
                drop(held);
                return f(&chat.messages);
            }
        }
        // Taken with the writer held off, so a tail being written in place
        // is never read half done, and one cut short is finished first.
        settle(&held, &persist_path(key))
    };
    let rows = bytes.map(|bytes| parse_rows(&bytes).0).unwrap_or_default();
    f(&rows)
}

/// For what only a chat in memory has, or may answer with a default: a
/// turn's state, the summary. Nothing is read from disk.
pub(super) fn with_resident<R>(key: &str, f: impl FnOnce(&mut AgentChat) -> R) -> Option<R> {
    let _inside = Inside::enter();
    let mut map = chats();
    map.get_mut(key).map(|slot| f(slot.chat()))
}

/// The first answer `f` gives, over the chats in memory.
pub(super) fn find_loaded<R>(mut f: impl FnMut(&str, &mut AgentChat) -> Option<R>) -> Option<R> {
    let _inside = Inside::enter();
    let mut map = chats();
    map.iter_mut().find_map(|(key, slot)| f(key, slot.chat()))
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
    chats().keys().cloned().collect()
}

/// `key`'s chat read again from `path`, after what memory has not saved yet
/// is written.
pub(super) fn load(key: &str, path: &Path) {
    // Not from a closure: `flush_locked` below reaches the store itself.
    drop(Inside::enter());
    let held = disk();
    flush_locked(&held, key);
    let _inside = Inside::enter();
    let (rows, layout) = read_held(&held, key, path);
    chats().insert(key.to_string(), Slot::Loaded(AgentChat::of(rows, layout)));
}

/// The chat leaves memory and stays on disk. One not in memory is left as
/// it is: its file is the chat, and nothing is written over it.
pub(super) fn unload(key: &str) {
    let _inside = Inside::enter();
    let _disk = disk();
    let Some(Slot::Loaded(chat)) = chats().remove(key) else {
        return;
    };
    forget_dirty(key);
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
/// its file in the same stretch.
pub(super) fn clear_held(_held: &DiskGuard, key: &str) {
    let _inside = Inside::enter();
    chats().insert(key.to_string(), Slot::Loaded(AgentChat::of(Vec::new(), Disk::of(Vec::new(), 0, true))));
}
