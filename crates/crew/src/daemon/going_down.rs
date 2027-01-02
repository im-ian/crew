//! The daemon goes down, for an update, a quit or a signal, while bots work.
//!
//! A turn is either over by then or cut off, and never both. One that is
//! ending gets to finish: its answer goes out and its record goes. Every other
//! one keeps its record, the next daemon sends it on, and what it had written
//! so far stays in its own chat: handed over, it read as the result, and the
//! real one came after it.

use super::*;
use std::sync::Condvar;

/// How long a turn that is ending may take to hand its answer over.
const ENDING_WAIT: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Ending {
    /// Turn ends under way.
    open: usize,
    /// No turn ends any more: the daemon goes down.
    closed: bool,
}

fn endings() -> &'static (Mutex<HashMap<String, Ending>>, Condvar) {
    static ENDINGS: OnceLock<(Mutex<HashMap<String, Ending>>, Condvar)> = OnceLock::new();
    ENDINGS.get_or_init(Default::default)
}

/// A turn of a bot is ending, until this is dropped.
pub(crate) struct TurnEnd(String);

impl Drop for TurnEnd {
    fn drop(&mut self) {
        let (map, done) = endings();
        let mut map = map.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ending) = map.get_mut(&self.0) {
            ending.open -= 1;
            if ending.open == 0 && !ending.closed {
                map.remove(&self.0);
            }
        }
        done.notify_all();
    }
}

/// `id`'s turn ends now: its reply is sealed, goes to whoever asked, and its
/// record goes. None when the daemon goes down already: the turn is cut off,
/// and the caller leaves it as it is.
pub(crate) fn turn_ends(id: &str) -> Option<TurnEnd> {
    let mut map = endings().0.lock().unwrap_or_else(|e| e.into_inner());
    let ending = map.entry(id.to_string()).or_default();
    if ending.closed {
        return None;
    }
    ending.open += 1;
    Some(TurnEnd(id.to_string()))
}

pub(super) fn is_cut_off(id: &str) -> bool {
    CUT_OFF
        .get()
        .and_then(|set| set.lock().ok().map(|set| set.contains(id)))
        .unwrap_or(false)
}

/// From here on the turns of `ids` are cut off. Turns that are ending get to
/// the end first, all of them: the answer of one may start or wait for another.
pub(super) fn cut_off_all(ids: &[String]) {
    let (map, done) = endings();
    {
        let mut map = map.lock().unwrap_or_else(|e| e.into_inner());
        for id in ids {
            map.entry(id.clone()).or_default().closed = true;
        }
        let ends = |map: &mut HashMap<String, Ending>| ids.iter().any(|id| map.get(id).is_some_and(|e| e.open > 0));
        let (_map, waited) = done.wait_timeout_while(map, ENDING_WAIT, ends).unwrap_or_else(|e| e.into_inner());
        if waited.timed_out() {
            eprintln!("[crew] a turn took too long to end; going down without it");
        }
    }
    if let Ok(mut set) = CUT_OFF.get_or_init(|| Mutex::new(HashSet::new())).lock() {
        set.extend(ids.iter().cloned());
    }
}

/// Stop `session`'s turn as the daemon goes down. Its record stays for the
/// next daemon, and so does its CLI session, so that turn picks up where it
/// stopped. Nothing put back here would outlive this process.
#[cfg(test)]
pub(super) fn cut_off(session: &Arc<HeadlessSession>) {
    cut_off_all(std::slice::from_ref(&session.id));
    headless::halt(session);
}

/// The bots of `list` are cut off, and what each had written closes in its
/// own chat. Their processes still run.
pub(super) fn close_chats(list: &[LiveAgent]) {
    let ids: Vec<String> = list
        .iter()
        .map(|live| match live {
            LiveAgent::Headless(session) => session.id.clone(),
            LiveAgent::Pty(session) => session.id.clone(),
        })
        .collect();
    cut_off_all(&ids);
    for id in &ids {
        crate::transcript::seal_agent(id);
    }
}

#[cfg(test)]
pub(super) fn come_back(id: &str) {
    endings().0.lock().unwrap().remove(id);
    if let Some(set) = CUT_OFF.get() {
        set.lock().unwrap().remove(id);
    }
}

/// A turn the CLI opened by itself, to answer background work that ended. It
/// has no prompt, and one may wait behind it, so it is kept beside
/// `AgentWaits::turn`.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SavedOwn {
    /// Its number, in the daemon that ran it. None for a reply that goes on in
    /// the process of the turn before it, and once a restart sent it on.
    pub(super) no: Option<u64>,
    pub(super) turn: SavedTurn,
}

/// `id`'s CLI opened a turn by itself that answers `asker`, or the user.
pub(super) fn note_own_turn(id: &str, no: Option<u64>, asker: Option<&TurnOrigin>) {
    // As with a prompted one (`note_turn_started`).
    if headless_of(id).is_none() || crate::remote::is_rep(id) || is_cut_off(id) {
        return;
    }
    let origin = asker.cloned().unwrap_or_else(TurnOrigin::user);
    let text = own_text(&crate::owed_work::answering(id), origin.reply_agent.as_deref());
    let epoch = serial_epoch(id);
    update_waits(id, |saved| {
        saved.epoch = saved.epoch.max(epoch);
        let turn = SavedTurn { text, msg_id: None, origin, epoch, resumes: 0, after: Vec::new() };
        saved.own = Some(SavedOwn { no, turn });
    });
}

/// Turn `no`, which `id`'s CLI opened by itself, is over.
pub(super) fn own_turn_ended(id: &str, no: u64) {
    if is_cut_off(id) {
        return;
    }
    update_waits(id, |saved| {
        if saved.own.as_ref().is_some_and(|own| own.no == Some(no)) {
            saved.own = None;
        }
    });
}

/// What the turn was about, in place of the prompt it did not have.
fn own_text(what: &[String], asker: Option<&str>) -> String {
    let what: Vec<&str> = what.iter().map(|w| w.trim()).filter(|w| !w.is_empty()).collect();
    let list = if what.is_empty() { String::new() } else { format!(" ({})", what.join("; ")) };
    let reader = match asker {
        Some(asker) => format!("@{asker}, who asked for that work"),
        None => "the user, in this chat".to_string(),
    };
    format!(
        "No message started this turn. Background work you ran{list} had ended or had something to say, and you were answering it by yourself. Your reply goes to {reader}. Read the work's output again if you need it, and do not run the work again if it has finished."
    )
}
