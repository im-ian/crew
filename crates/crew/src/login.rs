//! A CLI whose sign-in ran out, and how its bots go on once the user signed in.
//!
//! A turn that fails on a sign-in error does not show the CLI's error as the
//! bot's answer. Its message waits, and the chat gets Crew's line that the AI
//! needs a login: the command to run in a terminal, and a button to press once
//! that is done (`retry`). Every bot on that CLI shares one sign-in (one config
//! folder each: Crew does not give bots folders of their own), so the CLI is
//! marked as a whole: its bots start no turn until the login is over, and the
//! user hears of it once.
//!
//! The error alone is not proof: a Mac with too much to do had every Claude
//! say "Not logged in" for a few seconds. So the CLI is asked first (`judge`),
//! a message goes once more when it says it is signed in, and a mark comes off
//! by itself (`recheck`) or on an answer (`answered`). The CLI knows only this
//! computer: when the server turns down what it calls signed in, only the user
//! or an answer takes the mark off.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError};
use std::time::{Duration, Instant};

use crate::paths;
use crate::protocol::MessageKind;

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

/// What the user types in a terminal to sign `program` in. None for a CLI
/// without a login command: it is run as itself, and asks on its own screen.
fn login_command(program: &str) -> Option<&'static str> {
    match program {
        "claude" => Some("claude auth login"),
        "grok" => Some("grok login"),
        "codex" => Some("codex login"),
        "opencode" => Some("opencode auth login"),
        _ => None,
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
/// The same for the user who pressed the button: past it the message is the test.
pub const BUTTON_CHECK_LIMIT: Duration = Duration::from_secs(15);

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

/// `ask_status` for a failed turn or a pressed button. The bots of one CLI
/// fail together, so those that ask while it is being asked share the one
/// answer. `limit` holds for that wait too.
fn ask_status_once(program: &str, cmd0: &str, limit: Duration) -> Option<Status> {
    static ASKED: OnceLock<Mutex<HashMap<String, LastAsked>>> = OnceLock::new();
    status_argv(program, cmd0)?;
    let from = Instant::now();
    let slot = locked(ASKED.get_or_init(Default::default)).entry(program.to_string()).or_default().clone();
    let mut last = loop {
        match slot.try_lock() {
            Ok(last) => break last,
            Err(TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(TryLockError::WouldBlock) if from.elapsed() >= limit => return Some(Status::Unknown),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    if let Some((at, status)) = *last {
        if at > from {
            return status;
        }
    }
    let status = ask_status(program, cmd0, limit);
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

/// The chat's line: `needed_line`, and the command that signs in, between
/// backticks for the window to offer as something to copy.
pub fn ask_line(locale: &str, program: &str) -> String {
    let needed = needed_line(locale, program);
    match (login_command(program), locale == "en") {
        (Some(command), true) => format!("{needed} Run `{command}` in a terminal."),
        (Some(command), false) => format!("{needed} 터미널에서 `{command}`으로 로그인해 주세요."),
        (None, true) => format!("{needed} Run `{program}` in a terminal and log in there."),
        (None, false) => format!("{needed} 터미널에서 `{program}` 명령을 실행해 로그인해 주세요."),
    }
}

/// The line once the user said they signed in and nothing could confirm it:
/// the message went again to find out.
pub fn resent_line(locale: &str, program: &str) -> String {
    if locale == "en" {
        format!("Sent the waiting messages to {} again.", label(program))
    } else {
        format!("{}에 멈춘 메시지를 다시 보냈어요.", label(program))
    }
}

/// The line once the CLI turns out to be signed in.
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
    /// in. Its status is no proof then: only the user or an answer takes it off.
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
    let status = ask_status_once(program, cmd0, TURN_CHECK_LIMIT);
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
                lift(program, id, signed_in_line);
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
            let line = ask_line(&paths::locale(), program);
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
        lift(program, id, signed_in_line);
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

/// Takes `program`'s mark `id` off, unless it is gone or a later one is there:
/// its lines fold to `line`, and its bots start again.
fn lift(program: &str, id: u64, line: fn(&str, &str) -> String) {
    let need = {
        let mut map = locked(needs());
        if map.get(program).is_none_or(|need| need.id != id) {
            return;
        }
        map.remove(program)
    };
    let text = line(&paths::locale(), program);
    for (bot, row) in need.map(|need| need.lines).unwrap_or_default() {
        crate::transcript::set_kind_text(&bot, &row, MessageKind::LoginDone, &text);
    }
    crate::daemon::resume_after_login(program);
}

/// What came of the user saying they signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    /// The mark is off and what waited goes.
    Sent,
    /// The CLI says it is still signed out: the mark stays.
    SignedOut,
}

/// The user pressed the button on `agent`'s line: they signed `program` in.
/// The CLI is asked, for `BUTTON_CHECK_LIMIT` at most. When it cannot tell, or
/// its word was no good before (`refused`), the waiting message is the test:
/// it goes once, and a sign-in error marks the CLI again.
pub fn retry(agent: &str, program: &str, cmd0: &str) -> Retry {
    let marked = locked(needs()).get(program).map(|need| (need.id, need.refused));
    let status = match marked {
        Some((_, true)) => None,
        _ => ask_status_once(program, cmd0, BUTTON_CHECK_LIMIT),
    };
    eprintln!("[crew] {agent}: the user signed {program} in, its status: {status:?}");
    if status == Some(Status::Out) {
        return Retry::SignedOut;
    }
    let sure = status == Some(Status::In);
    let line = if sure { signed_in_line } else { resent_line };
    if let Some((id, _)) = marked {
        start_over(program, id, sure);
        lift(program, id, line);
    }
    // One from before this Crew started, with no mark of its own.
    if !needed(program) {
        fold_left_lines(agent, program, line);
    }
    Retry::Sent
}

/// The bots that wait on the mark `id` start with nothing tried. One send is
/// all they get when the CLI is not `sure`.
fn start_over(program: &str, id: u64, sure: bool) {
    let map = locked(needs());
    let Some(need) = map.get(program).filter(|need| need.id == id) else {
        return;
    };
    let mut all = locked(tries());
    for bot in need.lines.iter().map(|(bot, _)| bot).chain([&need.by]) {
        all.insert(bot.clone(), Tries { resent: !sure, lifted: 0 });
    }
}

/// `agent`'s own CLI `program` answered a turn that found the mark `seen` as
/// it started: a turn from before the mark proves nothing about it.
pub fn answered(agent: &str, program: &str, seen: Option<u64>) {
    locked(tries()).remove(agent);
    if let Some(id) = seen {
        lift(program, id, signed_in_line);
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
    // The start of the line: what follows it changed over time.
    let asks = [needed_line("ko", program), needed_line("en", program)];
    let rows = crate::transcript::scan_final_rows(agent, |m| {
        (m.kind == Some(MessageKind::Login) && asks.iter().any(|ask| m.text.starts_with(ask))).then(|| m.id.clone())
    });
    let text = line(&paths::locale(), program);
    for row in rows {
        crate::transcript::set_kind_text(agent, &row, MessageKind::LoginDone, &text);
    }
}

/// Also what a test left tried, and how often it had the mark looked at.
#[cfg(test)]
pub fn forget(program: &str) {
    recheck_every(None);
    locked(needs()).remove(program);
    locked(tries()).clear();
}

#[cfg(test)]
pub fn finish_for_test(program: &str) {
    locked(tries()).clear();
    if let Some(id) = mark(program) {
        lift(program, id, signed_in_line);
    }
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
        assert_eq!(needed_line("en", "codex"), "Codex needs you to log in.");
        assert_eq!(
            ask_line("ko", "claude"),
            "Claude 로그인이 필요해요. 터미널에서 `claude auth login`으로 로그인해 주세요."
        );
        assert_eq!(ask_line("en", "codex"), "Codex needs you to log in. Run `codex login` in a terminal.");
        for (cli, command) in [("grok", "`grok login`"), ("opencode", "`opencode auth login`")] {
            assert!(ask_line("ko", cli).contains(command), "{cli}");
        }
        // No login command: the CLI itself, which asks on its own screen.
        for cli in ["agy", "gemini", "copilot"] {
            let line = ask_line("ko", cli);
            assert!(line.ends_with(&format!("터미널에서 `{cli}` 명령을 실행해 로그인해 주세요.")), "{line}");
        }
        assert_eq!(signed_in_line("ko", "claude"), "Claude 로그인을 확인했어요.");
        assert_eq!(resent_line("ko", "grok"), "Grok에 멈춘 메시지를 다시 보냈어요.");
    }

    /// A stand-in for `claude` in the test's home. `auth status` says what
    /// `auth-status` holds, after `slow` seconds, and counts in `asked`.
    #[cfg(unix)]
    fn stand_in(slow: u32) -> String {
        let dir = paths::home_dir();
        let cli = dir.join("claude");
        let script = format!(
            "#!/bin/sh\necho x >> '{}'\nsleep {slow}\ncat '{}'\n",
            dir.join("asked").display(),
            dir.join("auth-status").display()
        );
        std::fs::write(&cli, script).unwrap();
        std::fs::set_permissions(&cli, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        cli.display().to_string()
    }

    #[cfg(unix)]
    fn says_signed_in(yes: bool) {
        std::fs::write(paths::home_dir().join("auth-status"), format!("{{\"loggedIn\": {yes}}}")).unwrap();
    }

    #[cfg(unix)]
    fn times_asked() -> usize {
        std::fs::read_to_string(paths::home_dir().join("asked")).map_or(0, |s| s.lines().count())
    }

    /// The text of `bot`'s login lines, open and folded.
    fn lines_of(bot: &str) -> Vec<(bool, String)> {
        crate::transcript::messages(bot)
            .iter()
            .filter(|m| matches!(m.kind, Some(MessageKind::Login | MessageKind::LoginDone)))
            .map(|m| (m.kind == Some(MessageKind::Login), m.text.clone()))
            .collect()
    }

    /// Pressed from any chat and by several at once, the CLI is asked once.
    /// Signed out, every line stays; signed in, every line folds.
    #[cfg(unix)]
    #[test]
    fn a_retry_asks_once_and_folds_the_lines_of_every_bot() {
        crate::paths::testing::with_home("login-retry", || {
            forget("claude");
            let cli = stand_in(1);
            for bot in ["retry-a", "retry-b"] {
                note_needed(bot, "claude", &cli, "Claude", false);
            }
            let press = || {
                std::thread::scope(|s| {
                    let all: Vec<_> = ["retry-a", "retry-b", "retry-a", "retry-b"]
                        .into_iter()
                        .map(|bot| s.spawn(|| retry(bot, "claude", &cli)))
                        .collect();
                    all.into_iter().map(|t| t.join().unwrap()).collect::<Vec<_>>()
                })
            };
            says_signed_in(false);
            assert_eq!(press(), [Retry::SignedOut; 4]);
            assert_eq!(times_asked(), 1, "each press asked by itself");
            assert!(needed("claude"));
            says_signed_in(true);
            assert_eq!(press(), [Retry::Sent; 4]);
            assert_eq!(times_asked(), 2);
            assert!(!needed("claude"));
            for bot in ["retry-a", "retry-b"] {
                assert_eq!(lines_of(bot), [(false, "Claude 로그인을 확인했어요.".to_string())]);
                crate::transcript::drop_agent(bot);
            }
            forget("claude");
        });
    }

    /// The server turned the sign-in away: the CLI's "signed in" is not asked
    /// for, and the line does not claim it.
    #[cfg(unix)]
    #[test]
    fn a_retry_of_a_refused_login_does_not_take_the_clis_word() {
        crate::paths::testing::with_home("login-retry-no", || {
            forget("claude");
            let cli = stand_in(0);
            says_signed_in(true);
            note_needed("retry-c", "claude", &cli, "Claude", true);
            assert_eq!(retry("retry-c", "claude", &cli), Retry::Sent);
            assert_eq!(times_asked(), 0);
            assert!(!needed("claude"));
            assert_eq!(lines_of("retry-c"), [(false, "Claude에 멈춘 메시지를 다시 보냈어요.".to_string())]);
            // That one send is all: turned away again, it is a login again.
            assert_eq!(
                judge("retry-c", "claude", &cli, "Failed to authenticate: OAuth token revoked."),
                Refusal::Login { refused: true }
            );
            crate::transcript::drop_agent("retry-c");
            forget("claude");
        });
    }

    #[test]
    fn a_retry_of_a_cli_without_a_status_command_sends() {
        crate::paths::testing::with_home("login-retry-grok", || {
            forget("grok");
            note_needed("retry-d", "grok", "grok", "Grok", false);
            assert_eq!(retry("retry-d", "grok", "grok"), Retry::Sent);
            assert!(!needed("grok"));
            assert_eq!(lines_of("retry-d"), [(false, "Grok에 멈춘 메시지를 다시 보냈어요.".to_string())]);
            crate::transcript::drop_agent("retry-d");
            forget("grok");
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_status_that_does_not_come_is_given_up_on() {
        crate::paths::testing::with_home("login-slow", || {
            let cli = stand_in(30);
            says_signed_in(true);
            let from = Instant::now();
            assert_eq!(ask_status("claude", &cli, Duration::from_millis(300)), Some(Status::Unknown));
            assert!(from.elapsed() < Duration::from_secs(20));
            assert_eq!(ask_status("claude", "/no/such/claude", Duration::from_secs(5)), Some(Status::Unknown));
        });
    }
}
