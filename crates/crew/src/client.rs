use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use crate::sys::ipc::Client as UnixStream;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context};

use crate::config::AgentConfig;
use crate::paths;
use crate::protocol::{Event, Request};

/// A request the daemon answers out of its own state. Everything it does for
/// one is bounded, so silence past this means wedged rather than busy.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(15);

/// The liveness probe, and the only request whose job is to notice trouble.
/// The window polls it every second, so it has to give up inside that.
const PING_TIMEOUT: Duration = Duration::from_millis(900);

/// One short line into a socket buffer. Taking this long means nobody is
/// draining it.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// A router's connect and its answer each get eight seconds; a join is two.
const REMOTE_TIMEOUT: Duration = Duration::from_secs(40);

/// How long the whole exchange may take. `Ask` waits on a person for
/// `ASK_WAIT`, then `crew ask` says the card is still open. `None` is for
/// `Subscribe`, a stream the daemon keeps pushing to. Every other variant is a question the daemon answers, and
/// leaving them unbounded parked the caller for good when a socket took the
/// connection and then went quiet.
///
/// Matched exhaustively on purpose: a new long-running request should not
/// inherit a fifteen-second guillotine from a catch-all.
fn answer_timeout(req: &Request) -> Option<Duration> {
    match req {
        // A person may take longer; `crew ask` then says the card is still
        // open (`ask_within`) instead of being cut off by its CLI.
        Request::Ask { .. } | Request::SecretRequest { .. } => Some(ASK_WAIT),
        // A push or a slow API: the helper's own limit, and a little more.
        Request::SecretRun { .. } => Some(crate::secret_tools::RUN_LIMIT + Duration::from_secs(30)),
        Request::Subscribe => None,
        // A sweep walks for as long as the files take. The window reads every
        // event on the socket; `rpc` keeps only `SweepFound` or `SweepDone`.
        Request::SweepFind | Request::SweepMask { .. } | Request::SweepCancel => None,
        Request::SweepOpen { .. } => Some(ANSWER_TIMEOUT),
        Request::AskClose { .. }
        | Request::SecretAnswer { .. }
        | Request::SecretList { .. }
        | Request::SecretForget { .. }
        | Request::SecretUpdate { .. }
        | Request::SecretPut { .. }
        | Request::AccountPut { .. }
        | Request::AccountForget { .. }
        | Request::AccountPickForget { .. } => Some(ANSWER_TIMEOUT),
        Request::Ping => Some(PING_TIMEOUT),
        Request::Storage { .. }
        | Request::ChatRetention
        | Request::ChatRetentionPreview { .. }
        | Request::SetChatRetention { .. }
        | Request::LocateFile { .. }
        | Request::Notes { .. }
        | Request::List
        | Request::Send { .. }
        | Request::HoldSend { .. }
        | Request::SecretCheck { .. }
        | Request::SaveNotes { .. }
        | Request::LessonPut { .. }
        | Request::FeedbackRate { .. }
        | Request::CancelHeld { .. }
        | Request::Tell { .. }
        | Request::ShowFile { .. }
        | Request::Reconnect { .. }
        | Request::Input { .. }
        | Request::Resize { .. }
        | Request::Snapshot { .. }
        | Request::LoginStart { .. }
        | Request::LoginInput { .. }
        | Request::LoginCancel { .. }
        | Request::LoginScreen { .. }
        | Request::Messages { .. }
        | Request::PictureQuotes { .. }
        | Request::Forwards { .. }
        | Request::Bookmarks
        | Request::SetBookmark { .. }
        | Request::MessagesPage { .. }
        | Request::ArchiveItems { .. }
        | Request::AddAgent { .. }
        | Request::CloneAgent { .. }
        | Request::RemoveAgent { .. }
        | Request::SetAgent { .. }
        | Request::SetCli { .. }
        | Request::Reset { .. }
        | Request::AddRoutine { .. }
        | Request::RemoveRoutine { .. }
        | Request::SetRoutineEnabled { .. }
        | Request::RunRoutine { .. }
        | Request::EditRoutine { .. }
        | Request::RoutineRuns { .. }
        | Request::FallbackStandings
        | Request::Interrupt { .. }
        | Request::CancelQueued { .. }
        | Request::EditQueued { .. }
        | Request::SendQueued { .. }
        | Request::Approve { .. }
        | Request::AnswerChoice { .. }
        | Request::UndoAnswer { .. }
        | Request::SendHeldNow { .. }
        | Request::SnoozeChoice { .. }
        | Request::HandOffChoice { .. }
        | Request::AnswerAs { .. }
        | Request::Search { .. }
        | Request::RemoteList
        | Request::RemoteSet { .. }
        | Request::TeamMemory { .. }
        | Request::Mobile { .. }
        | Request::GroupArchive { .. }
        | Request::BotArchive { .. }
        | Request::AgentDone { .. }
        | Request::GroupAdd { .. }
        | Request::GroupMember { .. }
        | Request::GroupSetLead { .. }
        | Request::TeamPropose { .. }
        | Request::SubPropose { .. }
        | Request::GetSubCleanup { .. }
        | Request::SetSubCleanup { .. }
        | Request::KeepSub { .. }
        | Request::Skill { .. }
        | Request::Shutdown => Some(ANSWER_TIMEOUT),
        // These wait on a router somewhere on the network.
        Request::RemoteProbe { .. }
        | Request::RemoteJoin { .. }
        | Request::RemoteLeave { .. }
        | Request::TeamMemoryAppend { .. }
        | Request::TeamMemorySet { .. } => Some(REMOTE_TIMEOUT),
    }
}

pub fn rpc(req: Request) -> anyhow::Result<Event> {
    let answer = answer_timeout(&req);
    rpc_within(req, answer)
}

/// Like `rpc`, but a dead socket is brought back first and the request is
/// tried once more. The window polls this from `daemon_ping`. Message fetches
/// stay on `rpc`: they run on the UI thread several times a second, and
/// waiting out a daemon start there would freeze the window.
///
/// One extra try, not a loop. A daemon that cannot stay up has to surface on
/// the banner instead of being spawned again inside the same call.
pub fn rpc_connected(req: Request) -> anyhow::Result<Event> {
    rpc_recovering(req, !running_as_agent(), ensure_daemon)
}

fn rpc_recovering(
    req: Request,
    allow_restart: bool,
    bring_up: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<Event> {
    let answer = answer_timeout(&req);
    match rpc_within(req.clone(), answer) {
        Ok(ev) => Ok(ev),
        Err(err) if allow_restart && wants_reconnect(&req) && connection_lost(&err) => {
            // A daemon that accepted and then dropped this one socket is still
            // there. Starting another would unlink it (issue #25).
            if !paths::is_socket_live() {
                bring_up()?;
            }
            rpc_within(req, answer)
        }
        Err(err) => Err(err),
    }
}

fn wants_reconnect(req: &Request) -> bool {
    // `stop_daemon` reaches `Shutdown` while it may already be inside
    // `ensure_daemon`. Restarting from that failure would put the daemon back
    // and then deadlock on the spawn lock.
    !matches!(req, Request::Shutdown)
}

/// The socket never connected, or the daemon went away on it. A timeout is
/// not this: the daemon accepted, and killing it would drop the turn it is in.
fn connection_lost(err: &anyhow::Error) -> bool {
    let top = err.to_string();
    if top.contains("cannot connect to daemon") || top.contains("daemon closed the connection") {
        return true;
    }
    err.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|io| {
            matches!(
                io.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::NotConnected
                    | std::io::ErrorKind::BrokenPipe
            )
        })
    })
}

fn rpc_within(req: Request, answer: Option<Duration>) -> anyhow::Result<Event> {
    let mut stream = connect()?;
    // `connect` arms every socket with `ANSWER_TIMEOUT`. Subscribe is a
    // stream, so that default would cut it off.
    if answer.is_none() {
        stream.set_read_timeout(None).map_err(closed_early)?;
    }
    let line = req.to_line()?;
    writeln!(stream, "{line}").map_err(stalled)?;
    stream.flush().map_err(stalled)?;
    // The budget is for the exchange, not for one read. The loop below skips
    // events that do not answer this request, and re-arming the full timeout
    // each time would let a daemon dribbling one unrelated event a second keep
    // a caller here forever.
    let deadline = answer.map(|answer| Instant::now() + answer);
    read_answer(stream, &req, deadline)
}

/// Narrow the read budget to `left`. macOS refuses the option with EINVAL
/// once the daemon has closed its end, even with its answer still in the
/// buffer. That is no error here: the read after it cannot block on a closed
/// socket, and gets the answer or the end.
fn arm_read(stream: &UnixStream, left: Duration) -> anyhow::Result<()> {
    match stream.set_read_timeout(Some(left)) {
        Err(err) if err.kind() != std::io::ErrorKind::InvalidInput => Err(err.into()),
        _ => Ok(()),
    }
}

/// The first event on `stream` that answers `req`, by `deadline`.
fn read_answer(
    stream: UnixStream,
    req: &Request,
    deadline: Option<Instant>,
) -> anyhow::Result<Event> {
    let mut reader = BufReader::new(stream);
    let mut buf = String::new();
    let mut deadline = deadline;
    // A bot's request the daemon took to the user on a card. Waiting on it
    // runs out like `crew ask`, and then this is what is said.
    let mut pending: Option<Event> = None;
    loop {
        if let Some(deadline) = deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return pending.ok_or_else(no_answer);
            }
            arm_read(reader.get_ref(), left)?;
        }
        buf.clear();
        let n = match reader.read_line(&mut buf) {
            Ok(n) => n,
            Err(err)
                if pending.is_some()
                    && matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
            {
                return Ok(pending.take().expect("pending"));
            }
            Err(err) => return Err(stalled(err)),
        };
        if n == 0 {
            bail!("daemon closed the connection");
        }
        // The daemon's own reader skips these; a blank line is not a protocol
        // error to report back.
        if buf.trim().is_empty() {
            continue;
        }
        let ev = Event::from_line(buf.trim_end())?;
        if let Event::Pending { note, .. } = &ev {
            eprintln!("{note}");
            deadline = Some(Instant::now() + ASK_WAIT);
            pending = Some(ev);
            continue;
        }
        if answers(req, &ev) {
            return Ok(ev);
        }
    }
}

/// What a bot's command says when the card it waited on has no answer yet.
pub fn pending_still_open(ko: bool) -> &'static str {
    if ko {
        "아직 답이 없어요. 카드는 채팅에 그대로 열려 있어요. 사용자가 허락하면 Crew가 실행하고 결과를 메시지로 알려 줘요. 같은 명령을 다시 하지 말고 지금 턴을 끝내세요."
    } else {
        "No answer yet. The card is still open in your chat. If the user allows it, Crew does it and tells you the result in a message. Do not run the command again; end your turn now."
    }
}

/// Whether `ev` is the daemon's answer to `req`, rather than a broadcast
/// that happened to arrive on the same socket. An error answers anything.
///
/// Matched on the request exhaustively, like `answer_timeout`: a catch-all
/// here once left `ShowFile` with no answer at all, so `crew show` put its
/// row in the chat, waited out the deadline on the `Ok` it skipped, and
/// failed; the bot tried again and the file showed twice.
fn answers(req: &Request, ev: &Event) -> bool {
    if matches!(ev, Event::Error { .. }) {
        return true;
    }
    match req {
        Request::Ping => matches!(ev, Event::Pong),
        Request::Storage { .. } => matches!(ev, Event::Storage { .. }),
        Request::ChatRetention => matches!(ev, Event::ChatRetention { .. }),
        Request::ChatRetentionPreview { .. } => matches!(ev, Event::ChatRetentionPreview { .. }),
        Request::SetChatRetention { .. } => matches!(ev, Event::Ok),
        Request::LocateFile { .. } => matches!(ev, Event::Located { .. }),
        Request::Notes { .. } => matches!(ev, Event::Notes { .. }),
        Request::List => matches!(ev, Event::Agents { .. }),
        // A stream: nothing on it ends the call.
        Request::Subscribe => false,
        Request::Tell { .. } => matches!(ev, Event::Told { .. } | Event::Ok),
        Request::Snapshot { .. } => matches!(ev, Event::Snapshot { .. }),
        Request::Messages { .. } => matches!(ev, Event::Messages { .. }),
        Request::PictureQuotes { .. } => matches!(ev, Event::PictureQuotes { .. }),
        Request::Forwards { .. } => matches!(ev, Event::Forwards { .. }),
        Request::Bookmarks => matches!(ev, Event::Bookmarks { .. }),
        Request::SetBookmark { .. } => matches!(ev, Event::Ok),
        Request::LoginScreen { .. } => matches!(ev, Event::LoginScreen { .. }),
        Request::LoginStart { .. } | Request::LoginInput { .. } | Request::LoginCancel { .. } => {
            matches!(ev, Event::Ok)
        }
        Request::MessagesPage { .. } => matches!(ev, Event::MessagesPage { .. }),
        Request::ArchiveItems { .. } => matches!(ev, Event::ArchiveItems { .. }),
        Request::CloneAgent { .. } => {
            matches!(ev, Event::Cloned { .. } | Event::Ok | Event::Agents { .. })
        }
        Request::AddAgent { .. }
        | Request::RemoveAgent { .. }
        | Request::SetAgent { .. }
        | Request::SetCli { .. }
        | Request::AddRoutine { .. }
        | Request::RemoveRoutine { .. }
        | Request::SetRoutineEnabled { .. }
        | Request::RunRoutine { .. }
        | Request::EditRoutine { .. } => matches!(ev, Event::Ok | Event::Agents { .. }),
        Request::Reset { .. } => matches!(ev, Event::Reset { .. } | Event::Ok),
        Request::RoutineRuns { .. } => matches!(ev, Event::RoutineRuns { .. }),
        Request::FallbackStandings => matches!(ev, Event::FallbackStandings { .. }),
        Request::Reconnect { .. } => matches!(ev, Event::Reconnecting { .. }),
        Request::Ask { .. } | Request::SecretRequest { .. } => matches!(ev, Event::Answered { .. }),
        Request::AskClose { .. } => matches!(ev, Event::AskClosed { .. }),
        Request::AnswerAs { .. } => matches!(ev, Event::Answered { .. }),
        Request::SecretList { .. } => matches!(ev, Event::Secrets { .. }),
        Request::SecretRun { .. } => matches!(ev, Event::SecretRan { .. }),
        Request::SecretUpdate { .. } | Request::SecretPut { .. } => matches!(ev, Event::Secret { .. }),
        Request::AccountPut { .. } => matches!(ev, Event::Account { .. }),
        Request::SecretAnswer { .. }
        | Request::SecretForget { .. }
        | Request::AccountForget { .. }
        | Request::AccountPickForget { .. } => {
            matches!(ev, Event::Ok)
        }
        Request::Search { .. } => matches!(ev, Event::Search { .. }),
        Request::RemoteProbe { .. } => matches!(ev, Event::RemoteServer { .. }),
        Request::RemoteList => matches!(ev, Event::Remotes { .. }),
        Request::TeamMemory { .. } => matches!(ev, Event::TeamMemory { .. }),
        Request::Mobile { .. } => matches!(ev, Event::Mobile { .. }),
        Request::GroupArchive { .. } | Request::BotArchive { .. } => matches!(ev, Event::GroupArchive { .. }),
        Request::AgentDone { .. } => matches!(ev, Event::Answered { .. }),
        Request::GroupAdd { .. } => matches!(ev, Event::Group { .. }),
        Request::GroupMember { .. } => matches!(ev, Event::Group { .. } | Event::Ok),
        Request::GroupSetLead { .. } => matches!(ev, Event::Group { .. }),
        Request::TeamPropose { .. } => matches!(ev, Event::Team { .. }),
        Request::SubPropose { .. } => matches!(ev, Event::Subs { .. }),
        Request::GetSubCleanup { .. } | Request::SetSubCleanup { .. } | Request::KeepSub { .. } => {
            matches!(ev, Event::SubCleanup { .. })
        }
        Request::TeamMemoryAppend { .. } | Request::TeamMemorySet { .. } => {
            matches!(ev, Event::Ok | Event::TeamMemoryConflict)
        }
        Request::Skill { .. } => matches!(ev, Event::Skills { .. } | Event::SkillDone { .. }),
        Request::SaveNotes { .. } => matches!(ev, Event::Ok | Event::NotesChanged),
        Request::Shutdown => matches!(ev, Event::Shutdown | Event::Ok),
        Request::SweepFind => matches!(ev, Event::SweepFound { .. }),
        Request::SweepMask { .. } => matches!(ev, Event::SweepDone { .. }),
        Request::SweepCancel => matches!(ev, Event::Ok | Event::SweepDone { .. }),
        Request::SweepOpen { .. } => matches!(ev, Event::Ok),
        Request::Send { .. }
        | Request::HoldSend { .. }
        | Request::SecretCheck { .. }
        | Request::LessonPut { .. }
        | Request::FeedbackRate { .. }
        | Request::CancelHeld { .. }
        | Request::Input { .. }
        | Request::Resize { .. }
        | Request::Interrupt { .. }
        | Request::CancelQueued { .. }
        | Request::EditQueued { .. }
        | Request::SendQueued { .. }
        | Request::Approve { .. }
        | Request::ShowFile { .. }
        | Request::AnswerChoice { .. }
        | Request::UndoAnswer { .. }
        | Request::SendHeldNow { .. }
        | Request::SnoozeChoice { .. }
        | Request::HandOffChoice { .. }
        | Request::RemoteJoin { .. }
        | Request::RemoteSet { .. }
        | Request::RemoteLeave { .. } => matches!(ev, Event::Ok),
    }
}

/// The daemon took the connection and the budget ran out before it answered.
/// A type, so `crew ask` can tell "no answer yet" from a real failure.
#[derive(Debug)]
struct NoAnswer;

impl std::fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "daemon took the connection but did not answer ({})",
            paths::socket_path().display()
        )
    }
}

impl std::error::Error for NoAnswer {}

fn no_answer() -> anyhow::Error {
    anyhow::Error::new(NoAnswer)
}

/// How long `crew ask` waits on the card before it gives the wait back. A
/// CLI stops a tool at a time limit, ten minutes at most, and tells the bot
/// only that it stopped, which read as "the card closed". Ending first lets
/// `crew ask` say what is true: the card is still open.
pub const ASK_WAIT: Duration = Duration::from_secs(9 * 60);

/// After `ASK_WAIT`, how long `crew ask` still listens once it has said it is
/// leaving, for an answer the daemon was already writing.
const ASK_GRACE: Duration = Duration::from_secs(2);

/// What `crew ask` says when `ASK_WAIT` runs out. Leaving closes only this
/// connection; the daemon keeps the card, and the answer goes to the bot as a
/// message of its own.
pub const ASK_STILL_OPEN: &str = "No answer yet. The card is still open in the chat. When the user picks, their answer comes to you as a new message. Do not run crew ask again for this question, and do not say the card closed. If something else settles it first, take the card back with `crew ask close --reason \"...\"`. End your turn now.";

/// What a waiting `crew ask` says when the user sends a message: the card
/// stays open, and the message is read once the turn ends.
pub const ASK_PAST_MESSAGE: &str = "The user sent a message while you were waiting. The card is still open in the chat, and their answer to it comes to you as a new message. Do not run crew ask again for this question, and do not say the card closed. The message reaches you when this turn ends, so end your turn now.";

/// What `crew secret request` says when `ASK_WAIT` runs out.
pub const SECRET_STILL_OPEN: &str = "No answer yet. The secret card is still open in the chat. When the user fills it in, a message tells you it is ready. Do not run crew secret request again for it. End your turn now.";

/// A sweep as the window reads it: every event goes to `on` as it comes, up to
/// the result. `on` answering false hangs up, which stops a search and leaves a
/// mask running.
pub fn sweep(req: Request, mut on: impl FnMut(Event) -> bool) -> anyhow::Result<()> {
    let mut stream = connect()?;
    // A walk takes as long as the files do.
    stream.set_read_timeout(None).map_err(closed_early)?;
    writeln!(stream, "{}", req.to_line()?).map_err(stalled)?;
    stream.flush().map_err(stalled)?;
    for line in BufReader::new(stream).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        match Event::from_line(line.trim_end())? {
            Event::Error { message } => bail!("{message}"),
            ev => {
                // A cancelled search ends with `SweepDone`, not `SweepFound`.
                let last = matches!(ev, Event::SweepFound { .. } | Event::SweepDone { .. });
                if !on(ev) || last {
                    return Ok(());
                }
            }
        }
    }
    bail!("the sweep stopped")
}

/// How an `Ask` ended for the caller.
#[derive(Debug)]
pub enum AskOutcome {
    /// The person's answer, or the daemon's error.
    Answer(Event),
    /// The card is up and nobody answered within the wait. It stays open.
    StillOpen,
}

/// Ask and wait up to `wait`. "Still open" needs the daemon's word that the
/// card is up; a daemon that never said so, or hung up, is a failure.
pub fn ask_within(req: Request, wait: Duration) -> anyhow::Result<AskOutcome> {
    let mut stream = connect()?;
    writeln!(stream, "{}", req.to_line()?).map_err(stalled)?;
    stream.flush().map_err(stalled)?;
    let mut reader = BufReader::new(stream);
    let mut opened = false;
    let deadline = Instant::now() + wait;
    loop {
        match read_event(&mut reader, deadline)? {
            Some(Event::Ok) => opened = true,
            Some(ev @ (Event::Answered { .. } | Event::Error { .. })) => {
                return Ok(AskOutcome::Answer(ev));
            }
            Some(_) => {}
            None => break,
        }
    }
    if !opened {
        return Err(no_answer());
    }
    // Say we are leaving, then hear out an answer already on its way. The
    // daemon either writes it here or keeps the card and sends it later.
    let _ = reader.get_ref().shutdown(std::net::Shutdown::Write);
    let grace = Instant::now() + ASK_GRACE;
    loop {
        match read_event(&mut reader, grace) {
            Ok(Some(ev @ (Event::Answered { .. } | Event::Error { .. }))) => {
                return Ok(AskOutcome::Answer(ev));
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => return Ok(AskOutcome::StillOpen),
        }
    }
}

/// The next event before `deadline`, or `None` once it passes. A daemon that
/// hangs up is an error.
fn read_event(
    reader: &mut BufReader<UnixStream>,
    deadline: Instant,
) -> anyhow::Result<Option<Event>> {
    let mut buf = String::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(None);
        }
        reader
            .get_ref()
            .set_read_timeout(Some(left))
            .map_err(closed_early)?;
        buf.clear();
        match reader.read_line(&mut buf) {
            Ok(0) => bail!("daemon closed the connection"),
            Ok(_) if buf.trim().is_empty() => continue,
            Ok(_) => return Ok(Some(Event::from_line(buf.trim_end())?)),
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Ok(None);
            }
            Err(err) => return Err(err.into()),
        }
    }
}

/// A stall and a real IO error read the same from a caller's side unless the
/// timeout is named; keep the OS error as the cause so EAGAIN and ETIMEDOUT
/// stay distinguishable.
fn stalled(err: std::io::Error) -> anyhow::Error {
    match err.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
            anyhow::Error::from(err).context(NoAnswer)
        }
        _ => err.into(),
    }
}

/// Deadlines belong to the connection, so nothing that reaches for one gets an
/// untimed socket. `rpc_within` narrows the read budget per request.
pub fn connect() -> anyhow::Result<UnixStream> {
    let stream = crate::sys::ipc::connect(&paths::socket_path()).with_context(|| {
        format!(
            "cannot connect to daemon at {}",
            paths::socket_path().display()
        )
    })?;
    stream
        .set_write_timeout(Some(WRITE_TIMEOUT))
        .and_then(|()| stream.set_read_timeout(Some(ANSWER_TIMEOUT)))
        .map_err(closed_early)?;
    Ok(stream)
}

/// macOS refuses a socket option with EINVAL once the daemon has closed the
/// socket. That is a lost connection, so the caller retries as for one.
fn closed_early(err: std::io::Error) -> anyhow::Error {
    if err.kind() == std::io::ErrorKind::InvalidInput {
        anyhow::Error::from(err).context("daemon closed the connection")
    } else {
        err.into()
    }
}

pub fn tell_from(explicit: Option<String>) -> String {
    let explicit = explicit.and_then(|s| {
        let t = s.trim().to_string();
        if t.is_empty() {
            None
        } else {
            Some(t)
        }
    });
    if let Some(from) = explicit {
        return from;
    }
    std::env::var("CREW_AGENT_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "user".into())
}

fn running_as_agent() -> bool {
    std::env::var("CREW_AGENT_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .is_some()
}

/// One start at a time. The window's ping can overlap itself, and two spawns
/// would each unlink the other's socket (issue #25).
static SPAWN: Mutex<()> = Mutex::new(());

/// A start that just failed. Pings already in flight would otherwise each
/// spawn again, and a hot poll is five times a second.
static SPAWN_FAILURE: Mutex<Option<(Instant, String)>> = Mutex::new(None);

const SPAWN_BACKOFF: Duration = Duration::from_secs(2);

/// How long a restart may take before a tell or a start gives up. The daemon
/// does its roster work before the socket exists, and failing at four seconds
/// made the app spawn another one.
pub const DAEMON_WAIT: Duration = Duration::from_secs(30);

fn daemon_usable() -> bool {
    paths::is_socket_live()
        && (paths::daemon_version_matches(env!("CARGO_PKG_VERSION")) || running_as_agent())
}

fn lock_spawn_failure() -> std::sync::MutexGuard<'static, Option<(Instant, String)>> {
    SPAWN_FAILURE.lock().unwrap_or_else(|err| err.into_inner())
}

fn clear_spawn_failure() {
    *lock_spawn_failure() = None;
}

fn remember_spawn_failure(message: String) {
    *lock_spawn_failure() = Some((Instant::now(), message));
}

fn recent_spawn_failure() -> Option<anyhow::Error> {
    match lock_spawn_failure().as_ref() {
        Some((at, message)) if at.elapsed() < SPAWN_BACKOFF => Some(anyhow::anyhow!("{message}")),
        _ => None,
    }
}

/// How long a daemon found usable is taken as still usable. The window asks
/// for the bot list and the open chat up to ten times a second, and each
/// check opened a socket and read the version file. A daemon that went in
/// that moment fails the request, and the next one after it starts it again.
const USABLE_FOR: Duration = Duration::from_secs(1);

/// The socket last found usable, and when. Per socket: another home is
/// another daemon.
fn recently_usable() -> std::sync::MutexGuard<'static, Option<(std::path::PathBuf, Instant)>> {
    static AT: std::sync::OnceLock<Mutex<Option<(std::path::PathBuf, Instant)>>> =
        std::sync::OnceLock::new();
    AT.get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

pub fn ensure_daemon() -> anyhow::Result<()> {
    let sock = paths::socket_path();
    let fresh = recently_usable()
        .as_ref()
        .is_some_and(|(at_sock, at)| *at_sock == sock && at.elapsed() < USABLE_FOR);
    if fresh {
        return Ok(());
    }
    if daemon_usable() {
        clear_spawn_failure();
        *recently_usable() = Some((sock, Instant::now()));
        return Ok(());
    }
    *recently_usable() = None;
    if running_as_agent() {
        // A bot must not spawn a daemon. During a restart the socket is down
        // while the new process still holds the lock, so wait it out instead
        // of dropping the tell.
        if paths::wait_for_socket(DAEMON_WAIT) {
            clear_spawn_failure();
            return Ok(());
        }
        bail!(
            "daemon is not running ({}); agent processes will not start one",
            paths::socket_path().display()
        );
    }
    let _guard = SPAWN.lock().unwrap_or_else(|err| err.into_inner());
    if paths::is_socket_live() {
        if paths::daemon_version_matches(env!("CARGO_PKG_VERSION")) {
            clear_spawn_failure();
            return Ok(());
        }
        // A packaged update replaces Crew.app in place. The desktop process
        // restarts the daemon so the new binary takes over. Agents never
        // reach this: `daemon_usable` already returned for them.
        crate::log::append(&format!(
            "stop: the daemon is {}, this is {}; starting the new one",
            paths::read_daemon_version().unwrap_or_else(|| "an unknown version".into()),
            env!("CARGO_PKG_VERSION")
        ));
        let _ = stop_daemon();
    } else if let Some(err) = recent_spawn_failure() {
        return Err(err);
    }
    if let Err(err) = start_daemon() {
        // Still booting: the next ping should wait again, not repeat this
        // failure for two seconds and spawn a second daemon.
        if !paths::daemon_coming_up() {
            remember_spawn_failure(err.to_string());
        }
        return Err(err);
    }
    clear_spawn_failure();
    Ok(())
}

/// What `own_responsibility` hands over: the system function that makes a
/// started process its own responsible process (see `sys::proc::Disclaim`).
#[cfg(target_os = "macos")]
type Disclaim = crate::sys::proc::Disclaim;
#[cfg(not(target_os = "macos"))]
type Disclaim = std::convert::Infallible;

/// The function the daemon is started with so that it is responsible for
/// itself and not the app that started it, or none where the system has no
/// such function: the daemon is then started as it always was.
fn own_responsibility() -> Option<Disclaim> {
    #[cfg(target_os = "macos")]
    {
        crate::sys::proc::disclaim_symbol()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// The daemon just started, as `start_daemon` waits for it.
enum Started {
    Child(std::process::Child),
    /// Started on its own responsibility, so there is no `Child` for it.
    #[cfg(target_os = "macos")]
    Pid(u32),
}

impl Started {
    /// How it ended, once it has.
    fn try_wait(&mut self) -> std::io::Result<Option<String>> {
        match self {
            Started::Child(child) => Ok(child.try_wait()?.map(|status| status.to_string())),
            #[cfg(target_os = "macos")]
            Started::Pid(pid) => {
                use std::os::unix::process::ExitStatusExt;
                let mut raw: libc::c_int = 0;
                // SAFETY: `raw` is ours; the pid is a child of this process.
                match unsafe { libc::waitpid(*pid as libc::pid_t, &mut raw, libc::WNOHANG) } {
                    0 => Ok(None),
                    -1 => Err(std::io::Error::last_os_error()),
                    _ => Ok(Some(std::process::ExitStatus::from_raw(raw).to_string())),
                }
            }
        }
    }
}

/// Start the daemon `cmd` describes. With `disclaim` it is its own
/// responsible process, so the local network and the folders of every bot's
/// CLI are judged as Crew's for as long as the daemon runs, and not as those
/// of the app that happened to start it, which may quit. If that start is
/// refused it is started the usual way.
fn launch_daemon(mut cmd: Command, log: &std::fs::File, disclaim: Option<Disclaim>) -> anyhow::Result<Started> {
    #[cfg(target_os = "macos")]
    if let Some(disclaim) = disclaim {
        match crate::sys::proc::spawn_disclaimed(disclaim, &cmd, log) {
            Ok(pid) => return Ok(Started::Pid(pid)),
            Err(err) => crate::log::append(&format!(
                "daemon: could not start it as its own responsible process ({err}); starting it the usual way"
            )),
        }
    }
    let _ = (log, disclaim);
    Ok(Started::Child(cmd.spawn().context("spawn crew daemon")?))
}

fn start_daemon() -> anyhow::Result<()> {
    paths::ensure_home()?;
    // Someone already holds the lock or a live pid. Wait for their socket.
    // Unlinking here used to delete the socket they had just bound. A daemon
    // on its way out holds the lock too: when it lets go with no socket up,
    // nobody is coming, so this start goes on instead of failing at the end
    // of the wait (an update's restart sat thirty seconds with no window).
    if paths::daemon_coming_up() {
        match paths::wait_for_socket_or_exit(DAEMON_WAIT) {
            paths::Waited::Live => return Ok(()),
            paths::Waited::Gone => {}
            paths::Waited::TimedOut => {
                bail!("daemon did not start. log tail:\n{}", log_tail())
            }
        }
    }
    if paths::socket_path().exists() && !paths::is_socket_live() {
        paths::remove_stale_socket();
    }
    if paths::is_socket_live() {
        return Ok(());
    }

    let exe = std::env::current_exe().context("current_exe")?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths::log_path())?;
    let mut cmd = Command::new(exe);
    cmd.arg("daemon")
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?);
    space_efficient(&mut cmd);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW: the daemon outlives the
        // console that started it and gets no window of its own.
        cmd.creation_flags(0x0000_0200 | 0x0800_0000);
    }
    let mut child = launch_daemon(cmd, &log, own_responsibility())?;

    let deadline = Instant::now() + DAEMON_WAIT;
    loop {
        if paths::is_socket_live() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            // Leave the child. It may hold the lock and still be opening the
            // socket. Killing it here is what used to strand a half-started daemon.
            bail!("daemon did not start. log tail:\n{}", log_tail());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if paths::daemon_coming_up() {
                    thread::sleep(Duration::from_millis(50));
                    continue;
                }
                bail!("daemon did not start ({status}). log tail:\n{}", log_tail());
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(err) => return Err(err).context("wait for daemon"),
        }
    }
}

/// Asks the allocator to give freed memory back, which the default
/// allocator mostly keeps once a big chat is read in and parked again
/// (docs/design/unload-idle-chats.md, F5). Measured on a copy of real chats,
/// a daemon with every chat parked held 38–88 MB with the default and 24–27 MB
/// with this. The cost is a few ms on a big read (16 MB chat: 13 ms → 15 ms).
///
/// macOS reads `MallocSpaceEfficient` only when a process starts, so the
/// daemon gets it here. A marker says Crew set it, so the daemon takes both
/// back out before it starts anything (`forget_space_efficient`): the CLIs
/// and tools it runs keep the user's own allocator. One the user set
/// themselves is left as it is.
const SPACE_EFFICIENT: &str = "MallocSpaceEfficient";
const SPACE_EFFICIENT_BY_CREW: &str = "CREW_MALLOC_SPACE_EFFICIENT";

fn space_efficient(cmd: &mut Command) {
    if cfg!(target_os = "macos") && std::env::var_os(SPACE_EFFICIENT).is_none() {
        cmd.env(SPACE_EFFICIENT, "1").env(SPACE_EFFICIENT_BY_CREW, "1");
    }
}

/// Takes out what `space_efficient` put in this daemon's environment, so
/// nothing it starts inherits it; whether it was there. Called first, while
/// the daemon has one thread.
pub fn forget_space_efficient() -> bool {
    if std::env::var_os(SPACE_EFFICIENT_BY_CREW).is_none() {
        return false;
    }
    std::env::remove_var(SPACE_EFFICIENT);
    std::env::remove_var(SPACE_EFFICIENT_BY_CREW);
    true
}

fn log_tail() -> String {
    let tail = std::fs::read_to_string(paths::log_path()).unwrap_or_default();
    tail.lines()
        .rev()
        .take(12)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n")
}

/// How long a daemon asked to stop may take to exit. It stops every bot's
/// turn and saves first; with dozens of bots that took longer than the two
/// seconds this used to allow.
pub const STOP_WAIT: Duration = Duration::from_secs(15);

pub fn stop_daemon() -> anyhow::Result<()> {
    stop_daemon_within(STOP_WAIT)
}

fn stop_daemon_within(wait: Duration) -> anyhow::Result<()> {
    // Read before anything is cleaned up: it is how an old daemon that will
    // not go is found again. Only while a daemon holds the lock: a pid file
    // left behind can name another program after a restart, and this ended it.
    let pid = paths::daemon_pid();
    let asked = if paths::is_socket_live() {
        match rpc(Request::Shutdown) {
            // The daemon said no (a bot, or a process under none of the
            // user's shells). An error is an answer to any request, so this
            // used to count as asked: the stop waited and then killed the
            // daemon it had just been refused.
            Ok(Event::Error { message }) => bail!("{message}"),
            Ok(_) => true,
            Err(_) => false,
        }
    } else {
        false
    };
    if !asked {
        if let Some(pid) = pid {
            crate::sys::proc::terminate(pid, false);
        }
    }
    // Gone means gone: the socket closed and the lock let go. Closing the
    // socket is not the end of a shutdown, and files removed while the old
    // daemon still held its lock made the next start wait on it for nothing.
    if !wait_exited(wait) {
        if let Some(pid) = pid.filter(|p| paths::pid_alive(*p)) {
            crate::log::append(&format!("stop: daemon {pid} still running after {wait:?}; killing it"));
            crate::sys::proc::terminate(pid, true);
            wait_exited(Duration::from_secs(2));
        }
    }
    cleanup();
    Ok(())
}

/// The daemon has closed its socket and released its lock.
fn wait_exited(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if !paths::is_socket_live() && !paths::daemon_lock_held() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(40));
    }
}

fn cleanup() {
    paths::remove_stale_socket();
    paths::remove_pid();
    paths::remove_daemon_version();
}

/// A bot's name as `crew agent list` shows it: a sub bot's says so after
/// it, so the columns a bot reads by place stay where they are.
pub fn listed_name(name: &str, sub: bool, lang: &str) -> String {
    match (sub, lang == "en") {
        (false, _) => name.to_string(),
        (true, true) => format!("{name} [sub]"),
        (true, false) => format!("{name} [서브]"),
    }
}

/// One row of `crew agent list`: id, name, status, model, effort, folder,
/// command. Bots read it by place, so a new fact never gets a column.
pub fn agent_line(a: &crate::protocol::AgentInfo, lang: &str) -> String {
    let model = a.model.as_deref().unwrap_or("-");
    let effort = a.effort.map(|e| e.as_str().to_string()).unwrap_or_else(|| "-".into());
    format!(
        "{:<12} {:<12} {:<8} {:<16} {:<8} {}  {}",
        a.id,
        listed_name(&a.name, a.sub.is_some(), lang),
        a.status.label(lang),
        model,
        effort,
        a.cwd,
        a.cmd.join(" ")
    )
}

/// `crew agent list --json`: one object per bot, its group from the layout
/// file. `status` is the daemon's word for it, or `off` with no daemon.
pub fn agents_json(
    agents: &[crate::protocol::AgentInfo],
    groups: &[crate::groups::SidebarGroup],
) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = agents
        .iter()
        .map(|a| {
            serde_json::json!({
                "id": a.id,
                "name": a.name,
                "status": a.status,
                "model": a.model,
                "effort": a.effort.map(|e| e.as_str()),
                "cwd": a.cwd,
                "cmd": a.cmd,
                "sub": a.sub,
                "group": crate::groups::group_of(groups, &a.id).map(|g| g.id.clone()),
                // The lead that manages sub bots: a sub bot made lead makes none.
                "lead": a.sub.is_none() && crate::perms::is_lead(groups, &a.id),
                "task": a.task,
                "waiting": a.waiting,
                "working_min": a.working_min,
            })
        })
        .collect();
    serde_json::Value::Array(rows)
}

pub fn print_event(ev: Event) -> anyhow::Result<()> {
    match ev {
        Event::Agents { agents, .. } => {
            let lang = crate::paths::locale();
            if agents.is_empty() {
                println!("(no agents)");
            }
            for a in agents {
                println!("{}", agent_line(&a, &lang));
            }
        }
        Event::Reset {
            agent,
            archive,
            drop_routines,
        } => {
            println!(
                "ok {agent} archived {archive}{}",
                if drop_routines { " drop_routines" } else { "" }
            );
        }
        Event::Snapshot {
            agent,
            text,
            status,
            ..
        } => {
            println!("# {agent} ({})", status.label(&crate::paths::locale()));
            print!("{text}");
            if !text.ends_with('\n') {
                println!();
            }
        }
        Event::Told {
            from,
            to,
            now,
            fyi,
            note,
        } => {
            println!("ok {from} → {to}");
            if fyi {
                // Nothing to wait for: the note says when it is read.
            } else if now {
                println!("{to} stopped what it was doing and has your tell now. Its answer comes to you later; do not wait or check for it.");
            } else if from != "user" {
                // A bot reads this mid-turn, and its tell starts only once that turn ends.
                println!("{to} starts only after your turn ends. End your turn now. Do not wait or check for the answer.");
            }
            if let Some(note) = note {
                println!("{note}");
            }
        }
        Event::Cloned { id } => println!("ok {id}"),
        Event::Pending { .. } => println!("{}", pending_still_open(crate::paths::locale() == "ko")),
        Event::Group { group } => {
            let bots: Vec<&str> = group.items.iter().filter_map(|i| i.strip_prefix("agent:")).collect();
            println!("ok {}\t{}\t{}", group.id, group.name, bots.join(","));
        }
        Event::Team { made, failed, note } | Event::Subs { made, failed, note } => {
            for m in &made {
                println!("ok {}\t{}", m.id, m.name);
            }
            for f in &failed {
                println!("failed {}\t{}", f.name, f.why);
            }
            println!("{note}");
        }
        Event::Messages { agent, messages } => {
            println!("# {agent} ({} messages)", messages.len());
            for m in messages {
                let text = m.heard().replace('\n', "\\n");
                println!("{}  {}  {text}", m.role.as_str(), m.from);
            }
        }
        Event::Message { agent, message } => {
            let text = message.heard().replace('\n', "\\n");
            println!(
                "{agent}\t{}\t{}\t{}\t{text}",
                message.role.as_str(),
                message.from,
                message.id
            );
        }
        Event::Answered { text } => {
            print!("{text}");
            if !text.ends_with('\n') {
                println!();
            }
        }
        Event::Error { message } => bail!("{message}"),
        Event::Ok | Event::Pong | Event::Shutdown => println!("ok"),
        other => println!("{}", other.to_line()?),
    }
    Ok(())
}

/// One row per routine: host, id, name, schedule, on/off, next run, last run.
fn routine_rows(
    hosts: &[(String, Vec<crate::config::Routine>)],
    filter: Option<&str>,
    now: libc::time_t,
) -> anyhow::Result<Vec<String>> {
    if let Some(id) = filter {
        if !hosts.iter().any(|(host, _)| host == id) {
            bail!("unknown bot {id}");
        }
    }
    let mut rows = Vec::new();
    for (host, routines) in hosts {
        if let Some(id) = filter {
            if host != id {
                continue;
            }
        }
        for r in routines {
            let next = if r.enabled {
                crate::cron::next_after(&r.schedule, now)
                    .ok()
                    .flatten()
                    .map(|t| t.minute_key())
            } else {
                None
            };
            rows.push(format!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                host,
                r.id,
                r.name,
                r.schedule,
                if r.enabled { "on" } else { "off" },
                next.as_deref().unwrap_or("-"),
                r.last_run.as_deref().unwrap_or("-"),
                if r.skip_if_running { "skip-if-running" } else { "-" },
                if r.last_skipped { "skipped" } else { "-" }
            ));
        }
    }
    Ok(rows)
}

fn print_routine_rows(
    hosts: &[(String, Vec<crate::config::Routine>)],
    filter: Option<&str>,
) -> anyhow::Result<()> {
    let rows = routine_rows(hosts, filter, crate::cron::unix_now()?)?;
    if rows.is_empty() {
        println!("(no routines)");
    } else {
        println!("bot\tid\tname\tschedule\tstate\tnext\tlast\tskip\tlast_result");
    }
    for row in rows {
        println!("{row}");
    }
    Ok(())
}

pub fn print_routines_from_config(
    agents: &[AgentConfig],
    filter: Option<&str>,
) -> anyhow::Result<()> {
    let hosts: Vec<(String, Vec<crate::config::Routine>)> = agents
        .iter()
        .map(|a| (a.id.clone(), a.routines.clone()))
        .collect();
    print_routine_rows(&hosts, filter)
}

#[cfg(test)]
mod tests {
    /// The daemon Crew starts on macOS asks for the space-efficient
    /// allocator, with the marker that has it take the setting back out.
    #[test]
    fn the_daemon_starts_with_the_space_efficient_allocator_on_macos() {
        let mut cmd = std::process::Command::new("/usr/bin/true");
        super::space_efficient(&mut cmd);
        let envs: Vec<(String, Option<String>)> = cmd
            .get_envs()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned())))
            .collect();
        if cfg!(target_os = "macos") && std::env::var_os(super::SPACE_EFFICIENT).is_none() {
            assert!(envs.contains(&(super::SPACE_EFFICIENT.into(), Some("1".into()))), "{envs:?}");
            assert!(envs.contains(&(super::SPACE_EFFICIENT_BY_CREW.into(), Some("1".into()))), "{envs:?}");
        } else {
            assert!(envs.is_empty(), "{envs:?}");
        }
    }

    /// A stand-in daemon: holds crew.lock, writes its pid, and exits after
    /// `secs`, or never lets SIGTERM stop it with `stubborn`.
    fn lock_holder(secs: f32, stubborn: bool) -> std::process::Child {
        let script = format!(
            "import fcntl, os, signal, time\n\
             {ignore}\n\
             f = open({lock:?}, 'w'); fcntl.lockf(f, fcntl.LOCK_EX)\n\
             open({pid:?}, 'w').write(str(os.getpid()))\n\
             time.sleep({secs})\n",
            ignore = if stubborn { "signal.signal(signal.SIGTERM, signal.SIG_IGN)" } else { "" },
            lock = paths::lock_path().display().to_string(),
            pid = paths::home_dir().join("crew.pid").display().to_string(),
        );
        let child = Command::new("python3").arg("-c").arg(script).spawn().expect("python3");
        // The lock is taken first and the pid written just after: a stop that
        // read the pid in between found none, did not signal it, and the
        // stand-in held on for its thirty seconds. Ready is both.
        let deadline = Instant::now() + Duration::from_secs(60);
        while !(paths::daemon_lock_held() && paths::read_pid() == Some(child.id())) {
            assert!(Instant::now() < deadline, "the stand-in never took the lock");
            thread::sleep(Duration::from_millis(20));
        }
        child
    }

    /// An update's restart found the old daemon still stopping: its socket
    /// was closed but it held the lock. The start waited for a socket nobody
    /// would open and failed after thirty seconds, with no window meanwhile.
    #[cfg_attr(windows, ignore = "windows port: the lock stand-in and socket options are Unix-only")]
    #[test]
    fn a_start_goes_on_when_the_daemon_it_waits_for_exits() {
        crate::paths::testing::with_home("wait-exit", || {
            let mut old = lock_holder(0.4, false);
            // Reaped as it exits, as a daemon this process did not start is:
            // an unreaped child would still answer to its pid.
            let reaper = thread::spawn(move || old.wait());
            let t = Instant::now();
            assert_eq!(paths::wait_for_socket_or_exit(Duration::from_secs(10)), paths::Waited::Gone);
            assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
            let _ = reaper.join();
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_start_takes_a_socket_that_comes_up() {
        crate::paths::testing::with_home("wait-live", || {
            let mut holder = lock_holder(5.0, false);
            let _listener = std::os::unix::net::UnixListener::bind(paths::socket_path()).unwrap();
            assert_eq!(paths::wait_for_socket_or_exit(Duration::from_secs(5)), paths::Waited::Live);
            let _ = holder.kill();
            let _ = holder.wait();
        });
    }

    /// Stopping waits until the old daemon has let go of its lock, not only
    /// its socket, and one that will not stop is killed.
    #[cfg_attr(windows, ignore = "windows port: the lock stand-in and socket options are Unix-only")]
    #[test]
    fn a_stop_waits_for_the_daemon_to_let_go() {
        crate::paths::testing::with_home("stop-wait", || {
            let mut old = lock_holder(30.0, false);
            stop_daemon_within(Duration::from_secs(10)).unwrap();
            assert!(!paths::daemon_lock_held());
            let _ = old.wait();

            let mut stubborn = lock_holder(30.0, true);
            let t = Instant::now();
            stop_daemon_within(Duration::from_secs(1)).unwrap();
            assert!(!paths::daemon_lock_held(), "a daemon that ignored SIGTERM is killed");
            // Killed, not waited out: its thirty seconds are not served.
            assert!(t.elapsed() < Duration::from_secs(25), "{:?}", t.elapsed());
            let _ = stubborn.wait();
        });
    }

    /// A stop the daemon refuses is said, and the daemon is left running: it
    /// used to count as asked, and the stop then killed the daemon it had
    /// been refused by. A pid file left behind with no daemon holding the
    /// lock names another program now, and the stop leaves that alone too.
    #[cfg(unix)]
    #[test]
    fn a_refused_stop_and_a_left_pid_end_nothing() {
        crate::paths::testing::with_home("stop-refused", || {
            let mut holder = lock_holder(30.0, false);
            let listener = std::os::unix::net::UnixListener::bind(paths::socket_path()).unwrap();
            let answering = thread::spawn(move || {
                // `is_socket_live` connects and goes first; the request comes next.
                for conn in listener.incoming() {
                    let Ok(conn) = conn else { continue };
                    let mut line = String::new();
                    if BufReader::new(&conn).read_line(&mut line).unwrap_or(0) == 0 {
                        continue;
                    }
                    let no = Event::Error { message: "봇은 Crew를 멈출 수 없어요. 멈춰야 하면 사용자에게 부탁해 주세요.".into() };
                    writeln!(&conn, "{}", no.to_line().unwrap()).unwrap();
                    return line;
                }
                String::new()
            });
            let err = stop_daemon_within(Duration::from_secs(1)).unwrap_err();
            assert!(err.to_string().contains("봇은 Crew를 멈출 수 없어요"), "{err:#}");
            answering.join().unwrap();
            assert!(holder.try_wait().unwrap().is_none(), "the refused stop ended the daemon");
            assert!(paths::daemon_lock_held());
            let _ = holder.kill();
            let _ = holder.wait();
            let _ = std::fs::remove_file(paths::socket_path());

            let mut other = Command::new("sleep").arg("30").spawn().expect("sleep");
            paths::write_pid(other.id()).unwrap();
            stop_daemon_within(Duration::from_secs(1)).unwrap();
            assert!(other.try_wait().unwrap().is_none(), "the stop ended a program a left pid file named");
            let _ = other.kill();
            let _ = other.wait();
        });
    }

    /// The window's sweep hears every event up to the result. A cancelled
    /// search ends with `SweepDone`, and a refusal is an error.
    #[cfg(unix)]
    #[test]
    fn a_sweep_is_read_to_its_end() {
        crate::paths::testing::with_home("sweep-read", || {
            let listener = std::os::unix::net::UnixListener::bind(paths::socket_path()).unwrap();
            let answering = thread::spawn(move || {
                let progress = Event::SweepProgress {
                    phase: "find".into(),
                    files_seen: 1,
                    files_done: 1,
                    skipped: 0,
                    folder: "memory".into(),
                    files_total: None,
                };
                let done = Event::SweepDone {
                    masked_files: 0,
                    masked: 0,
                    report_only: 0,
                    skipped: 0,
                    left_out: 0,
                    cancelled: true,
                    missed: Vec::new(),
                };
                let no = Event::Error { message: "a sweep is already running".into() };
                for events in [vec![progress, done], vec![no]] {
                    let (conn, _) = listener.accept().unwrap();
                    BufReader::new(&conn).read_line(&mut String::new()).unwrap();
                    for ev in events {
                        writeln!(&conn, "{}", ev.to_line().unwrap()).unwrap();
                    }
                    // Held open: the reader has to end by itself.
                    BufReader::new(&conn).read_line(&mut String::new()).unwrap();
                }
            });
            let mut heard = 0;
            sweep(Request::SweepFind, |_| {
                heard += 1;
                true
            })
            .unwrap();
            assert_eq!(heard, 2);
            let err = sweep(Request::SweepFind, |_| true).unwrap_err();
            assert_eq!(err.to_string(), "a sweep is already running");
            answering.join().unwrap();
        });
    }

    use std::io::{BufRead, BufReader, Write};

    use super::*;

    #[cfg(unix)]
    fn throwaway_log(tag: &str) -> (std::fs::File, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!("crew-launch-{tag}-{}", std::process::id()));
        (std::fs::File::create(&path).unwrap(), path)
    }

    /// Where the system has no such function, or does not offer it, the
    /// daemon is started as it always was, by `Command`.
    #[cfg(unix)]
    #[test]
    fn without_the_system_function_the_daemon_is_started_the_usual_way() {
        let (log, path) = throwaway_log("usual");
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("30").stdin(Stdio::null());
        let mut started = launch_daemon(cmd, &log, None).unwrap();
        let Started::Child(child) = &mut started else { panic!("started through the system function") };
        assert!(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
        let _ = std::fs::remove_file(path);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn with_the_system_function_the_daemon_is_started_on_its_own_responsibility_and_waited_for() {
        let (log, path) = throwaway_log("own");
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", "exit 3"]);
        let mut started = launch_daemon(cmd, &log, crate::sys::proc::disclaim_symbol()).unwrap();
        assert!(matches!(started, Started::Pid(_)));
        let deadline = Instant::now() + Duration::from_secs(5);
        let ended = loop {
            if let Some(how) = started.try_wait().unwrap() {
                break how;
            }
            assert!(Instant::now() < deadline, "the process never ended");
            thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(ended, "exit status: 3");
        let _ = std::fs::remove_file(path);
    }

    /// A start the system refuses is not the end of the daemon: it is started
    /// the usual way, and the log says why.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_refused_start_on_its_own_responsibility_falls_back_to_the_usual_one() {
        let _home = crate::paths::testing::temp_home("client");
        let (log, path) = throwaway_log("refused");
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("30").current_dir("/"); // a disclaimed start keeps the folder it is in
        let mut started = launch_daemon(cmd, &log, crate::sys::proc::disclaim_symbol()).unwrap();
        let Started::Child(child) = &mut started else { panic!("not started the usual way") };
        child.kill().unwrap();
        child.wait().unwrap();
        let _ = std::fs::remove_file(path);
    }
    use crate::sys::ipc::testing::{pair, TestConn, TestListener};
    use crate::config::Routine;

    #[test]
    fn a_person_gets_as_long_as_they_need_and_nobody_else_does() {
        assert_eq!(
            answer_timeout(&Request::Ask {
                agent: "a".into(),
                question: "?".into(),
                options: Vec::new(),
                inputs: Vec::new(),
                input_specs: Vec::new(),
                hint: None,
                multi: false,
                more: Vec::new(),
                images: Vec::new(),
                recommended: Vec::new(),
                title: None,
                about: None,
                optional: false,
                option_fields: Vec::new(),
            }),
            Some(ASK_WAIT),
            "Ask waits on a person, then says the card is still open"
        );
        assert_eq!(answer_timeout(&Request::Ping), Some(PING_TIMEOUT));
        assert_eq!(answer_timeout(&Request::List), Some(ANSWER_TIMEOUT));
    }

    /// A daemon can take the connection and then never answer — an accept loop
    /// wedged on a lock, or one killed between the connect and the reply. That
    /// used to park the caller for good.
    ///
    /// Run on a worker with a deadline, because the regression this guards is
    /// "blocks forever": asserting inline would hang the suite instead of
    /// failing it.
    #[test]
    fn a_socket_that_never_answers_gives_up() {
        paths::testing::with_home("rpc", || {
            paths::ensure_home().expect("home");
            let listener = TestListener::bind(&paths::socket_path()).expect("bind");
            // Accept and say nothing, holding the connection open.
            let quiet = thread::spawn(move || listener.accept());

            let (tx, rx) = std::sync::mpsc::channel();
            thread::spawn(move || {
                let _ = tx.send(
                    rpc_within(Request::Ping, Some(Duration::from_millis(200)))
                        .map(|ev| format!("{ev:?}"))
                        .map_err(|err| format!("{err:#}")),
                );
            });
            let err = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("rpc must return, not park")
                .expect_err("a silent daemon is not an answer");
            assert!(err.contains("did not answer"), "{err}");
            drop(quiet.join().expect("accept"));
        });
    }

    /// `connect` puts a fifteen-second read deadline on the socket. An unbounded
    /// read must clear it, or the call fails while the person is still looking
    /// at the card.
    #[test]
    fn an_ask_waits_past_the_socket_deadline() {
        paths::testing::with_home("ask-wait", || {
            paths::ensure_home().expect("home");
            let listener = TestListener::bind(&paths::socket_path()).expect("bind");
            let slow = thread::spawn(move || {
                let mut stream = listener.accept().expect("accept");
                stream.read_line().expect("read");
                thread::sleep(ANSWER_TIMEOUT + Duration::from_millis(300));
                let answered = Event::Answered {
                    text: "고름".into(),
                }
                .to_line()
                .expect("line");
                stream.write_line(&answered).expect("write");
            });
            let ev = rpc_within(
                Request::Ask {
                    agent: "a".into(),
                    question: "어느 쪽?".into(),
                    options: vec!["고름".into()],
                    inputs: Vec::new(),
                    input_specs: Vec::new(),
                    hint: None,
                    multi: false,
                    more: Vec::new(),
                    images: Vec::new(),
                    recommended: Vec::new(),
                    title: None,
                    about: None,
                    optional: false,
                    option_fields: Vec::new(),
                },
                None,
            )
            .expect("ask outlives the socket deadline");
            assert!(
                matches!(ev, Event::Answered { ref text } if text == "고름"),
                "{ev:?}"
            );
            slow.join().expect("listener");
        });
    }

    /// A CLI stops a tool at a time limit and tells the bot only that it
    /// stopped, which the bot reported as "the card closed". `crew ask` gives
    /// the wait back first, as "still open", but only for a card the daemon
    /// said it opened. An answer the daemon was writing as it left still
    /// counts, and a daemon that hangs up is a failure.
    #[test]
    fn an_ask_gives_the_wait_back_before_a_cli_would_cut_it() {
        assert!(ASK_WAIT < Duration::from_secs(10 * 60), "{ASK_WAIT:?}");
        assert!(ASK_STILL_OPEN.contains("still open"));
        assert!(ASK_STILL_OPEN.contains("as a new message"));
        let ask = || Request::Ask {
            agent: "a".into(),
            question: "어느 쪽?".into(),
            options: vec!["고름".into()],
            inputs: Vec::new(),
            input_specs: Vec::new(),
            hint: None,
            multi: false,
            more: Vec::new(),
            images: Vec::new(),
            recommended: Vec::new(),
            title: None,
            about: None,
            optional: false,
            option_fields: Vec::new(),
        };
        let line = |ev: Event| ev.to_line().expect("line");
        // A daemon that takes the question, then does `then` with the socket.
        let serve = |listener: &TestListener, then: &dyn Fn(&mut TestConn)| {
            let mut stream = listener.accept().expect("accept");
            stream.read_line().expect("read");
            then(&mut stream);
        };
        paths::testing::with_home("ask-wait-back", || {
            paths::ensure_home().expect("home");
            let listener = std::sync::Arc::new(TestListener::bind(&paths::socket_path()).expect("bind"));
            let wait = Duration::from_millis(200);

            // The card opened and nobody answered: still open.
            let l = listener.clone();
            let daemon = thread::spawn(move || {
                serve(&l, &|s| {
                    s.write_line(&line(Event::Ok)).unwrap();
                    // Holds on until `crew ask` says it is leaving.
                    let _ = s.read_line();
                })
            });
            let got = ask_within(ask(), wait).expect("not a failure");
            assert!(matches!(got, AskOutcome::StillOpen), "{got:?}");
            daemon.join().unwrap();

            // The answer was on its way as the wait ran out: it is the answer.
            let l = listener.clone();
            let daemon = thread::spawn(move || {
                serve(&l, &|s| {
                    s.write_line(&line(Event::Ok)).unwrap();
                    let _ = s.read_line();
                    let answered = Event::Answered {
                        text: "고름".into(),
                    };
                    s.write_line(&line(answered)).unwrap();
                })
            });
            let got = ask_within(ask(), wait).expect("answered");
            assert!(
                matches!(got, AskOutcome::Answer(Event::Answered { ref text }) if text == "고름"),
                "{got:?}"
            );
            daemon.join().unwrap();

            // No word that a card opened: not "still open", a failure.
            let l = listener.clone();
            let daemon =
                thread::spawn(move || serve(&l, &|_| thread::sleep(Duration::from_millis(400))));
            let err = ask_within(ask(), wait).expect_err("no card");
            assert!(err.downcast_ref::<NoAnswer>().is_some(), "{err:#}");
            daemon.join().unwrap();

            // A daemon that hangs up is a failure too.
            let l = listener.clone();
            let daemon = thread::spawn(move || serve(&l, &|_| {}));
            let err = ask_within(ask(), Duration::from_secs(5)).expect_err("hung up");
            assert!(err.to_string().contains("closed"), "{err:#}");
            daemon.join().unwrap();
        });
    }

    /// A stream and a question are not the same shape, and the loop skips
    /// events that do not answer the request — so a deadline that re-armed per
    /// read would never fire against a daemon pushing frames.
    #[test]
    fn a_stream_is_not_a_question() {
        assert_eq!(answer_timeout(&Request::Subscribe), None);
        assert!(
            PING_TIMEOUT < Duration::from_secs(1),
            "the window polls it every second"
        );
    }

    /// `crew show` put the file in the chat and the daemon said `Ok`, but the
    /// CLI skipped that `Ok` and failed fifteen seconds later; the bot tried
    /// again and the file showed twice.
    #[test]
    fn crew_show_takes_the_daemons_ok() {
        paths::testing::with_home("show-ok", || {
            paths::ensure_home().expect("home");
            let listener = TestListener::bind(&paths::socket_path()).expect("bind");
            let daemon = thread::spawn(move || {
                let mut stream = listener.accept().expect("accept");
                let line = stream.read_line().expect("read");
                assert!(line.contains("show_file"), "{line}");
                stream.write_line(&Event::Ok.to_line().expect("ok")).expect("write");
                // Kept open, as the daemon keeps it, until the test is done.
                stream
            });
            let started = Instant::now();
            let ev = rpc_within(
                Request::ShowFile {
                    agent: "a".into(),
                    path: "/tmp/a.html".into(),
                },
                Some(Duration::from_secs(3)),
            )
            .expect("the Ok answers it");
            assert!(matches!(ev, Event::Ok), "{ev:?}");
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "{:?}",
                started.elapsed()
            );
            daemon.join().expect("daemon");
        });
    }

    /// Every request but the stream has an answer the CLI takes.
    #[test]
    fn each_request_takes_its_answer() {
        assert!(answers(
            &Request::ShowFile {
                agent: "a".into(),
                path: "p".into()
            },
            &Event::Ok
        ));
        assert!(answers(&Request::Ping, &Event::Pong));
        assert!(!answers(&Request::Ping, &Event::Ok));
        assert!(answers(
            &Request::List,
            &Event::Error {
                message: "x".into()
            }
        ));
        assert!(!answers(&Request::Subscribe, &Event::Ok));
    }

    fn answer_pong(listener: TestListener) {
        let mut stream = listener.accept().expect("accept");
        stream.read_line().expect("read");
        let pong = Event::Pong.to_line().expect("pong");
        stream.write_line(&pong).expect("write");
    }

    #[test]
    fn a_dead_daemon_is_brought_back_for_the_same_ping() {
        paths::testing::with_home("reconn", || {
            paths::ensure_home().expect("home");
            let mut started = false;
            let ev = rpc_recovering(Request::Ping, true, || {
                started = true;
                let listener = TestListener::bind(&paths::socket_path()).expect("bind");
                thread::spawn(move || answer_pong(listener));
                Ok(())
            })
            .expect("ping after restart");
            assert!(started, "nothing was listening");
            assert!(matches!(ev, Event::Pong), "{ev:?}");
        });
    }

    /// macOS answers a socket option on a socket the daemon already closed
    /// with EINVAL. The retry has to see that as the drop it is.
    #[cfg_attr(windows, ignore = "windows port: the lock stand-in and socket options are Unix-only")]
    #[test]
    fn a_socket_option_refused_after_a_close_is_a_lost_connection() {
        let err = closed_early(std::io::Error::from_raw_os_error(22));
        assert!(connection_lost(&err), "{err:#}");
        let other = closed_early(std::io::Error::from_raw_os_error(13));
        assert!(!connection_lost(&other), "{other:#}");
    }

    /// A daemon answers and closes its end. On a loaded machine that can
    /// happen before the caller narrows its read budget, and macOS refuses
    /// the option then. The answer is already in the buffer, so it is the
    /// answer, not a lost connection: a `crew tell` reported as failed is
    /// sent again by the bot.
    #[test]
    fn an_answer_the_daemon_closed_behind_is_still_read() {
        paths::testing::with_home("closed-behind", || {
            paths::ensure_home().expect("home");
            let (client, mut daemon) = pair();
            let pong = Event::Pong.to_line().expect("pong");
            daemon.write_line(&pong).expect("write");
            drop(daemon);
            let deadline = Some(Instant::now() + Duration::from_secs(5));
            let ev = read_answer(client, &Request::Ping, deadline).expect("the answer");
            assert!(matches!(ev, Event::Pong), "{ev:?}");
        });
        paths::testing::with_home("closed-silent", || {
            paths::ensure_home().expect("home");
            let (client, daemon) = pair();
            drop(daemon);
            let deadline = Some(Instant::now() + Duration::from_secs(5));
            let err = read_answer(client, &Request::Ping, deadline).expect_err("nothing came");
            assert!(connection_lost(&err), "{err:#}");
        });
    }

    /// A bot's request the daemon took to the user on a card: "pending" is
    /// not the answer, and the wait grows from the usual seconds to the
    /// card's, so a slow yes still reaches the command.
    #[test]
    fn a_request_on_a_card_waits_past_its_usual_time() {
        let req = Request::RemoveAgent { id: "kid".into() };
        paths::testing::with_home("on-a-card", || {
            paths::ensure_home().expect("home");
            let (client, mut daemon) = pair();
            let pending = Event::Pending { id: "c1".into(), note: "asked".into() }.to_line().unwrap();
            daemon.write_line(&pending).unwrap();
            let writer = thread::spawn(move || {
                thread::sleep(Duration::from_millis(400));
                daemon.write_line(&Event::Ok.to_line().unwrap()).unwrap();
                daemon
            });
            let ev = read_answer(client, &req, Some(Instant::now() + Duration::from_millis(150))).expect("the answer");
            assert!(matches!(ev, Event::Ok), "{ev:?}");
            drop(writer.join());
        });
        // A plain "pending" is no answer to a request that never had one.
        assert!(!answers(&req, &Event::Pending { id: "c1".into(), note: String::new() }));
    }

    #[test]
    fn a_daemon_that_drops_one_socket_is_not_replaced() {
        paths::testing::with_home("reconn-drop", || {
            paths::ensure_home().expect("home");
            let listener = TestListener::bind(&paths::socket_path()).expect("bind");
            thread::spawn(move || {
                // The failed call, then the liveness probe, then the retry.
                for _ in 0..2 {
                    drop(listener.accept().expect("accept"));
                }
                answer_pong(listener);
            });
            let mut started = false;
            let ev = rpc_recovering(Request::Ping, true, || {
                started = true;
                Ok(())
            })
            .expect("retry on the same daemon");
            assert!(!started, "a live socket must not be unlinked");
            assert!(matches!(ev, Event::Pong), "{ev:?}");
        });
    }

    #[test]
    fn a_quiet_daemon_is_left_alone() {
        paths::testing::with_home("reconn-quiet", || {
            paths::ensure_home().expect("home");
            let listener = TestListener::bind(&paths::socket_path()).expect("bind");
            let quiet = thread::spawn(move || listener.accept());
            let mut started = false;
            let err = rpc_recovering(Request::Ping, true, || {
                started = true;
                Ok(())
            })
            .expect_err("silence is not a dead socket");
            assert!(!started);
            assert!(format!("{err:#}").contains("did not answer"), "{err:#}");
            drop(quiet.join().expect("accept"));
        });
    }

    #[test]
    fn stopping_does_not_start_another_daemon() {
        paths::testing::with_home("reconn-stop", || {
            paths::ensure_home().expect("home");
            let mut started = false;
            let err = rpc_recovering(Request::Shutdown, true, || {
                started = true;
                Ok(())
            })
            .expect_err("nothing is listening");
            assert!(!started);
            assert!(format!("{err:#}").contains("cannot connect"), "{err:#}");
        });
    }

    #[test]
    fn a_timeout_is_not_a_lost_connection() {
        let hung = anyhow::anyhow!("daemon took the connection but did not answer (/tmp/x)");
        assert!(!connection_lost(&hung));
        let timed = anyhow::Error::from(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "timed out",
        ));
        assert!(!connection_lost(&timed));
        assert!(connection_lost(&anyhow::anyhow!(
            "cannot connect to daemon at /tmp/x"
        )));
        assert!(connection_lost(&anyhow::anyhow!(
            "daemon closed the connection"
        )));
        assert!(connection_lost(&anyhow::Error::from(std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            "pipe",
        ))));
    }

    fn routine(name: &str) -> Routine {
        let mut r = Routine::new(name.into(), "0 9 * * *".into(), "brief".into()).unwrap();
        r.id = format!("id-{name}");
        r
    }

    fn hosts() -> Vec<(String, Vec<Routine>)> {
        vec![
            ("alpha".into(), vec![routine("daily")]),
            ("beta".into(), vec![routine("standup")]),
            ("gamma".into(), Vec::new()),
        ]
    }

    #[test]
    fn rows_cover_each_bots_routines() {
        let rows = routine_rows(&hosts(), None, 1_790_000_000).unwrap();
        assert_eq!(rows.len(), 2);
        let cols: Vec<&str> = rows[0].split('\t').collect();
        assert_eq!(cols[..5], ["alpha", "id-daily", "daily", "0 9 * * *", "on"]);
        assert!(cols[5].ends_with("T09:00"), "next run: {}", cols[5]);
        assert_eq!(cols[6], "-");
        assert_eq!(cols[7..], ["-", "-"]);
        assert!(rows[1].starts_with("beta\tid-standup\tstandup"));
    }

    #[test]
    fn rows_show_the_skip_switch_and_a_skipped_last_run() {
        let mut r = routine("daily");
        r.skip_if_running = true;
        r.last_skipped = true;
        let rows = routine_rows(&[("alpha".into(), vec![r])], None, 1_790_000_000).unwrap();
        let cols: Vec<&str> = rows[0].split('\t').collect();
        assert_eq!(cols[7..], ["skip-if-running", "skipped"]);
    }

    #[test]
    fn a_filter_picks_one_host_and_rejects_unknown_ones() {
        let rows = routine_rows(&hosts(), Some("beta"), 0).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].starts_with("beta\t"));
        // A host with no routines still resolves; it just prints nothing.
        assert!(routine_rows(&hosts(), Some("gamma"), 0).unwrap().is_empty());
        assert!(routine_rows(&hosts(), Some("nope"), 0).is_err());
    }

    /// `crew agent list` keeps its columns where bots read them: a sub bot
    /// says so after its name, and `--json` has the rest.
    #[test]
    fn the_agent_list_marks_a_sub_bot_without_a_new_column() {
        let mut a: crate::protocol::AgentInfo = serde_json::from_value(serde_json::json!({
            "id": "kid", "name": "API 조사", "status": "idle", "cmd": ["claude", "--x"], "cwd": "/w",
            "model": "sonnet", "effort": "low",
        }))
        .unwrap();
        let plain = agent_line(&a, "ko");
        a.sub = Some(crate::perms::Sub { task: Some("문서 조사".into()), ..crate::perms::Sub::new("lead", 5) });
        let sub = agent_line(&a, "ko");
        assert!(sub.starts_with("kid          API 조사 [서브] "), "{sub}");
        assert!(agent_line(&a, "en").contains("API 조사 [sub] "));
        // The same columns in the same order after the name.
        let after = |line: &str, name: &str| line.split_once(name).unwrap().1.split_whitespace().map(String::from).collect::<Vec<_>>();
        assert_eq!(after(&plain, "API 조사"), after(&sub, "[서브]"));
        assert_eq!(after(&sub, "[서브]").last().map(String::as_str), Some("--x"), "the command stays last");

        let groups = vec![crate::groups::SidebarGroup {
            id: "g1".into(),
            name: "g1".into(),
            collapsed: false,
            items: vec!["agent:kid".into()],
            path: None,
            lead: None,
            worktree: crate::groups::WorktreeChoice::On,
        }];
        let json = agents_json(std::slice::from_ref(&a), &groups);
        let row = &json[0];
        assert_eq!(row["id"], "kid");
        assert_eq!(row["name"], "API 조사", "the name as it is, no mark");
        assert_eq!(row["status"], "idle");
        assert_eq!(row["effort"], "low");
        assert_eq!(row["group"], "g1");
        assert_eq!(row["lead"], false);
        let mut led = groups.clone();
        led[0].lead = Some("kid".into());
        assert_eq!(agents_json(std::slice::from_ref(&a), &led)[0]["lead"], false, "a sub bot made lead makes none");
        let mut own = a.clone();
        own.sub = None;
        assert_eq!(agents_json(std::slice::from_ref(&own), &led)[0]["lead"], true, "who leads its group");
        assert_eq!(row["sub"]["made_by"], "lead");
        assert_eq!(row["sub"]["task"], "문서 조사");
        assert_eq!(row["sub"]["idle_min"], 3 * 24 * 60, "a new sub bot rests 3 days");
        // What a lead weighs before it makes a sub bot: the work, what waits, how long.
        assert_eq!(row["task"], serde_json::Value::Null);
        assert_eq!(row["waiting"], 0);
        assert_eq!(row["working_min"], serde_json::Value::Null);
        let mut busy = a.clone();
        busy.status = crate::protocol::AgentStatus::Working;
        busy.task = Some("결제 API 연동".into());
        busy.waiting = 2;
        busy.working_min = Some(12);
        let row = &agents_json(std::slice::from_ref(&busy), &groups)[0];
        assert_eq!((row["task"].as_str(), row["waiting"].as_u64(), row["working_min"].as_u64()), (Some("결제 API 연동"), Some(2), Some(12)));
        assert_eq!(row["status"], "working");
        let mut bare = busy.clone();
        (bare.task, bare.waiting, bare.working_min) = (None, 0, None);
        assert_eq!(agent_line(&busy, "ko"), agent_line(&bare, "ko"), "no new column in the plain list");
        assert_eq!(agents_json(&[a], &[])[0]["group"], serde_json::Value::Null);
        // An old daemon's list has no sub: read as none.
        let old: crate::protocol::AgentInfo =
            serde_json::from_value(serde_json::json!({"id": "x", "name": "x", "status": "idle", "cmd": [], "cwd": ""}))
                .unwrap();
        assert!(old.sub.is_none());
    }
}
