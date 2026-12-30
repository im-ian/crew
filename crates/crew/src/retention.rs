//! How long chats are kept (Settings › Storage), and the removal of rows
//! older than that.
//!
//! Only chat rows go: a bot's sessions and memory, its files under `uploads`
//! (they show as unused in Settings › Storage), the chats of archived groups
//! and the copies under `archive/` stay. A removed row does not come back, so
//! whatever leaves this unsure keeps the rows: a setting that cannot be read,
//! a state that cannot be saved, a row with no believable time, a clock that
//! jumped ahead. A clock that is wrong for more than a day is believed in the
//! end: a PC that was off reads the same.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::paths;
use crate::protocol::{AnswerDelivery, ChatMessage};

const HOUR: u64 = 60 * 60 * 1000;
const DAY: u64 = 24 * HOUR;

/// The days a chat can be kept for, besides forever.
pub const CHOICES: [u32; 6] = [1, 7, 14, 30, 90, 365];
/// What the setting file says for keeping everything.
const FOREVER: &str = "forever";

/// A row's time before this was not taken from a working clock: Crew did not
/// exist yet. Such a row stays.
const FIRST_DAY: u64 = 1_577_836_800_000; // 2020-01-01

/// The clock this far past the last look is taken for a wrong one until it
/// has said so for `HOLD`, never more than that from one look to the next: a
/// PC that was off a few days reads the same.
const JUMP: u64 = 3 * DAY;
/// The same, past the newest row, before there was any look.
const FIRST_JUMP: u64 = 30 * DAY;
const HOLD: u64 = DAY;

/// Every chat is looked through this often, and after the setting changes.
const FULL_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// Between those, a look at the clock, and at the bots that were busy.
const EVERY: Duration = Duration::from_secs(10 * 60);
/// The first look after the daemon starts: its bots are settled by then.
const FIRST_AFTER: Duration = Duration::from_secs(30);

/// How long chats are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    Days(u32),
    Forever,
}

impl Keep {
    /// `7`, `30`, ..., or `forever`. None for anything else.
    pub fn parse(s: &str) -> Option<Keep> {
        let s = s.trim();
        if s == FOREVER {
            return Some(Keep::Forever);
        }
        let days: u32 = s.parse().ok()?;
        CHOICES.contains(&days).then_some(Keep::Days(days))
    }

    pub fn name(self) -> String {
        match self {
            Keep::Days(days) => days.to_string(),
            Keep::Forever => FOREVER.into(),
        }
    }

    /// Longer keeps more: a smaller number removes more.
    fn rank(self) -> u32 {
        match self {
            Keep::Days(days) => days,
            Keep::Forever => u32::MAX,
        }
    }

    /// The oldest time a row may have and stay, at `now`. None: every row.
    fn cutoff(self, now: u64) -> Option<u64> {
        match self {
            Keep::Days(days) => Some(now.saturating_sub(u64::from(days) * DAY)),
            Keep::Forever => None,
        }
    }
}

fn setting_path() -> PathBuf {
    paths::home_dir().join("chat-retention")
}

fn state_path() -> PathBuf {
    paths::home_dir().join("chat-retention.state")
}

/// The setting: forever when it was never set. None when the file is there
/// and cannot be read, or says something this Crew does not know: then
/// nothing is removed.
pub fn setting() -> Option<Keep> {
    match std::fs::read_to_string(setting_path()) {
        Ok(raw) => Keep::parse(&raw),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Some(Keep::Forever),
        Err(_) => None,
    }
}

/// The user's pick. A shorter time than before needs the `cutoff` its preview
/// counted from: what is older than that goes once from the chats `keys`, now
/// or when a busy bot is free, whatever the clock is taken for. Nothing else
/// about the automatic rounds changes. A longer time only changes the setting,
/// and drops what was left of an earlier confirmation.
pub fn set(keep: Keep, cutoff: Option<u64>, keys: &[String], now: u64) -> Result<(), String> {
    let en = paths::locale() == "en";
    paths::ensure_home().map_err(|e| e.to_string())?;
    let mut held = state();
    let (path, state) = held.as_mut().expect("just read");
    // One that cannot be read removes nothing, as keeping everything does.
    let before = setting().unwrap_or(Keep::Forever);
    let mut next = state.clone();
    if keep.rank() < before.rank() {
        let limit = keep.cutoff(now).unwrap_or(0);
        let Some(cutoff) = cutoff.filter(|at| *at <= limit) else {
            return Err(if en {
                "Check again what a shorter time would delete.".into()
            } else {
                "보관 기간을 줄이려면 지워질 양을 다시 확인해 주세요.".into()
            });
        };
        next.asked = Some(Confirmed { days: keep.rank(), cutoff, left: keys.iter().cloned().collect() });
    } else if keep != before {
        next.asked = None;
    }
    // The state first: with it unsaved the setting stays as it was, and a
    // confirmation under a longer setting is dropped by the next round.
    save(path, &next).map_err(|e| e.to_string())?;
    *state = next;
    paths::write_atomic(&setting_path(), keep.name().as_bytes()).map_err(|e| e.to_string())?;
    drop(held);
    wake();
    Ok(())
}

/// What the daemon says of a chat, asked right before rows would go from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chat {
    Free,
    /// Answering, or with background work: later.
    Busy,
    /// Not on the roster (its group archived, its bot removed): left alone.
    Unlisted,
}

/// Held while rows go from a chat, and while a bot leaves the roster with its
/// chat kept, so the two do not cross.
pub fn hold() -> std::sync::MutexGuard<'static, ()> {
    static HOLD_ROWS: Mutex<()> = Mutex::new(());
    HOLD_ROWS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `keys` are put away with their chats: what was confirmed for them is done
/// with. Brought back, they go by the automatic rounds like any other.
pub fn forget(keys: &[String]) {
    let _ = update_state(|state| {
        if let Some(asked) = state.asked.as_mut() {
            asked.left.retain(|key| !keys.contains(key));
        }
        state.asked.take_if(|asked| asked.left.is_empty());
    });
}

/// The chats a confirmation still waits on.
#[cfg(test)]
pub(crate) fn asked_left() -> Vec<String> {
    state().as_ref().and_then(|(_, s)| s.asked.as_ref()).map(|a| a.left.iter().cloned().collect()).unwrap_or_default()
}

/// Whether `m` may go: older than `cutoff`, with a believable time, and
/// nothing waiting on it: a card the user has to answer, a line not sent
/// yet, an answer on its way to the bot.
pub fn expired(m: &ChatMessage, cutoff: u64) -> bool {
    m.ts >= FIRST_DAY
        && m.ts < cutoff
        && !crate::transcript::waits_on_user_row(m)
        && !m.choice.as_ref().is_some_and(|c| c.delivery == Some(AnswerDelivery::Queued))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct State {
    /// The clock at the last look that took it as right.
    #[serde(default)]
    checked: u64,
    /// The clock jumped ahead at this time of it, and nothing goes until it
    /// has stayed there for `HOLD`.
    #[serde(default)]
    held_since: Option<u64>,
    /// The clock at the last look while it was held.
    #[serde(default)]
    held_seen: u64,
    /// The newest row's time at the first look, until the clock is believed
    /// once: rows written since may carry a wrong clock's time.
    #[serde(default)]
    newest: Option<u64>,
    /// When rows were last removed from each chat. A window that holds rows
    /// of a chat from before that takes them again.
    #[serde(default)]
    cuts: BTreeMap<String, u64>,
    /// A shorter time the user confirmed, still to be carried out.
    #[serde(default)]
    asked: Option<Confirmed>,
}

/// What the user confirmed: the rows older than `cutoff` in the chats `left`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Confirmed {
    days: u32,
    cutoff: u64,
    left: BTreeSet<String>,
}

/// The state, read once for each home.
fn state() -> std::sync::MutexGuard<'static, Option<(PathBuf, State)>> {
    static STATE: Mutex<Option<(PathBuf, State)>> = Mutex::new(None);
    let mut held = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let path = state_path();
    if held.as_ref().is_none_or(|(at, _)| *at != path) {
        let read = std::fs::read(&path).ok().and_then(|raw| serde_json::from_slice(&raw).ok());
        *held = Some((path, read.unwrap_or_default()));
    }
    held
}

fn save(path: &std::path::Path, state: &State) -> std::io::Result<()> {
    let raw = serde_json::to_vec(state).map_err(std::io::Error::other)?;
    paths::write_atomic(path, &raw)
}

/// Changes the state and saves it. An error means it is not on disk, and no
/// row may go on its word.
fn update_state<R>(change: impl FnOnce(&mut State) -> R) -> std::io::Result<R> {
    let mut held = state();
    let (path, state) = held.as_mut().expect("just read");
    let out = change(state);
    match save(path, state) {
        Ok(()) => Ok(out),
        Err(err) => {
            eprintln!("[crew] chat retention: could not save {}: {err}", path.display());
            Err(err)
        }
    }
}

/// When rows were last removed from `key`'s chat; 0 when never.
pub fn cut_of(key: &str) -> u64 {
    state().as_ref().and_then(|(_, s)| s.cuts.get(key).copied()).unwrap_or(0)
}

/// Whether the clock may be believed at `now`, which `state` then keeps.
/// `newest` is the newest row's time, asked for at the first look only.
fn believe(state: &mut State, now: u64, newest: impl FnOnce() -> u64) -> bool {
    let (seen, limit) = match state.checked {
        0 => (*state.newest.get_or_insert_with(newest), FIRST_JUMP),
        checked => (checked, JUMP),
    };
    if seen > 0 && now > seen.saturating_add(limit) {
        match state.held_since {
            // Still the clock that was held: a day or less from the last look.
            Some(since) if now.abs_diff(state.held_seen) <= HOLD => {
                state.held_seen = now;
                if now < since.saturating_add(HOLD) {
                    return false;
                }
            }
            // It moved again, or this is the first look at it: the day starts.
            _ => {
                eprintln!("[crew] chat retention: the clock jumped ahead; nothing is removed until it has held for a day");
                state.held_since = Some(now);
                state.held_seen = now;
                return false;
            }
        }
    }
    state.held_since = None;
    state.newest = None;
    state.checked = now;
    true
}

/// What a round did.
#[derive(Debug, Default)]
pub struct Round {
    /// Each chat rows went from, and how many.
    pub removed: Vec<(String, usize)>,
    /// Chats with rows to remove that were busy: asked again soon.
    pub busy: Vec<String>,
    /// The automatic removal did not happen: the clock is held, or the
    /// setting or the state could not be used.
    pub held: bool,
}

/// Remove what is older than the setting from the chats `keys`, those `chat`
/// says are busy left for later. What the user confirmed goes first, from its
/// own chats. With no chat to look at, the clock is not looked at either.
pub fn round(keys: &[String], chat: impl Fn(&str) -> Chat, now: u64) -> Round {
    let mut out = Round { held: true, ..Round::default() };
    let Some(keep) = setting() else {
        eprintln!("[crew] chat retention: could not read the setting; nothing is removed");
        return out;
    };
    // Only the first look asks for the newest row. Read before the state is
    // locked: it may take the chats' files.
    let first = state().as_ref().is_some_and(|(_, s)| s.checked == 0 && s.newest.is_none());
    let newest = if first { keys.iter().map(|key| crate::transcript::latest_ts(key)).max().unwrap_or(0) } else { 0 };
    // Saved even when nothing changes: no row goes while it cannot be.
    let looked = update_state(|state| (!keys.is_empty()).then(|| believe(state, now, || newest)));
    let Ok(believed) = looked else {
        return out;
    };
    carry_out(&chat, &mut out);
    let Some(believed) = believed else {
        out.held = false;
        return out;
    };
    let Some(cutoff) = keep.cutoff(now).filter(|_| believed) else {
        out.held = !believed;
        return out;
    };
    out.held = false;
    for key in keys {
        // Changed while this round ran: the next one goes by the new one.
        if setting() != Some(keep) {
            break;
        }
        if !any_to_go(key, cutoff) {
            continue;
        }
        match remove(key, cutoff, &chat, &mut out) {
            Removal::Done => {}
            Removal::Busy => out.busy.push(key.clone()),
            Removal::Unsaved => break,
        }
    }
    out
}

/// What the user confirmed, in the chats still left. A longer time picked since
/// drops it.
fn carry_out(chat: &impl Fn(&str) -> Chat, out: &mut Round) {
    let asked = || state().as_ref().and_then(|(_, s)| s.asked.clone());
    let Some(job) = asked() else {
        return;
    };
    for key in &job.left {
        match setting() {
            Some(keep) if keep.rank() <= job.days => {}
            Some(_) => {
                // This one only: a newer confirmation may be in by now.
                let _ = update_state(|state| {
                    state.asked.take_if(|now| now.cutoff == job.cutoff && now.days == job.days);
                });
                return;
            }
            None => return,
        }
        // Replaced by a newer confirmation: that one's turn comes.
        if asked().is_none_or(|now| now.cutoff != job.cutoff || now.days != job.days) {
            return;
        }
        if any_to_go(key, job.cutoff) {
            match remove(key, job.cutoff, chat, out) {
                Removal::Done => {}
                Removal::Busy => continue,
                Removal::Unsaved => return,
            }
        }
        let done = update_state(|state| {
            if let Some(now) = state.asked.as_mut().filter(|now| now.cutoff == job.cutoff) {
                now.left.remove(key);
            }
            state.asked.take_if(|now| now.left.is_empty());
        });
        if done.is_err() {
            return;
        }
    }
}

enum Removal {
    Done,
    Busy,
    /// Removed, but the state could not be saved: no more this round.
    Unsaved,
}

/// Whether a round has a row of `key` to take.
fn any_to_go(key: &str, cutoff: u64) -> bool {
    crate::bookmarks::kept(key)
        .is_some_and(|kept| crate::transcript::any_row(key, |m| expired(m, cutoff) && !kept.contains(&m.id)))
}

/// The rows of `key` older than `cutoff`, and what hung on them. A chat that
/// is not on the roster counts as done.
fn remove(key: &str, cutoff: u64, chat: &impl Fn(&str) -> Chat, out: &mut Round) -> Removal {
    let _held = hold();
    match chat(key) {
        Chat::Free => {}
        Chat::Busy => return Removal::Busy,
        Chat::Unlisted => return Removal::Done,
    }
    // Bookmarked messages stay. With a file that does not read, so does all.
    let Some(kept) = crate::bookmarks::kept(key) else {
        return Removal::Done;
    };
    match crate::transcript::remove_rows(key, |m| expired(m, cutoff) && !kept.contains(&m.id)) {
        Ok(0) => Removal::Done,
        Ok(rows) => {
            let saved = update_state(|state| state.cuts.insert(key.into(), cutoff));
            crate::archive_index::rebuild(key, &pinned_anywhere());
            eprintln!("[crew] chat retention: removed {rows} rows of {key}");
            out.removed.push((key.into(), rows));
            if saved.is_ok() {
                Removal::Done
            } else {
                Removal::Unsaved
            }
        }
        Err(crate::transcript::Answering) => Removal::Busy,
    }
}

/// Every key pinned on anyone's 보관함: a lead's sheet pins its group's.
fn pinned_anywhere() -> HashSet<String> {
    crate::pins::all()
}

/// What `keep` would remove now: how many rows of how many chats, older than
/// `cutoff`. Confirming sends that cutoff back.
#[derive(Debug, PartialEq)]
pub struct Preview {
    pub rows: u64,
    pub chats: u64,
    pub cutoff: u64,
}

pub fn preview(keys: &[String], keep: Keep, now: u64) -> Preview {
    let mut out = Preview { rows: 0, chats: 0, cutoff: 0 };
    let Some(cutoff) = keep.cutoff(now) else {
        return out;
    };
    out.cutoff = cutoff;
    for key in keys {
        let Some(kept) = crate::bookmarks::kept(key) else {
            continue;
        };
        let n = crate::transcript::count_rows(key, |m| expired(m, cutoff) && !kept.contains(&m.id)) as u64;
        if n > 0 {
            out.rows += n;
            out.chats += 1;
        }
    }
    out
}

fn wakes() -> &'static (Mutex<bool>, Condvar) {
    static WAKE: OnceLock<(Mutex<bool>, Condvar)> = OnceLock::new();
    WAKE.get_or_init(|| (Mutex::new(false), Condvar::new()))
}

/// The setting changed: look through every chat now.
fn wake() {
    let (asked, ready) = wakes();
    *asked.lock().unwrap_or_else(|e| e.into_inner()) = true;
    ready.notify_all();
}

/// Waits `for_`, or less when asked to look now; whether it was asked.
fn wait(for_: Duration) -> bool {
    let (asked, ready) = wakes();
    let guard = asked.lock().unwrap_or_else(|e| e.into_inner());
    let (mut guard, _) = ready
        .wait_timeout_while(guard, for_, |asked| !*asked)
        .unwrap_or_else(|e| e.into_inner());
    std::mem::take(&mut *guard)
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// What the thread carries from one look to the next.
#[derive(Default)]
struct Looks {
    /// When every chat was last looked through with the clock believed.
    full: Option<Instant>,
    /// The chats that were busy then.
    left: BTreeSet<String>,
}

impl Looks {
    /// One look: every chat when asked or due, else the busy ones. Until a
    /// round goes through, every chat each time, so that the clock is looked
    /// at with the whole roster.
    fn look(&mut self, asked: bool, keys: impl Fn() -> Vec<String>, chat: &impl Fn(&str) -> Chat, now: u64) -> Round {
        let whole = asked || self.full.is_none_or(|at| at.elapsed() >= FULL_EVERY);
        let chats = if whole { keys() } else { self.left.iter().cloned().collect() };
        let done = round(&chats, chat, now);
        self.left = done.busy.iter().cloned().collect();
        if done.held {
            self.full = None;
        } else if whole && !chats.is_empty() {
            // A roster not read yet is no full look: the next one is whole too.
            self.full = Some(Instant::now());
        }
        done
    }
}

/// The daemon's thread. `keys` names the chats to keep to the setting, and
/// `chat` says of one whether rows may go from it now.
pub fn spawn(keys: impl Fn() -> Vec<String> + Send + 'static, chat: impl Fn(&str) -> Chat + Send + 'static) {
    let spawned = std::thread::Builder::new().name("crew-retention".into()).spawn(move || {
        let mut asked = wait(FIRST_AFTER);
        let mut looks = Looks::default();
        loop {
            // A panic in a round must not end the rounds.
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                looks.look(asked, &keys, &chat, now_ms());
            }));
            if done.is_err() {
                eprintln!("[crew] chat retention: a round panicked; the next one tries again");
            }
            asked = wait(EVERY);
        }
    });
    if let Err(err) = spawned {
        eprintln!("[crew] chat retention: could not start: {err}");
    }
}

#[cfg(test)]
mod tests;
