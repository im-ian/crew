//! Which bots a bot made, and how a lead's sub bots are cleared away, kept
//! per bot in `perms.json`.
//!
//! What a bot may do to other bots is a fixed rule, not a saved value: a
//! group's lead asks the user on a card before it makes a sub bot in its own
//! group, and changes and removes the sub bots it made without asking; every
//! other bot does none of it. Who leads is read from `groups.json` each time,
//! so a new lead has it at once. `decide` is that rule for one bot and one
//! target, with no files.
//!
//! The file says which bots a bot made (`sub`) and how a maker's sub bots
//! are cleared away (`cleanup`: keep the chat, how long they rest). It is
//! apart from `agents.json` so an older Crew, which rewrites that file with
//! the fields it knows, leaves it alone. Rights an older Crew saved there
//! (`perms`) are read for their clean-up values only and never give a right;
//! the next write leaves them out.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::config::Effort;
use crate::groups::SidebarGroup;

/// How long a sub bot rests before Crew may clear it away, by default: 3 days.
pub const IDLE_MIN: u32 = 3 * 24 * 60;
/// The longest rest the user may give a maker's sub bots: 30 days.
pub const MAX_IDLE_MIN: u32 = 30 * 24 * 60;
/// Team members one lead's card may offer at once: one screen of choices.
pub const MAX_TEAM_OFFER: usize = 6;
/// Team members leads made (the user picked them on a card) that one group
/// may have. Bots the user makes, and sub bots, count for nothing.
pub const MAX_TEAM_PER_GROUP: usize = 6;

fn yes() -> bool {
    true
}

/// How the sub bots a maker made are cleared away. The user sets it for a
/// lead in its settings; it gives no right.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cleanup {
    /// A sub bot that goes has its chat kept first.
    #[serde(default = "yes")]
    pub archive_on_remove: bool,
    /// Minutes a sub bot may rest before Crew clears it away. Copied to each
    /// of the maker's sub bots (`Sub.idle_min`) when they are made and
    /// whenever the user changes it.
    #[serde(default = "idle_min")]
    pub idle_min: u32,
    /// Fields a later Crew wrote, kept as they are.
    #[serde(flatten)]
    pub rest: BTreeMap<String, serde_json::Value>,
}

impl Default for Cleanup {
    fn default() -> Cleanup {
        Cleanup { archive_on_remove: true, idle_min: IDLE_MIN, rest: BTreeMap::new() }
    }
}

impl Cleanup {
    pub fn is_default(&self) -> bool {
        *self == Cleanup::default()
    }
}

/// Rights an older Crew saved for a bot. Only its clean-up values are read;
/// what it says the bot may do is not.
#[derive(Debug, Clone, Default, Deserialize)]
struct OldPerms {
    #[serde(default)]
    archive_on_remove: Option<bool>,
    #[serde(default)]
    sub_idle_min: Option<u32>,
}

/// Sub bots `maker` made, still its: each takes `minutes` as its rest.
pub fn set_sub_idle(book: &mut Book, maker: &str, minutes: u32) {
    for sub in book.values_mut().filter_map(|e| e.sub.as_mut()) {
        if sub.made_by == maker && !sub.maker_gone {
            sub.idle_min = minutes;
        }
    }
}

/// How `maker`'s sub bots are cleared away: what the user saved, or the
/// defaults.
pub fn cleanup_of(book: &Book, maker: &str) -> Cleanup {
    let mut cleanup = book.get(maker).and_then(|e| e.cleanup.clone()).unwrap_or_default();
    // A rest written by hand out of bounds is the nearest one in them.
    cleanup.idle_min = cleanup.idle_min.clamp(1, MAX_IDLE_MIN);
    cleanup
}

/// The rest `maker`'s sub bots get.
pub fn sub_idle_of(book: &Book, maker: &str) -> u32 {
    cleanup_of(book, maker).idle_min
}

/// A bot another bot made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sub {
    pub made_by: String,
    /// Ms since the epoch.
    #[serde(default)]
    pub made_at: u64,
    /// The one line of work it was made for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(default = "idle_min")]
    pub idle_min: u32,
    /// Its maker was removed. Kept, so a bot given the same id later is not
    /// taken for its maker.
    #[serde(default, skip_serializing_if = "is_false")]
    pub maker_gone: bool,
    /// Ms the idle clock starts from after the user brings it back. 0: it was
    /// not brought back, so the clock is the last line, or when it was made.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub idle_from: u64,
    /// Whether the maker kept cleared sub bots, copied when the maker goes.
    /// None: read the maker's setting, or keep them when that is gone too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<bool>,
    /// The maker's name when this bot was made, for the list after it is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maker_name: Option<String>,
    #[serde(flatten)]
    pub rest: BTreeMap<String, serde_json::Value>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn idle_min() -> u32 {
    IDLE_MIN
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Sub {
    pub fn new(made_by: &str, made_at: u64) -> Sub {
        Sub {
            made_by: made_by.to_string(),
            made_at,
            task: None,
            idle_min: IDLE_MIN,
            maker_gone: false,
            idle_from: 0,
            archive: None,
            maker_name: None,
            rest: BTreeMap::new(),
        }
    }
}

/// A team member a lead offered and the user picked on its card: a bot that
/// stays, not a sub bot. Written down only so the group's count of bots that
/// bots made can be kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    /// The lead whose card it was on.
    pub offered_by: String,
    /// Ms since the epoch.
    #[serde(default)]
    pub made_at: u64,
    #[serde(flatten)]
    pub rest: BTreeMap<String, serde_json::Value>,
}

/// One bot's line in `perms.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<Sub>,
    /// It was made as a team member.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<Member>,
    /// Set by the user. None: the defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<Cleanup>,
    /// The user chose to keep it on its done card: it is not asked again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
    /// Rights an older Crew saved: read once for the clean-up, never written.
    #[serde(default, rename = "perms", skip_serializing)]
    pub old: Option<serde_json::Value>,
    #[serde(flatten)]
    pub rest: BTreeMap<String, serde_json::Value>,
}

impl Entry {
    fn is_empty(&self) -> bool {
        self.sub.is_none() && self.member.is_none() && self.cleanup.is_none() && !self.kept && self.rest.is_empty()
    }

    /// The clean-up an older Crew saved with its rights, when none is saved
    /// the new way. What the rights allowed is dropped.
    fn take_old(&mut self) {
        let Some(old) = self.old.take() else { return };
        if self.cleanup.is_some() {
            return;
        }
        let old: OldPerms = serde_json::from_value(old).unwrap_or_default();
        let cleanup = Cleanup {
            archive_on_remove: old.archive_on_remove.unwrap_or(true),
            idle_min: old.sub_idle_min.filter(|m| (1..=MAX_IDLE_MIN).contains(m)).unwrap_or(IDLE_MIN),
            rest: BTreeMap::new(),
        };
        self.cleanup = (!cleanup.is_default()).then_some(cleanup);
    }
}

/// Every bot's line, by bot id.
pub type Book = BTreeMap<String, Entry>;

pub fn path() -> PathBuf {
    crate::paths::home_dir().join("perms.json")
}

fn parse(raw: &str) -> anyhow::Result<Book> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(Book::new());
    }
    let mut book: Book = serde_json::from_str(raw)?;
    for entry in book.values_mut() {
        entry.take_old();
    }
    Ok(book)
}

/// The file as it is. One that cannot be read is said in the log and read
/// as empty: no bot is anyone's sub bot, and every clean-up is the default.
pub fn load() -> Book {
    match std::fs::read_to_string(path()) {
        Ok(raw) => parse(&raw).unwrap_or_else(|err| {
            eprintln!("[crew] perms.json: {err:#}; read as empty");
            Book::new()
        }),
        Err(_) => Book::new(),
    }
}

/// `load`, read again only when the file changed: the bot list asks for it
/// several times a second.
pub fn load_cached() -> Book {
    type Seen = (Option<std::time::SystemTime>, u64);
    static CACHE: Mutex<Option<(Seen, Book)>> = Mutex::new(None);
    let seen: Seen = match std::fs::metadata(path()) {
        Ok(m) => (m.modified().ok(), m.len()),
        Err(_) => (None, 0),
    };
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, book)) = cache.as_ref() {
        if *at == seen && seen.0.is_some() {
            return book.clone();
        }
    }
    let book = load();
    *cache = Some((seen, book.clone()));
    book
}

fn gate() -> &'static Mutex<()> {
    static GATE: Mutex<()> = Mutex::new(());
    &GATE
}

/// Change the file. One that cannot be read is not written over.
pub fn update<R>(f: impl FnOnce(&mut Book) -> R) -> anyhow::Result<R> {
    let _g = gate().lock().unwrap_or_else(|e| e.into_inner());
    let mut book = match std::fs::read_to_string(path()) {
        Ok(raw) => parse(&raw).map_err(|err| anyhow::anyhow!("perms.json cannot be read, so it was not changed: {err}"))?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Book::new(),
        Err(err) => return Err(err.into()),
    };
    let out = f(&mut book);
    book.retain(|_, e| !e.is_empty());
    crate::paths::ensure_home()?;
    let raw = serde_json::to_string_pretty(&book)? + "\n";
    crate::paths::write_atomic(&path(), raw.as_bytes())?;
    Ok(out)
}

/// A removed bot leaves the file. The sub bots it made keep their line, and
/// it says their maker is gone (Crew clears them away once they are done).
pub fn forget(id: &str) {
    let book = load();
    let made = |book: &Book| book.values().any(|e| e.sub.as_ref().is_some_and(|s| s.made_by == id && !s.maker_gone));
    if !book.contains_key(id) && !made(&book) {
        return;
    }
    if let Err(err) = update(|book| {
        let keep = keep_chats_of(book, id);
        book.remove(id);
        for sub in book.values_mut().filter_map(|e| e.sub.as_mut()).filter(|s| s.made_by == id && !s.maker_gone) {
            note_maker_gone(sub, keep);
        }
    }) {
        eprintln!("[crew] perms.json: {err:#}");
    }
}

/// Lines of bots that are no longer anywhere (`here` says which are) leave
/// the file, and a sub bot whose maker is one of them hears its maker is
/// gone. Run once the daemon holds every bot, never before.
pub fn prune(here: impl Fn(&str) -> bool) -> anyhow::Result<usize> {
    let book = load();
    let stale = |book: &Book| {
        book.iter().any(|(id, e)| !here(id) || e.sub.as_ref().is_some_and(|s| !s.maker_gone && !here(&s.made_by)))
    };
    if !stale(&book) {
        return Ok(0);
    }
    update(|book| {
        let before = book.len();
        let mut keep: BTreeMap<String, bool> = BTreeMap::new();
        for sub in book.values().filter_map(|e| e.sub.as_ref()) {
            if !sub.maker_gone && sub.archive.is_none() && !here(&sub.made_by) {
                keep.entry(sub.made_by.clone()).or_insert_with(|| keep_chats_of(book, &sub.made_by));
            }
        }
        book.retain(|id, _| here(id));
        for sub in book.values_mut().filter_map(|e| e.sub.as_mut()) {
            if !here(&sub.made_by) && !sub.maker_gone {
                note_maker_gone(sub, keep.get(&sub.made_by).copied().unwrap_or(true));
            }
        }
        before - book.len()
    })
}

/// The maker's keep-chats choice, or the default when it saved none.
fn keep_chats_of(book: &Book, maker: &str) -> bool {
    book.get(maker).and_then(|e| e.cleanup.as_ref()).map(|c| c.archive_on_remove).unwrap_or(true)
}

/// The maker is gone. The keep-chats choice is copied once, and not replaced.
fn note_maker_gone(sub: &mut Sub, keep: bool) {
    if sub.archive.is_none() {
        sub.archive = Some(keep);
    }
    sub.maker_gone = true;
}

pub fn is_lead(groups: &[SidebarGroup], id: &str) -> bool {
    groups.iter().any(|g| g.lead.as_deref() == Some(id) && crate::groups::holds(g, id))
}

/// `id` leads its group and no bot made it: the one bot that may make,
/// change and remove sub bots.
pub fn leads(book: &Book, groups: &[SidebarGroup], id: &str) -> bool {
    is_lead(groups, id) && sub_of(book, id).is_none()
}

pub fn sub_of<'a>(book: &'a Book, id: &str) -> Option<&'a Sub> {
    book.get(id).and_then(|e| e.sub.as_ref())
}

/// Why a bot is not asked what becomes of it when work of its is merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotAsked {
    Sub,
    Lead,
    Member,
    Rep,
    Routine,
    Kept,
}

/// None for a bot that may have been made for one piece of work: the rest
/// has its own rules for going, or goes on to other work. `rep`: it stands
/// for this PC on a router.
pub fn not_asked_when_done(
    book: &Book,
    groups: &[SidebarGroup],
    bot: &crate::config::AgentConfig,
    rep: bool,
) -> Option<NotAsked> {
    let entry = book.get(&bot.id);
    if sub_of(book, &bot.id).is_some() {
        Some(NotAsked::Sub)
    } else if rep {
        Some(NotAsked::Rep)
    } else if is_lead(groups, &bot.id) {
        Some(NotAsked::Lead)
    } else if entry.is_some_and(|e| e.member.is_some()) {
        Some(NotAsked::Member)
    } else if bot.routines.iter().any(|r| r.enabled) {
        Some(NotAsked::Routine)
    } else if entry.is_some_and(|e| e.kept) {
        Some(NotAsked::Kept)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Create,
    /// Start another bot over, or move it in or out of a group.
    Edit,
    /// Change another bot's settings.
    Settings,
    Delete,
}

/// The bot asking, as the daemon knows it from its process.
#[derive(Debug, Clone)]
pub struct Actor<'a> {
    pub id: &'a str,
    pub group: Option<&'a str>,
    /// It leads its group (`leads`).
    pub lead: bool,
    /// Another bot made it.
    pub sub: bool,
}

/// What it would act on. For a new bot, `id` is its name and `group` is
/// where it would go.
#[derive(Debug, Clone, Default)]
pub struct Target<'a> {
    pub id: &'a str,
    pub group: Option<&'a str>,
    /// The bot that made it, while that bot is still here.
    pub made_by: Option<&'a str>,
    /// It represents this PC on a router.
    pub rep: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Go,
    Ask,
    /// Why not, and what would let it, for the bot to read.
    Deny(String),
}

/// Whether `me` may do `action` to `target`: a lead asks to make a sub bot
/// in its own group, changes and removes the ones it made, and asks to change
/// any other bot's settings; no other bot does any of it. Nothing saved
/// changes this.
pub fn decide(me: &Actor, action: Action, target: &Target, ko: bool) -> Decision {
    if action == Action::Create && me.sub {
        return Decision::Deny(say::sub_cannot_create(ko));
    }
    if action == Action::Delete && target.rep {
        return Decision::Deny(say::rep_stays(target.id, ko));
    }
    if !me.lead {
        return Decision::Deny(say::lead_only(action, ko));
    }
    match action {
        Action::Create if me.group.is_some() && target.group == me.group => Decision::Ask,
        Action::Create => Decision::Deny(say::own_group_only(ko)),
        Action::Edit | Action::Delete | Action::Settings if target.made_by == Some(me.id) => Decision::Go,
        // Any other bot's settings, in any group: the user allows each one.
        Action::Settings => Decision::Ask,
        Action::Edit | Action::Delete => Decision::Deny(say::not_its_sub(action, target.id, ko)),
    }
}

/// What a bot may give a bot it makes or changes, measured by its maker.
#[derive(Debug, Clone, Default)]
pub struct Caps {
    pub maker: String,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    /// The user's default AI's model and effort for this CLI.
    pub default_model: Option<String>,
    pub default_effort: Option<Effort>,
    /// Folders it may work in, and under.
    pub folders: Vec<PathBuf>,
}

/// Weakest first, as `Effort::ALL` lists them.
fn effort_rank(e: Effort) -> usize {
    Effort::ALL.iter().position(|x| *x == e).unwrap_or(usize::MAX)
}

impl Caps {
    pub fn model(&self, model: Option<&str>, ko: bool) -> Result<(), String> {
        let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) else {
            return Ok(());
        };
        if self.model.as_deref() == Some(model) || self.default_model.as_deref() == Some(model) {
            return Ok(());
        }
        Err(say::model_cap(&self.maker, self.model.as_deref(), ko))
    }

    pub fn effort(&self, effort: Option<Effort>, ko: bool) -> Result<(), String> {
        let Some(effort) = effort else { return Ok(()) };
        if self.default_effort == Some(effort) || self.effort.is_some_and(|e| effort_rank(effort) <= effort_rank(e)) {
            return Ok(());
        }
        Err(say::effort_cap(&self.maker, self.effort, ko))
    }

    /// `extra` is one more folder it may use, such as the demo folder a new
    /// bot gets when none is named.
    pub fn folder(&self, cwd: Option<&str>, extra: Option<&str>, ko: bool) -> Result<(), String> {
        let Some(cwd) = cwd.map(str::trim).filter(|c| !c.is_empty()) else {
            return Ok(());
        };
        let path = crate::paths::expand_tilde(cwd);
        let mut roots: Vec<PathBuf> = self.folders.clone();
        if let Some(extra) = extra {
            roots.push(crate::paths::expand_tilde(extra));
        }
        if roots.iter().any(|root| under(&path, root)) {
            return Ok(());
        }
        Err(say::folder_cap(&self.maker, ko))
    }
}

/// Where `path` is on the disk. For a folder not made yet: its nearest parent
/// that is there, with the rest of the names after it.
pub(crate) fn real_or_nearest(path: &Path) -> Option<PathBuf> {
    let mut at = path.to_path_buf();
    let mut rest = Vec::new();
    loop {
        if let Ok(real) = at.canonicalize() {
            let mut out = real;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return Some(out);
        }
        rest.push(at.file_name()?.to_os_string());
        at = at.parent()?.to_path_buf();
    }
}

/// `path` is `root` or inside it as the disk has them: links followed (one
/// out of the folder is where it leads) and `/tmp` read as `/private/tmp`.
/// A path with `..` in it is never inside.
pub fn under(path: &Path, root: &Path) -> bool {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    if root.as_os_str().is_empty() || !root.is_absolute() {
        return false;
    }
    match (real_or_nearest(path), real_or_nearest(root)) {
        (Some(p), Some(r)) => p.starts_with(r),
        _ => false,
    }
}

/// The words a bot reads when it may not. Each says why and what would let
/// it, in whole sentences.
pub mod say {
    use super::Action;
    use crate::config::Effort;

    pub fn lead_only(action: Action, ko: bool) -> String {
        match (action, ko) {
            (Action::Create, true) => "대표 봇만 서브 봇을 만들 수 있어요. 봇이 더 필요하면 사용자에게 부탁하세요. 사용자는 Crew 창에서 봇을 만들 수 있어요.".into(),
            (Action::Create, false) => "Only a group's lead may make sub bots. If another bot is needed, ask the user, who can make one in the Crew window.".into(),
            (Action::Edit, true) => "대표 봇만 자기가 만든 서브 봇을 고칠 수 있어요. 다른 봇을 고쳐야 하면 사용자에게 부탁하세요. 사용자는 Crew 창에서 고칠 수 있어요.".into(),
            (Action::Edit, false) => "Only a group's lead may change bots, and only the sub bots it made. If another bot needs a change, ask the user, who can make it in the Crew window.".into(),
            (Action::Settings, true) => "다른 봇의 설정은 그룹 대표 봇만 바꿀 수 있어요. 바꿔야 하면 대표 봇이나 사용자에게 부탁하세요.".into(),
            (Action::Settings, false) => "Only a group's lead may change another bot's settings. Ask your lead or the user.".into(),
            (Action::Delete, true) => "대표 봇만 자기가 만든 서브 봇을 지울 수 있어요. 다른 봇을 지워야 하면 사용자에게 부탁하세요. 사용자는 Crew 창에서 지울 수 있어요.".into(),
            (Action::Delete, false) => "Only a group's lead may remove bots, and only the sub bots it made. If another bot has to go, ask the user, who can remove it in the Crew window.".into(),
        }
    }

    pub fn own_group_only(ko: bool) -> String {
        if ko {
            "대표 봇은 자기 그룹에만 서브 봇을 만들 수 있어요. --group을 빼고 다시 하세요.".into()
        } else {
            "A lead makes sub bots in its own group only. Leave --group out and try again.".into()
        }
    }

    pub fn not_its_sub(action: Action, target: &str, ko: bool) -> String {
        match (action, ko) {
            (Action::Delete, true) => format!(
                "{} 이 봇이 만든 서브 봇이 아니라서 지울 수 없어요. 대표 봇은 자기가 만든 서브 봇만 지울 수 있고, 다른 봇은 사용자가 Crew 창에서 지워요.",
                crate::ko_particle::topic(target)
            ),
            (_, true) => format!(
                "{} 이 봇이 만든 서브 봇이 아니라서 고칠 수 없어요. 대표 봇은 자기가 만든 서브 봇만 고칠 수 있고, 다른 봇은 사용자가 Crew 창에서 고쳐요.",
                crate::ko_particle::topic(target)
            ),
            (Action::Delete, false) => format!(
                "{target} is not a sub bot this bot made, so it may not remove it. A lead removes only the sub bots it made; the user removes any other bot in the Crew window."
            ),
            (_, false) => format!(
                "{target} is not a sub bot this bot made, so it may not change it. A lead changes only the sub bots it made; the user changes any other bot in the Crew window."
            ),
        }
    }

    pub fn unseen_name(ko: bool) -> String {
        if ko {
            "이름에 화면에 보이지 않는 글자가 들어 있어요. 빼고 다시 하세요.".into()
        } else {
            "The name has characters that cannot be seen. Take them out and try again.".into()
        }
    }

    pub fn no_group_archive(ko: bool) -> String {
        if ko {
            "봇은 그룹을 보관하거나 되살리거나 지울 수 없어요. 사용자가 Crew 창에서 해야 해요.".into()
        } else {
            "A bot may not archive, restore or delete groups. The user does that in the Crew window.".into()
        }
    }

    pub fn no_bot_archive(ko: bool) -> String {
        if ko {
            "봇은 봇을 보관하거나 꺼내거나 지울 수 없어요. 사용자가 Crew 창에서 해야 해요.".into()
        } else {
            "A bot may not archive, bring back or delete archived bots. The user does that in the Crew window.".into()
        }
    }

    /// `crew agent done` from a bot that is not asked.
    pub fn done_not_yours(why: super::NotAsked, ko: bool) -> String {
        use super::NotAsked::*;
        let (because_ko, because_en) = match why {
            Sub => ("서브 봇은 만든 봇이 정리해요.", "A sub bot is cleared away by the bot that made it."),
            Lead => ("그룹 대표 봇은 여러 일을 계속 맡아요.", "A group's lead goes on to other work."),
            Member => ("팀원으로 만든 봇은 여러 일을 계속 맡아요.", "A team member goes on to other work."),
            Rep => ("라우터 대표 봇은 이 PC를 대표해서 남아요.", "A bot that represents this PC on a router stays."),
            Routine => ("켜진 루틴이 있는 봇은 남아요.", "A bot with a routine that is on stays."),
            Kept => ("사용자가 '계속 두기'를 골랐어요.", "The user chose to keep you."),
        };
        if ko {
            format!("{because_ko} 이 명령은 쓰지 말고 하던 일을 이어 가세요.")
        } else {
            format!("{because_en} Do not run this command; go on with your work.")
        }
    }

    pub fn done_asked(ko: bool) -> String {
        if ko {
            "이미 사용자에게 묻고 있어요. 다시 부르지 말고 턴을 마치세요.".into()
        } else {
            "The user is being asked already. Do not run it again; end your turn.".into()
        }
    }

    pub fn done_opened(ko: bool) -> String {
        if ko {
            "Crew가 사용자에게 카드를 띄웠어요. 고른 것은 Crew가 이 턴이 끝난 뒤에 해요. 답을 기다리지 말고 턴을 마치세요.".into()
        } else {
            "Crew put a card to the user and does what they pick after your turn is over. Do not wait for it; end your turn.".into()
        }
    }

    pub fn done_kept(ko: bool) -> String {
        if ko {
            "사용자가 '계속 두기'를 골랐어요. crew agent done은 다시 부르지 마세요.".into()
        } else {
            "The user chose to keep you. Do not run crew agent done again.".into()
        }
    }

    /// The user's line in the chat when a message came in after their pick.
    pub fn done_called_off(delete: bool, ko: bool) -> String {
        match (delete, ko) {
            (false, true) => "새 메시지가 와서 봇을 보관하지 않았어요.".into(),
            (false, false) => "A new message came in, so the bot was not archived.".into(),
            (true, true) => "새 메시지가 와서 봇을 지우지 않았어요.".into(),
            (true, false) => "A new message came in, so the bot was not deleted.".into(),
        }
    }

    /// The user's line in the chat when what they picked could not be done.
    pub fn done_failed(delete: bool, ko: bool) -> String {
        match (delete, ko) {
            (false, true) => "이 봇을 보관하지 못했어요. 봇 정보 창에서 다시 해 주세요.".into(),
            (false, false) => "This bot could not be archived. Try again from its info sheet.".into(),
            (true, true) => "이 봇을 지우지 못했어요. 봇 정보 창에서 다시 해 주세요.".into(),
            (true, false) => "This bot could not be deleted. Try again from its info sheet.".into(),
        }
    }

    pub fn sub_cannot_create(ko: bool) -> String {
        if ko {
            "서브 봇은 봇을 만들 수 없어요. 일손이 더 필요하면 만든 봇에게 crew tell로 알려 주세요.".into()
        } else {
            "A sub bot cannot make bots. If more hands are needed, tell the bot that made you with crew tell.".into()
        }
    }

    pub fn sub_no_routine(ko: bool) -> String {
        if ko {
            "서브 봇은 루틴을 만들 수 없어요. 정해진 때에 할 일이 있으면 만든 봇에게 crew tell로 알려 주세요.".into()
        } else {
            "A sub bot cannot add routines. If something has to run on a schedule, tell the bot that made you with crew tell."
                .into()
        }
    }

    pub fn rep_stays(id: &str, ko: bool) -> String {
        if ko {
            format!(
                "{} 라우터 대표 봇이라 봇이 지울 수 없어요. 지우려면 사용자가 먼저 라우터에서 나가야 해요.",
                crate::ko_particle::topic(id)
            )
        } else {
            format!("{id} represents this PC on a router, so no bot may remove it. The user has to leave the router first.")
        }
    }

    pub fn custom_cmd(ko: bool) -> String {
        if ko {
            "봇이 봇을 만들 때는 --cmd를 쓸 수 없어요. --cli로 AI 종류만 고르세요.".into()
        } else {
            "A bot that makes a bot cannot give it a --cmd. Pick the AI with --cli only.".into()
        }
    }

    pub fn clone_self_only(ko: bool) -> String {
        if ko {
            "봇은 자기 자신만 복제할 수 있어요. 다른 봇이 필요하면 crew agent add --cli로 만드세요.".into()
        } else {
            "A bot may clone only itself. For another bot, make one with crew agent add --cli.".into()
        }
    }

    pub fn clone_custom(ko: bool) -> String {
        if ko {
            "이 봇은 Crew가 모르는 명령으로 돌아서 복제할 수 없어요. crew agent add --cli로 만드세요.".into()
        } else {
            "This bot runs a command Crew does not know, so it cannot be cloned. Make one with crew agent add --cli.".into()
        }
    }

    pub fn model_cap(maker: &str, model: Option<&str>, ko: bool) -> String {
        match (model, ko) {
            (Some(m), true) => format!(
                "서브 봇의 모델은 만든 봇 {maker}와 같은 {m}이거나 기본 모델이어야 해요. --model을 빼거나 {m}으로 하세요."
            ),
            (None, true) => {
                format!("서브 봇은 기본 모델만 쓸 수 있어요. 만든 봇 {maker}에 정한 모델이 없어요. --model을 빼세요.")
            }
            (Some(m), false) => {
                format!("A sub bot's model has to be {m}, its maker {maker}'s, or the default. Leave --model out or use {m}.")
            }
            (None, false) => {
                format!("A sub bot may use the default model only: its maker {maker} has none set. Leave --model out.")
            }
        }
    }

    pub fn effort_cap(maker: &str, effort: Option<Effort>, ko: bool) -> String {
        match (effort, ko) {
            (Some(e), true) => format!("서브 봇의 노력은 만든 봇 {maker}의 {} 이하이거나 기본값이어야 해요.", e.as_str()),
            (None, true) => {
                format!("서브 봇은 기본 노력만 쓸 수 있어요. 만든 봇 {maker}에 정한 노력이 없어요. --effort를 빼세요.")
            }
            (Some(e), false) => {
                format!("A sub bot's effort has to be at most {}, its maker {maker}'s, or the default.", e.as_str())
            }
            (None, false) => {
                format!("A sub bot may use the default effort only: its maker {maker} has none set. Leave --effort out.")
            }
        }
    }

    pub fn folder_cap(maker: &str, ko: bool) -> String {
        if ko {
            format!("서브 봇의 폴더는 만든 봇 {maker}의 폴더나 그 그룹 폴더 안이어야 해요. --cwd를 빼거나 그 안으로 하세요.")
        } else {
            format!("A sub bot's folder has to be inside its maker {maker}'s folder or its group's folder. Leave --cwd out or pick one inside.")
        }
    }

    pub fn no_group_add(ko: bool) -> String {
        if ko {
            "봇은 새 그룹을 만들 수 없어요. 그룹이 필요하면 사용자에게 부탁하세요.".into()
        } else {
            "A bot cannot make groups. If one is needed, ask the user.".into()
        }
    }

    pub fn busy(id: &str, ko: bool) -> String {
        if ko {
            format!(
                "{} 지금 일하는 중이거나 받은 일이 남아 있어서 지울 수 없어요. 일이 끝난 뒤에 다시 지우세요.",
                crate::ko_particle::topic(id)
            )
        } else {
            format!("{id} is working, or has work waiting, so it cannot be removed now. Remove it once it is done.")
        }
    }

    pub fn unknown_bot(id: &str, ko: bool) -> String {
        if ko {
            format!("{id}라는 봇이 없어요. crew agent list로 id를 확인하세요.")
        } else {
            format!("There is no bot {id}. Check the id with crew agent list.")
        }
    }

    pub fn id_taken(id: &str, ko: bool) -> String {
        if ko {
            format!("{id}라는 id는 이미 다른 봇이 써요. 보관한 그룹의 봇도 포함이에요. 다른 id를 쓰세요.")
        } else {
            format!("The id {id} already belongs to a bot, counting those kept with an archived group. Pick another id.")
        }
    }

    pub fn too_many_cards(ko: bool) -> String {
        if ko {
            "봇에 관한 카드가 이미 여러 장 답을 기다리고 있어요. 사용자가 답한 뒤에 다시 보내세요.".into()
        } else {
            "Several cards about bots already wait on the user. Send this again once they have answered.".into()
        }
    }

    pub fn not_kept(ko: bool) -> String {
        if ko {
            "perms.json에 새 봇을 적을 수 없어서 만들지 않았어요. 사용자에게 그 파일을 확인해 달라고 하세요.".into()
        } else {
            "The new bot could not be written down in perms.json, so it was not made. Ask the user to look at that file.".into()
        }
    }

    pub fn mine_needs_bot(ko: bool) -> String {
        if ko {
            "mine은 명령을 부른 봇의 그룹이라 봇만 쓸 수 있어요. crew group list로 그룹 id를 확인해 넣으세요.".into()
        } else {
            "mine is the calling bot's group, and only a bot can use it. Pass a group id from crew group list.".into()
        }
    }

    pub fn no_group_of_mine(ko: bool) -> String {
        if ko {
            "이 봇은 어느 그룹에도 없어서 mine을 쓸 수 없어요. crew group list로 그룹 id를 확인해 넣으세요.".into()
        } else {
            "This bot is in no group, so mine names none. Pass a group id from crew group list."
                .into()
        }
    }

    pub fn group_archived(id: &str, ko: bool) -> String {
        if ko {
            format!("{id} 그룹은 보관돼 있어서 봇을 넣을 수 없어요. 사용자가 창에서 그룹을 되살린 뒤에 다시 하세요.")
        } else {
            format!("The group {id} is archived, so no bot goes in it. The user has to restore it in the window first.")
        }
    }

    pub fn task_needs_sub(ko: bool) -> String {
        if ko {
            "--task는 서브 봇이 맡을 일이에요. --sub와 함께 쓰세요.".into()
        } else {
            "--task is the job of a sub bot. Use it with --sub.".into()
        }
    }

    pub fn sub_needs_group(ko: bool) -> String {
        if ko {
            "서브 봇은 그룹의 대표 봇 밑에 만들어요. --group으로 대표 봇이 있는 그룹을 정하세요."
                .into()
        } else {
            "A sub bot is made under a group's lead. Name a group that has a lead with --group."
                .into()
        }
    }

    pub fn sub_needs_lead(group: &str, ko: bool) -> String {
        if ko {
            format!("그룹 {group}에 대표 봇이 없어서 서브 봇을 만들 수 없어요. 대표 봇을 먼저 정하거나 --sub 없이 만드세요.")
        } else {
            format!("The group {group} has no lead, so no sub bot can be made in it. Set a lead first, or make it without --sub.")
        }
    }

    pub fn lead_is_sub(lead: &str, ko: bool) -> String {
        if ko {
            format!(
                "대표 봇 {lead}도 서브 봇이라 그 밑에 서브 봇을 둘 수 없어요. --sub 없이 만드세요."
            )
        } else {
            format!("The lead {lead} is a sub bot itself, so it cannot have sub bots. Make it without --sub.")
        }
    }

    pub fn move_out_of_reach(ko: bool) -> String {
        if ko {
            "대표 봇은 자기가 만든 서브 봇을 자기 그룹에 넣거나 그룹에서 빼기만 할 수 있어요. 다른 그룹으로 옮기려면 사용자가 Crew 창에서 해야 해요.".into()
        } else {
            "A lead may only put the sub bots it made in its own group or take them out of it. The user moves a bot to another group in the Crew window.".into()
        }
    }

    pub fn group_id_empty(ko: bool) -> String {
        if ko {
            "그룹 id가 비어 있어요. crew group list로 확인해 넣으세요.".into()
        } else {
            "The group id is empty. Pass one from crew group list.".into()
        }
    }

    pub fn lead_not_to_rep(id: &str, ko: bool) -> String {
        if ko {
            format!(
                "{} 라우터 대표 봇이라 봇이 그룹의 대표를 넘길 수 없어요. 다른 PC가 일을 맡기는 봇에게 대표를 맡기는 건 사용자가 정해요.",
                crate::ko_particle::topic(id)
            )
        } else {
            format!("{id} represents this PC on a router, so no bot may hand it a group's lead: other PCs hand it work. The user decides that.")
        }
    }

    pub fn rep_stays_put(id: &str, ko: bool) -> String {
        if ko {
            format!(
                "{} 라우터 대표 봇이라 봇이 다른 그룹으로 옮길 수 없어요. 대표 봇의 그룹은 다른 PC가 일을 맡기는 범위라 사용자가 창에서 옮겨야 해요.",
                crate::ko_particle::topic(id)
            )
        } else {
            format!("{id} represents this PC on a router, so no bot may move it: its group is what other PCs hand work to. The user moves it in the window.")
        }
    }

    pub fn lead_stays(ko: bool) -> String {
        if ko {
            "그룹의 대표 봇은 스스로 그룹을 떠날 수 없어요. 대표를 바꾸거나 옮기려면 사용자가 창에서 해야 해요.".into()
        } else {
            "A group's lead may not take itself out of its group. The user changes or moves the lead in the window.".into()
        }
    }

    pub fn unknown_group(id: &str, ko: bool) -> String {
        if ko {
            format!("{id}라는 그룹이 없어요. crew group list로 id를 확인하세요.")
        } else {
            format!("There is no group {id}. Check the id with crew group list.")
        }
    }

    pub fn group_name_shared(name: &str, ko: bool) -> String {
        if ko {
            format!("이름이 '{name}'인 그룹이 여럿이에요. crew group list로 id를 확인해 id로 하세요.")
        } else {
            format!("More than one group is named '{name}'. Check the id with crew group list and use the id.")
        }
    }

    /// The New group dialog's notes could not be written, so no group was made.
    pub fn group_notes_not_written(why: &str, ko: bool) -> String {
        let why = why.trim().trim_end_matches('.');
        if ko {
            format!("그룹 메모리를 저장하지 못해 그룹을 만들지 않았어요({why}).")
        } else {
            format!("The group's notes could not be saved, so the group was not made ({why}).")
        }
    }

    pub fn lead_and_new_lead(ko: bool) -> String {
        if ko {
            "대표로 있는 봇을 고르는 것과 새 대표 봇을 만드는 것은 함께 할 수 없어요. 하나만 하세요.".into()
        } else {
            "Pick a bot to lead or make a new lead, not both.".into()
        }
    }

    pub fn new_lead_needs_name(ko: bool) -> String {
        if ko {
            "새 대표 봇의 이름이 비어 있어요. --lead-name으로 이름을 정하세요.".into()
        } else {
            "The new lead has no name. Give it one with --lead-name.".into()
        }
    }

    pub fn handover_lead_only(ko: bool) -> String {
        if ko {
            "그룹의 대표 봇만 대표를 넘길 수 있어요. 대표를 바꾸려면 사용자에게 부탁하세요. 사용자는 Crew 창에서 바꿀 수 있어요.".into()
        } else {
            "Only a group's lead may hand the lead on. To change it, ask the user, who can change it in the Crew window.".into()
        }
    }

    pub fn handover_own_group_only(ko: bool) -> String {
        if ko {
            "대표 봇은 자기 그룹의 대표만 넘길 수 있어요. 다른 그룹의 대표는 사용자가 Crew 창에서 바꿔요.".into()
        } else {
            "A lead hands on the lead of its own group only. The user changes another group's lead in the Crew window.".into()
        }
    }

    pub fn lead_not_member(bot: &str, group: &str, ko: bool) -> String {
        if ko {
            format!(
                "{} 그룹 {group}에 없어서 대표가 될 수 없어요. 그 그룹의 봇을 고르거나, 사용자가 먼저 crew group join {group} {bot} 명령으로 그룹에 넣은 뒤 다시 하세요.",
                crate::ko_particle::topic(bot)
            )
        } else {
            format!("{bot} is not in the group {group}, so it cannot lead it. Pick a bot of that group, or have the user put it in first with crew group join {group} {bot}, then try again.")
        }
    }

    pub fn lead_not_to_sub(ko: bool) -> String {
        if ko {
            "봇은 서브 봇에게 대표를 넘길 수 없어요. 그룹의 다른 봇을 고르거나 사용자에게 부탁하세요.".into()
        } else {
            "A bot may not hand the lead to a sub bot. Pick another bot of the group, or ask the user.".into()
        }
    }

    pub fn no_new_lead_by_bot(ko: bool) -> String {
        if ko {
            "봇은 새 봇을 만들어 대표로 세울 수 없어요. 팀원이 필요하면 crew team propose로 사용자에게 고르게 하세요.".into()
        } else {
            "A bot may not make a new bot to lead. If team members are needed, let the user pick them with crew team propose.".into()
        }
    }

    pub fn team_lead_only(ko: bool) -> String {
        if ko {
            "그룹의 대표 봇만 팀원을 제안할 수 있어요. 봇이 더 필요하면 사용자에게 부탁하세요. 사용자는 Crew 창에서 봇을 만들 수 있어요.".into()
        } else {
            "Only a group's lead may suggest team members. If another bot is needed, ask the user, who can make one in the Crew window.".into()
        }
    }

    pub fn team_user_not_here(ko: bool) -> String {
        if ko {
            "팀원 제안은 그룹의 대표 봇이 하는 일이에요. 사용자는 Crew 창이나 crew agent add --group으로 봇을 바로 만들 수 있어요.".into()
        } else {
            "Suggesting team members is a group lead's job. The user makes bots directly in the Crew window or with crew agent add --group.".into()
        }
    }

    pub fn team_count(ko: bool) -> String {
        if ko {
            format!("팀원은 한 번에 1명부터 {}명까지 제안할 수 있어요. --member 수를 맞춰 다시 하세요.", super::MAX_TEAM_OFFER)
        } else {
            format!("Suggest 1 to {} team members at a time. Fix the number of --member and try again.", super::MAX_TEAM_OFFER)
        }
    }

    pub fn team_no_room(room: usize, ko: bool) -> String {
        match (room, ko) {
            (0, true) => format!(
                "이 그룹에는 봇이 만든 팀원이 이미 {}명이라서 더 만들 수 없어요. 더 필요하면 사용자에게 부탁하세요.",
                super::MAX_TEAM_PER_GROUP
            ),
            (0, false) => format!(
                "This group already has {} team members that leads made, so no more can be made. If more are needed, ask the user.",
                super::MAX_TEAM_PER_GROUP
            ),
            (n, true) => format!("이 그룹에는 팀원을 {n}명 더 만들 수 있어요. 제안을 {n}명 이하로 줄여 다시 하세요."),
            (n, false) => format!("This group has room for {n} more team members. Suggest {n} or fewer and try again."),
        }
    }

    pub fn member_name(name: &str, ko: bool) -> String {
        if ko {
            format!("이 팀원 이름은 쓸 수 없어요: '{name}'. 이름은 40자까지 영문·한글·일본어·한자·숫자와 빈칸 한 칸·- _ . · ' 만 쓰고, \"아무도 만들지 않기\"로 읽히면 안 돼요.")
        } else {
            format!("The team member name '{name}' cannot be used. Keep it to 40 characters of Latin, Hangul, Japanese or Han letters, digits, single spaces and - _ . · ' only, and do not make it read as \"None of them\".")
        }
    }

    pub fn member_name_twice(name: &str, ko: bool) -> String {
        if ko {
            format!("팀원 이름이 두 번 나와요: '{name}'. 팀원마다 다른 이름을 쓰세요.")
        } else {
            format!("The team member name '{name}' comes twice. Give each member its own name.")
        }
    }

    pub fn member_name_taken(name: &str, ko: bool) -> String {
        if ko {
            format!("이름이 '{name}'인 봇이 이미 있어요. 다른 이름을 쓰세요.")
        } else {
            format!("A bot named '{name}' is already here. Pick another name.")
        }
    }

    pub fn member_role(name: &str, ko: bool) -> String {
        if ko {
            format!("팀원 '{name}'의 역할이 비어 있어요. 무슨 일을 맡는지 한 줄로 적으세요.")
        } else {
            format!("The team member '{name}' has no role. Say in one line what it does.")
        }
    }

    pub fn member_cli(name: &str, cli: &str, ko: bool) -> String {
        if ko {
            format!("팀원 '{name}'의 AI는 Crew가 모르는 값이에요: '{cli}'. grok, claude, codex, agy, gemini, copilot, opencode 중 하나를 쓰세요.")
        } else {
            format!("The team member '{name}' has an AI Crew does not know: '{cli}'. Use one of grok, claude, codex, agy, gemini, copilot, opencode.")
        }
    }

    pub fn member_model(name: &str, model: &str, ko: bool) -> String {
        if ko {
            format!("팀원 '{name}'의 모델은 그 AI에서 Crew가 아는 모델이 아니에요: '{model}'. 모델을 빼면 기본 모델로 만들어요.")
        } else {
            format!("The team member '{name}' has a model Crew does not know for its AI: '{model}'. Leave the model out for the default one.")
        }
    }

    pub fn member_effort(name: &str, effort: Effort, ko: bool) -> String {
        if ko {
            format!("팀원 '{name}'의 AI는 이 노력을 받지 않아요: {}. 노력을 빼거나 그 AI가 받는 값을 쓰세요.", effort.as_str())
        } else {
            format!("The AI of team member '{name}' does not take the effort '{}'. Leave it out or use one that AI takes.", effort.as_str())
        }
    }

    pub fn team_card_open(ko: bool) -> String {
        if ko {
            "팀원 제안 카드가 이미 채팅에서 사용자의 답을 기다리고 있어요. 다시 보내지 말고, 답이 나면 결과가 메시지로 와요.".into()
        } else {
            "A team card already waits on the user in your chat. Do not send another; the result comes to you in a message.".into()
        }
    }

    pub fn team_lead_moved(ko: bool) -> String {
        if ko {
            "카드를 띄운 뒤 대표나 그룹이 바뀌어서 팀원을 만들지 않았어요. 아직 필요하면 지금 대표 봇이 다시 제안하세요.".into()
        } else {
            "The lead or its group changed after the card went up, so no team member was made. If they are still needed, the current lead can suggest them again.".into()
        }
    }

    pub fn sub_count(ko: bool) -> String {
        if ko {
            "서브 봇을 하나도 적지 않았어요. --member를 하나 이상 적고 다시 하세요.".into()
        } else {
            "No sub bot was named. Pass at least one --member and try again.".into()
        }
    }

    pub fn sub_name(name: &str, ko: bool) -> String {
        if ko {
            format!("이 서브 봇 이름은 쓸 수 없어요: '{name}'. 이름은 40자까지 영문·한글·일본어·한자·숫자와 빈칸 한 칸·- _ . · ' 만 쓰고, \"아무도 만들지 않기\"로 읽히면 안 돼요.")
        } else {
            format!("The sub bot name '{name}' cannot be used. Keep it to 40 characters of Latin, Hangul, Japanese or Han letters, digits, single spaces and - _ . · ' only, and do not make it read as \"None of them\".")
        }
    }

    pub fn sub_name_twice(name: &str, ko: bool) -> String {
        if ko {
            format!("서브 봇 이름이 두 번 나와요: '{name}'. 서브 봇마다 다른 이름을 쓰세요.")
        } else {
            format!("The sub bot name '{name}' comes twice. Give each sub bot its own name.")
        }
    }

    pub fn sub_task(name: &str, ko: bool) -> String {
        if ko {
            format!("서브 봇 '{name}'의 할 일이 비어 있어요. 무슨 일을 맡는지 한 줄로 적으세요.")
        } else {
            format!("The sub bot '{name}' has no job. Say in one line what it does.")
        }
    }

    pub fn sub_cli(name: &str, cli: &str, ko: bool) -> String {
        if ko {
            format!("서브 봇 '{name}'의 AI는 Crew가 모르는 값이에요: '{cli}'. grok, claude, codex, agy, gemini, copilot, opencode 중 하나를 쓰세요.")
        } else {
            format!("The sub bot '{name}' has an AI Crew does not know: '{cli}'. Use one of grok, claude, codex, agy, gemini, copilot, opencode.")
        }
    }

    pub fn sub_model(name: &str, model: &str, ko: bool) -> String {
        if ko {
            format!("서브 봇 '{name}'의 모델은 그 AI에서 Crew가 아는 모델이 아니에요: '{model}'. 모델을 빼면 기본 모델로 만들어요.")
        } else {
            format!("The sub bot '{name}' has a model Crew does not know for its AI: '{model}'. Leave the model out for the default one.")
        }
    }

    pub fn sub_effort_word(name: &str, word: &str, ko: bool) -> String {
        if ko {
            format!("서브 봇 '{name}'의 AI는 이 노력을 받지 않아요: '{word}'. 노력을 빼거나 그 AI가 받는 값을 쓰세요.")
        } else {
            format!("The AI of sub bot '{name}' does not take the effort '{word}'. Leave it out or use one that AI takes.")
        }
    }

    pub fn sub_effort(name: &str, effort: Effort, ko: bool) -> String {
        if ko {
            format!("서브 봇 '{name}'의 AI는 이 노력을 받지 않아요: {}. 노력을 빼거나 그 AI가 받는 값을 쓰세요.", effort.as_str())
        } else {
            format!("The AI of sub bot '{name}' does not take the effort '{}'. Leave it out or use one that AI takes.", effort.as_str())
        }
    }

    pub fn sub_card_open(ko: bool) -> String {
        if ko {
            "서브 봇 제안 카드가 이미 채팅에서 사용자의 답을 기다리고 있어요. 다시 보내지 말고, 답이 나면 결과가 메시지로 와요.".into()
        } else {
            "A sub-bot card already waits on the user in your chat. Do not send another; the result comes to you in a message.".into()
        }
    }

    pub fn sub_lead_moved(ko: bool) -> String {
        if ko {
            "카드를 띄운 뒤 대표나 그룹이 바뀌어서 서브 봇을 만들지 않았어요. 아직 필요하면 지금 대표 봇이 다시 요청하세요.".into()
        } else {
            "The lead or its group changed after the card went up, so no sub bot was made. If they are still needed, the current lead can ask again.".into()
        }
    }

    pub fn sub_user_not_here(ko: bool) -> String {
        if ko {
            "서브 봇을 여러 개 제안하는 건 그룹의 대표 봇이 하는 일이에요. 사용자는 crew agent add --sub --name으로 하나씩 만들 수 있어요.".into()
        } else {
            "Offering several sub bots is a group lead's job. The user makes one at a time with crew agent add --sub --name.".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::WorktreeChoice;

    fn group(id: &str, bots: &[&str], lead: Option<&str>) -> SidebarGroup {
        SidebarGroup {
            id: id.into(),
            name: id.into(),
            collapsed: false,
            items: bots.iter().map(|b| format!("agent:{b}")).collect(),
            path: None,
            lead: lead.map(Into::into),
            worktree: WorktreeChoice::On,
        }
    }

    fn sub(by: &str) -> Entry {
        Entry { sub: Some(Sub::new(by, 1)), ..Entry::default() }
    }

    /// Who leads is read from the groups each time: a new lead has it at
    /// once and the old one loses it; a lead another bot made is no lead.
    #[test]
    fn only_a_lead_no_bot_made_leads() {
        let groups = vec![group("g1", &["lead", "mate", "kid"], Some("lead")), group("g2", &["kid2"], Some("kid2"))];
        let mut book = Book::new();
        book.insert("kid".into(), sub("lead"));
        book.insert("kid2".into(), sub("lead"));
        assert!(leads(&book, &groups, "lead"));
        for id in ["mate", "kid", "kid2", "loose"] {
            assert!(!leads(&book, &groups, id), "{id}");
        }
        let moved = vec![group("g1", &["lead", "mate"], Some("mate"))];
        assert!(!leads(&book, &moved, "lead"));
        assert!(leads(&book, &moved, "mate"));
        // A lead that is not in its group is none.
        assert!(!leads(&book, &[group("g1", &["mate"], Some("lead"))], "lead"));
    }

    /// Rights an older Crew saved give nothing and take nothing: they are
    /// read for their clean-up only, and the next write leaves them out.
    #[test]
    fn old_rights_are_read_for_their_clean_up_only() {
        let every = r#"{"create":{"mode":"allow","scope":"all"},"edit":{"mode":"allow","scope":"all"},"delete":{"mode":"allow","scope":"all"}"#;
        let raw = format!(
            r#"{{"mate":{{"perms":{every},"archive_on_remove":false,"sub_idle_min":60}},"later":1}},"lead":{{"perms":{{"create":{{"mode":"deny"}}}}}},"plain":{{"perms":{every}}}}},"kid":{{"sub":{{"made_by":"lead"}},"perms":{every}}}}}}}"#
        );
        let book = parse(&raw).unwrap();
        let mate = &book["mate"];
        assert_eq!(mate.cleanup.as_ref().map(|c| (c.archive_on_remove, c.idle_min)), Some((false, 60)), "its clean-up is kept");
        assert_eq!(mate.rest.get("later"), Some(&serde_json::json!(1)));
        assert_eq!(book["lead"].cleanup, None, "a lead's old no is no clean-up either");
        assert_eq!(book["plain"].cleanup, None);
        assert!(book["kid"].sub.is_some());
        let groups = vec![group("g1", &["lead", "mate", "kid"], Some("lead"))];
        // The old rights change nothing: the lead still asks, the others may not.
        let me = |id: &'static str| Actor { id, group: Some("g1"), lead: leads(&book, &groups, id), sub: sub_of(&book, id).is_some() };
        let new = Target { id: "n", group: Some("g1"), ..Target::default() };
        assert_eq!(decide(&me("lead"), Action::Create, &new, true), Decision::Ask);
        for id in ["mate", "plain"] {
            for action in [Action::Create, Action::Edit, Action::Delete] {
                assert_eq!(decide(&me(id), action, &new, true), Decision::Deny(say::lead_only(action, true)), "{id} {action:?}");
            }
        }
        // Written back without them; an empty line goes.
        let back = serde_json::to_string(&book).unwrap();
        assert!(!back.contains("\"perms\"") && !back.contains("allow"), "{back}");
        assert!(back.contains("\"later\":1"), "{back}");
        let again = parse(&back).unwrap();
        assert_eq!(again["mate"].cleanup, mate.cleanup);
        crate::paths::testing::with_home("perms-old", || {
            std::fs::write(path(), &raw).unwrap();
            update(|_| ()).unwrap();
            let book = load();
            assert!(!book.contains_key("plain") && !book.contains_key("lead"), "nothing left of them");
            assert!(!std::fs::read_to_string(path()).unwrap().contains("perms"));
            assert_eq!(cleanup_of(&book, "mate").idle_min, 60);
        });
    }

    /// A maker's rest goes to the sub bots it made, not to others' or to
    /// those whose maker is gone; a line with no clean-up has the default.
    #[test]
    fn a_makers_rest_goes_to_its_sub_bots() {
        let mut book = Book::new();
        book.insert("kid".into(), sub("lead"));
        book.insert("other".into(), sub("mate"));
        let mut orphan = sub("lead");
        orphan.sub.as_mut().unwrap().maker_gone = true;
        book.insert("orphan".into(), orphan);
        assert_eq!(sub_idle_of(&book, "lead"), IDLE_MIN);
        assert!(cleanup_of(&book, "lead").archive_on_remove);
        book.insert("lead".into(), Entry { cleanup: Some(Cleanup { idle_min: 60, ..Cleanup::default() }), ..Entry::default() });
        assert_eq!(sub_idle_of(&book, "lead"), 60);
        set_sub_idle(&mut book, "lead", 60);
        assert_eq!(sub_of(&book, "kid").unwrap().idle_min, 60);
        assert_eq!(sub_of(&book, "other").unwrap().idle_min, IDLE_MIN);
        assert_eq!(sub_of(&book, "orphan").unwrap().idle_min, IDLE_MIN);
        // A clean-up with only one value written: the other is the default.
        let one = parse(r#"{"lead":{"cleanup":{"archive_on_remove":false}}}"#).unwrap();
        assert_eq!(cleanup_of(&one, "lead"), Cleanup { archive_on_remove: false, ..Cleanup::default() });
        let odd = parse(r#"{"a":{"cleanup":{"idle_min":0}},"b":{"cleanup":{"idle_min":99999}}}"#).unwrap();
        assert_eq!((cleanup_of(&odd, "a").idle_min, cleanup_of(&odd, "b").idle_min), (1, MAX_IDLE_MIN));
    }

    #[test]
    fn the_file_reads_old_and_missing_and_keeps_what_it_does_not_know() {
        assert!(parse("").unwrap().is_empty());
        assert!(parse("  \n").unwrap().is_empty());
        let book =
            parse(r#"{"b1":{"cleanup":{"idle_min":10,"soon":2},"later":1},"b2":{"sub":{"made_by":"b1","future":"x"}}}"#).unwrap();
        let c = book["b1"].cleanup.clone().unwrap();
        assert_eq!((c.archive_on_remove, c.idle_min), (true, 10));
        let s = book["b2"].sub.clone().unwrap();
        assert_eq!((s.made_by.as_str(), s.made_at, s.idle_min, s.task), ("b1", 0, IDLE_MIN, None));
        let back = serde_json::to_string(&book).unwrap();
        assert!(back.contains("\"later\":1") && back.contains("\"future\":\"x\"") && back.contains("\"soon\":2"), "{back}");
        assert!(parse("{nope").is_err());
    }

    #[test]
    fn the_file_is_written_only_when_it_can_be_read() {
        crate::paths::testing::with_home("perms-file", || {
            assert!(load().is_empty(), "no file is empty");
            update(|b| b.insert("b1".into(), sub("lead"))).unwrap();
            assert_eq!(sub_of(&load(), "b1").unwrap().made_by, "lead");
            forget("b1");
            assert!(load().is_empty());
            assert_eq!(std::fs::read_to_string(path()).unwrap().trim(), "{}");
            std::fs::write(path(), "{broken").unwrap();
            assert!(load().is_empty(), "a broken file reads as defaults");
            assert!(update(|b| b.insert("b2".into(), sub("x"))).is_err());
            assert_eq!(std::fs::read_to_string(path()).unwrap(), "{broken", "a broken file is left as it is");
        });
    }

    #[test]
    fn a_gone_maker_is_written_on_its_sub_bots_and_gone_bots_leave_the_file() {
        crate::paths::testing::with_home("perms-gone", || {
            update(|b| {
                b.insert("kid".into(), sub("lead"));
                b.insert("lead".into(), Entry { cleanup: Some(Cleanup { idle_min: 60, ..Cleanup::default() }), ..Entry::default() });
            })
            .unwrap();
            assert!(!std::fs::read_to_string(path()).unwrap().contains("maker_gone"), "not written until true");
            forget("lead");
            let book = load();
            assert!(!book.contains_key("lead"));
            assert!(book["kid"].sub.as_ref().unwrap().maker_gone);
            // A bot given the id later does not take the line back.
            update(|b| b.insert("kid2".into(), sub("lead"))).unwrap();
            update(|b| b.insert("ghost".into(), sub("nobody"))).unwrap();
            assert_eq!(prune(|id| id != "ghost" && id != "nobody").unwrap(), 1);
            let book = load();
            assert!(!book.contains_key("ghost"));
            assert!(!book["kid2"].sub.as_ref().unwrap().maker_gone, "its maker is here");
            assert_eq!(prune(|id| id != "ghost").unwrap(), 0, "nothing more to do");
        });
    }

    fn actor<'a>(id: &'a str, group: Option<&'a str>, lead: bool, sub: bool) -> Actor<'a> {
        Actor { id, group, lead, sub }
    }

    /// The whole rule: a lead asks to make a bot in its group and changes
    /// and removes its own sub bots at once; a plain bot, a sub bot and a
    /// lead another bot made do none of it.
    #[test]
    fn decide_is_the_lead_rule() {
        let mine = Target { id: "kid", group: Some("g1"), made_by: Some("me"), rep: false };
        let moved = Target { id: "kid2", group: Some("g2"), made_by: Some("me"), rep: false };
        let mate = Target { id: "mate", group: Some("g1"), made_by: None, rep: false };
        let theirs = Target { id: "their", group: Some("g1"), made_by: Some("mate"), rep: false };
        let far = Target { id: "far", group: Some("g2"), made_by: None, rep: false };
        let here = Target { id: "n", group: Some("g1"), ..Target::default() };
        let there = Target { id: "n", group: Some("g2"), ..Target::default() };
        let loose = Target { id: "n", group: None, ..Target::default() };
        let lead = actor("me", Some("g1"), true, false);
        assert_eq!(decide(&lead, Action::Create, &here, true), Decision::Ask);
        assert_eq!(decide(&lead, Action::Create, &there, true), Decision::Deny(say::own_group_only(true)));
        assert_eq!(decide(&lead, Action::Create, &loose, true), Decision::Deny(say::own_group_only(true)));
        // Settings: its own sub bots at once, any other bot with a yes.
        assert_eq!(decide(&lead, Action::Settings, &mine, true), Decision::Go);
        assert_eq!(decide(&lead, Action::Settings, &moved, true), Decision::Go);
        for t in [&mate, &theirs, &far] {
            assert_eq!(decide(&lead, Action::Settings, t, true), Decision::Ask, "{}", t.id);
        }
        for me in [actor("me", Some("g1"), false, false), actor("me", None, false, false), actor("me", Some("g1"), false, true)] {
            for t in [&mine, &mate, &far] {
                assert_eq!(decide(&me, Action::Settings, t, true), Decision::Deny(say::lead_only(Action::Settings, true)), "{}", t.id);
            }
        }
        for action in [Action::Edit, Action::Delete] {
            assert_eq!(decide(&lead, action, &mine, true), Decision::Go, "{action:?}");
            assert_eq!(decide(&lead, action, &moved, true), Decision::Go, "its own sub bot, wherever it is: {action:?}");
            for t in [&mate, &theirs, &far] {
                assert_eq!(decide(&lead, action, t, true), Decision::Deny(say::not_its_sub(action, t.id, true)), "{action:?} {}", t.id);
            }
        }
        // Everyone else: nothing, whatever the target.
        for me in [actor("me", Some("g1"), false, false), actor("me", None, false, false)] {
            for action in [Action::Create, Action::Edit, Action::Delete] {
                for t in [&mine, &mate, &here] {
                    assert_eq!(decide(&me, action, t, true), Decision::Deny(say::lead_only(action, true)), "{action:?} {}", t.id);
                }
            }
        }
        let sub = actor("me", Some("g1"), false, true);
        assert_eq!(decide(&sub, Action::Create, &here, true), Decision::Deny(say::sub_cannot_create(true)));
        assert_eq!(decide(&sub, Action::Delete, &mine, true), Decision::Deny(say::lead_only(Action::Delete, true)));
    }

    #[test]
    fn a_rep_is_never_removed() {
        let lead = actor("me", Some("g1"), true, false);
        let rep = Target { id: "rep", group: Some("g1"), made_by: Some("me"), rep: true };
        assert_eq!(decide(&lead, Action::Delete, &rep, true), Decision::Deny(say::rep_stays("rep", true)));
        assert_eq!(decide(&lead, Action::Edit, &rep, true), Decision::Go, "a rep may still be changed");
    }

    #[test]
    fn a_denial_says_why_and_how_in_whole_sentences() {
        assert_eq!(
            say::lead_only(Action::Create, true),
            "대표 봇만 서브 봇을 만들 수 있어요. 봇이 더 필요하면 사용자에게 부탁하세요. 사용자는 Crew 창에서 봇을 만들 수 있어요."
        );
        assert_eq!(
            say::not_its_sub(Action::Delete, "개발자", true),
            "개발자는 이 봇이 만든 서브 봇이 아니라서 지울 수 없어요. 대표 봇은 자기가 만든 서브 봇만 지울 수 있고, 다른 봇은 사용자가 Crew 창에서 지워요."
        );
        for ko in [true, false] {
            let mut lines = vec![
                say::own_group_only(ko),
                say::unseen_name(ko),
                say::no_group_archive(ko),
                say::no_bot_archive(ko),
                say::sub_cannot_create(ko),
                say::rep_stays("x", ko),
                say::custom_cmd(ko),
                say::sub_count(ko),
                say::sub_name("x", ko),
                say::sub_name_twice("x", ko),
                say::sub_task("x", ko),
                say::sub_cli("x", "nope", ko),
                say::sub_model("x", "nope", ko),
                say::sub_effort("x", Effort::Low, ko),
                say::sub_card_open(ko),
                say::sub_lead_moved(ko),
                say::sub_user_not_here(ko),
                say::clone_self_only(ko),
                say::no_group_add(ko),
                say::busy("x", ko),
                say::id_taken("x", ko),
                say::too_many_cards(ko),
                say::not_kept(ko),
                say::mine_needs_bot(ko),
                say::no_group_of_mine(ko),
                say::group_archived("g1", ko),
                say::task_needs_sub(ko),
                say::sub_needs_group(ko),
                say::sub_needs_lead("g1", ko),
                say::lead_is_sub("x", ko),
                say::move_out_of_reach(ko),
                say::unknown_group("g1", ko),
                say::group_id_empty(ko),
                say::rep_stays_put("x", ko),
                say::lead_stays(ko),
            ];
            lines.push(say::lead_only(Action::Settings, ko));
            for action in [Action::Create, Action::Edit, Action::Delete] {
                lines.push(say::lead_only(action, ko));
                lines.push(say::not_its_sub(action, "x", ko));
            }
            for line in lines {
                assert!(line.ends_with('.'), "{line}");
                assert!(!line.contains("권한") && !line.contains("Permissions"), "no tab to point at: {line}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn caps_hold_model_effort_and_folder_to_the_maker() {
        let dir = std::env::temp_dir().join(format!("crew-caps-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("work")).unwrap();
        let caps = Caps {
            maker: "lead".into(),
            model: Some("sonnet".into()),
            effort: Some(Effort::Medium),
            default_model: Some("haiku".into()),
            default_effort: Some(Effort::High),
            folders: vec![dir.join("work")],
        };
        assert!(caps.model(None, true).is_ok());
        assert!(caps.model(Some("sonnet"), true).is_ok());
        assert!(caps.model(Some("haiku"), true).is_ok(), "the user's default");
        assert_eq!(caps.model(Some("opus"), true), Err(say::model_cap("lead", Some("sonnet"), true)));
        assert!(caps.effort(Some(Effort::Low), true).is_ok());
        assert!(caps.effort(Some(Effort::Medium), true).is_ok());
        assert!(caps.effort(Some(Effort::High), true).is_ok(), "the user's default");
        let plain = Caps { default_effort: None, ..caps.clone() };
        assert!(plain.effort(Some(Effort::High), true).is_err());
        // Every effort a CLI takes has its place: none and minimal sit under
        // low, xhigh, max and ultra over high.
        assert!(caps.effort(Some(Effort::Off), true).is_ok());
        assert!(caps.effort(Some(Effort::Minimal), true).is_ok());
        for over in [Effort::Xhigh, Effort::Max, Effort::Ultra] {
            assert!(caps.effort(Some(over), true).is_err(), "{over:?}");
        }
        let w = dir.join("work");
        assert!(caps.folder(None, None, true).is_ok());
        assert!(caps.folder(Some(&w.display().to_string()), None, true).is_ok());
        assert!(caps.folder(Some(&w.join("new/deeper").display().to_string()), None, true).is_ok(), "not made yet");
        assert!(caps.folder(Some(&w.join("../escape").display().to_string()), None, true).is_err());
        assert!(caps.folder(Some(&dir.display().to_string()), None, true).is_err());
        assert!(caps.folder(Some("/etc"), None, true).is_err());
        assert!(caps.folder(Some("relative/x"), None, true).is_err());
        assert!(caps.folder(Some("/tmp/crew-demo/kid"), Some("/tmp/crew-demo/kid"), true).is_ok(), "its own demo folder");
        // A link out of the folder is where it leads.
        let link = w.join("out");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink("/etc", &link).unwrap();
        assert!(!under(&link.join("x"), &w), "a link out of the folder");
        assert!(under(&w.join("x"), &w));
        assert!(
            caps.folder(Some("/private/tmp/crew-demo/kid"), Some("/tmp/crew-demo/kid"), true).is_ok(),
            "/tmp is /private/tmp"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
