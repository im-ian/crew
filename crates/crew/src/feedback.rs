//! What the user thought of a bot's replies: a thumbs up or down on a reply,
//! with an optional reason on a down. Kept per bot in `feedback.json` in the
//! Crew home, so the window and a paired phone see the same marks. The raw
//! marks stay here; only the short lessons drawn from them reach the bot.
//!
//! A new mark waits a moment, then the daemon makes one line of it with a call
//! of its own (`feedback_summary`), and `settle` keeps what the bot reads short.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::paths;

/// Most marks a bot keeps. Past this the oldest goes: they are history, and
/// the lessons already hold what they taught.
pub const MAX_ITEMS: usize = 500;
/// Longest reason, in characters: one line.
pub const REASON_MAX: usize = 80;
/// Longest quote of the reply kept beside a mark, in characters.
const QUOTE_MAX: usize = 160;
/// Longest message id; ids are short, this only bounds what a caller sends.
const ID_MAX: usize = 200;
/// Most lines a bot reads.
pub const LINES_MAX: usize = 8;
/// Longest lesson line, in characters.
pub const LINE_MAX: usize = 80;
/// Most lines the user can pin.
pub const PINNED_MAX: usize = 3;
/// A line from thumbs up is read once this many marks stand behind it.
const KEEP_AFTER: u32 = 3;
/// A line's weight halves over this many days without a new mark.
const HALF_LIFE_DAYS: f64 = 30.0;
/// How alike two lines read before one is folded into the other (0..1).
const ALIKE: f64 = 0.6;
/// Most pushed-out lines kept to be put back.
const DROPPED_MAX: usize = 50;
/// How long a new or changed mark waits before a call is made for it, so a
/// reason typed after it and marks left in a row go together.
pub const WAIT_MS: i64 = 60_000;
/// Calls that may fail for a mark before it is given up on.
pub const TRIES: u8 = 3;
/// The wait after the first and the second failed call.
const BACKOFF_MS: [i64; 2] = [5 * 60_000, 60 * 60_000];
/// The wait when no AI could take a call and none says when it will.
pub const BLOCKED_AGAIN_MS: i64 = 6 * 3_600_000;
/// How long a mark is waited on while no AI can take a call for it.
pub const BLOCKED_MAX_MS: i64 = 7 * 86_400_000;
/// Most marks in one call.
pub const CALL_MARKS: usize = 5;
/// Most lines shown with them, to say one of them already says it.
pub const CALL_LINES: usize = 20;
/// Heads the block the bot reads.
pub const HEADING: &str = "# Feedback lessons";

static LOCK: Mutex<()> = Mutex::new(());

/// One mark on one reply.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Mark {
    /// The reply's message id.
    pub id: String,
    /// Thumbs up (true) or down (false).
    pub up: bool,
    /// Why, for a down: the picked reasons and the typed line, as one line.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// The start of the reply, so the list reads without the chat.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quote: String,
    /// When it was left, in milliseconds.
    pub ts: i64,
    /// The lesson it went into, once one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lesson: Option<String>,
    /// No more calls are made for it: it gave a line or nothing, was given
    /// up on, or was put to the bot itself by an earlier Crew.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked: bool,
    /// When it was left, turned over or given another reason, in milliseconds.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub changed: i64,
    /// Calls for it that failed.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tries: u8,
    /// No call before this, in milliseconds.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub retry: i64,
    /// When no AI could first take a call for it, in milliseconds.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub blocked: i64,
    /// The reply is not in this bot's chat, as on a copy made without the
    /// chat, so there is nothing to go to.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
}

impl Mark {
    /// Still to be made into a line.
    fn waiting(&self) -> bool {
        !self.asked && self.lesson.is_none()
    }

    /// Whether this is still what a call was made for.
    fn same_as(&self, was: &Mark) -> bool {
        self.id == was.id
            && self.waiting()
            && self.up == was.up
            && self.reason == was.reason
            && self.changed == was.changed
    }
}

fn is_zero<T: Default + PartialEq>(n: &T) -> bool {
    *n == T::default()
}

/// A bot's marks, newest last, and the lessons drawn from them.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct BotFeedback {
    #[serde(default)]
    pub marks: Vec<Mark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lessons: Vec<Lesson>,
}

/// A line the bot reads: one thing to keep doing or to avoid.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Lesson {
    pub id: String,
    /// Keep doing it (true) or avoid it (false).
    pub keep: bool,
    pub text: String,
    /// How many marks it stands for.
    pub count: u32,
    /// The newest of those marks, in milliseconds.
    pub last: i64,
    /// Pinned by the user: never merged or dropped on its own.
    #[serde(default)]
    pub pinned: bool,
    /// Written or changed by the user: never dropped on its own.
    #[serde(default)]
    pub own: bool,
    /// Pushed out to stay within the limit: kept to be put back, not read by the bot.
    #[serde(default)]
    pub dropped: bool,
}

impl Lesson {
    /// Whether the bot reads it. A line from thumbs up waits for more of
    /// them, unless the user wrote or pinned it.
    fn active(&self) -> bool {
        !self.dropped && (self.held() || !self.keep || self.count >= KEEP_AFTER)
    }

    /// The user's say keeps it in: never merged or dropped on its own.
    fn held(&self) -> bool {
        self.own || self.pinned
    }

    /// How much it still counts: recent and often, a thumbs down twice.
    fn score(&self, now: i64) -> f64 {
        let days = (now - self.last).max(0) as f64 / 86_400_000.0;
        let side = if self.keep { 1.0 } else { 2.0 };
        f64::from(self.count) * 0.5f64.powf(days / HALF_LIFE_DAYS) * side
    }
}

impl BotFeedback {
    fn line(&mut self, id: &str) -> Result<&mut Lesson, String> {
        self.lessons
            .iter_mut()
            .find(|l| l.id == id)
            .ok_or_else(|| format!("no lesson {id}"))
    }

    fn next_id(&self) -> String {
        let last = self.lessons.iter().filter_map(|l| l.id.strip_prefix('L')?.parse::<u64>().ok()).max();
        format!("L{}", last.unwrap_or(0) + 1)
    }

    /// The lines the user keeps in, other than `id`, leave no room for it.
    fn full_without(&self, id: &str) -> bool {
        self.lessons.iter().filter(|l| l.id != id && !l.dropped && l.held()).count() >= LINES_MAX
    }

    /// A mark taken back or turned over no longer stands behind its line.
    fn unlink(&mut self, lesson: Option<String>) {
        let Some(id) = lesson else {
            return;
        };
        if let Some(at) = self.lessons.iter().position(|l| l.id == id) {
            let line = &mut self.lessons[at];
            line.count = line.count.saturating_sub(1);
            if line.count == 0 && !line.held() && !line.dropped {
                self.lessons.remove(at);
            }
        }
    }

    /// Brings the lines the bot reads back within `LINES_MAX`: the weakest is
    /// folded into one that says nearly the same, or else pushed out. The
    /// user's lines stay, and so does `spare`.
    fn settle(&mut self, now: i64, spare: Option<&str>) {
        loop {
            let active: Vec<usize> = (0..self.lessons.len()).filter(|&i| self.lessons[i].active()).collect();
            if active.len() <= LINES_MAX {
                break;
            }
            let mut loose: Vec<usize> = active.into_iter().filter(|&i| !self.lessons[i].held()).collect();
            loose.sort_by(|&a, &b| self.lessons[a].score(now).total_cmp(&self.lessons[b].score(now)));
            let spared = |i: usize| spare == Some(self.lessons[i].id.as_str());
            let fold = loose.iter().copied().filter(|&v| !spared(v)).find_map(|v| {
                loose
                    .iter()
                    .copied()
                    .filter(|&o| o != v && self.lessons[o].keep == self.lessons[v].keep)
                    .map(|o| (o, alike(&self.lessons[v].text, &self.lessons[o].text)))
                    .filter(|(_, how)| *how >= ALIKE)
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(o, _)| (v, o))
            });
            if let Some((from, into)) = fold {
                let gone = self.lessons[from].clone();
                let kept = &mut self.lessons[into];
                kept.count = kept.count.saturating_add(gone.count);
                kept.last = kept.last.max(gone.last);
                let kept = kept.id.clone();
                for mark in self.marks.iter_mut().filter(|m| m.lesson.as_deref() == Some(gone.id.as_str())) {
                    mark.lesson = Some(kept.clone());
                }
                self.lessons.remove(from);
            } else if let Some(&out) = loose.iter().find(|&&i| !spared(i)) {
                self.lessons[out].dropped = true;
            } else {
                break;
            }
        }
        let mut out: Vec<(i64, String)> =
            self.lessons.iter().filter(|l| l.dropped).map(|l| (l.last, l.id.clone())).collect();
        if out.len() > DROPPED_MAX {
            out.sort();
            let gone: Vec<String> = out.drain(..out.len() - DROPPED_MAX).map(|(_, id)| id).collect();
            self.lessons.retain(|l| !gone.contains(&l.id));
        }
    }

    /// The lines the bot reads, pinned first, then by weight.
    fn read_lines(&self, now: i64) -> Vec<&Lesson> {
        let mut lines: Vec<&Lesson> = self.lessons.iter().filter(|l| l.active()).collect();
        lines.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.score(now).total_cmp(&a.score(now))));
        lines
    }

    fn is_empty(&self) -> bool {
        self.marks.is_empty() && self.lessons.is_empty()
    }
}

type All = BTreeMap<String, BotFeedback>;

fn path() -> PathBuf {
    paths::home_dir().join("feedback.json")
}

fn read() -> All {
    fs::read_to_string(path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// The file as a change to it starts from. One that cannot be read is an
/// error, not an empty file: the change would write it over, and every
/// other bot's marks and lessons would go.
fn read_for_write() -> Result<All, String> {
    let raw = match fs::read_to_string(path()) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(All::new()),
        Err(e) => return Err(format!("read feedback: {e}")),
    };
    if raw.trim().is_empty() {
        return Ok(All::new());
    }
    serde_json::from_str(&raw).map_err(|e| {
        format!(
            "feedback.json cannot be read ({e}), so nothing was changed. Fix or remove {}.",
            path().display()
        )
    })
}

fn write(all: &All) -> Result<(), String> {
    if all.is_empty() {
        return match fs::remove_file(path()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("write feedback: {e}")),
        };
    }
    fs::create_dir_all(paths::home_dir()).map_err(|e| format!("write feedback: {e}"))?;
    let raw = serde_json::to_vec_pretty(all).map_err(|e| e.to_string())?;
    paths::write_atomic(&path(), &raw).map_err(|e| format!("write feedback: {e}"))
}

/// The app writes marks and the daemon writes lessons to the one file, so the
/// lock is held across both processes.
fn locked() -> Result<(std::sync::MutexGuard<'static, ()>, fs::File), String> {
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fail = |e: std::io::Error| format!("write feedback: {e}");
    fs::create_dir_all(paths::home_dir()).map_err(fail)?;
    let file = fs::OpenOptions::new()
        .create(true)
        // Not `append`: Windows takes a file lock only on a file opened for
        // read or write, and nothing is written here.
        .write(true)
        .truncate(false)
        .open(paths::home_dir().join("feedback.lock"))
        .map_err(fail)?;
    file.lock().map_err(fail)?;
    Ok((guard, file))
}

/// Reasons, quotes and lesson lines lose the picked values. Ids stay.
pub fn mask_texts(masks: &crate::secrets::Masks) -> Result<u64, String> {
    if masks.is_empty() {
        return Ok(0);
    }
    let _lock = locked()?;
    let mut all = read_for_write()?;
    let mut n = 0u64;
    for bot in all.values_mut() {
        for mark in &mut bot.marks {
            n += masks.mask_counted(&mut mark.reason);
            n += masks.mask_counted(&mut mark.quote);
        }
        for lesson in &mut bot.lessons {
            n += masks.mask_counted(&mut lesson.text);
        }
    }
    if n > 0 {
        write(&all)?;
    }
    Ok(n)
}

/// Runs `f` on one bot's feedback under the lock, and saves what it leaves.
pub(crate) fn update<T>(
    agent: &str,
    f: impl FnOnce(&mut BotFeedback) -> Result<T, String>,
) -> Result<T, String> {
    if agent.trim().is_empty() {
        return Err("feedback needs a bot".into());
    }
    let _g = locked()?;
    let mut all = read_for_write()?;
    let mine = all.entry(agent.to_string()).or_default();
    let out = f(mine)?;
    if mine.is_empty() {
        all.remove(agent);
    }
    write(&all)?;
    Ok(out)
}

/// A bot's marks and lessons.
pub fn get(agent: &str) -> BotFeedback {
    // A write replaces the file whole, so a read needs no lock.
    read().remove(agent).unwrap_or_default()
}

fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(max).collect()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Leaves, changes or takes back the mark on one reply. `up: None` takes it
/// back. A reason is kept only on a down. Returns the bot's feedback after.
pub fn rate(
    agent: &str,
    id: &str,
    up: Option<bool>,
    reason: &str,
    quote: &str,
) -> Result<BotFeedback, String> {
    let id = id.trim();
    if id.is_empty() || id.chars().count() > ID_MAX || id.chars().any(char::is_control) {
        return Err("that reply cannot be marked".into());
    }
    if reason.chars().count() > REASON_MAX * 3 {
        return Err(format!("a reason is one line of up to {REASON_MAX} characters"));
    }
    update(agent, |mine| {
        let at = mine.marks.iter().position(|m| m.id == id);
        match (up, at) {
            (None, Some(i)) => {
                let gone = mine.marks.remove(i);
                mine.unlink(gone.lesson);
            }
            (None, None) => {}
            (Some(up), at) => {
                let reason = if up { String::new() } else { one_line(reason, REASON_MAX) };
                let quote = one_line(quote, QUOTE_MAX);
                match at {
                    Some(i) => {
                        // A new side is a new mark: what it taught before no longer holds.
                        if mine.marks[i].up != up {
                            let old = mine.marks[i].lesson.take();
                            mine.unlink(old);
                            mine.marks[i].ts = now_ms();
                        }
                        let m = &mut mine.marks[i];
                        // A reason given later is worth another call.
                        if m.up != up || (m.lesson.is_none() && m.reason != reason) {
                            m.asked = false;
                            m.changed = now_ms();
                            m.tries = 0;
                            m.retry = 0;
                            m.blocked = 0;
                        }
                        m.up = up;
                        m.reason = reason;
                        if !quote.is_empty() {
                            m.quote = quote;
                        }
                    }
                    None => {
                        let now = now_ms();
                        mine.marks.push(Mark { id: id.to_string(), up, reason, quote, ts: now, changed: now, ..Default::default() });
                        if mine.marks.len() > MAX_ITEMS {
                            let extra = mine.marks.len() - MAX_ITEMS;
                            mine.marks.drain(..extra);
                        }
                    }
                }
            }
        }
        Ok(mine.clone())
    })
}

/// What the bot reads: its lines under their heading, or nothing.
pub fn block(agent: &str) -> String {
    let mine = get(agent);
    let lines = mine.read_lines(now_ms());
    if lines.is_empty() {
        return String::new();
    }
    let ko = paths::locale() == "ko";
    let mut out = format!(
        "{HEADING}\nFrom the user's 👍/👎 on your replies. Follow them. Do not copy them into your memory."
    );
    for line in lines {
        let side = match (line.keep, ko) {
            (true, true) => "유지",
            (false, true) => "피하기",
            (true, false) => "Keep",
            (false, false) => "Avoid",
        };
        out.push_str(&format!("\n- {side}: {}", line.text));
    }
    out
}

/// What changed from one `block` to the next, a section each for the lines
/// added, rewritten and removed. None when the same lines only moved.
pub fn changes(before: &str, now: &str) -> Option<String> {
    let rows = |text: &str| text.lines().filter_map(|l| l.strip_prefix("- ")).map(str::to_string).collect::<Vec<_>>();
    let (old, new) = (rows(before), rows(now));
    let mut gone: Vec<&String> = old.iter().filter(|l| !new.contains(l)).collect();
    let mut added = Vec::new();
    let mut changed = Vec::new();
    for line in new.iter().filter(|l| !old.contains(l)) {
        match gone.iter().position(|was| alike(was, line) >= ALIKE) {
            Some(at) => changed.push(format!("- {} -> {line}", gone.remove(at))),
            None => added.push(format!("- {line}")),
        }
    }
    let gone: Vec<String> = gone.into_iter().map(|l| format!("- {l}")).collect();
    let sections: Vec<String> = [("Added:", added), ("Changed (old -> new):", changed), ("Removed, stop following:", gone)]
        .into_iter()
        .filter(|(_, lines)| !lines.is_empty())
        .map(|(title, lines)| format!("{title}\n{}", lines.join("\n")))
        .collect();
    (!sections.is_empty()).then(|| sections.join("\n"))
}

/// The bots with marks a call is due for, and those marks. A bot waits while
/// one of its marks is newer than `WAIT_MS`, so that what was left together
/// goes together.
pub fn due(now: i64) -> Vec<(String, Vec<Mark>)> {
    read()
        .into_iter()
        .filter_map(|(agent, mine)| {
            let mut ready: Vec<Mark> =
                mine.marks.into_iter().filter(|m| m.waiting() && m.retry <= now).collect();
            if ready.is_empty() || ready.iter().any(|m| m.changed > now.saturating_sub(WAIT_MS)) {
                return None;
            }
            ready.truncate(CALL_MARKS);
            Some((agent, ready))
        })
        .collect()
}

/// The lines a call is shown, the heaviest first.
pub fn lines(agent: &str) -> Vec<Lesson> {
    let now = now_ms();
    let mut lines = get(agent).lessons;
    lines.retain(|l| !l.dropped);
    lines.sort_by(|a, b| b.score(now).total_cmp(&a.score(now)));
    lines.truncate(CALL_LINES);
    lines
}

/// Runs `f` on the mark a call was made for, unless it was taken back, turned
/// over or re-reasoned meanwhile: then the call's answer is thrown away.
fn settle_mark(
    agent: &str,
    was: &Mark,
    f: impl FnOnce(&mut BotFeedback, usize) -> Result<(), String>,
) -> Result<(), String> {
    update(agent, |mine| match mine.marks.iter().position(|m| m.same_as(was)) {
        Some(at) => f(mine, at),
        None => Ok(()),
    })
}

/// There is no line to draw from this mark.
pub fn nothing(agent: &str, was: &Mark) -> Result<(), String> {
    settle_mark(agent, was, |mine, at| {
        mine.marks[at].asked = true;
        Ok(())
    })
}

/// No call can be made for this mark: the reason typed on a thumbs down is
/// the line as it is; a mark without one only stays in the list.
pub fn give_up(agent: &str, was: &Mark) -> Result<(), String> {
    let text = line_text(&was.reason).ok();
    match text.filter(|text| !was.up && crate::secrets::found_in(text).is_none()) {
        Some(text) => lesson(agent, was, Taught::New { keep: false, text: &text }),
        None => nothing(agent, was),
    }
}

/// No AI could take the call: out of its limit, or its login or key is
/// refused. That is no failed try. It waits for `until` when that is known,
/// and is given up on only after `BLOCKED_MAX_MS` of it.
pub fn blocked(agent: &str, was: &Mark, now: i64, until: Option<i64>) -> Result<(), String> {
    if was.blocked != 0 && now - was.blocked >= BLOCKED_MAX_MS {
        return give_up(agent, was);
    }
    let since = if was.blocked == 0 { now } else { was.blocked };
    let next = until.filter(|&at| at > now).unwrap_or(now + BLOCKED_AGAIN_MS);
    settle_mark(agent, was, |mine, at| {
        mine.marks[at].blocked = since;
        mine.marks[at].retry = next.min(since + BLOCKED_MAX_MS);
        Ok(())
    })
}

/// A call for this mark failed: it is tried again later, and given up on
/// after `TRIES`.
pub fn failed(agent: &str, was: &Mark, now: i64) -> Result<(), String> {
    if was.tries.saturating_add(1) >= TRIES {
        return give_up(agent, was);
    }
    settle_mark(agent, was, |mine, at| {
        let mark = &mut mine.marks[at];
        mark.tries += 1;
        mark.retry = now + BACKOFF_MS[usize::from(mark.tries - 1).min(BACKOFF_MS.len() - 1)];
        Ok(())
    })
}

/// A lesson line as typed: one line, not empty, not too long.
fn line_text(text: &str) -> Result<String, String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err("a lesson needs text".into());
    }
    let long = text.chars().count();
    if long > LINE_MAX {
        return Err(format!("a lesson is one line of up to {LINE_MAX} characters; this is {long}"));
    }
    Ok(text)
}

fn letters(text: &str) -> Vec<char> {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// How alike two lines read, by the letter pairs they share (Dice).
fn alike(a: &str, b: &str) -> f64 {
    let pairs = |text: &str| {
        let mut out: Vec<(char, char)> = letters(text).windows(2).map(|w| (w[0], w[1])).collect();
        out.sort_unstable();
        out
    };
    let (a, mut b) = (pairs(a), pairs(b));
    let all = a.len() + b.len();
    if all == 0 {
        return 0.0;
    }
    let shared = a
        .iter()
        .filter(|pair| match b.binary_search(pair) {
            Ok(at) => {
                b.remove(at);
                true
            }
            Err(_) => false,
        })
        .count();
    (2 * shared) as f64 / all as f64
}

/// What a call says a mark taught.
#[derive(Clone, Copy)]
pub enum Taught<'a> {
    New { keep: bool, text: &'a str },
    /// A line it already has says it.
    Same(&'a str),
}

/// Puts what a mark taught into the bot's lines, unless the mark is no longer
/// what was read.
pub fn lesson(agent: &str, was: &Mark, taught: Taught) -> Result<(), String> {
    let now = now_ms();
    settle_mark(agent, was, |mine, at| {
        let same = match taught {
            Taught::Same(id) => Some(mine.line(id)?.id.clone()),
            // The same words again are the same line.
            Taught::New { keep, text } => mine
                .lessons
                .iter()
                .find(|l| l.keep == keep && letters(&l.text) == letters(text))
                .map(|l| l.id.clone()),
        };
        let id = match (same, taught) {
            (Some(id), _) => {
                let line = mine.line(&id)?;
                line.count = line.count.saturating_add(1);
                line.last = now;
                line.dropped = false;
                id
            }
            (None, Taught::New { keep, text }) => {
                let text = line_text(text)?;
                let id = mine.next_id();
                mine.lessons.push(Lesson { id: id.clone(), keep, text, count: 1, last: now, ..Default::default() });
                id
            }
            (None, Taught::Same(id)) => return Err(format!("no lesson {id}")),
        };
        mine.marks[at].lesson = Some(id);
        mine.marks[at].asked = true;
        mine.settle(now, None);
        Ok(())
    })
}

fn full_list() -> String {
    format!("the {LINES_MAX} lines are all pinned or your own; remove one first")
}

/// The user writes a line (`id: None`) or rewrites one; either way it is theirs.
pub fn lesson_put(agent: &str, id: Option<&str>, text: &str, keep: bool) -> Result<BotFeedback, String> {
    let text = line_text(text)?;
    let now = now_ms();
    update(agent, |mine| {
        if mine.full_without(id.unwrap_or_default()) {
            return Err(full_list());
        }
        match id {
            Some(id) => {
                let line = mine.line(id)?;
                line.text = text;
                line.keep = keep;
                line.own = true;
                line.dropped = false;
                line.last = now;
            }
            None => {
                let id = mine.next_id();
                mine.lessons.push(Lesson { id, keep, text, count: 1, last: now, own: true, ..Default::default() });
            }
        }
        mine.settle(now, None);
        Ok(mine.clone())
    })
}

pub fn lesson_pin(agent: &str, id: &str, pinned: bool) -> Result<BotFeedback, String> {
    update(agent, |mine| {
        mine.line(id)?;
        if pinned {
            if mine.lessons.iter().filter(|l| l.pinned && l.id != id).count() >= PINNED_MAX {
                return Err(format!("up to {PINNED_MAX} lines can be pinned"));
            }
            if mine.full_without(id) {
                return Err(full_list());
            }
        }
        let line = mine.line(id)?;
        line.pinned = pinned;
        if pinned {
            line.dropped = false;
        }
        mine.settle(now_ms(), None);
        Ok(mine.clone())
    })
}

pub fn lesson_remove(agent: &str, id: &str) -> Result<BotFeedback, String> {
    update(agent, |mine| {
        mine.line(id)?;
        mine.lessons.retain(|l| l.id != id);
        for mark in mine.marks.iter_mut().filter(|m| m.lesson.as_deref() == Some(id)) {
            mark.lesson = None;
        }
        Ok(mine.clone())
    })
}

/// Puts a pushed-out line back; the weakest of the others makes room.
pub fn lesson_restore(agent: &str, id: &str) -> Result<BotFeedback, String> {
    update(agent, |mine| {
        mine.line(id)?;
        if mine.full_without(id) {
            return Err(full_list());
        }
        mine.line(id)?.dropped = false;
        mine.settle(now_ms(), Some(id));
        Ok(mine.clone())
    })
}

/// Gives `dst` the marks and lines of `src` as they are, for a bot copied
/// from another. `with_chat` says the replies came along too: without them a
/// mark has no reply to go to. `src` is not changed.
pub fn copy(src: &str, dst: &str, with_chat: bool) -> Result<(), String> {
    if src == dst {
        return Ok(());
    }
    let mut mine = get(src);
    if mine.is_empty() {
        return Ok(());
    }
    if !with_chat {
        for mark in &mut mine.marks {
            mark.gone = true;
        }
    }
    update(dst, |theirs| {
        *theirs = mine;
        Ok(())
    })
}

/// Forget a bot's feedback, as when the bot is removed.
pub fn clear(agent: &str) -> Result<(), String> {
    let _g = locked()?;
    let mut all = read_for_write()?;
    if all.remove(agent).is_some() {
        write(&all)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::testing::with_home;

    #[test]
    fn a_mark_is_left_changed_and_taken_back() {
        with_home("feedback-rate", || {
            assert!(get("dev").marks.is_empty());
            let fb = rate("dev", "m1", Some(true), "ignored on an up", "PR #612 올렸어요.").unwrap();
            assert_eq!(fb.marks.len(), 1);
            assert!(fb.marks[0].up);
            assert_eq!(fb.marks[0].reason, "", "an up keeps no reason");
            assert_eq!(fb.marks[0].quote, "PR #612 올렸어요.");
            // Switching to a down keeps one mark, with the reason on one line.
            let fb = rate("dev", "m1", Some(false), "너무 길어요 ·\n결론부터", "").unwrap();
            assert_eq!(fb.marks.len(), 1);
            assert!(!fb.marks[0].up);
            assert_eq!(fb.marks[0].reason, "너무 길어요 · 결론부터");
            assert_eq!(fb.marks[0].quote, "PR #612 올렸어요.", "an empty quote keeps the old one");
            // Another bot's marks are its own.
            rate("qa", "m1", Some(true), "", "").unwrap();
            assert_eq!(get("dev").marks.len(), 1);
            // Taking it back removes it; taking back nothing is no error.
            assert!(rate("dev", "m1", None, "", "").unwrap().marks.is_empty());
            assert!(rate("dev", "m1", None, "", "").unwrap().marks.is_empty());
            assert_eq!(get("qa").marks.len(), 1);
        });
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_written_over() {
        with_home("feedback-broken", || {
            rate("dev", "m1", Some(true), "", "").unwrap();
            fs::write(path(), "{ not json").unwrap();
            assert!(rate("qa", "m1", Some(true), "", "").is_err());
            assert!(clear("dev").is_err());
            assert_eq!(fs::read_to_string(path()).unwrap(), "{ not json", "the file was left as it was");
            assert!(get("dev").marks.is_empty(), "a read still answers");
            // Fixed (removed), it works again.
            fs::remove_file(path()).unwrap();
            assert!(rate("qa", "m1", Some(true), "", "").is_ok());
        });
    }

    #[test]
    fn a_reason_and_a_quote_are_cut_to_one_line() {
        with_home("feedback-cut", || {
            let long = "가".repeat(REASON_MAX + 20);
            let fb = rate("dev", "m1", Some(false), &long, &"x".repeat(400)).unwrap();
            assert_eq!(fb.marks[0].reason.chars().count(), REASON_MAX);
            assert_eq!(fb.marks[0].quote.chars().count(), QUOTE_MAX);
            assert!(rate("dev", "m2", Some(false), &"y".repeat(REASON_MAX * 3 + 1), "").is_err());
        });
    }

    #[test]
    fn a_bad_mark_is_refused_and_the_oldest_goes_past_the_limit() {
        with_home("feedback-bad", || {
            assert!(rate("", "m1", Some(true), "", "").is_err());
            assert!(rate("dev", " ", Some(true), "", "").is_err());
            assert!(rate("dev", "a\nb", Some(true), "", "").is_err());
            for i in 0..=MAX_ITEMS {
                rate("dev", &format!("m{i}"), Some(true), "", "").unwrap();
            }
            let fb = get("dev");
            assert_eq!(fb.marks.len(), MAX_ITEMS);
            assert_eq!(fb.marks[0].id, "m1", "the oldest went");
        });
    }

    #[test]
    fn clearing_a_bot_forgets_it_and_the_last_one_removes_the_file() {
        with_home("feedback-clear", || {
            rate("dev", "m1", Some(true), "", "").unwrap();
            rate("qa", "m1", Some(true), "", "").unwrap();
            clear("dev").unwrap();
            assert!(get("dev").marks.is_empty());
            assert!(path().exists());
            rate("qa", "m1", None, "", "").unwrap();
            assert!(!path().exists(), "no empty file is left behind");
            fs::write(path(), "{not json").unwrap();
            assert!(get("dev").marks.is_empty(), "a broken file reads as none");
        });
    }

    fn down(mark: &str, reason: &str) {
        rate("dev", mark, Some(false), reason, "PR #612 올렸어요.").unwrap();
    }

    fn up(mark: &str) {
        rate("dev", mark, Some(true), "", "네.").unwrap();
    }

    fn mark(id: &str) -> Mark {
        get("dev").marks.into_iter().find(|m| m.id == id).unwrap()
    }

    fn line_of(id: &str) -> Option<String> {
        mark(id).lesson
    }

    fn teach(id: &str, keep: bool, text: &str) -> String {
        lesson("dev", &mark(id), Taught::New { keep, text }).unwrap();
        line_of(id).unwrap()
    }

    fn same(id: &str, line: &str) -> Result<(), String> {
        lesson("dev", &mark(id), Taught::Same(line))
    }

    /// The marks a call would be made for, once they have waited.
    fn due_ids() -> Vec<String> {
        due(now_ms() + WAIT_MS + 1).into_iter().flat_map(|(_, marks)| marks).map(|m| m.id).collect()
    }

    fn read_texts() -> Vec<String> {
        block("dev").lines().filter_map(|l| l.strip_prefix("- ")?.split_once(": ").map(|p| p.1.to_string())).collect()
    }

    /// Lines that share almost no letters.
    const APART: [&str; 10] = [
        "결론부터 말하기",
        "표로 정리하지 않기",
        "Ask before deleting files",
        "커밋은 작게 나누기",
        "이모지 쓰지 않기",
        "Run tests after edits",
        "질문은 카드로 하기",
        "경로는 절대 경로로",
        "Keep branch names short",
        "숫자에는 단위 붙이기",
    ];

    fn line(fb: &BotFeedback, id: &str) -> Lesson {
        fb.lessons.iter().find(|l| l.id == id).cloned().unwrap()
    }

    #[test]
    fn a_mark_waits_and_the_ones_left_in_a_row_go_together() {
        with_home("feedback-wait", || {
            let start = now_ms();
            down("m1", "너무 길어요");
            assert!(due(start + WAIT_MS - 1_000).is_empty(), "not at once");
            up("m2");
            // The newer one holds both back until it has waited too.
            update("dev", |f| {
                f.marks[0].changed = start - WAIT_MS;
                Ok(())
            })
            .unwrap();
            assert!(due(start + 1_000).is_empty());
            let found = due(now_ms() + WAIT_MS + 1);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].0, "dev");
            assert_eq!(found[0].1.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["m1", "m2"]);
            // Taken back while it waited: no call for it.
            rate("dev", "m1", None, "", "").unwrap();
            assert_eq!(due_ids(), ["m2"]);
            // Only a few go in one call.
            for i in 0..CALL_MARKS + 2 {
                up(&format!("n{i}"));
            }
            assert_eq!(due_ids().len(), CALL_MARKS);
            // A mark an earlier Crew put to the bot is not called for again.
            update("dev", |f| {
                f.marks.iter_mut().for_each(|m| m.asked = true);
                Ok(())
            })
            .unwrap();
            assert!(due_ids().is_empty());
        });
    }

    #[test]
    fn a_line_links_back_to_its_mark_and_the_same_words_are_one_line() {
        with_home("feedback-learn", || {
            down("m1", "너무 길어요");
            assert_eq!(teach("m1", false, "보고는 세 줄 안으로"), "L1");
            assert_eq!((line(&get("dev"), "L1").count, line(&get("dev"), "L1").keep), (1, false));
            assert!(due_ids().is_empty());
            same("m1", "L1").unwrap();
            assert_eq!(line(&get("dev"), "L1").count, 1, "one mark counts once");

            down("m2", "");
            let before = line(&get("dev"), "L1").last;
            same("m2", "L1").unwrap();
            assert_eq!(line(&get("dev"), "L1").count, 2);
            assert!(line(&get("dev"), "L1").last >= before);
            down("m3", "");
            assert_eq!(teach("m3", false, "보고는 세 줄 안으로!"), "L1");

            down("m4", "");
            assert!(same("m4", "L9").is_err());
            assert!(lesson("dev", &mark("m4"), Taught::New { keep: true, text: &"가".repeat(LINE_MAX + 1) }).is_err());
            nothing("dev", &mark("m4")).unwrap();
            assert!(due_ids().is_empty());
            assert_eq!(line_of("m4"), None);
        });
    }

    #[test]
    fn what_was_found_for_a_changed_mark_is_thrown_away() {
        with_home("feedback-stale", || {
            let taught = Taught::New { keep: false, text: "존댓말로 답하기" };
            // Turned over, re-reasoned or taken back while a call was out.
            down("m1", "");
            let was = mark("m1");
            up("m1");
            lesson("dev", &was, taught).unwrap();
            assert!(get("dev").lessons.is_empty());
            assert_eq!(due_ids(), ["m1"], "the new side still waits");

            down("m2", "");
            let was = mark("m2");
            down("m2", "말투");
            lesson("dev", &was, taught).unwrap();
            failed("dev", &was, now_ms()).unwrap();
            assert!(get("dev").lessons.is_empty());
            assert_eq!(mark("m2").tries, 0);

            down("m3", "");
            let was = mark("m3");
            rate("dev", "m3", None, "", "").unwrap();
            lesson("dev", &was, taught).unwrap();
            assert!(get("dev").lessons.is_empty());

            // Turned over after its line, it no longer stands behind it.
            down("m4", "");
            let id = teach("m4", false, "짧게 답하기");
            up("m4");
            assert!(get("dev").lessons.iter().all(|l| l.id != id));
            assert!(due_ids().contains(&"m4".to_string()));
            // Another reason on a mark that has its line asks for nothing.
            down("m5", "");
            teach("m5", false, "표로 정리하지 않기");
            down("m5", "표가 싫어요");
            assert!(!due_ids().contains(&"m5".to_string()));
        });
    }

    #[test]
    fn a_failed_call_is_tried_later_and_then_the_reason_is_the_line() {
        with_home("feedback-giveup", || {
            down("m1", "결론부터 말해 주세요");
            up("m2");
            down("m3", "");
            let now = now_ms() + WAIT_MS + 1;
            for id in ["m1", "m2", "m3"] {
                failed("dev", &mark(id), now).unwrap();
            }
            assert!(due(now + 4 * 60_000).is_empty(), "not again at once");
            assert_eq!(due(now + 6 * 60_000)[0].1.len(), 3);
            for id in ["m1", "m2", "m3"] {
                failed("dev", &mark(id), now).unwrap();
            }
            assert!(due(now + 59 * 60_000).is_empty());
            assert!(get("dev").lessons.is_empty());
            for id in ["m1", "m2", "m3"] {
                failed("dev", &mark(id), now).unwrap();
            }
            assert!(due(i64::MAX).is_empty(), "given up: never called for again");
            assert_eq!(read_texts(), ["결론부터 말해 주세요"]);
            assert_eq!(line_of("m2"), None, "an up stays in the list only");
            assert_eq!(line_of("m3"), None, "so does a down with no reason");
        });
    }

    #[test]
    fn a_limit_or_a_login_is_waited_out_without_using_up_tries() {
        with_home("feedback-blocked", || {
            down("m1", "결론부터 말해 주세요");
            let now = now_ms() + WAIT_MS + 1;
            // Nothing says when: a long wait, over and over.
            for _ in 0..TRIES + 2 {
                blocked("dev", &mark("m1"), now, None).unwrap();
            }
            assert_eq!((mark("m1").tries, mark("m1").blocked), (0, now));
            assert!(due(now + BLOCKED_AGAIN_MS - 1).is_empty());
            assert_eq!(due(now + BLOCKED_AGAIN_MS).len(), 1);
            // A known reset is waited for, though never past the cap.
            blocked("dev", &mark("m1"), now, Some(now + 2 * 86_400_000)).unwrap();
            assert_eq!(mark("m1").retry, now + 2 * 86_400_000);
            blocked("dev", &mark("m1"), now, Some(i64::MAX)).unwrap();
            assert_eq!(mark("m1").retry, now + BLOCKED_MAX_MS);
            blocked("dev", &mark("m1"), now + BLOCKED_MAX_MS - 1, None).unwrap();
            assert!(read_texts().is_empty());
            // A week of it, and the reason is the line.
            blocked("dev", &mark("m1"), now + BLOCKED_MAX_MS, None).unwrap();
            assert_eq!(read_texts(), ["결론부터 말해 주세요"]);
            assert!(due(i64::MAX).is_empty());
            // A new reason starts the week over.
            down("m2", "");
            blocked("dev", &mark("m2"), now, None).unwrap();
            down("m2", "길어요");
            assert_eq!((mark("m2").blocked, mark("m2").retry), (0, 0));
        });
    }

    #[test]
    fn a_thumbs_up_line_waits_for_three() {
        with_home("feedback-keep", || {
            up("m1");
            let id = teach("m1", true, "결론부터 말하기");
            assert_eq!(block("dev"), "");
            up("m2");
            same("m2", &id).unwrap();
            assert_eq!(block("dev"), "");
            up("m3");
            same("m3", &id).unwrap();
            assert_eq!(read_texts(), ["결론부터 말하기"]);
            assert!(block("dev").starts_with(HEADING));
            assert!(block("dev").contains("Do not copy them into your memory"));
            // A thumbs down line is read at once.
            down("m4", "");
            teach("m4", false, "표로 정리하지 않기");
            assert_eq!(read_texts(), ["결론부터 말하기", "표로 정리하지 않기"], "three up outweigh one down, which counts twice");
        });
    }

    #[test]
    fn a_weight_halves_each_month() {
        let now = 100 * 86_400_000;
        let line = |keep, count, days_old: i64| Lesson {
            keep,
            count,
            last: now - days_old * 86_400_000,
            ..Default::default()
        };
        assert_eq!(line(true, 4, 0).score(now), 4.0);
        assert_eq!(line(true, 4, 30).score(now), 2.0);
        assert_eq!(line(false, 4, 60).score(now), 2.0);
    }

    /// `n` avoid lines that share almost nothing, the first the oldest.
    fn lines(n: usize) -> BotFeedback {
        let now = now_ms();
        BotFeedback {
            lessons: (0..n)
                .map(|i| Lesson {
                    id: format!("L{}", i + 1),
                    text: APART[i].into(),
                    count: 1,
                    last: now - (n - i) as i64 * 86_400_000,
                    ..Default::default()
                })
                .collect(),
            marks: Vec::new(),
        }
    }

    #[test]
    fn past_eight_the_weakest_is_folded_into_one_like_it() {
        let mut fb = lines(8);
        fb.lessons.push(Lesson { id: "L9".into(), text: "결론부터 말해 주기".into(), count: 2, last: now_ms(), ..Default::default() });
        fb.marks.push(Mark { id: "m".into(), lesson: Some("L1".into()), ..Default::default() });
        fb.settle(now_ms(), None);
        assert_eq!(fb.lessons.len(), 8);
        assert!(fb.lessons.iter().all(|l| l.id != "L1" && !l.dropped), "folded, not dropped");
        assert_eq!(line(&fb, "L9").count, 3);
        assert_eq!(fb.marks[0].lesson.as_deref(), Some("L9"), "its marks follow");
    }

    #[test]
    fn past_eight_with_none_alike_the_weakest_is_pushed_out_and_kept() {
        let mut fb = lines(10);
        fb.settle(now_ms(), None);
        let out: Vec<&str> = fb.lessons.iter().filter(|l| l.dropped).map(|l| l.id.as_str()).collect();
        assert_eq!(out, ["L1", "L2"]);
        assert_eq!(fb.lessons.len(), 10);
        assert_eq!(fb.read_lines(now_ms()).len(), LINES_MAX);
    }

    #[test]
    fn the_users_lines_are_never_merged_or_dropped() {
        let mut fb = lines(10);
        fb.lessons[0].pinned = true;
        fb.lessons[1].own = true;
        // Like the oldest, loose line: still not folded into the user's.
        fb.lessons[9].text = "결론부터 말해 주기".into();
        fb.settle(now_ms(), None);
        let out: Vec<&str> = fb.lessons.iter().filter(|l| l.dropped).map(|l| l.id.as_str()).collect();
        assert_eq!(out, ["L3", "L4"]);
        assert_eq!(fb.read_lines(now_ms())[0].id, "L1", "pinned first");
    }

    #[test]
    fn the_user_writes_pins_removes_and_restores_lines() {
        with_home("feedback-window", || {
            for text in &APART[..3] {
                lesson_put("dev", None, text, false).unwrap();
            }
            let fb = lesson_put("dev", None, "  먼저\n물어보기 ", true).unwrap();
            let new = line(&fb, "L4");
            assert_eq!((new.text.as_str(), new.own, new.count), ("먼저 물어보기", true, 1));
            assert!(read_texts().contains(&"먼저 물어보기".to_string()), "the user's keep line is read at once");
            assert!(lesson_put("dev", None, " ", true).is_err());
            assert!(lesson_put("dev", None, &"a".repeat(LINE_MAX + 1), true).is_err());
            assert!(lesson_put("dev", Some("L9"), "x", true).is_err());

            // Rewriting a bot's line makes it the user's.
            down("m1", "");
            let bot = teach("m1", false, "Keep branch names short");
            let fb = lesson_put("dev", Some(&bot), "Keep names short", false).unwrap();
            assert!(line(&fb, &bot).own);
            assert_eq!(line(&fb, &bot).text, "Keep names short");

            for id in ["L1", "L2", "L3"] {
                lesson_pin("dev", id, true).unwrap();
            }
            assert!(lesson_pin("dev", "L4", true).is_err(), "three at most");
            assert!(lesson_pin("dev", "L1", true).is_ok(), "pinned already is no fourth");
            assert!(!line(&lesson_pin("dev", "L1", false).unwrap(), "L1").pinned);

            let fb = lesson_remove("dev", &bot).unwrap();
            assert!(fb.lessons.iter().all(|l| l.id != bot));
            assert_eq!(fb.marks[0].lesson, None);
            assert!(lesson_remove("dev", &bot).is_err());

            // Fill up with the bot's lines until one is pushed out, then put it back.
            for i in 0..5 {
                down(&format!("f{i}"), "");
                teach(&format!("f{i}"), false, APART[3 + i]);
            }
            let out = get("dev").lessons.into_iter().find(|l| l.dropped).expect("one is out");
            let fb = lesson_restore("dev", &out.id).unwrap();
            assert!(!line(&fb, &out.id).dropped);
            assert_eq!(fb.lessons.iter().filter(|l| l.dropped).count(), 1, "another made room");
            assert_eq!(read_texts().len(), LINES_MAX);
            // `--same` on a pushed-out line brings it back too.
            let out = fb.lessons.iter().find(|l| l.dropped).unwrap().id.clone();
            down("g", "");
            same("g", &out).unwrap();
            assert!(!line(&get("dev"), &out).dropped);
        });
    }

    #[test]
    fn eight_lines_of_the_users_leave_no_room() {
        with_home("feedback-full", || {
            for text in &APART[..LINES_MAX] {
                lesson_put("dev", None, text, false).unwrap();
            }
            assert!(lesson_put("dev", None, APART[8], false).is_err());
            assert!(lesson_put("dev", Some("L1"), APART[8], false).is_ok(), "rewriting one is fine");
            down("m1", "");
            let id = teach("m1", false, APART[9]);
            assert!(line(&get("dev"), &id).dropped, "the bot's line waits outside");
            assert!(lesson_restore("dev", &id).is_err());
            assert!(lesson_pin("dev", &id, true).is_err());
        });
    }
}
