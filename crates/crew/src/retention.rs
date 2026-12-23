//! How long chats are kept (Settings › Storage), and the removal of rows
//! older than that.
//!
//! Only chat rows go: a bot's sessions and memory, its files under `uploads`
//! (they show as unused in Settings › Storage), the chats of archived groups
//! and the copies under `archive/` stay. A removed row does not come back, so
//! whatever leaves this unsure keeps the rows: a setting that cannot be read,
//! a row with no believable time, a clock that jumped ahead.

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
const DEFAULT_DAYS: u32 = 30;
/// What the setting file says for keeping everything.
const FOREVER: &str = "forever";

/// A row's time before this was not taken from a working clock: Crew did not
/// exist yet. Such a row stays.
const FIRST_DAY: u64 = 1_577_836_800_000; // 2020-01-01

/// The clock this far past the last look is taken for a wrong one until it
/// has said so for `HOLD`: a PC that was off a few days reads the same.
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

/// The setting: 30 days when it was never set. None when the file is there
/// and cannot be read, or says something this Crew does not know: then
/// nothing is removed.
pub fn setting() -> Option<Keep> {
    match std::fs::read_to_string(setting_path()) {
        Ok(raw) => Keep::parse(&raw),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Some(Keep::Days(DEFAULT_DAYS)),
        Err(_) => None,
    }
}

/// The user's pick. It was confirmed against what it removes, so a clock
/// held back does not hold it.
pub fn set(keep: Keep) -> std::io::Result<()> {
    paths::ensure_home().map_err(std::io::Error::other)?;
    paths::write_atomic(&setting_path(), keep.name().as_bytes())?;
    update_state(|state| {
        state.checked = now_ms();
        state.held_since = None;
    });
    wake();
    Ok(())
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
    /// When rows were last removed from each chat. A window that holds rows
    /// of a chat from before that takes them again.
    #[serde(default)]
    cuts: BTreeMap<String, u64>,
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

fn update_state<R>(change: impl FnOnce(&mut State) -> R) -> R {
    let mut held = state();
    let (path, state) = held.as_mut().expect("just read");
    let out = change(state);
    let saved = serde_json::to_vec(state)
        .map_err(std::io::Error::other)
        .and_then(|raw| paths::write_atomic(path, &raw));
    if let Err(err) = saved {
        eprintln!("[crew] chat retention: could not save {}: {err}", path.display());
    }
    out
}

/// When rows were last removed from `key`'s chat; 0 when never.
pub fn cut_of(key: &str) -> u64 {
    state().as_ref().and_then(|(_, s)| s.cuts.get(key).copied()).unwrap_or(0)
}

/// Whether the clock may be believed at `now`, which `state` then keeps.
/// `newest` is the newest row's time, asked for before there was any look.
fn believe(state: &mut State, now: u64, newest: impl FnOnce() -> u64) -> bool {
    let (seen, limit) = match state.checked {
        0 => (newest(), FIRST_JUMP),
        checked => (checked, JUMP),
    };
    if seen > 0 && now > seen.saturating_add(limit) {
        match state.held_since {
            Some(since) if now >= since.saturating_add(HOLD) => {}
            Some(since) if now >= since => return false,
            _ => {
                eprintln!("[crew] chat retention: the clock jumped ahead; nothing is removed until it has held for a day");
                state.held_since = Some(now);
                return false;
            }
        }
    }
    state.held_since = None;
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
}

/// Remove what is older than the setting from the chats `keys`, those `busy`
/// says are answering left for later.
pub fn round(keys: &[String], busy: impl Fn(&str) -> bool, now: u64) -> Round {
    let mut out = Round::default();
    let Some(keep) = setting() else {
        eprintln!("[crew] chat retention: could not read the setting; nothing is removed");
        return out;
    };
    let newest = || keys.iter().map(|key| crate::transcript::last_ts(key)).max().unwrap_or(0);
    if !update_state(|state| believe(state, now, newest)) {
        return out;
    }
    let Some(cutoff) = keep.cutoff(now) else {
        return out;
    };
    for key in keys {
        if !crate::transcript::any_row(key, |m| expired(m, cutoff)) {
            continue;
        }
        if busy(key) {
            out.busy.push(key.clone());
            continue;
        }
        match crate::transcript::remove_rows(key, |m| expired(m, cutoff)) {
            Ok(0) => {}
            Ok(rows) => {
                update_state(|state| state.cuts.insert(key.clone(), cutoff));
                crate::archive_index::rebuild(key, &pinned_anywhere());
                eprintln!("[crew] chat retention ({} days): removed {rows} rows of {key}", keep.name());
                out.removed.push((key.clone(), rows));
            }
            Err(crate::transcript::Answering) => out.busy.push(key.clone()),
        }
    }
    out
}

/// Every key pinned on anyone's 보관함: a lead's sheet pins its group's.
fn pinned_anywhere() -> HashSet<String> {
    crate::pins::all()
}

/// How many rows of how many chats `keep` would remove now.
pub fn preview(keys: &[String], keep: Keep, now: u64) -> (u64, u64) {
    let Some(cutoff) = keep.cutoff(now) else {
        return (0, 0);
    };
    let mut rows = 0;
    let mut chats = 0;
    for key in keys {
        let n = crate::transcript::count_rows(key, |m| expired(m, cutoff)) as u64;
        if n > 0 {
            rows += n;
            chats += 1;
        }
    }
    (rows, chats)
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

/// The daemon's thread. `keys` names the chats to keep to the setting, and
/// `busy` says which have a turn or background work on.
pub fn spawn(keys: impl Fn() -> Vec<String> + Send + 'static, busy: impl Fn(&str) -> bool + Send + 'static) {
    let spawned = std::thread::Builder::new().name("crew-retention".into()).spawn(move || {
        let mut asked = wait(FIRST_AFTER);
        let mut full: Option<Instant> = None;
        let mut left = BTreeSet::new();
        loop {
            let whole = asked || full.is_none_or(|at| at.elapsed() >= FULL_EVERY);
            let look = if whole { keys() } else { left.iter().cloned().collect() };
            // A panic in a round must not end the rounds.
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| round(&look, &busy, now_ms())));
            match done {
                Ok(done) => {
                    left = done.busy.into_iter().collect();
                    if whole {
                        full = Some(Instant::now());
                    }
                }
                Err(_) => eprintln!("[crew] chat retention: a round panicked; the next one tries again"),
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
