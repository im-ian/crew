//! A CLI whose sign-in ran out, and the login Crew runs for it.
//!
//! A turn that fails on a sign-in error does not show the CLI's error as the
//! bot's answer. Its message waits, and the chat gets Crew's line that the AI
//! needs a login, with a button. Every bot on that CLI shares one sign-in
//! (one config folder each: Crew does not give bots folders of their own),
//! so the CLI is marked as a whole: its bots start no turn until the login is
//! over, and the user hears of it once.
//!
//! The login runs in a pty the window draws while it runs. Nothing it prints
//! is kept: not in the chat, not in crew.log. It can show a token.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, OnceLock};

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

/// What `status_argv` printed and how it ended, read as signed in or not.
fn status_says_in(program: &str, ok: bool, out: &str) -> bool {
    if !ok {
        return false;
    }
    match program {
        "claude" => serde_json::from_str::<serde_json::Value>(out)
            .ok()
            .and_then(|v| v.get("loggedIn").and_then(|b| b.as_bool()))
            .unwrap_or(true),
        "codex" => !out.to_lowercase().contains("not logged in"),
        _ => true,
    }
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

#[derive(Default)]
struct Need {
    /// The login lines it left, `(bot, row)`, folded when the login is done.
    lines: Vec<(String, String)>,
}

fn needs() -> &'static Mutex<HashMap<String, Need>> {
    static NEEDS: OnceLock<Mutex<HashMap<String, Need>>> = OnceLock::new();
    NEEDS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Whether `program` waits on a login: its bots start no turn.
pub fn needed(program: &str) -> bool {
    needs().lock().map(|map| map.contains_key(program)).unwrap_or(false)
}

/// `agent`'s turn on `program` failed for its sign-in. Its chat says so, once
/// per wait; the user is told once for the CLI.
pub fn note_needed(agent: &str, program: &str, name: &str) {
    let first = {
        let Ok(mut map) = needs().lock() else {
            return;
        };
        let first = !map.contains_key(program);
        let need = map.entry(program.to_string()).or_default();
        if need.lines.iter().any(|(bot, _)| bot == agent) {
            return;
        }
        let line = needed_line(&paths::locale(), program);
        let row = crate::transcript::push_crew_line(agent, &line, MessageKind::Login);
        need.lines.push((agent.to_string(), row.id));
        first
    };
    if first {
        crate::notify::login_needed(agent, name, &needed_line(&paths::locale(), program));
    }
}

/// The login is over and worked: its lines fold, and its bots start again.
fn clear_needed(program: &str) {
    let lines = needs()
        .lock()
        .ok()
        .and_then(|mut map| map.remove(program))
        .map(|need| need.lines)
        .unwrap_or_default();
    let done = done_line(&paths::locale(), program);
    for (bot, row) in &lines {
        crate::transcript::set_kind_text(bot, row, MessageKind::LoginDone, &done);
    }
    crate::daemon::resume_after_login(program);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    Done,
    Failed,
    Cancelled,
}

struct Run {
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    parser: vt100::Parser,
    state: State,
}

fn runs() -> &'static Mutex<HashMap<String, Arc<Mutex<Run>>>> {
    static RUNS: OnceLock<Mutex<HashMap<String, Arc<Mutex<Run>>>>> = OnceLock::new();
    RUNS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Logins cancelled before they ended: their exit is not read as a result.
fn cancelled() -> &'static Mutex<HashSet<String>> {
    static CANCELLED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    CANCELLED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Starts `program`'s login, `cmd0` being the bot's own command. A login
/// already running is left as it is.
pub fn start(program: &str, cmd0: &str) -> anyhow::Result<()> {
    if let Some(run) = runs().lock().ok().and_then(|map| map.get(program).cloned()) {
        if run.lock().map(|r| r.state == State::Running).unwrap_or(false) {
            return Ok(());
        }
    }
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
    let child = pair
        .slave
        .spawn_command(builder)
        .with_context(|| format!("start {}", argv.join(" ")))?;
    drop(pair.slave);
    let reader = pair.master.try_clone_reader().context("read the login")?;
    let writer = pair.master.take_writer().context("write to the login")?;
    let run = Arc::new(Mutex::new(Run {
        writer,
        child,
        parser: vt100::Parser::new(ROWS, COLS, 0),
        state: State::Running,
    }));
    if let Ok(mut set) = cancelled().lock() {
        set.remove(program);
    }
    if let Ok(mut map) = runs().lock() {
        map.insert(program.to_string(), run.clone());
    }
    eprintln!("[crew] login {program}: started");
    let program = program.to_string();
    let cmd0 = cmd0.to_string();
    std::thread::Builder::new()
        .name(format!("crew-login-{program}"))
        .spawn(move || read_until_exit(&program, &cmd0, run, reader, pair.master))
        .context("watch the login")?;
    Ok(())
}

fn read_until_exit(
    program: &str,
    cmd0: &str,
    run: Arc<Mutex<Run>>,
    mut reader: Box<dyn Read + Send>,
    _master: Box<dyn portable_pty::MasterPty + Send>,
) {
    let mut buf = [0u8; 4096];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if let Ok(mut r) = run.lock() {
                    r.parser.process(&buf[..n]);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    let exit_ok = run
        .lock()
        .ok()
        .and_then(|mut r| r.child.wait().ok())
        .map(|status| status.success())
        .unwrap_or(false);
    let was_cancelled = cancelled().lock().map(|mut set| set.remove(program)).unwrap_or(false);
    let state = if was_cancelled {
        State::Cancelled
    } else if exit_ok && signed_in(program, cmd0) {
        State::Done
    } else {
        State::Failed
    };
    eprintln!("[crew] login {program}: {state:?}");
    if let Ok(mut r) = run.lock() {
        r.state = state;
    }
    if state == State::Done {
        clear_needed(program);
    }
}

fn signed_in(program: &str, cmd0: &str) -> bool {
    let Some(argv) = status_argv(program, cmd0) else {
        return true;
    };
    let out = std::process::Command::new(paths::resolve_program(&argv[0]))
        .args(&argv[1..])
        .env("PATH", paths::enriched_path())
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    match out {
        Ok(out) => status_says_in(program, out.status.success(), &String::from_utf8_lossy(&out.stdout)),
        Err(_) => false,
    }
}

/// Keys the user typed into the login.
pub fn input(program: &str, data: &str) -> anyhow::Result<()> {
    let run = runs()
        .lock()
        .ok()
        .and_then(|map| map.get(program).cloned())
        .context("no login is running")?;
    let mut r = run.lock().map_err(|_| anyhow::anyhow!("login lock"))?;
    if r.state != State::Running {
        anyhow::bail!("the login is over");
    }
    r.writer.write_all(data.as_bytes())?;
    r.writer.flush()?;
    Ok(())
}

/// Stops a running login. Its lines stay.
pub fn cancel(program: &str) {
    let Some(run) = runs().lock().ok().and_then(|map| map.get(program).cloned()) else {
        return;
    };
    let Ok(mut r) = run.lock() else {
        return;
    };
    if r.state != State::Running {
        return;
    }
    if let Ok(mut set) = cancelled().lock() {
        set.insert(program.to_string());
    }
    let _ = r.child.kill();
}

/// What the login shows now, and how it stands. `None` before one ran.
pub fn screen(program: &str) -> Option<(String, State)> {
    let run = runs().lock().ok()?.get(program).cloned()?;
    let r = run.lock().ok()?;
    Some((r.parser.screen().contents(), r.state))
}

#[cfg(test)]
pub fn forget(program: &str) {
    if let Ok(mut map) = needs().lock() {
        map.remove(program);
    }
    if let Ok(mut map) = runs().lock() {
        map.remove(program);
    }
}

#[cfg(test)]
pub fn finish_for_test(program: &str) {
    clear_needed(program);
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
        assert!(status_says_in("claude", true, r#"{"loggedIn": true}"#));
        assert!(!status_says_in("claude", true, r#"{"loggedIn": false}"#));
        assert!(!status_says_in("codex", true, "Not logged in"));
        assert!(!status_says_in("grok", false, ""));
    }

    #[test]
    fn the_lines_read_as_decided() {
        assert_eq!(needed_line("ko", "claude"), "Claude 로그인이 필요해요.");
        assert_eq!(done_line("ko", "grok"), "Grok에 다시 로그인했어요.");
        assert_eq!(needed_line("en", "codex"), "Codex needs you to log in.");
    }

    /// In a Crew home of its own, held for the whole login: the pty starts
    /// in the Crew home, and another test that points `CREW_HOME` elsewhere
    /// and deletes it would leave the login no folder to start in.
    #[cfg(unix)]
    #[test]
    fn a_login_runs_in_a_pty_and_ends_on_its_exit() {
        crate::paths::testing::with_home("login", a_login_runs_in_a_pty);
    }

    #[cfg(unix)]
    fn a_login_runs_in_a_pty() {
        let program = "test-login-sh";
        forget(program);
        // A stand-in that asks for a code and exits on it.
        let script = paths::home_dir().join("login.sh");
        std::fs::write(&script, "#!/bin/sh\necho 'Paste code:'\nread code\n[ \"$code\" = ok ] && exit 0\nexit 1\n").unwrap();
        let mut perm = std::fs::metadata(&script).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o755);
        std::fs::set_permissions(&script, perm).unwrap();
        start(program, script.to_str().unwrap()).unwrap();
        let wait = |want: &dyn Fn(&str, State) -> bool| {
            // Generous: with the whole suite running, a pty can be slow.
            for _ in 0..500 {
                if let Some((text, state)) = screen(program) {
                    if want(&text, state) {
                        return;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            panic!("the login never got there: {:?}", screen(program));
        };
        wait(&|text, _| text.contains("Paste code:"));
        input(program, "ok\r").unwrap();
        wait(&|_, state| state == State::Done);
        assert!(input(program, "x").is_err(), "a login that is over takes no keys");
        forget(program);
        let _ = std::fs::remove_file(script);
    }
}
