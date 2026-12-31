use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Context;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cli_copies::{Kind, Note};
use crate::config::{AgentConfig, TurnSession};
use crate::paths::{self, Canonical};
use crate::protocol::{AgentStatus, Watch};

mod live;
#[cfg(test)]
pub(crate) use live::open_turns;

pub struct HeadlessSession {
    pub id: String,
    pub name: String,
    pub cmd: Vec<String>,
    pub cwd: PathBuf,
    pub inner: Mutex<HeadlessInner>,
    /// Held across classifying one stdout line and across writing a prompt,
    /// so a line already in hand is not given to a prompt that has not gone.
    route_gate: Mutex<()>,
}

pub struct HeadlessInner {
    pub status: AgentStatus,
    pub last_output: Instant,
    pub seq: u64,
    pub cols: u16,
    pub rows: u16,
    pub session_id: Option<String>,
    pub child: Option<std::process::Child>,
    pub generation: u64,
    pub interrupted: bool,
    /// Prompt the CLI has been given and has not finished with.
    pub in_flight: Option<InFlight>,
    /// Replaces this CLI's `first_output_limit`, for tests that cannot wait.
    pub first_output_timeout: Option<Duration>,
    /// The reply is done and the CLI is up only for this background work.
    /// The agent stays working, so a send waits, but the chat is not waiting.
    /// A Claude process kept up between turns lists its tasks here while the
    /// agent is idle, and a send goes straight to it.
    pub watch: Vec<Watch>,
    /// The Claude process kept up between turns (see `live`).
    live: Option<live::LiveCli>,
    /// A turn is running on `live`. Like `child`, it keeps the next turn out.
    live_turn: bool,
    /// Prompts `kick` has handed off and `run_turn` has not returned.
    /// A reply the CLI opens itself must not idle the agent while one remains.
    user_turns: u32,
    /// Who asked for the prompt `kick` took last, for the background work its
    /// turn starts (`owed_work`).
    asker: Option<crate::targeting::TurnOrigin>,
    /// What it says is for the user (`owed_work::Turn::for_user`).
    for_user: bool,
    /// The turns whose words are the bot's now, first the one that speaks. A
    /// turn waits here for the one before it to be sealed and handed over, so
    /// a reply never closes under the next turn's asker.
    floor: std::collections::VecDeque<live::Speaker>,
    /// Prompts that wait for the floor, so they are sure to end their turn.
    floor_waits: Vec<std::thread::ThreadId>,
    /// The resident process `release_idle` is closing, until that process has
    /// exited. A new one waits on it, so the two do not write one session.
    rest_close: Option<Arc<CloseWait>>,
}

/// A resident process taken away to be closed. `wait` returns once it has
/// exited, including when the close could not start its own thread.
struct CloseWait {
    done: Mutex<bool>,
    cv: Condvar,
}

impl CloseWait {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            done: Mutex::new(false),
            cv: Condvar::new(),
        })
    }

    fn finish(&self) {
        let mut done = self.done.lock().unwrap_or_else(|err| err.into_inner());
        *done = true;
        self.cv.notify_all();
    }

    fn wait(&self) {
        let mut done = self.done.lock().unwrap_or_else(|err| err.into_inner());
        while !*done {
            done = self.cv.wait(done).unwrap_or_else(|err| err.into_inner());
        }
    }
}

impl HeadlessInner {
    /// A turn holds the CLI, so the next one waits for it.
    pub fn turn_running(&self) -> bool {
        self.child.is_some() || self.live_turn
    }
}

/// How long a turn may sit before its first stdout line. Later silence is a
/// tool call, which is normal, so only the first line counts.
///
/// Each streaming CLI writes an event as soon as it starts: grok in about a
/// second (its own log: 0.35s typical, 3.7s slowest), claude once its MCP
/// servers connect (about 4s here). The limit is several times that, so a
/// stuck resume is caught in seconds, not minutes. A CLI on text output
/// (gemini, agy, copilot, opencode, a custom command) prints only its answer,
/// so silence is how it works, and it gets no limit.
fn first_output_limit(cli: CliKind) -> Option<Duration> {
    match cli {
        CliKind::Grok => Some(Duration::from_secs(15)),
        CliKind::Claude | CliKind::Codex => Some(Duration::from_secs(30)),
        CliKind::Other => None,
    }
}

/// The prompt a turn handed to the CLI.
pub struct InFlight {
    pub text: String,
    pub msg_ids: Vec<String>,
    /// Set on the first stdout line. A stop before that puts the prompt back.
    pub got_output: bool,
    /// A stdout line other than an error came: the CLI started on the prompt,
    /// so it may have acted on it. An error alone (the CLI could not open its
    /// session) does not count.
    pub worked: bool,
    /// Which turn this is. The first-output watch is armed for one, and must
    /// not stop the next turn when the first has already ended.
    pub serial: u64,
    /// The turn resumed a saved CLI session. One that never answers is stuck
    /// in that session, so the prompt goes once more on a new one.
    pub resumed: bool,
}

pub fn open(
    cfg: &AgentConfig,
    cols: u16,
    rows: u16,
    fresh_session: bool,
) -> anyhow::Result<Arc<HeadlessSession>> {
    let place = crate::worktree::place_for(&cfg.id, &crate::config::Config::default_cwd(cfg));
    let cwd = place.cwd;
    paths::create_cwd(&cwd)?;
    if fresh_session {
        clear_session(&cfg.id);
    }
    let session_id = if fresh_session {
        None
    } else {
        load_session(&cfg.id)
    };
    Ok(Arc::new(HeadlessSession {
        id: cfg.id.clone(),
        name: cfg.display_name().to_string(),
        cmd: cfg.cmd.clone(),
        cwd,
        inner: Mutex::new(HeadlessInner {
            status: AgentStatus::Idle,
            last_output: Instant::now(),
            seq: 0,
            cols,
            rows,
            session_id,
            child: None,
            generation: 0,
            interrupted: false,
            in_flight: None,
            first_output_timeout: None,
            watch: Vec::new(),
            live: None,
            live_turn: false,
            user_turns: 0,
            asker: None,
            for_user: true,
            floor: Default::default(),
            floor_waits: Vec::new(),
            rest_close: None,
        }),
        route_gate: Mutex::new(()),
    }))
}

/// Close the resident CLI when the bot is idle. The session id stays, so
/// the next message resumes it. A turn that has started, or work still owed,
/// keeps the process. Nothing is written to the chat.
pub(crate) fn release_idle(session: &Arc<HeadlessSession>) -> bool {
    live::release_idle(session)
}

/// Whether a resident CLI process is still held.
pub(crate) fn has_resident_cli(session: &HeadlessSession) -> bool {
    session.inner.lock().ok().is_some_and(|inner| inner.live.is_some())
}

/// Park a `sleep` as an idle resident CLI. Tests stop it with `stop_planted`.
#[cfg(all(test, unix))]
pub(crate) fn plant_idle_sleep(session: &HeadlessSession) -> u32 {
    live::plant_idle_sleep(session)
}

/// Kill the resident CLI a test planted, if it is still there.
#[cfg(all(test, unix))]
pub(crate) fn stop_planted(session: &HeadlessSession) {
    live::stop_planted(session)
}

/// The background work `session` is running: the watch it shows, or, on a
/// CLI kept up between turns, what it has started that the watch does not
/// show yet.
pub fn running_work(session: &HeadlessSession) -> Vec<Watch> {
    let Ok(inner) = session.inner.lock() else {
        return Vec::new();
    };
    listed_work(&inner)
}

/// A subagent that routine `name` started is still out, on a CLI that rests
/// while it runs.
pub(crate) fn routine_subagent_out(session: &HeadlessSession, name: &str) -> bool {
    session.inner.lock().is_ok_and(|inner| live::routine_subagent_out(&inner, name))
}

/// The work `running_work` would report, without taking the session lock.
/// A turn can already be over: the reply went out, and this is what the
/// "waiting on N background task" line is about.
pub(crate) fn has_background_work(inner: &HeadlessInner) -> bool {
    !listed_work(inner).is_empty()
}

fn listed_work(inner: &HeadlessInner) -> Vec<Watch> {
    if !inner.watch.is_empty() {
        return inner.watch.clone();
    }
    live::running(inner)
}

pub fn clear_session(agent_id: &str) {
    // What the old session's background work brings, a new one cannot tell.
    crate::owed_work::forget(agent_id);
    let _ = fs::remove_file(paths::cli_session_path(agent_id));
    let _ = fs::remove_file(paths::cli_memory_path(agent_id));
    let _ = fs::remove_file(paths::cli_lessons_path(agent_id));
    memory_events().remove(agent_id);
}

pub fn load_session(agent_id: &str) -> Option<String> {
    load_session_at(agent_id).map(|(id, _)| id)
}

/// The saved session and the folder it was opened in. A file written before
/// the folder was kept holds only the id.
fn load_session_at(agent_id: &str) -> Option<(String, Option<PathBuf>)> {
    let raw = fs::read_to_string(paths::cli_session_path(agent_id)).ok()?;
    let mut lines = raw.lines();
    let id = lines.next()?.trim();
    if id.is_empty() {
        return None;
    }
    let cwd = lines
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    Some((id.to_string(), cwd))
}

pub fn save_session(agent_id: &str, session_id: &str, cwd: &Path) -> anyhow::Result<()> {
    let path = paths::cli_session_path(agent_id);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        path,
        format!("{}\n{}\n", session_id.trim(), cwd.to_string_lossy()),
    )?;
    Ok(())
}

/// The saved session was opened in another folder than `cwd`. A link and the
/// folder it points at are one folder: grok resolves both before it looks.
fn session_moved(agent_id: &str, cwd: &Path) -> bool {
    let real = |p: &Path| {
        p.canon()
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .into_owned()
    };
    load_session_at(agent_id)
        .and_then(|(_, at)| at)
        .is_some_and(|at| real(&at) != real(cwd))
}

/// Write the turn's session id unless a reset or delete already took this
/// turn. The check and the write share the session lock, so `kill` cannot
/// bump the generation and delete the file in between.
fn save_session_if_current(
    session: &HeadlessSession,
    generation: u64,
    id: &str,
    cwd: &Path,
) -> bool {
    let Ok(mut inner) = session.inner.lock() else {
        return false;
    };
    if inner.generation != generation {
        return false;
    }
    inner.session_id = Some(id.to_string());
    save_session(&session.id, id, cwd).is_ok()
}

/// `kick` counts a prompt until `run_turn` returns, including every early
/// return. A reply the CLI opens itself reads that count.
struct UserTurn<'a> {
    session: &'a HeadlessSession,
}

impl<'a> UserTurn<'a> {
    fn new(session: &'a HeadlessSession) -> Self {
        Self { session }
    }
}

impl Drop for UserTurn<'_> {
    fn drop(&mut self) {
        #[cfg(test)]
        testing::hold_wind_down(&self.session.id);
        if let Ok(mut inner) = self.session.inner.lock() {
            inner.user_turns = inner.user_turns.saturating_sub(1);
            live::leave_floor(&mut inner, live::Speaker::this_prompt());
        }
    }
}

/// Chat a bot had before its session was dropped (it moved to this CLI or to
/// another folder, or its session hung), for the new session to read once.
pub fn save_recap(agent_id: &str, recap: &str) -> anyhow::Result<()> {
    let _writing = crate::cli_copies::writing_lock();
    let path = paths::cli_recap_path(agent_id);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, recap)?;
    Ok(())
}

fn load_recap(agent_id: &str) -> Option<String> {
    fs::read_to_string(paths::cli_recap_path(agent_id))
        .ok()
        .filter(|s| !s.trim().is_empty())
}

pub fn clear_recap(agent_id: &str) {
    let _ = fs::remove_file(paths::cli_recap_path(agent_id));
}

fn with_recap(recap: &str, prompt: &str) -> String {
    format!(
        "[crew recap] This bot's earlier CLI session could not come along: it moved to \
         you from another AI CLI or another folder, it is a copy of another bot that \
         brought its chat along, or that session stopped answering. \
         Below is the chat so far, oldest first; `assistant` lines are the bot's earlier \
         replies, errors its old CLI printed included. Read it for context only; do not answer it. \
         Answer the message after it.\n<chat>\n{recap}\n</chat>\n\n{prompt}"
    )
}

fn with_prior(prior: &str, prompt: &str) -> String {
    format!(
        "[crew] Earlier chat, oldest first. Read it for context only; do not answer it. \
         Answer the message after it.\n<chat>\n{prior}\n</chat>\n\n{prompt}"
    )
}

/// The bot's memory as its CLI session knows it: `start` sits in the session's
/// system prompt, `seen` is the newest it has been told.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct MemorySeen {
    start: String,
    seen: String,
}

fn load_memory_seen(agent_id: &str) -> Option<MemorySeen> {
    let raw = fs::read_to_string(paths::cli_memory_path(agent_id)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_memory_seen(agent_id: &str, seen: &MemorySeen) -> anyhow::Result<()> {
    crate::cli_copies::write(&paths::cli_memory_path(agent_id), &serde_json::to_string(seen)?)?;
    Ok(())
}

/// Whether Crew hears of this CLI's compacts. Only such a session is told a
/// changed memory by its lines: any other is told it whole, as a note that
/// holds everything is all that brings back what a compact dropped.
fn says_compacts(cfg: &AgentConfig) -> bool {
    matches!(cfg.binary_name().as_str(), "claude" | "grok" | "codex")
}

/// A save of its memory a bot made itself, so the call is in its session.
#[derive(Debug, Clone)]
pub enum MemoryEvent {
    Appended(String),
    /// Over all that was there.
    Set(String),
    /// A subagent saved it too. The session never saw those lines, and a
    /// save does not say who made it, so none of them counts as known.
    BySubagent,
}

/// Kept until a turn saves what its session holds. A restart loses them, and
/// then a line is told once more.
fn memory_events() -> MutexGuard<'static, HashMap<String, Vec<MemoryEvent>>> {
    static EVENTS: OnceLock<Mutex<HashMap<String, Vec<MemoryEvent>>>> = OnceLock::new();
    EVENTS.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

pub fn note_memory_event(agent_id: &str, event: MemoryEvent) {
    memory_events().entry(agent_id.to_string()).or_default().push(event);
}

fn pending_memory_events(agent_id: &str) -> Vec<MemoryEvent> {
    memory_events().get(agent_id).cloned().unwrap_or_default()
}

/// The first `count` are in what was just saved.
fn settle_memory_events(agent_id: &str, count: usize) {
    if let Some(events) = memory_events().get_mut(agent_id) {
        events.drain(..count.min(events.len()));
    }
}

/// Drops what a turn on another AI saves: the bot's own session never saw it.
struct OtherAiSaves<'a> {
    agent: &'a str,
    had: usize,
}

impl<'a> OtherAiSaves<'a> {
    fn start(agent: &'a str) -> Self {
        let had = pending_memory_events(agent).len();
        OtherAiSaves { agent, had }
    }
}

impl Drop for OtherAiSaves<'_> {
    fn drop(&mut self) {
        if let Some(events) = memory_events().get_mut(self.agent) {
            events.truncate(self.had);
        }
    }
}

fn after_events(mut known: MemorySeen, events: &[MemoryEvent]) -> MemorySeen {
    if events.iter().any(|event| matches!(event, MemoryEvent::BySubagent)) {
        return known;
    }
    for event in events {
        match event {
            MemoryEvent::Appended(text) => {
                let text = crate::secrets::redact(text);
                // A line it has already is not added twice: a turn that read
                // the memory as the bot saved it has it.
                let new: Vec<&str> = text.lines().filter(|l| !known.seen.lines().any(|k| k.trim_end() == l.trim_end())).collect();
                let new = new.join("\n");
                known.seen = format!("{}\n{new}", known.seen).trim().to_string();
            }
            MemoryEvent::Set(text) => known.seen = crate::secrets::redact(text).trim().to_string(),
            MemoryEvent::BySubagent => {}
        }
    }
    known
}

/// A compact may have folded every note its session was given: what it surely
/// holds is what it started with. Kept as soon as the compact is read, so that
/// one in a turn stopped after it, or in one the CLI began itself, counts.
fn notes_folded(agent_id: &str) {
    memory_events().remove(agent_id);
    crate::cli_copies::untell(agent_id, Kind::Memory);
    crate::cli_copies::untell(agent_id, Kind::Lessons);
    unsure_of_shared(agent_id);
    if let Some(mut known) = load_memory_seen(agent_id).filter(|k| k.seen != k.start) {
        known.seen = known.start.clone();
        let _ = save_memory_seen(agent_id, &known);
    }
    if let Some(mut known) = load_lessons_seen(agent_id).filter(|k| k.seen != k.start) {
        known.seen = LESSONS_FOLDED.to_string();
        let _ = save_lessons_seen(agent_id, &known);
    }
}

/// `memory_for_turn` for a bot's own memory. With `by_lines`, a resumed
/// session hears only of the lines it does not know were added or removed.
fn own_memory_for_turn(
    by_lines: bool,
    resume: bool,
    known: Option<MemorySeen>,
    events: &[MemoryEvent],
    now: &str,
    prompt: &str,
) -> (MemorySeen, Option<String>) {
    if !by_lines {
        return memory_for_turn(resume, known, now, prompt);
    }
    let known = known.map(|known| after_events(known, events));
    let before = known.as_ref().map(|k| k.seen.clone()).unwrap_or_default();
    let (seen, news) = memory_for_turn(resume, known, now, prompt);
    let note = news.and_then(|_| memory_delta_note(&before, now));
    (seen, note)
}

/// What a session that knows `before` is told of `now`: the lines added and
/// removed. The whole memory when it knows none of it, when lines changed
/// places, or when that is no longer. None when only blank lines differ.
fn memory_delta_note(before: &str, now: &str) -> Option<String> {
    let (old, new) = (rows(before), rows(now));
    let whole = memory_note(now);
    if old.is_empty() || new.is_empty() {
        return (old != new).then_some(whole);
    }
    let Some(changed) = changed_lines(&old, &new) else {
        return Some(whole);
    };
    if changed.is_empty() {
        return None;
    }
    let note = format!(
        "[crew system] Your memory changed since you last saw it. Only what differs \
         is below; the rest of your `# Your memory` section still holds.{changed}"
    );
    Some(if note.len() < whole.len() { note } else { whole })
}

/// The lines of `text` that say something.
fn rows(text: &str) -> Vec<String> {
    text.lines().map(str::trim_end).filter(|l| !l.is_empty()).map(str::to_string).collect()
}

/// The lines `new` adds to `old` and takes from it, as a note shows them: empty
/// for none. None when lines changed places, which the two lists cannot say.
fn changed_lines(old: &[String], new: &[String]) -> Option<String> {
    let (kept_old, removed) = split_shared(old, new);
    let (kept_new, added) = split_shared(new, old);
    if kept_old != kept_new {
        return None;
    }
    let mut note = String::new();
    for (tag, what, lines) in [("added", "New lines", added), ("removed", "Lines no longer in it", removed)] {
        if !lines.is_empty() {
            note.push_str(&format!("\n{what}:\n<{tag}>\n{}\n</{tag}>", lines.join("\n")));
        }
    }
    Some(note)
}

/// `lines` split into those `other` has too, each as often as it has them, and
/// the rest, both in the order of `lines`.
fn split_shared<'a>(lines: &'a [String], other: &[String]) -> (Vec<&'a str>, Vec<&'a str>) {
    let mut left: HashMap<&str, usize> = HashMap::new();
    for line in other {
        *left.entry(line).or_default() += 1;
    }
    lines.iter().map(String::as_str).partition(|line| match left.get_mut(line) {
        Some(n) if *n > 0 => {
            *n -= 1;
            true
        }
        _ => false,
    })
}

/// What this turn's session knows of the memory, and a note for the prompt if
/// it changed since. claude and codex replay the system prompt a session
/// started with, and a new one there costs grok its prompt cache, so a resumed
/// session keeps its first memory in the system prompt and hears of changes
/// in the prompt instead.
fn memory_for_turn(
    resume: bool,
    known: Option<MemorySeen>,
    now: &str,
    prompt: &str,
) -> (MemorySeen, Option<String>) {
    if !resume {
        let fresh = MemorySeen {
            start: now.to_string(),
            seen: now.to_string(),
        };
        return (fresh, None);
    }
    // A session from before this was tracked is told once.
    let known = known.unwrap_or_else(|| MemorySeen {
        start: now.to_string(),
        seen: String::new(),
    });
    // A slash command only runs if it comes first, so the news waits a turn.
    if known.seen == now || prompt.starts_with('/') {
        return (known, None);
    }
    let told = MemorySeen {
        start: known.start,
        seen: now.to_string(),
    };
    (told, Some(memory_note(now)))
}

/// What a session's `seen` lessons are after a compact that may have folded
/// the notes which brought them: not known, so it is told them all again.
const LESSONS_FOLDED: &str = "?";

/// `memory_for_turn` for the feedback lessons, but a resumed session hears
/// only of the lines that were added, changed or removed. A session from
/// before there were any has none, so it is told only once there are some.
fn lessons_for_turn(
    resume: bool,
    known: Option<MemorySeen>,
    now: &str,
    prompt: &str,
) -> (MemorySeen, Option<String>) {
    let known = known.or_else(|| {
        resume.then(|| MemorySeen {
            start: String::new(),
            seen: String::new(),
        })
    });
    let before = known.as_ref().map(|k| k.seen.clone()).unwrap_or_default();
    let (seen, news) = memory_for_turn(resume, known, now, prompt);
    let note = news.and_then(|_| lessons_note(&before, now));
    (seen, note)
}

/// What a session that was last told `before` is told of `now`. None when the
/// same lines only changed places.
fn lessons_note(before: &str, now: &str) -> Option<String> {
    let heading = crate::feedback::HEADING;
    // It holds none of them to change: they come whole.
    if before == LESSONS_FOLDED || !before.lines().any(|l| l.starts_with("- ")) {
        let body = if now.is_empty() { "(none)" } else { now };
        return Some(format!(
            "[crew system] Your feedback lessons changed. They are now as \
             below; use this instead of the `{heading}` section in your \
             instructions.\n<lessons>\n{body}\n</lessons>"
        ));
    }
    let changes = crate::feedback::changes(before, now)?;
    Some(format!(
        "[crew system] Your feedback lessons changed. The other `{heading}` lines you have still hold.\n{changes}"
    ))
}

fn load_lessons_seen(agent_id: &str) -> Option<MemorySeen> {
    let raw = fs::read_to_string(paths::cli_lessons_path(agent_id)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_lessons_seen(agent_id: &str, seen: &MemorySeen) -> anyhow::Result<()> {
    crate::cli_copies::write(&paths::cli_lessons_path(agent_id), &serde_json::to_string(seen)?)?;
    Ok(())
}

/// The memory and the lessons as a session's instructions carry them.
fn with_lessons(memory: &str, lessons: &str) -> String {
    match (memory.is_empty(), lessons.is_empty()) {
        (_, true) => memory.to_string(),
        (true, false) => lessons.to_string(),
        (false, false) => format!("{memory}\n\n{lessons}"),
    }
}

fn memory_note(memory: &str) -> String {
    let body = if memory.is_empty() { "(empty)" } else { memory };
    format!(
        "[crew system] Your memory changed since you last saw it. It is now as \
         below; use this instead of the `# Your memory` section in your \
         instructions.\n<memory>\n{body}\n</memory>"
    )
}

/// The shared memory note and the parts a change in it is told by.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
struct SharedSeen {
    /// The note as it reads.
    note: String,
    /// Crew's own part, a teammate to a line.
    crew: String,
    /// The shared notes.
    notes: String,
    group: Option<GroupSeen>,
    /// The session may not hold this: the next note goes whole. The group is
    /// still the last one it was told of.
    #[serde(default)]
    unsure: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct GroupSeen {
    id: String,
    name: String,
    notes: String,
}

/// The system prompt keeps the instructions a session started with. Shared
/// memory, including the live teammate list, rides in the prompt instead. A
/// slash command has to stay the first line. A path is not a command.
fn shared_for_turn(
    prompt: &str,
    agent: &AgentConfig,
    roster: &[AgentConfig],
) -> Option<SharedSeen> {
    if crate::daemon::is_slash_command(prompt) {
        return None;
    }
    // A representative answers people on other PCs: it gets the team's notes
    // and none of this PC's.
    if let Some(note) = crate::remote::rep_note(agent, roster) {
        return Some(SharedSeen { note, ..SharedSeen::default() });
    }
    // Read once, so the teammate list and the group notes name one group.
    let folder = crate::groups::folder_of(&agent.id);
    let notes = crate::memory::read_shared();
    let group = crate::memory::group_notes(folder.as_ref());
    let mut note = crate::config::shared_memory_note(agent, roster, &notes, folder.as_ref());
    note.push_str(&crate::config::group_memory_section(group.as_ref()));
    Some(SharedSeen {
        note,
        crew: crate::config::shared_memory_facts(agent, roster, folder.as_ref()),
        notes,
        group: folder.zip(group).map(|(folder, (name, notes))| GroupSeen { id: folder.id, name, notes }),
        unsure: false,
    })
}

fn shared_note_for_turn(
    prompt: &str,
    agent: &AgentConfig,
    roster: &[AgentConfig],
) -> Option<String> {
    shared_for_turn(prompt, agent, roster).map(|shared| shared.note)
}

/// What a session that holds `held` is told of `now`: the lines that differ,
/// part by part. None when the whole note has to go, or is not much longer.
fn shared_delta_note(held: &SharedSeen, now: &SharedSeen) -> Option<String> {
    let part = |title: &str, before: &str, after: &str| -> Option<String> {
        // Both sides, so that a removed line cannot show a value either.
        let hidden = |text: &str| rows(&crate::secrets::redact(text));
        let changed = changed_lines(&hidden(before), &hidden(after))?;
        Some(if changed.is_empty() { changed } else { format!("\n{title}{changed}") })
    };
    // Another group than the one held, or a first one: its notes are all news,
    // and only the whole note carries them.
    let group_of = |seen: &SharedSeen| seen.group.as_ref().map(|group| group.id.clone());
    if group_of(held) != group_of(now) {
        return None;
    }
    let mut parts = part("Your name, teammates and Crew's rules:", &held.crew, &now.crew)?;
    parts.push_str(&part("# Notes", &held.notes, &now.notes)?);
    if let (Some(before), Some(after)) = (&held.group, &now.group) {
        parts.push_str(&part(&format!("# Group memory ({})", after.name), &before.notes, &after.notes)?);
    }
    if parts.is_empty() {
        return None;
    }
    let note = format!(
        "[crew system] Shared memory changed. Only what differs from what you were given is \
         below; the rest still holds. Do not answer this note.{parts}"
    );
    // Close to the whole, the whole reads better.
    (note.len() * 4 < now.note.len() * 3).then_some(note)
}

/// The shared memory note of this turn's prompt, if any. `text` is the note as
/// it goes out, `held` what the resumed session was last given.
fn shared_turn_note(
    by_lines: bool,
    every_turn: bool,
    resume: bool,
    held: Option<&SharedSeen>,
    text: &str,
    now: &SharedSeen,
) -> Option<String> {
    let held = held.filter(|_| resume);
    let sure = held.filter(|held| !held.unsure);
    if !shared_note_due(every_turn, resume, sure.map(|held| held.note.as_str()), text) {
        return None;
    }
    // Another group, or none: nothing in the new note says the old one is over.
    let former = held
        .and_then(|held| held.group.as_ref())
        .filter(|former| now.group.as_ref().map(|group| &group.id) != Some(&former.id));
    if let Some(former) = former {
        return Some(format!(
            "{text}The memory of your former group ({}) no longer applies.\n",
            former.name
        ));
    }
    let delta = sure.filter(|_| by_lines).and_then(|held| shared_delta_note(held, now));
    Some(delta.unwrap_or_else(|| text.to_string()))
}

fn load_shared_seen(agent_id: &str) -> Option<SharedSeen> {
    let raw = fs::read_to_string(paths::cli_shared_path(agent_id)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_shared_seen(agent_id: &str, seen: &SharedSeen) {
    if let Ok(json) = serde_json::to_string(seen) {
        let _ = crate::cli_copies::write(&paths::cli_shared_path(agent_id), &json);
    }
}

/// The session may not hold the copy it was last given: a compact folded it,
/// or a turn that carried news did not finish.
fn unsure_of_shared(agent_id: &str) {
    crate::cli_copies::untell(agent_id, Kind::Shared);
    if let Some(mut seen) = load_shared_seen(agent_id).filter(|seen| !seen.unsure) {
        seen.unsure = true;
        save_shared_seen(agent_id, &seen);
    }
}

/// Whether this turn's prompt carries the shared memory note. A resumed
/// session already holds the copy it was last given, so it hears the note
/// again only when the note changed or a compact may have folded that copy
/// away. Sent whole every turn, a few thousand tokens piled up in every
/// session's context. `every_turn` is for a CLI with no session of its own,
/// and for codex, which does not say when it compacts.
fn shared_note_due(every_turn: bool, resume: bool, seen: Option<&str>, note: &str) -> bool {
    every_turn || !resume || seen != Some(note)
}

/// How much of a compacted tell is repeated. The start is the assignment and
/// the end is where it was blocked, so a long one keeps both.
const TELL_REPEAT_CLIP: usize = 8_000;

/// The tell this bot is on, so a compact can put it back. One turn per bot.
fn armed_tells() -> &'static Mutex<HashMap<String, String>> {
    static ARMED: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    ARMED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// A turn a teammate started with `crew tell`. The user's own message, a
/// routine, and a `[crew system]` note are not one.
fn bot_tell(prompt: &str) -> bool {
    let from = crate::targeting::origin_from_envelope(prompt).from;
    let from = from.trim();
    !from.is_empty() && from != "user" && from != "crew"
}

/// Remember `prompt` when it is a teammate's tell. Anything else drops the
/// memory, so a later compact does not repeat a task this turn is not on.
fn arm_tell(agent: &str, prompt: &str) {
    let Ok(mut map) = armed_tells().lock() else {
        return;
    };
    if bot_tell(prompt) {
        map.insert(agent.to_string(), prompt.to_string());
    } else {
        map.remove(agent);
    }
}

fn armed_tell(agent: &str) -> Option<String> {
    armed_tells().lock().ok()?.get(agent).cloned()
}

/// The note that puts a compacted tell back in front of the model.
fn tell_note(prompt: &str) -> String {
    let body = crate::protocol::clip_middle(prompt.trim(), TELL_REPEAT_CLIP);
    format!(
        "[crew system] The conversation was compacted while you were on the message below. \
         It is repeated so you still have it. Do not answer this note. Keep working on that message.\n\
         <tell>\n{body}\n</tell>"
    )
}

fn read_saved_tell(agent: &str) -> Option<String> {
    fs::read_to_string(paths::cli_tell_path(agent))
        .ok()
        .filter(|s| !s.trim().is_empty())
}

fn save_tell(agent: &str, prompt: &str) {
    let _writing = crate::cli_copies::writing_lock();
    let path = paths::cli_tell_path(agent);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let body = crate::protocol::clip_middle(prompt.trim(), TELL_REPEAT_CLIP);
    let _ = fs::write(path, body);
}

fn clear_saved_tell(agent: &str) {
    let _ = fs::remove_file(paths::cli_tell_path(agent));
}

/// A compact folded the tell this bot is on. The next prompt repeats it.
/// A turn that is not a tell leaves a tell saved earlier, so a compact of
/// that later turn does not throw the task away.
fn note_compacted_tell(agent: &str) {
    if let Some(prompt) = armed_tell(agent) {
        save_tell(agent, &prompt);
    }
}

/// The saved tell in front of `prompt`, unless `prompt` is a slash command
/// that has to stay the first line. `true` when this turn carries the note,
/// so a turn that keeps it can drop the file.
fn with_repeated_tell(agent: &str, prompt: String) -> (String, bool) {
    if crate::daemon::is_slash_command(&prompt) {
        return (prompt, false);
    }
    let Some(saved) = read_saved_tell(agent) else {
        return (prompt, false);
    };
    (format!("{}\n\n{prompt}", tell_note(&saved)), true)
}

pub fn is_working(session: &HeadlessSession) -> bool {
    session.inner.lock().is_ok_and(|inner| inner.status == AgentStatus::Working || inner.turn_running())
}

/// Drop the CLI session so the next turn opens a new one. Refused mid-turn:
/// that turn would save its session back when it ends.
pub fn forget_session(session: &HeadlessSession) -> anyhow::Result<()> {
    {
        let mut inner = session.inner.lock().expect("headless inner");
        if inner.status == AgentStatus::Working || inner.turn_running() {
            anyhow::bail!("agent {} is working; switch once it finishes", session.id);
        }
        inner.session_id = None;
        clear_session(&session.id);
    }
    // It holds the session just dropped.
    live::close(session);
    Ok(())
}

/// Stop the CLI kept up between turns, keeping its session, so the next turn
/// starts it again and it connects its tools anew. A bot that showed working
/// only for what that process ran goes idle. `false` when no turn may be
/// running: the caller waits for it to end. `ending` is the end of a turn,
/// whose own count still stands until it returns.
pub fn restart_cli(session: &Arc<HeadlessSession>, ending: bool) -> bool {
    {
        let Ok(inner) = session.inner.lock() else {
            return false;
        };
        if inner.turn_running() || (!ending && inner.user_turns > 0) {
            return false;
        }
    }
    live::close(session);
    if let Ok(mut inner) = session.inner.lock() {
        if inner.status == AgentStatus::Working && !inner.turn_running() {
            inner.status = AgentStatus::Idle;
            inner.seq += 1;
        }
    }
    true
}

/// A turn is running, or about to start.
pub fn turn_busy(session: &HeadlessSession) -> bool {
    session
        .inner
        .lock()
        .is_ok_and(|inner| inner.turn_running() || inner.user_turns > 0)
}

/// Stop the turn and the CLI kept up between turns, and drop the session.
pub fn kill(session: &Arc<HeadlessSession>) {
    halt(session);
    if let Ok(mut inner) = session.inner.lock() {
        inner.session_id = None;
    }
    clear_session(&session.id);
}

/// Stop the in-flight child. Keeps the CLI session so a later turn can resume.
/// Does not undo already-sealed assistant text. A prompt the CLI never wrote
/// a line for goes back to the inbox; the caller cleared the chain first.
/// A Claude process kept up between turns is asked to stop the turn and stays
/// up, with what it runs in the background.
///
/// `back`: how the prompt goes back. True when one did.
pub fn interrupt(session: &Arc<HeadlessSession>, back: GiveBack) -> bool {
    stop(session, true, back)
}

/// How a prompt the CLI never wrote a line for goes back to the front of the
/// inbox when its turn is taken from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GiveBack {
    /// Parked: the CLI was silent, or the user stopped it. It waits for
    /// someone, since going again by itself would walk into the same silence.
    Parked,
    /// A teammate's `--now`, or a waiting line the user sent now, took its
    /// turn. It waits for that to be over, like any line, and goes on by
    /// itself.
    InTurn,
    /// It goes again at once, with the message that cut in or on a new
    /// session, so its rows stay sent.
    AtOnce,
}

/// `interrupt`, and the CLI kept up between turns goes too. The session stays.
pub fn halt(session: &Arc<HeadlessSession>) {
    stop(session, false, GiveBack::Parked);
}

/// True when a prompt the CLI never answered went back (`requeue_unanswered`).
fn stop(session: &Arc<HeadlessSession>, keep_cli: bool, back: GiveBack) -> bool {
    let Some(pulled) = pull_turn(session, None, false, None) else {
        if !keep_cli {
            live::close(session);
        }
        return false;
    };
    let unheard = pulled.unheard.is_some();
    // Before the kill. A wait that does not return would leave the lines gone.
    if let Some(flight) = pulled.unheard {
        crate::daemon::requeue_unanswered_as(&session.id, flight, back);
    }
    if let Some(mut child) = pulled.child {
        kill_all(&mut child);
    }
    live::stop(session, pulled.live, keep_cli, unheard);
    unheard
}

/// Record `flight` as the prompt the CLI is about to read.
pub fn remember_inflight(session: &HeadlessSession, mut flight: InFlight) {
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    flight.serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if let Ok(mut inner) = session.inner.lock() {
        inner.in_flight = Some(flight);
    }
}

/// This turn is over, and the prompt is not coming back.
pub fn forget_inflight(session: &HeadlessSession) {
    if let Ok(mut inner) = session.inner.lock() {
        inner.in_flight = None;
    }
}

/// The turn carrying `in_flight` resumes a saved session.
fn mark_resumed(session: &HeadlessSession, resumed: bool) {
    if let Ok(mut inner) = session.inner.lock() {
        if let Some(flight) = inner.in_flight.as_mut() {
            flight.resumed = resumed;
        }
    }
}

/// Lets a test widen the moment between a prompt settling and its thread
/// letting go of it, which a slow daemon makes seconds long.
#[cfg(test)]
pub mod testing {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    fn holds() -> &'static Mutex<HashMap<String, Duration>> {
        static HOLDS: OnceLock<Mutex<HashMap<String, Duration>>> = OnceLock::new();
        HOLDS.get_or_init(|| Mutex::new(HashMap::new()))
    }

    /// The next prompt of `id` to finish waits `wait` before it lets go.
    pub fn hold_next_wind_down(id: &str, wait: Duration) {
        holds().lock().unwrap().insert(id.to_string(), wait);
    }

    pub(super) fn hold_wind_down(id: &str) {
        let wait = holds().lock().ok().and_then(|mut map| map.remove(id));
        if let Some(wait) = wait {
            std::thread::sleep(wait);
        }
    }
}

/// Tests ring the first-output watch when they choose: once the stand-in
/// CLI has shown it started, so a slow start on a loaded machine is not
/// taken for a stall. Its own timer is set far off by the test. This one is
/// for a stand-in that hangs: it is asked once, for a moment, and given up
/// whatever a loaded machine makes of that.
#[cfg(test)]
pub fn ring_first_output_watch(session: &Arc<HeadlessSession>) {
    let once = Duration::from_millis(300);
    ring_first_output_watch_for(session, once, once);
}

/// `ring_first_output_watch` with the waits of `watch_first_output`. Returns
/// once the watch is done with the turn.
#[cfg(test)]
pub fn ring_first_output_watch_for(session: &Arc<HeadlessSession>, life: Duration, limit: Duration) {
    let Some(generation) = session.inner.lock().ok().map(|inner| inner.generation) else {
        return;
    };
    let serial = session
        .inner
        .lock()
        .ok()
        .and_then(|inner| inner.in_flight.as_ref().map(|f| f.serial));
    watch_first_output(Arc::clone(session), generation, serial, life, limit);
}

pub fn set_first_output_timeout(session: &HeadlessSession, wait: Duration) {
    if let Ok(mut inner) = session.inner.lock() {
        inner.first_output_timeout = Some(wait);
    }
}

struct PulledTurn {
    child: Option<Child>,
    /// The prompt in flight. `pull_turn` keeps it only when the CLI had not
    /// written a line yet; `claim_turn` hands it over as it is.
    unheard: Option<InFlight>,
    /// The generation of the turn taken from the Claude process kept up
    /// between turns. That process is not in `child`.
    live: Option<u64>,
}

/// `only_unheard` claims the turn only when it is still running and no stdout
/// line has arrived, and, with a serial, only when it is that turn: a watch
/// armed for a turn that ended must not stop the next one. Anything else
/// leaves the turn alone.
fn pull_turn(
    session: &HeadlessSession,
    generation: Option<u64>,
    only_unheard: bool,
    serial: Option<u64>,
) -> Option<PulledTurn> {
    let mut inner = session.inner.lock().ok()?;
    if let Some(generation) = generation {
        if inner.generation != generation {
            return None;
        }
    }
    if only_unheard && !still_unheard(&inner, serial) {
        return None;
    }
    let pulled = claim_turn(&mut inner);
    Some(PulledTurn {
        unheard: pulled.unheard.filter(|flight| !flight.got_output),
        ..pulled
    })
}

/// Take the running turn: a later stop, silence watch or turn end finds
/// another generation and leaves it alone.
fn claim_turn(inner: &mut HeadlessInner) -> PulledTurn {
    let live = inner.live_turn.then_some(inner.generation);
    inner.live_turn = false;
    inner.generation = inner.generation.wrapping_add(1);
    inner.interrupted = true;
    // The stopped turn says no more, so the next one does not wait for it.
    inner.floor.clear();
    inner.floor_waits.clear();
    inner.watch.clear();
    if inner.status != AgentStatus::Exited {
        inner.status = AgentStatus::Idle;
    }
    inner.seq += 1;
    PulledTurn {
        child: inner.child.take(),
        unheard: inner.in_flight.take(),
        live,
    }
}

fn arm_first_output_watch(session: Arc<HeadlessSession>, generation: u64, cli: CliKind) {
    let (set, serial) = session
        .inner
        .lock()
        .ok()
        .map(|inner| (inner.first_output_timeout, inner.in_flight.as_ref().map(|f| f.serial)))
        .unwrap_or((None, None));
    let Some(wait) = set.or_else(|| first_output_limit(cli)) else {
        return;
    };
    let id = session.id.clone();
    if std::thread::Builder::new()
        .name(format!("crew-silent-{id}"))
        .spawn(move || {
            let life = LIFE_WAIT.min(wait / 2);
            std::thread::sleep(wait - life);
            watch_first_output(session, generation, serial, life, HOLD_LIMIT.saturating_sub(wait - life));
        })
        .is_err()
    {
        eprintln!("[crew] {id}: could not arm the first-output watch");
    }
}

/// How long a CLI that has said nothing gets to show it is alive. It is the
/// last part of its `first_output_limit`, so one that is stuck still goes on
/// time.
const LIFE_WAIT: Duration = Duration::from_secs(10);

/// How long a CLI that is alive may keep a prompt without starting on it.
const HOLD_LIMIT: Duration = Duration::from_secs(180);

/// The end of the first-output limit. Silence alone does not say the CLI is
/// stuck: Claude can take a prompt and hold it for half a minute before its
/// first line, when the turn before has only just ended, when a hook runs
/// first, or while it reads a long session. Dropping the session then threw
/// the conversation away and started the wait over. So it is asked, and while
/// it shows it is alive (`live::shows_life`) it keeps its session and the
/// prompt, for `limit` at most. One that shows nothing for `life` is given up.
fn watch_first_output(
    session: Arc<HeadlessSession>,
    generation: u64,
    serial: Option<u64>,
    life: Duration,
    limit: Duration,
) {
    let start = Instant::now();
    let mut told = false;
    while start.elapsed() < limit {
        let asked = Instant::now();
        let waiting = || {
            session.inner.lock().is_ok_and(|inner| {
                inner.generation == generation && still_unheard(&inner, serial)
            })
        };
        let sign = live::shows_life(&session, life, &waiting);
        if !waiting() {
            return;
        }
        let Some(sign) = sign else {
            break;
        };
        if !told {
            told = true;
            eprintln!("[crew] {}: the CLI has not started on the prompt yet but {sign}, waiting for it", session.id);
        }
        std::thread::sleep(life.saturating_sub(asked.elapsed()));
    }
    give_back_if_unheard(session, generation, serial);
}

/// The turn runs, and no stdout line of it has come. With a serial, only
/// when it is that turn.
fn still_unheard(inner: &HeadlessInner, serial: Option<u64>) -> bool {
    inner.turn_running()
        && inner
            .in_flight
            .as_ref()
            .is_some_and(|flight| !flight.got_output && serial.is_none_or(|s| flight.serial == s))
}

/// No stdout within the CLI's limit, and no sign of life: it is stuck, not
/// thinking. When a line already arrived, the process is quiet because a tool
/// is running, so that turn stays.
///
/// A resumed session can be what hangs (grok never opens a session whose
/// last process was killed while a `monitor` ran), and every later resume
/// hangs the same way. That session is dropped and the prompt goes again,
/// once, on a new one that reads the chat as a recap. A new session that
/// hangs too is parked.
fn give_back_if_unheard(session: Arc<HeadlessSession>, generation: u64, serial: Option<u64>) {
    let Some(pulled) = pull_turn(&session, Some(generation), true, serial) else {
        return;
    };
    let mut retry = false;
    if let Some(flight) = pulled.unheard {
        if flight.resumed {
            drop_stuck_session(&session, &flight.msg_ids);
            crate::daemon::retry_unheard(&session.id, flight);
            retry = true;
        } else {
            // A session this turn opened never answered, so the CLI may not
            // have kept it. The next turn opens another, instead of resuming
            // one it cannot find, and reads the chat so far.
            drop_stuck_session(&session, &flight.msg_ids);
            crate::daemon::halt_unheard(&session.id, flight);
        }
    }
    if let Some(mut child) = pulled.child {
        kill_all(&mut child);
    }
    // A Claude process kept up between turns that did not take the prompt
    // may still hold it, so it goes as well.
    if pulled.live.is_some() {
        live::close(&session);
    }
    // After the kill, so the stuck CLI is gone before the new one starts.
    if retry {
        crate::daemon::resend_unheard(&session.id);
    }
}

/// The CLI could not open the session this turn resumed, and it wrote no
/// stdout line first, so it ran nothing of the prompt: a CLI started per
/// message that exited on the error, or a kept-up one whose session did not
/// load before the prompt went. The turn gives its prompt back the way a hung
/// resume does: the session is dropped and the prompt goes again, once, on a
/// new one that reads the chat so far. A CLI that wrote anything may have
/// acted on the prompt, and a prompt already sent again once is not sent a
/// third time, so either turn fails on the CLI's error as before.
fn give_back_lost(session: &Arc<HeadlessSession>, generation: u64, error: &str) -> bool {
    let pulled = {
        let Ok(mut inner) = session.inner.lock() else {
            return false;
        };
        let Some(flight) = inner.in_flight.as_ref() else {
            return false;
        };
        if inner.generation != generation
            || flight.worked
            || !crate::daemon::claim_lost_retry(&session.id, &flight.msg_ids, &flight.text)
        {
            return false;
        }
        claim_turn(&mut inner)
    };
    eprintln!(
        "[crew] {}: lost session, sending again: {}",
        session.id,
        crate::login::mask(error.trim())
    );
    // The CLI already exited on its error and was reaped; its pid may name
    // another process by now, so it is not signalled.
    drop(pulled.child);
    if let Some(flight) = pulled.unheard {
        drop_moved_session(session, &flight.msg_ids);
        crate::daemon::retry_lost_session(&session.id, flight);
    }
    if pulled.live.is_some() {
        live::close(session);
    }
    crate::daemon::resend_unheard(&session.id);
    true
}

/// Forget a session the next turn cannot use: it was opened in another
/// folder, or the CLI could not open it. A recap still waiting (a CLI switch
/// whose first turn failed) is kept: it was written for this bot's move and
/// holds more than the chat here would.
fn drop_moved_session(session: &HeadlessSession, msg_ids: &[String]) {
    if load_recap(&session.id).is_some() {
        if let Ok(mut inner) = session.inner.lock() {
            inner.session_id = None;
        }
        clear_session(&session.id);
    } else {
        drop_stuck_session(session, msg_ids);
    }
}

/// Forget the session a resumed turn hung in. The next turn starts a new one
/// and reads the chat before the prompt it is about to send again.
fn drop_stuck_session(session: &HeadlessSession, msg_ids: &[String]) {
    if let Ok(mut inner) = session.inner.lock() {
        inner.session_id = None;
    }
    clear_session(&session.id);
    clear_recap(&session.id);
    if let Some(recap) = crate::transcript::prior_recap_excluding(&session.id, msg_ids) {
        if let Err(err) = save_recap(&session.id, &recap) {
            eprintln!("[crew] {}: recap for the new session: {err:#}", session.id);
        }
    }
}

/// How long a stopped CLI gets to close its session before it is killed.
/// grok takes about a second: it stops the background tasks it started and
/// saves the session. Killed outright while a `monitor` ran, it left a session
/// no later resume could open.
const STOP_GRACE: Duration = Duration::from_secs(3);

#[derive(Serialize, Deserialize)]
struct LiveCliPid {
    pid: u32,
    pgid: u32,
    agent: String,
}

fn live_cli_gate() -> &'static Mutex<()> {
    static GATE: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();
    GATE.get_or_init(|| Mutex::new(()))
}

fn live_cli_lock() -> std::sync::MutexGuard<'static, ()> {
    live_cli_gate()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
}

fn live_cli_path() -> PathBuf {
    paths::home_dir().join("live-cli.json")
}

fn read_live_clis() -> Vec<LiveCliPid> {
    let raw = fs::read_to_string(live_cli_path()).unwrap_or_default();
    serde_json::from_str(&raw).unwrap_or_default()
}

fn write_live_clis(list: &[LiveCliPid]) {
    let Ok(raw) = serde_json::to_string(list) else {
        return;
    };
    if let Some(parent) = live_cli_path().parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(live_cli_path(), raw);
}

/// The resident CLI's pid and process group, so a daemon that died without
/// `halt` can reap it on the next start. `process_group(0)` makes the pid
/// the group leader. Closing stdin is not enough: a crash already does that,
/// and Claude can stay up after EOF while a background task is still running.
fn remember_live_cli(agent: &str, pid: u32) {
    if pid == 0 {
        return;
    }
    let _gate = live_cli_lock();
    let mut list = read_live_clis();
    list.retain(|row| row.pid != pid);
    list.push(LiveCliPid {
        pid,
        pgid: pid,
        agent: agent.to_string(),
    });
    write_live_clis(&list);
}

fn forget_live_cli(pid: u32) {
    if pid == 0 {
        return;
    }
    let _gate = live_cli_lock();
    let mut list = read_live_clis();
    let before = list.len();
    list.retain(|row| row.pid != pid);
    if list.len() != before {
        write_live_clis(&list);
    }
}

fn process_group_of(pid: u32) -> Option<u32> {
    crate::sys::proc::group_of(pid)
}

/// Kill resident CLIs the last daemon recorded and did not get to stop.
/// A pid whose group is no longer the one we started is left alone.
pub fn reap_orphaned_clis() {
    let _gate = live_cli_lock();
    let list = read_live_clis();
    for row in &list {
        if row.pid == 0 || row.pid == std::process::id() || row.pgid == 0 {
            continue;
        }
        if process_group_of(row.pid) != Some(row.pgid) {
            continue;
        }
        crate::sys::proc::stop_group(row.pgid, false);
        let deadline = Instant::now() + STOP_GRACE;
        while process_group_of(row.pid) == Some(row.pgid) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        if process_group_of(row.pid) == Some(row.pgid) {
            crate::sys::proc::stop_group(row.pgid, true);
        }
    }
    write_live_clis(&[]);
}

/// The CLI and what it started. npm's codex is a node launcher, and killing
/// the launcher alone left the CLI under it running on the bot's session.
fn kill_all(child: &mut Child) {
    let group = child.id();
    // Not reaped yet, so its pid still names the group it leads.
    crate::sys::proc::stop_group(group, false);
    let deadline = Instant::now() + STOP_GRACE;
    while !has_exited(group) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    // Still unreaped, so the group is still this one. What stayed goes now.
    crate::sys::proc::stop_group(group, true);
    let _ = child.kill();
    let _ = child.wait();
}

/// Whether `pid` exited, without reaping it.
fn has_exited(pid: u32) -> bool {
    crate::sys::proc::has_exited(pid)
}

pub fn is_interrupted(session: &HeadlessSession) -> bool {
    session.inner.lock().map(|i| i.interrupted).unwrap_or(false)
}

pub fn set_status(session: &HeadlessSession, status: AgentStatus) {
    if let Ok(mut inner) = session.inner.lock() {
        if inner.status == AgentStatus::Exited {
            return;
        }
        inner.status = status;
        inner.seq += 1;
    }
}

pub fn kick(
    session: Arc<HeadlessSession>,
    cfg: AgentConfig,
    roster: Vec<AgentConfig>,
    prompt: String,
    skip_rows: Vec<String>,
) -> anyhow::Result<()> {
    let (asker, for_user) = crate::daemon::work_asker(&session.id);
    let generation = {
        let mut inner = session.inner.lock().expect("headless inner");
        if inner.status == AgentStatus::Working || inner.turn_running() {
            anyhow::bail!("agent {} is working", session.id);
        }
        inner.asker = asker;
        inner.for_user = for_user;
        inner.interrupted = false;
        inner.status = AgentStatus::Working;
        inner.last_output = Instant::now();
        inner.user_turns = inner.user_turns.saturating_add(1);
        inner.seq += 1;
        inner.generation
    };
    // Cleared here, not on the turn's thread: a stop or a failed spawn that
    // lands first must not leave the last turn's failure on this one.
    crate::daemon::note_turn_failed(&session.id, false);
    crate::daemon::emit_agent_frame(&session.id);
    let thread_session = session.clone();
    if let Err(err) = std::thread::Builder::new()
        .name(format!("crew-turn-{}", session.id))
        .spawn(move || run_turn(thread_session, cfg, roster, prompt, generation, skip_rows))
    {
        if let Ok(mut inner) = session.inner.lock() {
            inner.user_turns = inner.user_turns.saturating_sub(1);
            if inner.generation == generation {
                inner.status = AgentStatus::Idle;
                inner.seq += 1;
            }
        }
        crate::daemon::emit_agent_frame(&session.id);
        crate::daemon::pump_inbox(&session.id);
        return Err(err).context("spawn headless turn thread");
    }
    Ok(())
}

fn run_turn(
    session: Arc<HeadlessSession>,
    cfg: AgentConfig,
    roster: Vec<AgentConfig>,
    prompt: String,
    generation: u64,
    skip_rows: Vec<String>,
) {
    let _user_turn = UserTurn::new(&session);
    {
        let inner = match session.inner.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if inner.generation != generation {
            return;
        }
    }
    let mut turn = crate::transcript::begin_turn(&session.id);
    // Armed before the repeat, so a compact of this turn saves the tell itself
    // and not the note we just put in front of it.
    arm_tell(&session.id, &prompt);
    let (prompt, repeating_tell) = with_repeated_tell(&session.id, prompt);
    let original_prompt = prompt.clone();

    let program = cfg.binary_name();
    // What its limits are kept under: the program, or `program#KEY` when the
    // bot's own CLI runs on an API key. A key and a login never share one.
    let slot = cfg.own_slot();
    let keyed = cfg.key_name().is_some();
    let login_mark = crate::login::mark(&program);
    let own_key = crate::fallback::own_key_env(&cfg);
    let place = crate::worktree::place_for(&cfg.id, &crate::config::Config::default_cwd(&cfg));
    let cwd = place.cwd.clone();
    // A process kept from the previous turn already has the target dir. This
    // refreshes the "last used" mark so a week of turns does not look idle.
    crate::worktree::note_build_use(&cwd);
    // A slash command means something only to the bot's own CLI.
    let own_only = crate::daemon::is_slash_command(&prompt);
    // Its CLI is still out of its limit: the turn goes straight to the next
    // AI on the list. With none free it tries its own CLI after all.
    // Signed out, it goes the same way; its own CLI waits for the login.
    let why = if keyed && own_key.is_none() {
        // Its secret is gone, or this bot may not read it any more.
        Some(Why::KeyRefused)
    } else if crate::fallback::standing(&slot) == crate::fallback::Standing::Rejected {
        Some(Why::KeyRefused)
    } else {
        crate::fallback::limited(&slot)
            .map(Why::Limit)
            .or_else(|| (!keyed && crate::login::needed(&program)).then_some(Why::LoggedOut))
    };
    if !own_only {
        if let Some(why) = why {
            let fell = run_on_fallback(
                &session,
                &cfg,
                &roster,
                &prompt,
                generation,
                &skip_rows,
                &mut turn,
                &cwd,
                place.isolated.as_ref(),
                why,
                false,
            );
            if let Some(result) = fell {
                if is_stale(&session, generation) {
                    crate::transcript::end_turn_gen(&session.id, Some(turn));
                    return;
                }
                let (failed, hold) = show_result(&session, generation, result);
                close_turn(&session, generation, turn, failed, hold);
                return;
            }
        }
    }
    // Its key is gone and no other AI took the turn: it must not quietly run
    // on the subscription login the user chose not to use for this bot.
    if keyed && own_key.is_none() {
        let note = crate::fallback::key_missing_note(
            &crate::paths::locale(),
            cfg.key_name().unwrap_or_default(),
        );
        let outcome = TurnOutcome {
            session_id: None,
            got_text: false,
            error: Some(note),
            crew_line: true,
            not_started: false,
            compacted: false,
            compact_at: None,
            watched: Vec::new(),
            subagents: false,
        };
        let (failed, hold) = show_result(&session, generation, Ok(outcome));
        close_turn(&session, generation, turn, failed, hold);
        return;
    }
    // The bot moved to another folder, or worktrees were turned on or off since
    // its session was opened. claude and grok keep a session under its folder,
    // so resumed from here they find nothing and the message is lost. A new
    // session reads the chat so far instead. codex finds a thread from anywhere.
    let per_folder = matches!(program.as_str(), "claude" | "grok");
    if per_folder && !cfg.prompt_mode() && session_moved(&session.id, &cwd) {
        drop_moved_session(&session, &skip_rows);
    }
    let stored = session
        .inner
        .lock()
        .ok()
        .and_then(|i| i.session_id.clone())
        .or_else(|| load_session(&session.id));
    // Prompt-mode CLIs have no per-bot resume flag. Inventing an id would be
    // saved here, and the next turn would skip the chat it still has to send.
    let (turn_session, created_id) = if cfg.prompt_mode() {
        (None, None)
    } else {
        match (program.as_str(), stored) {
            ("codex", Some(id)) => (Some(TurnSession { id, resume: true }), None),
            ("codex", None) => (None, None),
            (_, Some(id)) => (Some(TurnSession { id, resume: true }), None),
            (_, None) => {
                let id = new_cli_uuid();
                (
                    Some(TurnSession {
                        id: id.clone(),
                        resume: false,
                    }),
                    Some(id),
                )
            }
        }
    };
    if let Some(id) = created_id.as_ref() {
        if let Ok(mut inner) = session.inner.lock() {
            inner.session_id = Some(id.clone());
        }
    }

    // Only a new CLI session reads the recap: a resumed one already has it.
    // Prompt mode reads the live chat instead, so the file would repeat it.
    let recap = if cfg.prompt_mode() {
        None
    } else if turn_session.as_ref().map_or(true, |s| !s.resume) {
        load_recap(&session.id)
    } else {
        None
    };
    let prompt = match recap.as_deref() {
        Some(recap) => with_recap(recap, &prompt),
        None => prompt,
    };
    let resume = turn_session.as_ref().is_some_and(|s| s.resume);
    // agy kept up between turns holds a session, and a new one has none of
    // the chat yet: it used to read the chat so far on every turn.
    let live_cli = cfg.live_cli();
    let prompt = if live_cli && program == "agy" && !resume && recap.is_none() {
        match crate::transcript::prior_recap_excluding(&session.id, &skip_rows) {
            Some(prior) => with_prior(&prior, &prompt),
            None => prompt,
        }
    } else {
        prompt
    };
    // Another AI answered while this CLI was out. Prompt mode reads the
    // whole chat anyway.
    let missed_since = (!cfg.prompt_mode() && !own_only)
        .then(|| crate::fallback::since(&session.id))
        .flatten();
    let prompt = match missed_since
        .and_then(|since| crate::transcript::recap_since(&session.id, since, &skip_rows))
    {
        Some(missed) => crate::fallback::with_missed(&missed, &prompt),
        None => prompt,
    };
    mark_resumed(&session, resume);
    let held = |seen: &Option<MemorySeen>| seen.as_ref().filter(|_| resume).map(|s| s.seen.clone());
    // Taken before the memory is read: one saved between the two is told again.
    let saved_by_bot = pending_memory_events(&session.id);
    let known = load_memory_seen(&session.id);
    let memory_raw = crate::memory::read(&session.id);
    let memory_now = Note::new(&session.id, Kind::Memory, memory_raw.trim(), held(&known).as_deref());
    let (memory_seen, memory_note) =
        own_memory_for_turn(says_compacts(&cfg), resume, known, &saved_by_bot, &memory_now.text, &prompt);
    // A new session has it from its first moment, also one whose first turn is
    // stopped: nothing left by an older session is to stand for it.
    if !resume {
        let _ = save_memory_seen(&session.id, &memory_seen);
        crate::cli_copies::untell(&session.id, Kind::Memory);
    }
    let known = load_lessons_seen(&session.id);
    let lessons_raw = crate::feedback::block(&session.id);
    let lessons_now = Note::new(&session.id, Kind::Lessons, &lessons_raw, held(&known).as_deref());
    let (lessons_seen, lessons_note) = lessons_for_turn(resume, known, &lessons_now.text, &prompt);
    let instructions = with_lessons(&memory_seen.start, &lessons_seen.start);
    let shared_every_turn = cfg.prompt_mode() || program == "codex";
    // As the lessons and the memory: only a CLI that says when it compacts is
    // told by the lines. A representative's note has no parts.
    let shared_by_lines = says_compacts(&cfg) && !shared_every_turn && !crate::remote::is_rep(&cfg.id);
    let shared_seen = load_shared_seen(&session.id);
    let shared_live = shared_for_turn(&prompt, &cfg, &roster).map(|now| {
        let held = shared_seen.as_ref().filter(|seen| resume && !seen.unsure).map(|seen| seen.note.as_str());
        (Note::new(&session.id, Kind::Shared, &now.note, held), now)
    });
    let shared_note = shared_live.as_ref().and_then(|(live, now)| {
        shared_turn_note(shared_by_lines, shared_every_turn, resume, shared_seen.as_ref(), &live.text, now)
    });
    // Until the turn answers, the news may not have reached the session.
    if shared_note.is_some() {
        unsure_of_shared(&session.id);
    }
    // A slash command such as `/compact` can rewrite what the session holds.
    let slash = crate::daemon::is_slash_command(&prompt);
    // The CLI says it is compacting only once it is up, and not every CLI
    // says it: a `/compact` turn counts as compacting from its start.
    let _compact_turn = is_compact_command(&prompt).then(|| {
        crate::daemon::note_compacting(&session.id, true);
        CompactingGuard(session.id.clone())
    });
    let prompt = match lessons_note {
        Some(note) => format!("{note}\n\n{prompt}"),
        None => prompt,
    };
    let prompt = match memory_note {
        Some(note) => format!("{note}\n\n{prompt}"),
        None => prompt,
    };
    // Second, so the live shared memory sits above a personal-memory note.
    let prompt = match shared_note {
        Some(note) => format!("{note}\n\n{prompt}"),
        None => prompt,
    };
    let prompt = if cfg.prompt_mode() {
        match crate::transcript::prior_recap_excluding(&session.id, &skip_rows) {
            Some(prior) => with_prior(&prior, &prompt),
            None => prompt,
        }
    } else {
        prompt
    };
    // Masked before it came here, but what was put around it since was not all.
    let prompt = crate::secrets::redact(&prompt).into_owned();
    if let Err(err) = crate::paths::create_cwd(&cwd) {
        eprintln!("[crew] cwd {}: {err:#}", cwd.display());
    }
    let launch = live_cli
        .then(|| {
            live_launch(
                &cfg,
                &roster,
                &instructions,
                place.isolated.as_ref(),
                turn_session.as_ref(),
                &cwd,
            )
        })
        .flatten();
    let live_cli = launch.is_some();
    let result = if let Some(launch) = launch.as_ref() {
        let can_move = || !own_only && crate::fallback::any_free(&cfg);
        live::run_turn(&session, launch, &prompt, generation, &mut turn, own_key.as_ref(), &can_move)
    } else {
        // A bot that moved off a CLI kept up between turns leaves no process.
        live::close(&session);
        let argv = cfg.turn_cmd_in(
            &prompt,
            turn_session.as_ref(),
            &roster,
            &instructions,
            place.isolated.as_ref(),
        );
        spawn_and_stream(&session, &argv, generation, &mut turn, &cwd, own_key.as_ref())
    };

    if is_stale(&session, generation) {
        crate::transcript::end_turn_gen(&session.id, Some(turn));
        return;
    }

    // Its CLI did not start, so it never got the message: the turn runs on the
    // next AI, or fails here. The bot's session is left as it was, and Crew's
    // own line is not read for a limit or a login below.
    if matches!(&result, Ok(o) if o.not_started) {
        let fell = (!own_only)
            .then(|| {
                run_on_fallback(
                    &session,
                    &cfg,
                    &roster,
                    &original_prompt,
                    generation,
                    &skip_rows,
                    &mut turn,
                    &cwd,
                    place.isolated.as_ref(),
                    Why::NotStarted,
                    false,
                )
            })
            .flatten();
        // A session made for this turn was never opened.
        if created_id.is_some() {
            if let Ok(mut inner) = session.inner.lock() {
                inner.session_id = None;
            }
        }
        if is_stale(&session, generation) {
            crate::transcript::end_turn_gen(&session.id, Some(turn));
            return;
        }
        let (failed, hold) = show_result(&session, generation, fell.map_or(result, say_balance));
        close_turn(&session, generation, turn, failed, hold);
        return;
    }

    // The CLI turned the turn away for its limit before saying anything. The
    // same turn runs on the next AI on the list; the bot's session, which
    // never got the message, is left as it was.
    let limit_hit = !own_only
        && matches!(&result, Ok(o) if !o.got_text
            && o.error.as_deref().is_some_and(crate::fallback::is_limit_error));
    // Signed out: the message waits for the login, or runs on the next AI.
    let auth_hit = !keyed
        && matches!(&result, Ok(o) if !o.got_text
            && o.error.as_deref().is_some_and(|e| crate::login::is_auth_error(&program, e)));
    // On a key it is the key the provider refused, not a login to redo: the
    // turn runs on the next AI, and this bot's key waits until its secret changes.
    let key_hit = keyed
        && !own_only
        && matches!(&result, Ok(o) if !o.got_text
            && o.error.as_deref().is_some_and(crate::fallback::is_key_error));
    if key_hit {
        crate::fallback::note_key_rejected(&slot);
        if let Some(fell) = run_on_fallback(
            &session,
            &cfg,
            &roster,
            &original_prompt,
            generation,
            &skip_rows,
            &mut turn,
            &cwd,
            place.isolated.as_ref(),
            Why::KeyRefused,
            false,
        ) {
            if created_id.is_some() {
                if let Ok(mut inner) = session.inner.lock() {
                    inner.session_id = None;
                }
            }
            if is_stale(&session, generation) {
                crate::transcript::end_turn_gen(&session.id, Some(turn));
                return;
            }
            let (failed, hold) = show_result(&session, generation, say_balance(fell));
            close_turn(&session, generation, turn, failed, hold);
            return;
        }
        if is_stale(&session, generation) {
            crate::transcript::end_turn_gen(&session.id, Some(turn));
            return;
        }
    }
    if auth_hit {
        let said = result.as_ref().ok().and_then(|o| o.error.clone()).unwrap_or_default();
        let cmd0 = crate::daemon::login_cmd(&cfg);
        // Asks the CLI, which takes a while: a stop can land meanwhile.
        let judged = crate::login::judge(&session.id, &program, &cmd0, &said);
        if is_stale(&session, generation) {
            crate::transcript::end_turn_gen(&session.id, Some(turn));
            return;
        }
        let again = match judged {
            crate::login::Refusal::SendAgain => Some(said.as_str()),
            crate::login::Refusal::Login { refused } => {
                crate::login::note_needed(&session.id, &program, &cmd0, cfg.display_name(), refused);
                None
            }
        };
        if !own_only && again.is_none() {
            if let Some(fell) = run_on_fallback(
                &session,
                &cfg,
                &roster,
                &original_prompt,
                generation,
                &skip_rows,
                &mut turn,
                &cwd,
                place.isolated.as_ref(),
                Why::LoggedOut,
                false,
            ) {
                if created_id.is_some() {
                    if let Ok(mut inner) = session.inner.lock() {
                        inner.session_id = None;
                    }
                }
                if is_stale(&session, generation) {
                    crate::transcript::end_turn_gen(&session.id, Some(turn));
                    return;
                }
                let (failed, hold) = show_result(&session, generation, say_balance(fell));
                close_turn(&session, generation, turn, failed, hold);
                return;
            }
        }
        if give_back_for_login(&session, generation, again) {
            return;
        }
        if is_stale(&session, generation) {
            crate::transcript::end_turn_gen(&session.id, Some(turn));
            return;
        }
    }
    // The server is busy, not the account: the same turn goes again after a
    // wait, a few times, before another AI is tried. Nothing is set aside.
    let busy_hit = !limit_hit
        && matches!(&result, Ok(o) if !o.got_text
            && o.error.as_deref().is_some_and(crate::fallback::is_overload_error));
    if busy_hit && !slash {
        let error = match &result {
            Ok(o) => o.error.clone().unwrap_or_default(),
            Err(_) => String::new(),
        };
        if give_back_busy(&session, generation, &error) {
            return;
        }
        if is_stale(&session, generation) {
            crate::transcript::end_turn_gen(&session.id, Some(turn));
            return;
        }
    }
    let mut on_fallback = false;
    let result = if limit_hit || (busy_hit && !own_only) {
        let why = if limit_hit {
            Why::Limit(note_limit_hit(&slot, &result))
        } else {
            Why::Busy
        };
        match run_on_fallback(
            &session,
            &cfg,
            &roster,
            &original_prompt,
            generation,
            &skip_rows,
            &mut turn,
            &cwd,
            place.isolated.as_ref(),
            why,
            limit_hit,
        ) {
            Some(fell) => {
                on_fallback = true;
                // A session made for this turn never heard it.
                if created_id.is_some() {
                    if let Ok(mut inner) = session.inner.lock() {
                        inner.session_id = None;
                    }
                }
                if is_stale(&session, generation) {
                    crate::transcript::end_turn_gen(&session.id, Some(turn));
                    return;
                }
                fell
            }
            None => result,
        }
    } else {
        result
    };
    // A balance that ran out is said as such, not as the CLI's "Internal error".
    let result = say_balance(result);
    if on_fallback {
        let (failed, hold) = show_result(&session, generation, result);
        close_turn(&session, generation, turn, failed, hold);
        return;
    }

    // A turn that errored and said nothing is the one the user should see failed.
    // A stop never gets here: it went stale above. The first-output watch goes
    // stale too, and marks its own failure.
    let failed;
    let mut hold_subagent = false;
    // A compact this turn, and nothing said after it: cut off, not finished.
    let mut cut_by_compact = false;
    match result {
        Ok(outcome) => {
            failed = outcome.error.is_some() && !outcome.got_text;
            cut_by_compact =
                outcome.compacted
                    && !slash
                    && outcome
                        .compact_at
                        .is_some_and(|at| !crate::transcript::said_since(&session.id, at));
            hold_subagent = outcome.subagents;
            let dead = session_is_dead(
                outcome.got_text,
                outcome.error.as_deref(),
                created_id.is_some(),
                turn_session
                    .as_ref()
                    .filter(|s| s.resume)
                    .map(|s| s.id.as_str()),
            );
            // The CLI could not open the session it resumed, so the message
            // goes again on a new one, as after a hung resume. A slash command
            // would reach a new session as plain text, so it fails instead.
            if dead && resume && !slash {
                // The retry ended this turn's rows and may have started the
                // next turn already, so nothing here touches them again.
                let error = outcome.error.as_deref().unwrap_or_default();
                if give_back_lost(&session, generation, error) {
                    return;
                }
                // A stop or the silence watch took the turn as the CLI ended,
                // and may have sent it again already: its rows are not ours.
                if is_stale(&session, generation) {
                    crate::transcript::end_turn_gen(&session.id, Some(turn));
                    return;
                }
            }
            // A sign-in error Crew does not know yet: crew.log keeps it, masked,
            // so its words can be added.
            if failed {
                if let Some(err) = outcome.error.as_deref() {
                    if !keyed && !crate::login::is_auth_error(&program, err) && crate::login::auth_suspect(err) {
                        eprintln!("[crew] auth? {program}: {}", crate::login::mask(err.trim()));
                    }
                }
            }
            // A transient error with nothing said goes once more before the
            // turn counts as failed. A slash command is not sent twice.
            if failed
                && !dead
                && !slash
                && outcome.error.as_deref().is_some_and(is_transient_error)
            {
                let error = outcome.error.as_deref().unwrap_or_default();
                if give_back_failed(&session, generation, error) {
                    return;
                }
                if is_stale(&session, generation) {
                    crate::transcript::end_turn_gen(&session.id, Some(turn));
                    return;
                }
            }
            // Used up by a turn that answered; one that failed leaves it for the
            // next. Codex may never name a thread, so a saved session is not the test.
            if recap.is_some() && outcome.got_text {
                clear_recap(&session.id);
            }
            // Its own CLI answered: the limit is over, and what it missed is told.
            if outcome.got_text && !dead {
                crate::fallback::clear_limited(&slot);
                if !keyed && outcome.error.is_none() {
                    crate::login::answered(&session.id, &program, login_mark);
                }
                crate::fallback::clear_told(&session.id);
                if missed_since.is_some() {
                    crate::fallback::clear_since(&session.id);
                }
            }
            // A compact may have folded the note that brought a newer memory,
            // leaving the one the session started with. The next turn tells
            // when it differs; an unchanged memory stays in the system prompt.
            if outcome.compacted || slash {
                let mut held = memory_seen;
                held.seen = held.start.clone();
                let _ = save_memory_seen(&session.id, &held);
                // A compact dropped what was saved before it; what the bot
                // saved after it is for the next turn.
                if !outcome.compacted {
                    memory_events().remove(&session.id);
                }
                memory_now.told(&session.id, Kind::Memory, Some(&held.seen));
            } else if outcome.got_text && !dead {
                let _ = save_memory_seen(&session.id, &memory_seen);
                settle_memory_events(&session.id, saved_by_bot.len());
                memory_now.told(&session.id, Kind::Memory, Some(&memory_seen.seen));
            }
            // A compact may have folded the notes that brought newer lessons:
            // the next turn tells them all.
            if outcome.compacted || slash {
                let mut held = lessons_seen;
                if held.seen != held.start {
                    held.seen = LESSONS_FOLDED.to_string();
                }
                let _ = save_lessons_seen(&session.id, &held);
                lessons_now.told(&session.id, Kind::Lessons, Some(&held.seen));
            } else if outcome.got_text && !dead {
                let _ = save_lessons_seen(&session.id, &lessons_seen);
                lessons_now.told(&session.id, Kind::Lessons, Some(&lessons_seen.seen));
            }
            // The tell this turn was on, unless a compact folded it. A slash
            // command did not carry the note, so the file stays for the next one.
            if outcome.compacted {
                note_compacted_tell(&session.id);
            } else if repeating_tell && outcome.got_text && !dead {
                clear_saved_tell(&session.id);
            }
            // The copy the session now holds, unless a compact may have folded it.
            if outcome.compacted || slash {
                unsure_of_shared(&session.id);
            } else if outcome.got_text && !dead {
                if let Some((live, now)) = &shared_live {
                    let seen = SharedSeen { note: live.text.clone(), ..now.clone() };
                    save_shared_seen(&session.id, &seen);
                    live.told(&session.id, Kind::Shared, Some(&live.text));
                }
            }
            if dead {
                if let Ok(mut inner) = session.inner.lock() {
                    inner.session_id = None;
                }
                clear_session(&session.id);
            } else if !cfg.prompt_mode() {
                if let Some(id) = outcome
                    .session_id
                    .as_deref()
                    .or(created_id.as_deref())
                    .or(turn_session.as_ref().map(|s| s.id.as_str()))
                {
                    if !id.is_empty()
                        && save_session_if_current(&session, generation, id, &cwd)
                        && live_cli
                    {
                        live::note_session(&session, generation, id);
                    }
                }
            }
            live::take_floor(&session, generation);
            show_outcome_error(&session, &outcome);
        }
        Err(err) => {
            failed = true;
            if created_id.is_some() {
                if let Ok(mut inner) = session.inner.lock() {
                    inner.session_id = None;
                }
            }
            live::take_floor(&session, generation);
            show_spawn_error(&session, &err);
        }
    }

    let carry = cut_by_compact.then(|| crate::daemon::turn_origin(&session.id));
    close_turn(&session, generation, turn, failed, hold_subagent);
    if let Some(before) = carry {
        crate::daemon::wake_after_compact(&session.id, before);
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The error a turn ended on: after its answer as a note of its own, or as
/// the answer when it said nothing.
fn show_outcome_error(session: &Arc<HeadlessSession>, outcome: &TurnOutcome) {
    let error = outcome
        .error
        .as_deref()
        .map(strip_tui_noise)
        .filter(|err| !err.is_empty());
    if let Some(err) = error {
        if outcome.crew_line {
            crate::daemon::note_turn_failed(&session.id, true);
            crate::transcript::push_system(&session.id, "crew", &err, None);
        } else if outcome.got_text {
            // After the answer, such as grok stopping the CI watch it
            // said it would report on. Silence read as still watching.
            let row = crate::transcript::push_system(&session.id, "crew", &err, None);
            if watch_ran_out(&err) {
                crate::daemon::wake_after_watch(&session.id, &outcome.watched, row.id);
            }
        } else {
            // Marked before the row seals, so the bot that asked hears it
            // failed rather than getting the error as its answer.
            crate::daemon::note_turn_failed(&session.id, true);
            crate::transcript::on_turn_error(&session.id, &err);
        }
    }
}

fn show_spawn_error(session: &Arc<HeadlessSession>, err: &anyhow::Error) {
    let msg = format!("{err:#}");
    let cleaned = strip_tui_noise(&msg);
    if !cleaned.is_empty() {
        crate::daemon::note_turn_failed(&session.id, true);
        crate::transcript::on_turn_error(&session.id, &cleaned);
    }
}

/// An error the API or the CLI may not hit again: a 5xx, 529 Overloaded, or
/// an internal error. A full disk, a missing session, or a limit is not.
pub(crate) fn is_transient_error(text: &str) -> bool {
    // A limit or a balance that ran out comes back as the same error: grok
    // words its 402 as an "Internal error".
    if crate::fallback::is_limit_error(text) {
        return false;
    }
    // A busy server passes; it has its own, longer retry.
    if crate::fallback::is_overload_error(text) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    const PHRASES: &[&str] = &[
        "internal error",
        "internal server error",
        "overloaded",
        "service unavailable",
        "bad gateway",
        "gateway timeout",
        "temporarily unavailable",
    ];
    if PHRASES.iter().any(|p| lower.contains(p)) {
        return true;
    }
    if !(lower.contains("error") || lower.contains("status") || lower.contains("http")) {
        return false;
    }
    let bytes = lower.as_bytes();
    (0..bytes.len().saturating_sub(2)).any(|i| {
        bytes[i] == b'5'
            && bytes[i + 1].is_ascii_digit()
            && bytes[i + 2].is_ascii_digit()
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && bytes.get(i + 3).is_none_or(|c| !c.is_ascii_alphanumeric())
    })
}

/// The turn failed for its CLI's sign-in: the prompt goes back to the front
/// and waits for the login. With `again`, the error of a CLI that is signed in
/// after all, it goes at once, on the same session. `false` when the turn is
/// no longer this one.
fn give_back_for_login(session: &Arc<HeadlessSession>, generation: u64, again: Option<&str>) -> bool {
    let pulled = {
        let Ok(mut inner) = session.inner.lock() else {
            return false;
        };
        if inner.generation != generation || inner.in_flight.is_none() {
            return false;
        }
        claim_turn(&mut inner)
    };
    drop(pulled.child);
    if let Some(flight) = pulled.unheard {
        match again {
            Some(error) => crate::daemon::retry_failed_turn(&session.id, flight, error),
            None => crate::daemon::wait_for_login(&session.id, flight),
        }
    }
    if pulled.live.is_some() {
        live::close(session);
    }
    crate::daemon::resume_if_signed_in(&session.id);
    true
}

/// The turn failed on a transient error with nothing said: the prompt goes
/// once more, at the front, on the same session. What waits on the turn
/// keeps waiting. `false` when that one retry is used up, or the turn is no
/// longer this one.
fn give_back_failed(session: &Arc<HeadlessSession>, generation: u64, error: &str) -> bool {
    let pulled = {
        let Ok(mut inner) = session.inner.lock() else {
            return false;
        };
        let Some(flight) = inner.in_flight.as_ref() else {
            return false;
        };
        if inner.generation != generation
            || !crate::daemon::claim_lost_retry(&session.id, &flight.msg_ids, &flight.text)
        {
            return false;
        }
        claim_turn(&mut inner)
    };
    eprintln!("[crew] {}: transient error, sending again: {}", session.id, crate::login::mask(error.trim()));
    drop(pulled.child);
    if let Some(flight) = pulled.unheard {
        crate::daemon::retry_failed_turn(&session.id, flight, error);
    }
    if pulled.live.is_some() {
        live::close(session);
    }
    crate::daemon::resend_unheard(&session.id);
    true
}

/// Waits before each send again of a turn the busy server turned away.
const BUSY_WAITS_SECS: [u64; 3] = [5, 15, 30];

/// The server was too busy and said nothing: after a wait, the prompt goes
/// again at the front on the same session, up to [`BUSY_WAITS_SECS`] times.
/// `false` when the tries are used up, or the turn is no longer this one.
fn give_back_busy(session: &Arc<HeadlessSession>, generation: u64, error: &str) -> bool {
    let Some(attempt) = ({
        let Ok(inner) = session.inner.lock() else {
            return false;
        };
        let Some(flight) = inner.in_flight.as_ref() else {
            return false;
        };
        if inner.generation != generation {
            return false;
        }
        crate::daemon::claim_busy_retry(&session.id, &flight.msg_ids, &flight.text, BUSY_WAITS_SECS.len())
    }) else {
        return false;
    };
    // The turn stays in flight while it waits; a stop makes it stale.
    let wait = BUSY_WAITS_SECS[attempt.min(BUSY_WAITS_SECS.len() - 1)];
    let until = Instant::now() + Duration::from_secs(wait);
    while Instant::now() < until {
        if is_stale(session, generation) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let pulled = {
        let Ok(mut inner) = session.inner.lock() else {
            return false;
        };
        if inner.generation != generation || inner.in_flight.is_none() {
            return false;
        }
        claim_turn(&mut inner)
    };
    eprintln!("[crew] {}: server busy, sending again: {}", session.id, crate::login::mask(error.trim()));
    drop(pulled.child);
    if let Some(flight) = pulled.unheard {
        crate::daemon::retry_failed_turn(&session.id, flight, error);
    }
    if pulled.live.is_some() {
        live::close(session);
    }
    crate::daemon::resend_unheard(&session.id);
    true
}

/// A turn another AI ran: its error shown, and whether it failed and waits on
/// a subagent. Nothing of the bot's own session is touched.
fn show_result(
    session: &Arc<HeadlessSession>,
    generation: u64,
    result: anyhow::Result<TurnOutcome>,
) -> (bool, bool) {
    // One that failed before it spoke lets a reply of the CLI's own finish.
    live::take_floor(session, generation);
    match result {
        Ok(outcome) => {
            show_outcome_error(session, &outcome);
            (outcome.error.is_some() && !outcome.got_text, outcome.subagents)
        }
        Err(err) => {
            show_spawn_error(session, &err);
            (true, false)
        }
    }
}

/// The turn was turned away for its limit: that CLI is set aside until its
/// reset, or for a while when none is said. A balance that ran out also shows
/// in the usage button, since no window says so.
fn note_limit_hit(program: &str, result: &anyhow::Result<TurnOutcome>) -> crate::fallback::Limit {
    let now = unix_now();
    let error = result.as_ref().ok().and_then(|o| o.error.as_deref());
    let keyed = crate::fallback::split_slot(program).1.is_some();
    // An API key has no plan window to read a reset from.
    let reset = error
        .and_then(|err| crate::fallback::reset_in_error(err, now))
        .or_else(|| {
            (!keyed)
                .then(|| crate::usage::full_until(program, now))
                .flatten()
        });
    if error.is_some_and(crate::fallback::is_balance_error) {
        if keyed {
            crate::fallback::note_key_no_balance(program);
            return crate::fallback::limited(program)
                .unwrap_or_else(|| crate::fallback::note_limited(program, None));
        }
        crate::usage::note_out_of_balance(program);
    }
    crate::fallback::note_limited(program, reset)
}

/// A turn that said nothing because the account's balance ran out: its error
/// becomes Crew's line that no AI could go on, in place of the CLI's own
/// ("Internal error: {…402…}"). Anything else is left as it was.
fn say_balance(result: anyhow::Result<TurnOutcome>) -> anyhow::Result<TurnOutcome> {
    match result {
        Ok(outcome)
            if !outcome.got_text
                && outcome.error.as_deref().is_some_and(crate::fallback::is_balance_error) =>
        {
            Ok(none_free(outcome.session_id))
        }
        other => other,
    }
}

/// The turn no AI could run: a failed turn whose error is Crew's line.
fn none_free(session_id: Option<String>) -> TurnOutcome {
    TurnOutcome {
        session_id,
        got_text: false,
        error: Some(crate::fallback::none_free_note(&crate::paths::locale()).to_string()),
        crew_line: true,
        not_started: false,
        compacted: false,
        compact_at: None,
        watched: Vec::new(),
        subagents: false,
    }
}

/// Why a turn runs on another AI: the bot's own CLI is out of its limit,
/// signed out, or did not start.
#[derive(Clone, Copy)]
enum Why {
    Limit(crate::fallback::Limit),
    /// The AI's server stayed busy through every retry; nothing is set aside.
    Busy,
    LoggedOut,
    /// The API key it ran on was refused.
    KeyRefused,
    /// Its CLI did not start in time. Nothing is set aside: it may start fine
    /// on the next turn.
    NotStarted,
}

/// Runs the turn on the AIs after the bot's own, in the list's order, until
/// one is not out of its limit. The chat is told when the move starts or goes
/// to another AI or key, not on every turn it goes on. None when the
/// list has no other AI to try, or none was free and the bot's own CLI may
/// still try (`say_none` false). When every one tried ran out, or none was
/// free after the bot's own CLI failed, the turn ends on Crew's line that no
/// AI could go on.
#[allow(clippy::too_many_arguments)]
fn run_on_fallback(
    session: &Arc<HeadlessSession>,
    cfg: &AgentConfig,
    roster: &[AgentConfig],
    prompt: &str,
    generation: u64,
    skip_rows: &[String],
    turn: &mut u64,
    cwd: &std::path::Path,
    isolated: Option<&crate::worktree::Isolated>,
    why: Why,
    say_none: bool,
) -> Option<anyhow::Result<TurnOutcome>> {
    let candidates = crate::fallback::candidates_for(cfg);
    if candidates.is_empty() {
        return None;
    }
    let locale = crate::paths::locale();
    let own = cfg.own_slot();
    let _theirs = OtherAiSaves::start(&session.id);
    // What the chat already knows from the turns before this one.
    let before = crate::fallback::told(&session.id);
    let mut from = own.clone();
    let mut why = why;
    let mut tried = false;
    for (cand, fb) in candidates {
        // What its limit is kept under: `claude`, or `claude#KEY` for an API key.
        let program = crate::fallback::slot_of(&cand, &fb);
        if crate::fallback::limited(&program).is_some() {
            continue;
        }
        let key = crate::fallback::key_env(&cand, &session.id);
        let note = match why {
            Why::Limit(limit) => crate::fallback::ran_on_note(&locale, &from, &program, limit),
            Why::LoggedOut => crate::fallback::logged_out_note(&locale, &from, &program),
            Why::Busy => crate::fallback::busy_note(&locale, &from, &program),
            Why::KeyRefused => crate::fallback::key_refused_note(&locale, &from, &program),
            Why::NotStarted => crate::fallback::not_started_note(&locale, &from, &program),
        };
        let news = before.as_deref() != Some(&crate::fallback::moved(&own, &program));
        let row = news.then(|| crate::transcript::push_system(&session.id, "crew", &note, None));
        crate::fallback::set_told(&session.id, &own, &program);
        // The bot's own session is told what it missed when it answers again,
        // from the message this turn answers on.
        let since = crate::transcript::earliest_ts(&session.id, skip_rows)
            .map(|ts| ts as i64)
            .or_else(|| row.as_ref().map(|r| r.ts as i64))
            .unwrap_or_else(|| (unix_now() * 1000) as i64);
        crate::fallback::mark_since(&session.id, since);
        let result = run_as(
            session,
            &fb,
            roster,
            prompt,
            generation,
            skip_rows,
            turn,
            cwd,
            isolated,
            key.as_ref(),
        );
        if is_stale(session, generation) {
            return Some(result);
        }
        let busy = matches!(&result, Ok(o) if !o.got_text
            && o.error.as_deref().is_some_and(crate::fallback::is_overload_error));
        // A key the provider refuses is skipped like a limit, until it changes.
        let refused = key.is_some()
            && matches!(&result, Ok(o) if !o.got_text
                && o.error.as_deref().is_some_and(crate::fallback::is_key_error));
        let hit = busy
            || refused
            || matches!(&result, Ok(o) if !o.got_text
                && o.error.as_deref().is_some_and(crate::fallback::is_limit_error));
        if !hit {
            if matches!(&result, Ok(o) if o.got_text) {
                crate::fallback::clear_limited(&program);
            }
            return Some(result);
        }
        // An AI ahead of the one the chat knows of, tried again and still
        // out: its line would be said again on every retry.
        if let (Some(_), Some(row)) = (&before, &row) {
            crate::transcript::remove_row(&session.id, &row.id);
        }
        why = if busy {
            Why::Busy
        } else if refused {
            crate::fallback::note_key_rejected(&program);
            Why::KeyRefused
        } else {
            Why::Limit(note_limit_hit(&program, &result))
        };
        tried = true;
        from = program;
    }
    // Every AI tried ran out too, or none was free when the bot's own CLI
    // already failed: the turn ends on the line that no AI could go on.
    (tried || say_none).then(|| Ok(none_free(None)))
}

/// One turn on `fb`, a copy of the bot with another AI's command: a fresh
/// process with the chat so far, and no session kept.
#[allow(clippy::too_many_arguments)]
fn run_as(
    session: &Arc<HeadlessSession>,
    fb: &AgentConfig,
    roster: &[AgentConfig],
    prompt: &str,
    generation: u64,
    skip_rows: &[String],
    turn: &mut u64,
    cwd: &std::path::Path,
    isolated: Option<&crate::worktree::Isolated>,
    key: Option<&(String, zeroize::Zeroizing<String>)>,
) -> anyhow::Result<TurnOutcome> {
    let memory_now = crate::memory::read(&session.id);
    let (memory, _) = memory_for_turn(false, None, memory_now.trim(), prompt);
    let mut text = prompt.to_string();
    if let Some(note) = shared_note_for_turn(prompt, fb, roster) {
        text = format!("{note}\n\n{text}");
    }
    if let Some(prior) = crate::transcript::prior_recap_excluding(&session.id, skip_rows) {
        text = with_prior(&prior, &text);
    }
    let instructions = with_lessons(&memory.start, &crate::feedback::block(&session.id));
    let text = crate::secrets::redact(&text);
    let argv = fb.turn_cmd_in(&text, None, roster, &instructions, isolated);
    spawn_and_stream(session, &argv, generation, turn, cwd, key)
}

/// The end every turn shares: its rows closed, the prompt let go, the bot
/// idle again and the next message started.
fn close_turn(
    session: &Arc<HeadlessSession>,
    generation: u64,
    turn: u64,
    failed: bool,
    hold_subagent: bool,
) {
    // The daemon goes down: the turn is cut off, not over.
    let Some(_ending) = crate::daemon::turn_ends(&session.id) else {
        return;
    };
    crate::transcript::end_turn_gen(&session.id, Some(turn));
    // A stop or the silence watch claimed this turn while the outcome was
    // being recorded. Pumping here would start the prompt just put back.
    if is_stale(session, generation) {
        return;
    }
    crate::daemon::forget_prompt(&session.id);
    // Before the idle frame goes out, so the window sees both in one look.
    crate::daemon::note_turn_failed(&session.id, failed);
    // While the child is still set: once it is gone the next turn can start
    // and take this turn's origin before `turn_ended` reads it. After the
    // failure is noted, so a failed turn reaches the teammate as one.
    crate::daemon::remote_turn_over(&session.id);
    // Also while the child is set: the next turn writes its own record when it
    // starts, and clearing after that would drop it.
    crate::daemon::headless_turn_over(&session.id);
    // The same goes for its asker, and what the user gave only for it.
    crate::daemon::wind_up_turn(&session.id);
    // A stop, or a message that cut in, came meanwhile: the bot is its now.
    if is_stale(session, generation) {
        return;
    }
    if let Ok(mut inner) = session.inner.lock() {
        inner.child = None;
        if inner.generation == generation {
            inner.in_flight = None;
        }
        live::settle(&mut inner, generation);
        // A subagent still out keeps the bot working. The report, which
        // arrives after this turn, is what lets it go idle.
        if !hold_subagent
            && inner.status != AgentStatus::Exited
            && inner.status != AgentStatus::Blocked
        {
            inner.status = AgentStatus::Idle;
        }
        inner.last_output = Instant::now();
        inner.seq += 1;
    }
    crate::daemon::emit_agent_frame(&session.id);
    crate::daemon::turn_ended(&session.id);
    crate::daemon::pump_inbox(&session.id);
}

/// How a turn of a bot whose CLI stays up between turns reaches it. None
/// when its command cannot start that way.
fn live_launch(
    cfg: &AgentConfig,
    roster: &[AgentConfig],
    memory: &str,
    isolated: Option<&crate::worktree::Isolated>,
    turn_session: Option<&TurnSession>,
    cwd: &Path,
) -> Option<live::Launch> {
    let session_id = turn_session.map(|s| s.id.clone());
    // A process started on a key is told apart from one on the login, and from
    // one on another value of the same secret: a changed key starts a new one.
    let key = crate::fallback::key_stamp(cfg.key_name());
    if cfg.binary_name() == "claude" {
        return Some(live::Launch {
            proto: live::Proto::Claude,
            argv: cfg.live_cmd_in(turn_session, roster, memory, isolated),
            started: live::Started {
                argv: cfg.live_cmd_in(None, roster, memory, isolated),
                cwd: cwd.to_path_buf(),
                session_id,
                setup: String::new(),
                key: key.clone(),
            },
            acp: None,
            codex: None,
        });
    }
    if cfg.binary_name() == "codex" {
        let codex = cfg.codex_launch(roster, memory, isolated)?;
        // Model, effort, approval, sandbox and the instructions are not on
        // the argv. A change to any of them starts a new process once idle.
        let setup = format!(
            "{:?}\0{:?}\0{:?}\0{:?}\0{}",
            codex.model, codex.effort, codex.approval, codex.sandbox, codex.rules
        );
        return Some(live::Launch {
            proto: live::Proto::Codex,
            argv: codex.argv.clone(),
            started: live::Started {
                argv: codex.argv,
                cwd: cwd.to_path_buf(),
                session_id,
                setup,
                key: key.clone(),
            },
            acp: None,
            codex: Some(live::CodexSetup {
                rules: codex.rules,
                model: codex.model,
                effort: codex.effort,
                approval: codex.approval,
                sandbox: codex.sandbox,
                load: turn_session.filter(|s| s.resume).map(|s| s.id.clone()),
            }),
        });
    }
    let acp = cfg.acp_launch(roster, memory, isolated)?;
    // grok keeps the rules a session was opened with, so new ones need no
    // new process. agy takes them, and its model and effort, per session.
    let setup = match acp.cli {
        crate::config::AcpCli::Grok => String::new(),
        crate::config::AcpCli::Agy => {
            format!("{:?}\0{:?}\0{}", acp.model, acp.effort, acp.rules)
        }
    };
    Some(live::Launch {
        proto: live::Proto::Acp(acp.cli),
        argv: acp.argv.clone(),
        started: live::Started {
            argv: acp.argv,
            cwd: cwd.to_path_buf(),
            session_id,
            setup,
            key,
        },
        acp: Some(live::AcpSetup {
            rules: acp.rules,
            model: acp.model,
            effort: acp.effort,
            load: turn_session.filter(|s| s.resume).map(|s| s.id.clone()),
        }),
        codex: None,
    })
}

/// True when this turn was stopped. The first line that still belongs to it
/// marks the prompt heard, so a later stop leaves it sent.
fn note_stdout(session: &HeadlessSession, generation: u64, line: &str) -> bool {
    let Ok(mut inner) = session.inner.lock() else {
        return true;
    };
    if inner.generation != generation {
        return true;
    }
    if let Some(flight) = inner.in_flight.as_mut() {
        flight.got_output = true;
        flight.worked |= !is_preamble_line(line);
    }
    false
}

/// A stdout line that says nothing of the prompt having been taken: an error
/// the CLI ended on before any turn ran. Claude, resuming a session it cannot
/// find, prints only a `result` with `is_error` and `num_turns: 0`, whether it
/// is started per message or kept up, and the prompt had not been read.
fn is_preamble_line(line: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
        return false;
    };
    match v.get("type").and_then(Value::as_str) {
        Some("error") => true,
        Some("result") => {
            v.get("is_error").and_then(Value::as_bool) == Some(true)
                && v.get("num_turns").and_then(Value::as_u64).unwrap_or(0) == 0
        }
        _ => false,
    }
}

/// The turn was stopped (or its bot reset or removed) since it began.
fn is_stale(session: &HeadlessSession, generation: u64) -> bool {
    session
        .inner
        .lock()
        .map(|i| i.generation != generation)
        .unwrap_or(true)
}

/// A turn that died without a reply left no CLI conversation behind, so its id
/// must not be reused: resuming would point at a session the CLI never wrote.
/// Every CLI words a missing session differently ("No conversation found with
/// session ID", "no rollout found for thread id", "Session ... not found
/// locally"), but all of them quote the id, so look for that instead.
fn session_is_dead(
    got_text: bool,
    error: Option<&str>,
    fresh_id: bool,
    resumed_id: Option<&str>,
) -> bool {
    match error {
        Some(err) if !got_text => {
            fresh_id || resumed_id.map(|id| err.contains(id)).unwrap_or(false)
        }
        _ => false,
    }
}

/// The CLI process for `argv`, stdout and stderr piped. The caller sets stdin.
fn cli_command(session: &HeadlessSession, argv: &[String], cwd: &Path) -> Command {
    let argv = &crate::config::prompt_off_command_line(&session.id, argv);
    let (program, lead) = paths::cli_launch(&argv[0]);
    let mut cmd = Command::new(program.as_os_str());
    cmd.args(&lead);
    for arg in argv.iter().skip(1) {
        cmd.arg(arg);
    }
    cmd.current_dir(cwd);
    cmd.env("PATH", paths::enriched_path());
    cmd.env("CREW_AGENT_ID", &session.id);
    cmd.env("CREW_HOME", paths::home_dir());
    // grok reads ~/.claude/CLAUDE.md, the user's own Claude Code setup, and goes
    // looking for its `@file` imports in the bot's folder before every answer.
    cmd.env("GROK_CLAUDE_AGENTS_ENABLED", "false");
    cmd.env("TERM", "dumb");
    cmd.env("NO_COLOR", "1");
    // Each worktree builds into its own target. A private directory is set
    // only while `target` is still a symlink into the old shared cache.
    if let Some(dir) = crate::worktree::cargo_target_for_cwd(cwd) {
        cmd.env("CARGO_TARGET_DIR", dir);
    }
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    // Its own group, so a stop reaches all of it (see `kill_all`).
    crate::sys::proc::lead_own_group(&mut cmd);
    cmd
}

struct TurnOutcome {
    session_id: Option<String>,
    got_text: bool,
    error: Option<String>,
    /// The error is Crew's own line, shown as one rather than as the answer.
    crew_line: bool,
    /// The CLI did not start in time. It was never given the prompt, so the
    /// turn can run elsewhere without running twice.
    not_started: bool,
    /// The CLI compacted the session during this turn.
    compacted: bool,
    /// When that compact finished, in ms, if the CLI said so.
    compact_at: Option<u64>,
    /// What the CLI still ran after its reply when it exited.
    watched: Vec<String>,
    /// A grok subagent this turn started has not reported yet. The bot stays
    /// working, and goes idle when that report arrives. A background task does
    /// not: the process staying up is not work. Claude kept up between turns
    /// takes the next prompt while its subagents run, so they do not count.
    subagents: bool,
}

/// `key` is an API key's variable and value for this one process: only the
/// CLI gets it (see docs/design/secrets.md).
fn spawn_and_stream(
    session: &Arc<HeadlessSession>,
    argv: &[String],
    generation: u64,
    turn: &mut u64,
    cwd: &std::path::Path,
    key: Option<&(String, zeroize::Zeroizing<String>)>,
) -> anyhow::Result<TurnOutcome> {
    if argv.is_empty() {
        anyhow::bail!("empty command");
    }
    // The kept-up CLI may be speaking for itself while another AI takes this
    // prompt (`run_as`).
    if !live::take_floor(session, generation) {
        anyhow::bail!("turn cancelled");
    }
    // On Windows a long or multi-line prompt cannot ride on the command line.
    let (turn_argv, input) = crate::config::prompt_off_argv(&session.id, argv, cfg!(windows));
    let mut cmd = cli_command(session, &turn_argv, cwd);
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() });
    if let Some((var, value)) = key {
        cmd.env(var, value.as_str());
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("spawn {} ({})", session.id, argv.first().map_or("", |a| a.as_str())))?;
    // From a thread: a prompt past the pipe's size would block until the CLI reads it.
    if let (Some(text), Some(mut pipe)) = (input, child.stdin.take()) {
        std::thread::spawn(move || {
            use std::io::Write;
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    crate::caller::note_bot(child.id(), &session.id);
    // After the bot's own job, so this one nests in it.
    if !crate::sys::proc::adopt_group(child.id()) {
        eprintln!("[crew] {}: the CLI could not be put in a job of its own; a stop ends it alone", session.id);
    }
    let _compacting = CompactingGuard(session.id.clone());
    let stdout = child.stdout.take().context("take stdout")?;
    let stderr = child.stderr.take();
    let cancelled = {
        let mut inner = session.inner.lock().expect("headless inner");
        if inner.generation != generation {
            Some(child)
        } else {
            inner.child = Some(child);
            None
        }
    };
    // Outside the lock: the CLI gets a moment to close.
    if let Some(mut child) = cancelled {
        kill_all(&mut child);
        anyhow::bail!("turn cancelled");
    }

    let stderr_handle = stderr.map(|err| {
        std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = BufReader::new(err).read_to_string(&mut buf);
            buf
        })
    });

    // This turn's command, not the session's first one: a bot changes CLI in place.
    let cli = CliKind::from_program(&argv[0]);
    arm_first_output_watch(Arc::clone(session), generation, cli);
    let mut state = ParseState { on_key: key.is_some(), ..ParseState::default() };
    // Grok names a child session folder with `current_dir()`, which resolves
    // symlinks. A spawn that omits `cwd` lives next to the parent session.
    state.grok_cwd = cwd.canon()
        .unwrap_or_else(|_| cwd.to_path_buf())
        .display()
        .to_string();
    // The same process keeps the parent's grok session across turns. A child
    // session id must not be adopted just because it speaks first this turn.
    if let Ok(inner) = session.inner.lock() {
        state.session_id = inner.session_id.clone();
    }
    // Codex leaves its compacts out of the stream; its rollout has them. A
    // resumed thread is opened now, before codex can compact it this turn.
    let mut rollout = None;
    if cli == CliKind::Codex {
        note_codex_compacts(&mut rollout, &mut state);
    }
    let mut plain = String::new();
    let mut sealed = false;
    // Grok answered and is up only for background work. Its reply is closed,
    // and what it says next is a new reply, once that work is done.
    let mut grok_watching = false;
    let lines = read_lines(stdout);
    loop {
        let line = match lines.recv_timeout(GROK_REPLY_SETTLE) {
            Ok(Ok(l)) => l,
            Ok(Err(err)) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Ok(Err(err)) => return Err(err.into()),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            // Grok has no event for this: a model response closed with no tool
            // call after it, and background work still keeps the process up.
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if cli == CliKind::Grok
                    && !sealed
                    && !grok_watching
                    && state.grok_after_usage
                    && !state.background.is_empty()
                    && !is_stale(session, generation)
                {
                    settle_grok_reply(session, &mut state);
                    if state.got_text {
                        // The watch first: the reply wakes the bot that asked,
                        // and that prompt says what this bot is still running.
                        show_watch(session, generation, watch_list(&state));
                        end_turn_early(session, generation, *turn, None, true);
                        grok_watching = true;
                    }
                }
                continue;
            }
        };
        // Keep draining so the CLI never blocks on a full pipe while it exits.
        // A stopped CLI's last lines are still in the pipe: read now, they land
        // under the user's stop or in the next turn's reply. The first line
        // that still belongs to this turn marks the prompt heard.
        // A sealed grok turn still reads child results into the side chat.
        // That does not add to the parent's reply or take back what it said.
        if note_stdout(session, generation, &line) {
            continue;
        }
        if sealed {
            match cli {
                CliKind::Grok => {
                    note_sealed_grok_child(session, &mut state, &line);
                    show_watch(session, generation, watch_list(&state));
                    // The reply stays sealed. Work that finished after it is
                    // not a reason to look busy until the process exits.
                    release_sealed_if_idle(session, generation, &state);
                }
                // Claude keeps the process up past `result` while a task it put in
                // the background runs, and answers again when the task ends. Its
                // `init` opens that reply, which then reads like any other.
                CliKind::Claude => match serde_json::from_str::<Value>(line.trim()) {
                    Ok(v) if is_claude_turn_start(&v) => {
                        *turn = reopen_turn(session, generation);
                        state.start_reply();
                        sealed = false;
                        show_watch(session, generation, Vec::new());
                    }
                    Ok(v) => {
                        note_claude_background(&v, &mut state);
                        for note in claude_subagent_notes(&v, &mut state) {
                            push_subagent_note(&session.id, &note);
                        }
                        show_watch(session, generation, watch_list(&state));
                        release_sealed_if_idle(session, generation, &state);
                    }
                    Err(_) => {}
                },
                _ => {}
            }
            if sealed {
                continue;
            }
        }
        // Before this line's text: codex wrote the compact before it went on.
        if cli == CliKind::Codex {
            note_codex_compacts(&mut rollout, &mut state);
        }
        show_compacts(session, &mut state);
        let mut turn_end = false;
        // grok/claude/codex stream every reply as JSON, so a bare line there is
        // CLI chatter and must never become the answer. A text CLI's stdout is
        // the reply, so a line that starts with `{` or `[` stays.
        if cli == CliKind::Grok {
            if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
                note_grok_background(&v, &mut state);
                let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
                state.grok_after_usage =
                    ty == "usage" || (ty == "available_commands" && state.grok_after_usage);
                if grok_watching {
                    if !matches!(
                        ty,
                        "thought" | "text" | "tool_call" | "plan" | "end" | "error"
                    ) {
                        // A task ending, or grok's own bookkeeping: still watching.
                        show_watch(session, generation, watch_list(&state));
                        continue;
                    }
                    grok_watching = false;
                    show_watch(session, generation, Vec::new());
                    if ty != "end" && ty != "error" {
                        *turn = reopen_turn(session, generation);
                        state.start_reply();
                    }
                }
            }
            if apply_grok_stdout(session, &mut state, &line).is_some() {
                if let Ok(mut inner) = session.inner.lock() {
                    inner.last_output = Instant::now();
                    inner.seq += 1;
                }
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                turn_end = is_turn_end(cli, &v);
                if let Some(err) = json_error(&v) {
                    state.error = Some(err);
                }
            }
        } else {
            turn_end = stream_line(session, cli, &line, &mut state, &mut plain);
        }
        show_compacts(session, &mut state);
        if let Some(id) = state.session_id.as_ref() {
            if let Ok(mut inner) = session.inner.lock() {
                inner.session_id = Some(id.clone());
            }
        }
        // Without text the exit path still has an error to post, so wait for it.
        if turn_end && state.got_text {
            // `background` is the task list the header names. A subagent still
            // running is work too, and sealing the answer must not look idle.
            // A process that has only not exited yet does not count: a CLI
            // that stays up between turns is idle once this work is done.
            let running = turn_still_busy(&state);
            // Before the reply wakes the bot that asked, as above.
            if !state.background.is_empty() && cli == CliKind::Claude {
                show_watch(session, generation, watch_list(&state));
            }
            end_turn_early(session, generation, *turn, None, running);
            sealed = true;
        }
    }
    let watched = session
        .inner
        .lock()
        .map(|inner| inner.watch.iter().map(|w| w.what.clone()).collect())
        .unwrap_or_default();
    // The CLI is gone, and what it ran with it.
    show_watch(session, generation, Vec::new());
    crate::transcript::end_subagents(&session.id);

    if cli == CliKind::Grok {
        settle_grok_reply(session, &mut state);
    }
    // A compact after the last line, such as one past the reply.
    if cli == CliKind::Codex {
        note_codex_compacts(&mut rollout, &mut state);
        show_compacts(session, &mut state);
    }

    let status = {
        let mut inner = session.inner.lock().expect("headless inner");
        // A stop took this turn's child. One there now is the next turn's, and
        // waiting on it here would hold the bot until that turn is over.
        if inner.generation != generation {
            None
        } else {
            inner.child.as_mut().and_then(|child| child.wait().ok())
        }
    };
    let stderr_text = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    if !state.got_text && !plain.is_empty() {
        let cleaned = strip_tui_noise(&plain);
        if !cleaned.is_empty() {
            crate::transcript::on_assistant_delta(&session.id, &cleaned);
            state.got_text = true;
        }
    }

    let mut error = state.error.take();
    if !state.got_text {
        let code = status.and_then(|s| s.code()).unwrap_or(1);
        if code != 0 {
            let tail = strip_tui_noise(&stderr_text);
            let msg = if tail.is_empty() {
                format!("CLI exited with status {code}")
            } else {
                tail
            };
            error = Some(error.unwrap_or(msg));
        }
    } else if status.is_some_and(|s| s.success()) {
        // It answered and exited well: an error it got past is not news.
        error = None;
    }

    Ok(TurnOutcome {
        session_id: state.session_id,
        got_text: state.got_text,
        error,
        crew_line: false,
        not_started: false,
        compacted: state.compacted,
        compact_at: state.compact_at,
        watched,
        subagents: false,
    })
}

/// Tool cards, side-chat notes, and reply text for one stdout line of a CLI
/// other than grok. True on the line that ends the CLI's turn.
fn stream_line(
    session: &HeadlessSession,
    cli: CliKind,
    line: &str,
    state: &mut ParseState,
    plain: &mut String,
) -> bool {
    let mut turn_end = false;
    if cli != CliKind::Other {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) {
            note_subagent_save(&session.id, cli, &v, state);
            for card in crate::tool_card::from_events(&v) {
                if cli == CliKind::Claude && is_subagent_call(&v, &card.name) {
                    continue;
                }
                crate::transcript::push_tool(
                    &session.id,
                    card.id.as_deref(),
                    &card.name,
                    &card.detail,
                );
            }
            if cli == CliKind::Claude {
                note_claude_background(&v, state);
                // A turn on an API key says nothing of the login's plan.
                if !state.on_key {
                    crate::usage::note_claude_event(&v);
                }
                for note in claude_subagent_notes(&v, state) {
                    push_subagent_note(&session.id, &note);
                }
            }
            turn_end = is_turn_end(cli, &v);
        }
    }
    let chunk = ingest_line(cli, line, state);
    apply_retract(session, state);
    if let Some(chunk) = chunk {
        feed_text(cli, session, &chunk, state.codex_new_message);
        if let Ok(mut inner) = session.inner.lock() {
            inner.last_output = Instant::now();
            inner.seq += 1;
        }
    } else if let Some(line) = other_reply_line(cli, line) {
        if !plain.is_empty() {
            plain.push('\n');
        }
        plain.push_str(line);
    }
    turn_end
}

/// grok's exit after its wait on background work ran out, such as `the wait for
/// background work ran out after 3600 s and exit stopped 1 background task (t-1).`
fn watch_ran_out(err: &str) -> bool {
    err.contains("wait for background work ran out")
}

/// How long grok stays quiet after a model response before the reply counts
/// as over. Its tool calls follow that response's `usage` line at once.
const GROK_REPLY_SETTLE: Duration = Duration::from_secs(3);

/// The CLI's stdout, a line at a time, so the reader can also notice silence.
fn read_lines(
    stdout: std::process::ChildStdout,
) -> std::sync::mpsc::Receiver<std::io::Result<String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if tx.send(line).is_err() {
                return;
            }
        }
    });
    rx
}

/// Show the parent text and tool cards grok's spawns were holding back.
fn settle_grok_reply(session: &HeadlessSession, state: &mut ParseState) {
    release_held_reply(state);
    if let Some(chunk) = state.parent_release.take() {
        feed_text(CliKind::Grok, session, &chunk, false);
        state.got_text = true;
    }
    flush_held_tools(session, state);
}

/// `/compact`, with or without what to keep.
fn is_compact_command(prompt: &str) -> bool {
    prompt.split_whitespace().next() == Some("/compact")
}

/// Tells the chat when the CLI starts or stops compacting. It is a passing
/// balloon, not a line in the transcript.
fn show_compacts(session: &HeadlessSession, state: &mut ParseState) {
    if state.compacting != state.compacting_shown {
        state.compacting_shown = state.compacting;
        crate::daemon::note_compacting(&session.id, state.compacting);
    }
    let folded = state.compacted.then(|| state.compact_at.unwrap_or(0));
    if folded != state.folded_noted {
        state.folded_noted = folded;
        notes_folded(&session.id);
    }
}

/// Takes the compacting balloon down when a turn's reading ends, however it
/// ends: done, failed, stopped or cut off.
pub(crate) struct CompactingGuard(pub(crate) String);

impl Drop for CompactingGuard {
    fn drop(&mut self) {
        crate::daemon::note_compacting(&self.0, false);
    }
}

/// A compact finished: notes the session was given may be gone.
fn compact_done(state: &mut ParseState) {
    state.compacting = false;
    state.compacted = true;
    state.compact_at = Some(now_ms());
}

/// The thread is known once codex names it, or from the start on a resume.
fn note_codex_compacts(
    rollout: &mut Option<crate::codex_rollout::Rollout>,
    state: &mut ParseState,
) {
    let Some(thread) = state.session_id.as_deref() else {
        return;
    };
    if rollout.as_ref().map_or(true, |r| r.thread() != thread) {
        *rollout = Some(crate::codex_rollout::Rollout::new(thread));
    }
    // The rollout tells only once codex is done, so `exec` shows no balloon.
    if !state.compacted && rollout.as_mut().is_some_and(|r| r.compactions() > 0) {
        compact_done(state);
    }
}

/// Each CLI's own "turn over" event. The process outlives it by about a second
/// (session save, MCP shutdown), and the chat should not wait for that. Claude
/// outlives it for as long as a task it put in the background runs.
fn is_turn_end(cli: CliKind, v: &Value) -> bool {
    let ty = v.get("type").and_then(Value::as_str);
    match cli {
        CliKind::Grok => ty == Some("end"),
        CliKind::Claude => ty == Some("result"),
        CliKind::Codex => ty == Some("turn.completed"),
        CliKind::Other => false,
    }
}

/// True while a task or a subagent from this turn is still running.
/// A process that has only not exited yet does not count.
fn turn_still_busy(state: &ParseState) -> bool {
    !state.background.is_empty()
        || !state.open_subagents.is_empty()
        || !state.background_calls.is_empty()
        || !state.claude_waiting.is_empty()
}

/// Seal the reply and show the agent idle before the CLI exits. `inner.child`
/// stays set until exit, so a send in that gap still queues instead of resuming
/// a session the CLI is still writing; run_turn pumps the inbox after exit.
/// With work still running the agent stays working: the CLI is not done, and
/// a send waits for it. That work is a background task or a subagent, not the
/// process merely still being alive.
///
/// What waited on the answer goes now, not at exit: a background task can
/// keep the CLI up for minutes, and the tells this turn ran sat that long.
/// The work that held a sealed reply open has finished. The reply stays
/// sealed. Only a process that has not exited yet does not count.
fn release_sealed_if_idle(session: &HeadlessSession, generation: u64, state: &ParseState) {
    if turn_still_busy(state) {
        return;
    }
    let changed = {
        let Ok(mut inner) = session.inner.lock() else {
            return;
        };
        // A live turn still open is the one to end it, or the list would
        // say idle while sends wait for that turn.
        if inner.generation != generation
            || inner.status != AgentStatus::Working
            || inner.live_turn
        {
            return;
        }
        inner.status = AgentStatus::Idle;
        inner.seq += 1;
        true
    };
    if changed {
        crate::daemon::emit_agent_frame(&session.id);
    }
}

fn end_turn_early(session: &HeadlessSession, generation: u64, turn: u64, own: Option<u64>, background: bool) {
    let Some(_ending) = crate::daemon::turn_ends(&session.id) else {
        return;
    };
    crate::transcript::end_turn_gen(&session.id, Some(turn));
    let blocked = {
        let Ok(mut inner) = session.inner.lock() else {
            return;
        };
        if inner.generation != generation {
            return;
        }
        if inner.status == AgentStatus::Working && !background {
            inner.status = AgentStatus::Idle;
            // With the idle frame, or it reads as done for a moment.
            let running = live::running(&inner);
            if !running.is_empty() {
                inner.watch = running;
            }
        }
        inner.seq += 1;
        inner.status == AgentStatus::Blocked
    };
    crate::daemon::emit_agent_frame(&session.id);
    // A reply waiting on the user's approval is not the answer yet.
    if !blocked {
        crate::daemon::turn_answered(&session.id, own);
    }
}

/// The CLI started a reply nobody sent a prompt for. It is a turn of its own:
/// a new row, and the agent working until it ends.
fn reopen_turn(session: &HeadlessSession, generation: u64) -> u64 {
    let turn = crate::transcript::begin_turn(&session.id);
    if let Ok(mut inner) = session.inner.lock() {
        if inner.generation == generation && inner.status == AgentStatus::Idle {
            inner.status = AgentStatus::Working;
        }
        inner.last_output = Instant::now();
        inner.seq += 1;
    }
    crate::daemon::turn_reopened(&session.id);
    crate::daemon::emit_agent_frame(&session.id);
    turn
}

/// Claude's `init`, which starts each reply, including one it starts itself.
fn is_claude_turn_start(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str) == Some("system")
        && v.get("subtype").and_then(Value::as_str) == Some("init")
}

/// Claude lists the tasks still running in the background on every change.
fn note_claude_background(v: &Value, state: &mut ParseState) {
    if let Some(next) = claude_background(v) {
        keep_background(&mut state.background, next);
    }
}

/// The task list in Claude's `background_tasks_changed`, as (id, description).
fn claude_background(v: &Value) -> Option<Vec<(String, String)>> {
    if v.get("type").and_then(Value::as_str) != Some("system")
        || v.get("subtype").and_then(Value::as_str) != Some("background_tasks_changed")
    {
        return None;
    }
    let tasks = v.get("tasks").and_then(Value::as_array);
    let next = tasks
        .into_iter()
        .flatten()
        .map(|task| {
            let key = task
                .get("task_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let what = task
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default();
            (key, what.to_string())
        })
        .collect();
    Some(next)
}

/// Replace the running list, keeping when each task that stays started.
fn keep_background(background: &mut Vec<(String, Watch)>, next: Vec<(String, String)>) {
    let now = now_ms();
    let kept = next
        .into_iter()
        .map(|(key, what)| {
            let since = background
                .iter()
                .find(|(k, _)| *k == key)
                .map_or(now, |(_, w)| w.since);
            (key, Watch { what, since })
        })
        .collect();
    *background = kept;
}

/// The background tasks grok starts and finishes, from its tool calls.
/// `monitor` and a shell moved to the background both complete their call
/// when they start; the same call gets its result again when the task ends.
fn note_grok_background(v: &Value, state: &mut ParseState) {
    let ty = v.get("type").and_then(Value::as_str);
    let Some(call) = v.get("toolCallId").and_then(Value::as_str) else {
        return;
    };
    if ty == Some("tool_call") {
        let input = v.get("rawInput");
        let what = input
            .and_then(|i| i.get("description"))
            .or_else(|| input.and_then(|i| i.get("command")))
            .and_then(Value::as_str)
            .unwrap_or_default();
        state.grok_calls.insert(call.to_string(), what.to_string());
        return;
    }
    if ty != Some("tool_call_update") {
        return;
    }
    let Some(output) = v.get("rawOutput").filter(|o| !o.is_null()) else {
        return;
    };
    let kind = output.get("type").and_then(Value::as_str);
    if matches!(kind, Some("Monitor" | "BackgroundTaskStarted")) {
        if !state.background.iter().any(|(k, _)| k == call) {
            let what = state.grok_calls.get(call).cloned().unwrap_or_default();
            state.background.push((
                call.to_string(),
                Watch {
                    what,
                    since: now_ms(),
                },
            ));
        }
    } else {
        state.background.retain(|(k, _)| k != call);
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Show what the CLI still runs after its reply, or clear it with an empty list.
fn show_watch(session: &HeadlessSession, generation: u64, watch: Vec<Watch>) {
    let changed = {
        let Ok(mut inner) = session.inner.lock() else {
            return;
        };
        if inner.generation != generation || inner.watch == watch {
            return;
        }
        inner.watch = watch;
        inner.seq += 1;
        true
    };
    if changed {
        crate::daemon::emit_agent_frame(&session.id);
        // A bot that asked for this work waits while it runs.
        crate::daemon::sync_waiting();
    }
}

fn watch_list(state: &ParseState) -> Vec<Watch> {
    state.background.iter().map(|(_, w)| w.clone()).collect()
}

fn feed_text(cli: CliKind, session: &HeadlessSession, chunk: &str, new_message: bool) {
    match cli {
        CliKind::Codex => crate::transcript::set_codex_message(&session.id, chunk, new_message),
        _ => crate::transcript::on_assistant_delta(&session.id, chunk),
    }
}

/// A line that arrives after grok's `end`. Child results still become side
/// notes. Parent speech stays sealed, including any release this line would
/// have appended.
fn note_sealed_grok_child(session: &HeadlessSession, state: &mut ParseState, line: &str) {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
        return;
    };
    // A completion after `end` still has to drop the call, or the sealed
    // reply stays working until the process exits.
    note_grok_background(&v, state);
    for note in grok_subagent_notes(&v, state) {
        push_subagent_note(&session.id, &note);
    }
    note_subagent_call(&v, state);
    state.parent_release = None;
}

/// Cards, side-chat notes, and reply text for one grok stdout line.
/// Tool cards wait until this line has updated the call sets, then flush.
fn apply_grok_stdout(session: &HeadlessSession, state: &mut ParseState, line: &str) -> Option<String> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(line.trim()) {
        note_subagent_save(&session.id, CliKind::Grok, &v, state);
        for card in crate::tool_card::from_events(&v) {
            // The side chat is the spawn. A child's own tools stay in
            // its grok session, not in the parent's tool run.
            if hide_grok_tool(&card, &v, state) {
                continue;
            }
            if hold_grok_tool(&card, state) {
                state.held_tools.push(HeldTool {
                    id: card.id.clone().unwrap_or_default(),
                    name: card.name.clone(),
                    detail: card.detail.clone(),
                });
                continue;
            }
            crate::transcript::push_tool(
                &session.id,
                card.id.as_deref(),
                &card.name,
                &card.detail,
            );
        }
        for note in grok_subagent_notes(&v, state) {
            push_subagent_note(&session.id, &note);
        }
        for note in agy_subagent_notes(&v, state) {
            push_subagent_note(&session.id, &note);
        }
        remember_grok_tool_owner(&v, state);
    }
    let chunk = ingest_line(CliKind::Grok, line, state);
    apply_retract(session, state);
    if let Some(text) = chunk.as_deref() {
        feed_text(CliKind::Grok, session, text, false);
    }
    flush_held_tools(session, state);
    chunk
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CliKind {
    Grok,
    Claude,
    Codex,
    Other,
}

impl CliKind {
    fn from_program(raw: &str) -> Self {
        let name = crate::paths::program_stem(raw);
        match name.as_str() {
            "grok" => Self::Grok,
            "claude" => Self::Claude,
            "codex" => Self::Codex,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Default)]
struct ParseState {
    /// The turn runs on an API key, not the CLI's login.
    on_key: bool,
    session_id: Option<String>,
    used_deltas: bool,
    got_text: bool,
    error: Option<String>,
    last_codex_item: Option<String>,
    last_codex_text: Option<String>,
    /// The last Codex text was a message of its own, not an update to the one
    /// before it (`transcript::set_codex_message`).
    codex_new_message: bool,
    tool_after_text: bool,
    /// The CLI closed this reply (`turn_completed`) and then kept talking.
    /// The next text is another reply and needs the blank line a new balloon
    /// starts with. The process is still this turn, so the row stays open.
    reply_break: bool,
    /// Auto-compact starts this turn's stream over. Text after it is held
    /// while it still matches what the user already saw.
    compact_replay: bool,
    /// The session was compacted this turn, so notes it was given may be gone.
    compacted: bool,
    /// The CLI is compacting the session right now: the chat shows a passing
    /// balloon for it (`daemon::note_compacting`), nothing in the transcript.
    compacting: bool,
    /// What the chat was last told of `compacting`.
    compacting_shown: bool,
    /// When the latest compact this turn finished, in ms.
    compact_at: Option<u64>,
    /// The compact `notes_folded` was last told of.
    folded_noted: Option<u64>,
    /// Tokens held since the compact, joined in arrival order.
    replay_buf: String,
    /// Assistant text this turn already showed. Chunks are joined as the CLI
    /// sent them, without the blank line added after a tool.
    spoken: String,
    /// `spawn_subagent` calls that have not finished and were not backgrounded.
    /// Untagged text before that call's terminal update is the child's, so it
    /// stays out of the parent's reply.
    open_subagents: HashSet<String>,
    /// Backgrounded spawns still running. Grok marks those calls completed
    /// when they start. The parent's own text is shown while they run. A
    /// sentence already in the side chat is left out of that text.
    background_calls: HashSet<String>,
    /// Parent text waiting until a foreground spawn no longer owns the stream.
    held_reply: String,
    /// Background work still running, keyed by the CLI's task or call id:
    /// claude's latest task list, grok's `monitor`s and backgrounded shells.
    background: Vec<(String, Watch)>,
    /// Grok tool calls → what each said it does, for the task it may start.
    grok_calls: HashMap<String, String>,
    /// Grok's last line closed a model response. With no tool call after it,
    /// the reply is over, and what still runs is background work.
    grok_after_usage: bool,
    /// Parent speech to show on the event that released `held_reply`.
    parent_release: Option<String>,
    /// Tool calls that belong to a child session.
    child_tool_ids: HashSet<String>,
    /// Tool calls that belong to this parent session.
    parent_tool_ids: HashSet<String>,
    /// Tool cards seen while a child is running, before we know whose they are.
    held_tools: Vec<HeldTool>,
    /// This turn's Claude subagent calls: call id → the note peer the report
    /// is from. A later report for the same call replaces the first.
    claude_subagents: HashMap<String, String>,
    /// Claude subagent calls that have not reported yet. The turn stays
    /// working until they do.
    claude_waiting: HashSet<String>,
    /// Grok spawns, keyed by tool call id. The side chat is `peer`.
    grok_children: HashMap<String, GrokChild>,
    /// Child grok session id → tool call id.
    grok_sessions: HashMap<String, String>,
    /// Child utterances that arrived before the session id was tied to a call.
    grok_pending: HashMap<String, Vec<String>>,
    /// Utterances already placed in a side chat. A later copy on the parent
    /// stream is the same report and stays out of the parent's reply.
    grok_child_lines: HashSet<String>,
    /// agy's `invoke_subagent` calls of this turn that have not failed.
    agy_subagents: Vec<String>,
    /// Tests point this at a temp dir. Empty uses `~/.grok/sessions`.
    grok_sessions_root: PathBuf,
    /// Canonical directory of this grok process. A spawn with no `cwd` stores
    /// its session here.
    grok_cwd: String,
    /// A subagent's words come a token at a time, spaces and all, as over
    /// ACP, not a sentence at a time.
    child_tokens: bool,
    /// The grok model response being streamed now, by its `streamStartMs`.
    grok_stream: Option<u64>,
    /// Reply text shown from that response, exactly as the row got it.
    stream_shown: String,
    /// Where `spoken` stood when that response began.
    stream_spoken_mark: usize,
    /// That response's first words came after a break this parser added.
    stream_broke: bool,
    /// Responses grok gave up on and asked again from the start. A word of
    /// theirs that arrives late is dropped.
    grok_failed_streams: HashSet<u64>,
    /// Reply text the caller takes back off the end of the row: what a
    /// response grok then retried had already shown.
    retract: Option<String>,
}

impl ParseState {
    /// A new reply in the same process does not start after the last one's tool.
    fn start_reply(&mut self) {
        self.tool_after_text = false;
        self.reply_break = false;
    }

    /// The next turn on a grok process kept up between turns: what this one
    /// knew of the subagents, which may still be running, and nothing of its
    /// reply. A foreground spawn ended with the turn.
    fn next_turn(self) -> ParseState {
        ParseState {
            session_id: self.session_id,
            background_calls: self.background_calls,
            child_tool_ids: self.child_tool_ids,
            parent_tool_ids: self.parent_tool_ids,
            grok_children: self.grok_children,
            grok_sessions: self.grok_sessions,
            grok_pending: self.grok_pending,
            grok_child_lines: self.grok_child_lines,
            grok_sessions_root: self.grok_sessions_root,
            grok_cwd: self.grok_cwd,
            child_tokens: self.child_tokens,
            ..ParseState::default()
        }
    }
}

/// A tool card waiting to learn whether it belongs to the parent or a child.
#[derive(Debug)]
struct HeldTool {
    id: String,
    name: String,
    detail: String,
}

/// One grok subagent, as a side chat on its parent bot. Not a roster bot.
#[derive(Debug)]
struct GrokChild {
    peer: String,
    cwd: String,
    session_id: Option<String>,
    report: String,
    /// The last utterance folded into `report`, so the finish output is not
    /// appended a second time.
    last: String,
    /// The tokens it said so far, when they come one at a time.
    streamed: String,
}

fn other_reply_line(cli: CliKind, line: &str) -> Option<&str> {
    if cli != CliKind::Other || line.trim().is_empty() {
        None
    } else {
        Some(line)
    }
}

fn ingest_line(cli: CliKind, line: &str, state: &mut ParseState) -> Option<String> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    // A text CLI's stdout is the answer, not a protocol, so a JSON line must
    // not become a session id.
    if cli == CliKind::Other {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    capture_session(&v, state);
    if let Some(err) = json_error(&v) {
        state.error = Some(err);
    }
    let chunk = match cli {
        CliKind::Grok => grok_text(&v, state),
        CliKind::Claude => claude_text(&v, state),
        // Codex hands over whole messages, joined in the transcript.
        CliKind::Codex => return codex_text(&v, state),
        CliKind::Other => return None,
    };
    // Text before and after a tool call arrives as one stream; without a break
    // "I'll check." and the answer run together into one sentence.
    let chunk = chunk.map(|c| {
        let tool = std::mem::take(&mut state.tool_after_text);
        let turned = std::mem::take(&mut state.reply_break);
        // A tool and a finished reply both end a sentence. One blank line
        // starts the next balloon. A chunk that already begins on a new line
        // keeps that break.
        let broke = tool || (turned && !c.starts_with('\n'));
        if cli == CliKind::Grok {
            if state.stream_shown.is_empty() {
                state.stream_broke = broke;
            }
        }
        if broke {
            format!("\n\n{c}")
        } else {
            c
        }
    });
    if cli == CliKind::Grok {
        if let Some(c) = chunk.as_deref() {
            state.stream_shown.push_str(c);
        }
    }
    // Armed after this event's own text: one claude message can hold the text
    // and the tool_use that follows it.
    // A subagent's tool can land mid-sentence; only the bot's own ends one.
    if state.got_text
        && !from_subagent(&v)
        && crate::tool_card::from_events(&v).iter().any(|card| {
            !grok_other_session(&v, state)
                && !card
                    .id
                    .as_ref()
                    .is_some_and(|id| state.child_tool_ids.contains(id))
        })
    {
        state.tool_after_text = true;
    }
    chunk
}

fn grok_text(v: &Value, state: &mut ParseState) -> Option<String> {
    note_subagent_call(v, state);
    if let Some(chunk) = state.parent_release.take() {
        return grok_reply(chunk, state);
    }
    if grok_child_utterance(v, state) {
        return None;
    }
    let (event, kind) = grok_event(v);
    if follow_grok_stream(v, event, kind, state) {
        return None;
    }
    if matches!(
        kind,
        "auto_compact_started" | "auto_compact_completed" | "compaction_checkpoint"
    ) {
        if !state.compact_replay {
            state.replay_buf.clear();
        }
        state.compact_replay = true;
        state.compacted = true;
        match kind {
            "auto_compact_started" => state.compacting = true,
            "auto_compact_completed" => compact_done(state),
            _ => {}
        }
        return None;
    }
    if matches!(kind, "auto_compact_failed" | "auto_compact_cancelled") {
        state.compacting = false;
        state.compact_replay = false;
        state.replay_buf.clear();
        return None;
    }
    // One grok process answers a finished turn and then the notices that
    // arrive after it. Those are new replies. Sealing the row here would drop
    // them, because the process has not exited.
    if kind == "turn_completed" && state.got_text && !grok_other_session(v, state) {
        state.reply_break = true;
        return None;
    }
    if let Some(chunk) = acp_message_chunk(v) {
        return grok_reply(chunk, state);
    }
    let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
    match ty {
        "text" => {
            let chunk = v
                .get("data")
                .or_else(|| v.get("text"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())?
                .to_string();
            // Foreground: the spawn still owns the stream.
            if !state.open_subagents.is_empty() {
                return None;
            }
            // Background: the parent keeps speaking. Drop only the child
            // sentences the side chat already has.
            if !state.background_calls.is_empty() {
                let kept = strip_child_utterances(&chunk, &state.grok_child_lines);
                if kept.is_empty() {
                    return None;
                }
                return grok_reply(kept, state);
            }
            grok_reply(chunk, state)
        }
        "thought" | "tool_call" | "tool_call_update" | "usage" | "plan" | "available_commands"
        | "end" => None,
        _ => None,
    }
}

/// The model response a grok event belongs to: its `streamStartMs`. A retry
/// starts a new one, so the words of the failed try carry the old value.
fn grok_stream_of(event: &Value) -> Option<u64> {
    event
        .pointer("/_meta/streamStartMs")
        .and_then(Value::as_u64)
}

/// Grok lost a model response mid-stream and asks again from the start
/// (`retry_state` / `retrying`). Its words so far are dropped, and late ones
/// with the same `streamStartMs` as well: the retry says it all again. The
/// late ones can be logged after the retry, so arrival order cannot tell.
/// True when this event is spent: the retry itself, or a word of a failed try.
fn follow_grok_stream(v: &Value, event: &Value, kind: &str, state: &mut ParseState) -> bool {
    if event_session_id(v).is_some_and(|sid| is_foreign_session(state, sid)) {
        return false;
    }
    if kind == "retry_state" {
        if event.get("type").and_then(Value::as_str) == Some("retrying") {
            drop_failed_stream(state);
        }
        return true;
    }
    if let Some(stream) = grok_stream_of(event) {
        if state.grok_failed_streams.contains(&stream) {
            return kind == "agent_message_chunk";
        }
        if state.grok_stream != Some(stream) {
            state.grok_stream = Some(stream);
            state.stream_shown.clear();
            state.stream_spoken_mark = state.spoken.len();
        }
    }
    // A response that called a tool was not lost. Without stream ids, the
    // words after it are a new response.
    if matches!(kind, "tool_call" | "turn_completed") {
        state.stream_shown.clear();
        state.stream_spoken_mark = state.spoken.len();
    }
    false
}

fn drop_failed_stream(state: &mut ParseState) {
    if let Some(stream) = state.grok_stream {
        state.grok_failed_streams.insert(stream);
    }
    let shown = std::mem::take(&mut state.stream_shown);
    if shown.is_empty() {
        return;
    }
    let mark = state.stream_spoken_mark.min(state.spoken.len());
    state.spoken.truncate(mark);
    // The retry's first words need the break the failed try used up.
    if state.stream_broke {
        state.tool_after_text = true;
    }
    if state.spoken.is_empty() {
        state.got_text = false;
        state.tool_after_text = false;
    }
    state.retract = Some(shown);
}

/// Takes back off the row what a retried grok response had shown.
fn apply_retract(session: &HeadlessSession, state: &mut ParseState) {
    if let Some(tail) = state.retract.take() {
        crate::transcript::retract_assistant_tail(&session.id, &tail);
    }
}

/// Foreground child text stays out until that spawn finishes. A background
/// child's text is not an excuse to hold the parent's own reply.
fn grok_reply(chunk: String, state: &mut ParseState) -> Option<String> {
    if !state.open_subagents.is_empty() {
        return None;
    }
    let Some(chunk) = fresh_after_compact(state, chunk) else {
        return None;
    };
    state.used_deltas = true;
    state.got_text = true;
    state.spoken.push_str(&chunk);
    Some(chunk)
}

/// Streaming-json sends one token at a time, and a compact may repeat the
/// sentence the user already has. Hold tokens while they still match that
/// sentence. A different sentence is shown as soon as it diverges.
fn fresh_after_compact(state: &mut ParseState, chunk: String) -> Option<String> {
    if !state.compact_replay {
        return Some(chunk);
    }
    if chunk.trim().is_empty() {
        return None;
    }
    if state.spoken.is_empty() {
        state.compact_replay = false;
        return Some(chunk);
    }
    let shown = state.spoken.clone();
    state.replay_buf.push_str(&chunk);
    if shown.starts_with(&state.replay_buf) {
        return None;
    }
    let buf = std::mem::take(&mut state.replay_buf);
    state.compact_replay = false;
    if let Some(extra) = buf.strip_prefix(&shown) {
        let extra = extra.trim_start_matches('\n');
        if extra.is_empty() {
            return None;
        }
        return Some(extra.to_string());
    }
    Some(buf)
}

fn note_subagent_call(v: &Value, state: &mut ParseState) {
    let (event, kind) = grok_event(v);
    let Some(id) = event
        .get("toolCallId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    match kind {
        "tool_call" => {
            // A replayed call must not pull a backgrounded spawn back into the
            // foreground set. The parent's text would then be dropped.
            if is_grok_spawn(event) && !state.background_calls.contains(id) {
                state.open_subagents.insert(id.to_string());
            }
        }
        "tool_call_update"
            if state.open_subagents.contains(id) || state.background_calls.contains(id) =>
        {
            let status = event.get("status").and_then(Value::as_str).unwrap_or("");
            if matches!(
                status,
                "completed" | "failed" | "cancelled" | "canceled" | "error"
            ) {
                if is_background_start(event) {
                    state.open_subagents.remove(id);
                    state.background_calls.insert(id.to_string());
                } else {
                    state.open_subagents.remove(id);
                    state.background_calls.remove(id);
                    release_held_reply(state);
                }
            }
        }
        _ => {}
    }
}

/// The completed update that only says the child was started in the background.
/// The child is still writing; this is not its result. A later completion, a
/// failure, or the word "background" anywhere else in the event is the end.
fn is_background_start(event: &Value) -> bool {
    if event.get("status").and_then(Value::as_str) != Some("completed") {
        return false;
    }
    let mut id = None;
    if let Some(content) = event.get("content") {
        scan_subagent_line(content, &mut id);
    }
    if id.is_none() {
        if let Some(raw) = event.get("rawOutput") {
            scan_subagent_line(raw, &mut id);
        }
    }
    id.is_some()
        && (value_has_background_word(event.get("content"))
            || value_has_background_word(event.get("rawOutput")))
}

fn value_has_background_word(v: Option<&Value>) -> bool {
    v.is_some_and(text_has_background_word)
}

fn text_has_background_word(v: &Value) -> bool {
    match v {
        Value::String(text) => text
            .to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| word == "background"),
        Value::Array(items) => items.iter().any(text_has_background_word),
        Value::Object(map) => map.values().any(text_has_background_word),
        _ => false,
    }
}

fn is_grok_spawn(event: &Value) -> bool {
    let named = event
        .get("toolName")
        .or_else(|| event.get("tool_name"))
        .or_else(|| event.get("name"))
        .or_else(|| event.get("title"))
        .and_then(Value::as_str);
    if named == Some("spawn_subagent") {
        return true;
    }
    event
        .get("_meta")
        .and_then(|meta| meta.get("x.ai/tool"))
        .and_then(|tool| tool.get("name"))
        .and_then(Value::as_str)
        == Some("spawn_subagent")
}

fn event_session_id(v: &Value) -> Option<&str> {
    v.pointer("/params/sessionId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            v.get("sessionId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
}

fn grok_other_session(v: &Value, state: &ParseState) -> bool {
    let Some(sid) = event_session_id(v) else {
        return false;
    };
    state
        .session_id
        .as_deref()
        .is_some_and(|parent| parent != sid)
}

/// A child utterance, or a later copy of one, must not join the parent reply.
fn grok_child_utterance(v: &Value, state: &ParseState) -> bool {
    let (event, kind) = grok_event(v);
    if let Some(sid) = event_session_id(v) {
        if state.grok_sessions.contains_key(sid) || state.grok_pending.contains_key(sid) {
            return true;
        }
        if kind == "agent_message_chunk" && state.session_id.as_deref().is_some_and(|p| p != sid)
        {
            return true;
        }
    }
    let text = if kind == "agent_message_chunk" {
        event.pointer("/content/text").and_then(Value::as_str)
    } else if v.get("type").and_then(Value::as_str) == Some("text") {
        v.get("data")
            .or_else(|| v.get("text"))
            .and_then(Value::as_str)
    } else {
        None
    };
    text.is_some_and(|text| {
        let text = text.trim();
        text.len() >= 40 && state.grok_child_lines.contains(text)
    })
}

fn tool_call_id(event: &Value) -> Option<&str> {
    event
        .get("toolCallId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn raw_input(event: &Value) -> Option<&Value> {
    event
        .get("rawInput")
        .or_else(|| event.get("raw_input"))
        .or_else(|| event.get("input"))
}

fn spawn_label(event: &Value) -> String {
    let desc = raw_input(event)
        .and_then(|v| v.get("description"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let short: String = desc
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .chars()
        .take(80)
        .collect();
    if short.is_empty() {
        "general-purpose".into()
    } else {
        short
    }
}

/// A grok subagent's type, when the call names one.
fn spawn_kind(event: &Value) -> String {
    let named = raw_input(event).and_then(|v| {
        ["subagent_type", "agent_type", "type"]
            .iter()
            .find_map(|k| v.get(*k).and_then(Value::as_str))
    });
    named
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("general-purpose")
        .to_string()
}

/// What the spawn asks for, in its own short description.
fn spawn_what(event: &Value) -> String {
    raw_input(event)
        .and_then(|v| v.get("description"))
        .and_then(Value::as_str)
        .and_then(|d| d.lines().next())
        .unwrap_or("")
        .trim()
        .chars()
        .take(160)
        .collect()
}

fn spawn_prompt(event: &Value) -> Option<String> {
    let prompt = raw_input(event)?.get("prompt")?.as_str()?.trim();
    if prompt.is_empty() {
        None
    } else {
        Some(prompt.to_string())
    }
}

fn spawn_cwd(event: &Value) -> String {
    raw_input(event)
        .and_then(|v| v.get("cwd"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

/// The parent's session is the first one that is not a child. A message chunk
/// while a spawn is still unbound is the child, so it must not take the slot.
fn adopt_parent_session(state: &mut ParseState, kind: &str, sid: Option<&str>) {
    let Some(sid) = sid else {
        return;
    };
    if state.session_id.is_some() {
        return;
    }
    if state.grok_sessions.contains_key(sid) || state.grok_pending.contains_key(sid) {
        return;
    }
    let waiting = state.grok_children.values().any(|c| c.session_id.is_none());
    if kind == "agent_message_chunk" && waiting {
        return;
    }
    state.session_id = Some(sid.to_string());
}

fn is_foreign_session(state: &ParseState, sid: &str) -> bool {
    if state.grok_sessions.contains_key(sid) || state.grok_pending.contains_key(sid) {
        return true;
    }
    match state.session_id.as_deref() {
        Some(parent) => sid != parent,
        None => state.grok_children.values().any(|c| c.session_id.is_none()),
    }
}

fn unbound_calls(state: &ParseState) -> Vec<String> {
    let mut ids: Vec<String> = state
        .grok_children
        .iter()
        .filter(|(_, child)| child.session_id.is_none())
        .map(|(id, _)| id.clone())
        .collect();
    ids.sort();
    ids
}

fn remember_session(state: &mut ParseState, call_id: &str, sid: &str) {
    if sid.is_empty() {
        return;
    }
    if let Some(existing) = state.grok_sessions.get(sid) {
        if existing != call_id {
            return;
        }
    }
    state
        .grok_sessions
        .insert(sid.to_string(), call_id.to_string());
    if let Some(child) = state.grok_children.get_mut(call_id) {
        child.session_id = Some(sid.to_string());
    }
}

fn push_child_text(state: &mut ParseState, call_id: &str, text: &str) -> Option<SubagentNote> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    state.grok_child_lines.insert(text.to_string());
    let child = state.grok_children.get_mut(call_id)?;
    if child.last == text || child.report == text {
        return None;
    }
    if !child.report.is_empty() && text.starts_with(&child.report) {
        child.report = text.to_string();
    } else if child.report.is_empty() {
        child.report = text.to_string();
    } else if child.report.ends_with(&format!("\n\n{text}")) {
        child.last = text.to_string();
        return None;
    } else {
        let boundary =
            child.report.ends_with(['.', '!', '?', '。', '…']) || text.contains('\n');
        if boundary {
            child.report.push_str("\n\n");
        }
        child.report.push_str(text);
    }
    child.last = text.to_string();
    Some(SubagentNote {
        key: format!("{call_id}/report"),
        from: child.peer.clone(),
        text: child.report.clone(),
        track: None,
    })
}

fn take_child_text(state: &mut ParseState, sid: &str, text: &str) -> Option<SubagentNote> {
    let token = text;
    let text = text.trim();
    if text.is_empty() && !state.child_tokens {
        return None;
    }
    let push = |state: &mut ParseState, call: &str| {
        if state.child_tokens {
            push_child_token(state, call, token)
        } else {
            push_child_text(state, call, text)
        }
    };
    if let Some(call) = state.grok_sessions.get(sid).cloned() {
        return push(state, &call);
    }
    let unbound = unbound_calls(state);
    if unbound.len() == 1 {
        let call = unbound[0].clone();
        remember_session(state, &call, sid);
        return push(state, &call);
    }
    if text.is_empty() {
        return None;
    }
    state
        .grok_pending
        .entry(sid.to_string())
        .or_default()
        .push(text.to_string());
    None
}

/// A subagent's words as they stream, a token at a time. Its session file
/// has them as sentences once it finishes, and those replace these (see
/// `backfill_child`).
fn push_child_token(state: &mut ParseState, call_id: &str, token: &str) -> Option<SubagentNote> {
    let child = state.grok_children.get_mut(call_id)?;
    child.streamed.push_str(token);
    let text = child.streamed.trim();
    if text.is_empty() || child.report == text {
        return None;
    }
    child.report = text.to_string();
    Some(SubagentNote {
        key: format!("{call_id}/report"),
        from: child.peer.clone(),
        text: child.report.clone(),
        track: None,
    })
}

fn join_utterances(lines: &[String]) -> String {
    let mut report = String::new();
    let mut last = String::new();
    for line in lines {
        let text = line.trim();
        if text.is_empty() || text == last {
            continue;
        }
        if !report.is_empty()
            && (report.ends_with(['.', '!', '?', '。', '…']) || text.contains('\n'))
        {
            report.push_str("\n\n");
        }
        report.push_str(text);
        last = text.to_string();
    }
    report
}

fn sessions_root(state: &ParseState) -> PathBuf {
    if !state.grok_sessions_root.as_os_str().is_empty() {
        return state.grok_sessions_root.clone();
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join(".grok")
        .join("sessions")
}

fn safe_session_file(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Percent-encode the way grok names `~/.grok/sessions/<cwd>/`.
fn encode_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The child's own sentences. Grok keeps them in the child session file;
/// the parent stdout only gets the last one, and only after the tool is
/// already marked completed.
fn read_grok_utterances(root: &Path, cwd: &str, session_id: &str) -> Vec<String> {
    if !safe_session_file(session_id) || cwd.is_empty() {
        return Vec::new();
    }
    let path = root
        .join(encode_component(cwd))
        .join(session_id)
        .join("updates.jsonl");
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in BufReader::new(file).lines() {
        let Ok(line) = line else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let (event, kind) = grok_event(&v);
        if kind != "agent_message_chunk" {
            continue;
        }
        let Some(text) = event.pointer("/content/text").and_then(Value::as_str) else {
            continue;
        };
        let text = text.trim();
        if !text.is_empty() {
            out.push(text.to_string());
        }
    }
    out
}

fn backfill_child(state: &mut ParseState, call_id: &str, sid: &str) -> Option<SubagentNote> {
    let cwd = state.grok_children.get(call_id)?.cwd.clone();
    if cwd.is_empty() {
        return None;
    }
    let lines = read_grok_utterances(&sessions_root(state), &cwd, sid);
    if lines.is_empty() {
        return None;
    }
    let joined = join_utterances(&lines);
    for line in &lines {
        state.grok_child_lines.insert(line.clone());
    }
    let child = state.grok_children.get_mut(call_id)?;
    if child.report == joined {
        return None;
    }
    child.report = joined;
    child.last = lines.last().cloned().unwrap_or_default();
    Some(SubagentNote {
        key: format!("{call_id}/report"),
        from: child.peer.clone(),
        text: child.report.clone(),
        track: None,
    })
}

fn scan_subagent_line(v: &Value, found: &mut Option<String>) {
    if found.is_some() {
        return;
    }
    match v {
        Value::String(text) => {
            for line in text.lines() {
                let Some(rest) = line.trim().strip_prefix("subagent_id:") else {
                    continue;
                };
                let id = rest.trim();
                if !id.is_empty() && !id.contains(' ') {
                    *found = Some(id.to_string());
                    return;
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                scan_subagent_line(item, found);
            }
        }
        Value::Object(map) => {
            for item in map.values() {
                scan_subagent_line(item, found);
            }
        }
        _ => {}
    }
}

fn tagged_subagent_id(event: &Value) -> Option<String> {
    for key in ["child_session_id", "subagent_id"] {
        if let Some(id) = event
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(id.to_string());
        }
    }
    let mut found = None;
    if let Some(content) = event.get("content") {
        scan_subagent_line(content, &mut found);
    }
    if found.is_none() {
        if let Some(raw) = event.get("rawOutput") {
            scan_subagent_line(raw, &mut found);
        }
    }
    found
}

fn flush_pending(
    state: &mut ParseState,
    call_id: &str,
    sid: &str,
) -> Option<SubagentNote> {
    let pending = state.grok_pending.remove(sid).unwrap_or_default();
    let mut last = None;
    for text in pending {
        last = push_child_text(state, call_id, &text).or(last);
    }
    if let Some(note) = backfill_child(state, call_id, sid) {
        last = Some(note);
    }
    last
}

fn finish_grok_child(state: &mut ParseState, event: &Value, notes: &mut Vec<SubagentNote>) {
    let sid = event
        .get("child_session_id")
        .or_else(|| event.get("subagent_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let output = event
        .get("output")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let Some(sid) = sid else {
        if output.is_empty() {
            return;
        }
        let unbound = unbound_calls(state);
        if unbound.len() == 1 {
            if let Some(note) = push_child_text(state, &unbound[0], &output) {
                notes.push(note);
            }
            settle_child_call(state, &unbound[0]);
            notes.push(grok_end_note(state, &unbound[0], grok_end(event)));
        }
        return;
    };
    let call = if let Some(call) = state.grok_sessions.get(&sid).cloned() {
        call
    } else {
        let unbound = unbound_calls(state);
        if unbound.len() == 1 {
            let call = unbound[0].clone();
            remember_session(state, &call, &sid);
            call
        } else {
            if output.len() >= 40 {
                state.grok_child_lines.insert(output);
            }
            return;
        }
    };
    let mut last = flush_pending(state, &call, &sid);
    if let Some(note) = push_child_text(state, &call, &output) {
        last = Some(note);
    }
    if let Some(note) = last {
        notes.push(note);
    }
    settle_child_call(state, &call);
    notes.push(grok_end_note(state, &call, grok_end(event)));
}

/// How `subagent_finished` says the child ended. One with no status finished.
fn grok_end(event: &Value) -> crate::protocol::SubState {
    let status = event.get("status").and_then(Value::as_str).unwrap_or("");
    subagent_end(status).unwrap_or(crate::protocol::SubState::Done)
}

/// A grok subagent finished: how it went, for its row and the header's list.
fn grok_end_note(state: &ParseState, call: &str, end: crate::protocol::SubState) -> SubagentNote {
    // Failed or stopped, what it had said is not what it handed back.
    let report = state
        .grok_children
        .get(call)
        .filter(|_| end == crate::protocol::SubState::Done)
        .map(|child| child.report.clone())
        .filter(|r| !r.trim().is_empty());
    SubagentNote {
        key: format!("{call}/end"),
        from: String::new(),
        text: String::new(),
        track: Some(crate::transcript::SubChange::End {
            id: call.to_string(),
            state: end,
            report,
        }),
    }
}

fn settle_child_call(state: &mut ParseState, call: &str) {
    state.open_subagents.remove(call);
    state.background_calls.remove(call);
    release_held_reply(state);
}

fn release_held_reply(state: &mut ParseState) {
    // A foreground spawn still owns the stream. A background child does not,
    // so parent text must not wait for that call to finish.
    if !state.open_subagents.is_empty() {
        return;
    }
    let held = std::mem::take(&mut state.held_reply);
    let kept = strip_child_utterances(&held, &state.grok_child_lines);
    if !kept.is_empty() {
        state.parent_release = Some(kept);
    }
}

/// Drop child sentences out of text that shared the parent's stdout.
fn strip_child_utterances(held: &str, lines: &HashSet<String>) -> String {
    let mut text = held.to_string();
    let mut lines: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|line| line.len() >= 40)
        .collect();
    lines.sort_by_key(|line| std::cmp::Reverse(line.len()));
    let mut removed = false;
    for line in lines {
        if text.contains(line) {
            text = text.replace(line, "\n");
            removed = true;
        }
    }
    // A streaming-json `text` event is one token, and its space sits on the
    // edge. This runs on every token while a background child is open.
    // Reflowing a token that held no child sentence deletes that space, so
    // "The" + " return" is stored as "Thereturn".
    if !removed {
        return text;
    }
    let mut out = String::new();
    for para in text.split("\n\n") {
        let para = para.trim();
        if para.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(para);
    }
    out
}

/// `subagent_spawned` names the child session and the spawn's description,
/// which is enough to tell two background children apart.
fn bind_spawned_child(state: &mut ParseState, event: &Value) -> Option<SubagentNote> {
    let sid = event
        .get("child_session_id")
        .or_else(|| event.get("subagent_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    if state.grok_sessions.contains_key(sid) {
        return None;
    }
    let desc = event
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let unbound = unbound_calls(state);
    let mut hits: Vec<String> = unbound
        .iter()
        .filter(|id| {
            state
                .grok_children
                .get(id.as_str())
                .is_some_and(|child| child_label(&child.peer) == desc && !desc.is_empty())
        })
        .cloned()
        .collect();
    if hits.len() != 1 {
        if unbound.len() == 1 && hits.is_empty() {
            hits = unbound;
        } else {
            return None;
        }
    }
    let call = hits.remove(0);
    remember_session(state, &call, sid);
    flush_pending(state, &call, sid)
}

fn child_label(peer: &str) -> &str {
    let rest = peer.strip_prefix("sub:").unwrap_or(peer);
    rest.split_once(':').map(|(_, label)| label).unwrap_or("")
}

fn remember_grok_tool_owner(v: &Value, state: &mut ParseState) {
    let (event, kind) = grok_event(v);
    if kind != "tool_call" && kind != "tool_call_update" {
        return;
    }
    let Some(id) = tool_call_id(event) else {
        return;
    };
    let Some(sid) = event_session_id(v) else {
        return;
    };
    if state.grok_sessions.contains_key(sid) || state.grok_pending.contains_key(sid) {
        state.child_tool_ids.insert(id.to_string());
    } else if state.session_id.as_deref() == Some(sid) {
        state.parent_tool_ids.insert(id.to_string());
    } else if state.session_id.is_some() {
        state.child_tool_ids.insert(id.to_string());
    }
}

fn hide_grok_tool(card: &crate::tool_card::ToolCard, v: &Value, state: &ParseState) -> bool {
    card.name == "spawn_subagent"
        || card.name == "invoke_subagent"
        || grok_other_session(v, state)
        || card
            .id
            .as_ref()
            .is_some_and(|id| state.child_tool_ids.contains(id))
}

fn hold_grok_tool(card: &crate::tool_card::ToolCard, state: &ParseState) -> bool {
    if state.open_subagents.is_empty() && state.background_calls.is_empty() {
        return false;
    }
    let id = card.id.as_deref().unwrap_or("");
    !state.parent_tool_ids.contains(id) && !state.child_tool_ids.contains(id)
}

fn flush_held_tools(session: &HeadlessSession, state: &mut ParseState) {
    if state.held_tools.is_empty() {
        return;
    }
    if state.open_subagents.is_empty() && state.background_calls.is_empty() {
        refresh_child_tool_ids(state);
    }
    let pending = std::mem::take(&mut state.held_tools);
    let idle = state.open_subagents.is_empty() && state.background_calls.is_empty();
    for tool in pending {
        if state.child_tool_ids.contains(&tool.id) {
            continue;
        }
        if state.parent_tool_ids.contains(&tool.id) || idle {
            let call_id = if tool.id.is_empty() {
                None
            } else {
                Some(tool.id.as_str())
            };
            crate::transcript::push_tool(&session.id, call_id, &tool.name, &tool.detail);
        } else {
            state.held_tools.push(tool);
        }
    }
}

fn refresh_child_tool_ids(state: &mut ParseState) {
    let pairs: Vec<(String, String, String)> = state
        .grok_sessions
        .iter()
        .filter_map(|(sid, call)| {
            let cwd = state.grok_children.get(call)?.cwd.clone();
            Some((sid.clone(), call.clone(), cwd))
        })
        .collect();
    let root = sessions_root(state);
    for (sid, _, cwd) in pairs {
        for id in read_grok_tool_ids(&root, &cwd, &sid) {
            state.child_tool_ids.insert(id);
        }
    }
}

fn read_grok_tool_ids(root: &Path, cwd: &str, session_id: &str) -> Vec<String> {
    if !safe_session_file(session_id) || cwd.is_empty() {
        return Vec::new();
    }
    let path = root
        .join(encode_component(cwd))
        .join(session_id)
        .join("updates.jsonl");
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in BufReader::new(file).lines() {
        let Ok(line) = line else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let (event, kind) = grok_event(&v);
        if kind != "tool_call" && kind != "tool_call_update" {
            continue;
        }
        if let Some(id) = tool_call_id(event) {
            out.push(id.to_string());
        }
    }
    out
}

/// A grok subagent as a note exchange, same room shape as Claude's: the
/// prompt the bot hands over (`to:sub:<call>:<description>`), then the
/// child's sentences (`sub:<call>:<description>`).
fn grok_subagent_notes(v: &Value, state: &mut ParseState) -> Vec<SubagentNote> {
    let (event, kind) = grok_event(v);
    let sid = event_session_id(v).map(str::to_string);
    adopt_parent_session(state, kind, sid.as_deref());
    let mut notes = Vec::new();

    if kind == "tool_call" && is_grok_spawn(event) {
        if let Some(id) = tool_call_id(event) {
            if !state.grok_children.contains_key(id) {
                let id = id.to_string();
                let label = spawn_label(event);
                let peer = format!("sub:{id}:{label}");
                let start = crate::transcript::SubChange::Start {
                    id: id.clone(),
                    kind: spawn_kind(event),
                    what: spawn_what(event),
                };
                notes.push(SubagentNote {
                    key: id.clone(),
                    from: format!("to:{peer}"),
                    text: spawn_prompt(event).unwrap_or_default(),
                    track: Some(start),
                });
                let spawned = spawn_cwd(event);
                let cwd = if spawned.is_empty() {
                    state.grok_cwd.clone()
                } else {
                    spawned
                };
                state.grok_children.insert(
                    id,
                    GrokChild {
                        peer,
                        cwd,
                        session_id: None,
                        report: String::new(),
                        last: String::new(),
                        streamed: String::new(),
                    },
                );
            }
        }
    }

    if kind == "tool_call_update" {
        if let Some(id) = tool_call_id(event).filter(|id| state.grok_children.contains_key(*id))
        {
            let id = id.to_string();
            if let Some(child_sid) = tagged_subagent_id(event) {
                remember_session(state, &id, &child_sid);
                if let Some(note) = flush_pending(state, &id, &child_sid) {
                    notes.push(note);
                }
            }
            // A spawn that never started sends no `subagent_finished`.
            let status = event.get("status").and_then(Value::as_str).unwrap_or("");
            if let Some(end) = subagent_end(status).filter(|_| status != "completed") {
                notes.push(grok_end_note(state, &id, end));
            }
        }
    }

    if kind == "subagent_spawned" {
        if let Some(note) = bind_spawned_child(state, event) {
            notes.push(note);
        }
    }

    if kind == "agent_message_chunk" {
        if let (Some(text), Some(sid)) = (
            event.pointer("/content/text").and_then(Value::as_str),
            sid.as_deref(),
        ) {
            if is_foreign_session(state, sid) {
                if let Some(note) = take_child_text(state, sid, text) {
                    notes.push(note);
                }
            }
        }
    }

    if kind == "subagent_finished" {
        finish_grok_child(state, event, &mut notes);
    }
    notes
}

/// agy's `invoke_subagent`, as a note exchange like the others. Its
/// `completed` only says the subagent started, and nothing says when it
/// ended: agy holds the turn open until all have reported, so the turn's end
/// is theirs (`end_agy_subagents`).
fn agy_subagent_notes(v: &Value, state: &mut ParseState) -> Vec<SubagentNote> {
    let (event, kind) = grok_event(v);
    let mut notes = Vec::new();
    if !matches!(kind, "tool_call" | "tool_call_update") || !is_agy_spawn(event) {
        return notes;
    }
    let Some(id) = tool_call_id(event) else {
        return notes;
    };
    let status = event.get("status").and_then(Value::as_str).unwrap_or("");
    if kind == "tool_call" && !state.agy_subagents.iter().any(|known| known == id) {
        let arg = |key: &str| {
            raw_input(event)
                .and_then(|input| input.get(key))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
        };
        let kind = Some(arg("TypeName")).filter(|t| !t.is_empty()).unwrap_or("general-purpose");
        let prompt = arg("Prompt");
        let what = Some(arg("Role")).filter(|r| !r.is_empty()).unwrap_or(prompt);
        state.agy_subagents.push(id.to_string());
        notes.push(SubagentNote {
            key: id.to_string(),
            from: format!("to:sub:{id}:{kind}"),
            text: prompt.to_string(),
            track: Some(crate::transcript::SubChange::Start {
                id: id.to_string(),
                kind: kind.to_string(),
                what: what.lines().next().unwrap_or("").chars().take(160).collect(),
            }),
        });
    }
    if let Some(end @ crate::protocol::SubState::Failed) = subagent_end(status) {
        state.agy_subagents.retain(|known| known != id);
        notes.push(SubagentNote {
            key: format!("{id}/end"),
            from: String::new(),
            text: String::new(),
            track: Some(crate::transcript::SubChange::End {
                id: id.to_string(),
                state: end,
                report: None,
            }),
        });
    }
    notes
}

fn is_agy_spawn(event: &Value) -> bool {
    event.get("name").and_then(Value::as_str) == Some("invoke_subagent")
}

/// agy's turn is over, and its subagents with it.
fn end_agy_subagents(session: &HeadlessSession, state: &mut ParseState, end: crate::protocol::SubState) {
    for id in std::mem::take(&mut state.agy_subagents) {
        crate::transcript::finish_subagent(&session.id, &id, end);
    }
}

/// A stopped turn shows nothing, but the CLI still says in it how the
/// subagents it stopped ended. Only their record takes that.
fn note_stopped_line(session: &HeadlessSession, proto: live::Proto, state: &mut ParseState, line: &str) {
    let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
        return;
    };
    match proto {
        live::Proto::Claude => {
            if let Some(note) = listed_subagent_end(&session.id, &v) {
                if let Some(track) = &note.track {
                    crate::transcript::track_subagent(&session.id, track);
                }
            }
        }
        live::Proto::Acp(crate::config::AcpCli::Grok) => {
            let (event, kind) = grok_event(&v);
            if kind != "subagent_finished" {
                return;
            }
            let mut notes = Vec::new();
            finish_grok_child(state, event, &mut notes);
            for track in notes.iter().filter_map(|n| n.track.as_ref()) {
                crate::transcript::track_subagent(&session.id, track);
            }
        }
        _ => {}
    }
}

/// Claude's word that a subagent `agent` still lists as running has ended. A
/// turn keeps only the calls it made, so one left running by an earlier turn,
/// or ended in a cut one, is known by its record alone.
fn listed_subagent_end(agent: &str, v: &Value) -> Option<SubagentNote> {
    if v.get("type").and_then(Value::as_str) != Some("system")
        || v.get("subtype").and_then(Value::as_str) != Some("task_notification")
    {
        return None;
    }
    let id = v.get("tool_use_id").and_then(Value::as_str)?;
    let end = subagent_end(v.get("status").and_then(Value::as_str).unwrap_or(""))?;
    let listed = crate::transcript::subagents_of(agent)
        .into_iter()
        .find(|s| s.id == id && !s.state.ended())?;
    let report = subagent_report(v);
    Some(SubagentNote {
        key: format!("{id}/report"),
        from: report.as_ref().map(|_| format!("sub:{id}:{}", listed.kind)).unwrap_or_default(),
        text: report.clone().unwrap_or_default(),
        track: Some(crate::transcript::SubChange::End {
            id: id.to_string(),
            state: end,
            report,
        }),
    })
}

/// Streaming-json tags the event with `type`. ACP puts the same names on
/// `sessionUpdate` under `params.update`.
fn grok_event(v: &Value) -> (&Value, &str) {
    if let Some(update) = v.pointer("/params/update") {
        let kind = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or("");
        return (update, kind);
    }
    (v, v.get("type").and_then(Value::as_str).unwrap_or(""))
}

/// Claude's subagent tool. It was `Task` before it was `Agent`.
fn is_subagent_tool(name: &str) -> bool {
    matches!(name, "Agent" | "Task")
}

/// A subagent's call that saves the bot's memory, in this line of its CLI.
/// Claude marks such a line with the call that started the subagent, Grok with
/// the child's session. Codex shows no subagent calls, so what its subagents
/// save counts as known to the session.
fn note_subagent_save(agent: &str, cli: CliKind, v: &Value, state: &ParseState) {
    let child = match cli {
        CliKind::Claude => from_subagent(v),
        CliKind::Grok => grok_other_session(v, state),
        _ => false,
    };
    if child && runs_memory_save(v) {
        note_memory_event(agent, MemoryEvent::BySubagent);
    }
}

/// A tool call in `v` whose command saves a memory.
fn runs_memory_save(v: &Value) -> bool {
    match v {
        Value::Object(map) => map.iter().any(|(key, value)| match value.as_str() {
            Some(text) if key == "command" => {
                text.contains("crew memory append") || text.contains("crew memory set")
            }
            _ => runs_memory_save(value),
        }),
        Value::Array(items) => items.iter().any(runs_memory_save),
        _ => false,
    }
}

/// A line from inside a subagent: it carries the call that started it.
fn from_subagent(v: &Value) -> bool {
    v.get("parent_tool_use_id").is_some_and(|p| !p.is_null())
}

/// The bot's own subagent call, which its notes stand in for.
fn is_subagent_call(v: &Value, name: &str) -> bool {
    is_subagent_tool(name) && !from_subagent(v)
}

#[derive(Debug, PartialEq)]
pub(crate) struct SubagentNote {
    /// Keeps one row per note: a later report for a call replaces the first.
    pub(crate) key: String,
    pub(crate) from: String,
    pub(crate) text: String,
    /// How the subagent stands after this note, for its row and the header.
    pub(crate) track: Option<crate::transcript::SubChange>,
}

/// Put a note in the chat and keep the subagent's record. A note with no words
/// only changes the record.
pub(crate) fn push_subagent_note(agent: &str, note: &SubagentNote) {
    if !note.text.is_empty() || note.track.is_none() {
        crate::transcript::push_subagent(agent, &note.key, &note.from, &note.text);
    }
    if let Some(change) = &note.track {
        crate::transcript::track_subagent(agent, change);
    }
}

/// A Claude subagent as a note exchange, like a teammate's: the prompt the bot
/// hands over, then the report it gets back. Each call is a peer of its own,
/// `sub:<call id>:<type>`, so two running at once do not share a side chat.
fn claude_subagent_notes(v: &Value, state: &mut ParseState) -> Vec<SubagentNote> {
    let mut out = Vec::new();
    match v.get("type").and_then(Value::as_str) {
        Some("assistant") if !from_subagent(v) => {
            let blocks = v.pointer("/message/content").and_then(Value::as_array);
            for block in blocks.into_iter().flatten() {
                let name = block.get("name").and_then(Value::as_str).unwrap_or("");
                if block.get("type").and_then(Value::as_str) != Some("tool_use")
                    || !is_subagent_tool(name)
                {
                    continue;
                }
                let id = block.get("id").and_then(Value::as_str);
                let prompt = block.pointer("/input/prompt").and_then(Value::as_str);
                let (Some(id), Some(prompt)) = (id, prompt) else {
                    continue;
                };
                let kind = block
                    .pointer("/input/subagent_type")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("general-purpose");
                let peer = format!("sub:{id}:{kind}");
                let what = block
                    .pointer("/input/description")
                    .and_then(Value::as_str)
                    .and_then(|d| d.lines().next())
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(160)
                    .collect();
                out.push(SubagentNote {
                    key: id.to_string(),
                    from: format!("to:{peer}"),
                    text: prompt.to_string(),
                    track: Some(crate::transcript::SubChange::Start {
                        id: id.to_string(),
                        kind: kind.to_string(),
                        what,
                    }),
                });
                state.claude_subagents.insert(id.to_string(), peer);
                state.claude_waiting.insert(id.to_string());
            }
        }
        // The tool result wraps the report in a hand-back frame; this is the
        // report alone.
        Some("system") if v.get("subtype").and_then(Value::as_str) == Some("task_notification") => {
            let Some(id) = v.get("tool_use_id").and_then(Value::as_str) else {
                return out;
            };
            let status = v.get("status").and_then(Value::as_str).unwrap_or("");
            let ended = subagent_end(status);
            if ended.is_some() {
                state.claude_waiting.remove(id);
            }
            let report = subagent_report(v);
            let track = ended.map(|state| crate::transcript::SubChange::End {
                id: id.to_string(),
                state,
                report: report.clone(),
            });
            match (state.claude_subagents.get(id), report) {
                (Some(peer), Some(text)) => out.push(SubagentNote {
                    key: format!("{id}/report"),
                    from: peer.clone(),
                    text,
                    track,
                }),
                // Failed or stopped: no report, but how it went is kept.
                (Some(_), None) if track.is_some() => out.push(SubagentNote {
                    key: format!("{id}/report"),
                    from: String::new(),
                    text: String::new(),
                    track,
                }),
                _ => {}
            }
        }
        _ => {}
    }
    out
}

/// How a task notification's status ends a subagent. None while it runs.
fn subagent_end(status: &str) -> Option<crate::protocol::SubState> {
    use crate::protocol::SubState;
    match status {
        "completed" => Some(SubState::Done),
        "failed" | "error" => Some(SubState::Failed),
        "cancelled" | "canceled" | "stopped" | "killed" => Some(SubState::Stopped),
        _ => None,
    }
}

/// What a finished subagent handed back. Failed or stopped, `summary` is not a
/// report, and a withheld hand-back's `summary` is notes for the model.
fn subagent_report(v: &Value) -> Option<String> {
    if v.get("status").and_then(Value::as_str) != Some("completed") {
        return None;
    }
    let report = if let Some(handback) = v.get("handback_report") {
        let text = handback.get("text").and_then(Value::as_str)?.trim();
        match handback
            .get("warning")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|w| !w.is_empty())
        {
            Some(warning) => format!("{warning}\n\n{text}"),
            None => text.to_string(),
        }
    } else if v.get("handback").and_then(Value::as_str) == Some("withheld") {
        return None;
    } else {
        v.get("summary").and_then(Value::as_str)?.trim().to_string()
    };
    (!report.is_empty()).then_some(report)
}

/// What Claude Code writes in place of a reply when the model gave none.
const CLAUDE_NO_RESPONSE: &str = "No response requested.";

/// A message Claude Code made up itself rather than the model's: its model
/// is `<synthetic>`.
fn claude_synthetic(v: &Value) -> bool {
    v.pointer("/message/model").and_then(Value::as_str) == Some("<synthetic>")
}

fn claude_text(v: &Value, state: &mut ParseState) -> Option<String> {
    // A subagent's words are its report's business, not the bot's reply.
    if from_subagent(v) {
        return None;
    }
    if v.get("type").and_then(Value::as_str) == Some("system") {
        match v.get("subtype").and_then(Value::as_str) {
            Some("compact_boundary") => {
                compact_done(state);
                return None;
            }
            // `compacting` while it runs, then `null` with a `compact_result`.
            Some("status") => {
                state.compacting = v.get("status").and_then(Value::as_str) == Some("compacting");
                return None;
            }
            _ => {}
        }
    }
    if let Some(delta) = claude_text_delta(v) {
        state.used_deltas = true;
        state.got_text = true;
        return Some(delta);
    }
    if let Some(out) = local_command_output(v) {
        state.got_text = true;
        return Some(out);
    }
    if v.get("type").and_then(Value::as_str) == Some("assistant") && claude_synthetic(v) {
        // Claude Code, not the model, wrote it: an API error or a limit it
        // says as a reply ("You've hit your 5-hour limit · ..."), or the
        // stand-in for a turn it chose not to answer. Neither is the bot's
        // answer. The error is the turn's, so a limit can hand the turn on.
        let text = assistant_message_text(v.get("message").unwrap_or(v));
        let text = text.trim();
        if !text.is_empty() && text != CLAUDE_NO_RESPONSE && state.error.is_none() {
            state.error = Some(text.to_string());
        }
        return None;
    }
    if state.used_deltas {
        return None;
    }
    if v.get("type").and_then(Value::as_str) == Some("assistant") {
        let text = assistant_message_text(v.get("message").unwrap_or(v));
        if !text.is_empty() {
            state.got_text = true;
            return Some(text);
        }
    }
    None
}

/// What a slash command such as `/compact` printed. The CLI answers it itself,
/// as a user row in this tag, and the model says nothing: without it the turn
/// ended blank, and the bot read as having ignored or hung on the request.
fn local_command_output(v: &Value) -> Option<String> {
    if v.get("type").and_then(Value::as_str) != Some("user") {
        return None;
    }
    let out = v
        .pointer("/message/content")?
        .as_str()?
        .trim()
        .strip_prefix("<local-command-stdout>")?
        .strip_suffix("</local-command-stdout>")?
        .trim();
    (!out.is_empty()).then(|| out.to_string())
}

fn claude_text_delta(v: &Value) -> Option<String> {
    let event = if v.get("type").and_then(Value::as_str) == Some("stream_event") {
        v.get("event").unwrap_or(v)
    } else {
        v
    };
    let delta = event
        .get("delta")
        .or_else(|| event.get("event").and_then(|e| e.get("delta")))?;
    let ty = delta.get("type").and_then(Value::as_str).unwrap_or("");
    if ty == "text_delta" || ty == "text" {
        let text = delta.get("text").and_then(Value::as_str)?;
        if text.is_empty() {
            None
        } else {
            Some(text.to_string())
        }
    } else {
        None
    }
}

fn assistant_message_text(message: &Value) -> String {
    let mut out = String::new();
    if let Some(arr) = message.get("content").and_then(Value::as_array) {
        for block in arr {
            if block.get("type").and_then(Value::as_str) == Some("text") {
                if let Some(t) = block.get("text").and_then(Value::as_str) {
                    out.push_str(t);
                }
            }
        }
    }
    if out.is_empty() {
        if let Some(t) = message.get("text").and_then(Value::as_str) {
            out.push_str(t);
        }
    }
    out
}

fn codex_text(v: &Value, state: &mut ParseState) -> Option<String> {
    let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
    if ty != "item.completed" && ty != "item.updated" {
        return None;
    }
    let item = v.get("item")?;
    if item.get("type").and_then(Value::as_str) != Some("agent_message") {
        return None;
    }
    let text = item.get("text").and_then(Value::as_str)?;
    if text.is_empty() {
        return None;
    }
    let item_id = item
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let same_item = state.last_codex_item.as_deref() == Some(item_id.as_str());
    if same_item && state.last_codex_text.as_deref() == Some(text) {
        return None;
    }
    // Another item is another message, not this one growing.
    state.codex_new_message = !same_item;
    state.last_codex_item = Some(item_id);
    state.last_codex_text = Some(text.to_string());
    state.got_text = true;
    Some(text.to_string())
}

fn acp_message_chunk(v: &Value) -> Option<String> {
    let method = v.get("method").and_then(Value::as_str).unwrap_or("");
    if method != "session/update" && method != "_x.ai/session/update" {
        return None;
    }
    let update = v.pointer("/params/update")?;
    if update.get("sessionUpdate").and_then(Value::as_str) != Some("agent_message_chunk") {
        return None;
    }
    update
        .pointer("/content/text")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

fn capture_session(v: &Value, state: &mut ParseState) {
    if state.session_id.is_some() {
        return;
    }
    for key in ["sessionId", "session_id", "thread_id"] {
        if let Some(id) = v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()) {
            state.session_id = Some(id.to_string());
            return;
        }
    }
    if let Some(id) = v
        .pointer("/params/sessionId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        if state.grok_sessions.contains_key(id) || state.grok_pending.contains_key(id) {
            return;
        }
        state.session_id = Some(id.to_string());
    }
}

fn json_error(v: &Value) -> Option<String> {
    let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
    if ty == "error" || ty == "turn.failed" {
        return v
            .get("message")
            .or_else(|| v.pointer("/error/message"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .or_else(|| Some("CLI error".into()));
    }
    if v.get("is_error").and_then(Value::as_bool) == Some(true) {
        return v
            .get("result")
            .or_else(|| v.get("message"))
            .and_then(Value::as_str)
            .map(|s| s.to_string());
    }
    None
}

pub fn strip_tui_noise(input: &str) -> String {
    let mut out = String::new();
    for line in input.replace('\r', "\n").lines() {
        if is_tui_noise_line(line) {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line.trim_end());
    }
    out.trim().to_string()
}

fn is_tui_noise_line(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    const PATTERNS: &[&str] = &[
        "starting session",
        "opt out",
        "opt-out",
        "? for shortcuts",
        "press ctrl",
        "ctrl+",
        "shift+tab",
        "to also allow",
        "mcp server",
        "mcp servers",
        "connected to mcp",
        "welcome to grok",
        "welcome to claude",
        "open in browser",
        "https://grok",
        "do you want to use",
        "spinner",
    ];
    if PATTERNS.iter().any(|p| lower.contains(p)) {
        return true;
    }
    let stripped: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    stripped.chars().all(|c| {
        matches!(
            c,
            '⠋' | '⠙' | '⠹' | '⠸' | '⠼' | '⠴' | '⠦' | '⠧' | '⠇' | '⠏' | '.' | '•'
        )
    })
}

pub fn new_cli_uuid() -> String {
    let mut b = [0u8; 16];
    fill_random(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

fn fill_random(buf: &mut [u8]) {
    if getrandom::fill(buf).is_ok() {
        return;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let mut n = nanos ^ (pid << 64) ^ nanos.rotate_left(17);
    for b in buf {
        *b = (n & 0xff) as u8;
        n = n.wrapping_mul(6364136223846793005).wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::process::CommandExt;

    fn grok_line(line: &str) -> (Option<String>, ParseState) {
        let mut st = ParseState::default();
        let chunk = ingest_line(CliKind::Grok, line, &mut st);
        (chunk, st)
    }

    /// What `claude -p --resume <missing>` prints, in both modes: one `result`
    /// and nothing else. That line alone does not say the prompt was read; any
    /// other line, or an error after a turn ran, does.
    #[test]
    fn a_resume_error_alone_is_not_the_prompt_being_read() {
        let lost = r#"{"type":"result","subtype":"error_during_execution","duration_ms":0,"is_error":true,"num_turns":0,"errors":["No conversation found with session ID: 0000"]}"#;
        assert!(is_preamble_line(lost));
        assert!(is_preamble_line(r#"{"type":"error","message":"Internal error"}"#));
        for read in [
            r#"{"type":"system","subtype":"init","session_id":"s"}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hi"}]}}"#,
            r#"{"type":"result","subtype":"error_during_execution","is_error":true,"num_turns":3}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"num_turns":1}"#,
            "plain text",
            "",
        ] {
            assert!(!is_preamble_line(read), "{read}");
        }
    }

    #[test]
    fn only_a_cli_that_streams_from_the_start_has_a_first_output_limit() {
        assert_eq!(first_output_limit(CliKind::Grok), Some(Duration::from_secs(15)));
        assert_eq!(first_output_limit(CliKind::Claude), Some(Duration::from_secs(30)));
        assert_eq!(first_output_limit(CliKind::Codex), Some(Duration::from_secs(30)));
        // gemini, agy, copilot and opencode print only the answer.
        for program in ["gemini", "agy", "copilot", "opencode", "/usr/local/bin/my-bot"] {
            assert_eq!(first_output_limit(CliKind::from_program(program)), None, "{program}");
        }
    }

    /// A shell in its own group, as a turn's CLI runs, once it printed `ready`.
    #[cfg(unix)]
    fn group_shell(script: &str) -> (Child, BufReader<std::process::ChildStdout>) {
        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .stdout(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "ready");
        (child, out)
    }

    /// grok closes its session and its `monitor` tasks on SIGTERM. Killed
    /// outright, it left a session no resume could open.
    #[cfg(unix)]
    #[test]
    fn a_stop_lets_the_cli_close_before_the_kill() {
        let dir = std::env::temp_dir().join(format!("crew-stop-grace-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let closed = dir.join("closed");
        let (mut child, _out) = group_shell(&format!(
            "trap 'echo saved > \"{}\"; exit 0' TERM; echo ready; while :; do sleep 0.05; done",
            closed.display()
        ));
        let started = Instant::now();
        kill_all(&mut child);
        assert_eq!(fs::read_to_string(&closed).unwrap().trim(), "saved");
        assert!(started.elapsed() < STOP_GRACE, "{:?}", started.elapsed());
        let _ = fs::remove_dir_all(&dir);
    }

    /// The CLI is gone, and what it left in its group that would not stop goes too.
    #[cfg(unix)]
    #[test]
    fn what_the_cli_leaves_in_its_group_is_killed() {
        let (mut child, mut out) =
            group_shell("(trap '' TERM; exec sleep 30) & echo ready; echo $!; wait");
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let stray: libc::pid_t = line.trim().parse().unwrap();
        kill_all(&mut child);
        let deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { libc::kill(stray, 0) } == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_ne!(unsafe { libc::kill(stray, 0) }, 0, "the stray outlived the stop");
    }

    #[test]
    fn turn_end_is_each_clis_own_event() {
        let end = |cli, line: &str| is_turn_end(cli, &serde_json::from_str(line).unwrap());
        assert!(end(CliKind::Grok, r#"{"type":"end"}"#));
        assert!(end(CliKind::Claude, r#"{"type":"result","subtype":"success"}"#));
        assert!(end(CliKind::Codex, r#"{"type":"turn.completed"}"#));
        // a failed codex turn has no text, so it waits for exit to post the error
        assert!(!end(CliKind::Codex, r#"{"type":"turn.failed"}"#));
        assert!(!end(CliKind::Claude, r#"{"type":"assistant"}"#));
        assert!(!end(CliKind::Other, r#"{"type":"end"}"#));
    }

    #[test]
    fn other_keeps_lines_that_look_like_json() {
        assert_eq!(other_reply_line(CliKind::Other, "[see](url)"), Some("[see](url)"));
        assert_eq!(
            other_reply_line(CliKind::Other, r#"{"a":1}"#),
            Some(r#"{"a":1}"#)
        );
        assert_eq!(other_reply_line(CliKind::Other, "  "), None);
        assert_eq!(other_reply_line(CliKind::Grok, "hello"), None);
        let mut state = ParseState::default();
        assert!(ingest_line(CliKind::Other, r#"{"session_id":"abc"}"#, &mut state).is_none());
        assert!(state.session_id.is_none());
    }

    #[test]
    fn dead_session_ids_are_dropped() {
        let id = "00000000-0000-4000-8000-000000000000";
        // fresh id + failed turn -> the CLI never wrote that session
        assert!(session_is_dead(
            false,
            Some("CLI exited with status 1"),
            true,
            None
        ));
        // stale stored id, in each CLI's own wording -> start over
        for err in [
            "No conversation found with session ID: 00000000-0000-4000-8000-000000000000",
            "Error: thread/resume failed: no rollout found for thread id \
             00000000-0000-4000-8000-000000000000 (code -32600)",
            "Session \"00000000-0000-4000-8000-000000000000\" not found locally, \
             restoring conversation from remote...",
        ] {
            assert!(session_is_dead(false, Some(err), false, Some(id)), "{err}");
        }
        // resumed session that failed for another reason -> keep the history
        assert!(!session_is_dead(
            false,
            Some("overloaded_error"),
            false,
            Some(id)
        ));
        // got a reply -> always keep
        assert!(!session_is_dead(true, Some("warning"), true, Some(id)));
        assert!(!session_is_dead(false, None, true, None));
    }

    #[test]
    fn grok_streaming_json_text_and_session() {
        let (chunk, _) = grok_line(r#"{"type":"thought","data":"planning"}"#);
        assert!(chunk.is_none());
        let (chunk, _) = grok_line(r#"{"type":"text","data":"Hello"}"#);
        assert_eq!(chunk.as_deref(), Some("Hello"));
        let (chunk, st) =
            grok_line(r#"{"type":"end","sessionId":"abc-123","stopReason":"end_turn"}"#);
        assert!(chunk.is_none());
        assert_eq!(st.session_id.as_deref(), Some("abc-123"));
    }

    fn grok_message(text: &str) -> String {
        format!(
            r#"{{"method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"{text}"}}}}}}}}"#
        )
    }

    #[test]
    fn grok_compact_does_not_repeat_the_message_on_screen() {
        let mut st = ParseState::default();
        let said = "남은 두 건을 이어서 보겠습니다.";
        let first = ingest_line(CliKind::Grok, &grok_message(said), &mut st);
        assert_eq!(first.as_deref(), Some(said));
        ingest_line(
            CliKind::Grok,
            r#"{"type":"tool_call","toolCallId":"1","toolName":"grep"}"#,
            &mut st,
        );
        assert!(ingest_line(
            CliKind::Grok,
            r#"{"method":"_x.ai/session/update","params":{"update":{"sessionUpdate":"auto_compact_completed"}}}"#,
            &mut st,
        )
        .is_none());
        assert!(ingest_line(CliKind::Grok, &grok_message(said), &mut st).is_none());
        let next = ingest_line(CliKind::Grok, &grok_message("원인을 찾았습니다."), &mut st);
        assert_eq!(next.as_deref(), Some("\n\n원인을 찾았습니다."));
    }

    #[test]
    fn grok_compact_keeps_only_the_new_tail() {
        let mut st = ParseState::default();
        let said = "남은 두 건을 이어서 보겠습니다.";
        ingest_line(CliKind::Grok, &grok_message(said), &mut st);
        ingest_line(
            CliKind::Grok,
            r#"{"method":"session/update","params":{"update":{"sessionUpdate":"auto_compact_started"}}}"#,
            &mut st,
        );
        let grown = format!("{said} 코드에서 찾았습니다.");
        let next = ingest_line(CliKind::Grok, &grok_message(&grown), &mut st);
        assert_eq!(next.as_deref(), Some(" 코드에서 찾았습니다."));
    }

    fn grok_tokens(st: &mut ParseState, parts: &[&str]) -> String {
        let mut out = String::new();
        for part in parts {
            let line = format!(r#"{{"type":"text","data":"{part}"}}"#);
            if let Some(chunk) = ingest_line(CliKind::Grok, &line, st) {
                out.push_str(&chunk);
            }
        }
        out
    }

    #[test]
    fn grok_compact_drops_a_replay_that_arrives_as_tokens() {
        let mut st = ParseState::default();
        let parts = ["남은", " 두", " 건을", " 보겠습니다", "."];
        assert_eq!(grok_tokens(&mut st, &parts), "남은 두 건을 보겠습니다.");
        ingest_line(
            CliKind::Grok,
            r#"{"type":"tool_call","toolCallId":"1","toolName":"grep"}"#,
            &mut st,
        );
        assert!(ingest_line(
            CliKind::Grok,
            r#"{"type":"auto_compact_completed","tokens_before":1,"tokens_after":1}"#,
            &mut st,
        )
        .is_none());
        assert_eq!(grok_tokens(&mut st, &["\n\n"]), "");
        assert_eq!(grok_tokens(&mut st, &parts), "");
        assert_eq!(
            grok_tokens(&mut st, &[" 원인을", " 찾았습니다."]),
            "\n\n 원인을 찾았습니다."
        );
    }

    #[test]
    fn grok_compact_shows_a_different_sentence_from_its_first_new_token() {
        let mut st = ParseState::default();
        assert_eq!(grok_tokens(&mut st, &["남은", " 두 건"]), "남은 두 건");
        ingest_line(
            CliKind::Grok,
            r#"{"type":"auto_compact_completed"}"#,
            &mut st,
        );
        assert_eq!(
            grok_tokens(&mut st, &["남은", " 일을", " 합니다."]),
            "남은 일을 합니다."
        );
    }

    /// A background notice is another reply in the same process. Without a
    /// blank line it runs into the period of the reply that just finished.
    #[test]
    fn grok_reply_after_turn_completed_starts_a_new_balloon() {
        let mut st = ParseState::default();
        let said = "라이너 상태와 커밋은 그대로 두었습니다.";
        assert_eq!(
            ingest_line(CliKind::Grok, &grok_message(said), &mut st).as_deref(),
            Some(said)
        );
        assert!(ingest_line(
            CliKind::Grok,
            r#"{"method":"_x.ai/session/update","params":{"update":{"sessionUpdate":"turn_completed"}}}"#,
            &mut st,
        )
        .is_none());
        let next = ingest_line(
            CliKind::Grok,
            r#"{"method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"앞에서 실패한 첫 서버 기동이 뒤늦게 종료 알림으로 도착한 것입니다.\n실측 숫자는 바로 위 결과 그대로입니다."}}}}"#,
            &mut st,
        );
        assert_eq!(
            next.as_deref(),
            Some(
                "\n\n앞에서 실패한 첫 서버 기동이 뒤늦게 종료 알림으로 도착한 것입니다.\n실측 숫자는 바로 위 결과 그대로입니다."
            )
        );
        // The rest of that reply stays on the balloon the break opened.
        assert_eq!(
            ingest_line(CliKind::Grok, &grok_message(" 이어서."), &mut st).as_deref(),
            Some(" 이어서.")
        );

        let mut fresh = ParseState::default();
        assert!(ingest_line(
            CliKind::Grok,
            r#"{"type":"turn_completed"}"#,
            &mut fresh,
        )
        .is_none());
        assert_eq!(
            ingest_line(CliKind::Grok, &grok_message("첫 문장."), &mut fresh).as_deref(),
            Some("첫 문장.")
        );
    }

    #[test]
    fn grok_keeps_a_repeated_sentence_when_nothing_compacted() {
        let mut st = ParseState::default();
        let said = "다시 말합니다.";
        assert_eq!(
            ingest_line(CliKind::Grok, &grok_message(said), &mut st).as_deref(),
            Some(said)
        );
        ingest_line(
            CliKind::Grok,
            r#"{"type":"tool_call","toolCallId":"1","toolName":"grep"}"#,
            &mut st,
        );
        assert_eq!(
            ingest_line(CliKind::Grok, &grok_message(said), &mut st).as_deref(),
            Some("\n\n다시 말합니다.")
        );
    }

    #[test]
    fn grok_ignores_tool_and_mcp_events() {
        let (chunk, _) =
            grok_line(r#"{"type":"tool_call","toolCallId":"1","title":"MCP","toolName":"mcp"}"#);
        assert!(chunk.is_none());
        let (chunk, _) = grok_line(r#"{"type":"available_commands","commands":["help"]}"#);
        assert!(chunk.is_none());
    }

    #[test]
    fn subagent_reply_stays_out_of_the_chat() {
        let mut st = ParseState::default();
        let d = ingest_line(
            CliKind::Grok,
            r#"{"type":"text","data":"I'll start the review."}"#,
            &mut st,
        );
        assert_eq!(d.as_deref(), Some("I'll start the review."));
        ingest_line(
            CliKind::Grok,
            r#"{"type":"tool_call","toolCallId":"call-1","toolName":"spawn_subagent","status":"pending"}"#,
            &mut st,
        );
        // An in-progress update has no status. It must not open the chat again.
        ingest_line(
            CliKind::Grok,
            r#"{"type":"tool_call_update","toolCallId":"call-1","status":null}"#,
            &mut st,
        );
        assert!(ingest_line(
            CliKind::Grok,
            r#"{"type":"thought","data":"checking the diff"}"#,
            &mut st
        )
        .is_none());
        assert!(ingest_line(
            CliKind::Grok,
            r#"{"type":"text","data":"I'll review the diff."}"#,
            &mut st
        )
        .is_none());
        assert!(ingest_line(
            CliKind::Grok,
            r#"{"type":"text","data":"Review notes are at /tmp/x.md."}"#,
            &mut st
        )
        .is_none());
        ingest_line(
            CliKind::Grok,
            r#"{"type":"tool_call_update","toolCallId":"call-1","status":"completed"}"#,
            &mut st,
        );
        let d = ingest_line(
            CliKind::Grok,
            r#"{"type":"text","data":"리뷰가 끝났습니다."}"#,
            &mut st,
        );
        assert_eq!(d.as_deref(), Some("\n\n리뷰가 끝났습니다."));
    }

    #[test]
    fn parallel_subagents_hide_text_until_the_last_finishes() {
        let mut st = ParseState::default();
        ingest_line(
            CliKind::Grok,
            r#"{"type":"tool_call","toolCallId":"a","toolName":"spawn_subagent"}"#,
            &mut st,
        );
        ingest_line(
            CliKind::Grok,
            r#"{"type":"tool_call","toolCallId":"b","toolName":"spawn_subagent"}"#,
            &mut st,
        );
        ingest_line(
            CliKind::Grok,
            r#"{"type":"tool_call_update","toolCallId":"a","status":"completed"}"#,
            &mut st,
        );
        assert!(ingest_line(
            CliKind::Grok,
            r#"{"type":"text","data":"still reviewing"}"#,
            &mut st
        )
        .is_none());
        ingest_line(
            CliKind::Grok,
            r#"{"type":"tool_call_update","toolCallId":"b","status":"failed"}"#,
            &mut st,
        );
        let d = ingest_line(
            CliKind::Grok,
            r#"{"type":"text","data":"둘 다 끝났습니다."}"#,
            &mut st,
        );
        assert_eq!(d.as_deref(), Some("둘 다 끝났습니다."));
    }

    #[test]
    fn a_grok_subagent_opens_a_side_chat() {
        fn take(st: &mut ParseState, line: &str) -> Vec<SubagentNote> {
            let v: Value = serde_json::from_str(line).unwrap();
            plain(grok_subagent_notes(&v, st))
        }
        let mut st = ParseState::default();
        let earlier = r#"{"method":"session/update","params":{"sessionId":"parent-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"PR을 올렸습니다."}}}}"#;
        assert_eq!(
            ingest_line(CliKind::Grok, earlier, &mut st).as_deref(),
            Some("PR을 올렸습니다.")
        );
        let spawn = r#"{"method":"session/update","params":{"sessionId":"parent-1","update":{"sessionUpdate":"tool_call","toolCallId":"call-1","title":"spawn_subagent","rawInput":{"description":"[reviewer] pr #1297","prompt":"Review the diff.","cwd":"/work/app"}}}}"#;
        assert_eq!(
            take(&mut st, spawn),
            [note(
                "call-1",
                "to:sub:call-1:[reviewer] pr #1297",
                "Review the diff."
            )]
        );
        assert!(ingest_line(CliKind::Grok, spawn, &mut st).is_none());
        // The ACP title is the spawn, so untagged text stays hidden.
        assert!(ingest_line(
            CliKind::Grok,
            r#"{"type":"text","data":"still in the child"}"#,
            &mut st
        )
        .is_none());
        let child = r#"{"method":"session/update","params":{"sessionId":"child-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"I'll review the diff first."}}}}"#;
        assert_eq!(
            take(&mut st, child),
            [note(
                "call-1/report",
                "sub:call-1:[reviewer] pr #1297",
                "I'll review the diff first."
            )]
        );
        assert!(ingest_line(CliKind::Grok, child, &mut st).is_none());
        let bg = r#"{"method":"session/update","params":{"sessionId":"parent-1","update":{"sessionUpdate":"tool_call_update","toolCallId":"call-1","status":"completed","content":[{"type":"content","content":{"type":"text","text":"moved to the background\nsubagent_id: child-1\n"}}]}}}"#;
        assert!(take(&mut st, bg).is_empty());
        assert!(ingest_line(CliKind::Grok, bg, &mut st).is_none());
        let review = "Review notes are in /tmp/notes.md.\n\nTwo bugs remain.";
        let child_review = format!(
            r#"{{"method":"session/update","params":{{"sessionId":"child-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":{}}}}}}}}}"#,
            serde_json::to_string(review).unwrap()
        );
        let expect = format!("I'll review the diff first.\n\n{review}");
        assert_eq!(
            take(&mut st, &child_review),
            [note(
                "call-1/report",
                "sub:call-1:[reviewer] pr #1297",
                &expect
            )]
        );
        assert!(ingest_line(CliKind::Grok, &child_review, &mut st).is_none());
        let finished = format!(
            r#"{{"method":"session/update","params":{{"sessionId":"parent-1","update":{{"sessionUpdate":"subagent_finished","child_session_id":"child-1","status":"completed","output":{}}}}}}}"#,
            serde_json::to_string(review).unwrap()
        );
        assert!(take(&mut st, &finished).is_empty());
        ingest_line(
            CliKind::Grok,
            r#"{"type":"tool_call","toolCallId":"read-1","toolName":"read_file"}"#,
            &mut st,
        );
        let parent = r#"{"method":"session/update","params":{"sessionId":"parent-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"리뷰가 끝났습니다."}}}}"#;
        assert!(take(&mut st, parent).is_empty());
        assert_eq!(
            ingest_line(CliKind::Grok, parent, &mut st).as_deref(),
            Some("\n\n리뷰가 끝났습니다.")
        );
        assert!(!st.spoken.contains("Review notes"));
        assert_eq!(st.session_id.as_deref(), Some("parent-1"));
    }

    #[test]
    fn a_finished_grok_subagent_reads_its_session_utterances() {
        let root = std::env::temp_dir().join(format!("crew-grok-sub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cwd = "/work/app";
        let dir = root.join(encode_component(cwd)).join("child-1");
        std::fs::create_dir_all(&dir).unwrap();
        let line1 = r#"{"method":"session/update","params":{"sessionId":"child-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"I'll review the diff first."}}}}"#;
        let line2 = r#"{"method":"session/update","params":{"sessionId":"child-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Review notes are in /tmp/notes.md."}}}}"#;
        std::fs::write(dir.join("updates.jsonl"), format!("{line1}\n{line2}\n")).unwrap();

        fn take(st: &mut ParseState, line: &str) -> Vec<SubagentNote> {
            let v: Value = serde_json::from_str(line).unwrap();
            plain(grok_subagent_notes(&v, st))
        }
        let mut st = ParseState::default();
        st.grok_sessions_root = root.clone();
        // An explicit spawn directory wins over the process directory.
        st.grok_cwd = "/other".into();
        take(&mut st, r#"{"method":"session/update","params":{"sessionId":"parent-1","update":{"sessionUpdate":"tool_call","toolCallId":"call-1","title":"spawn_subagent","rawInput":{"description":"reviewer","prompt":"Review.","cwd":"/work/app"}}}}"#);
        let finished = r#"{"method":"session/update","params":{"sessionId":"parent-1","update":{"sessionUpdate":"subagent_finished","child_session_id":"child-1","subagent_id":"child-1","status":"completed","output":"Review notes are in /tmp/notes.md."}}}"#;
        assert_eq!(
            take(&mut st, finished),
            [note(
                "call-1/report",
                "sub:call-1:reviewer",
                "I'll review the diff first.\n\nReview notes are in /tmp/notes.md."
            )]
        );
        assert!(take(&mut st, finished).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_spawn_without_cwd_reads_the_process_directory() {
        let root = std::env::temp_dir().join(format!(
            "crew-grok-sub-fallback-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let cwd = "/work/app";
        let dir = root.join(encode_component(cwd)).join("child-2");
        std::fs::create_dir_all(&dir).unwrap();
        let line1 = r#"{"method":"session/update","params":{"sessionId":"child-2","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Looking at the diff."}}}}"#;
        let line2 = r#"{"method":"session/update","params":{"sessionId":"child-2","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"The report is ready."}}}}"#;
        std::fs::write(dir.join("updates.jsonl"), format!("{line1}\n{line2}\n")).unwrap();

        fn take(st: &mut ParseState, line: &str) -> Vec<SubagentNote> {
            let v: Value = serde_json::from_str(line).unwrap();
            plain(grok_subagent_notes(&v, st))
        }
        let mut st = ParseState::default();
        st.grok_sessions_root = root.clone();
        st.grok_cwd = cwd.into();
        take(&mut st, r#"{"method":"session/update","params":{"sessionId":"parent-1","update":{"sessionUpdate":"tool_call","toolCallId":"call-2","title":"spawn_subagent","rawInput":{"description":"reviewer","prompt":"Review.","background":false}}}}"#);
        let finished = r#"{"method":"session/update","params":{"sessionId":"parent-1","update":{"sessionUpdate":"subagent_finished","child_session_id":"child-2","status":"completed","output":"The report is ready."}}}"#;
        assert_eq!(
            take(&mut st, finished),
            [note(
                "call-2/report",
                "sub:call-2:reviewer",
                "Looking at the diff.\n\nThe report is ready."
            )]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Two background children. Grok completes the spawn when it starts, then
    /// copies each child's sentences onto the parent stdout as plain text.
    #[test]
    fn background_children_keep_their_words_out_of_the_parent() {
        let root = std::env::temp_dir().join(format!("crew-grok-bg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cwd = "/work/app";
        let line_a = "I'll review the PR diff against the daemon note strings and then write findings.";
        let line_b =
            "I'll review PR 109 against the intended single pending card behavior in the diff.";
        let parent_mid = "부모는 둘을 기다리는 동안 이 문장만 말합니다.";
        for (sid, text) in [("child-a", line_a), ("child-b", line_b)] {
            let dir = root.join(encode_component(cwd)).join(sid);
            std::fs::create_dir_all(&dir).unwrap();
            let chunk = serde_json::json!({
                "method": "session/update",
                "params": {
                    "sessionId": sid,
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": text}
                    }
                }
            });
            std::fs::write(dir.join("updates.jsonl"), format!("{chunk}\n")).unwrap();
        }

        fn drive(st: &mut ParseState, line: &str) -> (Vec<SubagentNote>, Option<String>) {
            let v: Value = serde_json::from_str(line).unwrap();
            let notes = grok_subagent_notes(&v, st);
            let text = ingest_line(CliKind::Grok, line, st);
            (notes, text)
        }
        fn acp(update: Value) -> String {
            serde_json::json!({
                "method": "session/update",
                "params": {"sessionId": "parent-1", "update": update}
            })
            .to_string()
        }

        let mut st = ParseState::default();
        st.grok_sessions_root = root.clone();
        st.grok_cwd = cwd.into();
        let mut reports = Vec::new();

        let (_, said) = drive(
            &mut st,
            &acp(serde_json::json!({
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "리뷰를 시작하겠습니다."}
            })),
        );
        assert_eq!(said.as_deref(), Some("리뷰를 시작하겠습니다."));

        for (id, desc) in [("call-a", "[reviewer] pr A"), ("call-b", "[reviewer] pr B")] {
            let (notes, _) = drive(
                &mut st,
                &acp(serde_json::json!({
                    "sessionUpdate": "tool_call",
                    "toolCallId": id,
                    "title": "spawn_subagent",
                    "rawInput": {"description": desc, "prompt": "Review."}
                })),
            );
            reports.extend(notes);
        }
        for (id, sid) in [("call-a", "child-a"), ("call-b", "child-b")] {
            let (notes, text) = drive(
                &mut st,
                &acp(serde_json::json!({
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": id,
                    "status": "completed",
                    "content": [{"type": "content", "content": {"type": "text", "text": format!("Subagent started in background.\nsubagent_id: {sid}\n")}}]
                })),
            );
            assert!(text.is_none());
            reports.extend(notes);
        }
        for (sid, desc) in [("child-a", "[reviewer] pr A"), ("child-b", "[reviewer] pr B")] {
            let (notes, _) = drive(
                &mut st,
                &acp(serde_json::json!({
                    "sessionUpdate": "subagent_spawned",
                    "child_session_id": sid,
                    "subagent_id": sid,
                    "description": desc
                })),
            );
            reports.extend(notes);
        }

        for text in [line_a, line_b] {
            let line = serde_json::json!({"type": "text", "data": text}).to_string();
            let (_, got) = drive(&mut st, &line);
            assert!(got.is_none(), "{text}");
        }
        let (_, got) = drive(
            &mut st,
            &serde_json::json!({"type": "text", "data": parent_mid}).to_string(),
        );
        let got = got.unwrap_or_default();
        assert!(got.contains(parent_mid), "{got}");
        assert!(!got.contains(line_a), "{got}");
        assert!(!got.contains(line_b), "{got}");
        assert!(st.spoken.contains(parent_mid));
        assert!(!st.spoken.contains(line_a));
        assert!(!st.spoken.contains(line_b));

        let (_, live_text) = drive(
            &mut st,
            &acp(serde_json::json!({
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": "검사는 따로 봅니다."}
            })),
        );
        assert_eq!(live_text.as_deref(), Some("검사는 따로 봅니다."));

        let finished = |sid: &str, output: &str| {
            acp(serde_json::json!({
                "sessionUpdate": "subagent_finished",
                "child_session_id": sid,
                "subagent_id": sid,
                "status": "completed",
                "output": output
            }))
        };
        let (notes, released) = drive(&mut st, &finished("child-a", line_a));
        reports.extend(notes);
        assert!(released.is_none());
        let (notes, released) = drive(&mut st, &finished("child-b", line_b));
        reports.extend(notes);
        let released = released.unwrap_or_default();
        assert!(!released.contains(parent_mid), "{released}");
        assert!(!released.contains("I'll review"), "{released}");
        assert!(!st.spoken.contains(line_a));
        assert!(!st.spoken.contains(line_b));
        assert!(st.spoken.contains(parent_mid));
        let side = reports
            .iter()
            .filter(|note| note.from.starts_with("sub:"))
            .map(|note| note.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(side.contains(line_a), "{side}");
        assert!(side.contains(line_b), "{side}");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn drive_grok(st: &mut ParseState, line: &str) -> Option<String> {
        let v: Value = serde_json::from_str(line).unwrap();
        let _ = grok_subagent_notes(&v, st);
        ingest_line(CliKind::Grok, line, st)
    }

    fn grok_session(id: &str) -> HeadlessSession {
        HeadlessSession {
            id: id.to_string(),
            name: id.to_string(),
            cmd: vec!["grok".to_string()],
            cwd: std::path::PathBuf::from("/tmp"),
            inner: std::sync::Mutex::new(HeadlessInner {
                status: crate::protocol::AgentStatus::Working,
                last_output: std::time::Instant::now(),
                seq: 0,
                cols: 80,
                rows: 24,
                session_id: None,
                child: None,
                generation: 0,
                interrupted: false,
                in_flight: None,
                first_output_timeout: None,
                watch: Vec::new(),
                live: None,
                live_turn: false,
                user_turns: 0,
                asker: None,
                for_user: true,
                floor: Default::default(),
                floor_waits: Vec::new(),
                rest_close: None,
            }),
            route_gate: Mutex::new(()),
        }
    }

    /// A session is trusted only in the folder it was opened in. One saved
    /// before the folder was kept has no folder, and still resumes.
    #[cfg(unix)]
    #[test]
    fn a_session_knows_its_folder() {
        paths::testing::with_home("session-at", || {
            save_session("bot", "sess-1", Path::new("/work/a")).unwrap();
            assert_eq!(load_session("bot").as_deref(), Some("sess-1"));
            assert!(!session_moved("bot", Path::new("/work/a")));
            assert!(session_moved("bot", Path::new("/work/b")));

            // A link to the same folder is the same folder.
            let real = paths::home_dir().join("real");
            fs::create_dir_all(&real).unwrap();
            let link = paths::home_dir().join("link");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            save_session("bot", "sess-1", &real).unwrap();
            assert!(!session_moved("bot", &link));

            fs::write(paths::cli_session_path("bot"), "sess-old\n").unwrap();
            assert_eq!(load_session("bot").as_deref(), Some("sess-old"));
            assert!(!session_moved("bot", Path::new("/work/b")));

            clear_session("bot");
            assert!(!session_moved("bot", Path::new("/work/a")));
        });
    }

    /// A turn that lost the race with reset must not write the session back.
    #[test]
    fn save_session_skips_a_turn_reset_already_took() {
        paths::testing::with_home("save-stale", || {
            let session = grok_session("bot");
            let cwd = Path::new("/tmp");
            assert!(save_session_if_current(&session, 0, "sess-1", cwd));
            assert_eq!(load_session("bot").as_deref(), Some("sess-1"));
            session.inner.lock().unwrap().generation = 1;
            clear_session("bot");
            assert!(load_session("bot").is_none());
            assert!(!save_session_if_current(&session, 0, "sess-1", cwd));
            assert!(load_session("bot").is_none());
            assert_eq!(
                session.inner.lock().unwrap().session_id.as_deref(),
                Some("sess-1")
            );
        });
    }

    /// The pid file is what a new daemon reaps. A reused pid, whose group is
    /// no longer the one we started, is left alone.
    #[cfg(unix)]
    #[test]
    fn reap_kills_a_recorded_group_and_spares_a_mismatched_one() {
        paths::testing::with_home("reap-cli", || {
            let mut child = Command::new("sleep")
                .arg("30")
                .process_group(0)
                .spawn()
                .unwrap();
            let pid = child.id();
            remember_live_cli("bot", pid);
            reap_orphaned_clis();
            let status = child.wait().unwrap();
            assert!(!status.success(), "{status}");
            let left = fs::read_to_string(live_cli_path()).unwrap_or_default();
            assert!(left.is_empty() || left == "[]", "{left}");

            let mut other = Command::new("sleep")
                .arg("30")
                .process_group(0)
                .spawn()
                .unwrap();
            let opid = other.id();
            remember_live_cli("bot", opid);
            let raw = fs::read_to_string(live_cli_path()).unwrap();
            let mut list: Vec<LiveCliPid> = serde_json::from_str(&raw).unwrap();
            list[0].pgid = 1;
            fs::write(live_cli_path(), serde_json::to_string(&list).unwrap()).unwrap();
            reap_orphaned_clis();
            assert!(other.try_wait().unwrap().is_none());
            let _ = other.kill();
            let _ = other.wait();
        });
    }

    /// A later update can repeat `subagent_id` and the word "background" in the
    /// prompt. That is the child finishing. The parent sentence is already out.
    #[test]
    fn a_background_word_outside_the_start_notice_closes_the_call() {
        let mut st = ParseState::default();
        let parent = "부모는 이 문장을 자식이 도는 동안 봅니다. 길이를 넉넉히 잡습니다.";
        drive_grok(
            &mut st,
            &serde_json::json!({
                "type": "tool_call",
                "toolCallId": "call-a",
                "title": "spawn_subagent",
                "rawInput": {"description": "rev", "prompt": "Review."}
            })
            .to_string(),
        );
        drive_grok(
            &mut st,
            &serde_json::json!({
                "type": "tool_call_update",
                "toolCallId": "call-a",
                "status": "completed",
                "content": [{"type": "content", "content": {"type": "text", "text": "Subagent started in background.\nsubagent_id: child-a\n"}}]
            })
            .to_string(),
        );
        assert!(st.background_calls.contains("call-a"));
        let shown = drive_grok(
            &mut st,
            &serde_json::json!({"type": "text", "data": parent}).to_string(),
        )
        .unwrap_or_default();
        assert!(shown.contains(parent), "{shown}");
        assert!(st.spoken.contains(parent));
        assert!(st.background_calls.contains("call-a"));
        let released = drive_grok(
            &mut st,
            &serde_json::json!({
                "type": "tool_call_update",
                "toolCallId": "call-a",
                "status": "completed",
                "subagent_id": "child-a",
                "rawInput": {"prompt": "Run this in the background."},
                "content": [{"type": "content", "content": {"type": "text", "text": "The review is finished."}}]
            })
            .to_string(),
        )
        .unwrap_or_default();
        assert!(!released.contains(parent), "{released}");
        assert!(st.background_calls.is_empty());
        assert!(st.open_subagents.is_empty());
    }

    /// Grok's `text` events are tokens. The space is on the token, and a
    /// background child must not be a reason to trim it off.
    #[test]
    fn background_text_tokens_keep_the_space_on_the_token() {
        let mut st = ParseState::default();
        drive_grok(
            &mut st,
            &serde_json::json!({
                "type": "tool_call",
                "toolCallId": "call-a",
                "title": "spawn_subagent",
                "rawInput": {"description": "rev", "prompt": "Review."}
            })
            .to_string(),
        );
        drive_grok(
            &mut st,
            &serde_json::json!({
                "type": "tool_call_update",
                "toolCallId": "call-a",
                "status": "completed",
                "content": [{"type": "content", "content": {"type": "text", "text": "Subagent started in background.\nsubagent_id: child-a\n"}}]
            })
            .to_string(),
        );
        assert!(st.background_calls.contains("call-a"));
        let child = "The return path is careful, but the guard updates only on render.";
        st.grok_child_lines.insert(child.to_string());
        let mut spoken = String::new();
        for token in ["The", " return", " path", " ", "is", "\n", "careful."] {
            let got = drive_grok(
                &mut st,
                &serde_json::json!({"type": "text", "data": token}).to_string(),
            )
            .unwrap_or_default();
            spoken.push_str(&got);
        }
        assert_eq!(spoken, "The return path is\ncareful.");
        let mixed = format!("부모입니다. {child} 이어서 말합니다.");
        let got = drive_grok(
            &mut st,
            &serde_json::json!({"type": "text", "data": mixed}).to_string(),
        )
        .unwrap_or_default();
        assert!(!got.contains("return path"), "{got}");
        assert!(got.contains("부모입니다."), "{got}");
        assert!(got.contains("이어서 말합니다."), "{got}");
    }

    /// A second copy of the spawn call must not pull it back to the foreground,
    /// where the parent's sentence would be dropped.
    #[test]
    fn a_repeated_spawn_call_shows_parent_text() {
        let mut st = ParseState::default();
        let parent = "부모 문장은 호출이 다시 와도 바로 보입니다.";
        let spawn = serde_json::json!({
            "type": "tool_call",
            "toolCallId": "call-a",
            "title": "spawn_subagent",
            "rawInput": {"description": "rev", "prompt": "Review."}
        })
        .to_string();
        drive_grok(&mut st, &spawn);
        drive_grok(
            &mut st,
            &serde_json::json!({
                "type": "tool_call_update",
                "toolCallId": "call-a",
                "status": "completed",
                "rawOutput": {"type": "Text", "text": "Subagent started in background.\nsubagent_id: child-a\n"}
            })
            .to_string(),
        );
        drive_grok(&mut st, &spawn);
        let shown = drive_grok(
            &mut st,
            &serde_json::json!({"type": "text", "data": parent}).to_string(),
        )
        .unwrap_or_default();
        assert!(shown.contains(parent), "{shown}");
        assert!(st.spoken.contains(parent));
        assert!(st.background_calls.contains("call-a"));
        let released = drive_grok(
            &mut st,
            &serde_json::json!({
                "method": "session/update",
                "params": {
                    "sessionId": "parent-1",
                    "update": {
                        "sessionUpdate": "subagent_finished",
                        "child_session_id": "child-a",
                        "subagent_id": "child-a",
                        "status": "completed",
                        "output": "child done"
                    }
                }
            })
            .to_string(),
        )
        .unwrap_or_default();
        assert!(!released.contains(parent), "{released}");
        assert!(!st.open_subagents.contains("call-a"));
    }

    /// The parent's session is adopted before the tool id is classified, so an
    /// unbound spawn does not file the parent's card under the child.
    #[test]
    fn a_parent_tool_keeps_its_session_while_a_spawn_is_unbound() {
        crate::paths::testing::with_home("bg-owner", || {
            let session = grok_session("bg-owner-bot");
            let mut st = ParseState::default();
            apply_grok_stdout(
                &session,
                &mut st,
                r#"{"type":"tool_call","toolCallId":"call-a","title":"spawn_subagent","rawInput":{"description":"rev","prompt":"Review."}}"#,
            );
            assert!(st.session_id.is_none());
            apply_grok_stdout(
                &session,
                &mut st,
                r#"{"type":"tool_call","toolCallId":"call-read","title":"read_file","sessionId":"parent-1","rawInput":{"target_file":"a.rs"}}"#,
            );
            assert_eq!(st.session_id.as_deref(), Some("parent-1"));
            assert!(st.parent_tool_ids.contains("call-read"));
            assert!(!st.child_tool_ids.contains("call-read"));
            let names: Vec<String> = crate::transcript::messages("bg-owner-bot")
                .into_iter()
                .map(|m| m.from)
                .collect();
            assert!(names.iter().any(|n| n == "read_file"), "{names:?}");
        });
    }

    /// The parent's own tool shows while a background child is still running.
    /// A card with no owner waits until that spawn settles.
    #[test]
    fn a_parent_tool_shows_while_a_background_child_runs() {
        crate::paths::testing::with_home("bg-live-tool", || {
            let session = grok_session("bg-live-tool-bot");
            let mut st = ParseState::default();
            apply_grok_stdout(
                &session,
                &mut st,
                r#"{"type":"tool_call","toolCallId":"call-a","title":"spawn_subagent","rawInput":{"description":"rev","prompt":"Review."}}"#,
            );
            apply_grok_stdout(
                &session,
                &mut st,
                r#"{"type":"tool_call_update","toolCallId":"call-a","status":"completed","rawOutput":{"type":"Text","text":"Subagent started in background.\nsubagent_id: child-a\n"}}"#,
            );
            assert!(st.background_calls.contains("call-a"));
            apply_grok_stdout(
                &session,
                &mut st,
                r#"{"type":"tool_call","toolCallId":"call-read","title":"read_file","sessionId":"parent-1","rawInput":{"target_file":"a.rs"}}"#,
            );
            apply_grok_stdout(
                &session,
                &mut st,
                r#"{"type":"tool_call","toolCallId":"call-grep","title":"grep","rawInput":{"pattern":"foo"}}"#,
            );
            let mid: Vec<String> = crate::transcript::messages("bg-live-tool-bot")
                .into_iter()
                .map(|m| m.from)
                .collect();
            assert!(mid.iter().any(|n| n == "read_file"), "{mid:?}");
            assert!(!mid.iter().any(|n| n == "grep"), "{mid:?}");
            assert!(st.background_calls.contains("call-a"));
            apply_grok_stdout(
                &session,
                &mut st,
                r#"{"method":"session/update","params":{"sessionId":"parent-1","update":{"sessionUpdate":"subagent_finished","child_session_id":"child-a","subagent_id":"child-a","status":"completed","output":"child done"}}}"#,
            );
            let after: Vec<String> = crate::transcript::messages("bg-live-tool-bot")
                .into_iter()
                .map(|m| m.from)
                .collect();
            assert!(after.iter().any(|n| n == "grep"), "{after:?}");
            assert!(st.held_tools.is_empty());
        });
    }

    /// One grok ACP event of the parent session, with grok's `_meta`.
    fn grok_acp(kind: &str, text: Option<&str>, stream: Option<u64>, event: u32) -> String {
        let mut update = serde_json::json!({ "sessionUpdate": kind });
        if let Some(text) = text {
            update["content"] = serde_json::json!({ "type": "text", "text": text });
        }
        let mut meta = serde_json::json!({ "eventId": format!("sess-1-{event}") });
        if let Some(stream) = stream {
            meta["streamStartMs"] = serde_json::json!(stream);
            meta["promptId"] = serde_json::json!("prompt-1");
        }
        update["_meta"] = meta;
        serde_json::json!({
            "method": "session/update",
            "params": { "sessionId": "sess-1", "update": update }
        })
        .to_string()
    }

    fn grok_retry(event: u32) -> String {
        serde_json::json!({
            "method": "_x.ai/session/update",
            "params": {
                "sessionId": "sess-1",
                "update": {
                    "sessionUpdate": "retry_state",
                    "type": "retrying",
                    "attempt": 1,
                    "max_retries": 15,
                    "reason": "reqwest error stream: Transport error: error decoding response body",
                    "error_type": "http"
                },
                "_meta": { "eventId": format!("sess-1-{event}") }
            }
        })
        .to_string()
    }

    fn reply_text(agent: &str) -> String {
        crate::transcript::messages(agent)
            .into_iter()
            .filter(|m| m.role == crate::protocol::Role::Assistant)
            .map(|m| m.text)
            .collect::<Vec<_>>()
            .join("|")
    }

    /// PM's turn on grok, as its session log has it: a response that ran a
    /// tool, then one that broke mid-stream and was retried. The broken try's
    /// first word, `@bot-mvkco`, is logged after the retry (its event id is
    /// lower, its `streamStartMs` the broken try's). The retry says it all
    /// again, so the row read `@bot-mvkco@bot-mvkcoiip`.
    #[test]
    fn a_word_of_a_retried_grok_response_does_not_join_the_retry() {
        crate::paths::testing::with_home("grok-retry-late", || {
            let session = grok_session("grok-retry-late-bot");
            crate::transcript::begin_turn(&session.id);
            let mut st = ParseState::default();
            let first = 1794874191949;
            let failed = 1794874261964;
            let retry = 1794874268135;
            let lines = [
                grok_acp("agent_message_chunk", Some("적용 전 웹을 띄우겠습니다."), Some(first), 2738),
                r#"{"method":"session/update","params":{"sessionId":"sess-1","update":{"sessionUpdate":"tool_call","toolCallId":"call-58","title":"run_terminal_command","rawInput":{"command":"crew tell bot-mvkcoiip hi"}}}}"#.to_string(),
                grok_acp("tool_call_update", None, Some(first), 2742),
                grok_acp("agent_thought_chunk", Some("확인 메시지를 전달하겠습니다."), Some(failed), 2746),
                grok_retry(2753),
                grok_acp("agent_message_chunk", Some("@bot-mvkco"), Some(failed), 2752),
                grok_acp("agent_thought_chunk", Some("곧 확인 메시지를 전송하겠습니다."), Some(retry), 2755),
                grok_acp("agent_message_chunk", Some("@bot-mvkcoiip 와 @bot-mwa8f8ef 에게 넘겼습니다."), Some(retry), 2858),
            ];
            for line in &lines {
                apply_grok_stdout(&session, &mut st, line);
            }
            assert_eq!(
                reply_text(&session.id),
                "적용 전 웹을 띄우겠습니다.\n\n@bot-mvkcoiip 와 @bot-mwa8f8ef 에게 넘겼습니다."
            );
            assert!(!st.spoken.contains("@bot-mvkco@"), "{}", st.spoken);
            crate::transcript::drop_agent(&session.id);
        });
    }

    /// The broken try's words came before the retry and are already on the
    /// row. They are taken back off, the row goes out again without them, and
    /// the retry starts after the same break.
    #[test]
    fn words_a_retried_grok_response_already_showed_are_taken_back() {
        crate::paths::testing::with_home("grok-retry-shown", || {
            let session = grok_session("grok-retry-shown-bot");
            crate::transcript::begin_turn(&session.id);
            let mut st = ParseState::default();
            let lines = [
                grok_acp("agent_message_chunk", Some("확인하겠습니다."), Some(1), 1),
                r#"{"method":"session/update","params":{"sessionId":"sess-1","update":{"sessionUpdate":"tool_call","toolCallId":"call-1","title":"read_file","rawInput":{"target_file":"a.rs"}}}}"#.to_string(),
                grok_acp("tool_call_update", None, Some(1), 2),
                grok_acp("agent_message_chunk", Some("원인은 "), Some(2), 3),
                grok_acp("agent_message_chunk", Some("캐시"), Some(2), 4),
            ];
            for line in &lines {
                apply_grok_stdout(&session, &mut st, line);
            }
            assert_eq!(reply_text(&session.id), "확인하겠습니다.\n\n원인은 캐시");
            apply_grok_stdout(&session, &mut st, &grok_retry(5));
            assert_eq!(reply_text(&session.id), "확인하겠습니다.");
            let late = grok_acp("agent_message_chunk", Some("입니다"), Some(2), 6);
            apply_grok_stdout(&session, &mut st, &late);
            let said = Some("원인은 캐시 만료입니다.");
            let again = grok_acp("agent_message_chunk", said, Some(3), 7);
            apply_grok_stdout(&session, &mut st, &again);
            let fixed = "확인하겠습니다.\n\n원인은 캐시 만료입니다.";
            assert_eq!(reply_text(&session.id), fixed);
            assert_eq!(st.spoken, "확인하겠습니다.원인은 캐시 만료입니다.");
            crate::transcript::drop_agent(&session.id);
        });
    }

    /// A child's retry is the child's: the parent's reply keeps its words.
    #[test]
    fn a_retry_in_a_child_session_leaves_the_parent_reply_alone() {
        let mut st = ParseState::default();
        st.session_id = Some("sess-1".into());
        let said = ingest_line(
            CliKind::Grok,
            &grok_acp("agent_message_chunk", Some("부모가 말합니다."), Some(1), 1),
            &mut st,
        );
        assert_eq!(said.as_deref(), Some("부모가 말합니다."));
        let child_retry = grok_retry(2).replace("\"sess-1\"", "\"child-9\"");
        ingest_line(CliKind::Grok, &child_retry, &mut st);
        assert!(st.retract.is_none());
        assert_eq!(st.spoken, "부모가 말합니다.");
    }

    /// After `end`, a child result is still a side note. The sealed parent
    /// sentence stays as it was.
    #[test]
    fn a_sealed_turn_still_files_the_child_report() {
        crate::paths::testing::with_home("seal-child", || {
            let session = grok_session("seal-child-bot");
            let mut st = ParseState::default();
            drive_grok(
                &mut st,
                &serde_json::json!({
                    "type": "tool_call",
                    "toolCallId": "call-a",
                    "title": "spawn_subagent",
                    "rawInput": {"description": "rev", "prompt": "Review."}
                })
                .to_string(),
            );
            drive_grok(
                &mut st,
                &serde_json::json!({
                    "type": "tool_call_update",
                    "toolCallId": "call-a",
                    "status": "completed",
                    "content": [{"type": "content", "content": {"type": "text", "text": "Subagent started in background.\nsubagent_id: child-a\n"}}]
                })
                .to_string(),
            );
            st.got_text = true;
            st.spoken = "이미 말했습니다.".into();
            let child = "The child report arrives after the turn is sealed.";
            note_sealed_grok_child(
                &session,
                &mut st,
                &serde_json::json!({
                    "method": "session/update",
                    "params": {
                        "sessionId": "child-a",
                        "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": {"type": "text", "text": child}
                        }
                    }
                })
                .to_string(),
            );
            let late = "봉인 뒤에 온 부모 문장입니다. 길이를 채웁니다.";
            note_sealed_grok_child(
                &session,
                &mut st,
                &serde_json::json!({"type": "text", "data": late}).to_string(),
            );
            assert_eq!(st.spoken, "이미 말했습니다.");
            assert!(st.parent_release.is_none());
            let msgs = crate::transcript::messages("seal-child-bot");
            assert!(
                msgs.iter()
                    .any(|m| m.from.starts_with("sub:") && m.text.contains(child)),
                "{msgs:?}"
            );
            assert!(
                msgs.iter().all(|m| !m.text.contains(late)),
                "{msgs:?}"
            );
        });
    }

    /// A card held while the spawn is open is published on the line that closes it.
    #[test]
    fn a_held_parent_tool_shows_when_the_spawn_completes() {
        crate::paths::testing::with_home("bg-hold", || {
            let session = grok_session("bg-hold-bot");
            let mut st = ParseState::default();
            apply_grok_stdout(
                &session,
                &mut st,
                r#"{"type":"tool_call","toolCallId":"call-a","title":"spawn_subagent","rawInput":{"description":"rev","prompt":"Review."}}"#,
            );
            apply_grok_stdout(
                &session,
                &mut st,
                r#"{"type":"tool_call","toolCallId":"call-grep","title":"grep","rawInput":{"pattern":"foo"}}"#,
            );
            let before: Vec<String> = crate::transcript::messages("bg-hold-bot")
                .into_iter()
                .map(|m| m.from)
                .collect();
            assert!(!before.iter().any(|n| n == "grep"), "{before:?}");
            apply_grok_stdout(
                &session,
                &mut st,
                r#"{"type":"tool_call_update","toolCallId":"call-a","status":"completed","content":[{"type":"content","content":{"type":"text","text":"done"}}]}"#,
            );
            let after: Vec<String> = crate::transcript::messages("bg-hold-bot")
                .into_iter()
                .map(|m| m.from)
                .collect();
            assert!(after.iter().any(|n| n == "grep"), "{after:?}");
            assert!(st.held_tools.is_empty());
        });
    }

    /// The notes that carry words, without how their subagent stands: the
    /// record is asserted on its own below.
    fn plain(notes: Vec<SubagentNote>) -> Vec<SubagentNote> {
        notes
            .into_iter()
            .filter(|n| !n.text.is_empty())
            .map(|mut n| {
                n.track = None;
                n
            })
            .collect()
    }

    fn note(key: &str, from: &str, text: &str) -> SubagentNote {
        SubagentNote {
            key: key.into(),
            from: from.into(),
            text: text.into(),
            track: None,
        }
    }

    #[test]
    fn a_claude_subagent_is_a_note_exchange() {
        let mut st = ParseState::default();
        let mut notes = |line: &str| {
            let v: Value = serde_json::from_str(line).unwrap();
            plain(claude_subagent_notes(&v, &mut st))
        };
        let start: Value = serde_json::from_str(
            r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","id":"toolu_1","name":"Agent","input":{}}},"parent_tool_use_id":null}"#,
        )
        .unwrap();
        assert!(
            is_subagent_call(&start, "Agent"),
            "the notes stand in for its card"
        );
        assert_eq!(
            notes(
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_1","name":"Agent","input":{"description":"Find it","subagent_type":"Explore","prompt":"Where is the parser?"}}]},"parent_tool_use_id":null}"#
            ),
            [note(
                "toolu_1",
                "to:sub:toolu_1:Explore",
                "Where is the parser?"
            )]
        );
        // The subagent's own calls stay tool cards, a subagent of its own too.
        let inner = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_2","name":"Agent","input":{"prompt":"deeper"}}]},"parent_tool_use_id":"toolu_1"}"#;
        assert!(!is_subagent_call(
            &serde_json::from_str(inner).unwrap(),
            "Agent"
        ));
        assert!(notes(inner).is_empty());
        // A background shell finishing is a task too.
        assert!(notes(
            r#"{"type":"system","subtype":"task_notification","tool_use_id":"toolu_9","status":"completed","summary":"Background command completed"}"#
        )
        .is_empty());
        assert_eq!(
            notes(
                r#"{"type":"system","subtype":"task_notification","tool_use_id":"toolu_1","status":"completed","summary":"It is in headless.rs.\n"}"#
            ),
            [note(
                "toolu_1/report",
                "sub:toolu_1:Explore",
                "It is in headless.rs."
            )]
        );
        // A later notification for the call replaces the report it showed.
        assert_eq!(
            notes(
                r#"{"type":"system","subtype":"task_notification","tool_use_id":"toolu_1","status":"completed","handback":"flagged","summary":"notes for the model","handback_report":{"text":"It moved to parse.rs.","warning":"SECURITY WARNING"}}"#
            ),
            [note(
                "toolu_1/report",
                "sub:toolu_1:Explore",
                "SECURITY WARNING\n\nIt moved to parse.rs."
            )]
        );
        assert_eq!(
            notes(
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_3","name":"Task","input":{"prompt":"Say hi"}}]}}"#
            ),
            [note("toolu_3", "to:sub:toolu_3:general-purpose", "Say hi")]
        );
    }

    #[test]
    fn a_subagent_is_recorded_from_its_call_to_how_it_ended() {
        use crate::protocol::SubState;
        use crate::transcript::SubChange;
        let mut st = ParseState::default();
        let mut tracks = |line: &str| -> Vec<SubChange> {
            let v: Value = serde_json::from_str(line).unwrap();
            claude_subagent_notes(&v, &mut st)
                .into_iter()
                .filter_map(|n| n.track)
                .collect()
        };
        assert_eq!(
            tracks(
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Agent","input":{"description":"Find the parser\nsecond line","subagent_type":"Explore","prompt":"Where?"}}]}}"#
            ),
            [SubChange::Start { id: "t1".into(), kind: "Explore".into(), what: "Find the parser".into() }]
        );
        assert_eq!(
            tracks(
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Task","input":{"prompt":"Say hi"}}]}}"#
            ),
            [SubChange::Start { id: "t2".into(), kind: "general-purpose".into(), what: String::new() }]
        );
        assert_eq!(
            tracks(r#"{"type":"system","subtype":"task_notification","tool_use_id":"t1","status":"completed","summary":"It is here."}"#),
            [SubChange::End { id: "t1".into(), state: SubState::Done, report: Some("It is here.".into()) }]
        );
        // Failed and stopped are kept, with no report to show.
        assert_eq!(
            tracks(r#"{"type":"system","subtype":"task_notification","tool_use_id":"t2","status":"failed","summary":"API error"}"#),
            [SubChange::End { id: "t2".into(), state: SubState::Failed, report: None }]
        );
        let mut st = ParseState::default();
        let mut stopped = |line: &str| -> Vec<SubChange> {
            let v: Value = serde_json::from_str(line).unwrap();
            claude_subagent_notes(&v, &mut st).into_iter().filter_map(|n| n.track).collect()
        };
        stopped(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t3","name":"Agent","input":{"prompt":"x"}}]}}"#);
        assert_eq!(
            stopped(r#"{"type":"system","subtype":"task_notification","tool_use_id":"t3","status":"stopped"}"#),
            [SubChange::End { id: "t3".into(), state: SubState::Stopped, report: None }]
        );
        // A background shell is no subagent.
        assert!(stopped(r#"{"type":"system","subtype":"task_notification","tool_use_id":"sh","status":"failed"}"#).is_empty());
    }

    #[test]
    fn grok_says_how_a_subagent_ended() {
        use crate::protocol::SubState;
        use crate::transcript::SubChange;
        let mut st = ParseState::default();
        let mut take = |line: String| -> Vec<SubChange> {
            let v: Value = serde_json::from_str(&line).unwrap();
            grok_subagent_notes(&v, &mut st).into_iter().filter_map(|n| n.track).collect()
        };
        let spawn = |id: &str| format!(r#"{{"type":"tool_call","toolCallId":"{id}","toolName":"spawn_subagent","rawInput":{{"prompt":"x"}}}}"#);
        for (call, status, end) in [("c1", "cancelled", SubState::Stopped), ("c2", "failed", SubState::Failed)] {
            take(spawn(call));
            take(format!(r#"{{"type":"subagent_spawned","child_session_id":"kid-{call}"}}"#));
            let ended = take(format!(
                r#"{{"type":"subagent_finished","child_session_id":"kid-{call}","status":"{status}","output":"half of it"}}"#
            ));
            assert_eq!(ended, [SubChange::End { id: call.into(), state: end, report: None }]);
        }
        // One that never started has only its call to say so.
        take(spawn("c3"));
        assert_eq!(
            take(r#"{"type":"tool_call_update","toolCallId":"c3","status":"failed"}"#.into()),
            [SubChange::End { id: "c3".into(), state: SubState::Failed, report: None }]
        );
    }

    #[test]
    fn agy_records_each_invoke_subagent_call_once() {
        use crate::protocol::SubState;
        use crate::transcript::SubChange;
        let mut st = ParseState::default();
        let mut take = |line: &str| -> Vec<SubagentNote> {
            agy_subagent_notes(&serde_json::from_str(line).unwrap(), &mut st)
        };
        let call = r#"{"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"call_1","name":"invoke_subagent","status":"in_progress","rawInput":{"Prompt":"Read a.txt","Role":"File A Reader","TypeName":"research"}}}}"#;
        let started = take(call);
        assert_eq!(started.len(), 1);
        assert_eq!((started[0].from.as_str(), started[0].text.as_str()), ("to:sub:call_1:research", "Read a.txt"));
        assert_eq!(
            started[0].track,
            Some(SubChange::Start { id: "call_1".into(), kind: "research".into(), what: "File A Reader".into() })
        );
        assert!(take(call).is_empty());
        // `completed` is the start going through, not the end.
        assert!(take(&call.replace("\"tool_call\"", "\"tool_call_update\"").replace("in_progress", "completed")).is_empty());
        let failed = take(&call.replace("\"tool_call\"", "\"tool_call_update\"").replace("in_progress", "failed"));
        assert_eq!(
            failed[0].track,
            Some(SubChange::End { id: "call_1".into(), state: SubState::Failed, report: None })
        );
        assert!(st.agy_subagents.is_empty());
        // Its card is the note, not a tool row.
        let v: Value = serde_json::from_str(call).unwrap();
        for card in crate::tool_card::from_events(&v) {
            assert!(hide_grok_tool(&card, &v, &st), "{card:?}");
        }
    }

    #[test]
    fn a_grok_subagent_is_recorded_from_its_spawn_to_its_end() {
        use crate::protocol::SubState;
        use crate::transcript::SubChange;
        let mut st = ParseState::default();
        let take = |st: &mut ParseState, line: &str| -> Vec<SubChange> {
            let v: Value = serde_json::from_str(line).unwrap();
            grok_subagent_notes(&v, st).into_iter().filter_map(|n| n.track).collect()
        };
        assert_eq!(
            take(&mut st, r#"{"method":"session/update","params":{"sessionId":"parent-1","update":{"sessionUpdate":"tool_call","toolCallId":"call-1","title":"spawn_subagent","rawInput":{"description":"Check the diff","prompt":"Review.","subagent_type":"reviewer"}}}}"#),
            [SubChange::Start { id: "call-1".into(), kind: "reviewer".into(), what: "Check the diff".into() }]
        );
        let ended = take(&mut st, r#"{"method":"session/update","params":{"sessionId":"parent-1","update":{"sessionUpdate":"subagent_finished","child_session_id":"child-1","subagent_id":"child-1","status":"completed","output":"All good."}}}"#);
        assert_eq!(
            ended,
            [SubChange::End { id: "call-1".into(), state: SubState::Done, report: Some("All good.".into()) }]
        );
    }

    #[test]
    fn a_running_subagent_keeps_the_turn_busy() {
        let mut st = ParseState::default();
        assert!(!turn_still_busy(&st));
        st.open_subagents.insert("call-a".into());
        assert!(turn_still_busy(&st));
        st.open_subagents.clear();
        st.background_calls.insert("call-a".into());
        assert!(turn_still_busy(&st));
        st.background_calls.clear();
        st.background.push((
            "t1".into(),
            Watch {
                what: "CI".into(),
                since: 0,
            },
        ));
        assert!(turn_still_busy(&st));

        let mut st = ParseState::default();
        let start: Value = serde_json::from_str(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_1","name":"Agent","input":{"prompt":"Where?"}}]}}"#,
        )
        .unwrap();
        assert!(!claude_subagent_notes(&start, &mut st).is_empty());
        assert!(st.claude_waiting.contains("toolu_1"));
        assert!(turn_still_busy(&st));
        let other: Value = serde_json::from_str(
            r#"{"type":"system","subtype":"task_notification","tool_use_id":"toolu_9","status":"completed","summary":"Background command completed"}"#,
        )
        .unwrap();
        assert!(claude_subagent_notes(&other, &mut st).is_empty());
        assert!(st.claude_waiting.contains("toolu_1"));
        let report: Value = serde_json::from_str(
            r#"{"type":"system","subtype":"task_notification","tool_use_id":"toolu_1","status":"completed","summary":"done"}"#,
        )
        .unwrap();
        assert!(!claude_subagent_notes(&report, &mut st).is_empty());
        assert!(st.claude_subagents.contains_key("toolu_1"));
        assert!(!st.claude_waiting.contains("toolu_1"));
        assert!(!turn_still_busy(&st));
        let again: Value = serde_json::from_str(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_3","name":"Task","input":{"prompt":"Say hi"}}]}}"#,
        )
        .unwrap();
        assert!(!claude_subagent_notes(&again, &mut st).is_empty());
        assert!(turn_still_busy(&st));
        let failed: Value = serde_json::from_str(
            r#"{"type":"system","subtype":"task_notification","tool_use_id":"toolu_3","status":"failed","summary":"API error"}"#,
        )
        .unwrap();
        assert!(plain(claude_subagent_notes(&failed, &mut st)).is_empty());
        assert!(!turn_still_busy(&st));
    }

    /// A report that arrives after the reply was sealed has to drop the
    /// working state. The process is still up, and that alone is not work.
    #[test]
    fn a_sealed_report_lets_the_turn_go_idle() {
        let session = grok_session("sealed-report");
        let mut st = ParseState::default();
        let start: Value = serde_json::from_str(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_1","name":"Agent","input":{"prompt":"Where?"}}]}}"#,
        )
        .unwrap();
        assert!(!claude_subagent_notes(&start, &mut st).is_empty());
        assert!(turn_still_busy(&st));
        let report: Value = serde_json::from_str(
            r#"{"type":"system","subtype":"task_notification","tool_use_id":"toolu_1","status":"completed","summary":"done"}"#,
        )
        .unwrap();
        assert!(!claude_subagent_notes(&report, &mut st).is_empty());
        release_sealed_if_idle(&session, 0, &st);
        assert!(!turn_still_busy(&st));
        assert_eq!(
            session.inner.lock().unwrap().status,
            crate::protocol::AgentStatus::Idle
        );

        let session = grok_session("sealed-spawn");
        let mut st = ParseState::default();
        st.background_calls.insert("call-a".into());
        note_sealed_grok_child(
            &session,
            &mut st,
            &serde_json::json!({
                "type": "tool_call_update",
                "toolCallId": "call-a",
                "status": "completed",
                "content": [{"type": "content", "content": {"type": "text", "text": "finished"}}]
            })
            .to_string(),
        );
        assert!(st.background_calls.is_empty());
        release_sealed_if_idle(&session, 0, &st);
        assert_eq!(
            session.inner.lock().unwrap().status,
            crate::protocol::AgentStatus::Idle
        );
    }

    #[test]
    fn a_subagent_that_did_not_report_has_no_report() {
        let report = |line: &str| subagent_report(&serde_json::from_str(line).unwrap());
        assert_eq!(report(r#"{"status":"failed","summary":"API error"}"#), None);
        assert_eq!(
            report(r#"{"status":"stopped","summary":"Stopped by user"}"#),
            None
        );
        assert_eq!(
            report(r#"{"status":"completed","handback":"withheld","summary":"notes"}"#),
            None
        );
        assert_eq!(
            report(r#"{"status":"completed","handback":"send","summary":"Done."}"#).as_deref(),
            Some("Done.")
        );
    }

    /// A subagent runs while the bot writes. Its lines, and the CLI's own
    /// notices, land in the middle of a sentence and must not cut it.
    #[test]
    fn a_subagents_tool_does_not_break_the_reply() {
        let delta = |t: &str| {
            format!(
                r#"{{"type":"stream_event","event":{{"delta":{{"type":"text_delta","text":"{t}"}}}},"parent_tool_use_id":null}}"#
            )
        };
        let between = [
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"Read","input":{"file_path":"x"}}]},"parent_tool_use_id":"toolu_1"}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","id":"t3","name":"Grep","input":{}}},"parent_tool_use_id":"toolu_1"}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"ok"}]},"parent_tool_use_id":"toolu_1"}"#,
            r#"{"type":"system","subtype":"background_tasks_changed","tasks":[{"task_id":"a","task_type":"local_agent","description":"Find it"}]}"#,
            r#"{"type":"system","subtype":"task_notification","tool_use_id":"toolu_1","status":"completed","summary":"Done."}"#,
            r#"{"type":"system","subtype":"status","status":null}"#,
        ];
        for line in between {
            let mut st = ParseState::default();
            ingest_line(CliKind::Claude, &delta("2개"), &mut st);
            ingest_line(CliKind::Claude, line, &mut st);
            let next = ingest_line(CliKind::Claude, &delta("째"), &mut st);
            assert_eq!(next.as_deref(), Some("째"), "{line}");
        }

        let mut st = ParseState::default();
        ingest_line(CliKind::Claude, &delta("2개"), &mut st);
        ingest_line(
            CliKind::Claude,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t4","name":"Read","input":{"file_path":"x"}}]},"parent_tool_use_id":null}"#,
            &mut st,
        );
        let next = ingest_line(CliKind::Claude, &delta("째"), &mut st);
        assert_eq!(next.as_deref(), Some("\n\n째"), "the bot's own tool");
    }

    #[test]
    fn a_grok_childs_events_do_not_break_the_reply() {
        let between = [
            r#"{"method":"session/update","params":{"sessionId":"child-1","update":{"sessionUpdate":"tool_call","toolCallId":"c1","title":"read_file","rawInput":{"target_file":"a.rs"}}}}"#,
            r#"{"method":"session/update","params":{"sessionId":"child-1","update":{"sessionUpdate":"turn_completed"}}}"#,
        ];
        for line in between {
            let mut st = ParseState::default();
            st.session_id = Some("sess-1".into());
            ingest_line(
                CliKind::Grok,
                &grok_acp("agent_message_chunk", Some("2개"), Some(1), 1),
                &mut st,
            );
            ingest_line(CliKind::Grok, line, &mut st);
            let next = ingest_line(
                CliKind::Grok,
                &grok_acp("agent_message_chunk", Some("째"), Some(1), 2),
                &mut st,
            );
            assert_eq!(next.as_deref(), Some("째"), "{line}");
        }
    }

    #[test]
    fn a_subagents_words_stay_out_of_the_reply() {
        let mut st = ParseState::default();
        let d = ingest_line(
            CliKind::Claude,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Let me look."}]},"parent_tool_use_id":"toolu_1"}"#,
            &mut st,
        );
        assert_eq!(d, None);
        assert!(!st.got_text);
    }

    #[test]
    fn a_different_tool_still_shows_the_reply() {
        let mut st = ParseState::default();
        ingest_line(
            CliKind::Grok,
            r#"{"type":"tool_call","toolCallId":"1","toolName":"read_file"}"#,
            &mut st,
        );
        let d = ingest_line(
            CliKind::Grok,
            r#"{"type":"text","data":"읽었습니다."}"#,
            &mut st,
        );
        assert_eq!(d.as_deref(), Some("읽었습니다."));
    }

    #[test]
    fn tool_call_between_text_starts_a_new_paragraph() {
        let mut st = ParseState::default();
        let tool = r#"{"type":"tool_call","toolCallId":"1","toolName":"read_file"}"#;
        ingest_line(CliKind::Grok, tool, &mut st);
        let d = ingest_line(
            CliKind::Grok,
            r#"{"type":"text","data":"Let me check."}"#,
            &mut st,
        );
        assert_eq!(
            d.as_deref(),
            Some("Let me check."),
            "a tool before any text adds nothing"
        );
        ingest_line(CliKind::Grok, tool, &mut st);
        let d = ingest_line(CliKind::Grok, r#"{"type":"text","data":"Hi."}"#, &mut st);
        assert_eq!(d.as_deref(), Some("\n\nHi."));
        let d = ingest_line(CliKind::Grok, r#"{"type":"text","data":" More."}"#, &mut st);
        assert_eq!(
            d.as_deref(),
            Some(" More."),
            "only the first chunk after the tool"
        );
    }

    #[test]
    fn claude_breaks_after_the_text_its_tool_use_follows() {
        let mut st = ParseState::default();
        let d = ingest_line(
            CliKind::Claude,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Let me check."},{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"x"}}]}}"#,
            &mut st,
        );
        assert_eq!(d.as_deref(), Some("Let me check."));
        let d = ingest_line(
            CliKind::Claude,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"It says 42."}]}}"#,
            &mut st,
        );
        assert_eq!(d.as_deref(), Some("\n\nIt says 42."));

        let mut st = ParseState::default();
        let delta = |t: &str| {
            format!(
                r#"{{"type":"stream_event","event":{{"delta":{{"type":"text_delta","text":"{t}"}}}}}}"#
            )
        };
        ingest_line(CliKind::Claude, &delta("Let me check."), &mut st);
        ingest_line(
            CliKind::Claude,
            r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","id":"t1","name":"Read","input":{}}}}"#,
            &mut st,
        );
        let d = ingest_line(CliKind::Claude, &delta("It says 42."), &mut st);
        assert_eq!(d.as_deref(), Some("\n\nIt says 42."));
    }

    /// What `claude -p --resume <id> /compact` prints: a summary row, the
    /// command's own output, and a result with no text.
    #[test]
    fn a_slash_command_answers_with_what_the_cli_printed() {
        let mut st = ParseState::default();
        let summary = r#"{"type":"user","message":{"role":"user","content":"This session is being continued from a previous conversation that ran out of context."}}"#;
        assert!(ingest_line(CliKind::Claude, summary, &mut st).is_none());
        let tool = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"<local-command-stdout>ls</local-command-stdout>"}]}}"#;
        assert!(ingest_line(CliKind::Claude, tool, &mut st).is_none());
        assert!(!st.got_text);
        let out = r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Compacted </local-command-stdout>"}}"#;
        assert_eq!(
            ingest_line(CliKind::Claude, out, &mut st).as_deref(),
            Some("Compacted")
        );
        assert!(st.got_text, "the turn has its answer");
        let end = r#"{"type":"result","subtype":"success","is_error":false,"result":""}"#;
        assert!(ingest_line(CliKind::Claude, end, &mut st).is_none());
    }

    /// Claude Code's own words, as `claude -p --output-format stream-json`
    /// prints them: a limit, and the stand-in for a turn not answered.
    #[test]
    fn a_reply_claude_code_made_up_is_not_the_bots_answer() {
        let mut st = ParseState::default();
        let limit = r#"{"type":"assistant","message":{"id":"x","model":"<synthetic>","role":"assistant","content":[{"type":"text","text":"You've hit your 5-hour limit · resets 6:50pm (Asia/Seoul)"}]},"error":"rate_limit","isApiErrorMessage":true}"#;
        assert!(ingest_line(CliKind::Claude, limit, &mut st).is_none());
        assert!(!st.got_text, "a limit is no answer");
        let err = st.error.clone().expect("the limit is the turn's error");
        assert!(crate::fallback::is_limit_error(&err), "{err}");
        let end = r#"{"type":"result","subtype":"success","is_error":true,"result":"You've hit your 5-hour limit · resets 6:50pm (Asia/Seoul)"}"#;
        ingest_line(CliKind::Claude, end, &mut st);
        assert!(!st.got_text);

        let mut st = ParseState::default();
        let none = r#"{"type":"assistant","message":{"id":"y","model":"<synthetic>","role":"assistant","content":[{"type":"text","text":"No response requested."}]}}"#;
        assert!(ingest_line(CliKind::Claude, none, &mut st).is_none());
        assert!(!st.got_text, "the stand-in is not said");
        assert!(st.error.is_none(), "and it is no error");

        // The model's own words still are.
        let real = r#"{"type":"assistant","message":{"id":"z","model":"claude-opus-5-5","role":"assistant","content":[{"type":"text","text":"No response requested."}]}}"#;
        assert_eq!(ingest_line(CliKind::Claude, real, &mut st).as_deref(), Some("No response requested."));
    }

    #[test]
    fn claude_prefers_text_deltas() {
        let mut st = ParseState::default();
        let d = ingest_line(
            CliKind::Claude,
            r#"{"type":"stream_event","event":{"delta":{"type":"text_delta","text":"Hel"}}}"#,
            &mut st,
        );
        assert_eq!(d.as_deref(), Some("Hel"));
        let d = ingest_line(
            CliKind::Claude,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hello"}]}}"#,
            &mut st,
        );
        assert!(d.is_none());
        let mut st = ParseState::default();
        ingest_line(
            CliKind::Claude,
            r#"{"type":"system","subtype":"init","session_id":"sess-1"}"#,
            &mut st,
        );
        assert_eq!(st.session_id.as_deref(), Some("sess-1"));
        let d = ingest_line(
            CliKind::Claude,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hi"}]}}"#,
            &mut st,
        );
        assert_eq!(d.as_deref(), Some("Hi"));
    }

    #[test]
    fn codex_agent_message_and_thread_id() {
        let mut st = ParseState::default();
        ingest_line(
            CliKind::Codex,
            r#"{"type":"thread.started","thread_id":"tid-9"}"#,
            &mut st,
        );
        assert_eq!(st.session_id.as_deref(), Some("tid-9"));
        let d = ingest_line(
            CliKind::Codex,
            r#"{"type":"item.completed","item":{"id":"item_3","type":"reasoning","text":"think"}}"#,
            &mut st,
        );
        assert!(d.is_none());
        let d = ingest_line(
            CliKind::Codex,
            r#"{"type":"item.completed","item":{"id":"item_4","type":"agent_message","text":"OK"}}"#,
            &mut st,
        );
        assert_eq!(d.as_deref(), Some("OK"));
    }

    /// codex-cli 0.167 sends a progress line and the answer as two messages
    /// in one turn; another item id is another message, the same id an update.
    #[test]
    fn codex_tells_a_new_message_from_an_update() {
        let mut st = ParseState::default();
        let said = |id: &str, text: &str| {
            format!(r#"{{"type":"item.completed","item":{{"id":"{id}","type":"agent_message","text":"{text}"}}}}"#)
        };
        assert!(ingest_line(CliKind::Codex, &said("item_0", "Running it."), &mut st).is_some());
        assert!(st.codex_new_message);
        let run = r#"{"type":"item.completed","item":{"id":"item_1","type":"command_execution","command":"echo hi"}}"#;
        assert!(ingest_line(CliKind::Codex, run, &mut st).is_none());
        assert_eq!(ingest_line(CliKind::Codex, &said("item_2", "ok"), &mut st).as_deref(), Some("ok"));
        assert!(st.codex_new_message);
        assert!(ingest_line(CliKind::Codex, &said("item_2", "ok"), &mut st).is_none());
        assert_eq!(ingest_line(CliKind::Codex, &said("item_2", "ok, done"), &mut st).as_deref(), Some("ok, done"));
        assert!(!st.codex_new_message);
    }


    #[test]
    fn strip_starting_session_and_opt_out() {
        let raw = "Starting session\nOpt out of sending data\n? for shortcuts\nHello there\nMCP servers connected\n";
        assert_eq!(strip_tui_noise(raw), "Hello there");
        assert!(strip_tui_noise("Starting session\nOpt out").is_empty());
    }

    #[test]
    fn a_resumed_session_keeps_its_first_memory_and_hears_of_changes() {
        let seen = |start: &str, seen: &str| MemorySeen {
            start: start.into(),
            seen: seen.into(),
        };
        let turn = |resume, known, now| memory_for_turn(resume, known, now, "hi");
        // A new session gets the memory in its system prompt and no note.
        assert_eq!(turn(false, Some(seen("a", "b")), "c"), (seen("c", "c"), None));
        // Nothing changed: same system prompt, no note.
        assert_eq!(turn(true, Some(seen("a", "a")), "a"), (seen("a", "a"), None));
        // Changed: the system prompt keeps "a", the note carries "b".
        let (k, note) = turn(true, Some(seen("a", "a")), "b");
        assert_eq!(k, seen("a", "b"));
        assert!(note.unwrap().contains("<memory>\nb\n</memory>"));
        // Told once, not again.
        assert_eq!(turn(true, Some(seen("a", "b")), "b"), (seen("a", "b"), None));
        // Emptied.
        let (_, note) = turn(true, Some(seen("a", "a")), "");
        assert!(note.unwrap().contains("(empty)"));
        // A session from before tracking is told once, unless there is nothing.
        let (k, note) = turn(true, None, "b");
        assert_eq!(k, seen("b", "b"));
        assert!(note.is_some());
        assert_eq!(turn(true, None, ""), (seen("", ""), None));
        // A slash command keeps the news for the next turn.
        let wait = memory_for_turn(true, Some(seen("a", "a")), "b", "/compact");
        assert_eq!(wait, (seen("a", "a"), None));
        let (k, note) = memory_for_turn(true, None, "b", "/compact");
        assert!(note.is_none());
        assert!(turn(true, Some(k), "b").1.is_some());
    }

    #[test]
    fn a_changed_memory_is_told_by_its_lines() {
        let note = |before: &str, now: &str| memory_delta_note(before, now);
        let long: String = (0..40).map(|n| format!("- kept line {n}\n")).collect();
        let now = format!("{long}- new line");
        let told = note(&long, &now).unwrap();
        assert!(told.ends_with("New lines:\n<added>\n- new line\n</added>"), "{told}");
        assert!(!told.contains("kept line"), "{told}");
        // A line said twice and saved once less is removed once.
        let twice = format!("{long}- x\n- x");
        let told = note(&twice, &format!("{long}- x")).unwrap();
        assert!(told.ends_with("<removed>\n- x\n</removed>"), "{told}");
        // Blank lines are no news.
        assert_eq!(note(&long, &format!("\n{long}\n\n")), None);
        // Lines that changed places, nothing held before, or nothing left:
        // the memory comes whole.
        let swapped = "- b\n- a";
        assert_eq!(note("- a\n- b", swapped), Some(memory_note(swapped)));
        assert_eq!(note("", "- a"), Some(memory_note("- a")));
        assert_eq!(note("- a", ""), Some(memory_note("")));
        assert_eq!(note("", ""), None);
        // Also when the lines that differ would be no shorter.
        assert_eq!(note("- a long old line that goes", "- y"), Some(memory_note("- y")));
    }

    #[test]
    fn a_bots_own_saves_are_taken_as_known() {
        let seen = |start: &str, seen: &str| MemorySeen {
            start: start.into(),
            seen: seen.into(),
        };
        let added = |text: &str| MemoryEvent::Appended(text.into());
        let set = |text: &str| MemoryEvent::Set(text.into());
        let turn = |events: &[MemoryEvent], now| own_memory_for_turn(true, true, Some(seen("a", "a")), events, now, "hi");
        assert_eq!(turn(&[added("b\n"), added("c")], "a\nb\nc"), (seen("a", "a\nb\nc"), None));
        assert_eq!(turn(&[set("only\n")], "only"), (seen("a", "only"), None));
        assert!(turn(&[added("b")], "a\nb\nuser").1.unwrap().contains("<added>\nuser\n</added>"));
        // A CLI that doesn't say when it compacts hears the whole memory.
        let whole = own_memory_for_turn(false, true, Some(seen("a", "a")), &[added("b")], "a\nb", "hi");
        assert_eq!(whole.1, Some(memory_note("a\nb")));
    }

    /// A save by a subagent is news to the session that started it. One that
    /// is not seen in the CLI's lines is taken as known, as every save by the
    /// bot was; a subagent's line at worst makes a known line be told again.
    #[test]
    fn a_subagents_save_is_told_to_the_bots_own_session() {
        let line = |parent: &str, command: &str| -> Value {
            serde_json::from_str(&format!(
                r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"t1","name":"Bash","input":{{"command":"{command}"}}}}]}},"parent_tool_use_id":{parent}}}"#
            ))
            .unwrap()
        };
        let save = "crew memory append <<'EOF'\\nb\\nEOF";
        let claude = |agent: &str, v: &Value| {
            note_subagent_save(agent, CliKind::Claude, v, &ParseState::default());
            note_memory_event(agent, MemoryEvent::Appended("b".into()));
            let events = pending_memory_events(agent);
            memory_events().remove(agent);
            let known = MemorySeen { start: "a".into(), seen: "a".into() };
            own_memory_for_turn(true, true, Some(known), &events, "a\nb", "hi").1
        };
        let told = claude("sub-save", &line(r#""toolu_1""#, save)).unwrap();
        assert!(told.contains("<added>\nb\n</added>"), "{told}");
        assert!(claude("own-save", &line("null", save)).is_none());
        assert!(claude("sub-other", &line(r#""toolu_1""#, "crew memory show")).is_none());

        let state = ParseState { session_id: Some("parent-1".into()), ..ParseState::default() };
        let grok = |sid: &str| -> Value {
            serde_json::from_str(&format!(
                r#"{{"method":"session/update","params":{{"sessionId":"{sid}","update":{{"sessionUpdate":"tool_call","toolCallId":"c","rawInput":{{"command":"crew memory set x"}}}}}}}}"#
            ))
            .unwrap()
        };
        note_subagent_save("grok-own", CliKind::Grok, &grok("parent-1"), &state);
        assert!(pending_memory_events("grok-own").is_empty());
        note_subagent_save("grok-sub", CliKind::Grok, &grok("child-1"), &state);
        assert!(matches!(pending_memory_events("grok-sub")[..], [MemoryEvent::BySubagent]));
        memory_events().remove("grok-sub");
    }

    #[test]
    fn shared_memory_goes_out_again_only_when_it_may_be_missing() {
        // A new session, and a CLI that cannot say when it compacts, always hear it.
        assert!(shared_note_due(false, false, Some("a"), "a"));
        assert!(shared_note_due(true, true, Some("a"), "a"));
        // A resumed session that holds this copy does not.
        assert!(!shared_note_due(false, true, Some("a"), "a"));
        assert!(shared_note_due(false, true, Some("a"), "b"));
        // After a compact the copy is forgotten, so the next turn sends it.
        assert!(shared_note_due(false, true, None, "a"));
    }

    #[test]
    fn shared_memory_goes_by_lines_only_when_that_says_it() {
        let body: String = (0..20).map(|n| format!("줄 {n:02} 그대로 있는 긴 공유 메모\n")).collect();
        let seen = |notes: &str| SharedSeen {
            note: format!("[crew system] Shared memory.\n{notes}"),
            notes: notes.into(),
            ..SharedSeen::default()
        };
        let held = seen(&body);
        let now = seen(&format!("{body}새 줄\n"));
        let told = |by_lines: bool, every_turn: bool, held: &SharedSeen, now: &SharedSeen| {
            shared_turn_note(by_lines, every_turn, true, Some(held), &now.note, now)
        };
        let delta = told(true, false, &held, &now).unwrap();
        assert!(delta.contains("<added>\n새 줄\n</added>") && !delta.contains("줄 00"), "{delta}");
        assert_eq!(told(true, false, &held, &held), None);
        // A CLI that does not say when it compacts is told everything.
        assert_eq!(told(false, false, &held, &now), Some(now.note.clone()));
        assert_eq!(told(false, true, &held, &held), Some(held.note.clone()));
        // Two lists cannot say that lines changed places.
        let mut lines: Vec<&str> = body.lines().collect();
        lines.swap(0, 1);
        let swapped = seen(&lines.join("\n"));
        assert_eq!(told(true, false, &held, &swapped), Some(swapped.note.clone()));
        // Mostly new, the whole reads better.
        let rewritten = seen(&body.replace("그대로", "새로 쓴"));
        assert_eq!(told(true, false, &held, &rewritten), Some(rewritten.note.clone()));
    }

    /// The file of an earlier version holds the note alone: nothing to compare
    /// by lines, so the whole note goes once.
    #[test]
    fn an_old_copy_of_the_shared_note_is_not_read_as_told() {
        crate::paths::testing::with_home("shared-old-copy", || {
            let path = paths::cli_shared_path("old-copy");
            crate::cli_copies::write(&path, "[crew system] Shared memory.\n옛 사본\n").unwrap();
            assert_eq!(load_shared_seen("old-copy"), None);
        });
    }

    #[test]
    fn lessons_are_told_only_when_there_is_news() {
        let seen = |start: &str, seen: &str| MemorySeen {
            start: start.into(),
            seen: seen.into(),
        };
        // A session from before there were lessons hears of the first one.
        assert_eq!(lessons_for_turn(true, None, "", "hi"), (seen("", ""), None));
        let (held, note) = lessons_for_turn(true, None, "- a", "hi");
        assert_eq!(held, seen("", "- a"));
        assert!(note.unwrap().contains("- a"));
        // A new session has them in its instructions.
        assert_eq!(lessons_for_turn(false, None, "- a", "hi"), (seen("- a", "- a"), None));
        // All gone is news too.
        let (_, note) = lessons_for_turn(true, Some(seen("- a", "- a")), "", "hi");
        assert!(note.unwrap().ends_with("Removed, stop following:\n- a"));
        // A resumed session hears of the lines that differ, not of the rest.
        let before = "# Feedback lessons\n- Avoid: emoji\n- Avoid: long answers\n- Keep: the summary first";
        let now = "# Feedback lessons\n- Keep: the summary first\n- Avoid: very long answers\n- Avoid: tables\n- Avoid: emoji";
        let (held, note) = lessons_for_turn(true, Some(seen(before, before)), now, "hi");
        assert_eq!(held, seen(before, now));
        let note = note.unwrap();
        assert!(note.contains("Added:\n- Avoid: tables"), "{note}");
        assert!(note.contains("- Avoid: long answers -> Avoid: very long answers"), "{note}");
        assert!(!note.contains("emoji") && !note.contains("summary"), "{note}");
        // Lines that only changed places are no news.
        let moved = "# Feedback lessons\n- Keep: the summary first\n- Avoid: emoji\n- Avoid: long answers";
        assert_eq!(lessons_for_turn(true, Some(seen(before, before)), moved, "hi").1, None);
        // After a compact folded the notes, every line comes again.
        let (held, note) = lessons_for_turn(true, Some(seen(before, LESSONS_FOLDED)), now, "hi");
        assert_eq!(held, seen(before, now));
        assert!(note.unwrap().contains("<lessons>\n# Feedback lessons\n- Keep"));
        // A slash command has to come first, so the news waits a turn.
        assert_eq!(lessons_for_turn(true, Some(seen(before, before)), now, "/compact"), (seen(before, before), None));
        assert_eq!(with_lessons("m", ""), "m");
        assert_eq!(with_lessons("", "l"), "l");
        assert_eq!(with_lessons("m", "l"), "m\n\nl");
    }

    #[test]
    fn a_compact_marks_the_turn_compacted() {
        let mut st = ParseState::default();
        ingest_line(
            CliKind::Claude,
            r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"auto","pre_tokens":160000}}"#,
            &mut st,
        );
        assert!(st.compacted);
        assert!(st.compact_at.is_some());
        assert!(!st.compacting);
        assert!(!st.got_text);
        let mut st = ParseState::default();
        ingest_line(
            CliKind::Grok,
            r#"{"method":"_x.ai/session/update","params":{"update":{"sessionUpdate":"auto_compact_completed"}}}"#,
            &mut st,
        );
        assert!(st.compacted);
        assert!(st.compact_at.is_some());
        // A compact that has only started is running: the balloon is up.
        let mut st = ParseState::default();
        ingest_line(
            CliKind::Grok,
            r#"{"method":"session/update","params":{"update":{"sessionUpdate":"auto_compact_started"}}}"#,
            &mut st,
        );
        assert!(st.compacted);
        assert!(st.compacting);
        assert!(st.compact_at.is_none());
        ingest_line(
            CliKind::Grok,
            r#"{"method":"session/update","params":{"update":{"sessionUpdate":"auto_compact_failed"}}}"#,
            &mut st,
        );
        assert!(!st.compacting, "a failed compact left the balloon up");
        // Claude says when it starts and stops, then where the summary begins.
        let mut st = ParseState::default();
        ingest_line(
            CliKind::Claude,
            r#"{"type":"system","subtype":"status","status":"compacting"}"#,
            &mut st,
        );
        assert!(st.compacting && !st.compacted);
        ingest_line(
            CliKind::Claude,
            r#"{"type":"system","subtype":"status","status":null,"compact_result":"success"}"#,
            &mut st,
        );
        assert!(!st.compacting);
        let mut st = ParseState::default();
        ingest_line(
            CliKind::Claude,
            r#"{"type":"system","subtype":"init"}"#,
            &mut st,
        );
        assert!(!st.compacted);
    }

    /// A tell compacted mid-turn is put back on the next prompt. A slash
    /// command does not spend it, and a later turn that is not a tell does
    /// not throw away one already saved.
    #[test]
    fn a_compacted_tell_is_repeated_on_the_next_prompt() {
        crate::paths::testing::with_home("tell-repeat", || {
            let agent = "tell-repeat-bot";
            let tell = "[crew from:designer]\n묶음 D를 고쳐 주세요";
            for plain in [
                "그냥 해줘",
                "[crew routine:morning]\n아침 보고",
                "[crew system]\n노트",
                "[crew from:crew]\n시스템",
            ] {
                arm_tell(agent, plain);
                assert!(armed_tell(agent).is_none(), "{plain}");
            }
            arm_tell(agent, tell);
            assert_eq!(armed_tell(agent).as_deref(), Some(tell));

            note_compacted_tell(agent);
            assert!(paths::cli_tell_path(agent).is_file());
            let (next, repeated) = with_repeated_tell(agent, "이어서 해줘".into());
            assert!(repeated);
            assert!(next.contains("Do not answer this note"));
            assert!(next.contains("<tell>"));
            assert!(next.contains(tell));
            assert!(next.ends_with("이어서 해줘"));

            let (slash, slash_repeated) = with_repeated_tell(agent, "/compact".into());
            assert!(!slash_repeated);
            assert_eq!(slash, "/compact");
            assert!(paths::cli_tell_path(agent).is_file());

            // What a later turn does once it has kept the note.
            clear_saved_tell(agent);
            assert!(!paths::cli_tell_path(agent).exists());

            arm_tell(agent, tell);
            note_compacted_tell(agent);
            arm_tell(agent, "사용자가 이어서");
            note_compacted_tell(agent);
            let saved = std::fs::read_to_string(paths::cli_tell_path(agent)).unwrap();
            assert!(saved.contains("묶음 D를 고쳐 주세요"), "{saved}");

            let long = format!("[crew from:designer]\n{}끝", "가".repeat(9_000));
            arm_tell(agent, &long);
            note_compacted_tell(agent);
            let saved = std::fs::read_to_string(paths::cli_tell_path(agent)).unwrap();
            assert!(saved.contains("[crew from:designer]"));
            assert!(saved.contains('끝'));
            assert!(saved.contains('…'));
            assert!(saved.chars().count() < long.chars().count());
            arm_tell(agent, "done");
        });
    }

    #[test]
    fn shared_memory_note_holds_the_live_list() {
        crate::paths::testing::with_home("shared-turn", || {
            crate::memory::write_shared("harbor is closed").unwrap();
            let alpha = AgentConfig::new("alpha".into(), "Alpha".into(), vec!["grok".into()], None);
            let beta = AgentConfig::new("beta".into(), "Beta".into(), vec!["grok".into()], None);
            let roster = [alpha.clone(), beta];
            let note = shared_note_for_turn("hi", &alpha, &roster).unwrap();
            assert!(note.contains("Shared memory"));
            assert!(note.contains("beta — Beta"));
            assert!(note.contains("You are `alpha` (Alpha)."));
            assert!(note.contains("harbor is closed"));
            assert!(shared_note_for_turn("/compact", &alpha, &roster).is_none());
            assert!(shared_note_for_turn("/compact keep the API notes", &alpha, &roster).is_none());
            let path = shared_note_for_turn("/Users/me/shot.png 이거 봐줘", &alpha, &roster)
                .expect("a path still gets the live list");
            assert!(path.contains("beta — Beta"));
            assert!(!note.contains("Group memory"));
            crate::groups::save(&[crate::groups::SidebarGroup {
                id: "g1".into(),
                name: "app".into(),
                collapsed: false,
                items: vec!["agent:alpha".into()],
                path: Some("/tmp/app".into()),
                lead: None,
                worktree: crate::groups::WorktreeChoice::On,
            }])
            .unwrap();
            let empty = shared_note_for_turn("hi", &alpha, &roster).unwrap();
            assert!(empty.ends_with("# Group memory (app)\nNotes every bot in the group you are in shares.\n(none)\n"), "{empty}");
            crate::memory::write_group("g1", "ship on fridays").unwrap();
            let note = shared_note_for_turn("hi", &alpha, &roster).unwrap();
            assert!(note.contains("# Group memory (app)\n"), "{note}");
            assert!(note.ends_with("ship on fridays\n"), "{note}");
            let beta_note = shared_note_for_turn("hi", &roster[1], &roster).unwrap();
            assert!(!beta_note.contains("Group memory"));
        });
    }

    /// The lead line is read from the group on disk. A resumed session hears
    /// a new lead, or none, on the next turn, because the note text changed.
    #[test]
    fn a_changed_lead_is_on_the_next_shared_note() {
        crate::paths::testing::with_home("lead-note", || {
            let bot = |id: &str, name: &str| {
                AgentConfig::new(id.into(), name.into(), vec!["grok".into()], None)
            };
            let lead = bot("bot-lead", "Designer");
            let member = bot("bot-member", "Junior");
            let outside = bot("bot-out", "Out");
            let roster = [lead.clone(), member.clone(), outside.clone()];
            let group = |lead_id: Option<&str>| crate::groups::SidebarGroup {
                id: "g1".into(),
                name: "Crew".into(),
                collapsed: false,
                items: vec!["agent:bot-lead".into(), "agent:bot-member".into()],
                path: None,
                lead: lead_id.map(str::to_string),
                worktree: crate::groups::WorktreeChoice::On,
            };
            crate::groups::save(&[group(Some("bot-lead"))]).unwrap();
            let member_note = shared_note_for_turn("hi", &member, &roster).unwrap();
            assert!(member_note.contains(
                "The lead of this group is `@bot-lead` (Designer). On work the lead assigned with `crew tell`, report the result to the lead once."
            ), "{member_note}");
            assert!(!member_note.contains("do not run `crew ask`"));
            assert!(member_note.contains(
                "A question for the user goes in `crew ask` as usual: Crew sends it to the lead, who answers or asks the user"
            ));
            assert!(member_note.contains(
                "When the user tells you the work directly, answer the user as usual and use `crew ask`;"
            ));
            assert!(!member_note.contains("You are the lead of this group"));

            let lead_note = shared_note_for_turn("hi", &lead, &roster).unwrap();
            assert!(lead_note.contains(
                "You are the lead of this group: you give teammates work and take their reports. A teammate's question reaches you as `[crew handoff question … · card <id>]`"
            ), "{lead_note}");
            assert!(!lead_note.contains("The lead of this group is"));

            let outside_note = shared_note_for_turn("hi", &outside, &roster).unwrap();
            assert!(!outside_note.contains("The lead of this group is"));
            assert!(!outside_note.contains("You are the lead of this group"));

            crate::groups::save(&[group(None)]).unwrap();
            let cleared = shared_note_for_turn("hi", &member, &roster).unwrap();
            assert!(!cleared.contains("The lead of this group is"), "{cleared}");
            assert!(!cleared.contains("You are the lead of this group"), "{cleared}");
            assert!(shared_note_due(false, true, Some(&member_note), &cleared));

            crate::groups::save(&[group(Some("bot-member"))]).unwrap();
            let swapped = shared_note_for_turn("hi", &member, &roster).unwrap();
            assert!(swapped.contains("You are the lead of this group"), "{swapped}");
            assert!(shared_note_due(false, true, Some(&cleared), &swapped));
            let former = shared_note_for_turn("hi", &lead, &roster).unwrap();
            assert!(
                former.contains("The lead of this group is `@bot-member` (Junior)."),
                "{former}"
            );
        });
    }

    #[test]
    fn uuid_is_lowercase_hyphenated() {
        let id = new_cli_uuid();
        assert_eq!(id.len(), 36);
        assert_eq!(id.chars().nth(14), Some('4'));
        assert!(id.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
    }
}
