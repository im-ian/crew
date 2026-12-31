//! A CLI whose sign-in ran out, and the login Crew runs for it.
//!
//! A turn that fails on a sign-in error does not show the CLI's error as the
//! bot's answer. Its message waits, and the chat gets Crew's line that the AI
//! needs a login, with a button. Every bot on that CLI shares one sign-in
//! (one config folder each: Crew does not give bots folders of their own),
//! so the CLI is marked as a whole: its bots start no turn until the login is
//! over, and the user hears of it once.
//!
//! The error alone is not proof: a Mac with too much to do had every Claude
//! say "Not logged in" for a few seconds. So the CLI is asked first (`judge`),
//! a message goes once more when it says it is signed in, and a mark comes off
//! by itself (`recheck`) or on an answer (`answered`). The CLI knows only this
//! computer: when the server turns down what it calls signed in, only a login
//! or an answer takes the mark off.
//!
//! The login runs in a pty the window draws while it runs. Nothing it prints
//! is kept: not in the chat, not in crew.log. It can show a token.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Context;
use portable_pty::{CommandBuilder, NativePtySystem, PtySize, PtySystem};

use crate::paths;
use crate::protocol::MessageKind;

const COLS: u16 = 100;
const ROWS: u16 = 30;

/// Whether `text`, the error a turn on `cli` ended with, says its sign-in ran
/// out or is missing. Read from the CLIs' own words (claude 2.1, grok, codex);
/// the rest are their usual wording, checked as the `auth?` lines come in.
pub fn is_auth_error(cli: &str, text: &str) -> bool {
    let lower = text.to_lowercase();
    // Two claude processes refreshing the same token: it passes on its own.
    if lower.contains("another claude code process is refreshing") {
        return false;
    }
    if crate::fallback::is_limit_error(text) || crate::fallback::is_balance_error(text) {
        return false;
    }
    const ANY: &[&str] = &[
        "not logged in",
        "not signed in",
        "please log in",
        "please sign in",
        "sign in again",
        "log in again",
        "please run /login",
        "re-authenticate",
        "authentication required",
        "login required",
        "not authenticated",
        "unauthenticated",
        "invalid api key",
    ];
    if ANY.iter().any(|p| lower.contains(p)) {
        return true;
    }
    let own: &[&str] = match cli {
        // "Failed to authenticate." with a period goes on to another error.
        "claude" => &[
            "failed to authenticate:",
            "oauth token revoked",
            "oauth token has expired",
            "claude auth login",
            "authentication_error",
        ],
        "grok" => &["grok login", "sign-in was rejected"],
        "codex" => &[
            "codex login",
            "refresh token has expired",
            "refresh token was rejected",
            "401 unauthorized",
        ],
        "opencode" => &["opencode auth login"],
        "gemini" | "agy" => &["please authenticate", "click here to authenticate"],
        _ => &[],
    };
    own.iter().any(|p| lower.contains(p))
}

/// A failed turn's error that talks about signing in but is not one of the
/// known ones: crew.log keeps it (as `auth?`) so the wording can be learned.
pub fn auth_suspect(text: &str) -> bool {
    let lower = text.to_lowercase();
    const HINTS: &[&str] = &[
        "auth", "login", "log in", "sign in", "sign-in", "token", "credential", "401",
        "403", "unauthorized", "forbidden", "api key", "api_key",
    ];
    HINTS.iter().any(|h| lower.contains(h))
}

/// `text` with anything that may be a token or a key hidden: runs of key
/// characters long enough to be one, what follows `Bearer`, `token=` and the
/// like, and the password in `scheme://user:pass@host`.
pub fn mask(text: &str) -> String {
    let text = crate::secrets::redact(text);
    let mut out = String::with_capacity(text.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        let n = run.chars().count();
        let mixed = run.chars().any(|c| c.is_ascii_digit()) && run.chars().any(|c| c.is_ascii_alphabetic());
        if n >= 20 || (n >= 12 && mixed) {
            out.push_str("[hidden]");
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '=' | '+' | '/' | '%') {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    hide_userinfo(&hide_after_keys(&out))
}

/// What follows `Bearer `, `token=` and the like, up to the next space or
/// quote, every time. ASCII lowercase keeps the byte places of `text`.
fn hide_after_keys(text: &str) -> String {
    const KEYS: &[&str] = &[
        "bearer ", "basic ", "token=", "token:", "token\":\"", "api_key=", "apikey=", "api-key:",
        "password=", "passwd=", "secret=", "key=",
    ];
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let hit = KEYS.iter().find(|k| lower[i..].starts_with(*k));
        match hit {
            Some(k) => {
                let start = i + k.len();
                let rest = &text[start..];
                let stop = rest.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '&' | ';')).unwrap_or(rest.len());
                out.push_str(&text[i..start]);
                if stop > 0 && &rest[..stop] != "[hidden]" {
                    out.push_str("[hidden]");
                } else {
                    out.push_str(&rest[..stop]);
                }
                i = start + stop;
            }
            None => {
                let c = text[i..].chars().next().unwrap_or(' ');
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

/// `scheme://user:pass@host` with the password hidden.
fn hide_userinfo(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let after = at + 3;
        out.push_str(&rest[..after]);
        rest = &rest[after..];
        let auth_end = rest.find(|c: char| c == '/' || c.is_whitespace()).unwrap_or(rest.len());
        if let Some(amp) = rest[..auth_end].rfind('@') {
            if let Some(colon) = rest[..amp].find(':') {
                out.push_str(&rest[..colon + 1]);
                out.push_str("[hidden]");
                rest = &rest[amp..];
                continue;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The command that signs `program` in. One without a login command runs as
/// itself: the user signs in on its own screen, then quits it.
pub fn login_argv(program: &str, cmd0: &str) -> Vec<String> {
    let cmd0 = cmd0.to_string();
    match program {
        "claude" => vec![cmd0, "auth".into(), "login".into()],
        "grok" => vec![cmd0, "login".into()],
        "codex" => vec![cmd0, "login".into()],
        "opencode" => vec![cmd0, "auth".into(), "login".into()],
        _ => vec![cmd0],
    }
}

/// The command that says whether `program` is signed in, when it has one.
fn status_argv(program: &str, cmd0: &str) -> Option<Vec<String>> {
    let cmd0 = cmd0.to_string();
    match program {
        "claude" => Some(vec![cmd0, "auth".into(), "status".into(), "--json".into()]),
        "codex" => Some(vec![cmd0, "login".into(), "status".into()]),
        _ => None,
    }
}

/// What a CLI says of its own sign-in. It reads what is on this computer: a
/// token the server no longer takes still reads as `In`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    In,
    Out,
    /// It did not answer in time, or not in words Crew knows.
    Unknown,
}

/// What `status_argv` printed and how it ended.
fn read_status(program: &str, ok: bool, out: &str) -> Status {
    let yes = match program {
        // Signed out it exits 1, with the same JSON.
        "claude" => serde_json::from_str::<serde_json::Value>(out.trim())
            .ok()
            .and_then(|v| v.get("loggedIn").and_then(|b| b.as_bool())),
        "codex" if out.to_lowercase().contains("not logged in") => Some(false),
        _ => ok.then_some(true),
    };
    match yes {
        Some(true) => Status::In,
        Some(false) => Status::Out,
        None => Status::Unknown,
    }
}

/// How long a turn that failed waits for the CLI's status. Long: a Mac with
/// too much to do took seven seconds to start one.
const TURN_CHECK_LIMIT: Duration = Duration::from_secs(30);
/// The same for the user who pressed the login button: past it the login runs.
const BUTTON_CHECK_LIMIT: Duration = Duration::from_secs(15);

/// Runs `program`'s status command, for `limit` at most. None for a CLI
/// without one.
fn ask_status(program: &str, cmd0: &str, limit: Duration) -> Option<Status> {
    let argv = status_argv(program, cmd0)?;
    let (exe, lead) = paths::cli_launch(&argv[0]);
    let mut cmd = Command::new(exe);
    cmd.args(lead)
        .args(&argv[1..])
        .env("PATH", paths::enriched_path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::sys::proc::lead_own_group(&mut cmd);
    let Ok(mut child) = cmd.spawn() else {
        return Some(Status::Unknown);
    };
    // codex says it on stderr. Read on threads of their own: something the CLI
    // left behind can hold a pipe open after it is gone.
    let (tx, rx) = std::sync::mpsc::channel();
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
        child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
    ];
    for (at, pipe) in pipes.into_iter().enumerate() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut said = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut said);
            }
            let _ = tx.send((at, said));
        });
    }
    let deadline = Instant::now() + limit;
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                crate::sys::proc::stop_group(child.id(), true);
                let _ = child.kill();
                let _ = child.wait();
                return Some(Status::Unknown);
            }
        }
    };
    let mut said = [Vec::new(), Vec::new()];
    for _ in 0..2 {
        if let Ok((at, bytes)) = rx.recv_timeout(Duration::from_secs(2)) {
            said[at] = bytes;
        }
    }
    let out = String::from_utf8_lossy(&said[0]);
    let status = match read_status(program, ok, &out) {
        Status::Out => Status::Out,
        other if program == "codex" => match read_status(program, ok, &String::from_utf8_lossy(&said[1])) {
            Status::Out => Status::Out,
            _ => other,
        },
        other => other,
    };
    Some(status)
}

type LastAsked = Arc<Mutex<Option<(Instant, Option<Status>)>>>;

/// `ask_status` for a turn that failed. The bots of one CLI fail together, so
/// those that ask while it is being asked share the one answer.
fn ask_status_once(program: &str, cmd0: &str) -> Option<Status> {
    static ASKED: OnceLock<Mutex<HashMap<String, LastAsked>>> = OnceLock::new();
    let from = Instant::now();
    let slot = locked(ASKED.get_or_init(Default::default)).entry(program.to_string()).or_default().clone();
    let mut last = locked(&slot);
    if let Some((at, status)) = *last {
        if at > from {
            return status;
        }
    }
    let status = ask_status(program, cmd0, TURN_CHECK_LIMIT);
    *last = Some((Instant::now(), status));
    status
}

fn locked<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

/// How the line names the CLI.
pub fn label(program: &str) -> String {
    crate::fallback::label(program)
}

pub fn needed_line(locale: &str, program: &str) -> String {
    if locale == "en" {
        format!("{} needs you to log in.", label(program))
    } else {
        format!("{} 로그인이 필요해요.", label(program))
    }
}

pub fn done_line(locale: &str, program: &str) -> String {
    if locale == "en" {
        format!("Logged in to {} again.", label(program))
    } else {
        format!("{}에 다시 로그인했어요.", label(program))
    }
}

/// The line once the CLI turns out to be signed in, with no login run.
pub fn signed_in_line(locale: &str, program: &str) -> String {
    if locale == "en" {
        format!("{} is logged in.", label(program))
    } else {
        format!("{} 로그인을 확인했어요.", label(program))
    }
}

struct Need {
    /// Which mark this is: a later one for the same CLI has another.
    id: u64,
    /// The bot whose turn failed.
    by: String,
    /// The server turned the sign-in away though the CLI says it is signed
    /// in. Its status is no proof then: only a login or an answer is.
    refused: bool,
    /// The login lines it left, `(bot, row)`, folded when the login is done.
    lines: Vec<(String, String)>,
}

fn needs() -> &'static Mutex<HashMap<String, Need>> {
    static NEEDS: OnceLock<Mutex<HashMap<String, Need>>> = OnceLock::new();
    NEEDS.get_or_init(Default::default)
}

/// What Crew already tried for a bot whose turns end on a sign-in error,
/// since one last answered.
#[derive(Default, Clone, Copy)]
struct Tries {
    /// Its message was sent again because the CLI said it was signed in.
    resent: bool,
    /// How often the mark its turn left came off by the CLI's word.
    lifted: u32,
}

/// After this many the CLI's word is not taken any more.
const MAX_LIFTS: u32 = 3;

fn tries() -> &'static Mutex<HashMap<String, Tries>> {
    static TRIES: OnceLock<Mutex<HashMap<String, Tries>>> = OnceLock::new();
    TRIES.get_or_init(Default::default)
}

/// Whether `program` waits on a login: its bots start no turn.
pub fn needed(program: &str) -> bool {
    mark(program).is_some()
}

/// The mark `program` has now. A turn notes it as it starts, for `answered`.
pub fn mark(program: &str) -> Option<u64> {
    locked(needs()).get(program).map(|need| need.id)
}

/// What to do with a turn that ended on a sign-in error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The CLI is signed in after all: the message goes once more.
    SendAgain,
    /// It waits for a login. `refused` as in `Need`.
    Login { refused: bool },
}

/// `agent`'s turn on `program` ended on the sign-in error `said`. Asks the
/// CLI before anything is marked, which can take `TURN_CHECK_LIMIT`.
pub fn judge(agent: &str, program: &str, cmd0: &str, said: &str) -> Refusal {
    if locked(needs()).get(program).is_some_and(|need| need.refused) {
        return Refusal::Login { refused: true };
    }
    let status = ask_status_once(program, cmd0);
    let Some(status) = status else {
        return Refusal::Login { refused: false };
    };
    // Before `tries` is held: `recheck` takes the two locks in that order.
    let marked = needed(program);
    let before = {
        let mut all = locked(tries());
        let mine = all.entry(agent.to_string()).or_default();
        let before = *mine;
        // No word from the CLI: the message itself is the test, unless the
        // CLI is marked already.
        if status == Status::In || (status == Status::Unknown && !marked) {
            mine.resent = true;
        }
        before
    };
    eprintln!("[crew] {agent}: {program} sign-in error, its status: {status:?}");
    match status {
        Status::Out => Refusal::Login { refused: false },
        Status::In if !before.resent => {
            if let Some(id) = mark(program) {
                lift(program, Some(id), signed_in_line);
            }
            Refusal::SendAgain
        }
        Status::Unknown if !before.resent && !marked => Refusal::SendAgain,
        Status::Unknown => Refusal::Login { refused: false },
        // "Not logged in" is the CLI's own reading of this computer, which can
        // miss for a moment; anything else came from the server.
        Status::In => Refusal::Login { refused: !own_reading(said) || before.lifted >= MAX_LIFTS },
    }
}

/// Whether the CLI found no sign-in on this computer, rather than having one
/// turned away.
fn own_reading(said: &str) -> bool {
    let lower = said.to_lowercase();
    lower.contains("not logged in") || lower.contains("not signed in")
}

/// `agent`'s turn on `program` failed for its sign-in. Its chat says so, once
/// per wait; the user is told once for the CLI. The mark comes off by itself
/// when the CLI says it is signed in, unless it was `refused`.
pub fn note_needed(agent: &str, program: &str, cmd0: &str, name: &str, refused: bool) {
    static IDS: AtomicU64 = AtomicU64::new(1);
    let first = {
        let mut map = locked(needs());
        let first = !map.contains_key(program);
        let need = map.entry(program.to_string()).or_insert_with(|| Need {
            id: IDS.fetch_add(1, Ordering::Relaxed),
            by: agent.to_string(),
            refused,
            lines: Vec::new(),
        });
        need.refused |= refused;
        let id = need.id;
        if !need.lines.iter().any(|(bot, _)| bot == agent) {
            let line = needed_line(&paths::locale(), program);
            let row = crate::transcript::push_crew_line(agent, &line, MessageKind::Login);
            need.lines.push((agent.to_string(), row.id));
        }
        first.then_some(id)
    };
    let Some(id) = first else {
        return;
    };
    crate::notify::login_needed(agent, name, &needed_line(&paths::locale(), program));
    if !refused && status_argv(program, cmd0).is_some() {
        let (program, cmd0) = (program.to_string(), cmd0.to_string());
        let _ = std::thread::Builder::new()
            .name(format!("crew-login-check-{program}"))
            .spawn(move || recheck(&program, &cmd0, id));
    }
}

/// Asks the marked CLI again, further and further apart, until the mark is
/// gone or no longer the CLI's to take off.
fn recheck(program: &str, cmd0: &str, id: u64) {
    let state = |program: &str| {
        let map = locked(needs());
        let need = map.get(program).filter(|need| need.id == id && !need.refused)?;
        Some(locked(tries()).get(&need.by).map_or(0, |t| t.lifted))
    };
    let Some(lifted) = state(program) else {
        return;
    };
    for round in lifted.. {
        let Some(wait) = recheck_wait(round) else {
            return;
        };
        std::thread::sleep(wait);
        if state(program).is_none() {
            return;
        }
        if ask_status(program, cmd0, TURN_CHECK_LIMIT) != Some(Status::In) {
            continue;
        }
        let spent = {
            let mut map = locked(needs());
            let Some(need) = map.get_mut(program).filter(|need| need.id == id) else {
                return;
            };
            let mut all = locked(tries());
            let mine = all.entry(need.by.clone()).or_default();
            if mine.lifted >= MAX_LIFTS {
                need.refused = true;
            } else {
                mine.lifted += 1;
            }
            need.refused
        };
        if spent {
            eprintln!("[crew] login {program}: it says it is signed in, and takes no turn");
            return;
        }
        eprintln!("[crew] login {program}: signed in after all");
        lift(program, Some(id), signed_in_line);
        return;
    }
}

/// 10, 20, 40 seconds and on, five minutes at most.
#[cfg(not(test))]
fn recheck_wait(round: u32) -> Option<Duration> {
    Some(Duration::from_secs((10u64 << round.min(5)).min(300)))
}

/// A test has the mark stay as it left it, unless it says how often to look.
#[cfg(test)]
static RECHECK: Mutex<Option<Duration>> = Mutex::new(None);

#[cfg(test)]
fn recheck_wait(_: u32) -> Option<Duration> {
    *locked(&RECHECK)
}

#[cfg(test)]
pub fn recheck_every(wait: Option<Duration>) {
    *locked(&RECHECK) = wait;
}

/// Takes `program`'s mark off (only the mark `id`, when given): its lines
/// fold to `line`, and its bots start again.
fn lift(program: &str, id: Option<u64>, line: fn(&str, &str) -> String) {
    let need = {
        let mut map = locked(needs());
        match map.get(program) {
            Some(need) if id.is_none_or(|id| id == need.id) => map.remove(program),
            _ if id.is_some() => return,
            _ => None,
        }
    };
    let text = line(&paths::locale(), program);
    for (bot, row) in need.map(|need| need.lines).unwrap_or_default() {
        crate::transcript::set_kind_text(&bot, &row, MessageKind::LoginDone, &text);
    }
    crate::daemon::resume_after_login(program);
}

/// `agent`'s own CLI `program` answered a turn that found the mark `seen` as
/// it started: a turn from before the mark proves nothing about it.
pub fn answered(agent: &str, program: &str, seen: Option<u64>) {
    locked(tries()).remove(agent);
    if seen.is_some() {
        lift(program, seen, signed_in_line);
    }
    // Lines from before this Crew started have no mark to fold them. Looked
    // for once a bot: the chat is read for it.
    static LOOKED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    if !needed(program) && locked(LOOKED.get_or_init(Default::default)).insert(agent.to_string()) {
        fold_left_lines(agent, program, signed_in_line);
    }
}

/// Folds the login lines for `program` that no mark holds in `agent`'s chat.
fn fold_left_lines(agent: &str, program: &str, line: fn(&str, &str) -> String) {
    let asks = [needed_line("ko", program), needed_line("en", program)];
    let rows = crate::transcript::scan_final_rows(agent, |m| {
        (m.kind == Some(MessageKind::Login) && asks.contains(&m.text)).then(|| m.id.clone())
    });
    let text = line(&paths::locale(), program);
    for row in rows {
        crate::transcript::set_kind_text(agent, &row, MessageKind::LoginDone, &text);
    }
}

/// The login's window found `program` signed in, or signed it in.
fn login_over(agent: &str, program: &str, line: fn(&str, &str) -> String) {
    locked(tries()).clear();
    lift(program, None, line);
    fold_left_lines(agent, program, line);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    Done,
    Failed,
    Cancelled,
}

/// Where a running login is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Asking the CLI whether it is signed in already.
    Checking,
    /// The CLI's login is up, or starting.
    Open,
    /// The CLI ended its login; its sign-in is looked at.
    Finishing,
}

struct Io {
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
}

struct Run {
    /// None until the CLI's login started.
    io: Option<Io>,
    parser: vt100::Parser,
    state: State,
    step: Step,
}

type Shared = Arc<Mutex<Run>>;

fn runs() -> &'static Mutex<HashMap<String, Shared>> {
    static RUNS: OnceLock<Mutex<HashMap<String, Shared>>> = OnceLock::new();
    RUNS.get_or_init(Default::default)
}

/// Starts `program`'s login from `agent`'s chat, `cmd0` being the bot's own
/// command. A login already running is left as it is. One the CLI says it does
/// not need ends at once, with no browser opened.
pub fn start(agent: &str, program: &str, cmd0: &str) -> anyhow::Result<()> {
    let run = {
        let mut map = locked(runs());
        if map.get(program).is_some_and(|run| locked(run).state == State::Running) {
            return Ok(());
        }
        let run = Arc::new(Mutex::new(Run {
            io: None,
            parser: vt100::Parser::new(ROWS, COLS, 0),
            state: State::Running,
            step: Step::Checking,
        }));
        map.insert(program.to_string(), run.clone());
        run
    };
    let (agent, program, cmd0) = (agent.to_string(), program.to_string(), cmd0.to_string());
    let spawned = std::thread::Builder::new().name(format!("crew-login-{program}")).spawn({
        let run = run.clone();
        move || run_login(&agent, &program, &cmd0, &run)
    });
    if let Err(err) = spawned {
        locked(&run).state = State::Failed;
        return Err(err).context("start the login");
    }
    Ok(())
}

fn run_login(agent: &str, program: &str, cmd0: &str, run: &Shared) {
    // What the server turned away the CLI still calls signed in.
    let refused = locked(needs()).get(program).is_some_and(|need| need.refused);
    if !refused && ask_status(program, cmd0, BUTTON_CHECK_LIMIT) == Some(Status::In) {
        end_run(program, run, State::Done);
        login_over(agent, program, signed_in_line);
        return;
    }
    let state = match sign_in(program, cmd0, run) {
        Ok(true) => State::Done,
        Ok(false) => State::Failed,
        Err(err) => {
            // The window shows the login's screen, so why goes there.
            locked(run).parser.process(format!("{err:#}\r\n").as_bytes());
            State::Failed
        }
    };
    if end_run(program, run, state) == State::Done {
        login_over(agent, program, done_line);
    }
}

/// Ends the run as `state`, unless it was cancelled first. Returns how it ended.
fn end_run(program: &str, run: &Shared, state: State) -> State {
    let ended = {
        let mut r = locked(run);
        if r.state == State::Running {
            r.state = state;
        }
        r.state
    };
    eprintln!("[crew] login {program}: {ended:?}");
    ended
}

/// Runs the CLI's login in a pty until it exits. Whether it signed in.
fn sign_in(program: &str, cmd0: &str, run: &Shared) -> anyhow::Result<bool> {
    let argv = login_argv(program, cmd0);
    let mut builder = CommandBuilder::new(paths::resolve_program(&argv[0]).as_os_str());
    for arg in argv.iter().skip(1) {
        builder.arg(arg);
    }
    // The Crew home may not be made yet (a first start, a test's home): a
    // folder that is not there fails the start as "no such file". The home
    // is read once, so the folder made is the one the login starts in.
    let home = paths::ensure_home().context("make the Crew home")?;
    builder.cwd(&home);
    builder.env("TERM", "xterm-256color");
    builder.env("PATH", paths::enriched_path());
    let pair = NativePtySystem::default()
        .openpty(PtySize { rows: ROWS, cols: COLS, pixel_width: 0, pixel_height: 0 })
        .context("open a pty for the login")?;
    let mut reader = pair.master.try_clone_reader().context("read the login")?;
    let writer = pair.master.take_writer().context("write to the login")?;
    {
        // Held over the spawn: a cancel comes before it, and nothing starts,
        // or after it, and ends the child.
        let mut r = locked(run);
        if r.state != State::Running {
            return Ok(false);
        }
        let child = pair
            .slave
            .spawn_command(builder)
            .with_context(|| format!("start {}", argv.join(" ")))?;
        r.io = Some(Io { writer, child });
        r.step = Step::Open;
    }
    drop(pair.slave);
    eprintln!("[crew] login {program}: started");
    let (drained, drain) = std::sync::mpsc::channel::<()>();
    let screen = run.clone();
    std::thread::Builder::new()
        .name(format!("crew-login-read-{program}"))
        .spawn(move || {
            let _drained = drained;
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => locked(&screen).parser.process(&buf[..n]),
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        })
        .context("read the login")?;
    // By the process, not the pty: a browser it opened can hold the pty.
    let exit_ok = loop {
        {
            let mut r = locked(run);
            let Some(io) = r.io.as_mut() else {
                return Ok(false);
            };
            match io.child.try_wait() {
                Ok(None) => {}
                Ok(Some(status)) => break status.success(),
                Err(_) => break false,
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    // Its last words, which say why it failed.
    let _ = drain.recv_timeout(Duration::from_millis(500));
    locked(run).step = Step::Finishing;
    // Its exit says it worked; only its status saying "signed out" undoes that.
    Ok(exit_ok && ask_status(program, cmd0, TURN_CHECK_LIMIT) != Some(Status::Out))
}

/// Keys the user typed into the login.
pub fn input(program: &str, data: &str) -> anyhow::Result<()> {
    let run = locked(runs()).get(program).cloned().context("no login is running")?;
    let mut r = locked(&run);
    if r.state != State::Running {
        anyhow::bail!("the login is over");
    }
    let io = r.io.as_mut().context("the login has not started yet")?;
    io.writer.write_all(data.as_bytes())?;
    io.writer.flush()?;
    Ok(())
}

/// Stops a running login. Its lines stay.
pub fn cancel(program: &str) {
    let Some(run) = locked(runs()).get(program).cloned() else {
        return;
    };
    let mut r = locked(&run);
    if r.state != State::Running {
        return;
    }
    r.state = State::Cancelled;
    if let Some(io) = r.io.as_mut() {
        let _ = io.child.kill();
    }
}

/// A login's screen now, and how it stands.
pub struct Screen {
    pub text: String,
    pub state: State,
    /// Where a running one is: `checking` whether a login is needed,
    /// `starting` until the CLI printed something, `open` for its screen and
    /// keys, `finishing` once it ended. Empty when none runs.
    pub step: &'static str,
}

/// What the login shows now. `None` before one ran.
pub fn screen(program: &str) -> Option<Screen> {
    let run = locked(runs()).get(program).cloned()?;
    let r = locked(&run);
    let text = r.parser.screen().contents();
    let step = match (r.state, r.step) {
        (State::Running, Step::Checking) => "checking",
        (State::Running, Step::Open) if text.trim().is_empty() => "starting",
        (State::Running, Step::Open) => "open",
        (State::Running, Step::Finishing) => "finishing",
        _ => "",
    };
    Some(Screen { text, state: r.state, step })
}

/// Also what a test left tried, and how often it had the mark looked at.
#[cfg(test)]
pub fn forget(program: &str) {
    recheck_every(None);
    locked(needs()).remove(program);
    locked(runs()).remove(program);
    locked(tries()).clear();
}

#[cfg(test)]
pub fn finish_for_test(program: &str) {
    locked(tries()).clear();
    lift(program, None, done_line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clis_own_words_read_as_a_sign_in_error() {
        for (cli, text) in [
            ("claude", "Failed to authenticate: this login reached its time limit and cannot be renewed. Run claude auth login to sign in again, or use claude setup-token and set CLAUDE_CODE_OAUTH_TOKEN for unattended jobs"),
            ("claude", "Failed to authenticate: your claude.ai login expired."),
            ("claude", "Failed to authenticate: OAuth token revoked. Please log in again or contact your administrator."),
            ("claude", "Not logged in. Run claude auth login to authenticate."),
            ("claude", "Invalid API key · Please run /login"),
            ("grok", "Not signed in"),
            ("grok", "Your team sign-in was rejected. It may have expired or lack access. Run `grok login` to sign in"),
            ("codex", "Your access token could not be refreshed because your refresh token has expired. Please log out and sign in again."),
            ("codex", "unexpected status 401 Unauthorized"),
        ] {
            assert!(is_auth_error(cli, text), "{cli}: {text}");
        }
    }

    #[test]
    fn other_errors_are_not_a_sign_in() {
        for (cli, text) in [
            ("claude", "Failed to refresh OAuth token: another Claude Code process is refreshing it or exited mid-refresh."),
            ("claude", "Failed to authenticate. API Error: 400 duplicate tool_use ID in conversation history."),
            ("claude", "You've hit your 5-hour limit · resets 6:50pm (Asia/Seoul)"),
            ("grok", "Internal error (API error (status 402 Payment Required): Grok Build usage balance exhausted)"),
            ("codex", "stream disconnected before completion"),
        ] {
            assert!(!is_auth_error(cli, text), "{cli}: {text}");
        }
    }

    #[test]
    fn a_suspect_line_hides_what_may_be_a_key() {
        assert!(auth_suspect("Error: token rejected"));
        assert!(!auth_suspect("Internal server error"));
        let masked = mask("auth failed for sk-ant-oat01-AbCdEfGhIjKlMnOpQrStUvWx, Bearer abc.def");
        assert!(!masked.contains("AbCdEfGh"), "{masked}");
        assert!(!masked.contains("abc.def"), "{masked}");
        assert!(masked.starts_with("auth failed for [hidden]"), "{masked}");
        // Every Bearer, keys after `token=`, a short mixed key, a URL's password.
        let masked = mask("Bearer one1 then bearer two2; token=abc&x=1 key k3y9Ab12cd34 https://me:pw@host/x");
        for gone in ["one1", "two2", "abc", "k3y9Ab12cd34", "pw@"] {
            assert!(!masked.contains(gone), "{gone}: {masked}");
        }
        assert!(masked.contains("https://me:[hidden]@host/x"), "{masked}");
        // Characters whose lowercase is longer do not move where it cuts.
        let odd = mask("İİİ Kelvin \u{212A} Bearer zz-secret-9 after");
        assert!(!odd.contains("zz-secret-9") && odd.ends_with(" after"), "{odd}");
        // Ordinary words stay.
        assert_eq!(mask("you are not logged in. run claude auth login"), "you are not logged in. run claude auth login");
    }

    #[test]
    fn each_cli_logs_in_its_own_way() {
        assert_eq!(login_argv("claude", "/bin/claude"), ["/bin/claude", "auth", "login"]);
        assert_eq!(login_argv("grok", "grok"), ["grok", "login"]);
        assert_eq!(login_argv("codex", "codex"), ["codex", "login"]);
        assert_eq!(login_argv("opencode", "opencode"), ["opencode", "auth", "login"]);
        assert_eq!(login_argv("agy", "agy"), ["agy"]);
        assert_eq!(login_argv("gemini", "gemini"), ["gemini"]);
        assert_eq!(login_argv("copilot", "copilot"), ["copilot"]);
    }

    #[test]
    fn a_status_is_read_as_signed_in_only_when_the_cli_says_so() {
        assert_eq!(read_status("claude", true, "{\n  \"loggedIn\": true\n}\n"), Status::In);
        // Signed out, claude 2.1 exits 1 with the same JSON.
        assert_eq!(read_status("claude", false, r#"{"loggedIn": false}"#), Status::Out);
        assert_eq!(read_status("claude", true, "Something else"), Status::Unknown);
        assert_eq!(read_status("claude", false, ""), Status::Unknown);
        assert_eq!(read_status("codex", true, "Logged in using ChatGPT"), Status::In);
        assert_eq!(read_status("codex", false, "Not logged in"), Status::Out);
        assert_eq!(read_status("codex", false, "Error checking login status"), Status::Unknown);
        assert_eq!(ask_status("grok", "grok", Duration::from_secs(1)), None, "it has no status command");
    }

    #[test]
    fn the_lines_read_as_decided() {
        assert_eq!(needed_line("ko", "claude"), "Claude 로그인이 필요해요.");
        assert_eq!(done_line("ko", "grok"), "Grok에 다시 로그인했어요.");
        assert_eq!(needed_line("en", "codex"), "Codex needs you to log in.");
    }

    /// A stand-in for `claude` in the test's home. `auth status` says what
    /// `auth-status` holds, after `slow` seconds; `auth login` runs `login`.
    #[cfg(unix)]
    fn stand_in(slow: u32, login: &str) -> String {
        let dir = paths::home_dir();
        let cli = dir.join("claude");
        let script = format!(
            "#!/bin/sh\nif [ \"$1 $2\" = 'auth status' ]; then sleep {slow}; cat '{}'; exit; fi\necho x >> '{}'\n{login}\n",
            dir.join("auth-status").display(),
            dir.join("logins").display()
        );
        std::fs::write(&cli, script).unwrap();
        std::fs::set_permissions(&cli, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        cli.display().to_string()
    }

    #[cfg(unix)]
    fn says_signed_in(yes: bool) {
        std::fs::write(paths::home_dir().join("auth-status"), format!("{{\"loggedIn\": {yes}}}")).unwrap();
    }

    /// Waits for the login of `program` to look as `want` says.
    #[cfg(unix)]
    fn wait_screen(program: &str, want: impl Fn(&Screen) -> bool) -> Screen {
        // Generous: with the machine busy, a pty can be slow.
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let now = screen(program).expect("no login ran");
            if want(&now) {
                return now;
            }
            assert!(Instant::now() < deadline, "it never got there: {:?} {} {}", now.state, now.step, now.text);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The login as claude 2.1 shows it: a link longer than the screen is
    /// wide, then a code to paste.
    #[cfg(unix)]
    #[test]
    fn a_login_shows_its_link_takes_the_code_and_ends_signed_in() {
        crate::paths::testing::with_home("login", || {
            forget("claude");
            let link = format!("https://claude.example/oauth/authorize?code=true&state={}", "a1".repeat(200));
            let status = paths::home_dir().join("auth-status").display().to_string();
            let cli = stand_in(
                0,
                &format!(
                    "sleep 1\nprintf 'Opening browser to sign in…\\r\\nIf the browser didn'\"'\"'t open, visit:\\r\\n\\033]8;;{link}\\007\\033[94m{link}\\033[39m\\033]8;;\\007\\r\\nPaste code here if prompted > '\nread code\n[ \"$code\" = ok ] || {{ echo 'Invalid code'; exit 1; }}\necho '{{\"loggedIn\": true}}' > '{status}'"
                ),
            );
            says_signed_in(false);
            start("bot", "claude", &cli).unwrap();
            let first = wait_screen("claude", |_| true);
            assert_eq!((first.state, first.step), (State::Running, "checking"));
            assert!(input("claude", "x").is_err(), "keys before the login is up went somewhere");
            wait_screen("claude", |s| s.step == "starting");
            let open = wait_screen("claude", |s| s.text.contains("Paste code"));
            assert_eq!(open.step, "open");
            assert!(open.text.contains(&link), "the link was cut: {}", open.text);
            input("claude", "wrong\r").unwrap();
            let failed = wait_screen("claude", |s| s.state != State::Running);
            assert_eq!(failed.state, State::Failed);
            assert!(failed.text.contains("Invalid code"), "it does not say why: {}", failed.text);

            start("bot", "claude", &cli).unwrap();
            wait_screen("claude", |s| s.text.contains("Paste code"));
            input("claude", "ok\r").unwrap();
            assert_eq!(wait_screen("claude", |s| s.state != State::Running).state, State::Done);
            assert!(input("claude", "x").is_err(), "a login that is over takes no keys");
            forget("claude");
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_login_of_a_signed_in_cli_ends_with_no_browser_unless_the_server_refused_it() {
        crate::paths::testing::with_home("login-in", || {
            forget("claude");
            let logins = paths::home_dir().join("logins");
            let cli = stand_in(0, "exit 0");
            says_signed_in(true);
            note_needed("login-in-bot", "claude", &cli, "Claude", false);
            start("login-in-bot", "claude", &cli).unwrap();
            assert_eq!(wait_screen("claude", |s| s.state != State::Running).state, State::Done);
            let folded = || {
                crate::transcript::messages("login-in-bot").iter().filter(|m| m.kind == Some(MessageKind::LoginDone)).count()
            };
            let until = |what: &str, ok: &dyn Fn() -> bool| {
                let deadline = Instant::now() + Duration::from_secs(20);
                while !ok() {
                    assert!(Instant::now() < deadline, "{what}");
                    std::thread::sleep(Duration::from_millis(10));
                }
            };
            until("its line did not fold", &|| !needed("claude") && folded() == 1);
            assert!(!logins.exists(), "the CLI's login ran");

            // Turned away by the server: its own word does not do.
            note_needed("login-in-bot", "claude", &cli, "Claude", true);
            start("login-in-bot", "claude", &cli).unwrap();
            assert_eq!(wait_screen("claude", |s| s.state != State::Running).state, State::Done);
            assert!(logins.exists(), "no login ran");
            until("its line did not fold", &|| !needed("claude") && folded() == 2);
            crate::transcript::drop_agent("login-in-bot");
            forget("claude");
        });
    }

    /// Closing the window while the CLI is still being asked starts no login,
    /// and the next press starts one of its own.
    #[cfg(unix)]
    #[test]
    fn a_login_cancelled_before_it_is_up_never_starts() {
        crate::paths::testing::with_home("login-cancel", || {
            forget("claude");
            let cli = stand_in(1, "echo hi; read code");
            says_signed_in(false);
            start("bot", "claude", &cli).unwrap();
            cancel("claude");
            assert_eq!(screen("claude").unwrap().state, State::Cancelled);
            start("bot", "claude", &cli).unwrap();
            wait_screen("claude", |s| s.text.contains("hi"));
            cancel("claude");
            assert_eq!(screen("claude").unwrap().state, State::Cancelled);
            let logins = std::fs::read_to_string(paths::home_dir().join("logins")).unwrap();
            assert_eq!(logins.lines().count(), 1, "the cancelled one ran too");
            forget("claude");
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_status_that_does_not_come_is_given_up_on() {
        crate::paths::testing::with_home("login-slow", || {
            let cli = stand_in(30, "");
            says_signed_in(true);
            let from = Instant::now();
            assert_eq!(ask_status("claude", &cli, Duration::from_millis(300)), Some(Status::Unknown));
            assert!(from.elapsed() < Duration::from_secs(20));
            assert_eq!(ask_status("claude", "/no/such/claude", Duration::from_secs(5)), Some(Status::Unknown));
        });
    }
}
