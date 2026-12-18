//! Who may make, change and remove bots, kept per bot in `perms.json`.
//!
//! A bot's three rights (make, change, remove) each have a way (do it, ask
//! the user on a card, or not at all) and a reach (the sub bots it made, its
//! group's bots, or every bot). A bot nobody set has defaults worked out as
//! it is read and never written: a group's lead asks before it makes a bot
//! and may change and remove the sub bots it made; any other bot may do
//! none of it. Only the user changes them (`Request::SetPerms`).
//!
//! The file also says which bots a bot made (`sub`). It is apart from
//! `agents.json` so an older Crew, which rewrites that file with the fields
//! it knows, leaves it alone.
//!
//! `decide` is the whole rule for one bot and one target, with no files.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::config::Effort;
use crate::groups::SidebarGroup;

/// How long a sub bot rests before Crew may clear it away, by default.
pub const IDLE_MIN: u32 = 30;
/// The longest rest the user may give a maker's sub bots: a day, which is
/// as long as a sub bot lives anyway.
pub const MAX_IDLE_MIN: u32 = 24 * 60;
/// Sub bots one bot may have at a time.
pub const MAX_SUBS_PER_BOT: usize = 3;
/// Sub bots of one group at a time.
pub const MAX_SUBS_PER_GROUP: usize = 8;
/// The least time between two bots one bot makes.
pub const CREATE_GAP_MS: u64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Allow,
    Ask,
    Deny,
}

/// What a right reaches. For making a bot it is where the bot goes: `own`
/// and `group` are the maker's own group, `all` any group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Own,
    Group,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub mode: Mode,
    #[serde(default = "own")]
    pub scope: Scope,
}

fn own() -> Scope {
    Scope::Own
}

impl Rule {
    pub const DENY: Rule = Rule { mode: Mode::Deny, scope: Scope::Own };

    fn deny() -> Rule {
        Rule::DENY
    }
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Perms {
    #[serde(default = "Rule::deny")]
    pub create: Rule,
    #[serde(default = "Rule::deny")]
    pub edit: Rule,
    #[serde(default = "Rule::deny")]
    pub delete: Rule,
    /// A sub bot this one removes has its chat kept first.
    #[serde(default = "yes")]
    pub archive_on_remove: bool,
    /// Minutes a sub bot this one makes may rest before Crew clears it away.
    /// Copied to each of its sub bots (`Sub.idle_min`) when they are made
    /// and whenever the user changes it.
    #[serde(default = "idle_min")]
    pub sub_idle_min: u32,
    /// Fields a later Crew wrote, kept as they are.
    #[serde(flatten)]
    pub rest: BTreeMap<String, serde_json::Value>,
}

impl Perms {
    /// A bot with no rights over other bots.
    pub fn none() -> Perms {
        Perms {
            create: Rule::DENY,
            edit: Rule::DENY,
            delete: Rule::DENY,
            archive_on_remove: true,
            sub_idle_min: IDLE_MIN,
            rest: BTreeMap::new(),
        }
    }

    /// A group's lead: asks before it makes a bot in its group, and changes
    /// and removes the sub bots it made.
    pub fn lead() -> Perms {
        Perms {
            create: Rule { mode: Mode::Ask, scope: Scope::Group },
            edit: Rule { mode: Mode::Allow, scope: Scope::Own },
            delete: Rule { mode: Mode::Allow, scope: Scope::Own },
            ..Perms::none()
        }
    }

    pub fn rule(&self, action: Action) -> Rule {
        match action {
            Action::Create => self.create,
            Action::Edit => self.edit,
            Action::Delete => self.delete,
        }
    }
}

/// The two ways the window offers: what a bot may do to other bots, as one
/// pick. The rights underneath stay three (`Perms`); a saved set that is
/// neither of these is shown as no pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// Makes, changes and removes no bot: a plain bot's defaults.
    Alone,
    /// Asks the user on a card before it makes a sub bot in its group, and
    /// changes and removes the sub bots it made: a lead's defaults.
    WithSubs,
}

impl Preset {
    pub const ALL: [Preset; 2] = [Preset::Alone, Preset::WithSubs];

    /// The pick `perms` is, by its three rights alone. A right with no way
    /// is none whatever its reach.
    pub fn from_perms(perms: &Perms) -> Option<Preset> {
        let same = |a: Rule, b: Rule| a == b || (a.mode == Mode::Deny && b.mode == Mode::Deny);
        Preset::ALL.into_iter().find(|p| {
            let want = p.rules();
            same(perms.create, want.create) && same(perms.edit, want.edit) && same(perms.delete, want.delete)
        })
    }

    /// `base` with this pick's three rights; the rest of it as it was.
    pub fn apply(self, base: &Perms) -> Perms {
        let want = self.rules();
        Perms { create: want.create, edit: want.edit, delete: want.delete, ..base.clone() }
    }

    /// This pick's rights, the rest as a bot nobody set.
    pub fn to_perms(self) -> Perms {
        self.rules()
    }

    fn rules(self) -> Perms {
        match self {
            Preset::Alone => Perms::none(),
            Preset::WithSubs => Perms::lead(),
        }
    }
}

/// Sub bots `maker` made, still its: each takes `minutes` as its rest.
pub fn set_sub_idle(book: &mut Book, maker: &str, minutes: u32) {
    for sub in book.values_mut().filter_map(|e| e.sub.as_mut()) {
        if sub.made_by == maker && !sub.maker_gone {
            sub.idle_min = minutes;
        }
    }
}

/// The rest `maker`'s sub bots get: what the user saved for it, or the
/// default. A lead's defaults and a plain bot's have the same.
pub fn sub_idle_of(book: &Book, maker: &str) -> u32 {
    book.get(maker).and_then(|e| e.perms.as_ref()).map_or(IDLE_MIN, |p| p.sub_idle_min)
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
    #[serde(flatten)]
    pub rest: BTreeMap<String, serde_json::Value>,
}

fn idle_min() -> u32 {
    IDLE_MIN
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Sub {
    pub fn new(made_by: &str, made_at: u64) -> Sub {
        Sub { made_by: made_by.to_string(), made_at, task: None, idle_min: IDLE_MIN, maker_gone: false, rest: BTreeMap::new() }
    }
}

/// One bot's line in `perms.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<Sub>,
    /// Set by the user. None: the defaults, worked out when read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perms: Option<Perms>,
    #[serde(flatten)]
    pub rest: BTreeMap<String, serde_json::Value>,
}

impl Entry {
    fn is_empty(&self) -> bool {
        self.sub.is_none() && self.perms.is_none() && self.rest.is_empty()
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
    Ok(serde_json::from_str(raw)?)
}

/// The file as it is. One that cannot be read is said in the log and read
/// as empty: every bot then has its defaults, which give no more than before.
pub fn load() -> Book {
    match std::fs::read_to_string(path()) {
        Ok(raw) => parse(&raw).unwrap_or_else(|err| {
            eprintln!("[crew] perms.json: {err:#}; every bot has its defaults");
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
        book.remove(id);
        for sub in book.values_mut().filter_map(|e| e.sub.as_mut()).filter(|s| s.made_by == id) {
            sub.maker_gone = true;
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
        book.retain(|id, _| here(id));
        for sub in book.values_mut().filter_map(|e| e.sub.as_mut()) {
            if !here(&sub.made_by) {
                sub.maker_gone = true;
            }
        }
        before - book.len()
    })
}

pub fn is_lead(groups: &[SidebarGroup], id: &str) -> bool {
    groups.iter().any(|g| g.lead.as_deref() == Some(id) && crate::groups::holds(g, id))
}

/// The rights `id` has now: the user's, or the defaults. A bot another bot
/// made starts with none, whatever its maker has.
pub fn effective(book: &Book, groups: &[SidebarGroup], id: &str) -> Perms {
    let entry = book.get(id);
    if let Some(perms) = entry.and_then(|e| e.perms.clone()) {
        return perms;
    }
    if entry.is_some_and(|e| e.sub.is_some()) {
        return Perms::none();
    }
    if is_lead(groups, id) {
        Perms::lead()
    } else {
        Perms::none()
    }
}

pub fn sub_of<'a>(book: &'a Book, id: &str) -> Option<&'a Sub> {
    book.get(id).and_then(|e| e.sub.as_ref())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Create,
    Edit,
    Delete,
}

/// The bot asking, as the daemon knows it from its process.
#[derive(Debug, Clone)]
pub struct Actor<'a> {
    pub id: &'a str,
    pub perms: Perms,
    pub group: Option<&'a str>,
    /// Another bot made it.
    pub sub: bool,
}

/// What it would act on. For a new bot, `id` is its name and `group` is
/// where it would go.
#[derive(Debug, Clone, Default)]
pub struct Target<'a> {
    pub id: &'a str,
    pub group: Option<&'a str>,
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

/// Whether `me` may do `action` to `target`.
pub fn decide(me: &Actor, action: Action, target: &Target, ko: bool) -> Decision {
    if action == Action::Create && me.sub {
        return Decision::Deny(say::sub_cannot_create(ko));
    }
    if action == Action::Delete && target.rep {
        return Decision::Deny(say::rep_stays(target.id, ko));
    }
    let rule = me.perms.rule(action);
    if rule.mode == Mode::Deny {
        return Decision::Deny(say::no_right(action, ko));
    }
    let same_group = me.group.is_some() && target.group == me.group;
    let reached = match action {
        Action::Create => match rule.scope {
            Scope::Own | Scope::Group => target.group == me.group,
            Scope::All => true,
        },
        Action::Edit | Action::Delete => {
            let made = target.made_by == Some(me.id);
            match rule.scope {
                Scope::Own => made,
                Scope::Group => made || same_group,
                Scope::All => true,
            }
        }
    };
    if !reached {
        return Decision::Deny(say::out_of_reach(action, target.id, rule.scope, ko));
    }
    match rule.mode {
        Mode::Allow => Decision::Go,
        Mode::Ask => Decision::Ask,
        Mode::Deny => unreachable!("handled above"),
    }
}

/// One answer for a request on several bots: any no is a no, then any ask.
pub fn combine(decisions: impl IntoIterator<Item = Decision>) -> Decision {
    let mut out = Decision::Go;
    for d in decisions {
        match d {
            Decision::Deny(_) => return d,
            Decision::Ask => out = Decision::Ask,
            Decision::Go => {}
        }
    }
    out
}

/// Whether `me` may make one more bot now. `subs` are the sub bots that
/// still exist, by id; `last_made` is when `me` last made one.
pub fn room_to_create(
    me: &str,
    me_group: Option<&str>,
    subs: &[(&str, &Sub)],
    groups: &[SidebarGroup],
    last_made: Option<u64>,
    now: u64,
    ko: bool,
) -> Result<(), String> {
    let mine = subs.iter().filter(|(_, s)| s.made_by == me).count();
    if mine >= MAX_SUBS_PER_BOT {
        return Err(say::too_many_mine(ko));
    }
    if let Some(group) = me_group {
        let in_group = |bot: &str| crate::groups::group_of(groups, bot).is_some_and(|g| g.id == group);
        let theirs = subs.iter().filter(|(id, s)| in_group(id) || in_group(&s.made_by)).count();
        if theirs >= MAX_SUBS_PER_GROUP {
            return Err(say::too_many_in_group(ko));
        }
    }
    if let Some(at) = last_made {
        let since = now.saturating_sub(at);
        if since < CREATE_GAP_MS {
            let wait = (CREATE_GAP_MS - since).div_ceil(1000);
            return Err(say::too_soon(wait, ko));
        }
    }
    Ok(())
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
    let real = |p: &Path| -> Option<PathBuf> {
        // A folder not made yet: its nearest parent that is there.
        let mut at = p.to_path_buf();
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
    };
    match (real(path), real(root)) {
        (Some(p), Some(r)) => p.starts_with(r),
        _ => false,
    }
}

/// The words a bot reads when it may not. Each says why and what would let
/// it, in whole sentences.
pub mod say {
    use super::{Action, Scope};
    use crate::config::Effort;

    fn what(action: Action, ko: bool) -> &'static str {
        match (action, ko) {
            (Action::Create, true) => "봇을 만들",
            (Action::Edit, true) => "다른 봇을 고칠",
            (Action::Delete, true) => "봇을 지울",
            (Action::Create, false) => "make bots",
            (Action::Edit, false) => "change other bots",
            (Action::Delete, false) => "remove bots",
        }
    }

    pub fn no_right(action: Action, ko: bool) -> String {
        if ko {
            format!("이 봇은 {} 수 없어요. 사용자가 봇 설정 › 권한에서 허용해야 해요.", what(action, ko))
        } else {
            format!("This bot may not {}. The user has to allow it in the bot's settings › Permissions.", what(action, ko))
        }
    }

    fn reach(scope: Scope, ko: bool) -> &'static str {
        match (scope, ko) {
            (Scope::Own, true) => "이 봇이 만든 서브 봇",
            (Scope::Group, true) => "이 봇의 그룹",
            (Scope::All, true) => "모든 봇",
            (Scope::Own, false) => "the sub bots it made",
            (Scope::Group, false) => "its own group",
            (Scope::All, false) => "every bot",
        }
    }

    pub fn out_of_reach(action: Action, target: &str, scope: Scope, ko: bool) -> String {
        match (action, ko) {
            (Action::Create, true) => {
                "이 봇은 자기 그룹에만 봇을 만들 수 있어요. 다른 그룹에 만들려면 사용자가 봇 설정 › 권한에서 범위를 넓혀야 해요.".to_string()
            }
            (Action::Create, false) => {
                "This bot may make bots in its own group only. The user has to widen that in the bot's settings › Permissions.".to_string()
            }
            (_, true) => format!(
                "이 봇은 {target}에 손댈 수 없어요. 이 봇이 {} 수 있는 범위는 {}까지예요. 넓히려면 사용자가 봇 설정 › 권한에서 바꿔야 해요.",
                what(action, ko),
                reach(scope, ko)
            ),
            (_, false) => format!(
                "This bot may not touch {target}: it may {} only within {}. The user can widen that in the bot's settings › Permissions.",
                what(action, ko),
                reach(scope, ko)
            ),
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

    pub fn too_many_mine(ko: bool) -> String {
        if ko {
            format!(
                "서브 봇은 한 번에 {}개까지 둘 수 있어요. 일을 마친 서브 봇을 crew agent remove로 지운 뒤 다시 만드세요.",
                super::MAX_SUBS_PER_BOT
            )
        } else {
            format!(
                "A bot may have {} sub bots at a time. Remove one that has finished with crew agent remove, then make the new one.",
                super::MAX_SUBS_PER_BOT
            )
        }
    }

    pub fn too_many_in_group(ko: bool) -> String {
        if ko {
            format!("한 그룹의 서브 봇은 {}개까지예요. 일을 마친 서브 봇을 지운 뒤 다시 만드세요.", super::MAX_SUBS_PER_GROUP)
        } else {
            format!(
                "A group may have {} sub bots at a time. Remove one that has finished, then make the new one.",
                super::MAX_SUBS_PER_GROUP
            )
        }
    }

    pub fn too_soon(secs: u64, ko: bool) -> String {
        if ko {
            format!("봇은 1분에 하나만 만들 수 있어요. {secs}초 뒤에 다시 하세요.")
        } else {
            format!("A bot may make one bot a minute. Try again in {secs} seconds.")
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
            "이 봇은 자기 그룹으로만 봇을 옮길 수 있어요. 다른 그룹으로 옮기려면 사용자가 봇 설정 › 권한에서 고치기 범위를 모든 봇으로 넓혀야 해요.".into()
        } else {
            "This bot may move bots into its own group only. The user has to widen its change reach to every bot in the bot's settings › Permissions.".into()
        }
    }

    pub fn group_id_empty(ko: bool) -> String {
        if ko {
            "그룹 id가 비어 있어요. crew group list로 확인해 넣으세요.".into()
        } else {
            "The group id is empty. Pass one from crew group list.".into()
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

    pub fn rep_group_closed(ko: bool) -> String {
        if ko {
            "그 그룹에는 라우터 대표 봇이 있어서 다른 PC가 그 그룹의 봇에게 일을 맡겨요. 그래서 봇은 다른 그룹에서 그 그룹으로 봇을 넣거나 만들 수 없어요. 사용자가 창에서 해야 해요.".into()
        } else {
            "That group holds a router representative, so other PCs hand work to its bots. A bot from another group may not put or make bots in it; the user does that in the window.".into()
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

    /// The defaults table: a plain bot has no rights, a lead asks to make and
    /// changes and removes its own sub bots, and a sub bot has none even when
    /// it leads.
    #[test]
    fn defaults_follow_the_lead_and_are_never_inherited() {
        let groups = vec![group("g1", &["lead", "mate", "kid"], Some("lead")), group("g2", &["kid2"], Some("kid2"))];
        let mut book = Book::new();
        book.insert("kid".into(), sub("lead"));
        book.insert("kid2".into(), sub("lead"));
        assert_eq!(effective(&book, &groups, "mate"), Perms::none());
        assert_eq!(effective(&book, &groups, "loose"), Perms::none());
        let lead = effective(&book, &groups, "lead");
        assert_eq!(lead.create, Rule { mode: Mode::Ask, scope: Scope::Group });
        assert_eq!(lead.edit, Rule { mode: Mode::Allow, scope: Scope::Own });
        assert_eq!(lead.delete, Rule { mode: Mode::Allow, scope: Scope::Own });
        assert!(lead.archive_on_remove);
        assert_eq!(effective(&book, &groups, "kid"), Perms::none(), "a sub bot does not take its maker's");
        assert_eq!(effective(&book, &groups, "kid2"), Perms::none(), "a sub bot that leads still has none");
        // The lead moves: the defaults move with it.
        let moved = vec![group("g1", &["lead", "mate"], Some("mate"))];
        assert_eq!(effective(&book, &moved, "lead"), Perms::none());
        assert_eq!(effective(&book, &moved, "mate"), Perms::lead());
        // What the user saved wins, and stays when the lead moves.
        let mut saved = Perms::none();
        saved.delete = Rule { mode: Mode::Ask, scope: Scope::All };
        book.insert("mate".into(), Entry { perms: Some(saved.clone()), ..Entry::default() });
        assert_eq!(effective(&book, &groups, "mate"), saved);
        assert_eq!(effective(&book, &moved, "mate"), saved);
    }

    /// The window's two picks and the values under them: a plain bot's
    /// defaults are `Alone`, a lead's `WithSubs`; full rights over every bot
    /// and any other mix are no pick, and so is an old or partial line.
    #[test]
    fn a_preset_is_read_from_the_rights_and_written_back_as_them() {
        let groups = vec![group("g1", &["lead", "mate"], Some("lead"))];
        let book = Book::new();
        assert_eq!(Preset::from_perms(&effective(&book, &groups, "mate")), Some(Preset::Alone));
        assert_eq!(Preset::from_perms(&effective(&book, &groups, "loose")), Some(Preset::Alone));
        assert_eq!(Preset::from_perms(&effective(&book, &groups, "lead")), Some(Preset::WithSubs));
        let every = Rule { mode: Mode::Allow, scope: Scope::All };
        assert_eq!(Preset::from_perms(&Perms { create: every, edit: every, delete: every, ..Perms::none() }), None);
        // A deny is a deny whatever its reach.
        let wide_deny = Rule { mode: Mode::Deny, scope: Scope::All };
        assert_eq!(Preset::from_perms(&Perms { edit: wide_deny, ..Perms::none() }), Some(Preset::Alone));
        // One right off is no pick.
        let allow_make = Perms { create: Rule { mode: Mode::Allow, scope: Scope::Group }, ..Perms::lead() };
        assert_eq!(Preset::from_perms(&allow_make), None);
        assert_eq!(Preset::from_perms(&Perms { delete: Rule { mode: Mode::Ask, scope: Scope::Own }, ..Perms::lead() }), None);
        // An older line with only one right written.
        let old: Perms = serde_json::from_str(r#"{"create":{"mode":"ask","scope":"group"}}"#).unwrap();
        assert_eq!(Preset::from_perms(&old), None);
        let old: Perms = serde_json::from_str(r#"{"create":{"mode":"ask"}}"#).unwrap();
        assert_eq!(Preset::from_perms(&old), None, "a missing scope is the narrowest, not the group");
        // Written back: the three rights, the rest kept.
        for p in Preset::ALL {
            assert_eq!(Preset::from_perms(&p.to_perms()), Some(p));
        }
        assert_eq!(Preset::Alone.to_perms(), Perms::none());
        assert_eq!(Preset::WithSubs.to_perms(), Perms::lead());
        let base = Perms { archive_on_remove: false, sub_idle_min: 10, ..allow_make };
        let applied = Preset::WithSubs.apply(&base);
        assert_eq!((applied.create, applied.edit, applied.delete), (Perms::lead().create, Perms::lead().edit, Perms::lead().delete));
        assert_eq!((applied.archive_on_remove, applied.sub_idle_min), (false, 10));
        assert_eq!(serde_json::to_string(&Preset::WithSubs).unwrap(), "\"with_subs\"");
        assert_eq!(serde_json::from_str::<Preset>("\"alone\"").unwrap(), Preset::Alone);
    }

    /// A maker's rest goes to the sub bots it made, not to others' or to
    /// those whose maker is gone; a line with no rest has the default.
    #[test]
    fn a_makers_rest_goes_to_its_sub_bots() {
        let mut book = Book::new();
        book.insert("kid".into(), sub("lead"));
        book.insert("other".into(), sub("mate"));
        let mut orphan = sub("lead");
        orphan.sub.as_mut().unwrap().maker_gone = true;
        book.insert("orphan".into(), orphan);
        assert_eq!(sub_idle_of(&book, "lead"), IDLE_MIN);
        book.insert("lead".into(), Entry { perms: Some(Perms { sub_idle_min: 60, ..Perms::lead() }), ..Entry::default() });
        assert_eq!(sub_idle_of(&book, "lead"), 60);
        set_sub_idle(&mut book, "lead", 60);
        assert_eq!(sub_of(&book, "kid").unwrap().idle_min, 60);
        assert_eq!(sub_of(&book, "other").unwrap().idle_min, IDLE_MIN);
        assert_eq!(sub_of(&book, "orphan").unwrap().idle_min, IDLE_MIN);
        // An older file has no rest on its rights: the default.
        let old = parse(r#"{"lead":{"perms":{"create":{"mode":"ask","scope":"group"},"archive_on_remove":false}}}"#).unwrap();
        let p = old["lead"].perms.clone().unwrap();
        assert_eq!((p.sub_idle_min, p.archive_on_remove), (IDLE_MIN, false));
        assert!(serde_json::to_string(&p).unwrap().contains("\"sub_idle_min\":30"));
    }

    #[test]
    fn the_file_reads_old_and_missing_and_keeps_what_it_does_not_know() {
        assert!(parse("").unwrap().is_empty());
        assert!(parse("  \n").unwrap().is_empty());
        let book =
            parse(r#"{"b1":{"perms":{"create":{"mode":"ask"}},"later":1},"b2":{"sub":{"made_by":"b1","future":"x"}}}"#).unwrap();
        let p = book["b1"].perms.clone().unwrap();
        assert_eq!(p.create, Rule { mode: Mode::Ask, scope: Scope::Own }, "a missing scope is the narrowest");
        assert_eq!(p.edit, Rule::DENY, "a missing right is no right");
        assert!(p.archive_on_remove);
        let s = book["b2"].sub.clone().unwrap();
        assert_eq!((s.made_by.as_str(), s.made_at, s.idle_min, s.task), ("b1", 0, IDLE_MIN, None));
        let back = serde_json::to_string(&book).unwrap();
        assert!(back.contains("\"later\":1") && back.contains("\"future\":\"x\""), "{back}");
        assert!(parse("{nope").is_err());
        let rule: Rule = serde_json::from_str(r#"{"mode":"allow","scope":"all"}"#).unwrap();
        assert_eq!(rule, Rule { mode: Mode::Allow, scope: Scope::All });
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
                b.insert("lead".into(), Entry { perms: Some(Perms::lead()), ..Entry::default() });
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

    fn actor<'a>(id: &'a str, perms: Perms, group: Option<&'a str>) -> Actor<'a> {
        Actor { id, perms, group, sub: false }
    }

    fn rule(mode: Mode, scope: Scope) -> Rule {
        Rule { mode, scope }
    }

    fn all(r: Rule) -> Perms {
        Perms { create: r, edit: r, delete: r, ..Perms::none() }
    }

    /// Every way and reach, for each right, on a bot the asker made, one in
    /// its group, and one elsewhere.
    #[test]
    fn decide_covers_every_way_and_reach() {
        let mine = Target { id: "kid", group: Some("other"), made_by: Some("me"), rep: false };
        let mate = Target { id: "mate", group: Some("g1"), made_by: None, rep: false };
        let far = Target { id: "far", group: Some("g2"), made_by: Some("someone"), rep: false };
        let loose = Target { id: "loose", group: None, made_by: None, rep: false };
        for mode in [Mode::Allow, Mode::Ask, Mode::Deny] {
            for scope in [Scope::Own, Scope::Group, Scope::All] {
                let me = actor("me", all(rule(mode, scope)), Some("g1"));
                let yes = match mode {
                    Mode::Allow => Decision::Go,
                    Mode::Ask => Decision::Ask,
                    Mode::Deny => Decision::Deny(String::new()),
                };
                let check = |action: Action, target: &Target, reached: bool| {
                    let got = decide(&me, action, target, true);
                    match (&yes, reached) {
                        (Decision::Deny(_), _) => {
                            assert_eq!(
                                got,
                                Decision::Deny(say::no_right(action, true)),
                                "{mode:?} {scope:?} {action:?} {}",
                                target.id
                            )
                        }
                        (_, true) => {
                            assert_eq!(got, yes, "{mode:?} {scope:?} {action:?} {}", target.id)
                        }
                        (_, false) => assert!(
                            matches!(&got, Decision::Deny(m) if m.contains("범위") || m.contains("자기 그룹")),
                            "{mode:?} {scope:?} {action:?} {}: {got:?}",
                            target.id
                        ),
                    }
                };
                for action in [Action::Edit, Action::Delete] {
                    check(action, &mine, true);
                    check(action, &mate, scope != Scope::Own);
                    check(action, &far, scope == Scope::All);
                    check(action, &loose, scope == Scope::All);
                }
                // Making a bot: in its own group always, elsewhere with `all`.
                check(Action::Create, &Target { id: "new", group: Some("g1"), ..Target::default() }, true);
                check(Action::Create, &Target { id: "new", group: Some("g2"), ..Target::default() }, scope == Scope::All);
            }
        }
        // A loose bot's own "group" is none: it makes bots loose.
        let loose_me = actor("me", all(rule(Mode::Allow, Scope::Group)), None);
        assert_eq!(decide(&loose_me, Action::Create, &Target { id: "n", ..Target::default() }, true), Decision::Go);
        // A loose bot's group reach is not every loose bot.
        assert!(matches!(decide(&loose_me, Action::Edit, &loose, true), Decision::Deny(_)));
    }

    #[test]
    fn a_sub_bot_makes_nothing_and_a_rep_is_never_removed() {
        let mut me = actor("me", all(rule(Mode::Allow, Scope::All)), Some("g1"));
        let rep = Target { id: "rep", group: Some("g1"), made_by: Some("me"), rep: true };
        assert_eq!(decide(&me, Action::Delete, &rep, true), Decision::Deny(say::rep_stays("rep", true)));
        assert_eq!(decide(&me, Action::Edit, &rep, true), Decision::Go, "a rep may still be changed");
        me.sub = true;
        assert_eq!(
            decide(&me, Action::Create, &Target { id: "n", group: Some("g1"), ..Target::default() }, true),
            Decision::Deny(say::sub_cannot_create(true))
        );
        assert_eq!(
            decide(&me, Action::Delete, &Target { id: "x", made_by: Some("me"), ..Target::default() }, true),
            Decision::Go
        );
    }

    #[test]
    fn a_denial_says_why_and_how_in_whole_sentences() {
        assert_eq!(
            say::no_right(Action::Delete, true),
            "이 봇은 봇을 지울 수 없어요. 사용자가 봇 설정 › 권한에서 허용해야 해요."
        );
        assert_eq!(
            say::no_right(Action::Create, true),
            "이 봇은 봇을 만들 수 없어요. 사용자가 봇 설정 › 권한에서 허용해야 해요."
        );
        assert_eq!(
            say::no_right(Action::Edit, true),
            "이 봇은 다른 봇을 고칠 수 없어요. 사용자가 봇 설정 › 권한에서 허용해야 해요."
        );
        for ko in [true, false] {
            for line in [
                say::no_right(Action::Edit, ko),
                say::out_of_reach(Action::Delete, "x", Scope::Own, ko),
                say::out_of_reach(Action::Create, "x", Scope::Own, ko),
                say::sub_cannot_create(ko),
                say::rep_stays("x", ko),
                say::too_many_mine(ko),
                say::too_many_in_group(ko),
                say::too_soon(5, ko),
                say::custom_cmd(ko),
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
                say::rep_group_closed(ko),
                say::lead_stays(ko),
            ] {
                assert!(line.ends_with('.'), "{line}");
            }
        }
    }

    #[test]
    fn combine_takes_any_no_then_any_ask() {
        assert_eq!(combine([]), Decision::Go);
        assert_eq!(combine([Decision::Go, Decision::Ask, Decision::Go]), Decision::Ask);
        assert_eq!(combine([Decision::Ask, Decision::Deny("no".into())]), Decision::Deny("no".into()));
    }

    /// Three at a time for a bot, eight for a group, and one a minute.
    #[test]
    fn making_bots_has_room_for_three_eight_and_one_a_minute() {
        let groups = vec![group("g1", &["me", "mate", "s1", "s2"], Some("me"))];
        let s = |by: &str| Sub::new(by, 0);
        let (a, b, c) = (s("me"), s("me"), s("me"));
        let now = 10 * CREATE_GAP_MS;
        let two = [("s1", &a), ("s2", &b)];
        assert!(room_to_create("me", Some("g1"), &two, &groups, None, now, true).is_ok());
        let three = [("s1", &a), ("s2", &b), ("s3", &c)];
        assert_eq!(room_to_create("me", Some("g1"), &three, &groups, None, now, true), Err(say::too_many_mine(true)));
        // The group's sub bots: in it, or made by one of it.
        let others: Vec<Sub> = (0..8).map(|_| s("mate")).collect();
        let ids: Vec<String> = (0..8).map(|i| format!("o{i}")).collect();
        let eight: Vec<(&str, &Sub)> = ids.iter().map(String::as_str).zip(others.iter()).collect();
        assert_eq!(room_to_create("me", Some("g1"), &eight, &groups, None, now, true), Err(say::too_many_in_group(true)));
        assert!(room_to_create("me", None, &eight, &groups, None, now, true).is_ok(), "no group, no group cap");
        assert!(room_to_create("me", Some("g1"), &eight[..7], &groups, None, now, true).is_ok());
        // One a minute.
        assert_eq!(room_to_create("me", Some("g1"), &[], &groups, Some(now - 1_000), now, true), Err(say::too_soon(59, true)));
        assert!(room_to_create("me", Some("g1"), &[], &groups, Some(now - CREATE_GAP_MS), now, true).is_ok());
    }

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
