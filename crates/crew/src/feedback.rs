//! What the user thought of a bot's replies: a thumbs up or down on a reply,
//! with an optional reason on a down. Kept per bot in `feedback.json` in the
//! Crew home, so the window and a paired phone see the same marks. The raw
//! marks stay here; only the short lessons drawn from them reach the bot.
//!
//! A new mark is put to the bot with its next turn (`ask`), the bot answers
//! with one line (`lesson`), and `settle` keeps what it reads short.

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
/// Most marks put to the bot with one turn.
const ASK_MARKS: usize = 5;
/// Most lines shown with them, for `--same`.
const ASK_LINES: usize = 20;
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
    /// The bot was asked for a line about it. It is asked once.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked: bool,
    /// The reply is not in this bot's chat, as on a copy made without the
    /// chat, so there is nothing to go to.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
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
pub fn mask_texts(masks: &crate::secrets::Masks) -> Result<(), String> {
    if masks.is_empty() {
        return Ok(());
    }
    let _lock = locked()?;
    let mut all = read_for_write()?;
    let mut changed = false;
    for bot in all.values_mut() {
        for mark in &mut bot.marks {
            changed |= masks.mask(&mut mark.reason);
            changed |= masks.mask(&mut mark.quote);
        }
        for lesson in &mut bot.lessons {
            changed |= masks.mask(&mut lesson.text);
        }
    }
    if changed {
        write(&all)?;
    }
    Ok(())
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
                            mine.marks[i].asked = false;
                            mine.marks[i].ts = now_ms();
                        }
                        let m = &mut mine.marks[i];
                        // A reason given after the bot was asked is worth asking with.
                        if m.lesson.is_none() && m.reason != reason {
                            m.asked = false;
                        }
                        m.up = up;
                        m.reason = reason;
                        if !quote.is_empty() {
                            m.quote = quote;
                        }
                    }
                    None => {
                        mine.marks.push(Mark { id: id.to_string(), up, reason, quote, ts: now_ms(), lesson: None, asked: false, gone: false });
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

/// The note that asks the bot for a line about each mark it has not been
/// asked about, and the marks it names. `asked` records them once a turn
/// carried the note.
pub fn ask(agent: &str) -> Option<(Vec<String>, String)> {
    let mine = get(agent);
    let marks: Vec<&Mark> =
        mine.marks.iter().filter(|m| !m.asked && m.lesson.is_none()).take(ASK_MARKS).collect();
    if marks.is_empty() {
        return None;
    }
    let mut note = format!(
        "[crew system] The user rated replies of yours. For each mark below, record one short lesson for your later turns: run `crew feedback lesson <mark-id> --keep \"<line>\"` or `--avoid \"<line>\"` (one line, up to {LINE_MAX} characters, in the user's language), or `--same <lesson-id>` when a line you already have says it. Skip a mark you cannot learn from. Do not copy lessons into your memory, and do not mention this in your reply. Then go on with the message after this note."
    );
    for mark in &marks {
        let side = if mark.up { "👍" } else { "👎" };
        note.push_str(&format!("\n- mark {}: {side}", mark.id));
        if !mark.reason.is_empty() {
            note.push_str(&format!(" because \"{}\"", mark.reason));
        }
        if !mark.quote.is_empty() {
            note.push_str(&format!(" on your reply \"{}\"", mark.quote));
        }
    }
    let now = now_ms();
    let mut lines: Vec<&Lesson> = mine.lessons.iter().filter(|l| !l.dropped).collect();
    lines.sort_by(|a, b| b.score(now).total_cmp(&a.score(now)));
    if !lines.is_empty() {
        note.push_str("\nLines you have:");
        for line in lines.into_iter().take(ASK_LINES) {
            let side = if line.keep { "keep" } else { "avoid" };
            note.push_str(&format!("\n- {} ({side}): {}", line.id, line.text));
        }
    }
    Some((marks.iter().map(|m| m.id.clone()).collect(), note))
}

pub fn asked(agent: &str, ids: &[String]) -> Result<(), String> {
    update(agent, |mine| {
        for mark in mine.marks.iter_mut().filter(|m| ids.contains(&m.id)) {
            mark.asked = true;
        }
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

/// What a bot says a mark taught it.
#[derive(Clone, Copy)]
pub enum Taught<'a> {
    New { keep: bool, text: &'a str },
    /// A line it already has says it.
    Same(&'a str),
}

/// The bot's answer to `ask` for one mark. Returns the line's id.
pub fn lesson(agent: &str, mark: &str, taught: Taught) -> Result<String, String> {
    let now = now_ms();
    update(agent, |mine| {
        let at = mine
            .marks
            .iter()
            .position(|m| m.id == mark)
            .ok_or_else(|| format!("no mark {mark}"))?;
        if let Some(line) = &mine.marks[at].lesson {
            return Err(format!("that mark already went into {line}"));
        }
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
        mine.marks[at].lesson = Some(id.clone());
        mine.marks[at].asked = true;
        mine.settle(now, None);
        Ok(id)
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

    fn teach(mark: &str, keep: bool, text: &str) -> String {
        lesson("dev", mark, Taught::New { keep, text }).unwrap()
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
    fn a_new_mark_is_asked_about_once_and_its_line_links_back() {
        with_home("feedback-ask", || {
            assert_eq!(ask("dev"), None);
            down("m1", "너무 길어요");
            let (ids, note) = ask("dev").unwrap();
            assert_eq!(ids, ["m1"]);
            assert!(note.contains("crew feedback lesson <mark-id>") && note.contains("Do not copy lessons into your memory"), "{note}");
            assert!(note.contains("- mark m1: 👎 because \"너무 길어요\" on your reply \"PR #612 올렸어요.\""), "{note}");
            assert!(!note.contains("Lines you have"), "{note}");
            asked("dev", &ids).unwrap();
            assert_eq!(ask("dev"), None, "asked once");

            let id = teach("m1", false, "보고는 세 줄 안으로");
            assert_eq!(id, "L1");
            let fb = get("dev");
            assert_eq!(fb.marks[0].lesson.as_deref(), Some("L1"));
            assert_eq!((line(&fb, "L1").count, line(&fb, "L1").keep), (1, false));
            assert!(lesson("dev", "m1", Taught::Same("L1")).is_err(), "one mark counts once");

            // The next mark sees the line, and `--same` raises it.
            down("m2", "");
            let (_, note) = ask("dev").unwrap();
            assert!(note.contains("- L1 (avoid): 보고는 세 줄 안으로"), "{note}");
            let before = line(&get("dev"), "L1").last;
            assert_eq!(lesson("dev", "m2", Taught::Same("L1")).unwrap(), "L1");
            let fb = get("dev");
            assert_eq!(line(&fb, "L1").count, 2);
            assert!(line(&fb, "L1").last >= before);
            // The same words again are the same line.
            down("m3", "");
            assert_eq!(teach("m3", false, "보고는 세 줄 안으로!"), "L1");

            down("m4", "");
            assert!(lesson("dev", "m4", Taught::Same("L9")).is_err());
            assert!(lesson("dev", "none", Taught::Same("L1")).is_err());
            assert!(lesson("dev", "m4", Taught::New { keep: true, text: &"가".repeat(LINE_MAX + 1) }).is_err());
        });
    }

    #[test]
    fn a_mark_is_asked_about_again_only_when_it_says_more() {
        with_home("feedback-reask", || {
            down("m1", "");
            asked("dev", &ask("dev").unwrap().0).unwrap();
            down("m1", "말투");
            assert!(ask("dev").unwrap().1.contains("말투"), "the reason came after");
            teach("m1", false, "존댓말로 답하기");
            down("m1", "틀렸어요");
            assert_eq!(ask("dev"), None, "it already has its line");
            // Turned over, it is a new mark, and no longer stands behind the line.
            up("m1");
            assert!(get("dev").lessons.is_empty());
            assert_eq!(ask("dev").unwrap().0, ["m1"]);
            // Taken back, its count goes with it; a line the others hold stays.
            let id = teach("m1", true, "짧게 답하기");
            up("m2");
            lesson("dev", "m2", Taught::Same(&id)).unwrap();
            assert_eq!(line(&rate("dev", "m2", None, "", "").unwrap(), &id).count, 1);
            // Only a few go with one turn.
            for i in 0..ASK_MARKS + 2 {
                up(&format!("n{i}"));
            }
            assert_eq!(ask("dev").unwrap().0.len(), ASK_MARKS);
        });
    }

    #[test]
    fn a_thumbs_up_line_waits_for_three() {
        with_home("feedback-keep", || {
            up("m1");
            let id = teach("m1", true, "결론부터 말하기");
            assert_eq!(block("dev"), "");
            up("m2");
            lesson("dev", "m2", Taught::Same(&id)).unwrap();
            assert_eq!(block("dev"), "");
            up("m3");
            lesson("dev", "m3", Taught::Same(&id)).unwrap();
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
            lesson("dev", "g", Taught::Same(&out)).unwrap();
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
