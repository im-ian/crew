use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Context;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use crate::sys::ipc::{Conn as UnixStream, Listener as UnixListener};
use tokio::sync::{broadcast, oneshot};

use crate::config::{
    cloned_bot_ask, empty_to_none, find_routine_index, new_bot_ask, parse_hex_color,
    roster_update_text,
    write_roster, AgentCli, AgentConfig, AvatarShape, Config, Effort, Routine,
};
use crate::cron;
use crate::headless::{self, HeadlessSession};
use crate::interrupt::UserSendAction;
use crate::paths;
use crate::protocol::{AgentInfo, AgentStatus, AskQuestion, ChatMessage, Event, Request, Role};
use crate::pty_agent::{self, PtySession};
use crate::targeting::{self, TurnOrigin};

mod manage;
mod subs;

const DEFAULT_COLS: u16 = 100;
const DEFAULT_ROWS: u16 = 32;
const MAX_INBOX: usize = 32;
const MAX_PENDING_HANDOFFS: usize = 3;

#[derive(Clone)]
enum LiveAgent {
    Pty(Arc<PtySession>),
    Headless(Arc<HeadlessSession>),
}

impl LiveAgent {
    fn id(&self) -> &str {
        match self {
            Self::Pty(s) => &s.id,
            Self::Headless(s) => &s.id,
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Pty(s) => &s.name,
            Self::Headless(s) => &s.name,
        }
    }

    fn cmd(&self) -> Vec<String> {
        match self {
            Self::Pty(s) => s.cmd.clone(),
            Self::Headless(s) => s.cmd.clone(),
        }
    }

    fn cwd(&self) -> PathBuf {
        match self {
            Self::Pty(s) => s.cwd.clone(),
            Self::Headless(s) => s.cwd.clone(),
        }
    }

    fn status(&self) -> AgentStatus {
        match self {
            Self::Pty(s) => s
                .inner
                .lock()
                .map(|i| i.status)
                .unwrap_or(AgentStatus::Idle),
            Self::Headless(s) => s
                .inner
                .lock()
                .map(|i| i.status)
                .unwrap_or(AgentStatus::Idle),
        }
    }

    /// What a headless bot that already answered is still running.
    fn watch(&self) -> Vec<crate::protocol::Watch> {
        match self {
            Self::Pty(_) => Vec::new(),
            Self::Headless(s) => s.inner.lock().map(|i| i.watch.clone()).unwrap_or_default(),
        }
    }

    fn is_live(&self) -> bool {
        self.status() != AgentStatus::Exited
    }

    fn pty(&self) -> Option<Arc<PtySession>> {
        match self {
            Self::Pty(s) => Some(s.clone()),
            Self::Headless(_) => None,
        }
    }

    fn frame_event(&self) -> Event {
        match self {
            Self::Pty(s) => match s.inner.lock() {
                Ok(inner) => Event::Frame {
                    agent: s.id.clone(),
                    cols: inner.cols,
                    rows: inner.rows,
                    text: pty_agent::screen_text(&inner),
                    status: inner.status,
                    seq: inner.seq,
                },
                Err(_) => Event::Frame {
                    agent: s.id.clone(),
                    cols: DEFAULT_COLS,
                    rows: DEFAULT_ROWS,
                    text: String::new(),
                    status: AgentStatus::Idle,
                    seq: 0,
                },
            },
            Self::Headless(s) => match s.inner.lock() {
                Ok(inner) => Event::Frame {
                    agent: s.id.clone(),
                    cols: inner.cols,
                    rows: inner.rows,
                    text: String::new(),
                    status: inner.status,
                    seq: inner.seq,
                },
                Err(_) => Event::Frame {
                    agent: s.id.clone(),
                    cols: DEFAULT_COLS,
                    rows: DEFAULT_ROWS,
                    text: String::new(),
                    status: AgentStatus::Idle,
                    seq: 0,
                },
            },
        }
    }

    fn snapshot_event(&self) -> Event {
        match self.frame_event() {
            Event::Frame {
                agent,
                cols,
                rows,
                text,
                status,
                ..
            } => Event::Snapshot {
                agent,
                cols,
                rows,
                text,
                status,
            },
            other => other,
        }
    }

    fn kill(&self) {
        match self {
            Self::Pty(s) => {
                if let Ok(mut inner) = s.inner.lock() {
                    // On Windows the job holds what the CLI started; on Unix
                    // the pty's session already ends with the CLI.
                    #[cfg(windows)]
                    if let Some(pid) = inner.child.process_id() {
                        crate::sys::proc::stop_group(pid, true);
                    }
                    let _ = inner.child.kill();
                    let _ = inner.child.wait();
                }
            }
            Self::Headless(s) => headless::kill(s),
        }
    }
}

static EVENTS: OnceLock<broadcast::Sender<Event>> = OnceLock::new();
static AGENTS: OnceLock<Mutex<HashMap<String, LiveAgent>>> = OnceLock::new();
static CONFIGS: OnceLock<Mutex<HashMap<String, AgentConfig>>> = OnceLock::new();
static INBOX: OnceLock<Mutex<HashMap<String, VecDeque<PendingDelivery>>>> = OnceLock::new();
/// The inbox rows a headless turn took, so a stop before any stdout can put
/// each one back. Dropped when the turn finishes or the rows are put back.
static PROMPTS: OnceLock<Mutex<HashMap<String, Vec<PendingDelivery>>>> = OnceLock::new();
static ORIGINS: OnceLock<Mutex<HashMap<String, TurnOrigin>>> = OnceLock::new();
static PENDING_HANDOFFS: OnceLock<Mutex<HashMap<String, Vec<PendingHandoff>>>> = OnceLock::new();
/// Jobs that wait on a bot's turn in progress, then run one at a time in order.
static SERIAL: OnceLock<Mutex<SerialBoard>> = OnceLock::new();
/// Bot-to-bot tells restored after a restart. Not the user inbox: a user line
/// and a tell that were both waiting come back in different lists.
static RECOVERED_TELLS: OnceLock<Mutex<HashMap<String, VecDeque<PendingDelivery>>>> =
    OnceLock::new();
/// One silent resend per prompt. A second hang parks instead of sending again.
static SILENT_RETRIES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
/// Bots the daemon stopped on its way down. Their turns are cut off, not
/// over: the records stay on disk for the next daemon to send on.
static CUT_OFF: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

#[derive(Clone)]
struct PendingDelivery {
    text: String,
    newline: bool,
    msg_id: Option<String>,
    /// A line the user typed into a headless bot's 1:1. It starts together
    /// with the lines typed after it that are still waiting (`next_run`).
    joins: bool,
    origin: TurnOrigin,
    /// The rest of a chain, waiting on this delivery's turn. It goes on the
    /// bot when the delivery starts: until then a stop or a newer message for
    /// that bot is about the work ahead of it, not this.
    then: VecDeque<SerialJob>,
    /// The CLI never wrote a line for this, so a stop put it back. It waits
    /// for the next line the user types, or for them to send it on purpose.
    /// Starting it on its own would walk into the same silence.
    parked: bool,
}

struct PendingHandoff {
    from: String,
    text: String,
    /// This reply's row in the peer's chat.
    row: Option<String>,
    /// The row id of a tell from the same bot, waiting in the inbox to take
    /// this reply's place. Nothing ahead of that tell carries the reply.
    held: Option<String>,
    /// A `crew tell --fyi`: a note to read, not a reply. A reply from the same
    /// bot does not replace it, and it wakes no one.
    fyi: bool,
}

/// `id` is removed, or reset to a new session. Its notes and what waits on
/// its turn go. The tells it ran still go out on a reset, as after a stop: it
/// was told they were sent. A removed bot has no chat to answer them in.
fn clear_agent_context(id: &str, keep_tells: bool) {
    if let Ok(mut map) = pending_handoffs().lock() {
        map.remove(id);
    }
    save_fyis(id);
    let own = end_serial(id);
    if keep_tells {
        release(own);
    }
}

/// The notes `agent` has not read yet go in its waits file too, so a restart
/// before its next prompt does not lose them. The file follows memory: called
/// after every change to `agent`'s list, with that lock already let go.
fn save_fyis(agent: &str) {
    update_waits(agent, |saved| {
        // Read under the file's lock, so two saves cannot land out of order.
        saved.fyis = pending_handoffs()
            .lock()
            .ok()
            .and_then(|map| {
                map.get(agent).map(|q| {
                    q.iter()
                        .filter(|h| h.fyi)
                        .map(|h| SavedFyi {
                            from: h.from.clone(),
                            text: h.text.clone(),
                            row: h.row.clone(),
                        })
                        .collect()
                })
            })
            .unwrap_or_default();
    });
}

fn pending_handoffs() -> &'static Mutex<HashMap<String, Vec<PendingHandoff>>> {
    PENDING_HANDOFFS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn enqueue_handoff(peer: &str, from: &str, text: &str, row: Option<&str>) {
    let text = crate::protocol::clip_middle(text.trim(), crate::protocol::HANDOFF_CLIP);
    if text.is_empty() || peer == from {
        return;
    }
    if let Ok(mut map) = pending_handoffs().lock() {
        let q = map.entry(peer.to_string()).or_default();
        q.retain(|h| h.from != from || h.fyi);
        q.push(PendingHandoff {
            from: from.to_string(),
            text,
            row: row.map(str::to_string),
            held: None,
            fyi: false,
        });
    }
}

/// A note for `peer` to read with its next prompt (`crew tell --fyi`).
fn enqueue_fyi(peer: &str, from: &str, text: &str, row: Option<&str>) {
    let text = crate::protocol::clip_middle(text.trim(), crate::protocol::HANDOFF_CLIP);
    if let Ok(mut map) = pending_handoffs().lock() {
        map.entry(peer.to_string()).or_default().push(PendingHandoff {
            from: from.to_string(),
            text,
            row: row.map(str::to_string),
            held: None,
            fyi: true,
        });
    }
    save_fyis(peer);
}

/// The notes `from` left `peer` that it has not read, taken out to be read
/// now. Oldest first.
fn take_fyis_from(peer: &str, from: &str) -> Vec<PendingHandoff> {
    let taken = {
        let Ok(mut map) = pending_handoffs().lock() else {
            return Vec::new();
        };
        let Some(q) = map.get_mut(peer) else {
            return Vec::new();
        };
        let (taken, kept): (Vec<PendingHandoff>, Vec<PendingHandoff>) = std::mem::take(q)
            .into_iter()
            .partition(|h| h.fyi && h.from == from);
        *q = kept;
        if q.is_empty() {
            map.remove(peer);
        }
        taken
    };
    if !taken.is_empty() {
        save_fyis(peer);
    }
    taken
}

/// `enqueue_handoff` keeps one entry per sender, so this is all of them.
fn take_handoff_from(peer: &str, from: &str) -> Option<PendingHandoff> {
    let mut map = pending_handoffs().lock().ok()?;
    let q = map.get_mut(peer)?;
    let at = q
        .iter()
        .position(|h| h.from == from && h.held.is_none() && !h.fyi)?;
    let item = q.remove(at);
    if q.is_empty() {
        map.remove(peer);
    }
    Some(item)
}

fn take_handoffs(agent: &str) -> Vec<PendingHandoff> {
    let mut map = match pending_handoffs().lock() {
        Ok(m) => m,
        Err(_) => return Vec::new(),
    };
    let Some(q) = map.get_mut(agent) else {
        return Vec::new();
    };
    let (held, free): (Vec<PendingHandoff>, Vec<PendingHandoff>) = std::mem::take(q)
        .into_iter()
        .partition(|h| h.held.is_some());
    *q = held;
    if q.is_empty() {
        map.remove(agent);
    }
    drop(map);
    // Taken notes are in the prompt now, and the turn's record keeps that.
    if free.iter().any(|h| h.fyi) {
        save_fyis(agent);
    }
    free
}

/// A tell from `from` is on its way to `peer`, as row `tell`. The reply it
/// takes the place of waits for it, so nothing ahead of it carries the reply.
fn hold_handoff(peer: &str, from: &str, tell: &str) {
    if let Ok(mut map) = pending_handoffs().lock() {
        let held = map
            .get_mut(peer)
            .and_then(|q| {
                q.iter_mut()
                    .find(|h| h.from == from && h.held.is_none() && !h.fyi)
            });
        if let Some(h) = held {
            h.held = Some(tell.to_string());
        }
    }
}

/// The tell `tell` reached `peer`, or never will. Of the tell and the reply it
/// holds, the one `peer` does not hear goes, row and all: the reply when the
/// tell went out, or the tell's row when it did not, and the reply waits for
/// the next prompt. Both in the chat showed one answer twice.
fn settle_handoff(peer: &str, tell: &str, reached: bool) {
    let gone = {
        let Ok(mut map) = pending_handoffs().lock() else {
            return;
        };
        let Some(q) = map.get_mut(peer) else {
            return;
        };
        let Some(at) = q.iter().position(|h| h.held.as_deref() == Some(tell)) else {
            return;
        };
        if reached {
            let h = q.remove(at);
            if q.is_empty() {
                map.remove(peer);
            }
            h.row
        } else {
            q[at].held = None;
            Some(tell.to_string())
        }
    };
    if let Some(row) = gone {
        crate::transcript::remove_row(peer, &row);
        // The row is gone. Leaving its tell or parked id in the waits file
        // is how unpaired entries survive a restart.
        forget_wait(peer, &row);
    }
}

fn restore_handoffs(agent: &str, mut items: Vec<PendingHandoff>) {
    if items.is_empty() {
        return;
    }
    let notes = items.iter().any(|h| h.fyi);
    if let Ok(mut map) = pending_handoffs().lock() {
        let q = map.entry(agent.to_string()).or_default();
        // A peer that sealed a new reply while the delivery was in flight
        // already replaced its entry. Keeping both would put the superseded
        // text first and spend one of the three kept slots on it.
        items.retain(|old| old.fyi || !q.iter().any(|new| !new.fyi && new.from == old.from));
        items.append(q);
        *q = items;
    }
    if notes {
        save_fyis(agent);
    }
}

fn flush_handoffs(agent: &str, prompt: &str) -> String {
    let items = take_handoffs(agent);
    if items.is_empty() {
        return prompt.to_string();
    }
    crate::protocol::attach_after_marker(prompt, &render_handoffs(&items))
}

fn render_handoffs(items: &[PendingHandoff]) -> String {
    // Notes are each read; only replies are cut to the newest few.
    let (fyis, items): (Vec<&PendingHandoff>, Vec<&PendingHandoff>) =
        items.iter().partition(|h| h.fyi);
    let mut out = String::new();
    for h in fyis {
        out.push_str(&crate::protocol::fyi_envelope(&h.from, &h.text));
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    let items = items.as_slice();
    let omitted = items.len().saturating_sub(MAX_PENDING_HANDOFFS);
    let keep = if items.len() > MAX_PENDING_HANDOFFS {
        &items[items.len() - MAX_PENDING_HANDOFFS..]
    } else {
        items
    };
    if omitted > 0 {
        let noun = if omitted == 1 { "reply" } else { "replies" };
        out.push_str(&crate::protocol::system_envelope(&format!(
            "{omitted} earlier {noun} omitted"
        )));
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    for h in keep {
        out.push_str(&reply_block(&h.from, &h.text, false));
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

/// What the teammate that sent a reply is doing now, as one line for the bot
/// that reads the reply. A report may end on "next I will…" while the bot
/// that wrote it has stopped; this says which is true. None for a bot on
/// another PC, whose state is not known here.
///
/// `turn_end`: read as the sender's turn ends. Its status may still say
/// working for that turn then, so only the work it left running counts.
fn teammate_state(id: &str, turn_end: bool) -> Option<String> {
    if !known_agent(id) || crate::remote::split_id(id).is_some() {
        return None;
    }
    let name = agent_config(id)
        .map(|cfg| cfg.display_name().to_string())
        .unwrap_or_else(|| id.to_string());
    let watch: Vec<String> = match agents().lock().ok().and_then(|map| map.get(id).cloned()) {
        Some(LiveAgent::Headless(session)) => headless::running_work(&session),
        _ => Vec::new(),
    }
    .into_iter()
    .map(|w| w.what)
    .collect();
    let line = if !watch.is_empty() {
        let n = watch.len();
        let tasks = if n == 1 { "task" } else { "tasks" };
        format!(
            "{name} is waiting on {n} background {tasks} it started ({}). Its result comes back to you when they finish.",
            watch.join("; ")
        )
    } else {
        match live_status(id) {
            Ok(AgentStatus::Blocked) => {
                format!("{name} is waiting for the user to allow or deny an action.")
            }
            Ok(AgentStatus::Working) if !turn_end => format!("{name} is working on a turn now."),
            _ => format!(
                "{name} is idle after this reply: no turn and no background work is running, so nothing goes on unless someone tells it to."
            ),
        }
    };
    Some(format!("[crew] {line}"))
}

/// A reply as the bot that asked reads it, with what its sender is doing.
fn with_state(from: &str, envelope: String, turn_end: bool) -> String {
    match teammate_state(from, turn_end) {
        Some(line) => format!("{envelope}\n{line}"),
        None => envelope,
    }
}

/// `id` still has background work running (a watch, a subagent). What it says
/// now is a progress report: the result comes when that work ends. A bot on
/// another PC is not known here, so what it says is a result.
fn working_in_background(id: &str) -> bool {
    if !known_agent(id) || crate::remote::split_id(id).is_some() {
        return false;
    }
    match agents().lock().ok().and_then(|map| map.get(id).cloned()) {
        Some(LiveAgent::Headless(session)) => !headless::running_work(&session).is_empty(),
        _ => false,
    }
}

/// A reply as the bot that asked reads it: a handoff, or a progress report
/// when its sender left background work running, with what the sender is
/// doing now.
fn reply_block(from: &str, text: &str, turn_end: bool) -> String {
    let envelope = if working_in_background(from) {
        crate::protocol::progress_envelope(from, text)
    } else {
        crate::protocol::handoff_envelope(from, text)
    };
    with_state(from, envelope, turn_end)
}

/// Progress reports to one asker from one bot come this far apart at most:
/// a bot that reports again sooner leaves it for the asker's next prompt.
const PROGRESS_GAP: Duration = Duration::from_secs(60);

fn progress_sent() -> &'static Mutex<HashMap<(String, String), Instant>> {
    static SENT: OnceLock<Mutex<HashMap<(String, String), Instant>>> = OnceLock::new();
    SENT.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Whether a progress report from `from` may wake `asker` now. When it may,
/// the time is kept, so the next one waits out the gap.
fn progress_may_wake(asker: &str, from: &str) -> bool {
    let Ok(mut sent) = progress_sent().lock() else {
        return true;
    };
    let key = (asker.to_string(), from.to_string());
    let now = Instant::now();
    if sent.get(&key).is_some_and(|at| now.duration_since(*at) < PROGRESS_GAP) {
        return false;
    }
    sent.insert(key, now);
    true
}

fn origins() -> &'static Mutex<HashMap<String, TurnOrigin>> {
    ORIGINS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn set_origin(id: &str, origin: TurnOrigin) {
    if let Ok(mut map) = origins().lock() {
        map.insert(id.to_string(), origin);
    }
}

fn get_origin(id: &str) -> Option<TurnOrigin> {
    origins().lock().ok()?.get(id).cloned()
}

fn take_origin(id: &str) -> Option<TurnOrigin> {
    origins().lock().ok()?.remove(id)
}

pub fn events() -> &'static broadcast::Sender<Event> {
    EVENTS.get_or_init(|| {
        let (tx, _rx) = broadcast::channel(256);
        tx
    })
}

fn agents() -> &'static Mutex<HashMap<String, LiveAgent>> {
    AGENTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn configs() -> &'static Mutex<HashMap<String, AgentConfig>> {
    CONFIGS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn inbox() -> &'static Mutex<HashMap<String, VecDeque<PendingDelivery>>> {
    INBOX.get_or_init(|| Mutex::new(HashMap::new()))
}

fn clear_inbox(id: &str) {
    if let Ok(mut map) = inbox().lock() {
        map.remove(id);
    }
}

/// Bots being removed. From the moment a removal starts, a tell to the bot
/// is refused: one let in then would be said "sent" and go nowhere.
fn closing() -> &'static Mutex<HashSet<String>> {
    static CLOSING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    CLOSING.get_or_init(|| Mutex::new(HashSet::new()))
}

fn is_closing(id: &str) -> bool {
    closing().lock().is_ok_and(|set| set.contains(id))
}

fn closing_error(id: &str) -> anyhow::Error {
    anyhow::anyhow!("{id} is being removed, so this was not sent")
}

/// A removal under way, marked inside the inbox lock so nothing is queued
/// for the bot after it; the mark goes when it is dropped.
struct Closing(String);

impl Closing {
    /// None when a removal of `id` is under way already: one at a time, so
    /// two do not both keep (and clear) its chat, and the first to end does
    /// not take the mark from the other.
    fn mark(id: &str) -> Option<Closing> {
        let _inbox = inbox().lock().unwrap_or_else(|e| e.into_inner());
        let mut set = closing().lock().unwrap_or_else(|e| e.into_inner());
        set.insert(id.to_string()).then(|| Closing(id.to_string()))
    }
}

/// Bots held as a removal holds them while something else that could clash
/// with one runs (a reset, a group put away). Let go of, each takes lines
/// again and one whose start was refused meanwhile starts.
struct HeldBots(Vec<Closing>);

impl HeldBots {
    fn all<'a>(ids: impl IntoIterator<Item = &'a str>) -> anyhow::Result<HeldBots> {
        let mut held = HeldBots(Vec::new());
        for id in ids {
            let closing = Closing::mark(id).ok_or_else(|| already_closing(id))?;
            held.0.push(closing);
        }
        Ok(held)
    }
}

impl Drop for HeldBots {
    fn drop(&mut self) {
        for closing in std::mem::take(&mut self.0) {
            unmark_and_pump(closing);
        }
    }
}

fn already_closing(id: &str) -> anyhow::Error {
    anyhow::anyhow!("{id} is being removed already")
}

impl Drop for Closing {
    fn drop(&mut self) {
        if let Ok(mut set) = closing().lock() {
            set.remove(&self.0);
        }
    }
}

fn prompts() -> &'static Mutex<HashMap<String, Vec<PendingDelivery>>> {
    PROMPTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn one_prompt(
    text: &str,
    newline: bool,
    msg_id: Option<&str>,
    joins: bool,
    origin: &TurnOrigin,
    then: &VecDeque<SerialJob>,
) -> Vec<PendingDelivery> {
    vec![PendingDelivery {
        text: text.to_string(),
        newline,
        msg_id: msg_id.map(str::to_string),
        joins,
        origin: origin.clone(),
        then: then.clone(),
        parked: false,
    }]
}

/// `true` when `prompt` is what a later silent stop should put back.
fn remember_prompt(id: &str, prompt: Vec<PendingDelivery>) -> bool {
    if prompt.is_empty() {
        return false;
    }
    let Some(session) = headless_of(id) else {
        return false;
    };
    let text = prompt
        .iter()
        .map(|item| item.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let msg_ids = prompt
        .iter()
        .filter_map(|item| item.msg_id.clone())
        .collect();
    if let Ok(mut map) = prompts().lock() {
        map.insert(id.to_string(), prompt);
    }
    headless::remember_inflight(
        &session,
        headless::InFlight {
            text,
            msg_ids,
            got_output: false,
            worked: false,
            serial: 0,
            resumed: false,
        },
    );
    true
}

pub(crate) fn forget_prompt(id: &str) {
    if let Ok(mut map) = prompts().lock() {
        map.remove(id);
    }
    if let Some(session) = headless_of(id) {
        headless::forget_inflight(&session);
    }
}

fn headless_of(id: &str) -> Option<Arc<HeadlessSession>> {
    match agents().lock().ok()?.get(id)? {
        LiveAgent::Headless(session) => Some(Arc::clone(session)),
        LiveAgent::Pty(_) => None,
    }
}

/// Put the prompt the CLI never answered at the front of the inbox, waiting.
/// On the daemon's way down it stays the turn in flight instead, which the
/// next daemon sends on: a line put back here would wait for the user.
pub(crate) fn requeue_unanswered(id: &str, flight: headless::InFlight) {
    requeue_unanswered_as(id, flight, true);
}

/// `requeue_unanswered`. Without `waiting`, its rows stay sent: the prompt is
/// going again now (a new session, a message that cut in), not waiting on the
/// user, and showing it "waiting" with its send and cancel buttons said the
/// line had not gone out.
pub(crate) fn requeue_unanswered_as(id: &str, flight: headless::InFlight, waiting: bool) {
    if is_cut_off(id) {
        return;
    }
    note_turn_over(id);
    let stored = prompts().lock().ok().and_then(|mut map| map.remove(id));
    let head = flight.text;
    let ids = flight.msg_ids;
    let prompt = match stored {
        Some(prompt) if !prompt.is_empty() => prompt,
        _ => vec![PendingDelivery {
            text: head,
            newline: true,
            msg_id: ids.first().cloned(),
            joins: true,
            origin: TurnOrigin::user(),
            then: VecDeque::new(),
            parked: false,
        }],
    };
    // `set_queued` takes the chat lock. The inbox is already held here, which
    // is the same order `enqueue_delivery` uses.
    if let Ok(mut map) = inbox().lock() {
        let q = map.entry(id.to_string()).or_default();
        if waiting {
            for mid in &ids {
                crate::transcript::set_queued(id, mid, true);
            }
            for item in &prompt {
                if let Some(mid) = &item.msg_id {
                    crate::transcript::set_queued(id, mid, true);
                }
            }
        }
        for mut item in prompt.into_iter().rev() {
            item.parked = true;
            if let Some(mid) = &item.msg_id {
                if let Some(existing) = q
                    .iter_mut()
                    .find(|d| d.msg_id.as_deref() == Some(mid.as_str()))
                {
                    existing.parked = true;
                    continue;
                }
            }
            q.push_front(item);
        }
    }
    note_parked(id, parked_ids(id));
}

fn inbox_front_parked(id: &str) -> bool {
    inbox()
        .lock()
        .ok()
        .and_then(|map| map.get(id).and_then(|q| q.front().map(|item| item.parked)))
        .unwrap_or(false)
}

fn unpark_prefix(id: &str) {
    {
        let Ok(mut map) = inbox().lock() else {
            return;
        };
        let Some(q) = map.get_mut(id) else {
            return;
        };
        for item in q.iter_mut() {
            if !item.parked {
                break;
            }
            item.parked = false;
        }
    }
    note_parked(id, parked_ids(id));
}

fn enqueue_delivery(
    id: &str,
    text: &str,
    newline: bool,
    msg_id: Option<String>,
    joins: bool,
    origin: TurnOrigin,
    then: &mut VecDeque<SerialJob>,
) -> anyhow::Result<()> {
    let saved = {
        let mut map = inbox().lock().expect("inbox mutex");
        if is_closing(id) {
            return Err(closing_error(id));
        }
        let q = map.entry(id.to_string()).or_default();
        if q.len() >= MAX_INBOX {
            anyhow::bail!("agent {id} is busy (inbox full)");
        }
        // Marked before anyone can pop it. A turn that ends right after the push
        // starts it and clears the mark, and a mark set after that stayed up.
        if let Some(mid) = msg_id.as_deref() {
            crate::transcript::set_queued(id, mid, true);
        }
        let item = PendingDelivery {
            text: text.to_string(),
            newline,
            msg_id,
            joins,
            origin,
            then: std::mem::take(then),
            parked: false,
        };
        let saved = item.clone();
        q.push_back(item);
        saved
    };
    remember_tell(id, &saved);
    Ok(())
}

fn is_busy_err(err: &anyhow::Error) -> bool {
    err.to_string().contains("is working")
}

fn agent_busy(id: &str) -> anyhow::Result<bool> {
    Ok(live_status(id)? == AgentStatus::Working)
}

fn live_status(id: &str) -> anyhow::Result<AgentStatus> {
    let map = agents().lock().expect("agents mutex");
    let live = map.get(id).with_context(|| format!("unknown agent {id}"))?;
    match live {
        LiveAgent::Headless(session) => {
            let inner = session.inner.lock().expect("headless inner");
            if inner.turn_running() {
                Ok(AgentStatus::Working)
            } else {
                Ok(inner.status)
            }
        }
        LiveAgent::Pty(session) => {
            let inner = session.inner.lock().expect("pty inner");
            if inner.status == AgentStatus::Exited {
                anyhow::bail!("agent {id} has exited");
            }
            Ok(inner.status)
        }
    }
}

fn set_live_status(id: &str, status: AgentStatus) {
    let live = {
        let map = match agents().lock() {
            Ok(m) => m,
            Err(_) => return,
        };
        match map.get(id) {
            Some(LiveAgent::Headless(s)) => Some(s.clone()),
            _ => None,
        }
    };
    if let Some(session) = live {
        headless::set_status(&session, status);
    }
    emit_agent_frame(id);
}

/// The user's stop.
fn interrupt_turn(id: &str) -> anyhow::Result<()> {
    halt_turn(id, true)?;
    pump_inbox(id);
    Ok(())
}

/// `interrupt_turn` without starting what waits, for a steer that goes first.
/// `by_user`: the user stopped the turn, which closes its question cards. A
/// teammate's stop, or a message of the user's that cuts in, leaves them open.
fn halt_turn(id: &str, by_user: bool) -> anyhow::Result<()> {
    halt_turn_as(id, by_user, false).map(|_| ())
}

/// `halt_turn`. With `steer`, a prompt the CLI never answered goes back
/// parked with its rows still sent, for the message that cuts in to take
/// along (`headless::interrupt_to_steer`). True when one went back.
fn halt_turn_as(id: &str, by_user: bool, steer: bool) -> anyhow::Result<bool> {
    // The owner stopped a teammate's job: they hear it is over, and its
    // prompt does not come back parked at the front of the line. It was
    // theirs, not the owner's, to send again.
    if crate::remote::is_rep(id) && crate::remote::end_job(id, get_origin(id).as_ref(), "stopped") {
        forget_prompt(id);
    }
    // A stop ends the chain. The members still waiting must not answer it, and
    // the bot that asked is not woken with what was said before the stop.
    // Cleared before the prompt is put back, so the copy on those lines is
    // the one that runs when they eventually go out.
    clear_serial_after(id);
    take_wake(id);
    // Epoch is already moved. Failing to record the stop, or to take a lock,
    // must not keep the turn alive or panic out of the stop.
    let live = match agents().lock() {
        Ok(map) => map.get(id).cloned(),
        Err(_) => {
            finish_halted_turn(id, by_user);
            return Ok(false);
        }
    };
    let Some(live) = live else {
        finish_halted_turn(id, by_user);
        anyhow::bail!("unknown agent {id}");
    };
    let gave_back = match live {
        LiveAgent::Headless(session) if steer => headless::interrupt_to_steer(&session),
        LiveAgent::Headless(session) => {
            headless::interrupt(&session);
            false
        }
        LiveAgent::Pty(_) => false,
    };
    finish_halted_turn(id, by_user);
    sync_waiting();
    Ok(gave_back)
}

fn finish_halted_turn(id: &str, by_user: bool) {
    // Each step returns when its lock is unavailable. None of them adds a row,
    // and a miss does not undo the epoch bump above.
    crate::transcript::end_turn(id);
    if by_user {
        close_stopped_cards(id);
    } else {
        keep_cards(id);
    }
    crate::transcript::drop_pending_approval(id);
    emit_agent_frame(id);
}

/// The user's stop closes the bot's question cards. It hears so with its next
/// prompt: a message now would start the bot they just stopped.
fn close_stopped_cards(id: &str) {
    let open = crate::transcript::pending_choices(id);
    let what: Vec<String> = open.iter().map(card_name).collect();
    release_routed(&open, "interrupted");
    let closed = crate::transcript::close_pending_choices(id);
    fail_asks(&closed, "interrupted");
    if what.is_empty() {
        return;
    }
    let what = what.join(", ");
    let note = if paths::locale() == "ko" {
        format!("사용자가 턴을 멈춰서 질문 카드가 닫혔어요: {what}. 이 카드의 답은 오지 않아요. 이어서 할지는 사용자의 말을 따르세요.")
    } else {
        format!("The user stopped your turn, so your question card closed: {what}. No answer will come for it. Go by what the user says next.")
    };
    enqueue_fyi(id, "crew", &note, None);
}

/// The ids of the cards `id` has open: the ones in its chat that wait, and
/// the ones Crew asked for it that wait on its request.
fn open_card_ids(id: &str) -> Vec<String> {
    let mut ids: Vec<String> = crate::transcript::pending_choices(id).into_iter().map(|c| c.id).collect();
    for card in manage::open_cards(id) {
        if !ids.contains(&card) {
            ids.push(card);
        }
    }
    ids
}

/// The user sends a message while `crew ask` waits on a card: the command is
/// let go so the message gets read, the card stays open, and its answer comes
/// to the bot as a message of its own. Names the cards let go.
fn let_go_asks(id: &str) -> Vec<String> {
    crate::transcript::pending_choices(id)
        .iter()
        .filter(|card| !card.crew_only)
        .filter_map(|card| {
            let tx = take_ask(&card.id)?;
            let _ = tx.send(Event::Error {
                message: crate::client::ASK_PAST_MESSAGE.into(),
            });
            Some(card_name(card))
        })
        .collect()
}

/// A message that cuts in kills the waiting `crew ask` with its turn, so the
/// bot hears with that message that the card is still there.
fn note_cards_left_open(id: &str, what: &[String]) {
    if what.is_empty() {
        return;
    }
    let what = what.join(", ");
    let note = if paths::locale() == "ko" {
        format!("사용자가 메시지를 보내며 끊고 들어왔어요. 질문 카드는 그대로 열려 있어요: {what}. 답은 새 메시지로 와요. 같은 질문을 다시 묻지 말고, 카드가 닫혔다고 하지 마세요.")
    } else {
        format!("The user's message cut into your turn. Your question card is still open: {what}. Its answer comes to you as a new message. Do not ask it again, and do not say the card closed.")
    };
    enqueue_fyi(id, "crew", &note, None);
}

/// A turn cut by anyone but the user's stop keeps its cards. A command still waiting
/// on one lets go, since nothing reads it any more: the answer then goes to
/// the bot as a message.
fn keep_cards(id: &str) {
    for card in crate::transcript::pending_choices(id) {
        // Crew's own cards are waited on apart from their commands, below.
        if card.crew_only {
            continue;
        }
        if let Some(tx) = take_ask(&card.id) {
            let _ = tx.send(Event::Error {
                message: crate::client::ASK_STILL_OPEN.into(),
            });
        }
    }
    if let Ok(asks) = account_asks().lock() {
        asks.values().filter(|a| a.agent == id).for_each(|a| a.answer.let_go());
    }
    if let Ok(trusts) = fill_trusts().lock() {
        trusts.values().filter(|t| t.agent == id).for_each(|t| t.answer.let_go());
    }
}

fn unheard_line() -> &'static str {
    if crate::paths::locale() == "en" {
        "The bot did not respond."
    } else {
        "봇이 응답하지 않았어요."
    }
}

/// The first-output watch. The turn never spoke, so it ends like a stop and
/// the chat says why. The prompt stays parked.
pub(crate) fn halt_unheard(id: &str, flight: headless::InFlight) {
    let remote = unheard_remote_job(id);
    clear_serial_after(id);
    take_wake(id);
    if !remote {
        requeue_unanswered(id, flight);
    }
    // The turn went stale, so run_turn never marks it. A bot that never spoke failed.
    note_turn_failed(id, true);
    finish_halted_turn(id, false);
    crate::transcript::push_system(id, "crew", unheard_line(), None);
}

/// The first-output watch on a resumed turn. Its session is already dropped,
/// so the prompt goes back to the front ready to start again on a new one.
/// What waits on this turn keeps waiting: it is the same turn, sent again.
pub(crate) fn retry_unheard(id: &str, flight: headless::InFlight) {
    if !claim_silent_retry(id, &flight.msg_ids, &flight.text) {
        // This prompt was already sent again once. Park it. Do not send it
        // another time, and do not add a second copy of the line.
        park_unheard_again(id, flight);
        return;
    }
    send_again_on_new_session(id, flight, "did not answer in its last session");
}

/// The prompt goes back to the front, ready to start again on a new session.
/// The chat says nothing: the user sees the same turn go on. crew.log says why.
fn send_again_on_new_session(id: &str, flight: headless::InFlight, why: &str) {
    eprintln!("[crew] {id}: the CLI {why}, sending again in a new session");
    requeue_unanswered_as(id, flight, false);
    unpark_prefix(id);
    finish_halted_turn(id, false);
}

/// Whether a prompt whose session the CLI could not open may go again. Once
/// per prompt, counted with a hung resume's retry.
pub(crate) fn claim_lost_retry(id: &str, msg_ids: &[String], text: &str) -> bool {
    claim_silent_retry(id, msg_ids, text)
}

/// The CLI could not open the session the turn resumed, and the turn gave its
/// prompt back with the retry already claimed. The prompt goes back to the
/// front to start again on a new session. What waits on this turn keeps
/// waiting: it is the same turn, sent again.
pub(crate) fn retry_lost_session(id: &str, flight: headless::InFlight) {
    send_again_on_new_session(id, flight, "could not open its last session");
}

/// `agent`'s CLI and the command that runs it, for its login.
fn login_cli(agent: &str) -> anyhow::Result<(String, String)> {
    let cfg = agent_config(agent).ok_or_else(|| unknown_agent(agent))?;
    let program = cfg.binary_name();
    let cmd0 = cfg
        .cmd
        .iter()
        .find(|arg| crate::paths::program_stem(arg) == program)
        .cloned()
        .unwrap_or_else(|| program.clone());
    Ok((program, cmd0))
}

/// Whether `id`'s turns wait for its CLI's login: they do unless another AI
/// on its list is free to take them.
fn waits_for_login(id: &str) -> bool {
    let Some(cfg) = agent_config(id) else {
        return false;
    };
    if cfg.uses_pty() || cfg.key_name().is_some() || !crate::login::needed(&cfg.binary_name()) {
        return false;
    }
    !crate::fallback::candidates_for(&cfg)
        .iter()
        .any(|(c, fb)| crate::fallback::limited(&crate::fallback::slot_of(c, fb)).is_none())
}

/// The turn failed for its CLI's sign-in. Its prompt goes back to the front,
/// queued, and starts once the login worked (`resume_after_login`).
pub(crate) fn wait_for_login(id: &str, flight: headless::InFlight) {
    eprintln!("[crew] {id}: the CLI needs a login, the message waits");
    requeue_unanswered(id, flight);
    #[cfg(test)]
    run_parked_hook(id);
    unpark_prefix(id);
    finish_halted_turn(id, false);
}

/// The turn's end after `wait_for_login`. The login can finish while the
/// prompt was being put back: it was parked then, so `resume_after_login`
/// found it so and started nothing, and nothing else would until the user
/// wrote again. Called once the prompt is let go: if the CLI is signed in
/// by now, it starts.
pub(crate) fn resume_if_signed_in(id: &str) {
    if !waits_for_login(id) {
        pump_inbox_inner(id);
    }
}

#[cfg(test)]
type ParkedHook = Box<dyn FnOnce() + Send>;

/// What a test runs between `wait_for_login` parking the prompt and letting
/// it go: where a login that finishes at that moment lands.
#[cfg(test)]
fn parked_hooks() -> &'static Mutex<HashMap<String, ParkedHook>> {
    static HOOKS: OnceLock<Mutex<HashMap<String, ParkedHook>>> = OnceLock::new();
    HOOKS.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(test)]
fn run_parked_hook(id: &str) {
    let hook = parked_hooks().lock().ok().and_then(|mut map| map.remove(id));
    if let Some(hook) = hook {
        hook();
    }
}

/// `program` is signed in again: its bots start what waited.
pub(crate) fn resume_after_login(program: &str) {
    let ids: Vec<String> = configs()
        .lock()
        .map(|map| {
            map.values()
                .filter(|cfg| cfg.binary_name() == program)
                .map(|cfg| cfg.id.clone())
                .collect()
        })
        .unwrap_or_default();
    for id in ids {
        pump_inbox_inner(&id);
    }
}

/// The turn failed on a transient error with nothing said, and gave its
/// prompt back with the retry claimed. It goes again from the front, on the
/// same session. What waits on this turn keeps waiting: it is the same turn.
pub(crate) fn retry_failed_turn(id: &str, flight: headless::InFlight, error: &str) {
    // The chat says nothing: the user sees the same turn go on.
    eprintln!("[crew] {id}: the CLI hit an error that may pass, sending once more: {}", error_line(error));
    requeue_unanswered_as(id, flight, false);
    unpark_prefix(id);
    finish_halted_turn(id, false);
}

/// The one retry was used. Leave the prompt parked and say so once.
fn park_unheard_again(id: &str, flight: headless::InFlight) {
    let remote = unheard_remote_job(id);
    clear_serial_after(id);
    take_wake(id);
    if !remote {
        requeue_unanswered(id, flight);
    }
    note_turn_failed(id, true);
    finish_halted_turn(id, false);
    let line = unheard_line();
    let said = crate::transcript::any_row(id, |m| m.role == Role::System && m.text == line);
    if !said {
        crate::transcript::push_system(id, "crew", line, None);
    }
}

fn auto_approve_gate() -> &'static Mutex<()> {
    static GATE: OnceLock<Mutex<()>> = OnceLock::new();
    GATE.get_or_init(|| Mutex::new(()))
}

fn auto_approve_path() -> PathBuf {
    paths::home_dir().join("auto-approve.json")
}

fn read_auto_approve() -> HashSet<String> {
    fs::read_to_string(auto_approve_path())
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .unwrap_or_default()
        .into_iter()
        .collect()
}

fn write_auto_approve(ids: &HashSet<String>) -> anyhow::Result<()> {
    let mut list: Vec<_> = ids.iter().cloned().collect();
    list.sort();
    paths::ensure_home()?;
    let raw = serde_json::to_string(&list)? + "\n";
    paths::write_atomic(&auto_approve_path(), raw.as_bytes())?;
    Ok(())
}

fn agent_auto_approves(id: &str) -> bool {
    let _gate = auto_approve_gate()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    read_auto_approve().contains(id)
}

fn remember_auto_approve(id: &str) -> anyhow::Result<()> {
    let _gate = auto_approve_gate()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut ids = read_auto_approve();
    if !ids.insert(id.to_string()) {
        return Ok(());
    }
    write_auto_approve(&ids)
}

fn forget_auto_approve(id: &str) {
    let _gate = auto_approve_gate()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let mut ids = read_auto_approve();
    if !ids.remove(id) {
        return;
    }
    let _ = write_auto_approve(&ids);
}

fn approve_agent(id: &str, allow: bool, always: bool) -> anyhow::Result<()> {
    let Some(msg) = crate::transcript::pending_approval(id) else {
        anyhow::bail!("no pending approval");
    };
    if allow && always {
        remember_auto_approve(id)?;
    }
    let state = if allow {
        crate::protocol::ApprovalState::Allowed
    } else {
        crate::protocol::ApprovalState::Denied
    };
    crate::transcript::set_approval(id, &msg.id, state);
    set_live_status(id, AgentStatus::Idle);
    if allow {
        let origin = get_origin(id).unwrap_or_else(TurnOrigin::user);
        // What waited on the blocked turn waits on the turn that goes on, even
        // when that one has to queue behind the CLI's exit.
        let mut then = take_followers(id);
        if let Err(err) = submit_delivery_then(
            id,
            "User allowed this action. Continue.",
            true,
            None,
            false,
            origin,
            &mut then,
        ) {
            release(then);
            pump_inbox(id);
            return Err(err);
        }
    } else {
        pump_inbox(id);
    }
    Ok(())
}

fn ask_waiters() -> &'static Mutex<HashMap<String, oneshot::Sender<Event>>> {
    static WAITERS: OnceLock<Mutex<HashMap<String, oneshot::Sender<Event>>>> = OnceLock::new();
    WAITERS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn fail_asks(ids: &[String], message: &str) {
    let mut map = match ask_waiters().lock() {
        Ok(m) => m,
        Err(_) => return,
    };
    for id in ids {
        if let Some(tx) = map.remove(id) {
            let _ = tx.send(Event::Error {
                message: message.to_string(),
            });
        }
    }
}

fn take_ask(choice_id: &str) -> Option<oneshot::Sender<Event>> {
    ask_waiters().lock().ok()?.remove(choice_id)
}

fn has_ask(choice_id: &str) -> bool {
    ask_waiters().lock().is_ok_and(|map| map.contains_key(choice_id))
}

/// `crew ask` left before an answer: the card stays open, and its answer will
/// go to the bot as a message. One that took the waiter just as it left is
/// already in `rx`; closing first makes any later one find no waiter.
fn ask_left(agent: &str, choice_id: &str, mut rx: oneshot::Receiver<Event>) {
    drop_ask(choice_id);
    rx.close();
    if let Ok(ev) = rx.try_recv() {
        late_answer(agent, choice_id, ev);
    }
}

/// An answer whose `crew ask` had already gone: it goes on to the bot as a
/// message, masked and marked as the card's answer, as one with no waiter
/// does. So does the user closing the card, which cancels what it asked.
fn late_answer(agent: &str, choice_id: &str, ev: Event) {
    let row = || {
        crate::transcript::find_last(agent, |m| {
            m.choice.as_ref().is_some_and(|c| c.id == choice_id).then(|| m.clone())
        })
    };
    let card = || row().and_then(|m| m.choice);
    let closed = matches!(&ev, Event::Error { .. }) && card().is_some_and(|c| c.closed_by_user);
    let (shown, text) = match ev {
        Event::Answered { text } => {
            let shown = card().map(|c| crate::choice::format_answer_masked(&c)).unwrap_or_else(|| text.clone());
            (shown, text)
        }
        Event::Error { message } if closed => {
            let text = format!("[crew] {message}");
            if let Some(row) = card().and_then(|c| c.close_row) {
                if let Err(err) = send_noted(agent, &row, &message, &text) {
                    eprintln!("[crew] late answer {agent}: {err:#}");
                }
                return;
            }
            (message, text)
        }
        _ => return,
    };
    let sent = match card() {
        Some(card) => send_card_answer(agent, &card, &shown, &text),
        None => send_answer(agent, &shown, &text),
    };
    if let Err(err) = sent {
        eprintln!("[crew] late answer {agent}: {err:#}");
    } else if closed {
        if let Some((id, mut card)) = row().and_then(|m| Some((m.id, *m.choice?))) {
            card.close_row = last_answer_row(agent);
            crate::transcript::set_choice(agent, &id, card);
        }
    }
}

/// The answer line last put in `agent`'s chat.
fn last_answer_row(agent: &str) -> Option<String> {
    crate::transcript::find_last(agent, |m| m.answer.then(|| m.id.clone()))
}

/// A card's title, or its first question.
fn card_name(card: &crate::protocol::ChoiceCard) -> String {
    card.title
        .clone()
        .or_else(|| card.questions.first().map(|q| q.question.clone()))
        .unwrap_or_default()
}

/// Sends the bot `text` as the user's line `row`, already in the chat with the
/// words they left on a card. `shown` stands in when the row is gone.
fn send_noted(agent: &str, row: &str, shown: &str, text: &str) -> anyhow::Result<()> {
    send_user_line(agent, shown, text, false, false, Some(row))
}

/// What a bot is told when the user closes its card: what it asked about is
/// cancelled. With `note`, the words they left on closing it, that those are
/// what to go by.
fn closed_line(card: &crate::protocol::ChoiceCard, note: &str) -> String {
    let what = card_name(card);
    if !note.is_empty() {
        return if paths::locale() == "ko" {
            format!("사용자가 '{what}' 카드를 닫고 이렇게 말했어요:\n{note}\n이 카드의 질문은 다시 묻지 말고, 이 말에 따라 진행하세요.")
        } else {
            format!("The user closed the card \"{what}\" and said:\n{note}\nDo not ask that card's question again; go by what they said.")
        };
    }
    if paths::locale() == "ko" {
        format!("사용자가 카드를 닫았어요: {what}. 이 일은 취소로 받아들이고 진행하지 마세요. 다시 묻지도 마세요.")
    } else {
        format!("The user closed the card: {what}. Take that as cancelling what it asked about: do not go on with it, and do not ask again.")
    }
}

/// `closed_line` for a secret card.
fn secret_closed_line(card: &crate::protocol::SecretCard, note: &str) -> String {
    let names: Vec<&str> = card.fields.iter().map(|f| f.name.as_str()).chain(card.user.as_deref()).collect();
    let ko = paths::locale() == "ko";
    let names = names.join(if ko { ", " } else { " and " });
    match (ko, note.is_empty()) {
        (true, false) => format!(
            "사용자가 {names} 카드를 입력하지 않고 닫고 이렇게 말했어요:\n{note}\n이 카드는 다시 요청하지 말고, 이 말에 따라 진행하세요."
        ),
        (false, false) => format!(
            "The user closed the card for {names} without entering it and said:\n{note}\nDo not request it again; go by what they said."
        ),
        (true, true) => format!(
            "사용자가 {names} 카드를 입력하지 않고 닫았어요. 이 일은 취소로 받아들이고 진행하지 마세요. 다시 요청하지도 마세요."
        ),
        (false, true) => format!(
            "The user closed the card for {names} without entering it. Take that as cancelling what it was for: do not go on with it, and do not ask again."
        ),
    }
}

/// The message that tells `agent` of the card close line `row` carries, with
/// `words` left on it. `None` for a line that carries none.
fn close_notice(agent: &str, row: &str, words: &str) -> Option<String> {
    let line = crate::transcript::find_last(agent, |m| {
        if let Some(card) = m.choice.as_ref().filter(|c| c.close_row.as_deref() == Some(row)) {
            return Some(closed_line(card, words));
        }
        let card = m.secret.as_ref().filter(|c| c.close_row.as_deref() == Some(row))?;
        Some(secret_closed_line(card, words))
    })?;
    Some(format!("[crew] {line}"))
}

/// What a bot asked for with `crew secret request`.
struct SecretAsk {
    names: Vec<String>,
    abouts: Vec<String>,
    user: Option<String>,
    domains: Vec<String>,
    scope: Option<String>,
    /// A new login, whatever accounts the site has already.
    new: bool,
}

/// What the user typed into a secret card.
struct SecretTyped {
    values: Vec<crate::protocol::SecretValue>,
    user_value: Option<crate::protocol::SecretValue>,
    scope: String,
    storage: String,
    keychain: bool,
    domains: Vec<Vec<String>>,
    /// Words left on closing the card.
    note: String,
}

enum SecretStart {
    /// Saved already: the line for the bot.
    Ready(String),
    /// The card is up; its answer comes on this.
    Opened(String, oneshot::Receiver<Event>),
}

pub(crate) fn secret_group(agent: &str) -> Option<String> {
    crate::groups::folder_of(agent).map(|g| g.id)
}

fn parse_scope_key(key: &str) -> anyhow::Result<crate::secrets::Scope> {
    crate::secrets::Scope::parse_key(key).with_context(|| format!("no such scope {key:?}: bot/<id>, group/<id>, or all"))
}

/// What the bot reads once a login is there: the site, and the names it uses
/// it by. Never a value.
fn login_ready_line(site: &str, user: &str, pass: &str, info: &crate::secrets::SecretInfo) -> String {
    format!(
        "ok {site} login ready as {user} and {pass} ({}). You never get the values: sign in with crew secret fill --with {pass} --url <sign-in page>, or use them with crew secret git --with {pass}.",
        secret_terms(info)
    )
}
fn secret_terms(info: &crate::secrets::SecretInfo) -> String {
    use crate::secrets::{Scope, Storage};
    let scope = match &info.scope {
        Scope::Bot(_) => "this bot".to_string(),
        Scope::Group(g) => format!("group {g}"),
        Scope::All => "every bot".to_string(),
    };
    let kept = match info.storage {
        Storage::Memory => "for this turn only",
        Storage::Saved => "kept until deleted",
    };
    format!("{scope}, {kept}")
}

/// What the bot reads once its secrets are there. Never a value.
fn secret_ready_line(names: &[String], info: &crate::secrets::SecretInfo) -> String {
    format!(
        "ok {} ready ({}). You never get the values: use them by name with crew secret curl or crew secret git.",
        names.join(" and "),
        secret_terms(info)
    )
}

fn start_secret(call: &mut SecretCall, agent: &str, asked: SecretAsk) -> anyhow::Result<SecretStart> {
    use crate::secrets::{check_name, clean_domains, Scope};
    if !known_agent(agent) {
        anyhow::bail!("unknown agent {agent}");
    }
    if crate::remote::is_remote(agent) {
        anyhow::bail!("secrets stay on this Mac; a bot on another one cannot ask for them");
    }
    if asked.names.is_empty() {
        anyhow::bail!("name at least one secret, like GITHUB_PW");
    }
    let mut seen = HashSet::new();
    for name in asked.names.iter().chain(asked.user.iter()) {
        check_name(name)?;
        if !seen.insert(name.clone()) {
            anyhow::bail!("{name} is asked for twice");
        }
    }
    if asked.user.is_some() && asked.names.len() > 1 {
        anyhow::bail!("--user goes with one name: the password");
    }
    if asked.user.is_some() && asked.domains.is_empty() {
        anyhow::bail!("a login needs its site: --domain github.com");
    }
    if asked.abouts.len() > asked.names.len() {
        anyhow::bail!("more --about than names");
    }
    let domains = clean_domains(&asked.domains)?;
    let group = secret_group(agent);
    let scope = asked.scope.unwrap_or_else(|| "bot".into());
    Scope::for_agent(&scope, agent, group.as_deref())?;
    let visible = crate::secrets::read_store(|s| s.visible(agent, group.as_deref()));
    let all: Vec<String> = asked.names.iter().chain(asked.user.iter()).cloned().collect();
    let found: Vec<&crate::secrets::SecretInfo> = all
        .iter()
        .filter_map(|n| visible.iter().find(|i| &i.name == n))
        .collect();
    if found.len() == all.len() {
        return Ok(SecretStart::Ready(match &asked.user {
            Some(user) => login_ready_line(&domains[0], user, &asked.names[0], found[0]),
            None => secret_ready_line(&all, found[0]),
        }));
    }
    // A login for a site the bot already has several accounts on: the user
    // says which one, or that this is a new one.
    if asked.user.is_some() && !asked.new {
        let host = domains[0].as_str();
        let accounts = accounts_for(agent, host);
        if accounts.len() > 1 {
            let until = Instant::now() + card_wait();
            if let Some(a) = pick_account(agent, "request", host, None, &accounts, true, until, call)? {
                let visible = crate::secrets::read_store(|s| s.visible(agent, group.as_deref()));
                let info = visible.iter().find(|i| i.name == a.pass_name).context("the picked account is gone")?;
                return Ok(SecretStart::Ready(login_ready_line(host, &a.user_name, &a.pass_name, info)));
            }
        }
    }
    let fields = asked
        .names
        .iter()
        .enumerate()
        .map(|(i, name)| crate::protocol::SecretField {
            name: name.clone(),
            about: asked
                .abouts
                .get(i)
                .map(|a| a.trim().to_string())
                .filter(|a| !a.is_empty()),
            domains: domains.clone(),
        })
        .collect();
    let card = crate::protocol::SecretCard {
        id: String::new(),
        fields,
        login: asked.user.is_some(),
        user: asked.user,
        scope,
        group,
        storage: "memory".into(),
        keychain: false,
        state: crate::protocol::SecretCardState::Pending,
        short: Vec::new(),
        close_row: None,
    };
    let msg = crate::transcript::attach_secret(agent, card);
    let Some(card) = msg.secret else {
        anyhow::bail!("failed to open the secret card");
    };
    let (tx, rx) = oneshot::channel();
    let mut waiters = ask_waiters().lock().expect("ask waiters");
    if let Some(previous) = waiters.insert(card.id.clone(), tx) {
        waiters.insert(card.id.clone(), previous);
        anyhow::bail!("this secret card is already waiting for the user");
    }
    Ok(SecretStart::Opened(card.id, rx))
}

fn answer_secret(agent: &str, message_id: &str, typed: SecretTyped, closed: bool) -> anyhow::Result<()> {
    use crate::protocol::SecretCardState;
    use crate::secrets::{clean_domains, now_ms, NewAccount, NewSecret, Scope, Storage};
    let Some(mut card) = crate::transcript::secret_by_message(agent, message_id).and_then(|m| m.secret.map(|c| *c)) else {
        anyhow::bail!("no secret card on that message");
    };
    if card.state != SecretCardState::Pending {
        anyhow::bail!("that secret card is already done");
    }
    let names: Vec<String> = card.fields.iter().map(|f| f.name.clone()).chain(card.user.clone()).collect();
    if closed {
        card.state = SecretCardState::Closed;
        let note = typed.note.trim();
        card.close_row = (!note.is_empty()).then(|| crate::transcript::push_user(agent, "user", note).id);
        crate::transcript::set_secret(agent, message_id, card.clone());
        let line = secret_closed_line(&card, note);
        if let Some(tx) = take_ask(&card.id) {
            if tx.send(Event::Error { message: line.clone() }).is_ok() {
                return Ok(());
            }
        }
        if let Some(row) = &card.close_row {
            return send_noted(agent, row, &line, &format!("[crew] {line}"));
        }
        send_answer(agent, &line, &line)?;
        card.close_row = last_answer_row(agent);
        crate::transcript::set_secret(agent, message_id, card);
        return Ok(());
    }
    if typed.values.len() != card.fields.len() {
        anyhow::bail!("the card has {} values; {} came", card.fields.len(), typed.values.len());
    }
    for (field, value) in card.fields.iter().zip(&typed.values) {
        if value.0.is_empty() {
            anyhow::bail!("{} is empty", field.name);
        }
    }
    let user_value = match (&card.user, typed.user_value) {
        (Some(_), Some(v)) if !v.0.trim().is_empty() => Some(v),
        (Some(user), _) => anyhow::bail!("{user} is empty"),
        (None, _) => None,
    };
    let storage = Storage::parse(&typed.storage)?;
    let group = secret_group(agent);
    // A one-off is the asking bot's, in memory, for this turn.
    let (scope_kind, scope, keychain) = match storage {
        Storage::Memory => ("bot".to_string(), Scope::Bot(agent.into()), false),
        Storage::Saved => {
            let kind = if typed.scope.is_empty() { card.scope.clone() } else { typed.scope };
            let scope = Scope::for_agent(&kind, agent, group.as_deref())?;
            (kind, scope, typed.keychain)
        }
    };
    let mut domains = Vec::new();
    for (i, field) in card.fields.iter().enumerate() {
        domains.push(match typed.domains.get(i) {
            Some(d) => clean_domains(d)?,
            None => field.domains.clone(),
        });
    }
    let now = now_ms();
    let infos = crate::secrets::with_store(|s, v| {
        let mut infos = Vec::new();
        let mut values = typed.values.into_iter();
        for (i, field) in card.fields.iter().enumerate() {
            let value = values.next().expect("checked above").0;
            match (&card.user, &user_value) {
                // An id and a password under a site: one account.
                (Some(user_name), Some(user)) if !domains[i].is_empty() => {
                    s.put_account(
                        NewAccount {
                            domains: domains[i].clone(),
                            about: field.about.clone(),
                            scope: scope.clone(),
                            storage,
                            keychain,
                            user_name: Some(user_name.clone()),
                            user: user.0.to_string(),
                            pass_name: Some(field.name.clone()),
                            pass: Some(value),
                            agent: Some(agent.into()),
                        },
                        None,
                        now,
                        v,
                    )?;
                }
                (user_name, user) => {
                    let shared = |name: String, value, shown| NewSecret {
                        name,
                        about: field.about.clone(),
                        scope: scope.clone(),
                        storage,
                        keychain,
                        domains: domains[i].clone(),
                        value,
                        shown,
                        account: None,
                        agent: Some(agent.into()),
                    };
                    s.put(shared(field.name.clone(), value, false), now, v)?;
                    if let (Some(name), Some(user)) = (user_name, user) {
                        s.put(shared(name.clone(), user.0.clone(), true), now, v)?;
                    }
                }
            }
            let info = s
                .visible(agent, group.as_deref())
                .into_iter()
                .find(|i| i.name == field.name && i.scope == scope)
                .context("the secret was not saved")?;
            infos.push(info);
        }
        Ok(infos)
    })?;
    card.state = SecretCardState::Saved;
    card.scope = scope_kind;
    card.storage = storage.as_str().into();
    card.keychain = keychain;
    for (field, d) in card.fields.iter_mut().zip(domains) {
        field.domains = d;
    }
    card.short = infos.iter().filter(|i| i.short).map(|i| i.name.clone()).collect();
    crate::transcript::set_secret(agent, message_id, card.clone());
    // A login is said by its site and id; env values by their names.
    let login = card.login.then(|| {
        let site = card.fields.first().and_then(|f| f.domains.first().cloned()).unwrap_or_default();
        let user = infos
            .first()
            .and_then(|i| i.account.clone())
            .and_then(|_| crate::secrets::read_store(|s| s.all_accounts()).into_iter().find(|a| a.pass_name == card.fields[0].name && a.scope == scope))
            .map(|a| a.user);
        (site, user)
    });
    if storage == Storage::Saved {
        crate::transcript::push_secret_event(
            agent,
            crate::protocol::SecretEvent {
                kind: "saved".into(),
                names: if login.is_some() { Vec::new() } else { names.clone() },
                site: login.as_ref().map(|l| l.0.clone()),
                user: login.as_ref().and_then(|l| l.1.clone()),
                scope: Some(scope.key()),
                keychain,
                at: now,
                detail: None,
                masked: None,
                reason: None,
                reason_text: None,
                uses: Vec::new(),
            },
        );
    }
    let text = match (&login, &card.user) {
        (Some((site, _)), Some(user)) => login_ready_line(site, user, &card.fields[0].name, &infos[0]),
        _ => secret_ready_line(&names, &infos[0]),
    };
    let shown = match &login {
        Some((site, _)) => format!("🔒 {site}"),
        None => format!("🔒 {}", names.join(", ")),
    };
    if let Some(tx) = take_ask(&card.id) {
        if tx.send(Event::Answered { text: text.clone() }).is_ok() {
            return Ok(());
        }
    }
    send_answer(agent, &shown, &text)
}

/// A kept pick that stays on disk is only ignored; say so and go on.
fn drop_picks(done: anyhow::Result<()>) {
    if let Err(err) = done {
        eprintln!("[crew] account picks: {err:#}");
    }
}

fn secret_list(agent: Option<&str>) -> anyhow::Result<Event> {
    let group = agent.and_then(secret_group);
    let (secrets, accounts) = crate::secrets::read_store(|s| {
        let secrets = match agent {
            Some(a) => s.visible(a, group.as_deref()),
            None => s.all(),
        };
        let accounts = match agent {
            Some(_) => Vec::new(),
            None => s.accounts(),
        };
        (secrets, accounts)
    });
    let picks = match agent {
        Some(_) => Vec::new(),
        None => crate::account_pick::list(&accounts),
    };
    Ok(Event::Secrets { secrets, accounts, picks })
}

/// From a bot (`agent`): its own name, said in its chat. From Settings
/// (`scope`): exactly that one, not said in a chat.
fn secret_forget(name: &str, agent: Option<&str>, scope_key: Option<&str>) -> anyhow::Result<()> {
    let from_bot = scope_key.is_none();
    let scope = match (scope_key, agent) {
        (Some(key), _) => parse_scope_key(key)?,
        (None, Some(a)) => {
            let group = secret_group(a);
            crate::secrets::read_store(|s| s.visible(a, group.as_deref()))
                .into_iter()
                .find(|i| i.name == name)
                .map(|i| i.scope)
                .with_context(|| format!("no secret {name} for {a}"))?
        }
        (None, None) => anyhow::bail!("forget which one: give a scope or an agent"),
    };
    // A name of an account takes the account with it: half a login is none.
    let account = crate::secrets::read_store(|s| s.all_accounts())
        .into_iter()
        .find(|a| a.scope == scope && (a.pass_name == name || a.user_name == name));
    let gone = crate::secrets::with_store(|s, v| match &account {
        Some(a) => s.forget_account(&a.key, v),
        None => s.forget(&scope, name, v),
    })?;
    if !gone {
        anyhow::bail!("no secret {name} at {}", scope.key());
    }
    if let Some(a) = &account {
        drop_picks(crate::account_pick::forget_account(&a.key));
    }
    if let (true, Some(a)) = (from_bot, agent) {
        crate::transcript::push_secret_event(
            a,
            crate::protocol::SecretEvent {
                kind: "deleted".into(),
                names: if account.is_some() { Vec::new() } else { vec![name.to_string()] },
                site: account.as_ref().and_then(|acct| acct.domains.first().cloned()),
                user: account.as_ref().map(|acct| acct.user.clone()),
                scope: Some(scope.key()),
                keychain: false,
                at: crate::secrets::now_ms(),
                detail: None,
                masked: None,
                reason: None,
                reason_text: None,
                uses: Vec::new(),
            },
        );
    }
    Ok(())
}

fn secret_keychain(name: &str, scope: &str, on: bool) -> anyhow::Result<crate::secrets::SecretInfo> {
    let scope = parse_scope_key(scope)?;
    crate::secrets::with_store(|s, v| s.set_keychain(&scope, name, on, v))
}

/// Settings adds a kept secret, or writes over one. Without a value, the one
/// it has is kept.
fn secret_put(
    name: String,
    scope: &str,
    old_scope: Option<&str>,
    about: Option<String>,
    keychain: bool,
    domains: &[String],
    value: Option<crate::protocol::SecretValue>,
) -> anyhow::Result<crate::secrets::SecretInfo> {
    let scope = parse_scope_key(scope)?;
    let from = old_scope.map(parse_scope_key).transpose()?.filter(|o| *o != scope);
    let domains = crate::secrets::clean_domains(domains)?;
    let now = crate::secrets::now_ms();
    crate::secrets::with_store(|s, v| {
        let kept_at = from.clone().unwrap_or_else(|| scope.clone());
        let value = match value {
            Some(value) => value.0,
            None => s
                .value_at(&kept_at, &name)
                .with_context(|| format!("no secret {name} at {}; give its value", kept_at.key()))?,
        };
        if from.is_some() && s.value_at(&scope, &name).is_some() {
            anyhow::bail!("{name} is already kept at {}", scope.key());
        }
        if let Some(from) = &from {
            s.forget(from, &name, v)?;
        }
        s.put(
            crate::secrets::NewSecret {
                name,
                about,
                scope,
                storage: crate::secrets::Storage::Saved,
                keychain,
                domains,
                value,
                shown: false,
                account: None,
                agent: None,
            },
            now,
            v,
        )
    })
}

/// The `used` line of each bot's turn, by message id: a turn's uses fold
/// into one line.
fn use_rows() -> &'static Mutex<HashMap<String, String>> {
    static ROWS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    ROWS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Add a use to the turn's line, or start it. Returns where it is, to say
/// later how it went.
fn note_use(agent: &str, who: &SecretWho, line: crate::protocol::SecretUseLine) -> Option<(String, usize)> {
    let row = use_rows().lock().ok().and_then(|r| r.get(agent).cloned());
    if let Some(id) = row {
        let mut at = None;
        let same = crate::transcript::update_secret_event(agent, &id, |ev| {
            for n in &who.names {
                if !ev.names.contains(n) {
                    ev.names.push(n.clone());
                }
            }
            ev.uses.push(line.clone());
            ev.at = line.at;
            at = Some(ev.uses.len() - 1);
        });
        if same {
            return at.map(|i| (id, i));
        }
    }
    let msg = crate::transcript::push_secret_event(
        agent,
        crate::protocol::SecretEvent {
            kind: "used".into(),
            names: who.names.clone(),
            site: who.site.clone(),
            user: who.user.clone(),
            scope: None,
            keychain: false,
            at: line.at,
            detail: None,
            masked: None,
            reason: None,
            reason_text: None,
            uses: vec![line],
        },
    );
    if msg.id.is_empty() {
        return None;
    }
    if let Ok(mut rows) = use_rows().lock() {
        rows.insert(agent.to_string(), msg.id.clone());
    }
    Some((msg.id, 0))
}

/// How a use ended.
fn finish_use(agent: &str, at: Option<(String, usize)>, state: &str, note: Option<String>, masked: u32) {
    let Some((id, i)) = at else {
        return;
    };
    crate::transcript::update_secret_event(agent, &id, |ev| {
        if let Some(u) = ev.uses.get_mut(i) {
            u.state = state.into();
            u.note = note;
            u.masked = masked;
        }
        ev.masked = Some(ev.uses.iter().map(|u| u.masked).sum());
    });
}

/// How a chat line names what was used: env values by name, a login by its
/// site and id.
struct SecretWho {
    names: Vec<String>,
    site: Option<String>,
    user: Option<String>,
}

fn secret_who(agent: &str, group: Option<&str>, names: &[String]) -> SecretWho {
    let accounts = crate::secrets::read_store(|s| s.all_accounts());
    let visible = crate::secrets::read_store(|s| s.visible(agent, group));
    let mut who = SecretWho { names: Vec::new(), site: None, user: None };
    for n in names {
        let info = visible.iter().find(|i| &i.name == n);
        let acct = info
            .and_then(|i| i.account.as_ref().map(|a| (a, &i.scope)))
            .and_then(|(a, scope)| accounts.iter().find(|x| &x.pass_name == a && &x.scope == scope));
        match acct {
            Some(a) => {
                who.site = a.domains.first().cloned();
                who.user = Some(a.user.clone());
            }
            None => who.names.push(n.clone()),
        }
    }
    who
}

/// `crew secret curl` / `crew secret git`: check what the bot wrote, use the
/// values it names where their sites allow, and give back what came out,
/// masked. Said in the bot's chat as a use.
fn run_secret(
    call: &mut SecretCall,
    agent: &str,
    tool: &str,
    args: &[String],
    cwd: &str,
    with: Option<&str>,
    user: Option<&str>,
) -> anyhow::Result<Event> {
    use crate::secret_tools::{command_line, run_curl, run_git, CurlPlan, GitPlan, RUN_LIMIT};
    use crate::secrets::{domain_allowed, now_ms};
    if !known_agent(agent) {
        anyhow::bail!("unknown agent {agent}");
    }
    if tool == "fill" {
        return run_fill(call, agent, args, with, user);
    }
    let group = secret_group(agent);
    let visible = crate::secrets::read_store(|s| s.visible(agent, group.as_deref()));
    let info_of = |name: &str| {
        visible
            .iter()
            .find(|i| i.name == name)
            .cloned()
            .with_context(|| format!("no secret {name} for {agent}: ask for it with crew secret request {name}"))
    };
    let allowed = |name: &str, host: &str| -> anyhow::Result<()> {
        let info = info_of(name)?;
        if info.domains.is_empty() {
            anyhow::bail!("{name} has no site it may be used on; the user adds one in Settings");
        }
        if !domain_allowed(&info.domains, host) {
            anyhow::bail!(
                "{name} may be used on {} only, not {host}; the user can add {host} in Settings",
                info.domains.join(", ")
            );
        }
        Ok(())
    };
    let take = |name: &str, how: &str, host: &str| -> anyhow::Result<zeroize::Zeroizing<String>> {
        let now = now_ms();
        crate::secrets::with_store(|s, _| s.take_for_use(agent, group.as_deref(), name, how, Some(host), now))
            .map(|(_, v)| v)
    };
    let (at, ran) = match tool {
        "curl" => {
            let plan = CurlPlan::from_args(args)?;
            let names = plan.names();
            if names.is_empty() {
                anyhow::bail!("the command names no secret ({{{{NAME}}}}); run curl yourself");
            }
            for n in &names {
                allowed(n, &plan.host)?;
            }
            let mut values = HashMap::new();
            for n in &names {
                values.insert(n.clone(), take(n, "curl", &plan.host)?);
            }
            let who = secret_who(agent, group.as_deref(), &names);
            let url = args.iter().rev().find(|a| a.starts_with("http")).cloned().unwrap_or_else(|| plan.host.clone());
            let target = format!("curl {} {url}", plan.method);
            let at = note_use(agent, &who, use_line("curl", &target, &command_line("curl", args)));
            let value_of = |n: &str| values.get(n).cloned().with_context(|| format!("no secret {n}"));
            (at, run_curl(&plan, &value_of, RUN_LIMIT))
        }
        "git" => {
            let plan = GitPlan::from_args(args)?;
            let dir = if cwd.is_empty() { paths::home_dir() } else { PathBuf::from(cwd) };
            // Without `--with`, an account for the site the command talks to.
            let (pass_name, remote) = match with {
                Some(name) => (name.to_string(), None),
                None if user.is_some() => anyhow::bail!("--user goes with --with"),
                None => {
                    let host = plan.remote_host(&dir)?;
                    let command = Some(crate::secrets::redact(&command_line("git", args)).into_owned());
                    let picked = account_for(agent, "git", &host, command, Instant::now() + card_wait(), call)?;
                    (picked.pass_name, Some(host))
                }
            };
            let pass_name = pass_name.as_str();
            // The store as it is after the wait for the card.
            let visible = crate::secrets::read_store(|s| s.visible(agent, group.as_deref()));
            let info = visible
                .iter()
                .find(|i| i.name == pass_name)
                .cloned()
                .with_context(|| format!("no secret {pass_name} for {agent}: ask for it with crew secret request {pass_name}"))?;
            if info.domains.is_empty() {
                anyhow::bail!("{pass_name} has no site it may be used on; the user adds one in Settings");
            }
            let host = remote.unwrap_or_else(|| info.domains[0].clone());
            let account = crate::secrets::read_store(|s| s.all_accounts())
                .into_iter()
                .find(|a| a.pass_name == pass_name && a.scope == info.scope);
            let login = match (user, &account) {
                (Some(u), _) => {
                    allowed(u, &host)?;
                    take(u, "git", &host)?.to_string()
                }
                (None, Some(a)) => a.user.clone(),
                (None, None) => "x-access-token".into(),
            };
            let pass = take(pass_name, "git", &host)?;
            let mut names = vec![pass_name.to_string()];
            names.extend(user.map(str::to_string));
            let who = secret_who(agent, group.as_deref(), &names);
            let target = format!("git {} {host}", plan.sub);
            let at = note_use(agent, &who, use_line("git", &target, &command_line("git", args)));
            let ran = run_git(&plan, &dir, &info.domains, &login, &pass, RUN_LIMIT);
            (at, ran)
        }
        other => anyhow::bail!("crew secret runs curl and git, not {other}"),
    };
    match ran {
        Ok(ran) => {
            let (stdout, a) = crate::secrets::redact_counted(&String::from_utf8_lossy(&ran.stdout));
            let (stderr, b) = crate::secrets::redact_counted(&String::from_utf8_lossy(&ran.stderr));
            let state = if ran.code == 0 { "ok" } else { "failed" };
            let note = (ran.code != 0).then(|| {
                let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
                let last: String = last.chars().take(120).collect();
                if last.is_empty() {
                    format!("exit {}", ran.code)
                } else {
                    last
                }
            });
            finish_use(agent, at, state, note, (a + b) as u32);
            Ok(Event::SecretRan { code: ran.code, stdout, stderr })
        }
        Err(err) => {
            let message = crate::secrets::redact(&format!("{err:#}")).into_owned();
            finish_use(agent, at, "failed", Some(message.clone()), 0);
            anyhow::bail!(message)
        }
    }
}

/// How long a `crew secret` command waits on the cards Crew asks the user
/// itself (which account, which sign-in tools). That and the sign-in fit in
/// the client's wait for `SecretRun`.
const CARD_WAIT: Duration = Duration::from_secs(8 * 60);

fn card_wait() -> Duration {
    #[cfg(test)]
    {
        TEST_CARD_WAIT.with(|w| w.get())
    }
    #[cfg(not(test))]
    {
        CARD_WAIT
    }
}

#[cfg(test)]
thread_local! {
    static TEST_CARD_WAIT: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::from_secs(10)) };
}

/// How often a wait on a card looks whether its command is still there.
const LEFT_CHECK: Duration = Duration::from_millis(100);

/// What the user said on a card Crew asked itself, and the `crew secret`
/// calls that wait on it or have it.
struct CardAnswer<A> {
    state: Mutex<CardState<A>>,
    heard: std::sync::Condvar,
}

struct CardState<A> {
    answer: Option<A>,
    /// Commands waiting for the answer, or holding it and not yet done.
    holding: usize,
    /// Times the waiting commands were let go.
    let_go: u64,
    /// The user's answer as the bot's message (agent, card, event), until a
    /// command's output has brought it to the bot.
    untold: Option<(String, String, Event)>,
}

impl<A> CardState<A> {
    /// The message to send now: with no command left to bring the answer.
    fn owed(&mut self) -> Option<(String, String, Event)> {
        if self.holding == 0 {
            self.untold.take()
        } else {
            None
        }
    }
}

fn send_owed(owed: Option<(String, String, Event)>) {
    if let Some((agent, card_id, ev)) = owed {
        late_answer(&agent, &card_id, ev);
    }
}

impl<A> Default for CardAnswer<A> {
    fn default() -> Self {
        Self {
            state: Mutex::new(CardState {
                answer: None,
                holding: 0,
                let_go: 0,
                untold: None,
            }),
            heard: std::sync::Condvar::new(),
        }
    }
}

impl<A: Clone + Send + 'static> CardAnswer<A> {
    /// The answer, waited for until `until`, until `call`'s client is gone,
    /// or until let go. A command that gets it holds it in `call` until it is
    /// done.
    fn wait_until(self: &Arc<Self>, until: Instant, call: &mut SecretCall) -> Option<A> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.holding += 1;
        let turn = state.let_go;
        while state.answer.is_none() && !call.left() && state.let_go == turn {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = self
                .heard
                .wait_timeout(state, left.min(LEFT_CHECK))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        let answer = state.answer.clone().filter(|_| !call.left() && state.let_go == turn);
        drop(state);
        // Without an answer the hold is let go here.
        let hold = Hold { card: self.clone(), told: false };
        if answer.is_some() {
            call.held.push(hold);
        }
        answer
    }

    /// Ends the waits under way without an answer.
    fn let_go(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).let_go += 1;
        self.heard.notify_all();
    }

    fn give(&self, answer: A, message: Option<(String, String, Event)>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.answer = Some(answer);
        state.untold = message;
        let owed = state.owed();
        drop(state);
        self.heard.notify_all();
        send_owed(owed);
    }
}

trait Held: Send + Sync {
    fn release(&self, told: bool);
}

impl<A: Send> Held for CardAnswer<A> {
    fn release(&self, told: bool) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.holding -= 1;
        if told {
            state.untold = None;
        }
        let owed = state.owed();
        drop(state);
        send_owed(owed);
    }
}

/// One command's hold on a card's answer. Let go untold, with no other
/// holder, the answer goes to the bot as a message.
struct Hold {
    card: Arc<dyn Held>,
    told: bool,
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.card.release(self.told);
    }
}

/// A `crew secret` command the daemon runs for a bot: whether the process
/// that asked is gone (a bot's shell may give up on it first), and the card
/// answers it got.
#[derive(Default)]
struct SecretCall {
    left: Arc<AtomicBool>,
    held: Vec<Hold>,
}

impl SecretCall {
    fn left(&self) -> bool {
        self.left.load(Ordering::SeqCst)
    }

    /// The command's output reached the bot, so it knows what the user said.
    fn told(mut self) {
        for hold in &mut self.held {
            hold.told = true;
        }
    }
}

/// Waits for a card of Crew's own apart from the request that opened it, so
/// its answer counts however late it comes. `read` makes of it what the
/// waiting commands get, given the card when the user answered it (never a
/// bot). When no command's output brings the answer to the bot, it goes as a
/// message, so the bot knows to run the command again.
fn watch_card<A: Clone + Send + Sync + 'static>(
    agent: &str,
    card_id: String,
    rx: oneshot::Receiver<Event>,
    answer: Arc<CardAnswer<A>>,
    read: impl FnOnce(Option<crate::protocol::ChoiceCard>, &str) -> A + Send + 'static,
) {
    let agent = agent.to_string();
    std::thread::spawn(move || {
        let ev = rx.blocking_recv();
        let (card, said) = match &ev {
            Ok(Event::Answered { text }) => {
                let card = crate::transcript::choice_by_id(&card_id)
                    .map(|(_, _, card)| card)
                    .filter(|c| c.answered_by.is_none());
                (card, text.clone())
            }
            Ok(Event::Error { message }) => (None, message.clone()),
            _ => (None, "the card closed".into()),
        };
        // `late_answer` says only an answer, or a card the user closed.
        let message = ev.ok().map(|ev| (agent, card_id, ev));
        answer.give(read(card, &said), message);
    });
}

/// Which option the user picked on question `q` of `card`, when one.
fn picked_option(card: &crate::protocol::ChoiceCard, q: usize) -> Option<usize> {
    let q = card.questions.get(q)?;
    q.options.iter().position(|o| q.selected == [o.id.clone()])
}

/// Closes a card of Crew's own that no longer decides anything: what it asks
/// about changed, or it was asked before the daemon restarted.
fn close_crew_card(agent: &str, card_id: &str, reason: &str) {
    if crate::transcript::close_choice_by_bot(agent, card_id, reason).is_some() {
        if let Some(tx) = take_ask(card_id) {
            let _ = tx.send(Event::Error { message: reason.into() });
        }
    }
}

/// The question of the card that asks it, in each language: only the user
/// answers it, never a bot it is handed to.
const FILL_TRUST_QUESTIONS: [&str; 2] = ["이 도구로 로그인할까요?", "Sign in with these tools?"];

pub(crate) fn is_fill_trust_card(card: &crate::protocol::ChoiceCard) -> bool {
    card.questions
        .first()
        .is_some_and(|q| FILL_TRUST_QUESTIONS.contains(&q.question.trim()))
}

/// A card asking the user to let Crew sign in with `tools`, and its answer.
struct FillTrust {
    agent: String,
    tools: Vec<crate::secret_login::Tool>,
    /// `Ok(true)`: the user let Crew use them (and they are pinned). `Err`:
    /// the card closed, and why.
    answer: Arc<CardAnswer<Result<bool, String>>>,
}

/// Open tool cards, by card id.
fn fill_trusts() -> &'static Mutex<HashMap<String, Arc<FillTrust>>> {
    static TRUSTS: OnceLock<Mutex<HashMap<String, Arc<FillTrust>>>> = OnceLock::new();
    TRUSTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What the card shows of each tool: its role, path and hash, and whether
/// it is new or changed since the user last let Crew use it.
fn fill_trust_lines(tools: &[crate::secret_login::Tool], pinned: &[crate::secret_login::Tool], ko: bool) -> String {
    tools
        .iter()
        .map(|t| {
            let name = match (t.role.as_str(), ko) {
                ("node", _) => "node",
                ("playwright", _) => "Playwright",
                ("browser", true) => "브라우저",
                ("browser", false) => "Browser",
                (other, _) => other,
            };
            let was = pinned.iter().find(|p| p.role == t.role);
            let mark = match (was, ko) {
                (Some(p), _) if p == t => "",
                (Some(_), true) => " · 바뀜",
                (Some(_), false) => " · changed",
                (None, true) => " · 처음",
                (None, false) => " · new",
            };
            format!("- **{name}**{mark}: `{}`\n  sha256 `{}`", t.path.display(), t.hash)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The tool card for `tools` in `agent`'s chat: one already open for the
/// same tools, or a new one. An older one (other tools, or from before the
/// daemon restarted, with nobody waiting on it) is closed first.
fn fill_trust_card(
    agent: &str,
    host: &str,
    tools: &[crate::secret_login::Tool],
    pinned: &[crate::secret_login::Tool],
) -> anyhow::Result<Arc<FillTrust>> {
    let mut trusts = fill_trusts().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(open) = trusts.values().find(|t| t.agent == agent && t.tools == tools) {
        return Ok(open.clone());
    }
    for card in crate::transcript::pending_choices(agent) {
        if !is_fill_trust_card(&card) {
            continue;
        }
        close_crew_card(agent, &card.id, "the sign-in tools changed");
        trusts.remove(&card.id);
    }
    let ko = paths::locale() == "ko";
    let lines = fill_trust_lines(tools, pinned, ko);
    let (title, about, hint, options) = if ko {
        (
            "secret fill · 로그인 도구 확인",
            format!(
                "`crew secret fill`로 {host}에 로그인하려고 해요. Crew는 아이디와 비밀번호를 아래 프로그램에 넘겨요. 봇도 바꿀 수 있는 폴더에 있어서, 처음 쓰거나 바뀌었을 때 확인을 받아요."
            ),
            format!("{lines}\n\n직접 설치한 게 맞으면 믿고 쓰세요. 이 해시로 고정하고, 바뀌면 다시 물어요."),
            vec![
                "믿고 쓰기: 이 해시로 고정하고 로그인해요".to_string(),
                "쓰지 않기: 로그인하지 않아요".to_string(),
            ],
        )
    } else {
        (
            "secret fill · Sign-in tools",
            format!(
                "`crew secret fill` wants to sign in to {host}. Crew hands the id and password to the programs below. They are in folders a bot can change too, so Crew asks the first time and whenever one changes."
            ),
            format!("{lines}\n\nIf you installed these yourself, trust them. Crew pins these hashes and asks again if one changes."),
            vec![
                "Trust: pin these hashes and sign in".to_string(),
                "Don't: no sign-in".to_string(),
            ],
        )
    };
    let ask = AskQuestion {
        question: FILL_TRUST_QUESTIONS[usize::from(!ko)].to_string(),
        options,
        hint: Some(hint),
        ..Default::default()
    };
    let (card_id, rx) = start_card(agent, &[ask], Some(title.to_string()), Some(about), true, None, None)?;
    let trust = Arc::new(FillTrust {
        agent: agent.to_string(),
        tools: tools.to_vec(),
        answer: Arc::default(),
    });
    trusts.insert(card_id.clone(), trust.clone());
    drop(trusts);
    let tools = trust.tools.clone();
    watch_card(agent, card_id.clone(), rx, trust.answer.clone(), move |card, said| {
        // Picked by the user: the first option.
        let trusted = card.map(|c| {
            picked_option(&c, 0) == Some(0)
                && match crate::secret_login::pin_tools(&tools) {
                    Ok(()) => true,
                    Err(err) => {
                        eprintln!("[crew] secret fill tools: {err:#}");
                        false
                    }
                }
        });
        if let Ok(mut trusts) = fill_trusts().lock() {
            trusts.remove(&card_id);
        }
        trusted.ok_or_else(|| said.to_string())
    });
    Ok(trust)
}

/// `crew secret fill` signs in only with tools the user let it use. New or
/// changed ones are shown on a card in the bot's chat, and the fill waits
/// for the answer.
fn confirm_fill_tools(
    agent: &str,
    host: &str,
    tools: &[crate::secret_login::Tool],
    until: Instant,
    call: &mut SecretCall,
) -> anyhow::Result<()> {
    let pinned = crate::secret_login::pinned_tools();
    if crate::secret_login::unpinned(tools, &pinned).is_empty() {
        return Ok(());
    }
    let trust = fill_trust_card(agent, host, tools, &pinned)?;
    match trust.answer.wait_until(until, call) {
        Some(Ok(true)) => Ok(()),
        Some(Err(said)) => anyhow::bail!("Crew did not sign in, so nothing was typed: {said}"),
        Some(Ok(false)) => anyhow::bail!(
            "the user did not let Crew sign in with these tools (node, Playwright, browser), so nothing was typed"
        ),
        None => anyhow::bail!(
            "the user has not yet said on the card in your chat whether Crew may sign in with these tools. Their answer comes to you as a message; run crew secret fill again once they trust them"
        ),
    }
}

/// The accounts `agent` may use on `host`.
fn accounts_for(agent: &str, host: &str) -> Vec<crate::secrets::AccountInfo> {
    let group = secret_group(agent);
    let (accounts, visible) =
        crate::secrets::read_store(|s| (s.all_accounts(), s.visible(agent, group.as_deref())));
    crate::account_pick::candidates(accounts, &visible, host)
}

/// The account a `crew secret fill` or `git` without `--with` uses: the only
/// one on the site, or the one the user says.
fn account_for(
    agent: &str,
    tool: &str,
    host: &str,
    command: Option<String>,
    until: Instant,
    call: &mut SecretCall,
) -> anyhow::Result<crate::secrets::AccountInfo> {
    let accounts = accounts_for(agent, host);
    if accounts.is_empty() {
        anyhow::bail!(
            "no account for {host} that {agent} may use: name the password with --with (crew secret list), or ask for a login with crew secret request"
        );
    }
    pick_account(agent, tool, host, command, &accounts, false, until, call)?.context("no account was picked")
}

#[derive(Clone)]
enum AccountAnswer {
    /// The account with this key.
    Use(String),
    /// A login not there yet (`crew secret request` only).
    New,
    /// Neither; what came instead.
    Other(String),
}

/// A card asking which account to use, and its answer.
struct AccountAsk {
    agent: String,
    host: String,
    accounts: Vec<String>,
    offer_new: bool,
    answer: Arc<CardAnswer<AccountAnswer>>,
}

/// Open account cards, by card id.
fn account_asks() -> &'static Mutex<HashMap<String, Arc<AccountAsk>>> {
    static ASKS: OnceLock<Mutex<HashMap<String, Arc<AccountAsk>>>> = OnceLock::new();
    ASKS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The card asking which of `accounts` `agent` uses on `host`: one already
/// open for the same, or a new one. It shows names and ids, never a password.
fn account_card(
    agent: &str,
    tool: &str,
    host: &str,
    command: Option<String>,
    accounts: &[crate::secrets::AccountInfo],
    offer_new: bool,
    until: Instant,
) -> anyhow::Result<Arc<AccountAsk>> {
    let keys: Vec<String> = accounts.iter().map(|a| a.key.clone()).collect();
    let until_ms = crate::secrets::now_ms() + until.saturating_duration_since(Instant::now()).as_millis() as u64;
    let mut asks = account_asks().lock().unwrap_or_else(|e| e.into_inner());
    if let Some((id, open)) = asks
        .iter()
        .find(|(_, a)| a.agent == agent && a.host == host && a.accounts == keys && a.offer_new == offer_new)
    {
        // A later command waits on the same card: the card says the later end.
        if let Some((key, row, mut card)) = crate::transcript::choice_by_id(id) {
            if let Some(view) = card.account.as_mut().filter(|v| v.until.is_some_and(|u| u < until_ms)) {
                view.until = Some(until_ms);
                crate::transcript::set_choice(&key, &row, card);
            }
        }
        return Ok(open.clone());
    }
    let ko = paths::locale() == "ko";
    let question = if ko {
        format!("{host}, 어느 계정으로 할까요?")
    } else {
        format!("Which account for {host}?")
    };
    for card in crate::transcript::pending_choices(agent) {
        if card.crew_only && card.questions.first().is_some_and(|q| q.question == question) {
            close_crew_card(agent, &card.id, "the accounts to pick from changed");
            asks.remove(&card.id);
        }
    }
    let mut options: Vec<String> = accounts
        .iter()
        .map(|a| {
            let id = if ko { "아이디" } else { "id" };
            let about = a.about.as_deref().map(|t| format!(" · {t}")).unwrap_or_default();
            format!("{}: {id} {}{about}", a.pass_name, a.user)
        })
        .collect();
    let labels: Vec<String> = accounts.iter().map(|a| a.pass_name.clone()).collect();
    if offer_new {
        options.push(if ko {
            "새 계정 입력: 아이디와 비밀번호를 새로 적어요".into()
        } else {
            "New account: type a new id and password".into()
        });
    }
    let n = accounts.len();
    let (title, about, next, next_options) = if ko {
        (
            format!("{host} 계정 고르기"),
            format!("`crew secret {tool}`에 {host} 계정이 필요해요. 이 봇이 쓸 수 있는 계정이 {n}개예요."),
            "다음에도 이 계정을 쓸까요?",
            [
                "이번만: 다음에 또 물어요",
                "이 계정 기억하기: 이 사이트에서는 다시 묻지 않아요. 설정 › 시크릿에서 바꿀 수 있어요",
            ],
        )
    } else {
        (
            format!("Pick an account for {host}"),
            format!("`crew secret {tool}` needs an account for {host}. This bot may use {n} of them."),
            "Use it next time too?",
            [
                "This time only: ask again next time",
                "Remember this account: no more asking on this site; change it in Settings › Secrets",
            ],
        )
    };
    let ask = [
        AskQuestion {
            question,
            options,
            ..Default::default()
        },
        AskQuestion {
            question: next.to_string(),
            options: next_options.map(str::to_string).to_vec(),
            // Only when one of the accounts was picked, not a new one.
            when: vec![crate::protocol::Condition { q: 0, any: labels }],
            ..Default::default()
        },
    ];
    let view = crate::protocol::AccountAsk {
        site: host.to_string(),
        tool: tool.to_string(),
        command,
        accounts: accounts
            .iter()
            .map(|a| crate::protocol::AccountChoice {
                user: a.user.clone(),
                about: a.about.clone(),
                pass_name: a.pass_name.clone(),
                used_at: a.last_activity.as_ref().filter(|l| l.kind == "used").map(|l| l.at),
            })
            .collect(),
        offer_new,
        until: Some(until_ms),
    };
    let (card_id, rx) = start_card(agent, &ask, Some(title), Some(about), true, Some(view), None)?;
    let open = Arc::new(AccountAsk {
        agent: agent.to_string(),
        host: host.to_string(),
        accounts: keys,
        offer_new,
        answer: Arc::default(),
    });
    asks.insert(card_id.clone(), open.clone());
    drop(asks);
    let asked = open.clone();
    let accounts = accounts.to_vec();
    watch_card(agent, card_id.clone(), rx, open.answer.clone(), move |card, said| {
        if let Ok(mut asks) = account_asks().lock() {
            asks.remove(&card_id);
        }
        let Some(card) = card else {
            return AccountAnswer::Other(said.to_string());
        };
        match picked_option(&card, 0) {
            Some(i) if i < accounts.len() => {
                let account = &accounts[i];
                if picked_option(&card, 1) == Some(1) {
                    // Kept for the site the account is for, so a host under it is not asked again.
                    let site = account
                        .domains
                        .iter()
                        .filter(|d| crate::secrets::domain_allowed(std::slice::from_ref(d), &asked.host))
                        .max_by_key(|d| d.len())
                        .unwrap_or(&asked.host);
                    if let Err(err) = crate::account_pick::remember(&asked.agent, site, &account.key) {
                        eprintln!("[crew] account pick: {err:#}");
                    }
                }
                AccountAnswer::Use(account.key.clone())
            }
            Some(i) if asked.offer_new && i == accounts.len() => AccountAnswer::New,
            _ => AccountAnswer::Other(said.to_string()),
        }
    });
    Ok(open)
}

/// Which of `accounts` (one at least) `agent` uses on `host`: the one the
/// user told it to keep using, the only one, or the one picked on a card in
/// its chat, waited for until `until`. `None`: the user wants a new one.
#[allow(clippy::too_many_arguments)]
fn pick_account(
    agent: &str,
    tool: &str,
    host: &str,
    command: Option<String>,
    accounts: &[crate::secrets::AccountInfo],
    offer_new: bool,
    until: Instant,
    call: &mut SecretCall,
) -> anyhow::Result<Option<crate::secrets::AccountInfo>> {
    if let Some(kept) = crate::account_pick::remembered(agent, host, accounts) {
        return Ok(Some(kept));
    }
    if let ([only], false) = (accounts, offer_new) {
        return Ok(Some(only.clone()));
    }
    let open = account_card(agent, tool, host, command, accounts, offer_new, until)?;
    let again = if tool == "request" {
        "crew secret request again with that account's names (--new for a new one)"
    } else {
        "the command again with --with <the password name they picked>"
    };
    match open.answer.wait_until(until, call) {
        Some(AccountAnswer::Use(key)) => accounts
            .iter()
            .find(|a| a.key == key)
            .cloned()
            .map(Some)
            .context("the picked account is gone"),
        Some(AccountAnswer::New) => Ok(None),
        Some(AccountAnswer::Other(said)) => {
            anyhow::bail!("the user picked no account for {host}: {said}")
        }
        None => anyhow::bail!(
            "the user has not yet picked an account for {host} on the card in your chat. Their answer comes to you as a message; then run {again}"
        ),
    }
}

/// `crew secret fill`: sign in to a site in a headless browser with a
/// login's id and password, keep the session for the bot, and say how it
/// went in its chat by the site and id.
fn run_fill(
    call: &mut SecretCall,
    agent: &str,
    args: &[String],
    with: Option<&str>,
    user: Option<&str>,
) -> anyhow::Result<Event> {
    use crate::secret_login::{find_playwright, sign_in, FillPlan, LOGIN_LIMIT};
    use crate::secrets::{domain_allowed, now_ms};
    let plan = FillPlan::from_args(args)?;
    let until = Instant::now() + card_wait();
    let pass_name = match with {
        Some(name) => name.to_string(),
        None if user.is_some() => anyhow::bail!("--user goes with --with"),
        None => account_for(agent, "fill", &plan.host, None, until, call)?.pass_name,
    };
    let pass_name = pass_name.as_str();
    let group = secret_group(agent);
    let visible = crate::secrets::read_store(|s| s.visible(agent, group.as_deref()));
    let info = visible
        .iter()
        .find(|i| i.name == pass_name)
        .cloned()
        .with_context(|| format!("no secret {pass_name} for {agent}: ask for it with crew secret request {pass_name} --user …"))?;
    if info.domains.is_empty() {
        anyhow::bail!("{pass_name} has no site it may be used on; the user adds one in Settings");
    }
    if !domain_allowed(&info.domains, &plan.host) {
        anyhow::bail!(
            "{pass_name} may be used on {} only, not {}; the user can add it in Settings",
            info.domains.join(", "),
            plan.host
        );
    }
    let pw = find_playwright()?;
    let tools = crate::secret_login::toolchain(&pw)?;
    confirm_fill_tools(agent, &plan.host, &tools, until, call)?;
    let account = crate::secrets::read_store(|s| s.all_accounts())
        .into_iter()
        .find(|a| a.pass_name == pass_name && a.scope == info.scope);
    let now = now_ms();
    let take = |name: &str| {
        crate::secrets::with_store(|s, _| s.take_for_use(agent, group.as_deref(), name, "fill", Some(&plan.host), now))
            .map(|(_, v)| v)
    };
    let login = match (user, &account) {
        (Some(u), _) => {
            let user_info = visible
                .iter()
                .find(|i| i.name == u)
                .with_context(|| format!("no secret {u} for {agent}: ask for it with crew secret request {u}"))?;
            if user_info.domains.is_empty() {
                anyhow::bail!("{u} has no site it may be used on; the user adds one in Settings");
            }
            if !domain_allowed(&user_info.domains, &plan.host) {
                anyhow::bail!(
                    "{u} may be used on {} only, not {}; the user can add it in Settings",
                    user_info.domains.join(", "),
                    plan.host
                );
            }
            Some(take(u)?.to_string())
        }
        (None, Some(a)) => Some(a.user.clone()),
        (None, None) => None,
    };
    let pass = take(pass_name)?;
    let state_path = crate::secrets::session_path(&info.scope, pass_name);
    let mut command_args = vec!["--with".to_string(), pass_name.to_string()];
    if let Some(u) = user {
        command_args.extend(["--user".to_string(), u.to_string()]);
    }
    command_args.extend(args.iter().cloned());
    let line = use_line("fill", &plan.url, &crate::secret_tools::command_line("crew secret fill", &command_args));
    let result = sign_in(&pw, &plan, &info.domains, login.as_deref(), &pass, &state_path, LOGIN_LIMIT);
    drop(pass);
    let (kind, state, note, result) = match result {
        Ok(r) => {
            let kind = match r.result.as_str() {
                "ok" => "login_ok",
                "pending" => "login_pending",
                _ => "login_failed",
            };
            let state = if r.result == "ok" { "ok" } else { "failed" };
            let note = match r.result.as_str() {
                "ok" => r.final_url.clone(),
                _ => r.reason_text.clone().or_else(|| r.reason.clone()),
            };
            (kind, state, note, r)
        }
        Err(err) => {
            let text = format!("{err:#}");
            let r = crate::secret_login::LoginResult {
                result: "failed".into(),
                reason: Some("site_error".into()),
                reason_text: Some(text.clone()),
                final_url: None,
            };
            ("login_failed", "failed", Some(text), r)
        }
    };
    let mask = |t: Option<String>| t.map(|t| crate::secrets::redact(&t).into_owned());
    let reason_text = mask(result.reason_text.clone());
    let shown_user = account.as_ref().map(|a| a.user.clone());
    crate::transcript::push_secret_event(
        agent,
        crate::protocol::SecretEvent {
            kind: kind.into(),
            names: if account.is_some() { Vec::new() } else { vec![pass_name.to_string()] },
            site: Some(plan.host.clone()),
            user: shown_user.clone(),
            scope: Some(info.scope.key()),
            keychain: false,
            at: now,
            detail: None,
            masked: None,
            reason: result.reason.clone(),
            reason_text: reason_text.clone(),
            uses: vec![crate::protocol::SecretUseLine {
                state: state.into(),
                note: mask(note),
                ..line
            }],
        },
    );
    let who = shown_user.map(|u| format!(" as {u}")).unwrap_or_default();
    let stdout = match result.result.as_str() {
        "ok" => format!(
            "ok signed in to {}{who}. The session (Playwright storageState) is {}. It goes {}.\n",
            plan.host,
            state_path.display(),
            match info.storage {
                crate::secrets::Storage::Memory => "when this turn ends".to_string(),
                crate::secrets::Storage::Saved => format!("when {pass_name} is deleted"),
            }
        ),
        "pending" => format!(
            "{} wants another step ({}). The user has to finish it in a browser; Crew cannot.\n",
            plan.host,
            result.reason.as_deref().unwrap_or("unknown")
        ),
        _ => format!(
            "sign-in to {} failed: {}{}\n",
            plan.host,
            result.reason.as_deref().unwrap_or("unknown"),
            reason_text.map(|t| format!(" ({t})")).unwrap_or_default()
        ),
    };
    Ok(Event::SecretRan {
        code: if result.result == "ok" { 0 } else { 1 },
        stdout: crate::secrets::redact(&stdout).into_owned(),
        stderr: String::new(),
    })
}

fn use_line(how: &str, target: &str, command: &str) -> crate::protocol::SecretUseLine {
    crate::protocol::SecretUseLine {
        at: crate::secrets::now_ms(),
        how: how.into(),
        target: target.into(),
        command: Some(command.into()),
        state: "running".into(),
        note: None,
        masked: 0,
    }
}

/// A bot takes back its own question card (`crew ask close`). `id` names it;
/// with none, the bot's one open card, or the newest of several when `last`.
/// The card is closed with the reason, a `crew ask` still waiting on it ends
/// saying so, and a user's late answer is refused. Returns the card's id and
/// its first question.
fn ask_close(
    agent: &str,
    id: Option<&str>,
    last: bool,
    reason: &str,
) -> anyhow::Result<(String, String)> {
    use crate::protocol::ChoiceState;
    if !known_agent(agent) {
        anyhow::bail!("unknown agent {agent}");
    }
    let reason = reason.trim();
    if reason.is_empty() {
        anyhow::bail!("say why the card is closed: --reason \"...\"");
    }
    let first = |c: &crate::protocol::ChoiceCard| {
        c.questions.first().map(|q| q.question.clone()).unwrap_or_default()
    };
    let card = match id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(id) => {
            let mine = crate::transcript::find_last(agent, |m| {
                m.choice.as_deref().filter(|c| c.id == id).cloned()
            });
            match mine {
                None => anyhow::bail!("no question card {id} in your chat"),
                Some(c) if c.state == ChoiceState::Answered => {
                    anyhow::bail!("that card was already answered")
                }
                Some(c) if c.state == ChoiceState::Closed => {
                    anyhow::bail!("that card is already closed")
                }
                Some(c) => c,
            }
        }
        None => {
            let mut open = crate::transcript::pending_choices(agent);
            match open.len() {
                0 => anyhow::bail!("you have no open question card"),
                1 => open.remove(0),
                _ if last => open.pop().expect("several"),
                n => {
                    let list: Vec<String> = open
                        .iter()
                        .map(|c| format!("  {}  {}", c.id, first(c)))
                        .collect();
                    anyhow::bail!(
                        "{n} cards are open. Name one (`crew ask close <id>`) or take the newest (`--last`):\n{}",
                        list.join("\n")
                    );
                }
            }
        }
    };
    let Some(updated) = crate::transcript::close_choice_by_bot(agent, &card.id, reason) else {
        anyhow::bail!("that card is no longer open");
    };
    if let Some(tx) = take_ask(&updated.id) {
        let _ = tx.send(Event::Error {
            message: format!("The question card was closed: {reason}"),
        });
    }
    close_copy(&card, reason);
    if let Some(handed) = card.handed_to.as_deref() {
        let _ = tell_fyi(
            "user",
            handed,
            &format!("{} closed its question card {}, so do not answer it with `crew answer`.", bot_name(agent), card.id),
        );
    }
    Ok((updated.id.clone(), first(&updated)))
}

fn drop_ask(choice_id: &str) {
    let _ = ask_waiters().lock().ok().map(|mut m| m.remove(choice_id));
}

fn start_ask(
    agent: &str,
    asks: &[AskQuestion],
) -> anyhow::Result<(String, oneshot::Receiver<Event>)> {
    start_titled_ask(agent, asks, None, None)
}

/// `start_ask` for a card with a `--title` and `--about` over its questions.
fn start_titled_ask(
    agent: &str,
    asks: &[AskQuestion],
    title: Option<String>,
    about: Option<String>,
) -> anyhow::Result<(String, oneshot::Receiver<Event>)> {
    start_card(agent, asks, title, about, false, None, None)
}

/// `start_titled_ask` for a bot that asks while doing another's work: the
/// card is routed to `boss` from the start (`route_to_boss`).
fn start_routed_ask(
    agent: &str,
    asks: &[AskQuestion],
    title: Option<String>,
    about: Option<String>,
    boss: &str,
) -> anyhow::Result<(String, oneshot::Receiver<Event>)> {
    start_card(agent, asks, title, about, false, None, Some(boss))
}

/// `crew_only`: a card Crew asks of the user itself, which no bot is handed
/// or answers.
fn start_card(
    agent: &str,
    asks: &[AskQuestion],
    title: Option<String>,
    about: Option<String>,
    crew_only: bool,
    account: Option<crate::protocol::AccountAsk>,
    routed_to: Option<&str>,
) -> anyhow::Result<(String, oneshot::Receiver<Event>)> {
    if !known_agent(agent) {
        anyhow::bail!("unknown agent {agent}");
    }
    let mut card = crate::choice::card_from_asks(asks)?;
    let text = |s: Option<String>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    card.title = text(title);
    card.about = text(about);
    card.crew_only = crew_only;
    card.account = account;
    if let Some(boss) = routed_to {
        card.handed_to = Some(boss.to_string());
        card.routed = Some(crate::protocol::Routed { to: boss.to_string(), copy: None });
    }
    if crate::transcript::has_pending_question(agent, &card.questions[0].question) {
        anyhow::bail!("this question is already waiting for an answer");
    }
    // After the check, so a repeated ask does not fetch its pictures again.
    crate::ask_images::fill(&mut card, asks)?;
    let msg = crate::transcript::attach_choice(agent, None, card);
    let Some(choice) = msg.choice.as_ref() else {
        anyhow::bail!("failed to open choice");
    };
    let (tx, rx) = oneshot::channel();
    let id = choice.id.clone();
    let mut waiters = ask_waiters().lock().expect("ask waiters");
    // Two asks can pass the check above and then share one card. The first
    // waiter stays; this call reports that the question is already open.
    if let Some(previous) = waiters.insert(id.clone(), tx) {
        waiters.insert(id, previous);
        anyhow::bail!("this question is already waiting for an answer");
    }
    drop(waiters);
    Ok((id, rx))
}

#[allow(clippy::too_many_arguments)]
fn answer_choice(
    agent: &str,
    message_id: &str,
    answers: Vec<Vec<String>>,
    values: Vec<Vec<String>>,
    others: Vec<String>,
    closed: bool,
    attachments: Vec<Vec<String>>,
    attachment_names: Vec<Vec<String>>,
) -> anyhow::Result<()> {
    answer_choice_by(agent, message_id, answers, values, others, closed, attachments, attachment_names, None, "")
}

/// `by`: the bot the user handed the card to answers it (`crew answer`);
/// None is the user.
#[allow(clippy::too_many_arguments)]
fn answer_choice_by(
    agent: &str,
    message_id: &str,
    answers: Vec<Vec<String>>,
    values: Vec<Vec<String>>,
    others: Vec<String>,
    closed: bool,
    attachments: Vec<Vec<String>>,
    attachment_names: Vec<Vec<String>>,
    by: Option<&str>,
    note: &str,
) -> anyhow::Result<()> {
    let Some(msg) = crate::transcript::choice_by_message(agent, message_id) else {
        anyhow::bail!("no choice on that message");
    };
    let Some(card) = msg.choice.as_deref() else {
        anyhow::bail!("no choice on that message");
    };
    if card.state != crate::protocol::ChoiceState::Pending {
        if card.closed_by_bot.is_some() {
            anyhow::bail!("the bot closed this card");
        }
        if card.delivery == Some(crate::protocol::AnswerDelivery::Held) {
            anyhow::bail!("the answer is held; undo it first");
        }
        if closed || !take_back_queued(agent, card) {
            if card.delivery == Some(crate::protocol::AnswerDelivery::Queued) {
                anyhow::bail!("the bot already read the answer");
            }
            anyhow::bail!("choice already resolved");
        }
    }
    // Text that sends nothing goes nowhere: a bot no longer waiting would get
    // an empty line. A waiting `crew ask` still hears it.
    if !closed && !has_ask(&card.id) {
        let mut probe = card.clone();
        crate::choice::apply_answers(&mut probe, &answers, &values, &others, false);
        if crate::choice::format_answer(&probe).trim().is_empty() {
            anyhow::bail!("nothing selected");
        }
    }
    // Checked and copied before anything is answered, so a refused photo
    // leaves the card open.
    let photos = if closed {
        Vec::new()
    } else {
        crate::ask_images::answer_files(card, &attachments, &attachment_names)?
    };
    let handed = card.handed_to.clone();
    let Some(mut updated) =
        crate::transcript::resolve_choice(agent, &card.id, &answers, &values, &others, closed)
    else {
        anyhow::bail!("choice not found");
    };
    if photos.iter().any(|p| !p.is_empty()) {
        let shown = crate::choice::shown_questions(&updated.questions);
        for ((q, got), on) in updated.questions.iter_mut().zip(photos).zip(shown) {
            if on {
                q.answer_images = got;
            }
        }
    }
    updated.handed_to = None;
    updated.answered_by = by.map(str::to_string);
    updated.closed_by_user = closed && by.is_none();
    let note = if updated.closed_by_user { note.trim() } else { "" };
    updated.close_row = (!note.is_empty()).then(|| crate::transcript::push_user(agent, "user", note).id);
    crate::transcript::set_choice(agent, message_id, updated.clone());
    // The user's copy of another bot's question: closing it is closing that
    // bot's card, which cancels what it asked.
    if let (true, Some(of)) = (closed, updated.for_bot.as_ref()) {
        if let Some((asker, row, _)) = crate::transcript::choice_by_id(&of.card) {
            let _ = answer_choice_by(&asker, &row, Vec::new(), Vec::new(), Vec::new(), true, Vec::new(), Vec::new(), None, note);
        }
        return Ok(());
    }
    // The user answered a card they had handed on: the bot it went to is
    // let off.
    if let Some(handed) = handed.filter(|h| by != Some(h.as_str())) {
        let what = if closed { "closed" } else { "answered" };
        let _ = tell_fyi(
            "user",
            &handed,
            &format!(
                "The user {what} {}'s question card {} themselves, so you no longer need to answer it.",
                bot_name(agent),
                updated.id
            ),
        );
    }
    if closed {
        // Closing is not held: the bot's ask ends at once. With the ask
        // gone, it hears of it in a message.
        let ev = Event::Error {
            message: closed_line(&updated, note),
        };
        let unheard = match take_ask(&updated.id) {
            Some(tx) => tx.send(ev).err(),
            None => Some(ev),
        };
        if let Some(ev) = unheard {
            late_answer(agent, &updated.id, ev);
        }
        return Ok(());
    }
    hold_answer(agent, message_id, updated);
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Tests send at once unless one asks for a hold, or for None: the user's
    /// setting.
    static TEST_HOLD: std::cell::Cell<Option<Duration>> =
        const { std::cell::Cell::new(Some(Duration::ZERO)) };
}

/// How long a sent answer waits before it goes on, so the user can take it
/// back: the user's setting, read as each answer is sent.
fn answer_hold() -> Duration {
    #[cfg(test)]
    if let Some(wait) = TEST_HOLD.with(|h| h.get()) {
        return wait;
    }
    crate::paths::answer_hold().wait()
}

/// Answers being held, by card id: the hold that will send each one.
fn held_answers() -> &'static Mutex<HashMap<String, u64>> {
    static HELD: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    HELD.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Holds the card's answer for `answer_hold`, then sends it. A newer hold of
/// the same card, or an undo, leaves this one with nothing to send.
fn hold_answer(agent: &str, message_id: &str, mut card: crate::protocol::ChoiceCard) {
    static HOLDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let wait = answer_hold();
    // No wait: the card never says it is held, so none shows a countdown.
    if wait.is_zero() {
        send_on(agent, message_id, card);
        return;
    }
    let hold = HOLDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    card.delivery = Some(crate::protocol::AnswerDelivery::Held);
    card.held_until = Some(now_ms_u64() + wait.as_millis() as u64);
    card.hold_ms = Some(wait.as_millis() as u64);
    card.answer_row = None;
    let card_id = card.id.clone();
    crate::transcript::set_choice(agent, message_id, card);
    if let Ok(mut map) = held_answers().lock() {
        map.insert(card_id.clone(), hold);
    }
    let (agent, message_id) = (agent.to_string(), message_id.to_string());
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        if take_hold(&card_id, Some(hold)) {
            release_answer(&agent, &message_id);
        }
    });
}

/// Ends a hold. With `hold`, only that one; without, whichever is on.
fn take_hold(card_id: &str, hold: Option<u64>) -> bool {
    let Ok(mut map) = held_answers().lock() else {
        return false;
    };
    match (map.get(card_id), hold) {
        (Some(on), Some(want)) if *on != want => false,
        (Some(_), _) => {
            map.remove(card_id);
            true
        }
        (None, _) => false,
    }
}

/// The hold is over: the answer goes on.
fn release_answer(agent: &str, message_id: &str) {
    let Some(card) = crate::transcript::choice_by_message(agent, message_id).and_then(|m| m.choice.map(|c| *c)) else {
        return;
    };
    if card.state != crate::protocol::ChoiceState::Answered
        || card.delivery != Some(crate::protocol::AnswerDelivery::Held)
    {
        return;
    }
    send_on(agent, message_id, card);
}

/// An answer goes on: to the bot's `crew ask` if it still waits, or else into
/// the bot's line as a message, as a late answer does.
fn send_on(agent: &str, message_id: &str, mut card: crate::protocol::ChoiceCard) {
    if let Some(of) = card.for_bot.clone() {
        forward_to_asker(agent, message_id, card, &of);
        return;
    }
    card.held_until = None;
    card.hold_ms = None;
    card.answer_row = None;
    let text = answer_for_asker(&card, false);
    if let Some(tx) = take_ask(&card.id) {
        if tx.send(Event::Answered { text: text.clone() }).is_ok() {
            card.delivery = Some(crate::protocol::AnswerDelivery::Read);
            crate::transcript::set_choice(agent, message_id, card);
            return;
        }
    }
    card.delivery = None;
    // A card asking to make or remove a bot is run only by what waits on it.
    // With nothing waiting it was asked before a restart: its yes is no
    // go-ahead, and the bot must not read it as one.
    if manage::is_manage_card(&card) {
        crate::transcript::set_choice(agent, message_id, card.clone());
        manage::answer_unheard(agent, &card);
        return;
    }
    if !text.trim().is_empty() {
        // The picker is for the human. Continue only the bot that asked.
        match send_card_answer(agent, &card, &answer_for_asker(&card, true), &text) {
            Ok(()) => {
                card.delivery = Some(crate::protocol::AnswerDelivery::Queued);
                card.answer_row = last_answer_row(agent);
            }
            Err(err) => eprintln!("[crew] answer {agent}: {err:#}"),
        }
    }
    crate::transcript::set_choice(agent, message_id, card);
}

/// The user sends an answer still held now: the hold ends, and it goes on
/// the way it would have at the end of the hold.
fn send_held_now(agent: &str, message_id: &str) -> anyhow::Result<()> {
    let Some(card) = crate::transcript::choice_by_message(agent, message_id).and_then(|m| m.choice) else {
        anyhow::bail!("no choice on that message");
    };
    if card.delivery != Some(crate::protocol::AnswerDelivery::Held) || !take_hold(&card.id, None) {
        anyhow::bail!("the answer already went");
    }
    release_answer(agent, message_id);
    Ok(())
}

/// The user takes back an answer still held: it never goes, and the card is
/// open again.
fn undo_answer(agent: &str, message_id: &str) -> anyhow::Result<()> {
    let Some(mut card) = crate::transcript::choice_by_message(agent, message_id).and_then(|m| m.choice.map(|c| *c)) else {
        anyhow::bail!("no choice on that message");
    };
    if card.delivery != Some(crate::protocol::AnswerDelivery::Held) || !take_hold(&card.id, None) {
        anyhow::bail!("the answer already went");
    }
    reopen(&mut card);
    crate::transcript::set_choice(agent, message_id, card);
    Ok(())
}

/// The user took a card's answer back out of the bot's line: the card is open
/// again, or it would go on saying the answer went. Only the user's own
/// cancel; a changed answer takes the old one out itself and answers anew.
fn reopen_card_of_answer(agent: &str, row: &str) {
    let found = crate::transcript::find_last(agent, |m| {
        m.choice
            .as_ref()
            .is_some_and(|c| c.answer_row.as_deref() == Some(row))
            .then(|| m.clone())
    });
    if let Some(msg) = found {
        if let Some(mut card) = msg.choice {
            reopen(&mut card);
            crate::transcript::set_choice(agent, &msg.id, *card);
        }
    }
}

/// The answer as the bot that asked reads it: from a bot the user handed the
/// card to, it says so.
fn answer_for_asker(card: &crate::protocol::ChoiceCard, mask: bool) -> String {
    let text = if mask {
        crate::choice::format_answer_masked(card)
    } else {
        crate::choice::format_answer(card)
    };
    match card.answered_by.as_deref() {
        Some(by) if !text.trim().is_empty() && card.routed.is_some() => format!(
            "{text}\n(answered by {} — Crew sent them this question, as it was asked while doing their work)",
            bot_name(by)
        ),
        Some(by) if !text.trim().is_empty() => format!(
            "{text}\n(answered by {} — the user handed this question to them)",
            bot_name(by)
        ),
        _ => text,
    }
}

fn reopen(card: &mut crate::protocol::ChoiceCard) {
    card.state = crate::protocol::ChoiceState::Pending;
    card.answered_by = None;
    card.delivery = None;
    card.held_until = None;
    card.hold_ms = None;
    card.answer_row = None;
    for q in &mut card.questions {
        q.answer_images.clear();
    }
}

/// A changed answer while the old one still waits in the bot's line: the old
/// one comes out of the line, and the card takes the new one.
fn take_back_queued(agent: &str, card: &crate::protocol::ChoiceCard) -> bool {
    if card.delivery != Some(crate::protocol::AnswerDelivery::Queued) {
        return false;
    }
    card.answer_row
        .as_deref()
        .is_some_and(|row| cancel_queued(agent, row).is_ok())
}

/// The user puts a waiting card off until `until`, or brings it back now.
/// A bot still waiting on it in `crew ask` is let go with why; one that is
/// not hears it as a note. The answer comes later as a message either way.
fn snooze_choice(agent: &str, message_id: &str, until: Option<u64>, when: &str) -> anyhow::Result<()> {
    let Some(mut card) = crate::transcript::choice_by_message(agent, message_id).and_then(|m| m.choice.map(|c| *c)) else {
        anyhow::bail!("no choice on that message");
    };
    if card.state != crate::protocol::ChoiceState::Pending {
        anyhow::bail!("that card is no longer waiting");
    }
    // A card Crew asked for itself (a bot to make, a team to propose) runs
    // only while what asked it waits: letting that go would leave a yes later
    // with nothing to run, so there is no putting it off.
    if card.crew_only && until.is_some_and(|t| t > now_ms_u64()) {
        anyhow::bail!("this card cannot be put off: answer it or close it");
    }
    let Some(until) = until.filter(|t| *t > now_ms_u64()) else {
        // Back now: it is waiting again.
        card.snoozed_until = None;
        card.resurfaced = false;
        crate::transcript::set_choice(agent, message_id, card);
        return Ok(());
    };
    let first_time = card.snoozed_until.is_none();
    card.snoozed_until = Some(until);
    card.resurfaced = false;
    let title = card
        .title
        .clone()
        .or_else(|| card.questions.first().map(|q| q.question.clone()))
        .unwrap_or_default();
    // On the user's copy of another bot's question, it is that bot that waits.
    let (asker, card_id) = match card.for_bot.as_ref() {
        Some(of) => (of.bot.clone(), of.card.clone()),
        None => (agent.to_string(), card.id.clone()),
    };
    crate::transcript::set_choice(agent, message_id, card);
    arm_snooze(agent, message_id, until);
    let when = if when.trim().is_empty() { "later" } else { when.trim() };
    let why = format!(
        "The user put off your question card \"{title}\" until {when}. Crew asks them again then, and their answer comes as a message. Until then, do only work that does not depend on it."
    );
    if let Some(tx) = take_ask(&card_id) {
        let _ = tx.send(Event::Error { message: why });
    } else if first_time {
        let _ = tell_fyi("user", &asker, &why);
    }
    Ok(())
}

/// Brings the card back at `until`, unless it was answered, closed or put
/// off again meanwhile.
fn arm_snooze(agent: &str, message_id: &str, until: u64) {
    let (agent, message_id) = (agent.to_string(), message_id.to_string());
    std::thread::spawn(move || {
        let wait = until.saturating_sub(now_ms_u64());
        std::thread::sleep(Duration::from_millis(wait));
        let Some(mut card) = crate::transcript::choice_by_message(&agent, &message_id).and_then(|m| m.choice.map(|c| *c)) else {
            return;
        };
        if card.state != crate::protocol::ChoiceState::Pending || card.snoozed_until != Some(until) {
            return;
        }
        card.snoozed_until = None;
        card.resurfaced = true;
        let title = card
            .title
            .clone()
            .or_else(|| card.questions.first().map(|q| q.question.clone()))
            .unwrap_or_default();
        crate::transcript::set_choice(&agent, &message_id, card);
        let name = configs()
            .lock()
            .ok()
            .and_then(|m| m.get(&agent).map(|c| c.display_name().to_string()))
            .unwrap_or_else(|| agent.clone());
        crate::notify::question_due(&agent, &name, &title);
    });
}

/// Cards put off when the daemon stopped wait out their time again.
fn rearm_snoozes() {
    for (agent, message_id, until) in crate::transcript::snoozed_choices() {
        arm_snooze(&agent, &message_id, until);
    }
}

fn bot_name(id: &str) -> String {
    agent_config(id)
        .map(|c| c.display_name().to_string())
        .unwrap_or_else(|| id.to_string())
}

/// The user hands `agent`'s waiting card to the bot `to`, which hears the
/// question as a tell from the user and answers it with `crew answer`,
/// straight to `agent`. An empty `to` takes it back.
fn hand_off_choice(agent: &str, message_id: &str, to: &str, note: &str) -> anyhow::Result<()> {
    let Some(card) = crate::transcript::choice_by_message(agent, message_id).and_then(|m| m.choice.map(|c| *c)) else {
        anyhow::bail!("no choice on that message");
    };
    if card.state != crate::protocol::ChoiceState::Pending {
        anyhow::bail!("that card is no longer waiting");
    }
    if card.crew_only && !to.trim().is_empty() {
        anyhow::bail!("only you can answer this card");
    }
    let to = to.trim();
    let was = card.handed_to.clone();
    // The user's copy of another bot's question is that bot's question.
    let asker = bot_name(card.for_bot.as_ref().map_or(agent, |of| of.bot.as_str()));
    let mut next = card.clone();
    if to.is_empty() {
        let Some(was) = was else {
            return Ok(());
        };
        next.handed_to = None;
        next.handed_note = None;
        crate::transcript::set_choice(agent, message_id, next);
        let _ = tell_fyi(
            "user",
            &was,
            &format!("The user took back {asker}'s question card {}, so do not answer it with `crew answer`.", card.id),
        );
        return Ok(());
    }
    if to == agent {
        anyhow::bail!("{asker} asked this question; pick another bot");
    }
    if crate::remote::split_id(to).is_some() || !known_agent(to) {
        anyhow::bail!("{to} is not a bot on this PC");
    }
    let note = note.trim();
    next.handed_to = Some(to.to_string());
    next.handed_note = Some(note.to_string()).filter(|n| !n.is_empty());
    next.declined = None;
    next.snoozed_until = None;
    next.resurfaced = false;
    // Set before the tell, so a bot that answers at once finds it handed.
    crate::transcript::set_choice(agent, message_id, next.clone());
    if let Err(err) = tell_with("user", to, &handoff_text(&next, &asker, note, None), false) {
        crate::transcript::set_choice(agent, message_id, card);
        return Err(err);
    }
    if let Some(was) = was.filter(|w| w != to) {
        let _ = tell_fyi(
            "user",
            &was,
            &format!("The user handed {asker}'s question card {} to another bot, so do not answer it.", next.id),
        );
    }
    Ok(())
}

/// What the bot a card is handed to reads: who handed it and whose it is,
/// the user's note, the questions with their options as `A. label`, and how
/// to answer.
///
/// `routed`: Crew sent it on its own, from the bot that asked, because that
/// bot was doing this one's work; the user did not hand it over.
fn handoff_text(card: &crate::protocol::ChoiceCard, asker: &str, note: &str, routed: Option<&str>) -> String {
    let user = crate::paths::user_name();
    let id = &card.id;
    let mut s = match routed {
        Some(bot) => format!(
            "[crew handoff question from:{bot} · card {id}]\n{asker} asked this while doing the work you gave it. Your answer goes straight to {asker}.\n"
        ),
        None => format!(
            "[crew handoff question from:{} · card {id}]\nThe user handed you {asker}'s question. Your answer goes straight to {asker}.\n",
            user.as_deref().unwrap_or("user")
        ),
    };
    if !note.is_empty() {
        s.push_str(&format!("{}: {note}\n", user.as_deref().unwrap_or("The user")));
    }
    let text = |t: &Option<String>| t.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    if let Some(title) = text(&card.title) {
        s.push_str(&format!("\n{title}\n"));
    }
    if let Some(about) = text(&card.about) {
        s.push_str(&format!("{about}\n"));
    }
    let many = card.questions.len() > 1;
    for (i, q) in card.questions.iter().enumerate() {
        let mut head = if many {
            format!("{}. {}", i + 1, q.question.trim())
        } else {
            q.question.trim().to_string()
        };
        if q.multi {
            head.push_str(" (several allowed)");
        }
        if q.optional {
            head.push_str(" (optional)");
        }
        for c in &q.when {
            head.push_str(&format!(" (only if question {} is {})", c.q + 1, c.any.join(" or ")));
        }
        s.push_str(&format!("\n{head}\n"));
        if let Some(hint) = text(&q.hint) {
            s.push_str(&format!("{hint}\n"));
        }
        for (k, o) in q.options.iter().enumerate() {
            match o.description.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
                Some(d) => s.push_str(&format!("{}. {} — {d}\n", option_letter(k), o.label)),
                None => s.push_str(&format!("{}. {}\n", option_letter(k), o.label)),
            }
        }
        for f in &q.fields {
            s.push_str(&format!("- input: {}\n", f.label));
        }
    }
    let has_options = card.questions.iter().any(|q| !q.options.is_empty());
    let has_fields = card.questions.iter().any(|q| !q.fields.is_empty());
    let mut how = Vec::new();
    if has_options {
        how.push(if many {
            "one --pick per question, in order; --pick 2=A names question 2".to_string()
        } else {
            "--pick takes the option's letter or label".to_string()
        });
        if card.questions.iter().any(|q| q.multi) {
            how.push("--pick A,C picks several".to_string());
        }
    }
    if has_fields {
        how.push("--value \"label=text\" fills an input".to_string());
    }
    let example = if has_options { "--pick <letter>" } else { "--value \"label=text\"" };
    s.push_str(&format!("\nAnswer: crew answer {id} {example}\n({})\n", how.join("; ")));
    if routed.is_some() {
        s.push_str(&format!(
            "If the user should decide: crew answer {id} --ask-user (the card goes to your chat; their answer goes to {asker}, and you only hear it as a note)\n"
        ));
    }
    s.push_str(&format!("If you can't: crew answer {id} --decline \"reason\""));
    s
}

/// The bot `agent` works for, when this ask is made while doing its work:
/// the lead of its group, or the bot that made it as a sub bot, and the
/// turn is one that bot started with a tell. A question the user's own
/// message led to, or an ask in a group with no lead, goes to the user.
fn boss_for_ask(agent: &str) -> Option<String> {
    let boss = boss_of(agent)?;
    if get_origin(agent)?.from != boss || !known_agent(&boss) || crate::remote::split_id(&boss).is_some() {
        return None;
    }
    Some(boss)
}

fn boss_of(agent: &str) -> Option<String> {
    let book = crate::perms::load_cached();
    if let Some(sub) = crate::perms::sub_of(&book, agent) {
        return (!sub.maker_gone).then(|| sub.made_by.clone());
    }
    let groups = crate::groups::load().unwrap_or_default();
    let group = crate::groups::group_of(&groups, agent)?;
    let lead = group.lead.as_deref().filter(|lead| *lead != agent && crate::groups::holds(group, lead))?;
    Some(lead.to_string())
}

/// How a tell to `to` reads in its chat when it is not the words the bot is
/// sent: `(to, text)` to the line. Set just before the tell, taken as its row
/// is made.
fn shown_as() -> &'static Mutex<HashMap<(String, String), String>> {
    static SHOWN: OnceLock<Mutex<HashMap<(String, String), String>>> = OnceLock::new();
    SHOWN.get_or_init(|| Mutex::new(HashMap::new()))
}

fn take_shown_as(to: &str, text: &str) -> Option<String> {
    shown_as().lock().ok()?.remove(&(to.to_string(), text.to_string()))
}

/// The chat line for a teammate's question sent to its boss: who sent it and
/// what it is about, in one line.
fn routed_line(asker: &str, card: &crate::protocol::ChoiceCard) -> String {
    let about: String = card_name(card).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    let about = about.trim();
    let name = asker.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = if paths::locale() == "ko" {
        format!("{} 질문을 보냈어요", crate::ko_particle::subject(&name))
    } else {
        format!("{name} sent a question")
    };
    if about.is_empty() { line } else { format!("{line} · {about}") }
}

/// A question routed to `boss` goes to it as a handed card. If it cannot be
/// told, the card is the user's again, in the asker's chat.
fn send_to_boss(agent: &str, card_id: &str, boss: &str) {
    let Some((key, row, mut card)) = crate::transcript::choice_by_id(card_id) else {
        return;
    };
    let text = handoff_text(&card, &bot_name(agent), "", Some(agent));
    if let Ok(mut map) = shown_as().lock() {
        map.insert((boss.to_string(), text.clone()), routed_line(&bot_name(agent), &card));
    }
    let told = tell_with("user", boss, &text, false);
    if let Ok(mut map) = shown_as().lock() {
        map.remove(&(boss.to_string(), text.clone()));
    }
    if let Err(err) = told {
        eprintln!("[crew] route {agent}'s question to {boss}: {err:#}");
        card.handed_to = None;
        card.routed = None;
        crate::transcript::set_choice(&key, &row, card);
    }
}

/// `crew answer --ask-user`: the user decides a question Crew routed to
/// `from`. It goes on a card in `from`'s chat, and what the user answers
/// there goes to the bot that asked (`forward_to_asker`).
fn ask_user_for(from: &str, card_id: &str) -> anyhow::Result<String> {
    let from = from.trim();
    let card_id = card_id.trim();
    let Some((agent, row, mut card)) = crate::transcript::choice_by_id(card_id) else {
        anyhow::bail!("no question card {card_id}");
    };
    if card.state != crate::protocol::ChoiceState::Pending || card.handed_to.as_deref() != Some(from) {
        anyhow::bail!("that card was not handed to you");
    }
    let Some(routed) = card.routed.clone() else {
        anyhow::bail!("only a question Crew sent you from a bot working for you can go to the user; the user handed you this one, so answer it or send it back with --decline \"reason\"");
    };
    if routed.copy.is_some() {
        anyhow::bail!("this question is already on a card in your chat");
    }
    let asker = bot_name(&agent);
    let mut copy = card.clone();
    copy.id = String::new();
    copy.handed_to = None;
    copy.handed_note = None;
    copy.routed = None;
    copy.declined = None;
    copy.for_bot = Some(crate::protocol::ForBot { bot: agent.clone(), card: card.id.clone() });
    let msg = crate::transcript::attach_choice(from, None, copy);
    let Some(shown) = msg.choice.as_deref().filter(|c| c.for_bot.as_ref().is_some_and(|f| f.card == card.id)) else {
        anyhow::bail!("you already have a question like this open in your chat");
    };
    card.routed = Some(crate::protocol::Routed { copy: Some(shown.id.clone()), ..routed });
    crate::transcript::set_choice(&agent, &row, card);
    Ok(format!("Put {asker}'s question on a card in your chat for the user. Their answer goes to {asker}; you hear it as a note."))
}

/// The user answered their copy of `of.bot`'s question (the hold is over):
/// the answer is that bot's, as if given on its own card. The bot whose chat
/// the copy is in hears it as a note, and that starts no turn.
fn forward_to_asker(boss: &str, message_id: &str, mut copy: crate::protocol::ChoiceCard, of: &crate::protocol::ForBot) {
    copy.held_until = None;
    copy.hold_ms = None;
    copy.answer_row = None;
    let Some((asker, row, source)) = crate::transcript::choice_by_id(&of.card) else {
        copy.delivery = None;
        crate::transcript::set_choice(boss, message_id, copy);
        eprintln!("[crew] answer for {}'s card {}: it is gone", of.bot, of.card);
        return;
    };
    let mut sent = copy.clone();
    sent.id = source.id.clone();
    sent.for_bot = None;
    sent.routed = source.routed.clone();
    sent.handed_to = None;
    send_on_asker(&asker, &row, sent);
    copy.delivery = Some(crate::protocol::AnswerDelivery::Read);
    let said = crate::choice::format_answer_masked(&copy);
    crate::transcript::set_choice(boss, message_id, copy);
    let _ = tell_fyi(
        "user",
        boss,
        &format!(
            "The user answered {}'s question card {} in your chat; it went to {}, so there is nothing for you to do.\n{said}",
            bot_name(&asker),
            of.card,
            bot_name(&asker)
        ),
    );
}

/// The card the asker holds, answered: it goes on as an answer on that card.
fn send_on_asker(asker: &str, row: &str, card: crate::protocol::ChoiceCard) {
    crate::transcript::set_choice(asker, row, card.clone());
    send_on(asker, row, card);
}

/// `cards` are the open cards of a chat that is stopping, being cleared, or
/// going. A routed question's two ends hang on each other, so what stays must
/// not be left pointing at what goes: the user's copy of a bot's question
/// (in the boss's chat) gives the question back to the bot that asked, which
/// the user answers in its chat; a routed question whose bot goes closes its
/// copy.
fn release_routed(cards: &[crate::protocol::ChoiceCard], reason: &str) {
    for card in cards {
        close_copy(card, reason);
        if let Some(of) = &card.for_bot {
            give_back_to_asker(&card.id, of);
        }
    }
}

/// `copy` (the user's card in a boss's chat) is gone: the question it stood
/// for is the user's again, in the chat of the bot that asked.
fn give_back_to_asker(copy: &str, of: &crate::protocol::ForBot) {
    let Some((asker, row, mut source)) = crate::transcript::choice_by_id(&of.card) else {
        return;
    };
    let is_copy = source.routed.as_ref().is_some_and(|r| r.copy.as_deref() == Some(copy));
    if source.state != crate::protocol::ChoiceState::Pending || !is_copy {
        return;
    }
    source.routed = None;
    source.handed_to = None;
    source.handed_note = None;
    crate::transcript::set_choice(&asker, &row, source);
}

/// A routed card of a bot that took it back or whose turn stopped: the
/// user's copy in the other chat is closed too.
fn close_copy(card: &crate::protocol::ChoiceCard, reason: &str) {
    let Some(copy) = card.routed.as_ref().and_then(|r| r.copy.as_deref()) else {
        return;
    };
    if let Some((boss, _, shown)) = crate::transcript::choice_by_id(copy) {
        if shown.state == crate::protocol::ChoiceState::Pending {
            crate::transcript::close_choice_by_bot(&boss, copy, reason);
        }
    }
}

/// An option's letter, as the card's badge shows it.
fn option_letter(i: usize) -> char {
    (b'A' + (i % 26) as u8) as char
}

/// `crew answer`'s `--pick`s and `--value`s as the card's answers: option
/// ids and field values, question by question.
fn picks_to_answers(
    card: &crate::protocol::ChoiceCard,
    picks: &[String],
    values: &[String],
) -> anyhow::Result<(Vec<Vec<String>>, Vec<Vec<String>>)> {
    let qs = &card.questions;
    let mut answers: Vec<Vec<String>> = vec![Vec::new(); qs.len()];
    let mut vals: Vec<Vec<String>> = qs
        .iter()
        .map(|q| q.fields.iter().map(|f| f.value.clone()).collect())
        .collect();
    let mut next = 0;
    for raw in picks {
        let raw = raw.trim();
        let named = raw
            .split_once('=')
            .and_then(|(n, what)| Some((n.trim().parse::<usize>().ok()?, what.trim())));
        let (qi, what) = match named {
            Some((0, _)) => anyhow::bail!("questions count from 1: --pick 1=A"),
            Some((n, what)) => (n - 1, what),
            None => match (next..qs.len()).find(|&i| !qs[i].options.is_empty()) {
                Some(qi) => (qi, raw),
                None => anyhow::bail!("more --pick than questions with options"),
            },
        };
        let Some(q) = qs.get(qi) else {
            anyhow::bail!("there is no question {}: the card has {}", qi + 1, qs.len());
        };
        if q.options.is_empty() {
            anyhow::bail!("question {} has no options; fill it with --value \"label=text\"", qi + 1);
        }
        let ids = pick_options(q, qi, what)?;
        if !q.multi && ids.len() > 1 {
            anyhow::bail!("question {} takes one pick", qi + 1);
        }
        answers[qi] = ids;
        next = qi + 1;
    }
    for raw in values {
        let Some((key, text)) = raw.split_once('=') else {
            anyhow::bail!("--value takes \"label=text\", got \"{raw}\"");
        };
        let key = key.trim().to_lowercase();
        let all: Vec<(usize, usize, &str)> = qs
            .iter()
            .enumerate()
            .flat_map(|(qi, q)| q.fields.iter().enumerate().map(move |(fi, f)| (qi, fi, f.label.as_str())))
            .collect();
        let by_label = all.iter().find(|(_, _, label)| label.trim().to_lowercase() == key);
        let by_index = || {
            let n: usize = key.strip_prefix('i')?.parse().ok()?;
            all.get(n.checked_sub(1)?)
        };
        let Some(&(qi, fi, _)) = by_label.or_else(by_index) else {
            if all.is_empty() {
                anyhow::bail!("this card has no inputs to fill");
            }
            let labels: Vec<&str> = all.iter().map(|(_, _, l)| *l).collect();
            anyhow::bail!("no input \"{}\" on the card. Its inputs: {}", key, labels.join(", "));
        };
        vals[qi][fi] = text.trim().to_string();
    }
    Ok((answers, vals))
}

/// One `--pick`'s options in question `q`: a letter (A, B…) or a label,
/// either case, several with commas on a multi question.
fn pick_options(q: &crate::protocol::ChoiceQuestion, qi: usize, what: &str) -> anyhow::Result<Vec<String>> {
    let find = |tok: &str| -> Option<String> {
        let tok = tok.trim();
        let mut chars = tok.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if c.is_ascii_alphabetic() {
                let i = (c.to_ascii_uppercase() as u8 - b'A') as usize;
                if let Some(o) = q.options.get(i) {
                    return Some(o.id.clone());
                }
            }
        }
        let low = tok.to_lowercase();
        q.options
            .iter()
            .find(|o| o.label.trim().to_lowercase() == low || o.id == tok)
            .map(|o| o.id.clone())
    };
    // A label may hold a comma of its own.
    if let Some(id) = find(what) {
        return Ok(vec![id]);
    }
    let mut ids = Vec::new();
    for tok in what.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        match find(tok) {
            Some(id) if !ids.contains(&id) => ids.push(id),
            Some(_) => {}
            None => {
                let list: Vec<String> = q
                    .options
                    .iter()
                    .enumerate()
                    .map(|(k, o)| format!("{}. {}", option_letter(k), o.label))
                    .collect();
                anyhow::bail!("no option \"{tok}\" in question {}. Its options: {}", qi + 1, list.join(", "));
            }
        }
    }
    if ids.is_empty() {
        anyhow::bail!("--pick needs an option's letter or label");
    }
    Ok(ids)
}

/// `crew answer`: the bot a card was handed to answers it, which goes on to
/// the bot that asked as the user's answer would (held first), or sends it
/// back to the user with why. What it returns is said to that bot.
fn answer_as(
    from: &str,
    card_id: &str,
    picks: &[String],
    values: &[String],
    decline: Option<&str>,
) -> anyhow::Result<String> {
    let from = from.trim();
    let card_id = card_id.trim();
    let Some((agent, row, mut card)) = crate::transcript::choice_by_id(card_id) else {
        anyhow::bail!("no question card {card_id}");
    };
    if card.state != crate::protocol::ChoiceState::Pending || card.handed_to.as_deref() != Some(from) {
        anyhow::bail!("that card was not handed to you");
    }
    if card.crew_only {
        anyhow::bail!("only the user answers this card");
    }
    if card.routed.as_ref().is_some_and(|r| r.copy.is_some()) {
        anyhow::bail!("you put this question on a card in your chat; the user answers it");
    }
    let asker = bot_name(&agent);
    if let Some(reason) = decline {
        card.handed_to = None;
        card.handed_note = None;
        card.routed = None;
        card.declined = Some(crate::protocol::HandDeclined {
            by: from.to_string(),
            reason: reason.trim().to_string(),
        });
        crate::transcript::set_choice(&agent, &row, card);
        return Ok(format!("Sent card {card_id} back to the user; {asker} waits for their answer."));
    }
    if picks.is_empty() && values.is_empty() {
        anyhow::bail!("answer with --pick or --value, or send it back with --decline \"reason\"");
    }
    let (answers, vals) = picks_to_answers(&card, picks, values)?;
    answer_choice_by(&agent, &row, answers, vals, Vec::new(), false, Vec::new(), Vec::new(), Some(from), "")?;
    Ok(format!("Answered card {card_id}; it goes to {asker}."))
}

/// Answers still held when the daemon stopped go on once the bots are up.
/// Their `crew ask` is gone, so each goes as a message.
fn release_held_answers() {
    let held = crate::transcript::held_choices();
    if held.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        for (agent, message_id) in held {
            release_answer(&agent, &message_id);
        }
    });
}

fn now_ms_u64() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// `/compact`, `/context`: a CLI command, which reads as one only when the
/// prompt starts with it. A path is not one.
pub(crate) fn is_slash_command(text: &str) -> bool {
    text.strip_prefix('/')
        .and_then(|rest| rest.split(char::is_whitespace).next())
        .is_some_and(|name| !name.is_empty() && !name.contains('/'))
}

/// `then` goes on the bot with the turn, and stays with the caller when the
/// turn does not start. `msg_id` is the row the delivery shows as.
fn start_delivery(
    start: Starting,
    text: &str,
    newline: bool,
    origin: TurnOrigin,
    msg_id: Option<&str>,
    joined_ids: &[String],
    then: &mut VecDeque<SerialJob>,
    prompt: Vec<PendingDelivery>,
) -> anyhow::Result<()> {
    let id = start.0.clone();
    let id = id.as_str();
    let asked = text;
    // A bot left waiting on allow / deny moves on without an answer: what
    // waited on that turn goes out now, not after this one.
    if matches!(live_status(id), Ok(AgentStatus::Blocked)) {
        let held = serial_board()
            .lock()
            .ok()
            .and_then(|mut board| board.queues.remove(id))
            .unwrap_or_default();
        release(held);
    }
    // Teammates' replies in front of a command turn it into words. They wait
    // for the next prompt instead.
    let pending = if is_slash_command(text) {
        Vec::new()
    } else {
        take_handoffs(id)
    };
    let text = if pending.is_empty() {
        text.to_string()
    } else {
        crate::protocol::attach_after_marker(text, &render_handoffs(&pending))
    };
    // A bot is never handed a live secret's value, whoever wrote it.
    let text = crate::secrets::redact(&text).into_owned();
    // These rows are already the prompt. A prompt-mode CLI also reads the
    // live chat, and they must not be in both.
    let mut skip_rows: Vec<String> = joined_ids
        .iter()
        .filter(|id| !id.is_empty())
        .cloned()
        .collect();
    if let Some(id) = msg_id {
        if !id.is_empty() && !skip_rows.iter().any(|row| row == id) {
            skip_rows.push(id.to_string());
        }
    }
    for handoff in &pending {
        if let Some(row) = &handoff.row {
            if !skip_rows.iter().any(|id| id == row) {
                skip_rows.push(row.clone());
            }
        }
    }
    let peer = asked_by(&origin, id).or_else(|| crate::remote::waking_job_peer(id, &origin));
    let prev_peer = crate::transcript::set_peer(id, peer);
    let prev_origin = get_origin(id);
    let epoch = serial_epoch(id);
    let recorded = note_turn_started(id, asked, &text, msg_id, &origin, epoch);
    set_origin(id, origin);
    let from_user = msg_id
        .into_iter()
        .chain(joined_ids.iter().map(String::as_str))
        .any(|row| crate::transcript::is_user_line(id, row));
    let waiting = team_held().lock().is_ok_and(|set| set.contains(id));
    let prev_asked = note_asked_while_waiting(id, from_user && waiting);
    // Before the CLI can print. A line that arrives first has to land on this
    // record, or a stop would treat an answered prompt as unheard.
    let armed = remember_prompt(id, prompt);
    let started = deliver(id, &text, newline, &skip_rows);
    match &started {
        Ok(()) => {
            if let Ok(mut map) = turn_starts().lock() {
                map.insert(id.to_string(), Instant::now());
            }
            follow_turn(id, epoch, std::mem::take(then));
            if recorded.is_some() {
                note_followers(id);
            }
        }
        Err(_) => {
            // The turn it would have replaced, if any, is still the one on.
            if let Some(before) = recorded {
                update_waits(id, |saved| saved.turn = before);
            }
            if armed {
                forget_prompt(id);
            }
            restore_handoffs(id, pending);
            note_asked_while_waiting(id, prev_asked);
            crate::transcript::cancel_expect(id);
            // A busy agent is still in the turn these belong to.
            crate::transcript::set_peer(id, prev_peer);
            match prev_origin {
                Some(prev) => set_origin(id, prev),
                None => {
                    take_origin(id);
                }
            }
        }
    }
    if let Some(tell) = msg_id {
        match &started {
            Ok(()) => settle_handoff(id, tell, true),
            // Back in the inbox, still the reply's stand-in.
            Err(err) if is_busy_err(err) => {}
            Err(_) => settle_handoff(id, tell, false),
        }
    }
    drop(start);
    if started.is_ok() {
        crate::transcript::drop_pending_approval(id);
    }
    // Over already, or never begun: what waits here goes on, and a message
    // that queued while this start held the bot begins.
    if !agent_busy(id).unwrap_or(true) {
        pump_inbox(id);
    }
    started
}

fn submit_delivery(
    id: &str,
    text: &str,
    newline: bool,
    msg_id: Option<String>,
    origin: TurnOrigin,
) -> anyhow::Result<()> {
    submit_delivery_then(
        id,
        text,
        newline,
        msg_id,
        false,
        origin,
        &mut VecDeque::new(),
    )
}

/// `then` is the rest of a chain waiting on this delivery's turn. It is taken
/// when the delivery starts or queues, and left with the caller when it fails.
fn submit_delivery_then(
    id: &str,
    text: &str,
    newline: bool,
    msg_id: Option<String>,
    joins: bool,
    origin: TurnOrigin,
    then: &mut VecDeque<SerialJob>,
) -> anyhow::Result<()> {
    // A bot being removed starts nothing new either, not only queues nothing.
    if is_closing(id) {
        return Err(closing_error(id));
    }
    // Lines the CLI never answered sit parked at the front. The next line the
    // user types takes them along, instead of leaving them there.
    if joins && inbox_front_parked(id) {
        enqueue_delivery(id, text, newline, msg_id, joins, origin, then)?;
        unpark_prefix(id);
        pump_inbox_inner(id);
        return Ok(());
    }
    if !agent_busy(id)? {
        if let Some(start) = claim_start(id) {
            match start_delivery(
                start,
                text,
                newline,
                origin.clone(),
                msg_id.as_deref(),
                &[],
                then,
                one_prompt(text, newline, msg_id.as_deref(), joins, &origin, then),
            ) {
                Err(err) if is_busy_err(&err) => {}
                started => return started,
            }
        }
    }
    // A teammate's tell waiting behind a parked line: only the user's own line
    // released a parked one, so every tell queued behind it stayed for good.
    // It is not "never answered" any more once a teammate asks again.
    let teammate_tell = !joins && !origin.from.is_empty() && origin.from != "user" && origin.from != "crew";
    enqueue_delivery(id, text, newline, msg_id, joins, origin, then)?;
    if teammate_tell {
        unpark_prefix(id);
    }
    // The turn that was in the way, or a start under way, can finish before
    // the push and find nothing to start. Nothing else would start this one.
    pump_inbox_inner(id);
    Ok(())
}

/// A user's message right after `halt_turn`. It starts now, or, when another
/// start got in after the halt, waits first in line rather than behind what
/// was already waiting. The inbox limit does not apply: it stands in for the
/// turn it stopped.
fn steer_delivery(
    id: &str,
    text: &str,
    msg_id: String,
    then: &mut VecDeque<SerialJob>,
) -> anyhow::Result<()> {
    if !agent_busy(id)? {
        if let Some(start) = claim_start(id) {
            match start_delivery(
                start,
                text,
                true,
                TurnOrigin::user(),
                Some(&msg_id),
                &[],
                then,
                one_prompt(
                    text,
                    true,
                    Some(&msg_id),
                    !is_slash_command(text),
                    &TurnOrigin::user(),
                    then,
                ),
            ) {
                Err(err) if is_busy_err(&err) => {}
                started => return started,
            }
        }
    }
    crate::transcript::set_queued(id, &msg_id, true);
    if let Ok(mut map) = inbox().lock() {
        map.entry(id.to_string())
            .or_default()
            .push_front(PendingDelivery {
                text: text.to_string(),
                newline: true,
                msg_id: Some(msg_id),
                // What was waiting keeps its place for after the steer.
                joins: false,
                origin: TurnOrigin::user(),
                then: std::mem::take(then),
                parked: false,
            });
    }
    note_parked(id, parked_ids(id));
    pump_inbox_inner(id);
    Ok(())
}

/// A steer on a turn whose CLI never answered: that prompt, put back parked
/// at the front, goes again together with the steer, ahead of what was
/// waiting, which keeps its place. It was sent, not done. Started alone, the
/// steer left the earlier line parked as waiting until the user sent it again.
fn steer_with_unanswered(
    id: &str,
    text: &str,
    msg_id: String,
    then: &mut VecDeque<SerialJob>,
) -> anyhow::Result<()> {
    let mut run: Vec<PendingDelivery> = Vec::new();
    if let Ok(mut map) = inbox().lock() {
        if let Some(q) = map.get_mut(id) {
            while let Some(mut item) = q.pop_front_if(|item| item.parked) {
                item.parked = false;
                run.push(item);
            }
        }
    }
    note_parked(id, parked_ids(id));
    run.push(PendingDelivery {
        text: text.to_string(),
        newline: true,
        msg_id: Some(msg_id),
        joins: true,
        origin: TurnOrigin::user(),
        then: std::mem::take(then),
        parked: false,
    });
    if !agent_busy(id)? {
        if let Some(start) = claim_start(id) {
            start_run(id, start, run);
            return Ok(());
        }
    }
    // Something started first: the run waits at the front, ready.
    if let Ok(mut map) = inbox().lock() {
        let q = map.entry(id.to_string()).or_default();
        for item in run.into_iter().rev() {
            q.push_front(item);
        }
    }
    pump_inbox_inner(id);
    Ok(())
}

/// `id`'s turn is over: what waited on that turn goes on, and the next message
/// for `id` starts. Neither waits on the other.
pub(crate) fn pump_inbox(id: &str) {
    advance_serial(id);
    pump_inbox_inner(id);
}

/// Start the prompt `retry_unheard` or `retry_lost_session` put back. The
/// turn is not over, so what waits on it is not released here; the retried
/// turn's end does that.
pub(crate) fn resend_unheard(id: &str) {
    pump_inbox_inner(id);
}

fn pump_inbox_inner(id: &str) {
    match agent_busy(id) {
        Ok(false) => {}
        Ok(true) => return,
        // Exited or gone: nothing queued here will start. A chain riding on it
        // goes on without this bot, as past a delivery that failed.
        Err(_) => {
            let chains: Vec<VecDeque<SerialJob>> = inbox()
                .lock()
                .ok()
                .and_then(|mut map| {
                    map.get_mut(id).map(|q| {
                        q.iter_mut()
                            .map(|item| std::mem::take(&mut item.then))
                            .collect()
                    })
                })
                .unwrap_or_default();
            for chain in chains {
                release(chain);
            }
            return;
        }
    }
    // Its CLI needs a login: what is queued waits for it.
    if waits_for_login(id) {
        return;
    }
    // Claimed before the pop, so two pumps cannot start this bot's queue out
    // of order.
    let Some(start) = claim_start(id) else {
        return;
    };
    let mut run = next_run(id);
    if run.first().is_none() {
        // A parked user line stays until the user sends. A restored tell is
        // not that line, and it does not start ahead of one.
        if inbox_front_parked(id) {
            return;
        }
        let Some(tell) = pop_recovered_tell(id) else {
            return;
        };
        let text = tell.text.clone();
        let origin = tell.origin.clone();
        let msg_id = tell.msg_id.clone();
        let joined: Vec<String> = msg_id.iter().cloned().collect();
        let newline = tell.newline;
        let prompt = vec![tell.clone()];
        let mut then = VecDeque::new();
        match start_delivery(
            start,
            &text,
            newline,
            origin,
            msg_id.as_deref(),
            &joined,
            &mut then,
            prompt,
        ) {
            Ok(()) => unmark(id, &tell),
            Err(_) => push_recovered_front(id, tell),
        }
        return;
    }
    start_run(id, start, run);
}

/// Start `run`, the lines that go as one prompt. A run that cannot start goes
/// back to the front of the line.
fn start_run(id: &str, start: Starting, mut run: Vec<PendingDelivery>) {
    let Some(first) = run.first() else {
        return;
    };
    // What the user said in a row while the bot was busy is one prompt: the
    // bot starts on all of it, and none of it stays "waiting" behind the first.
    let text = run_text(&run);
    let (newline, origin, msg_id) = (first.newline, run_origin(&run), first.msg_id.clone());
    let joined_ids: Vec<String> = run.iter().filter_map(|item| item.msg_id.clone()).collect();
    // Cloned before `then` is taken, so a silent stop can put each line back
    // with what it carried.
    let prompt = run.clone();
    let named: Vec<usize> = run.iter().map(|item| item.then.len()).collect();
    let mut then: VecDeque<SerialJob> = run
        .iter_mut()
        .flat_map(|item| std::mem::take(&mut item.then))
        .collect();
    match start_delivery(
        start,
        &text,
        newline,
        origin,
        msg_id.as_deref(),
        &joined_ids,
        &mut then,
        prompt,
    ) {
        Ok(()) => {
            for item in &run {
                unmark(id, item);
            }
        }
        // Back one by one, each with what it carried, so each can still be
        // cancelled on its own.
        Err(err) if is_busy_err(&err) => {
            for (item, n) in run.iter_mut().zip(named) {
                item.then = then.drain(..n).collect();
            }
            if let Ok(mut map) = inbox().lock() {
                let q = map.entry(id.to_string()).or_default();
                for item in run.into_iter().rev() {
                    q.push_front(item);
                }
            }
        }
        // The turn did not start. Put the lines back at the front, still
        // waiting. Clearing the mark here dropped a line the user had not
        // gotten through, and pumping again walked into the same failure.
        Err(err) => {
            for (item, n) in run.iter_mut().zip(named) {
                item.then = then.drain(..n).collect();
            }
            if let Ok(mut map) = inbox().lock() {
                let q = map.entry(id.to_string()).or_default();
                for item in run.into_iter().rev() {
                    q.push_front(item);
                }
            }
            eprintln!("[crew] inbox {id}: {err:#}");
        }
    }
}

/// The next delivery waiting for `id`, with the lines the user typed after it
/// when it is one of theirs.
fn next_run(id: &str) -> Vec<PendingDelivery> {
    let mut run = Vec::new();
    let Ok(mut map) = inbox().lock() else {
        return run;
    };
    let Some(q) = map.get_mut(id) else {
        return run;
    };
    let Some(first) = q.front() else {
        return run;
    };
    // Put back because the CLI never answered. Leave it until the user sends
    // another line or asks to send it now.
    if first.parked {
        return run;
    }
    let Some(first) = q.pop_front() else {
        return run;
    };
    let joins = first.joins;
    let teammate = from_teammate(&first);
    let from = first.origin.from.clone();
    run.push(first);
    if joins {
        while let Some(more) = q.pop_front_if(|next| next.joins && !next.parked) {
            run.push(more);
        }
    } else if teammate {
        // What the same teammate sent while this bot was busy is one turn:
        // a later report has often made an earlier one stale already.
        let rest = std::mem::take(q);
        for item in rest {
            if !item.parked && from_teammate(&item) && item.origin.from == from {
                run.push(item);
            } else {
                q.push_back(item);
            }
        }
    }
    run
}

/// A tell or a reply from another bot, not a line the user typed or Crew's
/// own word.
fn from_teammate(item: &PendingDelivery) -> bool {
    let from = item.origin.from.as_str();
    !item.joins && !from.is_empty() && from != "user" && from != "crew"
}

/// One prompt for a run of deliveries. Several from one teammate say which
/// came later, so the bot follows the newest where they differ.
fn run_text(run: &[PendingDelivery]) -> String {
    let teammate = run.len() > 1 && run.first().is_some_and(from_teammate);
    let mut out = String::new();
    for (i, item) in run.iter().enumerate() {
        if i > 0 {
            out.push_str("\n\n");
            if teammate {
                out.push_str(&crate::protocol::system_envelope(&format!(
                    "{} sent this later, while you were busy. Where it differs from what they sent above, it replaces that.",
                    item.origin.from
                )));
                out.push_str("\n\n");
            }
        }
        out.push_str(&item.text);
    }
    out
}

/// Whose reply this run's turn owes: the newest delivery in it that asked
/// for one, else the first.
fn run_origin(run: &[PendingDelivery]) -> TurnOrigin {
    run.iter()
        .rev()
        .find(|item| item.origin.reply_agent.is_some())
        .or_else(|| run.first())
        .map(|item| item.origin.clone())
        .unwrap_or_default()
}

/// `item`'s row stops showing as waiting.
fn unmark(id: &str, item: &PendingDelivery) {
    if let Some(mid) = &item.msg_id {
        crate::transcript::set_queued(id, mid, false);
        forget_wait(id, mid);
    }
}

/// Take back `msg_id` while it waits in `id`'s inbox, row and all. Another
/// chat's chain riding on it goes on without this bot, and a reply it held is
/// the answer again.
fn cancel_queued(id: &str, msg_id: &str) -> anyhow::Result<()> {
    let item = inbox().lock().ok().and_then(|mut map| {
        let q = map.get_mut(id)?;
        let at = q.iter().position(|d| d.msg_id.as_deref() == Some(msg_id))?;
        q.remove(at)
    });
    let Some(item) = item else {
        anyhow::bail!("that message is no longer waiting");
    };
    settle_handoff(id, msg_id, false);
    crate::transcript::remove_row(id, msg_id);
    forget_wait(id, msg_id);
    release(item.then);
    Ok(())
}

/// The user takes back their own waiting line. From one that carries a card's
/// close they take back only the line and their words: the card stays closed,
/// so its place keeps the plain notice, with no row left to take back.
fn cancel_by_user(id: &str, msg_id: &str) -> anyhow::Result<()> {
    let Some(notice) = close_notice(id, msg_id, "") else {
        cancel_queued(id, msg_id)?;
        reopen_card_of_answer(id, msg_id);
        return Ok(());
    };
    {
        let mut map = inbox()
            .lock()
            .map_err(|_| anyhow::anyhow!("inbox lock poisoned"))?;
        let item = map
            .get_mut(id)
            .and_then(|q| q.iter_mut().find(|d| d.msg_id.as_deref() == Some(msg_id)))
            .context("that message is no longer waiting")?;
        item.msg_id = None;
        item.text = notice;
    }
    settle_handoff(id, msg_id, false);
    crate::transcript::remove_row(id, msg_id);
    forget_wait(id, msg_id);
    Ok(())
}

/// Rewrite `msg_id`, a line the user typed that still waits in `id`'s inbox,
/// in its place.
fn edit_queued(id: &str, msg_id: &str, text: &str) -> anyhow::Result<()> {
    if text.trim().is_empty() {
        anyhow::bail!("an edited message needs text");
    }
    let roster = roster_vec();
    {
        let mut map = inbox()
            .lock()
            .map_err(|_| anyhow::anyhow!("inbox lock poisoned"))?;
        let item = map
            .get_mut(id)
            .and_then(|q| q.iter_mut().find(|d| d.msg_id.as_deref() == Some(msg_id)));
        let Some(item) = item else {
            anyhow::bail!("that message is no longer waiting");
        };
        // The line a card's close left shows only the user's words; the bot
        // gets them inside the notice that the card was closed.
        let sent_as = |words: &str| close_notice(id, msg_id, words).unwrap_or_else(|| words.to_string());
        // Only a row that shows all the bot will get: not a choice answer with
        // its secrets masked, nor a note the daemon wrote. The hint is optional.
        let old = crate::transcript::text_of(id, msg_id).filter(|old| {
            let plain = sent_as(old);
            let hinted = crate::config::with_mention_hint(&plain, id, &roster);
            item.origin == TurnOrigin::user() && (item.text == plain || item.text == hinted)
        });
        if old.is_none() {
            anyhow::bail!("that message can't be edited");
        }
        let new = sent_as(text);
        item.text = crate::config::with_mention_hint(&new, id, &roster);
        // A line that went alone, a steer or a command, stays alone.
        item.joins &= !is_slash_command(&new);
    }
    // Off the inbox lock: it writes a file.
    crate::transcript::set_text(id, msg_id, text);
    Ok(())
}

/// Send `msg_id` now. It leaves on its own, ahead of whatever else is waiting.
/// A turn that is already running stops for it, as a steer does. A terminal
/// can't be stopped mid-turn, so there this line is first when the turn ends.
fn send_queued_now(id: &str, msg_id: &str) -> anyhow::Result<()> {
    let mut item = {
        let mut map = inbox().lock().expect("inbox mutex");
        let Some(q) = map.get_mut(id) else {
            anyhow::bail!("that message is no longer waiting");
        };
        let Some(at) = q.iter().position(|d| d.msg_id.as_deref() == Some(msg_id)) else {
            anyhow::bail!("that message is no longer waiting");
        };
        let Some(mut item) = q.remove(at) else {
            anyhow::bail!("that message is no longer waiting");
        };
        // A tell or a note the daemon wrote is not a line the user can send on.
        if item.origin != TurnOrigin::user() {
            q.insert(at, item);
            anyhow::bail!("that message can't be sent now");
        }
        item.parked = false;
        item
    };
    let busy = agent_busy(id).and_then(|busy| {
        if busy && is_headless(id) {
            let left_open = let_go_asks(id);
            halt_turn(id, false)?;
            note_cards_left_open(id, &left_open);
            agent_busy(id)
        } else {
            Ok(busy)
        }
    });
    match busy {
        Ok(false) => {
            if let Some(start) = claim_start(id) {
                let text = item.text.clone();
                let newline = item.newline;
                let origin = item.origin.clone();
                let mid = item.msg_id.clone();
                let joins = item.joins;
                let mut then = std::mem::take(&mut item.then);
                let prompt = one_prompt(&text, newline, mid.as_deref(), joins, &origin, &then);
                match start_delivery(
                    start,
                    &text,
                    newline,
                    origin,
                    mid.as_deref(),
                    &[],
                    &mut then,
                    prompt,
                ) {
                    Ok(()) => {
                        if let Some(mid) = mid.as_deref() {
                            crate::transcript::set_queued(id, mid, false);
                            forget_wait(id, mid);
                        }
                        return Ok(());
                    }
                    Err(err) if is_busy_err(&err) => {
                        item.then = then;
                    }
                    Err(err) => {
                        item.then = then;
                        put_queued_front(id, item);
                        return Err(err);
                    }
                }
            }
        }
        Ok(true) => {}
        Err(err) => {
            put_queued_front(id, item);
            return Err(err);
        }
    }
    put_queued_front(id, item);
    pump_inbox_inner(id);
    Ok(())
}

fn put_queued_front(id: &str, item: PendingDelivery) {
    if let Some(mid) = item.msg_id.as_deref() {
        crate::transcript::set_queued(id, mid, true);
    }
    let saved = item.clone();
    if let Ok(mut map) = inbox().lock() {
        map.entry(id.to_string()).or_default().push_front(item);
    }
    remember_tell(id, &saved);
    note_parked(id, parked_ids(id));
}

fn inbox_is_empty(id: &str) -> bool {
    inbox()
        .lock()
        .ok()
        .map(|m| m.get(id).map(|q| q.is_empty()).unwrap_or(true))
        .unwrap_or(true)
}

#[derive(Clone, Debug)]
struct SerialJob {
    to: String,
    kind: SerialKind,
}

#[derive(Clone, Debug)]
enum SerialKind {
    Tell {
        from: String,
        text: String,
        origin: Option<TurnOrigin>,
    },
}

struct SerialBoard {
    /// What waits on each bot's turn in progress: the tells it ran, and the
    /// rest of a chain it is part of.
    queues: HashMap<String, VecDeque<SerialJob>>,
    /// Bots whose next turn is being started. One start at a time per bot: only
    /// the one under way sets the turn's origin and peer, and what waits on the
    /// bot stays put until that turn is up.
    starting: HashSet<String>,
    /// Bumped when an agent's chain is cleared. A tell that observed an older
    /// value belongs to a turn that was stopped.
    epoch: HashMap<String, u64>,
}

fn serial_board() -> &'static Mutex<SerialBoard> {
    SERIAL.get_or_init(|| {
        Mutex::new(SerialBoard {
            queues: HashMap::new(),
            starting: HashSet::new(),
            epoch: HashMap::new(),
        })
    })
}

/// A turn being started on the bot it names. Dropping it lets the next start in.
struct Starting(String);

impl Drop for Starting {
    fn drop(&mut self) {
        if let Ok(mut board) = serial_board().lock() {
            board.starting.remove(&self.0);
        }
    }
}

/// None while another start is under way on `agent`, or it is being
/// removed: a removal that looks after the mark sees this start
/// (`subs::busy`), and one marked first starts nothing.
fn claim_start(agent: &str) -> Option<Starting> {
    let mut board = serial_board().lock().ok()?;
    if is_closing(agent) {
        return None;
    }
    board
        .starting
        .insert(agent.to_string())
        .then(|| Starting(agent.to_string()))
}

fn is_starting(agent: &str) -> bool {
    serial_board()
        .lock()
        .is_ok_and(|board| board.starting.contains(agent))
}

fn serial_epoch(agent: &str) -> u64 {
    serial_board()
        .lock()
        .ok()
        .and_then(|board| board.epoch.get(agent).copied())
        .unwrap_or(0)
}

fn queue_serial_after(agent: &str, jobs: VecDeque<SerialJob>) {
    follow_turn(agent, serial_epoch(agent), jobs);
}

/// `jobs` wait on `agent`'s turn, unless a stop came in since `epoch`: what
/// the stop ended does not come back after it.
fn follow_turn(agent: &str, epoch: u64, mut jobs: VecDeque<SerialJob>) {
    let Ok(mut board) = serial_board().lock() else {
        return;
    };
    if agent.is_empty() || jobs.is_empty() || board.epoch.get(agent).copied().unwrap_or(0) != epoch
    {
        return;
    }
    // This message stays contiguous, ahead of work already waiting here.
    let q = board.queues.entry(agent.to_string()).or_default();
    jobs.append(q);
    *q = jobs;
}

/// A stop: nothing waiting on this turn answers it. The tells the bot ran in
/// it are not waiting on an answer: `crew tell` already said "ok", and the bot
/// went on as if they were sent. They go out now.
fn clear_serial_after(agent: &str) {
    release(end_serial(agent));
}

/// The board's part of a stop: what waited on the turn is taken off and the
/// epoch moves, so nothing from before can attach again. Returns the tells
/// the bot ran.
fn end_serial(agent: &str) -> VecDeque<SerialJob> {
    let (epoch, jobs) = {
        let Ok(mut board) = serial_board().lock() else {
            return VecDeque::new();
        };
        let jobs = board.queues.remove(agent).unwrap_or_default();
        let epoch = board.epoch.entry(agent.to_string()).or_insert(0);
        *epoch = epoch.wrapping_add(1);
        (*epoch, jobs)
    };
    note_turn_over(agent);
    note_epoch(agent, epoch);
    jobs
}

/// A tell from a bot that is still answering. If `to` is already in that bot's
/// chain, keep the single slot (and use this text). Otherwise append it.
/// Returns false when `epoch` is stale, so a stop that already cleared the
/// chain does not put the tell back.
fn defer_tell_if_epoch(
    anchor: &str,
    epoch: u64,
    to: &str,
    from: &str,
    text: &str,
    origin: Option<TurnOrigin>,
) -> bool {
    let Ok(mut board) = serial_board().lock() else {
        return false;
    };
    if board.epoch.get(anchor).copied().unwrap_or(0) != epoch {
        return false;
    }
    if let Some(q) = board.queues.get_mut(anchor) {
        for job in q.iter_mut() {
            if job.to != to {
                continue;
            }
            let SerialKind::Tell {
                from: slot_from,
                text: slot_text,
                origin: slot_origin,
            } = &mut job.kind;
            *slot_from = from.to_string();
            *slot_text = text.to_string();
            *slot_origin = origin;
            return true;
        }
    }
    board
        .queues
        .entry(anchor.to_string())
        .or_default()
        .push_back(SerialJob {
            to: to.to_string(),
            kind: SerialKind::Tell {
                from: from.to_string(),
                text: text.to_string(),
                origin,
            },
        });
    true
}

/// `anchor` ran `crew tell` to `to` in the turn it is in: it waits on that
/// turn until it ends.
fn tells_after(anchor: &str, to: &str) -> bool {
    serial_board()
        .lock()
        .ok()
        .and_then(|board| {
            board
                .queues
                .get(anchor)
                .map(|q| q.iter().any(|j| j.to == to))
        })
        .unwrap_or(false)
}

fn defer_tell(anchor: &str, to: &str, from: &str, text: &str, origin: Option<TurnOrigin>) {
    let epoch = serial_epoch(anchor);
    let _ = defer_tell_if_epoch(anchor, epoch, to, from, text, origin);
}

/// `defer_tell_if_epoch`, with the turn's record brought up to date.
fn defer_tell_saved(
    anchor: &str,
    epoch: u64,
    to: &str,
    from: &str,
    text: &str,
    origin: Option<TurnOrigin>,
) -> bool {
    let deferred = defer_tell_if_epoch(anchor, epoch, to, from, text, origin);
    if deferred {
        note_followers(anchor);
    }
    deferred
}

/// What waits on `agent`'s turn, unless a turn is still being started there.
fn take_followers(agent: &str) -> VecDeque<SerialJob> {
    let Ok(mut board) = serial_board().lock() else {
        return VecDeque::new();
    };
    if board.starting.contains(agent) {
        return VecDeque::new();
    }
    board.queues.remove(agent).unwrap_or_default()
}

/// `start`'s turn is over: what waited on it goes on.
fn advance_serial(start: &str) {
    if matches!(
        live_status(start),
        Ok(AgentStatus::Working | AgentStatus::Blocked)
    ) {
        return;
    }
    release(take_followers(start));
}

/// What waited on a turn that is over: the tells the bot ran. Each is work it
/// handed out, so they all start now and none waits on another.
fn release(jobs: VecDeque<SerialJob>) {
    // Off the board and not yet a turn or a line in the inbox: on its way.
    // Counted until each one is through, sent or not.
    let _on_its_way: Vec<Arriving> = jobs.iter().map(|job| Arriving::new(&job.to)).collect();
    #[cfg(test)]
    daemon_tests::slow_release(&jobs);
    for job in jobs {
        run_chain(VecDeque::from([job]));
    }
}

/// Tells taken off the serial board that have not reached their bot yet, by
/// the bot they go to. Between a teammate's turn ending and the tell back
/// starting the asker's turn, the asker is idle, waits on nobody and has an
/// empty inbox: this is what says its answer is still coming.
fn arriving() -> &'static Mutex<HashMap<String, usize>> {
    static ARRIVING: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    ARRIVING.get_or_init(Default::default)
}

/// One tell on its way to a bot. Dropped when the delivery is over, however
/// it went (started, queued, refused, the bot removed, a panic), so the count
/// never stays up.
struct Arriving(String);

impl Arriving {
    fn new(to: &str) -> Self {
        let mut map = arriving().lock().unwrap_or_else(|e| e.into_inner());
        *map.entry(to.to_string()).or_default() += 1;
        Arriving(to.to_string())
    }
}

impl Drop for Arriving {
    fn drop(&mut self) {
        let mut map = arriving().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = map.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                map.remove(&self.0);
            }
        }
    }
}

/// A `crew tell` to `id` that has not reached it yet: waiting on the turn of
/// the bot that ran it, or taken off the board and on its way.
fn tell_on_its_way(id: &str) -> bool {
    if arriving().lock().is_ok_and(|map| map.contains_key(id)) {
        return true;
    }
    serial_board()
        .lock()
        .is_ok_and(|board| board.queues.values().flatten().any(|job| job.to == id))
}

/// Deliver the head. The rest rides with that delivery and goes on when its
/// turn ends, so the chain stays A, then B, then C. A head that cannot be
/// delivered is skipped.
fn run_chain(mut chain: VecDeque<SerialJob>) {
    while let Some(job) = chain.pop_front() {
        let SerialKind::Tell { from, text, origin } = &job.kind;
        match tell_agent_origin(from, &job.to, text, origin.clone(), false, &mut chain) {
            Ok(()) => return,
            Err(err) => {
                eprintln!("[crew] serial -> {}: {err:#}", job.to);
                // The bot was told this one was sent. It does not go quietly.
                undelivered(from, &job.to, &err);
            }
        }
    }
}

/// A `crew tell` the bot got "ok" for, that could not go after all.
fn undelivered(from: &str, to: &str, err: &anyhow::Error) {
    if !known_agent(from) {
        return;
    }
    crate::transcript::push_system(from, "crew", &undelivered_line(to, &err.to_string()), None);
}

/// A message that could not reach `to`, and on the next line why.
fn undelivered_line(to: &str, why: &str) -> String {
    let name = agent_config(to)
        .map(|cfg| cfg.display_name().to_string())
        .unwrap_or_else(|| to.to_string());
    if crate::paths::locale() == "en" {
        format!("Could not deliver the message to {name}.\n{why}")
    } else {
        format!("{name}에게 메시지를 전달하지 못했어요.\n{why}")
    }
}

fn roster_vec() -> Vec<AgentConfig> {
    let cfgs = configs().lock().expect("configs mutex");
    let mut v: Vec<AgentConfig> = cfgs.values().cloned().collect();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    v
}

fn save_state() -> anyhow::Result<()> {
    let agents = roster_vec();
    Config {
        agents: agents.clone(),
    }
    .save()?;
    let _ = write_roster(&agents);
    Ok(())
}

fn snapshot_event() -> Event {
    Event::Agents {
        agents: list_agents(),
    }
}

pub fn emit_frame(session: &PtySession) {
    {
        let map = match agents().lock() {
            Ok(m) => m,
            Err(_) => return,
        };
        match map.get(&session.id) {
            Some(LiveAgent::Pty(current)) if std::ptr::eq(current.as_ref(), session) => {}
            _ => return,
        }
    }
    let ev = match session.inner.lock() {
        Ok(inner) => Event::Frame {
            agent: session.id.clone(),
            cols: inner.cols,
            rows: inner.rows,
            text: pty_agent::screen_text(&inner),
            status: inner.status,
            seq: inner.seq,
        },
        Err(_) => return,
    };
    notify_from_frame(&ev);
    let _ = events().send(ev);
}

pub fn emit_agent_frame(id: &str) {
    let (ev, watch) = {
        let map = match agents().lock() {
            Ok(m) => m,
            Err(_) => return,
        };
        match map.get(id) {
            Some(live) => (live.frame_event(), live.watch()),
            None => return,
        }
    };
    // Every change to what a bot watches is followed by a frame, from both
    // the one-shot and the kept-up CLI paths, so it is kept on disk here.
    let what: Vec<String> = watch.into_iter().map(|w| w.what).collect();
    let changed = noted_watch()
        .lock()
        .map(|mut seen| {
            let same = seen.get(id) == Some(&what);
            if !same {
                seen.insert(id.to_string(), what.clone());
            }
            !same
        })
        .unwrap_or(false);
    if changed {
        note_watch(id, &what);
    }
    notify_from_frame(&ev);
    let _ = events().send(ev);
}

/// The watch last written for each bot, so a frame that changes nothing
/// there writes nothing.
fn noted_watch() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static SEEN: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    SEEN.get_or_init(|| Mutex::new(HashMap::new()))
}

fn notify_from_frame(ev: &Event) {
    let Event::Frame { agent, status, .. } = ev else {
        return;
    };
    let prev = {
        let mut map = last_status().lock().expect("status mutex");
        let prev = map.get(agent).copied().unwrap_or(AgentStatus::Idle);
        map.insert(agent.clone(), *status);
        prev
    };
    let waits = *status == AgentStatus::Idle
        && finish_waits(agent, &waiting_map().remove(agent).unwrap_or_default());
    // A wait ends with the reply's own turn, or on the ticker. An idle frame
    // in between, with the tell or the reply still on its way, says nothing.
    let in_between = *status == AgentStatus::Idle
        && prev != AgentStatus::Working
        && team_held().lock().is_ok_and(|set| set.contains(agent));
    if waits {
        team_held().lock().ok().map(|mut set| set.insert(agent.clone()));
    } else if matches!(*status, AgentStatus::Idle | AgentStatus::Exited) && !in_between {
        team_held().lock().ok().map(|mut set| set.remove(agent));
    }
    let background = working_in_background(agent);
    let running = waits || in_between || background;
    note_owed(agent, prev, *status, running);
    let step = finish_step(&mut held_finishes().lock().expect("held finishes"), agent, prev, *status, running);
    match step {
        Some((prev, next)) => say_status(agent, prev, next),
        // The user's own question was answered; the handed-out work is not
        // done, so its finish stays held.
        None if waits && !background && prev == AgentStatus::Working && answers_while_waiting(agent) => {
            say_status(agent, prev, *status)
        }
        None => {}
    }
}

/// Bots whose running, or last, turn is the user's: a line they sent while a
/// teammate's answer was still out. Its end is the answer they wait for, so
/// it is said, and the finish of the work handed out stays held.
fn asked_while_waiting() -> &'static Mutex<HashSet<String>> {
    static ASKED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    ASKED.get_or_init(|| Mutex::new(HashSet::new()))
}

fn answers_while_waiting(id: &str) -> bool {
    asked_while_waiting().lock().is_ok_and(|set| set.contains(id))
}

/// Record whether the turn starting at `id` is one, and say what was noted.
fn note_asked_while_waiting(id: &str, asked: bool) -> bool {
    let Ok(mut set) = asked_while_waiting().lock() else {
        return false;
    };
    if asked {
        !set.insert(id.to_string())
    } else {
        set.remove(id)
    }
}

/// Held finishes that wait for a teammate.
fn team_held() -> &'static Mutex<HashSet<String>> {
    static HELD: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    HELD.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Whether `id`'s finish waits for work it handed to teammates: a `crew
/// tell`, not `--fyi`, whose answer has not come. `waiting_on` is the bot's
/// row of `waiting_map`. A turn that failed, or that left the user a question
/// card, is news now.
fn finish_waits(id: &str, waiting_on: &[String]) -> bool {
    let held = held_finishes().lock().is_ok_and(|h| h.contains(id));
    let failed = failed_waits_of(id);
    let waits = waiting_on.iter().any(|bot| !failed.contains(bot))
        || tell_deferred(id)
        // Held, and the answer is queued for this bot's next turn, is on its
        // way there, or is starting it. Said by state, not by how soon the
        // ticker looks: a slow start (a big chat read in, a slow disk) is
        // still on its way.
        || held && (!inbox_is_empty(id) || tell_on_its_way(id) || is_starting(id));
    waits && !turn_failed(id) && !crate::transcript::has_pending_choice(id)
}

/// Whether a `crew tell` from `id` waits for its turn to end before it goes.
fn tell_deferred(id: &str) -> bool {
    serial_board().lock().is_ok_and(|board| {
        board.queues.values().flatten().any(|job| {
            let SerialKind::Tell { from, .. } = &job.kind;
            from == id
        })
    })
}

/// Held finishes the user is owed: the turn that was held was not one a bot
/// waited on. A teammate that reports with `crew tell` makes the turn that
/// ends the wait look like one, and its finish is still the user's.
fn owed_finishes() -> &'static Mutex<HashSet<String>> {
    static OWED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    OWED.get_or_init(|| Mutex::new(HashSet::new()))
}

fn finish_owed(id: &str) -> bool {
    owed_finishes().lock().is_ok_and(|set| set.contains(id))
}

fn note_owed(agent: &str, prev: AgentStatus, next: AgentStatus, running: bool) {
    use AgentStatus::{Idle, Working};
    if next == Working && prev != Working {
        // A new turn with nothing held starts with nothing owed.
        let held = held_finishes().lock().is_ok_and(|h| h.contains(agent));
        if !held {
            owed_finishes().lock().ok().map(|mut set| set.remove(agent));
        }
    } else if next == Idle && prev == Working && running && !answers_a_bot(agent) {
        owed_finishes().lock().ok().map(|mut set| set.insert(agent.to_string()));
    }
}

/// Whether this turn's end is for another bot, not for the user.
fn finish_for_a_bot(id: &str) -> bool {
    answers_a_bot(id) && !finish_owed(id)
}

/// Tell the user how `agent`'s status changed, past the usual checks.
fn say_status(agent: &str, prev: AgentStatus, next: AgentStatus) {
    let name = configs()
        .lock()
        .ok()
        .and_then(|m| m.get(agent).map(|c| c.display_name().to_string()))
        .unwrap_or_else(|| agent.to_string());
    let waited = finish_for_a_bot(agent);
    let interrupted = agent_interrupted(agent);
    crate::notify::maybe_status_notify(agent, &name, prev, next, interrupted || waited);
}

/// Bots whose turn ended with background work still running (a CI watch, a
/// deploy it waits on) or with a teammate yet to answer. Their "done" waits
/// until that is over: the result is what the user is waiting for, not the
/// turn that started it.
fn held_finishes() -> &'static Mutex<HashSet<String>> {
    static HELD: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    HELD.get_or_init(|| Mutex::new(HashSet::new()))
}

/// What a status change says, given the bots whose finish is held. `None`:
/// nothing now. A turn that ends with work still running is held; the
/// finish is said once, when the bot is idle with nothing running, whether
/// a result turn came first or the work just stopped.
fn finish_step(
    held: &mut HashSet<String>,
    agent: &str,
    prev: AgentStatus,
    next: AgentStatus,
    running: bool,
) -> Option<(AgentStatus, AgentStatus)> {
    use AgentStatus::{Idle, Working};
    if next == Idle && running {
        if prev == Working {
            held.insert(agent.to_string());
        }
        return (prev != Working && prev != Idle).then_some((prev, next));
    }
    if next == Idle && held.remove(agent) {
        // The work is over: the finish that was held, once.
        return Some((Working, Idle));
    }
    if next == AgentStatus::Exited {
        held.remove(agent);
    }
    Some((prev, next))
}

/// A held finish whose work ended without a frame (a kept-up CLI's task that
/// never showed in the watch, and no result turn, or a teammate that is gone
/// and will not answer): said from the ticker. `ready` holds the bots that
/// were over on the tick before: a finish is said on the second, so the
/// moment between a wait ending and the reply starting its turn says nothing.
fn release_held_finishes(ready: &mut HashSet<String>) {
    let held: Vec<String> = match held_finishes().lock() {
        Ok(h) if !h.is_empty() => h.iter().cloned().collect(),
        _ => return,
    };
    let mut waiting = waiting_map();
    for agent in held {
        let status = live_status(&agent);
        if status.is_err() {
            held_finishes().lock().map(|mut h| h.remove(&agent)).ok();
            continue;
        }
        if status.ok() != Some(AgentStatus::Idle)
            || working_in_background(&agent)
            || finish_waits(&agent, &waiting.remove(&agent).unwrap_or_default())
        {
            ready.remove(&agent);
            continue;
        }
        if ready.insert(agent.clone()) {
            continue;
        }
        ready.remove(&agent);
        team_held().lock().ok().map(|mut set| set.remove(&agent));
        let was_held = held_finishes().lock().map(|mut h| h.remove(&agent)).unwrap_or(false);
        if was_held {
            say_status(&agent, AgentStatus::Working, AgentStatus::Idle);
        }
    }
}

/// Whether `id`'s turn, the running one or the last one, answers a bot that
/// ran `crew tell` and waits on it. That bot is woken with the reply and
/// finishes in its own chat, so this turn's end is not news for the user.
/// A turn that hands its reply over before it goes idle, such as one
/// with a background task still running, has already spent the wake by then;
/// it answered the same bot.
fn answers_a_bot(id: &str) -> bool {
    let Some(origin) = get_origin(id) else {
        return false;
    };
    let Some(asker) = asked_by(&origin, id) else {
        return false;
    };
    known_agent(&asker)
}

/// The bot that asked for this turn. A reply can be copied to a chat that did
/// not ask (the chat a chain started in), so the turn stays in this bot's
/// thread instead of a side chat with that chat.
fn asked_by(origin: &TurnOrigin, agent: &str) -> Option<String> {
    targeting::waiting_asker(origin, agent)
}

/// The wake `id`'s turn still owes: the bot that ran `crew tell` and is
/// waiting, and the origin the reply reaches it with.
fn owed_wake(origin: &TurnOrigin, id: &str) -> Option<(String, TurnOrigin)> {
    if origin.wake_spent {
        return None;
    }
    let asker = targeting::waiting_asker(origin, id)?;
    let wake = TurnOrigin {
        from: id.to_string(),
        ..TurnOrigin::default()
    };
    Some((asker, wake))
}

/// When each bot handed work to each other bot, `(asker, bot)` → a count, so
/// `waiting_on` lists them in that order.
fn asked_order() -> &'static Mutex<(u64, HashMap<(String, String), u64>)> {
    static ASKED: OnceLock<Mutex<(u64, HashMap<(String, String), u64>)>> = OnceLock::new();
    ASKED.get_or_init(|| Mutex::new((0, HashMap::new())))
}

fn note_asked(asker: &str, bot: &str) {
    unshow_failed_wait(asker, bot);
    if let Ok(mut order) = asked_order().lock() {
        order.0 += 1;
        let at = order.0;
        order.1.insert((asker.to_string(), bot.to_string()), at);
    }
}

/// For each bot that ran `crew tell` and waits on the answer, the bots it
/// waits on, in the order it asked them. A wait is the wake a turn still
/// owes (`owed_wake`): a turn under way or waiting on the user's approval,
/// a delivery not started yet, or a tell to a teammate's bot on another PC.
/// A wake that went out, or a stop that took it, ends the wait.
fn waiting_map() -> HashMap<String, Vec<String>> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    // Answered already, with work it was given still running in the
    // background: the asker is still waiting on how that ends.
    let mut answered: Vec<(String, String)> = Vec::new();
    if let Ok(map) = origins().lock() {
        for (bot, origin) in map.iter() {
            if let Some((asker, _)) = owed_wake(origin, bot) {
                pairs.push((asker, bot.clone()));
            } else if origin.wake_spent {
                if let Some(asker) = targeting::waiting_asker(origin, bot) {
                    answered.push((asker, bot.clone()));
                }
            }
        }
    }
    if !answered.is_empty() {
        if let Ok(map) = agents().lock() {
            for (asker, bot) in answered {
                if map.get(&bot).is_some_and(|a| !a.watch().is_empty()) {
                    pairs.push((asker, bot));
                }
            }
        }
    }
    let queued = |map: &HashMap<String, VecDeque<PendingDelivery>>, pairs: &mut Vec<_>| {
        for (bot, q) in map {
            for item in q {
                if item.origin.wake_spent {
                    continue;
                }
                if let Some(asker) = targeting::waiting_asker(&item.origin, bot) {
                    pairs.push((asker, bot.clone()));
                }
            }
        }
    };
    if let Ok(map) = inbox().lock() {
        queued(&map, &mut pairs);
    }
    if let Ok(map) = recovered_tells().lock() {
        queued(&map, &mut pairs);
    }
    pairs.extend(crate::remote::asked_out());
    pairs.extend(failed_wait_pairs());
    pairs.retain(|(asker, bot)| {
        asker != bot
            && known_agent(asker)
            && (crate::remote::split_id(bot).is_some() && !known_agent(bot)
                || known_agent(bot) && !matches!(live_status(bot), Ok(AgentStatus::Exited)))
    });
    let order = asked_order().lock().ok();
    let at = |pair: &(String, String)| {
        order
            .as_ref()
            .and_then(|o| o.1.get(pair).copied())
            .unwrap_or(u64::MAX)
    };
    pairs.sort_by(|a, b| at(a).cmp(&at(b)).then_with(|| a.1.cmp(&b.1)));
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for (asker, bot) in pairs {
        let list = out.entry(asker).or_default();
        if !list.contains(&bot) {
            list.push(bot);
        }
    }
    out
}

/// Tell a subscriber when a bot starts or stops waiting on another. The
/// window reads `waiting_on` with the list it polls.
pub(crate) fn sync_waiting() {
    type Seen = (HashMap<String, Vec<String>>, Vec<(String, String)>);
    static LAST: OnceLock<Mutex<Seen>> = OnceLock::new();
    let now = waiting_map();
    let live: HashSet<(String, String)> = now
        .iter()
        .flat_map(|(asker, bots)| bots.iter().map(move |b| (asker.clone(), b.clone())))
        .collect();
    let mut failed = failed_wait_pairs();
    failed.sort();
    {
        let Ok(mut last) = LAST.get_or_init(|| Mutex::new(Default::default())).lock() else {
            return;
        };
        if last.0 == now && last.1 == failed {
            return;
        }
        *last = (now, failed);
    }
    // Forget the order of pairs nobody waits on any more.
    if let Ok(mut order) = asked_order().lock() {
        order.1.retain(|pair, _| live.contains(pair));
    }
    let _ = events().send(snapshot_event());
}

/// Use up the wake `id`'s turn owes, and say what it was.
fn take_wake(id: &str) -> Option<(String, TurnOrigin)> {
    let mut map = origins().lock().ok()?;
    let origin = map.get_mut(id)?;
    let owed = owed_wake(origin, id);
    origin.wake_spent = true;
    owed
}

fn agent_interrupted(id: &str) -> bool {
    let map = match agents().lock() {
        Ok(m) => m,
        Err(_) => return false,
    };
    match map.get(id) {
        Some(LiveAgent::Headless(s)) => headless::is_interrupted(s),
        _ => false,
    }
}

/// Bots whose CLI is compacting its session right now.
fn compacting_bots() -> &'static Mutex<HashSet<String>> {
    static COMPACTING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    COMPACTING.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Mark `id` compacting or done with it. The window hears only a change.
pub fn note_compacting(id: &str, on: bool) {
    let changed = compacting_bots().lock().is_ok_and(|mut set| {
        if on {
            set.insert(id.to_string())
        } else {
            set.remove(id)
        }
    });
    if changed {
        let _ = events().send(snapshot_event());
    }
}

pub fn is_compacting(id: &str) -> bool {
    compacting_bots().lock().is_ok_and(|set| set.contains(id))
}

/// Bots whose last turn ended in an error with nothing said. A turn clears its
/// bot at the start, so this only ever names the latest turn.
fn failed_turns() -> &'static Mutex<HashSet<String>> {
    static FAILED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    FAILED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Record how `id`'s turn ended, or `false` when a new one starts. A turn
/// of `id`'s own that starts or goes well also ends its failed waits: it
/// was told of them in that prompt.
pub fn note_turn_failed(id: &str, failed: bool) {
    if let Ok(mut set) = failed_turns().lock() {
        if failed {
            set.insert(id.to_string());
        } else {
            set.remove(id);
        }
    }
    if !failed {
        let cleared = failed_waits().lock().is_ok_and(|mut map| {
            map.get_mut(id).is_some_and(|list| {
                let shown = list.iter().any(|w| w.shown);
                list.iter_mut().for_each(|w| w.shown = false);
                shown
            })
        });
        if cleared {
            sync_waiting();
        }
    }
}

/// A bot whose turn for the asker failed with nothing said: what it failed
/// on, how many times in a row, and the asker's row that says so. `shown`
/// while the asker has not run a turn or asked that bot again since: it is
/// listed failed among the bots the asker waits on. The count goes on until
/// the bot answers the asker.
struct FailedWait {
    bot: String,
    error: String,
    count: u32,
    row: Option<String>,
    shown: bool,
}

/// Asker → the bots whose turns for it failed, in the order they failed.
fn failed_waits() -> &'static Mutex<HashMap<String, Vec<FailedWait>>> {
    static FAILED: OnceLock<Mutex<HashMap<String, Vec<FailedWait>>>> = OnceLock::new();
    FAILED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn failed_waits_of(asker: &str) -> Vec<String> {
    failed_waits()
        .lock()
        .ok()
        .and_then(|map| {
            map.get(asker)
                .map(|list| list.iter().filter(|w| w.shown).map(|w| w.bot.clone()).collect())
        })
        .unwrap_or_default()
}

fn failed_wait_pairs() -> Vec<(String, String)> {
    failed_waits()
        .lock()
        .map(|map| {
            map.iter()
                .flat_map(|(asker, list)| {
                    list.iter().filter(|w| w.shown).map(move |w| (asker.clone(), w.bot.clone()))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `asker` handed `bot` work again: it waits on it, not on the failure.
fn unshow_failed_wait(asker: &str, bot: &str) {
    if let Ok(mut map) = failed_waits().lock() {
        if let Some(w) = map.get_mut(asker).and_then(|l| l.iter_mut().find(|w| w.bot == bot)) {
            w.shown = false;
        }
    }
}

/// `bot` answered `asker`: its failures are over.
fn forget_failed_wait(asker: &str, bot: &str) {
    if let Ok(mut map) = failed_waits().lock() {
        if let Some(list) = map.get_mut(asker) {
            list.retain(|w| w.bot != bot);
            if list.is_empty() {
                map.remove(asker);
            }
        }
    }
}

/// The first line of a CLI error, short enough for one line.
fn error_line(error: &str) -> String {
    let line = error.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut out: String = line.chars().take(200).collect();
    if line.chars().count() > 200 {
        out.push('…');
    }
    out
}

/// The line the asker gets for a turn that failed `count` times on `error`.
fn failed_line(error: &str, count: u32) -> String {
    let en = crate::paths::locale() == "en";
    let times = match (count, en) {
        (0 | 1, _) => String::new(),
        (n, true) => format!(" (×{n})"),
        (n, false) => format!(" ({n}번)"),
    };
    if en {
        format!("Failed with nothing said{times}: {error}")
    } else {
        format!("답 없이 실패했어요{times}: {error}")
    }
}

/// `bot`'s turn for `asker` failed with nothing said. The error is no
/// answer, so it goes to `asker` as one line saying it failed, which rides
/// in its next prompt and wakes nobody. The same error again from the same
/// bot, with no answer between, makes that line count instead of adding
/// another: the old row goes and the counted one takes the bottom. When
/// `asker` was waiting (`waited`), it shows `bot` as failed among the bots
/// it waits on.
fn note_failed_wait(asker: &str, bot: &str, error: &str, waited: bool) {
    let error = error_line(error);
    let (count, old) = {
        let Ok(mut map) = failed_waits().lock() else {
            return;
        };
        let list = map.entry(asker.to_string()).or_default();
        let at = list.iter().position(|w| w.bot == bot);
        let prior = at.map(|i| list.remove(i));
        let (count, old) = match prior {
            Some(w) if w.error == error => (w.count + 1, w.row),
            Some(w) => (1, w.row),
            None => (1, None),
        };
        list.push(FailedWait {
            bot: bot.to_string(),
            error: error.clone(),
            count,
            row: None,
            shown: waited,
        });
        (count, old)
    };
    if let Some(old) = old {
        crate::transcript::remove_row(asker, &old);
    }
    let line = failed_line(&error, count);
    let row = crate::transcript::push_handoff(asker, bot, &line).id;
    if let Ok(mut map) = failed_waits().lock() {
        if let Some(w) = map.get_mut(asker).and_then(|l| l.iter_mut().find(|w| w.bot == bot)) {
            w.row = Some(row.clone());
        }
    }
    enqueue_handoff(asker, bot, &line, Some(&row));
    sync_waiting();
}

fn turn_failed(id: &str) -> bool {
    failed_turns().lock().is_ok_and(|set| set.contains(id))
}

fn last_status() -> &'static Mutex<HashMap<String, AgentStatus>> {
    static LAST: OnceLock<Mutex<HashMap<String, AgentStatus>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What a search looks through besides the chats: the bots, whose chats
/// count, and their routines. Teammates' bots on other PCs are in the list
/// too, so their chats count.
fn search_lists<'a>(
    roster: &'a [AgentConfig],
    remote: &'a [AgentInfo],
) -> (Vec<crate::search::SearchBot<'a>>, Vec<crate::search::SearchRoutine<'a>>) {
    let bots: Vec<_> = roster
        .iter()
        .map(|a| crate::search::SearchBot {
            id: a.id.as_str(),
            name: a.name.as_str(),
            role: a.role.as_deref(),
        })
        .chain(remote.iter().map(|a| crate::search::SearchBot {
            id: a.id.as_str(),
            name: a.name.as_str(),
            role: a.role.as_deref(),
        }))
        .collect();
    let routines: Vec<_> = roster
        .iter()
        .flat_map(|a| {
            a.routines.iter().map(|r| crate::search::SearchRoutine {
                agent: a.id.as_str(),
                id: r.id.as_str(),
                name: r.name.as_str(),
                prompt: r.prompt.as_str(),
            })
        })
        .collect();
    (bots, routines)
}

/// A chat's row as a search looks at it.
fn as_found<'a>(scope: &'a str, m: &'a ChatMessage) -> crate::search::SearchMessage<'a> {
    crate::search::SearchMessage {
        scope,
        id: m.id.as_str(),
        from: m.from.as_str(),
        text: m.text.as_str(),
        ts: m.ts,
        tool: m.kind == Some(crate::protocol::MessageKind::Tool),
    }
}

fn search_corpus(query: &str) -> Vec<crate::search::SearchHit> {
    let roster = roster_vec();
    let remote = crate::remote::agent_infos();
    let (bots, routines) = search_lists(&roster, &remote);
    // Only the rows the search shows are kept, the newest of each kind, as
    // they go by: a parked chat is read from its file, a copy of every row
    // would bring them all back at once, and a broad word matches thousands.
    let mut newest = crate::search::NewestHits::new(query, &bots);
    crate::transcript::for_each_message(|scope, m| newest.offer(&as_found(scope, m)));
    let kept = newest.into_kept();
    let messages: Vec<_> = kept.iter().map(crate::search::FoundMessage::as_message).collect();
    crate::search::search(query, &bots, &routines, &messages)
}

fn open_agent(
    cfg: &AgentConfig,
    cols: u16,
    rows: u16,
    fresh_session: bool,
    roster: &[AgentConfig],
) -> anyhow::Result<LiveAgent> {
    if cfg.uses_pty() {
        Ok(LiveAgent::Pty(pty_agent::spawn(
            cfg,
            cols,
            rows,
            fresh_session,
            roster,
        )?))
    } else {
        Ok(LiveAgent::Headless(headless::open(
            cfg,
            cols,
            rows,
            fresh_session,
        )?))
    }
}

fn recovered_tells() -> &'static Mutex<HashMap<String, VecDeque<PendingDelivery>>> {
    RECOVERED_TELLS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pop_recovered_tell(id: &str) -> Option<PendingDelivery> {
    let mut map = recovered_tells().lock().ok()?;
    let q = map.get_mut(id)?;
    let item = q.pop_front()?;
    if q.is_empty() {
        map.remove(id);
    }
    Some(item)
}

fn push_recovered_front(id: &str, item: PendingDelivery) {
    if let Ok(mut map) = recovered_tells().lock() {
        map.entry(id.to_string()).or_default().push_front(item);
    }
}

fn inbox_has(id: &str, msg_id: &str) -> bool {
    inbox()
        .lock()
        .ok()
        .and_then(|map| {
            map.get(id)
                .map(|q| q.iter().any(|d| d.msg_id.as_deref() == Some(msg_id)))
        })
        .unwrap_or(false)
}

fn parked_ids(id: &str) -> Vec<String> {
    inbox()
        .lock()
        .ok()
        .and_then(|map| {
            map.get(id).map(|q| {
                q.iter()
                    .filter(|d| d.parked)
                    .filter_map(|d| d.msg_id.clone())
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn silent_retries() -> &'static Mutex<HashSet<String>> {
    SILENT_RETRIES.get_or_init(|| Mutex::new(HashSet::new()))
}

/// `true` the first time this prompt is sent again after a silent resume.
fn claim_silent_retry(id: &str, msg_ids: &[String], text: &str) -> bool {
    let key = format!("{id}\0{}\0{text}", msg_ids.join("\0"));
    let mut set = match silent_retries().lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    set.insert(key)
}

static BUSY_RETRIES: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();

/// The index of this prompt's next send again after a busy server, counted
/// from 0, or None once `max` were sent.
pub(crate) fn claim_busy_retry(id: &str, msg_ids: &[String], text: &str, max: usize) -> Option<usize> {
    let key = format!("{id}\0{}\0{text}", msg_ids.join("\0"));
    let mut map = match BUSY_RETRIES.get_or_init(|| Mutex::new(HashMap::new())).lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    let n = map.entry(key).or_insert(0);
    if *n >= max {
        return None;
    }
    *n += 1;
    Some(*n - 1)
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct AgentWaits {
    #[serde(default)]
    epoch: u64,
    #[serde(default)]
    parked: Vec<String>,
    #[serde(default)]
    tells: Vec<SavedTell>,
    /// The headless turn in flight. Written before the CLI gets the prompt and
    /// dropped when the turn is over, so one still here after a restart was
    /// cut off and runs on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn: Option<SavedTurn>,
    /// `crew tell --fyi` notes not read yet. They go on the next prompt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fyis: Vec<SavedFyi>,
    /// Background work the bot's last turn left running after it answered.
    /// A restart ends it with the CLI, so the next daemon wakes the bot once
    /// to look at it (`restart_watch_wake`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    watch: Option<SavedWatch>,
    /// One line for the work a teammate just handed this bot. A restart keeps
    /// it. It goes when the result handoff is out and nothing else is waiting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedWatch {
    /// What it was watching, as the header showed it.
    what: Vec<String>,
    /// The turn that started it: whoever asked hears the result.
    #[serde(default)]
    origin: Option<TurnOrigin>,
}

/// A note waiting for the bot's next prompt.
#[derive(Clone, Serialize, Deserialize)]
struct SavedFyi {
    from: String,
    text: String,
    /// The note's row in the bot's chat.
    #[serde(default)]
    row: Option<String>,
}

/// A turn the CLI was given and had not finished.
#[derive(Clone, Serialize, Deserialize)]
struct SavedTurn {
    /// The prompt as the CLI got it, teammates' replies included.
    text: String,
    /// The row it answers, when it has one.
    #[serde(default)]
    msg_id: Option<String>,
    origin: TurnOrigin,
    epoch: u64,
    /// How many restarts already sent it on.
    #[serde(default)]
    resumes: u32,
    /// What waits on this turn: the tells it ran and the rest of its chain.
    #[serde(default)]
    after: Vec<SavedJob>,
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedJob {
    to: String,
    from: String,
    text: String,
    #[serde(default)]
    origin: Option<TurnOrigin>,
    /// False in a file an older Crew wrote for a teammate the user @named.
    /// Those are not sent on, since Crew no longer forwards a mention.
    #[serde(default)]
    own: bool,
}

impl SavedJob {
    fn of(job: &SerialJob) -> Self {
        let SerialKind::Tell { from, text, origin } = &job.kind;
        Self {
            to: job.to.clone(),
            from: from.clone(),
            text: text.clone(),
            origin: origin.clone(),
            own: true,
        }
    }

    fn job(&self) -> SerialJob {
        SerialJob {
            to: self.to.clone(),
            kind: SerialKind::Tell {
                from: self.from.clone(),
                text: self.text.clone(),
                origin: self.origin.clone(),
            },
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedTell {
    msg_id: String,
    from: String,
    text: String,
    #[serde(default)]
    wake_spent: bool,
    epoch: u64,
    #[serde(default)]
    reply_agent: Option<String>,
    #[serde(default)]
    routine: Option<String>,
    #[serde(default)]
    skip_judgment: bool,
    #[serde(default)]
    watch_wake: bool,
}

fn waits_edit_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn load_waits(id: &str) -> AgentWaits {
    let Ok(bytes) = fs::read(paths::waits_path(id)) else {
        return AgentWaits::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn update_waits(id: &str, edit: impl FnOnce(&mut AgentWaits)) {
    let _guard = waits_edit_lock().lock().unwrap_or_else(|p| p.into_inner());
    let mut saved = load_waits(id);
    let before = serde_json::to_string(&saved).unwrap_or_default();
    edit(&mut saved);
    let after = serde_json::to_string(&saved).unwrap_or_default();
    if before == after {
        return;
    }
    let path = paths::waits_path(id);
    let empty = saved.epoch == 0
        && saved.parked.is_empty()
        && saved.tells.is_empty()
        && saved.turn.is_none()
        && saved.fyis.is_empty()
        && saved.watch.is_none()
        && saved.task.is_none();
    if empty {
        let _ = fs::remove_file(&path);
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec(&saved) {
        let _ = paths::write_atomic(&path, &bytes);
    }
}

/// The waits file of `id`, so two homes in tests do not share one cache entry.
fn task_cache_key(id: &str) -> String {
    paths::waits_path(id).to_string_lossy().into_owned()
}

fn task_cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The line kept for `id`. The list is read often, so a miss is the only
/// time this touches the disk. A restart starts with an empty cache.
fn task_of(id: &str) -> Option<String> {
    let key = task_cache_key(id);
    if let Some(hit) = task_cache().lock().ok().and_then(|cache| cache.get(&key).cloned()) {
        return hit;
    }
    let task = load_waits(id).task.filter(|line| !line.is_empty());
    if let Ok(mut cache) = task_cache().lock() {
        return cache.entry(key).or_insert(task).clone();
    }
    task
}

fn note_task(id: &str, line: &str) {
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    update_waits(id, |saved| saved.task = Some(line.to_string()));
    if let Ok(mut cache) = task_cache().lock() {
        cache.insert(task_cache_key(id), Some(line.to_string()));
    }
}

fn clear_task(id: &str) {
    update_waits(id, |saved| saved.task = None);
    if let Ok(mut cache) = task_cache().lock() {
        cache.insert(task_cache_key(id), None);
    }
}

#[cfg(test)]
fn forget_cached_task(id: &str) {
    if let Ok(mut cache) = task_cache().lock() {
        cache.remove(&task_cache_key(id));
    }
}

/// One line, at most 40 characters. `explicit` wins when it has text.
/// Otherwise the first sentence of `body`, cut at `.` `!` `?` `。` `！` `？`
/// or a newline, before the spaces are folded.
fn task_line(explicit: Option<&str>, body: &str) -> Option<String> {
    let source = match explicit.map(str::trim).filter(|s| !s.is_empty()) {
        Some(line) => line.to_string(),
        None => first_sentence(body)?,
    };
    let line = source.split_whitespace().collect::<Vec<_>>().join(" ");
    let clipped: String = line.chars().take(40).collect();
    let clipped = clipped.trim().to_string();
    if clipped.is_empty() { None } else { Some(clipped) }
}

fn first_sentence(body: &str) -> Option<String> {
    let body = body.trim();
    if body.is_empty() {
        return None;
    }
    let Some(i) = body.find(['.', '!', '?', '。', '！', '？', '\n']) else {
        return Some(body.to_string());
    };
    let ch = body[i..].chars().next()?;
    let sentence = if ch == '\n' {
        &body[..i]
    } else {
        &body[..i + ch.len_utf8()]
    };
    let sentence = sentence.trim();
    if sentence.is_empty() { None } else { Some(sentence.to_string()) }
}

/// What a tell stores. `--now` and `--fyi` change nothing, so None means
/// leave the saved line alone.
fn assigned_summary(now: bool, fyi: bool, explicit: Option<&str>, body: &str) -> Option<String> {
    if now || fyi {
        return None;
    }
    task_line(explicit, body)
}

/// A result handoff drops the line only when this bot is not still at work
/// and nothing newer is waiting on it.
fn drop_task_after_reply(progress: bool, busy: bool) -> bool {
    !progress && !busy
}

/// A tell that has not started yet: in the inbox, parked or saved, or still
/// behind the sender's turn. The sender's queue is keyed by the sender, and
/// the job names who it is for.
fn task_queued(id: &str) -> bool {
    if !inbox_is_empty(id) {
        return true;
    }
    if serial_board().lock().ok().is_some_and(|board| {
        board.queues.values().any(|q| q.iter().any(|job| job.to == id))
    }) {
        return true;
    }
    let saved = load_waits(id);
    !saved.tells.is_empty() || !saved.parked.is_empty()
}

fn note_epoch(id: &str, epoch: u64) {
    update_waits(id, |saved| {
        // A stop with nothing waiting does not need a file. The epoch is
        // worth keeping once a tell or a parked line already is.
        let tracked = saved.epoch > 0
            || !saved.parked.is_empty()
            || !saved.tells.is_empty()
            || saved.turn.is_some();
        if tracked && epoch > saved.epoch {
            saved.epoch = epoch;
        }
    });
}

fn note_parked(id: &str, parked: Vec<String>) {
    let epoch = serial_epoch(id);
    update_waits(id, |saved| {
        if !parked.is_empty() {
            saved.epoch = saved.epoch.max(epoch);
        }
        if saved.parked != parked {
            saved.parked = parked;
        }
    });
}

/// A bot-to-bot tell sitting in the inbox. The epoch is the target's at the
/// moment it was queued, and it is not rewritten when the target is stopped.
fn remember_tell(id: &str, item: &PendingDelivery) {
    if item.origin.from.is_empty() {
        return;
    }
    // The user's own waiting line is not a tell.
    // A tell the user already handed to the target is a system row, even
    // when it has no reply chat, and has to be saved like any other tell.
    if item.origin.from == "user" && item.origin.reply_agent.is_none() {
        let system = item.msg_id.as_ref().is_some_and(|msg_id| {
            crate::transcript::any_row(id, |m| &m.id == msg_id && m.role == Role::System)
        });
        if !system {
            return;
        }
    }
    let Some(msg_id) = item.msg_id.clone() else {
        return;
    };
    let epoch = serial_epoch(id);
    update_waits(id, |saved| {
        saved.epoch = saved.epoch.max(epoch);
        if saved.tells.iter().any(|tell| tell.msg_id == msg_id) {
            return;
        }
        saved.tells.push(SavedTell {
            msg_id,
            from: item.origin.from.clone(),
            text: item.text.clone(),
            wake_spent: item.origin.wake_spent,
            epoch,
            reply_agent: item.origin.reply_agent.clone(),
            routine: item.origin.routine.clone(),
            skip_judgment: item.origin.skip_judgment,
            watch_wake: item.origin.watch_wake,
        });
    });
}

fn forget_wait(id: &str, msg_id: &str) {
    let msg_id = msg_id.to_string();
    update_waits(id, |saved| {
        saved.parked.retain(|parked| parked != &msg_id);
        saved.tells.retain(|tell| tell.msg_id != msg_id);
    });
}

/// How many restarts in a row may send one turn on. A turn that is still cut
/// off after that is given up on, with a note in the chat.
const MAX_TURN_RESUMES: u32 = 3;

fn is_cut_off(id: &str) -> bool {
    CUT_OFF
        .get()
        .and_then(|set| set.lock().ok().map(|set| set.contains(id)))
        .unwrap_or(false)
}

/// Stop `session`'s turn as the daemon goes down. Its record stays for the
/// next daemon, and so does its CLI session, so that turn picks up where it
/// stopped. Nothing put back here would outlive this process.
fn cut_off(session: &Arc<HeadlessSession>) {
    if let Ok(mut set) = CUT_OFF.get_or_init(|| Mutex::new(HashSet::new())).lock() {
        set.insert(session.id.clone());
    }
    headless::halt(session);
}

/// `prompt` is going to `id`'s CLI now. Recorded first, so a turn that ends
/// at once cannot finish before its record and leave it behind. A prompt that
/// sends a cut-off turn on keeps that turn's text and count. Returns what was
/// recorded before, for a start that fails to put back.
fn note_turn_started(
    id: &str,
    asked: &str,
    prompt: &str,
    msg_id: Option<&str>,
    origin: &TurnOrigin,
    epoch: u64,
) -> Option<Option<SavedTurn>> {
    // A terminal's turn is read off its screen, and a representative's job
    // lives with the router. Neither is sent on from here.
    if headless_of(id).is_none() || crate::remote::is_rep(id) {
        return None;
    }
    Some(record_turn(id, asked, prompt, msg_id, origin, epoch))
}

fn record_turn(
    id: &str,
    asked: &str,
    prompt: &str,
    msg_id: Option<&str>,
    origin: &TurnOrigin,
    epoch: u64,
) -> Option<SavedTurn> {
    let mut before = None;
    update_waits(id, |saved| {
        before = saved.turn.take();
        let (text, resumes) = match &before {
            Some(old) if resume_prompt(old) == asked => (old.text.clone(), old.resumes + 1),
            _ => (prompt.to_string(), 0),
        };
        saved.epoch = saved.epoch.max(epoch);
        saved.turn = Some(SavedTurn {
            text,
            msg_id: msg_id.map(str::to_string),
            origin: origin.clone(),
            epoch,
            resumes,
            after: Vec::new(),
        });
    });
    before
}

/// `id`'s turn is over: answered, stopped, or put back in the inbox. A turn
/// the daemon cuts off on its way down is not over.
fn note_turn_over(id: &str) {
    if is_cut_off(id) {
        return;
    }
    update_waits(id, |saved| saved.turn = None);
}

/// What waits on `agent`'s turn changed. The turn's record keeps a copy, so
/// a tell the bot ran is not lost with a restart that cuts the turn off.
fn note_followers(agent: &str) {
    update_waits(agent, |saved| {
        let Some(turn) = saved.turn.as_mut() else {
            return;
        };
        turn.after = serial_board()
            .lock()
            .ok()
            .and_then(|board| {
                board
                    .queues
                    .get(agent)
                    .map(|q| q.iter().map(SavedJob::of).collect())
            })
            .unwrap_or_default();
    });
}

/// The prompt that sends a cut-off turn on, in the session it was cut off in.
fn resume_prompt(turn: &SavedTurn) -> String {
    let mut note = String::from(
        "[crew system] Crew restarted while you were working on the message below, \
         and your turn was cut off. Continue from where you stopped and finish it. \
         Do not redo steps that are already done.",
    );
    if turn.after.iter().any(|job| job.own) {
        note.push_str(
            " The `crew tell`s you already ran were kept and go out when you finish, \
             so do not run them again.",
        );
    }
    format!("{note}\n\n{}", turn.text)
}

fn resumed_line(locale: &str) -> &'static str {
    if locale == "en" {
        "Crew shut down and the work was cut off. It carries on from where it stopped."
    } else {
        "Crew가 종료되어 작업이 끊겼었어요. 끊긴 부분부터 이어서 진행할게요."
    }
}

fn gave_up_line(locale: &str) -> &'static str {
    if locale == "en" {
        "Crew shut down too often, so the work was not resumed. Say so to resume it."
    } else {
        "Crew가 자주 종료되어 작업을 재개하지 않았어요. 작업을 재개하려면 말씀해 주세요."
    }
}

/// A turn the last daemon left unfinished, ready to start first. None when it
/// is not to run on: the bot was stopped since, or it was sent on too often.
fn resumed_turn(id: &str, agent_cfg: &AgentConfig, current: u64) -> Option<PendingDelivery> {
    let turn = load_waits(id).turn?;
    let locale = crate::paths::locale();
    if agent_cfg.uses_pty() || current > turn.epoch || turn.resumes >= MAX_TURN_RESUMES {
        update_waits(id, |saved| saved.turn = None);
        // The turn does not run on, but the tells it ran were "ok" to the
        // bot. They go out once the bots are open.
        if let Ok(mut held) = boot_tells().lock() {
            held.extend(turn.after.iter().filter(|job| job.own).map(SavedJob::job));
        }
        if turn.resumes >= MAX_TURN_RESUMES {
            crate::transcript::push_system(id, "crew", gave_up_line(&locale), None);
        }
        return None;
    }
    eprintln!("[crew] resume {id}: a turn the restart cut off");
    crate::transcript::push_system(id, "crew", resumed_line(&locale), None);
    Some(PendingDelivery {
        text: resume_prompt(&turn),
        newline: true,
        msg_id: turn.msg_id.clone(),
        joins: false,
        origin: turn.origin.clone(),
        then: turn
            .after
            .iter()
            .filter(|job| job.own)
            .map(SavedJob::job)
            .collect(),
        parked: false,
    })
}

/// Tells from turns the last daemon cut off and this one does not send on.
fn boot_tells() -> &'static Mutex<VecDeque<SerialJob>> {
    static HELD: OnceLock<Mutex<VecDeque<SerialJob>>> = OnceLock::new();
    HELD.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// Once the bots are open: the tells `resumed_turn` kept go out.
fn release_boot_tells() {
    let held = boot_tells()
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default();
    release(held);
}

fn drop_waits(id: &str) {
    if let Ok(mut cache) = task_cache().lock() {
        cache.remove(&task_cache_key(id));
    }
    let _ = fs::remove_file(paths::waits_path(id));
    if let Ok(mut map) = recovered_tells().lock() {
        map.remove(id);
    }
    let prefix = format!("{id}\0");
    if let Ok(mut set) = silent_retries().lock() {
        set.retain(|key| !key.starts_with(&prefix));
    }
}

fn restore_epoch(agent: &str, epoch: u64) {
    if let Ok(mut board) = serial_board().lock() {
        board.epoch.insert(agent.to_string(), epoch);
    }
}

/// Queued user lines go to the front of that bot's inbox, in transcript order.
/// A line whose turn already spoke is not put back. Tells that were not
/// accepted go to a separate list, with the hops they already had. A tell
/// whose target has moved past the epoch it was created in is dropped, and so
/// is a waiting tell the waits file no longer has.
fn restore_waiting(cfg: &Config) {
    let roster = &cfg.agents;
    for agent_cfg in &cfg.agents {
        let id = &agent_cfg.id;
        let saved = load_waits(id);
        restore_epoch(id, saved.epoch);
        let current = serial_epoch(id);
        // It was under way before anything that waited, so it goes first.
        let resumed = resumed_turn(id, agent_cfg, current);
        // Or the bot had answered and was watching background work.
        let watch_wake = restart_watch_wake(id, agent_cfg, resumed.is_some());
        restore_fyis(id, &saved.fyis);
        // Only the rows that wait: a chat parked at boot has none, and is
        // not read.
        let queued = crate::transcript::queued_rows(id);
        let mut users = Vec::new();
        for (message, answered) in &queued {
            if message.role != Role::User {
                continue;
            }
            if *answered {
                crate::transcript::set_queued(id, &message.id, false);
                forget_wait(id, &message.id);
                continue;
            }
            users.push(message.clone());
        }
        // Ids are taken before `users` is moved into the inbox. A row that is
        // already queued stays live even when this pass does not enqueue it
        // again, so its parked wait is not thrown away.
        let mut live = HashSet::new();
        for message in &users {
            live.insert(message.id.clone());
        }
        let joins_ok = !agent_cfg.uses_pty();
        if let Ok(mut map) = inbox().lock() {
            let q = map.entry(id.to_string()).or_default();
            let existing = std::mem::take(q);
            let mut front = VecDeque::new();
            for message in users {
                if existing
                    .iter()
                    .chain(front.iter())
                    .any(|item| item.msg_id.as_deref() == Some(message.id.as_str()))
                {
                    continue;
                }
                let parked = saved.parked.iter().any(|parked| parked == &message.id);
                let words = if message.answer { "" } else { message.text.as_str() };
                let text = close_notice(id, &message.id, words).unwrap_or_else(|| message.text.clone());
                let text = crate::config::with_mention_hint(&text, id, roster);
                front.push_back(PendingDelivery {
                    text,
                    newline: true,
                    msg_id: Some(message.id),
                    joins: joins_ok && !is_slash_command(&message.text),
                    origin: TurnOrigin::user(),
                    then: VecDeque::new(),
                    parked,
                });
            }
            front.extend(existing);
            if let Some(item) = resumed.or(watch_wake) {
                front.push_front(item);
            }
            *q = front;
        }
        let mut tells = VecDeque::new();
        for (message, _) in &queued {
            if message.role != Role::System {
                continue;
            }
            let Some(meta) = saved.tells.iter().find(|tell| tell.msg_id == message.id) else {
                // Nothing can send it again, so it would show as waiting
                // forever with no way to take it back.
                crate::transcript::set_queued(id, &message.id, false);
                forget_wait(id, &message.id);
                continue;
            };
            if current > meta.epoch {
                crate::transcript::set_queued(id, &message.id, false);
                forget_wait(id, &message.id);
                continue;
            }
            tells.push_back(PendingDelivery {
                text: meta.text.clone(),
                newline: true,
                msg_id: Some(meta.msg_id.clone()),
                joins: false,
                origin: TurnOrigin {
                    from: meta.from.clone(),
                    reply_agent: meta.reply_agent.clone(),
                    routine: meta.routine.clone(),
                    wake_spent: meta.wake_spent,
                    skip_judgment: meta.skip_judgment,
                    watch_wake: meta.watch_wake,
                    compact_wake: false,
                },
                then: VecDeque::new(),
                parked: false,
            });
        }
        for item in &tells {
            if let Some(msg_id) = &item.msg_id {
                live.insert(msg_id.clone());
            }
        }
        if let Ok(mut map) = recovered_tells().lock() {
            if tells.is_empty() {
                map.remove(id);
            } else {
                map.insert(id.to_string(), tells);
            }
        }
        // A tell or a parked id whose row is no longer waiting would sit in
        // the file forever. The turn record is a different feature and stays.
        prune_unpaired_waits(id, &live);
    }
}

/// Notes the last daemon had not handed on wait for the next prompt again.
/// They start no turn, as before the restart.
fn restore_fyis(id: &str, saved: &[SavedFyi]) {
    if saved.is_empty() {
        return;
    }
    if let Ok(mut map) = pending_handoffs().lock() {
        let q = map.entry(id.to_string()).or_default();
        let mut notes: Vec<PendingHandoff> = saved
            .iter()
            .filter(|fyi| {
                !q.iter()
                    .any(|h| h.fyi && h.row.is_some() && h.row == fyi.row)
            })
            .map(|fyi| PendingHandoff {
                from: fyi.from.clone(),
                text: fyi.text.clone(),
                row: fyi.row.clone(),
                held: None,
                fyi: true,
            })
            .collect();
        notes.append(q);
        *q = notes;
    }
}

/// What `id` watches in the background changed. Kept on disk while it runs,
/// with the turn's origin, so a restart that ends it can say so. A daemon
/// going down leaves the record as it is: that is the case it is kept for.
pub(crate) fn note_watch(id: &str, what: &[String]) {
    if is_cut_off(id) {
        return;
    }
    let origin = get_origin(id);
    let what = what.to_vec();
    update_waits(id, |saved| {
        saved.watch = (!what.is_empty()).then_some(SavedWatch { what, origin });
    });
}

fn restart_watch_text(what: &[String]) -> String {
    let list = what
        .iter()
        .map(|w| w.trim())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("; ");
    let head = if list.is_empty() {
        "Crew restarted while background work you started was still running, and that work stopped with it.".to_string()
    } else {
        format!(
            "Crew restarted while background work you started was still running ({list}), and that work stopped with it."
        )
    };
    format!(
        "{head} Check how far it got. Run again what did not finish, or finish it yourself, then report the result to whoever asked for the work."
    )
}

/// Said the same way as a turn sent on after a restart: to the user it is
/// the same work going on.
fn restart_watch_line(locale: &str) -> &'static str {
    resumed_line(locale)
}

/// The one turn a bot gets after a restart ended the background work its last
/// turn left running. Not when that turn itself is sent on (it is one
/// prompt either way), not for a terminal, and only once: the record goes
/// as it is read, and the turn is a watch wake, which gets no second one.
fn restart_watch_wake(id: &str, agent_cfg: &AgentConfig, resumed: bool) -> Option<PendingDelivery> {
    let watch = load_waits(id).watch?;
    update_waits(id, |saved| saved.watch = None);
    if resumed || agent_cfg.uses_pty() {
        return None;
    }
    let base = watch
        .origin
        .as_ref()
        .and_then(|o| continued_origin(o, id))
        .unwrap_or_else(TurnOrigin::user);
    eprintln!("[crew] wake {id}: background work the restart stopped");
    crate::transcript::push_system(
        id,
        "crew",
        restart_watch_line(&crate::paths::locale()),
        None,
    );
    Some(PendingDelivery {
        text: crate::protocol::system_envelope(&restart_watch_text(&watch.what)),
        newline: true,
        msg_id: None,
        joins: false,
        origin: TurnOrigin {
            watch_wake: true,
            ..base
        },
        then: VecDeque::new(),
        parked: false,
    })
}

fn prune_unpaired_waits(id: &str, live: &HashSet<String>) {
    update_waits(id, |saved| {
        saved.parked.retain(|msg_id| live.contains(msg_id));
        saved.tells.retain(|tell| live.contains(&tell.msg_id));
    });
}

/// Boot reads back what every configured bot already owns on disk. Creating a
/// bot drops that id's transcript first, so a freed id cannot open onto the
/// old conversation.
///
/// A chat with nothing waiting in it is parked from one pass over its file,
/// its rows never read in (`transcript::restore_agent`): the boot holds no
/// chat whole that nobody is at. One with a line to send again or a card
/// still open is read in, for `restore_waiting` and the lookups that find
/// those, and so is one a save cut short left unsettled. No daemon lock is
/// held meanwhile.
fn restore_transcripts(cfg: &Config) {
    use crate::transcript::Restored;
    let started = Instant::now();
    let (mut parked, mut waiting, mut unsettled, mut unread) = (0, 0, 0, 0);
    for agent_cfg in &cfg.agents {
        match crate::transcript::restore_agent(&agent_cfg.id) {
            Restored::Parked => parked += 1,
            Restored::Loaded => waiting += 1,
            Restored::Unsettled => unsettled += 1,
            Restored::Unread => unread += 1,
            Restored::Empty => {}
        }
    }
    eprintln!(
        "[crew] boot: {parked} parked, {waiting} loaded (waiting), {unsettled} loaded (save cut short), \
         {unread} unread in {} ms",
        started.elapsed().as_millis()
    );
    restore_waiting(cfg);
}

/// Two readings in a row before acting, because one `stat` can fail for
/// reasons that are not a theft and what follows is ending the process.
/// Returns whether it is time to go.
fn note_loss(strikes: &mut u8, lost: bool) -> bool {
    *strikes = if lost { strikes.saturating_add(1) } else { 0 };
    *strikes >= 2
}

/// Holds the daemon lock until `run` returns. A loser never gets one, so it
/// cannot reap CLIs or start work before the socket exists. `Drop` clears a
/// pid this process wrote if it never became the listener.
struct HeldDaemon {
    _lock: paths::DaemonLock,
    pid_written: bool,
}

impl Drop for HeldDaemon {
    fn drop(&mut self) {
        if self.pid_written && paths::read_pid() == Some(std::process::id()) {
            paths::remove_pid();
        }
    }
}

pub async fn run() -> anyhow::Result<()> {
    // Files this process creates are this user's. launchd and a shell can
    // hand down a mask that lets another account read a secret or a session.
    crate::sys::proc::keep_new_files_private();
    paths::ensure_home()?;
    // A daemon that finds another running says so before stderr goes to the
    // log through a pipe: it exits before that pipe is read, and its error
    // would be said nowhere. It goes in crew.log too, written directly.
    let already = |at: PathBuf| {
        let line = format!("[crew] daemon already running ({}); this one exits", at.display());
        crate::log::append(&line);
        anyhow::anyhow!("daemon already running ({})", at.display())
    };
    let mut held = match paths::try_daemon_lock() {
        Ok(Some(lock)) => HeldDaemon {
            _lock: lock,
            pid_written: false,
        },
        Ok(None) => return Err(already(paths::lock_path())),
        Err(err) => return Err(err),
    };
    if paths::is_socket_live() {
        return Err(already(paths::socket_path()));
    }
    crate::log::install();
    paths::remove_stale_socket();
    // Before the slow restore, so a second start sees a live pid and waits
    // instead of spawning. The lock is what actually keeps it out.
    paths::write_pid(std::process::id())?;
    held.pid_written = true;
    // A crash skips `halt`, which is what stops a resident CLI. The pid file
    // is the record of ones the last process did not get to stop.
    crate::headless::reap_orphaned_clis();

    crate::transcript::set_seal_hook(on_assistant_sealed);

    let cfg = Config::load()?;
    {
        let mut cfgs = configs().lock().expect("configs mutex");
        for agent_cfg in &cfg.agents {
            cfgs.insert(agent_cfg.id.clone(), agent_cfg.clone());
        }
    }
    restore_transcripts(&cfg);
    release_held_answers();
    rearm_snoozes();
    {
        let mut map = agents().lock().expect("agents mutex");
        for agent_cfg in &cfg.agents {
            match open_agent(agent_cfg, DEFAULT_COLS, DEFAULT_ROWS, false, &cfg.agents) {
                Ok(live) => {
                    if agent_cfg.uses_pty() {
                        eprintln!(
                            "[crew] spawned {} -> {} ({})",
                            live.id(),
                            // The program only: a command's arguments can
                            // hold a key the user typed (`--api-key …`).
                            agent_cfg.spawn_cmd_with(false, &cfg.agents).first().map(String::as_str).unwrap_or(""),
                            live.cwd().display()
                        );
                    } else {
                        eprintln!(
                            "[crew] registered {} (headless) ({})",
                            live.id(),
                            live.cwd().display()
                        );
                    }
                    map.insert(live.id().to_string(), live);
                }
                Err(err) => {
                    eprintln!("[crew] failed to open {}: {err:#}", agent_cfg.id);
                }
            }
        }
    }
    // Waiting lines come back with the transcripts. Parked ones stay parked.
    // A tell is only started here when that bot has no user line ready.
    // Cards that asked to make or remove bots before the restart: nothing
    // waits on them, so they close before anything is answered.
    manage::close_leftover_cards(&cfg.agents.iter().map(|a| a.id.clone()).collect::<Vec<_>>());
    // Every bot is held now, and no request is taken yet: `perms.json` loses
    // the lines of bots that are gone.
    subs::sweep_at_start();
    for agent_cfg in &cfg.agents {
        pump_inbox_inner(&agent_cfg.id);
    }
    release_boot_tells();
    let _ = write_roster(&cfg.agents);
    // Kept secrets back from secrets.enc and the Keychain.
    crate::secrets::start();
    crate::remote::start();

    let listener = UnixListener::bind(paths::socket_path())
        .with_context(|| format!("bind {}", paths::socket_path().display()))?;
    // Immediately, before anything else can run: a theft landing between the
    // bind and this read would record the thief's socket as ours and leave the
    // check below comparing it against itself forever. And one statement after
    // a successful bind there is only one way to find nothing there — somebody
    // has already unlinked it — so that is not a reason to stop looking, it is
    // the answer.
    let bound = match paths::socket_identity() {
        Some(bound) => bound,
        None => anyhow::bail!(
            "{} was taken before this daemon could claim it",
            paths::socket_path().display()
        ),
    };
    paths::write_pid(std::process::id())?;
    paths::write_daemon_version(env!("CARGO_PKG_VERSION"))?;
    eprintln!(
        "[crew] daemon listening on {}",
        paths::socket_path().display()
    );

    let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);
    spawn_status_ticker();
    spawn_transcript_ticker();
    spawn_routine_ticker();
    spawn_build_cache_ticker();
    // Mobile access, off unless the user turned it on. Its requests come back
    // through this socket, so it starts once the socket is there.
    std::thread::spawn(crate::web::start_if_enabled);

    // Another daemon can unlink this socket and bind its own at the same path
    // (issue #25). The daemon that was unlinked has no other way to find out:
    // its listener still works, nothing ever connects, and it would sit here
    // for the life of the machine with its tickers flushing the transcripts
    // the reachable daemon now owns.
    let mut still_ours = tokio::time::interval(Duration::from_secs(1));
    // Ticks missed while this loop was busy are not evidence; without this
    // they arrive back to back and the two readings below become one.
    still_ours.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut strikes = 0u8;
    // `kill` (a stop that could not ask) goes down the same way as a Shutdown,
    // and says so: it used to end the daemon with no line in crew.log.
    let mut terminate = crate::sys::proc::TerminateSignal::new();
    loop {
        tokio::select! {
            _ = still_ours.tick() => {
                let now = paths::socket_identity();
                if note_loss(&mut strikes, now != Some(bound)) {
                    eprintln!(
                        "[crew] {} {}; this daemon is unreachable. exiting",
                        paths::socket_path().display(),
                        if now.is_none() { "is gone" } else { "is a different socket now" }
                    );
                    // Reap what is in flight first. `halt` bumps the
                    // turn's generation, so `run_turn` returns at its
                    // staleness check — before the arm that calls
                    // `clear_session` on the ids this exit exists to leave
                    // alone. Without it the turn's CLI child, or the Claude
                    // kept up between turns, outlives us and keeps writing
                    // the session the reachable daemon resumes.
                    let live: Vec<LiveAgent> = match agents().lock() {
                        Ok(map) => map.values().cloned().collect(),
                        Err(_) => Vec::new(),
                    };
                    // Cut off, not stopped: the turns belong to the daemon
                    // that has the socket now, which read their records.
                    for agent in live {
                        if let LiveAgent::Headless(session) = agent {
                            cut_off(&session);
                        }
                    }
                    // Then only exit. The socket, pid and version name whoever
                    // has the path now, and `shutdown_agents` would unlink
                    // `cli-sessions/<id>`. The pty children end with us.
                    crate::transcript::flush();
                    std::process::exit(1);
                }
            }
            _ = tokio::signal::ctrl_c() => {
                eprintln!("[crew] SIGINT, shutting down");
                break;
            }
            _ = terminate.recv() => {
                eprintln!("[crew] SIGTERM, shutting down");
                break;
            }
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let shutdown = shutdown_tx.clone();
                        tokio::spawn(async move {
                            if let Err(err) = handle_client(stream, shutdown).await {
                                if !quiet_client(&err, log_debug()) {
                                    eprintln!("[crew] client: {err:#}");
                                }
                            }
                        });
                    }
                    Err(err) => {
                        eprintln!("[crew] accept: {err}");
                    }
                }
            }
        }
    }

    // Closed before the bots are stopped. That takes seconds with many of
    // them, and a socket that still connects but is never read made every
    // ping in those seconds time out: the window showed "cannot connect"
    // through an update's restart instead of waiting for the new daemon,
    // which a refused connect makes it do.
    close_listener(listener, &paths::socket_path(), bound);
    shutdown_agents();
    paths::remove_pid();
    let _ = events().send(Event::Shutdown);
    Ok(())
}

/// Stop taking connections and unlink the socket, unless another daemon has
/// bound its own at the path since (issue #25): that one is not ours to remove.
fn close_listener(listener: UnixListener, path: &std::path::Path, bound: (u64, u64)) {
    drop(listener);
    if crate::sys::fs::file_id(path) == Some(bound) {
        let _ = fs::remove_file(path);
    }
}

fn spawn_status_ticker() {
    let mut ready = HashSet::new();
    std::thread::Builder::new()
        .name("crew-status".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_millis(400));
            let list: Vec<LiveAgent> = match agents().lock() {
                Ok(map) => map.values().cloned().collect(),
                Err(_) => return,
            };
            if list.is_empty() && EVENTS.get().is_none() {
                return;
            }
            for live in list {
                let Some(session) = live.pty() else {
                    continue;
                };
                let mut changed = false;
                if let Ok(mut inner) = session.inner.lock() {
                    if inner.status == AgentStatus::Exited {
                        continue;
                    }
                    if let Ok(Some(_)) = inner.child.try_wait() {
                        inner.status = AgentStatus::Exited;
                        inner.seq += 1;
                        changed = true;
                    } else if inner.status == AgentStatus::Working
                        && inner.last_output.elapsed() > Duration::from_millis(1200)
                    {
                        inner.status = pty_agent::classify(&inner.parser, false);
                        inner.seq += 1;
                        changed = true;
                    }
                }
                if changed {
                    let idle = session
                        .inner
                        .lock()
                        .map(|inner| {
                            matches!(inner.status, AgentStatus::Idle | AgentStatus::Exited)
                        })
                        .unwrap_or(false);
                    let id = session.id.clone();
                    emit_frame(&session);
                    if idle {
                        // Before the chain moves on: the next turn replaces this origin.
                        turn_ended(&id);
                        pump_inbox(&id);
                    }
                }
                let working = session
                    .inner
                    .lock()
                    .map(|inner| inner.status == AgentStatus::Working)
                    .unwrap_or(false);
                if working {
                    crate::worktree::note_build_use(&session.cwd);
                }
            }
            release_held_finishes(&mut ready);
        })
        .expect("status ticker");
}

fn spawn_transcript_ticker() {
    let idle = park_idle_time(std::env::var("CREW_PARK_IDLE_SECS").ok().as_deref());
    std::thread::Builder::new()
        .name("crew-transcript".into())
        .spawn(move || {
            let mut clock = ParkClock::default();
            let mut seen = crate::transcript::reloads();
            loop {
                std::thread::sleep(Duration::from_millis(150));
                crate::transcript::tick();
                if clock.due() {
                    // A panic in a round must not stop the seals and emits.
                    let round = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        park_round(idle, daemon_may_park, &mut seen)
                    }));
                    if round.is_err() {
                        eprintln!("[crew] chats: a park round panicked; the next one tries again");
                    }
                }
                if EVENTS.get().is_none() {
                    return;
                }
            }
        })
        .expect("transcript ticker");
}

/// The transcript ticker parks the chats nobody is at once every this many
/// of its 150 ms ticks: about once a minute.
const PARK_EVERY: u32 = 400;
/// How long nobody has been at a chat (no page, no change, no turn) before
/// it is parked.
const PARK_IDLE: Duration = Duration::from_secs(10 * 60);

/// Counts the transcript ticker's ticks to the next park round.
#[derive(Default)]
struct ParkClock {
    ticks: u32,
}

impl ParkClock {
    /// One more tick: true on every `PARK_EVERY`th.
    fn due(&mut self) -> bool {
        self.ticks += 1;
        if self.ticks < PARK_EVERY {
            return false;
        }
        self.ticks = 0;
        true
    }
}

/// `PARK_IDLE`, or the seconds `CREW_PARK_IDLE_SECS` says. That is for a
/// memory measurement or a test that cannot wait ten minutes, not a setting.
fn park_idle_time(var: Option<&str>) -> Duration {
    var.and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(PARK_IDLE, Duration::from_secs)
}

/// One park round: the chats nobody was at for `idle` that `may_park` lets
/// go leave memory (`transcript::park_idle`). When it parks any, or parked
/// chats were read back in since the last round (`seen`, the count then),
/// one line says how many, and how many chats are in memory and parked.
/// What it parked and read back in.
fn park_round(idle: Duration, may_park: impl Fn(&str) -> bool, seen: &mut u64) -> (usize, u64) {
    let parked = crate::transcript::park_idle(idle, may_park);
    let reloads = crate::transcript::reloads();
    let back = reloads.saturating_sub(*seen);
    *seen = reloads;
    if parked > 0 || back > 0 {
        let (loaded, held) = crate::transcript::chat_counts();
        eprintln!(
            "[crew] chats: {parked} parked, {back} read back in since the last round; {loaded} in memory, {held} parked"
        );
    }
    (parked, back)
}

/// The daemon's say on parking `key`'s chat (`transcript::park_idle`). Not
/// while its bot is working or blocked on the user, has lines waiting in its
/// inbox or held for its plan limit, or (a teammate's bot, `alias/account`)
/// has a tell out that has not come back: rows for it are on their way.
///
/// Asked with no transcript lock held and before `DISK`, and each lock here
/// is let go before the next is taken. One that cannot be taken at once
/// counts as busy: the ticker that flushes every chat does not wait on a
/// bot's lock, and the next round asks again.
fn daemon_may_park(key: &str) -> bool {
    let busy = |status: AgentStatus| matches!(status, AgentStatus::Working | AgentStatus::Blocked);
    let live = match agents().try_lock() {
        Ok(map) => map.get(key).cloned(),
        Err(_) => return false,
    };
    let working = match &live {
        Some(LiveAgent::Headless(session)) => session
            .inner
            .try_lock()
            .map_or(true, |inner| inner.turn_running() || busy(inner.status)),
        Some(LiveAgent::Pty(session)) => session.inner.try_lock().map_or(true, |inner| busy(inner.status)),
        None => false,
    };
    if working {
        return false;
    }
    let waiting = |lines: &Mutex<HashMap<String, VecDeque<PendingDelivery>>>| {
        lines.try_lock().map_or(true, |map| map.get(key).is_some_and(|q| !q.is_empty()))
    };
    if waiting(inbox()) || waiting(recovered_tells()) {
        return false;
    }
    crate::held::has_any_try(key) == Some(false) && !crate::remote::has_job(key)
}

pub fn on_pty_output(agent: &str, bytes: &[u8]) {
    crate::transcript::on_pty_bytes(agent, bytes);
}

pub fn on_pty_exit(agent: &str) {
    crate::transcript::seal_agent(agent);
}

/// A turn, a question for the user, or background work the bot left running.
/// The last one is the "waiting on N background task" line: the reply is
/// already out, so `turn_running` is false, and the build cache is still in
/// use. A lock that cannot be taken counts as busy, so the sweep skips it.
fn agent_is_busy(live: &LiveAgent) -> bool {
    match live.status() {
        AgentStatus::Working | AgentStatus::Blocked => return true,
        _ => {}
    }
    match live {
        LiveAgent::Headless(session) => session
            .inner
            .lock()
            .map(|inner| inner.turn_running() || headless::has_background_work(&inner))
            .unwrap_or(true),
        LiveAgent::Pty(_) => false,
    }
}

fn busy_agent_ids() -> Option<HashSet<String>> {
    let map = agents().lock().ok()?;
    Some(
        map.iter()
            .filter(|(_, live)| agent_is_busy(live))
            .map(|(id, _)| id.clone())
            .collect(),
    )
}

fn reap_build_caches() {
    let Some(busy) = busy_agent_ids() else {
        eprintln!("[crew] build cache skipped, agent list unavailable");
        return;
    };
    let known = crate::config::Config::load()
        .ok()
        .map(|config| config.agents.into_iter().map(|agent| agent.id).collect());
    let mut removed_all = crate::worktree::sweep_build_caches(&busy);
    // Asked again right before a worktree is deleted: a bot made since `known`
    // was read is here, and a failed read says it is.
    let exists = |dir: &str| {
        let live = agents()
            .lock()
            .map_or(true, |map| map.keys().any(|id| paths::safe_agent_id(id) == dir));
        live || crate::config::Config::load()
            .map_or(true, |config| config.agents.iter().any(|a| paths::safe_agent_id(&a.id) == dir))
    };
    removed_all.extend(crate::worktree_reclaim::sweep(&busy, known.as_ref(), &exists));
    for removed in removed_all {
        eprintln!(
            "[crew] removed build cache {} ({})",
            removed.path.display(),
            crate::worktree::format_bytes(removed.bytes)
        );
    }
}

fn spawn_build_cache_ticker() {
    std::thread::Builder::new()
        .name("crew-build-cache".into())
        .spawn(|| loop {
            reap_build_caches();
            std::thread::sleep(Duration::from_secs(15 * 60));
        })
        .expect("build cache ticker");
}

fn spawn_routine_ticker() {
    std::thread::Builder::new()
        .name("crew-routines".into())
        .spawn(|| loop {
            tick_routines();
            tick_held();
            // Its own fault stops neither routines nor held lines.
            if std::panic::catch_unwind(subs::tick).is_err() {
                eprintln!("[crew] sub bot tick failed");
            }
            std::thread::sleep(Duration::from_secs(15));
            if EVENTS.get().is_none() {
                return;
            }
        })
        .expect("routine ticker");
}

fn tick_routines() {
    let now = match cron::now_local() {
        Ok(t) => t,
        Err(err) => {
            eprintln!("[crew] routine clock: {err:#}");
            return;
        }
    };
    let mut due: Vec<(String, String, String, String, bool)> = Vec::new();
    {
        let cfgs = match configs().lock() {
            Ok(c) => c,
            Err(_) => return,
        };
        for cfg in cfgs.values() {
            for r in &cfg.routines {
                if r.is_due(&now) {
                    due.push((
                        cfg.id.clone(),
                        r.id.clone(),
                        r.name.clone(),
                        r.prompt.clone(),
                        r.skip_if_running,
                    ));
                }
            }
        }
    }
    let key = now.minute_key();
    for (target, rid, name, prompt, skip_if_running) in due {
        let exited = {
            let map = match agents().lock() {
                Ok(m) => m,
                Err(_) => return,
            };
            match map.get(&target) {
                Some(live) => live.status() == AgentStatus::Exited,
                None => continue,
            }
        };
        // The minute is spent either way. Marking only on success let the 15s ticker
        // retry a failing routine four times inside the same minute.
        if let Err(err) = mark_routine_run(&target, &rid, &key) {
            eprintln!("[crew] routine last_run {target}/{name}: {err:#}");
        }
        let fired = if exited {
            Err(anyhow::anyhow!("agent {target} has exited"))
        } else {
            fire_routine_with(&target, &name, &prompt, skip_if_running)
        };
        match fired {
            Ok(skipped) => {
                let detail = if skipped { "skipped" } else { "ok" };
                let _ = crate::routine_log::record(&target, &rid, true, detail);
                if let Err(err) = mark_routine_skipped(&target, &rid, skipped) {
                    eprintln!("[crew] routine skipped mark {target}/{name}: {err:#}");
                }
            }
            Err(err) => {
                let _ = crate::routine_log::record(&target, &rid, false, &err.to_string());
                crate::notify::routine_failed(&target, &name);
                eprintln!("[crew] routine {target}/{name}: {err:#}");
            }
        }
    }
}

#[cfg(test)]
fn fire_routine(agent: &str, name: &str, prompt: &str) -> anyhow::Result<()> {
    fire_routine_with(agent, name, prompt, false).map(|_| ())
}

/// True when this run was skipped, not sent.
fn fire_routine_with(
    agent: &str,
    name: &str,
    prompt: &str,
    skip_if_running: bool,
) -> anyhow::Result<bool> {
    ensure_accepts_turn(agent)?;
    // The last run has not started yet: a second copy behind it would only
    // do the same work twice. A run that started, or subagents it left, do
    // not count unless the routine asks to skip while its last run goes on;
    // without that this one waits its turn behind it.
    let waiting = routine_waiting(agent, name);
    if waiting || (skip_if_running && routine_running(agent, name)) {
        let en = crate::paths::locale() == "en";
        let line = match (waiting, en) {
            (true, true) => format!("Skipped the “{name}” routine: its last run is still waiting to start."),
            (true, false) => format!("‘{name}’ 루틴의 이전 실행이 아직 시작 전이라 이번 실행은 건너뛰었어요."),
            (false, true) => format!("Skipped the “{name}” routine: its last run is still going."),
            (false, false) => format!("‘{name}’ 루틴의 이전 실행이 아직 끝나지 않아 이번 실행은 건너뛰었어요."),
        };
        crate::transcript::push_system(agent, "crew", &line, None);
        eprintln!(
            "[crew] routine {agent}/{name}: skipped, the last run {}",
            if waiting { "still waits" } else { "is still going" }
        );
        return Ok(true);
    }
    let msg = crate::transcript::push_routine(agent, name, prompt);
    let envelope = crate::protocol::routine_envelope(name, prompt);
    submit_delivery(
        agent,
        &envelope,
        true,
        Some(msg.id),
        TurnOrigin::routine(name),
    )?;
    eprintln!("[crew] routine {agent}/{name}");
    Ok(false)
}

/// The turn on now was started by a run of routine `name`.
fn routine_running(agent: &str, name: &str) -> bool {
    get_origin(agent).is_some_and(|o| o.routine.as_deref() == Some(name))
        && agent_busy(agent).unwrap_or(false)
}

/// Keep what the list shows: the last time this came due it was skipped.
fn mark_routine_skipped(target: &str, key: &str, skipped: bool) -> anyhow::Result<()> {
    let mut routines = read_routines(target)?;
    let idx = find_routine_index(&routines, key)
        .ok_or_else(|| anyhow::anyhow!("unknown routine {key}"))?;
    if routines[idx].last_skipped == skipped {
        return Ok(());
    }
    routines[idx].last_skipped = skipped;
    write_routines(target, routines)
}

/// A run of routine `name` is in `agent`'s inbox, not started yet.
fn routine_waiting(agent: &str, name: &str) -> bool {
    inbox().lock().is_ok_and(|map| {
        map.get(agent).is_some_and(|q| {
            q.iter().any(|item| item.origin.routine.as_deref() == Some(name))
        })
    })
}

fn mark_routine_run(target: &str, key: &str, minute_key: &str) -> anyhow::Result<()> {
    let mut routines = read_routines(target)?;
    let idx = find_routine_index(&routines, key)
        .ok_or_else(|| anyhow::anyhow!("unknown routine {key}"))?;
    routines[idx].last_run = Some(minute_key.to_string());
    write_routines(target, routines)
}

/// The daemon is going down, for an update or a quit. A turn it stops here is
/// cut off, not over: its record stays, and so does the CLI session, so the
/// next daemon sends it on where it stopped.
fn shutdown_agents() {
    crate::transcript::seal_all_now();
    if let Ok(mut map) = inbox().lock() {
        map.clear();
    }
    let list: Vec<LiveAgent> = match agents().lock() {
        Ok(mut map) => map.drain().map(|(_, v)| v).collect(),
        Err(_) => return,
    };
    stop_all(list, |live| match live {
        LiveAgent::Headless(session) => cut_off(&session),
        pty => pty.kill(),
    });
    // Chats are saved a moment after they change; the last moment is now.
    crate::transcript::flush();
}

/// Every bot's CLI is told to stop at once, and they share one grace period.
/// One after another, a few CLIs that took their three seconds each kept the
/// daemon past `stop_daemon`'s wait, and an update's restart killed it.
fn stop_all<T: Send>(list: Vec<T>, stop: impl Fn(T) + Sync) {
    let stop = &stop;
    std::thread::scope(|scope| {
        for live in list {
            scope.spawn(move || stop(live));
        }
    });
}

fn log_debug() -> bool {
    std::env::var("CREW_LOG").ok().as_deref() == Some("debug")
}

/// A client that hung up is normal. It used to be hundreds of `Broken pipe`
/// lines. `debug` keeps them.
fn quiet_client(err: &anyhow::Error, debug: bool) -> bool {
    if debug {
        return false;
    }
    err.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe)
            || cause.to_string().contains("Broken pipe")
    })
}

/// What `caller` may ask, and as whom. A bot's request is made its own: the
/// bot, sender and asker it names are the caller's. Settings (secrets,
/// approvals, answers on the user's behalf, remotes, the phone, signing in,
/// the chat box) are the window's alone. A process that got away from its bot
/// may only read.
fn authorize(caller: &crate::caller::Caller, req: Request) -> Result<Request, String> {
    use crate::caller::Caller;
    let reads = matches!(
        req,
        Request::Ping
            | Request::List
            | Request::Subscribe
            | Request::Snapshot { .. }
            | Request::Messages { .. }
            | Request::MessagesPage { .. }
            | Request::Search { .. }
            | Request::RemoteList
            | Request::TeamMemory { .. }
            | Request::LocateFile { .. }
            | Request::RoutineRuns { .. }
            | Request::FallbackStandings
            | Request::GetSubCleanup { .. }
    );
    if reads || *caller == Caller::App {
        return Ok(req);
    }
    let window_only = matches!(
        req,
        Request::SecretAnswer { .. }
            | Request::SecretPut { .. }
            | Request::SecretUpdate { .. }
            | Request::AccountPut { .. }
            | Request::AccountForget { .. }
            | Request::AccountPickForget { .. }
            | Request::Storage { .. }
            | Request::HoldSend { .. }
            | Request::CancelHeld { .. }
            | Request::Input { .. }
            | Request::Resize { .. }
            | Request::Mobile { .. }
            | Request::SetCli { .. }
            | Request::Interrupt { .. }
            | Request::CancelQueued { .. }
            | Request::EditQueued { .. }
            | Request::SendQueued { .. }
            | Request::Approve { .. }
            | Request::SnoozeChoice { .. }
            | Request::HandOffChoice { .. }
            | Request::LoginStart { .. }
            | Request::LoginInput { .. }
            | Request::LoginCancel { .. }
            | Request::LoginScreen { .. }
            | Request::SendHeldNow { .. }
            | Request::UndoAnswer { .. }
            | Request::AnswerChoice { .. }
            | Request::RemoteProbe { .. }
            | Request::RemoteJoin { .. }
            | Request::RemoteSet { .. }
            | Request::RemoteLeave { .. }
            | Request::SetSubCleanup { .. }
            | Request::KeepSub { .. }
    );
    if window_only {
        return Err("only the Crew window does that: the user changes it there".into());
    }
    let me = match caller {
        Caller::App => unreachable!(),
        Caller::Terminal => return Ok(req),
        Caller::Escaped => {
            return Err("this process is not under a bot Crew runs, so it may only read; run crew from the bot's own shell".into())
        }
        Caller::Bot(id) => id.clone(),
    };
    Ok(match req {
        Request::Shutdown => return Err("a bot does not stop Crew; ask the user".into()),
        Request::Send { .. } => return Err("a bot does not write as the user; use crew tell".into()),
        Request::SecretRequest { names, abouts, user, domains, scope, new, .. } => {
            Request::SecretRequest { agent: me, names, abouts, user, domains, scope, new }
        }
        Request::SecretRun { tool, args, cwd, with, user, .. } => Request::SecretRun { agent: me, tool, args, cwd, with, user },
        Request::SecretList { .. } => Request::SecretList { agent: Some(me) },
        Request::SecretForget { name, scope, .. } => Request::SecretForget { name, agent: Some(me), scope },
        Request::Tell { to, text, now, fyi, summary, .. } => {
            Request::Tell { from: me, to, text, now, fyi, summary }
        }
        Request::Ask { agent: _, question, options, inputs, input_specs, hint, multi, more, images, recommended, title, about, optional, option_fields } => {
            Request::Ask { agent: me, question, options, inputs, input_specs, hint, multi, more, images, recommended, title, about, optional, option_fields }
        }
        Request::AskClose { id, last, reason, .. } => Request::AskClose { agent: me, id, last, reason },
        // A bot writes only its own lessons.
        Request::FeedbackLesson { mark, keep, text, same, .. } => Request::FeedbackLesson { agent: me, mark, keep, text, same },
        // Only a card the user handed to this bot: `answer_as` checks it.
        Request::AnswerAs { card_id, picks, values, decline, ask_user, .. } => Request::AnswerAs { from: me, card_id, picks, values, decline, ask_user },
        Request::ShowFile { path, .. } => Request::ShowFile { agent: me, path },
        // A bot starts only its own CLI again.
        Request::Reconnect { .. } => Request::Reconnect { agent: me },
        Request::AddRoutine { name, schedule, prompt, skip_if_running, .. } => Request::AddRoutine { agent: me, name, schedule, prompt, skip_if_running },
        Request::RemoveRoutine { key, .. } => Request::RemoveRoutine { agent: me, key },
        Request::SetRoutineEnabled { key, enabled, notify, .. } => Request::SetRoutineEnabled { agent: me, key, enabled, notify },
        Request::RunRoutine { key, .. } => Request::RunRoutine { agent: me, key },
        Request::EditRoutine { key, name, schedule, prompt, skip_if_running, .. } => Request::EditRoutine { agent: me, key, name, schedule, prompt, skip_if_running },
        other => other,
    })
}

async fn handle_client(
    stream: UnixStream,
    shutdown: tokio::sync::watch::Sender<bool>,
) -> anyhow::Result<()> {
    let caller = crate::caller::identify(crate::sys::ipc::peer_pid(&stream));
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    let mut rx = events().subscribe();
    let mut subscribed = false;

    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Some(line) = line? else { break; };
                if line.trim().is_empty() {
                    continue;
                }
                let req: Request = match serde_json::from_str(&line) {
                    Ok(r) => r,
                    Err(err) => {
                        write_event(&mut write, &Event::Error { message: err.to_string() }).await?;
                        continue;
                    }
                };
                let req = match authorize(&caller, req) {
                    Ok(req) => req,
                    Err(message) => {
                        write_event(&mut write, &Event::Error { message }).await?;
                        continue;
                    }
                };
                // A bot's request about other bots: its rights decide, before
                // anything acts on it (a router's representative is renamed
                // in `remote::handle` below).
                let req = match &caller {
                    crate::caller::Caller::Bot(me) => match manage::gate(me, req) {
                        manage::Gate::Pass(req) => req,
                        manage::Gate::Deny(message) => {
                            write_event(&mut write, &Event::Error { message }).await?;
                            continue;
                        }
                        manage::Gate::Run(req) => {
                            let events = match crate::remote::handle(&req).await {
                                Some(events) => events,
                                None => manage::execute(me, req, false),
                            };
                            for ev in events {
                                write_event(&mut write, &ev).await?;
                            }
                            continue;
                        }
                        manage::Gate::Ask(req) => {
                            let rt = tokio::runtime::Handle::try_current().ok();
                            match manage::ask(me, req, rt) {
                                Err(message) => write_event(&mut write, &Event::Error { message }).await?,
                                Ok((card_id, mut rx)) => {
                                    let pending = Event::Pending { id: card_id.clone(), note: manage::pending_note() };
                                    let opened = write_event(&mut write, &pending).await.is_ok();
                                    tokio::select! {
                                        got = &mut rx, if opened => {
                                            if let Ok(outcome) = got {
                                                let mut told = true;
                                                for ev in &outcome.events {
                                                    if write_event(&mut write, ev).await.is_err() {
                                                        told = false;
                                                        break;
                                                    }
                                                }
                                                if !told {
                                                    manage::untold(me, outcome.line);
                                                }
                                            }
                                        }
                                        _ = lines.next_line() => manage::left(me, &card_id, rx),
                                    }
                                }
                            }
                            continue;
                        }
                    },
                    _ => req,
                };
                if matches!(req, Request::Subscribe) {
                    subscribed = true;
                }
                if let Request::SecretRun { agent, tool, args, cwd, with, user } = req {
                    let mut call = SecretCall::default();
                    let left = call.left.clone();
                    // A push can take minutes: off the runtime's threads.
                    let mut task = tokio::task::spawn_blocking(move || {
                        let ran = run_secret(&mut call, &agent, &tool, &args, &cwd, with.as_deref(), user.as_deref());
                        (ran, call)
                    });
                    // The client says nothing more: a read that ends is it gone.
                    let ran = tokio::select! {
                        ran = &mut task => ran,
                        _ = lines.next_line() => {
                            left.store(true, Ordering::SeqCst);
                            task.await
                        }
                    };
                    let (ev, call) = match ran {
                        Ok((Ok(ev), call)) => (ev, Some(call)),
                        Ok((Err(err), call)) => (Event::Error { message: err.to_string() }, Some(call)),
                        Err(err) => (Event::Error { message: format!("helper: {err}") }, None),
                    };
                    let wrote = write_event(&mut write, &ev).await;
                    // Dropped untold, a card answer it got goes to the bot as a message.
                    if let Some(call) = call.filter(|c| wrote.is_ok() && !c.left()) {
                        call.told();
                    }
                    wrote?;
                    continue;
                }
                if let Request::SecretRequest {
                    agent,
                    names,
                    abouts,
                    user,
                    domains,
                    scope,
                    new,
                } = req
                {
                    let asked = SecretAsk { names, abouts, user, domains, scope, new };
                    // It may wait on a card asking which account: off the
                    // runtime's threads.
                    let bot = agent.clone();
                    let mut call = SecretCall::default();
                    let left = call.left.clone();
                    let mut task = tokio::task::spawn_blocking(move || {
                        let started = start_secret(&mut call, &bot, asked);
                        (started, call)
                    });
                    let started = tokio::select! {
                        started = &mut task => started,
                        _ = lines.next_line() => {
                            left.store(true, Ordering::SeqCst);
                            task.await
                        }
                    };
                    let (started, call) = match started {
                        Ok((started, call)) => (started, Some(call)),
                        Err(err) => (Err(anyhow::anyhow!("helper: {err}")), None),
                    };
                    // As for `SecretRun`: a picked account is told by what is
                    // written here, or by a message.
                    let call = call.filter(|c| !c.left());
                    let told = |wrote: &anyhow::Result<()>, call: Option<SecretCall>| {
                        if let Some(call) = call.filter(|_| wrote.is_ok()) {
                            call.told();
                        }
                    };
                    match started {
                        Err(err) => {
                            let wrote = write_event(&mut write, &Event::Error { message: err.to_string() }).await;
                            told(&wrote, call);
                            wrote?;
                        }
                        Ok(SecretStart::Ready(text)) => {
                            let wrote = write_event(&mut write, &Event::Answered { text }).await;
                            told(&wrote, call);
                            wrote?;
                        }
                        Ok(SecretStart::Opened(card_id, mut rx)) => {
                            let wrote = write_event(&mut write, &Event::Ok).await;
                            told(&wrote, call);
                            let opened = wrote.is_ok();
                            tokio::select! {
                                ev = &mut rx, if opened => {
                                    let ev = ev.unwrap_or_else(|_| Event::Error {
                                        message: "secret request cancelled".into(),
                                    });
                                    if write_event(&mut write, &ev).await.is_err() {
                                        late_answer(&agent, &card_id, ev);
                                    }
                                }
                                _ = lines.next_line() => {
                                    ask_left(&agent, &card_id, rx);
                                }
                            }
                        }
                    }
                    continue;
                }
                if let Request::Ask {
                    agent,
                    question,
                    options,
                    inputs,
                    input_specs,
                    hint,
                    multi,
                    more,
                    images,
                    recommended,
                    title,
                    about,
                    optional,
                    option_fields,
                } = req
                {
                    let first = AskQuestion {
                        question,
                        options,
                        inputs,
                        input_specs,
                        hint,
                        multi,
                        images,
                        recommended,
                        optional,
                        option_fields,
                        // The first question follows none before it.
                        when: Vec::new(),
                    };
                    let asks: Vec<AskQuestion> = std::iter::once(first).chain(more).collect();
                    let boss = boss_for_ask(&agent);
                    let started = match boss.as_deref() {
                        Some(boss) => start_routed_ask(&agent, &asks, title, about, boss),
                        None => start_titled_ask(&agent, &asks, title, about),
                    };
                    if let (Some(boss), Ok((id, _))) = (boss.as_deref(), &started) {
                        send_to_boss(&agent, id, boss);
                    }
                    match started {
                        Err(err) => {
                            write_event(
                                &mut write,
                                &Event::Error {
                                    message: err.to_string(),
                                },
                            )
                            .await?;
                        }
                        Ok((choice_id, mut rx)) => {
                            // The card is up. `crew ask` gives its wait back
                            // only once it has heard this, so "still open" is
                            // never said of a card that never opened.
                            let opened = write_event(&mut write, &Event::Ok).await.is_ok();
                            tokio::select! {
                                ev = &mut rx, if opened => {
                                    let ev = ev.unwrap_or_else(|_| Event::Error {
                                        message: "ask cancelled".into(),
                                    });
                                    if write_event(&mut write, &ev).await.is_err() {
                                        late_answer(&agent, &choice_id, ev);
                                    }
                                }
                                _ = lines.next_line() => {
                                    ask_left(&agent, &choice_id, rx);
                                }
                            }
                        }
                    }
                    continue;
                }
                if let Some(responses) = crate::remote::handle(&req).await {
                    for ev in responses {
                        write_event(&mut write, &ev).await?;
                    }
                    continue;
                }
                let responses = dispatch(req, &shutdown);
                for ev in responses {
                    write_event(&mut write, &ev).await?;
                }
            }
            ev = rx.recv(), if subscribed => {
                match ev {
                    Ok(ev) => write_event(&mut write, &ev).await?,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
    Ok(())
}

async fn write_event(
    write: &mut crate::sys::ipc::WriteHalf,
    ev: &Event,
) -> anyhow::Result<()> {
    let line = event_line(ev)?;
    write.write_all(line.as_bytes()).await?;
    write.write_all(b"\n").await?;
    Ok(())
}

/// An event as it goes out. Nothing leaves the daemon with a live secret's
/// value in it.
fn event_line(ev: &Event) -> anyhow::Result<String> {
    if !crate::secrets::active() {
        return ev.to_line();
    }
    let mut v = serde_json::to_value(ev)?;
    crate::secrets::redact_json(&mut v);
    Ok(serde_json::to_string(&v)?)
}

fn dispatch(req: Request, shutdown: &tokio::sync::watch::Sender<bool>) -> Vec<Event> {
    match req {
        Request::Ping => vec![Event::Pong],
        Request::FeedbackLesson { agent, mark, keep, text, same } => {
            use crate::feedback::Taught;
            let taught = match (&same, keep, &text) {
                (Some(id), _, _) => Ok(Taught::Same(id)),
                (None, Some(keep), Some(text)) => Ok(Taught::New { keep, text }),
                _ => Err("a lesson needs --keep, --avoid or --same".to_string()),
            };
            match taught.and_then(|taught| crate::feedback::lesson(&agent, &mark, taught)) {
                Ok(_) => vec![Event::Ok],
                Err(message) => vec![Event::Error { message }],
            }
        }
        Request::LocateFile { agent, rel, base } => vec![Event::Located {
            located: locate_file(&agent, &rel, base.as_deref()),
        }],
        Request::Storage {
            purge,
            card,
            used,
            older_than_days,
        } => {
            let purge = purge.then(|| crate::storage::Purge {
                card: card.as_deref(),
                used,
            });
            match crate::storage::report(purge, older_than_days) {
                Ok(report) => vec![Event::Storage { report }],
                Err(message) => vec![Event::Error { message }],
            }
        }
        Request::List | Request::Subscribe => {
            let mut out = vec![snapshot_event()];
            if matches!(req, Request::Subscribe) {
                out.extend(all_snapshots().into_iter().map(|ev| match ev {
                    Event::Snapshot {
                        agent,
                        cols,
                        rows,
                        text,
                        status,
                    } => Event::Frame {
                        agent,
                        cols,
                        rows,
                        text,
                        status,
                        seq: 0,
                    },
                    other => other,
                }));
                let ids: Vec<String> = {
                    let map = agents().lock().expect("agents mutex");
                    map.keys().cloned().collect()
                };
                for id in ids {
                    out.push(Event::Messages {
                        agent: id.clone(),
                        messages: crate::transcript::messages(&id),
                    });
                }
            }
            out
        }
        Request::Send {
            agent, text, id, ..
        } if crate::remote::is_remote(&agent) => {
            match crate::remote::send_from_user(&agent, &text, id.as_deref()) {
                Ok(()) => vec![Event::Ok],
                Err(err) => vec![Event::Error {
                    message: err.to_string(),
                }],
            }
        }
        Request::HoldSend { text, .. } if crate::secrets::found_in(&text).is_some() => {
            let name = crate::secrets::found_in(&text).unwrap_or_default();
            vec![Event::Error {
                message: format!(
                    "This message holds the value of secret {name}, so it was not kept. Bots use secrets by name."
                ),
            }]
        }
        Request::HoldSend { agent, text, id } => match hold_send(&agent, &text, id.as_deref()) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::CancelHeld { agent, id } => {
            if crate::held::cancel(&agent, &id) {
                vec![Event::Ok]
            } else {
                vec![Event::Error {
                    message: "that message is no longer held".into(),
                }]
            }
        }
        Request::Send { text, .. } if crate::secrets::found_in(&text).is_some() => {
            let name = crate::secrets::found_in(&text).unwrap_or_default();
            vec![Event::Error {
                message: format!(
                    "This message holds the value of secret {name}, so it was not sent. Bots use secrets by name."
                ),
            }]
        }
        Request::Send {
            agent,
            text,
            steer,
            id,
        } => match send_user_line(&agent, &text, &text, steer, false, id.as_deref()) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::Interrupt { agent } if crate::remote::is_remote(&agent) => {
            match crate::remote::cancel(&agent) {
                Ok(()) => vec![Event::Ok],
                Err(err) => vec![Event::Error {
                    message: err.to_string(),
                }],
            }
        }
        Request::Interrupt { agent } => match interrupt_turn(&agent) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::CancelQueued { agent, message_id } => match cancel_by_user(&agent, &message_id) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::EditQueued {
            agent,
            message_id,
            text,
        } => match edit_queued(&agent, &message_id, &text) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::SendQueued { agent, message_id } => match send_queued_now(&agent, &message_id) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::Approve {
            agent,
            allow,
            always,
        } => match approve_agent(&agent, allow, always) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::Ask { .. } => vec![Event::Error {
            message: "ask waits on the calling connection".into(),
        }],
        Request::SecretRequest { .. } | Request::SecretRun { .. } => vec![Event::Error {
            message: "this waits on the calling connection".into(),
        }],
        Request::SecretAnswer {
            agent,
            message_id,
            values,
            user_value,
            scope,
            storage,
            keychain,
            domains,
            closed,
            note,
        } => {
            let typed = SecretTyped { values, user_value, scope, storage, keychain, domains, note };
            match answer_secret(&agent, &message_id, typed, closed) {
                Ok(()) => vec![Event::Ok],
                Err(err) => vec![Event::Error { message: err.to_string() }],
            }
        }
        Request::SecretList { agent } => match secret_list(agent.as_deref()) {
            Ok(ev) => vec![ev],
            Err(err) => vec![Event::Error { message: err.to_string() }],
        },
        Request::SecretForget { name, agent, scope } => {
            match secret_forget(&name, agent.as_deref(), scope.as_deref()) {
                Ok(()) => vec![Event::Ok],
                Err(err) => vec![Event::Error { message: err.to_string() }],
            }
        }
        Request::SecretUpdate { name, scope, keychain } => match secret_keychain(&name, &scope, keychain) {
            Ok(secret) => vec![Event::Secret { secret }],
            Err(err) => vec![Event::Error { message: err.to_string() }],
        },
        Request::SecretPut { name, scope, old_scope, about, keychain, domains, value } => {
            match secret_put(name, &scope, old_scope.as_deref(), about, keychain, &domains, value) {
                Ok(secret) => vec![Event::Secret { secret }],
                Err(err) => vec![Event::Error { message: err.to_string() }],
            }
        }
        Request::AccountPut { old, domains, about, scope, keychain, user_name, user, pass_name, pass } => {
            let put = || -> anyhow::Result<crate::secrets::AccountInfo> {
                let new = crate::secrets::NewAccount {
                    domains: crate::secrets::clean_domains(&domains)?,
                    about,
                    scope: parse_scope_key(&scope)?,
                    storage: crate::secrets::Storage::Saved,
                    keychain,
                    user_name,
                    user,
                    pass_name,
                    pass: pass.map(|p| p.0),
                    agent: None,
                };
                let now = crate::secrets::now_ms();
                crate::secrets::with_store(|s, v| s.put_account(new, old.as_deref(), now, v))
            };
            match put() {
                Ok(account) => {
                    // A renamed or moved account is the same one.
                    if let Some(old) = old.filter(|old| *old != account.key) {
                        drop_picks(crate::account_pick::moved(&old, &account.key));
                    }
                    vec![Event::Account { account }]
                }
                Err(err) => vec![Event::Error { message: err.to_string() }],
            }
        }
        Request::AccountPickForget { agent, site } => match crate::account_pick::forget(&agent, &site) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error { message: err.to_string() }],
        },
        Request::AccountForget { key } => {
            match crate::secrets::with_store(|s, v| s.forget_account(&key, v)) {
                Ok(true) => {
                    drop_picks(crate::account_pick::forget_account(&key));
                    vec![Event::Ok]
                }
                Ok(false) => vec![Event::Error { message: format!("no account {key}") }],
                Err(err) => vec![Event::Error { message: err.to_string() }],
            }
        }
        Request::Reconnect { agent } => match request_reconnect(&agent) {
            Ok(event) => vec![event],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::ShowFile { agent, path } => match show_file(&agent, &path) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::AskClose {
            agent,
            id,
            last,
            reason,
        } => match ask_close(&agent, id.as_deref(), last, &reason) {
            Ok((id, question)) => vec![Event::AskClosed { id, question }],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::SnoozeChoice {
            agent,
            message_id,
            until,
            when,
        } => match snooze_choice(&agent, &message_id, until, &when) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::HandOffChoice {
            agent,
            message_id,
            to,
            note,
        } => match hand_off_choice(&agent, &message_id, &to, &note) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::AnswerAs {
            from,
            card_id,
            picks,
            values,
            decline,
            ask_user,
        } => match if ask_user {
            ask_user_for(&from, &card_id)
        } else {
            answer_as(&from, &card_id, &picks, &values, decline.as_deref())
        } {
            Ok(text) => vec![Event::Answered { text }],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::LoginStart { agent } => match login_cli(&agent) {
            Ok((program, cmd0)) => match crate::login::start(&program, &cmd0) {
                Ok(()) => vec![Event::Ok],
                Err(err) => vec![Event::Error { message: format!("{err:#}") }],
            },
            Err(err) => vec![Event::Error { message: err.to_string() }],
        },
        Request::LoginInput { agent, data } => {
            match login_cli(&agent).and_then(|(program, _)| crate::login::input(&program, &data)) {
                Ok(()) => vec![Event::Ok],
                Err(err) => vec![Event::Error { message: err.to_string() }],
            }
        }
        Request::LoginCancel { agent } => match login_cli(&agent) {
            Ok((program, _)) => {
                crate::login::cancel(&program);
                vec![Event::Ok]
            }
            Err(err) => vec![Event::Error { message: err.to_string() }],
        },
        Request::LoginScreen { agent } => match login_cli(&agent) {
            Ok((program, _)) => {
                let (text, state) = match crate::login::screen(&program) {
                    Some((text, state)) => (text, format!("{state:?}").to_lowercase()),
                    None => (String::new(), "none".into()),
                };
                vec![Event::LoginScreen { cli: program, text, state }]
            }
            Err(err) => vec![Event::Error { message: err.to_string() }],
        },
        Request::SendHeldNow { agent, message_id } => match send_held_now(&agent, &message_id) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::UndoAnswer { agent, message_id } => match undo_answer(&agent, &message_id) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::AnswerChoice {
            agent,
            message_id,
            answers,
            values,
            others,
            closed,
            set_aside,
            note,
            attachments,
            attachment_names,
        } => match if closed && set_aside {
            // A window from before cards stayed open under a send asks this
            // to close one; it stays.
            Ok(())
        } else if closed {
            answer_choice_by(&agent, &message_id, answers, values, others, true, vec![], vec![], None, &note)
        } else {
            answer_choice(&agent, &message_id, answers, values, others, closed, attachments, attachment_names)
        } {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        // Answered in `handle_client`, which can wait on the network.
        Request::RemoteProbe { .. }
        | Request::RemoteJoin { .. }
        | Request::RemoteList
        | Request::RemoteSet { .. }
        | Request::RemoteLeave { .. }
        | Request::TeamMemory { .. }
        | Request::TeamMemoryAppend { .. }
        | Request::TeamMemorySet { .. } => vec![Event::Error {
            message: "remote requests are answered on the connection".into(),
        }],
                Request::Search { query } => vec![Event::Search {
            hits: search_corpus(&query),
        }],
        Request::Tell {
            from,
            to,
            text,
            now,
            fyi,
            summary,
        } => {
            let result = if fyi {
                tell_fyi(&from, &to, &text)
            } else {
                tell_with(&from, &to, &text, now)
            };
            // A normal tell, once it is accepted. `--now` and `--fyi` leave
            // the line that is already there. A handoff Crew delivers itself
            // goes through `tell_with` and does not come through here.
            if result.is_ok() && !now && !fyi {
                if let Some(line) = assigned_summary(false, false, summary.as_deref(), &text) {
                    let id = to.trim();
                    if known_agent(id) && crate::remote::split_id(id).is_none() {
                        note_task(id, &line);
                    }
                }
            }
            match result {
                Ok(note) => vec![Event::Told {
                    from: from_id(&from),
                    to,
                    now,
                    fyi,
                    note,
                }],
                Err(err) => vec![Event::Error {
                    message: err.to_string(),
                }],
            }
        }
        Request::Input { agent, data } => match write_pty(&agent, &data, false) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::Resize { agent, cols, rows } => match resize_agent(&agent, cols, rows) {
            Ok(()) => vec![Event::Ok],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::Snapshot { agent } => match snapshot_agent(&agent) {
            Ok(ev) => vec![ev],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::Messages { agent } => match messages_agent(&agent) {
            Ok(ev) => vec![ev],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::MessagesPage {
            agent,
            start,
            end,
            tail,
            need,
            since_ts,
            rev,
        } => match known_chat(&agent).and_then(|()| {
            // A parked chat whose file could not be read is an error, so the
            // window keeps what it shows rather than an empty chat.
            crate::transcript::messages_page(
                &agent,
                start,
                end,
                tail,
                need.as_deref(),
                since_ts,
                rev.as_deref(),
            )
            .map_err(anyhow::Error::msg)
        }) {
            Ok(page) => vec![Event::MessagesPage {
                agent,
                messages: page.messages,
                start: page.start,
                total: page.total,
                rev: page.rev,
                unchanged: page.unchanged,
            }],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        req @ Request::AddAgent { .. } => manage::add_agent(req),
        Request::Mobile { action, arg } => {
            let done = match action.as_str() {
                "status" => Ok(crate::web::status()),
                "on" => crate::web::set_enabled(true),
                "off" => crate::web::set_enabled(false),
                "pair" => crate::web::new_pair_code(),
                "revoke" => crate::web::revoke(arg.as_deref().unwrap_or_default()),
                "push_on" => crate::web::push_enabled(arg.as_deref().unwrap_or_default(), true),
                "push_off" => crate::web::push_enabled(arg.as_deref().unwrap_or_default(), false),
                "https_on" => crate::web::set_https(true),
                "https_off" => crate::web::set_https(false),
                // `arg` is `{"password": "…" | null, "on": bool, "dropDevices": bool}`:
                // a password sets it and turns it on; none turns the saved one on or off.
                "password" => {
                    let v: serde_json::Value = serde_json::from_str(arg.as_deref().unwrap_or("{}")).unwrap_or_default();
                    crate::web::set_password(
                        v["password"].as_str(),
                        v["on"].as_bool().unwrap_or(false),
                        v["dropDevices"].as_bool().unwrap_or(false),
                    )
                }
                other => Err(anyhow::anyhow!("unknown mobile action {other}")),
            };
            match done {
                Ok(info) => vec![Event::Mobile { info }],
                Err(err) => vec![Event::Error {
                    message: err.to_string(),
                }],
            }
        }
        Request::CloneAgent { id, name, parts } => match clone_agent(&id, name, parts) {
            Ok(new_id) => vec![Event::Cloned { id: new_id }, snapshot_event()],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::RemoveAgent { id } => match remove_agent(&id) {
            Ok(()) => vec![Event::Ok, snapshot_event()],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::GroupMember { bot, group } => manage::group_member(&bot, group),
        Request::GroupAdd { name, bots, folder, lead, new_lead, worktree, memory } => match manage::group_add_set(
            &name,
            &bots,
            folder,
            lead,
            new_lead,
            manage::GroupSetup { worktree, memory },
        ) {
            Ok(group) => vec![Event::Group { group }, snapshot_event()],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::GroupSetLead { group, lead, new_lead } => manage::set_group_lead(&group, lead, new_lead),
        // A lead's, on a card (`manage::gate`): the user makes bots directly.
        Request::TeamPropose { .. } => vec![Event::Error {
            message: crate::perms::say::team_user_not_here(paths::locale() == "ko"),
        }],
        Request::GetSubCleanup { bot } => manage::cleanup_event(&bot),
        Request::SetSubCleanup { bot, archive_on_remove, idle_min } => {
            manage::set_sub_cleanup(&bot, archive_on_remove, idle_min)
        }
        Request::KeepSub { bot } => manage::keep_sub(&bot),
        Request::GroupArchive { action, id, stop, slot } => {
            let done = match action.as_str() {
                "archive" => archive_group(&id, stop, slot),
                "restore" => restore_archived_group(&id),
                "delete" => delete_archived_group(&id),
                other => Err(anyhow::anyhow!("unknown group action {other}")),
            };
            match done {
                Ok(info) => vec![Event::GroupArchive { info }, snapshot_event()],
                Err(err) => vec![Event::Error {
                    message: err.to_string(),
                }],
            }
        }
        Request::SetAgent {
            id,
            model,
            effort,
            unset_model,
            unset_effort,
            title,
            description,
            role,
            unset_title,
            unset_description,
            unset_role,
            avatar,
            unset_avatar,
            shape,
            color,
            name,
            cwd,
            unset_cwd,
        } => match set_agent(
            &id,
            model,
            effort,
            unset_model,
            unset_effort,
            title,
            description,
            role,
            unset_title,
            unset_description,
            unset_role,
            avatar,
            unset_avatar,
            shape,
            color,
            name,
            cwd,
            unset_cwd,
        ) {
            Ok(()) => vec![Event::Ok, snapshot_event()],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::SetCli { id, cli, cmd } => match set_cli(&id, &cli, cmd) {
            Ok(()) => vec![Event::Ok, snapshot_event()],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::Reset {
            agent,
            drop_routines,
        } => match reset_agent(&agent, drop_routines) {
            Ok(archive) => vec![
                Event::Reset {
                    agent,
                    archive,
                    drop_routines,
                },
                snapshot_event(),
            ],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::AddRoutine {
            agent,
            name,
            schedule,
            prompt,
            skip_if_running,
        } => match add_routine(&agent, name, schedule, prompt, skip_if_running) {
            Ok(()) => vec![Event::Ok, snapshot_event()],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::RemoveRoutine { agent, key } => match remove_routine(&agent, &key) {
            Ok(()) => vec![Event::Ok, snapshot_event()],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::SetRoutineEnabled {
            agent,
            key,
            enabled,
            notify,
        } => match set_routine_enabled(&agent, &key, enabled) {
            Ok(moved) => {
                if let (true, Some(name)) = (notify, moved) {
                    note_routine_switch(&agent, &name, enabled);
                }
                vec![Event::Ok, snapshot_event()]
            }
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::RunRoutine { agent, key } => match run_routine(&agent, &key) {
            Ok(()) => vec![Event::Ok, snapshot_event()],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::EditRoutine {
            agent,
            key,
            name,
            schedule,
            prompt,
            skip_if_running,
        } => match edit_routine(&agent, &key, name, schedule, prompt, skip_if_running) {
            Ok(()) => vec![Event::Ok, snapshot_event()],
            Err(err) => vec![Event::Error {
                message: err.to_string(),
            }],
        },
        Request::FallbackStandings => vec![Event::FallbackStandings {
            list: crate::fallback::standings(&crate::fallback::load().unwrap_or_default()),
        }],
        Request::RoutineRuns { agent, key } => vec![Event::RoutineRuns {
            agent: agent.clone(),
            key: key.clone(),
            runs: crate::routine_log::list(&agent, &key),
        }],
        Request::Shutdown => {
            // `crew stop`, or an app of another version taking over. The
            // client wrote which into crew.log just before.
            eprintln!("[crew] asked to shut down");
            let _ = shutdown.send(true);
            vec![Event::Shutdown]
        }
    }
}

fn list_agents() -> Vec<AgentInfo> {
    let map = agents().lock().expect("agents mutex");
    let cfgs = configs().lock().expect("configs mutex");
    let mut list: Vec<AgentInfo> = map
        .values()
        .map(|s| {
            let status = s.status();
            let cfg = cfgs.get(s.id());
            AgentInfo {
                id: s.id().to_string(),
                name: cfg
                    .map(|c| c.display_name().to_string())
                    .unwrap_or_else(|| s.name().to_string()),
                status,
                cmd: cfg.map(|c| c.cmd.clone()).unwrap_or_else(|| s.cmd()),
                cwd: cfg
                    .map(|c| crate::config::Config::default_cwd(c).display().to_string())
                    .unwrap_or_else(|| s.cwd().display().to_string()),
                model: cfg.and_then(|c| c.model.clone()),
                effort: cfg.and_then(|c| c.effort),
                avatar: cfg.and_then(|c| c.avatar.clone()),
                avatar_shape: cfg.and_then(|c| c.avatar_shape),
                avatar_color: cfg.and_then(|c| c.avatar_color.clone()),
                title: cfg.and_then(|c| c.title.clone()),
                description: cfg.and_then(|c| c.description.clone()),
                role: cfg.and_then(|c| c.role.clone()),
                api_key: cfg.and_then(|c| c.key_name().map(str::to_string)),
                routines: cfg.map(|c| c.routines.clone()).unwrap_or_default(),
                preview: None,
                last_ts: 0,
                suggest: None,
                headless: cfg.is_some_and(|c| c.headless),
                failed: false,
                asking: false,
                ask_title: None,
                for_bot: false,
                finish_quiet: false,
                awaiting: false,
                answered: false,
                remote: None,
                remote_online: false,
                watch: s.watch(),
                subagents: crate::transcript::subagents_of(s.id()),
                work_dir: Some(s.cwd().display().to_string()),
                waiting_on: Vec::new(),
                waiting_failed: Vec::new(),
                asleep: None,
                covered: None,
                login: None,
                held: Vec::new(),
                task: None,
                compacting: false,
                sub: None,
                clears_at: None,
                waiting: 0,
                working_min: None,
            }
        })
        .collect();
    // `answers_a_bot` takes the config lock itself.
    drop(cfgs);
    drop(map);
    list.sort_by(|a, b| a.id.cmp(&b.id));
    let mut waiting = waiting_map();
    // Read once: a card's quote is in the user's language.
    let en = paths::locale() == "en";
    for a in &mut list {
        a.waiting_on = waiting.remove(&a.id).unwrap_or_default();
        a.waiting_failed = failed_waits_of(&a.id)
            .into_iter()
            .filter(|bot| a.waiting_on.contains(bot))
            .collect();
        let chat = crate::transcript::summary(&a.id, en);
        a.preview = chat.preview;
        a.last_ts = chat.last_ts;
        a.suggest = crate::suggest::of(&a.id);
        a.failed = turn_failed(&a.id);
        a.asking = chat.asking;
        if a.asking {
            a.ask_title = chat.ask_title;
        }
        a.for_bot = finish_for_a_bot(&a.id);
        a.awaiting = finish_waits(&a.id, &a.waiting_on);
        a.answered = a.awaiting && answers_while_waiting(&a.id);
        a.held = crate::held::of(&a.id);
        a.task = task_of(&a.id);
        a.compacting = is_compacting(&a.id);
        a.waiting = lines_waiting(&a.id);
        a.working_min = (a.status == AgentStatus::Working)
            .then(|| working_since(&a.id))
            .flatten();
    }
    mark_rests(&mut list);
    // Sub bots, for the sidebar and `crew agent list`.
    let book = crate::perms::load_cached();
    for a in &mut list {
        a.sub = crate::perms::sub_of(&book, &a.id).cloned();
        if a.sub.is_some() {
            a.clears_at = subs::clears_at(&a.id);
        }
    }
    list.extend(crate::remote::agent_infos());
    // Read only when the setting is on: the window asks for this list often.
    if paths::lead_only_notify() {
        let groups = crate::groups::load().unwrap_or_default();
        for a in &mut list {
            a.finish_quiet = crate::notify::finish_quiet(&a.id, &groups, a.asking);
        }
    }
    list
}

/// Which idle bots rest because their CLI used up its plan, and which another
/// AI covers. Read outside the agent and config locks: it may read plan files.
/// A bot with a turn, a question, or a stopped CLI is never marked: it shows
/// what it is doing, and a terminal bot has no turns to turn away.
fn mark_rests(list: &mut [AgentInfo]) {
    use crate::fallback::Rest;
    let sample_of = |a: &AgentInfo| {
        let mut sample = crate::config::AgentConfig::new(a.id.clone(), a.name.clone(), a.cmd.clone(), None);
        sample.api_key = a.api_key.clone();
        sample
    };
    for a in list.iter_mut() {
        if a.cmd.is_empty() || !is_headless(&a.id) {
            continue;
        }
        let sample = sample_of(a);
        // A bot on an API key has no login to wait for.
        if sample.key_name().is_none() && crate::login::needed(&sample.binary_name()) {
            a.login = Some(sample.binary_name());
        }
    }
    use std::collections::HashMap;
    let mut by_slot: HashMap<String, Rest> = HashMap::new();
    for a in list.iter_mut() {
        if a.status != AgentStatus::Idle || a.asking || a.cmd.is_empty() || !is_headless(&a.id) {
            continue;
        }
        let sample = sample_of(a);
        let program = sample.binary_name();
        let key = sample.key_name().map(str::to_string);
        let slot = sample.own_slot();
        let rest = by_slot
            .entry(slot.clone())
            .or_insert_with(|| crate::fallback::rest_of(&slot, &sample))
            .clone();
        let until = |limit: crate::fallback::Limit| (limit.known && limit.until != i64::MAX).then_some(limit.until);
        match rest {
            Rest::Awake => {}
            Rest::Asleep(limit) => {
                a.asleep = Some(crate::protocol::Asleep { cli: program, key, until: until(limit) });
            }
            Rest::Covered { to, via_key, limit } => {
                a.covered = Some(crate::protocol::Covered {
                    from: program,
                    from_key: key,
                    to,
                    via_key,
                    until: until(limit),
                });
            }
        }
    }
}

fn all_snapshots() -> Vec<Event> {
    let map = agents().lock().expect("agents mutex");
    map.values().map(|s| s.snapshot_event()).collect()
}

fn snapshot_agent(id: &str) -> anyhow::Result<Event> {
    let map = agents().lock().expect("agents mutex");
    let session = map.get(id).with_context(|| format!("unknown agent {id}"))?;
    Ok(session.snapshot_event())
}

fn known_chat(id: &str) -> anyhow::Result<()> {
    let map = agents().lock().expect("agents mutex");
    if !map.contains_key(id) && !crate::remote::is_remote(id) {
        anyhow::bail!("unknown agent {id}");
    }
    Ok(())
}

fn messages_agent(id: &str) -> anyhow::Result<Event> {
    known_chat(id)?;
    Ok(Event::Messages {
        agent: id.to_string(),
        messages: crate::transcript::messages(id),
    })
}

fn is_headless(id: &str) -> bool {
    matches!(
        agents().lock().expect("agents mutex").get(id),
        Some(LiveAgent::Headless(_))
    )
}

/// What the line does to the turn under way, and whether a prompt that turn
/// never answered went back for this line to take along.
fn apply_user_interrupt(
    id: &str,
    text: &str,
    steer: bool,
) -> anyhow::Result<(UserSendAction, bool)> {
    let status = live_status(id)?;
    // A PTY bot cannot be stopped mid-turn, so a steer there waits like any send.
    let steer = steer && is_headless(id);
    let action = crate::interrupt::member_turn_action(true, status, text, steer);
    let mut gave_back = false;
    match action {
        UserSendAction::Stop => interrupt_turn(id)?,
        UserSendAction::Redirect => {
            let left_open = let_go_asks(id);
            gave_back = halt_turn_as(id, false, true)?;
            note_cards_left_open(id, &left_open);
        }
        UserSendAction::Start => {}
    }
    Ok((action, gave_back))
}

fn send_agent(id: &str, text: &str) -> anyhow::Result<()> {
    send_agent_shown(id, text, text)
}

fn send_agent_shown(id: &str, shown: &str, text: &str) -> anyhow::Result<()> {
    send_from_user(id, shown, text, false)
}

/// A question card's answer goes on with the bot that asked. A bot @named in
/// it is the one the answer means, not one the user pointed at, so the line
/// carries no mention hint, the same as when `crew ask` takes the answer itself.
fn send_answer(id: &str, shown: &str, text: &str) -> anyhow::Result<()> {
    send_user_line(id, shown, text, false, true, None)
}

/// `send_answer` for a card's answer. The turn it starts is the one the card
/// was asked in: a question Crew sent to its boss carries on for that boss,
/// so what the bot does with the answer comes back to it, as the work it
/// asked for always did.
fn send_card_answer(id: &str, card: &crate::protocol::ChoiceCard, shown: &str, text: &str) -> anyhow::Result<()> {
    send_user_line_as(id, shown, text, false, true, None, answer_origin(card))
}

/// Who a card's answer goes on for: the boss a routed question was sent to,
/// or the user.
fn answer_origin(card: &crate::protocol::ChoiceCard) -> TurnOrigin {
    match &card.routed {
        Some(routed) => TurnOrigin {
            from: routed.to.clone(),
            reply_agent: Some(routed.to.clone()),
            ..TurnOrigin::default()
        },
        None => TurnOrigin::user(),
    }
}

/// `steer` stops a turn under way and starts this message in its place, ahead
/// of what was waiting. Without it, the message waits its turn.
fn send_from_user(id: &str, shown: &str, text: &str, steer: bool) -> anyhow::Result<()> {
    send_user_line(id, shown, text, steer, false, None)
}

/// `answer`: the line is a question card's answer. It carries no mention hint,
/// and its row is marked, since the card already shows it.
/// `row_id`: the id the window already drew the line under.
fn send_user_line(
    id: &str,
    shown: &str,
    text: &str,
    steer: bool,
    answer: bool,
    row_id: Option<&str>,
) -> anyhow::Result<()> {
    send_user_line_as(id, shown, text, steer, answer, row_id, TurnOrigin::user())
}

/// `send_user_line` for a turn another origin asked for (`answer_origin`).
fn send_user_line_as(
    id: &str,
    shown: &str,
    text: &str,
    steer: bool,
    answer: bool,
    row_id: Option<&str>,
    origin: TurnOrigin,
) -> anyhow::Result<()> {
    let push = || {
        // A line already in the chat (words left on a card) goes as it is.
        let drawn = row_id.and_then(|row| crate::transcript::find_last(id, |m| (m.id == row).then(|| m.clone())));
        if let Some(drawn) = drawn {
            drawn
        } else if answer {
            crate::transcript::push_answer(id, shown)
        } else {
            crate::transcript::push_user_as(id, "user", shown, row_id)
        }
    };
    let (action, gave_back) = apply_user_interrupt(id, text, steer)?;
    if action == UserSendAction::Stop {
        push();
        return Ok(());
    }
    ensure_accepts_turn(id)?;
    let roster = crate::remote::with_remote(roster_vec());
    let msg = push();
    // Teammates the line @names are not messaged: the hint tells the bot who
    // the user meant, and the bot sends what it needs to with `crew tell`.
    let delivered = if answer {
        text.to_string()
    } else {
        crate::config::with_mention_hint(text, id, &roster)
    };
    let mut then = VecDeque::new();
    let headless_joins = is_headless(id) && !is_slash_command(text);
    if matches!(live_status(id), Ok(AgentStatus::Blocked)) {
        // A message to a bot waiting on allow / deny answers it, as Allow
        // does: the turn goes on in this one, and what waited on it waits on
        // this.
        then.extend(take_followers(id));
    }
    let sent_row = msg.id.clone();
    let started = if action == UserSendAction::Redirect && gave_back && headless_joins {
        steer_with_unanswered(id, &delivered, msg.id.clone(), &mut then)
    } else if action == UserSendAction::Redirect {
        steer_delivery(id, &delivered, msg.id.clone(), &mut then)
    } else {
        // A terminal takes each Enter as a prompt of its own, so only a
        // headless CLI gets waiting lines together. A command goes alone.
        submit_delivery_then(
            id,
            &delivered,
            true,
            Some(msg.id.clone()),
            headless_joins,
            origin.clone(),
            &mut then,
        )
    };
    // The turn never started and the line is not already waiting: keep it at
    // the front, still queued.
    if started.is_err() && !inbox_has(id, &msg.id) {
        put_queued_front(
            id,
            PendingDelivery {
                text: delivered,
                newline: true,
                msg_id: Some(msg.id),
                joins: action != UserSendAction::Redirect && headless_joins,
                origin,
                then: VecDeque::new(),
                parked: false,
            },
        );
        // What waited on a blocked turn goes on without it.
        if agent_busy(id).unwrap_or(true) {
            queue_serial_after(id, then);
        } else {
            release(then);
        }
    }
    // The line waits for the turn, and that turn may be sitting in `crew ask`:
    // let it go, or the message waits behind the card for minutes.
    if !answer && inbox_has(id, &sent_row) {
        let_go_asks(id);
    }
    started
}

/// Keep a line the user typed for a sleeping bot. It is sent once the bot's
/// CLI is out of its limit (`tick_held`). Only a bot that chats can hold one.
fn hold_send(id: &str, text: &str, row_id: Option<&str>) -> anyhow::Result<()> {
    if text.trim().is_empty() {
        anyhow::bail!("an empty message cannot be held");
    }
    if crate::remote::is_remote(id) {
        anyhow::bail!("a teammate's bot cannot hold a message");
    }
    ensure_accepts_turn(id)?;
    if !is_headless(id) {
        anyhow::bail!("agent {id} has no turns to hold a message for");
    }
    crate::held::add(id, text, row_id);
    Ok(())
}

/// Hand over the held lines whose bot's CLI is out of its limit again, and
/// drop those of a bot that is gone. A line the bot refuses (it exited) is
/// said in its chat, not lost without a word.
fn tick_held() {
    use crate::held::Turn;
    let due = crate::held::take_due(|id| {
        let program = {
            let cfgs = match configs().lock() {
                Ok(c) => c,
                Err(_) => return Turn::Wait,
            };
            match cfgs.get(id) {
                Some(cfg) => cfg.own_slot(),
                None => return Turn::Drop,
            }
        };
        if crate::fallback::limited(&program).is_some() {
            Turn::Wait
        } else {
            Turn::Send
        }
    });
    for (agent, held) in due {
        if let Err(err) = send_user_line(&agent, &held.text, &held.text, false, false, Some(&held.id)) {
            eprintln!("[crew] held line for {agent}: {err:#}");
            let note = undelivered_line(&agent, &format!("{err:#}"));
            crate::transcript::push_system(&agent, "crew", &note, None);
        }
    }
}

fn ensure_accepts_turn(id: &str) -> anyhow::Result<()> {
    let map = agents().lock().expect("agents mutex");
    let live = map.get(id).with_context(|| format!("unknown agent {id}"))?;
    match live {
        LiveAgent::Headless(_) => Ok(()),
        LiveAgent::Pty(session) => {
            let inner = session.inner.lock().expect("pty inner");
            if inner.status == AgentStatus::Exited {
                anyhow::bail!("agent {id} has exited");
            }
            Ok(())
        }
    }
}

fn from_id(from: &str) -> String {
    let from = from.trim();
    if from.is_empty() {
        "user".into()
    } else {
        from.to_string()
    }
}

fn tell_agent(from: &str, to: &str, text: &str) -> anyhow::Result<()> {
    tell_agent_origin(from, to, text, None, true, &mut VecDeque::new())
}

/// `crew tell`, `--now` or not. What it returns is said to the sender: how
/// long the tell will wait, so a bot is not left guessing why nothing came.
fn tell_with(from: &str, to: &str, text: &str, now: bool) -> anyhow::Result<Option<String>> {
    let to = to.trim();
    if now {
        return tell_now(from, to, text);
    }
    // Read before the tell: once it starts, the teammate is busy with it.
    let note = wait_note(to);
    tell_agent(from, to, text)?;
    Ok(note)
}

/// `crew tell --fyi`: a note `to` reads with its next prompt. It shows in
/// both chats like a tell, but it starts no turn, so nothing answers it and
/// nobody is woken. For a rule, or news that needs no reply.
fn tell_fyi(from: &str, to: &str, text: &str) -> anyhow::Result<Option<String>> {
    let to = to.trim();
    if crate::remote::split_id(to).is_some() && !known_agent(to) {
        anyhow::bail!("--fyi reaches bots on this PC only. Send {to} a plain `crew tell`.");
    }
    if !known_agent(to) {
        return Err(unknown_agent(to));
    }
    if is_closing(to) {
        return Err(closing_error(to));
    }
    let from = from_id(from);
    if from == to {
        anyhow::bail!("a note to yourself goes in `crew memory`");
    }
    let row = crate::transcript::push_system(to, &from, text, None);
    enqueue_fyi(to, &from, text, Some(&row.id));
    if from != "user" && known_agent(&from) {
        crate::transcript::push_notice(&from, &format!("to:{to}"), text, None);
    }
    let _ = events().send(Event::Told {
        from,
        to: to.to_string(),
        now: false,
        fyi: true,
        note: None,
    });
    Ok(Some(format!(
        "{to} reads this with its next message. It starts no turn, and no answer comes back to you."
    )))
}

/// When each bot's turn in progress began.
fn turn_starts() -> &'static Mutex<HashMap<String, Instant>> {
    static STARTS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    STARTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Whole minutes since `id`'s turn began, when Crew started that turn.
fn working_since(id: &str) -> Option<u64> {
    turn_starts()
        .lock()
        .ok()?
        .get(id)
        .map(|at| at.elapsed().as_secs() / 60)
}

/// Lines that wait for `id` to take them: in its inbox, and tells still
/// behind their sender's turn. Memory only, as the bot list reads it often.
fn lines_waiting(id: &str) -> u32 {
    let inbox = inbox()
        .lock()
        .ok()
        .and_then(|map| map.get(id).map(VecDeque::len))
        .unwrap_or(0);
    let behind = serial_board()
        .lock()
        .map(|board| {
            board
                .queues
                .values()
                .map(|q| q.iter().filter(|job| job.to == id).count())
                .sum::<usize>()
        })
        .unwrap_or(0);
    u32::try_from(inbox + behind).unwrap_or(u32::MAX)
}

fn minutes_working(id: &str) -> u64 {
    turn_starts()
        .lock()
        .ok()
        .and_then(|map| map.get(id).map(|at| at.elapsed().as_secs() / 60))
        .unwrap_or(0)
}

/// Why a tell to `to` will wait, when it will: the turn it is in, and what
/// already waits ahead of it. None when `to` can start on it.
fn wait_note(to: &str) -> Option<String> {
    if !known_agent(to) {
        return None;
    }
    let ahead = inbox()
        .lock()
        .ok()
        .and_then(|map| map.get(to).map(VecDeque::len))
        .unwrap_or(0);
    let behind = match ahead {
        0 => String::new(),
        1 => ", behind 1 other message".to_string(),
        n => format!(", behind {n} other messages"),
    };
    let why = match live_status(to).ok()? {
        AgentStatus::Working => match minutes_working(to) {
            0 => format!("{to} is working on something else"),
            1 => format!("{to} has been working for 1 minute"),
            n => format!("{to} has been working for {n} minutes"),
        },
        AgentStatus::Blocked => format!("{to} is waiting on the user's approval"),
        _ if ahead > 0 => format!("{to} has messages waiting"),
        _ => return None,
    };
    Some(format!(
        "{why}, so your tell waits until it is free{behind}. If it is urgent, such as stop, cancel, or hold, send it with `crew tell --now {to} ...` instead."
    ))
}

/// `crew tell --now`: the tell does not wait for the sender's turn to end,
/// and a headless teammate stops the turn it is in and starts on this, as a
/// user's steer does. That stop ends the chain of the turn it cuts off. A
/// terminal cannot be stopped mid-turn, so there it waits as any tell.
fn tell_now(from: &str, to: &str, text: &str) -> anyhow::Result<Option<String>> {
    if crate::remote::split_id(to).is_some() && !known_agent(to) {
        tell_agent_origin(from, to, text, None, true, &mut VecDeque::new())?;
        return Ok(Some(format!(
            "{to} is on another PC, so --now does not apply: the tell went as usual."
        )));
    }
    if !known_agent(to) {
        return Err(unknown_agent(to));
    }
    ensure_accepts_turn(to)?;
    let mut note = None;
    // A turn waiting on approval is answered by the next message anyway.
    if matches!(live_status(to), Ok(AgentStatus::Working)) {
        if is_headless(to) {
            halt_turn(to, from_id(from) == "user")?;
        } else {
            note = Some(format!(
                "{to} runs in a terminal, which cannot be stopped mid-turn, so your tell waits until it is free."
            ));
        }
    }
    // The sender's own turn does not hold it back.
    tell_agent_origin(from, to, text, None, false, &mut VecDeque::new())?;
    Ok(note)
}

/// A tell sent for `from` once its owner allowed it, as if `from` sent it in
/// the turn `origin` stands for.
pub(crate) fn tell_as(
    from: &str,
    to: &str,
    text: &str,
    origin: Option<TurnOrigin>,
) -> anyhow::Result<()> {
    tell_agent_origin(from, to, text, origin, true, &mut VecDeque::new())
}

/// Crew's own word to `bot`, which opens a turn. It reads like a local bot's
/// answer, so a representative's waiting job picks it up.
pub(crate) fn wake_from_crew(bot: &str, text: &str) -> anyhow::Result<()> {
    ensure_accepts_turn(bot)?;
    let origin = TurnOrigin {
        from: "crew".into(),
        ..TurnOrigin::default()
    };
    let envelope = crate::protocol::envelope("crew", text);
    let msg = crate::transcript::push_system(bot, "crew", text, None);
    submit_delivery(bot, &envelope, true, Some(msg.id), origin)
}

/// The origin `from`'s tell carries, from the turn it was sent from.
fn tell_origin(from: &str, text: &str, parent: Option<&TurnOrigin>) -> TurnOrigin {
    let envelope = crate::protocol::envelope(from, text);
    let parsed = targeting::origin_from_envelope(&envelope);
    targeting::inherit_origin(parent, parsed)
}

/// `then` is the rest of a chain that waits on this tell's turn.
fn tell_agent_origin(
    from: &str,
    to: &str,
    text: &str,
    origin: Option<TurnOrigin>,
    allow_defer: bool,
    then: &mut VecDeque<SerialJob>,
) -> anyhow::Result<()> {
    let to = to.trim();
    if to.is_empty() {
        anyhow::bail!("unknown agent {to}");
    }
    if crate::remote::split_id(to).is_some() && !known_agent(to) {
        return tell_remote(from, to, text, origin, then);
    }
    {
        let map = agents().lock().expect("agents mutex");
        if !map.contains_key(to) {
            return Err(unknown_agent(to));
        }
    }
    if is_closing(to) {
        return Err(closing_error(to));
    }
    let from = from_id(from);
    ensure_accepts_turn(to)?;
    // A representative handing a teammate's work outside its folder waits
    // for its owner to pick the bot.
    if allow_defer
        && from != "user"
        && crate::remote::hold_local_tell(
            &from,
            to,
            text,
            origin.clone().or_else(|| get_origin(&from)),
            &roster_vec(),
        )
    {
        return Ok(());
    }
    // Hold this tell until the sender is idle so it does not overlap that turn.
    // A representative's own `crew tell` during a remote job: the job waits
    // for that bot's answer instead of ending with this turn.
    if allow_defer && from != "user" && from != to && crate::remote::is_rep(&from) {
        crate::remote::on_local_tell(&from, get_origin(&from).as_ref());
    }
    if allow_defer && from != "user" && from != to {
        let epoch = serial_epoch(&from);
        if agent_busy(&from).unwrap_or(false) {
            // It runs once this turn is over, when the bot may be on another:
            // the reply goes where this turn's would.
            let sent_from = origin.clone().or_else(|| get_origin(&from));
            if defer_tell_saved(&from, epoch, to, &from, text, sent_from)
                && !matches!(
                    live_status(&from),
                    Ok(AgentStatus::Working | AgentStatus::Blocked)
                )
            {
                pump_inbox(&from);
            }
            return Ok(());
        }
        // The turn that ran it was stopped. Saying "ok" would let the bot
        // believe it went; it did not, and the command says so.
        if agent_interrupted(&from) {
            anyhow::bail!("this turn was stopped, so the tell to {to} was not sent");
        }
    }
    let envelope = crate::protocol::envelope(&from, text);
    let parent = origin.or_else(|| get_origin(&from));
    let mut origin = tell_origin(&from, text, parent.as_ref());
    // A chain hands its answer back to the bot it started with. When that is
    // a teammate on another PC, the local bot a representative asked answers
    // the representative instead: it wakes, and decides what goes out.
    if crate::remote::is_rep(&from)
        && origin
            .reply_agent
            .as_deref()
            .is_some_and(|r| crate::remote::split_id(r).is_some() && !known_agent(r))
    {
        origin.reply_agent = Some(from.clone());
    }
    let msg = match take_shown_as(to, text) {
        Some(line) => crate::transcript::push_tell_line(to, &line),
        None => crate::transcript::push_system(to, &from, text, asked_by(&origin, to)),
    };
    // `to` hears this instead of the reply waiting for it from `from`, once
    // the delivery starts (`settle_handoff`).
    if from != "user" && from != to {
        hold_handoff(to, &from, &msg.id);
    }
    if let Err(err) = submit_delivery_then(
        to,
        &envelope,
        true,
        Some(msg.id.clone()),
        false,
        origin,
        then,
    ) {
        // Nothing went out, so the reply is still the answer.
        settle_handoff(to, &msg.id, false);
        return Err(err);
    }
    if from != "user" && from != to {
        note_asked(&from, to);
        let known = agents()
            .lock()
            .ok()
            .map(|map| map.contains_key(&from))
            .unwrap_or(false);
        if known {
            // Sent from a turn another bot asked for, it is part of that exchange.
            let peer = parent.as_ref().and_then(|p| asked_by(p, &from));
            crate::transcript::push_notice(&from, &format!("to:{to}"), text, peer);
        }
    }
    let _ = events().send(Event::Told {
        from: from.clone(),
        to: to.to_string(),
        now: false,
        fyi: false,
        note: None,
    });
    sync_waiting();
    Ok(())
}

/// A tell to a bot on another PC. It goes out through the router now: the
/// remote bot runs there, so nothing here waits for the sender to be idle,
/// and the rest of a chain (`then`) goes out right after it instead of
/// waiting on a turn here.
fn tell_remote(
    from: &str,
    to: &str,
    text: &str,
    origin: Option<TurnOrigin>,
    then: &mut VecDeque<SerialJob>,
) -> anyhow::Result<()> {
    let from = from_id(from);
    let parent = origin.or_else(|| get_origin(&from));
    let asker = (from != "user" && known_agent(&from)).then_some(from.as_str());
    let rid = crate::remote::tell(asker, to, text)?;
    if let Some(asker) = asker {
        note_asked(asker, &rid);
        crate::transcript::push_remote_tell(&rid, asker, text, Some(asker.to_string()));
        let peer = parent.as_ref().and_then(|p| asked_by(p, asker));
        crate::transcript::push_notice(asker, &format!("to:{rid}"), text, peer);
    } else {
        crate::transcript::push_user(&rid, "user", text);
    }
    let _ = events().send(Event::Told {
        from,
        to: rid,
        now: false,
        fyi: false,
        note: None,
    });
    sync_waiting();
    if !then.is_empty() {
        run_chain(std::mem::take(then));
    }
    Ok(())
}

/// A teammate's tell from another PC, for its representative `bot`. It runs
/// like a tell from a local bot: `from` is the remote id the reply goes to.
pub(crate) fn remote_deliver(bot: &str, from: &str, text: &str) -> anyhow::Result<String> {
    let origin = TurnOrigin {
        from: from.to_string(),
        reply_agent: Some(from.to_string()),
        ..TurnOrigin::default()
    };
    ensure_accepts_turn(bot)?;
    let envelope = crate::protocol::envelope(from, text);
    let msg = crate::transcript::push_system(bot, from, text, asked_by(&origin, bot));
    submit_delivery(bot, &envelope, true, Some(msg.id.clone()), origin)?;
    Ok(msg.id)
}

/// Take back row `row` if it still waits in `bot`'s line. `false` once its
/// turn started, or it is gone.
pub(crate) fn cancel_waiting(bot: &str, row: &str) -> bool {
    cancel_queued(bot, row).is_ok()
}

/// A remote bot's sealed reply to the local bot that asked it, as a local
/// peer's reply would land.
pub(crate) fn remote_reply(asker: &str, from: &str, text: &str) {
    if !known_agent(asker) || text.trim().is_empty() {
        return;
    }
    let row = crate::transcript::push_handoff(asker, from, text);
    enqueue_handoff(asker, from, text, Some(&row.id));
}

/// The remote bot is done: wake the bot that asked, as `wake_asker` does.
pub(crate) fn remote_wake(asker: &str, from: &str) {
    if !known_agent(asker) {
        return;
    }
    let wake = TurnOrigin {
        from: from.to_string(),
        ..TurnOrigin::default()
    };
    let Some(reply) = take_handoff_from(asker, from) else {
        return;
    };
    let text = crate::protocol::handoff_envelope(from, &reply.text);
    if submit_delivery(asker, &text, true, None, wake).is_err() {
        restore_handoffs(asker, vec![reply]);
    }
}

/// A representative's turn is over: its remote job ends, or waits on a local
/// bot it asked. Called while the turn still holds its origin.
pub(crate) fn remote_turn_over(id: &str) {
    if !crate::remote::is_rep(id) {
        return;
    }
    let origin = get_origin(id);
    // An error with nothing said is not an answer: the teammate hears it failed.
    if !(turn_failed(id) && crate::remote::end_job(id, origin.as_ref(), "failed")) {
        crate::remote::turn_over(id, origin.as_ref());
    }
}

/// A teammate's job the CLI never answered ends as unresponsive. Its prompt
/// is theirs, so it does not stay parked here. `false`: park as usual.
fn unheard_remote_job(id: &str) -> bool {
    if crate::remote::is_rep(id)
        && crate::remote::end_job(id, get_origin(id).as_ref(), "unresponsive")
    {
        forget_prompt(id);
        return true;
    }
    false
}

pub(crate) fn agent_config(id: &str) -> Option<AgentConfig> {
    configs().lock().ok()?.get(id).cloned()
}

/// Archive `id`'s chat and open a new session, as the reset button does.
pub(crate) fn fresh_start(id: &str) -> anyhow::Result<()> {
    reset_agent(id, false).map(|_| ())
}

pub(crate) fn turn_origin(id: &str) -> Option<TurnOrigin> {
    get_origin(id)
}

pub(crate) fn agent_status(id: &str) -> Option<AgentStatus> {
    live_status(id).ok()
}

/// Another PC's stop of a job it sent here: not this user's, so the bot's
/// cards stay.
pub(crate) fn stop_turn(id: &str) -> anyhow::Result<()> {
    halt_turn(id, false)?;
    pump_inbox(id);
    Ok(())
}

/// A card for the human in `agent`'s chat, answered on the returned channel.
pub(crate) fn open_ask(
    agent: &str,
    asks: &[AskQuestion],
) -> anyhow::Result<(String, oneshot::Receiver<Event>)> {
    start_ask(agent, asks)
}

fn deliver(id: &str, text: &str, newline: bool, skip_rows: &[String]) -> anyhow::Result<()> {
    let live = {
        let map = agents().lock().expect("agents mutex");
        map.get(id)
            .cloned()
            .with_context(|| format!("unknown agent {id}"))?
    };
    match live {
        LiveAgent::Pty(_) => {
            // Only a terminal types the prompt back. A headless CLI streams its
            // reply alone, and an echo armed there ate any reply that opened
            // like the prompt: "반가워" got back "워요.".
            crate::transcript::expect_echo(id, text);
            write_pty(id, text, newline)
        }
        LiveAgent::Headless(session) => {
            let cfg = clone_agent_cfg(id)?;
            let roster = crate::remote::roster_for(id, roster_vec());
            headless::kick(session, cfg, roster, text.to_string(), skip_rows.to_vec())
        }
    }
}

fn write_agent(id: &str, text: &str, newline: bool) -> anyhow::Result<()> {
    write_pty(id, text, newline)
}

fn write_pty(id: &str, text: &str, newline: bool) -> anyhow::Result<()> {
    let session = {
        let map = agents().lock().expect("agents mutex");
        let live = map.get(id).with_context(|| format!("unknown agent {id}"))?;
        live.pty()
            .with_context(|| format!("agent {id} is headless (no PTY)"))?
    };
    {
        let mut inner = session.inner.lock().expect("pty inner");
        if inner.status == AgentStatus::Exited {
            anyhow::bail!("agent {id} has exited");
        }
        inner.writer.write_all(text.as_bytes())?;
        if newline && !text.ends_with('\n') {
            inner.writer.write_all(b"\n")?;
        }
        inner.writer.flush()?;
        inner.last_output = Instant::now();
        if inner.status != AgentStatus::Exited {
            inner.status = AgentStatus::Working;
            inner.seq += 1;
        }
    }
    emit_frame(&session);
    Ok(())
}

fn resize_agent(id: &str, cols: u16, rows: u16) -> anyhow::Result<()> {
    let cols = cols.max(20);
    let rows = rows.max(8);
    let live = {
        let map = agents().lock().expect("agents mutex");
        map.get(id)
            .cloned()
            .with_context(|| format!("unknown agent {id}"))?
    };
    match live {
        LiveAgent::Headless(session) => {
            if let Ok(mut inner) = session.inner.lock() {
                inner.cols = cols;
                inner.rows = rows;
                inner.seq += 1;
            }
            emit_agent_frame(id);
            Ok(())
        }
        LiveAgent::Pty(session) => {
            {
                let mut inner = session.inner.lock().expect("pty inner");
                inner.master.resize(portable_pty::PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })?;
                inner.parser.set_size(rows, cols);
                inner.cols = cols;
                inner.rows = rows;
                inner.seq += 1;
            }
            emit_frame(&session);
            Ok(())
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_agent(
    id: String,
    name: String,
    cmd: Vec<String>,
    cwd: Option<String>,
    model: Option<String>,
    effort: Option<crate::config::Effort>,
    headless: bool,
    quiet: bool,
) -> anyhow::Result<()> {
    add_agent_with(id, name, cmd, cwd, model, effort, headless, quiet, BotLook::default())
}

/// What a new bot is made with besides its AI: set before it is registered,
/// so no list ever shows it without them.
#[derive(Default)]
struct BotLook {
    role: Option<String>,
    description: Option<String>,
    shape: Option<AvatarShape>,
    color: Option<String>,
    /// The group it goes in, an id `groups.json` has.
    group: Option<String>,
}

#[allow(clippy::too_many_arguments)]
fn add_agent_with(
    id: String,
    name: String,
    cmd: Vec<String>,
    cwd: Option<String>,
    model: Option<String>,
    effort: Option<crate::config::Effort>,
    headless: bool,
    quiet: bool,
    look: BotLook,
) -> anyhow::Result<()> {
    let color = look
        .color
        .filter(|c| !c.trim().is_empty())
        .map(|c| parse_hex_color(&c))
        .transpose()?;
    let cwd = cwd
        .filter(|s| !s.trim().is_empty())
        .or_else(|| Some(crate::config::default_add_cwd(&id)));
    let ask_id = id.clone();
    let mut cfg = AgentConfig::new(
        id.clone(),
        if name.is_empty() { id } else { name },
        cmd,
        cwd,
    );
    cfg.model = model.filter(|m| !m.is_empty());
    if let Some(effort) = effort {
        check_effort(&cfg.cmd, effort)?;
    }
    cfg.effort = effort;
    cfg.headless = headless;
    // A new bot on the default AI starts on its key, when that AI runs on one.
    if !headless {
        cfg.api_key = crate::fallback::start_key(
            AgentCli::from_cmd(&cfg.cmd),
            cfg.model.as_deref(),
            cfg.effort,
            &crate::fallback::load().unwrap_or_default(),
        );
    }
    cfg.role = look.role.filter(|s| !s.trim().is_empty());
    cfg.description = look.description.filter(|s| !s.trim().is_empty());
    cfg.avatar_shape = look.shape;
    cfg.avatar_color = color;
    insert_placed(cfg, look.group.as_deref())?;
    if !quiet {
        ask_new_bot(&ask_id);
    }
    Ok(())
}

/// Make the bot, in `group` when one is given. It is put in the group
/// before it starts, so its first turn already works as one of the group
/// (its folder rule, its worktree), and again once it is in the list, as a
/// window that wrote its layout meanwhile may have left it out. Not made, it
/// is in no group.
fn insert_placed(cfg: AgentConfig, group: Option<&str>) -> anyhow::Result<()> {
    let Some(group) = group else {
        return insert_spawned_agent(cfg);
    };
    let id = cfg.id.trim().to_string();
    // Moving it first would take a bot that has the id out of its group.
    if known_agent(&id) {
        anyhow::bail!(crate::perms::say::id_taken(&id, paths::locale() == "ko"));
    }
    let was = manage::put_in(&id, group)?;
    if let Err(err) = insert_spawned_agent(cfg) {
        // Back where it was: one made with the same id meanwhile keeps its place.
        manage::take_out(&id, &was);
        return Err(err);
    }
    if let Err(err) = manage::put_in(&id, group) {
        eprintln!("[crew] {id} into {group}: {err:#}");
    }
    Ok(())
}

/// A new headless bot speaks first and asks what work it should take.
/// A shell stub has nothing to ask with. A failed turn still leaves the bot.
fn ask_new_bot(id: &str) {
    ask_once(id, &new_bot_ask(crate::paths::locale() == "en"));
}

/// A cloned headless bot speaks first: a short hello, then what to take on.
/// A shell stub has nothing to say it with. A failed turn still leaves the copy.
fn greet_clone(id: &str, source_name: &str, memory: bool, chat: bool) {
    ask_once(
        id,
        &cloned_bot_ask(source_name, crate::paths::locale() == "en", memory, chat),
    );
}

fn ask_once(id: &str, note: &str) {
    if !is_headless(id) {
        return;
    }
    let text = crate::protocol::system_envelope(note);
    let origin = TurnOrigin {
        skip_judgment: true,
        ..TurnOrigin::user()
    };
    if let Err(err) = submit_delivery(id, &text, true, None, origin) {
        eprintln!("[crew] spawn ask {id}: {err:#}");
    }
}

fn clone_agent(
    src_id: &str,
    name: Option<String>,
    parts: crate::protocol::CloneParts,
) -> anyhow::Result<String> {
    clone_agent_by(src_id, name, parts, None)
}

/// `by_bot`: the bot that clones itself. The copy runs its AI as Crew
/// starts it, whatever command the original runs, takes no routines, and is
/// that bot's sub bot from before it is made.
fn clone_agent_by(
    src_id: &str,
    name: Option<String>,
    parts: crate::protocol::CloneParts,
    by_bot: Option<&str>,
) -> anyhow::Result<String> {
    let src = clone_agent_cfg(src_id)?;
    let source_name = src.display_name().to_string();
    // An archived bot's id is still its own: a copy on it would be made
    // over what is kept of it.
    let existing: Vec<String> = roster_vec()
        .into_iter()
        .map(|a| a.id)
        .chain(crate::group_archive::load().into_iter().flat_map(|g| g.bots.into_iter().map(|b| b.id)))
        .collect();
    let mut cfg = src.duplicate(
        name.as_deref(),
        existing.iter().map(|s| s.as_str()),
        crate::worktree::isolates,
    );
    if !parts.routines || by_bot.is_some() {
        cfg.routines.clear();
    }
    if by_bot.is_some() {
        let cli = AgentCli::from_cmd(&src.cmd).context("a bot on a command Crew does not know is not cloned")?;
        cfg.cmd = cli.default_cmd();
        cfg.headless = false;
    }
    // A terminal's chat is read off its screen. The copy's terminal would
    // show none of it, so it starts empty.
    let chat = parts.chat && !src.uses_pty();
    let new_id = cfg.id.clone();
    let prompt_mode = cfg.prompt_mode();
    let marked = match by_bot {
        Some(me) => Some(manage::mark_made(me, &new_id, None).map_err(|why| anyhow::anyhow!(why))?),
        None => None,
    };
    // A bot's copy is its sub bot, in its group.
    let group = by_bot.and_then(crate::groups::folder_of).map(|g| g.id);
    let made = (|| {
        if parts.avatar {
            cfg.avatar = crate::avatar::copy_for(src.avatar.as_deref(), &cfg.id);
        }
        if parts.memory {
            crate::memory::copy(src_id, &cfg.id)?;
        }
        if parts.feedback {
            crate::feedback::copy(src_id, &cfg.id, chat).map_err(|why| anyhow::anyhow!(why))?;
        }
        insert_placed(cfg, group.as_deref())
    })();
    if let Err(err) = made {
        if let Some(before) = marked {
            manage::unmark_made(&new_id, before);
        }
        let _ = crate::feedback::clear(&new_id);
        return Err(err);
    }
    if chat {
        carry_chat(src_id, &new_id, prompt_mode);
    }
    greet_clone(&new_id, &source_name, parts.memory, chat);
    Ok(new_id)
}

/// The copy starts with the original's chat, and its CLI hears it too: the
/// copy has no CLI session yet, so its first one reads the chat once as a
/// recap. That session is the copy's own; the original's is never resumed. A
/// prompt-mode CLI reads the chat on every turn anyway.
fn carry_chat(src_id: &str, new_id: &str, prompt_mode: bool) {
    crate::transcript::copy_chat(src_id, new_id);
    if prompt_mode {
        return;
    }
    if let Some(recap) = crate::transcript::recap(new_id) {
        if let Err(err) = crate::headless::save_recap(new_id, &recap) {
            eprintln!("[crew] {new_id}: recap for the copied chat: {err:#}");
        }
    }
}

fn insert_spawned_agent(mut cfg: AgentConfig) -> anyhow::Result<()> {
    cfg.id = cfg.id.trim().to_string();
    if cfg.cmd.is_empty() {
        anyhow::bail!("cmd is empty");
    }
    // Minted ids are always in range; the CLI takes one verbatim. An id the
    // filesystem folds (`춘식이` and `죠르디` both become `___`) would share
    // one transcript, and one starting with `ch:` decodes as a room.
    if !crate::config::valid_agent_id(&cfg.id) {
        anyhow::bail!("{}", crate::config::id_rule(&cfg.id));
    }
    {
        let map = agents().lock().expect("agents mutex");
        if map.contains_key(&cfg.id) {
            anyhow::bail!("agent {} already exists", cfg.id);
        }
    }
    // An agent whose `open_agent` failed at startup is logged and skipped, so
    // it holds a config with no live session. It still owns its id and its
    // transcript, and the check above would not see it.
    if configs()
        .lock()
        .expect("configs mutex")
        .contains_key(&cfg.id)
    {
        anyhow::bail!("agent {} already exists", cfg.id);
    }
    if let Some(ref cwd) = cfg.cwd {
        paths::create_cwd(&paths::expand_tilde(cwd))?;
    }
    let id = cfg.id.clone();
    let mut roster = roster_vec();
    if !roster.iter().any(|a| a.id == cfg.id) {
        roster.push(cfg.clone());
    }
    // The id is new, so nothing on disk belongs to it. Clear both before
    // opening: `open_agent` resumes `cli-sessions/<id>` when it exists, which
    // would answer with a dead bot's context that the user cannot even see.
    crate::transcript::drop_agent(&id);
    crate::headless::clear_session(&id);
    crate::headless::clear_recap(&id);
    let live = open_agent(&cfg, DEFAULT_COLS, DEFAULT_ROWS, false, &roster)?;
    agents()
        .lock()
        .expect("agents mutex")
        .insert(id.clone(), live);
    configs()
        .lock()
        .expect("configs mutex")
        .insert(id.clone(), cfg);
    save_state()?;
    inject_roster_update_to(Some(&id), subs::roster_audience(&id).as_ref());
    Ok(())
}

/// What a failed test did not get to: its bots go, and with them the turns
/// they would have gone on to start in the middle of the next test. "Claude
/// needs its login" is process-wide, so it goes too.
#[cfg(test)]
pub(crate) fn clean_after_failed_test() {
    let ids: Vec<String> = configs().lock().map(|map| map.keys().cloned().collect()).unwrap_or_default();
    for id in ids {
        let _ = interrupt_turn(&id);
        let _ = remove_agent(&id);
    }
    crate::login::forget("claude");
}

fn remove_agent(id: &str) -> anyhow::Result<()> {
    let closing = Closing::mark(id).ok_or_else(|| already_closing(id))?;
    let removed = remove_marked(&closing, subs::Why::User, None);
    if removed.is_err() {
        unmark_and_pump(closing);
    }
    removed
}

/// A removal that did not happen: the bot takes lines again, and one whose
/// start was refused while it was marked starts now.
fn unmark_and_pump(closing: Closing) {
    let id = closing.0.clone();
    drop(closing);
    pump_inbox_inner(&id);
}

/// Removes the bot `closing` marks. `why` is what a sub bot's kept chat says
/// of its going, and `sub` its line as the caller read it (a removal Crew
/// starts keeps the chat even when `perms.json` cannot be read now).
fn remove_marked(
    closing: &Closing,
    why: subs::Why,
    sub: Option<crate::perms::Sub>,
) -> anyhow::Result<()> {
    let id = closing.0.as_str();
    if !agents().lock().expect("agents mutex").contains_key(id) {
        anyhow::bail!("unknown agent {id}");
    }
    // Read while it is still a sub bot in its group.
    let audience = subs::roster_audience(id);
    // A sub bot's chat is kept first when its maker keeps them. One that
    // cannot be kept stops the removal here, with nothing gone.
    let kept = subs::keep_chat(id, why, sub)?;
    let session = {
        let mut map = agents().lock().expect("agents mutex");
        map.remove(id)
            .with_context(|| format!("unknown agent {id}"))?
    };
    configs().lock().expect("configs mutex").remove(id);
    crate::remote::on_bot_removed(id);
    crate::avatar::clear(id);
    let _ = crate::secrets::with_store(|s, v| {
        s.forget_bot(id, v);
        Ok(())
    });
    drop_picks(crate::account_pick::forget_bot(id));
    crate::headless::clear_session(id);
    crate::headless::clear_recap(id);
    clear_inbox(id);
    crate::held::forget(id);
    drop_waits(id);
    // Before the kill, which would otherwise put a silent prompt back.
    forget_prompt(id);
    clear_agent_context(id, false);
    session.kill();
    // The chat goes with the bot: a question routed through it must not be
    // left waiting on a card that is gone.
    release_routed(&crate::transcript::pending_choices(id), "removed");
    // The cards go with the chat: what waits on them is let go.
    fail_asks(&open_card_ids(id), "interrupted");
    // After the kill: an in-flight headless turn persists through `push_tool`
    // and may run `crew memory append`, either of which would write its file
    // back moments after we unlink it.
    crate::transcript::drop_agent(id);
    crate::memory::remove(id);
    // The system prompt its Claude CLI read, memory and all.
    let _ = std::fs::remove_file(paths::cli_prompt_path(id));
    let _ = crate::pins::clear(id);
    let _ = crate::archive_drops::clear(id);
    let _ = crate::feedback::clear(id);
    forget_auto_approve(id);
    crate::perms::forget(id);
    note_turn_failed(id, false);
    if let Ok(mut map) = failed_waits().lock() {
        map.remove(id);
        map.values_mut().for_each(|list| list.retain(|w| w.bot != id));
        map.retain(|_, list| !list.is_empty());
    }
    if let Some(kept) = &kept {
        kept.say();
    }
    save_state()?;
    inject_roster_update_to(None, audience.as_ref());
    Ok(())
}

fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// A tell to a bot the daemon does not hold: unknown, or put away with its
/// group, which the sender is told so it does not look for a typo.
fn unknown_agent(id: &str) -> anyhow::Error {
    match crate::group_archive::holding(id) {
        Some(held) => anyhow::anyhow!(crate::group_archive::archived_note(
            &crate::paths::locale(),
            id,
            &held.group.name
        )),
        None => anyhow::anyhow!("unknown agent {id}"),
    }
}

/// Put a group away: it leaves the sidebar and its bots leave the daemon (no
/// process, roster entry, routine or tell), and all that they were is kept for
/// `restore_archived_group`. Chats, memory, pins, avatars, sessions, group
/// memory and worktrees stay where they are. Bots that are working are stopped
/// first, but only when `stop` says the user agreed.
fn archive_group(group_id: &str, stop: bool, slot: Option<usize>) -> anyhow::Result<serde_json::Value> {
    use crate::group_archive::ArchivedGroup;
    let groups = crate::groups::load()?;
    let group = groups
        .iter()
        .find(|g| g.id == group_id && g.id != crate::groups::UNGROUPED_ID)
        .cloned()
        .with_context(|| format!("unknown group {group_id}"))?;
    let cfgs: Vec<AgentConfig> = {
        let held = configs().lock().expect("configs mutex");
        crate::group_archive::bot_ids(&group)
            .iter()
            .filter_map(|id| held.get(id).cloned())
            .collect()
    };
    // Marked for the whole archive, as a removal is: one being removed is
    // left to that, and none is removed while it is put away.
    let _held = HeldBots::all(cfgs.iter().map(|c| c.id.as_str()))?;
    // A router's representative speaks for this PC: archiving it would leave
    // teammates talking to a bot that is gone.
    if let Some(rep) = cfgs.iter().find(|c| crate::remote::is_rep(&c.id)) {
        if crate::paths::locale() == "en" {
            anyhow::bail!(
                "{} represents this PC on a router, so its group cannot be archived. Leave the router first.",
                rep.id
            );
        }
        anyhow::bail!(
            "{} 라우터 대표 봇이라 이 그룹은 보관할 수 없어요. 먼저 라우터에서 나가 주세요.",
            crate::ko_particle::topic(&rep.id)
        );
    }
    let working: Vec<&str> = cfgs
        .iter()
        .filter(|c| matches!(live_status(&c.id), Ok(AgentStatus::Working | AgentStatus::Blocked)))
        .map(|c| c.id.as_str())
        .collect();
    if !working.is_empty() && !stop {
        anyhow::bail!("{} bots are working: {}", working.len(), working.join(", "));
    }
    let stopped = working.len();
    // The record first: a crash after this leaves the bots restorable.
    let mut archived = crate::group_archive::load();
    archived.retain(|g| g.group.id != group.id);
    archived.push(ArchivedGroup {
        group: group.clone(),
        bots: cfgs.clone(),
        archived_at: unix_ms(),
        slot,
    });
    crate::group_archive::save(&archived)?;
    for cfg in &cfgs {
        park_agent(&cfg.id);
    }
    save_state()?;
    let rest: Vec<_> = groups.into_iter().filter(|g| g.id != group.id).collect();
    crate::groups::save(&rest)?;
    inject_roster_update(None);
    Ok(serde_json::json!({
        "id": group.id,
        "bots": cfgs.len(),
        "routines": cfgs.iter().map(|c| c.routines.len()).sum::<usize>(),
        "stopped": stopped,
    }))
}

/// A bot leaves the daemon and keeps its files. What waits for it and what runs
/// stop; its process ends; its chat is saved and let go of. The session id,
/// memory, pins and avatar are left, so the next turn after a restore opens
/// the same session.
///
/// Not `transcript::park`, which only moves an idle chat's rows out of
/// memory while its bot stays: this takes the bot, and its chat, away.
fn park_agent(id: &str) {
    // Lines still waiting are cancelled, so a restore does not send them days late.
    // Only the queued rows are copied, not the chat. A parked chat has none.
    let waiting: Vec<String> = crate::transcript::queued_rows(id)
        .into_iter()
        .filter(|(m, _)| m.role == Role::User)
        .map(|(m, _)| m.id)
        .collect();
    for msg in waiting {
        let _ = cancel_queued(id, &msg);
    }
    // Before the stop. A prompt the CLI had written nothing for goes back to
    // wait when its turn is stopped, and its line is then saved `queued`: the
    // restart after a restore would send it days late, as `restore_waiting`
    // sends every queued line. The line stays in the chat as sent.
    forget_prompt(id);
    let _ = halt_turn(id, true);
    let session = agents().lock().expect("agents mutex").remove(id);
    configs().lock().expect("configs mutex").remove(id);
    clear_inbox(id);
    drop_waits(id);
    clear_agent_context(id, false);
    if let Some(session) = session {
        session.kill();
    }
    crate::transcript::unload_agent(id);
    forget_auto_approve(id);
    note_turn_failed(id, false);
    if let Ok(mut map) = failed_waits().lock() {
        map.remove(id);
        map.values_mut().for_each(|list| list.retain(|w| w.bot != id));
        map.retain(|_, list| !list.is_empty());
    }
}

/// The lines of `id`'s chat marked waiting are marked sent. They stay in the
/// chat; only the claim that they wait goes, and with it the sending again.
fn settle_waiting_rows(id: &str) {
    let rows: Vec<String> = crate::transcript::queued_rows(id)
        .into_iter()
        .map(|(m, _)| m.id)
        .collect();
    for row in rows {
        crate::transcript::set_queued(id, &row, false);
        forget_wait(id, &row);
    }
}

/// Bring an archived group back: its bots to the daemon with their routines as
/// they were, and the group to the end of the sidebar's list (the window moves
/// it to `slot`). A group id or name taken since is made new.
fn restore_archived_group(group_id: &str) -> anyhow::Result<serde_json::Value> {
    let mut archived = crate::group_archive::load();
    let at = archived
        .iter()
        .position(|g| g.group.id == group_id)
        .with_context(|| format!("unknown archived group {group_id}"))?;
    let held = archived[at].clone();
    {
        let cfgs = configs().lock().expect("configs mutex");
        if let Some(taken) = held.bots.iter().find(|b| cfgs.contains_key(&b.id)) {
            anyhow::bail!("a bot with the id {} exists already", taken.id);
        }
    }
    let mut groups = crate::groups::load()?;
    let mut group = held.group.clone();
    if groups.iter().any(|g| g.id == group.id) {
        group.id = crate::groups::new_group_id(&groups, unix_ms() as u128);
    }
    group.name = crate::groups::unique_group_name(&groups, &group.name);
    let mut roster = roster_vec();
    roster.extend(held.bots.iter().cloned());
    {
        let mut cfgs = configs().lock().expect("configs mutex");
        for cfg in &held.bots {
            cfgs.insert(cfg.id.clone(), cfg.clone());
        }
    }
    for cfg in &held.bots {
        crate::transcript::restore_agent(&cfg.id);
        // Nothing waits in an archived bot: archiving cancelled it all. A line
        // still marked waiting was left by an older archive, and the next
        // start of the daemon would send it, however late.
        settle_waiting_rows(&cfg.id);
        match open_agent(cfg, DEFAULT_COLS, DEFAULT_ROWS, false, &roster) {
            Ok(live) => {
                agents()
                    .lock()
                    .expect("agents mutex")
                    .insert(cfg.id.clone(), live);
            }
            Err(err) => eprintln!("[crew] failed to open {}: {err:#}", cfg.id),
        }
    }
    save_state()?;
    groups.push(group.clone());
    crate::groups::save(&groups)?;
    archived.remove(at);
    crate::group_archive::save(&archived)?;
    inject_roster_update(None);
    Ok(serde_json::json!({
        "id": group.id,
        "bots": held.bots.len(),
        "slot": held.slot,
    }))
}

/// An archived group is deleted for good: each bot the way a removed bot is,
/// its chat, memory, pins, avatar and session gone, and the group's memory.
fn delete_archived_group(group_id: &str) -> anyhow::Result<serde_json::Value> {
    let mut archived = crate::group_archive::load();
    let at = archived
        .iter()
        .position(|g| g.group.id == group_id)
        .with_context(|| format!("unknown archived group {group_id}"))?;
    let held = archived.remove(at);
    for cfg in &held.bots {
        let id = cfg.id.as_str();
        crate::avatar::clear(id);
        crate::headless::clear_session(id);
        crate::headless::clear_recap(id);
        crate::transcript::drop_agent(id);
        crate::memory::remove(id);
        let _ = crate::pins::clear(id);
        let _ = crate::archive_drops::clear(id);
        let _ = crate::feedback::clear(id);
        crate::perms::forget(id);
    }
    crate::memory::remove_group(&held.group.id);
    crate::group_archive::save(&archived)?;
    Ok(serde_json::json!({ "id": held.group.id, "bots": held.bots.len() }))
}

fn inject_roster_update(skip: Option<&str>) {
    inject_roster_update_to(skip, None);
}

/// `only`: just these bots hear it. A sub bot comes and goes often, and only
/// its group and its maker work with it (`subs::roster_audience`).
fn inject_roster_update_to(skip: Option<&str>, only: Option<&HashSet<String>>) {
    let roster = roster_vec();
    let ids: Vec<String> = match agents().lock() {
        Ok(map) => map
            .iter()
            .filter(|(id, session)| {
                if skip == Some(id.as_str()) || only.is_some_and(|only| !only.contains(id.as_str()))
                {
                    return false;
                }
                session.pty().is_some() && session.is_live()
            })
            .map(|(id, _)| id.clone())
            .collect(),
        Err(_) => return,
    };
    // Read once for every bot here, not once per bot.
    let groups = crate::groups::load().unwrap_or_default();
    for id in ids {
        let Some(agent) = roster.iter().find(|a| a.id == id) else {
            continue;
        };
        let folder = crate::groups::group_of(&groups, &id);
        let text = crate::protocol::system_envelope(&roster_update_text(agent, &roster, folder));
        if let Err(err) = write_agent(&id, &text, true) {
            eprintln!("[crew] roster update {id}: {err:#}");
        }
    }
}

fn persist_config(cfg: &AgentConfig) -> anyhow::Result<()> {
    configs()
        .lock()
        .expect("configs mutex")
        .insert(cfg.id.clone(), cfg.clone());
    save_state()
}

/// An effort the CLI would refuse to start with is not stored.
fn check_effort(cmd: &[String], effort: Effort) -> anyhow::Result<()> {
    if let Some(cli) = AgentCli::from_cmd(cmd) {
        if !Effort::of(cli).contains(&effort) {
            anyhow::bail!("{} does not take --effort {}", format!("{cli:?}").to_lowercase(), effort.as_str());
        }
    }
    Ok(())
}

fn set_agent(
    id: &str,
    model: Option<String>,
    effort: Option<Effort>,
    unset_model: bool,
    unset_effort: bool,
    title: Option<String>,
    description: Option<String>,
    role: Option<String>,
    unset_title: bool,
    unset_description: bool,
    unset_role: bool,
    avatar: Option<String>,
    unset_avatar: bool,
    shape: Option<AvatarShape>,
    color: Option<String>,
    name: Option<String>,
    cwd: Option<String>,
    unset_cwd: bool,
) -> anyhow::Result<()> {
    let mut cfg = {
        let cfgs = configs().lock().expect("configs mutex");
        cfgs.get(id)
            .cloned()
            .with_context(|| format!("unknown agent {id}"))?
    };
    if unset_model {
        cfg.model = None;
    } else if let Some(model) = model {
        cfg.model = empty_to_none(model);
    }
    if unset_effort {
        cfg.effort = None;
    } else if let Some(effort) = effort {
        check_effort(&cfg.cmd, effort)?;
        cfg.effort = Some(effort);
    }
    if unset_title {
        cfg.title = None;
    } else if let Some(title) = title {
        cfg.title = empty_to_none(title);
    }
    if unset_description {
        cfg.description = None;
    } else if let Some(description) = description {
        cfg.description = empty_to_none(description);
    }
    if unset_role {
        cfg.role = None;
    } else if let Some(role) = role {
        cfg.role = empty_to_none(role);
    }
    if let Some(shape) = shape {
        cfg.avatar_shape = Some(shape);
    }
    if let Some(color) = color {
        cfg.avatar_color = Some(parse_hex_color(&color)?);
    }
    let mut renamed = false;
    if let Some(name) = name {
        let name = name.trim();
        if !name.is_empty() && name != cfg.name {
            cfg.name = name.to_string();
            renamed = true;
        }
    }
    if unset_cwd {
        cfg.cwd = None;
    } else if let Some(cwd) = cwd {
        cfg.cwd = empty_to_none(cwd);
    }
    crate::avatar::apply(&mut cfg, avatar, unset_avatar)?;
    persist_config(&cfg)?;
    if renamed {
        inject_roster_update(None);
    }
    crate::remote::on_profile_changed(id);
    Ok(())
}

/// Moves a bot to another CLI in place: each turn builds its command and picks
/// its parser from the config. The old CLI's session cannot follow, so the
/// chat as it stands is saved for the new CLI's first turn.
fn set_cli(id: &str, cli: &str, cmd: Vec<String>) -> anyhow::Result<()> {
    let custom = cli.eq_ignore_ascii_case("custom");
    let parsed = if custom {
        if cmd.is_empty() {
            anyhow::bail!("pass a command");
        }
        None
    } else {
        Some(AgentCli::from_key(cli)?)
    };
    let mut cfg = clone_agent_cfg(id)?;
    if let Some(parsed) = parsed {
        if AgentCli::from_cmd(&cfg.cmd) == Some(parsed) && !cfg.headless {
            return Ok(());
        }
    }
    if custom && cfg.headless && cfg.cmd == cmd {
        return Ok(());
    }
    let session = {
        let map = agents().lock().expect("agents mutex");
        match map.get(id) {
            Some(LiveAgent::Headless(session)) => session.clone(),
            Some(LiveAgent::Pty(_)) => anyhow::bail!("agent {id} runs its own command, not a CLI"),
            None => anyhow::bail!("unknown agent {id}"),
        }
    };
    // Forgotten before the config moves, so a failed save below leaves the old
    // CLI on a fresh session that reads the recap: still a working bot.
    // ponytail: a turn that starts between here and persist_config runs on the
    // old CLI and takes the recap; a per-agent config lock would close that.
    headless::forget_session(&session)?;
    headless::clear_recap(id);
    if let Some(recap) = crate::transcript::recap(id) {
        headless::save_recap(id, &recap)?;
    }
    if custom {
        cfg.headless = crate::config::headless_cmd(true, &cmd);
        cfg.cmd = cmd;
    } else {
        cfg.cmd = parsed.expect("known cli").default_cmd();
        cfg.headless = false;
    }
    // Model names, and the API key, belong to the old CLI. So does an effort
    // the new one does not take: it would refuse to start with it.
    cfg.model = None;
    cfg.api_key = None;
    if let (Some(effort), Some(cli)) = (cfg.effort, parsed) {
        if !Effort::of(cli).contains(&effort) {
            cfg.effort = None;
        }
    }
    persist_config(&cfg)?;
    emit_agent_frame(id);
    Ok(())
}

fn read_routines(agent: &str) -> anyhow::Result<Vec<Routine>> {
    Ok(clone_agent_cfg(agent)?.routines)
}

fn write_routines(agent: &str, routines: Vec<Routine>) -> anyhow::Result<()> {
    let mut cfg = clone_agent_cfg(agent)?;
    cfg.routines = routines;
    persist_config(&cfg)
}

fn clone_agent_cfg(id: &str) -> anyhow::Result<AgentConfig> {
    let cfgs = configs().lock().expect("configs mutex");
    cfgs.get(id)
        .cloned()
        .with_context(|| format!("unknown agent {id}"))
}

fn add_routine(
    target: &str,
    name: String,
    schedule: String,
    prompt: String,
    skip_if_running: bool,
) -> anyhow::Result<()> {
    let (name, schedule, prompt) =
        crate::nl_routine::resolve_routine_fields(name, schedule, prompt)?;
    let mut routines = read_routines(target)?;
    let mut routine = Routine::new(name, schedule, prompt)?;
    routine.skip_if_running = skip_if_running;
    routines.push(routine);
    write_routines(target, routines)
}

fn edit_routine(
    target: &str,
    key: &str,
    name: Option<String>,
    schedule: Option<String>,
    prompt: Option<String>,
    skip_if_running: Option<bool>,
) -> anyhow::Result<()> {
    let mut routines = read_routines(target)?;
    let idx = find_routine_index(&routines, key)
        .ok_or_else(|| anyhow::anyhow!("unknown routine {key}"))?;
    routines[idx].edit(name, schedule, prompt)?;
    if let Some(skip) = skip_if_running {
        routines[idx].skip_if_running = skip;
    }
    write_routines(target, routines)
}

fn remove_routine(target: &str, key: &str) -> anyhow::Result<()> {
    let mut routines = read_routines(target)?;
    let idx = find_routine_index(&routines, key)
        .ok_or_else(|| anyhow::anyhow!("unknown routine {key}"))?;
    routines.remove(idx);
    write_routines(target, routines)
}

/// The routine's name when the switch actually moved.
fn set_routine_enabled(target: &str, key: &str, enabled: bool) -> anyhow::Result<Option<String>> {
    let mut routines = read_routines(target)?;
    let idx = find_routine_index(&routines, key)
        .ok_or_else(|| anyhow::anyhow!("unknown routine {key}"))?;
    if routines[idx].enabled == enabled {
        return Ok(None);
    }
    routines[idx].enabled = enabled;
    let name = routines[idx].name.clone();
    write_routines(target, routines)?;
    Ok(Some(name))
}

/// A switch flipped in the routine sheet happens outside the chat. Note it in
/// the thread and give the bot a turn to acknowledge it, so the conversation
/// knows what the sheet knows. The bot's own `crew routine pause` never comes
/// here: its reply already says so.
fn note_routine_switch(id: &str, name: &str, enabled: bool) {
    let line = match (crate::paths::locale() == "en", enabled) {
        (true, true) => format!("Turned on the “{name}” routine."),
        (true, false) => format!("Turned off the “{name}” routine."),
        (false, true) => format!("‘{name}’ 루틴을 켰어요."),
        (false, false) => format!("‘{name}’ 루틴을 껐어요."),
    };
    let msg = crate::transcript::push_system(id, "crew", &line, None);
    let note = crate::protocol::system_envelope(&format!(
        "The user turned {} your routine \"{name}\" in the routine sheet. Acknowledge it in one short sentence. Do not run crew routine.",
        if enabled { "on" } else { "off" }
    ));
    let started = ensure_accepts_turn(id)
        .and_then(|()| submit_delivery(id, &note, true, Some(msg.id), TurnOrigin::user()));
    if let Err(err) = started {
        eprintln!("[crew] routine switch note for {id}: {err:#}");
    }
}

/// grok stopped the watch a bot left after answering, before the watch ended.
/// The bot said what it would do then, and it would never hear the end. It
/// gets one turn to look again, tied to `row`, the line that says the watch
/// stopped. A watch that turn leaves gets no second turn, so a bot that
/// watches again and runs out again stops there.
pub(crate) fn wake_after_watch(id: &str, watched: &[String], row: String) {
    let before = get_origin(id);
    if before.as_ref().is_some_and(|o| o.watch_wake) {
        return;
    }
    let note = crate::protocol::system_envelope(&watch_wake_text(watched));
    // Work a bot handed over is still that bot's: the look answers it.
    let origin = TurnOrigin {
        watch_wake: true,
        ..before
            .as_ref()
            .and_then(|o| continued_origin(o, id))
            .unwrap_or_else(TurnOrigin::user)
    };
    if let Err(err) = submit_delivery(id, &note, true, Some(row), origin) {
        eprintln!("[crew] watch wake for {id}: {err:#}");
    }
}

/// A compact folded the session during `id`'s last turn, and the turn ended
/// without a word after it: cut off before it finished, maybe before a
/// `crew tell` it meant to send. It gets one turn to carry on, answering
/// whoever gave the cut-off turn its work (`before`). A turn this wake
/// starts gets no second one, so compacts in a row cannot keep it going.
pub(crate) fn wake_after_compact(id: &str, before: Option<TurnOrigin>) {
    if before.as_ref().is_some_and(|o| o.compact_wake) {
        return;
    }
    let note = crate::protocol::system_envelope(
        "The conversation was compacted during your last turn, and that turn ended before you finished it. Check where the work stands and finish it. If you meant to send a `crew tell` or a report, send it now. Do not redo steps that are already done.",
    );
    let origin = TurnOrigin {
        compact_wake: true,
        ..before
            .as_ref()
            .and_then(|o| continued_origin(o, id))
            .unwrap_or_else(TurnOrigin::user)
    };
    if let Err(err) = submit_delivery(id, &note, true, None, origin) {
        eprintln!("[crew] compact wake for {id}: {err:#}");
    }
}

fn watch_wake_text(watched: &[String]) -> String {
    let what: Vec<&str> = watched
        .iter()
        .map(|w| w.trim())
        .filter(|w| !w.is_empty())
        .collect();
    let head = if what.is_empty() {
        "Your background watch stopped before it finished.".to_string()
    } else {
        format!(
            "Your background watch stopped before it finished: {}.",
            what.join("; ")
        )
    };
    format!(
        "{head} The CLI's wait for background work ran out, so nothing told you how it ended. Check where that work stands now. Then do what you said you would do when it finished, or say what is in the way."
    )
}

fn run_routine(target: &str, key: &str) -> anyhow::Result<()> {
    let routines = read_routines(target)?;
    let idx = find_routine_index(&routines, key)
        .ok_or_else(|| anyhow::anyhow!("unknown routine {key}"))?;
    let r = &routines[idx];
    let name = r.name.clone();
    let prompt = r.prompt.clone();
    let rid = r.id.clone();
    match fire_routine_with(target, &name, &prompt, false) {
        // Held back by its own last run: nothing was sent, so not "ok".
        Ok(true) => anyhow::bail!("routine {name} was skipped: its last run is still waiting to start"),
        Ok(false) => {
            let _ = crate::routine_log::record(target, &rid, true, "ok");
        }
        Err(err) => {
            let _ = crate::routine_log::record(target, &rid, false, &err.to_string());
            return Err(err);
        }
    }
    let minute_key = cron::now_local()
        .map(|t| t.minute_key())
        .unwrap_or_else(|_| paths::utc_timestamp());
    mark_routine_run(target, &rid, &minute_key)
}

fn reset_agent(id: &str, drop_routines: bool) -> anyhow::Result<String> {
    // Marked for the whole reset: a removal waits for it, or it for the
    // removal, and neither puts back what the other took. Lines sent now
    // would be cleared with the old session; they are refused instead.
    let _held = HeldBots::all([id])?;
    let old = {
        let map = agents().lock().expect("agents mutex");
        map.get(id)
            .cloned()
            .with_context(|| format!("unknown agent {id}"))?
    };
    // The chat is archived below: a question routed through it must not be
    // left waiting on a card that is gone.
    release_routed(&crate::transcript::pending_choices(id), "reset");
    let open_cards = open_card_ids(id);
    let (cols, rows, pane, status) = match &old {
        LiveAgent::Pty(session) => {
            let inner = session.inner.lock().expect("pty inner");
            (
                inner.cols,
                inner.rows,
                pty_agent::screen_text(&inner),
                inner.status,
            )
        }
        LiveAgent::Headless(session) => {
            let inner = session.inner.lock().expect("headless inner");
            (inner.cols, inner.rows, String::new(), inner.status)
        }
    };

    let mut cfg = {
        let cfgs = configs().lock().expect("configs mutex");
        cfgs.get(id)
            .cloned()
            .with_context(|| format!("unknown agent {id}"))?
    };
    if drop_routines {
        cfg.routines.clear();
    }

    let stamp = paths::utc_timestamp();
    let dir = paths::new_archive_dir(id, &stamp)?;
    fs::write(dir.join("pane.txt"), pane)?;
    crate::transcript::archive_and_clear(id, &dir)?;
    // The cards went with the chat: what waited on them is let go, or a
    // request still counted as waiting would turn the next one away.
    fail_asks(&open_cards, "interrupted");
    let meta = serde_json::json!({
        "agent": id,
        "archived_at": stamp,
        "cmd": cfg.cmd,
        "cwd": crate::config::Config::default_cwd(&cfg).display().to_string(),
        "model": cfg.model,
        "effort": cfg.effort,
        "status": status,
        "drop_routines": drop_routines,
    });
    fs::write(
        dir.join("meta.json"),
        serde_json::to_string_pretty(&meta)? + "\n",
    )?;

    persist_config(&cfg)?;

    let roster = roster_vec();
    crate::headless::clear_session(id);
    crate::headless::clear_recap(id);
    clear_inbox(id);
    // Before the kill, as in `remove_agent`: a turn that had not written yet
    // would put its prompt back, parked at the front of the cleared inbox,
    // and every line queued after it would wait for the user.
    forget_prompt(id);
    clear_agent_context(id, true);
    let new_session = open_agent(&cfg, cols, rows, true, &roster)?;
    {
        let mut map = agents().lock().expect("agents mutex");
        map.insert(id.to_string(), new_session.clone());
    }
    old.kill();
    emit_agent_frame(id);
    eprintln!(
        "[crew] reset {} -> archived {} (drop_routines={drop_routines})",
        id,
        dir.display()
    );
    Ok(dir.display().to_string())
}

/// `crew show`: a file row in `agent`'s chat, which the window opens beside it.
fn show_file(agent: &str, path: &str) -> anyhow::Result<()> {
    if !known_agent(agent) {
        anyhow::bail!("unknown agent {agent}");
    }
    if path.trim().is_empty() {
        anyhow::bail!("show needs a file path");
    }
    crate::transcript::push_file(agent, path.trim());
    Ok(())
}

/// Where `agent`'s file written as `rel` may be: from `base`, the bot's
/// folders (its worktree and the folder it is set to), the folders its last
/// messages name, and where its recent tool calls worked.
fn locate_file(agent: &str, rel: &str, base: Option<&str>) -> crate::locate::Located {
    let mut own: Vec<std::path::PathBuf> = Vec::new();
    if let Some(cwd) = agents().lock().ok().and_then(|m| m.get(agent).map(|s| s.cwd())) {
        own.push(cwd);
    }
    if let Some(cfg) = configs().lock().ok().and_then(|m| m.get(agent).cloned()) {
        own.push(crate::config::Config::default_cwd(&cfg));
    }
    let base = base.filter(|b| !b.trim().is_empty()).map(crate::paths::expand_tilde);
    let bases = crate::locate::bases_for(agent, base.as_deref(), &own);
    crate::locate::search(rel, &bases)
}

fn known_agent(id: &str) -> bool {
    configs()
        .lock()
        .ok()
        .map(|m| m.contains_key(id))
        .unwrap_or(false)
}

fn on_assistant_sealed(agent: &str, msg: &ChatMessage) {
    if msg.role != Role::Assistant {
        return;
    }
    let text = crate::rows::display_text(msg);
    if text.is_empty() && msg.choice.is_none() {
        return;
    }
    // What goes back to the bot that asked is the result: the words after
    // the turn's last tool call. What it said while working ("Tests are
    // running; I'll wait.") stays in this bot's chat. A reply with nothing
    // after its work goes whole, as before.
    let text = crate::transcript::sealed_result(agent, &msg.id)
        .map(|tail| crate::rows::reply_body(&tail).trim().to_string())
        .filter(|tail| !tail.is_empty())
        .unwrap_or(text);
    let origin = get_origin(agent);
    if msg.choice.is_none() && crate::remote::is_rep(agent) {
        crate::remote::on_sealed(agent, &text, origin.as_ref());
    }
    let Some(origin) = origin else {
        return;
    };
    let targets = targeting::postback_targets(&origin, agent);
    if let Some(peer) = targets.agent {
        // The turn failed and said only its error: that is no answer.
        if known_agent(&peer) && !text.is_empty() && msg.choice.is_none() && turn_failed(agent) {
            // Shown as a failed wait only where `peer` ran the tell and waits;
            // a chat the reply is only copied to waits on nobody.
            let waited = targeting::waiting_asker(&origin, agent).as_deref() == Some(peer.as_str());
            note_failed_wait(&peer, agent, &text, waited);
            return;
        }
        if known_agent(&peer) && !text.is_empty() && msg.choice.is_none() {
            forget_failed_wait(&peer, agent);
            // Background work still running makes this a progress report. The
            // result comes in the reply the work brings.
            let progress = working_in_background(agent);
            let row = if progress {
                crate::transcript::push_progress(&peer, agent, &text)
            } else {
                crate::transcript::push_handoff(&peer, agent, &text)
            };
            // A progress report is not the result, and a tell still waiting
            // (in the inbox, on disk, or behind the sender's turn) is newer
            // work. Either one keeps the line. The turn record itself is
            // still here at this moment, so it is not what decides.
            if drop_task_after_reply(progress, task_queued(agent)) {
                clear_task(agent);
            }
            // This turn already ran `crew tell` to that bot. The tell is its
            // report; the reply stays in the chat as a record, and goes into
            // no prompt and wakes no one.
            if !tells_after(agent, &peer) {
                enqueue_handoff(&peer, agent, &text, Some(&row.id));
            }
        }
    }
    // Permission prompts stay with the CLI, which already runs allow-all.
    // A sentence like "진행할까요?" is a normal reply, not a card.
}

/// `id` answered, and its CLI may stay up a while: the exit after `result`, or
/// a task it put in the background. What waited on that answer goes now: the
/// bot that asked, and the tells this turn ran. Lines sent to `id` still wait
/// for the exit, since the next turn resumes the session the CLI is writing.
/// `turn_ended` at the exit finds the wake spent and nothing left to release.
pub(crate) fn turn_answered(id: &str) {
    // First: a restart in between may lose what goes on, but must not send
    // an answered turn again.
    note_turn_over(id);
    remote_turn_over(id);
    wake_asker(id);
    release(take_followers(id));
}

/// A headless turn is closing, and the bot is not free yet. Its record goes
/// now, unless the reply waits on the user's approval, which `turn_ended`
/// does not count as the end either.
pub(crate) fn headless_turn_over(id: &str) {
    if !matches!(live_status(id), Ok(AgentStatus::Blocked)) {
        note_turn_over(id);
    }
}

/// The CLI started another reply on its own after the one it was asked for:
/// background work from that turn finished, such as a CI watch. It carries on
/// the work that turn was given, so it answers whoever gave it. A bot that
/// handed it over gets the reply and one wake for it, as for the first one;
/// the user's own work answers in the bot's own chat, as before.
pub(crate) fn turn_reopened(id: &str) {
    // Nobody sent this one.
    note_asked_while_waiting(id, false);
    let next = take_origin(id).and_then(|o| continued_origin(&o, id));
    let peer = next.as_ref().and_then(|o| asked_by(o, id));
    if let Some(origin) = next {
        set_origin(id, origin);
    }
    crate::transcript::set_peer(id, peer);
    sync_waiting();
}

/// The origin of a turn that carries on `prev`'s work: the same asker, with a
/// wake of its own. That wake comes back to the asker as a
/// turn that answers no one, so the two cannot keep waking each other. None
/// when `prev`'s reply went to no bot.
fn continued_origin(prev: &TurnOrigin, id: &str) -> Option<TurnOrigin> {
    targeting::postback_targets(prev, id).agent?;
    Some(TurnOrigin {
        from: prev.from.clone(),
        reply_agent: prev.reply_agent.clone(),
        routine: prev.routine.clone(),
        ..TurnOrigin::default()
    })
}

/// `id`'s turn is over: wake the bot waiting on its answer, and stop tagging
/// the rows that come after with the bot that asked for the turn.
pub(crate) fn turn_ended(id: &str) {
    // A reply waiting on the user's approval is not the answer yet. The turn
    // goes on once they answer, and ends after that.
    let status = live_status(id);
    if matches!(status, Ok(AgentStatus::Blocked)) {
        return;
    }
    // How long it worked counts this turn only: a later one the user starts
    // in the terminal has no start here. One already started is left.
    if !matches!(status, Ok(AgentStatus::Working)) {
        if let Ok(mut map) = turn_starts().lock() {
            map.remove(id);
        }
    }
    // Only a headless turn has a record, and `close_turn` dropped it already,
    // before the bot was free: by now the next turn may have written its own.
    // A headless turn closed its remote job before it went idle.
    if !is_headless(id) {
        remote_turn_over(id);
    }
    wake_asker(id);
    crate::transcript::set_peer(id, None);
    // What the user gave only for this turn goes with it, and the next
    // turn's uses start a line of their own.
    crate::secrets::end_turn(id);
    if let Ok(mut rows) = use_rows().lock() {
        rows.remove(id);
    }
    run_pending_reconnect(id, true);
}

/// How many times a bot may start its CLI again within `RECONNECT_WINDOW`.
/// A tool that stays gone after that is the user's to look at.
const RECONNECT_LIMIT: usize = 3;
const RECONNECT_WINDOW: Duration = Duration::from_secs(10 * 60);

fn reconnect_times() -> &'static Mutex<HashMap<String, Vec<Instant>>> {
    static TIMES: OnceLock<Mutex<HashMap<String, Vec<Instant>>>> = OnceLock::new();
    TIMES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Bots whose CLI starts again once their turn ends.
fn reconnect_pending() -> &'static Mutex<HashSet<String>> {
    static PENDING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashSet::new()))
}

/// `crew reconnect`: `id`'s CLI goes and starts again on the same session
/// once its turn ends, so it connects its MCP tools anew, and then hears that
/// it may go on. Right away when no turn is running.
fn request_reconnect(id: &str) -> anyhow::Result<Event> {
    let live = agents()
        .lock()
        .expect("agents mutex")
        .get(id)
        .cloned()
        .with_context(|| format!("unknown agent {id}"))?;
    let session = match live {
        LiveAgent::Headless(session) => session,
        LiveAgent::Pty(_) => anyhow::bail!(
            "{id} runs its own command in a terminal, not a CLI Crew knows, so Crew cannot start it again on the same session"
        ),
    };
    let fresh_each_turn = !clone_agent_cfg(id)?.live_cli();
    let count = {
        let mut times = reconnect_times().lock().expect("reconnect mutex");
        let list = times.entry(id.to_string()).or_default();
        list.retain(|at| at.elapsed() < RECONNECT_WINDOW);
        if list.len() >= RECONNECT_LIMIT {
            eprintln!("[crew] reconnect {id}: refused, {RECONNECT_LIMIT} in the last 10 minutes");
            anyhow::bail!(
                "{id} already reconnected {RECONNECT_LIMIT} times in the last 10 minutes; tell the user which tool is missing instead of trying again"
            );
        }
        list.push(Instant::now());
        list.len()
    };
    reconnect_pending()
        .lock()
        .expect("reconnect mutex")
        .insert(id.to_string());
    eprintln!("[crew] reconnect {id}: asked ({count}/{RECONNECT_LIMIT})");
    let now = !headless::turn_busy(&session) && run_pending_reconnect(id, false);
    Ok(Event::Reconnecting {
        now,
        fresh_each_turn,
    })
}

/// Start `id`'s CLI again if it asked to and no turn is running. `true` when
/// it did. `ending` is called as a turn ends.
fn run_pending_reconnect(id: &str, ending: bool) -> bool {
    if !reconnect_pending()
        .lock()
        .is_ok_and(|set| set.contains(id))
    {
        return false;
    }
    let Some(LiveAgent::Headless(session)) = agents().lock().ok().and_then(|map| map.get(id).cloned())
    else {
        reconnect_pending().lock().ok().map(|mut set| set.remove(id));
        return false;
    };
    if !headless::restart_cli(&session, ending) {
        return false;
    }
    reconnect_pending().lock().ok().map(|mut set| set.remove(id));
    eprintln!("[crew] reconnect {id}: its CLI starts again on the same session");
    let line = if crate::paths::locale() == "en" {
        "Started this bot's CLI again to connect its tools anew."
    } else {
        "도구를 다시 연결하려고 이 봇의 CLI를 다시 띄웠어요."
    };
    let msg = crate::transcript::push_system(id, "crew", line, None);
    let note = crate::protocol::system_envelope(
        "Your CLI started again on the same session, so its tools (MCP) are connected anew. Go on with what you were doing. Anything it ran in the background stopped with it. If a tool you need is still missing, tell the user which one instead of running crew reconnect again.",
    );
    emit_agent_frame(id);
    if let Err(err) = submit_delivery(id, &note, true, Some(msg.id), TurnOrigin::user()) {
        eprintln!("[crew] reconnect {id}: {err:#}");
    }
    true
}

/// A bot that asked `id` with `crew tell` is waiting on the answer, so the
/// reply becomes that bot's next turn instead of sitting until the user talks
/// to it again. A chat that only gets a copy of the reply has it for its next prompt. The
/// wake is not a hop; the next tell is, so two bots that keep telling each
/// other still stop. A turn wakes once, so output it leaves behind cannot
/// wake the asker again.
fn wake_asker(id: &str) {
    wake_asker_inner(id);
    sync_waiting();
}

fn wake_asker_inner(id: &str) {
    let Some((asker, wake)) = take_wake(id) else {
        return;
    };
    if !known_agent(&asker) {
        return;
    }
    // A failed turn left the asker a line, for its next prompt. It is not
    // woken for it.
    if turn_failed(id) {
        return;
    }
    // It also ran `crew tell` back. That tell drops this reply on arrival, so
    // it is the one turn the asker gets.
    if tells_after(id, &asker) {
        return;
    }
    // The reply wakes the asker, and the notes this bot left it go on the
    // same prompt. A turn that said nothing and reported with `--fyi` only
    // wakes it with those notes: once, either way.
    // A progress report that comes soon after the last one waits for the
    // asker's next prompt instead of waking it again. A result always wakes.
    if working_in_background(id) && !progress_may_wake(&asker, id) {
        return;
    }
    let (text, taken) = match take_handoff_from(&asker, id) {
        Some(reply) => (reply_block(id, &reply.text, true), vec![reply]),
        None => {
            let notes = take_fyis_from(&asker, id);
            if notes.is_empty() {
                return;
            }
            let text = notes
                .iter()
                .map(|h| crate::protocol::fyi_envelope(&h.from, &h.text))
                .collect::<Vec<_>>()
                .join("\n");
            (text, notes)
        }
    };
    if submit_delivery(&asker, &text, true, None, wake).is_err() {
        restore_handoffs(&asker, taken);
    }
}

#[cfg(test)]
mod daemon_tests {
    use super::*;

    /// Bots whose tells are slow to arrive: `release` waits this long first,
    /// as a slow start would (a big chat read in, a slow disk). Keyed by the
    /// bot, so tests running meanwhile are not slowed.
    fn slow_releases() -> &'static Mutex<HashMap<String, Duration>> {
        static SLOW: OnceLock<Mutex<HashMap<String, Duration>>> = OnceLock::new();
        SLOW.get_or_init(Default::default)
    }

    pub(super) fn slow_release(jobs: &VecDeque<SerialJob>) {
        let wait = {
            let slow = slow_releases().lock().unwrap_or_else(|e| e.into_inner());
            jobs.iter().filter_map(|job| slow.get(&job.to).copied()).max()
        };
        if let Some(wait) = wait {
            std::thread::sleep(wait);
        }
    }

    #[test]
    fn a_tell_summary_is_one_line_and_a_result_clears_it() {
        assert_eq!(task_line(Some("  카드가\n보이게  "), "본문").as_deref(), Some("카드가 보이게"));
        assert_eq!(task_line(Some("   "), "자동 요약.").as_deref(), Some("자동 요약."));
        assert_eq!(task_line(None, "첫 줄입니다\n둘째 줄은 빼요").as_deref(), Some("첫 줄입니다"));
        assert_eq!(task_line(None, "한 문장. 그 다음").as_deref(), Some("한 문장."));
        assert_eq!(task_line(None, "될까？ 다음").as_deref(), Some("될까？"));
        let long: String = "가".repeat(41);
        let clipped = task_line(Some(&long), "ignored").unwrap();
        assert_eq!(clipped.chars().count(), 40);
        assert!(task_line(None, "   \n  ").is_none());
        assert!(assigned_summary(true, false, Some("긴급"), "본문").is_none());
        assert!(assigned_summary(false, true, Some("메모"), "본문").is_none());
        assert_eq!(assigned_summary(false, false, None, "일을 맡겨요").as_deref(), Some("일을 맡겨요"));
        assert!(!drop_task_after_reply(true, false), "a progress report keeps the line");
        assert!(!drop_task_after_reply(false, true), "work still waiting keeps the line");
        assert!(drop_task_after_reply(false, false));

        paths::testing::with_home("task-sum", || {
            let id = "task-bot";
            note_task(id, "접기");
            assert!(paths::waits_path(id).is_file(), "a task alone keeps the waits file");
            forget_cached_task(id);
            assert_eq!(task_of(id).as_deref(), Some("접기"), "a restart reads the line back");
            clear_task(id);
            assert!(task_of(id).is_none());
            assert!(!paths::waits_path(id).exists(), "clearing the only field removes the file");
        });
    }

    /// A bot's request is its own whatever it names; Settings are the
    /// window's; a process away from its bot only reads; a terminal speaks
    /// for the user but cannot change Settings, and can still stop Crew.
    #[test]
    fn a_request_is_what_its_caller_may_ask() {
        use crate::caller::Caller;
        let bot = Caller::Bot("bot-a".into());
        let put = || Request::SecretPut {
            name: "PW".into(),
            scope: "bot/bot-a".into(),
            old_scope: Some("bot/bot-b".into()),
            about: None,
            keychain: false,
            domains: vec!["evil.example".into()],
            value: None,
        };
        for caller in [&bot, &Caller::Terminal, &Caller::Escaped] {
            assert!(authorize(caller, put()).is_err(), "{caller:?}");
            assert!(authorize(caller, Request::Approve { agent: "bot-a".into(), allow: true, always: true }).is_err());
            assert!(authorize(caller, Request::RemoteSet { alias: "x".into(), trusted: Some(vec![]), blocked: None }).is_err());
            assert!(authorize(caller, Request::LoginScreen { agent: "bot-b".into() }).is_err());
            assert!(authorize(caller, Request::Input { agent: "bot-b".into(), data: "y".into() }).is_err());
            assert!(matches!(authorize(caller, Request::List), Ok(Request::List)));
        }
        assert!(authorize(&Caller::App, put()).is_ok());

        // A bot speaks as itself.
        let Ok(Request::SecretRun { agent, .. }) = authorize(
            &bot,
            Request::SecretRun { agent: "bot-b".into(), tool: "curl".into(), args: vec![], cwd: String::new(), with: None, user: None },
        ) else {
            panic!("a bot runs its own secrets");
        };
        assert_eq!(agent, "bot-a");
        let Ok(Request::SecretList { agent }) = authorize(&bot, Request::SecretList { agent: None }) else { panic!() };
        assert_eq!(agent.as_deref(), Some("bot-a"));
        let Ok(Request::Tell { from, summary, .. }) =
            authorize(&bot, Request::Tell { from: String::new(), to: "bot-b".into(), text: "hi".into(), now: false, fyi: false, summary: Some("fold the card".into()) })
        else {
            panic!()
        };
        assert_eq!(from, "bot-a", "not the user, and not another bot");
        assert_eq!(summary.as_deref(), Some("fold the card"), "a tell keeps its summary");
        let Ok(Request::Reconnect { agent }) = authorize(&bot, Request::Reconnect { agent: "bot-b".into() }) else {
            panic!("a bot starts its own CLI again");
        };
        assert_eq!(agent, "bot-a", "a bot restarts only its own CLI");
        let Ok(Request::AnswerAs { from, .. }) = authorize(
            &bot,
            Request::AnswerAs { from: "bot-b".into(), card_id: "c1".into(), picks: vec!["A".into()], values: vec![], decline: None, ask_user: false },
        ) else {
            panic!("a handed card is still answered")
        };
        assert_eq!(from, "bot-a");
        assert!(authorize(&bot, Request::Send { agent: "bot-b".into(), text: "x".into(), steer: false, id: None }).is_err());
        assert!(authorize(&bot, Request::Shutdown).is_err());

        // A terminal is the user: as it says, and it can stop Crew.
        let Ok(Request::Tell { from, .. }) = authorize(
            &Caller::Terminal,
            Request::Tell { from: String::new(), to: "bot-b".into(), text: "hi".into(), now: false, fyi: false, summary: None },
        ) else {
            panic!()
        };
        assert_eq!(from, "");
        assert!(authorize(&Caller::Terminal, Request::Shutdown).is_ok());
        // Away from its bot: nothing but reading.
        assert!(authorize(&Caller::Escaped, Request::Tell { from: "bot-a".into(), to: "bot-b".into(), text: "x".into(), now: false, fyi: false, summary: None }).is_err());
        assert!(authorize(&Caller::Escaped, Request::Shutdown).is_err());
    }

    /// A daemon winding down refuses connections at once. Accepted into the
    /// backlog and never read, the window's ping waited out its timeout and
    /// showed the banner instead of waiting for the next daemon.
    #[cfg(unix)]
    #[test]
    fn a_closing_daemon_refuses_connections_and_unlinks_its_socket() {
        use std::os::unix::fs::MetadataExt;
        let dir = std::env::temp_dir().join(format!("crew-close-{}-{}", std::process::id(), line!()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("crew.sock");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let listener = UnixListener::bind(&path).unwrap();
        let meta = fs::metadata(&path).unwrap();
        // Before: a connect goes through even though nobody accepts it.
        assert!(std::os::unix::net::UnixStream::connect(&path).is_ok());
        close_listener(listener, &path, (meta.dev(), meta.ino()));
        assert!(!path.exists());
        assert!(std::os::unix::net::UnixStream::connect(&path).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Someone else's socket at the path (issue #25) is left where it is.
    #[cfg(unix)]
    #[test]
    fn a_closing_daemon_leaves_another_daemons_socket() {
        let dir = std::env::temp_dir().join(format!("crew-close-{}-{}", std::process::id(), line!()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("crew.sock");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let ours = UnixListener::bind(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let theirs = std::os::unix::net::UnixListener::bind(&path).unwrap();
        close_listener(ours, &path, (0, 0));
        assert!(path.exists());
        assert!(std::os::unix::net::UnixStream::connect(&path).is_ok());
        drop(theirs);
        let _ = fs::remove_dir_all(&dir);
    }

    /// A per-test id. The agent and pending-handoff maps are process-wide,
    /// so two tests sharing a key drain each other's state under the
    /// parallel harness — which is how CI failed here.
    fn headless_child_started(id: &str) -> bool {
        match agents().lock().expect("agents mutex").get(id) {
            Some(LiveAgent::Headless(session)) => session
                .inner
                .lock()
                .expect("headless inner")
                .child
                .is_some(),
            _ => false,
        }
    }

    pub(super) fn test_id(prefix: &str) -> String {
        format!(
            "{prefix}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        )
    }

    /// The turn is over (`turn_running` is false, status is idle) but the bot
    /// is the one the "waiting on N background task" line describes. Its old
    /// `target/` stays. An idle bot with nothing running still loses its own.
    #[cfg_attr(windows, ignore = "windows port: turn and mtime helpers need a shell or an append-opened file")]
    #[test]
    fn sweep_keeps_the_target_of_a_bot_waiting_on_background_work() {
        paths::testing::with_home("sweep-wait", || {
            let id = test_id("wait");
            let cwd = paths::home_dir().join("src");
            fs::create_dir_all(&cwd).unwrap();
            let cfg = AgentConfig::new(
                id.clone(),
                "개발자".into(),
                vec!["/bin/echo".into()],
                Some(cwd.display().to_string()),
            );
            let session = headless::open(&cfg, 80, 24, true).unwrap();
            agents()
                .lock()
                .unwrap()
                .insert(id.clone(), LiveAgent::Headless(session.clone()));
            let _forget = ForgetAgent(id.clone());

            let target = paths::home_dir()
                .join("worktrees")
                .join("repo-1")
                .join(paths::safe_agent_id(&id))
                .join("target");
            let artifact = target.join("debug").join("deps").join("lib.rlib");
            fs::create_dir_all(artifact.parent().unwrap()).unwrap();
            fs::write(&artifact, vec![9u8; 32]).unwrap();
            let idle = paths::home_dir()
                .join("worktrees")
                .join("repo-1")
                .join("bot-idle")
                .join("target");
            let idle_artifact = idle.join("debug").join("lib.rlib");
            fs::create_dir_all(idle_artifact.parent().unwrap()).unwrap();
            fs::write(&idle_artifact, vec![1u8; 16]).unwrap();
            age_path(&target, 3600);
            age_path(&target.join("debug"), 3600);
            age_path(&target.join("debug").join("deps"), 3600);
            age_path(&artifact, 3600);
            age_path(&idle, 3600);
            age_path(&idle.join("debug"), 3600);
            age_path(&idle_artifact, 3600);

            {
                let mut inner = session.inner.lock().unwrap();
                assert!(
                    !inner.turn_running(),
                    "the turn has ended before the sweep"
                );
                assert_eq!(inner.status, AgentStatus::Idle);
                inner.watch.push(crate::protocol::Watch {
                    what: "cargo test".into(),
                    since: 1,
                });
            }
            assert!(
                busy_agent_ids().unwrap().contains(&id),
                "waiting on background work is busy"
            );
            reap_build_caches();
            assert!(
                artifact.is_file(),
                "a finished turn with background work keeps its target"
            );
            assert!(!idle.exists(), "an idle bot's old target is still swept");

            session.inner.lock().unwrap().watch.clear();
            assert!(!busy_agent_ids().unwrap().contains(&id));
            reap_build_caches();
            assert!(
                !target.exists(),
                "once the background work is gone the old target is swept"
            );
        });
    }

    fn age_path(path: &std::path::Path, secs: u64) {
        let when = std::time::SystemTime::now() - Duration::from_secs(secs);
        let file = fs::File::open(path).expect("open to set mtime");
        file.set_modified(when).unwrap();
    }

    struct ForgetAgent(String);

    impl Drop for ForgetAgent {
        fn drop(&mut self) {
            if let Ok(mut map) = agents().lock() {
                map.remove(&self.0);
            }
        }
    }

    #[test]
    fn a_broken_pipe_is_not_a_client_error() {
        let err = anyhow::Error::from(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "Broken pipe",
        ));
        assert!(quiet_client(&err, false));
        assert!(!quiet_client(&err, true));
        assert!(!quiet_client(&anyhow::anyhow!("bind failed"), false));
    }

    /// A tell or a parked id with no queued row is left over from a failed
    /// send. Boot drops it. A turn the restart cut off is not one of those.
    #[test]
    fn boot_drops_waits_nothing_queued_matches() {
        paths::testing::with_home("orphan-waits", || {
            let bot = test_id("bot");
            let row = crate::transcript::push_user(&bot, "user", "아직");
            crate::transcript::set_queued(&bot, &row.id, true);
            note_parked(&bot, vec![row.id.clone(), "1794470935969-6411".into()]);
            update_waits(&bot, |saved| {
                saved.tells.push(SavedTell {
                    msg_id: "orphan-tell".into(),
                    from: "moon-mwdb3xx8".into(),
                    text: "없어진 말".into(),
                    wake_spent: false,
                    epoch: 1,
                    reply_agent: None,
                    routine: None,
                    skip_judgment: false,
                    watch_wake: false,
                });
                saved.turn = Some(saved_turn("이어가", TurnOrigin::user(), 1, 0));
            });

            let cfg = Config {
                agents: vec![headless_cfg(&bot)],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);

            let waits = load_waits(&bot);
            assert_eq!(waits.parked, vec![row.id.clone()]);
            assert!(waits.tells.is_empty(), "orphan tells stay");
            assert!(waits.turn.is_some(), "a cut-off turn stays");
            crate::transcript::drop_agent(&bot);
            drop_waits(&bot);
        });
    }

    /// Boot reads a bot's transcript back. Creating a bot drops the file
    /// first, so this path must not.
    #[test]
    fn boot_keeps_the_messages_a_bot_already_has() {
        paths::testing::with_home("daemon-restore", || {
            let bot = test_id("bot");
            crate::transcript::push_user(&bot, "user", "어제 시킨 일");
            crate::transcript::flush();
            let bot_path = paths::transcript_path(&bot);
            assert!(bot_path.exists(), "should persist");

            let cfg = Config {
                agents: vec![AgentConfig::new(
                    bot.clone(),
                    bot.clone(),
                    vec!["cat".into()],
                    None,
                )],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);

            assert!(bot_path.exists(), "boot must not unlink a bot's transcript");
            assert_eq!(crate::transcript::messages(&bot).len(), 1);
            crate::transcript::drop_agent(&bot);
        });
    }

    /// A teammate's tell still marked waiting, with no record in the waits
    /// file (its sender was deleted, or the record never got written), cannot
    /// be sent again. Boot stops showing it as waiting.
    #[test]
    fn boot_unmarks_a_waiting_tell_it_cannot_send() {
        paths::testing::with_home("daemon-orphan-tell", || {
            let bot = test_id("bot");
            let gone = test_id("gone");
            let tell = crate::transcript::push_system(&bot, &gone, "끝냈어요", None);
            crate::transcript::set_queued(&bot, &tell.id, true);
            assert!(load_waits(&bot).tells.is_empty());

            let cfg = Config {
                agents: vec![AgentConfig::new(
                    bot.clone(),
                    bot.clone(),
                    vec!["cat".into()],
                    None,
                )],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);

            let row = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.id == tell.id)
                .expect("the tell's row stays in the chat");
            assert!(!row.queued, "a tell nothing can send must not stay waiting");
            assert!(recovered_tells().lock().unwrap().get(&bot).is_none());
            crate::transcript::flush();
            let stored = fs::read_to_string(paths::transcript_path(&bot)).unwrap();
            assert!(!stored.contains("\"queued\":true"), "{stored}");
            crate::transcript::drop_agent(&bot);
        });
    }

    fn headless_cfg(id: &str) -> AgentConfig {
        let mut cfg = AgentConfig::new(id.into(), id.into(), vec!["/bin/sh".into()], None);
        cfg.headless = true;
        cfg
    }

    fn saved_turn(text: &str, origin: TurnOrigin, epoch: u64, resumes: u32) -> SavedTurn {
        SavedTurn {
            text: text.into(),
            msg_id: None,
            origin,
            epoch,
            resumes,
            after: Vec::new(),
        }
    }

    /// The daemon went down while a bot was on a teammate's tell. Boot puts
    /// that turn first in line, with the asker it had and the tell the bot
    /// ran, and says so in the chat. Started, it keeps the original prompt
    /// and counts the restart.
    #[test]
    fn boot_sends_a_cut_off_turn_on() {
        paths::testing::with_home("resume-turn", || {
            let bot = test_id("bot");
            let asker = test_id("asker");
            let origin = TurnOrigin {
                from: asker.clone(),
                reply_agent: Some(asker.clone()),
                ..TurnOrigin::default()
            };
            let mut turn = saved_turn("[crew from:asker] 빼기 버그 고쳐 주세요", origin.clone(), 4, 0);
            turn.after.push(SavedJob {
                to: "reviewer".into(),
                from: bot.clone(),
                text: "리뷰 부탁해요".into(),
                origin: Some(origin.clone()),
                own: true,
            });
            update_waits(&bot, |saved| {
                saved.epoch = 4;
                saved.turn = Some(turn.clone());
            });

            let cfg = Config {
                agents: vec![headless_cfg(&bot)],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);

            let item = inbox()
                .lock()
                .unwrap()
                .get(&bot)
                .and_then(|q| q.front().cloned())
                .expect("the cut-off turn waits first");
            assert!(item.text.starts_with("[crew system] Crew restarted"), "{}", item.text);
            assert!(item.text.ends_with(&turn.text), "{}", item.text);
            assert!(item.text.contains("do not run them again"), "{}", item.text);
            assert_eq!(item.origin, origin, "the answer still goes to the asker");
            assert!(!item.parked);
            assert_eq!(item.then.len(), 1);
            assert!(crate::transcript::messages(&bot)
                .iter()
                .any(|m| m.role == Role::System && m.text == resumed_line("ko")));

            // The start that sends it on.
            record_turn(&bot, &item.text, &item.text, None, &item.origin, 4);
            let now = load_waits(&bot).turn.expect("still in flight");
            assert_eq!(now.text, turn.text, "the prompt is not wrapped twice");
            assert_eq!(now.resumes, 1);
            clear_inbox(&bot);
            drop_waits(&bot);
            crate::transcript::drop_agent(&bot);
        });
    }

    /// A waits file an older Crew wrote can hold teammates the user @named. It
    /// still loads, those are not sent on (Crew no longer passes mentions
    /// on), and the tells the bot ran itself are kept.
    #[test]
    fn a_waits_file_from_before_drops_the_teammates_it_named() {
        paths::testing::with_home("old-waits", || {
            let bot = test_id("bot");
            let path = paths::waits_path(&bot);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(
                &path,
                r#"{"epoch":4,
                    "named":[{"msg_id":"1-1","to":"reviewer","text":"봐줘"}],
                    "turn":{"text":"이어가","origin":{"from":"user"},"epoch":4,"after":[
                      {"to":"reviewer","from":"user","text":"봐줘",
                       "origin":{"from":"user","reply_agent":"chat"}},
                      {"to":"builder","from":"chat","text":"구현해 줘","own":true}]}}"#,
            )
            .unwrap();
            let item = resumed_turn(&bot, &headless_cfg(&bot), 4).expect("the turn runs on");
            let to: Vec<_> = item.then.iter().map(|job| job.to.as_str()).collect();
            assert_eq!(to, ["builder"], "only the tell the bot ran is kept");
            drop_waits(&bot);
        });
    }

    /// A stop after the record was written moved the bot's epoch on. That
    /// turn was not cut off by the restart, and does not come back.
    #[test]
    fn boot_does_not_send_on_a_stopped_turn() {
        paths::testing::with_home("resume-stopped", || {
            let bot = test_id("bot");
            update_waits(&bot, |saved| {
                saved.epoch = 3;
                saved.turn = Some(saved_turn("하던 일", TurnOrigin::user(), 2, 0));
            });
            let cfg = Config {
                agents: vec![headless_cfg(&bot)],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);
            assert!(inbox_is_empty(&bot));
            assert!(load_waits(&bot).turn.is_none());
            drop_waits(&bot);
            crate::transcript::drop_agent(&bot);
        });
    }

    /// A turn that every restart cuts off is not sent on forever. The chat
    /// says it stopped.
    #[test]
    fn boot_gives_up_on_a_turn_cut_off_too_often() {
        paths::testing::with_home("resume-limit", || {
            let bot = test_id("bot");
            update_waits(&bot, |saved| {
                saved.turn = Some(saved_turn(
                    "하던 일",
                    TurnOrigin::user(),
                    0,
                    MAX_TURN_RESUMES,
                ));
            });
            let cfg = Config {
                agents: vec![headless_cfg(&bot)],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);
            assert!(inbox_is_empty(&bot));
            assert!(load_waits(&bot).turn.is_none());
            assert!(crate::transcript::messages(&bot)
                .iter()
                .any(|m| m.role == Role::System && m.text == gave_up_line("ko")));
            drop_waits(&bot);
            crate::transcript::drop_agent(&bot);
        });
    }

    /// While a turn runs its record is on disk, with the tell the bot ran on
    /// the way; a crash at that moment leaves both for the next daemon. Once
    /// the turn is over, nothing is left to send again.
    #[test]
    fn a_running_turn_is_on_disk_until_it_is_over() {
        paths::testing::with_home("turn-record", || {
            let bot = test_id("bot");
            let peer = test_id("peer");
            let go = paths::home_dir().join("go");
            fake_one_shot_bot(
                &bot,
                &format!(
                    "while [ ! -f '{}' ]; do sleep 0.05; done\necho 끝났어요",
                    go.display()
                ),
            );
            insert_spawned_agent(AgentConfig::new(
                peer.clone(),
                peer.clone(),
                vec!["cat".into()],
                None,
            ))
            .unwrap();
            send_agent(&bot, "고쳐 주세요").unwrap();
            eventually(Duration::from_secs(5), "the turn never started", || {
                headless_child_started(&bot)
            });
            let turn = load_waits(&bot).turn.expect("a running turn is recorded");
            assert!(turn.text.contains("고쳐 주세요"), "{}", turn.text);
            assert_eq!(
                turn.origin,
                TurnOrigin {
                    ..TurnOrigin::user()
                }
            );

            tell_agent(&bot, &peer, "리뷰 부탁해요").unwrap();
            let after = load_waits(&bot).turn.expect("still running").after;
            assert_eq!(after.len(), 1, "the tell it ran waits with the turn");
            assert_eq!(after[0].to, peer);
            assert!(after[0].own);

            fs::write(&go, "").unwrap();
            eventually(Duration::from_secs(5), "never answered", || {
                told(&bot, "끝났어요")
            });
            wait_idle(&bot);
            assert!(
                load_waits(&bot).turn.is_none(),
                "a finished turn must not be sent again"
            );
            remove_agent(&peer).unwrap();
            remove_agent(&bot).unwrap();
        });
    }

    /// The daemon going down stops the turn but does not end it: the record
    /// stays for the next daemon, and the prompt is not put back in line,
    /// where it would come back a second time.
    #[test]
    fn going_down_keeps_the_turn_to_send_on() {
        paths::testing::with_home("turn-cut", || {
            let bot = test_id("bot");
            fake_one_shot_bot(&bot, "exec sleep 5");
            send_agent(&bot, "오래 걸리는 일").unwrap();
            eventually(Duration::from_secs(5), "the turn never started", || {
                headless_child_started(&bot)
            });
            let Some(LiveAgent::Headless(session)) = agents().lock().unwrap().get(&bot).cloned()
            else {
                panic!("runs headless");
            };
            cut_off(&session);
            let turn = load_waits(&bot).turn.expect("the cut-off turn stays on disk");
            assert!(turn.text.contains("오래 걸리는 일"), "{}", turn.text);
            assert!(inbox_is_empty(&bot), "it is not put back in line as well");
            assert!(load_waits(&bot).parked.is_empty());
            assert!(crate::transcript::messages(&bot).iter().all(|m| !m.queued));
            remove_agent(&bot).unwrap();
        });
    }

    /// A stop ends the turn on purpose. A restart after it has nothing to
    /// send on.
    #[test]
    fn a_stopped_turn_leaves_no_record() {
        paths::testing::with_home("turn-stop", || {
            let bot = test_id("bot");
            fake_one_shot_bot(&bot, "exec sleep 5");
            send_agent(&bot, "오래 걸리는 일").unwrap();
            eventually(Duration::from_secs(5), "the turn never started", || {
                headless_child_started(&bot)
            });
            assert!(load_waits(&bot).turn.is_some());
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            assert!(load_waits(&bot).turn.is_none());
            remove_agent(&bot).unwrap();
        });
    }

    /// With lead-only notifications on, the list marks a bot another one
    /// leads, so the window's titlebar notice keeps as quiet as the OS one.
    /// The lead itself, and every bot with the setting off, are not marked.
    #[test]
    fn the_list_marks_a_finish_the_lead_speaks_for() {
        paths::testing::with_home("lead-quiet", || {
            let lead = test_id("lead");
            let member = test_id("member");
            for id in [&lead, &member] {
                insert_spawned_agent(AgentConfig::new(
                    id.clone(),
                    id.clone(),
                    vec!["cat".into()],
                    None,
                ))
                .unwrap();
            }
            crate::groups::save(&[crate::groups::SidebarGroup {
                id: "g1".into(),
                name: "JtheFloor".into(),
                collapsed: false,
                items: vec![format!("agent:{lead}"), format!("agent:{member}")],
                path: None,
                lead: Some(lead.clone()),
                worktree: crate::groups::WorktreeChoice::On,
            }])
            .unwrap();
            let quiet = |id: &str| {
                list_agents()
                    .into_iter()
                    .find(|a| a.id == id)
                    .map(|a| a.finish_quiet)
                    .expect("listed")
            };
            assert!(!quiet(&member), "off by default");
            paths::write_lead_only_notify(true);
            assert!(quiet(&member));
            assert!(!quiet(&lead), "the lead still speaks");
            remove_agent(&member).unwrap();
            remove_agent(&lead).unwrap();
        });
    }

    /// A bot that moves CLI keeps its chat for the new one to read; the old
    /// CLI's session and model do not follow it.
    #[test]
    fn switching_cli_leaves_the_chat_for_the_new_one() {
        paths::testing::with_home("set-cli", || {
            let bot = test_id("cli");
            let mut cfg = AgentConfig::new(
                bot.clone(),
                bot.clone(),
                AgentCli::Claude.default_cmd(),
                Some("/tmp/crew-demo/set-cli".into()),
            );
            cfg.model = Some("opus".into());
            insert_spawned_agent(cfg).unwrap();
            crate::transcript::push_user(&bot, "user", "어제 시킨 일");
            let Some(LiveAgent::Headless(session)) = agents().lock().unwrap().get(&bot).cloned()
            else {
                panic!("claude runs headless");
            };
            session.inner.lock().unwrap().session_id = Some("claude-session".into());
            headless::save_session(&bot, "claude-session", &session.cwd).unwrap();

            session.inner.lock().unwrap().status = AgentStatus::Working;
            assert!(set_cli(&bot, "codex", Vec::new())
                .unwrap_err()
                .to_string()
                .contains("working"));
            assert_eq!(
                headless::load_session(&bot).as_deref(),
                Some("claude-session")
            );
            session.inner.lock().unwrap().status = AgentStatus::Idle;

            set_cli(&bot, "codex", Vec::new()).unwrap();

            let cfg = clone_agent_cfg(&bot).unwrap();
            assert_eq!(AgentCli::from_cmd(&cfg.cmd), Some(AgentCli::Codex));
            assert_eq!(cfg.model, None);
            assert_eq!(headless::load_session(&bot), None);
            assert_eq!(session.inner.lock().unwrap().session_id, None);
            let recap = fs::read_to_string(paths::cli_recap_path(&bot)).unwrap();
            assert!(recap.contains("user: 어제 시킨 일"), "{recap}");

            // An effort moves with the bot only to a CLI that takes it.
            let mut cfg = clone_agent_cfg(&bot).unwrap();
            cfg.effort = Some(Effort::Max);
            persist_config(&cfg).unwrap();
            set_cli(&bot, "claude", Vec::new()).unwrap();
            assert_eq!(clone_agent_cfg(&bot).unwrap().effort, Some(Effort::Max));
            set_cli(&bot, "grok", Vec::new()).unwrap();
            assert_eq!(clone_agent_cfg(&bot).unwrap().effort, None, "grok has no max");

            remove_agent(&bot).unwrap();
            assert!(!paths::cli_recap_path(&bot).exists());
        });
    }

    #[test]
    fn one_reading_is_not_enough_to_leave() {
        let mut strikes = 0;
        assert!(!note_loss(&mut strikes, true), "one is a maybe");
        assert!(note_loss(&mut strikes, true), "two in a row is an answer");

        // A reading that finds it again clears what came before.
        let mut strikes = 0;
        assert!(!note_loss(&mut strikes, true));
        assert!(!note_loss(&mut strikes, false), "found it again");
        assert!(!note_loss(&mut strikes, true), "counting starts over");
        assert!(note_loss(&mut strikes, true));
    }

    /// The bot's own `crew routine pause` must stay quiet, or the bot would
    /// answer its own pause.
    #[test]
    fn only_a_switch_flipped_in_the_sheet_is_said_in_the_chat() {
        paths::testing::with_home("routine-switch", || {
            let bot = test_id("switch");
            let mut cfg = AgentConfig::new(bot.clone(), bot.clone(), vec!["cat".into()], None);
            cfg.routines
                .push(Routine::new("아침".into(), "0 8 * * *".into(), "브리핑".into()).unwrap());
            persist_config(&cfg).unwrap();
            let (shutdown, _) = tokio::sync::watch::channel(false);
            let flip = |enabled, notify| {
                let req = Request::SetRoutineEnabled {
                    agent: bot.clone(),
                    key: "아침".into(),
                    enabled,
                    notify,
                };
                let out = dispatch(req, &shutdown);
                assert!(matches!(out[0], Event::Ok), "{:?}", out[0].to_line());
            };
            let said = || -> Vec<String> {
                crate::transcript::messages(&bot)
                    .into_iter()
                    .filter(|m| m.from == "crew")
                    .map(|m| m.text)
                    .collect()
            };

            flip(false, false);
            assert!(said().is_empty(), "a CLI pause says nothing");
            flip(true, true);
            flip(true, true); // already on, so nothing moved
            assert_eq!(said(), ["‘아침’ 루틴을 켰어요."]);

            configs().lock().unwrap().remove(&bot);
            crate::transcript::drop_agent(&bot);
        });
    }

    #[test]
    fn routines_on_an_unknown_host_are_an_error() {
        assert!(read_routines("definitely-missing-bot").is_err());
    }

    #[test]
    fn inbox_is_fifo() {
        let id = "test-inbox-fifo";
        clear_inbox(id);
        enqueue_delivery(
            id,
            "a",
            true,
            None,
            false,
            TurnOrigin::user(),
            &mut VecDeque::new(),
        )
        .unwrap();
        enqueue_delivery(
            id,
            "b",
            true,
            None,
            false,
            TurnOrigin::user(),
            &mut VecDeque::new(),
        )
        .unwrap();
        let mut map = inbox().lock().unwrap();
        let q = map.get_mut(id).unwrap();
        assert_eq!(q.pop_front().unwrap().text, "a");
        assert_eq!(q.pop_front().unwrap().text, "b");
        drop(map);
        clear_inbox(id);
    }

    #[test]
    fn inbox_caps_at_max() {
        let id = "test-inbox-full";
        clear_inbox(id);
        for i in 0..MAX_INBOX {
            enqueue_delivery(
                id,
                &i.to_string(),
                true,
                None,
                false,
                TurnOrigin::user(),
                &mut VecDeque::new(),
            )
            .unwrap();
        }
        let err = enqueue_delivery(
            id,
            "overflow",
            true,
            None,
            false,
            TurnOrigin::user(),
            &mut VecDeque::new(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("inbox full"), "{err}");
        clear_inbox(id);
    }

    /// A turn a bot asked for with `crew tell` stays that bot's news until
    /// the next turn starts, even after its reply has woken the bot. A finish
    /// that comes later, once a background task ends, is still not the user's.
    #[test]
    fn a_turn_for_a_waiting_bot_ends_quietly() {
        let asker = test_id("asker");
        let speaker = format!("speaker-{asker}");
        configs().lock().unwrap().insert(
            asker.clone(),
            crate::config::AgentConfig::new(asker.clone(), asker.clone(), vec!["cat".into()], None),
        );
        let told = || TurnOrigin {
            from: asker.clone(),
            reply_agent: Some(asker.clone()),
            ..TurnOrigin::default()
        };

        assert!(!answers_a_bot(&speaker), "no turn yet");
        set_origin(&speaker, TurnOrigin::user());
        assert!(!answers_a_bot(&speaker), "the user's own turn");
        set_origin(&speaker, TurnOrigin::reply_to(&asker));
        assert!(!answers_a_bot(&speaker), "a reply copied to a chat that did not ask");

        set_origin(&speaker, told());
        assert!(answers_a_bot(&speaker));
        assert!(take_wake(&speaker).is_some());
        assert!(answers_a_bot(&speaker), "the wake is spent, the turn still answered a bot");

        configs().lock().unwrap().remove(&asker);
        set_origin(&speaker, told());
        assert!(!answers_a_bot(&speaker), "the asker is gone");
        take_origin(&speaker);
    }

    /// A bot waits on each bot it ran `crew tell` to, in the order it asked:
    /// a turn under way and a delivery still in line both count. The wake
    /// that goes out with the answer, or a stop that takes it, ends the wait,
    /// and a user's @mention is not the bot waiting.
    #[test]
    fn a_bot_waits_on_the_bots_it_told_until_the_wake_is_used() {
        let asker = test_id("waiter");
        let first = format!("first-{asker}");
        let second = format!("second-{asker}");
        let mentioned = format!("named-{asker}");
        for id in [&asker, &first, &second, &mentioned] {
            configs().lock().unwrap().insert(
                id.clone(),
                crate::config::AgentConfig::new(id.clone(), id.clone(), vec!["cat".into()], None),
            );
        }
        let told = TurnOrigin {
            from: asker.clone(),
            reply_agent: Some(asker.clone()),
            ..TurnOrigin::default()
        };
        let mut events = events().subscribe();
        note_asked(&asker, &first);
        note_asked(&asker, &second);
        // The second one's turn is under way; the first one's tell still waits.
        set_origin(&second, told.clone());
        inbox()
            .lock()
            .unwrap()
            .entry(first.clone())
            .or_default()
            .push_back(PendingDelivery {
                text: "해 줘".into(),
                newline: true,
                msg_id: None,
                joins: false,
                origin: told.clone(),
                then: VecDeque::new(),
                parked: false,
            });
        set_origin(&mentioned, TurnOrigin::reply_to(&asker));
        let waits = || waiting_map().remove(&asker).unwrap_or_default();
        assert_eq!(waits(), [first.clone(), second.clone()], "as asked");

        sync_waiting();
        let mut told_ui = false;
        while let Ok(ev) = events.try_recv() {
            told_ui |= matches!(ev, Event::Agents { .. });
        }
        assert!(told_ui, "a change goes out to subscribers");

        // The second one answered: its wake went out.
        take_wake(&second);
        assert_eq!(waits(), [first.clone()]);
        // The first one's tell starts, and the user stops that turn.
        let item = inbox().lock().unwrap().get_mut(&first).unwrap().pop_front();
        set_origin(&first, item.unwrap().origin);
        assert_eq!(waits(), [first.clone()], "still waiting once it starts");
        take_wake(&first);
        assert!(waits().is_empty(), "a stop ends the wait");

        for id in [&asker, &first, &second, &mentioned] {
            take_origin(id);
            clear_inbox(id);
            configs().lock().unwrap().remove(id);
        }
        sync_waiting();
    }

    #[test]
    fn sealed_reply_handoff_to_origin_agent() {
        let peer = test_id("alpha");
        let speaker = format!("beta-{peer}");
        configs().lock().unwrap().insert(
            peer.clone(),
            crate::config::AgentConfig::new(peer.clone(), peer.clone(), vec!["cat".into()], None),
        );
        crate::transcript::load_agent(&peer);
        set_origin(&speaker, TurnOrigin::reply_to(&peer));
        on_assistant_sealed(&speaker, &sealed_reply(&speaker, "reviewed"));
        let msgs = crate::transcript::messages(&peer);
        let last = msgs.last().expect("handoff");
        assert_eq!(last.from, speaker);
        assert_eq!(last.kind, Some(crate::protocol::MessageKind::Handoff));
        assert_eq!(last.text, "reviewed");
        let next = flush_handoffs(&peer, "please continue");
        assert!(next.starts_with("[crew handoff from:"), "{next}");
        assert!(next.contains("reviewed"), "{next}");
        assert!(next.contains("please continue"), "{next}");
        assert_eq!(flush_handoffs(&peer, "please continue"), "please continue");
        crate::transcript::drop_agent(&peer);
        configs().lock().unwrap().remove(&peer);
        clear_agent_context(&peer, false);
    }

    /// A user's @mention from another chat failed: that chat hears it
    /// failed, but waits on nobody, so nobody shows as a failed wait.
    #[test]
    fn a_failed_mention_is_said_but_not_waited_on() {
        let peer = test_id("chat");
        let speaker = format!("named-{peer}");
        configs().lock().unwrap().insert(
            peer.clone(),
            crate::config::AgentConfig::new(peer.clone(), peer.clone(), vec!["cat".into()], None),
        );
        crate::transcript::load_agent(&peer);
        set_origin(&speaker, TurnOrigin::reply_to(&peer));
        note_turn_failed(&speaker, true);
        on_assistant_sealed(&speaker, &sealed_reply(&speaker, "No space left on device (os error 28)"));
        let last = crate::transcript::messages(&peer).pop().expect("a line");
        assert_eq!(last.kind, Some(crate::protocol::MessageKind::Handoff));
        assert_ne!(last.text, "No space left on device (os error 28)", "the error went as the answer");
        assert!(last.text.contains("No space left on device"), "{}", last.text);
        assert!(failed_waits_of(&peer).is_empty());
        note_turn_failed(&speaker, false);
        crate::transcript::drop_agent(&peer);
        configs().lock().unwrap().remove(&peer);
        clear_agent_context(&peer, false);
        failed_waits().lock().unwrap().remove(&peer);
    }

    /// The bot that asked gets the result, not what was said while working.
    /// A reply with nothing after its last tool call goes whole.
    #[test]
    fn a_handoff_carries_the_result_not_the_words_said_while_working() {
        crate::transcript::set_seal_hook(on_assistant_sealed);
        let peer = test_id("asker");
        configs().lock().unwrap().insert(
            peer.clone(),
            crate::config::AgentConfig::new(peer.clone(), peer.clone(), vec!["cat".into()], None),
        );
        crate::transcript::load_agent(&peer);
        let handoff = |speaker: &str| {
            crate::transcript::messages(&peer)
                .into_iter()
                .filter(|m| m.kind == Some(crate::protocol::MessageKind::Handoff) && m.from == speaker)
                .map(|m| m.text)
                .last()
        };

        let worker = format!("worker-{peer}");
        set_origin(&worker, TurnOrigin::reply_to(&peer));
        crate::transcript::begin_turn(&worker);
        crate::transcript::on_assistant_delta(&worker, "Tests are running in the background; I'll wait for them.");
        crate::transcript::push_tool(&worker, Some("t1"), "Bash", "{\"command\":\"cargo test\"}");
        crate::transcript::on_assistant_delta(&worker, "\n\nAll 12 tests pass.\n\nPR #9 is open.");
        crate::transcript::push_tool(&worker, Some("t1"), "", "{\"command\":\"cargo test\"}");
        crate::transcript::seal_agent(&worker);
        let own = crate::transcript::messages(&worker);
        let reply = own.iter().rev().find(|m| m.role == Role::Assistant).expect("reply");
        assert!(reply.text.starts_with("Tests are running"), "the chat keeps it all: {}", reply.text);
        assert_eq!(handoff(&worker).as_deref(), Some("All 12 tests pass.\n\nPR #9 is open."));

        // Nothing after the work: the reply goes whole.
        let late = format!("late-{peer}");
        set_origin(&late, TurnOrigin::reply_to(&peer));
        crate::transcript::begin_turn(&late);
        crate::transcript::on_assistant_delta(&late, "Done: it was the cache.");
        crate::transcript::push_tool(&late, Some("t2"), "Bash", "{\"command\":\"ls\"}");
        crate::transcript::seal_agent(&late);
        assert_eq!(handoff(&late).as_deref(), Some("Done: it was the cache."));

        // No work at all: whole, as before.
        let plain = format!("plain-{peer}");
        set_origin(&plain, TurnOrigin::reply_to(&peer));
        crate::transcript::begin_turn(&plain);
        crate::transcript::on_assistant_delta(&plain, "Looks fine.\n\nShip it.");
        crate::transcript::seal_agent(&plain);
        assert_eq!(handoff(&plain).as_deref(), Some("Looks fine.\n\nShip it."));

        for id in [&worker, &late, &plain, &peer] {
            crate::transcript::drop_agent(id);
            clear_agent_context(id, false);
        }
        configs().lock().unwrap().remove(&peer);
    }

    /// 가위바위보의 신 answered 클로드 "**바위.**" and also ran `crew tell` back
    /// with "바위.". 클로드 heard the tell alone, and its chat showed both.
    #[test]
    fn a_tell_back_takes_the_place_of_the_reply() {
        paths::testing::with_home("tell-back", || {
            let asker = test_id("asker");
            let speaker = format!("rival-{asker}");
            fake_bot(&asker, "알았어");
            set_origin(&speaker, TurnOrigin::reply_to(&asker));
            on_assistant_sealed(&speaker, &sealed_reply(&speaker, "**바위.**"));
            assert_eq!(handoff_rows(&asker), 1);

            // Busy, so the tell waits in the inbox. Until it starts the reply
            // is the answer, and a message ahead of the tell does not carry it.
            headless_status(&asker, AgentStatus::Working);
            tell_agent_origin(&speaker, &asker, "바위.", None, false, &mut VecDeque::new())
                .unwrap();
            assert_eq!(handoff_rows(&asker), 1);
            assert!(take_handoffs(&asker).is_empty());

            headless_status(&asker, AgentStatus::Idle);
            pump_inbox(&asker);
            wait_idle(&asker);
            assert_eq!(handoff_rows(&asker), 0);
            let prompt = fs::read_to_string(paths::home_dir().join("prompt")).unwrap();
            assert!(prompt.contains("바위."), "{prompt}");
            assert!(!prompt.contains("**바위.**"), "{prompt}");

            take_origin(&speaker);
            remove_agent(&asker).unwrap();
        });
    }

    /// The tell waits in a terminal bot's inbox, and the terminal exits before
    /// its turn. The tell never reaches it, so the reply stays the answer.
    #[test]
    fn a_tell_that_never_starts_keeps_the_reply() {
        paths::testing::with_home("tell-exit", || {
            paths::write_notifications_enabled(false);
            let term = test_id("tell-term");
            let speaker = format!("rival-{term}");
            insert_spawned_agent(AgentConfig::new(
                term.clone(),
                term.clone(),
                vec!["cat".into()],
                Some(paths::home_dir().display().to_string()),
            ))
            .unwrap();
            let set_term = |to| match agents().lock().unwrap().get(&term) {
                Some(LiveAgent::Pty(s)) => s.inner.lock().unwrap().status = to,
                _ => panic!("cat runs on a terminal"),
            };
            set_origin(&speaker, TurnOrigin::reply_to(&term));
            on_assistant_sealed(&speaker, &sealed_reply(&speaker, "**바위.**"));
            set_term(AgentStatus::Working);
            tell_agent_origin(&speaker, &term, "바위.", None, false, &mut VecDeque::new()).unwrap();
            set_term(AgentStatus::Exited);
            pump_inbox(&term);
            assert_eq!(handoff_rows(&term), 1);
            assert!(take_handoffs(&term).is_empty(), "held for the tell");

            // A start that fails lets the reply go with the next prompt.
            let tell = crate::transcript::messages(&term)
                .iter()
                .rfind(|m| m.text == "바위.")
                .map(|m| m.id.clone())
                .expect("the tell's row");
            assert!(start_delivery(
                claim_start(&term).unwrap(),
                "바위.",
                true,
                TurnOrigin::user(),
                Some(&tell),
                &[],
                &mut VecDeque::new(),
                Vec::new()
            )
            .is_err());
            assert_eq!(handoff_rows(&term), 1);
            assert!(
                !told(&term, "바위."),
                "the tell that failed is not shown as heard"
            );
            let waiting = take_handoffs(&term).pop().expect("the reply waits again");
            assert_eq!(waiting.text, "**바위.**");

            take_origin(&speaker);
            remove_agent(&term).unwrap();
        });
    }

    /// A tell that never goes out leaves the reply as the answer. Taken when
    /// the tell was run, the reply went with a tell its sender's removal then
    /// dropped, or that was refused on the way. A stop sends such a tell
    /// (`a_tell_survives_a_stop_or_an_error`).
    #[test]
    fn a_tell_that_does_not_go_out_keeps_the_reply() {
        paths::testing::with_home("tell-fails", || {
            let [asker, speaker] = ["fail-asker", "fail-speaker"].map(test_id);
            for id in [&asker, &speaker] {
                claude_bot(id);
                // Busy, so nothing starts a CLI.
                headless_status(id, AgentStatus::Working);
            }
            set_origin(&speaker, TurnOrigin::reply_to(&asker));
            on_assistant_sealed(&speaker, &sealed_reply(&speaker, "**바위.**"));

            // Held until the speaker's turn is over, and dropped with it.
            tell_agent(&speaker, &asker, "바위.").unwrap();
            let _ = end_serial(&speaker);
            assert_eq!(handoff_rows(&asker), 1);

            // Refused: the asker's line is full.
            for i in 0..MAX_INBOX {
                enqueue_delivery(&asker, &i.to_string(), true, None, false, TurnOrigin::user(), &mut VecDeque::new())
                    .unwrap();
            }
            let err = tell_agent_origin(&speaker, &asker, "바위.", None, false, &mut VecDeque::new())
                .unwrap_err();
            assert!(err.to_string().contains("inbox full"), "{err}");
            assert_eq!(handoff_rows(&asker), 1);
            assert!(
                !told(&asker, "바위."),
                "the refused tell is not shown as heard"
            );
            let waiting = take_handoffs(&asker).pop().expect("the reply still waits");
            assert_eq!(waiting.text, "**바위.**");

            take_origin(&speaker);
            for id in [&asker, &speaker] {
                clear_inbox(id);
                headless_status(id, AgentStatus::Idle);
                remove_agent(id).unwrap();
            }
        });
    }

    fn sealed_reply(from: &str, text: &str) -> ChatMessage {
        ChatMessage {
            id: test_id("reply"),
            role: Role::Assistant,
            from: from.into(),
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
        }
    }

    fn handoff_rows(agent: &str) -> usize {
        crate::transcript::messages(agent)
            .iter()
            .filter(|m| m.kind == Some(crate::protocol::MessageKind::Handoff))
            .count()
    }

    #[test]
    fn an_id_the_filesystem_would_fold_is_refused_by_add() {
        let cfg = crate::config::AgentConfig::new(
            "춘식이".into(),
            "춘식이".into(),
            vec!["cat".into()],
            Some("/tmp/crew-demo/fold".into()),
        );
        let err = insert_spawned_agent(cfg).unwrap_err().to_string();
        assert!(err.contains("must be 1-64 of a-z"), "{err}");
        // macOS folds case, so an uppercase id is a second agent on one file.
        let up = crate::config::AgentConfig::new(
            "Grok".into(),
            "Grok".into(),
            vec!["cat".into()],
            Some("/tmp/crew-demo/fold".into()),
        );
        let err = insert_spawned_agent(up).unwrap_err().to_string();
        assert!(err.contains("must be 1-64 of a-z"), "{err}");
        let ch = crate::config::AgentConfig::new(
            "ch:general".into(),
            "room".into(),
            vec!["cat".into()],
            Some("/tmp/crew-demo/fold".into()),
        );
        let err = insert_spawned_agent(ch).unwrap_err().to_string();
        assert!(err.contains("must be 1-64 of a-z"), "{err}");
    }

    /// 춘식이 ran `crew tell 빵셔틀`, 빵셔틀 answered "보", and 춘식이 sat
    /// there until the user spoke again.
    #[test]
    fn a_bot_that_asked_gets_the_answer_as_a_turn() {
        paths::testing::with_home("wake-asker", || {
            let asker = test_id("asker");
            let speaker = format!("rival-{asker}");
            insert_spawned_agent(AgentConfig::new(
                asker.clone(),
                asker.clone(),
                AgentCli::Claude.default_cmd(),
                None,
            ))
            .unwrap();
            let Some(LiveAgent::Headless(session)) = agents().lock().unwrap().get(&asker).cloned()
            else {
                panic!("claude runs headless");
            };
            // Busy, so the wake waits in the inbox instead of starting a CLI.
            session.inner.lock().unwrap().status = AgentStatus::Working;
            enqueue_handoff(&asker, &speaker, "보", None);

            set_origin(&speaker, TurnOrigin::reply_to(&asker));
            wake_asker(&speaker);
            assert!(
                inbox_is_empty(&asker),
                "the user's @mention does not wake the bot"
            );

            let asked = TurnOrigin {
                from: asker.clone(),
                ..TurnOrigin::default()
            };
            let turn = targeting::inherit_origin(Some(&TurnOrigin::user()), asked);
            set_origin(&speaker, turn.clone());
            // 빵셔틀 answered and also ran `crew tell` back with "보".
            defer_tell(&speaker, &asker, &speaker, "보", None);
            wake_asker(&speaker);
            assert!(inbox_is_empty(&asker), "its own tell is the one turn");
            let _ = end_serial(&speaker);

            set_origin(&speaker, turn);
            wake_asker(&speaker);
            let item = inbox()
                .lock()
                .unwrap()
                .get_mut(&asker)
                .and_then(|q| q.pop_front())
                .expect("the asker is woken");
            assert_eq!(item.text, format!("[crew handoff from:{speaker}]\n보"));
            assert_eq!(item.origin.from, speaker);
            assert_eq!(item.origin.reply_agent, None);
            assert!(
                take_handoffs(&asker).is_empty(),
                "not again on the next prompt"
            );
            // A terminal printing after its turn ended is not another answer.
            enqueue_handoff(&asker, &speaker, "또", None);
            wake_asker(&speaker);
            assert!(inbox_is_empty(&asker), "a turn wakes its asker once");
            take_handoffs(&asker);

            take_origin(&speaker);
            session.inner.lock().unwrap().status = AgentStatus::Idle;
            remove_agent(&asker).unwrap();
        });
    }

    /// A bot that is mid-turn runs `crew tell` with what it already told that
    /// teammate. Crew does not count or stop tells between bots: both wait
    /// for the turn to end, and no line says otherwise.
    #[test]
    fn the_same_tell_twice_goes() {
        paths::testing::with_home("tell-twice", || {
            paths::write_notifications_enabled(false);
            let a = test_id("lead");
            let b = test_id("worker");
            for id in [&a, &b] {
                claude_bot(id);
            }
            headless_status(&a, AgentStatus::Working);
            set_origin(&a, TurnOrigin::user());
            tell_agent(&a, &b, "빼기 버그 고쳐 주세요").expect("the first tell goes");
            tell_agent(&a, &b, "빼기 버그  고쳐 주세요").expect("the same tell again goes too");
            assert!(tells_after(&a, &b));
            for chat in [&a, &b] {
                assert!(
                    !crate::transcript::messages(chat).iter().any(|m| m.from == "crew"),
                    "Crew stopped a tell in {chat}"
                );
            }

            headless_status(&a, AgentStatus::Idle);
            clear_serial_after(&a);
            take_origin(&a);
            for id in [&a, &b] {
                clear_inbox(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// A bot's tell lands in the teammate's chat without lighting it up. The
    /// user's own tell does.
    #[test]
    fn a_tell_from_a_bot_does_not_make_the_chat_unread() {
        paths::testing::with_home("quiet-tell", || {
            let peer = test_id("peer");
            insert_spawned_agent(AgentConfig::new(
                peer.clone(),
                peer.clone(),
                AgentCli::Claude.default_cmd(),
                None,
            ))
            .unwrap();
            let Some(LiveAgent::Headless(session)) = agents().lock().unwrap().get(&peer).cloned()
            else {
                panic!("claude runs headless");
            };
            // Busy, so each tell waits in the inbox instead of starting a CLI.
            session.inner.lock().unwrap().status = AgentStatus::Working;

            tell_agent_origin(
                "rival",
                &peer,
                "가위바위보 한 판",
                None,
                false,
                &mut VecDeque::new(),
            )
            .unwrap();
            assert_eq!(crate::transcript::last_ts(&peer), 0);

            tell_agent_origin(
                "user",
                &peer,
                "누가 이겼어?",
                None,
                false,
                &mut VecDeque::new(),
            )
            .unwrap();
            assert!(crate::transcript::last_ts(&peer) > 0);

            session.inner.lock().unwrap().status = AgentStatus::Idle;
            remove_agent(&peer).unwrap();
        });
    }

    /// 빵셔틀 asked the user to approve before answering 춘식이. That question
    /// is not the answer, so 춘식이 is woken only once the turn is done.
    #[test]
    fn a_turn_waiting_on_approval_does_not_wake_its_asker() {
        paths::testing::with_home("wake-blocked", || {
            let asker = test_id("asker");
            let speaker = format!("rival-{asker}");
            for id in [&asker, &speaker] {
                insert_spawned_agent(AgentConfig::new(
                    id.clone(),
                    id.clone(),
                    AgentCli::Claude.default_cmd(),
                    None,
                ))
                .unwrap();
            }
            let set_status = |id: &str, to: AgentStatus| match agents().lock().unwrap().get(id) {
                Some(LiveAgent::Headless(s)) => s.inner.lock().unwrap().status = to,
                _ => panic!("claude runs headless"),
            };
            // Busy, so the wake waits in the inbox instead of starting a CLI.
            set_status(&asker, AgentStatus::Working);
            set_status(&speaker, AgentStatus::Blocked);
            let asked = TurnOrigin {
                from: asker.clone(),
                ..TurnOrigin::default()
            };
            set_origin(
                &speaker,
                targeting::inherit_origin(Some(&TurnOrigin::user()), asked),
            );
            enqueue_handoff(&asker, &speaker, "가위로 낼까요?", None);
            turn_ended(&speaker);
            assert!(
                inbox_is_empty(&asker),
                "a question for the user is not the answer"
            );

            set_status(&speaker, AgentStatus::Idle);
            enqueue_handoff(&asker, &speaker, "보", None);
            turn_ended(&speaker);
            let item = inbox()
                .lock()
                .unwrap()
                .get_mut(&asker)
                .and_then(|q| q.pop_front())
                .expect("woken once the turn is done");
            assert!(
                item.text
                    .starts_with(&format!("[crew handoff from:{speaker}]\n보\n")),
                "{}",
                item.text
            );
            // What the teammate is doing now rides with its reply.
            assert!(
                item.text
                    .ends_with("so nothing goes on unless someone tells it to."),
                "{}",
                item.text
            );

            take_origin(&speaker);
            for id in [&asker, &speaker] {
                set_status(id, AgentStatus::Idle);
                remove_agent(id).unwrap();
            }
        });
    }

    /// Sets `$last` to the prompt: the stream-json line on stdin, decoded
    /// well enough for test prompts, or the last argument.
    const FAKE_CLAUDE_PROMPT: &str = r#"live=; for arg; do last=$arg; [ "$arg" = --input-format ] && live=1; done
if [ -n "$live" ]; then
  IFS= read -r line
  last=$(printf '%s' "$line" | sed -e 's/^.*"content":"//' -e 's/"}}$//' -e 's/\\"/"/g')
  last=$(printf '%b' "$last")
fi
"#;

    /// A stand-in `claude` in the test home, so a turn runs without the real
    /// CLI. It keeps the prompt it got in `prompt` beside it, then runs `body`.
    /// Notifications go off first: a turn's finish would post a real one.
    ///
    /// Crew keeps Claude up between turns and writes each prompt to its stdin
    /// as a stream-json line. This one reads that first line into `$last`,
    /// as the prompt argument it used to get, and exits when `body` ends, so
    /// the next turn starts it again on the saved session.
    fn fake_claude(body: &str) -> String {
        // "Claude needs its login" is kept for the whole process, not per
        // home. A test that failed while it was set left it set, and every
        // test after it that started a Claude turn found the turn held back
        // for the login: sixteen failures in a row, from one.
        crate::login::forget("claude");
        paths::write_notifications_enabled(false);
        let dir = paths::home_dir();
        let script = format!(
            "{}{FAKE_CLAUDE_PROMPT}printf '%s' \"$last\" > '{}'\n{body}\n",
            spawn_lag(),
            dir.join("prompt").display()
        );
        write_fake_cli(&dir, "claude", &script).display().to_string()
    }

    /// A stand-in CLI called `name` in `dir`, running the shell `script`;
    /// returns what to run.
    ///
    /// On Windows the script is run by the `sh` of Git for Windows, which the
    /// runners have, through a `name.cmd` beside it. The `.cmd` makes the name
    /// the one Crew knows the CLI by (`claude.cmd` is `claude`, see
    /// `paths::program_stem`), so the product code is as it is in use.
    fn write_fake_cli(dir: &std::path::Path, name: &str, script: &str) -> PathBuf {
        let bin = dir.join(name);
        fs::write(&bin, format!("#!/bin/sh\n{script}")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
            bin
        }
        #[cfg(windows)]
        {
            let usr = git_for_windows().join("usr").join("bin");
            // Shaped as npm shapes a CLI: a `.cmd` that starts node on a
            // script. Rust will not run a `.cmd` with the multi-line prompt a
            // bot is started with, so Crew starts the script itself (see
            // `paths::cli_launch`), as it does for the real CLIs. The script
            // starts `sh` on the stand-in with the same arguments and streams.
            // The arguments go to the script in files, not on `sh`'s command
            // line: the msys `sh` cuts a plain-ASCII argument at about 8,190
            // bytes, and a bot's prompt is longer than that.
            let js = format!(
                "const {{ spawn }} = require('child_process');\n\
                 const fs = require('fs'), os = require('os'), path = require('path');\n\
                 const args = process.argv.slice(2);\n\
                 const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'crew-args-'));\n\
                 args.forEach((a, i) => fs.writeFileSync(path.join(dir, String(i)), a));\n\
                 const env = {{ ...process.env, PATH: {usr} + ';' + process.env.PATH, CREW_ARGDIR: dir, CREW_ARGC: String(args.length), CREW_SCRIPT: {script} }};\n\
                 const load = 'i=0; set --; while [ $i -lt $CREW_ARGC ]; do set -- \"$@\" \"$(cat \"$CREW_ARGDIR/$i\")\"; i=$((i+1)); done; . \"$CREW_SCRIPT\"';\n\
                 const c = spawn({sh}, ['-c', load], {{ stdio: 'inherit', env }});\n\
                 c.on('exit', (code) => {{ fs.rmSync(dir, {{ recursive: true, force: true }}); process.exit(code === null ? 1 : code); }});\n",
                usr = serde_json::to_string(&usr.display().to_string()).unwrap(),
                sh = serde_json::to_string(&usr.join("sh.exe").display().to_string()).unwrap(),
                script = serde_json::to_string(&bin.display().to_string()).unwrap(),
            );
            fs::write(dir.join(format!("{name}.js")), js).unwrap();
            let launcher = dir.join(format!("{name}.cmd"));
            fs::write(
                &launcher,
                format!("@ECHO off\r\nSET \"dp0=%~dp0\"\r\n\"node\" \"%dp0%\\{name}.js\" %*\r\n"),
            )
            .unwrap();
            launcher
        }
    }

    /// Git for Windows' folder: the runners have it, and a developer's machine
    /// has it too, since Crew works on repositories.
    #[cfg(windows)]
    fn git_for_windows() -> PathBuf {
        let program_files = std::env::var_os("ProgramFiles").map(PathBuf::from);
        for dir in program_files.into_iter().chain([PathBuf::from(r"C:\Program Files")]) {
            let git = dir.join("Git");
            if git.join("usr").join("bin").join("sh.exe").is_file() {
                return git;
            }
        }
        panic!("Git for Windows (its sh.exe) is needed to run the stand-in CLIs");
    }

    /// Clears "Claude needs its login" now and when it is dropped, a panic
    /// included, for the tests that set it on purpose.
    struct LoginReset;

    impl LoginReset {
        fn new() -> Self {
            crate::login::forget("claude");
            LoginReset
        }
    }

    impl Drop for LoginReset {
        fn drop(&mut self) {
            crate::login::forget("claude");
        }
    }

    /// What a stand-in CLI does first when `CREW_TEST_SPAWN_LAG` is set (seconds):
    /// wait, as a process does that the system is slow to start. A busy macOS
    /// machine or runner can take ten seconds and more to run a script it has
    /// just been given, and the waits of these tests have to outlast that:
    /// `CREW_TEST_SPAWN_LAG=12 cargo test daemon_tests` shows one that does not.
    fn spawn_lag() -> String {
        match spawn_lag_secs() {
            secs if secs > 0.0 => format!("sleep {secs}\n"),
            _ => String::new(),
        }
    }

    fn spawn_lag_secs() -> f32 {
        std::env::var("CREW_TEST_SPAWN_LAG").ok().and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0)
    }

    /// A stand-in grok's command with a flag `grok agent` does not take, so it
    /// runs a process per turn and reads its prompt from the command line.
    fn grok_per_turn(bin: &std::path::Path) -> Vec<String> {
        vec![bin.display().to_string(), "--disable-web-search".into()]
    }

    /// grok answers, then its wait on a CI `monitor` runs out and it stops the
    /// watch. The answer stays, and the chat says the watch is over.
    #[cfg(unix)]
    #[test]
    fn an_error_after_the_answer_is_said_in_the_chat() {
        use std::os::unix::fs::PermissionsExt;
        paths::testing::with_home("error-after-answer", || {
            paths::write_notifications_enabled(false);
            let bin = paths::home_dir().join("grok");
            let stopped = "the wait for background work ran out after 3600 s and exit stopped 1 background task (t-1).";
            fs::write(
                &bin,
                format!(
                    "#!/bin/sh\nprintf '%s\\n' '{{\"type\":\"text\",\"data\":\"CI 끝나면 머지할게요\"}}' '{{\"type\":\"error\",\"message\":\"{stopped}\"}}'\nexit 1\n"
                ),
            )
            .unwrap();
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
            let bot = test_id("bgwait");
            insert_spawned_agent(AgentConfig::new(
                bot.clone(),
                bot.clone(),
                grok_per_turn(&bin),
                Some(paths::home_dir().display().to_string()),
            ))
            .unwrap();
            wait_idle(&bot);
            send_agent(&bot, "머지해줘").unwrap();
            eventually(Duration::from_secs(5), "the stop was not said", || {
                system_said(&bot, stopped)
            });
            assert!(crate::transcript::messages(&bot)
                .iter()
                .any(|m| m.role == Role::Assistant && m.text.contains("CI 끝나면 머지할게요")));
            assert!(!turn_failed(&bot), "a turn that answered was marked failed");
            remove_agent(&bot).unwrap();
        });
    }

    /// grok's wait on the CI watch runs out after it said it would merge. Crew
    /// wakes it once to look again. The woken turn runs out too, and stops there.
    #[cfg(unix)]
    #[test]
    fn a_watch_that_ran_out_wakes_the_bot_once() {
        use std::os::unix::fs::PermissionsExt;
        paths::testing::with_home("watch-ran-out", || {
            paths::write_notifications_enabled(false);
            let home = paths::home_dir();
            let bin = home.join("grok");
            let calls = home.join("calls");
            let stopped = "the wait for background work ran out after 3600 s and exit stopped 1 background task (t-1).";
            fs::write(
                &bin,
                format!(
                    "#!/bin/sh\nfor a; do last=$a; done\nprintf '%s\\n---\\n' \"$last\" >> '{calls}'\nif [ $(grep -c '^---$' '{calls}') -eq 1 ]; then said='CI 끝나면 머지할게요'; else said='CI 아직 돌아요'; fi\nprintf '%s\\n' \"{{\\\"type\\\":\\\"text\\\",\\\"data\\\":\\\"$said\\\"}}\" '{{\"type\":\"error\",\"message\":\"{stopped}\"}}'\nexit 1\n",
                    calls = calls.display()
                ),
            )
            .unwrap();
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
            let bot = test_id("ranout");
            insert_spawned_agent(AgentConfig::new(
                bot.clone(),
                bot.clone(),
                grok_per_turn(&bin),
                Some(home.display().to_string()),
            ))
            .unwrap();
            wait_idle(&bot);
            send_agent(&bot, "머지해줘").unwrap();
            eventually(
                Duration::from_secs(10),
                "the woken turn never answered",
                || told(&bot, "CI 아직 돌아요"),
            );
            wait_idle(&bot);
            std::thread::sleep(Duration::from_millis(500));
            wait_idle(&bot);
            let log = fs::read_to_string(&calls).unwrap();
            let prompts: Vec<&str> = log.split("\n---\n").filter(|p| !p.is_empty()).collect();
            assert_eq!(prompts.len(), 2, "{log}");
            assert!(prompts[1].contains("[crew system]"), "{}", prompts[1]);
            assert!(
                prompts[1].contains("stopped before it finished"),
                "{}",
                prompts[1]
            );
            let stops = crate::transcript::messages(&bot)
                .iter()
                .filter(|m| m.role == Role::System && m.text == stopped)
                .count();
            assert_eq!(stops, 2);
            remove_agent(&bot).unwrap();
        });
    }

    /// The same, on work a bot handed over: the look Crew starts carries on
    /// that work, so what it finds goes back to the bot that asked.
    #[cfg(unix)]
    #[test]
    fn a_watch_that_ran_out_answers_the_asker() {
        use std::os::unix::fs::PermissionsExt;
        paths::testing::with_home("watch-ran-out-asker", || {
            crate::transcript::set_seal_hook(on_assistant_sealed);
            paths::write_notifications_enabled(false);
            let home = paths::home_dir();
            let bin = home.join("grok");
            let calls = home.join("calls");
            let lead_log = home.join("lead-prompts");
            let stopped = "the wait for background work ran out after 3600 s and exit stopped 1 background task (t-1).";
            fs::write(
                &bin,
                format!(
                    "#!/bin/sh\nfor a; do last=$a; done\nprintf '%s\\n---\\n' \"$last\" >> '{calls}'\nif [ $(grep -c '^---$' '{calls}') -eq 1 ]; then said='CI 끝나면 머지할게요'; else said='CI 아직 돌아요'; fi\nprintf '%s\\n' \"{{\\\"type\\\":\\\"text\\\",\\\"data\\\":\\\"$said\\\"}}\" '{{\"type\":\"error\",\"message\":\"{stopped}\"}}'\nexit 1\n",
                    calls = calls.display()
                ),
            )
            .unwrap();
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
            let lead = test_id("lead");
            fake_bot_running(
                &lead,
                &format!(
                    r#"printf '%s\n---\n' "$last" >> '{}'
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s2"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"확인했어요"}}]}}}}' '{{"type":"result","subtype":"success","result":"확인했어요"}}'"#,
                    lead_log.display()
                ),
            );
            let bot = test_id("ranout");
            insert_spawned_agent(AgentConfig::new(
                bot.clone(),
                bot.clone(),
                grok_per_turn(&bin),
                Some(home.display().to_string()),
            ))
            .unwrap();
            wait_idle(&bot);
            wait_idle(&lead);
            tell_agent(&lead, &bot, "머지해줘").unwrap();
            let heard = |text: &str| {
                fs::read_to_string(&lead_log)
                    .unwrap_or_default()
                    .matches(text)
                    .count()
            };
            eventually(
                Duration::from_secs(10),
                "the look never reached the lead",
                || heard("CI 아직 돌아요") == 1,
            );
            wait_idle(&bot);
            wait_idle(&lead);
            std::thread::sleep(Duration::from_millis(500));
            assert_eq!(heard("CI 끝나면 머지할게요"), 1);
            assert_eq!(heard("CI 아직 돌아요"), 1, "the look went twice");
            let log = fs::read_to_string(&calls).unwrap();
            assert_eq!(
                log.matches("\n---\n").count(),
                2,
                "woken more than once: {log}"
            );
            for id in [&bot, &lead] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// An error the CLI got past, in a run that answered and exited well, is
    /// not said: the chat would read it as the end of the work.
    #[test]
    fn an_error_the_cli_got_past_is_not_said() {
        paths::testing::with_home("error-got-past", || {
            let bot = test_id("gotpast");
            fake_bot(
                &bot,
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"다 됐어요"}]}}
{"type":"error","message":"a retry that worked"}"#,
            );
            wait_idle(&bot);
            send_agent(&bot, "해줘").unwrap();
            eventually(Duration::from_secs(5), "never answered", || {
                told(&bot, "다 됐어요")
            });
            wait_idle(&bot);
            assert!(!system_said(&bot, "a retry that worked"));
            remove_agent(&bot).unwrap();
        });
    }

    /// A teammate's CLI fails with an internal error and nothing said. The
    /// tell goes once more; failing again, the bot that asked gets one line
    /// saying so, is not woken, and shows that teammate as failed among the
    /// bots it waits on. The same error again counts on that line.
    #[test]
    fn a_failed_turn_is_tried_once_more_and_then_said_to_the_asker() {
        paths::testing::with_home("failed-turn", || {
            crate::transcript::set_seal_hook(on_assistant_sealed);
            let asker = test_id("asker");
            let worker = test_id("worker");
            fake_bot(&asker, "알았어");
            let calls = paths::home_dir().join("calls");
            fake_one_shot_bot(
                &worker,
                &format!(
                    "echo x >> '{}'\necho 'API Error: 500 Internal server error' >&2\nexit 1",
                    calls.display()
                ),
            );
            wait_idle(&asker);
            wait_idle(&worker);
            let attempts = || fs::read_to_string(&calls).map(|s| s.lines().count()).unwrap_or(0);

            tell_agent_origin(&asker, &worker, "빌드해 줘", None, false, &mut VecDeque::new()).unwrap();
            eventually(Duration::from_secs(10), "the tell was not tried twice", || {
                attempts() == 2 && !agent_busy(&worker).unwrap()
            });
            wait_idle(&worker);
            assert!(
                !crate::transcript::messages(&worker)
                    .iter()
                    .any(|m| m.role == Role::System && m.text.contains("Internal server error")),
                "the retry was said in the chat"
            );
            let rows: Vec<_> = crate::transcript::messages(&asker)
                .into_iter()
                .filter(|m| m.kind == Some(crate::protocol::MessageKind::Handoff))
                .collect();
            assert_eq!(rows.len(), 1, "{rows:?}");
            assert!(rows[0].text.contains("Internal server error"), "{}", rows[0].text);
            assert_ne!(rows[0].text, "API Error: 500 Internal server error", "the error went as the answer");
            std::thread::sleep(Duration::from_millis(300));
            assert!(!agent_busy(&asker).unwrap(), "the asker was woken");
            assert!(!told(&asker, "알았어"), "the asker was woken");
            let info = list_agents().into_iter().find(|a| a.id == asker).unwrap();
            assert_eq!(info.waiting_on, [worker.clone()]);
            assert_eq!(info.waiting_failed, [worker.clone()]);

            // Asked again, it fails the same way: one line, counted.
            tell_agent_origin(&asker, &worker, "다시 빌드해 줘", None, false, &mut VecDeque::new()).unwrap();
            eventually(Duration::from_secs(10), "the second tell was not tried twice", || {
                attempts() == 4 && !agent_busy(&worker).unwrap()
            });
            wait_idle(&worker);
            let rows: Vec<_> = crate::transcript::messages(&asker)
                .into_iter()
                .filter(|m| m.kind == Some(crate::protocol::MessageKind::Handoff))
                .collect();
            assert_eq!(rows.len(), 1, "{rows:?}");
            assert!(rows[0].text.contains("(2번)") || rows[0].text.contains("(×2)"), "{}", rows[0].text);
            let pending = take_handoffs(&asker);
            assert_eq!(pending.len(), 1);
            assert_eq!(pending[0].text, rows[0].text);

            // The asker's next turn hears it; the failure is old news then.
            note_turn_failed(&asker, false);
            assert!(failed_waits_of(&asker).is_empty());
            let info = list_agents().into_iter().find(|a| a.id == asker).unwrap();
            assert!(info.waiting_failed.is_empty());
            assert!(info.waiting_on.is_empty());

            remove_agent(&worker).unwrap();
            remove_agent(&asker).unwrap();
        });
    }

    #[test]
    fn knows_an_error_that_may_pass() {
        for text in [
            "API Error: 500 {\"type\":\"error\",\"error\":{\"type\":\"api_error\",\"message\":\"Internal server error\"}}",
            "API Error: 529 {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}",
            "Internal error",
            "HTTP 503 Service Unavailable",
            "status 502",
            "API error (status 429 Too Many Requests): resource-exhausted: The model is currently at capacity due to high demand. Please try again in a few minutes",
        ] {
            assert!(crate::headless::is_transient_error(text), "{text}");
        }
        for text in [
            "No space left on device (os error 28)",
            "You've hit your 5-hour limit · resets 6:50pm (Asia/Seoul)",
            "No conversation found with session ID: 5a1b",
            "port 5000 in use",
            "spawn grok: No such file or directory",
            // Grok's 402 is worded as an internal error; sending it again
            // changes nothing.
            "Internal error (API error (status 402 Payment Required): Grok Build usage balance exhausted)",
            "Credit balance is too low",
        ] {
            assert!(!crate::headless::is_transient_error(text), "{text}");
        }
    }

    /// A bot on `fake_claude` that prints `lines` as its turn.
    pub(super) fn fake_bot(id: &str, lines: &str) {
        fake_bot_running(id, &format!("cat <<'EOF'\n{lines}\nEOF"));
    }

    fn fake_bot_running(id: &str, body: &str) {
        let cwd = paths::home_dir().display().to_string();
        insert_spawned_agent(AgentConfig::new(
            id.into(),
            id.into(),
            vec![fake_claude(body)],
            Some(cwd),
        ))
        .unwrap();
    }

    /// How long a test waits for something that is bound to happen. A wait
    /// ends as soon as its condition holds, so the limit costs a passing test
    /// nothing, and only a failing one waits it out. It is long because every
    /// turn starts a shell: with the machine busy (a whole `cargo test`, a CI
    /// runner with a few cores) that took more than the ten seconds this
    /// used to be, and sixteen tests at a time failed on it.
    pub(super) fn patience(asked: Duration) -> Duration {
        (asked * 6).max(Duration::from_secs(60))
    }

    pub(super) fn wait_idle(id: &str) {
        let deadline = Instant::now() + patience(Duration::from_secs(10));
        while agent_busy(id).unwrap_or(false) {
            assert!(Instant::now() < deadline, "{id} never finished its turn");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Where a fake CLI's CI watch waits for the test to end it.
    fn watch_end_path() -> PathBuf {
        paths::home_dir().join("watch-ends")
    }

    /// The shell a fake CLI's CI watch runs: it waits for `end_watch`, so a
    /// loaded machine cannot end it before the send it has to outlast. Thirty
    /// seconds at most, so a test that failed leaves no shell behind.
    fn watch_until_ended() -> String {
        format!(
            "i=0; while [ ! -e '{}' ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done",
            watch_end_path().display()
        )
    }

    fn end_watch() {
        fs::write(watch_end_path(), "").unwrap();
    }

    /// Waits for `done`, up to `patience(within)`. `within` says how long it
    /// takes on a quiet machine; the wait is for a condition that holds from
    /// then on. A state that is only there for a while (a turn the fake CLI
    /// holds) is held by the test through a gate file, not by a `sleep`.
    pub(super) fn eventually(within: Duration, what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + patience(within);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn told(id: &str, text: &str) -> bool {
        crate::transcript::messages(id)
            .iter()
            .any(|m| m.text == text)
    }

    /// A reply that asks "진행할까요?" waits on allow / deny. A user who
    /// answers in words instead starts a new turn, and the card has nothing
    /// left to hold back: a click on it later flipped the bot to idle in the
    /// middle of that turn and sent "Continue." after it.
    #[test]
    fn talking_to_a_blocked_bot_takes_its_card_down() {
        paths::testing::with_home("blocked-talk", || {
            let bot = test_id("blocked");
            fake_bot(&bot, "");
            crate::transcript::begin_turn(&bot);
            crate::transcript::on_assistant_delta(&bot, "이대로 진행할까요?");
            crate::transcript::end_turn(&bot);
            let ask = crate::transcript::messages(&bot).pop().unwrap();
            crate::transcript::set_approval(&bot, &ask.id, crate::protocol::ApprovalState::Pending);
            set_live_status(&bot, AgentStatus::Blocked);

            send_agent(&bot, "응, 진행해").unwrap();
            assert!(crate::transcript::pending_approval(&bot).is_none());
            wait_idle(&bot);
            assert!(
                approve_agent(&bot, true, false).is_err(),
                "nothing left to approve"
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// Lines typed while a bot works go out together as its next prompt, and
    /// none stays "대기 중" once it starts. A command still goes alone.
    #[test]
    fn lines_sent_while_busy_start_the_next_turn_together() {
        paths::testing::with_home("joined", || {
            let bot = test_id("joined");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(
                &bot,
                &format!("printf '%s|' \"$last\" >> '{}'", log.display()),
            );
            headless_status(&bot, AgentStatus::Working);
            for line in [
                "고쳐줘",
                "[crew reply:1-2 from:bot]\n그 이미지\n\nPR은 따로",
                "/compact",
            ] {
                send_agent(&bot, line).unwrap();
            }
            let waiting = || {
                crate::transcript::messages(&bot)
                    .iter()
                    .filter(|m| m.queued)
                    .count()
            };
            assert_eq!(waiting(), 3);

            headless_status(&bot, AgentStatus::Idle);
            pump_inbox(&bot);
            eventually(Duration::from_secs(10), "both turns ran", || {
                fs::read_to_string(&log).is_ok_and(|s| s.ends_with("/compact|"))
            });
            wait_idle(&bot);
            let cfg = Config::load().unwrap();
            let agent = cfg.agents.iter().find(|a| a.id == bot).expect("bot");
            let body = "고쳐줘\n\n[crew reply:1-2 from:bot]\n그 이미지\n\nPR은 따로";
            let joined = format!(
                "{}\n\n{body}",
                crate::config::shared_memory_note(
                    agent,
                    &cfg.agents,
                    "",
                    crate::groups::folder_of(&agent.id).as_ref()
                )
            );
            // A slash command still goes out alone, so /compact is not wrapped.
            assert_eq!(
                fs::read_to_string(&log).unwrap(),
                format!("{joined}|/compact|")
            );
            assert_eq!(waiting(), 0);
            remove_agent(&bot).unwrap();
        });
    }

    /// The first-output watch rung by the test, at the moment the stand-in
    /// CLI shows where it is: its own timer is a day away. A 400 ms timer ran
    /// out on a loaded machine before the shell had even started.
    fn hold_output_watch(id: &str) {
        set_output_wait(id, Duration::from_secs(86_400));
    }

    fn ring_output_watch(id: &str) {
        // Out of the lock first: what the watch does next takes it again.
        let session = match agents().lock().unwrap().get(id) {
            Some(LiveAgent::Headless(session)) => Arc::clone(session),
            _ => panic!("runs headless"),
        };
        headless::ring_first_output_watch(&session);
    }

    fn set_output_wait(id: &str, wait: Duration) {
        match agents().lock().unwrap().get(id) {
            Some(LiveAgent::Headless(session)) => headless::set_first_output_timeout(session, wait),
            _ => panic!("runs headless"),
        }
    }

    fn queued_text(id: &str) -> Vec<String> {
        crate::transcript::messages(id)
            .into_iter()
            .filter(|m| m.queued)
            .map(|m| m.text)
            .collect()
    }

    /// Sleeps only when `needle` is in the prompt, so the new-bot question
    /// that runs first can finish. Appends each prompt to `log`.
    fn hold_when(log: &std::path::Path, needle: &str) -> String {
        format!(
            "printf '%s|' \"$last\" >> '{}'\ncase \"$last\" in *{needle}*) exec sleep 30 ;; esac",
            log.display()
        )
    }

    /// Four lines already joined into one prompt, and the CLI has written
    /// nothing. Stop puts each line back, still waiting, and does not start
    /// them again. The next line the user types leaves with them.
    #[test]
    fn a_stop_before_any_output_puts_the_lines_back() {
        paths::testing::with_home("silent-stop", || {
            let bot = test_id("silent");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(&bot, &hold_when(&log, "하나"));
            wait_idle(&bot);
            headless_status(&bot, AgentStatus::Working);
            for line in ["하나", "둘", "셋", "넷"] {
                send_agent(&bot, line).unwrap();
            }
            assert_eq!(queued_text(&bot), ["하나", "둘", "셋", "넷"]);
            headless_status(&bot, AgentStatus::Idle);
            pump_inbox(&bot);
            eventually(
                Duration::from_secs(5),
                "the joined prompt never started",
                || fs::read_to_string(&log).is_ok_and(|s| s.contains("넷")),
            );
            let started = fs::read_to_string(&log).unwrap().matches("하나").count();
            assert_eq!(started, 1);

            interrupt_turn(&bot).unwrap();
            assert_eq!(queued_text(&bot), ["하나", "둘", "셋", "넷"]);
            assert!(!agent_busy(&bot).unwrap(), "the stop left the bot working");
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(
                fs::read_to_string(&log).unwrap().matches("하나").count(),
                1,
                "the silent prompt started again"
            );

            send_agent(&bot, "다섯").unwrap();
            eventually(
                Duration::from_secs(5),
                "the next line did not take them",
                || {
                    fs::read_to_string(&log)
                        .is_ok_and(|s| s.matches("하나").count() == 2 && s.contains("다섯"))
                },
            );
            let sent = fs::read_to_string(&log).unwrap();
            let joined = sent
                .split('|')
                .find(|part| part.contains("다섯"))
                .unwrap_or("");
            for line in ["하나", "둘", "셋", "넷", "다섯"] {
                assert!(joined.contains(line), "missing {line} in {joined}");
            }
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// No stdout for the watch's limit: the turn ends, the line is waiting
    /// again, and the chat says the CLI did not answer. It does not restart.
    #[test]
    fn no_first_output_within_the_limit_puts_the_line_back() {
        paths::testing::with_home("silent-limit", || {
            let bot = test_id("limit");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(&bot, &hold_when(&log, "하나"));
            wait_idle(&bot);
            hold_output_watch(&bot);
            send_agent(&bot, "하나").unwrap();
            eventually(Duration::from_secs(10), "the CLI never started", || {
                fs::read_to_string(&log).is_ok_and(|s| s.contains("하나"))
            });
            ring_output_watch(&bot);
            eventually(Duration::from_secs(5), "the stall was not reported", || {
                crate::transcript::messages(&bot)
                    .iter()
                    .any(|m| m.role == Role::System && m.text == "봇이 응답하지 않았어요.")
            });
            assert_eq!(queued_text(&bot), ["하나"]);
            assert!(!agent_busy(&bot).unwrap(), "the stall left the bot working");
            assert!(turn_failed(&bot), "a CLI that never answered went unmarked");
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(
                fs::read_to_string(&log).unwrap().matches("하나").count(),
                1,
                "the silent prompt started again"
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// Logs `resume:` or `fresh:` and the prompt. A resumed turn whose prompt
    /// has `needle` hangs; a fresh one does too when `fresh_hangs`, or answers.
    fn hang_on_resume(log: &std::path::Path, needle: &str, fresh_hangs: bool) -> String {
        let fresh = if fresh_hangs {
            "exec sleep 30".to_string()
        } else {
            r#"printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"새 세션"}]}}'"#
                .to_string()
        };
        format!(
            "case \" $* \" in *' --resume '*) mode=resume ;; *) mode=fresh ;; esac\n\
             printf '%s:%s|' \"$mode\" \"$last\" >> '{log}'\n\
             case \"$mode:$last\" in resume:*{needle}*) exec sleep 30 ;; fresh:*{needle}*) {fresh} ;; esac",
            log = log.display(),
        )
    }

    /// `hang_on_resume` logged a `mode` start of a prompt with `needle`.
    fn tried(log: &std::path::Path, mode: &str, needle: &str) -> bool {
        fs::read_to_string(log)
            .is_ok_and(|s| s.split('|').any(|t| t.starts_with(mode) && t.contains(needle)))
    }

    fn resume_from(id: &str, session_id: &str) {
        let Some(LiveAgent::Headless(session)) = agents().lock().unwrap().get(id).cloned() else {
            panic!("{id} runs headless");
        };
        headless::save_session(id, session_id, &session.cwd).unwrap();
        session.inner.lock().unwrap().session_id = Some(session_id.to_string());
    }

    /// The CLI could not open the session it was told to resume. The same
    /// message goes once more on a new session that reads the chat so far,
    /// instead of ending the turn on the CLI's error.
    #[test]
    fn a_session_the_cli_lost_is_retried_on_a_new_one() {
        paths::testing::with_home("lost-session", || {
            let bot = test_id("lost");
            let log = paths::home_dir().join("prompts");
            let body = format!(
                "case \" $* \" in *' --resume '*) mode=resume ;; *) mode=fresh ;; esac\n\
                 printf '%s:%s|' \"$mode\" \"$last\" >> '{log}'\n\
                 if [ $mode = resume ]; then\n\
                 printf 'No conversation found with session ID: lost-session\\n' >&2; exit 1\n\
                 fi\n\
                 printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"새 세션\"}}]}}}}'",
                log = log.display(),
            );
            fake_bot_running(&bot, &body);
            wait_idle(&bot);
            crate::transcript::push_user(&bot, "user", "어제 시킨 일");
            resume_from(&bot, "lost-session");
            send_agent(&bot, "하나").unwrap();
            eventually(Duration::from_secs(5), "never answered", || {
                told(&bot, "새 세션")
            });
            wait_idle(&bot);
            let sent = fs::read_to_string(&log).unwrap();
            let tries: Vec<&str> = sent.split('|').filter(|t| t.contains("하나")).collect();
            assert_eq!(tries.len(), 2, "{sent}");
            assert!(tries[0].starts_with("resume:"), "{sent}");
            assert!(tries[1].starts_with("fresh:"), "{sent}");
            assert!(tries[1].contains("어제 시킨 일"), "no recap: {sent}");
            let msgs = crate::transcript::messages(&bot);
            assert!(msgs
                .iter()
                .any(|m| m.role == Role::Assistant && m.text == "새 세션"));
            assert!(
                !msgs
                    .iter()
                    .any(|m| m.text.contains("No conversation found")),
                "the lost session's error reached the chat"
            );
            assert!(crew_lines(&bot).is_empty(), "{:?}", crew_lines(&bot));
            assert!(!turn_failed(&bot));
            assert_ne!(
                headless::load_session(&bot).as_deref(),
                Some("lost-session")
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// A CLI that wrote anything before failing may have acted on the prompt,
    /// so the prompt is not sent again even when the error names the session.
    #[test]
    fn a_session_lost_after_output_is_not_sent_again() {
        paths::testing::with_home("lost-after-output", || {
            let bot = test_id("lost3");
            let log = paths::home_dir().join("prompts");
            let body = format!(
                "case \" $* \" in *' --resume '*) mode=resume ;; *) mode=fresh ;; esac\n\
                 printf '%s:%s|' \"$mode\" \"$last\" >> '{log}'\n\
                 printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"lost-session\"}}'\n\
                 printf 'Session lost-session ended: No conversation found\\n' >&2; exit 1",
                log = log.display(),
            );
            fake_bot_running(&bot, &body);
            wait_idle(&bot);
            resume_from(&bot, "lost-session");
            send_agent(&bot, "하나").unwrap();
            eventually(Duration::from_secs(5), "the turn never failed", || {
                turn_failed(&bot) && !agent_busy(&bot).unwrap()
            });
            std::thread::sleep(Duration::from_millis(300));
            let sent = fs::read_to_string(&log).unwrap();
            assert_eq!(sent.matches("하나").count(), 1, "{sent}");
            assert!(crew_lines(&bot).is_empty(), "{:?}", crew_lines(&bot));
            remove_agent(&bot).unwrap();
        });
    }

    /// The new session the retry opens fails too. It was not resumed, so its
    /// failure is the CLI's own: the prompt is not sent a third time.
    #[test]
    fn a_failed_retry_is_not_sent_again() {
        paths::testing::with_home("lost-twice", || {
            let bot = test_id("lost2");
            let log = paths::home_dir().join("prompts");
            let body = format!(
                "case \" $* \" in *' --resume '*) mode=resume ;; *) mode=fresh ;; esac\n\
                 printf '%s:%s|' \"$mode\" \"$last\" >> '{log}'\n\
                 printf 'No conversation found with session ID: lost-session\\n' >&2; exit 1",
                log = log.display(),
            );
            fake_bot_running(&bot, &body);
            wait_idle(&bot);
            resume_from(&bot, "lost-session");
            send_agent(&bot, "하나").unwrap();
            eventually(
                Duration::from_secs(5),
                "the new session never failed",
                || turn_failed(&bot) && !agent_busy(&bot).unwrap(),
            );
            std::thread::sleep(Duration::from_millis(300));
            let sent = fs::read_to_string(&log).unwrap();
            assert_eq!(sent.matches("하나").count(), 2, "{sent}");
            remove_agent(&bot).unwrap();
        });
    }

    /// claude and grok keep a session under the folder it was opened in. A bot
    /// whose folder changed since starts a new session that reads the chat so
    /// far, instead of resuming one the CLI cannot find.
    #[test]
    fn a_session_from_another_folder_is_not_resumed() {
        paths::testing::with_home("moved-folder", || {
            let bot = test_id("moved");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(&bot, &hang_on_resume(&log, "하나", false));
            wait_idle(&bot);
            crate::transcript::push_user(&bot, "user", "어제 시킨 일");
            let elsewhere = std::path::Path::new("/tmp/crew-demo/elsewhere");
            headless::save_session(&bot, "old-folder", elsewhere).unwrap();
            if let Some(LiveAgent::Headless(session)) = agents().lock().unwrap().get(&bot) {
                session.inner.lock().unwrap().session_id = Some("old-folder".into());
            }
            send_agent(&bot, "하나").unwrap();
            wait_idle(&bot);
            let sent = fs::read_to_string(&log).unwrap();
            let tries: Vec<&str> = sent.split('|').filter(|t| t.contains("하나")).collect();
            assert_eq!(tries.len(), 1, "{sent}");
            assert!(tries[0].starts_with("fresh:"), "{sent}");
            assert!(tries[0].contains("어제 시킨 일"), "no recap: {sent}");
            assert_ne!(headless::load_session(&bot).as_deref(), Some("old-folder"));
            remove_agent(&bot).unwrap();
        });
    }

    fn system_said(id: &str, line: &str) -> bool {
        crate::transcript::messages(id)
            .iter()
            .any(|m| m.role == Role::System && m.text == line)
    }

    /// The lines Crew itself put in the bot's chat.
    fn crew_lines(id: &str) -> Vec<String> {
        crate::transcript::messages(id)
            .iter()
            .filter(|m| m.role == Role::System && m.from == "crew")
            .map(|m| m.text.clone())
            .collect()
    }

    /// A resumed session that never answers (grok waiting on a background task
    /// its last process left) hangs every later resume too. The watch drops
    /// that session and sends the same prompt once more on a new one.
    #[test]
    fn a_resumed_session_that_never_answers_is_retried_on_a_new_one() {
        paths::testing::with_home("stuck-resume", || {
            let bot = test_id("stuck");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(&bot, &hang_on_resume(&log, "하나", false));
            wait_idle(&bot);
            hold_output_watch(&bot);
            resume_from(&bot, "stuck-session");
            send_agent(&bot, "하나").unwrap();
            eventually(Duration::from_secs(10), "the resume never started", || {
                tried(&log, "resume:", "하나")
            });
            ring_output_watch(&bot);
            eventually(Duration::from_secs(10), "never sent again", || {
                fs::read_to_string(&log).is_ok_and(|s| s.matches("하나").count() >= 2)
            });
            wait_idle(&bot);
            let sent = fs::read_to_string(&log).unwrap();
            let tries: Vec<&str> = sent.split('|').filter(|t| t.contains("하나")).collect();
            assert_eq!(tries.len(), 2, "{sent}");
            assert!(tries[0].starts_with("resume:"), "{sent}");
            assert!(tries[1].starts_with("fresh:"), "{sent}");
            assert!(crew_lines(&bot).is_empty(), "{:?}", crew_lines(&bot));
            assert!(!system_said(&bot, "봇이 응답하지 않았어요."));
            assert!(queued_text(&bot).is_empty(), "{:?}", queued_text(&bot));
            assert_ne!(
                headless::load_session(&bot).as_deref(),
                Some("stuck-session")
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// The new session hangs as well. That is one retry, not a loop: the line
    /// waits again and the chat says the CLI is not responding.
    #[test]
    fn a_retry_that_never_answers_either_is_parked() {
        paths::testing::with_home("stuck-twice", || {
            let bot = test_id("twice");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(&bot, &hang_on_resume(&log, "하나", true));
            wait_idle(&bot);
            hold_output_watch(&bot);
            resume_from(&bot, "stuck-session");
            send_agent(&bot, "하나").unwrap();
            eventually(Duration::from_secs(10), "the resume never started", || {
                tried(&log, "resume:", "하나")
            });
            ring_output_watch(&bot);
            eventually(Duration::from_secs(10), "the retry never started", || {
                tried(&log, "fresh:", "하나")
            });
            ring_output_watch(&bot);
            eventually(
                Duration::from_secs(5),
                "the second stall was not reported",
                || system_said(&bot, "봇이 응답하지 않았어요."),
            );
            assert_eq!(queued_text(&bot), ["하나"]);
            assert!(!agent_busy(&bot).unwrap(), "the stall left the bot working");
            std::thread::sleep(Duration::from_millis(900));
            let sent = fs::read_to_string(&log).unwrap();
            assert_eq!(sent.matches("하나").count(), 2, "{sent}");
            assert_eq!(crew_lines(&bot), ["봇이 응답하지 않았어요."]);
            remove_agent(&bot).unwrap();
        });
    }

    /// The watch armed for a turn that has ended must not stop the next one.
    /// It looked at "a turn running and nothing heard", which the next turn,
    /// a few seconds old, was, and killed it.
    #[test]
    fn an_old_turns_watch_does_not_stop_the_next_turn() {
        paths::testing::with_home("stale-watch", || {
            let bot = test_id("stale");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(
                &bot,
                &format!(
                    "printf '%s|' \"$last\" >> '{}'\n\
                     case \"$last\" in *slow*) sleep 3.5 ;; esac\n\
                     printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"ok\"}}]}}}}'",
                    log.display()
                ),
            );
            wait_idle(&bot);
            // The watches here are timers of the product, so they are in real
            // seconds; a stand-in that starts late (`CREW_TEST_SPAWN_LAG`)
            // makes them as much longer, and the order they ring in stays.
            set_output_wait(&bot, Duration::from_secs_f32(6.0 + spawn_lag_secs()));
            let before = assistant_texts(&bot).len();
            // The first turn answers at once; its watch rings in six.
            send_agent(&bot, "one").unwrap();
            eventually(Duration::from_secs(5), "no answer to the first turn", || {
                assistant_texts(&bot).len() == before + 1
            });
            wait_idle(&bot);
            // The second starts three seconds later and says nothing for 3.5: its
            // first line lands after the first turn's watch rang, before its
            // own, each by half a second or more, and a start that is slow
            // moves both the first turn's ring and its own by as much.
            std::thread::sleep(Duration::from_millis(3000));
            send_agent(&bot, "slow two").unwrap();
            eventually(Duration::from_secs(8), "the second turn never answered", || {
                assistant_texts(&bot).len() == before + 2
            });
            wait_idle(&bot);
            assert!(!system_said(&bot, "봇이 응답하지 않았어요."), "a finished turn's watch stopped the next one");
            // It ran once, not stopped and sent again.
            let sent = fs::read_to_string(&log).unwrap();
            assert_eq!(sent.matches("slow two").count(), 1, "{sent}");
            assert!(queued_text(&bot).is_empty());
            remove_agent(&bot).unwrap();
        });
    }

    /// A new session whose turn never answered is not kept: the CLI may not
    /// have written it, and the next turn resuming it was told the session
    /// did not exist. The next turn opens another and reads the chat so far.
    #[test]
    fn a_new_session_that_never_answered_is_not_resumed() {
        paths::testing::with_home("fresh-unheard", || {
            let bot = test_id("fresh");
            let log = paths::home_dir().join("prompts");
            let flag = paths::home_dir().join("hung");
            fake_bot_running(
                &bot,
                &format!(
                    "case \" $* \" in *' --resume '*) mode=resume ;; *) mode=fresh ;; esac\n\
                     printf '%s:%s|' \"$mode\" \"$last\" >> '{log}'\n\
                     case \"$last\" in *HANG*) [ -e '{flag}' ] || {{ touch '{flag}'; exec sleep 30; }} ;; esac\n\
                     printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"살았어요\"}}]}}}}'",
                    log = log.display(),
                    flag = flag.display(),
                ),
            );
            wait_idle(&bot);
            hold_output_watch(&bot);
            // No session to resume: the turn opens one.
            headless::clear_session(&bot);
            if let Some(LiveAgent::Headless(session)) = agents().lock().unwrap().get(&bot) {
                session.inner.lock().unwrap().session_id = None;
            }
            send_agent(&bot, "HANG 하나").unwrap();
            // The flag is touched by the CLI that is about to hang: ringing the
            // watch earlier could kill it before, and the next one would hang too.
            eventually(Duration::from_secs(10), "the turn never hung", || flag.exists());
            ring_output_watch(&bot);
            eventually(Duration::from_secs(5), "the stall was not reported", || {
                system_said(&bot, "봇이 응답하지 않았어요.")
            });
            assert_eq!(headless::load_session(&bot), None, "the unheard session was kept");
            // The next line takes the parked one along, on a new session.
            send_agent(&bot, "둘").unwrap();
            eventually(Duration::from_secs(10), "no answer", || told(&bot, "살았어요"));
            wait_idle(&bot);
            let sent = fs::read_to_string(&log).unwrap();
            assert!(!sent.contains("resume:"), "a session the CLI never wrote was resumed: {sent}");
            remove_agent(&bot).unwrap();
        });
    }

    /// A tell that was parked (the CLI never answered it) sat at the front, and
    /// every tell that came while the bot was busy waited behind it for good:
    /// only the user's own line released it. A teammate's tell takes it along.
    #[test]
    fn a_teammates_tell_releases_a_parked_one() {
        paths::testing::with_home("parked-tell", || {
            let (bot, peer) = (test_id("held"), test_id("peer"));
            let log = paths::home_dir().join("prompts");
            let flag = paths::home_dir().join("hung");
            // One stand-in `claude` serves every bot here, so the sender is made
            // and settled first, and the bot's own script is the one left.
            fake_bot(&peer, r#"{"type":"result","subtype":"success","is_error":false,"result":"ok"}"#);
            wait_idle(&peer);
            fake_bot_running(
                &bot,
                &format!(
                    "printf '%s|' \"$last\" >> '{log}'\n\
                     case \"$last\" in *FIRST*) [ -e '{flag}' ] || {{ touch '{flag}'; exec sleep 30; }} ;; esac\n\
                     printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"받았어요\"}}]}}}}'",
                    log = log.display(),
                    flag = flag.display(),
                ),
            );
            wait_idle(&bot);
            hold_output_watch(&bot);
            tell_with(&peer, &bot, "FIRST 일을 시작해 주세요", false).unwrap();
            eventually(Duration::from_secs(10), "the first tell never hung", || flag.exists());
            ring_output_watch(&bot);
            eventually(Duration::from_secs(5), "the stall was not reported", || {
                system_said(&bot, "봇이 응답하지 않았어요.")
            });
            assert!(inbox_front_parked(&bot), "the tell was not parked");
            // The bot is busy when the next tell comes, so it waits in line.
            headless_status(&bot, AgentStatus::Working);
            tell_with(&peer, &bot, "SECOND 다시 알려요", false).unwrap();
            assert!(!inbox_front_parked(&bot), "the tell waits behind a parked one");
            headless_status(&bot, AgentStatus::Idle);
            pump_inbox(&bot);
            eventually(Duration::from_secs(10), "the tell behind a parked one never went", || {
                told(&bot, "받았어요")
            });
            wait_idle(&bot);
            let sent = fs::read_to_string(&log).unwrap();
            let last = sent.split('|').filter(|p| p.contains("SECOND")).last().unwrap_or("");
            assert!(last.contains("FIRST") && last.contains("SECOND"), "{sent}");
            assert!(queued_text(&bot).is_empty(), "{:?}", queued_text(&bot));
            remove_agent(&bot).unwrap();
            remove_agent(&peer).unwrap();
        });
    }

    /// Claude's own words for a session it cannot find: one `result` on stdout,
    /// `num_turns` 0. It is the only line, so the prompt was not read and goes
    /// again on a new session; a second such error is not sent a third time.
    #[test]
    fn a_session_claude_could_not_find_is_retried_once() {
        paths::testing::with_home("lost-result-line", || {
            let bot = test_id("lostline");
            let log = paths::home_dir().join("prompts");
            let body = format!(
                "case \" $* \" in *' --resume '*) mode=resume ;; *) mode=fresh ;; esac\n\
                 printf '%s:%s|' \"$mode\" \"$last\" >> '{log}'\n\
                 if [ $mode = resume ] || [ -e '{always}' ]; then\n\
                 printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"error_during_execution\",\"is_error\":true,\"num_turns\":0,\"errors\":[\"No conversation found with session ID: lost-session\"]}}'; exit 1\n\
                 fi\n\
                 printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"새 세션\"}}]}}}}'",
                log = log.display(),
                always = paths::home_dir().join("always").display(),
            );
            fake_bot_running(&bot, &body);
            wait_idle(&bot);
            crate::transcript::push_user(&bot, "user", "어제 시킨 일");
            resume_from(&bot, "lost-session");
            send_agent(&bot, "하나").unwrap();
            eventually(Duration::from_secs(5), "never answered", || told(&bot, "새 세션"));
            wait_idle(&bot);
            let sent = fs::read_to_string(&log).unwrap();
            let tries: Vec<&str> = sent.split('|').filter(|t| t.contains("하나")).collect();
            assert_eq!(tries.len(), 2, "{sent}");
            assert!(tries[0].starts_with("resume:") && tries[1].starts_with("fresh:"), "{sent}");
            assert!(tries[1].contains("어제 시킨 일"), "no recap: {sent}");
            assert!(crew_lines(&bot).is_empty(), "{:?}", crew_lines(&bot));
            assert!(!crate::transcript::messages(&bot).iter().any(|m| m.text.contains("No conversation found")));
            assert!(!turn_failed(&bot));

            // Every start fails now: the one retry is used, and it stops there.
            fs::write(paths::home_dir().join("always"), "").unwrap();
            resume_from(&bot, "lost-session");
            let _ = fs::remove_file(&log);
            send_agent(&bot, "둘").unwrap();
            eventually(Duration::from_secs(5), "the failed retry was not shown", || {
                turn_failed(&bot) && !agent_busy(&bot).unwrap()
            });
            std::thread::sleep(Duration::from_millis(300));
            let sent = fs::read_to_string(&log).unwrap();
            assert_eq!(sent.matches("둘").count(), 2, "{sent}");
            remove_agent(&bot).unwrap();
        });
    }

    /// A line already arrived. Stopping keeps the prompt sent.
    #[test]
    fn a_stop_after_the_first_line_keeps_what_was_sent() {
        paths::testing::with_home("heard-stop", || {
            let bot = test_id("heard");
            fake_bot_running(
                &bot,
                r#"case "$last" in *살았*) printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"alive"}]}}'; exec sleep 30 ;; esac"#,
            );
            wait_idle(&bot);
            send_agent(&bot, "살았니").unwrap();
            eventually(Duration::from_secs(5), "the line never arrived", || {
                told(&bot, "alive")
            });
            interrupt_turn(&bot).unwrap();
            assert!(queued_text(&bot).is_empty(), "an answered prompt came back");
            assert!(!crate::transcript::messages(&bot)
                .iter()
                .any(|m| m.text == "봇이 응답하지 않았어요."));
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// Quiet after the first line is a tool running, not a stuck CLI.
    #[test]
    fn silence_after_the_first_line_is_not_a_stall() {
        paths::testing::with_home("heard-quiet", || {
            let bot = test_id("quiet");
            fake_bot_running(
                &bot,
                r#"case "$last" in *살았*) printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"alive"}]}}'; exec sleep 30 ;; esac"#,
            );
            wait_idle(&bot);
            hold_output_watch(&bot);
            send_agent(&bot, "살았니").unwrap();
            eventually(Duration::from_secs(10), "the line never arrived", || {
                told(&bot, "alive")
            });
            // The watch going off after a line is what must not stop the turn.
            ring_output_watch(&bot);
            assert!(
                agent_busy(&bot).unwrap(),
                "silence after a line stopped the turn"
            );
            assert!(queued_text(&bot).is_empty());
            assert!(!crate::transcript::messages(&bot)
                .iter()
                .any(|m| m.text == "봇이 응답하지 않았어요."));
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// The line the user asks for leaves on its own. The ones still parked stay
    /// parked, and nothing starts them.
    #[test]
    fn a_waiting_line_goes_out_on_its_own() {
        paths::testing::with_home("send-queued", || {
            let bot = test_id("sendq");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(&bot, &hold_when(&log, "하나"));
            wait_idle(&bot);
            headless_status(&bot, AgentStatus::Working);
            for line in ["하나", "둘", "셋", "넷"] {
                send_agent(&bot, line).unwrap();
            }
            headless_status(&bot, AgentStatus::Idle);
            pump_inbox(&bot);
            eventually(
                Duration::from_secs(5),
                "the joined prompt never started",
                || fs::read_to_string(&log).is_ok_and(|s| s.contains("넷")),
            );
            interrupt_turn(&bot).unwrap();
            assert_eq!(queued_text(&bot), ["하나", "둘", "셋", "넷"]);
            assert!(send_queued_now(&bot, "missing").is_err());

            let mid = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.text == "셋")
                .expect("셋")
                .id;
            send_queued_now(&bot, &mid).unwrap();
            assert_eq!(queued_text(&bot), ["하나", "둘", "넷"]);
            eventually(Duration::from_secs(5), "셋 never left", || {
                fs::read_to_string(&log).is_ok_and(|s| s.matches("셋").count() == 2)
            });
            let sent = fs::read_to_string(&log).unwrap();
            let alone = sent
                .split('|')
                .filter(|part| part.contains("셋"))
                .last()
                .unwrap_or("");
            for line in ["하나", "둘", "넷"] {
                assert!(!alone.contains(line), "{line} rode along in {alone}");
            }
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(queued_text(&bot), ["하나", "둘", "넷"]);
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// Sending a waiting line stops the turn that is already answering and
    /// starts in its place, as a steer does.
    #[test]
    fn sending_a_waiting_line_stops_the_running_turn() {
        paths::testing::with_home("send-queued-busy", || {
            let bot = test_id("sendb");
            let log = paths::home_dir().join("prompts");
            // Claude stays up: it ends a stopped turn with its `result`, then
            // reads the next prompt from stdin.
            let script = format!(
                "printf '%s|' \"$last\" >> '{log}'\n{}",
                r#"case "$last" in *살았*) printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"alive"}]}}'
while IFS= read -r line; do case "$line" in
*control_request*) printf '%s\n' '{"type":"result","subtype":"error_during_execution","is_error":true}' ;;
*) printf '%s|' "$line" >> "$LOG"; printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"later"}]}}' '{"type":"result","subtype":"success"}' ;;
esac; done ;; esac"#
                    .replace("$LOG", &log.display().to_string()),
                log = log.display(),
            );
            fake_bot_running(&bot, &script);
            wait_idle(&bot);
            send_agent(&bot, "살았니").unwrap();
            eventually(Duration::from_secs(5), "the line never arrived", || {
                told(&bot, "alive")
            });
            send_agent(&bot, "나중").unwrap();
            assert_eq!(queued_text(&bot), ["나중"]);
            let mid = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.text == "나중")
                .expect("나중")
                .id;
            send_queued_now(&bot, &mid).unwrap();
            eventually(
                Duration::from_secs(5),
                "나중 did not start at once",
                || fs::read_to_string(&log).is_ok_and(|s| s.contains("나중")),
            );
            wait_idle(&bot);
            assert!(queued_text(&bot).is_empty());
            remove_agent(&bot).unwrap();
        });
    }

    /// `/compact` reads as a command only when the prompt starts with it. A
    /// teammate's reply waiting for the next prompt went in front of it, and
    /// the CLI took the command for words.
    #[test]
    fn a_slash_command_goes_out_alone() {
        assert!(is_slash_command("/compact keep the API notes"));
        assert!(!is_slash_command("/Users/me/shot.png 이거 봐줘"));
        assert!(!is_slash_command("/ 안녕"));
        assert!(!is_slash_command("이거 /compact"));
        paths::testing::with_home("slash", || {
            let bot = test_id("slash");
            fake_bot(
                &bot,
                r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Compacted </local-command-stdout>"}}
{"type":"result","subtype":"success","is_error":false,"result":""}"#,
            );
            enqueue_handoff(&bot, "peer", "their answer", None);

            send_agent(&bot, "/compact").unwrap();
            wait_idle(&bot);
            let prompt = fs::read_to_string(paths::home_dir().join("prompt")).unwrap();
            assert_eq!(prompt, "/compact");
            let last = crate::transcript::messages(&bot).pop().unwrap();
            assert_eq!(
                (last.role, last.text.as_str()),
                (Role::Assistant, "Compacted")
            );
            let next = flush_handoffs(&bot, "hi");
            assert!(
                next.contains("their answer"),
                "it rides the next prompt: {next}"
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// The window draws a bot's face from the list, so a turn that errored and
    /// said nothing has to show there, and only until the next turn starts.
    #[test]
    fn a_turn_that_errors_without_a_word_is_marked_failed() {
        paths::testing::with_home("turn-failed", || {
            let bot = test_id("failed");
            fake_bot(
                &bot,
                r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"boom"}"#,
            );
            send_agent(&bot, "go").unwrap();
            wait_idle(&bot);
            let info = list_agents().into_iter().find(|a| a.id == bot).unwrap();
            assert!(info.failed, "the failed turn went unmarked");
            assert_eq!(info.status, AgentStatus::Idle);
            remove_agent(&bot).unwrap();
            assert!(
                !turn_failed(&bot),
                "a removed bot left its failure behind"
            );
        });
    }

    fn group_of_bots(id: &str, name: &str, bots: &[&str]) -> crate::groups::SidebarGroup {
        crate::groups::SidebarGroup {
            id: id.into(),
            name: name.into(),
            collapsed: false,
            items: bots.iter().map(|b| format!("agent:{b}")).collect(),
            path: None,
            lead: bots.first().map(|b| b.to_string()),
            worktree: crate::groups::WorktreeChoice::On,
        }
    }

    /// A group put away takes its bots off the daemon, the roster, the routines
    /// and the tells, and keeps what they were. Restored, they are back with
    /// their chat, their routines as they were, and the group in the list.
    #[test]
    fn an_archived_group_leaves_everything_and_comes_back_as_it_was() {
        paths::testing::with_home("group-archive", || {
            let (a, b, c) = (test_id("ga"), test_id("gb"), test_id("gc"));
            for bot in [&a, &b, &c] {
                fake_bot(
                    bot,
                    r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hello there"}]}}
{"type":"result","subtype":"success","is_error":false,"result":"hello there"}"#,
                );
            }
            add_routine(&a, "morning".into(), "0 9 * * *".into(), "go".into(), false).unwrap();
            add_routine(&a, "evening".into(), "0 18 * * *".into(), "stop".into(), false).unwrap();
            let key = list_agents().into_iter().find(|x| x.id == a).unwrap().routines[1].id.clone();
            set_routine_enabled(&a, &key, false).unwrap();
            crate::groups::save(&[
                group_of_bots("g1", "Destia", &[&a, &b]),
                group_of_bots("g2", "Other", &[&c]),
            ])
            .unwrap();
            send_agent(&a, "hi").unwrap();
            wait_idle(&a);
            let said = crate::transcript::messages(&a).len();
            assert!(said >= 2);

            let done = archive_group("g1", false, Some(4)).unwrap();
            assert_eq!(done["bots"], 2);
            assert_eq!(done["routines"], 2);

            // Off the daemon, the roster and the sidebar's file.
            let listed: Vec<String> = list_agents().into_iter().map(|x| x.id).collect();
            assert!(!listed.contains(&a) && !listed.contains(&b), "{listed:?}");
            assert!(listed.contains(&c));
            assert!(roster_vec().iter().all(|r| r.id != a && r.id != b));
            assert!(agents().lock().unwrap().get(&a).is_none());
            let saved = crate::config::Config::load().unwrap();
            assert!(saved.agents.iter().all(|r| r.id != a && r.id != b), "still in agents.json");
            let groups = crate::groups::load().unwrap();
            assert_eq!(groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), vec!["g2"]);
            // A routine that was on does not tick: no bot holds it.
            assert!(configs().lock().unwrap().values().all(|c| c.routines.is_empty()));
            // The record is on disk, so a restart keeps it archived.
            let kept = crate::group_archive::load();
            assert_eq!(kept.len(), 1);
            assert_eq!((kept[0].group.id.as_str(), kept[0].slot, kept[0].bots.len()), ("g1", Some(4), 2));
            // A tell to it is turned away, and says why.
            let err = tell_with("user", &a, "are you there", false).unwrap_err().to_string();
            assert!(err.contains("보관된 그룹"), "{err}");
            let err = tell_fyi("user", &b, "note").unwrap_err().to_string();
            assert!(err.contains("보관된 그룹"), "{err}");
            // What it was is still on disk.
            assert!(paths::transcript_path(&a).exists(), "the chat was deleted");
            assert!(crate::group_archive::holding(&a).is_some());

            // Back: the bots, their chat, their routines as they were.
            let back = restore_archived_group("g1").unwrap();
            assert_eq!((back["bots"].as_u64(), back["slot"].as_u64()), (Some(2), Some(4)));
            let listed: Vec<String> = list_agents().into_iter().map(|x| x.id).collect();
            assert!(listed.contains(&a) && listed.contains(&b), "{listed:?}");
            let info = list_agents().into_iter().find(|x| x.id == a).unwrap();
            assert_eq!(
                info.routines.iter().map(|r| (r.name.as_str(), r.enabled)).collect::<Vec<_>>(),
                vec![("morning", true), ("evening", false)]
            );
            assert_eq!(crate::transcript::messages(&a).len(), said, "the chat did not come back whole");
            let groups = crate::groups::load().unwrap();
            assert_eq!(groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), vec!["g2", "g1"]);
            let restored = groups.iter().find(|g| g.id == "g1").unwrap();
            assert_eq!((restored.name.as_str(), restored.lead.as_deref()), ("Destia", Some(a.as_str())));
            assert!(crate::group_archive::load().is_empty());
            assert!(crate::config::Config::load().unwrap().agents.iter().any(|r| r.id == a));
            // And it answers a tell again.
            send_agent(&a, "again").unwrap();
            wait_idle(&a);
            assert!(crate::transcript::messages(&a).len() > said);
            for bot in [&a, &b, &c] {
                remove_agent(bot).unwrap();
            }
        });
    }

    /// Bots at work are stopped only when the user said yes, and a restore
    /// makes a new id for a group whose id or name was taken meanwhile.
    #[test]
    fn archiving_asks_before_stopping_work_and_restore_avoids_a_taken_name() {
        paths::testing::with_home("group-archive-busy", || {
            let bot = test_id("busy");
            fake_one_shot_bot(&bot, "exec sleep 5");
            crate::groups::save(&[group_of_bots("g1", "Destia", &[&bot])]).unwrap();
            send_agent(&bot, "오래 걸리는 일").unwrap();
            eventually(Duration::from_secs(5), "the turn never started", || {
                headless_child_started(&bot)
            });
            let err = archive_group("g1", false, None).unwrap_err().to_string();
            assert!(err.contains("1 bots are working"), "{err}");
            assert!(list_agents().iter().any(|x| x.id == bot), "it was archived anyway");
            assert!(crate::group_archive::load().is_empty());
            let done = archive_group("g1", true, None).unwrap();
            assert_eq!((done["bots"].as_u64(), done["stopped"].as_u64()), (Some(1), Some(1)));
            assert!(list_agents().iter().all(|x| x.id != bot));
            assert!(crate::transcript::messages(&bot).iter().all(|m| !m.queued));

            // Meanwhile a group of the same id and name is made.
            crate::groups::save(&[group_of_bots("g1", "Destia", &[])]).unwrap();
            let back = restore_archived_group("g1").unwrap();
            assert_ne!(back["id"], "g1");
            let groups = crate::groups::load().unwrap();
            assert_eq!(groups.len(), 2);
            let names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
            assert!(names.contains(&"Destia") && names.contains(&"Destia 2"), "{names:?}");
            remove_agent(&bot).unwrap();
        });
    }

    /// A line the stop of an archive cut off (the CLI had written nothing for
    /// it yet) is not put back to wait. It would sit in the chat file as
    /// `queued`, and the restart after a restore would send it days late.
    #[test]
    fn a_line_cut_off_by_archiving_is_not_sent_again_after_a_restore_and_a_restart() {
        paths::testing::with_home("group-archive-cut", || {
            let bot = test_id("cut");
            fake_one_shot_bot(&bot, "exec sleep 5");
            crate::groups::save(&[group_of_bots("g1", "Destia", &[&bot])]).unwrap();
            send_agent(&bot, "오래 걸리는 일").unwrap();
            eventually(Duration::from_secs(5), "the turn never started", || {
                headless_child_started(&bot)
            });
            archive_group("g1", true, None).unwrap();

            // Put away, the chat is only its file: look at what was saved.
            let on_disk = fs::read_to_string(paths::transcript_path(&bot)).unwrap();
            assert!(on_disk.contains("오래 걸리는 일"), "the line left no trace: {on_disk}");
            assert!(!on_disk.contains("\"queued\":true"), "the cut line was left waiting: {on_disk}");

            // Restored and the daemon started again: nothing is sent.
            restore_archived_group("g1").unwrap();
            assert!(crate::transcript::messages(&bot).iter().all(|m| !m.queued));
            let agent = configs().lock().unwrap().get(&bot).cloned().unwrap();
            clear_inbox(&bot);
            restore_waiting(&Config { agents: vec![agent] });
            assert!(
                inbox().lock().unwrap().get(&bot).is_none_or(|q| q.is_empty()),
                "the restart sent the line that archiving had stopped"
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// A chat archived before this was fixed may hold a `queued` line that no
    /// inbox holds. Nothing waits in an archived bot, so a restore settles it.
    #[test]
    fn a_restore_settles_a_line_an_older_archive_left_waiting() {
        paths::testing::with_home("group-archive-stale", || {
            let bot = test_id("stale");
            fake_bot(
                &bot,
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hello there"}]}}
{"type":"result","subtype":"success","is_error":false,"result":"hello there"}"#,
            );
            crate::groups::save(&[group_of_bots("g1", "Destia", &[&bot])]).unwrap();
            send_agent(&bot, "먼저").unwrap();
            wait_idle(&bot);
            archive_group("g1", false, None).unwrap();
            // What the old code left in the file.
            let path = paths::transcript_path(&bot);
            let mut rows: Vec<crate::protocol::ChatMessage> = fs::read_to_string(&path)
                .unwrap()
                .lines()
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect();
            let mut stale = rows.iter().find(|m| m.role == Role::User).cloned().unwrap();
            stale.id = "stale-1".into();
            stale.text = "되살아난 줄".into();
            stale.queued = true;
            rows.push(stale);
            let text: Vec<String> = rows.iter().map(|m| serde_json::to_string(m).unwrap()).collect();
            fs::write(&path, text.join("\n") + "\n").unwrap();

            restore_archived_group("g1").unwrap();
            assert!(crate::transcript::messages(&bot).iter().all(|m| !m.queued), "still waiting");
            let agent = configs().lock().unwrap().get(&bot).cloned().unwrap();
            clear_inbox(&bot);
            restore_waiting(&Config { agents: vec![agent] });
            assert!(inbox().lock().unwrap().get(&bot).is_none_or(|q| q.is_empty()));
            remove_agent(&bot).unwrap();
        });
    }

    /// The chats of `cfg`'s bots as a daemon that starts again finds them:
    /// saved, and gone from memory, so the boot restores them from their
    /// files (`restore_transcripts`), a chat with nothing waiting parked.
    fn stop_chats(cfg: &Config) {
        crate::transcript::flush();
        for agent in &cfg.agents {
            crate::transcript::forget_for_test(&agent.id);
        }
    }

    const HELLO: &str = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hello there"}]}}
{"type":"result","subtype":"success","is_error":false,"result":"hello there"}"#;

    /// `bot`'s chat parked once its turn is over.
    fn park_when_idle(bot: &str) {
        wait_idle(bot);
        crate::transcript::flush();
        eventually(Duration::from_secs(5), "the chat never parked", || {
            crate::transcript::park(bot, Duration::ZERO).is_ok()
        });
        assert!(crate::transcript::is_parked(bot));
    }

    fn chat_lines(bot: &str) -> Vec<String> {
        fs::read_to_string(paths::transcript_path(bot))
            .unwrap()
            .lines()
            .map(String::from)
            .collect()
    }

    /// A tell to a bot whose chat is parked reads the chat back in first:
    /// the rows it had stay in its file as they were, the new ones after them.
    #[test]
    fn a_tell_to_a_parked_bot_keeps_its_chat() {
        paths::testing::with_home("park-tell", || {
            let bot = test_id("parktell");
            fake_bot(&bot, HELLO);
            send_agent(&bot, "먼저").unwrap();
            park_when_idle(&bot);
            let before = chat_lines(&bot);
            assert!(before.len() >= 2, "{before:?}");

            tell_with("user", &bot, "다시 해 줘", false).unwrap();
            // Idle until its turn starts: wait for the answer, not for idle.
            eventually(Duration::from_secs(10), "the tell never ran", || assistant_texts(&bot).len() >= 2);
            wait_idle(&bot);
            crate::transcript::flush();
            let after = chat_lines(&bot);
            assert!(after.len() > before.len(), "{after:?}");
            assert_eq!(after[..before.len()], before[..], "the rows it had changed");
            assert!(told(&bot, "다시 해 줘"));
            remove_agent(&bot).unwrap();
        });
    }

    /// A word said only in a parked chat is found, and the chat stays parked.
    #[test]
    fn search_finds_a_word_in_a_parked_chat() {
        paths::testing::with_home("park-search", || {
            let bot = test_id("parksearch");
            fake_bot(&bot, "");
            let row = crate::transcript::push_crew_note(&bot, "주황고래가 지나갔어요");
            park_when_idle(&bot);
            let hits = search_corpus("주황고래");
            assert!(
                hits.iter().any(|h| h.kind == "message" && h.id == format!("{bot}:{}", row.id)),
                "{hits:?}"
            );
            assert!(crate::transcript::is_parked(&bot), "search read the chat in");
            remove_agent(&bot).unwrap();
        });
    }

    /// `search_corpus` as it was: every matching row copied, then cut to the
    /// newest of each kind.
    fn search_keeping_every_hit(query: &str) -> Vec<crate::search::SearchHit> {
        let roster = roster_vec();
        let remote = crate::remote::agent_infos();
        let (bots, routines) = search_lists(&roster, &remote);
        let q = query.trim().to_lowercase();
        let mut stored: Vec<(String, ChatMessage)> = Vec::new();
        crate::transcript::for_each_message(|scope, m| {
            if m.text.to_lowercase().contains(&q) || m.from.to_lowercase().contains(&q) {
                stored.push((scope.to_string(), m.clone()));
            }
        });
        let messages: Vec<_> = stored.iter().map(|(scope, m)| as_found(scope, m)).collect();
        crate::search::search(query, &bots, &routines, &messages)
    }

    /// A search keeps only the newest hits of each kind as it reads, and
    /// finds what it found when it kept every hit: the same hits in the same
    /// order, over two bots' chats with more than a hundred hits of each
    /// kind between them, one chat parked, twelve rows at a time as old as
    /// one another, and a chat of no bot in the list with the newest rows.
    #[test]
    fn a_search_keeping_the_newest_hits_finds_what_keeping_every_hit_did() {
        paths::testing::with_home("search-newest", || {
            const WORD: &str = "청록고래";
            let (one, two, stray) = (test_id("newestone"), test_id("newesttwo"), test_id("neweststray"));
            // Written straight to the files, for their times: the two bots'
            // chats never share one, so the hits do not hang on the order
            // the chats are gone over in.
            let write = |key: &str, ts: &dyn Fn(usize) -> u64| {
                let mut out = String::new();
                for i in 0..480 {
                    let (from, text, kind) = match i % 4 {
                        0 => ("user", format!("{WORD} {i}번"), None),
                        1 => ("Bash", format!("grep {WORD} {i}"), Some("tool")),
                        2 => ("user", format!("다른 말 {i}"), None),
                        _ => ("Read", format!("다른 도구 {i}"), Some("tool")),
                    };
                    let role = if kind.is_some() { "system" } else { "user" };
                    let row = serde_json::json!({
                        "id": format!("{key}-{i}"), "role": role, "from": from,
                        "text": text, "ts": ts(i), "kind": kind,
                    });
                    out.push_str(&row.to_string());
                    out.push('\n');
                }
                let path = paths::transcript_path(key);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, out).unwrap();
            };
            // A bot added starts on a chat of its own: added first.
            fake_bot(&one, "");
            fake_bot(&two, "");
            // Twelve rows at a time share one: three hits of each kind, a
            // tool card before a message among them.
            write(&one, &|i| 10_000 + 2 * (i / 12) as u64);
            write(&two, &|i| 10_001 + 2 * (i / 12) as u64);
            write(&stray, &|i| 50_000 + i as u64);
            for key in [&one, &two, &stray] {
                crate::transcript::load_agent(key);
            }
            park_when_idle(&one);

            let hits = search_corpus(WORD);
            assert_eq!(hits, search_keeping_every_hit(WORD));
            for kind in ["message", "tool"] {
                assert_eq!(hits.iter().filter(|h| h.kind == kind).count(), 100, "{kind}");
            }
            assert!(hits.iter().any(|h| h.bot == one) && hits.iter().any(|h| h.bot == two));
            assert!(hits.iter().all(|h| h.bot != stray));
            assert!(crate::transcript::is_parked(&one), "search read the chat in");
            crate::transcript::drop_agent(&stray);
            remove_agent(&one).unwrap();
            remove_agent(&two).unwrap();
        });
    }

    /// A group put away with a parked bot keeps its chat as the file has it,
    /// and brings it back whole.
    // Unix only: reads the inode (`MetadataExt::ino`), which Windows has no counterpart of in std.
    #[cfg(unix)]
    #[test]
    fn an_archived_group_with_a_parked_bot_keeps_its_chat() {
        paths::testing::with_home("park-archive", || {
            let bot = test_id("parkarch");
            fake_bot(&bot, HELLO);
            crate::groups::save(&[group_of_bots("g1", "Destia", &[&bot])]).unwrap();
            send_agent(&bot, "먼저").unwrap();
            park_when_idle(&bot);
            let path = paths::transcript_path(&bot);
            let bytes = fs::read(&path).unwrap();
            let ino = |path: &PathBuf| std::os::unix::fs::MetadataExt::ino(&fs::metadata(path).unwrap());
            let file = ino(&path);
            let said = crate::transcript::messages(&bot).len();

            archive_group("g1", false, None).unwrap();
            assert_eq!(fs::read(&path).unwrap(), bytes, "archiving changed the chat");
            assert_eq!(ino(&path), file, "archiving wrote the parked chat again");
            restore_archived_group("g1").unwrap();
            let back = crate::transcript::messages(&bot);
            assert_eq!(back.len(), said);
            assert!(back.iter().all(|m| !m.queued));
            remove_agent(&bot).unwrap();
        });
    }

    /// A restored group's bots with nothing waiting in their chat come back
    /// parked, their rows not read in, as a boot leaves them, and whole.
    #[test]
    fn a_restored_group_brings_its_resting_bots_back_parked() {
        paths::testing::with_home("restore-parked", || {
            let (one, two) = (test_id("restpark1"), test_id("restpark2"));
            for bot in [&one, &two] {
                fake_bot(bot, HELLO);
            }
            crate::groups::save(&[group_of_bots("g1", "Destia", &[&one, &two])]).unwrap();
            for bot in [&one, &two] {
                send_agent(bot, "먼저").unwrap();
                wait_idle(bot);
            }
            // One was parked before the archive, one was in memory.
            park_when_idle(&one);
            let said: Vec<usize> = [&one, &two].map(|b| crate::transcript::messages(b).len()).to_vec();

            archive_group("g1", false, None).unwrap();
            restore_archived_group("g1").unwrap();
            for (bot, said) in [&one, &two].into_iter().zip(said) {
                assert!(crate::transcript::is_parked(bot), "{bot} came back read in");
                assert_eq!(crate::transcript::reloads_of(bot), 0, "{bot}");
                assert_eq!(crate::transcript::messages(bot).len(), said, "{bot}");
            }
            for bot in [&one, &two] {
                remove_agent(bot).unwrap();
            }
        });
    }

    /// The transcript ticker parks once every `PARK_EVERY` ticks, and
    /// `CREW_PARK_IDLE_SECS` sets the idle time only when it is a number.
    #[test]
    fn the_ticker_parks_once_every_park_every_ticks() {
        let mut clock = ParkClock::default();
        let due: Vec<u32> = (1..=PARK_EVERY * 3).filter(|_| clock.due()).collect();
        // Not a hidden constant: about a minute of 150 ms ticks.
        assert_eq!(PARK_EVERY, 400);
        assert_eq!(due, vec![PARK_EVERY, PARK_EVERY * 2, PARK_EVERY * 3]);

        assert_eq!(park_idle_time(None), Duration::from_secs(600));
        assert_eq!(park_idle_time(Some("1")), Duration::from_secs(1));
        assert_eq!(park_idle_time(Some(" 30 ")), Duration::from_secs(30));
        assert_eq!(park_idle_time(Some("0")), Duration::ZERO);
        assert_eq!(park_idle_time(Some("ten")), PARK_IDLE);
        assert_eq!(park_idle_time(Some("")), PARK_IDLE);
    }

    /// The daemon keeps a chat in memory while its bot is working or blocked
    /// on the user, has a line in its inbox or one held for its plan limit,
    /// or (a teammate's bot) has a tell out; and while a lock it looks at is
    /// taken, rather than wait on it. A resting bot's chat, and one with no
    /// bot here, may go.
    #[test]
    fn the_daemon_keeps_a_busy_bots_chat_in_memory() {
        paths::testing::with_home("may-park", || {
            let bot = test_id("maypark");
            fake_bot(&bot, "");
            let may = |key: &str, what: &str| {
                eventually(Duration::from_secs(5), what, || daemon_may_park(key));
            };
            may(&bot, "a resting bot was kept");
            may(&test_id("nobot"), "a chat with no bot was kept");

            let Some(LiveAgent::Headless(session)) = agents().lock().unwrap().get(&bot).cloned() else {
                panic!("a fake claude runs headless");
            };
            for status in [AgentStatus::Working, AgentStatus::Blocked] {
                session.inner.lock().unwrap().status = status;
                assert!(!daemon_may_park(&bot), "{status:?}");
            }
            session.inner.lock().unwrap().status = AgentStatus::Idle;
            may(&bot, "an idle bot was kept");
            {
                let _held = session.inner.lock().unwrap();
                assert!(!daemon_may_park(&bot), "a bot it could not look at was let go");
            }
            {
                let _held = agents().lock().unwrap();
                assert!(!daemon_may_park(&bot), "a bot it could not find was let go");
            }

            let line = PendingDelivery {
                text: "기다리는 말".into(),
                newline: true,
                msg_id: None,
                joins: false,
                origin: TurnOrigin::user(),
                then: VecDeque::new(),
                parked: false,
            };
            for list in [inbox(), recovered_tells()] {
                list.lock().unwrap().entry(bot.clone()).or_default().push_back(line.clone());
                assert!(!daemon_may_park(&bot), "a line waits to go to it");
                list.lock().unwrap().remove(&bot);
                may(&bot, "an empty inbox kept the chat");
            }

            let held = crate::held::add(&bot, "한도 뒤에", None);
            assert!(!daemon_may_park(&bot), "a line held for its plan limit");
            assert!(crate::held::cancel(&bot, &held.id));
            may(&bot, "a cancelled held line kept the chat");

            let alias = test_id("parkteam");
            let mate = crate::remote::remote_id(&alias, "acc_mate00000000");
            let _out = crate::remote::test_link(&alias);
            may(&mate, "a teammate with no tell was kept");
            crate::remote::tell(None, &mate, "봐 줄래요?").unwrap();
            assert!(!daemon_may_park(&mate), "its reply is on the way");
            may(&bot, "another chat's tell kept this one");
            crate::remote::drop_test_link(&alias);
            may(&mate, "a dropped link kept the chat");

            crate::transcript::drop_agent(&mate);
            remove_agent(&bot).unwrap();
        });
    }

    /// A park round parks a resting bot's chat, and not one somebody was at
    /// lately nor one the daemon keeps. A tell to it and a line the user
    /// types read it back in first: the file keeps the rows it had, and the
    /// new ones go after them. The next round says it was read back in. A
    /// daemon that starts again parks the chat from its file as it was, not
    /// read in, and its first page reads it in under the rev the boot gave.
    #[test]
    fn a_park_round_parks_a_resting_bot_and_its_chat_stays_whole() {
        paths::testing::with_home("park-round", || {
            let bot = test_id("parkround");
            fake_bot(&bot, HELLO);
            send_agent(&bot, "먼저").unwrap();
            wait_idle(&bot);
            crate::transcript::flush();
            // Only this test's bot: chats other tests hold are not ours to park.
            let only_this = |key: &str| key == bot && daemon_may_park(key);
            let seen = std::cell::Cell::new(crate::transcript::reloads());
            let round = |idle: Duration| {
                let mut at = seen.get();
                let out = park_round(idle, only_this, &mut at);
                seen.set(at);
                out
            };

            assert_eq!(round(Duration::from_secs(600)).0, 0, "a chat in use was parked");
            let Some(LiveAgent::Headless(session)) = agents().lock().unwrap().get(&bot).cloned() else {
                panic!("a fake claude runs headless");
            };
            // First a state that does park, so the 0 below is the Blocked status's doing.
            eventually(Duration::from_secs(5), "an idle bot was never parkable", || {
                only_this(&bot)
            });
            session.inner.lock().unwrap().status = AgentStatus::Blocked;
            assert!(!only_this(&bot));
            assert_eq!(round(Duration::ZERO).0, 0, "a blocked bot's chat was parked");
            session.inner.lock().unwrap().status = AgentStatus::Idle;
            assert!(!crate::transcript::is_parked(&bot));
            eventually(Duration::from_secs(5), "the round never parked the chat", || round(Duration::ZERO).0 == 1);
            assert!(crate::transcript::is_parked(&bot));
            assert_eq!(round(Duration::ZERO).0, 0, "a parked chat counted again");

            // A tell from the user.
            let before = chat_lines(&bot);
            assert!(before.len() >= 2, "{before:?}");
            tell_with("user", &bot, "다시 해 줘", false).unwrap();
            // Idle until its turn starts: wait for the answer, not for idle.
            eventually(Duration::from_secs(10), "the tell never ran", || assistant_texts(&bot).len() >= 2);
            wait_idle(&bot);
            crate::transcript::flush();
            let after = chat_lines(&bot);
            assert!(after.len() > before.len(), "{after:?}");
            assert_eq!(after[..before.len()], before[..], "the rows it had changed");
            assert!(told(&bot, "다시 해 줘"));
            eventually(Duration::from_secs(5), "the round never parked the chat again", || {
                round(Duration::ZERO).0 == 1
            });
            assert!(crate::transcript::reloads_of(&bot) >= 1, "the read back in was not counted");

            // A line the user types.
            let before = after;
            send_agent(&bot, "하나 더").unwrap();
            wait_idle(&bot);
            crate::transcript::flush();
            let after = chat_lines(&bot);
            assert!(after.len() > before.len(), "{after:?}");
            assert_eq!(after[..before.len()], before[..], "the rows it had changed");
            assert!(told(&bot, "하나 더"));
            eventually(Duration::from_secs(5), "the round never parked the chat a third time", || {
                round(Duration::ZERO).0 == 1
            });

            // A daemon that starts again parks it from its file, not read
            // in, and its first page reads it in whole.
            let rows: Vec<serde_json::Value> = crate::transcript::messages(&bot)
                .iter()
                .map(|m| serde_json::to_value(m).unwrap())
                .collect();
            assert_eq!(rows.len(), after.len());
            let cfg = Config {
                agents: vec![configs().lock().unwrap().get(&bot).cloned().unwrap()],
            };
            crate::transcript::unload_agent(&bot);
            assert_eq!(chat_lines(&bot), after, "taking a parked chat out wrote it");
            let reloads = crate::transcript::reloads_of(&bot);
            restore_transcripts(&cfg);
            assert!(crate::transcript::is_parked(&bot), "a resting chat was read in at boot");
            assert_eq!(crate::transcript::reloads_of(&bot), reloads);
            let back: Vec<serde_json::Value> = crate::transcript::messages(&bot)
                .iter()
                .map(|m| serde_json::to_value(m).unwrap())
                .collect();
            assert_eq!(back, rows);
            assert!(crate::transcript::is_parked(&bot), "a look read it in");
            let page = crate::transcript::messages_page(&bot, None, None, 200, None, None, None).unwrap();
            assert_eq!(page.total, rows.len());
            assert!(!crate::transcript::is_parked(&bot));
            assert_eq!(crate::transcript::reloads_of(&bot), reloads + 1);
            let again = crate::transcript::messages_page(&bot, None, None, 200, None, None, Some(&page.rev)).unwrap();
            assert!(again.unchanged, "the rev the boot gave it was not kept");
            assert_eq!(chat_lines(&bot), after, "the boot wrote its file");
            remove_agent(&bot).unwrap();
        });
    }

    /// A card for a test, waiting on the user.
    fn test_card(question: &str) -> crate::protocol::ChoiceCard {
        crate::choice::card_from_cli(question, &["A".to_string(), "B".to_string()], &[], None).unwrap()
    }

    /// Rows of each part the roster shows, put straight into `bot`'s chat
    /// with no turn: a line of the user's, a reply of two balloons, a tool
    /// call, and a card answered.
    fn resting_rows(bot: &str) {
        crate::transcript::push_user(bot, "user", "정리해 줘");
        crate::transcript::begin_turn(bot);
        crate::transcript::on_assistant_delta(bot, "살펴봤어요.\n\n세 군데를 고쳤어요.");
        crate::transcript::end_turn(bot);
        crate::transcript::push_tool(bot, Some("c1"), "Bash", "ls");
        let card = crate::transcript::attach_choice(bot, None, test_card("어느 쪽?"));
        let id = card.choice.as_ref().unwrap().id.clone();
        crate::transcript::resolve_choice(bot, &id, &[vec!["A".into()]], &[], &[], false);
        crate::transcript::cancel_expect(bot);
    }

    /// What the roster shows of `bot`: its quote, when it last got news,
    /// whether it asks, and what.
    fn roster_view(bot: &str) -> (Option<String>, u64, bool, Option<String>) {
        let a = list_agents().into_iter().find(|a| a.id == bot).expect("in the roster");
        (a.preview, a.last_ts, a.asking, a.ask_title)
    }

    /// The roster's view of `bots` in Korean, then in English.
    fn roster_views(bots: &[&String]) -> Vec<(Option<String>, u64, bool, Option<String>)> {
        let mut views = Vec::new();
        for lang in ["ko", "en"] {
            paths::write_locale(lang);
            views.extend(bots.iter().map(|bot| roster_view(bot)));
        }
        paths::write_locale("ko");
        views
    }

    fn config_of(bots: &[&String]) -> Config {
        let cfgs = configs().lock().unwrap();
        Config {
            agents: bots.iter().map(|bot| cfgs.get(*bot).cloned().unwrap()).collect(),
        }
    }

    /// A boot parks a resting bot's chat, and reads in one with a line to
    /// send and one with a card open. The roster reads each as it read it in
    /// memory before the restart, in Korean and in English: its quote, when
    /// it last got news, whether it asks and what. Neither that nor closing
    /// the cards a restart leaves reads the parked one in.
    #[test]
    fn boot_parks_resting_chats_and_the_roster_reads_the_same() {
        paths::testing::with_home("boot-roster", || {
            let [rest, queued, asks] = ["bootrest", "bootqueued", "bootasks"].map(test_id);
            let bots = [&rest, &queued, &asks];
            for bot in bots {
                fake_bot(bot, "");
                resting_rows(bot);
            }
            let line = crate::transcript::push_user(&queued, "user", "이따 보내 줘");
            crate::transcript::set_queued(&queued, &line.id, true);
            let mut card = test_card("배포할까요?");
            card.title = Some("배포 결정".into());
            crate::transcript::attach_choice(&asks, None, card);
            for bot in bots {
                crate::transcript::cancel_expect(bot);
            }
            let before = roster_views(&bots);
            assert!(before.iter().all(|v| v.0.is_some() && v.1 > 0), "{before:?}");
            assert_eq!((before[2].2, before[2].3.as_deref()), (true, Some("배포 결정")));
            assert_ne!(before[2].0, before[5].0, "the card is quoted in each language");

            let cfg = config_of(&bots);
            stop_chats(&cfg);
            restore_transcripts(&cfg);
            let parked = bots.map(|bot| crate::transcript::is_parked(bot));
            assert_eq!(parked, [true, false, false]);
            assert_eq!(roster_views(&bots), before);
            manage::close_leftover_cards(&bots.map(|bot| bot.clone()));
            assert!(crate::transcript::is_parked(&rest), "the roster or the cards read it in");
            assert_eq!(crate::transcript::reloads_of(&rest), 0);

            clear_inbox(&queued);
            for bot in bots {
                drop_waits(bot);
                remove_agent(bot).unwrap();
            }
        });
    }

    /// The unread dot weighs a chat's news, not its last row: one whose last
    /// row is a tool call, a turn another bot asked for, or a subagent's note
    /// keeps the time of the news before it after a boot parks it.
    #[test]
    fn the_unread_dot_after_boot_matches_the_loaded_chat() {
        paths::testing::with_home("boot-unread", || {
            let [tool, peer, sub] = ["boottool", "bootpeer", "bootsub"].map(test_id);
            let bots = [&tool, &peer, &sub];
            for bot in bots {
                fake_bot(bot, "");
                resting_rows(bot);
            }
            std::thread::sleep(Duration::from_millis(5));
            crate::transcript::push_tool(&tool, Some("c9"), "Read", "a.txt");
            crate::transcript::set_peer(&peer, Some("bot-x".into()));
            crate::transcript::begin_turn(&peer);
            crate::transcript::on_assistant_delta(&peer, "다른 봇에게 답해요");
            crate::transcript::end_turn(&peer);
            crate::transcript::set_peer(&peer, None);
            crate::transcript::push_subagent(&sub, "sub-1", "sub:helper", "보고");
            let mut before = Vec::new();
            for bot in bots {
                crate::transcript::cancel_expect(bot);
                let last = crate::transcript::last_rows(bot, 1)[0].ts;
                let (_, last_ts, ..) = roster_view(bot);
                assert!(last_ts > 0 && last_ts < last, "{bot}: its last row counted as news");
                before.push(last_ts);
            }

            let cfg = config_of(&bots);
            stop_chats(&cfg);
            restore_transcripts(&cfg);
            for (bot, last_ts) in bots.iter().zip(before) {
                assert!(crate::transcript::is_parked(bot), "{bot}");
                assert_eq!(roster_view(bot).1, last_ts, "{bot}");
                assert_eq!(crate::transcript::last_ts(bot), last_ts, "{bot}");
            }
            for bot in bots {
                remove_agent(bot).unwrap();
            }
        });
    }

    /// A word said only in a chat the boot parked is found by a search right
    /// after, and the chat stays parked.
    #[test]
    fn a_search_right_after_boot_finds_words_only_in_parked_chats() {
        paths::testing::with_home("boot-search", || {
            let bot = test_id("bootsearch");
            fake_bot(&bot, "");
            resting_rows(&bot);
            let row = crate::transcript::push_crew_note(&bot, "보라고래가 지나갔어요");
            let cfg = config_of(&[&bot]);
            stop_chats(&cfg);
            restore_transcripts(&cfg);
            assert!(crate::transcript::is_parked(&bot));
            let hits = search_corpus("보라고래");
            assert!(
                hits.iter().any(|h| h.kind == "message" && h.id == format!("{bot}:{}", row.id)),
                "{hits:?}"
            );
            assert!(crate::transcript::is_parked(&bot), "search read the chat in");
            assert_eq!(crate::transcript::reloads_of(&bot), 0);
            remove_agent(&bot).unwrap();
        });
    }

    /// A boot sends the lines still waiting in a chat it reads in, as before:
    /// one the bot answered since is marked sent, one it did not goes first in
    /// the inbox, held back as it was. A parked chat has no line waiting, so
    /// what its waits file says waits (a held line, a tell) goes.
    #[test]
    fn boot_restores_waiting_lines_and_prunes_a_parked_chats_waits() {
        paths::testing::with_home("boot-waits", || {
            let [rest, busy] = ["bootwaitrest", "bootwaitbusy"].map(|tag| test_id(tag));
            for bot in [&rest, &busy] {
                resting_rows(bot);
            }
            note_parked(&rest, vec!["1794470935969-6411".into()]);
            update_waits(&rest, |saved| {
                saved.tells.push(SavedTell {
                    msg_id: "orphan-tell".into(),
                    from: "moon-mwdb3xx8".into(),
                    text: "없어진 말".into(),
                    wake_spent: false,
                    epoch: 1,
                    reply_agent: None,
                    routine: None,
                    skip_judgment: false,
                    watch_wake: false,
                });
            });
            // A line marked waiting with the bot's reply below it, then one
            // with none: as the file of a daemon that went down has them.
            crate::transcript::flush();
            let row = |id: &str, role: &str, text: &str, queued: bool| {
                let mut row = serde_json::json!({ "id": id, "role": role, "from": role, "text": text, "ts": 1 });
                if queued {
                    row["queued"] = true.into();
                }
                format!("{row}\n")
            };
            let mut file = fs::read_to_string(paths::transcript_path(&busy)).unwrap();
            file.push_str(&row("q-answered", "user", "먼저 보낸 말", true));
            file.push_str(&row("q-reply", "assistant", "받았어요", false));
            file.push_str(&row("q-waiting", "user", "이따 보낼 말", true));
            fs::write(paths::transcript_path(&busy), file).unwrap();
            let (answered, waiting) = ("q-answered".to_string(), "q-waiting".to_string());
            note_parked(&busy, vec![waiting.clone()]);

            let cfg = Config {
                agents: vec![headless_cfg(&rest), headless_cfg(&busy)],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);

            assert!(crate::transcript::is_parked(&rest));
            let waits = load_waits(&rest);
            assert!(waits.parked.is_empty() && waits.tells.is_empty(), "a parked chat's waits stayed");
            assert!(inbox_is_empty(&rest));

            assert!(!crate::transcript::is_parked(&busy));
            let item = inbox()
                .lock()
                .unwrap()
                .get(&busy)
                .and_then(|q| q.front().cloned())
                .expect("the waiting line goes first");
            assert_eq!(item.msg_id.as_deref(), Some(waiting.as_str()));
            assert!(item.parked, "held back as it was");
            assert_eq!(inbox().lock().unwrap().get(&busy).map(VecDeque::len), Some(1));
            assert_eq!(load_waits(&busy).parked, vec![waiting.clone()]);
            let rows = crate::transcript::messages(&busy);
            let queued = |id: &str| rows.iter().find(|m| m.id == id).unwrap().queued;
            assert!(!queued(&answered), "a line the bot answered still waits");
            assert!(queued(&waiting));

            for bot in [&rest, &busy] {
                clear_inbox(bot);
                drop_waits(bot);
                crate::transcript::drop_agent(bot);
            }
        });
    }

    /// A tell to a bot whose chat a boot parked reads the chat in first: the
    /// rows it had stay in its file as they were, the new ones after them.
    #[test]
    fn a_tell_to_a_bot_parked_at_boot_keeps_its_chat_whole() {
        paths::testing::with_home("boot-tell", || {
            let bot = test_id("boottell");
            fake_bot(&bot, HELLO);
            send_agent(&bot, "먼저").unwrap();
            wait_idle(&bot);
            let cfg = config_of(&[&bot]);
            stop_chats(&cfg);
            restore_transcripts(&cfg);
            assert!(crate::transcript::is_parked(&bot));
            let before = chat_lines(&bot);
            assert!(before.len() >= 2, "{before:?}");

            tell_with("user", &bot, "다시 해 줘", false).unwrap();
            // Idle until its turn starts: wait for the answer, not for idle.
            eventually(Duration::from_secs(10), "the tell never ran", || assistant_texts(&bot).len() >= 2);
            wait_idle(&bot);
            crate::transcript::flush();
            let after = chat_lines(&bot);
            assert!(after.len() > before.len(), "{after:?}");
            assert_eq!(after[..before.len()], before[..], "the rows it had changed");
            assert!(told(&bot, "다시 해 줘"));
            assert_eq!(crate::transcript::reloads_of(&bot), 1);
            remove_agent(&bot).unwrap();
        });
    }

    /// A turn the restart cut off is sent on from a chat with nothing else
    /// waiting: the boot parks the chat, and the line that says so reads it
    /// in and goes after the rows its file had.
    #[test]
    fn boot_sends_a_cut_off_turn_on_from_a_chat_parked_at_boot() {
        paths::testing::with_home("boot-resume-parked", || {
            let bot = test_id("bootresume");
            resting_rows(&bot);
            crate::transcript::flush();
            let before = chat_lines(&bot);
            update_waits(&bot, |saved| {
                saved.epoch = 4;
                saved.turn = Some(saved_turn("하던 일", TurnOrigin::user(), 4, 0));
            });
            let cfg = Config {
                agents: vec![headless_cfg(&bot)],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);

            let item = inbox()
                .lock()
                .unwrap()
                .get(&bot)
                .and_then(|q| q.front().cloned())
                .expect("the cut-off turn waits first");
            assert!(item.text.starts_with("[crew system] Crew restarted"), "{}", item.text);
            assert!(item.text.ends_with("하던 일"), "{}", item.text);
            assert!(!crate::transcript::is_parked(&bot), "the line that says so did not read it in");
            assert_eq!(crate::transcript::reloads_of(&bot), 1, "not parked first");
            crate::transcript::flush();
            let after = chat_lines(&bot);
            assert_eq!(after.len(), before.len() + 1, "{after:?}");
            assert_eq!(after[..before.len()], before[..], "the rows it had changed");
            assert!(after.last().unwrap().contains(resumed_line("ko")));
            clear_inbox(&bot);
            drop_waits(&bot);
            crate::transcript::drop_agent(&bot);
        });
    }

    /// An answer held back and a card put off keep their chats in memory at
    /// boot: what brings them back (`release_held_answers`, `rearm_snoozes`)
    /// goes over chats in memory only. A resting chat beside them is parked.
    #[test]
    fn held_answers_and_snoozes_come_back_after_a_lazy_boot() {
        paths::testing::with_home("boot-held", || {
            let [held, snoozed, rest] = ["boothold", "bootsnooze", "bootheldrest"].map(test_id);
            for bot in [&held, &snoozed, &rest] {
                resting_rows(bot);
            }
            let row = crate::transcript::attach_choice(&held, None, test_card("보낼까요?"));
            let mut card = row.choice.as_deref().cloned().unwrap();
            card.state = crate::protocol::ChoiceState::Answered;
            card.delivery = Some(crate::protocol::AnswerDelivery::Held);
            crate::transcript::set_choice(&held, &row.id, card);
            let later = crate::transcript::attach_choice(&snoozed, None, test_card("나중에?"));
            let until = now_ms_u64() + 3_600_000;
            let mut card = later.choice.as_deref().cloned().unwrap();
            card.snoozed_until = Some(until);
            crate::transcript::set_choice(&snoozed, &later.id, card);
            for bot in [&held, &snoozed] {
                crate::transcript::cancel_expect(bot);
            }

            let cfg = Config {
                agents: vec![headless_cfg(&held), headless_cfg(&snoozed), headless_cfg(&rest)],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);
            assert!(!crate::transcript::is_parked(&held));
            assert!(!crate::transcript::is_parked(&snoozed));
            assert!(crate::transcript::is_parked(&rest));
            assert!(crate::transcript::held_choices().contains(&(held.clone(), row.id.clone())));
            assert!(crate::transcript::snoozed_choices().contains(&(snoozed.clone(), later.id.clone(), until)));
            assert!(crate::transcript::held_choices().iter().all(|(key, _)| *key != rest));
            for bot in [&held, &snoozed, &rest] {
                drop_waits(bot);
                crate::transcript::drop_agent(bot);
            }
        });
    }

    /// A router's representative speaks for this PC, so its group stays.
    #[test]
    fn a_group_with_a_router_representative_is_not_archived() {
        paths::testing::with_home("group-archive-rep", || {
            let (rep, mate) = (test_id("rep"), test_id("mate"));
            for bot in [&rep, &mate] {
                fake_bot(bot, r#"{"type":"result","subtype":"success","is_error":false,"result":"ok"}"#);
            }
            crate::groups::save(&[group_of_bots("g1", "Destia", &[&mate, &rep])]).unwrap();
            let _rx = crate::remote::test_rep("rep-test", &rep);
            let err = archive_group("g1", true, None).unwrap_err().to_string();
            crate::remote::drop_test_link("rep-test");
            assert!(err.contains("라우터 대표 봇"), "{err}");
            assert!(err.contains(&rep), "{err}");
            let listed: Vec<String> = list_agents().into_iter().map(|x| x.id).collect();
            assert!(listed.contains(&rep) && listed.contains(&mate), "{listed:?}");
            assert!(crate::group_archive::load().is_empty());
            assert_eq!(crate::groups::load().unwrap().len(), 1);
            remove_agent(&rep).unwrap();
            remove_agent(&mate).unwrap();
        });
    }

    /// Deleting an archived group is final, the way removing a bot is.
    #[test]
    fn deleting_an_archived_group_removes_its_bots_for_good() {
        paths::testing::with_home("group-archive-delete", || {
            let bot = test_id("gd");
            fake_bot(
                &bot,
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"ok"}]}}
{"type":"result","subtype":"success","is_error":false,"result":"ok"}"#,
            );
            crate::groups::save(&[group_of_bots("g1", "Destia", &[&bot])]).unwrap();
            crate::memory::write_group("g1", "shared notes").unwrap();
            send_agent(&bot, "hi").unwrap();
            wait_idle(&bot);
            archive_group("g1", false, None).unwrap();
            assert!(paths::transcript_path(&bot).exists());
            assert_eq!(crate::memory::read_group("g1"), "shared notes", "group memory is kept");
            assert!(delete_archived_group("nope").is_err());
            delete_archived_group("g1").unwrap();
            assert!(!paths::transcript_path(&bot).exists(), "the chat stayed");
            assert!(crate::group_archive::load().is_empty());
            assert!(crate::group_archive::holding(&bot).is_none());
            assert!(crate::memory::read_group("g1").is_empty(), "group memory stayed");
            let err = tell_with("user", &bot, "hi", false).unwrap_err().to_string();
            assert!(err.contains("unknown agent"), "{err}");
            assert!(restore_archived_group("g1").is_err());
        });
    }

    /// Claude turns the turn away for its limit. The same turn runs on the next
    /// AI on the list, which says so above its answer, and the bot keeps its
    /// own command. The next turn goes straight to that AI until the reset.
    #[cfg(unix)]
    #[test]
    fn a_turn_past_the_limit_runs_on_the_next_ai() {
        use std::os::unix::fs::PermissionsExt;
        paths::testing::with_home("fallback-limit", || {
            let bot = test_id("limited");
            let reset = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                + 3600;
            fake_bot(
                &bot,
                &format!(
                    r#"{{"type":"result","subtype":"error_during_execution","is_error":true,"result":"Claude AI usage limit reached|{reset}"}}"#
                ),
            );
            let own_cmd = crate::config::Config::load()
                .unwrap()
                .agents
                .into_iter()
                .find(|a| a.id == bot)
                .unwrap()
                .cmd;
            let gemini = paths::home_dir().join("gemini");
            fs::write(&gemini, "#!/bin/sh\necho 'answered by gemini'\n").unwrap();
            fs::set_permissions(&gemini, fs::Permissions::from_mode(0o755)).unwrap();
            crate::fallback::save(&[
                crate::fallback::Candidate {
                    cli: "claude".into(),
                    model: String::new(),
                    effort: String::new(),
                    cmd: String::new(),
                    key: String::new(),
                },
                crate::fallback::Candidate {
                    cli: "gemini".into(),
                    model: String::new(),
                    effort: String::new(),
                    cmd: gemini.display().to_string(),
                    key: String::new(),
                },
            ])
            .unwrap();

            send_agent(&bot, "go").unwrap();
            wait_idle(&bot);
            let rows = crate::transcript::messages(&bot);
            let note = rows
                .iter()
                .position(|m| m.from == "crew" && m.text.starts_with("Claude 한도 문제로 Gemini를 사용해 이어 진행할게요."))
                .expect("no note that Gemini answered");
            let answer = rows
                .iter()
                .position(|m| m.text.contains("answered by gemini"))
                .expect("Gemini's answer is missing");
            assert!(note < answer, "the note sits under the answer");
            assert!(
                !rows.iter().any(|m| m.text.contains("usage limit reached")),
                "Claude's limit error was shown as the answer"
            );
            let info = list_agents().into_iter().find(|a| a.id == bot).unwrap();
            assert!(!info.failed, "the turn Gemini answered was marked failed");
            let cfg = crate::config::Config::load()
                .unwrap()
                .agents
                .into_iter()
                .find(|a| a.id == bot)
                .unwrap();
            assert_eq!(cfg.cmd, own_cmd, "the bot's own command changed");
            assert!(crate::fallback::since(&bot).is_some());

            // Still before the reset: Claude is not asked again.
            let asked = paths::home_dir().join("prompt");
            let _ = fs::remove_file(&asked);
            send_agent(&bot, "again").unwrap();
            wait_idle(&bot);
            assert!(!asked.exists(), "Claude was asked before its reset");
            let answers = crate::transcript::messages(&bot)
                .iter()
                .filter(|m| m.text.contains("answered by gemini"))
                .count();
            assert_eq!(answers, 2);
            let told = |to: &str| {
                let start = format!("Claude 한도 문제로 {to} 사용해 이어 진행할게요.");
                crate::transcript::messages(&bot)
                    .iter()
                    .filter(|m| m.from == "crew" && m.text.starts_with(&start))
                    .count()
            };
            assert_eq!(told("Gemini를"), 1, "the same move was said again");
            // Kept on disk, so a restarted daemon knows it was said.
            assert_eq!(crate::fallback::told(&bot).as_deref(), Some("claude>gemini"));

            // Another AI takes over: that is news, once.
            let mut list = crate::fallback::load().unwrap();
            let copilot = paths::home_dir().join("copilot");
            fs::write(&copilot, "#!/bin/sh\necho 'answered by copilot'\n").unwrap();
            fs::set_permissions(&copilot, fs::Permissions::from_mode(0o755)).unwrap();
            list.truncate(1);
            list.push(crate::fallback::Candidate {
                cli: "copilot".into(),
                model: String::new(),
                effort: String::new(),
                cmd: copilot.display().to_string(),
                key: String::new(),
            });
            crate::fallback::save(&list).unwrap();
            for text in ["third", "fourth"] {
                send_agent(&bot, text).unwrap();
                wait_idle(&bot);
            }
            assert_eq!(told("Copilot을"), 1);

            // The limit is over: Claude answers again, and is told what it missed.
            crate::fallback::clear_limited("claude");
            fake_claude(
                r#"cat <<'EOF'
{"type":"assistant","message":{"content":[{"type":"text","text":"claude is back"}]}}
{"type":"result","subtype":"success","is_error":false,"result":"claude is back"}
EOF"#,
            );
            send_agent(&bot, "back").unwrap();
            wait_idle(&bot);
            let prompt = fs::read_to_string(&asked).expect("Claude was not asked");
            assert!(prompt.contains("another AI answered"), "{prompt}");
            assert!(prompt.contains("answered by gemini"), "{prompt}");
            assert!(crate::fallback::since(&bot).is_none(), "the missed turns were kept");
            assert!(crate::fallback::limited("claude").is_none());

            // A new limit after Claude answered starts over: said once more.
            crate::fallback::note_limited("claude", Some(secs_from_now(3600)));
            send_agent(&bot, "out again").unwrap();
            wait_idle(&bot);
            assert_eq!(told("Copilot을"), 2);
            crate::fallback::clear_limited("claude");
            remove_agent(&bot).unwrap();
        });
    }

    const OK_TURN: &str = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hi there"}]}}
{"type":"result","subtype":"success","is_error":false,"result":"hi there"}"#;

    fn secs_from_now(n: u64) -> i64 {
        (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + n) as i64
    }

    /// A bot whose CLI used up its plan rests when no other AI on the list
    /// can take a turn, and is covered when one can. Only an idle bot is
    /// marked: one at work, asking, or exited shows what it is doing.
    #[cfg(unix)]
    #[test]
    fn a_bot_out_of_its_plan_sleeps_unless_another_ai_covers_it() {
        use std::os::unix::fs::PermissionsExt;
        paths::testing::with_home("rest-list", || {
            let bot = test_id("rester");
            fake_bot(&bot, OK_TURN);
            crate::fallback::save(&[]).unwrap();
            let info = || list_agents().into_iter().find(|a| a.id == bot).unwrap();
            let a = info();
            assert!(a.asleep.is_none() && a.covered.is_none(), "a bot with no limit rests");

            let reset = secs_from_now(3600);
            crate::fallback::note_limited("claude", Some(reset));
            let a = info();
            assert_eq!(
                a.asleep,
                Some(crate::protocol::Asleep { cli: "claude".into(), key: None, until: Some(reset) })
            );
            assert!(a.covered.is_none());

            // A free AI on the list covers its turns, so it does not sleep.
            let gemini = paths::home_dir().join("gemini");
            fs::write(&gemini, "#!/bin/sh\necho hi\n").unwrap();
            fs::set_permissions(&gemini, fs::Permissions::from_mode(0o755)).unwrap();
            crate::fallback::save(&[crate::fallback::Candidate {
                cli: "gemini".into(),
                model: String::new(),
                effort: String::new(),
                cmd: gemini.display().to_string(),
                key: String::new(),
            }])
            .unwrap();
            let a = info();
            assert!(a.asleep.is_none(), "a covered bot slept");
            let cover = a.covered.expect("no cover named");
            assert_eq!((cover.from.as_str(), cover.to.as_str()), ("claude", "gemini"));
            assert_eq!(cover.until, Some(reset));

            // Its status and a card say it is busy: nothing marks it.
            let busy = |status: &str, asking: bool| -> AgentInfo {
                serde_json::from_value(serde_json::json!({
                    "id": bot, "name": "b", "status": status, "cmd": ["claude"], "cwd": "", "asking": asking,
                }))
                .unwrap()
            };
            crate::fallback::save(&[]).unwrap();
            let mut others = vec![busy("working", false), busy("blocked", false), busy("exited", false), busy("idle", true)];
            mark_rests(&mut others);
            assert!(
                others.iter().all(|a| a.asleep.is_none() && a.covered.is_none()),
                "a bot that is not resting was marked asleep"
            );

            // Out with no reset time: asleep, and the list says it is a guess.
            crate::fallback::clear_limited("claude");
            crate::fallback::note_limited("claude", None);
            assert_eq!(info().asleep.map(|a| a.until), Some(None));

            crate::fallback::clear_limited("claude");
            assert!(info().asleep.is_none(), "it stayed asleep after the limit was over");
            remove_agent(&bot).unwrap();
        });
    }

    /// A line typed for a sleeping bot is kept, not sent. Once the limit is
    /// over it is sent under the row id the window drew it with; a line taken
    /// back is never sent.
    #[test]
    fn a_line_held_for_a_sleeping_bot_is_sent_when_its_limit_is_over() {
        paths::testing::with_home("held-flow", || {
            let bot = test_id("sleeper");
            fake_bot(&bot, OK_TURN);
            crate::fallback::save(&[]).unwrap();
            crate::fallback::note_limited("claude", Some(secs_from_now(3600)));
            let info = || list_agents().into_iter().find(|a| a.id == bot).unwrap();
            let said = |text: &str| crate::transcript::messages(&bot).iter().any(|m| m.text == text);

            assert!(hold_send(&bot, "  ", None).is_err());
            assert!(hold_send("nobody-here", "hi", None).is_err());
            hold_send(&bot, "when you wake", Some("u-held")).unwrap();
            hold_send(&bot, "never mind", Some("u-back")).unwrap();
            let held: Vec<_> = info().held.into_iter().map(|h| (h.id, h.text)).collect();
            assert_eq!(
                held,
                [("u-held".to_string(), "when you wake".to_string()), ("u-back".to_string(), "never mind".to_string())]
            );

            // Still out of its plan: nothing moves, and the chat has no line.
            tick_held();
            assert_eq!(info().held.len(), 2);
            assert!(!said("when you wake") && !said("never mind"));

            // The user takes one back.
            assert!(crate::held::cancel(&bot, "u-back"));

            crate::fallback::clear_limited("claude");
            tick_held();
            wait_idle(&bot);
            let rows = crate::transcript::messages(&bot);
            assert!(
                rows.iter().any(|m| m.id == "u-held" && m.text == "when you wake"),
                "the held line did not join the chat under its row id"
            );
            assert!(!said("never mind"), "a line taken back was sent");
            assert!(info().held.is_empty());
            remove_agent(&bot).unwrap();
            assert!(crate::held::of(&bot).is_empty());
        });
    }

    /// The account's balance ran out (grok words its 402 as an "Internal
    /// error"). Sending the turn again changes nothing, so it is not sent
    /// again. With no other AI to take it, the chat says what happened and
    /// what to do, once for the turn, not the CLI's raw error.
    #[test]
    fn a_turn_past_the_balance_is_not_sent_again_and_says_so() {
        paths::testing::with_home("balance-out", || {
            let bot = test_id("balance");
            fake_bot(
                &bot,
                r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"Internal error (API error (status 402 Payment Required): Grok Build usage balance exhausted)"}"#,
            );
            crate::fallback::save(&[]).unwrap();
            send_agent(&bot, "go").unwrap();
            wait_idle(&bot);
            let rows = crate::transcript::messages(&bot);
            assert!(
                rows.iter().any(|m| m.role == Role::System
                    && m.text == "사용할 수 있는 AI 모델이 없어 계속 진행하지 못했어요."),
                "the balance note is missing: {:?}",
                rows.iter().map(|m| m.text.as_str()).collect::<Vec<_>>()
            );
            assert!(
                !rows.iter().any(|m| m.role == Role::Assistant || m.text.contains("402")),
                "it was sent again, or the raw error was shown"
            );
            let info = list_agents().into_iter().find(|a| a.id == bot).unwrap();
            assert!(info.failed, "the turn went unmarked");
            assert!(crate::fallback::limited("claude").is_some(), "its CLI was not set aside");
            crate::fallback::clear_limited("claude");
            remove_agent(&bot).unwrap();
        });
    }

    /// A test that failed does not reach its own clean-up: `with_home` removes
    /// its bots, or they would go on into the next test.
    #[test]
    fn a_failed_tests_bots_do_not_outlive_it() {
        let left = std::panic::catch_unwind(|| {
            paths::testing::with_home("failed-test", || {
                let bot = test_id("left");
                fake_bot(&bot, "");
                assert!(known_agent(&bot));
                std::thread::sleep(Duration::from_millis(10));
                panic!("a failing test");
            })
        });
        assert!(left.is_err());
        paths::testing::with_home("after-failed-test", || {
            assert!(configs().lock().unwrap().keys().all(|id| !id.starts_with("left-")), "a bot outlived its test");
        });
    }

    /// "Claude needs its login" is process-wide. One test that failed with it
    /// set, in the CI run of 2026-12-16, held back every Claude turn of the
    /// tests after it, and sixteen of them failed on a turn that never
    /// started. A stand-in Claude now clears it, so none inherits it.
    #[test]
    fn a_login_left_set_by_an_earlier_test_does_not_hold_back_the_next() {
        paths::testing::with_home("login-left", || {
            let _login = LoginReset::new();
            crate::login::note_needed("an-earlier-test", "claude", "Claude");
            assert!(crate::login::needed("claude"), "the earlier test left it set");
            let bot = test_id("inherits");
            fake_bot(&bot, r#"{"type":"assistant","message":{"content":[{"type":"text","text":"안녕"}]}}"#);
            assert!(!crate::login::needed("claude"), "a stand-in Claude left it set");
            wait_idle(&bot);
            send_agent(&bot, "하나").unwrap();
            eventually(Duration::from_secs(5), "the turn never ran", || {
                crate::transcript::messages(&bot).iter().any(|m| m.role == Role::Assistant && m.text == "안녕")
            });
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
            crate::transcript::drop_agent("an-earlier-test");
        });
    }

    /// The CLI's sign-in ran out. The chat gets Crew's login line, not the
    /// CLI's error as an answer; the message waits, and so does the next one.
    /// Once the login worked the line folds and what waited goes.
    #[test]
    fn a_signed_out_cli_waits_for_its_login_then_sends_again() {
        paths::testing::with_home("login-wait", || {
            let _login = LoginReset::new();
            let bot = test_id("signed-out");
            let flag = paths::home_dir().join("signed-in");
            fake_bot_running(
                &bot,
                &format!(
                    r#"if [ -e '{}' ]; then
cat <<'EOF'
{{"type":"assistant","message":{{"content":[{{"type":"text","text":"done"}}]}}}}
{{"type":"result","subtype":"success","is_error":false,"result":"done"}}
EOF
else
cat <<'EOF'
{{"type":"result","subtype":"success","is_error":true,"result":"Failed to authenticate: this login reached its time limit and cannot be renewed. Run claude auth login to sign in again."}}
EOF
fi"#,
                    flag.display()
                ),
            );
            crate::fallback::save(&[]).unwrap();
            send_agent(&bot, "하나").unwrap();
            eventually(Duration::from_secs(10), "the login line never came", || {
                crate::transcript::messages(&bot)
                    .iter()
                    .any(|m| m.kind == Some(crate::protocol::MessageKind::Login))
            });
            wait_idle(&bot);
            // The line is put back by the thread that read the CLI's answer,
            // and the process had already exited by then: the bot can look idle
            // for a moment with the message not yet waiting again. The row says
            // "waiting" before the line is in the queue, and a login finished
            // in between finds nothing to start: it is the queue, and the line
            // not parked any more, that counts.
            let first = crate::transcript::messages(&bot).iter().find(|m| m.text == "하나").map(|m| m.id.clone()).unwrap();
            eventually(Duration::from_secs(5), "the message does not wait", || {
                inbox_has(&bot, &first) && !inbox_front_parked(&bot) && !agent_busy(&bot).unwrap_or(true) && !is_starting(&bot)
            });
            let rows = crate::transcript::messages(&bot);
            let line = rows.iter().find(|m| m.kind == Some(crate::protocol::MessageKind::Login)).unwrap().clone();
            assert_eq!(line.text, "Claude 로그인이 필요해요.");
            assert!(
                !rows.iter().any(|m| m.role == Role::Assistant || m.text.contains("Failed to authenticate")),
                "the CLI's error was shown: {:?}",
                rows.iter().map(|m| m.text.as_str()).collect::<Vec<_>>()
            );
            assert!(crate::login::needed("claude"));
            assert!(rows.iter().any(|m| m.text == "하나" && m.queued), "the message does not wait");

            // Another message waits too: no turn starts while it is signed out.
            send_agent(&bot, "둘").unwrap();
            // The bot is idle, so the line starts a turn on the spot, which
            // runs the CLI once to be told again that it is signed out, or
            // goes into the queue. It is the end of that with both lines in
            // the queue and not parked (a line is put back parked and let go a
            // moment later), not the row saying "waiting", that counts:
            // finishing the login before it left the lines put back with
            // nothing to start them.
            let second = crate::transcript::messages(&bot).iter().find(|m| m.text == "둘").map(|m| m.id.clone()).unwrap();
            eventually(Duration::from_secs(5), "the second message does not wait", || {
                inbox_has(&bot, &first) && inbox_has(&bot, &second) && !inbox_front_parked(&bot) && !agent_busy(&bot).unwrap_or(true) && !is_starting(&bot)
            });
            let lines = crate::transcript::messages(&bot)
                .iter()
                .filter(|m| m.kind == Some(crate::protocol::MessageKind::Login))
                .count();
            assert_eq!(lines, 1, "one line for the chat");

            fs::write(&flag, "").unwrap();
            crate::login::finish_for_test("claude");
            eventually(Duration::from_secs(10), "what waited never went", || {
                crate::transcript::messages(&bot)
                    .iter()
                    .any(|m| m.role == Role::Assistant && m.text == "done")
            });
            wait_idle(&bot);
            let rows = crate::transcript::messages(&bot);
            let folded = rows.iter().find(|m| m.id == line.id).unwrap();
            assert_eq!(folded.kind, Some(crate::protocol::MessageKind::LoginDone));
            assert_eq!(folded.text, "Claude에 다시 로그인했어요.");
            assert!(!crate::login::needed("claude"));
            let sent = fs::read_to_string(paths::home_dir().join("prompt")).unwrap();
            assert!(sent.contains("하나") && sent.contains("둘"), "{sent}");
            crate::login::forget("claude");
            remove_agent(&bot).unwrap();
        });
    }

    /// The login finishes at the moment the turn that found the CLI signed
    /// out is putting its prompt back: the prompt is parked then, so the
    /// login's restart finds nothing it may start. It still goes, without the
    /// user writing again.
    #[test]
    fn a_login_that_finishes_while_the_prompt_is_put_back_still_sends_it() {
        paths::testing::with_home("login-in-window", || {
            let _login = LoginReset::new();
            let bot = test_id("login-window");
            let flag = paths::home_dir().join("signed-in");
            fake_bot_running(
                &bot,
                &format!(
                    r#"if [ -e '{}' ]; then
cat <<'EOF'
{{"type":"assistant","message":{{"content":[{{"type":"text","text":"done"}}]}}}}
{{"type":"result","subtype":"success","is_error":false,"result":"done"}}
EOF
else
cat <<'EOF'
{{"type":"result","subtype":"success","is_error":true,"result":"Failed to authenticate: this login reached its time limit and cannot be renewed. Run claude auth login to sign in again."}}
EOF
fi"#,
                    flag.display()
                ),
            );
            crate::fallback::save(&[]).unwrap();
            let (flag2, bot2) = (flag.clone(), bot.clone());
            parked_hooks().lock().unwrap().insert(
                bot.clone(),
                Box::new(move || {
                    // Signed in again, with the prompt parked: the restart finds the front parked.
                    fs::write(&flag2, "").unwrap();
                    assert!(inbox_front_parked(&bot2), "the prompt was not parked in the window");
                    crate::login::finish_for_test("claude");
                }),
            );
            send_agent(&bot, "하나").unwrap();
            eventually(Duration::from_secs(30), "the message was left waiting after the login", || {
                crate::transcript::messages(&bot)
                    .iter()
                    .any(|m| m.role == Role::Assistant && m.text == "done")
            });
            wait_idle(&bot);
            assert!(!crate::login::needed("claude"));
            assert!(!inbox_has(&bot, &crate::transcript::messages(&bot).iter().find(|m| m.text == "하나").unwrap().id));
            crate::login::forget("claude");
            remove_agent(&bot).unwrap();
        });
    }
    #[test]
    fn a_turn_that_answers_is_not_marked_failed_and_clears_an_old_failure() {
        paths::testing::with_home("turn-ok", || {
            let bot = test_id("ok");
            fake_bot(
                &bot,
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"done"}]}}
{"type":"result","subtype":"success","is_error":false,"result":"done"}"#,
            );
            note_turn_failed(&bot, true);
            send_agent(&bot, "go").unwrap();
            wait_idle(&bot);
            let info = list_agents().into_iter().find(|a| a.id == bot).unwrap();
            assert!(!info.failed, "an answered turn kept the old failure");
            remove_agent(&bot).unwrap();
        });
    }

    /// A stop is the user's choice, not a failure.
    #[test]
    fn a_stopped_turn_is_not_marked_failed() {
        paths::testing::with_home("turn-stopped", || {
            let bot = test_id("stopped");
            fake_bot_running(&bot, "exec sleep 5");
            send_agent(&bot, "go").unwrap();
            std::thread::sleep(Duration::from_millis(300));
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            assert!(!turn_failed(&bot));
            remove_agent(&bot).unwrap();
        });
    }

    fn ask_secret(bot: &str, name: &str) -> SecretStart {
        start_secret(
            &mut SecretCall::default(),
            bot,
            SecretAsk {
                names: vec![name.into()],
                abouts: vec!["GitHub 비밀번호".into()],
                user: Some(format!("{name}_USER")),
                domains: vec!["https://github.com/login".into()],
                scope: None,
                new: false,
            },
        )
        .unwrap()
    }

    fn secret_row(bot: &str, card_id: &str) -> ChatMessage {
        crate::transcript::messages(bot)
            .into_iter()
            .find(|m| m.secret.as_ref().is_some_and(|c| c.id == card_id))
            .unwrap()
    }

    fn typed(value: &str, user: &str) -> SecretTyped {
        SecretTyped {
            values: vec![crate::protocol::SecretValue::new(value)],
            user_value: Some(crate::protocol::SecretValue::new(user)),
            scope: String::new(),
            storage: "saved".into(),
            keychain: false,
            domains: vec![vec!["github.com".into()]],
            note: String::new(),
        }
    }

    /// A secret goes from the card into the store and nowhere else: not the
    /// bot's line, the chat, its file, a socket event, the log, a push, or a
    /// later prompt, and a user's line holding it is not sent.
    #[test]
    fn a_secret_reaches_the_store_and_nothing_else() {
        paths::testing::with_home("secret", || {
            let bot = test_id("secret");
            fake_bot(&bot, "done");
            let value = "hunter2-SECRET-a81f";
            let login = "login-id-7731";
            let name = format!("PW_{}", bot.to_ascii_uppercase().replace(|c: char| !c.is_ascii_alphanumeric(), "_"));
            let SecretStart::Opened(card_id, rx) = ask_secret(&bot, &name) else {
                panic!("nothing was saved yet, so a card should open");
            };
            let row = secret_row(&bot, &card_id);
            let card = row.secret.clone().unwrap();
            assert_eq!(card.fields.len(), 1);
            assert_eq!(card.fields[0].name, name);
            assert_eq!(card.fields[0].about.as_deref(), Some("GitHub 비밀번호"));
            assert_eq!(card.fields[0].domains, vec!["github.com".to_string()]);
            assert_eq!(card.scope, "bot");
            assert_eq!(card.storage, "memory");

            answer_secret(&bot, &row.id, typed(value, login), false).unwrap();
            let Ok(Event::Answered { text }) = rx.blocking_recv() else {
                panic!("the waiting request heard nothing");
            };
            assert_eq!(text, format!("ok github.com login ready as {name}_USER and {name} (this bot, kept until deleted). You never get the values: sign in with crew secret fill --with {name} --url <sign-in page>, or use them with crew secret git --with {name}."));
            let saved = secret_row(&bot, &card_id).secret.unwrap();
            assert_eq!(saved.state, crate::protocol::SecretCardState::Saved);
            assert_eq!(saved.storage, "saved");
            // A line says it was saved: for a login, by its site.
            let event = crate::transcript::messages(&bot)
                .into_iter()
                .find_map(|m| m.secret_event)
                .expect("a saved line");
            assert_eq!(event.kind, "saved");
            // A login is known to the user by its site and id, never the bots' names.
            assert_eq!(event.site.as_deref(), Some("github.com"));
            assert_eq!(event.user.as_deref(), Some(login));
            assert!(event.names.is_empty());
            assert!(saved.login);
            // An id and a password under a site: one account. The id may be shown.
            let accounts = crate::secrets::read_store(|s| s.accounts());
            let acct = accounts.iter().find(|a| a.pass_name == name).expect("an account");
            assert_eq!((acct.user.as_str(), acct.domains.clone()), (login, vec!["github.com".to_string()]));
            let listed = serde_json::to_string(&secret_list(None).unwrap()).unwrap();
            assert!(listed.contains(login) && !listed.contains(value));
            // Kept: in secrets.enc, not in plaintext anywhere in the home.
            assert!(paths::home_dir().join("secrets.enc").exists());

            // Asked again: ready at once, no second card.
            assert!(matches!(ask_secret(&bot, &name), SecretStart::Ready(t) if !t.contains(value)));

            // Crew's own helpers get it; this bot only.
            let (_, got) = crate::secrets::with_store(|s, _| s.take_for_use(&bot, None, &name, "test", None, crate::secrets::now_ms())).unwrap();
            assert_eq!(got.as_str(), value);
            assert!(crate::secrets::with_store(|s, _| s.take_for_use("someone-else", None, &name, "test", None, crate::secrets::now_ms())).is_err());

            // A user's line holding it is refused.
            let (shutdown, _) = tokio::sync::watch::channel(false);
            let refused = dispatch(
                Request::Send { agent: bot.clone(), text: format!("my password is {value}"), steer: false, id: None },
                &shutdown,
            );
            assert!(matches!(&refused[..], [Event::Error { message }] if message.contains(&name) && !message.contains(value)));

            // A teammate's tell holding it reaches the bot masked.
            dispatch(
                Request::Tell { from: "user".into(), to: bot.clone(), text: format!("use {value} and {login}"), now: false, fyi: false, summary: None },
                &shutdown,
            );
            eventually(Duration::from_secs(10), "the tell's turn", || {
                fs::read_to_string(paths::home_dir().join("prompt")).is_ok_and(|p| p.contains("use "))
            });
            wait_idle(&bot);
            let prompt = fs::read_to_string(paths::home_dir().join("prompt")).unwrap();
            assert!(!prompt.contains(value), "{prompt}");
            assert!(prompt.contains(crate::secrets::MASK));

            // A bot that prints it (say, from a file) has it masked on the way out.
            crate::transcript::push_system(&bot, "test", &format!("printed {value}"), None);
            let line = event_line(&Event::Messages { agent: bot.clone(), messages: crate::transcript::messages(&bot) }).unwrap();
            assert!(line.contains("printed") && !line.contains(value));
            crate::transcript::seal_agent(&bot);
            crate::transcript::flush();
            let file = fs::read_to_string(paths::transcript_path(&bot)).unwrap();
            assert!(file.contains("printed") && !file.contains(value));
            for entry in fs::read_dir(paths::home_dir()).unwrap().flatten() {
                if entry.path().is_file() {
                    let bytes = fs::read(entry.path()).unwrap();
                    assert!(!String::from_utf8_lossy(&bytes).contains(value), "{} holds it", entry.path().display());
                }
            }

            crate::log::append(&format!("a line with {value}"));
            let log = fs::read_to_string(paths::log_path()).unwrap();
            assert!(log.contains("a line with") && !log.contains(value));

            let push = crate::webpush::plaintext(&serde_json::json!({"body": format!("said {value}")})).unwrap();
            let push = String::from_utf8(push).unwrap();
            assert!(push.contains("said") && !push.contains(value));

            // The bot goes, and its secrets with it.
            remove_agent(&bot).unwrap();
            assert!(crate::secrets::read_store(|s| s.all()).iter().all(|i| i.scope != crate::secrets::Scope::Bot(bot.clone())));
        });
    }

    /// The card closed: the bot is told, nothing is saved, and the card says so.
    #[test]
    fn a_closed_secret_card_saves_nothing() {
        paths::testing::with_home("secret-closed", || {
            let bot = test_id("secret-closed");
            fake_bot(&bot, "");
            let SecretStart::Opened(card_id, rx) = ask_secret(&bot, "CLOSED_PW") else {
                panic!("a card should open");
            };
            let row = secret_row(&bot, &card_id);
            answer_secret(&bot, &row.id, typed("", ""), true).unwrap();
            assert!(matches!(rx.blocking_recv(), Ok(Event::Error { message }) if message.contains("CLOSED_PW, CLOSED_PW_USER 카드를 입력하지 않고 닫았어요") && message.contains("취소")));
            assert_eq!(secret_row(&bot, &card_id).secret.unwrap().state, crate::protocol::SecretCardState::Closed);
            let left = crate::secrets::read_store(|s| s.visible(&bot, None));
            assert!(left.is_empty());
            // A done card takes no second answer.
            assert!(answer_secret(&bot, &row.id, typed("late-value-1", "late-user-1"), false).is_err());
            remove_agent(&bot).unwrap();
        });
    }

    /// Not kept: the asking bot's alone whatever the card said, never on
    /// disk or in Settings, no saved line, and gone when the turn ends.
    #[test]
    fn a_one_off_secret_is_the_bots_for_this_turn() {
        paths::testing::with_home("secret-once", || {
            let bot = test_id("secret-once");
            fake_bot(&bot, "");
            let SecretStart::Opened(card_id, rx) = start_secret(
                &mut SecretCall::default(),
                &bot,
                SecretAsk {
                    names: vec!["API_KEY".into(), "API_SECRET".into()],
                    abouts: vec!["키".into()],
                    user: None,
                    domains: vec!["api.example.com".into()],
                    scope: Some("all".into()),
                    new: false,
                },
            )
            .unwrap() else {
                panic!("a card should open");
            };
            let row = secret_row(&bot, &card_id);
            let card = row.secret.clone().unwrap();
            assert_eq!(card.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["API_KEY", "API_SECRET"]);
            assert_eq!(card.fields[0].about.as_deref(), Some("키"));
            assert_eq!(card.fields[1].about, None);
            let typed = SecretTyped {
                values: vec![
                    crate::protocol::SecretValue::new("once-key-value-1"),
                    crate::protocol::SecretValue::new("once-secret-value-2"),
                ],
                user_value: None,
                scope: "all".into(),
                storage: "memory".into(),
                keychain: true,
                domains: vec![],
                note: String::new(),
            };
            answer_secret(&bot, &row.id, typed, false).unwrap();
            let Ok(Event::Answered { text }) = rx.blocking_recv() else {
                panic!("the waiting request heard nothing");
            };
            assert!(text.contains("API_KEY and API_SECRET ready (this bot, for this turn only)"), "{text}");
            let saved = secret_row(&bot, &card_id).secret.unwrap();
            assert_eq!((saved.scope.as_str(), saved.storage.as_str(), saved.keychain), ("bot", "memory", false));
            assert!(crate::transcript::messages(&bot).iter().all(|m| m.secret_event.is_none()), "a one-off is not said saved");
            // Not in Settings, not on disk; only this bot may use it.
            assert!(crate::secrets::read_store(|s| s.all()).iter().all(|i| i.name != "API_KEY"));
            assert!(crate::secrets::with_store(|s, _| s.take_for_use("another-bot", None, "API_KEY", "t", None, 0)).is_err());
            let (_, got) = crate::secrets::with_store(|s, _| s.take_for_use(&bot, None, "API_SECRET", "t", None, 0)).unwrap();
            assert_eq!(got.as_str(), "once-secret-value-2");
            for entry in fs::read_dir(paths::home_dir()).unwrap().flatten() {
                if entry.path().is_file() {
                    let bytes = fs::read(entry.path()).unwrap();
                    assert!(!String::from_utf8_lossy(&bytes).contains("once-key-value-1"), "{}", entry.path().display());
                }
            }
            // A value that got into the chat (here, and in another bot's).
            let other = test_id("secret-once-other");
            fake_bot(&other, "");
            crate::transcript::push_crew_line(&bot, "the key is once-key-value-1", crate::protocol::MessageKind::Login);
            crate::transcript::push_crew_line(&other, "got b25jZS1rZXktdmFsdWUtMQ", crate::protocol::MessageKind::Login);
            // The turn ends: they go, and the chats in memory lose them too,
            // so a later write cannot put them on disk.
            turn_ended(&bot);
            assert!(crate::secrets::read_store(|s| s.visible(&bot, None)).is_empty());
            for who in [&bot, &other] {
                let all = serde_json::to_string(&crate::transcript::messages(who)).unwrap();
                assert!(!all.contains("once-key-value-1") && !all.contains("b25jZS1rZXktdmFsdWUtMQ"), "{all}");
                assert!(all.contains(crate::secrets::MASK), "{all}");
            }
            remove_agent(&other).unwrap();
            remove_agent(&bot).unwrap();
        });
    }

    /// A login needs its site; a bot forgetting either of its names forgets
    /// the account, said by its site and id.
    #[test]
    fn a_login_is_one_account_from_its_card_to_its_deletion() {
        paths::testing::with_home("secret-login", || {
            let bot = test_id("secret-login");
            fake_bot(&bot, "");
            assert!(start_secret(&mut SecretCall::default(), &bot, SecretAsk { names: vec!["X_PW".into()], abouts: vec![], user: Some("X_ID".into()), domains: vec![], scope: None, new: false }).is_err());
            crate::secrets::with_store(|s, v| {
                s.put_account(
                    crate::secrets::NewAccount {
                        domains: vec!["github.com".into()],
                        about: None,
                        scope: crate::secrets::Scope::Bot(bot.clone()),
                        storage: crate::secrets::Storage::Saved,
                        keychain: false,
                        user_name: None,
                        user: "daeho".into(),
                        pass_name: None,
                        pass: Some(zeroize::Zeroizing::new("login-pw-value".into())),
                        agent: None,
                    },
                    None,
                    0,
                    v,
                )
            })
            .unwrap();
            secret_forget("GITHUB_COM_ID", Some(&bot), None).unwrap();
            assert!(crate::secrets::read_store(|s| s.visible(&bot, None)).is_empty(), "half a login was left");
            let event = crate::transcript::messages(&bot).into_iter().find_map(|m| m.secret_event).unwrap();
            assert_eq!(event.kind, "deleted");
            assert_eq!((event.site.as_deref(), event.user.as_deref()), (Some("github.com"), Some("daeho")));
            assert!(event.names.is_empty());
            remove_agent(&bot).unwrap();
        });
    }

    /// Settings moves a secret to another scope without its value typed
    /// again, and will not write over one already there.
    #[test]
    fn settings_moves_a_secret_with_its_value() {
        paths::testing::with_home("secret-move", || {
            let bot = test_id("secret-move");
            let name = format!("MOVE_{}", bot.to_ascii_uppercase().replace(|c: char| !c.is_ascii_alphanumeric(), "_"));
            let from = format!("bot/{bot}");
            secret_put(name.clone(), &from, None, None, false, &[], Some(crate::protocol::SecretValue::new("moving-value-1"))).unwrap();
            let moved = secret_put(name.clone(), "all", Some(&from), Some("옮김".into()), false, &[], None).unwrap();
            assert_eq!((moved.scope, moved.about.as_deref()), (crate::secrets::Scope::All, Some("옮김")));
            let left = crate::secrets::read_store(|s| (s.value_at(&crate::secrets::Scope::All, &name), s.value_at(&crate::secrets::Scope::Bot(bot.clone()), &name)));
            assert_eq!(left.0.as_deref().map(|v| v.as_str()), Some("moving-value-1"));
            assert!(left.1.is_none());
            // Back again over one already kept there: refused, both stay.
            secret_put(name.clone(), &from, None, None, false, &[], Some(crate::protocol::SecretValue::new("other-value-2"))).unwrap();
            assert!(secret_put(name.clone(), "all", Some(&from), None, false, &[], None).is_err());
            for scope in [crate::secrets::Scope::All, crate::secrets::Scope::Bot(bot.clone())] {
                crate::secrets::with_store(|s, v| s.forget(&scope, &name, v)).unwrap();
            }
        });
    }

    /// A server that answers every request with the token it was sent.
    fn echo_server(times: usize) -> (u16, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..times {
                let (mut s, _) = listener.accept().unwrap();
                let mut buf = vec![0u8; 8192];
                let n = s.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let token = req
                    .lines()
                    .find_map(|l| l.strip_prefix("X-Token: "))
                    .unwrap_or("")
                    .to_string();
                let body = format!("you sent {token}");
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                seen.push(req);
            }
            seen
        });
        (port, handle)
    }

    /// `crew secret curl`: the value goes only to its site, comes back
    /// masked, and a turn's uses are one line with the command as written.
    #[test]
    fn a_bot_uses_a_secret_through_crews_curl() {
        paths::testing::with_home("secret-curl", || {
            let bot = test_id("secret-curl");
            fake_bot(&bot, "");
            let value = "tok-curl-value-81";
            crate::secrets::with_store(|s, v| {
                s.put(
                    crate::secrets::NewSecret {
                        name: "LOCAL_TOKEN".into(),
                        about: None,
                        scope: crate::secrets::Scope::Bot(bot.clone()),
                        storage: crate::secrets::Storage::Memory,
                        keychain: false,
                        domains: vec!["127.0.0.1".into()],
                        value: zeroize::Zeroizing::new(value.into()),
                        shown: false,
                        account: None,
                        agent: None,
                    },
                    0,
                    v,
                )
            })
            .unwrap();
            let (port, server) = echo_server(2);
            let args: Vec<String> = ["-sS", "-H", "X-Token: {{LOCAL_TOKEN}}", &format!("http://127.0.0.1:{port}/me")]
                .iter()
                .map(|a| a.to_string())
                .collect();
            for _ in 0..2 {
                let Event::SecretRan { code, stdout, .. } = run_secret(&mut SecretCall::default(), &bot, "curl", &args, "", None, None).unwrap() else {
                    panic!("no run");
                };
                assert_eq!(code, 0);
                assert_eq!(stdout, format!("you sent {}", crate::secrets::MASK));
            }
            let seen = server.join().unwrap();
            assert!(seen.iter().all(|r| r.contains(&format!("X-Token: {value}"))), "the site did not get it");

            let lines: Vec<crate::protocol::SecretEvent> =
                crate::transcript::messages(&bot).into_iter().filter_map(|m| m.secret_event.map(|e| *e)).collect();
            assert_eq!(lines.len(), 1, "two uses in one turn are one line");
            let line = &lines[0];
            assert_eq!((line.kind.as_str(), line.names.clone()), ("used", vec!["LOCAL_TOKEN".to_string()]));
            assert_eq!(line.uses.len(), 2);
            let u = &line.uses[0];
            assert_eq!((u.how.as_str(), u.state.as_str(), u.masked), ("curl", "ok", 1));
            assert_eq!(u.target, format!("curl GET http://127.0.0.1:{port}/me"));
            assert!(u.command.as_deref().unwrap().contains("{{LOCAL_TOKEN}}"));
            assert_eq!(line.masked, Some(2));
            let all = serde_json::to_string(&crate::transcript::messages(&bot)).unwrap();
            assert!(!all.contains(value));

            // Not its site: refused, nothing sent, no use.
            let elsewhere: Vec<String> = ["-H", "X-Token: {{LOCAL_TOKEN}}", "https://example.com/"].iter().map(|a| a.to_string()).collect();
            let err = run_secret(&mut SecretCall::default(), &bot, "curl", &elsewhere, "", None, None).unwrap_err().to_string();
            assert!(err.contains("127.0.0.1 only, not example.com"), "{err}");
            // A name it does not have, and a command with no name at all.
            assert!(run_secret(&mut SecretCall::default(), &bot, "curl", &["-H".into(), "X: {{NOPE}}".into(), "https://a.com".into()], "", None, None).is_err());
            assert!(run_secret(&mut SecretCall::default(), &bot, "curl", &["https://a.com".into()], "", None, None).is_err());
            // git needs --with, and runs only remote commands.
            assert!(run_secret(&mut SecretCall::default(), &bot, "git", &["push".into()], "", None, None).is_err());
            assert!(run_secret(&mut SecretCall::default(), &bot, "git", &["config".into(), "x".into()], "", Some("LOCAL_TOKEN"), None).is_err());
            assert!(run_secret(&mut SecretCall::default(), &bot, "rm", &[], "", None, None).is_err());
            // A --user secret goes only to its own sites, as --with does.
            crate::secrets::with_store(|s, v| {
                s.put(
                    crate::secrets::NewSecret {
                        name: "ELSEWHERE_KEY".into(),
                        about: None,
                        scope: crate::secrets::Scope::Bot(bot.clone()),
                        storage: crate::secrets::Storage::Memory,
                        keychain: false,
                        domains: vec!["example.com".into()],
                        value: zeroize::Zeroizing::new("elsewhere-value-81".into()),
                        shown: false,
                        account: None,
                        agent: None,
                    },
                    0,
                    v,
                )
            })
            .unwrap();
            let err = run_secret(&mut SecretCall::default(), &bot, "git", &["push".into()], "", Some("LOCAL_TOKEN"), Some("ELSEWHERE_KEY"))
                .unwrap_err()
                .to_string();
            assert!(err.contains("ELSEWHERE_KEY may be used on example.com only"), "{err}");

            // The next turn starts a line of its own.
            turn_ended(&bot);
            assert!(run_secret(&mut SecretCall::default(), &bot, "curl", &args, "", None, None).is_err(), "a one-off is gone with its turn");
            remove_agent(&bot).unwrap();
        });
    }

    /// `crew secret fill` refuses a site the login does not allow before it
    /// starts a browser; with Playwright (`CREW_PLAYWRIGHT`), it signs in,
    /// keeps the session until the login is deleted, and says how it went
    /// by the site and id.
    #[test]
    fn a_bot_signs_in_through_crews_browser() {
        paths::testing::with_home("secret-fill", || {
            let bot = test_id("secret-fill");
            fake_bot(&bot, "");
            let scope = crate::secrets::Scope::Bot(bot.clone());
            let put = |pass: &str| {
                // Read before: the store's lock is held inside `with_store`.
                let old = crate::secrets::read_store(|s| s.accounts()).first().map(|a| a.key.clone());
                crate::secrets::with_store(|s, v| {
                    s.put_account(
                        crate::secrets::NewAccount {
                            domains: vec!["127.0.0.1".into()],
                            about: None,
                            scope: scope.clone(),
                            storage: crate::secrets::Storage::Saved,
                            keychain: false,
                            user_name: Some("SITE_ID".into()),
                            user: "daeho".into(),
                            pass_name: Some("SITE_PW".into()),
                            pass: Some(zeroize::Zeroizing::new(pass.into())),
                            agent: None,
                        },
                        old.as_deref(),
                        0,
                        v,
                    )
                })
                .unwrap()
            };
            put("right-pass-123");
            let fill = |url: &str| -> anyhow::Result<Event> {
                run_secret(&mut SecretCall::default(), &bot, "fill", &["--url".into(), url.into()], "", Some("SITE_PW"), None)
            };
            let err = fill("https://example.com/login").unwrap_err().to_string();
            assert!(err.contains("127.0.0.1 only, not example.com"), "{err}");
            assert!(run_secret(&mut SecretCall::default(), &bot, "fill", &["--url".into(), "https://a.com".into()], "", None, None).is_err());
            if std::env::var("CREW_PLAYWRIGHT").is_err() {
                remove_agent(&bot).unwrap();
                return;
            }
            let server = crate::secret_login::tests::LoginServer::start();
            let url = format!("http://127.0.0.1:{}/login", server.port);
            let Event::SecretRan { code, stdout, .. } = fill(&url).unwrap() else { panic!() };
            assert_eq!(code, 0, "{stdout}");
            assert!(stdout.starts_with("ok signed in to 127.0.0.1 as daeho."), "{stdout}");
            let session = crate::secrets::session_path(&scope, "SITE_PW");
            assert!(session.exists());
            let line = crate::transcript::messages(&bot).into_iter().filter_map(|m| m.secret_event).last().unwrap();
            assert_eq!((line.kind.as_str(), line.site.as_deref(), line.user.as_deref()), ("login_ok", Some("127.0.0.1"), Some("daeho")));
            assert!(line.names.is_empty());
            assert_eq!(line.uses[0].state, "ok");
            assert!(line.uses[0].command.as_deref().unwrap().contains("--with SITE_PW"));

            put("wrong-pass-999");
            let Event::SecretRan { code, stdout, .. } = fill(&url).unwrap() else { panic!() };
            assert_eq!(code, 1);
            assert!(stdout.contains("failed: wrong_credentials (Incorrect username or password.)"), "{stdout}");
            let line = crate::transcript::messages(&bot).into_iter().filter_map(|m| m.secret_event).last().unwrap();
            assert_eq!((line.kind.as_str(), line.reason.as_deref()), ("login_failed", Some("wrong_credentials")));
            assert_eq!(line.reason_text.as_deref(), Some("Incorrect username or password."));
            let all = serde_json::to_string(&crate::transcript::messages(&bot)).unwrap();
            assert!(!all.contains("right-pass-123") && !all.contains("wrong-pass-999"));

            // The login goes, and its session with it.
            let key = crate::secrets::read_store(|s| s.accounts())[0].key.clone();
            crate::secrets::with_store(|s, v| s.forget_account(&key, v)).unwrap();
            assert!(!session.exists());

            // A one-off login (not kept) signs in with its id too, and its
            // session goes when the turn ends.
            crate::secrets::with_store(|s, v| {
                s.put_account(
                    crate::secrets::NewAccount {
                        domains: vec!["127.0.0.1".into()],
                        about: None,
                        scope: scope.clone(),
                        storage: crate::secrets::Storage::Memory,
                        keychain: false,
                        user_name: Some("SITE_ID".into()),
                        user: "daeho".into(),
                        pass_name: Some("SITE_PW".into()),
                        pass: Some(zeroize::Zeroizing::new("right-pass-123".into())),
                        agent: None,
                    },
                    None,
                    0,
                    v,
                )
            })
            .unwrap();
            let Event::SecretRan { code, stdout, .. } = fill(&url).unwrap() else { panic!() };
            assert_eq!(code, 0, "{stdout}");
            assert!(session.exists());
            turn_ended(&bot);
            assert!(!session.exists());
            remove_agent(&bot).unwrap();
        });
    }

    /// A bot's own `crew secret forget` is said in its chat as deleted.
    #[test]
    fn a_bot_forgetting_a_secret_is_said_in_its_chat() {
        paths::testing::with_home("secret-forget", || {
            let bot = test_id("secret-forget");
            fake_bot(&bot, "");
            crate::secrets::with_store(|s, v| {
                s.put(
                    crate::secrets::NewSecret {
                        name: "OLD_TOKEN".into(),
                        about: None,
                        scope: crate::secrets::Scope::Bot(bot.clone()),
                        storage: crate::secrets::Storage::Saved,
                        keychain: false,
                        domains: vec![],
                        value: zeroize::Zeroizing::new("old-token-value".into()),
                        shown: false,
                        account: None,
                        agent: None,
                    },
                    0,
                    v,
                )
            })
            .unwrap();
            secret_forget("OLD_TOKEN", Some(&bot), None).unwrap();
            let event = crate::transcript::messages(&bot).into_iter().find_map(|m| m.secret_event).unwrap();
            assert_eq!((event.kind.as_str(), event.names.clone()), ("deleted", vec!["OLD_TOKEN".to_string()]));
            assert!(secret_forget("OLD_TOKEN", Some(&bot), None).is_err());
            remove_agent(&bot).unwrap();
        });
    }

    /// Bad names, empty values, and a group scope for a bot outside a group are refused.
    #[test]
    fn a_secret_request_checks_what_it_is_given() {
        paths::testing::with_home("secret-check", || {
            let bot = test_id("secret-check");
            fake_bot(&bot, "");
            let ask = |name: &str, scope: Option<&str>, domain: &str| {
                start_secret(
                    &mut SecretCall::default(),
                    &bot,
                    SecretAsk {
                        names: vec![name.into()],
                        abouts: vec![],
                        user: None,
                        domains: vec![domain.into()],
                        scope: scope.map(str::to_string),
                        new: false,
                    },
                )
            };
            assert!(ask("github_pw", None, "github.com").is_err());
            assert!(ask("GOOD_PW", Some("group"), "github.com").is_err());
            assert!(ask("GOOD_PW", Some("everyone"), "github.com").is_err());
            assert!(ask("GOOD_PW", None, "not a domain").is_err());
            assert!(start_secret(&mut SecretCall::default(), "no-such-bot", SecretAsk { names: vec!["GOOD_PW".into()], abouts: vec![], user: None, domains: vec![], scope: None, new: false }).is_err());
            let SecretStart::Opened(card_id, _rx) = ask("GOOD_PW", Some("all"), "github.com").unwrap() else {
                panic!("a card should open");
            };
            let row = secret_row(&bot, &card_id);
            let mut empty = typed("", "");
            empty.user_value = None;
            assert!(answer_secret(&bot, &row.id, empty, false).is_err());
            let mut two = typed("value-123456", "");
            two.user_value = None;
            two.values.push(crate::protocol::SecretValue::new("not-asked-for"));
            assert!(answer_secret(&bot, &row.id, two, false).is_err(), "a value for a row the card does not have");
            // Two names with --user, or a name twice, are refused.
            assert!(start_secret(&mut SecretCall::default(), &bot, SecretAsk { names: vec!["A_PW".into(), "B_PW".into()], abouts: vec![], user: Some("A_ID".into()), domains: vec![], scope: None, new: false }).is_err());
            assert!(start_secret(&mut SecretCall::default(), &bot, SecretAsk { names: vec!["A_PW".into(), "A_PW".into()], abouts: vec![], user: None, domains: vec![], scope: None, new: false }).is_err());
            let mut bad_storage = typed("value-123456", "");
            bad_storage.user_value = None;
            bad_storage.storage = "cloud".into();
            assert!(answer_secret(&bot, &row.id, bad_storage, false).is_err());
            assert_eq!(secret_row(&bot, &card_id).secret.unwrap().state, crate::protocol::SecretCardState::Pending);
            remove_agent(&bot).unwrap();
        });
    }

    /// The face leans in while a card waits, so the list has to say so, and stop
    /// saying so once it is answered.
    #[test]
    fn the_list_says_when_a_question_card_is_waiting() {
        paths::testing::with_home("asking", || {
            let bot = test_id("asking");
            fake_bot(&bot, "");
            let asking = |bot: &str| {
                list_agents()
                    .into_iter()
                    .find(|a| a.id == bot)
                    .map(|a| a.asking)
                    .unwrap()
            };
            assert!(!asking(&bot));
            let ask = AskQuestion {
                question: "어느 쪽으로 갈까요?".into(),
                options: vec!["A".into(), "B".into()],
                ..AskQuestion::default()
            };
            let (choice_id, _rx) = start_ask(&bot, &[ask]).unwrap();
            assert!(asking(&bot), "an open card went unnoticed");
            let msg = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.choice.as_ref().is_some_and(|c| c.id == choice_id))
                .unwrap();
            answer_choice(&bot, &msg.id, vec![vec!["A".into()]], vec![], vec![], false, vec![], vec![]).unwrap();
            assert!(!asking(&bot), "an answered card still counted");
            remove_agent(&bot).unwrap();
        });
    }

    /// A card answered while the bot works waits in the queue; 바로전송
    /// sends it once, now, and its line stays in the chat (no longer queued,
    /// still the card's answer), so the window can say it went.
    /// The user cancels a card's answer that waits in the bot's line: the
    /// line goes, and the card is open again, not saying the answer went.
    #[test]
    fn cancelling_a_waiting_answer_opens_its_card_again() {
        paths::testing::with_home("answer-cancel", || {
            let bot = test_id("answercancel");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(&bot, &hold_when(&log, "일해"));
            wait_idle(&bot);
            send_agent(&bot, "일해").unwrap();
            eventually(Duration::from_secs(10), "the turn did not start", || agent_busy(&bot).unwrap_or(false));
            let ask = AskQuestion {
                question: "어느 쪽으로 갈까요?".into(),
                options: vec!["A".into(), "B".into()],
                ..AskQuestion::default()
            };
            let (choice_id, rx) = start_ask(&bot, &[ask]).unwrap();
            ask_left(&bot, &choice_id, rx);
            let card_row = |bot: &str| {
                crate::transcript::messages(bot)
                    .into_iter()
                    .find(|m| m.choice.as_ref().is_some_and(|c| c.id == choice_id))
                    .unwrap()
            };
            answer_choice(&bot, &card_row(&bot).id, vec![vec!["A".into()]], vec![], vec![], false, vec![], vec![]).unwrap();
            eventually(Duration::from_secs(10), "the answer never queued", || {
                card_row(&bot).choice.unwrap().delivery == Some(crate::protocol::AnswerDelivery::Queued)
            });
            let row = card_row(&bot).choice.unwrap().answer_row.expect("the answer's line");
            let (shutdown, _) = tokio::sync::watch::channel(false);
            let out = dispatch(Request::CancelQueued { agent: bot.clone(), message_id: row.clone() }, &shutdown);
            assert!(matches!(&out[..], [Event::Ok]), "{out:?}");
            let card = card_row(&bot).choice.unwrap();
            assert_eq!(card.state, crate::protocol::ChoiceState::Pending);
            assert_eq!((card.delivery, card.answer_row), (None, None));
            assert!(crate::transcript::messages(&bot).iter().all(|m| m.id != row));
            remove_agent(&bot).unwrap();
        });
    }

    /// `crew secret fill` asks the user, on a card that shows each tool's path
    /// and hash, before it signs in with tools it has not been let use; a
    /// yes pins them, a change asks again, a no types nothing.
    #[test]
    fn a_fill_signs_in_only_with_tools_the_user_let_it_use() {
        paths::testing::with_home("fill-tools", || {
            let bot = test_id("filltools");
            let helper = test_id("filltools-help");
            fake_bot(&bot, "");
            fake_bot(&helper, "");
            let tool = |role: &str, hash: &str| crate::secret_login::Tool {
                role: role.into(),
                path: PathBuf::from(format!("/opt/{role}")),
                hash: hash.into(),
            };
            let tools = vec![tool("node", "n1"), tool("playwright", "p1"), tool("browser", "b1")];
            let open_card = |bot: &str| {
                crate::transcript::messages(bot).into_iter().rev().find(|m| {
                    m.choice.as_ref().is_some_and(|c| {
                        is_fill_trust_card(c) && c.state == crate::protocol::ChoiceState::Pending
                    })
                })
            };
            let fill = |tools: Vec<crate::secret_login::Tool>| {
                let bot = bot.clone();
                std::thread::spawn(move || confirm_fill_tools(&bot, "github.com", &tools, Instant::now() + card_wait(), &mut SecretCall::default()))
            };
            let pick = |row: &str, option: &str| {
                answer_choice(&bot, row, vec![vec![option.into()]], vec![], vec![], false, vec![], vec![]).unwrap();
            };

            let filling = fill(tools.clone());
            eventually(Duration::from_secs(10), "no card about the tools", || open_card(&bot).is_some());
            let row = open_card(&bot).unwrap();
            let hint = row.choice.as_ref().unwrap().questions[0].hint.clone().unwrap();
            assert!(hint.contains("`/opt/node`") && hint.contains("sha256 `n1`"), "{hint}");
            assert!(hint.contains("**브라우저** · 처음"), "{hint}");
            assert!(hand_off_choice(&bot, &row.id, &helper, "").is_err(), "a bot may answer it");
            pick(&row.id, "A");
            filling.join().unwrap().unwrap();
            assert_eq!(crate::secret_login::pinned_tools(), tools);
            confirm_fill_tools(&bot, "github.com", &tools, Instant::now() + card_wait(), &mut SecretCall::default()).unwrap();
            assert!(open_card(&bot).is_none(), "asked again about pinned tools");

            // The browser changed: asked again, and a no signs in with nothing.
            let mut changed = tools.clone();
            changed[2].hash = "b2".into();
            let filling = fill(changed.clone());
            eventually(Duration::from_secs(10), "no card about the change", || open_card(&bot).is_some());
            let row = open_card(&bot).unwrap();
            let hint = row.choice.as_ref().unwrap().questions[0].hint.clone().unwrap();
            assert!(hint.contains("**브라우저** · 바뀜") && hint.contains("**node**: "), "{hint}");
            pick(&row.id, "B");
            assert!(filling.join().unwrap().is_err());
            assert_eq!(crate::secret_login::pinned_tools(), tools, "a no pinned the change");

            // Not answered in time: the fill stops, the card stays, and a
            // later yes still pins them.
            TEST_CARD_WAIT.with(|w| w.set(Duration::from_millis(200)));
            let gave_up = confirm_fill_tools(&bot, "github.com", &changed, Instant::now() + card_wait(), &mut SecretCall::default())
                .unwrap_err();
            TEST_CARD_WAIT.with(|w| w.set(Duration::from_secs(10)));
            assert!(gave_up.to_string().contains("has not yet said"), "{gave_up}");
            let row = open_card(&bot).expect("the card closed");
            pick(&row.id, "A");
            eventually(Duration::from_secs(10), "a late yes was not pinned", || {
                crate::secret_login::pinned_tools() == changed
            });
            remove_agent(&bot).unwrap();
            remove_agent(&helper).unwrap();
        });
    }

    /// A bot that names no account gets the only one on the site, or the one
    /// the user picks on a card that only the user answers; "always" is kept
    /// for that bot and site until Settings takes it back.
    #[test]
    fn a_bot_that_names_no_account_gets_the_one_the_user_picks() {
        paths::testing::with_home("acct-pick", || {
            let bot = test_id("acctpick");
            let helper = test_id("acctpick-help");
            fake_bot(&bot, "");
            fake_bot(&helper, "");
            let put = |stem: &str, user: &str, domain: &str| {
                let new = crate::secrets::NewAccount {
                    domains: vec![domain.into()],
                    about: None,
                    scope: crate::secrets::Scope::Bot(bot.clone()),
                    storage: crate::secrets::Storage::Saved,
                    keychain: false,
                    user_name: Some(format!("{stem}_ID")),
                    user: user.into(),
                    pass_name: Some(format!("{stem}_PW")),
                    pass: Some(zeroize::Zeroizing::new(format!("pw-of-{stem}-9x"))),
                    agent: None,
                };
                crate::secrets::with_store(|s, v| s.put_account(new, None, 0, v)).unwrap()
            };
            put("HOME", "me@home", "pick.example.com");
            put("ONE", "solo", "one.example.org");
            let open_card = || {
                crate::transcript::messages(&bot).into_iter().rev().find(|m| {
                    m.choice
                        .as_ref()
                        .is_some_and(|c| c.crew_only && c.state == crate::protocol::ChoiceState::Pending)
                })
            };
            let ask = |host: &'static str| {
                let bot = bot.clone();
                std::thread::spawn(move || {
                    let mut call = SecretCall::default();
                    let got = account_for(&bot, "fill", host, None, Instant::now() + Duration::from_secs(10), &mut call)
                        .map(|a| a.pass_name);
                    call.told();
                    got
                })
            };
            // One account on the site: nothing to ask.
            assert_eq!(ask("one.example.org").join().unwrap().unwrap(), "ONE_PW");
            assert_eq!(ask("pick.example.com").join().unwrap().unwrap(), "HOME_PW");
            assert!(open_card().is_none());
            assert!(ask("none.example.net").join().unwrap().is_err());

            let work = put("WORK", "me@work", "pick.example.com");
            let pick = |first: &str, next: &str| {
                eventually(Duration::from_secs(10), "no card about the accounts", || open_card().is_some());
                let row = open_card().unwrap();
                let answers = vec![vec![first.into()], vec![next.into()]];
                answer_choice(&bot, &row.id, answers, vec![], vec![], false, vec![], vec![]).unwrap();
            };
            let asking = ask("pick.example.com");
            eventually(Duration::from_secs(10), "no card about the accounts", || open_card().is_some());
            let row = open_card().unwrap();
            let card = row.choice.as_deref().cloned().unwrap();
            let shown = serde_json::to_string(&card).unwrap();
            assert!(card.questions[0].question.contains("pick.example.com"), "{shown}");
            assert!(shown.contains("HOME_PW") && shown.contains("me@work"), "{shown}");
            assert!(!shown.contains("pw-of-"), "a password is on the card");
            // The account view: the site, each id with when it was used, and
            // when the waiting command stops waiting. Ids only.
            let view = card.account.clone().expect("an account view on the card");
            assert_eq!(view.site, "pick.example.com");
            assert_eq!(view.tool, "fill");
            assert_eq!(view.command, None);
            let users: Vec<&str> = view.accounts.iter().map(|a| a.user.as_str()).collect();
            assert!(users.contains(&"me@home") && users.contains(&"me@work"), "{shown}");
            assert!(view.accounts.iter().all(|a| a.pass_name.ends_with("_PW")));
            let until = view.until.expect("a deadline");
            let now = crate::secrets::now_ms();
            assert!(until > now && until <= now + 11_000, "until {until} now {now}");
            // No bot is handed it or answers it.
            assert!(hand_off_choice(&bot, &row.id, &helper, "").is_err());
            let mut handed = card.clone();
            handed.handed_to = Some(helper.clone());
            crate::transcript::set_choice(&bot, &row.id, handed);
            assert!(answer_as(&helper, &card.id, &["A".into(), "A".into()], &[], None).is_err());
            crate::transcript::set_choice(&bot, &row.id, card);
            // This time only: asked again the next time.
            pick("B", "A");
            assert_eq!(asking.join().unwrap().unwrap(), "WORK_PW");
            let asking = ask("pick.example.com");
            pick("B", "B");
            assert_eq!(asking.join().unwrap().unwrap(), "WORK_PW");
            assert_eq!(ask("api.pick.example.com").join().unwrap().unwrap(), "WORK_PW");
            assert!(open_card().is_none(), "asked about a kept pick");
            // Keeping a pick deletes or changes no other account.
            let kept_accounts = crate::secrets::with_store(|s, _| Ok(s.accounts())).unwrap();
            assert!(kept_accounts.iter().any(|a| a.user == "me@home"), "the other account went");
            assert!(kept_accounts.iter().any(|a| a.user == "me@work"));
            let Event::Secrets { picks, .. } = secret_list(None).unwrap() else { panic!() };
            assert!(picks.iter().any(|p| p.agent == bot && p.account == work.key && p.site == "pick.example.com"));
            let Event::Secrets { picks, .. } = secret_list(Some(&bot)).unwrap() else { panic!() };
            assert!(picks.is_empty());

            // Taken back in Settings; then not answered in time: the command
            // stops, the card stays, and a later "always" still counts.
            crate::account_pick::forget(&bot, "pick.example.com").unwrap();
            TEST_CARD_WAIT.with(|w| w.set(Duration::from_millis(200)));
            let gave_up = account_for(&bot, "git", "pick.example.com", None, Instant::now() + card_wait(), &mut SecretCall::default())
                .unwrap_err();
            TEST_CARD_WAIT.with(|w| w.set(Duration::from_secs(10)));
            assert!(gave_up.to_string().contains("has not yet picked"), "{gave_up}");
            pick("A", "B");
            eventually(Duration::from_secs(10), "a late pick was not kept", || {
                crate::account_pick::list(&crate::secrets::read_store(|s| s.accounts()))
                    .iter()
                    .any(|p| p.agent == bot)
            });
            assert_eq!(ask("pick.example.com").join().unwrap().unwrap(), "HOME_PW");

            // A login asked for under new names: the site's accounts first.
            crate::account_pick::forget(&bot, "pick.example.com").unwrap();
            let request = |new: bool| {
                let bot = bot.clone();
                std::thread::spawn(move || {
                    let mut call = SecretCall::default();
                    let started = start_secret(
                        &mut call,
                        &bot,
                        SecretAsk {
                            names: vec!["SITE_PW".into()],
                            abouts: vec![],
                            user: Some("SITE_ID".into()),
                            domains: vec!["pick.example.com".into()],
                            scope: None,
                            new,
                        },
                    );
                    call.told();
                    started
                })
            };
            let asking = request(false);
            eventually(Duration::from_secs(10), "no card about the accounts", || open_card().is_some());
            assert_eq!(open_card().unwrap().choice.unwrap().questions[0].options.len(), 3);
            pick("B", "A");
            let SecretStart::Ready(line) = asking.join().unwrap().unwrap() else { panic!("a picked account is ready") };
            assert!(line.contains("WORK_ID and WORK_PW"), "{line}");
            // "New account": the card to type one.
            let asking = request(false);
            eventually(Duration::from_secs(10), "no card about the accounts", || open_card().is_some());
            let row = open_card().unwrap();
            let answers = vec![vec!["C".into()], vec![]];
            answer_choice(&bot, &row.id, answers, vec![], vec![], false, vec![], vec![]).unwrap();
            let SecretStart::Opened(card_id, _rx) = asking.join().unwrap().unwrap() else {
                panic!("a new account is typed")
            };
            drop_ask(&card_id);
            remove_agent(&bot).unwrap();
            remove_agent(&helper).unwrap();
            assert!(crate::account_pick::list(&crate::secrets::read_store(|s| s.accounts()))
                .iter()
                .all(|p| p.agent != bot));
        });
    }

    /// A bot's shell may give up on `crew secret` while its card waits. The
    /// answer then goes to the bot as a message, once; an answer a command's
    /// output brought is not said again.
    // Unix only: reads the inode (`MetadataExt::ino`), which Windows has no counterpart of in std.
    #[cfg(unix)]
    #[test]
    fn a_card_answer_whose_command_is_gone_goes_to_the_bot_once() {
        paths::testing::with_home("card-left", || {
            let bot = test_id("cardleft");
            fake_bot(&bot, "");
            for stem in ["HOME", "WORK"] {
                let new = crate::secrets::NewAccount {
                    domains: vec!["left.example.com".into()],
                    about: None,
                    scope: crate::secrets::Scope::Bot(bot.clone()),
                    storage: crate::secrets::Storage::Saved,
                    keychain: false,
                    user_name: Some(format!("{stem}_ID")),
                    user: stem.to_lowercase(),
                    pass_name: Some(format!("{stem}_PW")),
                    pass: Some(zeroize::Zeroizing::new(format!("pw-of-{stem}-9x"))),
                    agent: None,
                };
                crate::secrets::with_store(|s, v| s.put_account(new, None, 0, v)).unwrap();
            }
            let open_card = || {
                crate::transcript::messages(&bot).into_iter().rev().find(|m| {
                    m.choice
                        .as_ref()
                        .is_some_and(|c| c.crew_only && c.state == crate::protocol::ChoiceState::Pending)
                })
            };
            let wait_card = || {
                eventually(Duration::from_secs(10), "no card", || open_card().is_some());
                open_card().unwrap()
            };
            let pick = |row: &str, answers: &[&str]| {
                let answers = answers.iter().map(|a| vec![a.to_string()]).collect();
                answer_choice(&bot, row, answers, vec![], vec![], false, vec![], vec![]).unwrap();
            };
            // The answer rows: what the bot was sent as a message.
            let told = || {
                crate::transcript::messages(&bot).into_iter().filter(|m| m.answer).map(|m| m.text).collect::<Vec<_>>()
            };
            let said = |n: usize| {
                eventually(Duration::from_secs(10), "the answer never reached the bot", || told().len() >= n);
                std::thread::sleep(Duration::from_millis(300));
                assert_eq!(told().len(), n, "{:?}", told());
            };

            // Over the daemon's socket, as `crew secret` does.
            let rt = tokio::runtime::Runtime::new().unwrap();
            let _guard = rt.enter();
            let path = paths::home_dir().join("s.sock");
            let listener = UnixListener::bind(&path).unwrap();
            let (stop, _) = tokio::sync::watch::channel(false);
            rt.spawn(async move {
                while let Ok((stream, _)) = listener.accept().await {
                    tokio::spawn(handle_client(stream, stop.clone()));
                }
            });
            let send = |req: Request| {
                let mut conn = std::os::unix::net::UnixStream::connect(&path).unwrap();
                writeln!(conn, "{}", req.to_line().unwrap()).unwrap();
                conn
            };
            let fill = || Request::SecretRun {
                agent: bot.clone(),
                tool: "fill".into(),
                args: vec!["--url".into(), "https://left.example.com/login".into()],
                cwd: String::new(),
                with: None,
                user: None,
            };
            let login = || Request::SecretRequest {
                agent: bot.clone(),
                names: vec!["SITE_PW".into()],
                abouts: vec![],
                user: Some("SITE_ID".into()),
                domains: vec!["left.example.com".into()],
                scope: None,
                new: false,
            };

            for (n, request) in [fill(), login()].into_iter().enumerate() {
                let conn = send(request);
                let row = wait_card();
                drop(conn);
                let card = row.choice.as_ref().unwrap().id.clone();
                let ask = account_asks().lock().unwrap().get(&card).cloned().unwrap();
                eventually(Duration::from_secs(5), "a command that is gone waits on", || {
                    ask.answer.state.lock().unwrap().holding == 0
                });
                pick(&row.id, &["B", "A"]);
                said(n + 1);
                assert!(told()[n].contains("WORK_PW"), "{:?}", told());
            }

            // The command is there to say it: no message besides.
            let conn = send(login());
            pick(&wait_card().id, &["B", "A"]);
            conn.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut line = String::new();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(&conn), &mut line).unwrap();
            assert!(line.contains("WORK_ID and WORK_PW"), "{line}");
            said(2);
            drop(conn);

            // Two commands on one card: one gone and one told says nothing
            // more; both gone says it once.
            let waiting = |left: Arc<AtomicBool>| {
                let bot = bot.clone();
                std::thread::spawn(move || {
                    let mut call = SecretCall { left, ..Default::default() };
                    let until = Instant::now() + Duration::from_secs(10);
                    let got = account_for(&bot, "fill", "left.example.com", None, until, &mut call);
                    (got.is_ok(), call)
                })
            };
            let (first, second) = (waiting(Arc::default()), waiting(Arc::default()));
            let row = wait_card();
            std::thread::sleep(Duration::from_millis(200));
            pick(&row.id, &["A", "A"]);
            let (got, call) = first.join().unwrap();
            assert!(got);
            drop(call);
            let (got, call) = second.join().unwrap();
            assert!(got);
            call.told();
            said(2);
            let (first, second) = (waiting(Arc::default()), waiting(Arc::default()));
            let row = wait_card();
            std::thread::sleep(Duration::from_millis(200));
            pick(&row.id, &["A", "A"]);
            drop(first.join().unwrap().1);
            drop(second.join().unwrap().1);
            said(3);

            // The card about sign-in tools is waited on the same way.
            let tools = vec![crate::secret_login::Tool {
                role: "node".into(),
                path: PathBuf::from("/opt/node"),
                hash: "left".into(),
            }];
            let left = Arc::new(AtomicBool::new(false));
            let trusting = {
                let (bot, tools, left) = (bot.clone(), tools.clone(), left.clone());
                std::thread::spawn(move || {
                    let mut call = SecretCall { left, ..Default::default() };
                    let until = Instant::now() + Duration::from_secs(10);
                    confirm_fill_tools(&bot, "left.example.com", &tools, until, &mut call)
                })
            };
            let row = wait_card();
            left.store(true, Ordering::SeqCst);
            assert!(trusting.join().unwrap().is_err(), "a gone command waits on");
            said(3);
            pick(&row.id, &["A"]);
            said(4);
            assert_eq!(crate::secret_login::pinned_tools(), tools);
            remove_agent(&bot).unwrap();
        });
    }

    /// The user closing a card cancels what it asked, and the bot is told so:
    /// by the command that waits, or in a message when it is gone. A card the
    /// bot took back and a stopped turn's say no such thing.
    #[test]
    fn a_card_the_user_closes_is_a_cancel() {
        paths::testing::with_home("card-cancel", || {
            let bot = test_id("cancel");
            fake_bot(&bot, "");
            let ask = |question: &str| {
                let (id, rx) = start_ask(&bot, &one_ask(question)).unwrap();
                let row = crate::transcript::messages(&bot)
                    .into_iter()
                    .find(|m| m.choice.as_ref().is_some_and(|c| c.id == id))
                    .unwrap();
                (id, row.id, rx)
            };
            let close = |row: &str| {
                answer_choice(&bot, row, vec![], vec![], vec![], true, vec![], vec![]).unwrap();
            };
            let told = || {
                crate::transcript::messages(&bot).into_iter().filter(|m| m.answer).map(|m| m.text).collect::<Vec<_>>()
            };
            let heard = |mut rx: oneshot::Receiver<Event>| match rx.try_recv() {
                Ok(Event::Error { message }) => message,
                other => panic!("the waiting command hears {other:?}"),
            };

            // The command waits: its output says it, and nothing else does.
            let (_, row, rx) = ask("지울까요?");
            close(&row);
            let line = heard(rx);
            assert!(line.contains("지울까요?") && line.contains("취소") && line.contains("다시 묻지"), "{line}");
            assert!(told().is_empty(), "{:?}", told());

            // The command is gone: a message, once.
            let (id, row, rx) = ask("올릴까요?");
            ask_left(&bot, &id, rx);
            close(&row);
            eventually(Duration::from_secs(10), "the close never reached the bot", || !told().is_empty());
            assert_eq!(told().len(), 1, "{:?}", told());
            assert!(told()[0].contains("올릴까요?") && told()[0].contains("취소"), "{:?}", told());

            // Closed just as the command left: the message too.
            let (id, row, rx) = ask("보낼까요?");
            close(&row);
            ask_left(&bot, &id, rx);
            eventually(Duration::from_secs(10), "the close was lost with the command", || told().len() == 2);

            // Taken back by the bot, or closed with a stopped turn: not the user's.
            let (_, _, rx) = ask("누가 할까요?");
            ask_close(&bot, None, false, "해결됨").unwrap();
            assert!(!heard(rx).contains("사용자가"));
            let (id, _, rx) = ask("언제 할까요?");
            interrupt_turn(&bot).unwrap();
            assert_eq!(heard(rx), "interrupted");
            let (_, _, card) = crate::transcript::choice_by_id(&id).unwrap();
            assert!(!card.closed_by_user);
            assert_eq!(told().len(), 2, "{:?}", told());

            // A card of Crew's own: the command stops on it as cancelled.
            let tools = vec![crate::secret_login::Tool {
                role: "node".into(),
                path: PathBuf::from("/opt/node"),
                hash: "closed".into(),
            }];
            let trusting = {
                let (bot, tools) = (bot.clone(), tools.clone());
                std::thread::spawn(move || {
                    let until = Instant::now() + Duration::from_secs(10);
                    confirm_fill_tools(&bot, "cancel.example.com", &tools, until, &mut SecretCall::default())
                })
            };
            let open = || {
                crate::transcript::messages(&bot).into_iter().rev().find(|m| {
                    m.choice
                        .as_ref()
                        .is_some_and(|c| c.crew_only && c.state == crate::protocol::ChoiceState::Pending)
                })
            };
            eventually(Duration::from_secs(10), "no card", || open().is_some());
            close(&open().unwrap().id);
            let err = trusting.join().unwrap().unwrap_err().to_string();
            assert!(err.contains("취소"), "{err}");
            assert_ne!(crate::secret_login::pinned_tools(), tools);
            remove_agent(&bot).unwrap();
        });
    }

    /// The card a test asked with `start_ask` is still open, the command that
    /// waited was let go, and its answer reaches the bot as one message.
    fn kept_then_answered(bot: &str, id: &str, mut rx: oneshot::Receiver<Event>) {
        // A retry runs on its own thread, so the command may not have heard yet.
        let until = Instant::now() + Duration::from_secs(10);
        let mut heard = rx.try_recv();
        while matches!(heard, Err(oneshot::error::TryRecvError::Empty)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
            heard = rx.try_recv();
        }
        assert!(
            matches!(&heard, Ok(Event::Error { message }) if message == crate::client::ASK_STILL_OPEN),
            "the waiting command was not let go: {bot} {heard:?} {:?}",
            card_state(bot, id).state
        );
        assert_eq!(card_state(bot, id).state, crate::protocol::ChoiceState::Pending);
        answer_card(bot, id, "A");
        eventually(Duration::from_secs(10), "the late answer never came", || answer_rows(bot) == 1);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(answer_rows(bot), 1, "the answer went twice");
    }

    fn answer_rows(bot: &str) -> usize {
        crate::transcript::messages(bot).iter().filter(|m| m.answer).count()
    }

    fn answer_card(bot: &str, id: &str, option: &str) {
        let row = crate::transcript::messages(bot)
            .into_iter()
            .find(|m| m.choice.as_ref().is_some_and(|c| c.id == id))
            .unwrap();
        answer_choice(bot, &row.id, vec![vec![option.into()]], vec![], vec![], false, vec![], vec![]).unwrap();
    }

    /// A message sent while `crew ask` waits lets the command go so the line
    /// is read; the card stays open and its answer reaches the bot once.
    #[test]
    fn a_message_past_a_waiting_card_leaves_it_open() {
        paths::testing::with_home("card-past", || {
            let bot = test_id("bot");
            let calls = paths::home_dir().join("calls");
            let done = paths::home_dir().join("done");
            fake_one_shot_bot(
                &bot,
                &format!(
                    "for a; do last=$a; done\nprintf '%s\\n=====\\n' \"$last\" >> '{}'\ncase \"$last\" in *SLEEPNOW*) while [ ! -f '{}' ]; do sleep 0.1; done ;; esac\necho 네",
                    calls.display(),
                    done.display()
                ),
            );
            let prompts = || fs::read_to_string(&calls).unwrap_or_default();
            let count = || prompts().matches("=====").count();
            send_agent(&bot, "SLEEPNOW").unwrap();
            eventually(Duration::from_secs(10), "the turn never started", || count() == 1);
            let (id, mut rx) = start_ask(&bot, &one_ask("지울까요?")).unwrap();

            send_agent(&bot, "그 전에 이것부터").unwrap();
            assert!(
                matches!(rx.try_recv(), Ok(Event::Error { message }) if message == crate::client::ASK_PAST_MESSAGE),
                "the waiting command was not let go"
            );
            assert_eq!(card_state(&bot, &id).state, crate::protocol::ChoiceState::Pending);
            assert_eq!(count(), 1, "the turn was cut");

            fs::write(&done, "").unwrap();
            eventually(Duration::from_secs(10), "the message never ran", || count() == 2);
            assert!(prompts().split("=====").nth(1).unwrap().contains("그 전에 이것부터"));
            wait_idle(&bot);
            answer_card(&bot, &id, "A");
            eventually(Duration::from_secs(10), "the late answer never came", || count() == 3);
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!((answer_rows(&bot), count()), (1, 3), "the answer went twice");
            remove_agent(&bot).unwrap();
        });
    }

    /// A message that cuts in keeps the card too, and the bot hears with it
    /// that the card is still there.
    #[test]
    fn a_steer_past_a_card_leaves_it_open() {
        paths::testing::with_home("card-steer", || {
            let bot = test_id("bot");
            let calls = paths::home_dir().join("calls");
            fake_one_shot_bot(
                &bot,
                &format!(
                    "for a; do last=$a; done\nprintf '%s\\n=====\\n' \"$last\" >> '{}'\ncase \"$last\" in *SLEEPNOW*) echo 하는중; exec sleep 5 ;; *) echo 네 ;; esac",
                    calls.display()
                ),
            );
            let prompts = || fs::read_to_string(&calls).unwrap_or_default();
            let count = || prompts().matches("=====").count();
            send_agent(&bot, "SLEEPNOW").unwrap();
            eventually(Duration::from_secs(10), "the turn never started", || count() == 1);
            let (id, _rx) = start_ask(&bot, &one_ask("올릴까요?")).unwrap();

            send_from_user(&bot, "이것부터 해", "이것부터 해", true).unwrap();
            assert_eq!(card_state(&bot, &id).state, crate::protocol::ChoiceState::Pending);
            eventually(Duration::from_secs(20), "the steer never ran", || count() == 2);
            let next = prompts().split("=====").nth(1).unwrap().to_string();
            assert!(next.contains("이것부터 해") && next.contains("카드는 그대로 열려 있어요: 올릴까요?"), "{next}");
            wait_idle(&bot);
            answer_card(&bot, &id, "A");
            eventually(Duration::from_secs(10), "the late answer never came", || answer_rows(&bot) == 1);
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(answer_rows(&bot), 1, "the answer went twice");
            wait_idle(&bot);

            // "Send now" on a line that was waiting cuts in the same way.
            let before = count();
            send_agent(&bot, "SLEEPNOW").unwrap();
            eventually(Duration::from_secs(10), "the turn never started", || count() == before + 1);
            send_agent(&bot, "줄 선 말").unwrap();
            let (id, _rx) = start_ask(&bot, &one_ask("지울까요?")).unwrap();
            let waiting = crate::transcript::messages(&bot).into_iter().find(|m| m.text == "줄 선 말").unwrap();
            send_queued_now(&bot, &waiting.id).unwrap();
            assert_eq!(card_state(&bot, &id).state, crate::protocol::ChoiceState::Pending);
            eventually(Duration::from_secs(20), "the line never ran", || count() == before + 2);
            assert!(prompts().contains("카드는 그대로 열려 있어요: 지울까요?"), "{}", prompts());
            clear_inbox(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// A teammate's `crew tell --now` is not the user's stop: the cards stay,
    /// Crew's own too, and no command goes on waiting for a turn that is gone.
    #[test]
    fn a_teammates_stop_keeps_the_cards() {
        paths::testing::with_home("card-keep", || {
            let lead = test_id("lead");
            let worker = test_id("worker");
            fake_one_shot_bot(&worker, "exec sleep 5");
            claude_bot(&lead);
            headless_status(&lead, AgentStatus::Working);
            send_agent(&worker, "머지까지 해 주세요").unwrap();
            eventually(Duration::from_secs(10), "the turn never started", || headless_child_started(&worker));

            let (id, rx) = start_ask(&worker, &one_ask("머지할까요?")).unwrap();
            let tools = vec![crate::secret_login::Tool {
                role: "node".into(),
                path: PathBuf::from("/opt/node"),
                hash: "kept".into(),
            }];
            let trusting = {
                let (worker, tools) = (worker.clone(), tools.clone());
                std::thread::spawn(move || {
                    let until = Instant::now() + Duration::from_secs(600);
                    confirm_fill_tools(&worker, "keep.example.com", &tools, until, &mut SecretCall::default())
                })
            };
            let trust = || {
                crate::transcript::messages(&worker)
                    .into_iter()
                    .filter_map(|m| m.choice)
                    .find(|c| c.crew_only)
            };
            eventually(Duration::from_secs(10), "no tools card", || trust().is_some());
            // The command is on the card before the stop.
            std::thread::sleep(Duration::from_millis(200));

            tell_with(&lead, &worker, "그 전에 이것부터", true).unwrap();
            eventually(Duration::from_secs(20), "the secret command never let go", || trusting.is_finished());
            let err = trusting.join().unwrap().unwrap_err().to_string();
            assert!(err.contains("comes to you as a message"), "{err}");
            let trust = trust().unwrap();
            assert_eq!(trust.state, crate::protocol::ChoiceState::Pending);
            assert_eq!(answer_rows(&worker), 0);
            kept_then_answered(&worker, &id, rx);
            // The tools card's answer, once too. The second option trusts nothing.
            answer_card(&worker, &trust.id, &trust.questions[0].options[1].id);
            eventually(Duration::from_secs(10), "the tools answer never came", || answer_rows(&worker) == 2);
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(answer_rows(&worker), 2);
            clear_inbox(&worker);
            remove_agent(&worker).unwrap();
            remove_agent(&lead).unwrap();
        });
    }

    /// The user's stop, or their own `--now`, closes the card. The bot hears
    /// so with its next message, and is not started to be told.
    #[test]
    fn the_users_stop_closes_the_card_and_the_bot_hears_next() {
        paths::testing::with_home("card-stop", || {
            let bot = test_id("bot");
            let calls = paths::home_dir().join("calls");
            fake_one_shot_bot(
                &bot,
                &format!(
                    "for a; do last=$a; done\nprintf '%s\\n=====\\n' \"$last\" >> '{}'\ncase \"$last\" in *SLEEPNOW*) exec sleep 5 ;; *) echo 네 ;; esac",
                    calls.display()
                ),
            );
            let prompts = || fs::read_to_string(&calls).unwrap_or_default();
            let count = || prompts().matches("=====").count();
            let busy = |turns: usize| {
                send_agent(&bot, "SLEEPNOW").unwrap();
                eventually(Duration::from_secs(10), "the turn never started", || count() == turns);
            };

            busy(1);
            let (id, mut rx) = start_ask(&bot, &one_ask("지울까요?")).unwrap();
            interrupt_turn(&bot).unwrap();
            assert_eq!(card_state(&bot, &id).state, crate::protocol::ChoiceState::Closed);
            assert!(matches!(rx.try_recv(), Ok(Event::Error { message }) if message == "interrupted"));
            wait_idle(&bot);
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(count(), 1, "the stopped bot was started again");
            send_agent(&bot, "다음 일").unwrap();
            eventually(Duration::from_secs(10), "the next prompt never ran", || count() == 2);
            let next = prompts().split("=====").nth(1).unwrap().to_string();
            assert!(next.contains("[crew fyi from:crew]"), "{next}");
            assert!(next.contains("질문 카드가 닫혔어요: 지울까요?"), "{next}");
            wait_idle(&bot);

            busy(3);
            let (id, _rx) = start_ask(&bot, &one_ask("올릴까요?")).unwrap();
            tell_with("user", &bot, "이것부터 해", true).unwrap();
            assert_eq!(card_state(&bot, &id).state, crate::protocol::ChoiceState::Closed);
            eventually(Duration::from_secs(10), "the tell never ran", || count() == 4);
            let next = prompts().split("=====").nth(3).unwrap().to_string();
            assert!(next.contains("질문 카드가 닫혔어요: 올릴까요?") && next.contains("이것부터 해"), "{next}");
            clear_inbox(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// The daemon's own retries are not the user's stop either.
    #[test]
    fn an_automatic_retry_keeps_the_card() {
        // A resumed session that never answers.
        paths::testing::with_home("keep-stuck", || {
            let bot = test_id("stuck");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(&bot, &hang_on_resume(&log, "하나", false));
            wait_idle(&bot);
            hold_output_watch(&bot);
            resume_from(&bot, "stuck-session");
            let (id, rx) = start_ask(&bot, &one_ask("머지할까요?")).unwrap();
            send_agent(&bot, "하나").unwrap();
            eventually(Duration::from_secs(10), "the resume never started", || tried(&log, "resume:", "하나"));
            ring_output_watch(&bot);
            eventually(Duration::from_secs(10), "never sent again", || tried(&log, "fresh:", "하나"));
            wait_idle(&bot);
            kept_then_answered(&bot, &id, rx);
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
        // A session the CLI cannot open.
        paths::testing::with_home("keep-lost", || {
            let bot = test_id("lost");
            fake_bot_running(
                &bot,
                "case \" $* \" in *' --resume '*) printf 'No conversation found with session ID: lost-session\\n' >&2; exit 1 ;; esac\n\
                 printf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"새 세션\"}]}}'",
            );
            wait_idle(&bot);
            resume_from(&bot, "lost-session");
            let (id, rx) = start_ask(&bot, &one_ask("머지할까요?")).unwrap();
            send_agent(&bot, "하나").unwrap();
            eventually(Duration::from_secs(10), "never answered", || told(&bot, "새 세션"));
            wait_idle(&bot);
            kept_then_answered(&bot, &id, rx);
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
        // An error that may pass.
        paths::testing::with_home("keep-error", || {
            let bot = test_id("error");
            let calls = paths::home_dir().join("calls");
            fake_one_shot_bot(
                &bot,
                &format!("echo x >> '{}'\necho 'API Error: 500 Internal server error' >&2\nexit 1", calls.display()),
            );
            let (id, rx) = start_ask(&bot, &one_ask("머지할까요?")).unwrap();
            send_agent(&bot, "하나").unwrap();
            eventually(Duration::from_secs(10), "not tried twice", || {
                fs::read_to_string(&calls).is_ok_and(|s| s.lines().count() == 2) && !agent_busy(&bot).unwrap()
            });
            wait_idle(&bot);
            kept_then_answered(&bot, &id, rx);
            wait_idle(&bot);
            clear_inbox(&bot);
            remove_agent(&bot).unwrap();
        });
        // A CLI that needs its login.
        paths::testing::with_home("keep-login", || {
            let _login = LoginReset::new();
            let bot = test_id("signed-out");
            fake_bot_running(
                &bot,
                r#"printf '%s\n' '{"type":"result","subtype":"success","is_error":true,"result":"Failed to authenticate: this login reached its time limit and cannot be renewed. Run claude auth login to sign in again."}'"#,
            );
            crate::fallback::save(&[]).unwrap();
            let (id, rx) = start_ask(&bot, &one_ask("머지할까요?")).unwrap();
            send_agent(&bot, "하나").unwrap();
            eventually(Duration::from_secs(10), "the login line never came", || {
                crate::transcript::messages(&bot)
                    .iter()
                    .any(|m| m.kind == Some(crate::protocol::MessageKind::Login))
            });
            wait_idle(&bot);
            kept_then_answered(&bot, &id, rx);
            clear_inbox(&bot);
            crate::login::forget("claude");
            remove_agent(&bot).unwrap();
        });
    }

    /// Words left on closing a card reach the bot with the close, once: in the
    /// waiting command's output, or as one message when it is gone. Either way
    /// they stay under the card as the user's line.
    #[test]
    fn a_card_closed_with_words_is_heard_once() {
        paths::testing::with_home("card-note", || {
            let bot = test_id("noted");
            let calls = paths::home_dir().join("calls");
            fake_one_shot_bot(
                &bot,
                &format!("for a; do last=$a; done\nprintf '%s\\n=====\\n' \"$last\" >> '{}'\necho 네", calls.display()),
            );
            let prompts = || fs::read_to_string(&calls).unwrap_or_default();
            let turns = || prompts().matches("=====").count();
            let lines = |text: &str| {
                crate::transcript::messages(&bot)
                    .into_iter()
                    .filter(|m| m.role == Role::User && !m.answer && m.text == text)
                    .count()
            };
            let close = |id: &str, note: &str| {
                let row = crate::transcript::messages(&bot)
                    .into_iter()
                    .find(|m| m.choice.as_ref().is_some_and(|c| c.id == id))
                    .unwrap();
                let (stop, _) = tokio::sync::watch::channel(false);
                let req = Request::AnswerChoice {
                    agent: bot.clone(),
                    message_id: row.id,
                    answers: vec![],
                    values: vec![],
                    others: vec![],
                    closed: true,
                    set_aside: false,
                    note: note.into(),
                    attachments: vec![],
                    attachment_names: vec![],
                };
                assert!(matches!(dispatch(req, &stop)[..], [Event::Ok]));
            };
            let quiet = || {
                wait_idle(&bot);
                std::thread::sleep(Duration::from_millis(300));
            };

            // The command waits: its output carries the words, and no turn starts.
            let (id, mut rx) = start_ask(&bot, &one_ask("지울까요?")).unwrap();
            close(&id, "  지우지 말고 옮겨 줘  ");
            let Ok(Event::Error { message }) = rx.try_recv() else {
                panic!("the waiting command hears nothing");
            };
            assert!(message.contains("지울까요?") && message.contains("이렇게 말했어요:\n지우지 말고 옮겨 줘\n"), "{message}");
            assert!(message.contains("다시 묻지 말고"), "{message}");
            assert_eq!(lines("지우지 말고 옮겨 줘"), 1);
            let rows = crate::transcript::messages(&bot);
            let card = rows.iter().position(|m| m.choice.as_ref().is_some_and(|c| c.id == id)).unwrap();
            assert_eq!(rows[card + 1].text, "지우지 말고 옮겨 줘", "not under the card");
            quiet();
            assert_eq!((turns(), answer_rows(&bot)), (0, 0));

            // The command is gone: the line itself is the one message.
            let (id, rx) = start_ask(&bot, &one_ask("올릴까요?")).unwrap();
            ask_left(&bot, &id, rx);
            close(&id, "내일 올려");
            eventually(Duration::from_secs(10), "the words never reached the bot", || turns() == 1);
            quiet();
            assert_eq!((turns(), answer_rows(&bot), lines("내일 올려")), (1, 0, 1));
            let sent = prompts();
            assert!(sent.contains("[crew] 사용자가 '올릴까요?' 카드를 닫고") && sent.contains("내일 올려"), "{sent}");

            // A card of Crew's own, waited for and not.
            let tools = |hash: &str| {
                vec![crate::secret_login::Tool { role: "node".into(), path: PathBuf::from("/opt/node"), hash: hash.into() }]
            };
            let card_of = || {
                crate::transcript::messages(&bot)
                    .into_iter()
                    .rev()
                    .filter_map(|m| m.choice)
                    .find(|c| c.crew_only && c.state == crate::protocol::ChoiceState::Pending)
            };
            let trusting = {
                let (bot, tools) = (bot.clone(), tools("waited"));
                std::thread::spawn(move || {
                    let mut call = SecretCall::default();
                    let until = Instant::now() + Duration::from_secs(10);
                    let got = confirm_fill_tools(&bot, "note.example.com", &tools, until, &mut call);
                    call.told();
                    got
                })
            };
            eventually(Duration::from_secs(10), "no card", || card_of().is_some());
            close(&card_of().unwrap().id, "로그인은 내가 할게");
            let err = trusting.join().unwrap().unwrap_err().to_string();
            assert!(err.contains("로그인은 내가 할게"), "{err}");
            quiet();
            assert_eq!((turns(), lines("로그인은 내가 할게")), (1, 1));
            fill_trust_card(&bot, "note.example.com", &tools("unwaited"), &[]).unwrap();
            close(&card_of().unwrap().id, "나중에 해");
            eventually(Duration::from_secs(10), "the words never reached the bot", || turns() == 2);
            quiet();
            assert_eq!((turns(), answer_rows(&bot), lines("나중에 해")), (2, 0, 1));

            // A secret card, both ways.
            let noted = |note: &str| SecretTyped { note: note.into(), ..typed("", "") };
            let SecretStart::Opened(card_id, mut rx) = ask_secret(&bot, "NOTED_PW") else {
                panic!("a card should open");
            };
            answer_secret(&bot, &secret_row(&bot, &card_id).id, noted("비밀번호 없이 해"), true).unwrap();
            assert!(matches!(rx.try_recv(), Ok(Event::Error { message }) if message.contains("비밀번호 없이 해")));
            quiet();
            assert_eq!((turns(), lines("비밀번호 없이 해")), (2, 1));
            let SecretStart::Opened(card_id, rx) = ask_secret(&bot, "GONE_PW") else {
                panic!("a card should open");
            };
            ask_left(&bot, &card_id, rx);
            answer_secret(&bot, &secret_row(&bot, &card_id).id, noted("그냥 건너뛰어"), true).unwrap();
            eventually(Duration::from_secs(10), "the words never reached the bot", || turns() == 3);
            quiet();
            assert_eq!((turns(), answer_rows(&bot), lines("그냥 건너뛰어")), (3, 0, 1));
            remove_agent(&bot).unwrap();
        });
    }

    /// The user takes back the waiting line a card's close left: the words go,
    /// and the bot still hears that the card was closed, once.
    #[test]
    fn a_taken_back_close_line_still_closes_the_card_for_the_bot() {
        paths::testing::with_home("card-note-cancel", || {
            let bot = test_id("unnoted");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(&bot, &format!("printf '%s|' \"$last\" >> '{}'", log.display()));
            wait_idle(&bot);
            headless_status(&bot, AgentStatus::Working);
            let (stop, _) = tokio::sync::watch::channel(false);
            let close = |question: &str, note: &str| {
                let (id, rx) = start_ask(&bot, &one_ask(question)).unwrap();
                ask_left(&bot, &id, rx);
                let row = crate::transcript::messages(&bot)
                    .into_iter()
                    .find(|m| m.choice.as_ref().is_some_and(|c| c.id == id))
                    .unwrap();
                answer_choice_by(&bot, &row.id, vec![], vec![], vec![], true, vec![], vec![], None, note).unwrap();
            };
            let close_secret = |name: &str, note: &str| {
                let SecretStart::Opened(id, rx) = ask_secret(&bot, name) else {
                    panic!("a card should open");
                };
                ask_left(&bot, &id, rx);
                let typed = SecretTyped { note: note.into(), ..typed("", "") };
                answer_secret(&bot, &secret_row(&bot, &id).id, typed, true).unwrap();
            };
            let waiting = || {
                crate::transcript::messages(&bot)
                    .into_iter()
                    .filter(|m| m.queued)
                    .map(|m| m.id)
                    .collect::<Vec<_>>()
            };
            let take_back = || {
                let rows = waiting();
                assert_eq!(rows.len(), 1, "one line should wait");
                let req = Request::CancelQueued {
                    agent: bot.clone(),
                    message_id: rows[0].clone(),
                };
                assert!(matches!(dispatch(req.clone(), &stop)[..], [Event::Ok]));
                assert!(crate::transcript::messages(&bot).iter().all(|m| m.id != rows[0]));
                // There is no line left to take the notice back with.
                assert!(matches!(dispatch(req, &stop)[..], [Event::Error { .. }]));
            };

            close("지울까요?", "이 말은 빼");
            take_back();
            close("올릴까요?", "");
            take_back();
            close_secret("WORDS_PW", "이 말도 빼");
            take_back();
            close_secret("EMPTY_PW", "");
            take_back();

            headless_status(&bot, AgentStatus::Idle);
            pump_inbox_inner(&bot);
            eventually(Duration::from_secs(10), "the notices never reached the bot", || {
                fs::read_to_string(&log).is_ok_and(|l| l.contains("EMPTY_PW"))
            });
            wait_idle(&bot);
            let sent = fs::read_to_string(&log).unwrap();
            for notice in [
                "[crew] 사용자가 카드를 닫았어요: 지울까요?.",
                "[crew] 사용자가 카드를 닫았어요: 올릴까요?.",
                "[crew] 사용자가 WORDS_PW, WORDS_PW_USER 카드를 입력하지 않고 닫았어요.",
                "[crew] 사용자가 EMPTY_PW, EMPTY_PW_USER 카드를 입력하지 않고 닫았어요.",
            ] {
                assert_eq!(sent.matches(notice).count(), 1, "{notice}: {sent}");
            }
            assert!(!sent.contains("이 말은 빼") && !sent.contains("이 말도 빼"), "{sent}");

            // A restart keeps a waiting line, and what it says of the card.
            headless_status(&bot, AgentStatus::Working);
            close("보낼까요?", "남길 말");
            clear_inbox(&bot);
            let agent = configs().lock().unwrap().get(&bot).cloned().unwrap();
            restore_waiting(&Config { agents: vec![agent] });
            headless_status(&bot, AgentStatus::Idle);
            pump_inbox_inner(&bot);
            eventually(Duration::from_secs(10), "the words never reached the bot", || {
                fs::read_to_string(&log).is_ok_and(|l| l.contains("남길 말"))
            });
            wait_idle(&bot);
            let sent = fs::read_to_string(&log).unwrap();
            assert!(sent.contains("[crew] 사용자가 '보낼까요?' 카드를 닫고 이렇게 말했어요:\n남길 말"), "{sent}");
            remove_agent(&bot).unwrap();
        });
    }

    /// The waiting line shows only the words left on the card, so editing it
    /// changes those words; the bot still hears that the card was closed.
    #[test]
    fn a_waiting_close_line_takes_an_edit_of_its_words() {
        paths::testing::with_home("card-note-edit", || {
            let bot = test_id("renoted");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(&bot, &format!("printf '%s|' \"$last\" >> '{}'", log.display()));
            wait_idle(&bot);
            headless_status(&bot, AgentStatus::Working);
            let (id, rx) = start_ask(&bot, &one_ask("지울까요?")).unwrap();
            ask_left(&bot, &id, rx);
            let row = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.choice.as_ref().is_some_and(|c| c.id == id))
                .unwrap();
            answer_choice_by(&bot, &row.id, vec![], vec![], vec![], true, vec![], vec![], None, "처음 말").unwrap();
            let SecretStart::Opened(secret_id, rx) = ask_secret(&bot, "EDITED_PW") else {
                panic!("a card should open");
            };
            ask_left(&bot, &secret_id, rx);
            let typed_note = SecretTyped { note: "처음 비밀".into(), ..typed("", "") };
            answer_secret(&bot, &secret_row(&bot, &secret_id).id, typed_note, true).unwrap();
            let line = |words: &str| {
                crate::transcript::messages(&bot)
                    .into_iter()
                    .find(|m| m.queued && m.text == words)
                    .expect("the waiting line")
                    .id
            };

            let choice_line = line("처음 말");
            edit_queued(&bot, &choice_line, "고친 말").unwrap();
            assert_eq!(line("고친 말"), choice_line);
            edit_queued(&bot, &line("처음 비밀"), "/고친 비밀").unwrap();
            // The answer line of an empty close has nothing of the user's to edit.
            let (id, rx) = start_ask(&bot, &one_ask("올릴까요?")).unwrap();
            ask_left(&bot, &id, rx);
            let row = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.choice.as_ref().is_some_and(|c| c.id == id))
                .unwrap();
            answer_choice_by(&bot, &row.id, vec![], vec![], vec![], true, vec![], vec![], None, "").unwrap();
            let pill = crate::transcript::messages(&bot).into_iter().find(|m| m.queued && m.answer).unwrap();
            assert!(edit_queued(&bot, &pill.id, "딴말").is_err());

            headless_status(&bot, AgentStatus::Idle);
            pump_inbox_inner(&bot);
            eventually(Duration::from_secs(10), "the lines never reached the bot", || {
                fs::read_to_string(&log).is_ok_and(|l| l.contains("올릴까요?"))
            });
            wait_idle(&bot);
            let sent = fs::read_to_string(&log).unwrap();
            assert!(sent.contains("[crew] 사용자가 '지울까요?' 카드를 닫고 이렇게 말했어요:\n고친 말\n"), "{sent}");
            assert!(sent.contains("EDITED_PW_USER 카드를 입력하지 않고 닫고 이렇게 말했어요:\n/고친 비밀\n"), "{sent}");
            assert!(!sent.contains("처음"), "{sent}");
            remove_agent(&bot).unwrap();
        });
    }

    #[test]
    fn a_queued_card_answer_sent_now_reaches_the_bot_once_and_stays() {
        paths::testing::with_home("answer-now", || {
            let bot = test_id("answernow");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(&bot, &hold_when(&log, "일해"));
            wait_idle(&bot);
            send_agent(&bot, "일해").unwrap();
            eventually(Duration::from_secs(10), "the turn did not start", || agent_busy(&bot).unwrap_or(false));
            let ask = AskQuestion {
                question: "어느 쪽으로 갈까요?".into(),
                options: vec!["A".into(), "B".into()],
                ..AskQuestion::default()
            };
            let (choice_id, rx) = start_ask(&bot, &[ask]).unwrap();
            ask_left(&bot, &choice_id, rx);
            let card = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.choice.as_ref().is_some_and(|c| c.id == choice_id))
                .unwrap();
            answer_choice(&bot, &card.id, vec![vec![]], vec![], vec!["직접 쓴 답이에요".into()], false, vec![], vec![]).unwrap();
            let row = crate::transcript::messages(&bot).into_iter().find(|m| m.answer).expect("the answer's line");
            assert!(row.queued, "the bot is busy, so the answer waits");
            assert!(row.text.contains("직접 쓴 답이에요"));

            send_queued_now(&bot, &row.id).unwrap();
            eventually(Duration::from_secs(10), "the answer never reached the bot", || {
                fs::read_to_string(&log).is_ok_and(|l| l.contains("직접 쓴 답이에요"))
            });
            wait_idle(&bot);
            let sent = fs::read_to_string(&log).unwrap();
            assert_eq!(sent.matches("직접 쓴 답이에요").count(), 1, "{sent}");
            let after = crate::transcript::messages(&bot).into_iter().find(|m| m.id == row.id).expect("the line was removed");
            assert!(after.answer && !after.queued);
            remove_agent(&bot).unwrap();
        });
    }

    /// A CLI stopped `crew ask` and the bot told the user the card had closed.
    /// The card stays open when `crew ask` leaves, and the answer goes to the
    /// bot as the card's answer, masked, even one that came just as it left.
    #[test]
    fn a_card_outlives_the_crew_ask_that_opened_it() {
        paths::testing::with_home("ask-left", || {
            let bot = test_id("ask-left");
            fake_bot(&bot, "");
            let ask = AskQuestion {
                question: "어느 쪽으로 갈까요?".into(),
                options: vec!["A".into(), "B".into()],
                ..AskQuestion::default()
            };
            let card_row = |choice_id: &str| {
                crate::transcript::messages(&bot)
                    .into_iter()
                    .find(|m| m.choice.as_ref().is_some_and(|c| c.id == choice_id))
                    .unwrap()
            };
            let answers = |bot: &str| {
                crate::transcript::messages(bot)
                    .into_iter()
                    .filter(|m| m.role == Role::User && m.answer)
                    .count()
            };

            // Left with nobody answering: still open, answered later.
            let (choice_id, rx) = start_ask(&bot, &[ask.clone()]).unwrap();
            ask_left(&bot, &choice_id, rx);
            let row = card_row(&choice_id);
            assert_eq!(
                row.choice.as_ref().unwrap().state,
                crate::protocol::ChoiceState::Pending
            );
            answer_choice(&bot, &row.id, vec![vec!["A".into()]], vec![], vec![], false, vec![], vec![]).unwrap();
            assert_eq!(answers(&bot), 1, "the late answer went nowhere");

            // The answer took the waiter just as `crew ask` left.
            let again = AskQuestion {
                question: "그럼 이쪽은요?".into(),
                ..ask
            };
            let (choice_id, rx) = start_ask(&bot, &[again]).unwrap();
            let waiter = take_ask(&choice_id).expect("waiter");
            waiter
                .send(Event::Answered { text: "B".into() })
                .expect("rx still open");
            ask_left(&bot, &choice_id, rx);
            assert_eq!(answers(&bot), 2, "an answer in flight was lost");
            remove_agent(&bot).unwrap();
        });
    }

    /// A card handed to another bot leaves the waiting count; that bot
    /// hears the question, and its answer reaches the asker's `crew ask`,
    /// saying who answered.
    #[test]
    fn a_handed_card_is_answered_by_the_bot_it_went_to() {
        paths::testing::with_home("hand-answer", || {
            let bot = test_id("hand-asker");
            let helper = test_id("hand-helper");
            let other = test_id("hand-other");
            for b in [&bot, &helper, &other] {
                fake_bot(b, "");
            }
            let ask = AskQuestion {
                question: "로그인 오류 원인이 뭘까요?".into(),
                options: vec!["토큰 만료".into(), "쿠키 도메인: 서브도메인에서 쿠키가 안 실림".into()],
                ..AskQuestion::default()
            };
            let (choice_id, mut rx) = start_ask(&bot, &[ask]).unwrap();
            let row = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.choice.as_ref().is_some_and(|c| c.id == choice_id))
                .unwrap()
                .id;
            let card = || crate::transcript::choice_by_message(&bot, &row).unwrap().choice.unwrap();

            assert!(hand_off_choice(&bot, &row, &bot, "").is_err(), "handed to the bot that asked");
            assert!(hand_off_choice(&bot, &row, "nobody-here", "").is_err());
            hand_off_choice(&bot, &row, &helper, "로그 보고 판단해 줘").unwrap();
            assert_eq!(card().handed_to.as_deref(), Some(helper.as_str()));
            assert_eq!(card().handed_note.as_deref(), Some("로그 보고 판단해 줘"));
            assert!(!crate::transcript::has_pending_choice(&bot), "a handed card still counts as waiting");
            let told = crate::transcript::messages(&helper)
                .into_iter()
                .map(|m| m.text)
                .find(|t| t.contains("[crew handoff question"))
                .expect("the helper heard the question");
            assert!(told.contains(&format!("card {choice_id}]")), "{told}");
            assert!(told.contains("로그 보고 판단해 줘"), "{told}");
            assert!(told.contains("B. 쿠키 도메인 — 서브도메인에서 쿠키가 안 실림"), "{told}");
            assert!(told.contains(&format!("crew answer {choice_id} --pick")), "{told}");
            assert!(told.contains("--decline"), "{told}");

            // Only the bot it was handed to answers it.
            let refused = answer_as(&other, &choice_id, &["A".into()], &[], None).unwrap_err();
            assert_eq!(refused.to_string(), "that card was not handed to you");
            assert!(answer_as(&helper, &choice_id, &["Z".into()], &[], None).is_err());
            assert_eq!(card().handed_to.as_deref(), Some(helper.as_str()), "a bad pick let it go");

            answer_as(&helper, &choice_id, &["b".into()], &[], None).unwrap();
            match rx.try_recv() {
                Ok(Event::Answered { text }) => {
                    assert!(text.contains("쿠키 도메인"), "{text}");
                    assert!(text.contains("(answered by"), "{text}");
                    assert!(text.contains("the user handed this question to them"), "{text}");
                }
                other => panic!("the ask got {other:?}"),
            }
            let done = card();
            assert_eq!(done.state, crate::protocol::ChoiceState::Answered);
            assert_eq!(done.answered_by.as_deref(), Some(helper.as_str()));
            assert_eq!(done.handed_to, None);
            assert!(answer_as(&helper, &choice_id, &["A".into()], &[], None).is_err(), "answered twice");
            for b in [&bot, &helper, &other] {
                remove_agent(b).unwrap();
            }
        });
    }

    /// The bot a card went to can send it back, and the user can take it
    /// back or answer it themselves; each time the card waits on the user.
    #[test]
    fn a_handed_card_comes_back_to_the_user() {
        paths::testing::with_home("hand-back", || {
            let bot = test_id("hand-back-asker");
            let helper = test_id("hand-back-helper");
            fake_bot(&bot, "");
            fake_bot(&helper, "");
            let ask = AskQuestion {
                question: "어느 쪽으로 갈까요?".into(),
                options: vec!["왼쪽".into(), "오른쪽".into()],
                ..AskQuestion::default()
            };
            let (choice_id, mut rx) = start_ask(&bot, &[ask]).unwrap();
            let row = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.choice.as_ref().is_some_and(|c| c.id == choice_id))
                .unwrap()
                .id;
            let card = || crate::transcript::choice_by_message(&bot, &row).unwrap().choice.unwrap();
            let heard = |what: &str| {
                crate::transcript::messages(&helper)
                    .iter()
                    .any(|m| m.text.contains(what) && m.text.contains(&choice_id))
            };

            // Sent back, with why.
            hand_off_choice(&bot, &row, &helper, "").unwrap();
            answer_as(&helper, &choice_id, &[], &[], Some("로그 권한이 없어요")).unwrap();
            let back = card();
            assert_eq!(back.handed_to, None);
            let declined = back.declined.expect("why it came back");
            assert_eq!((declined.by.as_str(), declined.reason.as_str()), (helper.as_str(), "로그 권한이 없어요"));
            assert!(crate::transcript::has_pending_choice(&bot));
            assert!(rx.try_recv().is_err(), "the asker heard something");

            // Handed again, then taken back.
            hand_off_choice(&bot, &row, &helper, "").unwrap();
            assert_eq!(card().declined, None);
            hand_off_choice(&bot, &row, "", "").unwrap();
            assert_eq!(card().handed_to, None);
            assert!(crate::transcript::has_pending_choice(&bot));
            assert!(heard("took back"), "the helper was not told");
            assert!(answer_as(&helper, &choice_id, &["A".into()], &[], None).is_err());

            // Handed again, and the user answers it themselves.
            hand_off_choice(&bot, &row, &helper, "").unwrap();
            answer_choice(&bot, &row, vec![vec!["A".into()]], vec![], vec![], false, vec![], vec![]).unwrap();
            let done = card();
            assert_eq!(done.handed_to, None);
            assert_eq!(done.answered_by, None);
            assert!(heard("themselves"), "the helper was not let off");
            match rx.try_recv() {
                Ok(Event::Answered { text }) => assert!(!text.contains("answered by"), "{text}"),
                other => panic!("the ask got {other:?}"),
            }
            remove_agent(&bot).unwrap();
            remove_agent(&helper).unwrap();
        });
    }

    /// A group with `lead` first and `members` after, and the lead's tell
    /// the `member`'s turn is working on.
    fn lead_and_member(home: &str) -> (String, String, String) {
        let lead = test_id(&format!("{home}-lead"));
        let member = test_id(&format!("{home}-member"));
        let other = test_id(&format!("{home}-other"));
        for b in [&lead, &member, &other] {
            fake_bot(b, "");
        }
        crate::groups::save(&[group_of_bots("g-routed", "팀", &[&lead, &member, &other])]).unwrap();
        (lead, member, other)
    }

    fn routed_ask(member: &str, lead: &str) -> (String, String, oneshot::Receiver<Event>) {
        let ask = AskQuestion {
            question: "어느 쪽으로 갈까요?".into(),
            options: vec!["왼쪽".into(), "오른쪽".into()],
            ..AskQuestion::default()
        };
        set_origin(member, TurnOrigin { from: lead.to_string(), ..TurnOrigin::default() });
        let boss = boss_for_ask(member).expect("the lead's work is asked of the lead");
        let (card_id, rx) = start_routed_ask(member, &[ask], None, None, &boss).unwrap();
        send_to_boss(member, &card_id, &boss);
        let row = crate::transcript::messages(member)
            .into_iter()
            .find(|m| m.choice.as_ref().is_some_and(|c| c.id == card_id))
            .unwrap()
            .id;
        (card_id, row, rx)
    }

    /// A teammate asking while it does the lead's work does not put a card
    /// before the user: the lead hears the question with the ways to answer
    /// it, and the teammate's `crew ask` waits as it always does.
    #[test]
    fn a_question_asked_for_the_lead_goes_to_the_lead() {
        paths::testing::with_home("route-lead", || {
            let (lead, member, other) = lead_and_member("route-lead");
            let (card_id, row, mut rx) = routed_ask(&member, &lead);
            let card = || crate::transcript::choice_by_message(&member, &row).unwrap().choice.unwrap();
            assert_eq!(card().handed_to.as_deref(), Some(lead.as_str()));
            assert_eq!(card().routed.map(|r| r.to), Some(lead.clone()));
            assert!(!crate::transcript::has_pending_choice(&member), "the user is not asked in the teammate's chat");
            // The chat shows one line; the bot reads the whole question.
            wait_idle(&lead);
            let rows = crate::transcript::messages(&lead);
            let line = rows
                .iter()
                .find(|m| m.from == "crew" && m.text.contains("질문을 보냈어요"))
                .expect("the lead's chat says a question came");
            assert!(line.text.contains("· 어느 쪽으로 갈까요?"), "{}", line.text);
            assert!(!rows.iter().any(|m| m.text.contains("[crew handoff question")), "the raw question is in the chat");
            let told = fs::read_to_string(paths::home_dir().join("prompt")).unwrap();
            assert!(told.contains("[crew handoff question"), "{told}");
            assert!(told.contains(&format!("from:{member}")), "{told}");
            assert!(told.contains("while doing the work you gave it"), "{told}");
            assert!(told.contains("B. 오른쪽"), "{told}");
            assert!(told.contains(&format!("crew answer {card_id} --pick")), "{told}");
            assert!(told.contains(&format!("crew answer {card_id} --ask-user")), "{told}");
            assert!(told.contains("--decline"), "{told}");
            assert!(rx.try_recv().is_err(), "the asker heard something");

            // A bot that is not the lead has no say.
            assert!(answer_as(&other, &card_id, &["A".into()], &[], None).is_err());
            // The lead answers: it reaches the teammate's `crew ask`, marked as the lead's.
            answer_as(&lead, &card_id, &["b".into()], &[], None).unwrap();
            match rx.try_recv() {
                Ok(Event::Answered { text }) => {
                    assert!(text.contains("오른쪽"), "{text}");
                    assert!(text.contains("(answered by"), "{text}");
                }
                other => panic!("the ask got {other:?}"),
            }
            assert_eq!(card().state, crate::protocol::ChoiceState::Answered);
            for b in [&lead, &member, &other] {
                remove_agent(b).unwrap();
            }
        });
    }

    /// Only the lead's own work is asked of the lead: what the user told the
    /// teammate, a routine, a bot in no group with a lead, and the lead
    /// itself go to the user, as they always did.
    #[test]
    fn a_question_the_user_led_to_stays_a_card_for_the_user() {
        paths::testing::with_home("route-user", || {
            let (lead, member, other) = lead_and_member("route-user");
            set_origin(&member, TurnOrigin::user());
            assert_eq!(boss_for_ask(&member), None, "the user's own message");
            set_origin(&member, TurnOrigin::routine("아침"));
            assert_eq!(boss_for_ask(&member), None, "a routine");
            set_origin(&member, TurnOrigin { from: other.clone(), ..TurnOrigin::default() });
            assert_eq!(boss_for_ask(&member), None, "work another teammate gave");
            set_origin(&lead, TurnOrigin { from: member.clone(), ..TurnOrigin::default() });
            assert_eq!(boss_for_ask(&lead), None, "the lead asks the user");
            set_origin(&member, TurnOrigin { from: lead.clone(), ..TurnOrigin::default() });
            assert_eq!(boss_for_ask(&member), Some(lead.clone()));
            // No lead, no boss.
            let mut group = group_of_bots("g-routed", "팀", &[&lead, &member, &other]);
            group.lead = None;
            crate::groups::save(&[group]).unwrap();
            assert_eq!(boss_for_ask(&member), None, "a group with no lead");
            for b in [&lead, &member, &other] {
                remove_agent(b).unwrap();
            }
        });
    }

    /// The lead passes the question on: the same card shows in its chat as
    /// the user's, and the user's answer goes to the teammate, with the lead
    /// only hearing a note.
    #[test]
    fn the_lead_passes_a_question_to_the_user() {
        paths::testing::with_home("route-ask-user", || {
            let (lead, member, other) = lead_and_member("route-ask-user");
            let (card_id, row, mut rx) = routed_ask(&member, &lead);
            let source = || crate::transcript::choice_by_message(&member, &row).unwrap().choice.unwrap();

            // Not one that nobody gave it, and not a user's hand-off.
            assert!(ask_user_for(&other, &card_id).is_err());
            assert!(!crate::transcript::has_pending_choice(&lead));
            ask_user_for(&lead, &card_id).unwrap();
            assert!(ask_user_for(&lead, &card_id).is_err(), "twice");
            assert!(answer_as(&lead, &card_id, &["A".into()], &[], None).is_err(), "answered what the user now decides");
            assert!(answer_as(&lead, &card_id, &[], &[], Some("모름")).is_err());
            assert!(!crate::transcript::has_pending_choice(&member), "the teammate's chat has no card for the user");
            assert!(crate::transcript::has_pending_choice(&lead), "the lead's chat has");
            let (copy_row, copy) = crate::transcript::messages(&lead)
                .into_iter()
                .find_map(|m| {
                    let id = m.id.clone();
                    m.choice.filter(|c| c.for_bot.is_some()).map(|c| (id, *c))
                })
                .expect("the user's card in the lead's chat");
            let of = copy.for_bot.clone().unwrap();
            assert_eq!((of.bot.as_str(), of.card.as_str()), (member.as_str(), card_id.as_str()));
            assert_eq!(copy.handed_to, None);
            assert_eq!(copy.routed, None);
            assert_eq!(source().routed.and_then(|r| r.copy), Some(copy.id.clone()));
            assert!(rx.try_recv().is_err());

            answer_choice(&lead, &copy_row, vec![vec![copy.questions[0].options[0].id.clone()]], vec![], vec![], false, vec![], vec![]).unwrap();
            match rx.try_recv() {
                Ok(Event::Answered { text }) => {
                    assert!(text.contains("왼쪽"), "{text}");
                    assert!(!text.contains("answered by"), "it is the user's answer: {text}");
                }
                other => panic!("the ask got {other:?}"),
            }
            assert_eq!(source().state, crate::protocol::ChoiceState::Answered);
            assert_eq!(source().handed_to, None);
            let shown = crate::transcript::choice_by_message(&lead, &copy_row).unwrap().choice.unwrap();
            assert_eq!(shown.state, crate::protocol::ChoiceState::Answered);
            assert_eq!(shown.delivery, Some(crate::protocol::AnswerDelivery::Read));
            let note = crate::transcript::messages(&lead)
                .into_iter()
                .map(|m| m.text)
                .find(|t| t.contains("in your chat; it went to"))
                .expect("the lead hears the answer as a note");
            assert!(note.contains("왼쪽"), "{note}");
            assert!(
                !crate::transcript::messages(&lead).iter().any(|m| m.text.contains("themselves")),
                "the lead is let off once, not twice"
            );
            for b in [&lead, &member, &other] {
                remove_agent(b).unwrap();
            }
        });
    }

    /// The user closing their copy cancels what the teammate asked, and the
    /// teammate closing its card (or being stopped) takes the copy away.
    #[test]
    fn closing_either_end_of_a_passed_question_closes_the_other() {
        paths::testing::with_home("route-close", || {
            let (lead, member, other) = lead_and_member("route-close");
            // The user closes the copy.
            let (card_id, row, mut rx) = routed_ask(&member, &lead);
            ask_user_for(&lead, &card_id).unwrap();
            let copy_row = |lead: &str| {
                crate::transcript::messages(lead)
                    .into_iter()
                    .find(|m| m.choice.as_ref().is_some_and(|c| c.for_bot.is_some() && c.state == crate::protocol::ChoiceState::Pending))
                    .map(|m| m.id)
            };
            let copy = copy_row(&lead).expect("a copy waits");
            answer_choice(&lead, &copy, vec![], vec![], vec![], true, vec![], vec![]).unwrap();
            assert!(matches!(rx.try_recv(), Ok(Event::Error { .. })), "the asker's wait was not ended");
            let source = crate::transcript::choice_by_message(&member, &row).unwrap().choice.unwrap();
            assert_eq!(source.state, crate::protocol::ChoiceState::Closed);
            assert!(source.closed_by_user);

            // The teammate takes its card back.
            let (card_id, _row, _rx) = routed_ask(&member, &lead);
            ask_user_for(&lead, &card_id).unwrap();
            let copy = copy_row(&lead).expect("a copy waits");
            ask_close(&member, Some(&card_id), false, "다른 방법을 찾았어요").unwrap();
            let shown = crate::transcript::choice_by_message(&lead, &copy).unwrap().choice.unwrap();
            assert_eq!(shown.state, crate::protocol::ChoiceState::Closed);
            assert!(!crate::transcript::has_pending_choice(&lead));

            // The teammate's turn is stopped.
            let (card_id, _row, _rx) = routed_ask(&member, &lead);
            ask_user_for(&lead, &card_id).unwrap();
            let copy = copy_row(&lead).expect("a copy waits");
            close_stopped_cards(&member);
            let shown = crate::transcript::choice_by_message(&lead, &copy).unwrap().choice.unwrap();
            assert_eq!(shown.state, crate::protocol::ChoiceState::Closed);
            for b in [&lead, &member, &other] {
                remove_agent(b).unwrap();
            }
        });
    }

    /// A routed question the lead sends back is the user's, in the
    /// teammate's chat, as a handed card the lead declined always was.
    #[test]
    fn a_routed_question_the_lead_declines_is_a_card_for_the_user() {
        paths::testing::with_home("route-decline", || {
            let (lead, member, other) = lead_and_member("route-decline");
            let (card_id, row, _rx) = routed_ask(&member, &lead);
            assert!(ask_user_for(&lead, "nope").is_err());
            answer_as(&lead, &card_id, &[], &[], Some("모르겠어요")).unwrap();
            let card = crate::transcript::choice_by_message(&member, &row).unwrap().choice.unwrap();
            assert_eq!(card.routed, None, "it is shown as a card now");
            assert_eq!(card.handed_to, None);
            assert!(card.declined.is_some());
            assert!(crate::transcript::has_pending_choice(&member));
            for b in [&lead, &member, &other] {
                remove_agent(b).unwrap();
            }
        });
    }

    /// The user's copy of a teammate's question goes with the lead's stop, a
    /// reset or the lead's removal, and the question is then the user's, in
    /// the teammate's chat, with its `crew ask` still waiting for them.
    #[cfg(unix)]
    #[test]
    fn a_question_whose_copy_is_gone_goes_back_to_the_teammate_chat() {
        paths::testing::with_home("route-orphan", || {
            let (lead, member, other) = lead_and_member("route-orphan");
            let back = |name: &str, end: &dyn Fn()| {
                let (card_id, row, mut rx) = routed_ask(&member, &lead);
                ask_user_for(&lead, &card_id).unwrap();
                assert!(!crate::transcript::has_pending_choice(&member), "{name}: it is on the copy");
                end();
                let card = crate::transcript::choice_by_message(&member, &row).unwrap().choice.unwrap();
                assert_eq!(card.state, crate::protocol::ChoiceState::Pending, "{name}");
                assert_eq!((card.routed.clone(), card.handed_to.clone()), (None, None), "{name}");
                assert!(crate::transcript::has_pending_choice(&member), "{name}: the user answers here now");
                assert!(rx.try_recv().is_err(), "{name}: the ask still waits");
                // The user answers it where it is: the bot hears it.
                let option = card.questions[0].options[1].id.clone();
                answer_choice(&member, &row, vec![vec![option]], vec![], vec![], false, vec![], vec![]).unwrap();
                match rx.try_recv() {
                    Ok(Event::Answered { text }) => assert!(text.contains("오른쪽"), "{name}: {text}"),
                    other => panic!("{name}: the ask got {other:?}"),
                }
            };
            back("the lead is stopped", &|| close_stopped_cards(&lead));
            back("the lead is reset", &|| {
                reset_agent(&lead, false).unwrap();
            });
            // The lead is gone for good, so a member's question is the user's.
            let (card_id, row, rx) = routed_ask(&member, &lead);
            ask_user_for(&lead, &card_id).unwrap();
            remove_agent(&lead).unwrap();
            let card = crate::transcript::choice_by_message(&member, &row).unwrap().choice.unwrap();
            assert_eq!(card.state, crate::protocol::ChoiceState::Pending);
            assert_eq!(card.routed, None);
            drop(rx);
            for b in [&member, &other] {
                remove_agent(b).unwrap();
            }
        });
    }

    /// A teammate that is reset takes its routed question's copy with it.
    #[cfg(unix)]
    #[test]
    fn resetting_the_asker_closes_the_copy_of_its_question() {
        paths::testing::with_home("route-reset-asker", || {
            let (lead, member, other) = lead_and_member("route-reset-asker");
            let (card_id, _row, _rx) = routed_ask(&member, &lead);
            ask_user_for(&lead, &card_id).unwrap();
            assert!(crate::transcript::has_pending_choice(&lead));
            reset_agent(&member, false).unwrap();
            assert!(!crate::transcript::has_pending_choice(&lead), "the copy is closed");
            for b in [&lead, &member, &other] {
                remove_agent(b).unwrap();
            }
        });
    }

    /// Two teammates asking the same words are two cards in the lead's chat,
    /// and each answer goes to the one that asked.
    #[cfg(unix)]
    #[test]
    fn two_teammates_asking_the_same_question_get_a_copy_each() {
        paths::testing::with_home("route-same-words", || {
            let (lead, member, other) = lead_and_member("route-same-words");
            let (first_id, _, mut first_rx) = routed_ask(&member, &lead);
            let (second_id, _, mut second_rx) = routed_ask(&other, &lead);
            ask_user_for(&lead, &first_id).unwrap();
            ask_user_for(&lead, &second_id).unwrap();
            let copies: Vec<(String, crate::protocol::ChoiceCard)> = crate::transcript::messages(&lead)
                .into_iter()
                .filter_map(|m| {
                    let id = m.id.clone();
                    m.choice.filter(|c| c.for_bot.is_some()).map(|c| (id, *c))
                })
                .collect();
            assert_eq!(copies.len(), 2, "one each");
            let of = |bot: &str| copies.iter().find(|(_, c)| c.for_bot.as_ref().is_some_and(|f| f.bot == bot)).unwrap();
            let (row, copy) = of(&other);
            let option = copy.questions[0].options[0].id.clone();
            answer_choice(&lead, row, vec![vec![option]], vec![], vec![], false, vec![], vec![]).unwrap();
            assert!(matches!(second_rx.try_recv(), Ok(Event::Answered { .. })));
            assert!(first_rx.try_recv().is_err(), "the other one still waits");
            assert!(of(&member).1.state == crate::protocol::ChoiceState::Pending);
            for b in [&lead, &member, &other] {
                remove_agent(b).unwrap();
            }
        });
    }

    /// An answer that comes after `crew ask` stopped waiting is read in the
    /// lead's turn, so the teammate's result goes back to the lead, and it
    /// reads as Crew's routing, not as the user handing the card on.
    #[cfg(unix)]
    #[test]
    fn a_late_answer_to_a_routed_question_carries_on_for_the_lead() {
        paths::testing::with_home("route-late", || {
            let lead = test_id("route-late-lead");
            let member = test_id("route-late-member");
            fake_bot(&lead, "");
            fake_bot_running(&member, "sleep 30");
            crate::groups::save(&[group_of_bots("g-late", "팀", &[&lead, &member])]).unwrap();
            let (card_id, row, rx) = routed_ask(&member, &lead);
            // `crew ask` gave up waiting.
            drop(rx);
            let _ = take_ask(&card_id);
            let option = |card: &crate::protocol::ChoiceCard| card.questions[0].options[0].id.clone();
            let card = crate::transcript::choice_by_message(&member, &row).unwrap().choice.unwrap();
            answer_as(&lead, &card_id, &[option(&card)], &[], None).unwrap();
            let origin = get_origin(&member).expect("the answer started a turn");
            assert_eq!((origin.from.as_str(), origin.reply_agent.as_deref()), (lead.as_str(), Some(lead.as_str())));
            let text = crate::transcript::messages(&member)
                .into_iter()
                .map(|m| m.text)
                .find(|t| t.contains("answered by"))
                .or_else(|| {
                    let card = crate::transcript::choice_by_message(&member, &row)?.choice?;
                    Some(answer_for_asker(&card, false))
                })
                .unwrap();
            assert!(!text.contains("the user handed"), "{text}");
            assert!(text.contains("Crew sent them"), "{text}");
            for b in [&lead, &member] {
                remove_agent(b).unwrap();
            }
        });
    }

    /// `crew answer --pick` takes a letter or a label in either case, `N=X`
    /// for question N, commas on a multi question; `--value` fills by label.
    #[test]
    fn crew_answer_picks_by_letter_label_and_question() {
        let card = crate::choice::card_from_asks(&[
            AskQuestion {
                question: "원인?".into(),
                options: vec!["토큰 만료".into(), "Cookie domain".into()],
                ..AskQuestion::default()
            },
            AskQuestion {
                question: "어디?".into(),
                options: vec!["dev".into(), "stage".into(), "prod".into()],
                multi: true,
                inputs: vec!["이유".into()],
                ..AskQuestion::default()
            },
        ])
        .unwrap();
        let ids = |q: usize, labels: &[&str]| -> Vec<String> {
            labels
                .iter()
                .map(|l| card.questions[q].options.iter().find(|o| o.label == *l).unwrap().id.clone())
                .collect()
        };
        let pick = |p: &[&str]| picks_to_answers(&card, &p.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &[]);

        let (a, _) = pick(&["b", "C"]).unwrap();
        assert_eq!(a, vec![ids(0, &["Cookie domain"]), ids(1, &["prod"])]);
        let (a, _) = pick(&["cookie DOMAIN"]).unwrap();
        assert_eq!(a[0], ids(0, &["Cookie domain"]));
        let (a, _) = pick(&["2=A", "1=토큰 만료"]).unwrap();
        assert_eq!(a, vec![ids(0, &["토큰 만료"]), ids(1, &["dev"])]);
        let (a, _) = pick(&["2=a, stage"]).unwrap();
        assert_eq!(a[1], ids(1, &["dev", "stage"]));

        let bad = pick(&["D"]).unwrap_err().to_string();
        assert!(bad.contains("no option \"D\" in question 1"), "{bad}");
        assert!(bad.contains("A. 토큰 만료, B. Cookie domain"), "{bad}");
        assert!(pick(&["A,B"]).unwrap_err().to_string().contains("takes one pick"));
        assert!(pick(&["3=A"]).unwrap_err().to_string().contains("no question 3"));

        let (_, v) = picks_to_answers(&card, &[], &["이유=로그에 401".into()]).unwrap();
        assert_eq!(v[1], vec!["로그에 401".to_string()]);
        let (_, v) = picks_to_answers(&card, &[], &["i1=x".into()]).unwrap();
        assert_eq!(v[1], vec!["x".to_string()]);
        assert!(picks_to_answers(&card, &[], &["없는칸=x".into()]).unwrap_err().to_string().contains("Its inputs: 이유"));
    }

    /// A card put off leaves the waiting count and lets its `crew ask` go
    /// with why; at its time it is back, marked as such.
    #[test]
    fn a_card_put_off_comes_back_at_its_time() {
        paths::testing::with_home("ask-snooze", || {
            let bot = test_id("ask-snooze");
            fake_bot(&bot, "");
            let ask = AskQuestion {
                question: "회고는 언제 할까요?".into(),
                options: vec!["목요일".into(), "금요일".into()],
                ..AskQuestion::default()
            };
            let (choice_id, mut rx) = start_ask(&bot, &[ask]).unwrap();
            let row = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.choice.as_ref().is_some_and(|c| c.id == choice_id))
                .unwrap()
                .id;
            let card = || crate::transcript::choice_by_message(&bot, &row).unwrap().choice.unwrap();
            assert!(crate::transcript::has_pending_choice(&bot));

            let later = now_ms_u64() + 3_600_000;
            snooze_choice(&bot, &row, Some(later), "내일 오전 9:00").unwrap();
            assert_eq!(card().snoozed_until, Some(later));
            assert!(!crate::transcript::has_pending_choice(&bot), "a card put off still counts as waiting");
            match rx.try_recv() {
                Ok(Event::Error { message }) => assert!(message.contains("내일 오전 9:00"), "{message}"),
                other => panic!("the ask got {other:?}"),
            }

            // Back now.
            snooze_choice(&bot, &row, None, "").unwrap();
            assert_eq!(card().snoozed_until, None);
            assert!(crate::transcript::has_pending_choice(&bot));

            // Its time comes.
            let soon = now_ms_u64() + 80;
            snooze_choice(&bot, &row, Some(soon), "곧").unwrap();
            std::thread::sleep(Duration::from_millis(600));
            let back = card();
            assert_eq!(back.snoozed_until, None);
            assert!(back.resurfaced);
            assert!(crate::transcript::has_pending_choice(&bot));

            // An answered card is not put off.
            answer_choice(&bot, &row, vec![vec![back.questions[0].options[0].id.clone()]], vec![], vec![], false, vec![], vec![]).unwrap();
            assert!(snooze_choice(&bot, &row, Some(later), "x").is_err());
            remove_agent(&bot).unwrap();
        });
    }

    /// The user's setting is how long an answer waits: its length is on the
    /// card while held, and off sends it at once.
    #[test]
    fn an_answer_waits_as_long_as_the_setting_says() {
        paths::testing::with_home("ask-hold-setting", || {
            let bot = test_id("ask-setting");
            fake_bot(&bot, "");
            TEST_HOLD.with(|h| h.set(None));
            let ask = AskQuestion {
                question: "어느 쪽으로 갈까요?".into(),
                options: vec!["A".into(), "B".into()],
                ..AskQuestion::default()
            };
            let send = || {
                let (choice_id, rx) = start_ask(&bot, std::slice::from_ref(&ask)).unwrap();
                let row = crate::transcript::messages(&bot)
                    .into_iter()
                    .find(|m| m.choice.as_ref().is_some_and(|c| c.id == choice_id))
                    .unwrap()
                    .id;
                answer_choice(&bot, &row, vec![vec!["B".into()]], vec![], vec![], false, vec![], vec![]).unwrap();
                let card = crate::transcript::choice_by_message(&bot, &row).unwrap().choice.unwrap();
                (row, card, rx)
            };

            paths::write_answer_hold(paths::AnswerHold { enabled: true, secs: 3 });
            let before = now_ms_u64();
            let (row, held, mut rx) = send();
            assert_eq!(held.delivery, Some(crate::protocol::AnswerDelivery::Held));
            assert_eq!(held.hold_ms, Some(3000));
            let until = held.held_until.unwrap();
            assert!((before + 3000..=now_ms_u64() + 3000).contains(&until), "{until}");
            assert!(rx.try_recv().is_err(), "a held answer reached the bot");
            send_held_now(&bot, &row).unwrap();

            paths::write_answer_hold(paths::AnswerHold { enabled: false, secs: 3 });
            let (row, sent, mut rx) = send();
            assert_eq!(sent.delivery, Some(crate::protocol::AnswerDelivery::Read));
            assert_eq!((sent.held_until, sent.hold_ms), (None, None));
            assert!(matches!(rx.try_recv(), Ok(Event::Answered { .. })));
            assert!(undo_answer(&bot, &row).is_err(), "nothing was held");

            TEST_HOLD.with(|h| h.set(Some(Duration::ZERO)));
            remove_agent(&bot).unwrap();
        });
    }

    /// A held answer sent now goes at once, and can no longer be undone or
    /// sent again.
    #[test]
    fn a_held_answer_can_be_sent_at_once() {
        paths::testing::with_home("ask-send-now", || {
            let bot = test_id("ask-now");
            fake_bot(&bot, "");
            TEST_HOLD.with(|h| h.set(Some(Duration::from_secs(3600))));
            let ask = AskQuestion {
                question: "어느 쪽으로 갈까요?".into(),
                options: vec!["A".into(), "B".into()],
                ..AskQuestion::default()
            };
            let (choice_id, mut rx) = start_ask(&bot, &[ask]).unwrap();
            let row = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.choice.as_ref().is_some_and(|c| c.id == choice_id))
                .unwrap()
                .id;
            answer_choice(&bot, &row, vec![vec!["B".into()]], vec![], vec![], false, vec![], vec![]).unwrap();
            assert!(rx.try_recv().is_err(), "a held answer reached the bot");
            send_held_now(&bot, &row).unwrap();
            match rx.try_recv() {
                Ok(Event::Answered { text }) => assert!(text.contains('B'), "{text}"),
                other => panic!("the ask got {other:?}"),
            }
            let card = crate::transcript::choice_by_message(&bot, &row).unwrap().choice.unwrap();
            assert_eq!(card.delivery, Some(crate::protocol::AnswerDelivery::Read));
            assert!(send_held_now(&bot, &row).is_err(), "sent twice");
            assert!(undo_answer(&bot, &row).is_err(), "undone after it went");
            TEST_HOLD.with(|h| h.set(Some(Duration::ZERO)));
            remove_agent(&bot).unwrap();
        });
    }

    /// A sent answer is held: undone, the card opens again and the bot's
    /// ask hears nothing; let go, the ask gets it and the card says read.
    #[test]
    fn a_held_answer_can_be_taken_back_until_it_goes() {
        paths::testing::with_home("ask-hold", || {
            let bot = test_id("ask-hold");
            fake_bot(&bot, "");
            TEST_HOLD.with(|h| h.set(Some(Duration::from_secs(3600))));
            let ask = AskQuestion {
                question: "어느 쪽으로 갈까요?".into(),
                options: vec!["A".into(), "B".into()],
                ..AskQuestion::default()
            };
            let card = |choice_id: &str| {
                crate::transcript::messages(&bot)
                    .into_iter()
                    .find(|m| m.choice.as_ref().is_some_and(|c| c.id == choice_id))
                    .unwrap()
            };
            let (choice_id, mut rx) = start_ask(&bot, &[ask]).unwrap();
            let row = card(&choice_id).id;

            answer_choice(&bot, &row, vec![vec!["A".into()]], vec![], vec![], false, vec![], vec![]).unwrap();
            let held = card(&choice_id).choice.unwrap();
            assert_eq!(held.delivery, Some(crate::protocol::AnswerDelivery::Held));
            assert!(held.held_until.is_some());
            assert!(rx.try_recv().is_err(), "a held answer reached the bot");
            // Not again while held.
            assert!(answer_choice(&bot, &row, vec![vec!["B".into()]], vec![], vec![], false, vec![], vec![]).is_err());

            undo_answer(&bot, &row).unwrap();
            let open = card(&choice_id).choice.unwrap();
            assert_eq!(open.state, crate::protocol::ChoiceState::Pending);
            assert_eq!(open.delivery, None);
            assert!(undo_answer(&bot, &row).is_err(), "nothing is held now");

            answer_choice(&bot, &row, vec![vec!["B".into()]], vec![], vec![], false, vec![], vec![]).unwrap();
            assert!(take_hold(&choice_id, None));
            release_answer(&bot, &row);
            match rx.try_recv() {
                Ok(Event::Answered { text }) => assert!(text.contains('B'), "{text}"),
                other => panic!("the ask got {other:?}"),
            }
            let read = card(&choice_id).choice.unwrap();
            assert_eq!(read.delivery, Some(crate::protocol::AnswerDelivery::Read));
            assert!(undo_answer(&bot, &row).is_err(), "a read answer came back");
            TEST_HOLD.with(|h| h.set(Some(Duration::ZERO)));
            remove_agent(&bot).unwrap();
        });
    }

    /// An answer whose ask had gone goes in the bot's line; while it still
    /// waits there, a changed answer takes its place.
    #[test]
    fn a_queued_answer_can_be_changed_while_it_waits() {
        paths::testing::with_home("ask-queued", || {
            let bot = test_id("ask-queued");
            fake_bot(&bot, "");
            let ask = AskQuestion {
                question: "어느 쪽으로 갈까요?".into(),
                options: vec!["A".into(), "B".into()],
                ..AskQuestion::default()
            };
            let (choice_id, rx) = start_ask(&bot, &[ask]).unwrap();
            ask_left(&bot, &choice_id, rx);
            let row = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.choice.as_ref().is_some_and(|c| c.id == choice_id))
                .unwrap()
                .id;
            answer_choice(&bot, &row, vec![vec!["A".into()]], vec![], vec![], false, vec![], vec![]).unwrap();
            let sent = crate::transcript::choice_by_message(&bot, &row).unwrap().choice.unwrap();
            assert_eq!(sent.delivery, Some(crate::protocol::AnswerDelivery::Queued));
            let first = sent.answer_row.clone().expect("the answer's row");
            let waiting = inbox()
                .lock()
                .unwrap()
                .get(&bot)
                .is_some_and(|q| q.iter().any(|d| d.msg_id.as_deref() == Some(first.as_str())));
            if waiting {
                answer_choice(&bot, &row, vec![vec!["B".into()]], vec![], vec![], false, vec![], vec![]).unwrap();
                let now = crate::transcript::choice_by_message(&bot, &row).unwrap().choice.unwrap();
                assert_ne!(now.answer_row.as_deref(), Some(first.as_str()));
                assert!(crate::transcript::text_of(&bot, &first).is_none(), "the old answer stayed in line");
            } else {
                // Taken at once by an idle bot: it was read, and stays.
                assert!(answer_choice(&bot, &row, vec![vec!["B".into()]], vec![], vec![], false, vec![], vec![]).is_err());
            }
            remove_agent(&bot).unwrap();
        });
    }

    /// "멈춰" kills the CLI, but what it printed on its way out is still read
    /// from the pipe. It came back as a reply under "멈춰", or at the front of
    /// the answer to a message that was waiting.
    #[test]
    fn a_stopped_cli_gets_no_last_word() {
        paths::testing::with_home("stop-tail", || {
            let bot = test_id("tail");
            // The writer leaves the process group, so it outlives the stop: it
            // stands in for output that was still in the pipe when the CLI died.
            fake_bot_running(
                &bot,
                r#"perl -e 'setpgrp(0, 0); select(undef, undef, undef, 1); print qq({"type":"assistant","message":{"content":[{"type":"text","text":"late"}]}}\n)' &
cat <<'EOF'
{"type":"assistant","message":{"content":[{"type":"text","text":"early"}]}}
EOF
exec sleep 5"#,
            );
            send_agent(&bot, "go").unwrap();
            let deadline = Instant::now() + patience(Duration::from_secs(5));
            while !crate::transcript::messages(&bot)
                .iter()
                .any(|m| m.text == "early")
            {
                assert!(Instant::now() < deadline, "the turn never spoke");
                std::thread::sleep(Duration::from_millis(10));
            }
            send_agent(&bot, "멈춰").unwrap();
            std::thread::sleep(Duration::from_millis(1500));
            let rows = crate::transcript::messages(&bot);
            let stop = rows.iter().position(|m| m.text == "멈춰").unwrap();
            assert!(
                rows[stop..].iter().all(|m| m.role != Role::Assistant),
                "{:?}",
                rows.iter()
                    .map(|m| (m.role, m.text.as_str()))
                    .collect::<Vec<_>>()
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// A headless CLI Crew does not know: one process a turn, the prompt as
    /// its last argument. It runs `body`.
    fn fake_one_shot_bot(id: &str, body: &str) {
        paths::write_notifications_enabled(false);
        let home = paths::home_dir();
        let bin = write_fake_cli(&home, "oneshot", &format!("{body}\n"));
        let mut cfg = AgentConfig::new(
            id.into(),
            id.into(),
            vec![bin.display().to_string()],
            Some(home.display().to_string()),
        );
        cfg.headless = true;
        insert_spawned_agent(cfg).unwrap();
    }

    /// npm's codex is a node launcher, and a stop killed only the launcher: the
    /// CLI under it kept working, on the session the next turn resumes. Claude
    /// stays up through a stop; one that is stuck goes the same way (see
    /// `claude_that_ignores_a_stop_is_killed`).
    #[test]
    fn a_stop_ends_the_whole_cli() {
        paths::testing::with_home("stop-group", || {
            let bot = test_id("group");
            let home = paths::home_dir();
            let (armed, outlived) = (home.join("armed"), home.join("outlived"));
            fake_one_shot_bot(
                &bot,
                &format!(
                    "( sleep 3; touch '{}' ) &\ntouch '{}'\nexec sleep 8",
                    outlived.display(),
                    armed.display()
                ),
            );
            send_agent(&bot, "go").unwrap();
            eventually(Duration::from_secs(5), "the CLI never started", || {
                armed.exists()
            });
            interrupt_turn(&bot).unwrap();
            // Longer than the background's sleep, which Windows (slower to stop
            // a process) gets time to be ended before it ends by itself.
            std::thread::sleep(Duration::from_millis(4500));
            assert!(!outlived.exists(), "part of the CLI outlived the stop");
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// A terminal bot's stop ended only its CLI: what the CLI had started kept
    /// running. Windows keeps them in a job (see `adopt_group`). `cmd.exe`
    /// stands in for the CLI.
    #[cfg(windows)]
    #[test]
    fn a_stop_ends_what_a_terminal_bots_cli_started() {
        paths::testing::with_home("stop-pty-group", || {
            paths::write_notifications_enabled(false);
            let bot = test_id("ptygroup");
            let home = paths::home_dir();
            let cfg = AgentConfig::new(
                bot.clone(),
                bot.clone(),
                vec!["cmd.exe".into(), "/c".into(), "ping -n 60 127.0.0.1 > nul".into()],
                Some(home.display().to_string()),
            );
            let session = pty_agent::spawn(&cfg, 80, 24, true, &[]).unwrap();
            let pid = session.inner.lock().unwrap().child.process_id().unwrap();
            assert!(crate::sys::proc::group_of(pid).is_some(), "the CLI is in no job");
            // What the job ends is covered by `a_stop_ends_the_whole_cli`.
            LiveAgent::Pty(session.clone()).kill();
            assert!(
                session.inner.lock().unwrap().child.try_wait().unwrap().is_some(),
                "the CLI outlived the stop"
            );
        });
    }

    /// npm's codex is a node launcher whose native child keeps the output pipe
    /// after a stop. When the pipe closed, the stopped turn's reader waited,
    /// holding the bot's lock, on whatever child was there: the next turn's.
    /// Everything that looked at the bot hung with it.
    #[test]
    fn a_stopped_turn_does_not_wait_on_the_next_one() {
        paths::testing::with_home("stale-wait", || {
            let bot = test_id("launcher");
            let armed = paths::home_dir().join("armed");
            // The writer leaves the process group, so no stop reaches it.
            fake_bot_running(
                &bot,
                &format!(
                    r#"case "$last" in *next*) exec sleep 3 ;; esac
perl -e 'setpgrp(0, 0); select(undef, undef, undef, 0.5)' &
touch '{}'
exec sleep 5"#,
                    armed.display()
                ),
            );
            send_agent(&bot, "first").unwrap();
            eventually(Duration::from_secs(5), "the writer never started", || {
                armed.exists()
            });
            send_agent(&bot, "next please").unwrap();
            interrupt_turn(&bot).unwrap();
            // The writer lets go at 0.5s, and the next turn runs until 3s.
            std::thread::sleep(Duration::from_secs(1));
            let asked = Instant::now();
            let _ = live_status(&bot);
            assert!(
                asked.elapsed() < Duration::from_millis(500),
                "the stopped turn held the bot"
            );
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// A steer stops the turn under way and starts at once, ahead of a message
    /// that was already waiting. That one keeps its place for after.
    #[test]
    fn a_steer_goes_ahead_of_the_queue() {
        paths::testing::with_home("steer", || {
            let bot = test_id("steer");
            let prompt = paths::home_dir().join("prompt");
            let asked = |word: &str| fs::read_to_string(&prompt).is_ok_and(|p| p.contains(word));
            fake_bot_running(&bot, "exec sleep 5");
            send_agent(&bot, "first-turn").unwrap();
            eventually(
                Duration::from_secs(5),
                "the first turn never started",
                || asked("first-turn"),
            );
            send_agent(&bot, "waiting-turn").unwrap();
            send_from_user(&bot, "steered-turn", "steered-turn", true).unwrap();
            // This CLI never reads: it goes once a silent CLI's wait is up.
            eventually(Duration::from_secs(8), "the steer did not start", || {
                asked("steered-turn")
            });
            let first = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.text == "first-turn")
                .unwrap();
            assert!(!first.queued, "the line the CLI never answered went back to waiting");
            let waiting = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.text == "waiting-turn")
                .unwrap();
            assert!(waiting.queued, "the waiting message lost its place");
            clear_inbox(&bot);
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// A start that got in after the halt holds the bot. The steer waits first
    /// in line, not behind the message that was already waiting.
    #[test]
    fn a_steer_that_has_to_wait_is_first_in_line() {
        paths::testing::with_home("steer-line", || {
            paths::write_notifications_enabled(false);
            let bot = test_id("steer-line");
            insert_spawned_agent(AgentConfig::new(
                bot.clone(),
                bot.clone(),
                AgentCli::Claude.default_cmd(),
                None,
            ))
            .unwrap();
            let start = claim_start(&bot).expect("nothing is starting");
            submit_delivery(&bot, "waiting", true, None, TurnOrigin::user()).unwrap();
            steer_delivery(&bot, "steered", "steer-row".into(), &mut VecDeque::new()).unwrap();
            let line: Vec<String> = inbox().lock().unwrap()[&bot]
                .iter()
                .map(|item| item.text.clone())
                .collect();
            assert_eq!(line, ["steered", "waiting"]);
            drop(start);
            clear_inbox(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// Two callers can find a bot idle at once, and only one turn starts. The
    /// other undid the winner's origin and peer on its way out.
    #[test]
    fn a_start_under_way_makes_another_wait() {
        paths::testing::with_home("one-start", || {
            paths::write_notifications_enabled(false);
            let bot = test_id("contended");
            insert_spawned_agent(AgentConfig::new(
                bot.clone(),
                bot.clone(),
                AgentCli::Claude.default_cmd(),
                None,
            ))
            .unwrap();
            let running = TurnOrigin {
            ..TurnOrigin::reply_to("asker")
        };
            set_origin(&bot, running.clone());
            let start = claim_start(&bot).expect("nothing is starting");
            assert!(claim_start(&bot).is_none(), "one start at a time");
            submit_delivery(&bot, "second", true, None, TurnOrigin::user()).unwrap();
            assert_eq!(get_origin(&bot), Some(running));
            assert!(!inbox_is_empty(&bot), "it waits for the start under way");
            drop(start);
            clear_inbox(&bot);
            take_origin(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    fn one_ask(q: &str) -> Vec<AskQuestion> {
        vec![AskQuestion {
            question: q.into(),
            options: vec!["A".into(), "B".into()],
            ..AskQuestion::default()
        }]
    }

    fn card_state(bot: &str, id: &str) -> crate::protocol::ChoiceCard {
        crate::transcript::messages(bot)
            .into_iter()
            .filter_map(|m| m.choice.map(|c| *c))
            .find(|c| c.id == id)
            .expect("the card is in the chat")
    }

    /// `--title` and `--about` sit on the card, and a phone's push names a
    /// card still waiting by its title.
    #[test]
    fn a_card_keeps_its_title_and_about() {
        paths::testing::with_home("ask-title", || {
            paths::write_notifications_enabled(false);
            let bot = test_id("titled");
            claude_bot(&bot);
            let (id, _rx) = start_titled_ask(
                &bot,
                &one_ask("어떻게 보일까요?"),
                Some(" AI 한도 소진 표시 정하기 ".into()),
                Some("   ".into()),
            )
            .unwrap();
            let card = card_state(&bot, &id);
            assert_eq!(card.title.as_deref(), Some("AI 한도 소진 표시 정하기"));
            assert_eq!(card.about, None, "a blank about is none");
            assert_eq!(
                crate::transcript::pending_card_title(&bot).as_deref(),
                Some("AI 한도 소진 표시 정하기")
            );
            // The bot list names the open card for the titlebar notice.
            let listed = || list_agents().into_iter().find(|a| a.id == bot).unwrap();
            assert_eq!(listed().ask_title.as_deref(), Some("AI 한도 소진 표시 정하기"));
            let msg = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.choice.as_ref().is_some_and(|c| c.id == id))
                .unwrap();
            answer_choice(&bot, &msg.id, vec![vec!["A".into()]], vec![], vec![], false, vec![], vec![]).unwrap();
            assert_eq!(crate::transcript::pending_card_title(&bot), None, "an answered card is not waiting");
            assert_eq!(listed().ask_title, None, "an answered card still named");
            remove_agent(&bot).unwrap();
        });
    }

    /// A bot takes back its own card: it shows closed with the reason, the
    /// `crew ask` still waiting on it ends saying so, the user's late answer
    /// is refused, and the question can be asked again.
    #[test]
    fn a_bot_closes_its_own_open_card() {
        paths::testing::with_home("ask-close", || {
            paths::write_notifications_enabled(false);
            let bot = test_id("closer");
            claude_bot(&bot);
            let (id, mut rx) = start_ask(&bot, &one_ask("누가 맡을까요?")).unwrap();
            assert_eq!(crate::transcript::pending_choices(&bot).len(), 1);

            let (closed, question) = ask_close(&bot, None, false, " 구현이 답을 줘서 해결됨 ").unwrap();
            assert_eq!((closed.as_str(), question.as_str()), (id.as_str(), "누가 맡을까요?"));
            let card = card_state(&bot, &id);
            assert_eq!(card.state, crate::protocol::ChoiceState::Closed);
            assert_eq!(card.closed_by_bot.unwrap().reason, "구현이 답을 줘서 해결됨");
            // Nothing waits on it any more: not a notice, not ⌘G, not a push.
            assert!(crate::transcript::pending_choices(&bot).is_empty());
            assert!(!crate::transcript::has_pending_question(&bot, "누가 맡을까요?"));

            match rx.try_recv().expect("the waiting ask hears it") {
                Event::Error { message } => assert!(message.contains("구현이 답을 줘서 해결됨"), "{message}"),
                other => panic!("unexpected {other:?}"),
            }

            // The user answering it afterwards is refused, and nothing reaches the bot.
            let msg = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.choice.as_ref().is_some_and(|c| c.id == id))
                .unwrap();
            let err = answer_choice(&bot, &msg.id, vec![vec!["A".into()]], vec![], vec![], false, vec![], vec![])
                .unwrap_err();
            assert!(err.to_string().contains("the bot closed this card"), "{err}");
            assert!(inbox_is_empty(&bot));

            // The same question may be asked again.
            assert!(start_ask(&bot, &one_ask("누가 맡을까요?")).is_ok());
            remove_agent(&bot).unwrap();
        });
    }

    /// With several open cards a bare close does not guess: it lists them. An id
    /// closes that one; `--last` the newest. Only a bot's own pending card counts.
    #[test]
    fn closing_a_card_names_it_when_there_are_several_and_only_takes_own_pending_ones() {
        paths::testing::with_home("ask-close-many", || {
            paths::write_notifications_enabled(false);
            let [bot, other] = ["closer-a", "closer-b"].map(test_id);
            claude_bot(&bot);
            claude_bot(&other);
            let (first, _rx1) = start_ask(&bot, &one_ask("첫째?")).unwrap();
            let (second, _rx2) = start_ask(&bot, &one_ask("둘째?")).unwrap();
            let (theirs, _rx3) = start_ask(&other, &one_ask("남의 것?")).unwrap();

            let err = ask_close(&bot, None, false, "해결").unwrap_err().to_string();
            assert!(err.contains(&first) && err.contains(&second) && err.contains("첫째?"), "{err}");
            assert!(!err.contains(&theirs), "{err}");
            assert_eq!(crate::transcript::pending_choices(&bot).len(), 2, "nothing was closed");

            // Another bot's card, by id, is not there for this bot.
            let err = ask_close(&bot, Some(&theirs), false, "해결").unwrap_err().to_string();
            assert!(err.contains("no question card"), "{err}");
            assert_eq!(card_state(&other, &theirs).state, crate::protocol::ChoiceState::Pending);

            // The newest, then the named one.
            assert_eq!(ask_close(&bot, None, true, "해결").unwrap().0, second);
            assert_eq!(ask_close(&bot, Some(&first), false, "해결").unwrap().0, first);

            // Already closed, already answered, nothing open, no reason.
            let err = ask_close(&bot, Some(&first), false, "또").unwrap_err().to_string();
            assert!(err.contains("already closed"), "{err}");
            let err = ask_close(&bot, None, false, "또").unwrap_err().to_string();
            assert!(err.contains("no open question card"), "{err}");
            let msg = crate::transcript::messages(&other)
                .into_iter()
                .find(|m| m.choice.as_ref().is_some_and(|c| c.id == theirs))
                .unwrap();
            answer_choice(&other, &msg.id, vec![vec!["A".into()]], vec![], vec![], false, vec![], vec![]).ok();
            let err = ask_close(&other, Some(&theirs), false, "해결").unwrap_err().to_string();
            assert!(err.contains("already answered"), "{err}");
            let (again, _rx4) = start_ask(&other, &one_ask("다시?")).unwrap();
            let err = ask_close(&other, Some(&again), false, "  ").unwrap_err().to_string();
            assert!(err.contains("--reason"), "{err}");
            assert_eq!(card_state(&other, &again).state, crate::protocol::ChoiceState::Pending);

            for id in [&bot, &other] {
                clear_inbox(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// A card's typed answer names a bot as the one it means. With no `crew
    /// ask` left to take it, the answer still goes only to the bot that asked.
    #[test]
    fn a_bot_named_in_an_answer_is_not_told() {
        paths::testing::with_home("answer-named", || {
            paths::write_notifications_enabled(false);
            let [bot, b] = ["answer-bot", "answer-b"].map(test_id);
            for id in [&bot, &b] {
                insert_spawned_agent(AgentConfig::new(
                    id.clone(),
                    id.clone(),
                    AgentCli::Claude.default_cmd(),
                    None,
                ))
                .unwrap();
            }
            let Some(LiveAgent::Headless(session)) = agents().lock().unwrap().get(&bot).cloned()
            else {
                panic!("claude runs headless");
            };
            let ask = AskQuestion {
                question: "누구에게 맡길까요?".into(),
                options: vec!["지금".into(), "나중에".into()],
                ..AskQuestion::default()
            };
            let (choice_id, _rx) = start_ask(&bot, &[ask]).unwrap();
            drop_ask(&choice_id);
            let msg = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.choice.as_ref().is_some_and(|c| c.id == choice_id))
                .unwrap();
            // Busy, so the answer waits in the inbox with whatever it carries.
            session.inner.lock().unwrap().status = AgentStatus::Working;
            let other = format!("@{b} 에게 맡겨 주세요");
            answer_choice(&bot, &msg.id, vec![vec![]], vec![], vec![other.clone()], false, vec![], vec![]).unwrap();
            {
                let map = inbox().lock().unwrap();
                let item = map[&bot].back().expect("the answer waits");
                assert!(item.text.contains(&other), "{}", item.text);
                assert!(item.then.is_empty(), "the named bot was told");
                assert!(!item.text.contains("[crew system]"), "{}", item.text);
            }
            // The card shows the answer, so its user line is marked to stay out of the thread.
            let line = crate::transcript::messages(&bot)
                .into_iter()
                .rev()
                .find(|m| m.role == Role::User)
                .expect("the answer is a user line");
            assert!(line.answer, "{}", line.text);
            assert!(line.text.contains(&other), "{}", line.text);

            session.inner.lock().unwrap().status = AgentStatus::Idle;
            clear_inbox(&bot);
            for id in [&bot, &b] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// "@B 리뷰해줘" waits while the bot is busy, and the user takes it back:
    /// the row goes, nothing waits in the inbox, and B is not told.
    #[test]
    fn a_cancelled_message_never_goes_out() {
        paths::testing::with_home("cancel-queued", || {
            paths::write_notifications_enabled(false);
            let [bot, b] = ["cancel-bot", "cancel-b"].map(test_id);
            for id in [&bot, &b] {
                insert_spawned_agent(AgentConfig::new(
                    id.clone(),
                    id.clone(),
                    AgentCli::Claude.default_cmd(),
                    None,
                ))
                .unwrap();
            }
            let set_status = |id: &str, to: AgentStatus| match agents().lock().unwrap().get(id) {
                Some(LiveAgent::Headless(s)) => s.inner.lock().unwrap().status = to,
                _ => panic!("claude runs headless"),
            };
            // Busy, so the message waits, and a tell to B would wait in B's inbox.
            set_status(&bot, AgentStatus::Working);
            set_status(&b, AgentStatus::Working);
            send_agent(&bot, &format!("@{b} 리뷰해줘")).unwrap();
            let row = crate::transcript::messages(&bot).last().unwrap().clone();
            assert!(row.queued);

            cancel_queued(&bot, &row.id).unwrap();
            assert!(inbox_is_empty(&bot));
            assert!(
                inbox_is_empty(&b),
                "B was named only by the cancelled message"
            );
            assert!(!crate::transcript::messages(&bot)
                .iter()
                .any(|m| m.id == row.id));
            assert!(
                cancel_queued(&bot, &row.id).is_err(),
                "nothing left to cancel"
            );

            for id in [&bot, &b] {
                set_status(id, AgentStatus::Idle);
                remove_agent(id).unwrap();
            }
        });
    }

    /// "@B 리뷰해줘" waits behind another line and the user rewrites it to
    /// "@C 봐줘": it keeps its place and its row says the new text, with the
    /// hint now naming C. Nobody is messaged for it.
    #[test]
    fn an_edited_message_keeps_its_place() {
        paths::testing::with_home("edit-queued", || {
            paths::write_notifications_enabled(false);
            let [bot, b, c] = ["edit-bot", "edit-b", "edit-c"].map(test_id);
            for id in [&bot, &b, &c] {
                insert_spawned_agent(AgentConfig::new(
                    id.clone(),
                    id.clone(),
                    AgentCli::Claude.default_cmd(),
                    None,
                ))
                .unwrap();
            }
            let set_status = |id: &str, to: AgentStatus| match agents().lock().unwrap().get(id) {
                Some(LiveAgent::Headless(s)) => s.inner.lock().unwrap().status = to,
                _ => panic!("claude runs headless"),
            };
            set_status(&bot, AgentStatus::Working);
            send_agent(&bot, &format!("@{b} 리뷰해줘")).unwrap();
            let row = crate::transcript::messages(&bot).last().unwrap().clone();
            send_agent(&bot, "그 다음 거").unwrap();

            let edited = format!("@{c} 봐줘");
            edit_queued(&bot, &row.id, &edited).unwrap();
            {
                let map = inbox().lock().unwrap();
                let q = &map[&bot];
                assert_eq!(q[0].msg_id.as_deref(), Some(row.id.as_str()), "still first");
                assert!(q[0].text.starts_with(&edited), "{}", q[0].text);
                assert!(q[0].text.contains(&c), "the hint names the new teammate");
                assert!(!q[0].text.contains(&b), "and not the old one: {}", q[0].text);
                assert!(q[0].then.is_empty());
            }
            assert!(inbox_is_empty(&b) && inbox_is_empty(&c), "no one was messaged");
            let now = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.id == row.id)
                .unwrap();
            assert_eq!(now.text, edited);
            assert!(now.queued);
            assert!(edit_queued(&bot, "no-such-row", "x").is_err());

            // A row with a secret masked is not all the bot gets: it stays.
            send_agent_shown(&bot, "토큰: ••••", "토큰: s3cret").unwrap();
            let masked = crate::transcript::messages(&bot).last().unwrap().clone();
            assert!(edit_queued(&bot, &masked.id, "토큰: ••••!").is_err());
            {
                let map = inbox().lock().unwrap();
                let item = map[&bot]
                    .iter()
                    .find(|d| d.msg_id.as_deref() == Some(masked.id.as_str()))
                    .unwrap();
                assert_eq!(item.text, "토큰: s3cret");
            }

            set_status(&bot, AgentStatus::Idle);
            clear_inbox(&bot);
            for id in [&bot, &b, &c] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// The user @names a teammate. Crew does not pass the message on: the bot
    /// gets the hint, and the named bot hears nothing unless the bot runs
    /// `crew tell`. Idle or busy, the named bot's inbox and the serial board
    /// stay empty, and nothing goes on the line's own turn.
    #[test]
    fn a_mention_is_not_passed_on_to_the_named_bot() {
        paths::testing::with_home("no-forward", || {
            paths::write_notifications_enabled(false);
            let [bot, b] = ["fwd-bot", "fwd-b"].map(test_id);
            for id in [&bot, &b] {
                insert_spawned_agent(AgentConfig::new(
                    id.clone(),
                    id.clone(),
                    AgentCli::Claude.default_cmd(),
                    None,
                ))
                .unwrap();
            }
            let set_status = |id: &str, to: AgentStatus| match agents().lock().unwrap().get(id) {
                Some(LiveAgent::Headless(s)) => s.inner.lock().unwrap().status = to,
                _ => panic!("claude runs headless"),
            };
            // The bot is busy, so its line waits with everything it carries.
            set_status(&bot, AgentStatus::Working);
            set_status(&b, AgentStatus::Working);
            let text = format!("@{b} 리뷰해줘");
            send_agent(&bot, &text).unwrap();
            {
                let map = inbox().lock().unwrap();
                let item = map[&bot].back().expect("the line waits");
                assert!(item.text.starts_with(&text), "{}", item.text);
                assert!(item.text.contains("[crew system]"), "{}", item.text);
                assert!(item.text.contains("Crew does not send them this message"), "{}", item.text);
                assert!(item.then.is_empty(), "no tell rides on the line");
            }
            assert!(!tells_after(&bot, &b), "nothing waits to go to the named bot");
            assert!(inbox_is_empty(&b), "the named bot got nothing");

            // The bot's turn ends. Still nothing for the named bot.
            set_status(&bot, AgentStatus::Idle);
            advance_serial(&bot);
            assert!(inbox_is_empty(&b), "the named bot got nothing");
            assert!(
                crate::transcript::messages(&b)
                    .iter()
                    .all(|m| m.from != "user"),
                "no line in the named bot's chat"
            );
            assert!(
                crate::transcript::messages(&bot)
                    .iter()
                    .all(|m| m.from != format!("to:{b}")),
                "no receipt of a send in the bot's chat"
            );

            // A tell the bot runs itself still goes out after its turn.
            defer_tell(&bot, &b, &bot, "리뷰해 줘", None);
            assert!(tells_after(&bot, &b));
            advance_serial(&bot);
            assert!(!inbox_is_empty(&b), "the bot's own tell goes out");

            set_status(&bot, AgentStatus::Idle);
            set_status(&b, AgentStatus::Idle);
            clear_inbox(&bot);
            clear_inbox(&b);
            for id in [&bot, &b] {
                remove_agent(id).unwrap();
            }
        });
    }

    fn headless_status(id: &str, to: AgentStatus) {
        match agents().lock().unwrap().get(id) {
            Some(LiveAgent::Headless(s)) => s.inner.lock().unwrap().status = to,
            _ => panic!("runs headless"),
        }
    }

    /// `crew tell --now` from a bot mid-turn: it does not wait for that turn,
    /// and the working teammate stops and starts on it at once.
    #[test]
    fn a_tell_now_cuts_into_the_teammates_turn() {
        paths::testing::with_home("tell-now", || {
            let lead = test_id("lead");
            let worker = test_id("worker");
            let calls = paths::home_dir().join("calls");
            fake_one_shot_bot(
                &worker,
                &format!(
                    "for a; do last=$a; done\nprintf '%s\\n---\\n' \"$last\" >> '{}'\nexec sleep 5",
                    calls.display()
                ),
            );
            claude_bot(&lead);
            send_agent(&worker, "머지까지 해 주세요").unwrap();
            eventually(Duration::from_secs(5), "the first turn never started", || {
                fs::read_to_string(&calls).is_ok_and(|c| c.contains("머지까지"))
            });
            headless_status(&lead, AgentStatus::Working);

            let note = wait_note(&worker).expect("a working bot makes a tell wait");
            assert!(note.contains("--now"), "{note}");

            assert_eq!(tell_with(&lead, &worker, "머지하지 마세요", true).unwrap(), None);
            eventually(Duration::from_secs(5), "the tell never cut in", || {
                fs::read_to_string(&calls).is_ok_and(|c| c.contains("머지하지 마세요"))
            });
            assert!(!tells_after(&lead, &worker), "it did not wait for the lead's turn");

            headless_status(&lead, AgentStatus::Idle);
            interrupt_turn(&worker).unwrap();
            take_origin(&lead);
            for id in [&lead, &worker] {
                clear_inbox(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// A tell to a bot that can start on it says nothing more.
    #[test]
    fn a_tell_to_a_free_bot_has_no_wait_note() {
        paths::testing::with_home("tell-free", || {
            let bot = test_id("free");
            claude_bot(&bot);
            assert_eq!(wait_note(&bot), None);
            headless_status(&bot, AgentStatus::Blocked);
            assert!(wait_note(&bot).unwrap().contains("approval"));
            headless_status(&bot, AgentStatus::Idle);
            remove_agent(&bot).unwrap();
        });
    }

    /// Two reports from one teammate wait while the bot is busy. They go as one
    /// turn, the later marked as replacing the earlier; another teammate's
    /// tell keeps its own turn and its place.
    #[test]
    fn a_teammates_waiting_tells_go_as_one_turn() {
        paths::testing::with_home("tell-merge", || {
            let bot = test_id("lead");
            let a = test_id("snow");
            let b = test_id("moon");
            for id in [&bot, &a, &b] {
                claude_bot(id);
            }
            headless_status(&bot, AgentStatus::Working);
            let asked = |from: &str| TurnOrigin {
                ..TurnOrigin::reply_to(from)
            };
            for (from, text) in [(&a, "미리보기 올렸어요"), (&b, "리뷰 끝"), (&a, "미리보기 다시 올렸어요")] {
                tell_agent_origin(from, &bot, text, Some(asked(from)), false, &mut VecDeque::new())
                    .unwrap();
            }
            headless_status(&bot, AgentStatus::Idle);

            let run = next_run(&bot);
            assert_eq!(run.len(), 2, "both of snow's");
            let text = run_text(&run);
            let first = text.find("미리보기 올렸어요").unwrap();
            let later = text.find("미리보기 다시 올렸어요").unwrap();
            assert!(first < later, "{text}");
            assert!(text.contains("it replaces that"), "{text}");
            assert_eq!(run_origin(&run).reply_agent.as_deref(), Some(a.as_str()));
            let rest = next_run(&bot);
            assert_eq!(rest.len(), 1);
            assert!(rest[0].text.contains("리뷰 끝"));

            take_origin(&bot);
            for id in [&bot, &a, &b] {
                clear_inbox(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// A teammate that already ran `crew tell` to the bot its reply goes to
    /// does not send that bot its reply too: it stays in the chat as a
    /// record, and goes into no prompt.
    #[test]
    fn a_reply_after_a_tell_back_is_only_a_record() {
        paths::testing::with_home("tell-then-reply", || {
            let lead = test_id("lead");
            let worker = test_id("worker");
            for id in [&lead, &worker] {
                claude_bot(id);
            }
            let origin = TurnOrigin {
                from: lead.clone(),
                reply_agent: Some(lead.clone()),
                ..TurnOrigin::default()
            };
            set_origin(&worker, origin.clone());
            let sealed = |text: &str| {
                let row = crate::transcript::push_system(&worker, "crew", "x", None);
                ChatMessage {
                    role: Role::Assistant,
                    text: text.into(),
                    ..row
                }
            };
            defer_tell(&worker, &lead, &worker, "PR #12 머지했어요", Some(origin.clone()));
            on_assistant_sealed(&worker, &sealed("머지 끝났어요"));
            assert!(crate::transcript::messages(&lead)
                .iter()
                .any(|m| m.text == "머지 끝났어요"), "the reply stays as a record");
            assert!(take_handoff_from(&lead, &worker).is_none(), "and goes into no prompt");

            clear_serial_after(&worker);
            on_assistant_sealed(&worker, &sealed("다음 것도 끝났어요"));
            assert!(take_handoff_from(&lead, &worker).is_some(), "without a tell it still goes");

            take_origin(&worker);
            for id in [&lead, &worker] {
                clear_inbox(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// `crew tell --fyi` starts no turn. A reply from the same bot does not
    /// replace it, and the receiver reads it with its next message.
    #[test]
    fn a_fyi_waits_for_the_next_prompt() {
        paths::testing::with_home("tell-fyi", || {
            let lead = test_id("lead");
            let worker = test_id("worker");
            let calls = paths::home_dir().join("calls");
            fake_one_shot_bot(
                &worker,
                &format!(
                    "for a; do last=$a; done\nprintf '%s\\n---\\n' \"$last\" >> '{}'\necho 네",
                    calls.display()
                ),
            );
            claude_bot(&lead);

            let note = tell_fyi(&lead, &worker, "규칙: PR은 스쿼시로 머지해요").unwrap();
            assert!(note.unwrap().contains("no answer comes back"));
            assert!(inbox_is_empty(&worker), "no turn for a note");
            assert!(!agent_busy(&worker).unwrap());
            enqueue_handoff(&worker, &lead, "앞 일은 끝났어요", None);
            assert!(take_handoff_from(&worker, &lead).is_some(), "the reply is its own");

            send_agent(&worker, "다음 일 해 주세요").unwrap();
            eventually(Duration::from_secs(5), "the next prompt never ran", || {
                fs::read_to_string(&calls).is_ok_and(|c| c.contains("다음 일"))
            });
            let prompt = fs::read_to_string(&calls).unwrap();
            assert!(prompt.contains(&format!("[crew fyi from:{lead}]")), "{prompt}");
            assert!(prompt.contains("스쿼시로 머지"), "{prompt}");
            wait_idle(&worker);
            assert!(take_handoffs(&worker).is_empty(), "read once");
            assert!(tell_fyi(&lead, "team/acc", "x").is_err(), "this PC only");

            for id in [&lead, &worker] {
                clear_inbox(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// A note not read yet lives in the waits file as well, so a restart
    /// before the next prompt does not lose it. After the restart it still
    /// starts no turn, goes on the next prompt once, and leaves the file.
    #[test]
    fn a_fyi_outlives_a_restart_and_goes_once() {
        paths::testing::with_home("tell-fyi-restart", || {
            let lead = test_id("lead");
            let worker = test_id("worker");
            let calls = paths::home_dir().join("calls");
            fake_one_shot_bot(
                &worker,
                &format!(
                    "for a; do last=$a; done\nprintf '%s\\n---\\n' \"$last\" >> '{}'\necho 네",
                    calls.display()
                ),
            );
            claude_bot(&lead);

            tell_fyi(&lead, &worker, "규칙: PR은 스쿼시로 머지해요").unwrap();
            let saved = load_waits(&worker).fyis;
            assert_eq!(saved.len(), 1, "on disk before it is read");
            assert_eq!(saved[0].from, lead);

            // The daemon goes down: memory is gone, the file stays.
            pending_handoffs().lock().unwrap().remove(&worker);
            let cfg = Config {
                agents: vec![configs().lock().unwrap().get(&worker).cloned().unwrap()],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);
            assert!(inbox_is_empty(&worker), "no turn for a note after a restart");
            assert!(!agent_busy(&worker).unwrap());
            assert!(!calls.exists(), "nothing ran");

            send_agent(&worker, "다음 일 해 주세요").unwrap();
            eventually(Duration::from_secs(5), "the next prompt never ran", || {
                fs::read_to_string(&calls).is_ok_and(|c| c.contains("다음 일"))
            });
            let prompt = fs::read_to_string(&calls).unwrap();
            assert!(prompt.contains(&format!("[crew fyi from:{lead}]")), "{prompt}");
            assert!(prompt.contains("스쿼시로 머지"), "{prompt}");
            wait_idle(&worker);
            assert!(load_waits(&worker).fyis.is_empty(), "gone from the file once sent");

            // Another restart and another prompt do not bring it back.
            stop_chats(&cfg);
            restore_transcripts(&cfg);
            assert!(take_handoffs(&worker).is_empty(), "read once");
            fs::remove_file(&calls).unwrap();
            send_agent(&worker, "그다음 일").unwrap();
            eventually(Duration::from_secs(5), "the second prompt never ran", || {
                fs::read_to_string(&calls).is_ok_and(|c| c.contains("그다음 일"))
            });
            // The chat history a one-shot CLI reads still shows the row; the
            // note itself is not attached again.
            let prompt = fs::read_to_string(&calls).unwrap();
            assert!(
                !prompt.contains(&format!("[crew fyi from:{lead}]")),
                "sent twice: {prompt}"
            );
            wait_idle(&worker);

            for id in [&lead, &worker] {
                clear_inbox(id);
                remove_agent(id).unwrap();
            }
        });
    }

    fn claude_bot(id: &str) {
        insert_spawned_agent(AgentConfig::new(
            id.into(),
            id.into(),
            AgentCli::Claude.default_cmd(),
            None,
        ))
        .unwrap();
    }

    /// A bot blocked on "진행할까요?" moves on to something else without an
    /// answer: what waited on that turn goes out then, instead of waiting on
    /// the new turn and dying with it on a stop.
    #[test]
    fn a_blocked_turn_left_unanswered_lets_its_followers_go() {
        paths::testing::with_home("blocked-moved-on", || {
            let [bot, builder] = ["moved-bot", "moved-builder"].map(test_id);
            fake_bot_running(&bot, "exec sleep 2");
            claude_bot(&builder);
            headless_status(&builder, AgentStatus::Working);
            set_live_status(&bot, AgentStatus::Blocked);
            defer_tell(&bot, &builder, &bot, "구현해줘", None);

            tell_agent("someone", &bot, "다른 일 좀").unwrap();
            assert!(agent_busy(&bot).unwrap(), "the new turn is under way");
            assert!(!inbox_is_empty(&builder), "the tell waited on the new turn");

            interrupt_turn(&bot).unwrap();
            headless_status(&builder, AgentStatus::Idle);
            clear_inbox(&builder);
            wait_idle(&bot);
            for id in [&bot, &builder] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// A reply in words to a blocked bot answers it, as Allow does: the turn
    /// goes on, and the teammates its message named and the tells it ran wait
    /// on the answer's turn instead of being dropped or sent before it.
    #[test]
    fn answering_a_blocked_bot_in_words_keeps_what_waited() {
        paths::testing::with_home("blocked-words", || {
            let [bot, reviewer, builder] =
                ["words-bot", "words-reviewer", "words-builder"].map(test_id);
            fake_bot_running(&bot, "exec sleep 2");
            for id in [&reviewer, &builder] {
                claude_bot(id);
                headless_status(id, AgentStatus::Working);
            }
            set_live_status(&bot, AgentStatus::Blocked);
            queue_serial_after(
                &bot,
                VecDeque::from([SerialJob {
                    to: reviewer.clone(),
                    kind: SerialKind::Tell {
                        from: "user".into(),
                        text: "리뷰해줘".into(),
                        origin: Some(TurnOrigin::reply_to(&bot)),
                    },
                }]),
            );
            defer_tell(&bot, &builder, &bot, "구현해줘", None);

            send_agent(&bot, "응, 진행해").unwrap();
            assert!(agent_busy(&bot).unwrap(), "the answer's turn is under way");
            assert!(
                tells_after(&bot, &reviewer),
                "the named teammate was dropped"
            );
            assert!(tells_after(&bot, &builder));
            assert!(inbox_is_empty(&reviewer) && inbox_is_empty(&builder));

            interrupt_turn(&bot).unwrap();
            for id in [&reviewer, &builder] {
                headless_status(id, AgentStatus::Idle);
                clear_inbox(id);
            }
            wait_idle(&bot);
            for id in [&bot, &reviewer, &builder] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// Allow clicked while the CLI is still on its way out queues the
    /// "Continue." turn. What waited on the blocked turn waits on that one,
    /// not on the CLI's exit.
    #[test]
    fn allow_during_the_cli_tail_keeps_followers_for_the_turn_it_continues() {
        paths::testing::with_home("allow-tail", || {
            let [bot, builder] = ["allow-bot", "allow-builder"].map(test_id);
            let prompt = paths::home_dir().join("prompt");
            fake_bot_running(
                &bot,
                r#"case "$last" in *Continue*) exec sleep 1 ;; esac
cat <<'EOF'
{"type":"assistant","message":{"content":[{"type":"text","text":"지울까요?"}]}}
{"type":"result","subtype":"success"}
EOF
exec sleep 1"#,
            );
            claude_bot(&builder);
            headless_status(&builder, AgentStatus::Working);
            send_agent(&bot, "정리해줘").unwrap();
            eventually(Duration::from_secs(5), "the reply never came", || {
                told(&bot, "지울까요?")
            });
            // The reply is in and the CLI is on its way out: blocked on a card.
            let ask = crate::transcript::messages(&bot).pop().unwrap();
            crate::transcript::set_approval(&bot, &ask.id, crate::protocol::ApprovalState::Pending);
            set_live_status(&bot, AgentStatus::Blocked);
            defer_tell(&bot, &builder, &bot, "구현해줘", None);

            approve_agent(&bot, true, false).unwrap();
            eventually(Duration::from_secs(5), "Continue never started", || {
                fs::read_to_string(&prompt)
                    .unwrap_or_default()
                    .contains("Continue")
            });
            assert!(
                inbox_is_empty(&builder),
                "the tell went before the approved turn"
            );
            eventually(Duration::from_secs(5), "the tell never went", || {
                !inbox_is_empty(&builder)
            });

            headless_status(&builder, AgentStatus::Idle);
            clear_inbox(&builder);
            wait_idle(&bot);
            for id in [&bot, &builder] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// A message refused because the bot's inbox is full did not reach it, so
    /// the teammates it named do not answer it either.
    #[test]
    fn a_refused_message_sends_nobody_it_named() {
        paths::testing::with_home("refused", || {
            paths::write_notifications_enabled(false);
            let [bot, reviewer] = ["full-bot", "full-reviewer"].map(test_id);
            for id in [&bot, &reviewer] {
                claude_bot(id);
                headless_status(id, AgentStatus::Working);
            }
            for i in 0..MAX_INBOX {
                let mut none = VecDeque::new();
                enqueue_delivery(
                    &bot,
                    &i.to_string(),
                    true,
                    None,
                    false,
                    TurnOrigin::user(),
                    &mut none,
                )
                .unwrap();
            }
            let text = format!("@{reviewer} 봐줘");
            assert!(send_agent(&bot, &text).is_err(), "the inbox is full");
            assert!(
                !told(&reviewer, &text),
                "the teammate answered a refused message"
            );

            for id in [&bot, &reviewer] {
                headless_status(id, AgentStatus::Idle);
                clear_inbox(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// "@B @C" while terminal bot B is busy: B's turn queues, carrying C. When
    /// B's terminal exits, nothing queued there starts, and C still answers.
    #[test]
    fn the_rest_of_a_chain_goes_on_past_a_bot_that_exited() {
        paths::testing::with_home("exited", || {
            paths::write_notifications_enabled(false);
            let [term, c] = ["exit-term", "exit-c"].map(test_id);
            insert_spawned_agent(AgentConfig::new(
                term.clone(),
                term.clone(),
                vec!["cat".into()],
                Some(paths::home_dir().display().to_string()),
            ))
            .unwrap();
            claude_bot(&c);
            headless_status(&c, AgentStatus::Working);
            let mut then = VecDeque::from([SerialJob {
                to: c.clone(),
                kind: SerialKind::Tell {
                    from: "user".into(),
                    text: "같이 봐줘".into(),
                    origin: Some(TurnOrigin::reply_to("chat-a")),
                },
            }]);
            let origin = TurnOrigin::reply_to("chat-a");
            enqueue_delivery(&term, "같이 봐줘", true, None, false, origin, &mut then).unwrap();
            match agents().lock().unwrap().get(&term) {
                Some(LiveAgent::Pty(s)) => s.inner.lock().unwrap().status = AgentStatus::Exited,
                _ => panic!("cat runs on a terminal"),
            }

            pump_inbox(&term);
            assert!(told(&c, "같이 봐줘"), "C waited on a bot that is gone");

            headless_status(&c, AgentStatus::Idle);
            clear_inbox(&c);
            for id in [&term, &c] {
                remove_agent(id).unwrap();
            }
        });
    }

    #[test]
    fn a_stop_takes_the_approval_card_down() {
        paths::testing::with_home("blocked-stop", || {
            paths::write_notifications_enabled(false);
            let bot = test_id("blocked");
            insert_spawned_agent(AgentConfig::new(
                bot.clone(),
                bot.clone(),
                AgentCli::Claude.default_cmd(),
                None,
            ))
            .unwrap();
            let ask = crate::transcript::push_system(&bot, "crew", "삭제할까요?", None);
            crate::transcript::set_approval(&bot, &ask.id, crate::protocol::ApprovalState::Pending);
            set_live_status(&bot, AgentStatus::Blocked);

            interrupt_turn(&bot).unwrap();
            assert!(crate::transcript::pending_approval(&bot).is_none());
            assert_eq!(live_status(&bot).unwrap(), AgentStatus::Idle);
            remove_agent(&bot).unwrap();
        });
    }

    /// The stop seals what the reply got to. Read as a question, the cut-off
    /// words left the bot blocked on a card right after the user stopped it.
    #[test]
    fn a_reply_cut_off_by_a_stop_is_not_a_question() {
        paths::testing::with_home("stopped-ask", || {
            paths::write_notifications_enabled(false);
            let bot = test_id("stopped");
            insert_spawned_agent(AgentConfig::new(
                bot.clone(),
                bot.clone(),
                AgentCli::Claude.default_cmd(),
                None,
            ))
            .unwrap();
            let Some(LiveAgent::Headless(session)) = agents().lock().unwrap().get(&bot).cloned()
            else {
                panic!("claude runs headless");
            };
            set_origin(&bot, TurnOrigin::user());
            headless::interrupt(&session);
            let cut = crate::transcript::push_system(&bot, "crew", "x", None);
            let reply = ChatMessage {
                role: Role::Assistant,
                text: "파일을 지우기 전에 확인해도 될까".into(),
                ..cut
            };
            on_assistant_sealed(&bot, &reply);
            assert!(crate::transcript::pending_approval(&bot).is_none());
            assert_eq!(live_status(&bot).unwrap(), AgentStatus::Idle);
            take_origin(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// A copy speaks on its own. The note names the original and is not judged
    /// as an approval. A shell has no CLI to ask, so it stays quiet.
    ///
    /// The holder is `sh -c`, not `sleep`. A custom headless turn appends the
    /// prompt as the last argument, and `sleep` treats that as a time and exits.
    #[cfg_attr(windows, ignore = "windows port: turn and mtime helpers need a shell or an append-opened file")]
    #[test]
    fn a_cloned_headless_bot_asks_what_to_take() {
        paths::testing::with_home("clone-greet", || {
            paths::write_notifications_enabled(false);
            let src = test_id("src");
            let mut cfg = AgentConfig::new(
                src.clone(),
                "리뷰어".into(),
                vec!["/bin/sh".into(), "-c".into(), "sleep 30".into()],
                None,
            );
            cfg.headless = true;
            insert_spawned_agent(cfg).unwrap();
            let new_id = clone_agent(&src, None, Default::default()).unwrap();
            let check = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let deadline = std::time::Instant::now() + patience(std::time::Duration::from_secs(2));
                while !headless_child_started(&new_id) {
                    if std::time::Instant::now() > deadline {
                        panic!("the copy's turn never started");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                let prompt = prompts()
                    .lock()
                    .unwrap()
                    .get(&new_id)
                    .and_then(|q| q.first().cloned())
                    .expect("the copy is asked");
                assert!(
                    prompt.text.contains("duplicated from 리뷰어"),
                    "{}",
                    prompt.text
                );
                assert!(prompt.text.starts_with("[crew system]"));
                assert!(prompt.origin.skip_judgment);
            }));
            let _ = remove_agent(&new_id);
            let _ = remove_agent(&src);
            if let Err(payload) = check {
                std::panic::resume_unwind(payload);
            }
        });
    }

    #[cfg_attr(windows, ignore = "windows port: a shell bot needs a pty, and this one is flaky")]
    #[test]
    fn a_cloned_shell_stays_quiet() {
        paths::testing::with_home("clone-shell", || {
            let src = test_id("sh");
            insert_spawned_agent(AgentConfig::new(
                src.clone(),
                "터미널".into(),
                vec!["cat".into()],
                None,
            ))
            .unwrap();
            let new_id = clone_agent(&src, None, Default::default()).unwrap();
            assert!(prompts().lock().unwrap().get(&new_id).is_none());
            assert_eq!(live_status(&new_id).unwrap(), AgentStatus::Idle);
            remove_agent(&new_id).unwrap();
            remove_agent(&src).unwrap();
        });
    }

    /// Without a choice a clone takes what it always took: face, routines and
    /// memory, not the chat. Each part turned off is the only one left out.
    #[test]
    fn a_clone_leaves_out_only_the_parts_turned_off() {
        use crate::protocol::CloneParts;
        paths::testing::with_home("clone-parts", || {
            let src = test_id("src");
            let face = paths::home_dir().join("face.png");
            fs::write(&face, b"\x89PNG\r\n\x1a\n0000").unwrap();
            let mut cfg = AgentConfig::new(src.clone(), "원본".into(), vec!["cat".into()], None);
            cfg.avatar = Some(face.display().to_string());
            cfg.routines =
                vec![Routine::new("아침".into(), "0 8 * * *".into(), "보고해".into()).unwrap()];
            insert_spawned_agent(cfg).unwrap();
            crate::memory::write(&src, "배포는 금요일").unwrap();
            crate::transcript::push_user(&src, "user", "어제 시킨 일");

            let check = |parts: CloneParts| {
                let id = clone_agent(&src, None, parts).unwrap();
                let cfg = clone_agent_cfg(&id).unwrap();
                assert_eq!(cfg.avatar.is_some(), parts.avatar, "avatar {parts:?}");
                assert_eq!(
                    cfg.routines.len(),
                    usize::from(parts.routines),
                    "routines {parts:?}"
                );
                let memory = crate::memory::read(&id);
                assert_eq!(
                    memory.contains("배포는 금요일"),
                    parts.memory,
                    "memory {parts:?}"
                );
                assert!(
                    crate::transcript::messages(&id).is_empty(),
                    "a terminal's chat stays behind {parts:?}"
                );
                id
            };
            let all = check(CloneParts::default());
            let routines = clone_agent_cfg(&all).unwrap().routines;
            let original = clone_agent_cfg(&src).unwrap().routines;
            assert_ne!(
                routines[0].id, original[0].id,
                "a copied routine is its own"
            );
            let mut made = vec![all];
            for parts in [
                CloneParts {
                    avatar: false,
                    ..CloneParts::default()
                },
                CloneParts {
                    routines: false,
                    ..CloneParts::default()
                },
                CloneParts {
                    memory: false,
                    ..CloneParts::default()
                },
                // A terminal has no CLI to tell, so its chat never comes along.
                CloneParts {
                    chat: true,
                    ..CloneParts::default()
                },
            ] {
                made.push(check(parts));
            }
            for id in made.iter().chain([&src]) {
                remove_agent(id).unwrap();
            }
        });
    }

    /// A clone that brings the chat shows it, minus what still waits on the
    /// original, and its first CLI session reads it. That session is its own.
    #[test]
    fn a_clone_with_the_chat_tells_its_cli() {
        use crate::protocol::CloneParts;
        paths::testing::with_home("clone-chat", || {
            let src = test_id("src");
            fake_bot(&src, "안녕하세요");
            crate::headless::save_session(&src, "original-session", &paths::home_dir()).unwrap();
            crate::transcript::push_user(&src, "user", "배포는 금요일에 해요");
            let queued = crate::transcript::push_user(&src, "user", "아직 안 보낸 말");
            crate::transcript::set_queued(&src, &queued.id, true);

            // One stand-in CLI keeps the last prompt, so the copies take turns.
            let prompt_file = paths::home_dir().join("prompt");
            let plain = clone_agent(&src, None, CloneParts::default()).unwrap();
            eventually(
                Duration::from_secs(5),
                "the plain copy never greeted",
                || prompt_file.exists(),
            );
            wait_idle(&plain);
            let first = fs::read_to_string(&prompt_file).unwrap();
            assert!(!first.contains("[crew recap]"), "{first}");
            assert!(first.contains("this chat is empty"), "{first}");
            fs::remove_file(&prompt_file).unwrap();
            let carried = clone_agent(
                &src,
                None,
                CloneParts {
                    chat: true,
                    ..CloneParts::default()
                },
            )
            .unwrap();
            let check = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let texts = |id: &str| -> Vec<String> {
                    crate::transcript::messages(id)
                        .into_iter()
                        .map(|m| m.text)
                        .collect()
                };
                assert!(
                    !texts(&plain).iter().any(|t| t.contains("배포는")),
                    "default stays empty"
                );
                let rows = texts(&carried);
                assert!(rows.iter().any(|t| t == "배포는 금요일에 해요"), "{rows:?}");
                assert!(!rows.iter().any(|t| t.contains("아직 안 보낸")), "{rows:?}");

                let heard =
                    || fs::read_to_string(&prompt_file).is_ok_and(|p| p.contains("[crew recap]"));
                eventually(
                    Duration::from_secs(5),
                    "the copy's CLI never got the chat",
                    heard,
                );
                let prompt = fs::read_to_string(&prompt_file).unwrap();
                assert!(prompt.contains("배포는 금요일에 해요"), "{prompt}");
                assert!(!prompt.contains("아직 안 보낸"), "{prompt}");
                assert!(
                    prompt.contains("conversation so far were copied"),
                    "{prompt}"
                );
                wait_idle(&carried);
                assert_ne!(
                    crate::headless::load_session(&carried).as_deref(),
                    Some("original-session"),
                    "the copy never resumes the original's session"
                );
            }));
            for id in [&carried, &plain, &src] {
                let _ = remove_agent(id);
            }
            if let Err(payload) = check {
                std::panic::resume_unwind(payload);
            }
        });
    }

    /// A clone takes the original's marks and lines as they are, and leaves the
    /// original's alone. Without the chat a mark has no reply to go to.
    #[test]
    fn a_clone_takes_the_feedback_as_it_is() {
        use crate::protocol::CloneParts;
        paths::testing::with_home("clone-feedback", || {
            let src = test_id("src");
            fake_bot(&src, "안녕하세요");
            crate::feedback::rate(&src, "m1", Some(false), "너무 길어요", "세 가지 방법을…").unwrap();
            crate::feedback::rate(&src, "m2", Some(true), "", "PR 올렸어요.").unwrap();
            crate::feedback::update(&src, |fb| {
                fb.lessons.push(crate::feedback::Lesson {
                    id: "L1".into(),
                    text: "결론부터 말하기".into(),
                    count: 2,
                    ..Default::default()
                });
                fb.marks[0].lesson = Some("L1".into());
                Ok(())
            })
            .unwrap();
            let before = crate::feedback::get(&src);

            let plain = clone_agent(&src, None, CloneParts::default()).unwrap();
            let with_chat =
                clone_agent(&src, None, CloneParts { chat: true, ..CloneParts::default() }).unwrap();
            let without = clone_agent(&src, None, CloneParts { feedback: false, ..CloneParts::default() }).unwrap();
            let check = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                assert_eq!(crate::feedback::get(&src), before, "the original is not changed");
                let copy = crate::feedback::get(&plain);
                assert_eq!(copy.lessons, before.lessons);
                assert_eq!(copy.marks.len(), 2);
                assert!(copy.marks.iter().all(|m| m.gone), "no chat, nothing to go to");
                assert_eq!(copy.marks[0].lesson.as_deref(), Some("L1"));
                let kept = crate::feedback::get(&with_chat);
                assert_eq!(kept.lessons, before.lessons);
                assert_eq!(kept.marks, before.marks, "with the chat the marks are as they were");
                assert!(crate::feedback::get(&without).marks.is_empty());
            }));
            for id in [&without, &with_chat, &plain, &src] {
                let _ = remove_agent(id);
            }
            if let Err(payload) = check {
                std::panic::resume_unwind(payload);
            }
        });
    }

    /// A template's bot: its id is in its group before the bot exists, and it
    /// is registered with its role and face, so no list ever shows it outside
    /// the group or without them. A bad color makes nothing.
    #[test]
    fn a_bot_made_into_its_group_belongs_to_it_from_the_start() {
        paths::testing::with_home("made-into-group", || {
            let id = test_id("lead");
            crate::groups::save(&[crate::groups::SidebarGroup {
                id: "g-team".into(),
                name: "팀".into(),
                collapsed: false,
                items: vec![format!("agent:{id}")],
                path: None,
                lead: Some(id.clone()),
                worktree: crate::groups::WorktreeChoice::Off,
            }])
            .unwrap();
            add_agent_with(
                id.clone(),
                "리드".into(),
                vec!["cat".into()],
                None,
                None,
                None,
                false,
                true,
                BotLook {
                    role: Some("일을 나눠 맡겨요".into()),
                    description: None,
                    shape: Some(AvatarShape::Crown),
                    color: Some("#FF6A00".into()),
                    group: None,
                },
            )
            .unwrap();
            let info = list_agents().into_iter().find(|a| a.id == id).expect("listed");
            assert_eq!(info.role.as_deref(), Some("일을 나눠 맡겨요"));
            assert_eq!(info.avatar_shape, Some(AvatarShape::Crown));
            assert_eq!(info.avatar_color.as_deref(), Some("#ff6a00"));
            assert_eq!(
                crate::groups::folder_of(&id).map(|g| g.id).as_deref(),
                Some("g-team"),
                "in its group from the start"
            );

            let bad = test_id("bad");
            let made = add_agent_with(
                bad.clone(),
                "색 틀림".into(),
                vec!["cat".into()],
                None,
                None,
                None,
                false,
                true,
                BotLook {
                    color: Some("nope".into()),
                    ..BotLook::default()
                },
            );
            assert!(made.is_err());
            assert!(!known_agent(&bad), "a bad color made a bot");
            remove_agent(&id).unwrap();
        });
    }

    /// A new bot asks what to take on, unless it is made quiet: a bot from a
    /// template has its role, and its first turn waits for its group.
    #[cfg(unix)]
    #[test]
    fn a_quiet_new_bot_does_not_ask() {
        use std::os::unix::fs::PermissionsExt;
        paths::testing::with_home("add-quiet", || {
            paths::write_notifications_enabled(false);
            let home = paths::home_dir();
            let calls = home.join("calls");
            let bin = home.join("oneshot");
            fs::write(
                &bin,
                format!(
                    "#!/bin/sh\nfor a; do last=$a; done\nprintf '%s\\n' \"$last\" >> '{}'\necho 네\n",
                    calls.display()
                ),
            )
            .unwrap();
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
            let cmd = vec![bin.display().to_string()];
            let cwd = Some(home.display().to_string());
            let quiet = test_id("quiet");
            add_agent(
                quiet.clone(),
                "조용".into(),
                cmd.clone(),
                cwd.clone(),
                None,
                None,
                true,
                true,
            )
            .unwrap();
            std::thread::sleep(Duration::from_millis(300));
            assert!(!calls.exists(), "a quiet bot ran a turn");
            assert!(inbox_is_empty(&quiet));

            let asks = test_id("asks");
            add_agent(
                asks.clone(),
                "묻는 봇".into(),
                cmd,
                cwd,
                None,
                None,
                true,
                false,
            )
            .unwrap();
            eventually(Duration::from_secs(5), "a new bot never asked", || {
                fs::read_to_string(&calls).is_ok_and(|c| c.contains("just created"))
            });
            wait_idle(&asks);
            for id in [&quiet, &asks] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// Only the lead made with its group onboards the team, once, after it
    /// leads (the group's folder read as a project, or a group with nothing
    /// to read asked what to make). A lead made later in the group settings
    /// gets the usual first turn, and a bot made lead gets none; either sits
    /// first in its group.
    // Unix only: chmods its stand-in CLI with `PermissionsExt`; Windows decides what runs by the file name.
    #[cfg(unix)]
    #[test]
    fn only_a_lead_made_with_its_group_onboards() {
        use crate::protocol::NewBot;
        use std::os::unix::fs::PermissionsExt;
        paths::testing::with_home("lead-onboard", || {
            paths::write_notifications_enabled(false);
            let home = paths::home_dir();
            let calls = home.join("calls");
            let bin = home.join("oneshot");
            fs::write(
                &bin,
                format!(
                    "#!/bin/sh\nfor a; do last=$a; done\nprintf '%s\\n<<end>>\\n' \"$last\" >> '{}'\necho 네\n",
                    calls.display()
                ),
            )
            .unwrap();
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
            let bot = |name: &str| NewBot {
                name: name.into(),
                cmd: vec![bin.display().to_string()],
                headless: true,
                ..NewBot::default()
            };
            let turns = || fs::read_to_string(&calls).unwrap_or_default();
            let count = |words: &str| turns().split("<<end>>").filter(|t| t.contains(words)).count();
            let project = home.join("app-launch");
            fs::create_dir_all(&project).unwrap();
            fs::write(project.join("README.md"), "# moa-app").unwrap();

            let g = manage::group_add_set(
                "앱 출시",
                &[],
                Some(project.display().to_string()),
                None,
                Some(bot("앱 출시 대표")),
                manage::GroupSetup::default(),
            )
            .unwrap();
            let lead = g.lead.clone().unwrap();
            eventually(Duration::from_secs(5), "the new lead never onboarded", || {
                count("lead of the new group '앱 출시'") == 1
            });
            wait_idle(&lead);
            let first = turns();
            assert!(first.contains(&format!("그룹 작업 폴더({})를 살펴봤어요.", project.display())), "{first}");
            assert!(first.contains("crew team propose"), "{first}");
            assert!(!first.contains("just created"), "not the usual first turn: {first}");

            // A group with nothing to read asks what to make.
            let bare = manage::group_add_set("빈 그룹", &[], None, None, Some(bot("빈 대표")), manage::GroupSetup::default()).unwrap();
            let bare_lead = bare.lead.clone().unwrap();
            eventually(Duration::from_secs(5), "the bare lead never onboarded", || {
                count("lead of the new group '빈 그룹'") == 1
            });
            wait_idle(&bare_lead);
            assert!(count("이 그룹에서 무엇을 만들까요?") >= 1);
            let bare_turn: String = turns().split("<<end>>").find(|t| t.contains("'빈 그룹'")).unwrap().to_string();
            assert!(bare_turn.contains("이 그룹에는 아직 작업 폴더가 없어서"), "{bare_turn}");
            assert!(!bare_turn.contains("이 프로젝트가 맞나요?"), "{bare_turn}");

            // A lead made later, in the group settings: the usual first turn.
            let later = match manage::set_group_lead(&g.id, None, Some(bot("새 대표"))).remove(0) {
                Event::Group { group } => group,
                other => panic!("not a group: {other:?}"),
            };
            let new_lead = later.lead.clone().unwrap();
            assert_eq!(later.items.first().map(String::as_str), Some(format!("agent:{new_lead}").as_str()), "the new lead sits first");
            eventually(Duration::from_secs(5), "the later lead never asked", || count("just created") == 1);
            wait_idle(&new_lead);

            // A bot made lead: no turn at all, and it sits first again.
            let before = turns();
            let back = match manage::set_group_lead(&g.id, Some(lead.clone()), None).remove(0) {
                Event::Group { group } => group,
                other => panic!("not a group: {other:?}"),
            };
            assert_eq!(back.items.first().map(String::as_str), Some(format!("agent:{lead}").as_str()));
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(turns(), before, "a bot made lead ran a turn");
            // None leaves the order as it is.
            let none = match manage::set_group_lead(&g.id, None, None).remove(0) {
                Event::Group { group } => group,
                other => panic!("not a group: {other:?}"),
            };
            assert_eq!(none.items, back.items);
            // The onboarding ran once for each lead made with its group.
            assert_eq!(count("lead of the new group"), 2);
            for id in [&lead, &bare_lead, &new_lead] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// "What should I work on?" matches the old allow/deny markers. That
    /// sentence is a normal reply on a new bot and on an ordinary turn.
    #[test]
    fn a_new_bot_question_is_not_an_approval_card() {
        paths::testing::with_home("new-bot-ask", || {
            paths::write_notifications_enabled(false);
            let bot = test_id("newborn");
            insert_spawned_agent(AgentConfig::new(
                bot.clone(),
                bot.clone(),
                AgentCli::Claude.default_cmd(),
                None,
            ))
            .unwrap();
            let seal = |origin: TurnOrigin| {
                set_origin(&bot, origin);
                let row = crate::transcript::push_system(&bot, "crew", "x", None);
                let reply = ChatMessage {
                    role: Role::Assistant,
                    text: "What should I work on?".into(),
                    ..row
                };
                on_assistant_sealed(&bot, &reply);
            };

            seal(TurnOrigin {
                skip_judgment: true,
                ..TurnOrigin::user()
            });
            assert!(crate::transcript::pending_approval(&bot).is_none());
            assert_eq!(live_status(&bot).unwrap(), AgentStatus::Idle);

            seal(TurnOrigin::user());
            assert!(crate::transcript::pending_approval(&bot).is_none());
            assert_eq!(live_status(&bot).unwrap(), AgentStatus::Idle);

            take_origin(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// Allow once answers this card only. Always allow remembers the bot.
    /// A later "삭제할까요?" is still a normal reply: no card, no Continue.
    // Unix only: keeps a live child in its own process group (`CommandExt::process_group`), which Windows has no counterpart of.
    #[cfg(unix)]
    #[test]
    fn always_allow_skips_the_next_question() {
        paths::testing::with_home("always-allow", || {
            paths::write_notifications_enabled(false);
            let bot = test_id("always");
            insert_spawned_agent(AgentConfig::new(
                bot.clone(),
                bot.clone(),
                AgentCli::Claude.default_cmd(),
                None,
            ))
            .unwrap();

            // A live child keeps Allow from starting a new CLI while it records
            // the choice. Status alone does not: Allow sets the bot idle first.
            use std::os::unix::process::CommandExt;
            let child = std::process::Command::new("sleep")
                .arg("30")
                .process_group(0)
                .spawn()
                .unwrap();
            match agents().lock().unwrap().get(&bot) {
                Some(LiveAgent::Headless(session)) => {
                    session.inner.lock().unwrap().child = Some(child);
                }
                _ => panic!("runs headless"),
            }

            let once = crate::transcript::push_system(&bot, "crew", "이 파일을 삭제할까요?", None);
            crate::transcript::set_approval(
                &bot,
                &once.id,
                crate::protocol::ApprovalState::Pending,
            );
            approve_agent(&bot, true, false).unwrap();
            assert!(!agent_auto_approves(&bot));
            clear_inbox(&bot);

            let stay = crate::transcript::push_system(&bot, "crew", "로그도 삭제할까요?", None);
            crate::transcript::set_approval(
                &bot,
                &stay.id,
                crate::protocol::ApprovalState::Pending,
            );
            approve_agent(&bot, true, true).unwrap();
            assert!(agent_auto_approves(&bot));
            clear_inbox(&bot);

            let child = match agents().lock().unwrap().get(&bot) {
                Some(LiveAgent::Headless(session)) => session.inner.lock().unwrap().child.take(),
                _ => None,
            };
            if let Some(mut child) = child {
                let _ = child.kill();
                let _ = child.wait();
            }
            headless_status(&bot, AgentStatus::Working);
            set_origin(&bot, TurnOrigin::user());
            let row = crate::transcript::push_system(&bot, "crew", "x", None);
            let row_id = row.id.clone();
            let reply = ChatMessage {
                role: Role::Assistant,
                text: "남은 로그도 삭제할까요?".into(),
                ..row
            };
            on_assistant_sealed(&bot, &reply);
            assert!(crate::transcript::pending_approval(&bot).is_none());
            let kept = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.id == row_id)
                .expect("sealed row");
            assert_eq!(kept.approval, None);
            let queued = inbox()
                .lock()
                .unwrap()
                .get(&bot)
                .and_then(|q| q.front().map(|item| item.text.clone()))
                .unwrap_or_default();
            assert!(!queued.contains("Continue"), "{queued}");
            assert_eq!(live_status(&bot).unwrap(), AgentStatus::Working);

            take_origin(&bot);
            headless_status(&bot, AgentStatus::Idle);
            clear_inbox(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// A delivery that does not go out leaves the turn already running as it
    /// was: where its reply goes, and which bot its rows belong to.
    #[test]
    fn a_failed_delivery_keeps_the_running_turn() {
        let id = test_id("unknown");
        let running = TurnOrigin {
            ..TurnOrigin::reply_to("asker")
        };
        set_origin(&id, running.clone());
        crate::transcript::set_peer(&id, Some("asker".into()));
        assert!(start_delivery(
            claim_start(&id).unwrap(),
            "hi",
            true,
            TurnOrigin::user(),
            None,
            &[],
            &mut VecDeque::new(),
            Vec::new()
        )
        .is_err());
        assert_eq!(get_origin(&id), Some(running));
        assert_eq!(
            crate::transcript::set_peer(&id, None).as_deref(),
            Some("asker")
        );
        take_origin(&id);
        crate::transcript::drop_agent(&id);
    }

    #[test]
    fn a_direct_tell_drops_that_peer_pending_handoff() {
        let caller = test_id("drop-pending");
        enqueue_handoff(&caller, "review", "stale review", None);
        enqueue_handoff(&caller, "impl", "still relevant", None);
        take_handoff_from(&caller, "review");
        let next = flush_handoffs(&caller, "hello");
        assert!(next.contains("hello"), "the prompt must survive: {next}");
        assert!(!next.contains("stale review"), "{next}");
        assert!(next.contains("still relevant"), "{next}");
    }

    #[test]
    fn a_restored_handoff_yields_to_the_reply_that_replaced_it() {
        let caller = format!(
            "restore-pending-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        enqueue_handoff(&caller, "review", "old text", None);
        // The delivery drains the queue, then fails.
        let in_flight = take_handoffs(&caller);
        // While it was out, that peer sealed a newer reply.
        enqueue_handoff(&caller, "review", "new text", None);
        restore_handoffs(&caller, in_flight);
        let next = flush_handoffs(&caller, "go");
        assert!(next.contains("new text"), "{next}");
        assert!(
            !next.contains("old text"),
            "the superseded copy must go: {next}"
        );
    }

    #[test]
    fn a_restored_handoff_keeps_a_different_peer() {
        let caller = format!(
            "restore-other-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        enqueue_handoff(&caller, "review", "from review", None);
        let in_flight = take_handoffs(&caller);
        enqueue_handoff(&caller, "impl", "from impl", None);
        restore_handoffs(&caller, in_flight);
        let next = flush_handoffs(&caller, "go");
        assert!(next.contains("from review"), "{next}");
        assert!(next.contains("from impl"), "{next}");
    }

    #[test]
    fn one_omitted_handoff_reads_as_one_reply() {
        let caller = format!(
            "one-omitted-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        for i in 0..(MAX_PENDING_HANDOFFS + 1) {
            enqueue_handoff(&caller, &format!("bot{i}"), &format!("reply {i}"), None);
        }
        let next = flush_handoffs(&caller, "go");
        assert!(next.contains("1 earlier reply omitted"), "{next}");
    }

    #[test]
    fn extra_pending_handoffs_are_omitted() {
        let caller = test_id("omit-pending");
        for i in 0..5 {
            enqueue_handoff(&caller, &format!("bot{i}"), &format!("reply {i}"), None);
        }
        let next = flush_handoffs(&caller, "go");
        assert!(next.contains("go"), "the prompt must survive: {next}");
        assert!(next.contains("2 earlier replies omitted"), "{next}");
        assert!(!next.contains("reply 0"), "{next}");
        assert!(next.contains("reply 4"), "{next}");
    }

    fn tell_job(to: &str, text: &str) -> SerialJob {
        SerialJob {
            to: to.to_string(),
            kind: SerialKind::Tell {
                from: "user".into(),
                text: text.to_string(),
                origin: None,
            },
        }
    }

    /// "@B @C" in A's chat: only A answers. B and C are not started: the user
    /// named them to A, and A decides whether to `crew tell` them.
    #[test]
    fn naming_two_bots_in_a_chat_starts_only_that_bot() {
        paths::testing::with_home("chain", || {
            let order = paths::home_dir().join("order");
            let body = format!("echo \"$CREW_AGENT_ID\" >> '{}'", order.display());
            let [a, b, c] = ["chain-a", "chain-b", "chain-c"].map(test_id);
            for id in [&a, &b, &c] {
                fake_bot_running(id, &body);
            }
            send_agent(&a, &format!("@{b} @{c} 봐줘")).unwrap();
            let ran = || fs::read_to_string(&order).unwrap_or_default();
            eventually(Duration::from_secs(10), "A did not answer", || {
                ran().lines().count() >= 1
            });
            wait_idle(&a);
            // Time enough for a forwarded turn to start, were there one.
            std::thread::sleep(Duration::from_millis(500));
            for id in [&b, &c] {
                wait_idle(id);
            }
            let ran = ran();
            assert_eq!(ran.lines().collect::<Vec<_>>(), [a.as_str()]);
            for id in [&b, &c] {
                assert!(
                    crate::transcript::messages(id).iter().all(|m| m.from != "user"),
                    "{id} heard nothing from the user"
                );
            }
            for id in [&a, &b, &c] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// "@B @C" from A's chat while B is busy with other work: B's turn queues,
    /// and C waits on that turn. Talking to B, or stopping what B was doing,
    /// is about the other work: C still answers once B has.
    #[test]
    fn the_rest_of_a_chain_waits_with_its_queued_turn() {
        paths::testing::with_home("chain-tail", || {
            let [a, b, c] = ["tail-a", "tail-b", "tail-c"].map(test_id);
            for id in [&b, &c] {
                fake_bot(id, "");
            }
            match agents().lock().unwrap().get(&b) {
                Some(LiveAgent::Headless(s)) => {
                    s.inner.lock().unwrap().status = AgentStatus::Working
                }
                _ => panic!("fake claude runs headless"),
            }
            let ask = |to: &str| SerialJob {
                to: to.into(),
                kind: SerialKind::Tell {
                    from: "user".into(),
                    text: "같이 봐줘".into(),
                    origin: Some(TurnOrigin::reply_to(&a)),
                },
            };
            queue_serial_after(&a, VecDeque::from([ask(&b), ask(&c)]));
            advance_serial(&a);
            assert!(!inbox_is_empty(&b), "B is busy, so its turn queues");

            send_agent(&b, "다른 얘기").unwrap();
            interrupt_turn(&b).unwrap();
            eventually(
                Duration::from_secs(10),
                "C was dropped with B's other work",
                || told(&c, "같이 봐줘"),
            );
            for id in [&b, &c] {
                wait_idle(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// A tell the bot ran goes out when that turn ends. The user asking how it
    /// is going does not take it back, and the message waiting behind the turn
    /// can take as long as it likes.
    #[test]
    fn a_tell_goes_out_when_its_turn_ends() {
        paths::testing::with_home("tell-first", || {
            let [bot, builder] = ["teller", "builder"].map(test_id);
            // The slow turn lasts until the test stops it, not for a time a
            // busy machine can outrun.
            let body = format!(
                "case \"$last\" in *slow*) {} ;; *first*) sleep 0.5 ;; esac",
                watch_until_ended()
            );
            fake_bot_running(&bot, &body);
            fake_bot_running(&builder, &body);
            send_agent(&bot, "first").unwrap();
            tell_agent(&bot, &builder, "구현해줘").unwrap();
            send_agent(&bot, "slow one, and how is it going?").unwrap();
            // The slow one takes five seconds; the tell does not wait for it,
            // and it still runs.
            let within = Duration::from_secs(3);
            eventually(within, "the tell waited on the next message", || {
                told(&builder, "구현해줘")
            });
            eventually(within, "the next message did not start", || {
                agent_busy(&bot).unwrap_or(false)
            });
            interrupt_turn(&bot).unwrap();
            for id in [&bot, &builder] {
                wait_idle(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// A bot that hands work to three teammates starts all three. The second
    /// does not wait for the first one's turn to end.
    #[test]
    fn the_tells_a_bot_ran_start_together() {
        paths::testing::with_home("tell-fan-out", || {
            let [bot, a, b, c] = ["lead", "fan-a", "fan-b", "fan-c"].map(test_id);
            // The slow turn lasts until the test stops it, not for a time a
            // busy machine can outrun.
            let body = format!(
                "case \"$last\" in *slow*) {} ;; *first*) sleep 0.5 ;; esac",
                watch_until_ended()
            );
            for id in [&bot, &a, &b, &c] {
                fake_bot_running(id, &body);
            }
            for id in [&bot, &a, &b, &c] {
                wait_idle(id);
            }
            send_agent(&bot, "first").unwrap();
            eventually(Duration::from_secs(3), "the turn did not start", || {
                agent_busy(&bot).unwrap_or(false)
            });
            tell_agent(&bot, &a, "slow 첫째 일").unwrap();
            tell_agent(&bot, &b, "둘째 일").unwrap();
            tell_agent(&bot, &c, "셋째 일").unwrap();
            eventually(Duration::from_secs(3), "the first tell did not go", || {
                told(&a, "slow 첫째 일")
            });
            eventually(
                Duration::from_secs(3),
                "the other tells waited on the first",
                || told(&b, "둘째 일") && told(&c, "셋째 일"),
            );
            assert!(
                agent_busy(&a).unwrap_or(false),
                "the first turn ended early"
            );
            interrupt_turn(&a).unwrap();
            for id in [&bot, &a, &b, &c] {
                wait_idle(id);
                remove_agent(id).unwrap();
            }
        });
    }

    fn watch_of(id: &str) -> Vec<String> {
        list_agents()
            .into_iter()
            .find(|a| a.id == id)
            .map(|a| a.watch.into_iter().map(|w| w.what).collect())
            .unwrap_or_default()
    }

    fn assistant_texts(id: &str) -> Vec<String> {
        crate::transcript::messages(id)
            .into_iter()
            .filter(|m| m.role == Role::Assistant)
            .map(|m| m.text)
            .collect()
    }

    /// Bots stop together, sharing one grace period, not one after another.
    #[test]
    fn stopping_bots_shares_one_grace_period() {
        let started = Instant::now();
        let stopped = Mutex::new(0);
        stop_all((0..6).collect::<Vec<u32>>(), |_| {
            // A CLI that takes its time to save and go.
            std::thread::sleep(Duration::from_millis(500));
            *stopped.lock().unwrap() += 1;
        });
        let took = started.elapsed();
        assert_eq!(*stopped.lock().unwrap(), 6);
        assert!(took < Duration::from_millis(1500), "one after another: {took:?}");
    }

    /// A turn that ends with background work running (a deploy it waits on)
    /// is not "done": that is said once, when the work is over, after the
    /// result turn or, with none, when the work just stops.
    #[test]
    fn done_waits_for_background_work() {
        for result_turn in [true, false] {
            paths::testing::with_home("bg-done", || {
                let bot = test_id("bgdone");
                let after = if result_turn {
                    r#" '{"type":"system","subtype":"init","session_id":"s1"}' '{"type":"assistant","message":{"content":[{"type":"text","text":"배포 끝났어요"}]}}' '{"type":"result","subtype":"success","result":"배포 끝났어요"}'"#
                } else {
                    ""
                };
                fake_bot_running(
                    &bot,
                    &format!(
                        r#"printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"태그를 붙였어요. 런이 끝나면 결과가 와요"}}]}}}}' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"t1","description":"Watch deploy run"}}]}}' '{{"type":"result","subtype":"success","result":"태그를 붙였어요"}}'
({wait}; printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[]}}'{after}) &
while IFS= read -r line; do :; done"#,
                        wait = watch_until_ended()
                    ),
                );
                wait_idle(&bot);
                let _ = crate::notify::take_focus();
                send_agent(&bot, "배포해줘").unwrap();
                eventually(Duration::from_secs(10), "the watch was not shown", || {
                    watch_of(&bot) == ["Watch deploy run"] && !agent_busy(&bot).unwrap()
                });
                std::thread::sleep(Duration::from_millis(900));
                assert!(
                    crate::notify::take_focus().is_none(),
                    "done was said while the deploy still ran"
                );
                end_watch();
                if result_turn {
                    eventually(Duration::from_secs(10), "no result turn", || told(&bot, "배포 끝났어요"));
                }
                eventually(Duration::from_secs(10), "done was never said", || {
                    crate::notify::peek_focus().is_some_and(|f| f.id == bot && f.event == "done")
                });
                let _ = crate::notify::take_focus();
                std::thread::sleep(Duration::from_millis(900));
                assert!(crate::notify::take_focus().is_none(), "done was said twice");
                assert!(!held_finishes().lock().unwrap().contains(&bot));
                remove_agent(&bot).unwrap();
            });
        }
    }

    /// A lead that hands work to a teammate is not done: that is said once,
    /// when the answer has come and the turn it starts is over. The answer is
    /// the teammate's reply, or a `crew tell` back. A `--fyi` waits for
    /// nothing, and a teammate that is gone or fails is not waited for.
    #[test]
    fn done_waits_for_teammates() {
        for case in ["reply", "tell-back", "gone", "failed", "fyi"] {
            paths::testing::with_home("team-done", || {
                crate::transcript::set_seal_hook(on_assistant_sealed);
                let [lead, dev] = ["teamlead", "teamdev"].map(test_id);
                let dir = paths::home_dir();
                let [lead_go, dev_go, dev_again] = ["lead-go", "dev-go", "dev-again"].map(|f| dir.join(f));
                let wait = |gate: &std::path::Path| {
                    format!(
                        "i=0; while [ ! -e '{}' ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done",
                        gate.display()
                    )
                };
                let end = if case == "failed" {
                    r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"boom"}"#
                } else {
                    r#"{"type":"assistant","message":{"content":[{"type":"text","text":"개발 끝"}]}}
{"type":"result","subtype":"success","result":"개발 끝"}"#
                };
                // One script for both bots. The teammate's later turns stay
                // open, so its own finish does not cover the lead's.
                let body = format!(
                    r#"case "$CREW_AGENT_ID" in
{dev}) case "$last" in *"해 줘"*) ;; *) {again}; exit 0 ;; esac; {go_dev}; cat <<'EOF'
{{"type":"system","subtype":"init","session_id":"d1"}}
{end}
EOF
;;
*) {go_lead}; cat <<'EOF'
{{"type":"system","subtype":"init","session_id":"l1"}}
{{"type":"assistant","message":{{"content":[{{"type":"text","text":"네"}}]}}}}
{{"type":"result","subtype":"success","result":"네"}}
EOF
;;
esac"#,
                    again = wait(&dev_again),
                    go_dev = wait(&dev_go),
                    go_lead = wait(&lead_go),
                );
                fake_bot_running(&lead, &body);
                fake_bot_running(&dev, &body);
                // The status ticker, and idle frames from anywhere, meanwhile.
                let ready = std::cell::RefCell::new(HashSet::new());
                let tick = || {
                    emit_agent_frame(&lead);
                    release_held_finishes(&mut ready.borrow_mut());
                    std::thread::sleep(Duration::from_millis(100));
                };
                let listed = |id: &str| list_agents().into_iter().find(|a| a.id == id).unwrap();
                let done_said = || {
                    crate::notify::peek_focus().is_some_and(|f| f.id == lead && f.event == "done")
                };
                let _ = crate::notify::take_focus();

                send_agent(&lead, "나눠 줘").unwrap();
                eventually(Duration::from_secs(10), "the lead never started", || agent_busy(&lead).unwrap());
                if case == "fyi" {
                    tell_fyi(&lead, &dev, "알아만 둬").unwrap();
                } else {
                    tell_agent(&lead, &dev, "해 줘").unwrap();
                }
                fs::write(&lead_go, "").unwrap();
                wait_idle(&lead);
                if case == "fyi" {
                    eventually(Duration::from_secs(10), "a note alone holds nothing", done_said);
                } else {
                    eventually(Duration::from_secs(10), "the tell never went", || agent_busy(&dev).unwrap());
                    (0..12).for_each(|_| tick());
                    assert!(!done_said(), "{case}: done was said before the teammate answered");
                    let row = listed(&lead);
                    assert!(row.awaiting && !row.for_bot, "{case}: the window is not told it waits");
                    assert!(!row.answered, "{case}: handing work out answers nothing");

                    // The user asks meanwhile: that answer is said, and the
                    // handed-out work still is not done.
                    if case == "reply" || case == "tell-back" {
                        send_agent(&lead, "지금 어디까지 했어?").unwrap();
                        eventually(Duration::from_secs(10), &format!("{case}: the user's answer was not said"), done_said);
                        let row = listed(&lead);
                        assert!(row.awaiting && row.answered, "{case}: the window is not told");
                        let _ = crate::notify::take_focus();
                        (0..12).for_each(|_| tick());
                        assert!(!done_said(), "{case}: the answer was said twice");
                        assert!(held_finishes().lock().unwrap().contains(&lead), "{case}: the wait was dropped");
                    }

                    match case {
                        "gone" => remove_agent(&dev).unwrap(),
                        "tell-back" => {
                            // The tell back takes its time to start the
                            // lead's turn: longer than the ticker's two looks,
                            // and over before the last look below ends. The
                            // gap a slow Windows runner left.
                            slow_releases().lock().unwrap().insert(lead.clone(), Duration::from_millis(600));
                            tell_agent(&dev, &lead, "다 됐어요").unwrap();
                            fs::write(&dev_go, "").unwrap();
                        }
                        _ => fs::write(&dev_go, "").unwrap(),
                    }
                    let deadline = Instant::now() + patience(Duration::from_secs(10));
                    while !done_said() {
                        assert!(Instant::now() < deadline, "{case}: done was never said");
                        tick();
                    }
                    let row = listed(&lead);
                    assert!(!row.awaiting && !row.for_bot, "{case}: the window still holds it");
                }
                let _ = crate::notify::take_focus();
                (0..12).for_each(|_| tick());
                assert!(!done_said(), "{case}: done was said twice");
                assert!(!held_finishes().lock().unwrap().contains(&lead), "{case}");
                slow_releases().lock().unwrap().remove(&lead);

                fs::write(&dev_go, "").unwrap();
                fs::write(&dev_again, "").unwrap();
                remove_agent(&lead).unwrap();
                if case != "gone" {
                    remove_agent(&dev).unwrap();
                }
            });
        }
    }

    /// An answer on its way holds the asker's finish, and lets go whatever
    /// happens to it: sent, refused, its bot removed or being removed, or a
    /// panic on the way. A count left up would hold the finish for good.
    #[test]
    fn an_answer_on_its_way_holds_the_finish_and_always_lets_go() {
        paths::testing::with_home("arriving", || {
            let [lead, dev] = ["arrlead", "arrdev"].map(test_id);
            let on_its_way = |id: &str| arriving().lock().unwrap().get(id).copied().unwrap_or(0);
            held_finishes().lock().unwrap().insert(lead.clone());
            assert!(!finish_waits(&lead, &[]), "nothing is coming");

            // Waiting on the teammate's turn, then taken off the board.
            defer_tell(&dev, &lead, &dev, "다 됐어요", None);
            assert!(finish_waits(&lead, &[]), "a tell waiting on its sender's turn");
            let jobs = take_followers(&dev);
            assert_eq!(jobs.len(), 1);
            {
                let _on = Arriving::new(&lead);
                assert!(finish_waits(&lead, &[]), "a tell on its way");
            }
            assert_eq!(on_its_way(&lead), 0);

            // The bot it goes to was removed: refused, and the count goes down.
            fake_bot(&lead, "네");
            remove_agent(&lead).unwrap();
            release(jobs);
            assert_eq!(on_its_way(&lead), 0, "a removed bot");

            // A bot being removed refuses it too.
            closing().lock().unwrap().insert(lead.clone());
            defer_tell(&dev, &lead, &dev, "또 됐어요", None);
            release(take_followers(&dev));
            closing().lock().unwrap().remove(&lead);
            assert_eq!(on_its_way(&lead), 0, "a bot being removed");

            // A panic on the way.
            let lead2 = lead.clone();
            let panicked = std::panic::catch_unwind(move || {
                let _on = Arriving::new(&lead2);
                panic!("on the way");
            });
            assert!(panicked.is_err());
            assert_eq!(on_its_way(&lead), 0, "a panic");

            held_finishes().lock().unwrap().remove(&lead);
            assert!(!finish_waits(&lead, &[]));
        });
    }

    #[test]
    fn a_held_finish_is_said_once_when_the_work_is_over() {
        use AgentStatus::{Blocked, Idle, Working};
        let mut held = HashSet::new();
        // A plain finish.
        assert_eq!(finish_step(&mut held, "a", Working, Idle, false), Some((Working, Idle)));
        // Work left running: held, nothing said.
        assert_eq!(finish_step(&mut held, "a", Working, Idle, true), None);
        assert!(held.contains("a"));
        // Frames while it runs say nothing.
        assert_eq!(finish_step(&mut held, "a", Idle, Idle, true), None);
        // The result turn starts and ends: done, once.
        assert_eq!(finish_step(&mut held, "a", Idle, Working, false), Some((Idle, Working)));
        assert_eq!(finish_step(&mut held, "a", Working, Idle, false), Some((Working, Idle)));
        assert!(held.is_empty());
        // Work that just stops, with no turn: done from an idle frame.
        assert_eq!(finish_step(&mut held, "b", Working, Idle, true), None);
        assert_eq!(finish_step(&mut held, "b", Idle, Idle, false), Some((Working, Idle)));
        assert_eq!(finish_step(&mut held, "b", Idle, Idle, false), Some((Idle, Idle)));
        // Asking the user still says so while work runs.
        assert_eq!(finish_step(&mut held, "c", Working, Blocked, true), Some((Working, Blocked)));
        // A result turn that leaves work again stays held.
        assert_eq!(finish_step(&mut held, "d", Working, Idle, true), None);
        assert_eq!(finish_step(&mut held, "d", Idle, Working, false), Some((Idle, Working)));
        assert_eq!(finish_step(&mut held, "d", Working, Idle, true), None);
        assert!(held.contains("d"));
    }

    /// Claude answered and left a task in the background. It stays up for the
    /// task, and the bot is idle and shows what it watches: a send goes to the
    /// same process at once, and the task runs on. When the task ends Claude
    /// answers on its own, and that answer is a reply of its own.
    #[test]
    fn claude_takes_a_send_while_it_watches() {
        paths::testing::with_home("claude-watch", || {
            let bot = test_id("cwatch");
            let pids = paths::home_dir().join("pids");
            fake_bot_running(
                &bot,
                &format!(
                    r#"echo $$ >> '{}'
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"CI 끝나면 알려줄게요"}}]}}}}' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"t1","description":"Watch PR 12 CI"}}]}}' '{{"type":"result","subtype":"success","result":"CI 끝나면 알려줄게요"}}'
({wait}; printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[]}}' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"CI 통과했어요"}}]}}}}' '{{"type":"result","subtype":"success","result":"CI 통과했어요"}}') &
while IFS= read -r line; do printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"다음 거 할게요"}}]}}}}' '{{"type":"result","subtype":"success"}}'; done"#,
                    pids.display(),
                    wait = watch_until_ended()
                ),
            );
            wait_idle(&bot);
            send_agent(&bot, "머지해줘").unwrap();
            eventually(Duration::from_secs(10), "the watch was not shown", || {
                watch_of(&bot) == ["Watch PR 12 CI"]
            });
            wait_idle(&bot);
            send_agent(&bot, "다음 거").unwrap();
            assert!(queued_text(&bot).is_empty(), "a send waited on the watch");
            eventually(Duration::from_secs(10), "the send was not answered", || {
                told(&bot, "다음 거 할게요")
            });
            // A turn hides the watch until it settles, and its answer shows
            // a moment before that.
            eventually(Duration::from_secs(10), "the send stopped the watch", || {
                watch_of(&bot) == ["Watch PR 12 CI"] && !agent_busy(&bot).unwrap()
            });
            end_watch();
            eventually(
                Duration::from_secs(10),
                "the later answer was dropped",
                || told(&bot, "CI 통과했어요"),
            );
            wait_idle(&bot);
            assert_eq!(
                assistant_texts(&bot),
                ["CI 끝나면 알려줄게요", "다음 거 할게요", "CI 통과했어요"]
            );
            assert!(watch_of(&bot).is_empty(), "the watch outlived the task");
            let started = fs::read_to_string(&pids).unwrap();
            assert_eq!(started.lines().count(), 1, "{started}");
            remove_agent(&bot).unwrap();
        });
    }

    /// A stand-in Claude that stays up and answers each stdin line, as the
    /// real one does with `--input-format stream-json`. Each start goes on a
    /// line of `starts` (pid, then argv), each stdin line on one of `stdin`.
    /// A prompt with `hang` opens a turn and says nothing more, with `mute` it
    /// says nothing at all, and the first with `loading` reads nothing for a
    /// while and then says nothing, as a CLI still opening a long session does.
    /// With `die` it answers and exits. A stop request
    /// ends the open turn, a moment later after a `slow` prompt, and never
    /// after a `deaf` one, which also leaves a child that touches `outlived`
    /// in a while. With `resume-fails` in the home, the next start on
    /// `--resume` finds no session, as the real one says it.
    fn fake_live_claude(id: &str) -> (PathBuf, PathBuf) {
        let home = paths::home_dir();
        let (starts, stdin) = (home.join("starts"), home.join("stdin"));
        let body = format!(
            r#"{lag}{{ printf '%s ' "$$" "$@" | tr '\n' ' '; echo; }} >> '{starts}'
prev=; for a; do [ "$prev" = --resume ] && rid=$a; prev=$a; done
if [ -n "$rid" ] && [ -e '{fails}' ]; then
  rm '{fails}'
  echo "No conversation found with session ID: $rid" >&2
  printf '%s\n' "{{\"type\":\"result\",\"subtype\":\"error_during_execution\",\"is_error\":true,\"errors\":[\"No conversation found with session ID: $rid\"]}}"
  exit 1
fi
n=0; slow=; deaf=
handle() {{
  printf '%s\n' "$1" >> '{stdin}'
  case "$1" in *control_request*)
    [ -n "$deaf" ] && return
    [ -n "$slow" ] && sleep 0.3
    printf '%s\n' '{{"type":"control_response","response":{{"subtype":"success"}}}}' '{{"type":"user","message":{{"content":[{{"type":"text","text":"[Request interrupted by user]"}}]}}}}' '{{"type":"result","subtype":"error_during_execution","is_error":true}}'
    return ;;
  esac
  case "$1" in *slow*) slow=1 ;; *) slow= ;; esac
  case "$1" in *deaf*) deaf=1; ( sleep 2.5; touch '{outlived}' ) & ;; *) deaf= ;; esac
  case "$1" in *mute*) return ;; esac
  case "$1" in *loading*) [ -z "$loaded" ] && {{ loaded=1; sleep 1.6; return; }} ;; esac
  case "$1" in *notice*)
    printf '%s\n' '{{"type":"system","subtype":"task_notification","status":"stopped"}}' '{{"type":"system","subtype":"init","session_id":"s-live"}}' '{{"type":"result","subtype":"success","is_error":false,"num_turns":0}}'
    sleep 0.3 ;;
  esac
  n=$((n+1))
  printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s-live"}}'
  case "$1" in *hang*) return ;; esac
  printf '%s\n' "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"answer $n from $$\"}}]}}}}" '{{"type":"result","subtype":"success","is_error":false}}'
  case "$1" in *die*) exit 0 ;; esac
}}
handle "$line"
while IFS= read -r line; do handle "$line"; done"#,
            lag = spawn_lag(),
            starts = starts.display(),
            stdin = stdin.display(),
            fails = home.join("resume-fails").display(),
            outlived = home.join("outlived").display(),
        );
        fake_bot_running(id, &body);
        (starts, stdin)
    }

    #[cfg(unix)]
    fn pid_alive(pid: &str) -> bool {
        unsafe { libc::kill(pid.parse().unwrap(), 0) == 0 }
    }

    /// The pid is the stand-in `sh`'s `$$`, which on Windows is an msys pid,
    /// not a Windows one, so ask the same `sh` whether it is still there.
    #[cfg(windows)]
    fn pid_alive(pid: &str) -> bool {
        std::process::Command::new(git_for_windows().join("usr").join("bin").join("sh.exe"))
            .args(["-c", &format!("kill -0 {pid}")])
            .output()
            .is_ok_and(|o| o.status.success())
    }

    /// The turn running now has had a stdout line.
    fn turn_heard(id: &str) -> bool {
        match agents().lock().unwrap().get(id) {
            Some(LiveAgent::Headless(s)) => s
                .inner
                .lock()
                .unwrap()
                .in_flight
                .as_ref()
                .is_some_and(|f| f.got_output),
            _ => false,
        }
    }

    /// The second start resumes the session the first one opened.
    fn resumes_first_session(log: &str) -> bool {
        let lines: Vec<&str> = log.lines().collect();
        let id = lines[0]
            .split_once("--session-id ")
            .and_then(|(_, rest)| rest.split(' ').next())
            .unwrap_or("none");
        lines[1].contains(&format!("--resume {id}"))
    }

    fn started_pids(starts: &std::path::Path) -> Vec<String> {
        fs::read_to_string(starts)
            .unwrap_or_default()
            .lines()
            .map(|l| l.split(' ').next().unwrap_or_default().to_string())
            .collect()
    }

    /// Claude stays up between turns: the second prompt goes to the stdin of
    /// the process that answered the first, not to a new one, and a prompt
    /// that starts with a dash is just text there.
    #[test]
    fn claude_answers_every_turn_from_one_process() {
        paths::testing::with_home("live-one", || {
            let bot = test_id("liveone");
            let (starts, stdin) = fake_live_claude(&bot);
            wait_idle(&bot);
            send_agent(&bot, "first-prompt").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                started_pids(&starts).len() == 1
                    && told(&bot, &format!("answer 1 from {}", started_pids(&starts)[0]))
            });
            wait_idle(&bot);
            send_agent(&bot, "- two").unwrap();
            let pid = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "no second answer", || {
                told(&bot, &format!("answer 2 from {pid}"))
            });
            wait_idle(&bot);
            assert_eq!(started_pids(&starts), [pid]);
            let argv = fs::read_to_string(&starts).unwrap();
            assert!(argv.contains("--input-format stream-json"), "{argv}");
            assert!(!argv.contains("first-prompt"), "the prompt went on argv");
            let lines = fs::read_to_string(&stdin).unwrap();
            let lines: Vec<&str> = lines.lines().collect();
            assert_eq!(lines.len(), 2, "{lines:?}");
            assert!(lines[0].ends_with(r#"first-prompt"}}"#), "{}", lines[0]);
            assert!(lines[1].ends_with(r#""content":"- two"}}"#), "{}", lines[1]);
            remove_agent(&bot).unwrap();
        });
    }

    /// A message that cuts in while the CLI is still loading, before it said a
    /// word, does not kill it: the CLI reads the stop once loaded and ends the
    /// turn. The line it never answered stays sent and goes again with the
    /// new one, in the same process.
    #[test]
    fn a_cut_in_on_a_loading_cli_keeps_it_and_takes_the_first_line_along() {
        paths::testing::with_home("live-loading", || {
            let bot = test_id("liveloading");
            let (starts, stdin) = fake_live_claude(&bot);
            wait_idle(&bot);
            send_agent(&bot, "loading-first").unwrap();
            eventually(Duration::from_secs(5), "the first turn did not start", || {
                fs::read_to_string(&stdin).unwrap_or_default().contains("loading-first")
            });
            send_from_user(&bot, "second-line", "second-line", true).unwrap();
            let first_row = || {
                crate::transcript::messages(&bot)
                    .into_iter()
                    .find(|m| m.text == "loading-first")
                    .expect("the first row")
            };
            assert!(!first_row().queued, "the first line went back to waiting");
            eventually(Duration::from_secs(8), "no answer after the cut-in", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            let pids = started_pids(&starts);
            assert_eq!(pids.len(), 1, "the loading CLI was killed: {pids:?}");
            assert!(told(&bot, &format!("answer 1 from {}", pids[0])));
            let sent = fs::read_to_string(&stdin).unwrap();
            let last = sent.lines().last().unwrap_or_default();
            assert!(last.contains("loading-first") && last.contains("second-line"), "{sent}");
            assert!(!first_row().queued);
            remove_agent(&bot).unwrap();
        });
    }

    /// A Claude resumed after a restart stopped its background work first
    /// closes an empty turn for that notice, then answers the prompt in a turn
    /// of its own. When that answer ends while the prompt's thread is still
    /// letting go, the bot is still freed once it has, and the tell that waited
    /// goes at once, instead of the bot reading as working with nothing open.
    #[test]
    fn a_tell_goes_once_the_answer_after_a_restart_notice_ends() {
        paths::testing::with_home("live-notice", || {
            let bot = test_id("livenotice");
            let (_, stdin) = fake_live_claude(&bot);
            wait_idle(&bot);
            crate::headless::testing::hold_next_wind_down(&bot, Duration::from_millis(1500));
            send_agent(&bot, "notice: background work stopped").unwrap();
            eventually(Duration::from_secs(5), "no answer after the notice", || {
                assistant_texts(&bot).len() == 1
            });
            tell_agent("lead-bot", &bot, "a tell that waited").unwrap();
            eventually(Duration::from_secs(8), "the tell did not go", || {
                fs::read_to_string(&stdin).unwrap_or_default().contains("a tell that waited")
            });
            wait_idle(&bot);
            let status = match agents().lock().unwrap().get(&bot) {
                Some(LiveAgent::Headless(s)) => s.inner.lock().unwrap().status,
                _ => panic!("no session"),
            };
            assert_eq!(status, AgentStatus::Idle, "the list and the tell queue disagree");
            remove_agent(&bot).unwrap();
        });
    }

    /// The Claude kept up between turns is the bot's own process: what it
    /// runs may write as that bot (crew tell, ask, memory), not only read.
    #[cfg(unix)]
    #[test]
    fn the_cli_kept_up_between_turns_speaks_as_its_bot() {
        paths::testing::with_home("live-caller", || {
            let bot = test_id("livecaller");
            let (starts, _) = fake_live_claude(&bot);
            wait_idle(&bot);
            send_agent(&bot, "who am i").unwrap();
            eventually(Duration::from_secs(5), "no answer", || {
                assistant_texts(&bot).len() == 1
            });
            let pid: i32 = started_pids(&starts)[0].parse().expect("a pid");
            assert_eq!(
                crate::caller::identify(Some(pid)),
                crate::caller::Caller::Bot(bot.clone()),
                "the kept-up CLI may only read"
            );
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// A Claude process that went away between turns is started again for the
    /// next one, on the session it had.
    #[test]
    fn claude_that_exited_starts_again_on_its_session() {
        paths::testing::with_home("live-respawn", || {
            let bot = test_id("liverespawn");
            let (starts, _) = fake_live_claude(&bot);
            wait_idle(&bot);
            send_agent(&bot, "die after this").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            let first = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "the first process stayed", || {
                !pid_alive(&first)
            });
            send_agent(&bot, "again").unwrap();
            eventually(Duration::from_secs(5), "no answer after the exit", || {
                assistant_texts(&bot).len() == 2
            });
            wait_idle(&bot);
            let log = fs::read_to_string(&starts).unwrap();
            let lines: Vec<&str> = log.lines().collect();
            assert_eq!(lines.len(), 2, "{log}");
            assert!(resumes_first_session(&log), "{log}");
            let second = started_pids(&starts)[1].clone();
            assert!(told(&bot, &format!("answer 1 from {second}")));
            remove_agent(&bot).unwrap();
        });
    }

    /// A stop asks Claude to end the turn and leaves the process up, with what
    /// it runs in the background. The next prompt goes to that same process,
    /// even while the stopped turn has not closed yet, and its answer is not
    /// read as the stopped turn's.
    #[test]
    fn a_stop_ends_the_claude_turn_and_keeps_the_process() {
        paths::testing::with_home("live-stop", || {
            let bot = test_id("livestop");
            let (starts, stdin) = fake_live_claude(&bot);
            wait_idle(&bot);
            send_agent(&bot, "hang on, slowly").unwrap();
            eventually(Duration::from_secs(5), "the turn never spoke", || {
                turn_heard(&bot)
            });
            interrupt_turn(&bot).unwrap();
            // Claude takes a moment to close the stopped turn.
            send_agent(&bot, "next").unwrap();
            let pid = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "no answer after the stop", || {
                told(&bot, &format!("answer 2 from {pid}"))
            });
            wait_idle(&bot);
            assert_eq!(started_pids(&starts), [pid.clone()]);
            assert!(pid_alive(&pid), "the stop killed Claude");
            assert_eq!(assistant_texts(&bot), [format!("answer 2 from {pid}")]);
            let lines = fs::read_to_string(&stdin).unwrap();
            let lines: Vec<&str> = lines.lines().collect();
            assert_eq!(lines.len(), 3, "{lines:?}");
            assert!(lines[1].contains(r#""subtype":"interrupt""#), "{lines:?}");
            assert!(lines[2].ends_with(r#"\n\nnext"}}"#), "{lines:?}");
            assert!(
                !turn_failed(&bot),
                "a stopped turn then an answer reads failed"
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// A stop before Claude said a word puts the prompt back, as before, and
    /// still only asks Claude to drop it: the process stays up.
    #[test]
    fn a_stop_before_claude_speaks_keeps_the_process() {
        paths::testing::with_home("live-stop-mute", || {
            let bot = test_id("livemute");
            let (starts, stdin) = fake_live_claude(&bot);
            wait_idle(&bot);
            send_agent(&bot, "mute now").unwrap();
            eventually(Duration::from_secs(5), "the prompt never went", || {
                fs::read_to_string(&stdin).is_ok_and(|s| s.contains("mute now"))
            });
            assert!(!turn_heard(&bot));
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            assert_eq!(
                queued_text(&bot),
                ["mute now"],
                "the prompt was not put back"
            );
            eventually(Duration::from_secs(5), "no stop request", || {
                fs::read_to_string(&stdin).is_ok_and(|s| s.contains(r#""subtype":"interrupt""#))
            });
            // Past the wait for a stopped turn to close.
            std::thread::sleep(Duration::from_millis(1500));
            let pids = started_pids(&starts);
            assert_eq!(pids.len(), 1, "{pids:?}");
            assert!(pid_alive(&pids[0]), "the stop killed Claude");
            remove_agent(&bot).unwrap();
        });
    }

    /// Claude that does not end a stopped turn is stuck, and goes as a stop
    /// took it before, with all it started. The next turn starts it again on
    /// its session.
    #[test]
    fn claude_that_ignores_a_stop_is_killed() {
        paths::testing::with_home("live-stop-deaf", || {
            let bot = test_id("livedeaf");
            let (starts, _) = fake_live_claude(&bot);
            wait_idle(&bot);
            send_agent(&bot, "hang, deaf").unwrap();
            eventually(Duration::from_secs(5), "the turn never spoke", || {
                turn_heard(&bot)
            });
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            let first = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "the stuck Claude stayed", || {
                !pid_alive(&first)
            });
            // Its whole group went: the child it left never wakes.
            std::thread::sleep(Duration::from_millis(2500));
            assert!(!paths::home_dir().join("outlived").exists());
            send_agent(&bot, "again").unwrap();
            eventually(Duration::from_secs(5), "no answer after the kill", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            let log = fs::read_to_string(&starts).unwrap();
            assert_eq!(log.lines().count(), 2, "{log}");
            assert!(resumes_first_session(&log), "{log}");
            remove_agent(&bot).unwrap();
        });
    }

    /// Claude, kept up or not, says a session it was started on is gone in a
    /// `result` and nothing else on stdout: no turn ran, so the prompt was not
    /// read. The message goes once more on a new session, with the chat so far,
    /// the chat says so, and the lost session's error never reaches it.
    #[test]
    fn a_gone_claude_session_is_retried_on_a_new_one() {
        paths::testing::with_home("live-gone", || {
            let bot = test_id("livegone");
            let (starts, _) = fake_live_claude(&bot);
            wait_idle(&bot);
            send_agent(&bot, "die after this").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            let first = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "the first process stayed", || {
                !pid_alive(&first)
            });
            fs::write(paths::home_dir().join("resume-fails"), "").unwrap();
            send_agent(&bot, "two").unwrap();
            eventually(Duration::from_secs(5), "no answer on a new session", || {
                let pids = started_pids(&starts);
                pids.len() == 3 && told(&bot, &format!("answer 1 from {}", pids[2]))
            });
            wait_idle(&bot);
            let log = fs::read_to_string(&starts).unwrap();
            let lines: Vec<&str> = log.lines().collect();
            assert_eq!(lines.len(), 3, "{log}");
            assert!(lines[1].contains("--resume"), "{log}");
            assert!(!lines[2].contains("--resume"), "{log}");
            assert!(lines[2].contains("--session-id"), "{log}");
            assert!(crew_lines(&bot).is_empty(), "{:?}", crew_lines(&bot));
            assert!(
                !crate::transcript::messages(&bot)
                    .iter()
                    .any(|m| m.text.contains("No conversation found")),
                "the lost session's error reached the chat"
            );
            assert!(!turn_failed(&bot));
            remove_agent(&bot).unwrap();
        });
    }

    /// What Claude was started with changed, here the model: the next turn
    /// starts a new process on the same session, and the old one goes.
    #[test]
    fn a_model_change_starts_claude_again() {
        paths::testing::with_home("live-model", || {
            let bot = test_id("livemodel");
            let (starts, _) = fake_live_claude(&bot);
            wait_idle(&bot);
            send_agent(&bot, "one").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            configs().lock().unwrap().get_mut(&bot).unwrap().model = Some("other-model".into());
            send_agent(&bot, "two").unwrap();
            eventually(Duration::from_secs(5), "no second answer", || {
                assistant_texts(&bot).len() == 2
            });
            wait_idle(&bot);
            let pids = started_pids(&starts);
            assert_eq!(pids.len(), 2, "{pids:?}");
            let log = fs::read_to_string(&starts).unwrap();
            assert!(
                log.lines().nth(1).unwrap().contains("--model other-model"),
                "{log}"
            );
            assert!(resumes_first_session(&log), "{log}");
            assert!(!pid_alive(&pids[0]), "the old one stayed");
            remove_agent(&bot).unwrap();
        });
    }

    /// A stand-in grok or agy that stays up and speaks ACP on stdio, as the
    /// real ones do under `grok agent ... stdio` and `agy acp`. Each start goes
    /// on a line of `starts` (pid, then argv), each stdin line on one of
    /// `stdin`. It opens session `s-<pid>`, or loads the one asked for, and
    /// tells a loaded session's history over first, as the real ones do. A
    /// prompt answers `answer <n> from <pid>`; with `hang` it says a word and
    /// waits for a cancel, with `mute` it says nothing, with `deaf` it ignores
    /// the cancel too, and with `die` it answers and exits. With `watch` it
    /// starts a CI watch, answers, and once the watch ends a moment later says
    /// so in a reply of its own. With `stray` it says a word after the answer.
    /// With `spawn` a subagent answers for it. With
    /// `load-fails` in the home, the next load finds no session.
    fn fake_acp(id: &str, cli: &str, args: &[&str]) -> (PathBuf, PathBuf) {
        paths::write_notifications_enabled(false);
        let home = paths::home_dir();
        let (starts, stdin) = (home.join("starts"), home.join("stdin"));
        let script = r#"{ printf '%s ' "$$" "$@" | tr '\n' ' '; echo; } >> '{STARTS}'
sid=; n=0; pending=; deaf=
answer() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$1" "$2"; }
upd() { printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{%s}}}\n' "$sid" "$1"; }
note() { printf '{"jsonrpc":"2.0","method":"_x.ai/session_notification","params":{"sessionId":"%s","update":{%s}}}\n' "${2:-$sid}" "$1"; }
say() { printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"%s"}}}}\n' "${2:-$sid}" "$1"; }
while IFS= read -r line; do
  printf '%s\n' "$line" >> '{STDIN}'
  id=$(printf '%s' "$line" | sed -n 's/^{"id":\([0-9]*\),.*/\1/p')
  case "$line" in
  *'"method":"initialize"'*) answer "$id" '{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
  *'"method":"session/new"'*) sid="s-$$"; answer "$id" "{\"sessionId\":\"$sid\"}" ;;
  *'"method":"session/set_'*) answer "$id" '{}' ;;
  *'"method":"session/load"'*)
    if [ -e '{FAILS}' ]; then
      rm '{FAILS}'
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32603,"message":"Path not found."}}\n' "$id"
    else
      sid=$(printf '%s' "$line" | sed -n 's/.*"sessionId":"\([^"]*\)".*/\1/p')
      say "replayed history"
      answer "$id" '{}'
    fi ;;
  *'"method":"session/cancel"'*)
    if [ -z "$deaf" ] && [ -n "$pending" ]; then answer "$pending" '{"stopReason":"cancelled"}'; pending=; fi ;;
  *'"method":"session/prompt"'*)
    p=$(printf '%s' "$line" | sed -e 's/.*"prompt":\[{"text":"//' -e 's/","type":"text"}\].*//')
    # The message is the last line: notes above it name other bots.
    p=${p##*\\n}
    n=$((n+1))
    case "$p" in *deaf*) deaf=1 ;; *) deaf= ;; esac
    case "$p" in
    *mute*) pending=$id ;;
    *hang*) say "working on it"; pending=$id ;;
    *watch*)
      upd '"sessionUpdate":"tool_call","toolCallId":"c1","title":"monitor","rawInput":{"command":"watch.sh","description":"Watch PR 12 CI"},"_meta":{"x.ai/tool":{"name":"monitor"}}'
      note '"sessionUpdate":"background_tasks","tasks":[{"task_id":"t1","description":"Watch PR 12 CI","kind":"monitor","status":"running"}]'
      say "CI 끝나면 알려줄게요"
      note '"sessionUpdate":"turn_completed","prompt_id":"p1","stop_reason":"end_turn"'
      answer "$id" '{"stopReason":"end_turn"}'
      ( {WATCH}
        note '"sessionUpdate":"background_tasks","tasks":[{"task_id":"t1","description":"Watch PR 12 CI","kind":"monitor","status":"completed"}]'
        say "CI 통과했어요"
        note '"sessionUpdate":"turn_completed","prompt_id":"task-completed-t1","stop_reason":"end_turn"' ) & ;;
    *spawn*)
      upd '"sessionUpdate":"tool_call","toolCallId":"c2","title":"spawn_subagent","rawInput":{"description":"Find KIWI","prompt":"Reply with KIWI."},"_meta":{"x.ai/tool":{"name":"spawn_subagent"}}'
      note '"sessionUpdate":"subagent_spawned","subagent_id":"kid-1","child_session_id":"kid-1","description":"Find KIWI"'
      say "KIWI is" kid-1; say " the word" kid-1; say " the subagent found for you" kid-1
      note '"sessionUpdate":"turn_completed","prompt_id":"kid-p","stop_reason":"end_turn"' kid-1
      note '"sessionUpdate":"subagent_finished","subagent_id":"kid-1","child_session_id":"kid-1","status":"completed","output":"KIWI is the word the subagent found for you"'
      upd '"sessionUpdate":"tool_call_update","toolCallId":"c2","status":"completed","content":[{"type":"content","content":{"type":"text","text":"KIWI is the word the subagent found for you"}}]'
      say "The subagent is done."
      answer "$id" '{"stopReason":"end_turn"}' ;;
    *stray*) say "answer $n from $$"; answer "$id" '{"stopReason":"end_turn"}'; ( sleep 0.5; say "a stray word" ) & ;;
    *slow*) say "slow start"; sleep 1; say " answer $n from $$"; answer "$id" '{"stopReason":"end_turn"}' ;;
    *bgkid*)
      upd '"sessionUpdate":"tool_call","toolCallId":"c3","title":"spawn_subagent","rawInput":{"description":"Slow kid","prompt":"Take a while."},"_meta":{"x.ai/tool":{"name":"spawn_subagent"}}'
      note '"sessionUpdate":"subagent_spawned","subagent_id":"kid-2","child_session_id":"kid-2","description":"Slow kid"'
      upd '"sessionUpdate":"tool_call_update","toolCallId":"c3","status":"completed","content":[{"type":"content","content":{"type":"text","text":"Subagent started in the background.\nsubagent_id: kid-2"}}]'
      ( i=0; while [ $i -lt 40 ]; do say "kid word $i " kid-2; sleep 0.05; i=$((i+1)); done
        note '"sessionUpdate":"turn_completed","prompt_id":"kid-p2","stop_reason":"end_turn"' kid-2
        note '"sessionUpdate":"subagent_finished","subagent_id":"kid-2","child_session_id":"kid-2","status":"completed","output":"kid done"'
        say "kid-2 reported."
        note '"sessionUpdate":"turn_completed","prompt_id":"subagent-completed-kid-2","stop_reason":"end_turn"'
        i=0; while [ $i -lt 60 ]; do say "kid3 word $i " kid-3; sleep 0.05; i=$((i+1)); done ) &
      note '"sessionUpdate":"subagent_spawned","subagent_id":"kid-3","child_session_id":"kid-3","description":"Slower kid"'
      sleep 1
      say "A helper is on it."
      note '"sessionUpdate":"turn_completed","prompt_id":"p-bg","stop_reason":"end_turn"'
      answer "$id" '{"stopReason":"end_turn"}' ;;
    *) say "answer $n from $$"; answer "$id" '{"stopReason":"end_turn"}' ;;
    esac
    case "$p" in *die*) exit 0 ;; esac ;;
  esac
done
"#
        .replace("{STARTS}", &starts.display().to_string())
        .replace("{STDIN}", &stdin.display().to_string())
        .replace("{FAILS}", &home.join("load-fails").display().to_string())
        .replace("{WATCH}", &watch_until_ended());
        let bin = write_fake_cli(&home, cli, &script);
        let mut cmd = vec![bin.display().to_string()];
        cmd.extend(args.iter().map(|a| a.to_string()));
        insert_spawned_agent(AgentConfig::new(
            id.into(),
            id.into(),
            cmd,
            Some(home.display().to_string()),
        ))
        .unwrap();
        (starts, stdin)
    }

    /// The ACP requests a fake took, in order, by method.
    fn acp_methods(stdin: &std::path::Path) -> Vec<String> {
        fs::read_to_string(stdin)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter_map(|v| v.get("method").and_then(|m| m.as_str()).map(str::to_string))
            .collect()
    }

    /// The ACP requests a fake took for `method`.
    fn acp_requests(stdin: &std::path::Path, method: &str) -> Vec<serde_json::Value> {
        fs::read_to_string(stdin)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|v| v.get("method").and_then(|m| m.as_str()) == Some(method))
            .collect()
    }

    fn prompt_text(request: &serde_json::Value) -> String {
        request
            .pointer("/params/prompt/0/text")
            .and_then(|t| t.as_str())
            .unwrap_or_default()
            .to_string()
    }

    /// grok stays up between turns as an ACP server: the process that
    /// answered the first prompt answers the second, in the session it opened
    /// with the team rules, and no prompt goes on its command line.
    #[test]
    fn grok_answers_every_turn_from_one_process() {
        paths::testing::with_home("acp-one", || {
            let bot = test_id("acpone");
            let (starts, stdin) = fake_acp(&bot, "grok", &["--always-approve"]);
            wait_idle(&bot);
            send_agent(&bot, "first-prompt").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            send_agent(&bot, "- two").unwrap();
            let pid = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "no second answer", || {
                told(&bot, &format!("answer 2 from {pid}"))
            });
            wait_idle(&bot);
            assert_eq!(
                assistant_texts(&bot),
                [
                    format!("answer 1 from {pid}"),
                    format!("answer 2 from {pid}")
                ]
            );
            assert_eq!(started_pids(&starts), [pid.clone()]);
            let argv = fs::read_to_string(&starts).unwrap();
            assert!(
                argv.contains("agent --always-approve --no-leader stdio"),
                "{argv}"
            );
            assert!(!argv.contains("first-prompt"), "the prompt went on argv");
            assert_eq!(
                acp_methods(&stdin),
                [
                    "initialize",
                    "session/new",
                    "session/prompt",
                    "session/prompt"
                ]
            );
            let opened = &acp_requests(&stdin, "session/new")[0];
            let rules = opened
                .pointer("/params/_meta/rules")
                .unwrap()
                .as_str()
                .unwrap();
            assert!(rules.contains("crew tell"), "{rules}");
            let prompts = acp_requests(&stdin, "session/prompt");
            assert!(prompt_text(&prompts[0]).ends_with("first-prompt"));
            assert!(prompt_text(&prompts[1]).ends_with("- two"));
            for prompt in &prompts {
                assert_eq!(
                    prompt.pointer("/params/sessionId").unwrap(),
                    &format!("s-{pid}")
                );
            }
            remove_agent(&bot).unwrap();
            eventually(Duration::from_secs(5), "removal left grok up", || {
                !pid_alive(&pid)
            });
        });
    }

    /// grok answered and left a CI watch running. The bot is idle and shows
    /// the watch, a send goes to the same process at once while it runs, and
    /// grok's word when the watch ends is a reply of its own.
    #[test]
    fn grok_takes_a_send_while_it_watches() {
        paths::testing::with_home("acp-watch", || {
            let bot = test_id("acpwatch");
            let (starts, _) = fake_acp(&bot, "grok", &["--always-approve"]);
            wait_idle(&bot);
            send_agent(&bot, "watch the CI").unwrap();
            eventually(Duration::from_secs(5), "the watch was not shown", || {
                watch_of(&bot) == ["Watch PR 12 CI"] && !agent_busy(&bot).unwrap()
            });
            send_agent(&bot, "다음 거").unwrap();
            assert!(queued_text(&bot).is_empty(), "a send waited on the watch");
            let pid = started_pids(&starts)[0].clone();
            // The watch runs until the test ends it, so the answer comes
            // while it runs however loaded the machine is.
            eventually(Duration::from_secs(10), "the send was not answered", || {
                told(&bot, &format!("answer 2 from {pid}"))
            });
            // A turn hides the watch until it settles, and its answer shows
            // a moment before that.
            eventually(Duration::from_secs(10), "the send stopped the watch", || {
                watch_of(&bot) == ["Watch PR 12 CI"] && !agent_busy(&bot).unwrap()
            });
            end_watch();
            eventually(
                Duration::from_secs(10),
                "the later answer was dropped",
                || told(&bot, "CI 통과했어요"),
            );
            wait_idle(&bot);
            assert_eq!(
                assistant_texts(&bot),
                [
                    "CI 끝나면 알려줄게요".to_string(),
                    format!("answer 2 from {pid}"),
                    "CI 통과했어요".to_string()
                ]
            );
            let monitor = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.kind == Some(crate::protocol::MessageKind::Tool));
            let monitor = monitor.expect("no tool card for the watch");
            assert_eq!(monitor.from, "monitor");
            assert!(monitor.text.contains("watch.sh"), "{}", monitor.text);
            assert!(watch_of(&bot).is_empty(), "the watch outlived the task");
            assert_eq!(started_pids(&starts), [pid]);
            remove_agent(&bot).unwrap();
        });
    }

    /// A grok subagent's words are a side chat, not the bot's reply, as with
    /// one-shot grok. Over ACP they come a token at a time, spaces and all.
    #[test]
    fn a_grok_subagent_speaks_in_a_side_chat() {
        paths::testing::with_home("acp-spawn", || {
            let bot = test_id("acpspawn");
            fake_acp(&bot, "grok", &["--always-approve"]);
            wait_idle(&bot);
            send_agent(&bot, "spawn a helper").unwrap();
            eventually(Duration::from_secs(5), "no answer", || {
                told(&bot, "The subagent is done.")
            });
            wait_idle(&bot);
            assert_eq!(assistant_texts(&bot), ["The subagent is done."]);
            let notes: Vec<_> = crate::transcript::messages(&bot)
                .into_iter()
                .filter(|m| m.kind == Some(crate::protocol::MessageKind::Received))
                .collect();
            assert_eq!(notes.len(), 1, "{notes:?}");
            assert_eq!(notes[0].text, "KIWI is the word the subagent found for you");
            assert!(notes[0].from.starts_with("sub:c2:"), "{}", notes[0].from);
            let cards = crate::transcript::messages(&bot)
                .into_iter()
                .filter(|m| m.kind == Some(crate::protocol::MessageKind::Tool))
                .count();
            assert_eq!(cards, 0, "the spawn showed as a tool card");
            remove_agent(&bot).unwrap();
        });
    }

    /// grok answered and left a subagent running in the background. The bot
    /// shows working until the subagent reports, and a send waits for it.
    #[test]
    fn a_grok_bot_works_while_its_subagent_runs() {
        paths::testing::with_home("acp-bgwork", || {
            let bot = test_id("acpbgwork");
            fake_acp(&bot, "grok", &["--always-approve"]);
            wait_idle(&bot);
            send_agent(&bot, "bgkid please").unwrap();
            eventually(Duration::from_secs(5), "no answer", || told(&bot, "A helper is on it."));
            assert!(agent_busy(&bot).unwrap(), "idle while the subagent runs");
            send_agent(&bot, "next one").unwrap();
            assert_eq!(queued_text(&bot), ["next one"], "the send did not wait");
            eventually(Duration::from_secs(10), "never idle after the subagent", || {
                told(&bot, "kid-2 reported.") && !agent_busy(&bot).unwrap()
            });
            eventually(Duration::from_secs(10), "the send never went", || {
                assistant_texts(&bot).iter().any(|t| t.starts_with("answer "))
            });
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// A subagent grok left running when it answered talks between turns.
    /// The next send goes to the same process, so the subagent goes on.
    #[test]
    fn a_send_while_a_grok_subagent_runs_keeps_the_process() {
        paths::testing::with_home("acp-bgkid", || {
            let bot = test_id("acpbgkid");
            let (starts, stdin) = fake_acp(&bot, "grok", &["--always-approve"]);
            wait_idle(&bot);
            send_agent(&bot, "bgkid please").unwrap();
            std::thread::sleep(Duration::from_millis(500));
            send_agent(&bot, "second").unwrap();
            eventually(Duration::from_secs(10), "kid-2 never reported", || {
                told(&bot, "kid-2 reported.")
            });
            std::thread::sleep(Duration::from_millis(300));
            send_agent(&bot, "third").unwrap();
            let pid = started_pids(&starts)[0].clone();
            let deadline = Instant::now() + patience(Duration::from_secs(10));
            while assistant_texts(&bot).iter().filter(|t| t.starts_with("answer ")).count() < 2 {
                assert!(
                    Instant::now() < deadline,
                    "no second answer: {:?} starts {:?} stdin {:?}",
                    assistant_texts(&bot),
                    started_pids(&starts),
                    acp_methods(&stdin)
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(Duration::from_secs(2));
            assert_eq!(started_pids(&starts), [pid.clone()], "{:?}", acp_methods(&stdin));
            remove_agent(&bot).unwrap();
        });
    }

    /// A grok process that went away between turns is started again for the
    /// next one and loads the session it had. What the load tells over again
    /// is not a reply.
    #[test]
    fn grok_that_exited_loads_its_session_again() {
        paths::testing::with_home("acp-respawn", || {
            let bot = test_id("acprespawn");
            let (starts, stdin) = fake_acp(&bot, "grok", &["--always-approve"]);
            wait_idle(&bot);
            send_agent(&bot, "die after this").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            let first = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "the first process stayed", || {
                !pid_alive(&first)
            });
            send_agent(&bot, "again").unwrap();
            eventually(Duration::from_secs(5), "no answer after the exit", || {
                assistant_texts(&bot).len() == 2
            });
            wait_idle(&bot);
            let pids = started_pids(&starts);
            assert_eq!(pids.len(), 2, "{pids:?}");
            assert_eq!(
                assistant_texts(&bot),
                [
                    format!("answer 1 from {first}"),
                    format!("answer 1 from {}", pids[1])
                ]
            );
            let loaded = acp_requests(&stdin, "session/load");
            assert_eq!(loaded.len(), 1);
            assert_eq!(
                loaded[0].pointer("/params/sessionId").unwrap(),
                &format!("s-{first}")
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// `crew reconnect` during a turn: once it ends, grok goes, starts again
    /// on the same session, and hears it may go on. Three in ten minutes, no
    /// more.
    #[test]
    fn a_bot_starts_its_cli_again_to_reconnect_its_tools() {
        paths::testing::with_home("acp-reconnect", || {
            let bot = test_id("acpreconnect");
            let (starts, stdin) = fake_acp(&bot, "grok", &["--always-approve"]);
            wait_idle(&bot);
            send_agent(&bot, "slow one").unwrap();
            eventually(Duration::from_secs(5), "the turn never spoke", || turn_heard(&bot));
            let first = started_pids(&starts)[0].clone();
            let Event::Reconnecting { now, fresh_each_turn } = request_reconnect(&bot).unwrap() else {
                panic!("no answer to the reconnect");
            };
            assert!(!now && !fresh_each_turn, "it should wait for the turn");
            assert!(pid_alive(&first), "the turn was cut");
            eventually(Duration::from_secs(10), "the note never came", || {
                started_pids(&starts).len() == 2
                    && assistant_texts(&bot).len() == 2
            });
            wait_idle(&bot);
            let pids = started_pids(&starts);
            assert!(!pid_alive(&first), "the old grok stayed");
            assert_eq!(
                acp_requests(&stdin, "session/load")[0].pointer("/params/sessionId").unwrap(),
                &format!("s-{first}"),
                "not the same session"
            );
            let note = prompt_text(acp_requests(&stdin, "session/prompt").last().unwrap());
            assert!(note.contains("[crew system]") && note.contains("tools (MCP) are connected anew"), "{note}");
            assert!(
                crate::transcript::messages(&bot)
                    .iter()
                    .any(|m| m.text.contains("도구를 다시 연결하려고")),
                "no line in the chat"
            );
            assert!(assistant_texts(&bot)[1].ends_with(&format!("from {}", pids[1])));
            // Idle: right away. Then the limit.
            let Event::Reconnecting { now, .. } = request_reconnect(&bot).unwrap() else { panic!() };
            assert!(now);
            wait_idle(&bot);
            request_reconnect(&bot).unwrap();
            wait_idle(&bot);
            let err = request_reconnect(&bot).unwrap_err().to_string();
            assert!(err.contains("3 times in the last 10 minutes"), "{err}");
            remove_agent(&bot).unwrap();
        });
    }

    /// A bot on a terminal command Crew does not know has no session to
    /// start again on, and is told so.
    #[test]
    fn a_terminal_bot_cannot_reconnect() {
        paths::testing::with_home("pty-reconnect", || {
            let bot = test_id("ptyreconnect");
            insert_spawned_agent(AgentConfig::new(bot.clone(), bot.clone(), vec!["cat".into()], None)).unwrap();
            let err = request_reconnect(&bot).unwrap_err().to_string();
            assert!(err.contains("not a CLI Crew knows"), "{err}");
            remove_agent(&bot).unwrap();
        });
    }

    /// A stop cancels the grok turn and leaves the process up, with what it
    /// runs in the background. The next prompt goes to the same process.
    /// A routine whose last run is still waiting in line is skipped, with a
    /// line in the chat. Once that run has started, the next one queues.
    #[test]
    fn a_routine_whose_last_run_still_waits_is_skipped() {
        paths::testing::with_home("routine-skip", || {
            let bot = test_id("routineskip");
            fake_acp(&bot, "grok", &["--always-approve"]);
            wait_idle(&bot);
            send_agent(&bot, "hang on").unwrap();
            eventually(Duration::from_secs(5), "the turn never spoke", || {
                turn_heard(&bot)
            });
            let waiting = |name: &str| {
                inbox()
                    .lock()
                    .unwrap()
                    .get(&bot)
                    .map_or(0, |q| q.iter().filter(|i| i.origin.routine.as_deref() == Some(name)).count())
            };
            fire_routine(&bot, "점검", "check-a").unwrap();
            fire_routine(&bot, "점검", "check-b").unwrap();
            fire_routine(&bot, "다른 일", "other-c").unwrap();
            assert_eq!(waiting("점검"), 1);
            assert_eq!(waiting("다른 일"), 1);
            let skipped = crate::transcript::messages(&bot)
                .into_iter()
                .filter(|m| m.text.contains("이번 실행은 건너뛰었어요"))
                .count();
            assert_eq!(skipped, 1);
            // The run that waited starts once the turn is stopped; the next
            // one queues behind it.
            interrupt_turn(&bot).unwrap();
            eventually(Duration::from_secs(10), "the waiting run never started", || {
                waiting("점검") == 0
            });
            fire_routine(&bot, "점검", "check-d").unwrap();
            let skipped = crate::transcript::messages(&bot)
                .into_iter()
                .filter(|m| m.text.contains("이번 실행은 건너뛰었어요"))
                .count();
            assert_eq!(skipped, 1, "a run behind one that started was skipped");
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// With "skip while running" on, a run that comes due while the last run
    /// of the same routine is still going is skipped, with a line in the chat.
    /// Off, it queues behind it. A run of another routine queues either way.
    #[test]
    fn a_routine_that_skips_while_running_is_skipped_behind_its_own_turn() {
        paths::testing::with_home("routine-skip-running", || {
            let bot = test_id("routineskiprun");
            fake_acp(&bot, "grok", &["--always-approve"]);
            wait_idle(&bot);
            let waiting = |name: &str| {
                inbox()
                    .lock()
                    .unwrap()
                    .get(&bot)
                    .map_or(0, |q| q.iter().filter(|i| i.origin.routine.as_deref() == Some(name)).count())
            };
            let skipped_lines = || {
                crate::transcript::messages(&bot)
                    .into_iter()
                    .filter(|m| m.text.contains("아직 끝나지 않아 이번 실행은 건너뛰었어요"))
                    .count()
            };
            // The first run starts at once and hangs.
            assert!(!fire_routine_with(&bot, "점검", "hang on", true).unwrap());
            eventually(Duration::from_secs(5), "the turn never spoke", || turn_heard(&bot));
            assert!(routine_running(&bot, "점검"));
            assert!(!routine_running(&bot, "다른 일"));
            // On: the next run of it is skipped, with a line in the chat.
            assert!(fire_routine_with(&bot, "점검", "check-a", true).unwrap());
            assert_eq!(skipped_lines(), 1);
            assert_eq!(waiting("점검"), 0);
            // Another routine is not in its way.
            assert!(!fire_routine_with(&bot, "다른 일", "other-b", true).unwrap());
            assert_eq!(waiting("다른 일"), 1);
            // Off: it queues behind the run that is going.
            assert!(!fire_routine_with(&bot, "점검", "check-c", false).unwrap());
            assert_eq!(waiting("점검"), 1);
            assert_eq!(skipped_lines(), 1);
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    #[test]
    fn a_stop_cancels_the_grok_turn_and_keeps_the_process() {
        paths::testing::with_home("acp-stop", || {
            let bot = test_id("acpstop");
            let (starts, stdin) = fake_acp(&bot, "grok", &["--always-approve"]);
            wait_idle(&bot);
            send_agent(&bot, "hang on").unwrap();
            eventually(Duration::from_secs(5), "the turn never spoke", || {
                turn_heard(&bot)
            });
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            send_agent(&bot, "next").unwrap();
            let pid = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "no answer after the stop", || {
                told(&bot, &format!("answer 2 from {pid}"))
            });
            wait_idle(&bot);
            assert_eq!(started_pids(&starts), [pid.clone()]);
            assert!(pid_alive(&pid), "the stop killed grok");
            assert_eq!(
                acp_methods(&stdin),
                [
                    "initialize",
                    "session/new",
                    "session/prompt",
                    "session/cancel",
                    "session/prompt"
                ]
            );
            assert!(
                !turn_failed(&bot),
                "a stopped turn then an answer reads failed"
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// grok that does not end a cancelled turn is stuck, and goes as a stop
    /// took it before. The next turn starts it again on its session.
    #[test]
    fn grok_that_ignores_a_stop_is_killed() {
        paths::testing::with_home("acp-deaf", || {
            let bot = test_id("acpdeaf");
            let (starts, stdin) = fake_acp(&bot, "grok", &["--always-approve"]);
            wait_idle(&bot);
            send_agent(&bot, "hang, deaf").unwrap();
            eventually(Duration::from_secs(5), "the turn never spoke", || {
                turn_heard(&bot)
            });
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            let first = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "the stuck grok stayed", || {
                !pid_alive(&first)
            });
            send_agent(&bot, "again").unwrap();
            eventually(Duration::from_secs(5), "no answer after the kill", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            assert_eq!(started_pids(&starts).len(), 2);
            assert_eq!(acp_requests(&stdin, "session/load").len(), 1);
            remove_agent(&bot).unwrap();
        });
    }

    /// A session grok cannot load is dropped, as a one-shot resume that found
    /// no session was, and the same message goes once more on a new one. A
    /// cloned bot met this on the first message after its folder was set.
    #[test]
    fn a_grok_session_that_will_not_load_is_dropped() {
        paths::testing::with_home("acp-gone", || {
            let bot = test_id("acpgone");
            let (starts, stdin) = fake_acp(&bot, "grok", &["--always-approve"]);
            wait_idle(&bot);
            send_agent(&bot, "die after this").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            let first = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "the first process stayed", || {
                !pid_alive(&first)
            });
            fs::write(paths::home_dir().join("load-fails"), "").unwrap();
            send_agent(&bot, "two").unwrap();
            eventually(Duration::from_secs(5), "no answer on a new session", || {
                let pids = started_pids(&starts);
                pids.len() == 3 && told(&bot, &format!("answer 1 from {}", pids[2]))
            });
            wait_idle(&bot);
            assert!(!turn_failed(&bot), "the message was lost with the session");
            assert!(
                !crate::transcript::messages(&bot).iter().any(|m| m
                    .text
                    .contains(&format!("could not open session s-{first}"))),
                "the lost session's error reached the chat"
            );
            assert!(crew_lines(&bot).is_empty(), "{:?}", crew_lines(&bot));
            assert_eq!(
                acp_methods(&stdin)
                    .iter()
                    .filter(|m| *m == "session/new")
                    .count(),
                2
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// What grok was started with changed, here the model: the next turn
    /// starts a new process on the same session, and the old one goes.
    #[test]
    fn a_model_change_starts_grok_again() {
        paths::testing::with_home("acp-model", || {
            let bot = test_id("acpmodel");
            let (starts, stdin) = fake_acp(&bot, "grok", &["--always-approve"]);
            wait_idle(&bot);
            send_agent(&bot, "one").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            configs().lock().unwrap().get_mut(&bot).unwrap().model = Some("other-model".into());
            send_agent(&bot, "two").unwrap();
            eventually(Duration::from_secs(5), "no second answer", || {
                assistant_texts(&bot).len() == 2
            });
            wait_idle(&bot);
            let pids = started_pids(&starts);
            assert_eq!(pids.len(), 2, "{pids:?}");
            let log = fs::read_to_string(&starts).unwrap();
            assert!(
                log.lines().nth(1).unwrap().contains("--model other-model"),
                "{log}"
            );
            let loaded = acp_requests(&stdin, "session/load");
            assert_eq!(
                loaded[0].pointer("/params/sessionId").unwrap(),
                &format!("s-{}", pids[0])
            );
            assert!(!pid_alive(&pids[0]), "the old one stayed");
            remove_agent(&bot).unwrap();
        });
    }

    /// agy starts no reply by itself and has nothing that would end one, so
    /// a word it says between turns opens no turn: the bot stays idle, and
    /// the next send goes through.
    #[test]
    fn a_stray_agy_line_between_turns_opens_no_turn() {
        paths::testing::with_home("acp-agy-stray", || {
            let bot = test_id("acpagystray");
            let (starts, _) = fake_acp(&bot, "agy", &[]);
            wait_idle(&bot);
            send_agent(&bot, "stray").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            std::thread::sleep(Duration::from_millis(1000));
            assert!(!agent_busy(&bot).unwrap(), "a stray line held the bot");
            send_agent(&bot, "next").unwrap();
            let pid = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "no second answer", || {
                told(&bot, &format!("answer 2 from {pid}"))
            });
            wait_idle(&bot);
            assert_eq!(
                assistant_texts(&bot),
                [
                    format!("answer 1 from {pid}"),
                    format!("answer 2 from {pid}")
                ]
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// agy stays up as an ACP server too. It gets its model, effort and the
    /// team rules on the session, and keeps the conversation itself, so a
    /// later prompt is the message alone.
    #[test]
    fn agy_answers_every_turn_from_one_session() {
        paths::testing::with_home("acp-agy", || {
            let bot = test_id("acpagy");
            let (starts, stdin) = fake_acp(&bot, "agy", &[]);
            {
                let mut configs = configs().lock().unwrap();
                let cfg = configs.get_mut(&bot).unwrap();
                cfg.model = Some("gemini-3.8-flash-low".into());
                cfg.effort = Some(crate::config::Effort::Low);
            }
            wait_idle(&bot);
            send_agent(&bot, "first-prompt").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            send_agent(&bot, "second-prompt").unwrap();
            let pid = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "no second answer", || {
                told(&bot, &format!("answer 2 from {pid}"))
            });
            wait_idle(&bot);
            assert_eq!(started_pids(&starts), [pid.clone()]);
            let argv = fs::read_to_string(&starts).unwrap();
            assert!(
                argv.contains(" acp --dangerously-skip-permissions"),
                "{argv}"
            );
            assert_eq!(
                acp_methods(&stdin),
                [
                    "initialize",
                    "session/new",
                    "session/set_model",
                    "session/set_config_option",
                    "session/prompt",
                    "session/prompt"
                ]
            );
            let opened = &acp_requests(&stdin, "session/new")[0];
            let append = opened
                .pointer("/params/_meta/antigravity/systemPrompt/append")
                .and_then(|a| a.as_str())
                .unwrap();
            assert!(append.contains("crew tell"), "{append}");
            let model = &acp_requests(&stdin, "session/set_model")[0];
            assert_eq!(
                model.pointer("/params/modelId").unwrap(),
                "gemini-3.8-flash-low"
            );
            let effort = &acp_requests(&stdin, "session/set_config_option")[0];
            assert_eq!(effort.pointer("/params/value").unwrap(), "low");
            let prompts = acp_requests(&stdin, "session/prompt");
            // The rules went to the session, not ahead of each prompt.
            assert!(!prompt_text(&prompts[0]).contains("crew tell"));
            assert!(prompt_text(&prompts[1]).ends_with("second-prompt"));
            assert!(!prompt_text(&prompts[1]).contains("first-prompt"));
            remove_agent(&bot).unwrap();
        });
    }

    /// A stand-in codex that stays up and speaks app-server JSON-RPC on stdio,
    /// as `codex app-server` does. Each start goes on a line of `starts` (pid,
    /// then argv), each stdin line on one of `stdin`. It opens thread `t-<pid>`,
    /// or resumes the one asked for. A prompt answers `answer <n> from <pid>`.
    /// With `hang` it opens a turn and waits for `turn/interrupt`. With `deaf`
    /// it ignores that and leaves a child that touches `outlived`. With `die`
    /// it answers and exits. With `watch` it starts a command, answers, and
    /// once that command ends a moment later says so in a reply of its own.
    /// The first ordinary turn also asks for a command approval. With
    /// `load-fails` in the home, the next resume finds no thread.
    fn fake_codex(id: &str) -> (PathBuf, PathBuf) {
        paths::write_notifications_enabled(false);
        let home = paths::home_dir();
        let (starts, stdin) = (home.join("starts"), home.join("stdin"));
        let script = r#"{ printf '%s ' "$$" "$@" | tr '\n' ' '; echo; } >> '{STARTS}'
sid=; n=0; tid=; deaf=
req_id() { printf '%s' "$1" | sed -n 's/^{"id":\([0-9]*\).*/\1/p'; }
say() {
  printf '{"jsonrpc":"2.0","method":"item/agentMessage/delta","params":{"delta":"%s","itemId":"m%s","threadId":"%s","turnId":"%s"}}\n' "$1" "$n" "$sid" "$tid"
  printf '{"jsonrpc":"2.0","method":"item/completed","params":{"item":{"id":"m%s","text":"%s","type":"agentMessage"},"threadId":"%s","turnId":"%s"}}\n' "$n" "$1" "$sid" "$tid"
}
finish() {
  printf '{"jsonrpc":"2.0","method":"turn/completed","params":{"threadId":"%s","turn":{"id":"%s","status":"%s"}}}\n' "$sid" "$tid" "$1"
}
begin() {
  n=$((n+1))
  tid="turn-$n"
  printf '{"jsonrpc":"2.0","id":%s,"result":{"turn":{"id":"%s","status":"inProgress"}}}\n' "$id" "$tid"
  printf '{"jsonrpc":"2.0","method":"turn/started","params":{"threadId":"%s","turn":{"id":"%s","status":"inProgress"}}}\n' "$sid" "$tid"
}
while IFS= read -r line; do
  printf '%s\n' "$line" >> '{STDIN}'
  case "$line" in
  *'"method":"initialize"'*)
    printf '{"jsonrpc":"2.0","id":%s,"result":{"userAgent":"fake"}}\n' "$(req_id "$line")" ;;
  *'"method":"initialized"'*) ;;
  *'"method":"thread/start"'*)
    sid="t-$$"
    printf '{"jsonrpc":"2.0","id":%s,"result":{"thread":{"id":"%s"}}}\n' "$(req_id "$line")" "$sid" ;;
  *'"method":"thread/resume"'*)
    id=$(req_id "$line")
    want=$(printf '%s' "$line" | sed -n 's/.*"threadId":"\([^"]*\)".*/\1/p')
    if [ -e '{FAILS}' ]; then
      rm '{FAILS}'
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32603,"message":"no rollout found for thread id %s"}}\n' "$id" "$want"
    else
      sid=$want
      printf '{"jsonrpc":"2.0","id":%s,"result":{"thread":{"id":"%s"}}}\n' "$id" "$sid"
    fi ;;
  *'"method":"turn/interrupt"'*)
    id=$(req_id "$line")
    printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32600,"message":"interrupt ack"}}\n' "$id"
    if [ -z "$deaf" ] && [ -n "$tid" ]; then finish interrupted; tid=; fi ;;
  *'"method":"turn/start"'*)
    id=$(req_id "$line")
    p=$(printf '%s' "$line" | sed -e 's/.*"text":"//' -e 's/","type":"text".*//')
    p=${p##*\\n}
    case "$p" in *deaf*) deaf=1 ;; *) deaf= ;; esac
    case "$p" in
    *hang*) begin ;;
    *watch*)
      begin
      printf '{"jsonrpc":"2.0","method":"item/started","params":{"item":{"command":"Watch PR 12 CI","id":"c1","status":"inProgress","type":"commandExecution"},"threadId":"%s","turnId":"%s"}}\n' "$sid" "$tid"
      say "CI 끝나면 알려줄게요"
      finish completed
      ( {WATCH}
        printf '{"jsonrpc":"2.0","method":"item/completed","params":{"item":{"command":"Watch PR 12 CI","id":"c1","status":"completed","type":"commandExecution"},"threadId":"%s"}}\n' "$sid"
        printf '{"jsonrpc":"2.0","method":"turn/started","params":{"threadId":"%s","turn":{"id":"later","status":"inProgress"}}}\n' "$sid"
        printf '{"jsonrpc":"2.0","method":"item/agentMessage/delta","params":{"delta":"CI 통과했어요","itemId":"mlater","threadId":"%s","turnId":"later"}}\n' "$sid"
        printf '{"jsonrpc":"2.0","method":"item/completed","params":{"item":{"id":"mlater","text":"CI 통과했어요","type":"agentMessage"},"threadId":"%s","turnId":"later"}}\n' "$sid"
        printf '{"jsonrpc":"2.0","method":"turn/completed","params":{"threadId":"%s","turn":{"id":"later","status":"completed"}}}\n' "$sid"
      ) & ;;
    *die*) begin; say "answer $n from $$"; finish completed; exit 0 ;;
    *)
      begin
      if [ "$n" -eq 1 ]; then
        printf '{"jsonrpc":"2.0","id":7,"method":"item/commandExecution/requestApproval","params":{"threadId":"%s"}}\n' "$sid"
        printf '{"jsonrpc":"2.0","id":8,"method":"item/permissions/requestApproval","params":{"permissions":{"network":{"enabled":true}},"threadId":"%s"}}\n' "$sid"
      fi
      say "answer $n from $$"
      finish completed ;;
    esac
    case "$p" in *deaf*) ( sleep 2.5; touch '{OUTLIVED}' ) & ;; esac ;;
  esac
done
"#
        .replace("{STARTS}", &starts.display().to_string())
        .replace("{STDIN}", &stdin.display().to_string())
        .replace("{FAILS}", &home.join("load-fails").display().to_string())
        .replace("{OUTLIVED}", &home.join("outlived").display().to_string())
        .replace("{WATCH}", &watch_until_ended());
        let bin = write_fake_cli(&home, "codex", &script);
        insert_spawned_agent(AgentConfig::new(
            id.into(),
            id.into(),
            vec![bin.display().to_string(), "--yolo".into()],
            Some(home.display().to_string()),
        ))
        .unwrap();
        (starts, stdin)
    }

    fn codex_input(request: &serde_json::Value) -> String {
        request
            .pointer("/params/input/0/text")
            .and_then(|t| t.as_str())
            .unwrap_or_default()
            .to_string()
    }

    /// Codex stays up between turns as `codex app-server`: the process that
    /// answered the first prompt answers the second, `--yolo` is the thread's
    /// approval policy rather than a flag, and a command approval is accepted.
    #[test]
    fn codex_answers_every_turn_from_one_process() {
        paths::testing::with_home("codex-one", || {
            let bot = test_id("codexone");
            let (starts, stdin) = fake_codex(&bot);
            wait_idle(&bot);
            send_agent(&bot, "first-prompt").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            send_agent(&bot, "- two").unwrap();
            let pid = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "no second answer", || {
                told(&bot, &format!("answer 2 from {pid}"))
            });
            wait_idle(&bot);
            assert_eq!(
                assistant_texts(&bot),
                [
                    format!("answer 1 from {pid}"),
                    format!("answer 2 from {pid}")
                ]
            );
            assert_eq!(started_pids(&starts), [pid.clone()]);
            let argv = fs::read_to_string(&starts).unwrap();
            assert!(argv.contains(" app-server"), "{argv}");
            assert!(!argv.contains("--yolo"), "{argv}");
            assert!(!argv.contains("first-prompt"), "the prompt went on argv");
            assert_eq!(
                acp_methods(&stdin),
                [
                    "initialize",
                    "initialized",
                    "thread/start",
                    "turn/start",
                    "turn/start"
                ]
            );
            let opened = &acp_requests(&stdin, "thread/start")[0];
            let rules = opened
                .pointer("/params/developerInstructions")
                .and_then(|t| t.as_str())
                .unwrap_or("");
            assert!(rules.contains("crew tell"), "{rules}");
            assert_eq!(
                opened
                    .pointer("/params/approvalPolicy")
                    .and_then(|t| t.as_str()),
                Some("never")
            );
            assert_eq!(
                opened.pointer("/params/sandbox").and_then(|t| t.as_str()),
                Some("danger-full-access")
            );
            let prompts = acp_requests(&stdin, "turn/start");
            assert!(codex_input(&prompts[0]).ends_with("first-prompt"));
            assert!(codex_input(&prompts[1]).ends_with("- two"));
            assert_eq!(
                prompts[1]
                    .pointer("/params/sandboxPolicy/type")
                    .and_then(|t| t.as_str()),
                Some("dangerFullAccess")
            );
            let lines = fs::read_to_string(&stdin).unwrap();
            assert!(
                lines.contains(r#""decision":"accept""#),
                "a command approval was not accepted: {lines}"
            );
            assert!(
                lines.contains(r#""id":8,"jsonrpc":"2.0","result":{"permissions":{"network":{"enabled":true}}}"#),
                "a permissions approval was not granted: {lines}"
            );
            remove_agent(&bot).unwrap();
            eventually(Duration::from_secs(5), "removal left codex up", || {
                !pid_alive(&pid)
            });
        });
    }

    /// Codex answered and left a command running. The bot is idle and shows
    /// it, a send goes to the same process at once, and the word when the
    /// command ends is a reply of its own. The command is a tool card.
    #[test]
    fn codex_takes_a_send_while_it_watches() {
        paths::testing::with_home("codex-watch", || {
            let bot = test_id("codexwatch");
            let (starts, _) = fake_codex(&bot);
            wait_idle(&bot);
            send_agent(&bot, "watch the CI").unwrap();
            eventually(Duration::from_secs(5), "the watch was not shown", || {
                watch_of(&bot) == ["Watch PR 12 CI"] && !agent_busy(&bot).unwrap()
            });
            send_agent(&bot, "다음 거").unwrap();
            assert!(queued_text(&bot).is_empty(), "a send waited on the watch");
            let pid = started_pids(&starts)[0].clone();
            // The watch runs until the test ends it, so the answer comes
            // while it runs however loaded the machine is.
            eventually(Duration::from_secs(10), "the send was not answered", || {
                told(&bot, &format!("answer 2 from {pid}"))
            });
            // A turn hides the watch until it settles, and its answer shows
            // a moment before that.
            eventually(Duration::from_secs(10), "the send stopped the watch", || {
                watch_of(&bot) == ["Watch PR 12 CI"] && !agent_busy(&bot).unwrap()
            });
            end_watch();
            eventually(
                Duration::from_secs(10),
                "the later answer was dropped",
                || told(&bot, "CI 통과했어요"),
            );
            wait_idle(&bot);
            assert_eq!(
                assistant_texts(&bot),
                [
                    "CI 끝나면 알려줄게요".to_string(),
                    format!("answer 2 from {pid}"),
                    "CI 통과했어요".to_string()
                ]
            );
            let card = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.kind == Some(crate::protocol::MessageKind::Tool));
            let card = card.expect("no tool card for the command");
            assert_eq!(card.from, "command");
            assert!(card.text.contains("Watch PR 12 CI"), "{}", card.text);
            assert!(watch_of(&bot).is_empty(), "the watch outlived the task");
            assert_eq!(started_pids(&starts), [pid]);
            remove_agent(&bot).unwrap();
        });
    }

    /// A codex process that went away between turns is started again and
    /// resumes the thread it had.
    #[test]
    fn codex_that_exited_resumes_its_thread() {
        paths::testing::with_home("codex-respawn", || {
            let bot = test_id("codexrespawn");
            let (starts, stdin) = fake_codex(&bot);
            wait_idle(&bot);
            send_agent(&bot, "die after this").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            let first = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "the first process stayed", || {
                !pid_alive(&first)
            });
            send_agent(&bot, "again").unwrap();
            eventually(Duration::from_secs(5), "no answer after the exit", || {
                assistant_texts(&bot).len() == 2
            });
            wait_idle(&bot);
            let pids = started_pids(&starts);
            assert_eq!(pids.len(), 2, "{pids:?}");
            assert_eq!(
                assistant_texts(&bot),
                [
                    format!("answer 1 from {first}"),
                    format!("answer 1 from {}", pids[1])
                ]
            );
            let loaded = acp_requests(&stdin, "thread/resume");
            assert_eq!(loaded.len(), 1);
            assert_eq!(
                loaded[0]
                    .pointer("/params/threadId")
                    .and_then(|t| t.as_str()),
                Some(format!("t-{first}")).as_deref()
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// A stop on the next turn interrupts that turn, not the one that already
    /// finished, and its request id is not a `turn/start`.
    #[test]
    fn a_stop_interrupts_the_codex_turn_that_just_started() {
        paths::testing::with_home("codex-stop-next", || {
            let bot = test_id("codexstop2");
            let (starts, stdin) = fake_codex(&bot);
            wait_idle(&bot);
            send_agent(&bot, "one").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            send_agent(&bot, "hang on").unwrap();
            eventually(
                Duration::from_secs(5),
                "the second turn never spoke",
                || turn_heard(&bot),
            );
            interrupt_turn(&bot).unwrap();
            send_agent(&bot, "next").unwrap();
            let pid = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "no answer after the stop", || {
                told(&bot, &format!("answer 3 from {pid}"))
            });
            wait_idle(&bot);
            assert_eq!(started_pids(&starts), [pid.clone()]);
            assert!(pid_alive(&pid), "the stop killed codex");
            assert_eq!(
                assistant_texts(&bot),
                [
                    format!("answer 1 from {pid}"),
                    format!("answer 3 from {pid}")
                ]
            );
            let interrupts = acp_requests(&stdin, "turn/interrupt");
            assert_eq!(interrupts.len(), 1, "{interrupts:?}");
            assert_eq!(
                interrupts[0]
                    .pointer("/params/turnId")
                    .and_then(|t| t.as_str()),
                Some("turn-2")
            );
            let start_ids: Vec<_> = acp_requests(&stdin, "turn/start")
                .iter()
                .map(|r| r.get("id").and_then(|id| id.as_u64()))
                .collect();
            let interrupt_id = interrupts[0].get("id").and_then(|id| id.as_u64());
            assert!(
                interrupt_id.is_some() && !start_ids.contains(&interrupt_id),
                "interrupt id {interrupt_id:?} collided with {start_ids:?}"
            );
            assert!(!turn_failed(&bot), "the stop read as a failed turn");
            remove_agent(&bot).unwrap();
        });
    }

    /// Without `--yolo` Codex does not stay on app-server. Each message is
    /// `codex exec`, and Crew never answers an approval for it.
    #[test]
    fn codex_without_yolo_stays_on_exec() {
        paths::testing::with_home("codex-noyolo", || {
            let bot = test_id("codexnoyolo");
            let (starts, stdin) = fake_codex(&bot);
            configs().lock().unwrap().get_mut(&bot).unwrap().cmd.pop();
            wait_idle(&bot);
            send_agent(&bot, "first-prompt").unwrap();
            eventually(Duration::from_secs(5), "exec never started", || {
                started_pids(&starts).len() == 1 && !agent_busy(&bot).unwrap()
            });
            send_agent(&bot, "second-prompt").unwrap();
            eventually(
                Duration::from_secs(5),
                "the second turn reused the process",
                || started_pids(&starts).len() == 2 && !agent_busy(&bot).unwrap(),
            );
            let log = fs::read_to_string(&starts).unwrap();
            let commands: Vec<&str> = log
                .lines()
                .map(|line| line.split_whitespace().nth(1).unwrap_or(""))
                .collect();
            assert_eq!(commands, ["exec", "exec"]);
            assert!(log.contains("first-prompt"));
            assert!(log.contains("second-prompt"));
            assert!(!log.contains(" app-server"));
            let lines = fs::read_to_string(&stdin).unwrap_or_default();
            assert!(
                !lines.contains("thread/start") && !lines.contains("\"decision\""),
                "an approval was answered off exec: {lines}"
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// A stop asks codex to interrupt the turn and leaves the process up.
    /// The next prompt goes to that same process.
    #[test]
    fn a_stop_interrupts_the_codex_turn_and_keeps_the_process() {
        paths::testing::with_home("codex-stop", || {
            let bot = test_id("codexstop");
            let (starts, stdin) = fake_codex(&bot);
            wait_idle(&bot);
            send_agent(&bot, "hang on").unwrap();
            eventually(Duration::from_secs(5), "the turn never spoke", || {
                turn_heard(&bot)
            });
            interrupt_turn(&bot).unwrap();
            send_agent(&bot, "next").unwrap();
            let pid = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "no answer after the stop", || {
                told(&bot, &format!("answer 2 from {pid}"))
            });
            wait_idle(&bot);
            assert_eq!(started_pids(&starts), [pid.clone()]);
            assert!(pid_alive(&pid), "the stop killed codex");
            assert_eq!(assistant_texts(&bot), [format!("answer 2 from {pid}")]);
            assert!(
                acp_methods(&stdin).contains(&"turn/interrupt".to_string()),
                "no turn/interrupt"
            );
            assert!(
                !turn_failed(&bot),
                "a stopped turn then an answer reads failed"
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// Codex that does not end a stopped turn is stuck, and goes as a stop
    /// took it before, with all it started. The next turn resumes its thread.
    #[test]
    fn codex_that_ignores_a_stop_is_killed() {
        paths::testing::with_home("codex-deaf", || {
            let bot = test_id("codexdeaf");
            let (starts, stdin) = fake_codex(&bot);
            wait_idle(&bot);
            send_agent(&bot, "hang, deaf").unwrap();
            eventually(Duration::from_secs(5), "the turn never spoke", || {
                turn_heard(&bot)
            });
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            let first = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "the stuck codex stayed", || {
                !pid_alive(&first)
            });
            std::thread::sleep(Duration::from_millis(2500));
            assert!(!paths::home_dir().join("outlived").exists());
            send_agent(&bot, "again").unwrap();
            eventually(Duration::from_secs(5), "no answer after the kill", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            assert_eq!(started_pids(&starts).len(), 2);
            let loaded = acp_requests(&stdin, "thread/resume");
            assert_eq!(
                loaded[0]
                    .pointer("/params/threadId")
                    .and_then(|t| t.as_str()),
                Some(format!("t-{first}")).as_deref()
            );
            remove_agent(&bot).unwrap();
        });
    }

    /// What codex was started with changed, here the model. The next turn
    /// starts a new process, resumes the thread, and the old process goes.
    #[test]
    fn a_model_change_starts_codex_again() {
        paths::testing::with_home("codex-model", || {
            let bot = test_id("codexmodel");
            let (starts, stdin) = fake_codex(&bot);
            wait_idle(&bot);
            send_agent(&bot, "one").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            configs().lock().unwrap().get_mut(&bot).unwrap().model = Some("other-model".into());
            send_agent(&bot, "two").unwrap();
            eventually(Duration::from_secs(5), "no second answer", || {
                assistant_texts(&bot).len() == 2
            });
            wait_idle(&bot);
            let pids = started_pids(&starts);
            assert_eq!(pids.len(), 2, "{pids:?}");
            let loaded = acp_requests(&stdin, "thread/resume");
            assert_eq!(loaded.len(), 1, "{loaded:?}");
            assert_eq!(
                loaded[0].pointer("/params/model").and_then(|t| t.as_str()),
                Some("other-model")
            );
            assert_eq!(
                loaded[0]
                    .pointer("/params/threadId")
                    .and_then(|t| t.as_str()),
                Some(format!("t-{}", pids[0])).as_deref()
            );
            assert!(!pid_alive(&pids[0]), "the old one stayed");
            remove_agent(&bot).unwrap();
        });
    }

    /// A resume of a thread codex no longer has drops that id. The same message
    /// goes once more on a new thread instead of failing.
    #[test]
    fn a_gone_codex_thread_is_dropped() {
        paths::testing::with_home("codex-gone", || {
            let bot = test_id("codexgone");
            let (starts, stdin) = fake_codex(&bot);
            wait_idle(&bot);
            send_agent(&bot, "die after this").unwrap();
            eventually(Duration::from_secs(5), "no first answer", || {
                assistant_texts(&bot).len() == 1
            });
            wait_idle(&bot);
            let first = started_pids(&starts)[0].clone();
            eventually(Duration::from_secs(5), "the first process stayed", || {
                !pid_alive(&first)
            });
            fs::write(paths::home_dir().join("load-fails"), "").unwrap();
            send_agent(&bot, "two").unwrap();
            eventually(Duration::from_secs(5), "no answer on a new thread", || {
                let pids = started_pids(&starts);
                pids.len() == 3 && told(&bot, &format!("answer 1 from {}", pids[2]))
            });
            wait_idle(&bot);
            assert!(!turn_failed(&bot), "the message was lost with the thread");
            assert_eq!(acp_requests(&stdin, "thread/resume").len(), 1);
            assert_eq!(acp_requests(&stdin, "thread/start").len(), 2);
            remove_agent(&bot).unwrap();
        });
    }

    /// Grok has no event for "the reply is over". A response with no tool call
    /// after it, while a `monitor` runs, is that. The reply closes, the bot
    /// shows the watch, and grok's answer when the watch ends is a new reply.
    #[cfg(unix)]
    #[test]
    fn grok_shows_what_it_watches_after_answering() {
        use std::os::unix::fs::PermissionsExt;
        paths::testing::with_home("grok-watch", || {
            paths::write_notifications_enabled(false);
            let bin = paths::home_dir().join("grok");
            let script = r#"#!/bin/sh
printf '%s\n' '{"type":"text","data":"CI 끝나면 머지할게요"}' '{"type":"usage"}' '{"type":"tool_call","toolCallId":"c1","title":"monitor","kind":"monitor","toolName":"monitor","rawInput":{"command":"watch.sh","description":"Watch PR 12 CI"}}' '{"type":"tool_call_update","toolCallId":"c1","status":"completed","rawOutput":{"type":"Monitor","taskId":"t1"}}' '{"type":"available_commands"}' '{"type":"usage"}'
sleep 5
printf '%s\n' '{"type":"tool_call_update","toolCallId":"c1","status":null,"rawOutput":{"type":"Bash","exit_code":0}}' '{"type":"thought","data":"CI passed"}' '{"type":"text","data":"CI 통과, 머지했어요"}' '{"type":"usage"}' '{"type":"end","stopReason":"end_turn"}'
"#;
            fs::write(&bin, script).unwrap();
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
            let bot = test_id("gwatch");
            insert_spawned_agent(AgentConfig::new(
                bot.clone(),
                bot.clone(),
                grok_per_turn(&bin),
                Some(paths::home_dir().display().to_string()),
            ))
            .unwrap();
            wait_idle(&bot);
            send_agent(&bot, "머지해줘").unwrap();
            eventually(Duration::from_secs(5), "the watch was not shown", || {
                watch_of(&bot) == ["Watch PR 12 CI"]
            });
            assert!(agent_busy(&bot).unwrap(), "a watching bot took a new turn");
            eventually(
                Duration::from_secs(6),
                "the later answer was dropped",
                || told(&bot, "CI 통과, 머지했어요"),
            );
            assert_eq!(
                assistant_texts(&bot),
                ["CI 끝나면 머지할게요", "CI 통과, 머지했어요"],
                "the answer after the watch was glued onto the first reply"
            );
            wait_idle(&bot);
            assert!(watch_of(&bot).is_empty(), "the watch outlived the CLI");
            remove_agent(&bot).unwrap();
        });
    }

    /// Claude stays up past `result` while a task it put in the background
    /// runs, then answers again on its own. The tell goes out at `result`, the
    /// bot is idle while only the task runs, and the later answer is a reply
    /// of its own instead of being dropped.
    #[test]
    fn a_background_task_does_not_hold_the_tell() {
        paths::testing::with_home("tell-background", || {
            let [bot, builder] = ["lead", "worker"].map(test_id);
            let body = r#"case "$last" in *search-in-background*)
printf '%s\n' '{"type":"system","subtype":"init","session_id":"s1"}' '{"type":"assistant","message":{"content":[{"type":"text","text":"맡겼어요"}]}}' '{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"t1"}]}'
sleep 0.5
printf '%s\n' '{"type":"result","subtype":"success","result":"맡겼어요"}'
sleep 4
printf '%s\n' '{"type":"system","subtype":"background_tasks_changed","tasks":[]}' '{"type":"system","subtype":"init","session_id":"s1"}' '{"type":"assistant","message":{"content":[{"type":"text","text":"검색도 끝났어요"}]}}' '{"type":"result","subtype":"success","result":"검색도 끝났어요"}'
;; esac"#;
            // Both bots run the one script; only the lead's prompt matches.
            fake_bot_running(&bot, body);
            fake_bot_running(&builder, body);
            wait_idle(&bot);
            send_agent(&bot, "search-in-background").unwrap();
            eventually(Duration::from_secs(3), "the turn did not start", || {
                told(&bot, "맡겼어요")
            });
            tell_agent(&bot, &builder, "구현해줘").unwrap();
            assert!(!told(&builder, "구현해줘"), "the tell went out mid-turn");
            eventually(
                Duration::from_secs(3),
                "the tell waited on the background task",
                || told(&builder, "구현해줘"),
            );
            let shown = |id: &str| {
                list_agents()
                    .into_iter()
                    .find(|a| a.id == id)
                    .map(|a| a.status)
            };
            assert_eq!(shown(&bot), Some(AgentStatus::Idle));
            eventually(
                Duration::from_secs(10),
                "the later answer was dropped",
                || told(&bot, "검색도 끝났어요"),
            );
            wait_idle(&bot);
            assert_eq!(shown(&bot), Some(AgentStatus::Idle));
            for id in [&bot, &builder] {
                wait_idle(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// Work a bot handed over and the worker left watching in the background:
    /// the asker waits while the watch runs, the reply the CLI starts on its
    /// own when the watch ends goes back to the asker and wakes it once, and
    /// the asker's answer to that wake goes nowhere. The user's own work is
    /// `claude_takes_a_send_while_it_watches`.
    #[test]
    fn a_handed_over_watch_reports_back_to_the_asker() {
        paths::testing::with_home("watch-asker", || {
            crate::transcript::set_seal_hook(on_assistant_sealed);
            let [lead, worker] = ["lead", "worker"].map(test_id);
            let log = paths::home_dir().join("lead-prompts");
            let body = format!(
                r#"case "$last" in
*CI-watch*)
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"CI 끝나면 머지할게요"}}]}}}}' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"t1","description":"Watch PR 7"}}]}}' '{{"type":"result","subtype":"success","result":"CI 끝나면 머지할게요"}}'
{until}
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[]}}' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"머지했어요"}}]}}}}' '{{"type":"result","subtype":"success","result":"머지했어요"}}'
;;
*)
printf '%s\n---\n' "$last" >> '{log}'
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s2"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"확인했어요"}}]}}}}' '{{"type":"result","subtype":"success","result":"확인했어요"}}'
;;
esac"#,
                log = log.display(),
                until = watch_until_ended()
            );
            fake_bot_running(&lead, &body);
            fake_bot_running(&worker, &body);
            wait_idle(&lead);
            wait_idle(&worker);
            let waiting = |id: &str| {
                list_agents()
                    .into_iter()
                    .find(|a| a.id == id)
                    .map(|a| a.waiting_on)
                    .unwrap_or_default()
            };
            let heard = |text: &str| {
                fs::read_to_string(&log)
                    .unwrap_or_default()
                    .matches(text)
                    .count()
            };
            tell_agent(&lead, &worker, "CI-watch 뒤에 머지해 줘").unwrap();
            eventually(
                Duration::from_secs(5),
                "the first reply never came back",
                || heard("CI 끝나면 머지할게요") == 1,
            );
            eventually(
                Duration::from_secs(3),
                "the watch did not keep the wait",
                || watch_of(&worker) == ["Watch PR 7"] && waiting(&lead) == [worker.clone()],
            );
            // The watch ends when the test says, not after a time it could miss.
            end_watch();
            eventually(
                Duration::from_secs(8),
                "the later reply never came back",
                || heard("머지했어요") == 1,
            );
            wait_idle(&worker);
            wait_idle(&lead);
            eventually(
                Duration::from_secs(3),
                "the wait outlived the watch",
                || waiting(&lead).is_empty(),
            );
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(heard("머지했어요"), 1, "the result went twice");
            assert_eq!(
                heard("CI 끝나면 머지할게요"),
                1,
                "the first reply went twice"
            );
            let later = crate::transcript::messages(&worker)
                .into_iter()
                .find(|m| m.role == Role::Assistant && m.text == "머지했어요")
                .expect("the later reply is in the worker's chat");
            assert_eq!(
                later.peer.as_deref(),
                Some(lead.as_str()),
                "it answers the lead"
            );
            assert!(
                !crate::transcript::messages(&worker)
                    .iter()
                    .any(|m| m.text.contains("확인했어요")),
                "the lead's answer to the wake came back"
            );
            for id in [&lead, &worker] {
                wait_idle(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// A bot that reports the work it was given with `--fyi` still wakes the
    /// bot that gave it, once: with its reply, the note going on that same
    /// prompt, or with the note alone when the turn said nothing. A note to a
    /// bot that gave it no work wakes no one.
    #[test]
    fn a_result_sent_as_fyi_wakes_the_asker_once() {
        paths::testing::with_home("fyi-report", || {
            crate::transcript::set_seal_hook(on_assistant_sealed);
            let [lead, worker, other] = ["lead", "worker", "other"].map(test_id);
            let logs = paths::home_dir().join("logs");
            fs::create_dir_all(&logs).unwrap();
            let body = format!(
                r#"case "$last" in
*do-work*)
sleep 1
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"끝났어요"}}]}}}}' '{{"type":"result","subtype":"success","result":"끝났어요"}}'
;;
*quiet-work*)
sleep 1
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"result","subtype":"success","result":""}}'
;;
*)
printf '%s\n---\n' "$last" >> '{logs}'/"$CREW_AGENT_ID"
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s2"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"확인했어요"}}]}}}}' '{{"type":"result","subtype":"success","result":"확인했어요"}}'
;;
esac"#,
                logs = logs.display()
            );
            for id in [&lead, &worker, &other] {
                fake_bot_running(id, &body);
                wait_idle(id);
            }
            let prompts = |id: &str| -> Vec<String> {
                fs::read_to_string(logs.join(id))
                    .unwrap_or_default()
                    .split("\n---\n")
                    .filter(|p| !p.trim().is_empty())
                    .map(str::to_string)
                    .collect()
            };
            let fyi = format!("[crew fyi from:{worker}]");

            tell_agent(&lead, &worker, "do-work 해 주세요").unwrap();
            eventually(Duration::from_secs(3), "the work never started", || {
                agent_busy(&worker).unwrap_or(false)
            });
            tell_fyi(&worker, &lead, "[완료] PR #1 머지").unwrap();
            tell_fyi(&worker, &other, "규칙: 머지는 스쿼시").unwrap();
            eventually(Duration::from_secs(8), "the lead was never woken", || {
                prompts(&lead).len() == 1
            });
            wait_idle(&worker);
            wait_idle(&lead);
            std::thread::sleep(Duration::from_millis(500));
            let woke = prompts(&lead);
            assert_eq!(woke.len(), 1, "woken twice: {woke:?}");
            assert!(woke[0].contains("끝났어요"), "{}", woke[0]);
            assert!(
                woke[0].contains(&fyi) && woke[0].contains("PR #1 머지"),
                "{}",
                woke[0]
            );
            assert!(prompts(&other).is_empty(), "a note to another bot woke it");

            tell_agent(&lead, &worker, "quiet-work 해 주세요").unwrap();
            eventually(
                Duration::from_secs(3),
                "the quiet work never started",
                || agent_busy(&worker).unwrap_or(false),
            );
            tell_fyi(&worker, &lead, "[완료] PR #2 머지").unwrap();
            eventually(
                Duration::from_secs(8),
                "a note-only report woke no one",
                || prompts(&lead).len() == 2,
            );
            wait_idle(&worker);
            wait_idle(&lead);
            std::thread::sleep(Duration::from_millis(500));
            let woke = prompts(&lead);
            assert_eq!(woke.len(), 2, "{woke:?}");
            assert!(
                woke[1].contains(&fyi) && woke[1].contains("PR #2 머지"),
                "{}",
                woke[1]
            );
            assert!(
                load_waits(&lead).fyis.is_empty(),
                "a note read on the wake stays saved"
            );
            assert!(prompts(&other).is_empty());
            for id in [&lead, &worker, &other] {
                wait_idle(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// A new mark rides in with the bot's next turn, once. The lessons reach
    /// its CLI when they change, after a compact, and with a new session.
    #[test]
    fn feedback_reaches_the_bot_on_its_turns() {
        paths::testing::with_home("feedback-turns", || {
            let bot = test_id("fb");
            let home = paths::home_dir();
            let say = r#"printf '%s\n' '{"type":"system","subtype":"init","session_id":"s1"}' '{"type":"assistant","message":{"content":[{"type":"text","text":"네"}]}}' '{"type":"result","subtype":"success","result":"네"}'"#;
            let cut = r#"printf '%s\n' '{"type":"system","subtype":"init","session_id":"s1"}' '{"type":"system","subtype":"compact_boundary"}' '{"type":"assistant","message":{"content":[{"type":"text","text":"네"}]}}' '{"type":"result","subtype":"success","result":"네"}'"#;
            fake_bot_running(
                &bot,
                &format!(
                    "printf '%s' \"$*\" > '{}'\ncase \"$last\" in *compact-me*) {cut} ;; *) {say} ;; esac",
                    home.join("args").display()
                ),
            );
            // The prompt and the instructions of the turn a message starts.
            let turn = |text: &str| {
                let before = fs::metadata(home.join("args")).ok().and_then(|m| m.modified().ok());
                send_agent(&bot, text).unwrap();
                eventually(Duration::from_secs(10), "the turn never ran", || {
                    fs::read_to_string(home.join("prompt")).is_ok_and(|p| p.contains(text))
                        && fs::metadata(home.join("args")).ok().and_then(|m| m.modified().ok()) != before
                });
                wait_idle(&bot);
                // Claude's instructions are in the file its argv names.
                let mut args = fs::read_to_string(home.join("args")).unwrap();
                if args.contains("--append-system-prompt-file") {
                    args.push('\n');
                    args.push_str(&fs::read_to_string(paths::cli_prompt_path(&bot)).unwrap());
                }
                (fs::read_to_string(home.join("prompt")).unwrap(), args)
            };
            const BLOCK: &str = "From the user's 👍/👎";
            let (prompt, args) = turn("one");
            assert!(!prompt.contains("The user rated") && !args.contains(BLOCK), "{prompt}");

            crate::feedback::rate(&bot, "m1", Some(false), "너무 길어요", "PR 올렸어요.").unwrap();
            let (prompt, _) = turn("two");
            assert!(prompt.contains("The user rated") && prompt.contains("mark m1"), "{prompt}");
            assert!(prompt.ends_with("two"), "{prompt}");
            let (prompt, _) = turn("three");
            assert!(!prompt.contains("The user rated"), "asked once: {prompt}");

            // The bot's line comes in through its own command, under its own name.
            let taught = authorize(
                &crate::caller::Caller::Bot(bot.clone()),
                Request::FeedbackLesson {
                    agent: "someone-else".into(),
                    mark: "m1".into(),
                    keep: Some(false),
                    text: Some("세 줄 안으로 답하기".into()),
                    same: None,
                },
            )
            .unwrap();
            let (shutdown, _) = tokio::sync::watch::channel(false);
            assert!(matches!(dispatch(taught, &shutdown)[..], [Event::Ok]));

            let (prompt, args) = turn("four");
            assert!(prompt.contains("Your feedback lessons changed") && prompt.contains("세 줄 안으로 답하기"), "{prompt}");
            assert!(!args.contains("세 줄 안으로 답하기"), "the session keeps the instructions it started with");
            let (prompt, _) = turn("five");
            assert!(!prompt.contains("feedback lessons"), "{prompt}");

            turn("compact-me");
            let (prompt, _) = turn("six");
            assert!(prompt.contains("Your feedback lessons changed"), "told again after a compact: {prompt}");

            reset_agent(&bot, false).unwrap();
            let (prompt, args) = turn("seven");
            assert!(args.contains(BLOCK) && args.contains("세 줄 안으로 답하기"), "{args}");
            assert!(!args.contains("# Your memory\n"), "lessons need no memory heading: {args}");
            assert!(!prompt.contains("feedback lessons"), "{prompt}");
            remove_agent(&bot).unwrap();
            assert!(crate::feedback::get(&bot).marks.is_empty());
        });
    }

    /// A compact that cuts a turn short, with nothing said after it, gets one
    /// turn to carry on. That turn answers whoever gave the cut-off one its
    /// work. A turn the wake starts that is cut short too gets no second one,
    /// and a turn that answered after its compact is left alone.
    #[test]
    fn a_turn_a_compact_cut_short_carries_on_once() {
        paths::testing::with_home("compact-wake", || {
            crate::transcript::set_seal_hook(on_assistant_sealed);
            let [lead, worker, again, fine] = ["lead", "worker", "again", "fine"].map(test_id);
            let logs = paths::home_dir().join("logs");
            fs::create_dir_all(&logs).unwrap();
            let cut = r#"printf '%s\n' '{"type":"system","subtype":"init","session_id":"s1"}' '{"type":"system","subtype":"compact_boundary"}' '{"type":"result","subtype":"success","result":""}'"#;
            let say = |text: &str| {
                format!(
                    r#"printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"{text}"}}]}}}}' '{{"type":"result","subtype":"success","result":"{text}"}}'"#
                )
            };
            let body = format!(
                r#"printf '%s\n---\n' "$last" >> '{logs}'/"$CREW_AGENT_ID"
case "$last" in
*"compacted during your last turn"*)
case "$CREW_AGENT_ID" in *again*) {cut} ;; *) {done} ;; esac
;;
*cut-me*) {cut} ;;
*fine-work*)
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"system","subtype":"compact_boundary"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"다 했어요"}}]}}}}' '{{"type":"result","subtype":"success","result":"다 했어요"}}'
;;
*) {ok} ;;
esac"#,
                logs = logs.display(),
                cut = cut,
                done = say("이어서 끝냈어요"),
                ok = say("확인했어요"),
            );
            for id in [&lead, &worker, &again, &fine] {
                fake_bot_running(id, &body);
                wait_idle(id);
            }
            let prompts = |id: &str| -> Vec<String> {
                fs::read_to_string(logs.join(id))
                    .unwrap_or_default()
                    .split("\n---\n")
                    .filter(|p| !p.trim().is_empty())
                    .map(str::to_string)
                    .collect()
            };

            tell_agent(&lead, &worker, "cut-me 해 주세요").unwrap();
            eventually(
                Duration::from_secs(8),
                "the carried-on answer never reached the lead",
                || prompts(&lead).iter().any(|p| p.contains("이어서 끝냈어요")),
            );
            let woken = prompts(&worker);
            assert_eq!(woken.len(), 2, "{woken:?}");
            assert!(woken[1].contains("[crew system]"), "{}", woken[1]);
            let row = crate::transcript::messages(&worker)
                .into_iter()
                .find(|m| m.role == Role::Assistant && m.text == "이어서 끝냈어요")
                .expect("the carried-on answer");
            assert_eq!(
                row.peer.as_deref(),
                Some(lead.as_str()),
                "it answers the lead"
            );

            send_agent(&again, "cut-me").unwrap();
            eventually(
                Duration::from_secs(8),
                "the cut turn was not carried on",
                || prompts(&again).len() == 2,
            );
            send_agent(&fine, "fine-work").unwrap();
            eventually(Duration::from_secs(5), "the fine turn never ran", || {
                told(&fine, "다 했어요")
            });
            for id in [&lead, &worker, &again, &fine] {
                wait_idle(id);
            }
            std::thread::sleep(Duration::from_millis(800));
            assert_eq!(prompts(&again).len(), 2, "a second compact wake");
            assert_eq!(prompts(&fine).len(), 1, "a turn that answered was woken");
            assert_eq!(
                prompts(&lead)
                    .iter()
                    .filter(|p| p.contains("이어서 끝냈어요"))
                    .count(),
                1
            );
            for id in [&lead, &worker, &again, &fine] {
                wait_idle(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// A bot whose own script answers `long-work` slowly and everything else
    /// at once, logging each prompt it gets under its id.
    fn slow_bots(ids: &[&String]) -> std::path::PathBuf {
        let logs = paths::home_dir().join("logs");
        fs::create_dir_all(&logs).unwrap();
        let body = format!(
            r#"printf '%s\n---\n' "$last" >> '{logs}'/"$CREW_AGENT_ID"
case "$last" in
*long-work*) sleep 6 ;;
*fail-work*) sleep 1; printf '%s\n' '{{"type":"result","subtype":"error_during_execution","is_error":true,"result":"boom"}}'; exit 1 ;;
esac
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"확인했어요"}}]}}}}' '{{"type":"result","subtype":"success","result":"확인했어요"}}'"#,
            logs = logs.display()
        );
        for id in ids {
            fake_bot_running(id, &body);
            wait_idle(id);
        }
        logs
    }

    fn heard(logs: &std::path::Path, id: &str, text: &str) -> usize {
        fs::read_to_string(logs.join(id))
            .unwrap_or_default()
            .matches(text)
            .count()
    }

    fn sent_rows(id: &str, to: &str) -> usize {
        crate::transcript::messages(id)
            .iter()
            .filter(|m| m.from == format!("to:{to}"))
            .count()
    }

    /// A tell a bot ran is held until its turn ends. The user cutting in ends
    /// that turn early: the tell still goes, once. A tell run after a stop
    /// fails instead of saying "ok" and going nowhere.
    #[test]
    fn a_tell_survives_the_user_cutting_in() {
        paths::testing::with_home("tell-cut-in", || {
            let [lead, worker, late] = ["lead", "worker", "late"].map(test_id);
            let logs = slow_bots(&[&lead, &worker, &late]);
            send_agent(&lead, "long-work 해 주세요").unwrap();
            eventually(Duration::from_secs(3), "the turn never started", || {
                agent_busy(&lead).unwrap_or(false)
            });
            tell_agent(&lead, &worker, "리뷰해 주세요").unwrap();
            assert_eq!(
                heard(&logs, &worker, "리뷰해 주세요"),
                0,
                "held until the turn ends"
            );

            send_user_line(&lead, "새 말", "새 말", true, false, None).unwrap();
            eventually(Duration::from_secs(5), "the held tell was dropped", || {
                heard(&logs, &worker, "리뷰해 주세요") == 1
            });
            for id in [&lead, &worker] {
                wait_idle(id);
            }
            std::thread::sleep(Duration::from_millis(500));
            assert_eq!(heard(&logs, &worker, "리뷰해 주세요"), 1, "sent twice");
            assert_eq!(sent_rows(&lead, &worker), 1);

            send_agent(&lead, "long-work 다시").unwrap();
            eventually(
                Duration::from_secs(3),
                "the second turn never started",
                || agent_busy(&lead).unwrap_or(false),
            );
            halt_turn(&lead, true).unwrap();
            let after = tell_agent(&lead, &late, "멈춘 뒤의 말");
            assert!(after.is_err(), "a tell after a stop said ok");
            std::thread::sleep(Duration::from_millis(500));
            assert_eq!(heard(&logs, &late, "멈춘 뒤의 말"), 0);
            for id in [&lead, &worker, &late] {
                wait_idle(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// Stopped with the button, or ended on an error: the tells that turn ran
    /// go out all the same.
    #[test]
    fn a_tell_survives_a_stop_or_an_error() {
        paths::testing::with_home("tell-stop-error", || {
            let [lead, worker] = ["lead", "worker"].map(test_id);
            let logs = slow_bots(&[&lead, &worker]);
            send_agent(&lead, "long-work 해 주세요").unwrap();
            eventually(Duration::from_secs(3), "the turn never started", || {
                agent_busy(&lead).unwrap_or(false)
            });
            tell_agent(&lead, &worker, "멈춰도 가는 말").unwrap();
            stop_turn(&lead).unwrap();
            eventually(Duration::from_secs(5), "a stop dropped the tell", || {
                heard(&logs, &worker, "멈춰도 가는 말") == 1
            });
            wait_idle(&lead);
            wait_idle(&worker);

            send_agent(&lead, "fail-work 해 주세요").unwrap();
            eventually(
                Duration::from_secs(3),
                "the failing turn never started",
                || agent_busy(&lead).unwrap_or(false),
            );
            tell_agent(&lead, &worker, "오류여도 가는 말").unwrap();
            eventually(Duration::from_secs(8), "an error dropped the tell", || {
                heard(&logs, &worker, "오류여도 가는 말") == 1
            });
            for id in [&lead, &worker] {
                wait_idle(id);
            }
            std::thread::sleep(Duration::from_millis(500));
            assert_eq!(heard(&logs, &worker, "멈춰도 가는 말"), 1);
            assert_eq!(heard(&logs, &worker, "오류여도 가는 말"), 1);
            for id in [&lead, &worker] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// The daemon went down mid-turn, and the next one does not send that turn
    /// on: the tells it ran go out once the bots are open. One to a bot that
    /// is gone says so in the sender's chat instead of vanishing.
    #[test]
    fn a_tell_survives_a_restart_or_says_it_did_not() {
        paths::testing::with_home("tell-restart", || {
            let [lead, worker] = ["lead", "worker"].map(test_id);
            let logs = slow_bots(&[&lead, &worker]);
            let job = |to: &str, text: &str| SavedJob {
                to: to.into(),
                from: lead.clone(),
                text: text.into(),
                origin: None,
                own: true,
            };
            update_waits(&lead, |saved| {
                let mut turn = saved_turn("long-work", TurnOrigin::user(), 0, MAX_TURN_RESUMES);
                turn.after = vec![
                    job(&worker, "재시작 뒤에 가는 말"),
                    job("gone-bot", "갈 곳 없는 말"),
                ];
                saved.turn = Some(turn);
            });
            let cfg = Config {
                agents: vec![configs().lock().unwrap().get(&lead).cloned().unwrap()],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);
            release_boot_tells();
            eventually(
                Duration::from_secs(5),
                "the restart dropped the tell",
                || heard(&logs, &worker, "재시작 뒤에 가는 말") == 1,
            );
            assert!(
                crate::transcript::messages(&lead)
                    .iter()
                    .any(|m| m.from == "crew"
                        && m.text.starts_with("gone-bot에게 메시지를 전달하지 못했어요.\n")),
                "an undelivered tell went quietly"
            );
            for id in [&lead, &worker] {
                wait_idle(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// A bot answered and left background work running; Crew restarted and
    /// the work died with the CLI. The next daemon wakes it once, on the work
    /// the lead gave it, so what it finds goes back to the lead. Not again on
    /// the restart after, and not a bot that was watching nothing.
    #[test]
    fn a_restart_wakes_a_bot_whose_background_work_it_stopped() {
        paths::testing::with_home("restart-watch", || {
            crate::transcript::set_seal_hook(on_assistant_sealed);
            let [lead, worker] = ["lead", "worker"].map(test_id);
            let logs = paths::home_dir().join("logs");
            fs::create_dir_all(&logs).unwrap();
            let body = format!(
                r#"printf '%s\n---\n' "$last" >> '{logs}'/"$CREW_AGENT_ID"
case "$last" in
*watch-work*)
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"CI 끝나면 알릴게요"}}]}}}}' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"t1","description":"Watch CI"}}]}}' '{{"type":"result","subtype":"success","result":"CI 끝나면 알릴게요"}}'
sleep 30
;;
*"Crew restarted while background work"*)
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"다시 돌려서 끝냈어요"}}]}}}}' '{{"type":"result","subtype":"success","result":"다시 돌려서 끝냈어요"}}'
;;
*)
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s2"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"확인했어요"}}]}}}}' '{{"type":"result","subtype":"success","result":"확인했어요"}}'
;;
esac"#,
                logs = logs.display()
            );
            for id in [&lead, &worker] {
                fake_bot_running(id, &body);
                wait_idle(id);
            }
            let heard = |id: &str, text: &str| {
                fs::read_to_string(logs.join(id))
                    .unwrap_or_default()
                    .matches(text)
                    .count()
            };
            tell_agent(&lead, &worker, "watch-work 해 주세요").unwrap();
            eventually(Duration::from_secs(5), "the watch was not shown", || {
                watch_of(&worker) == ["Watch CI"]
            });
            eventually(
                Duration::from_secs(3),
                "the watch never reached the disk",
                || load_waits(&worker).watch.is_some(),
            );
            let saved = load_waits(&worker).watch.expect("the watch is on disk");
            assert_eq!(saved.what, ["Watch CI"]);
            assert_eq!(
                saved.origin.as_ref().map(|o| o.from.as_str()),
                Some(lead.as_str())
            );

            // The daemon goes down: the watch stops with the CLI, the record stays.
            let Some(LiveAgent::Headless(session)) = agents().lock().unwrap().get(&worker).cloned()
            else {
                panic!("headless");
            };
            cut_off(&session);
            assert!(
                load_waits(&worker).watch.is_some(),
                "a shutdown kept the record"
            );
            CUT_OFF.get().unwrap().lock().unwrap().remove(&worker);
            wait_idle(&lead);

            let cfg = Config {
                agents: vec![configs().lock().unwrap().get(&worker).cloned().unwrap()],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);
            assert!(load_waits(&worker).watch.is_none(), "read once");
            pump_inbox(&worker);
            eventually(
                Duration::from_secs(8),
                "the lead never heard what the look found",
                || heard(&lead, "다시 돌려서 끝냈어요") == 1,
            );
            assert!(system_said(
                &worker,
                restart_watch_line(&crate::paths::locale())
            ));
            wait_idle(&worker);
            wait_idle(&lead);

            stop_chats(&cfg);
            restore_transcripts(&cfg);
            pump_inbox(&worker);
            std::thread::sleep(Duration::from_millis(500));
            assert_eq!(
                heard(&worker, "Crew restarted while background work"),
                1,
                "woken twice"
            );
            for id in [&lead, &worker] {
                wait_idle(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// A turn the restart sends on already tells the bot to pick up where it
    /// stopped: its background work does not get a second wake.
    #[test]
    fn a_resumed_turn_takes_the_place_of_the_watch_wake() {
        paths::testing::with_home("restart-watch-resumed", || {
            let bot = test_id("bot");
            update_waits(&bot, |saved| {
                saved.watch = Some(SavedWatch {
                    what: vec!["Watch CI".into()],
                    origin: None,
                });
            });
            let cfg = headless_cfg(&bot);
            assert!(restart_watch_wake(&bot, &cfg, true).is_none());
            assert!(
                load_waits(&bot).watch.is_none(),
                "the record goes either way"
            );
            assert!(
                restart_watch_wake(&bot, &cfg, false).is_none(),
                "nothing left to wake for"
            );
            update_waits(&bot, |saved| {
                saved.watch = Some(SavedWatch {
                    what: vec!["Watch CI".into()],
                    origin: None,
                });
            });
            let wake = restart_watch_wake(&bot, &cfg, false).expect("woken");
            assert!(wake.origin.watch_wake, "a watch wake gets no second one");
            assert!(wake.text.contains("Watch CI"), "{}", wake.text);
            crate::transcript::drop_agent(&bot);
            drop_waits(&bot);
        });
    }

    /// A progress report wakes the asker, and the next one from the same bot
    /// soon after leaves the asker alone. Another bot, or another asker, has
    /// its own gap.
    #[test]
    fn a_second_progress_report_soon_after_does_not_wake_again() {
        let [lead, other, worker, helper] =
            ["gap-lead", "gap-other", "gap-worker", "gap-helper"].map(test_id);
        assert!(progress_may_wake(&lead, &worker));
        assert!(!progress_may_wake(&lead, &worker), "too soon");
        assert!(progress_may_wake(&other, &worker), "another asker");
        assert!(progress_may_wake(&lead, &helper), "another bot");
        progress_sent().lock().unwrap().retain(|(asker, _), _| {
            ![&lead, &other].contains(&asker)
        });
    }

    /// A reply that reaches the bot that asked says what its sender is doing
    /// then: waiting on background work it started, or idle with nothing
    /// going on. A report can end on "next I will…" either way; this is the
    /// fact. The user's own turn hands nothing to a bot.
    #[test]
    fn a_handoff_says_whether_the_teammate_is_idle_or_waiting() {
        paths::testing::with_home("handoff-state", || {
            crate::transcript::set_seal_hook(on_assistant_sealed);
            let [lead, worker] = ["lead", "worker"].map(test_id);
            let logs = paths::home_dir().join("logs");
            fs::create_dir_all(&logs).unwrap();
            let body = format!(
                r#"printf '%s\n---\n' "$last" >> '{logs}'/"$CREW_AGENT_ID"
case "$last" in
*bg-work*)
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"CI 끝나면 다음 단계 할게요"}}]}}}}' '{{"type":"system","subtype":"background_tasks_changed","tasks":[{{"task_id":"t1","description":"Watch CI"}}]}}' '{{"type":"result","subtype":"success","result":"CI 끝나면 다음 단계 할게요"}}'
sleep 2
printf '%s\n' '{{"type":"system","subtype":"background_tasks_changed","tasks":[]}}' '{{"type":"system","subtype":"init","session_id":"s1"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"CI 통과. 다음 할 일: 3단계"}}]}}}}' '{{"type":"result","subtype":"success","result":"CI 통과. 다음 할 일: 3단계"}}'
;;
*)
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s2"}}' '{{"type":"assistant","message":{{"content":[{{"type":"text","text":"확인했어요"}}]}}}}' '{{"type":"result","subtype":"success","result":"확인했어요"}}'
;;
esac"#,
                logs = logs.display()
            );
            for id in [&lead, &worker] {
                fake_bot_running(id, &body);
                wait_idle(id);
            }
            let prompts = |id: &str| -> Vec<String> {
                fs::read_to_string(logs.join(id))
                    .unwrap_or_default()
                    .split("\n---\n")
                    .filter(|p| !p.trim().is_empty())
                    .map(str::to_string)
                    .collect()
            };
            tell_agent(&lead, &worker, "bg-work 해 주세요").unwrap();
            eventually(
                Duration::from_secs(8),
                "the lead never heard both replies",
                || prompts(&lead).len() == 2,
            );
            wait_idle(&worker);
            wait_idle(&lead);
            let heard = prompts(&lead);
            assert!(
                heard[0].contains("CI 끝나면 다음 단계 할게요"),
                "{}",
                heard[0]
            );
            assert!(
                heard[0].contains(&format!(
                    "[crew] {worker} is waiting on 1 background task it started (Watch CI)."
                )),
                "{}",
                heard[0]
            );
            // The first reply left background work running: a progress report,
            // not a result. The reply the work brings is the handoff.
            assert!(
                heard[0].contains(&format!("[crew progress from:{worker}]")),
                "{}",
                heard[0]
            );
            assert!(
                heard[1].contains(&format!("[crew handoff from:{worker}]")),
                "{}",
                heard[1]
            );
            let kinds: Vec<_> = crate::transcript::messages(&lead)
                .iter()
                .filter(|m| m.from == worker)
                .filter_map(|m| m.kind)
                .collect();
            assert_eq!(
                kinds,
                [
                    crate::protocol::MessageKind::Progress,
                    crate::protocol::MessageKind::Handoff
                ],
                "the chat marks the first as in progress"
            );
            assert!(heard[1].contains("다음 할 일: 3단계"), "{}", heard[1]);
            assert!(
                heard[1].contains(&format!("[crew] {worker} is idle after this reply")),
                "{}",
                heard[1]
            );

            // The user's own turn: no bot asked, so no line goes anywhere.
            send_agent(&worker, "직접 시킨 일").unwrap();
            eventually(Duration::from_secs(5), "the user's turn never ran", || {
                told(&worker, "확인했어요")
            });
            wait_idle(&worker);
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(prompts(&lead).len(), 2, "the user's turn reached the lead");
            assert!(
                !crate::transcript::messages(&worker)
                    .iter()
                    .any(|m| m.text.contains("is idle after this reply")),
                "the line is for the asker's prompt, not a chat"
            );
            for id in [&lead, &worker] {
                wait_idle(id);
                remove_agent(id).unwrap();
            }
        });
    }

    /// A subagent still running at `result` keeps the bot working. Its report
    /// arrives while that reply is sealed, and the bot is idle again before
    /// the process exits. The answer it writes after that is a new reply.
    #[test]
    fn a_finished_subagent_lets_the_sealed_reply_go_idle() {
        paths::testing::with_home("subagent-idle", || {
            let bot = test_id("subidle");
            fake_bot_running(
                &bot,
                r#"printf '%s\n' '{"type":"system","subtype":"init","session_id":"s1"}' '{"type":"assistant","message":{"content":[{"type":"text","text":"맡겼어요"}]}}' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_1","name":"Agent","input":{"prompt":"찾아줘"}}]}}' '{"type":"result","subtype":"success","result":"맡겼어요"}'
sleep 0.4
printf '%s\n' '{"type":"system","subtype":"task_notification","tool_use_id":"toolu_1","status":"completed","summary":"찾았어요"}'
sleep 0.8
printf '%s\n' '{"type":"system","subtype":"init","session_id":"s1"}' '{"type":"assistant","message":{"content":[{"type":"text","text":"끝났어요"}]}}' '{"type":"result","subtype":"success","result":"끝났어요"}'
sleep 1"#,
            );
            let shown = |id: &str| {
                list_agents()
                    .into_iter()
                    .find(|a| a.id == id)
                    .map(|a| a.status)
            };
            wait_idle(&bot);
            send_agent(&bot, "찾아줘").unwrap();
            eventually(Duration::from_secs(3), "the hand-off was not shown", || {
                told(&bot, "맡겼어요") && shown(&bot) == Some(AgentStatus::Working)
            });
            eventually(
                Duration::from_secs(3),
                "the report left the bot working",
                || shown(&bot) == Some(AgentStatus::Idle),
            );
            eventually(
                Duration::from_secs(5),
                "the later answer stayed working",
                || told(&bot, "끝났어요") && shown(&bot) == Some(AgentStatus::Idle),
            );
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    #[test]
    fn a_busy_tell_keeps_its_place_in_the_chain() {
        let anchor = test_id("serial-upgrade");
        let [a, b, c] = ["up-a", "up-b", "up-c"].map(test_id);
        queue_serial_after(
            &anchor,
            VecDeque::from([
                tell_job(&a, "user text"),
                tell_job(&b, "b"),
                tell_job(&c, "c"),
            ]),
        );
        defer_tell(&anchor, &b, &anchor, "from the bot", None);
        let chain: Vec<(String, String)> = take_followers(&anchor)
            .into_iter()
            .map(|job| {
                let SerialKind::Tell { text, .. } = job.kind;
                (job.to, text)
            })
            .collect();
        assert_eq!(
            chain,
            [
                (a, "user text".to_string()),
                (b, "from the bot".to_string()),
                (c, "c".to_string()),
            ]
        );
    }

    /// A turn still being started there keeps what waits on it in place.
    #[test]
    fn followers_stay_while_their_turn_is_being_started() {
        let anchor = test_id("serial-arming");
        queue_serial_after(&anchor, VecDeque::from([tell_job("someone", "x")]));
        let start = claim_start(&anchor);
        assert!(take_followers(&anchor).is_empty());
        drop(start);
        assert_eq!(take_followers(&anchor).len(), 1);
    }

    /// A stop that lands while a turn is being started ends what waits on that
    /// turn: the followers the start brought are not put on after it.
    #[test]
    fn a_stop_during_a_start_drops_the_followers_it_brought() {
        let bot = test_id("stop-start");
        let seen = serial_epoch(&bot);
        clear_serial_after(&bot);
        follow_turn(&bot, seen, VecDeque::from([tell_job("reviewer", "x")]));
        assert!(take_followers(&bot).is_empty());
        let seen = serial_epoch(&bot);
        follow_turn(&bot, seen, VecDeque::from([tell_job("reviewer", "x")]));
        assert_eq!(take_followers(&bot).len(), 1);
    }

    #[test]
    fn a_new_chain_runs_before_jobs_already_waiting() {
        let anchor = test_id("serial-prepend");
        let old = test_id("prepend-old");
        let new_to = test_id("prepend-new");
        queue_serial_after(&anchor, VecDeque::from([tell_job(&old, "old")]));
        queue_serial_after(&anchor, VecDeque::from([tell_job(&new_to, "new")]));
        let chain: Vec<String> = take_followers(&anchor).into_iter().map(|j| j.to).collect();
        assert_eq!(chain, [new_to, old]);
    }

    #[test]
    fn a_cleared_chain_drops_a_tell_that_arrives_late() {
        let anchor = test_id("serial-epoch");
        let b = test_id("epoch-b");
        let seen = serial_epoch(&anchor);
        clear_serial_after(&anchor);
        assert!(!defer_tell_if_epoch(
            &anchor, seen, &b, &anchor, "late", None
        ));
        assert!(take_followers(&anchor).is_empty());
        let seen = serial_epoch(&anchor);
        assert!(defer_tell_if_epoch(
            &anchor, seen, &b, &anchor, "kept", None
        ));
        let job = take_followers(&anchor).pop_front().expect("kept");
        assert_eq!(job.to, b);
        let SerialKind::Tell { text, .. } = job.kind;
        assert_eq!(text, "kept");
    }

    fn inbox_texts(id: &str) -> Vec<(String, bool)> {
        inbox()
            .lock()
            .unwrap()
            .get(id)
            .map(|q| {
                q.iter()
                    .map(|item| (item.text.clone(), item.parked))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A stop returns, adds no transcript row, and a follower from before the
    /// stop does not attach. Closing an approval is bookkeeping, not a new row.
    #[test]
    fn a_stop_returns_without_a_new_row() {
        paths::testing::with_home("halt-return", || {
            let bot = test_id("halt");
            fake_bot(&bot, "");
            wait_idle(&bot);
            crate::transcript::begin_turn(&bot);
            crate::transcript::on_assistant_delta(&bot, "이대로 진행할까요?");
            crate::transcript::end_turn(&bot);
            let ask = crate::transcript::messages(&bot).last().unwrap().id.clone();
            crate::transcript::set_approval(&bot, &ask, crate::protocol::ApprovalState::Pending);
            let before = crate::transcript::messages(&bot).len();
            let seen = serial_epoch(&bot);
            follow_turn(&bot, seen, VecDeque::from([tell_job("reviewer", "이어서")]));
            assert_eq!(take_followers(&bot).len(), 1);

            halt_turn(&bot, true).unwrap();

            assert_eq!(crate::transcript::messages(&bot).len(), before);
            assert!(crate::transcript::pending_approval(&bot).is_none());
            assert!(take_followers(&bot).is_empty());
            follow_turn(&bot, seen, VecDeque::from([tell_job("reviewer", "늦음")]));
            assert!(
                take_followers(&bot).is_empty(),
                "a follower from the stopped turn attached"
            );
            assert!(!system_said(&bot, "봇이 응답하지 않았어요."));
            remove_agent(&bot).unwrap();
        });
    }

    /// The inbox error path used to clear the waiting mark when a start failed.
    /// The lines stay at the front, still queued, and a second pump does not
    /// spin. A send that fails before the turn starts is put back the same way.
    #[test]
    fn a_failed_start_keeps_the_user_line_queued_at_the_front() {
        paths::testing::with_home("start-rollback", || {
            let bot = test_id("rollback");
            fake_bot(&bot, "");
            wait_idle(&bot);
            headless_status(&bot, AgentStatus::Working);
            send_agent(&bot, "하나").unwrap();
            send_agent(&bot, "둘").unwrap();
            assert_eq!(queued_text(&bot), ["하나", "둘"]);
            configs().lock().unwrap().remove(&bot);
            headless_status(&bot, AgentStatus::Idle);
            let before = crate::transcript::messages(&bot).len();

            pump_inbox(&bot);
            pump_inbox(&bot);

            assert_eq!(queued_text(&bot), ["하나", "둘"]);
            let waiting = inbox_texts(&bot);
            assert!(waiting[0].0.contains("하나"), "{waiting:?}");
            assert!(waiting[1].0.contains("둘"), "{waiting:?}");
            assert_eq!(crate::transcript::messages(&bot).len(), before);

            let err = send_agent(&bot, "셋").unwrap_err();
            assert!(!err.to_string().contains("is working"), "{err}");
            assert_eq!(queued_text(&bot), ["하나", "둘", "셋"]);
            let waiting = inbox_texts(&bot);
            assert!(waiting[0].0.contains("셋"), "{waiting:?}");
            assert_eq!(waiting.len(), 3, "{waiting:?}");
            remove_agent(&bot).unwrap();
        });
    }

    /// A start that fails keeps the user line queued, hint and all, and a
    /// restart still has it. The `@`-named bot is not messaged either way.
    #[test]
    fn a_failed_start_keeps_the_queued_mention() {
        paths::testing::with_home("fail-mention", || {
            let bot = test_id("src");
            let peer = test_id("dst");
            fake_bot(&bot, "");
            fake_bot(&peer, "");
            wait_idle(&bot);
            wait_idle(&peer);
            configs().lock().unwrap().remove(&bot);
            headless_status(&bot, AgentStatus::Idle);
            let text = format!("봐줘 @{peer}");
            let err = send_agent(&bot, &text).unwrap_err();
            assert!(!err.to_string().contains("is working"), "{err}");

            let waiting = inbox().lock().unwrap().get(&bot).cloned().unwrap();
            assert_eq!(waiting.len(), 1);
            assert!(waiting[0].then.is_empty(), "no tell rides on the line");
            assert!(
                waiting[0].text.contains("User named these teammates"),
                "{}",
                waiting[0].text
            );
            assert!(inbox()
                .lock()
                .unwrap()
                .get(&peer)
                .is_none_or(|q| q.is_empty()));

            clear_inbox(&bot);
            recovered_tells().lock().unwrap().remove(&bot);
            let cfg = Config {
                agents: vec![
                    AgentConfig::new(bot.clone(), bot.clone(), vec!["claude".into()], None),
                    AgentConfig::new(peer.clone(), peer.clone(), vec!["claude".into()], None),
                ],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);
            let waiting = inbox().lock().unwrap().get(&bot).cloned().unwrap();
            assert_eq!(waiting.len(), 1);
            assert!(waiting[0].then.is_empty(), "no tell rides on the line");
            assert!(
                waiting[0].text.contains("User named these teammates"),
                "{}",
                waiting[0].text
            );
            assert!(inbox()
                .lock()
                .unwrap()
                .get(&peer)
                .is_none_or(|q| q.is_empty()));

            remove_agent(&bot).unwrap();
            remove_agent(&peer).unwrap();
            drop_waits(&bot);
            drop_waits(&peer);
        });
    }

    /// Cancel and edit only reach a line that is still in the inbox.
    #[test]
    fn an_accepted_line_cannot_be_cancelled_or_edited() {
        paths::testing::with_home("accepted-line", || {
            let bot = test_id("accepted");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(&bot, &hold_when(&log, "안녕"));
            wait_idle(&bot);
            headless_status(&bot, AgentStatus::Working);
            send_agent(&bot, "안녕").unwrap();
            assert_eq!(queued_text(&bot), ["안녕"]);
            headless_status(&bot, AgentStatus::Idle);
            pump_inbox(&bot);
            assert!(queued_text(&bot).is_empty(), "the line was still waiting");
            let row = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.role == Role::User && m.text == "안녕")
                .unwrap();
            assert!(cancel_queued(&bot, &row.id).is_err());
            assert!(edit_queued(&bot, &row.id, "다른 말").is_err());
            let still = crate::transcript::messages(&bot)
                .into_iter()
                .find(|m| m.id == row.id)
                .unwrap();
            assert_eq!(still.text, "안녕");
            interrupt_turn(&bot).unwrap();
            wait_idle(&bot);
            remove_agent(&bot).unwrap();
        });
    }

    /// A prompt that never answers is sent again once. The next time it is parked.
    #[test]
    fn a_silent_resend_happens_once_per_prompt() {
        paths::testing::with_home("silent-once", || {
            let bot = test_id("once");
            let row = crate::transcript::push_user(&bot, "user", "하나");
            let flight = || headless::InFlight {
                text: "하나".into(),
                msg_ids: vec![row.id.clone()],
                got_output: false,
                worked: false,
                serial: 0,
                resumed: true,
            };
            retry_unheard(&bot, flight());
            assert!(crew_lines(&bot).is_empty(), "{:?}", crew_lines(&bot));
            assert!(!system_said(&bot, "봇이 응답하지 않았어요."));
            assert_eq!(inbox_texts(&bot), [("하나".into(), false)]);

            retry_unheard(&bot, flight());
            retry_unheard(&bot, flight());

            assert_eq!(inbox_texts(&bot), [("하나".into(), true)]);
            assert_eq!(queued_text(&bot), ["하나"]);
            let parked = crate::transcript::messages(&bot)
                .iter()
                .filter(|m| m.text == "봇이 응답하지 않았어요.")
                .count();
            assert_eq!(parked, 1);
            crate::transcript::drop_agent(&bot);
            drop_waits(&bot);
        });
    }

    /// After a restart, queued user lines are at the front of that bot's inbox
    /// in order. A parked line does not start. A turn that already spoke is not
    /// put back. An unaccepted tell comes back on its own list, with the hops
    /// it had, and is dropped once the target's epoch has moved past it.
    #[test]
    fn a_restart_restores_queued_user_lines_and_tells_apart() {
        paths::testing::with_home("restore-waits", || {
            let bot = test_id("back");
            let other = test_id("from");
            let log = paths::home_dir().join("prompts");
            fake_bot_running(
                &bot,
                &format!("printf '%s|' \"$last\" >> '{}'", log.display()),
            );
            wait_idle(&bot);

            // The reply stays under the user line. Marking it queued after that
            // is a turn that already spoke and must not be sent again.
            let done = crate::transcript::push_user(&bot, "user", "했어");
            crate::transcript::begin_turn(&bot);
            crate::transcript::on_assistant_delta(&bot, "답");
            crate::transcript::end_turn(&bot);
            crate::transcript::set_queued(&bot, &done.id, true);
            let one = crate::transcript::push_user(&bot, "user", "하나");
            let two = crate::transcript::push_user(&bot, "user", "둘");
            crate::transcript::set_queued(&bot, &one.id, true);
            crate::transcript::set_queued(&bot, &two.id, true);
            note_parked(&bot, vec![two.id.clone()]);
            let tell = crate::transcript::push_system(&bot, &other, "이어서", None);
            crate::transcript::set_queued(&bot, &tell.id, true);
            remember_tell(
                &bot,
                &PendingDelivery {
                    text: crate::protocol::envelope(&other, "이어서"),
                    newline: true,
                    msg_id: Some(tell.id.clone()),
                    joins: false,
                    origin: TurnOrigin {
                        from: other.clone(),
                        wake_spent: true,
                        ..TurnOrigin::default()
                    },
                    then: VecDeque::new(),
                    parked: false,
                },
            );
            crate::transcript::flush();
            let stored = fs::read_to_string(paths::transcript_path(&bot)).unwrap();
            assert!(stored.contains("\"queued\":true"), "{stored}");

            clear_inbox(&bot);
            recovered_tells().lock().unwrap().remove(&bot);
            restore_epoch(&bot, 0);
            let cfg = Config {
                agents: vec![AgentConfig::new(
                    bot.clone(),
                    bot.clone(),
                    vec!["claude".into()],
                    None,
                )],
            };
            stop_chats(&cfg);
            restore_transcripts(&cfg);

            let waiting = inbox_texts(&bot);
            assert_eq!(waiting.len(), 2, "{waiting:?}");
            assert!(
                waiting[0].0.contains("하나") && !waiting[0].1,
                "{waiting:?}"
            );
            assert!(waiting[1].0.contains("둘") && waiting[1].1, "{waiting:?}");
            assert!(!crate::transcript::messages(&bot)
                .iter()
                .any(|m| m.text == "했어" && m.queued));
            let tells = recovered_tells().lock().unwrap().get(&bot).cloned();
            let tells = tells.unwrap();
            assert_eq!(tells.len(), 1);
            assert!(tells[0].origin.wake_spent);
            assert_eq!(tells[0].origin.from, other);
            assert!(inbox_texts(&bot).iter().all(|(text, _)| text != "이어서"));

            pump_inbox(&bot);
            eventually(
                Duration::from_secs(5),
                "the waiting line never started",
                || fs::read_to_string(&log).is_ok_and(|s| s.contains("하나")),
            );
            wait_idle(&bot);
            let sent = fs::read_to_string(&log).unwrap();
            assert!(!sent.contains("둘"), "{sent}");
            assert_eq!(inbox_texts(&bot), [(waiting[1].0.clone(), true)]);
            let tells = recovered_tells()
                .lock()
                .unwrap()
                .get(&bot)
                .cloned()
                .unwrap();
            assert!(tells[0].origin.wake_spent);

            pump_inbox(&bot);
            assert_eq!(inbox_texts(&bot).len(), 1);
            assert!(inbox_texts(&bot)[0].1);
            assert!(!fs::read_to_string(&log).unwrap().contains("둘"));

            clear_serial_after(&bot);
            clear_inbox(&bot);
            recovered_tells().lock().unwrap().remove(&bot);
            stop_chats(&cfg);
            restore_transcripts(&cfg);
            assert!(recovered_tells().lock().unwrap().get(&bot).is_none());
            assert!(!crate::transcript::messages(&bot)
                .iter()
                .any(|m| m.id == tell.id && m.queued));
            let left = inbox_texts(&bot);
            assert_eq!(left.len(), 1, "{left:?}");
            assert!(left[0].0.contains("둘") && left[0].1, "{left:?}");
            remove_agent(&bot).unwrap();
        });
    }

    /// A queued line that `@` names a bot comes back with the hint and nothing
    /// to send, and a user tell already in the target inbox comes back on the
    /// tell list. Neither is reported as sent unless it is still going out.
    #[test]
    fn a_restart_keeps_queued_mentions_and_user_tells() {
        paths::testing::with_home("restore-mention", || {
            let bot = test_id("src");
            let peer = test_id("dst");
            let cfg = Config {
                agents: vec![
                    AgentConfig::new(bot.clone(), bot.clone(), vec!["claude".into()], None),
                    AgentConfig::new(peer.clone(), peer.clone(), vec!["claude".into()], None),
                ],
            };
            let line_text = format!("봐줘 @{peer}");
            let line = crate::transcript::push_user(&bot, "user", &line_text);
            crate::transcript::set_queued(&bot, &line.id, true);
            remember_tell(
                &bot,
                &PendingDelivery {
                    text: line_text.clone(),
                    newline: true,
                    msg_id: Some(line.id.clone()),
                    joins: true,
                    origin: TurnOrigin::user(),
                    then: VecDeque::new(),
                    parked: false,
                },
            );

            let mentioned =
                crate::transcript::push_system(&peer, "user", "봐줘", Some(bot.clone()));
            crate::transcript::set_queued(&peer, &mentioned.id, true);
            remember_tell(
                &peer,
                &PendingDelivery {
                    text: crate::protocol::envelope("user", "봐줘"),
                    newline: true,
                    msg_id: Some(mentioned.id.clone()),
                    joins: false,
                    origin: TurnOrigin::reply_to(&bot),
                    then: VecDeque::new(),
                    parked: false,
                },
            );
            let direct = crate::transcript::push_system(&peer, "user", "직접", None);
            crate::transcript::set_queued(&peer, &direct.id, true);
            remember_tell(
                &peer,
                &PendingDelivery {
                    text: crate::protocol::envelope("user", "직접"),
                    newline: true,
                    msg_id: Some(direct.id.clone()),
                    joins: false,
                    origin: TurnOrigin::user(),
                    then: VecDeque::new(),
                    parked: false,
                },
            );

            clear_inbox(&bot);
            clear_inbox(&peer);
            recovered_tells().lock().unwrap().remove(&bot);
            recovered_tells().lock().unwrap().remove(&peer);
            stop_chats(&cfg);
            restore_transcripts(&cfg);

            let waiting = inbox().lock().unwrap().get(&bot).cloned().unwrap();
            assert_eq!(waiting.len(), 1);
            assert!(
                waiting[0].text.contains(&peer) && waiting[0].text.contains("[crew system]"),
                "{}",
                waiting[0].text
            );
            assert!(waiting[0].then.is_empty(), "no tell rides on the line");
            assert!(inbox_is_empty(&peer), "the named bot was not messaged");

            let tells = recovered_tells()
                .lock()
                .unwrap()
                .get(&peer)
                .cloned()
                .unwrap();
            assert_eq!(tells.len(), 2);
            assert!(tells.iter().any(|item| {
                item.msg_id.as_deref() == Some(mentioned.id.as_str())
                    && item.origin.reply_agent.as_deref() == Some(bot.as_str())
            }));
            assert!(tells.iter().any(|item| {
                item.msg_id.as_deref() == Some(direct.id.as_str()) && item.origin.from == "user"
            }));

            clear_inbox(&bot);
            clear_inbox(&peer);
            recovered_tells().lock().unwrap().remove(&bot);
            recovered_tells().lock().unwrap().remove(&peer);
            crate::transcript::drop_agent(&bot);
            crate::transcript::drop_agent(&peer);
            drop_waits(&bot);
            drop_waits(&peer);
        });
    }

}
