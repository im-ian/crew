//! Other AIs a bot's turn runs on when its own CLI is out of its plan.
//!
//! The list is the "default AI" setting, in order: the first one is what a
//! new bot gets, and the rest are tried top to bottom. A fallback runs that
//! one turn only. The bot keeps its CLI, its model and its session, and its
//! own CLI is tried again once the limit is over: at the reset time when one
//! is known, otherwise every [`RETRY_SECS`].

use crate::config::{AgentCli, AgentConfig, Effort};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

/// How long a limit with no known reset keeps its CLI aside before the next
/// turn tries it again.
pub const RETRY_SECS: i64 = 10 * 60;

/// One AI in the list. `cmd` is a typed command, which can be the first one,
/// a new bot's default, but never stands in for another bot. With a known
/// CLI it is the path of that CLI's program.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Candidate {
    pub cli: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub effort: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cmd: String,
    /// The name of a secret (Settings > Secrets) holding an API key. Empty
    /// runs the CLI on its subscription login. Only the name is kept here;
    /// the value stays in the secret store.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
}

/// The CLIs Crew can start on an API key.
pub const KEY_CLIS: &[&str] = &["claude", "codex", "grok", "agy"];

/// What a limit is kept under: the program for a subscription, `program#KEY`
/// for an API key. A key running out never sets the subscription aside.
pub fn slot(program: &str, key: &str) -> String {
    if key.is_empty() {
        program.to_string()
    } else {
        format!("{program}#{key}")
    }
}

/// `claude#KEY` as (`claude`, Some(`KEY`)).
pub fn split_slot(slot: &str) -> (&str, Option<&str>) {
    match slot.split_once('#') {
        Some((program, key)) => (program, Some(key)),
        None => (slot, None),
    }
}

/// The slot an AI on the list is kept under.
pub fn slot_of(c: &Candidate, cfg: &AgentConfig) -> String {
    slot(&cfg.binary_name(), c.key.trim())
}

fn list_path() -> PathBuf {
    crate::paths::home_dir().join("fallback-ai.json")
}

/// None when the list was never saved, so the window can carry its old
/// single default over.
pub fn load() -> Option<Vec<Candidate>> {
    let text = fs::read_to_string(list_path()).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn save(list: &[Candidate]) -> anyhow::Result<()> {
    crate::paths::ensure_home()?;
    let path = list_path();
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(list)?)?;
    fs::rename(&tmp, &path)?;
    changed();
    Ok(())
}

/// The bot's config with this AI's command, model and effort. None for a
/// typed command or a CLI Crew does not know.
pub fn config_for(bot: &AgentConfig, c: &Candidate) -> Option<AgentConfig> {
    let cli = AgentCli::from_key(&c.cli).ok()?;
    let mut cfg = bot.clone();
    if !c.key.trim().is_empty()
        && (!c.cmd.trim().is_empty() || !KEY_CLIS.contains(&cli.default_cmd()[0].as_str()))
    {
        return None;
    }
    cfg.cmd = cli.default_cmd();
    if !c.cmd.trim().is_empty() {
        cfg.cmd[0] = c.cmd.trim().to_string();
    }
    cfg.model = Some(c.model.trim().to_string()).filter(|m| !m.is_empty());
    cfg.effort = Effort::parse(&c.effort);
    cfg.headless = false;
    // The bot's own key is for its own CLI; this AI has its key or none.
    cfg.api_key = None;
    Some(cfg)
}

/// The model and effort `crew agent add --cli <cli>` starts with, as the window's
/// New bot dialog does: when neither flag was given and `cli` is the default AI
/// (the list's first), that AI's own. Any other CLI keeps the CLI's default.
pub fn add_defaults(
    cli: Option<AgentCli>,
    model: Option<String>,
    effort: Option<Effort>,
    list: &[Candidate],
) -> (Option<String>, Option<Effort>) {
    let first = list.first();
    let same = cli.zip(first).is_some_and(|(cli, c)| {
        c.cmd.trim().is_empty()
            && AgentCli::from_key(&c.cli).is_ok_and(|first| first == cli)
    });
    if !same || model.is_some() || effort.is_some() {
        return (model, effort);
    }
    let Some(first) = first else { return (model, effort) };
    let filled = config_for(&AgentConfig::new(String::new(), String::new(), Vec::new(), None), first);
    match filled {
        Some(cfg) => (cfg.model, cfg.effort),
        None => (model, effort),
    }
}

/// The key a new bot starts on: the list's first AI when it runs on one and
/// the bot is that AI, the same CLI, model and effort. None otherwise: a bot
/// made on another AI, or on its login, has no key.
pub fn start_key(
    cli: Option<AgentCli>,
    model: Option<&str>,
    effort: Option<Effort>,
    list: &[Candidate],
) -> Option<String> {
    let first = list.first()?;
    let name = first.key.trim();
    if name.is_empty() || !first.cmd.trim().is_empty() {
        return None;
    }
    let cli = cli?;
    let blank = AgentConfig::new(String::new(), String::new(), Vec::new(), None);
    let filled = config_for(&blank, first)?;
    let first_cli = AgentCli::from_key(&first.cli).ok()?;
    (first_cli == cli
        && filled.model.as_deref() == model.filter(|m| !m.is_empty())
        && filled.effort == effort)
        .then(|| name.to_string())
}

/// The AIs this bot's turn may move to, in order: a known CLI other than its
/// own subscription, each (CLI, key) once, installed, and for an API key one
/// this bot may use. Whether one is out of its own limit is asked as each is
/// tried.
pub fn candidates_for(bot: &AgentConfig) -> Vec<(Candidate, AgentConfig)> {
    let mut seen: Vec<String> = vec![bot.own_slot()];
    let mut out = Vec::new();
    for c in load().unwrap_or_default() {
        let Some(cfg) = config_for(bot, &c) else {
            continue;
        };
        let slot = slot_of(&c, &cfg);
        if seen.contains(&slot) {
            continue;
        }
        seen.push(slot);
        if !crate::paths::resolve_program(&cfg.cmd[0]).is_file() {
            continue;
        }
        if !c.key.trim().is_empty() && key_env(&c, &bot.id).is_none() {
            continue;
        }
        out.push((c, cfg));
    }
    out
}

/// Whether another AI on the list can take a turn of `bot` now.
pub fn any_free(bot: &AgentConfig) -> bool {
    candidates_for(bot)
        .iter()
        .any(|(c, fb)| limited(&slot_of(c, fb)).is_none())
}

/// The environment variable each CLI reads its API key from.
fn key_var(program: &str) -> Option<&'static str> {
    match program {
        "claude" => Some("ANTHROPIC_API_KEY"),
        "codex" => Some("CODEX_API_KEY"),
        "grok" => Some("XAI_API_KEY"),
        "agy" => Some("GEMINI_API_KEY"),
        _ => None,
    }
}

/// The variable and value to start this AI's process with, for the bot
/// `agent`: the key it may use under the secret's name. None for a
/// subscription, or a key the bot cannot see. Only the CLI's own process gets
/// it, and only for this turn.
pub fn key_env(c: &Candidate, agent: &str) -> Option<(String, zeroize::Zeroizing<String>)> {
    let name = c.key.trim();
    if name.is_empty() {
        return None;
    }
    let program = AgentCli::from_key(&c.cli).ok()?.default_cmd()[0].clone();
    key_value(&program, name, agent)
}

/// The same for a bot's own CLI, when it runs on a key (`AgentConfig::api_key`).
pub fn own_key_env(cfg: &AgentConfig) -> Option<(String, zeroize::Zeroizing<String>)> {
    key_value(&cfg.binary_name(), cfg.key_name()?, &cfg.id)
}

fn key_value(
    program: &str,
    name: &str,
    agent: &str,
) -> Option<(String, zeroize::Zeroizing<String>)> {
    let var = key_var(program)?;
    let group = crate::daemon::secret_group(agent);
    let value = crate::secrets::read_store(|s| s.value_for(agent, group.as_deref(), name))?;
    Some((var.to_string(), value))
}

/// What a process started on this key is told apart by, so a changed secret
/// starts a new one: the name and the value's fingerprint. Empty with no key.
pub fn key_stamp(name: Option<&str>) -> String {
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return String::new();
    };
    let fp = crate::secrets::read_store(|s| s.fingerprint(name)).unwrap_or(0);
    format!("{name}:{fp}")
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limit {
    /// Unix seconds when the CLI is tried again.
    pub until: i64,
    /// `until` is the plan's own reset time, not a guess.
    pub known: bool,
}

static LIMITS: Mutex<Option<HashMap<String, Limit>>> = Mutex::new(None);

/// Bumped whenever a limit or the AI list changes, so a cached [`Rest`] is
/// read again at once and not after its time is up.
static CHANGES: AtomicU64 = AtomicU64::new(0);

fn changed() {
    CHANGES.fetch_add(1, Ordering::Relaxed);
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The slot ran out: aside until `reset`, or for [`RETRY_SECS`] without one.
/// A later reset already known is kept.
pub fn note_limited(slot: &str, reset: Option<i64>) -> Limit {
    let now = now();
    let fresh = match reset.filter(|&t| t > now) {
        Some(until) => Limit { until, known: true },
        None => Limit {
            until: now + RETRY_SECS,
            known: false,
        },
    };
    let mut guard = LIMITS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    let kept = map
        .get(slot)
        .copied()
        .filter(|old| old.known && old.until > fresh.until);
    let limit = kept.unwrap_or(fresh);
    map.insert(slot.to_string(), limit);
    drop(guard);
    changed();
    limit
}

/// It answered: the limit is over, or the key works.
pub fn clear_limited(slot: &str) {
    let mut guard = LIMITS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(map) = guard.as_mut() {
        map.remove(slot);
    }
    drop(guard);
    KEYBAD
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(slot);
    if split_slot(slot).1.is_none() {
        crate::usage::clear_out_of_balance(slot);
    }
    changed();
}

/// What is wrong with an API key an AI on the list runs on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum KeyBad {
    /// The provider refused the key (401). Kept until the secret's value
    /// changes: the number is that value's fingerprint when it was refused.
    Rejected(u64),
    /// The account behind the key has no balance (402). Tried again like
    /// any limit with no known reset.
    NoBalance,
}

static KEYBAD: Mutex<std::collections::BTreeMap<String, KeyBad>> =
    Mutex::new(std::collections::BTreeMap::new());

/// The key was refused: its AI is skipped until the secret changes.
pub fn note_key_rejected(slot: &str) {
    let Some(name) = split_slot(slot).1 else {
        return;
    };
    let Some(fp) = crate::secrets::read_store(|s| s.fingerprint(name)) else {
        return;
    };
    KEYBAD
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(slot.to_string(), KeyBad::Rejected(fp));
    changed();
}

/// The key's account is out of balance: its AI is aside for [`RETRY_SECS`].
pub fn note_key_no_balance(slot: &str) {
    KEYBAD
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(slot.to_string(), KeyBad::NoBalance);
    note_limited(slot, None);
}

/// A refused key still refused: its secret holds the value it did then.
fn key_rejected(slot: &str) -> bool {
    let Some(name) = split_slot(slot).1 else {
        return false;
    };
    let Some(KeyBad::Rejected(was)) = KEYBAD
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(slot)
        .copied()
    else {
        return false;
    };
    if crate::secrets::read_store(|s| s.fingerprint(name)) == Some(was) {
        return true;
    }
    // The secret changed: another try.
    KEYBAD
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(slot);
    changed();
    false
}

/// How an AI on the list stands, for its row in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    Ok,
    /// Out of its plan or API limit until a time.
    Limit,
    /// An API key the provider refused.
    Rejected,
    /// An API key whose account has no balance.
    NoBalance,
}

pub fn standing(slot: &str) -> Standing {
    if key_rejected(slot) {
        return Standing::Rejected;
    }
    if limited(slot).is_none() {
        return Standing::Ok;
    }
    match KEYBAD.lock().unwrap_or_else(|e| e.into_inner()).get(slot) {
        Some(KeyBad::NoBalance) => Standing::NoBalance,
        _ => Standing::Limit,
    }
}

/// How each AI on the list stands, in list order, so a row finds its own.
pub fn standings(list: &[Candidate]) -> Vec<Standing> {
    let blank = AgentConfig::new(String::new(), String::new(), Vec::new(), None);
    list.iter()
        .map(|c| match config_for(&blank, c) {
            Some(cfg) => standing(&slot_of(c, &cfg)),
            None => Standing::Ok,
        })
        .collect()
}

/// Whether this slot is still out: what a turn ran into, or for a
/// subscription a plan reading that shows a window used up and not reset yet.
/// An API key has no plan window, so only what its turns ran into counts.
pub fn limited(slot: &str) -> Option<Limit> {
    if key_rejected(slot) {
        return Some(Limit {
            until: i64::MAX,
            known: false,
        });
    }
    let now = now();
    let noted = {
        let guard = LIMITS.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .and_then(|map| map.get(slot).copied())
            .filter(|l| l.until > now)
    };
    if noted.is_some() || split_slot(slot).1.is_some() {
        return noted;
    }
    crate::usage::full_until(slot, now).map(|until| Limit { until, known: true })
}

/// What a CLI being out of its plan means for an idle bot that runs on it.
#[derive(Debug, Clone, PartialEq)]
pub enum Rest {
    /// Not out of its plan.
    Awake,
    /// Out of its plan, and no other AI on the list is free: it rests until
    /// the limit is over.
    Asleep(Limit),
    /// Out of its plan, and its next turn runs on `to`.
    /// `via_key` is the API key's secret name when `to` runs on one.
    Covered {
        to: String,
        via_key: Option<String>,
        limit: Limit,
    },
}

/// How long the list is trusted. Reading the plan files can scan Codex's
/// sessions, and the window asks for the bot list every second or two.
const REST_FRESH_SECS: u64 = 5;

type Rests = HashMap<String, (Instant, u64, Rest)>;
static RESTS: Mutex<Option<Rests>> = Mutex::new(None);

/// What `program`'s limit means for a bot that is idle and runs on it.
/// `sample` is any bot on that program: the AIs it could move to are the same
/// for each of them. Kept for a few seconds, and read again when a limit
/// is noted or lifted or the list changes.
pub fn rest_of(program: &str, sample: &AgentConfig) -> Rest {
    let seen = CHANGES.load(Ordering::Relaxed);
    {
        let guard = RESTS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, gen, rest)) = guard.as_ref().and_then(|m| m.get(program)) {
            if *gen == seen && at.elapsed().as_secs() < REST_FRESH_SECS {
                return rest.clone();
            }
        }
    }
    let rest = compute_rest(program, sample);
    let mut guard = RESTS.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .get_or_insert_with(HashMap::new)
        .insert(program.to_string(), (Instant::now(), seen, rest.clone()));
    rest
}

fn compute_rest(program: &str, sample: &AgentConfig) -> Rest {
    let Some(limit) = limited(program) else {
        return Rest::Awake;
    };
    let free = candidates_for(sample)
        .into_iter()
        .find(|(c, fb)| limited(&slot_of(c, fb)).is_none());
    match free {
        Some((c, fb)) => Rest::Covered {
            to: fb.binary_name(),
            via_key: Some(c.key.trim().to_string()).filter(|k| !k.is_empty()),
            limit,
        },
        None => Rest::Asleep(limit),
    }
}

/// What a CLI prints when its plan or the API turns a turn away for its
/// limit, in any of the CLIs' wordings.
pub fn is_limit_error(text: &str) -> bool {
    // A busy server answers with the same 429 or `resource-exhausted` as a
    // plan that ran out, but it is not the account's limit: it passes.
    if is_overload_error(text) {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    const PHRASES: &[&str] = &[
        "usage limit",
        "usage_limit",
        "rate limit",
        "rate_limit",
        "rate-limit",
        "ratelimit",
        "too many requests",
        "resource_exhausted",
        "resource exhausted",
        "quota exceeded",
        "exceeded your current quota",
        "insufficient_quota",
        "out of credits",
        "run out of credits",
        "credit limit",
        "limit reached",
        "hit your limit",
        "out of extra usage",
        "-hour limit",
        "weekly limit",
        "session limit",
    ];
    if PHRASES.iter().any(|p| lower.contains(p)) {
        return true;
    }
    hit_your_limit(&lower) || has_status(&lower, "429") || is_balance_error(text)
}

/// The server, not the account, turned the turn away: Grok's `429 ...
/// resource-exhausted: The model is currently at capacity due to high demand`,
/// Claude's 529 `overloaded_error`, a 503. Waiting a little and sending the
/// same turn again is the way out, and the CLI is not out of its limit.
pub fn is_overload_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    // An account limit or balance said in the same message wins.
    const ACCOUNT: &[&str] = &[
        "usage limit",
        "usage_limit",
        "hit your limit",
        "weekly limit",
        "session limit",
        "-hour limit",
        "insufficient_quota",
        "exceeded your current quota",
        "usage balance",
        "payment required",
    ];
    if ACCOUNT.iter().any(|p| lower.contains(p)) {
        return false;
    }
    const PHRASES: &[&str] = &[
        "at capacity",
        "high demand",
        "overloaded",
        "service unavailable",
        "server is busy",
    ];
    PHRASES.iter().any(|p| lower.contains(p))
        || has_status(&lower, "529")
        || has_status(&lower, "503")
}

/// What a CLI prints when the provider refuses the API key it was started
/// with (401). Only read for an AI that runs on a key.
pub fn is_key_error(text: &str) -> bool {
    if is_balance_error(text) || is_limit_error(text) {
        return false;
    }
    let lower = text.to_ascii_lowercase();
    const PHRASES: &[&str] = &[
        "invalid api key",
        "invalid_api_key",
        "incorrect api key",
        "invalid x-api-key",
        "api key not valid",
        "api_key_invalid",
        "authentication_error",
        "unauthorized",
        "permission_denied",
    ];
    PHRASES.iter().any(|p| lower.contains(p)) || has_status(&lower, "401")
}

/// A turn turned away because the account has no balance left to pay for it,
/// not because a window used up: Grok's `402 Payment Required: Grok Build
/// usage balance exhausted`, Claude's `Credit balance is too low`, OpenAI's
/// `insufficient_quota`. Topping up or switching AI is the way out, and
/// sending the same turn again changes nothing.
pub fn is_balance_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const PHRASES: &[&str] = &[
        "usage balance",
        "balance exhausted",
        "payment required",
        "insufficient balance",
        "insufficient funds",
        "insufficient credit",
        "credit balance is too low",
        "credit balance too low",
        "out of credits",
        "run out of credits",
        "insufficient_quota",
        "exceeded your current quota",
    ];
    PHRASES.iter().any(|p| lower.contains(p)) || has_status(&lower, "402")
}

/// Claude's `You've hit your 5-hour limit`, `hit your Opus weekly limit`:
/// a limit named between "hit your" and "limit", in the same sentence.
fn hit_your_limit(lower: &str) -> bool {
    lower.match_indices("hit your ").any(|(at, p)| {
        let near: String = lower[at + p.len()..].chars().take(40).collect();
        near.split(['.', '\n', '·', '∙']).next().is_some_and(|s| s.contains("limit"))
    })
}

/// `code` (`429`, `402`) as an HTTP status, not inside a longer number.
fn has_status(lower: &str, code: &str) -> bool {
    let bytes = lower.as_bytes();
    let mut from = 0;
    while let Some(at) = lower[from..].find(code) {
        let start = from + at;
        let end = start + code.len();
        let before = start == 0 || !bytes[start - 1].is_ascii_digit();
        let after = end >= bytes.len() || !bytes[end].is_ascii_digit();
        if before && after {
            return lower.contains("status") || lower.contains("error") || lower.contains("http");
        }
        from = end;
    }
    false
}

/// When the limit in this message resets, if it says: Claude's
/// `limit reached|<unix seconds>`, `resets 6:50pm (Asia/Seoul)`, or
/// `try again in 2 hours 5 minutes`.
pub fn reset_in_error(text: &str, now: i64) -> Option<i64> {
    if let Some(at) = text.find("limit reached|") {
        let digits: String = text[at + "limit reached|".len()..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(t) = digits.parse::<i64>() {
            if t > 1_000_000_000 {
                return Some(t);
            }
        }
    }
    if let Some(at) = reset_at_clock(text, now) {
        return Some(at);
    }
    let lower = text.to_ascii_lowercase();
    let at = lower.find("try again in ")?;
    let rest = &lower[at + "try again in ".len()..];
    let mut secs = 0i64;
    let mut found = false;
    let mut words = rest
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .peekable();
    while let Some(word) = words.next() {
        let digits: String = word.chars().take_while(|c| c.is_ascii_digit()).collect();
        let Ok(n) = digits.parse::<i64>() else {
            if word == "and" {
                continue;
            }
            break;
        };
        let glued = &word[digits.len()..];
        let unit = if glued.is_empty() {
            words.next().unwrap_or("")
        } else {
            glued
        };
        let unit = unit.trim_end_matches(|c: char| !c.is_ascii_alphabetic());
        let scale = match unit {
            "d" | "day" | "days" => 86_400,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3_600,
            "m" | "min" | "mins" | "minute" | "minutes" => 60,
            "s" | "sec" | "secs" | "second" | "seconds" => 1,
            _ => break,
        };
        secs += n * scale;
        found = true;
    }
    found.then_some(now + secs)
}

/// Claude's `resets 6:50pm (Asia/Seoul)`, `resets 11am`, `resets Nov 21,
/// 9am`: the next such time on this Mac's clock. A zone that is not this
/// Mac's is left unread, as this binary has no zone table: the limit is then
/// tried again after [`RETRY_SECS`], not waited out at a wrong hour.
fn reset_at_clock(text: &str, now: i64) -> Option<i64> {
    let lower = text.to_ascii_lowercase();
    let rest = &lower[lower.find("resets ")? + "resets ".len()..];
    if let Some(open) = rest.find('(') {
        let zone = rest[open + 1..].split(')').next().unwrap_or("").trim();
        if !zone.is_empty() && !is_local_zone(zone) {
            return None;
        }
    }
    let mut words = rest
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .peekable();
    let mut word = words.next()?;
    let mut date = None;
    if let Some(month) = month_of(word) {
        let day: u8 = words.next()?.parse().ok()?;
        date = Some((month, day));
        word = words.next()?;
        if word == "at" {
            word = words.next()?;
        }
    }
    let word = word.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    let (clock, mut half) = match word.strip_suffix("am").or_else(|| word.strip_suffix("pm")) {
        Some(c) => (c, Some(word.ends_with("pm"))),
        None => (word, None),
    };
    if half.is_none() {
        match words.peek().map(|w| w.trim_end_matches(|c: char| !c.is_ascii_alphanumeric())) {
            Some("am") => half = Some(false),
            Some("pm") => half = Some(true),
            _ => {}
        }
    }
    let (h, m) = match clock.split_once(':') {
        Some((h, m)) => (h.parse::<u8>().ok()?, m.parse::<u8>().ok()?),
        None => (clock.parse::<u8>().ok()?, 0),
    };
    let hour = match half {
        Some(pm) if (1..=12).contains(&h) => h % 12 + if pm { 12 } else { 0 },
        None if h < 24 => h,
        _ => return None,
    };
    if m > 59 {
        return None;
    }
    let today = crate::cron::local_at(now as libc::time_t).ok()?;
    match date {
        Some((month, day)) => {
            let at = local_unix(today.year, month, day, hour, m)?;
            // Written without a year: one well past is next year's.
            if at < now - 86_400 {
                local_unix(today.year + 1, month, day, hour, m)
            } else {
                Some(at)
            }
        }
        None => {
            let at = local_unix(today.year, today.month, today.day, hour, m)?;
            if at > now {
                Some(at)
            } else {
                local_unix(today.year, today.month, today.day + 1, hour, m)
            }
        }
    }
}

fn month_of(word: &str) -> Option<u8> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    MONTHS.iter().position(|m| word.starts_with(m)).map(|i| i as u8 + 1)
}

/// A local wall-clock time as unix seconds. `day` may run past the month's end.
fn local_unix(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> Option<i64> {
    crate::sys::time::unix_at(year, month, day, hour, minute)
}

/// Whether `zone` (`asia/seoul`) is this Mac's: `TZ`, or where
/// `/etc/localtime` points. When neither says, it is taken as this Mac's.
fn is_local_zone(zone: &str) -> bool {
    let zone = zone.to_ascii_lowercase();
    if let Ok(tz) = std::env::var("TZ") {
        let tz = tz.trim_start_matches(':').to_ascii_lowercase();
        if !tz.is_empty() {
            return tz == zone || tz.ends_with(&format!("/{zone}"));
        }
    }
    match std::fs::read_link("/etc/localtime") {
        Ok(path) => path.to_string_lossy().to_ascii_lowercase().ends_with(&format!("zoneinfo/{zone}")),
        Err(_) => true,
    }
}

/// The name a note gives a CLI.
pub fn label(program: &str) -> String {
    if let (name, Some(_)) = split_slot(program) {
        return if crate::paths::locale() == "en" {
            format!("{} (API key)", label(name))
        } else {
            format!("{}(API 키)", label(name))
        };
    }
    match program {
        "grok" => "Grok".into(),
        "claude" => "Claude".into(),
        "codex" => "Codex".into(),
        "agy" => "Antigravity".into(),
        "gemini" => "Gemini".into(),
        "copilot" => "Copilot".into(),
        "opencode" => "OpenCode".into(),
        other => other.to_string(),
    }
}

/// Whether the name, said in Korean, ends in a consonant: 그록, 코파일럿.
fn ends_in_consonant(program: &str) -> bool {
    matches!(program, "grok" | "copilot")
}

/// `을` or `를` after the name, read the way it is said in Korean.
fn eul(program: &str) -> &'static str {
    if ends_in_consonant(program) { "을" } else { "를" }
}

/// `이` or `가` after the name.
fn i_ga(program: &str) -> &'static str {
    if ends_in_consonant(program) { "이" } else { "가" }
}

/// `15:00` today, `11/14 09:00` on another day.
fn clock(at: i64, now: i64) -> Option<String> {
    let t = crate::cron::local_at(at as libc::time_t).ok()?;
    let today = crate::cron::local_at(now as libc::time_t).ok()?;
    let hm = format!("{:02}:{:02}", t.hour, t.minute);
    if (t.year, t.month, t.day) == (today.year, today.month, today.day) {
        Some(hm)
    } else {
        Some(format!("{}/{} {hm}", t.month, t.day))
    }
}

/// `로` or `으로` after the name.
fn ro(program: &str) -> &'static str {
    if ends_in_consonant(program) { "으로" } else { "로" }
}

/// The line above a reply another AI wrote because the bot's own CLI is
/// signed out.
pub fn logged_out_note(locale: &str, from: &str, to: &str) -> String {
    let (a, b) = (label(from), label(to));
    if locale == "en" {
        format!("{a} is logged out, so {b} carries on.")
    } else {
        format!("{a} 로그인이 풀려 {b}{} 이어 진행할게요.", ro(to))
    }
}

/// The line above a reply that another AI wrote, and on a line of its own
/// when the limit ends, if that is known.
pub fn ran_on_note(locale: &str, from: &str, to: &str, limit: Limit) -> String {
    let reset = limit
        .known
        .then(|| clock(limit.until, now()))
        .flatten();
    let (a, b) = (label(from), label(to));
    if locale == "en" {
        let tail = reset
            .map(|t| format!("\nIt will try {a} again at {t}."))
            .unwrap_or_default();
        format!("{a} hit its usage limit, so {b} carries on.{tail}")
    } else {
        let tail = reset
            .map(|t| format!("\n{t}에 {a}{} 다시 시도할게요.", eul(from)))
            .unwrap_or_default();
        format!("{a} 한도 문제로 {b}{} 사용해 이어 진행할게요.{tail}", eul(to))
    }
}

/// The line above a reply that another AI wrote because the bot's own AI
/// stayed too busy to answer after a few tries. Not a limit: nothing is set aside.
pub fn busy_note(locale: &str, from: &str, to: &str) -> String {
    let (a, b) = (label(from), label(to));
    if locale == "en" {
        format!("{a}'s server is busy, so {b} carries on.")
    } else {
        format!("{a} 서버가 붐벼서 {b}{} 사용해 이어 진행할게요.", eul(to))
    }
}

/// The line above a reply that another AI wrote because the bot's own CLI did
/// not start in time. Not a limit: nothing is set aside.
pub fn not_started_note(locale: &str, from: &str, to: &str) -> String {
    let (a, b) = (label(from), label(to));
    if locale == "en" {
        format!("{a} did not start, so {b} carries on.")
    } else {
        format!(
            "{a}{} 시작되지 않아 {b}{} 사용해 이어 진행할게요.",
            i_ga(from),
            eul(to)
        )
    }
}

/// The line, in place of an answer, when the bot's own CLI did not start in
/// `secs` and no other AI took the turn.
pub fn start_failed_note(locale: &str, program: &str, secs: u64) -> String {
    let a = label(program);
    if locale == "en" {
        format!(
            "{a} did not start within {secs} seconds, so it did not get this message. \
             It can take long to start while the computer is under heavy load. \
             Please send the message again in a little while."
        )
    } else {
        format!(
            "{a}{} {secs}초 안에 시작되지 않아 메시지를 전달하지 못했어요. \
             컴퓨터에 부하가 많으면 시작이 오래 걸릴 수 있어요. \
             잠시 뒤에 메시지를 다시 보내 주세요.",
            i_ga(program)
        )
    }
}

/// The line above a reply that another AI wrote because the API key the
/// turn ran on was refused.
pub fn key_refused_note(locale: &str, from: &str, to: &str) -> String {
    let (a, b) = (label(from), label(to));
    if locale == "en" {
        format!("{a} refused the API key, so {b} carries on.")
    } else {
        format!(
            "{a} API 키가 거부되어 {b}{} 사용해 이어 진행할게요.",
            eul(to)
        )
    }
}

/// The line, in place of an answer, when the API key a bot runs on cannot be
/// read (its secret is gone, or the bot may not use it any more).
pub fn key_missing_note(locale: &str, name: &str) -> String {
    if locale == "en" {
        format!("This bot runs on the API key \"{name}\", which could not be read. Add it in Settings > Secrets, or pick another AI for this bot.")
    } else {
        format!("이 봇이 쓰는 API 키 \"{name}\"를 읽지 못했어요. 설정 › 시크릿에 키를 다시 넣거나 봇의 AI를 바꿔 주세요.")
    }
}

/// The line, in place of an answer, when the turn could not run on any AI:
/// its own is out of balance or its limit, and no other on the list took it.
pub fn none_free_note(locale: &str) -> &'static str {
    if locale == "en" {
        "No AI model is available, so this could not go on."
    } else {
        "사용할 수 있는 AI 모델이 없어 계속 진행하지 못했어요."
    }
}

fn since_path(agent: &str) -> PathBuf {
    crate::paths::home_dir().join("cli-fallback").join(agent)
}

/// The first turn another AI answered for this bot since its own CLI last
/// did, in milliseconds. Its session has not seen what came after.
pub fn since(agent: &str) -> Option<i64> {
    fs::read_to_string(since_path(agent)).ok()?.trim().parse().ok()
}

pub fn mark_since(agent: &str, ts_ms: i64) {
    if since(agent).is_some() {
        return;
    }
    let path = since_path(agent);
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(path, ts_ms.to_string());
}

pub fn clear_since(agent: &str) {
    let _ = fs::remove_file(since_path(agent));
}

fn told_path(agent: &str) -> PathBuf {
    since_path(&format!("{agent}.told"))
}

/// The move (the bot's own slot, then the one covering it) the chat was last
/// told of. None once the bot's own CLI has answered again. Kept on disk, so
/// a restart does not say it again.
pub fn told(agent: &str) -> Option<String> {
    fs::read_to_string(told_path(agent)).ok()
}

pub fn set_told(agent: &str, own: &str, to: &str) {
    let path = told_path(agent);
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(path, moved(own, to));
}

pub fn moved(own: &str, to: &str) -> String {
    format!("{own}>{to}")
}

pub fn clear_told(agent: &str) {
    let _ = fs::remove_file(told_path(agent));
}

/// Wraps the prompt with what the bot's own session missed while another AI
/// answered for it.
pub fn with_missed(missed: &str, prompt: &str) -> String {
    format!(
        "[crew] Your CLI could not take these messages for a while, and another AI answered \
         them for you. Your session has not seen them. Read them for context \
         only; do not answer them. Answer the message after them.\n<chat>\n{missed}\n</chat>\n\n{prompt}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_each_cli_wording_of_a_limit() {
        for text in [
            "Claude AI usage limit reached|1793598600",
            "5-hour limit reached ∙ resets 3pm",
            "You've hit your limit · resets 3pm",
            "You've hit your usage limit. Upgrade to Pro or try again in 2 hours 5 minutes.",
            "stream error: usage_limit_reached",
            "Error: 429 Too Many Requests",
            "API Error: 429 {\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\"}}",
            "[API Error: RESOURCE_EXHAUSTED: Quota exceeded for quota metric]",
            "You have run out of credits for this period",
            // Claude Code, as it says it today.
            "You've hit your 5-hour limit · resets 6:50pm (Asia/Seoul)",
            "You've hit your session limit · resets 11am (Asia/Seoul)",
            "You've hit your weekly limit · resets Nov 21, 9am (Asia/Seoul)",
            "You've hit your Opus limit · resets 3pm",
            // Out of balance, which Grok's ACP hands over as an internal error.
            "Internal error (API error (status 402 Payment Required): Grok Build usage balance exhausted)",
            "API Error: 402 {\"error\":{\"message\":\"Your credit balance is too low to access the Anthropic API\"}}",
            "You exceeded your current quota, please check your plan and billing details.",
        ] {
            assert!(is_limit_error(text), "{text}");
        }
    }

    #[test]
    fn tells_a_balance_that_ran_out_from_a_window_that_did() {
        for text in [
            "Internal error (API error (status 402 Payment Required): Grok Build usage balance exhausted)",
            "HTTP 402",
            "Error: Payment Required",
            "Credit balance is too low",
            "insufficient_quota",
        ] {
            assert!(is_balance_error(text), "{text}");
        }
        for text in [
            "Internal error",
            "Error: 429 Too Many Requests",
            "You've hit your 5-hour limit · resets 6:50pm (Asia/Seoul)",
            "No conversation found with session ID: 1402",
            "port 14020 in use",
            "Internal error (API error (status 503): overloaded)",
        ] {
            assert!(!is_balance_error(text), "{text}");
        }
    }

    #[test]
    fn the_logged_out_note_names_both_ais() {
        assert_eq!(logged_out_note("ko", "claude", "grok"), "Claude 로그인이 풀려 Grok으로 이어 진행할게요.");
        assert_eq!(logged_out_note("ko", "grok", "claude"), "Grok 로그인이 풀려 Claude로 이어 진행할게요.");
        assert_eq!(logged_out_note("en", "codex", "agy"), "Codex is logged out, so Antigravity carries on.");
    }

    #[test]
    fn the_none_free_note_says_nothing_could_go_on() {
        assert_eq!(none_free_note("ko"), "사용할 수 있는 AI 모델이 없어 계속 진행하지 못했어요.");
        assert_eq!(none_free_note("en"), "No AI model is available, so this could not go on.");
    }

    fn pick(cli: &str, model: &str, effort: &str) -> Candidate {
        Candidate {
            cli: cli.into(),
            model: model.into(),
            effort: effort.into(),
            cmd: String::new(),
            key: String::new(),
        }
    }

    #[test]
    fn a_bot_added_on_the_default_ai_takes_its_model_and_effort() {
        let list = [pick("claude", "opus", "high"), pick("grok", "", "")];
        let got = add_defaults(Some(AgentCli::Claude), None, None, &list);
        assert_eq!(got, (Some("opus".to_string()), Some(Effort::High)));
        // Another CLI than the default keeps its own default.
        assert_eq!(add_defaults(Some(AgentCli::Grok), None, None, &list), (None, None));
        // A flag given is the user's: neither is filled in beside it.
        assert_eq!(
            add_defaults(Some(AgentCli::Claude), Some("sonnet".into()), None, &list),
            (Some("sonnet".to_string()), None)
        );
        assert_eq!(
            add_defaults(Some(AgentCli::Claude), None, Some(Effort::Low), &list),
            (None, Some(Effort::Low))
        );
        // No CLI named (a typed command), no list, or a default with nothing set.
        assert_eq!(add_defaults(None, None, None, &list), (None, None));
        assert_eq!(add_defaults(Some(AgentCli::Claude), None, None, &[]), (None, None));
        assert_eq!(
            add_defaults(Some(AgentCli::Claude), None, None, &[pick("claude", "", "")]),
            (None, None)
        );
        // A typed command as the default is no CLI's default.
        let mut typed = pick("claude", "opus", "high");
        typed.cmd = "/opt/claude".into();
        assert_eq!(add_defaults(Some(AgentCli::Claude), None, None, &[typed]), (None, None));
    }

    #[test]
    fn a_busy_server_is_not_a_limit() {
        let grok = "API error (status 429 Too Many Requests): resource-exhausted: The model is currently at capacity due to high demand. Please try again in a few minutes";
        assert!(is_overload_error(grok));
        assert!(!is_limit_error(grok));
        for text in [
            "API Error: 529 {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}",
            "HTTP 503 Service Unavailable",
        ] {
            assert!(is_overload_error(text), "{text}");
            assert!(!is_limit_error(text), "{text}");
        }
        // An account's own limit stays one.
        for text in [
            "You've hit your 5-hour limit · resets 6:50pm (Asia/Seoul)",
            "API error (status 429 Too Many Requests): rate limit exceeded",
            "402 Payment Required: Grok Build usage balance exhausted",
        ] {
            assert!(!is_overload_error(text), "{text}");
            assert!(is_limit_error(text), "{text}");
        }
    }

    #[test]
    fn the_not_started_note_names_both_ais_and_no_limit() {
        assert_eq!(not_started_note("ko", "grok", "claude"), "Grok이 시작되지 않아 Claude를 사용해 이어 진행할게요.");
        assert_eq!(not_started_note("ko", "agy", "grok"), "Antigravity가 시작되지 않아 Grok을 사용해 이어 진행할게요.");
        assert_eq!(not_started_note("en", "grok", "claude"), "Grok did not start, so Claude carries on.");
    }

    #[test]
    fn the_start_failed_note_says_why() {
        assert_eq!(
            start_failed_note("ko", "grok", 180),
            "Grok이 180초 안에 시작되지 않아 메시지를 전달하지 못했어요. 컴퓨터에 부하가 많으면 시작이 오래 걸릴 수 있어요. 잠시 뒤에 메시지를 다시 보내 주세요."
        );
        assert_eq!(
            start_failed_note("en", "codex", 180),
            "Codex did not start within 180 seconds, so it did not get this message. It can take long to start while the computer is under heavy load. Please send the message again in a little while."
        );
    }

    #[test]
    fn the_busy_note_says_the_server_not_the_limit() {
        assert_eq!(busy_note("ko", "grok", "claude"), "Grok 서버가 붐벼서 Claude를 사용해 이어 진행할게요.");
        assert_eq!(busy_note("en", "grok", "claude"), "Grok's server is busy, so Claude carries on.");
    }

    #[test]
    fn leaves_other_failures_alone() {
        for text in [
            "No conversation found with session ID: 1429",
            "error: unexpected argument '--foo'",
            "spawn grok: No such file or directory",
            "port 14290 in use",
        ] {
            assert!(!is_limit_error(text), "{text}");
        }
    }

    #[test]
    fn reads_the_reset_a_message_gives() {
        assert_eq!(reset_in_error("Claude AI usage limit reached|1793598600", 0), Some(1793598600));
        assert_eq!(
            reset_in_error("Upgrade to Pro or try again in 2 hours 5 minutes.", 1000),
            Some(1000 + 2 * 3600 + 5 * 60)
        );
        assert_eq!(reset_in_error("try again in 1 day, 3h and 4m", 0), Some(86_400 + 3 * 3600 + 4 * 60));
        assert_eq!(reset_in_error("rate limit reached, please wait", 0), None);
    }

    #[test]
    fn reads_the_clock_claude_says_its_limit_resets_at() {
        let now = now();
        let at = reset_in_error("You've hit your 5-hour limit · resets 6:50pm", now).expect("reset");
        let t = crate::cron::local_at(at as libc::time_t).unwrap();
        assert_eq!((t.hour, t.minute), (18, 50));
        assert!(at > now && at - now <= 25 * 3600, "the next 6:50pm");

        let at = reset_in_error("You've hit your session limit · resets 11am", now).expect("reset");
        let t = crate::cron::local_at(at as libc::time_t).unwrap();
        assert_eq!((t.hour, t.minute), (11, 0));

        let at = reset_in_error("You've hit your weekly limit · resets Nov 21, 9am", now).expect("reset");
        let t = crate::cron::local_at(at as libc::time_t).unwrap();
        assert_eq!((t.month, t.day, t.hour), (11, 21, 9));
        assert!(at > now - 86_400);

        // The words Claude used, with this Mac's zone or another one.
        let said = "You've hit your 5-hour limit · resets 6:50pm (Asia/Seoul)";
        match reset_in_error(said, now) {
            Some(at) => {
                assert!(is_local_zone("Asia/Seoul"));
                let t = crate::cron::local_at(at as libc::time_t).unwrap();
                assert_eq!((t.hour, t.minute), (18, 50));
            }
            None => assert!(!is_local_zone("Asia/Seoul")),
        }
        if !is_local_zone("Pacific/Chatham") {
            assert_eq!(reset_in_error("resets 6:50pm (Pacific/Chatham)", now), None);
        }
        assert_eq!(reset_in_error("resets soon", now), None);
        assert_eq!(reset_in_error("resets 13pm", now), None);
    }

    #[test]
    fn a_limit_without_a_reset_is_retried_after_ten_minutes() {
        let l = note_limited("test-cli-a", None);
        assert!(!l.known);
        assert!(l.until - now() <= RETRY_SECS && l.until - now() >= RETRY_SECS - 2);
        clear_limited("test-cli-a");
    }

    #[test]
    fn a_known_reset_is_not_cut_short_by_a_guess() {
        let far = now() + 3 * 3600;
        note_limited("test-cli-b", Some(far));
        let l = note_limited("test-cli-b", None);
        assert_eq!(l, Limit { until: far, known: true });
        clear_limited("test-cli-b");
        assert!(limited("test-cli-b").is_none());
    }

    #[test]
    fn the_note_says_who_answered_and_when_the_limit_ends() {
        let limit = Limit { until: 0, known: false };
        assert_eq!(
            ran_on_note("ko", "grok", "claude", limit),
            "Grok 한도 문제로 Claude를 사용해 이어 진행할게요."
        );
        assert_eq!(
            ran_on_note("ko", "claude", "grok", limit),
            "Claude 한도 문제로 Grok을 사용해 이어 진행할게요."
        );
        assert_eq!(
            ran_on_note("en", "codex", "agy", limit),
            "Codex hit its usage limit, so Antigravity carries on."
        );
        let soon = Limit { until: now() + 60, known: true };
        let ko = ran_on_note("ko", "grok", "claude", soon);
        let (first, second) = ko.split_once('\n').expect("a second line");
        assert_eq!(first, "Grok 한도 문제로 Claude를 사용해 이어 진행할게요.");
        assert!(second.ends_with("에 Grok을 다시 시도할게요."), "{second}");
        let ko = ran_on_note("ko", "claude", "grok", soon);
        assert!(ko.ends_with("에 Claude를 다시 시도할게요."), "{ko}");
    }

    #[test]
    fn a_typed_command_never_stands_in() {
        let bot = AgentConfig {
            id: "b".into(),
            name: "b".into(),
            cmd: vec!["grok".into()],
            cwd: None,
            avatar: None,
            avatar_shape: None,
            avatar_color: None,
            title: None,
            description: None,
            role: None,
            model: Some("grok-4".into()),
            effort: None,
            headless: false,
            api_key: None,
            routines: vec![],
        };
        let custom = Candidate {
            cli: "custom".into(),
            model: String::new(),
            effort: String::new(),
            cmd: "my-ai".into(),
            key: String::new(),
        };
        assert!(config_for(&bot, &custom).is_none());
        let claude = Candidate {
            cli: "claude".into(),
            model: "opus".into(),
            effort: "high".into(),
            cmd: String::new(),
            key: String::new(),
        };
        let cfg = config_for(&bot, &claude).unwrap();
        assert_eq!(cfg.binary_name(), "claude");
        assert_eq!(cfg.model.as_deref(), Some("opus"));
        assert_eq!(cfg.effort, Some(Effort::High));
        assert_eq!(cfg.id, "b");
    }
    #[test]
    fn an_idle_bot_sleeps_when_no_other_ai_is_free_and_is_covered_when_one_is() {
        crate::paths::testing::with_home("rest", || {
            // Names no real CLI uses, so other tests' limits are not read.
            let bin = crate::paths::home_dir().join("claude-rest-test");
            fs::write(&bin, "#!/bin/sh\n").unwrap();
            save(&[Candidate {
                cli: "claude".into(),
                model: String::new(),
                effort: String::new(),
                cmd: bin.display().to_string(),
                key: String::new(),
            }])
            .unwrap();
            let bot = AgentConfig::new("b".into(), "b".into(), vec!["grok-rest-test".into()], None);
            assert_eq!(rest_of("grok-rest-test", &bot), Rest::Awake);

            let reset = now() + 3600;
            note_limited("grok-rest-test", Some(reset));
            match rest_of("grok-rest-test", &bot) {
                Rest::Covered { to, limit, .. } => {
                    assert_eq!(to, "claude-rest-test");
                    assert_eq!((limit.until, limit.known), (reset, true));
                }
                other => panic!("expected the other AI to cover it, got {other:?}"),
            }

            // The other AI is out too: nobody can take a turn, so it sleeps.
            note_limited("claude-rest-test", None);
            match rest_of("grok-rest-test", &bot) {
                Rest::Asleep(limit) => assert!(limit.known && limit.until == reset),
                other => panic!("expected it to sleep, got {other:?}"),
            }

            // The limit lifts: awake at once, not after the cache runs out.
            clear_limited("grok-rest-test");
            clear_limited("claude-rest-test");
            assert_eq!(rest_of("grok-rest-test", &bot), Rest::Awake);
        });
    }

    #[test]
    fn a_sleeping_bot_without_a_known_reset_says_so() {
        crate::paths::testing::with_home("rest-unknown", || {
            let bot = AgentConfig::new("b".into(), "b".into(), vec!["grok-rest-unknown".into()], None);
            note_limited("grok-rest-unknown", None);
            // No list was ever saved: no AI can cover it.
            match rest_of("grok-rest-unknown", &bot) {
                Rest::Asleep(limit) => assert!(!limit.known, "a guess is not a reset"),
                other => panic!("expected it to sleep, got {other:?}"),
            }
            clear_limited("grok-rest-unknown");
        });
    }

    fn keyed(cli: &str, key: &str) -> Candidate {
        Candidate {
            cli: cli.into(),
            key: key.into(),
            ..Candidate::default()
        }
    }

    fn keep(name: &str, value: &str) {
        crate::secrets::with_store(|s, v| {
            s.put(
                crate::secrets::NewSecret {
                    name: name.into(),
                    about: None,
                    scope: crate::secrets::Scope::All,
                    storage: crate::secrets::Storage::Saved,
                    keychain: false,
                    domains: Vec::new(),
                    value: zeroize::Zeroizing::new(value.into()),
                    shown: false,
                    account: None,
                    agent: None,
                },
                1,
                v,
            )
            .map(|_| ())
        })
        .unwrap();
    }

    #[test]
    fn an_api_key_is_kept_apart_from_its_subscription() {
        assert_eq!(slot("claude", ""), "claude");
        assert_eq!(slot("claude", "WORK_KEY"), "claude#WORK_KEY");
        assert_eq!(split_slot("claude#WORK_KEY"), ("claude", Some("WORK_KEY")));
        let bot = AgentConfig::new("b".into(), "b".into(), vec!["claude".into()], None);
        let cfg = config_for(&bot, &keyed("claude", "WORK_KEY")).unwrap();
        assert_eq!(
            slot_of(&keyed("claude", "WORK_KEY"), &cfg),
            "claude#WORK_KEY"
        );
        note_limited("claude#SEP_KEY_A", Some(now() + 3600));
        assert!(limited("claude#SEP_KEY_A").is_some());
        assert!(
            limited("claude#SEP_KEY_B").is_none(),
            "another key was set aside"
        );
        clear_limited("claude#SEP_KEY_A");
    }

    #[test]
    fn only_the_clis_that_take_a_key_may_list_one() {
        let bot = AgentConfig::new("b".into(), "b".into(), vec!["grok".into()], None);
        for cli in KEY_CLIS {
            assert!(config_for(&bot, &keyed(cli, "K")).is_some(), "{cli}");
        }
        assert!(config_for(&bot, &keyed("gemini", "K")).is_none());
        assert!(config_for(&bot, &keyed("copilot", "K")).is_none());
        let mut typed = keyed("claude", "K");
        typed.cmd = "my-claude".into();
        assert!(
            config_for(&bot, &typed).is_none(),
            "a typed command never takes a key"
        );
    }

    #[test]
    fn a_keyed_ai_at_the_top_sets_a_new_bots_model_effort_and_key() {
        let list = [Candidate {
            model: "opus".into(),
            effort: "high".into(),
            ..keyed("claude", "K")
        }];
        assert_eq!(
            add_defaults(Some(AgentCli::Claude), None, None, &list),
            (Some("opus".into()), Some(Effort::High))
        );
        // Only a bot that is that AI starts on the key.
        assert_eq!(
            start_key(Some(AgentCli::Claude), Some("opus"), Some(Effort::High), &list).as_deref(),
            Some("K")
        );
        assert_eq!(start_key(Some(AgentCli::Claude), Some("sonnet"), Some(Effort::High), &list), None);
        assert_eq!(start_key(Some(AgentCli::Grok), Some("opus"), Some(Effort::High), &list), None);
        assert_eq!(start_key(None, Some("opus"), Some(Effort::High), &list), None);
        // The login at the top gives no key; a key lower down is not the default.
        assert_eq!(start_key(Some(AgentCli::Claude), None, None, &[pick("claude", "", "")]), None);
        let lower = [pick("grok", "", ""), keyed("claude", "K")];
        assert_eq!(start_key(Some(AgentCli::Claude), None, None, &lower), None);
    }

    #[test]
    fn a_bot_on_a_key_is_kept_apart_from_its_login_and_a_fallback_never_inherits_its_key() {
        let mut bot = AgentConfig::new("b".into(), "b".into(), vec!["claude".into()], None);
        assert_eq!(bot.own_slot(), "claude");
        bot.api_key = Some("  ".into());
        assert_eq!(bot.own_slot(), "claude", "a blank name is the login");
        bot.api_key = Some("TEAM_KEY".into());
        assert_eq!(bot.own_slot(), "claude#TEAM_KEY");
        // Another AI's copy of the bot has its own key, or none.
        let cfg = config_for(&bot, &pick("claude", "", "")).unwrap();
        assert_eq!(cfg.api_key, None);
        assert_eq!(cfg.own_slot(), "claude");
        let on_key = config_for(&bot, &keyed("claude", "OTHER")).unwrap();
        assert_eq!(on_key.api_key, None);
    }

    #[test]
    fn the_key_goes_to_the_clis_own_variable_and_only_when_the_bot_may_use_it() {
        crate::paths::testing::with_home("key-env", || {
            keep("KEY_ENV_TEST", "sk-test-value-1");
            let (var, value) = key_env(&keyed("claude", "KEY_ENV_TEST"), "bot-x").unwrap();
            assert_eq!(
                (var.as_str(), value.as_str()),
                ("ANTHROPIC_API_KEY", "sk-test-value-1")
            );
            assert_eq!(
                key_env(&keyed("codex", "KEY_ENV_TEST"), "bot-x").unwrap().0,
                "CODEX_API_KEY"
            );
            assert_eq!(
                key_env(&keyed("grok", "KEY_ENV_TEST"), "bot-x").unwrap().0,
                "XAI_API_KEY"
            );
            assert_eq!(
                key_env(&keyed("agy", "KEY_ENV_TEST"), "bot-x").unwrap().0,
                "GEMINI_API_KEY"
            );
            assert!(key_env(&keyed("claude", "NO_SUCH_KEY_TEST"), "bot-x").is_none());
            assert!(
                key_env(&keyed("claude", ""), "bot-x").is_none(),
                "a subscription has no key"
            );
        });
    }

    #[test]
    fn a_refused_key_stays_aside_until_its_secret_changes() {
        crate::paths::testing::with_home("key-reject", || {
            keep("KEY_REJECT_TEST", "sk-old");
            let slot = "claude#KEY_REJECT_TEST";
            assert_eq!(standing(slot), Standing::Ok);
            note_key_rejected(slot);
            assert!(limited(slot).is_some());
            assert_eq!(standing(slot), Standing::Rejected);
            // Waiting does not lift it: no retry timer.
            assert_eq!(standing(slot), Standing::Rejected);
            keep("KEY_REJECT_TEST", "sk-new");
            assert!(limited(slot).is_none());
            assert_eq!(standing(slot), Standing::Ok);
        });
    }

    #[test]
    fn a_balance_that_ran_out_on_a_key_is_tried_again_later_and_never_touches_the_login() {
        let _home = crate::paths::testing::temp_home("fallback");
        let slot = "codex#KEY_BALANCE_TEST";
        note_key_no_balance(slot);
        assert_eq!(standing(slot), Standing::NoBalance);
        let limit = limited(slot).unwrap();
        assert!(!limit.known);
        assert!(limit.until <= now() + RETRY_SECS);
        assert_eq!(standing("codex"), standing("codex"));
        assert!(limited("codex#OTHER_KEY_TEST").is_none());
        clear_limited(slot);
        assert_eq!(standing(slot), Standing::Ok);
    }

    #[test]
    fn tells_a_refused_key_from_a_limit_and_a_balance() {
        assert!(is_key_error("Invalid API key · Please run /login"));
        assert!(is_key_error(
            "401 Unauthorized: Incorrect API key provided: sk-***"
        ));
        assert!(is_key_error("authentication_error: invalid x-api-key"));
        assert!(!is_key_error("429 Too Many Requests: rate limit reached"));
        assert!(!is_key_error(
            "402 Payment Required: credit balance is too low"
        ));
        assert!(!is_key_error("exited with code 1"));
    }

    #[test]
    fn the_notes_name_the_key() {
        crate::paths::testing::with_home("key-note", || {
            assert_eq!(label("claude#K"), "Claude(API 키)");
            let note = key_refused_note("ko", "claude", "claude#K");
            assert!(
                note.contains("Claude API 키가 거부되어 Claude(API 키)를"),
                "{note}"
            );
            let note = ran_on_note(
                "ko",
                "claude",
                "claude#K",
                Limit {
                    until: 0,
                    known: false,
                },
            );
            assert!(note.contains("Claude(API 키)를 사용해"), "{note}");
        });
    }
}
