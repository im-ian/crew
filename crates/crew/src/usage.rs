//! How much of each CLI's plan is used, for the sidebar. Claude reports it on
//! every turn (`rate_limit_event`), so the daemon keeps the last one it saw.
//! Grok writes its weekly credits to its own log when it fetches them. That
//! line is often older than the last two megabytes, so the search walks back,
//! and a reading already seen is kept when the log has nothing newer, or when
//! the log was trimmed or removed. Codex
//! writes its windows to each session file, which are read as is. Antigravity
//! prints a report on `agy -p /usage`, which is run at most every few minutes.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const FIVE_HOURS: u32 = 5 * 60;
pub const DAY: u32 = 24 * 60;
pub const WEEK: u32 = 7 * DAY;

/// One limit window: how much of it is used, and when it starts over.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub used_percent: f64,
    /// Unix seconds.
    pub resets_at: Option<i64>,
    /// How long the window runs before it starts over, in minutes: 300 for
    /// five hours, 10080 for a week, 43200 for Codex's 30 days. The window
    /// is named for it. Unknown for a reading kept before Crew tracked it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
}

impl Window {
    fn new(used_percent: f64, resets_at: Option<i64>, minutes: u32) -> Self {
        Self {
            used_percent,
            resets_at,
            minutes: Some(minutes),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanUsage {
    pub cli: String,
    /// Each limit the plan has now, shortest first. A plan can drop one for a
    /// while, as some promotions drop the five-hour window.
    #[serde(default)]
    pub windows: Vec<Window>,
    /// Unix seconds when the numbers were read from the CLI.
    pub captured_at: Option<i64>,
    /// Separate pools within one plan, as Antigravity has per model family.
    /// `windows` then holds the fullest pool of each length.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<NamedWindow>,
    /// How a reading Crew kept before `windows` was written. Read once and
    /// folded into `windows` (`PlanUsage::upgrade`).
    #[serde(default, skip_serializing)]
    five_hour: Option<Window>,
    #[serde(default, skip_serializing)]
    weekly: Option<Window>,
}

impl PlanUsage {
    /// A reading with these windows, shortest first, or nothing without one.
    fn of(cli: &str, mut windows: Vec<Window>, captured_at: Option<i64>, groups: Vec<NamedWindow>) -> Option<Self> {
        if windows.is_empty() {
            return None;
        }
        windows.sort_by_key(|w| w.minutes.unwrap_or(u32::MAX));
        Some(Self {
            cli: cli.into(),
            windows,
            captured_at,
            groups,
            five_hour: None,
            weekly: None,
        })
    }

    /// The window that runs `minutes` long, if the plan has one.
    #[cfg(test)]
    fn window(&self, minutes: u32) -> Option<&Window> {
        self.windows.iter().find(|w| w.minutes == Some(minutes))
    }

    /// A reading saved in the old shape, with its five-hour and weekly fields,
    /// as one with `windows`.
    fn upgrade(mut self) -> Self {
        for (old, minutes) in [(self.five_hour.take(), FIVE_HOURS), (self.weekly.take(), WEEK)] {
            if let Some(mut w) = old {
                w.minutes.get_or_insert(minutes);
                self.windows.push(w);
            }
        }
        self.windows.sort_by_key(|w| w.minutes.unwrap_or(u32::MAX));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedWindow {
    pub name: String,
    pub window: Window,
}

/// The CLIs the sidebar asks about, each with what is known of its plan.
/// One with nothing known is left out.
pub fn snapshot(clis: &[String]) -> Vec<PlanUsage> {
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for cli in clis {
        let cli = cli.trim();
        if cli.is_empty() || seen.contains(&cli) {
            continue;
        }
        seen.push(cli);
        let usage = match cli {
            "claude" => claude_usage(),
            "grok" => grok_usage(),
            "codex" => codex_usage(),
            "agy" => agy_usage(),
            _ => None,
        };
        out.extend(usage);
    }
    out
}

fn claude_store() -> PathBuf {
    crate::paths::home_dir().join("plan-usage-claude.json")
}

/// When a plan reading shows a window used up that has not started over yet:
/// the latest such reset. Only what is cheap to read before a turn: Claude's
/// last event, Grok's kept reading, Codex's session files. Antigravity keeps
/// a pool per model family, so one full pool says nothing of this bot's.
pub fn full_until(cli: &str, now: i64) -> Option<i64> {
    let usage = match cli {
        "claude" => claude_usage(),
        "grok" => read_grok_kept().map(|k| k.usage),
        "codex" => codex_usage(),
        _ => None,
    }?;
    used_up_until(&usage, now)
}

fn used_up_until(usage: &PlanUsage, now: i64) -> Option<i64> {
    usage
        .windows
        .iter()
        .filter(|w| w.used_percent >= 100.0)
        .filter_map(|w| w.resets_at)
        .filter(|&t| t > now)
        .max()
}

/// A Claude stream line. A `rate_limit_event` replaces what was kept, and
/// one that turned the request away puts Claude aside until it resets.
pub fn note_claude_event(v: &Value) {
    if v.get("type").and_then(Value::as_str) != Some("rate_limit_event") {
        return;
    }
    if v.pointer("/rate_limit_info/status").and_then(Value::as_str) == Some("rejected") {
        let reset = v
            .pointer("/rate_limit_info/resetsAt")
            .and_then(Value::as_i64)
            .or_else(|| parse_claude_event(v, now()).and_then(|u| used_up_until(&u, now())));
        crate::fallback::note_limited("claude", reset);
    }
    let Some(usage) = parse_claude_event(v, now()) else {
        return;
    };
    let Ok(text) = serde_json::to_string(&usage) else {
        return;
    };
    let path = claude_store();
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, text).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
}

fn parse_claude_event(v: &Value, now: i64) -> Option<PlanUsage> {
    let windows = v.pointer("/rate_limit_info/unifiedWindows")?;
    let window = |key: &str, minutes: u32| {
        let w = windows.get(key)?;
        let used = w.get("utilization").and_then(Value::as_f64)?;
        Some(Window::new(used * 100.0, w.get("resetsAt").and_then(Value::as_i64), minutes))
    };
    let found = [window("five_hour", FIVE_HOURS), window("seven_day", WEEK)];
    PlanUsage::of("claude", found.into_iter().flatten().collect(), Some(now), Vec::new())
}

/// What Crew kept, or the status-line capture some setups write, whichever
/// was taken last.
fn claude_usage() -> Option<PlanUsage> {
    let kept = fs::read_to_string(claude_store())
        .ok()
        .and_then(|text| serde_json::from_str::<PlanUsage>(&text).ok())
        .map(PlanUsage::upgrade);
    let widget = claude_config_dir()
        .map(|dir| dir.join("token-widget").join("claude-rate-limits.json"))
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| parse_claude_widget(&v));
    match (kept, widget) {
        (Some(a), Some(b)) => Some(if b.captured_at > a.captured_at { b } else { a }),
        (a, b) => a.or(b),
    }
}

fn parse_claude_widget(v: &Value) -> Option<PlanUsage> {
    let limits = v.get("rate_limits")?;
    let window = |key: &str, minutes: u32| {
        let w = limits.get(key)?;
        Some(Window::new(
            w.get("used_percentage").and_then(Value::as_f64)?,
            w.get("resets_at").and_then(Value::as_f64).map(|s| s as i64),
            minutes,
        ))
    };
    let found = [window("five_hour", FIVE_HOURS), window("seven_day", WEEK)];
    let captured_at = v.get("captured_at").and_then(Value::as_f64).map(|s| s as i64);
    PlanUsage::of("claude", found.into_iter().flatten().collect(), captured_at, Vec::new())
}

fn claude_config_dir() -> Option<PathBuf> {
    env_dir("CLAUDE_CONFIG_DIR").or_else(|| user_home().map(|h| h.join(".claude")))
}

/// Grok logs its weekly credits when it fetches them. Headless runs often
/// never fetch, so the last line can sit far behind the end of the log.
fn grok_usage() -> Option<PlanUsage> {
    match out_of_balance_since(now()) {
        Some(since) => Some(used_up(grok_reading(), since)),
        None => grok_reading(),
    }
}

/// A turn Grok turned away because the account's balance ran out (a 402).
/// Grok's log has no line for that, and a headless run never fetches its
/// credits, so the reading it left can be days old and well under 100%.
fn out_of_balance_path() -> PathBuf {
    crate::paths::home_dir().join("plan-usage-grok-empty")
}

/// Shorter than the week the reading is for: a top-up is not seen by Crew, so
/// the mark lapses by itself if no grok turn comes to clear it.
const OUT_OF_BALANCE_TTL: i64 = 3 * 60 * 60;

/// The CLI turned a turn away for its balance: the usage button shows it used
/// up until it answers again. Only Grok's plan reading is blind to this.
pub fn note_out_of_balance(cli: &str) {
    if cli != "grok" {
        return;
    }
    let _ = crate::paths::ensure_home();
    let _ = fs::write(out_of_balance_path(), now().to_string());
}

/// It answered: the balance is back.
pub fn clear_out_of_balance(cli: &str) {
    if cli == "grok" {
        let _ = fs::remove_file(out_of_balance_path());
    }
}

/// When the balance was last found gone, if that is recent.
fn out_of_balance_since(now: i64) -> Option<i64> {
    let since: i64 = fs::read_to_string(out_of_balance_path()).ok()?.trim().parse().ok()?;
    (since <= now && now - since < OUT_OF_BALANCE_TTL).then_some(since)
}

/// The reading with every window used up and none with a reset time, since a
/// balance comes back when it is paid, not when a window starts over. A
/// reset time here would also keep the CLI aside past the top-up.
fn used_up(reading: Option<PlanUsage>, since: i64) -> PlanUsage {
    let mut usage = reading.unwrap_or_else(|| PlanUsage {
        cli: "grok".into(),
        windows: vec![Window::new(100.0, None, WEEK)],
        captured_at: None,
        groups: Vec::new(),
        five_hour: None,
        weekly: None,
    });
    for w in &mut usage.windows {
        w.used_percent = 100.0;
        w.resets_at = None;
    }
    usage.captured_at = Some(since);
    usage
}

fn grok_reading() -> Option<PlanUsage> {
    let root = env_dir("GROK_HOME").or_else(|| user_home().map(|h| h.join(".grok")))?;
    let path = root.join("logs").join("unified.jsonl");
    let kept = read_grok_kept();
    // A trimmed or deleted log has no newer fetch. The last reading stays,
    // so the sidebar does not drop Grok until the next one.
    let Some(len) = fs::metadata(&path).ok().map(|m| m.len()) else {
        return kept.map(|k| k.usage);
    };
    if let Some(text) = read_range(&path, len.saturating_sub(GROK_TAIL_BYTES), len) {
        if let Some(usage) = newest_billing(&text) {
            write_grok_kept(&usage, len);
            return Some(usage);
        }
    }
    // The tail is the only place a fetch can land while this process is
    // polling. A fetch during a long gap can sit further back.
    let stale_tail = kept
        .as_ref()
        .is_some_and(|k| len >= k.log_bytes && len - k.log_bytes <= GROK_TAIL_BYTES);
    if !stale_tail {
        if let Some(usage) = scan_grok_log(&path, len) {
            write_grok_kept(&usage, len);
            return Some(usage);
        }
    }
    let kept = kept?;
    if len != kept.log_bytes {
        write_grok_kept(&kept.usage, len);
    }
    Some(kept.usage)
}

/// What Crew last read, plus how far through the log that search went.
#[derive(Serialize, Deserialize)]
struct GrokKept {
    #[serde(flatten)]
    usage: PlanUsage,
    log_bytes: u64,
}

fn grok_store() -> PathBuf {
    crate::paths::home_dir().join("plan-usage-grok.json")
}

fn read_grok_kept() -> Option<GrokKept> {
    let text = fs::read_to_string(grok_store()).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_grok_kept(usage: &PlanUsage, log_bytes: u64) {
    let Ok(text) = serde_json::to_string(&GrokKept {
        usage: usage.clone(),
        log_bytes,
    }) else {
        return;
    };
    let path = grok_store();
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, text).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
}

fn newest_billing(text: &str) -> Option<PlanUsage> {
    text.lines()
        .rev()
        .filter(|line| line.contains(GROK_BILLING))
        .find_map(|line| parse_grok_line(&serde_json::from_str(line).ok()?))
}

/// Newest credits line in the last `GROK_SCAN_MAX` bytes. Chunks overlap so a
/// line that crosses a boundary is still whole in the next chunk.
fn scan_grok_log(path: &Path, len: u64) -> Option<PlanUsage> {
    let mut end = len;
    let mut covered = 0u64;
    while end > 0 && covered < GROK_SCAN_MAX {
        let start = end.saturating_sub(GROK_TAIL_BYTES);
        let from = if end == len {
            start
        } else {
            start.saturating_sub(GROK_OVERLAP)
        };
        let text = read_range(path, from, end)?;
        if let Some(usage) = newest_billing(&text) {
            return Some(usage);
        }
        covered += end - start;
        if start == 0 {
            break;
        }
        end = start;
    }
    None
}

const GROK_BILLING: &str = "billing: fetched credits config";
/// First look is the tail. A fetch during normal use lands here.
const GROK_TAIL_BYTES: u64 = 2 * 1024 * 1024;
/// How far back a cold read walks when the tail has no fetch.
const GROK_SCAN_MAX: u64 = 32 * 1024 * 1024;
/// A credits line is under a kilobyte. This covers one split across a chunk.
const GROK_OVERLAP: u64 = 8 * 1024;

fn parse_grok_line(v: &Value) -> Option<PlanUsage> {
    let config = v.pointer("/ctx/config")?;
    let used = config.get("creditUsagePercent").and_then(Value::as_f64)?;
    let period = config.get("currentPeriod");
    let at = |key: &str| period.and_then(|p| p.get(key)).and_then(Value::as_str).and_then(parse_utc);
    let end = at("end").or_else(|| {
        config
            .get("billingPeriodEnd")
            .and_then(Value::as_str)
            .and_then(parse_utc)
    });
    // The period's own start and end give its length; the type names it
    // when they do not. A weekly period is what Grok has used so far.
    let minutes = match (at("start"), end) {
        (Some(start), Some(end)) if end > start => round_minutes(((end - start) / 60) as u32),
        _ => match period.and_then(|p| p.get("type")).and_then(Value::as_str) {
            Some("USAGE_PERIOD_TYPE_DAILY") => DAY,
            Some("USAGE_PERIOD_TYPE_MONTHLY") => 30 * DAY,
            _ => WEEK,
        },
    };
    let captured_at = v.get("ts").and_then(Value::as_str).and_then(parse_utc);
    PlanUsage::of("grok", vec![Window::new(used, end, minutes)], captured_at, Vec::new())
}

/// Codex writes its windows into each session's `token_count` events. The
/// newest session that has them is the latest reading.
fn codex_usage() -> Option<PlanUsage> {
    let root = codex_home()?;
    let mut files = Vec::new();
    collect_jsonl(&root.join("sessions"), 4, &mut files);
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.into_iter().take(CODEX_FILES).find_map(|(_, path)| {
        let text = read_tail(&path, CODEX_TAIL_BYTES)?;
        text.lines()
            .rev()
            .filter(|line| line.contains("\"rate_limits\""))
            .find_map(|line| parse_codex_line(&serde_json::from_str(line).ok()?))
    })
}

/// Sessions without a reading (an API key, an old CLI) are skipped, but only so far back.
const CODEX_FILES: usize = 40;
const CODEX_TAIL_BYTES: u64 = 1024 * 1024;

/// `sessions/YYYY/MM/DD/*.jsonl`, with each file's modified time.
fn collect_jsonl(dir: &Path, depth: u32, out: &mut Vec<(std::time::SystemTime, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() && depth > 0 {
            collect_jsonl(&path, depth - 1, out);
        } else if meta.is_file() && path.extension().is_some_and(|e| e == "jsonl") {
            if let Ok(modified) = meta.modified() {
                out.push((modified, path));
            }
        }
    }
}

fn parse_codex_line(v: &Value) -> Option<PlanUsage> {
    let limits = v.pointer("/payload/rate_limits")?;
    let captured_at = v.get("timestamp").and_then(Value::as_str).and_then(parse_utc);
    // Each window says how long it is. Without that, `primary` has been the
    // five-hour one and `secondary` the weekly one.
    let mut windows = Vec::new();
    for (key, minutes_by_default) in [("primary", FIVE_HOURS), ("secondary", WEEK)] {
        let Some(w) = limits.get(key).filter(|w| w.is_object()) else {
            continue;
        };
        let Some(used) = w.get("used_percent").and_then(Value::as_f64) else {
            continue;
        };
        let resets_at = w
            .get("resets_at")
            .or_else(|| w.get("reset_at"))
            .and_then(Value::as_f64)
            .map(|s| s as i64);
        let minutes = w
            .get("window_minutes")
            .and_then(Value::as_f64)
            .filter(|m| *m > 0.0)
            .map_or(minutes_by_default, |m| m as u32);
        windows.push(Window::new(used, resets_at, minutes));
    }
    PlanUsage::of("codex", windows, captured_at, Vec::new())
}

/// A period read off two clock times, to the nearest whole hour, so a week
/// that ran a few seconds long is still a week.
fn round_minutes(minutes: u32) -> u32 {
    ((minutes + 30) / 60 * 60).max(60)
}

fn agy_store() -> PathBuf {
    crate::paths::home_dir().join("plan-usage-agy.json")
}

/// Running `agy` starts its servers, so a reading this fresh is reused.
const AGY_FRESH_SECS: i64 = 5 * 60;
const AGY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

fn agy_usage() -> Option<PlanUsage> {
    let kept = fs::read_to_string(agy_store())
        .ok()
        .and_then(|text| serde_json::from_str::<PlanUsage>(&text).ok())
        .map(PlanUsage::upgrade);
    if let Some(k) = &kept {
        if k.captured_at.is_some_and(|at| now() - at < AGY_FRESH_SECS) {
            return kept;
        }
    }
    match run_agy_usage().and_then(|v| parse_agy_report(&v, now())) {
        Some(fresh) => {
            if let Ok(text) = serde_json::to_string(&fresh) {
                let tmp = agy_store().with_extension("json.tmp");
                if fs::write(&tmp, text).is_ok() {
                    let _ = fs::rename(&tmp, agy_store());
                }
            }
            Some(fresh)
        }
        None => kept,
    }
}

/// `agy -p /usage` reports the plan without a model prompt. It runs in a
/// throwaway folder, never updates itself, and cannot open a browser to sign in.
fn run_agy_usage() -> Option<Value> {
    use std::process::{Command, Stdio};
    let dir = std::env::temp_dir().join(format!("crew-agy-usage-{}", std::process::id()));
    fs::create_dir_all(&dir).ok()?;
    let mut child = Command::new(crate::paths::resolve_program("agy"))
        .args(["--output-format", "json", "-p", "/usage"])
        .current_dir(&dir)
        .env("PATH", crate::paths::enriched_path())
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true")
        .env("BROWSER", "/usr/bin/false")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = stdout.read_to_string(&mut buf);
        buf
    });
    let deadline = std::time::Instant::now() + AGY_TIMEOUT;
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(100))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let out = reader.join().unwrap_or_default();
    let _ = fs::remove_dir_all(&dir);
    if !ok {
        return None;
    }
    serde_json::from_str(out.trim()).ok()
}

fn parse_agy_report(v: &Value, now: i64) -> Option<PlanUsage> {
    if v.get("status").and_then(Value::as_str) != Some("SUCCESS") {
        return None;
    }
    let mut groups = Vec::new();
    for group in v.pointer("/command/data/groups")?.as_array()? {
        let name = group.get("name").and_then(Value::as_str).unwrap_or("");
        for bucket in group
            .get("buckets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(minutes) = bucket.get("window").and_then(Value::as_str).and_then(agy_window) else {
                continue;
            };
            let Some(left) = bucket.get("remaining_fraction").and_then(Value::as_f64) else {
                continue;
            };
            groups.push(NamedWindow {
                name: name.to_string(),
                window: Window::new(
                    ((1.0 - left) * 100.0).clamp(0.0, 100.0),
                    bucket.get("reset_time").and_then(Value::as_str).and_then(parse_utc),
                    minutes,
                ),
            });
        }
    }
    // Each length shows its fullest pool; the details list every pool.
    let mut windows: Vec<Window> = Vec::new();
    for g in &groups {
        match windows.iter_mut().find(|w| w.minutes == g.window.minutes) {
            Some(w) if w.used_percent >= g.window.used_percent => {}
            Some(w) => *w = g.window.clone(),
            None => windows.push(g.window.clone()),
        }
    }
    PlanUsage::of("agy", windows, Some(now), groups)
}

/// How long an Antigravity bucket's window is, from its name.
fn agy_window(name: &str) -> Option<u32> {
    match name {
        "five_hour" | "5h" | "hourly_5" => Some(FIVE_HOURS),
        "daily" | "day" => Some(DAY),
        "weekly" | "week" => Some(WEEK),
        "monthly" | "month" => Some(30 * DAY),
        _ => None,
    }
}

fn read_tail(path: &Path, max: u64) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(max))).ok()?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Bytes in `[start, end)`. A start in the middle of a line leaves that line short.
fn read_range(path: &Path, start: u64, end: u64) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let end = end.min(len);
    if start >= end {
        return Some(String::new());
    }
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = vec![0u8; (end - start) as usize];
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(_) => return None,
        }
    }
    buf.truncate(filled);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// `2026-11-02T00:33:32.018044+00:00` or `…Z`, to Unix seconds. Only UTC
/// offsets of whole hours and minutes are read, which is all these logs write.
fn parse_utc(s: &str) -> Option<i64> {
    let s = s.trim();
    let (date, rest) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>());
    let (y, m, day) = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
    let (clock, offset) = match rest.find(['Z', '+', '-']) {
        Some(at) => rest.split_at(at),
        None => (rest, "Z"),
    };
    let mut c = clock.split(':');
    let h = c.next()?.parse::<i64>().ok()?;
    let mi = c.next()?.parse::<i64>().ok()?;
    let sec = c
        .next()
        .unwrap_or("0")
        .split('.')
        .next()?
        .parse::<i64>()
        .ok()?;
    let off = match offset.chars().next() {
        Some('+') | Some('-') => {
            let sign = if offset.starts_with('-') { -1 } else { 1 };
            let mut o = offset[1..].split(':');
            let oh = o.next()?.parse::<i64>().ok()?;
            let om = o.next().unwrap_or("0").parse::<i64>().ok()?;
            sign * (oh * 3600 + om * 60)
        }
        _ => 0,
    };
    Some(days_from_civil(y, m, day) * 86_400 + h * 3600 + mi * 60 + sec - off)
}

/// Days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Where codex keeps its sessions: `CODEX_HOME`, else `~/.codex`.
pub(crate) fn codex_home() -> Option<PathBuf> {
    env_dir("CODEX_HOME").or_else(|| user_home().map(|h| h.join(".codex")))
}

fn env_dir(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn user_home() -> Option<PathBuf> {
    env_dir("HOME")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A reading kept before windows carried their length still shows.
    #[test]
    fn a_reading_in_the_old_shape_reads_as_windows() {
        let old = r#"{"cli":"claude","fiveHour":{"usedPercent":12.0,"resetsAt":5},"weekly":{"usedPercent":40.0,"resetsAt":9},"capturedAt":3}"#;
        let u = serde_json::from_str::<PlanUsage>(old).unwrap().upgrade();
        assert_eq!(u.window(FIVE_HOURS).unwrap().used_percent, 12.0);
        assert_eq!(u.window(WEEK).unwrap().used_percent, 40.0);
        let saved = serde_json::to_string(&u).unwrap();
        assert!(!saved.contains("fiveHour") && saved.contains("\"minutes\":300"), "{saved}");
    }

    /// Codex says how long each window is; a day or two weeks keep their own length.
    #[test]
    fn a_codex_window_of_any_length_keeps_it() {
        let v = json!({"payload": {"rate_limits": {
            "primary": {"used_percent": 3.0, "window_minutes": 1440},
            "secondary": {"used_percent": 20.0, "window_minutes": 20160}}}});
        let u = parse_codex_line(&v).unwrap();
        assert_eq!(u.window(DAY).unwrap().used_percent, 3.0);
        assert_eq!(u.window(14 * DAY).unwrap().used_percent, 20.0);
    }

    #[test]
    fn a_claude_event_keeps_both_windows() {
        let v = json!({"type": "rate_limit_event", "rate_limit_info": {"unifiedWindows": {
            "five_hour": {"utilization": 0.37, "resetsAt": 1793598600},
            "seven_day": {"utilization": 0.3, "resetsAt": 1793840400}}}});
        let u = parse_claude_event(&v, 100).unwrap();
        assert_eq!(u.window(FIVE_HOURS).unwrap().resets_at, Some(1793598600));
        assert!((u.window(WEEK).unwrap().used_percent - 30.0).abs() < 1e-9);
        assert_eq!(u.captured_at, Some(100));
    }

    /// Some promotions lift the five-hour cap; the event then has no such window.
    #[test]
    fn a_claude_event_without_five_hours_has_none() {
        let v = json!({"type": "rate_limit_event", "rate_limit_info": {"unifiedWindows": {
            "seven_day": {"utilization": 0.92, "resetsAt": 1793235600}}}});
        let u = parse_claude_event(&v, 1).unwrap();
        assert!(u.window(FIVE_HOURS).is_none());
        assert!(u.window(WEEK).is_some());
    }

    #[test]
    fn the_claude_status_line_capture_reads_the_same_way() {
        let v = json!({"captured_at": 1793182801.3, "rate_limits": {
            "seven_day": {"used_percentage": 92.0, "resets_at": 1793235600.0}}});
        let u = parse_claude_widget(&v).unwrap();
        assert!(u.window(FIVE_HOURS).is_none());
        assert_eq!(u.window(WEEK).unwrap().resets_at, Some(1793235600));
        assert_eq!(u.captured_at, Some(1793182801));
    }

    /// Grok's reading is days old and shows 23%; the balance ran out since.
    #[test]
    fn an_empty_grok_balance_shows_every_window_used_up_without_a_reset() {
        let old = PlanUsage::of("grok", vec![Window::new(23.0, Some(1795394012), WEEK)], Some(100), Vec::new());
        let u = used_up(old, 5000);
        assert_eq!(u.windows.len(), 1);
        assert_eq!(u.windows[0].used_percent, 100.0);
        assert_eq!(u.windows[0].resets_at, None, "a top-up, not a reset, ends it");
        assert_eq!(u.windows[0].minutes, Some(WEEK));
        assert_eq!(u.captured_at, Some(5000));
        // With no reading at all there is still a window to show.
        let none = used_up(None, 5000);
        assert_eq!((none.cli.as_str(), none.windows[0].used_percent), ("grok", 100.0));
        // And it keeps no CLI aside by a reset time.
        assert_eq!(used_up_until(&u, 0), None);
    }

    #[test]
    fn the_empty_mark_is_kept_until_grok_answers_or_hours_pass() {
        crate::paths::testing::with_home("usage-empty", || {
            assert_eq!(out_of_balance_since(now()), None);
            note_out_of_balance("claude");
            assert_eq!(out_of_balance_since(now()), None, "only Grok's reading is blind to it");
            note_out_of_balance("grok");
            let at = out_of_balance_since(now()).expect("marked");
            assert_eq!(out_of_balance_since(at + OUT_OF_BALANCE_TTL - 1), Some(at));
            assert_eq!(out_of_balance_since(at + OUT_OF_BALANCE_TTL), None);
            clear_out_of_balance("grok");
            assert_eq!(out_of_balance_since(now()), None);
        });
    }

    #[test]
    fn a_grok_credits_line_is_the_weekly_window() {
        let v = json!({"ts": "2026-10-29T03:18:22.175Z", "msg": "billing: fetched credits config",
            "ctx": {"config": {"creditUsagePercent": 99.0, "currentPeriod": {
                "type": "USAGE_PERIOD_TYPE_WEEKLY", "end": "2026-11-02T00:33:32.018044+00:00"}}}});
        let u = parse_grok_line(&v).unwrap();
        assert!(u.window(FIVE_HOURS).is_none());
        let w = u.window(WEEK).unwrap();
        assert_eq!(w.used_percent, 99.0);
        assert_eq!(w.resets_at, Some(1793579612));
        assert_eq!(u.captured_at, Some(1793243902));
    }

    /// A period other than a week is named for its length, not dropped.
    #[test]
    fn a_grok_period_is_as_long_as_it_runs() {
        let v = json!({"ctx": {"config": {"creditUsagePercent": 5.0,
            "currentPeriod": {"type": "USAGE_PERIOD_TYPE_MONTHLY"}}}});
        assert_eq!(parse_grok_line(&v).unwrap().windows[0].minutes, Some(30 * DAY));
        let v = json!({"ctx": {"config": {"creditUsagePercent": 5.0, "currentPeriod": {
            "type": "USAGE_PERIOD_TYPE_WEEKLY",
            "start": "2026-11-09T00:33:32.018044+00:00", "end": "2026-11-16T00:33:32.018044+00:00"}}}});
        assert_eq!(parse_grok_line(&v).unwrap().windows[0].minutes, Some(WEEK));
        let v = json!({"ctx": {"config": {"creditUsagePercent": 5.0, "currentPeriod": {
            "start": "2026-11-01T00:00:00Z", "end": "2026-11-15T00:00:00Z"}}}});
        assert_eq!(parse_grok_line(&v).unwrap().windows[0].minutes, Some(14 * DAY));
    }

    fn grok_credits_line(percent: f64) -> String {
        format!(
            r#"{{"ts":"2026-10-29T03:18:22.175Z","msg":"billing: fetched credits config","ctx":{{"config":{{"creditUsagePercent":{percent},"currentPeriod":{{"type":"USAGE_PERIOD_TYPE_WEEKLY","end":"2026-11-09T00:33:32Z"}}}}}}}}"#
        )
    }

    fn write_log(dir: &Path, body: &[u8]) {
        let path = dir.join("logs").join("unified.jsonl");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }

    /// The credits line is older than the two-megabyte tail, which is how a
    /// headless run looks after the last fetch.
    #[test]
    fn a_grok_credits_line_behind_the_tail_is_still_read() {
        crate::paths::testing::with_home("grok-behind", || {
            let root = crate::paths::home_dir().join("grok");
            let mut body = grok_credits_line(42.0).into_bytes();
            body.push(b'\n');
            body.extend(std::iter::repeat(b'x').take((GROK_TAIL_BYTES + 64) as usize));
            write_log(&root, &body);
            std::env::set_var("GROK_HOME", &root);
            let used = grok_usage().unwrap().window(WEEK).unwrap().used_percent;
            std::env::remove_var("GROK_HOME");
            assert_eq!(used, 42.0);
        });
    }

    /// Once seen, the reading stays after the line has left the log. A newer
    /// fetch that is itself behind the tail replaces it.
    #[test]
    fn a_seen_grok_reading_is_kept_and_a_later_one_replaces_it() {
        crate::paths::testing::with_home("grok-kept", || {
            let root = crate::paths::home_dir().join("grok");
            let mut body = grok_credits_line(42.0).into_bytes();
            body.push(b'\n');
            body.extend(std::iter::repeat(b'x').take((GROK_TAIL_BYTES + 64) as usize));
            write_log(&root, &body);
            std::env::set_var("GROK_HOME", &root);
            assert_eq!(grok_usage().unwrap().window(WEEK).unwrap().used_percent, 42.0);

            // The fetch line is gone, and the new bytes are still inside one tail.
            write_log(
                &root,
                &vec![b'y'; (body.len() + 100).max((GROK_TAIL_BYTES + 32) as usize)],
            );
            assert_eq!(grok_usage().unwrap().window(WEEK).unwrap().used_percent, 42.0);

            let gap = vec![b'\n'; (GROK_TAIL_BYTES + 128) as usize];
            let mut next = gap.clone();
            next.extend(grok_credits_line(7.0).into_bytes());
            next.push(b'\n');
            next.extend(gap);
            // Larger than the kept watermark by more than one tail, with the
            // new fetch before that tail.
            let watermark = fs::metadata(root.join("logs").join("unified.jsonl"))
                .unwrap()
                .len();
            if (next.len() as u64) < watermark + GROK_TAIL_BYTES + 1 {
                next.extend(
                    std::iter::repeat(b'\n')
                        .take((watermark + GROK_TAIL_BYTES + 1 - next.len() as u64) as usize),
                );
            }
            write_log(&root, &next);
            let used = grok_usage().unwrap().window(WEEK).unwrap().used_percent;
            std::env::remove_var("GROK_HOME");
            assert_eq!(used, 7.0);
        });
    }

    /// Grok trims `unified.jsonl`. The line is gone and the file is shorter
    /// than the last search, which used to drop the row until a later fetch.
    #[test]
    fn a_seen_grok_reading_stays_when_the_log_shrinks_or_goes() {
        crate::paths::testing::with_home("grok-shrink", || {
            let root = crate::paths::home_dir().join("grok");
            let mut body = grok_credits_line(36.0).into_bytes();
            body.push(b'\n');
            write_log(&root, &body);
            std::env::set_var("GROK_HOME", &root);
            assert_eq!(grok_usage().unwrap().window(WEEK).unwrap().used_percent, 36.0);

            write_log(&root, b"no credits here\n");
            assert_eq!(grok_usage().unwrap().window(WEEK).unwrap().used_percent, 36.0);

            fs::remove_file(root.join("logs").join("unified.jsonl")).unwrap();
            let used = grok_usage().unwrap().window(WEEK).unwrap().used_percent;
            std::env::remove_var("GROK_HOME");
            assert_eq!(used, 36.0);
        });
    }

    #[test]
    fn a_codex_reading_maps_windows_by_their_length() {
        let v = json!({"timestamp": "2026-08-19T09:18:07.531Z", "payload": {"type": "token_count",
            "rate_limits": {"primary": {"used_percent": 43.0, "window_minutes": 10080, "resets_at": 1787612904},
                "secondary": null}}});
        let u = parse_codex_line(&v).unwrap();
        assert!(u.window(FIVE_HOURS).is_none());
        assert_eq!(u.window(WEEK).unwrap().resets_at, Some(1787612904));
        let both = json!({"payload": {"rate_limits": {
            "primary": {"used_percent": 12.0, "window_minutes": 300},
            "secondary": {"used_percent": 64.0, "window_minutes": 10080}}}});
        let u = parse_codex_line(&both).unwrap();
        assert_eq!(u.window(FIVE_HOURS).unwrap().used_percent, 12.0);
        assert_eq!(u.window(WEEK).unwrap().used_percent, 64.0);
        // The `go` plan, as codex-cli 0.167 writes it: one 30-day window as `primary`.
        let go = json!({"payload": {"rate_limits": {"limit_id": "codex", "plan_type": "go",
            "primary": {"used_percent": 41.0, "window_minutes": 43200, "resets_at": 1797038573},
            "secondary": null}}});
        let u = parse_codex_line(&go).unwrap();
        assert!(u.windows.len() == 1);
        assert_eq!(u.window(30 * DAY).unwrap().used_percent, 41.0);
    }

    #[test]
    fn an_agy_report_keeps_each_model_pool_and_shows_the_fullest() {
        let v = json!({"status": "SUCCESS", "command": {"name": "usage", "data": {"groups": [
            {"name": "Gemini Models", "buckets": [{"window": "weekly", "remaining_fraction": 0.75,
                "reset_time": "2026-11-05T06:09:27Z"}]},
            {"name": "Claude and GPT models", "buckets": [{"window": "weekly", "remaining_fraction": 1}]}]}}});
        let u = parse_agy_report(&v, 7).unwrap();
        assert_eq!(u.groups.len(), 2);
        assert_eq!(u.groups[0].name, "Gemini Models");
        assert_eq!(u.window(WEEK).unwrap().used_percent, 25.0);
        assert!(u.window(FIVE_HOURS).is_none());
        assert!(parse_agy_report(&json!({"status": "ERROR"}), 7).is_none());
    }

    #[test]
    fn utc_times_read_with_and_without_an_offset() {
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_utc("2026-11-02T09:33:32+09:00"),
            parse_utc("2026-11-02T00:33:32Z")
        );
    }

    #[test]
    fn a_cli_asked_twice_or_unknown_is_left_out() {
        crate::paths::testing::with_home("usage-snap", || {
            std::env::set_var("GROK_HOME", crate::paths::home_dir().join("no-grok"));
            let out = snapshot(&["gemini".into(), "grok".into(), "grok".into()]);
            std::env::remove_var("GROK_HOME");
            assert!(out.is_empty(), "{out:?}");
        });
    }

    #[test]
    fn a_used_up_window_holds_until_its_reset() {
        let v = json!({"type": "rate_limit_event", "rate_limit_info": {"unifiedWindows": {
            "five_hour": {"utilization": 1.0, "resetsAt": 5000},
            "seven_day": {"utilization": 0.5, "resetsAt": 9000}}}});
        let u = parse_claude_event(&v, 100).unwrap();
        assert_eq!(used_up_until(&u, 100), Some(5000));
        assert_eq!(used_up_until(&u, 6000), None);
    }
}
