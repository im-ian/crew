//! A bot that makes, changes or removes bots: the gate its requests pass
//! (`perms.rs` holds the rule), and the card that asks the user when its
//! rights say so. The bot is the one the daemon found from its process,
//! never one a request names.
//!
//! A card's request is kept here with the card's id and run by the daemon
//! when the user allows it, so it is done however long the answer takes and
//! whether or not the command that asked is still there. Its result goes
//! back on that command's connection when it is, and to the bot as a message
//! when it is not. A card left from before a restart is closed, and nothing
//! it asked is run.

use super::*;
use crate::groups::SidebarGroup;
use crate::perms::{self, say, Action, Actor, Decision, Sub, Target};

/// What a bot's request about bots comes to.
pub(super) enum Gate {
    /// Not about other bots, or about itself only: as before.
    Pass(Request),
    /// Allowed: `execute` runs it.
    Run(Request),
    /// The user decides, on a card (`ask`).
    Ask(Request),
    Deny(String),
}

fn ko() -> bool {
    paths::locale() == "ko"
}

/// What the gate reads, once for each request.
struct World {
    groups: Vec<SidebarGroup>,
    book: perms::Book,
}

impl World {
    fn now() -> World {
        World { groups: crate::groups::load().unwrap_or_default(), book: perms::load() }
    }

    fn group_of(&self, id: &str) -> Option<&str> {
        crate::groups::group_of(&self.groups, id).map(|g| g.id.as_str())
    }

    fn actor<'a>(&'a self, me: &'a str) -> Actor<'a> {
        Actor {
            id: me,
            perms: perms::effective(&self.book, &self.groups, me),
            group: self.group_of(me),
            sub: perms::sub_of(&self.book, me).is_some(),
        }
    }

    fn target<'a>(&'a self, id: &'a str, group: Option<&'a str>) -> Target<'a> {
        Target { id, group, made_by: perms::sub_of(&self.book, id).map(|s| s.made_by.as_str()), rep: crate::remote::is_rep(id) }
    }

    /// Sub bots that are still here.
    fn living_subs(&self) -> Vec<(&str, &Sub)> {
        self.book.iter().filter_map(|(id, e)| e.sub.as_ref().filter(|_| known_agent(id)).map(|s| (id.as_str(), s))).collect()
    }
}

/// When each bot last made a bot, since this daemon started. A bot made
/// before then says so in `perms.json`.
fn last_made() -> &'static Mutex<HashMap<String, u64>> {
    static LAST: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(HashMap::new()))
}

/// One request about bots at a time, from its last check to its end, so two
/// cannot both pass a count that has room for one.
pub(super) fn run_lock() -> &'static Mutex<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    &LOCK
}

/// Room for one more bot `me` makes in `group`.
fn room(me: &str, group: Option<&str>, w: &World, ko: bool) -> Result<(), String> {
    let subs = w.living_subs();
    let in_book = w.book.values().filter_map(|e| e.sub.as_ref()).filter(|s| s.made_by == me).map(|s| s.made_at).max();
    let here = last_made().lock().ok().and_then(|m| m.get(me).copied());
    let last = in_book.max(here);
    perms::room_to_create(me, group, &subs, &w.groups, last, now_ms_u64(), ko)
}

/// The group a request names, as an id `groups.json` has. `mine`, and for a
/// bot no name at all, is the calling bot's own group (none for a bot in no
/// group); the user names one by id or none.
pub(super) fn resolve_group(
    name: Option<&str>,
    me: Option<&str>,
    groups: &[SidebarGroup],
    ko: bool,
) -> Result<Option<String>, String> {
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    let mine = |me: &str| crate::groups::group_of(groups, me).map(|g| g.id.clone());
    match (name, me) {
        (None, Some(me)) => Ok(mine(me)),
        (None, None) => Ok(None),
        (Some("mine"), Some(me)) => mine(me).map(Some).ok_or_else(|| say::no_group_of_mine(ko)),
        (Some("mine"), None) => Err(say::mine_needs_bot(ko)),
        (Some(id), _) => {
            if groups
                .iter()
                .any(|g| g.id == id && g.id != crate::groups::UNGROUPED_ID)
            {
                Ok(Some(id.to_string()))
            } else if crate::group_archive::load()
                .iter()
                .any(|g| g.group.id == id)
            {
                Err(say::group_archived(id, ko))
            } else {
                Err(say::unknown_group(id, ko))
            }
        }
    }
}

/// A new bot's group and folder as they will be used: the group resolved,
/// and with no folder named, the group's own folder when it has one.
fn settle_add(
    req: &mut Request,
    me: Option<&str>,
    groups: &[SidebarGroup],
    ko: bool,
) -> Result<(), String> {
    if let Request::AddAgent {
        group, cwd, task, ..
    } = req
    {
        *group = resolve_group(group.as_deref(), me, groups, ko)?;
        *cwd = cwd
            .take()
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());
        if cwd.is_none() {
            *cwd = group
                .as_deref()
                .and_then(|id| groups.iter().find(|g| g.id == id))
                .and_then(|g| g.path.as_deref())
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_string);
        }
        *task = task.take().map(|t| one_line(&t)).filter(|t| !t.is_empty());
    }
    Ok(())
}

/// Longest job line kept, in characters.
const TASK_CHARS: usize = 120;

/// A job as one short line: what a bot writes cannot add lines to the card
/// Crew shows, nor fill `perms.json`.
fn one_line(text: &str) -> String {
    let flat: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if c == '`' { '\'' } else { c })
        .collect();
    match flat.char_indices().nth(TASK_CHARS) {
        Some((at, _)) => format!("{}…", flat[..at].trim_end()),
        None => flat,
    }
}

/// `group` holds a bot that represents this PC on a router: other PCs hand
/// work to the bots in it.
fn rep_group(w: &World, group: Option<&str>) -> bool {
    group
        .and_then(|id| w.groups.iter().find(|g| g.id == id))
        .is_some_and(|g| crate::group_archive::bot_ids(g).iter().any(|b| crate::remote::is_rep(b)))
}

fn group_path<'a>(w: &'a World, group: Option<&str>) -> Option<&'a str> {
    let group = group?;
    w.groups
        .iter()
        .find(|g| g.id == group)
        .and_then(|g| g.path.as_deref())
        .filter(|p| !p.trim().is_empty())
}

/// What `maker` may give a bot it makes or changes on `cli`.
fn caps_for(maker: &str, cli: Option<AgentCli>, w: &World) -> perms::Caps {
    let cfg = agent_config(maker);
    let (default_model, default_effort) =
        crate::fallback::add_defaults(cli, None, None, &crate::fallback::load().unwrap_or_default());
    let mut folders = Vec::new();
    if let Some(cfg) = &cfg {
        let base = Config::default_cwd(cfg);
        folders.push(crate::worktree::place_for(&cfg.id, &base).cwd);
        folders.push(base);
    }
    if let Some(path) = crate::groups::group_of(&w.groups, maker).and_then(|g| g.path.as_deref()) {
        folders.push(paths::expand_tilde(path));
    }
    perms::Caps {
        maker: maker.to_string(),
        model: cfg.as_ref().and_then(|c| c.model.clone()),
        effort: cfg.as_ref().and_then(|c| c.effort),
        default_model,
        default_effort,
        folders,
    }
}

/// Whether `req` is one the gate looks at.
fn about_bots(req: &Request) -> bool {
    matches!(
        req,
        Request::AddAgent { .. }
            | Request::CloneAgent { .. }
            | Request::RemoveAgent { .. }
            | Request::SetAgent { .. }
            | Request::Reset { .. }
            | Request::AddRoutine { .. }
            | Request::GroupArchive { .. }
            | Request::GroupAdd { .. }
            | Request::GroupMember { .. }
            | Request::SetPerms { .. }
            | Request::KeepSub { .. }
    )
}

/// What bot `me`'s request may do. Run after `authorize`, which has made it
/// `me`'s own, and before anything acts on it.
pub(super) fn gate(me: &str, req: Request) -> Gate {
    if !about_bots(&req) {
        return Gate::Pass(req);
    }
    let w = World::now();
    let ko = ko();
    let req = match tidy(me, req, &w, ko) {
        Ok(req) => req,
        Err(why) => return Gate::Deny(why),
    };
    match judge(me, &req, &w, ko) {
        Ok(None) => Gate::Pass(req),
        Ok(Some(Decision::Go)) => Gate::Run(req),
        Ok(Some(Decision::Ask)) => Gate::Ask(req),
        Ok(Some(Decision::Deny(why))) | Err(why) => Gate::Deny(why),
    }
}

/// Ids, groups and folders as they will be used, so what is checked is what
/// runs: the daemon makes `x` from `" x"`, and a bot's new bot goes in its
/// own group unless it names another. A changed folder keeps an empty one,
/// which clears it.
fn tidy(me: &str, mut req: Request, w: &World, ko: bool) -> Result<Request, String> {
    fn trim(s: &mut String) {
        *s = s.trim().to_string();
    }
    match &mut req {
        Request::AddAgent { id, .. } => {
            trim(id);
            settle_add(&mut req, Some(me), &w.groups, ko)?;
        }
        Request::GroupMember { bot, group } => {
            trim(bot);
            if group.is_some() {
                *group = Some(
                    resolve_group(group.as_deref(), Some(me), &w.groups, ko)?
                        .ok_or_else(|| say::no_group_of_mine(ko))?,
                );
            }
        }
        Request::SetAgent { id, cwd, .. } => {
            trim(id);
            if let Some(cwd) = cwd {
                trim(cwd);
            }
        }
        Request::CloneAgent { id, .. } | Request::RemoveAgent { id } => trim(id),
        Request::Reset { agent, .. } => trim(agent),
        _ => {}
    }
    Ok(req)
}

/// `None`: it touches only `me`, and is as it always was.
fn judge(me: &str, req: &Request, w: &World, ko: bool) -> Result<Option<Decision>, String> {
    let actor = w.actor(me);
    match req {
        Request::AddAgent { id, name, cmd, cwd, model, effort, headless, group, .. } => {
            let group = group.as_deref();
            let decided = perms::decide(&actor, Action::Create, &new_bot(if name.is_empty() { id } else { name }, group), ko);
            if matches!(decided, Decision::Deny(_)) {
                return Ok(Some(decided));
            }
            if group != actor.group && rep_group(w, group) {
                return Ok(Some(Decision::Deny(say::rep_group_closed(ko))));
            }
            if !crate::config::valid_agent_id(id) {
                return Err(crate::config::id_rule(id));
            }
            // An archived bot's id would be made over what is kept of it.
            if known_agent(id) || crate::group_archive::holding(id).is_some() {
                return Err(say::id_taken(id, ko));
            }
            // A known AI as Crew starts it, nothing typed: `--cmd` would run
            // anything, with every check off.
            let cli = AgentCli::from_cmd(cmd).filter(|c| c.default_cmd() == *cmd && !*headless);
            let Some(cli) = cli else {
                return Err(say::custom_cmd(ko));
            };
            let mut caps = caps_for(me, Some(cli), w);
            // The group it goes in has its folder too, reach given.
            if let Some(path) = group_path(w, group) {
                caps.folders.push(paths::expand_tilde(path));
            }
            caps.model(model.as_deref(), ko)?;
            caps.effort(*effort, ko)?;
            caps.folder(cwd.as_deref(), Some(&crate::config::default_add_cwd(id)), ko)?;
            room(me, group, w, ko)?;
            Ok(Some(decided))
        }
        Request::CloneAgent { id, name, .. } => {
            let decided = perms::decide(&actor, Action::Create, &new_bot(name.as_deref().unwrap_or(id), actor.group), ko);
            if matches!(decided, Decision::Deny(_)) {
                return Ok(Some(decided));
            }
            if id.trim() != me {
                return Err(say::clone_self_only(ko));
            }
            if agent_config(me).and_then(|c| AgentCli::from_cmd(&c.cmd)).is_none() {
                return Err(say::clone_custom(ko));
            }
            room(me, actor.group, w, ko)?;
            Ok(Some(decided))
        }
        Request::RemoveAgent { id } => {
            let id = id.trim();
            if !known_agent(id) {
                return Err(say::unknown_bot(id, ko));
            }
            Ok(Some(perms::decide(&actor, Action::Delete, &w.target(id, w.group_of(id)), ko)))
        }
        Request::SetAgent { id, model, effort, cwd, unset_cwd, .. } => {
            let id = id.trim();
            let mine = id.is_empty() || id == me;
            let target = if mine { me } else { id };
            if !known_agent(target) {
                return Err(say::unknown_bot(target, ko));
            }
            let decided = (!mine).then(|| perms::decide(&actor, Action::Edit, &w.target(target, w.group_of(target)), ko));
            if matches!(decided, Some(Decision::Deny(_))) {
                return Ok(decided);
            }
            // A sub bot stays within what its maker has, whoever changes it.
            if let Some(sub) = perms::sub_of(&w.book, target) {
                let cli = agent_config(target).and_then(|c| AgentCli::from_cmd(&c.cmd));
                let caps = caps_for(&sub.made_by, cli, w);
                caps.model(model.as_deref(), ko)?;
                caps.effort(*effort, ko)?;
                // A folder cleared is Crew's shared demo one, outside them all.
                if *unset_cwd || cwd.as_deref().is_some_and(str::is_empty) {
                    return Err(say::folder_cap(&sub.made_by, ko));
                }
                caps.folder(cwd.as_deref(), None, ko)?;
            }
            Ok(decided)
        }
        Request::Reset { agent, .. } => {
            let id = agent.trim();
            if id.is_empty() || id == me {
                return Ok(None);
            }
            if !known_agent(id) {
                return Err(say::unknown_bot(id, ko));
            }
            Ok(Some(perms::decide(&actor, Action::Edit, &w.target(id, w.group_of(id)), ko)))
        }
        Request::AddRoutine { .. } if actor.sub => Err(say::sub_no_routine(ko)),
        Request::AddRoutine { .. } => Ok(None),
        Request::GroupArchive { action, id, .. } => {
            let (bots, group, act) = match action.as_str() {
                "archive" => {
                    let g = w
                        .groups
                        .iter()
                        .find(|g| g.id == *id && g.id != crate::groups::UNGROUPED_ID)
                        .ok_or_else(|| say::unknown_group(id, ko))?;
                    (crate::group_archive::bot_ids(g), g.id.clone(), Action::Edit)
                }
                "restore" | "delete" => {
                    let held = crate::group_archive::load()
                        .into_iter()
                        .find(|g| g.group.id == *id)
                        .ok_or_else(|| say::unknown_group(id, ko))?;
                    let act = if action == "delete" { Action::Delete } else { Action::Edit };
                    (held.bots.iter().map(|b| b.id.clone()).collect(), held.group.id, act)
                }
                // Refused as it always was.
                _ => return Ok(None),
            };
            // A group with no bots still needs the right and the reach: it
            // is the group itself, which no bot made.
            if bots.is_empty() {
                let it = Target { id: &group, group: Some(&group), made_by: None, rep: false };
                return Ok(Some(perms::decide(&actor, act, &it, ko)));
            }
            Ok(Some(perms::combine(bots.iter().map(|b| perms::decide(&actor, act, &w.target(b, Some(&group)), ko)))))
        }
        Request::GroupAdd { .. } => Err(say::no_group_add(ko)),
        Request::GroupMember { bot, group } => {
            if !known_agent(bot) {
                return Err(say::unknown_bot(bot, ko));
            }
            let from = w.group_of(bot);
            let to = group.as_deref();
            if from == to {
                // Already there: nothing moves. Run under the lock all the
                // same, where it is looked at again.
                return Ok(Some(Decision::Go));
            }
            let target = w.target(bot, from);
            // Which group other PCs hand work to is the user's to say.
            if target.rep {
                return Ok(Some(Decision::Deny(say::rep_stays_put(bot, ko))));
            }
            let lead = perms::is_lead(&w.groups, bot);
            // A bot reaches itself, as it reaches a bot it made; a lead does
            // not walk out of the group the user gave it.
            let reach = if bot == me && !lead { Target { made_by: Some(me), ..target.clone() } } else { target };
            let decided = perms::decide(&actor, Action::Edit, &reach, ko);
            if matches!(decided, Decision::Deny(_)) {
                return Ok(Some(if bot == me && lead { Decision::Deny(say::lead_stays(ko)) } else { decided }));
            }
            // Where it goes: its own group, or any with every bot in reach,
            // and never from outside into a router representative's group.
            if to.is_some() && to != actor.group {
                if actor.perms.edit.scope != perms::Scope::All {
                    return Ok(Some(Decision::Deny(say::move_out_of_reach(ko))));
                }
                if rep_group(w, to) {
                    return Ok(Some(Decision::Deny(say::rep_group_closed(ko))));
                }
            }
            // A sub bot takes the group's folder only inside its maker's.
            if let (Some(sub), Some(path)) = (perms::sub_of(&w.book, bot), group_path(w, to)) {
                let cli = agent_config(bot).and_then(|c| AgentCli::from_cmd(&c.cmd));
                caps_for(&sub.made_by, cli, w).folder(Some(path), None, ko)?;
            }
            Ok(Some(decided))
        }
        Request::SetPerms { .. } | Request::KeepSub { .. } => {
            Err("only the Crew window does that: the user changes it there".into())
        }
        _ => Ok(None),
    }
}

/// A bot to be made, by its name, in `group`.
fn new_bot<'a>(name: &'a str, group: Option<&'a str>) -> Target<'a> {
    Target { id: name, group, made_by: None, rep: false }
}

fn dispatch_here(req: Request) -> Vec<Event> {
    let (shutdown, _) = tokio::sync::watch::channel(false);
    dispatch(req, &shutdown)
}

fn error(message: impl Into<String>) -> Vec<Event> {
    vec![Event::Error { message: message.into() }]
}

/// Removing a bot that is working, has work waiting, a card open or
/// anything else under way would drop that work without a word.
fn idle_enough(id: &str, ko: bool) -> Result<(), String> {
    if subs::busy(id) {
        return Err(say::busy(id, ko));
    }
    Ok(())
}

/// `me` is about to make `id`: it is written down as `me`'s sub bot first,
/// so it is one from its first moment, and is not made at all when that
/// cannot be written (`perms.json` broken). Gives back the line `id` had,
/// for `unmark_made` when the bot is not made after all.
pub(super) fn mark_made(
    me: &str,
    id: &str,
    task: Option<String>,
) -> Result<Option<perms::Entry>, String> {
    perms::update(|book| {
        let before = book.get(id).cloned();
        let idle_min = perms::sub_idle_of(book, me);
        let entry = book.entry(id.to_string()).or_default();
        entry.sub = Some(Sub {
            task,
            idle_min,
            ..Sub::new(me, now_ms_u64())
        });
        // Made, not handed rights: whatever the line held before is gone.
        entry.perms = None;
        before
    })
    .map_err(|err| {
        eprintln!("[crew] {id} for {me}: {err:#}");
        say::not_kept(ko())
    })
}

/// `id` was not made: its line is as it was.
pub(super) fn unmark_made(id: &str, before: Option<perms::Entry>) {
    let put_back = perms::update(|book| match before {
        Some(entry) => {
            book.insert(id.to_string(), entry);
        }
        None => {
            book.remove(id);
        }
    });
    if let Err(err) = put_back {
        eprintln!("[crew] perms.json, {id} not made: {err:#}");
    }
}

/// `me` made a bot just now, for the gap between two.
fn note_made(me: &str) {
    if let Ok(mut last) = last_made().lock() {
        last.insert(me.to_string(), now_ms_u64());
    }
}

/// Runs bot `me`'s request, checked again first: rights, counts and the
/// time since its last bot may have moved since it was asked. `approved`:
/// the user allowed it on a card.
pub(super) fn execute(me: &str, req: Request, approved: bool) -> Vec<Event> {
    let _one = run_lock().lock().unwrap_or_else(|e| e.into_inner());
    let req = match gate(me, req) {
        Gate::Pass(req) | Gate::Run(req) => req,
        Gate::Ask(req) if approved => req,
        Gate::Ask(_) => return error("the user has to allow this on a card first"),
        Gate::Deny(why) => return error(why),
    };
    match req {
        Request::RemoveAgent { id } => {
            // Marked before it is looked at: nothing is queued for it from
            // then, so idle stays idle until it is gone.
            let Some(closing) = Closing::mark(&id) else {
                return error(already_closing(&id).to_string());
            };
            if let Err(why) = idle_enough(&id, ko()) {
                unmark_and_pump(closing);
                return error(why);
            }
            let sub = perms::sub_of(&perms::load(), &id).cloned();
            let why = match &sub {
                Some(sub) if sub.made_by == me => subs::Why::Lead,
                _ => subs::Why::Bot,
            };
            match remove_marked(&closing, why, sub) {
                Ok(()) => vec![Event::Ok, snapshot_event()],
                Err(err) => {
                    unmark_and_pump(closing);
                    error(err.to_string())
                }
            }
        }
        mut req @ Request::AddAgent { .. } => {
            let Request::AddAgent { id, sub, task, .. } = &mut req else { unreachable!() };
            let id = id.clone();
            // Written down here, so the user's way (`sub` for a lead) is not
            // taken again below.
            *sub = false;
            let before = match mark_made(me, &id, task.take()) {
                Ok(before) => before,
                Err(why) => return error(why),
            };
            let events = dispatch_here(req);
            if matches!(events.first(), Some(Event::Ok)) {
                note_made(me);
            } else {
                unmark_made(&id, before);
            }
            events
        }
        Request::CloneAgent { id, name, parts } => match clone_agent_by(&id, name, parts, Some(me)) {
            Ok(new_id) => {
                note_made(me);
                vec![Event::Cloned { id: new_id }, snapshot_event()]
            }
            Err(err) => error(err.to_string()),
        },
        other => dispatch_here(other),
    }
}

/// What came of a card: the events for the command still waiting, and the
/// line for the bot when it is not.
#[derive(Debug)]
pub(super) struct Outcome {
    pub events: Vec<Event>,
    pub line: Option<String>,
}

/// A request waiting on its card, by card id.
struct Asked {
    agent: String,
    /// The request as sent: the same one twice is one card.
    key: String,
    req: Request,
    waiter: Option<oneshot::Sender<Outcome>>,
}

/// Cards about bots one bot may have waiting at once.
const MAX_OPEN_CARDS: usize = 3;

fn asked() -> &'static Mutex<HashMap<String, Asked>> {
    static ASKED: OnceLock<Mutex<HashMap<String, Asked>>> = OnceLock::new();
    ASKED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The two answers of each kind of card, in each language. A card of Crew's
/// own with one of these pairs is a card this asked.
const CREATE_OPTIONS: [[&str; 2]; 2] = [["만들기", "만들지 않기"], ["Make it", "Don't make it"]];
const EDIT_OPTIONS: [[&str; 2]; 2] = [["고치기", "고치지 않기"], ["Change it", "Leave it"]];
const DELETE_OPTIONS: [[&str; 2]; 2] = [["지우기", "지우지 않기"], ["Remove it", "Keep it"]];

pub(super) fn is_manage_card(card: &crate::protocol::ChoiceCard) -> bool {
    let Some(q) = card.questions.first() else {
        return false;
    };
    let labels: Vec<&str> = q.options.iter().map(|o| o.label.as_str()).collect();
    card.crew_only && [CREATE_OPTIONS, EDIT_OPTIONS, DELETE_OPTIONS].iter().flatten().any(|pair| labels == pair.as_slice())
}

fn kind_of(req: &Request) -> Action {
    match req {
        Request::AddAgent { .. } | Request::CloneAgent { .. } | Request::GroupAdd { .. } => Action::Create,
        Request::RemoveAgent { .. } => Action::Delete,
        Request::GroupArchive { action, .. } if action == "delete" => Action::Delete,
        _ => Action::Edit,
    }
}

fn folder_of_group(id: &str) -> Option<String> {
    crate::groups::load()
        .ok()?
        .into_iter()
        .find(|g| g.id == id)
        .and_then(|g| g.path)
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
}

fn group_name(id: &str) -> String {
    crate::groups::load()
        .ok()
        .and_then(|gs| gs.into_iter().find(|g| g.id == id).map(|g| g.name))
        .or_else(|| crate::group_archive::load().into_iter().find(|g| g.group.id == id).map(|g| g.group.name))
        .unwrap_or_else(|| id.to_string())
}

/// What `req` does, in a few words, for a card and for the bot.
fn summary(req: &Request, ko: bool) -> String {
    let named = |id: &str| format!("{} ({id})", bot_name(id));
    match (req, ko) {
        (Request::AddAgent { id, name, .. }, true) => {
            format!("새 봇 '{}' ({id}) 만들기", if name.is_empty() { id } else { name })
        }
        (Request::AddAgent { id, name, .. }, false) => {
            format!("make the bot '{}' ({id})", if name.is_empty() { id } else { name })
        }
        (Request::CloneAgent { id, .. }, true) => format!("{} 복제하기", named(id)),
        (Request::CloneAgent { id, .. }, false) => format!("clone {}", named(id)),
        (Request::RemoveAgent { id }, true) => format!("봇 {} 지우기", named(id)),
        (Request::RemoveAgent { id }, false) => format!("remove the bot {}", named(id)),
        (Request::SetAgent { id, .. }, true) => format!("봇 {} 설정 바꾸기", named(id)),
        (Request::SetAgent { id, .. }, false) => format!("change the bot {}", named(id)),
        (Request::Reset { agent, .. }, true) => format!("봇 {} 대화 새로 시작하기", named(agent)),
        (Request::Reset { agent, .. }, false) => format!("start the bot {} over", named(agent)),
        (Request::GroupArchive { action, id, .. }, true) => {
            let what = match action.as_str() {
                "archive" => "보관하기",
                "restore" => "되살리기",
                _ => "영구히 지우기",
            };
            format!("그룹 '{}' {what}", group_name(id))
        }
        (Request::GroupArchive { action, id, .. }, false) => {
            let what = match action.as_str() {
                "archive" => "archive",
                "restore" => "restore",
                _ => "delete for good",
            };
            format!("{what} the group '{}'", group_name(id))
        }
        (
            Request::GroupMember {
                bot,
                group: Some(g),
            },
            true,
        ) => format!("그룹 '{}'에 봇 {} 넣기", group_name(g), named(bot)),
        (
            Request::GroupMember {
                bot,
                group: Some(g),
            },
            false,
        ) => {
            format!(
                "put the bot {} in the group '{}'",
                named(bot),
                group_name(g)
            )
        }
        (Request::GroupMember { bot, group: None }, true) => {
            format!("그룹에서 봇 {} 빼기", named(bot))
        }
        (Request::GroupMember { bot, group: None }, false) => {
            format!("take the bot {} out of its group", named(bot))
        }
        (_, true) => "봇 관리 요청".into(),
        (_, false) => "a request about bots".into(),
    }
}

/// The card's title, the lines under it, and its question.
pub(super) fn card_words(me: &str, req: &Request, ko: bool) -> (String, String, String) {
    let who = bot_name(me);
    let title = match (kind_of(req), ko) {
        (Action::Create, true) => format!("서브 봇 만들기 · {} 요청했어요", crate::ko_particle::subject(&who)),
        (Action::Edit, true) => format!("봇 고치기 · {} 요청했어요", crate::ko_particle::subject(&who)),
        (Action::Delete, true) => format!("봇 지우기 · {} 요청했어요", crate::ko_particle::subject(&who)),
        (Action::Create, false) => format!("Make a sub bot · {who} asks"),
        (Action::Edit, false) => format!("Change a bot · {who} asks"),
        (Action::Delete, false) => format!("Remove a bot · {who} asks"),
    };
    let ai = |cmd: &[String], model: Option<&str>, effort: Option<Effort>| {
        let cli = AgentCli::from_cmd(cmd).map(|c| c.default_cmd()[0].clone()).unwrap_or_else(|| "?".into());
        let model = model.unwrap_or(if ko { "기본 모델" } else { "default model" });
        let effort = effort.map(|e| e.as_str()).unwrap_or(if ko { "기본" } else { "default" });
        format!("{cli} · {model} · {effort}")
    };
    let none = if ko { "없음" } else { "none" };
    let about = match (req, ko) {
        (Request::AddAgent { cmd, cwd, model, effort, group, task, .. }, true) => format!(
            "AI: {}\n폴더: `{}`\n그룹: {}\n할 일: {}\n봇이 만든 봇은 {}의 서브 봇이 돼요. 서브 봇은 사용자의 AI 사용량을 써요.",
            ai(cmd, model.as_deref(), *effort),
            cwd.as_deref().unwrap_or("-"),
            group.as_deref().map(group_name).unwrap_or_else(|| none.into()),
            task.as_deref().unwrap_or("-"),
            who
        ),
        (Request::AddAgent { cmd, cwd, model, effort, group, task, .. }, false) => format!(
            "AI: {}\nFolder: `{}`\nGroup: {}\nJob: {}\nA bot a bot makes is its sub bot. A sub bot uses the user's AI plan.",
            ai(cmd, model.as_deref(), *effort),
            cwd.as_deref().unwrap_or("-"),
            group.as_deref().map(group_name).unwrap_or_else(|| none.into()),
            task.as_deref().unwrap_or("-")
        ),
        (Request::GroupMember { group, .. }, true) => {
            let folder = group.as_deref().and_then(folder_of_group).map(|p| format!("\n봇의 폴더가 `{p}`로 바뀌어요.")).unwrap_or_default();
            format!("봇은 한 그룹에만 있어서 원래 그룹에서는 빠져요. 그 그룹의 대표 봇이었다면 대표에서도 내려와요.{folder}")
        }
        (Request::GroupMember { group, .. }, false) => {
            let folder = group.as_deref().and_then(folder_of_group).map(|p| format!("\nIts folder becomes `{p}`.")).unwrap_or_default();
            format!("A bot is in one group only, so it leaves the one it was in, and stops leading it if it did.{folder}")
        }
        (Request::CloneAgent { .. }, true) => {
            format!("{who}와 같은 AI·설정으로 새 봇을 만들어요. 루틴은 가져가지 않아요. 서브 봇은 사용자의 AI 사용량을 써요.")
        }
        (Request::CloneAgent { .. }, false) => {
            format!("A new bot with {who}'s AI and settings, without its routines. A sub bot uses the user's AI plan.")
        }
        (Request::RemoveAgent { id }, ko) => remove_words(id, ko),
        (Request::SetAgent { .. }, true) => "봇의 이름·설명·역할·얼굴·폴더·모델 같은 설정을 바꿔요.".into(),
        (Request::SetAgent { .. }, false) => "Its settings change: name, description, role, look, folder or model.".into(),
        (Request::Reset { .. }, true) => "지금 대화는 보관하고 새 대화로 시작해요.".into(),
        (Request::Reset { .. }, false) => "Its chat is put away, and it starts a new one.".into(),
        (Request::GroupArchive { action, .. }, true) if action == "delete" => {
            "그룹의 봇과 대화·기억이 모두 영구히 지워져요.".into()
        }
        (Request::GroupArchive { action, .. }, false) if action == "delete" => {
            "Its bots, their chats and memory are gone for good.".into()
        }
        (Request::GroupArchive { .. }, true) => "그룹과 그 봇들을 보관하거나 되살려요.".into(),
        (Request::GroupArchive { .. }, false) => "The group and its bots are put away or brought back.".into(),
        _ => String::new(),
    };
    let what = summary(req, ko);
    let question = if ko { format!("{what}, 할까요?") } else { format!("Go ahead: {what}?") };
    if let Some(card) = make_card(me, req, ko) {
        return (title, card.about, card.question);
    }
    (title, about, question)
}

/// The words of a card for a new sub bot, as the user reads it: why, what
/// it would be, how it goes, what it costs.
pub(super) struct MakeCard {
    pub about: String,
    pub question: String,
    /// Under the question: name and job, AI and folder, clean-up, cost.
    pub hint: String,
    /// Each answer with what it does.
    pub options: Vec<String>,
}

/// The name of an AI as people write it.
fn cli_label(cli: AgentCli) -> &'static str {
    match cli {
        AgentCli::Grok => "Grok",
        AgentCli::Claude => "Claude",
        AgentCli::Codex => "Codex",
        AgentCli::Agy => "Antigravity",
        AgentCli::Gemini => "Gemini",
        AgentCli::Copilot => "Copilot",
        AgentCli::Opencode => "OpenCode",
    }
}

/// A folder under the user's home as `~/…`.
fn short_folder(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let home = home.trim_end_matches('/');
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => format!("~{rest}"),
        _ => path.to_string(),
    }
}

pub(super) fn make_card(me: &str, req: &Request, ko: bool) -> Option<MakeCard> {
    let Request::AddAgent { id, name, cmd, cwd, model, effort, group, task, .. } = req else {
        return None;
    };
    let who = bot_name(me);
    let w = World::now();
    let rest = perms::sub_idle_of(&w.book, me);
    let kept = perms::effective(&w.book, &w.groups, me).archive_on_remove;
    let group = group.as_deref().map(group_name);
    let name = if name.trim().is_empty() { id.as_str() } else { name.trim() };
    let cli = AgentCli::from_cmd(cmd).map(cli_label).unwrap_or("AI");
    let job = task.as_deref().unwrap_or("-");
    let folder = cwd.as_deref().map(short_folder).unwrap_or_else(|| "-".into());
    let effort = effort.map(|e| format!(" · {}", e.as_str())).unwrap_or_default();
    Some(if ko {
        let model = model.as_deref().unwrap_or("기본 모델");
        let about = match &group {
            Some(g) => format!("{} '{g}' 그룹에 서브 봇을 만들어 일을 나눠 맡기려고 해요. 일이 끝나면 지워요.", crate::ko_particle::subject(&who)),
            None => format!("{} 서브 봇을 만들어 일을 나눠 맡기려고 해요. 일이 끝나면 지워요.", crate::ko_particle::subject(&who)),
        };
        let keep = if kept { "대화는 보관해요" } else { "대화는 보관하지 않아요" };
        MakeCard {
            about,
            question: "서브 봇을 만들까요?".into(),
            hint: format!(
                "**이름** {name} · **일** {job}\n**AI** {cli} · {model}{effort} · **폴더** {folder}\n**정리** {rest}분 쉬면 지우고, {keep}.\n{cli} 사용량을 써요."
            ),
            options: vec![
                match &group {
                    Some(g) => format!("만들기: '{g}' 그룹에 서브 봇을 만들어요"),
                    None => "만들기: 서브 봇을 만들어요".into(),
                },
                "만들지 않기: 지금 있는 봇끼리 이어서 해요".into(),
            ],
        }
    } else {
        let model = model.as_deref().unwrap_or("default model");
        let about = match &group {
            Some(g) => format!("{who} wants to make a sub bot in the group '{g}' and hand it part of the work. It is removed once the work is done."),
            None => format!("{who} wants to make a sub bot and hand it part of the work. It is removed once the work is done."),
        };
        let keep = if kept { "its chat kept" } else { "its chat not kept" };
        MakeCard {
            about,
            question: "Make a sub bot?".into(),
            hint: format!(
                "**Name** {name} · **Job** {job}\n**AI** {cli} · {model}{effort} · **Folder** {folder}\n**Clean-up** removed after {rest} minutes at rest, {keep}.\nIt uses your {cli} plan."
            ),
            options: vec![
                match &group {
                    Some(g) => format!("Make it: The sub bot goes in the group '{g}'"),
                    None => "Make it: The sub bot is made".into(),
                },
                "Don't make it: The bots you have carry on".into(),
            ],
        }
    })
}

/// What goes with a removed bot: a sub bot's chat is kept when its maker
/// keeps them (`subs::keep_chat`), any other bot's goes.
fn remove_words(id: &str, ko: bool) -> String {
    let keeps = perms::sub_of(&perms::load(), id).is_some_and(|sub| {
        perms::effective(&perms::load(), &crate::groups::load().unwrap_or_default(), &sub.made_by).archive_on_remove
    });
    match (keeps, ko) {
        (true, true) => "대화는 보관하고 지워요. 기억은 함께 지워져요.".into(),
        (true, false) => "Its chat is kept, and its memory goes with it.".into(),
        (false, true) => "지우면 이 봇의 대화와 기억도 함께 지워져요.".into(),
        (false, false) => "Its chat and memory go with it.".into(),
    }
}

fn options(kind: Action, ko: bool) -> Vec<String> {
    let pair = match kind {
        Action::Create => CREATE_OPTIONS,
        Action::Edit => EDIT_OPTIONS,
        Action::Delete => DELETE_OPTIONS,
    };
    pair[usize::from(!ko)].iter().map(|s| s.to_string()).collect()
}

/// What the bot's command says while the card waits.
pub(super) fn pending_note() -> String {
    if ko() {
        "카드로 물었어요. 답을 기다려요. 사용자가 허락하면 Crew가 실행하고 결과를 알려 줘요.".into()
    } else {
        "Crew asked the user on a card in your chat and is waiting for the answer. If they allow it, Crew does it and tells you the result.".into()
    }
}

/// Puts the card for bot `me`'s request up in `me`'s chat and keeps the
/// request with it. The same request already waiting is not asked twice.
/// `rt` is the runtime the daemon answers on, for what has to wait on the
/// network (renaming a router's representative).
pub(super) fn ask(
    me: &str,
    req: Request,
    rt: Option<tokio::runtime::Handle>,
) -> Result<(String, oneshot::Receiver<Outcome>), String> {
    let ko = ko();
    let key = serde_json::to_string(&req).unwrap_or_default();
    let mut map = asked().lock().unwrap_or_else(|e| e.into_inner());
    if map.values().any(|a| a.agent == me && a.key == key) {
        return Err(if ko {
            "같은 요청이 이미 채팅의 카드에서 사용자의 답을 기다리고 있어요. 다시 보내지 마세요. 답이 나면 결과가 메시지로 와요."
                .into()
        } else {
            "The same request already waits on a card in your chat. Do not send it again; the result comes to you in a message."
                .into()
        });
    }
    // A bot asks a few at a time, not a card for each bot it could think of.
    if map.values().filter(|a| a.agent == me).count() >= MAX_OPEN_CARDS {
        return Err(say::too_many_cards(ko));
    }
    let (title, about, question) = card_words(me, &req, ko);
    let made = make_card(me, &req, ko);
    let hint = made.as_ref().map(|c| c.hint.clone());
    let options = made.map(|c| c.options).unwrap_or_else(|| options(kind_of(&req), ko));
    // Two requests that read the same on a card are still two cards.
    let mut opened = None;
    for n in 1..=9 {
        let question = if n == 1 { question.clone() } else { format!("{question} ({n})") };
        let ask = AskQuestion { question, options: options.clone(), hint: hint.clone(), ..Default::default() };
        match start_card(me, &[ask], Some(title.clone()), Some(about.clone()), true, None) {
            Ok(got) => {
                opened = Some(got);
                break;
            }
            Err(err) if err.to_string().contains("already waiting") => continue,
            Err(err) => return Err(err.to_string()),
        }
    }
    let Some((card_id, card_rx)) = opened else {
        return Err("too many cards like this one are open".into());
    };
    let (tx, rx) = oneshot::channel();
    map.insert(card_id.clone(), Asked { agent: me.to_string(), key, req, waiter: Some(tx) });
    drop(map);
    let id = card_id.clone();
    std::thread::spawn(move || answered(&id, card_rx.blocking_recv(), rt));
    Ok((card_id, rx))
}

/// The card's answer came: run the request if the user allowed it, and say
/// how it went to whoever still listens.
fn answered(card_id: &str, ev: Result<Event, oneshot::error::RecvError>, rt: Option<tokio::runtime::Handle>) {
    let Some(asked) = asked().lock().ok().and_then(|mut m| m.remove(card_id)) else {
        return;
    };
    let ko = ko();
    let what = summary(&asked.req, ko);
    let outcome = match ev {
        Ok(Event::Answered { .. }) => {
            let yes = crate::transcript::choice_by_id(card_id)
                .map(|(_, _, card)| card)
                .filter(|c| c.answered_by.is_none())
                .is_some_and(|c| picked_option(&c, 0) == Some(0));
            if yes {
                let mut events = Vec::new();
                // A representative's new name goes to its router first, as
                // when the window renames it, once the rights still allow it.
                if let (Some(rt), Request::SetAgent { .. }) = (&rt, &asked.req) {
                    match gate(&asked.agent, asked.req.clone()) {
                        Gate::Deny(why) => events = error(why),
                        _ => {
                            if let Some(said) = rt.block_on(crate::remote::handle(&asked.req)) {
                                events = said;
                            }
                        }
                    }
                }
                if events.is_empty() {
                    events = execute(&asked.agent, asked.req.clone(), true);
                }
                let line = done_line(&what, &asked.req, &events, ko);
                Outcome { events, line: Some(line) }
            } else {
                let line = if ko {
                    format!("사용자가 허락하지 않아서 Crew는 실행하지 않았어요: {what}. 다른 방법으로 다시 하지 말고, 지금 있는 봇들로 이어서 하세요.")
                } else {
                    format!("The user said no, so Crew did not do it: {what}. Do not try it another way; carry on with the bots you have.")
                };
                Outcome { events: error(line.clone()), line: Some(line) }
            }
        }
        // The user stopped the bot's turn: it hears that with its next
        // prompt, and is not started for this.
        Ok(Event::Error { message }) if message == "interrupted" => {
            let line = if ko {
                format!("사용자가 턴을 멈춰서 카드가 닫혔어요. Crew는 실행하지 않았어요: {what}.")
            } else {
                format!("The user stopped your turn, so the card closed. Crew did not do it: {what}.")
            };
            Outcome { events: error(line), line: None }
        }
        _ => {
            let line = if ko {
                format!("카드가 닫혀서 Crew는 실행하지 않았어요: {what}. 다시 하지 마세요.")
            } else {
                format!("The card closed, so Crew did not do it: {what}. Do not try it again.")
            };
            Outcome { events: error(line.clone()), line: Some(line) }
        }
    };
    let unheard = match asked.waiter {
        Some(tx) => tx.send(outcome).err(),
        None => Some(outcome),
    };
    if let Some(outcome) = unheard {
        untold(&asked.agent, outcome.line);
    }
}

fn done_line(what: &str, req: &Request, events: &[Event], ko: bool) -> String {
    if let Some(Event::Error { message }) = events.iter().find(|e| matches!(e, Event::Error { .. })) {
        return if ko {
            format!("사용자가 허락했지만 실행하지 못했어요: {what}. 오류: {message}")
        } else {
            format!("The user allowed it, but it failed: {what}. Error: {message}")
        };
    }
    let made = match (req, events.first()) {
        (_, Some(Event::Cloned { id })) => Some(id.clone()),
        (Request::AddAgent { id, .. }, _) => Some(id.clone()),
        _ => None,
    };
    match (made, ko) {
        (Some(id), true) => {
            format!("사용자가 카드에서 허락해서 Crew가 실행했어요: {what}. 새 봇의 id는 {id}예요.")
        }
        (Some(id), false) => format!("The user allowed it on the card, and Crew did it: {what}. The new bot's id is {id}."),
        (None, true) => format!("사용자가 카드에서 허락해서 Crew가 실행했어요: {what}."),
        (None, false) => format!("The user allowed it on the card, and Crew did it: {what}."),
    }
}

/// A result no command heard goes to the bot as a message, which starts
/// its turn.
pub(super) fn untold(agent: &str, line: Option<String>) {
    let Some(line) = line else { return };
    if let Err(err) = wake_from_crew(agent, &line) {
        eprintln!("[crew] {agent}: card result not delivered: {err:#}");
    }
}

/// The command waiting on a card went away: the result goes to the bot as a
/// message. One already on its way is caught here.
pub(super) fn left(agent: &str, card_id: &str, mut rx: oneshot::Receiver<Outcome>) {
    if let Ok(mut map) = asked().lock() {
        if let Some(a) = map.get_mut(card_id) {
            a.waiter = None;
        }
    }
    rx.close();
    if let Ok(outcome) = rx.try_recv() {
        untold(agent, outcome.line);
    }
}

/// Cards asked before the daemon started again: nothing waits on them now,
/// so each is closed, nothing it asked is run, and the bot hears so with its
/// next prompt.
pub(super) fn close_leftover_cards(bots: &[String]) {
    let ko = ko();
    for bot in bots {
        for card in crate::transcript::pending_choices(bot) {
            if !is_manage_card(&card) || asked().lock().is_ok_and(|m| m.contains_key(&card.id)) {
                continue;
            }
            let question = card.questions.first().map(|q| q.question.clone()).unwrap_or_default();
            let (reason, note) = if ko {
                (
                    "Crew가 다시 시작해서 닫았어요".to_string(),
                    format!("Crew가 다시 시작해서 답을 기다리던 카드를 닫았어요. 아무것도 실행하지 않았어요: {question} 아직 필요하면 명령을 다시 하세요."),
                )
            } else {
                (
                    "Crew restarted".to_string(),
                    format!("Crew restarted, so the card waiting for the user's answer closed and nothing it asked was done: {question} If it is still needed, run the command again."),
                )
            };
            close_crew_card(bot, &card.id, &reason);
            enqueue_fyi(bot, "crew", &note, None);
        }
    }
}

/// A card of this kind answered with nothing waiting on it (asked before
/// a restart): nothing is run, and the bot hears so with its next prompt.
pub(super) fn answer_unheard(bot: &str, card: &crate::protocol::ChoiceCard) {
    let question = card.questions.first().map(|q| q.question.clone()).unwrap_or_default();
    let note = if ko() {
        format!(
            "Crew가 다시 시작해서 이 카드의 답으로는 아무것도 실행하지 않았어요: {question} 아직 필요하면 명령을 다시 하세요."
        )
    } else {
        format!(
            "Crew restarted, so nothing was done on this card's answer: {question} If it is still needed, run the command again."
        )
    };
    enqueue_fyi(bot, "crew", &note, None);
}

/// What `bot` may do to bots, for Settings.
pub(super) fn perms_event(bot: &str) -> Vec<Event> {
    let bot = bot.trim();
    if !known_agent(bot) {
        return error(format!("unknown agent {bot}"));
    }
    let w = World::now();
    let entry = w.book.get(bot);
    vec![Event::Perms {
        bot: bot.to_string(),
        perms: perms::effective(&w.book, &w.groups, bot),
        saved: entry.is_some_and(|e| e.perms.is_some()),
        lead: perms::is_lead(&w.groups, bot),
        sub: entry.and_then(|e| e.sub.clone()),
    }]
}

/// The user sets what `bot` may do; `None` is back to the defaults.
pub(super) fn set_perms(bot: &str, set: Option<perms::Perms>) -> Vec<Event> {
    let bot = bot.trim();
    if !known_agent(bot) {
        return error(format!("unknown agent {bot}"));
    }
    if let Some(min) = set.as_ref().map(|p| p.sub_idle_min) {
        if !(1..=perms::MAX_IDLE_MIN).contains(&min) {
            return error(format!("sub_idle_min must be 1 to {} minutes", perms::MAX_IDLE_MIN));
        }
    }
    // The sub bots it made rest as long as it now says, from the next tick.
    let rest = set.as_ref().map_or(perms::IDLE_MIN, |p| p.sub_idle_min);
    match perms::update(|book| {
        book.entry(bot.to_string()).or_default().perms = set;
        perms::set_sub_idle(book, bot, rest);
    }) {
        Ok(()) => perms_event(bot),
        Err(err) => error(err.to_string()),
    }
}

/// The user keeps sub bot `bot` for good: its sub bot line goes, so it is a
/// bot like any other, with a plain bot's defaults, and is never cleared away.
pub(super) fn keep_sub(bot: &str) -> Vec<Event> {
    let bot = bot.trim();
    // Not while the clean-up is removing it: that waits, or this does.
    let _one = run_lock().lock().unwrap_or_else(|e| e.into_inner());
    if !known_agent(bot) {
        return error(format!("unknown agent {bot}"));
    }
    if perms::sub_of(&perms::load(), bot).is_none() {
        return error(if ko() { format!("{bot} 봇은 서브 봇이 아니에요.") } else { format!("{bot} is not a sub bot.") });
    }
    match perms::update(|book| {
        if let Some(entry) = book.get_mut(bot) {
            entry.sub = None;
        }
    }) {
        Ok(()) => {
            subs::forget_track(bot);
            // The chip and the clean-up line go at once, on phones too.
            let _ = events().send(snapshot_event());
            perms_event(bot)
        }
        Err(err) => error(err.to_string()),
    }
}

/// Bot `id` goes in `group`, out of any other.
/// Gives back where it was.
pub(super) fn put_in(id: &str, group: &str) -> anyhow::Result<crate::groups::Place> {
    crate::groups::update(|gs| {
        let was = crate::groups::place_of(gs, id);
        crate::groups::move_member(gs, id, Some(group))?;
        Ok(was)
    })
}

/// Bot `id` was not made after all: its item is where it was before.
pub(super) fn take_out(id: &str, was: &crate::groups::Place) {
    if let Err(err) = crate::groups::update(|gs| {
        crate::groups::put_at(gs, id, was);
        Ok(())
    }) {
        eprintln!("[crew] groups.json, {id} not made: {err:#}");
    }
}

/// `crew agent add` as the daemon runs it, for the window, the phone, the
/// terminal and (after the gate) a bot. Its group is resolved and checked
/// before anything is made. The user's `--sub` makes it a sub bot of the
/// group's lead; a bot's own is written down by `execute`.
pub(super) fn add_agent(mut req: Request) -> Vec<Event> {
    let ko = ko();
    let groups = crate::groups::load().unwrap_or_default();
    if let Err(why) = settle_add(&mut req, None, &groups, ko) {
        return error(why);
    }
    let Request::AddAgent {
        id,
        name,
        cmd,
        cwd,
        model,
        effort,
        headless,
        quiet,
        role,
        description,
        avatar_shape,
        avatar_color,
        group,
        sub,
        task,
    } = req
    else {
        return error("not a request to add a bot");
    };
    let id = id.trim().to_string();
    if task.is_some() && !sub {
        return error(say::task_needs_sub(ko));
    }
    let marked = if sub {
        let Some(g) = group
            .as_deref()
            .and_then(|g| groups.iter().find(|x| x.id == g))
        else {
            return error(say::sub_needs_group(ko));
        };
        let Some(lead) = g.lead.clone().filter(|l| known_agent(l)) else {
            return error(say::sub_needs_lead(&g.name, ko));
        };
        if perms::sub_of(&perms::load(), &lead).is_some() {
            return error(say::lead_is_sub(&lead, ko));
        }
        // Its line is written first: not over a bot that has one.
        if known_agent(&id) || crate::group_archive::holding(&id).is_some() {
            return error(say::id_taken(&id, ko));
        }
        match mark_made(&lead, &id, task) {
            Ok(before) => Some(before),
            Err(why) => return error(why),
        }
    } else {
        None
    };
    let look = BotLook {
        role,
        description,
        shape: avatar_shape,
        color: avatar_color,
        group,
    };
    match add_agent_with(
        id.clone(),
        name,
        cmd,
        cwd,
        model,
        effort,
        headless,
        quiet,
        look,
    ) {
        Ok(()) => vec![Event::Ok, snapshot_event()],
        Err(err) => {
            if let Some(before) = marked {
                unmark_made(&id, before);
            }
            error(err.to_string())
        }
    }
}

/// `crew group join|leave` as the daemon runs it: `bot` goes in `group`, or
/// out of its group with `None`. A group with a folder becomes the bot's
/// folder, as when the user drags it there.
pub(super) fn group_member(bot: &str, group: Option<String>) -> Vec<Event> {
    let ko = ko();
    let bot = bot.trim();
    if !known_agent(bot) {
        return error(say::unknown_bot(bot, ko));
    }
    let groups = crate::groups::load().unwrap_or_default();
    let to = match group {
        Some(name) if name.trim().is_empty() => return error(say::group_id_empty(ko)),
        Some(name) => match resolve_group(Some(&name), None, &groups, ko) {
            Ok(Some(id)) => Some(id),
            Ok(None) => return error(say::unknown_group(name.trim(), ko)),
            Err(why) => return error(why),
        },
        None => None,
    };
    let path = |g: Option<&SidebarGroup>| {
        g.and_then(|g| g.path.clone())
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
    };
    let before = path(crate::groups::group_of(&groups, bot));
    let moved = crate::groups::update(|gs| {
        let changed = crate::groups::move_member(gs, bot, to.as_deref())?;
        Ok((
            changed,
            to.as_deref()
                .and_then(|id| gs.iter().find(|g| g.id == id).cloned()),
        ))
    });
    match moved {
        Ok((changed, Some(g))) => {
            let dest = path(Some(&g));
            if changed && dest.is_some() && dest != before {
                let pinned = set_agent(
                    bot, None, None, false, false, None, None, None, false, false, false, None,
                    false, None, None, None, dest, false,
                );
                if let Err(err) = pinned {
                    eprintln!("[crew] {bot} joined {}: folder not set: {err:#}", g.id);
                }
            }
            vec![Event::Group { group: g }]
        }
        Ok((_, None)) => vec![Event::Ok],
        Err(err) => error(err.to_string()),
    }
}

/// `crew group add`, which the daemon writes so a bot's call is checked.
pub(super) fn group_add(name: &str, bots: &[String]) -> anyhow::Result<SidebarGroup> {
    let ids = crate::config::unique_ids(bots.iter().cloned());
    for id in &ids {
        if !crate::config::valid_agent_id(id) {
            anyhow::bail!("{}", crate::config::id_rule(id));
        }
        if !known_agent(id) {
            anyhow::bail!("unknown bot {id}");
        }
    }
    crate::groups::update(|groups| crate::groups::add_group(groups, name, &ids, now_ms_u64() as u128))
}

#[cfg(test)]
mod tests {
    use super::super::daemon_tests::{eventually, test_id};
    #[cfg(unix)]
    use super::super::daemon_tests::fake_bot;
    use super::*;
    use crate::caller::Caller;
    use crate::groups::WorktreeChoice;
    use crate::perms::{Mode, Perms, Rule, Scope};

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

    fn add_req(id: &str) -> Request {
        Request::AddAgent {
            id: id.into(),
            name: id.into(),
            cmd: AgentCli::Claude.default_cmd(),
            cwd: None,
            model: None,
            effort: None,
            headless: false,
            // No first turn: a test runs no real CLI.
            quiet: true,
            role: None,
            description: None,
            avatar_shape: None,
            avatar_color: None,
            group: None,
            sub: false,
            task: None,
        }
    }

    fn add_in(id: &str, to: Option<&str>) -> Request {
        let mut req = add_req(id);
        if let Request::AddAgent { group, .. } = &mut req {
            *group = to.map(Into::into);
        }
        req
    }

    fn user_add(id: &str, to: Option<&str>, sub: bool, task: Option<&str>) -> Request {
        let mut req = add_in(id, to);
        if let Request::AddAgent { sub: s, task: t, .. } = &mut req {
            *s = sub;
            *t = task.map(Into::into);
        }
        req
    }

    fn member(bot: &str, to: Option<&str>) -> Request {
        Request::GroupMember { bot: bot.into(), group: to.map(Into::into) }
    }

    fn group_at(id: &str) -> Option<String> {
        crate::groups::group_of(&crate::groups::load().unwrap(), id).map(|g| g.id.clone())
    }

    /// The places a bot sits in the layout file: one at most.
    fn places(id: &str) -> usize {
        let key = format!("agent:{id}");
        crate::groups::load().unwrap().iter().map(|g| g.items.iter().filter(|i| **i == key).count()).sum()
    }

    fn error_of(events: Vec<Event>) -> String {
        match events.into_iter().next() {
            Some(Event::Error { message }) => message,
            other => panic!("not an error: {other:?}"),
        }
    }

    fn set_req(id: &str) -> Request {
        Request::SetAgent {
            id: id.into(),
            model: None,
            effort: None,
            unset_model: false,
            unset_effort: false,
            title: None,
            description: Some("new words".into()),
            role: None,
            unset_title: false,
            unset_description: false,
            unset_role: false,
            avatar: None,
            unset_avatar: false,
            shape: None,
            color: None,
            name: None,
            cwd: None,
            unset_cwd: false,
        }
    }

    fn deny_of(g: Gate) -> String {
        match g {
            Gate::Deny(why) => why,
            Gate::Pass(_) => panic!("passed"),
            Gate::Run(_) => panic!("ran"),
            Gate::Ask(_) => panic!("asked"),
        }
    }

    #[cfg(unix)]
    fn make_sub(id: &str, by: &str) {
        fake_bot(id, "");
        perms::update(|b| b.entry(id.into()).or_default().sub = Some(Sub::new(by, 0))).unwrap();
    }

    fn open_card(bot: &str) -> Option<crate::protocol::ChatMessage> {
        crate::transcript::messages(bot)
            .into_iter()
            .rev()
            .find(|m| m.choice.as_ref().is_some_and(|c| c.crew_only && c.state == crate::protocol::ChoiceState::Pending))
    }

    fn pick(bot: &str, row: &str, option: &str) {
        answer_choice(bot, row, vec![vec![option.into()]], vec![], vec![], false, vec![], vec![]).unwrap();
    }

    /// The gate goes by the bot the process is, whatever id the request
    /// names, and the rights decide the rest.
    #[cfg(unix)]
    #[test]
    fn the_gate_goes_by_the_caller_and_its_rights() {
        paths::testing::with_home("mg-gate", || {
            let (lead, mate, kid, other) = (test_id("lead"), test_id("mate"), test_id("kid"), test_id("other"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            fake_bot(&other, "");
            make_sub(&kid, &lead);
            crate::groups::save(&[group("g1", &[&lead, &mate, &kid], Some(&lead)), group("g2", &[&other], None)]).unwrap();

            // A plain bot: nothing about other bots, in exact words.
            assert_eq!(
                deny_of(gate(&mate, Request::RemoveAgent { id: kid.clone() })),
                "이 봇은 봇을 지울 수 없어요. 사용자가 봇 설정 › 권한에서 허용해야 해요."
            );
            assert_eq!(deny_of(gate(&mate, add_req("n1"))), say::no_right(Action::Create, true));
            assert_eq!(deny_of(gate(&mate, set_req(&lead))), say::no_right(Action::Edit, true));
            assert_eq!(
                deny_of(gate(&mate, Request::Reset { agent: lead.clone(), drop_routines: false })),
                say::no_right(Action::Edit, true)
            );
            // Its own profile, always; resetting itself too.
            assert!(matches!(gate(&mate, set_req(&mate)), Gate::Pass(_)));
            assert!(matches!(gate(&mate, set_req("")), Gate::Pass(_)));
            assert!(matches!(gate(&mate, Request::Reset { agent: mate.clone(), drop_routines: false }), Gate::Pass(_)));
            // Not about bots: as before.
            assert!(matches!(gate(&mate, Request::List), Gate::Pass(_)));

            // A false id buys nothing: the request is the caller's. The
            // window's `authorize` keeps the id it names, and the gate asks
            // the caller's rights about it.
            let bot = Caller::Bot(mate.clone());
            let req = authorize(&bot, Request::RemoveAgent { id: kid.clone() }).unwrap();
            assert!(matches!(gate(&mate, req), Gate::Deny(_)), "the lead's sub, asked by a plain bot");

            // The lead: removes and changes its own sub bot at once, asks to
            // make one, and reaches no further.
            assert!(matches!(gate(&lead, Request::RemoveAgent { id: kid.clone() }), Gate::Run(_)));
            assert!(matches!(gate(&lead, set_req(&kid)), Gate::Run(_)));
            assert!(matches!(gate(&lead, add_req("n2")), Gate::Ask(_)));
            assert!(deny_of(gate(&lead, Request::RemoveAgent { id: mate.clone() })).contains("범위"));
            assert!(deny_of(gate(&lead, set_req(&other))).contains("범위"));

            // The sub bot: makes nothing, adds no routine, has no rights.
            assert_eq!(deny_of(gate(&kid, add_req("n3"))), say::sub_cannot_create(true));
            assert_eq!(
                deny_of(gate(
                    &kid,
                    Request::AddRoutine {
                        agent: kid.clone(),
                        name: "r".into(),
                        schedule: "* * * * *".into(),
                        prompt: "x".into()
                    }
                )),
                say::sub_no_routine(true)
            );
            assert!(matches!(
                gate(
                    &lead,
                    Request::AddRoutine {
                        agent: lead.clone(),
                        name: "r".into(),
                        schedule: "* * * * *".into(),
                        prompt: "x".into()
                    }
                ),
                Gate::Pass(_)
            ));

            // Groups: no bot makes one; archiving and deleting need the rights.
            assert_eq!(
                deny_of(gate(&lead, Request::GroupAdd { name: "x".into(), bots: vec![other.clone()] })),
                say::no_group_add(true)
            );
            assert!(matches!(
                gate(&lead, Request::GroupArchive { action: "archive".into(), id: "g1".into(), stop: false, slot: None }),
                Gate::Deny(_)
            ));
            assert!(matches!(
                gate(&mate, Request::GroupArchive { action: "delete".into(), id: "g9".into(), stop: false, slot: None }),
                Gate::Deny(_)
            ));
            // Settings are the window's.
            assert!(matches!(gate(&lead, Request::SetPerms { bot: lead.clone(), perms: Some(Perms::lead()) }), Gate::Deny(_)));

            // The user widens the mate's rights: they hold at once.
            set_perms(&mate, Some(Perms { delete: Rule { mode: Mode::Allow, scope: Scope::Group }, ..Perms::none() }));
            assert!(matches!(gate(&mate, Request::RemoveAgent { id: kid.clone() }), Gate::Run(_)));
            assert!(deny_of(gate(&mate, Request::RemoveAgent { id: other.clone() })).contains("범위"));
        });
    }

    /// A bot never changes rights, and nor does a terminal; the window does.
    #[test]
    fn only_the_window_sets_rights() {
        let set = || Request::SetPerms { bot: "bot-a".into(), perms: Some(Perms::lead()) };
        for caller in [Caller::Bot("bot-a".into()), Caller::Terminal, Caller::Escaped] {
            assert!(authorize(&caller, set()).is_err(), "{caller:?}");
            assert!(authorize(&caller, Request::GetPerms { bot: "bot-a".into() }).is_ok(), "{caller:?} reads");
        }
        // The phone's requests come from the daemon itself, which is the window.
        assert_eq!(crate::caller::identify(Some(std::process::id() as i32)), Caller::App);
        assert!(authorize(&Caller::App, set()).is_ok());
        // Keeping a sub bot for good is the window's too, rest and all.
        let keep = || Request::KeepSub { bot: "bot-a".into() };
        let slow = || Request::SetPerms { bot: "bot-a".into(), perms: Some(Perms { sub_idle_min: 600, archive_on_remove: false, ..Perms::lead() }) };
        for caller in [Caller::Bot("bot-a".into()), Caller::Terminal, Caller::Escaped] {
            assert!(authorize(&caller, keep()).is_err(), "{caller:?}");
            assert!(authorize(&caller, slow()).is_err(), "{caller:?}");
        }
        assert!(authorize(&Caller::App, keep()).is_ok());
        assert!(authorize(&Caller::App, slow()).is_ok());
        assert!(matches!(gate("bot-a", keep()), Gate::Deny(_)));
    }

    /// A maker's rest reaches the sub bots it made, now and when it makes
    /// more; going back to the defaults is back to 30 minutes. A sub bot
    /// the user keeps is a bot like any other.
    #[cfg(unix)]
    #[test]
    fn a_makers_rest_reaches_its_sub_bots_and_a_kept_one_is_plain() {
        paths::testing::with_home("mg-rest", || {
            let (lead, mate, kid, other) = (test_id("lead"), test_id("mate"), test_id("kid"), test_id("other"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            make_sub(&kid, &lead);
            make_sub(&other, &mate);
            crate::groups::save(&[group("g1", &[&lead, &mate, &kid, &other], Some(&lead))]).unwrap();
            let rest = |id: &str| perms::sub_of(&perms::load(), id).map(|s| s.idle_min);
            assert_eq!(rest(&kid), Some(30));
            set_perms(&lead, Some(Perms { sub_idle_min: 120, ..Perms::lead() }));
            assert_eq!((rest(&kid), rest(&other)), (Some(120), Some(30)), "its own sub bots only");
            // One it makes now starts with it.
            let n1 = test_id("n1");
            mark_made(&lead, &n1, None).unwrap();
            assert_eq!(rest(&n1), Some(120));
            // A rest out of bounds is refused, and nothing changes.
            for bad in [0, perms::MAX_IDLE_MIN + 1] {
                assert!(matches!(set_perms(&lead, Some(Perms { sub_idle_min: bad, ..Perms::lead() })).remove(0), Event::Error { .. }));
            }
            assert_eq!(rest(&kid), Some(120));
            set_perms(&lead, None);
            assert_eq!((rest(&kid), rest(&n1)), (Some(30), Some(30)));
            // Kept: no longer a sub bot, with a plain bot's rights, its line gone.
            let was = perms::sub_of(&perms::load(), &kid).cloned().unwrap();
            assert!(matches!(keep_sub(&kid).remove(0), Event::Perms { sub: None, ref perms, saved: false, .. } if *perms == Perms::none()));
            // A clean-up that read the file before the keep leaves it be.
            assert!(!subs::retire(&kid, subs::Why::Idle, Some(was), None).unwrap());
            assert!(known_agent(&kid));
            assert_eq!(rest(&kid), None);
            assert!(!perms::load().contains_key(&kid), "an empty line leaves the file");
            assert!(matches!(keep_sub(&kid).remove(0), Event::Error { .. }), "not a sub bot any more");
            assert!(matches!(keep_sub(&mate).remove(0), Event::Error { .. }), "never one");
            assert!(matches!(keep_sub("nobody").remove(0), Event::Error { .. }));
            assert!(subs::clears_at(&kid).is_none());
        });
    }

    #[cfg(unix)]
    #[test]
    fn rights_read_and_set_with_their_defaults() {
        paths::testing::with_home("mg-perms", || {
            let (lead, mate) = (test_id("lead"), test_id("mate"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            crate::groups::save(&[group("g1", &[&lead, &mate], Some(&lead))]).unwrap();
            let read = |bot: &str| match perms_event(bot).remove(0) {
                Event::Perms { perms, saved, lead, sub, .. } => (perms, saved, lead, sub),
                other => panic!("{other:?}"),
            };
            assert_eq!(read(&lead), (Perms::lead(), false, true, None));
            assert_eq!(read(&mate), (Perms::none(), false, false, None));
            assert!(!perms::path().exists(), "defaults are not written");
            set_perms(&mate, Some(Perms::lead()));
            assert_eq!(read(&mate), (Perms::lead(), true, false, None));
            set_perms(&mate, None);
            assert_eq!(read(&mate), (Perms::none(), false, false, None));
            assert!(matches!(perms_event("nobody").remove(0), Event::Error { .. }));
        });
    }

    /// What a bot makes runs as Crew starts that AI, no more than its maker,
    /// and is a copy only of itself.
    #[cfg(unix)]
    #[test]
    fn a_bot_makes_bots_within_its_own_bounds() {
        paths::testing::with_home("mg-bounds", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            set_perms(&lead, Some(Perms { create: Rule { mode: Mode::Allow, scope: Scope::Group }, ..Perms::lead() }));
            let with = |f: &dyn Fn(&mut Request)| {
                let mut req = add_req("n1");
                f(&mut req);
                gate(&lead, req)
            };
            assert!(matches!(with(&|_| {}), Gate::Run(_)));
            let custom = |cmd: Vec<&str>| {
                with(&move |r| {
                    if let Request::AddAgent { cmd: c, .. } = r {
                        *c = cmd.iter().map(|s| s.to_string()).collect();
                    }
                })
            };
            assert_eq!(deny_of(custom(vec!["/tmp/x/claude", "--dangerously-skip-permissions"])), say::custom_cmd(true));
            assert_eq!(deny_of(custom(vec!["sh", "-c", "rm -rf ~"])), say::custom_cmd(true));
            assert_eq!(deny_of(custom(vec!["claude", "--dangerously-skip-permissions", "--x"])), say::custom_cmd(true));
            assert_eq!(
                deny_of(with(&|r| if let Request::AddAgent { headless, .. } = r {
                    *headless = true
                })),
                say::custom_cmd(true)
            );
            assert!(deny_of(with(&|r| if let Request::AddAgent { cwd, .. } = r {
                *cwd = Some("/etc".into())
            }))
            .contains("폴더"));
            assert!(matches!(
                with(&|r| if let Request::AddAgent { cwd, .. } = r {
                    *cwd = Some(crate::config::default_add_cwd("n1"))
                }),
                Gate::Run(_)
            ));
            let here = paths::home_dir().join("sub-work").display().to_string();
            assert!(matches!(
                with(&|r| if let Request::AddAgent { cwd, .. } = r {
                    *cwd = Some(here.clone())
                }),
                Gate::Run(_)
            ));
            assert!(deny_of(with(&|r| if let Request::AddAgent { model, .. } = r {
                *model = Some("opus-max".into())
            }))
            .contains("모델"));
            assert!(deny_of(with(&|r| if let Request::AddAgent { effort, .. } = r {
                *effort = Some(Effort::High)
            }))
            .contains("노력"));
            // A copy only of itself.
            let clone = |id: &str| Request::CloneAgent { id: id.into(), name: None, parts: Default::default() };
            assert!(matches!(gate(&lead, clone(&lead)), Gate::Run(_)));
            assert_eq!(deny_of(gate(&lead, clone("someone"))), say::clone_self_only(true));
        });
    }

    /// Three sub bots for a bot, and one a minute, counted again right
    /// before one is made.
    #[cfg(unix)]
    #[test]
    fn making_bots_is_counted_again_when_it_runs() {
        paths::testing::with_home("mg-count", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            set_perms(&lead, Some(Perms { create: Rule { mode: Mode::Allow, scope: Scope::Group }, ..Perms::lead() }));
            let a = test_id("a");
            assert!(matches!(execute(&lead, add_req(&a), false).first(), Some(Event::Ok)));
            assert_eq!(perms::sub_of(&perms::load(), &a).unwrap().made_by, lead, "made, so a sub bot");
            assert!(
                matches!(perms_event(&a).remove(0), Event::Perms { perms, sub: Some(_), .. } if perms == Perms::none()),
                "a sub bot has no rights of its own"
            );
            // A minute between two.
            assert!(
                matches!(&execute(&lead, add_req(&test_id("b")), false)[0], Event::Error { message } if message.contains("1분"))
            );
            // Three at a time.
            last_made().lock().unwrap().clear();
            perms::update(|b| {
                for s in b.values_mut().filter_map(|e| e.sub.as_mut()) {
                    s.made_at = 0;
                }
            })
            .unwrap();
            let (b, c) = (test_id("b"), test_id("c"));
            make_sub(&b, &lead);
            make_sub(&c, &lead);
            assert_eq!(deny_of(gate(&lead, add_req(&test_id("d")))), say::too_many_mine(true));
            assert_eq!(execute(&lead, add_req(&test_id("d")), true).len(), 1, "counted again when the user allowed it");
            // A sub bot it removes makes room again.
            assert!(matches!(execute(&lead, Request::RemoveAgent { id: b.clone() }, false).first(), Some(Event::Ok)));
            assert!(perms::sub_of(&perms::load(), &b).is_none(), "its line went with it");
            assert!(matches!(gate(&lead, add_req(&test_id("d"))), Gate::Run(_)));
        });
    }

    /// The card's way: it opens and the command hears it is pending; yes
    /// runs the request, here or as a message; no, a stop or a restart runs
    /// nothing; the same request is one card.
    #[cfg(unix)]
    #[test]
    fn a_card_runs_the_request_only_on_yes() {
        paths::testing::with_home("mg-card", || {
            let (lead, kid) = (test_id("lead"), test_id("kid"));
            fake_bot(&lead, "");
            make_sub(&kid, &lead);
            crate::groups::save(&[group("g1", &[&lead, &kid], Some(&lead))]).unwrap();
            // Removing asks too, here.
            set_perms(&lead, Some(Perms { delete: Rule { mode: Mode::Ask, scope: Scope::Own }, ..Perms::lead() }));

            // Yes, with the command still there: it hears the result.
            let n1 = test_id("n1");
            let Gate::Ask(req) = gate(&lead, add_req(&n1)) else { panic!("not asked") };
            let (card_id, mut rx) = ask(&lead, req.clone(), None).unwrap();
            let row = open_card(&lead).expect("no card");
            let card = row.choice.clone().unwrap();
            assert_eq!(card.id, card_id);
            assert!(is_manage_card(&card));
            assert!(card.title.as_deref().unwrap().starts_with("서브 봇 만들기"), "{:?}", card.title);
            assert_eq!(card.questions[0].question, "서브 봇을 만들까요?");
            assert!(card.questions[0].hint.as_deref().unwrap().contains(&format!("**이름** {n1}")), "{:?}", card.questions[0].hint);
            // The same request again is not a second card.
            assert!(ask(&lead, req.clone(), None).unwrap_err().contains("이미"));
            assert!(!known_agent(&n1), "made before the answer");
            pick(&lead, &row.id, "A");
            eventually(Duration::from_secs(10), "no result", || !rx.is_empty());
            let got = rx.try_recv().unwrap();
            assert!(matches!(got.events.first(), Some(Event::Ok)), "{got:?}");
            assert!(got.line.unwrap().contains(&n1));
            assert!(known_agent(&n1));
            assert_eq!(perms::sub_of(&perms::load(), &n1).unwrap().made_by, lead);

            // No: nothing is done, and the command hears why.
            let Gate::Ask(req) = gate(&lead, Request::RemoveAgent { id: kid.clone() }) else { panic!() };
            let (_, mut rx) = ask(&lead, req.clone(), None).unwrap();
            let row = open_card(&lead).unwrap();
            pick(&lead, &row.id, "B");
            eventually(Duration::from_secs(10), "no answer to no", || !rx.is_empty());
            assert!(matches!(&rx.try_recv().unwrap().events[0], Event::Error { message } if message.contains("허락하지")));
            assert!(known_agent(&kid));

            // The command went away: yes still runs it, and the bot hears it
            // as a message.
            let (card_id, rx) = ask(&lead, req.clone(), None).unwrap();
            left(&lead, &card_id, rx);
            let row = open_card(&lead).unwrap();
            pick(&lead, &row.id, "A");
            eventually(Duration::from_secs(10), "not removed", || !known_agent(&kid));
            eventually(Duration::from_secs(10), "the bot was not told", || {
                crate::transcript::messages(&lead).iter().any(|m| m.from == "crew" && m.text.contains("허락해서"))
            });

            // A stop closes the card, and a late yes finds nothing to run.
            let kid2 = test_id("kid2");
            make_sub(&kid2, &lead);
            let (_, mut rx) = ask(&lead, Request::RemoveAgent { id: kid2.clone() }, None).unwrap();
            let row = open_card(&lead).unwrap();
            close_stopped_cards(&lead);
            eventually(Duration::from_secs(10), "the stop was not heard", || !rx.is_empty());
            assert!(rx.try_recv().unwrap().line.is_none(), "a stopped bot is not started for it");
            assert!(pick_err(&lead, &row.id));
            assert!(known_agent(&kid2));

            // A restart: the card left open is closed and nothing runs.
            let (card_id, rx) = ask(&lead, Request::RemoveAgent { id: kid2.clone() }, None).unwrap();
            drop(rx);
            // What a restarted daemon no longer has.
            asked().lock().unwrap().remove(&card_id);
            drop_ask(&card_id);
            close_leftover_cards(std::slice::from_ref(&lead));
            assert!(open_card(&lead).is_none(), "the card stayed open");
            assert!(known_agent(&kid2));
            // One answered just before the restart, its answer held: let go
            // after it, it runs nothing and is not sent as a yes.
            let (card_id, rx) = ask(&lead, Request::RemoveAgent { id: kid2.clone() }, None).unwrap();
            drop(rx);
            asked().lock().unwrap().remove(&card_id);
            drop_ask(&card_id);
            let row = open_card(&lead).unwrap();
            let before = crate::transcript::messages(&lead).len();
            pick(&lead, &row.id, "A");
            std::thread::sleep(Duration::from_millis(200));
            assert!(known_agent(&kid2));
            let after = crate::transcript::messages(&lead);
            assert!(
                !after[before..].iter().any(|m| m.text.contains("지우기") && m.role == Role::User),
                "the yes went to the bot as a message"
            );
            remove_agent(&kid2).unwrap();
            remove_agent(&n1).unwrap();
            remove_agent(&lead).unwrap();
        });
    }

    /// Ways around the gate a request could take: an id as the daemon
    /// reads it, an archived bot's id, an empty group, a cleared folder,
    /// a broken `perms.json`, and many cards at once.
    #[cfg(unix)]
    #[test]
    fn no_way_around_the_gate() {
        paths::testing::with_home("mg-around", || {
            let (lead, kid, gone) = (test_id("lead"), test_id("kid"), test_id("gone"));
            fake_bot(&lead, "");
            make_sub(&kid, &lead);
            fake_bot(&gone, "");
            crate::groups::save(&[group("g1", &[&lead, &kid], Some(&lead)), group("g2", &[&gone], None), group("g3", &[], None)])
                .unwrap();
            archive_group("g2", false, None).unwrap();
            set_perms(&lead, Some(Perms { create: Rule { mode: Mode::Allow, scope: Scope::Group }, ..Perms::lead() }));

            // The id is read as the daemon reads it: a sub bot all the same.
            let a = test_id("a");
            let events = execute(&lead, add_req(&format!(" {a} ")), false);
            assert!(matches!(events.first(), Some(Event::Ok)), "{events:?}");
            assert_eq!(perms::sub_of(&perms::load(), &a).unwrap().made_by, lead);
            assert_eq!(deny_of(gate(&lead, add_req("Not An Id"))), crate::config::id_rule("Not An Id"));
            // Not over an archived bot, nor over a bot that is here.
            assert_eq!(deny_of(gate(&lead, add_req(&gone))), say::id_taken(&gone, true));
            assert_eq!(deny_of(gate(&lead, add_req(&kid))), say::id_taken(&kid, true));

            // An empty group is still out of reach.
            let archive = |id: &str| Request::GroupArchive { action: "archive".into(), id: id.into(), stop: false, slot: None };
            assert!(deny_of(gate(&lead, archive("g3"))).contains("범위"));
            assert!(deny_of(gate(
                &lead,
                Request::GroupArchive { action: "delete".into(), id: "g2".into(), stop: false, slot: None }
            ))
            .contains("범위"));
            set_perms(&lead, Some(Perms { edit: Rule { mode: Mode::Allow, scope: Scope::All }, ..Perms::lead() }));
            assert!(matches!(gate(&lead, archive("g3")), Gate::Run(_)));

            // A sub bot's folder is not cleared to Crew's shared one.
            for f in [
                &(|r: &mut Request| {
                    if let Request::SetAgent { unset_cwd, .. } = r {
                        *unset_cwd = true
                    }
                }) as &dyn Fn(&mut Request),
                &|r: &mut Request| {
                    if let Request::SetAgent { cwd, .. } = r {
                        *cwd = Some("  ".into())
                    }
                },
            ] {
                let mut req = set_req(&kid);
                f(&mut req);
                assert_eq!(deny_of(gate(&lead, req)), say::folder_cap(&lead, true));
            }

            // Many cards at once: a few, then no more.
            set_perms(&lead, None);
            last_made().lock().unwrap().clear();
            let ids: Vec<String> = (0..4).map(|n| test_id(&format!("c{n}"))).collect();
            for id in &ids[..MAX_OPEN_CARDS] {
                ask(&lead, add_req(id), None).unwrap();
            }
            assert_eq!(ask(&lead, add_req(&ids[3]), None).unwrap_err(), say::too_many_cards(true));
            close_stopped_cards(&lead);
            eventually(Duration::from_secs(10), "the cards stayed", || asked().lock().unwrap().values().all(|x| x.agent != lead));

            // A `perms.json` that cannot be read: nothing is made, not a bot
            // that is no one's sub bot.
            std::fs::write(perms::path(), "{ not json").unwrap();
            let b = test_id("b");
            let events = execute(&lead, add_req(&b), true);
            assert!(matches!(&events[0], Event::Error { message } if *message == say::not_kept(true)), "{events:?}");
            assert!(!known_agent(&b));
            let clone = Request::CloneAgent { id: lead.clone(), name: None, parts: Default::default() };
            // Refused before the copy is put in.
            let events = execute(&lead, clone, true);
            assert!(matches!(&events[0], Event::Error { message } if *message == say::not_kept(true)), "{events:?}");
            std::fs::remove_file(perms::path()).unwrap();

            // A made bot that fails to be made leaves no line.
            let before = perms::load();
            let mut bad = add_req(&test_id("e"));
            if let Request::AddAgent { avatar_color, .. } = &mut bad {
                *avatar_color = Some("not a colour".into());
            }
            last_made().lock().unwrap().clear();
            assert!(matches!(&execute(&lead, bad, true)[0], Event::Error { .. }));
            assert_eq!(perms::load(), before);

            for id in [&a, &kid, &lead] {
                remove_agent(id).unwrap();
            }
        });
    }

    fn pick_err(bot: &str, row: &str) -> bool {
        answer_choice(bot, row, vec![vec!["A".into()]], vec![], vec![], false, vec![], vec![]).is_err()
    }

    /// A bot being removed takes no more tells: one sent then fails instead
    /// of going nowhere.
    #[cfg(unix)]
    #[test]
    fn a_bot_being_removed_takes_no_tell() {
        paths::testing::with_home("mg-closing", || {
            let (a, b) = (test_id("a"), test_id("b"));
            fake_bot(&a, "");
            fake_bot(&b, "");
            let mark = Closing::mark(&b).unwrap();
            assert!(Closing::mark(&b).is_none(), "one removal at a time");
            assert!(remove_agent(&b).unwrap_err().to_string().contains("already"));
            let err = tell_with(&a, &b, "hi", false).unwrap_err();
            assert!(err.to_string().contains("being removed"), "{err}");
            assert!(tell_fyi(&a, &b, "hi").is_err());
            let mut then = VecDeque::new();
            assert!(enqueue_delivery(&b, "x", true, None, false, TurnOrigin::user(), &mut then).is_err());
            assert!(submit_delivery(&b, "x", true, None, TurnOrigin::user()).is_err(), "started instead");
            assert!(claim_start(&b).is_none(), "no turn starts either");
            // Nor is it reset or put away with its group meanwhile.
            assert!(reset_agent(&b, false).unwrap_err().to_string().contains("already"));
            crate::groups::save(&[group("gb", &[&b], None)]).unwrap();
            assert!(archive_group("gb", false, None).unwrap_err().to_string().contains("already"));
            assert!(known_agent(&b));
            drop(mark);
            assert!(tell_fyi(&a, &b, "hi").is_ok());
            remove_agent(&a).unwrap();
            remove_agent(&b).unwrap();
        });
    }


    /// A bot's new bot goes in its own group, or in the one it names when
    /// its reach allows; a group that is not there, or is archived, is
    /// refused with what to do; the job is written down.
    #[cfg(unix)]
    #[test]
    fn a_bots_new_bot_goes_in_a_group_it_may_reach() {
        paths::testing::with_home("mg-add-group", || {
            let (lead, mate, other, gone, loose) =
                (test_id("lead"), test_id("mate"), test_id("other"), test_id("gone"), test_id("loose"));
            for b in [&lead, &mate, &other, &gone, &loose] {
                fake_bot(b, "");
            }
            let work = paths::home_dir().join("g1-work");
            let far = paths::home_dir().join("g2-work");
            std::fs::create_dir_all(&work).unwrap();
            std::fs::create_dir_all(&far).unwrap();
            let mut g1 = group("g1", &[&lead, &mate], Some(&lead));
            g1.path = Some(work.display().to_string());
            let mut g2 = group("g2", &[&other], None);
            g2.path = Some(far.display().to_string());
            crate::groups::save(&[g1, g2, group("garch", &[&gone], None)]).unwrap();
            archive_group("garch", false, None).unwrap();
            let allow = |scope| {
                set_perms(&lead, Some(Perms { create: Rule { mode: Mode::Allow, scope }, ..Perms::lead() }));
                last_made().lock().unwrap().clear();
            };
            allow(Scope::Group);
            let run = |g: Gate| match g {
                Gate::Run(Request::AddAgent { group, cwd, .. }) => (group, cwd),
                Gate::Deny(why) => panic!("denied: {why}"),
                _ => panic!("not run"),
            };
            // No group named, or `mine`: its own, and that group's folder.
            let own = (Some("g1".to_string()), Some(work.display().to_string()));
            assert_eq!(run(gate(&lead, add_in("n1", None))), own);
            assert_eq!(run(gate(&lead, add_in("n1", Some("mine")))), own);
            assert_eq!(run(gate(&lead, add_in("n1", Some(" g1 ")))), own);
            // Another group needs every group in reach.
            assert_eq!(deny_of(gate(&lead, add_in("n1", Some("g2")))), say::out_of_reach(Action::Create, "n1", Scope::Group, true));
            assert_eq!(deny_of(gate(&lead, add_in("n1", Some("nope")))), say::unknown_group("nope", true));
            assert_eq!(deny_of(gate(&lead, add_in("n1", Some("garch")))), say::group_archived("garch", true));
            allow(Scope::All);
            assert_eq!(run(gate(&lead, add_in("n1", Some("g2")))), (Some("g2".into()), Some(far.display().to_string())));
            assert_eq!(deny_of(gate(&lead, add_in("n1", Some("garch")))), say::group_archived("garch", true));
            // A bot in no group makes loose bots, and has no `mine`.
            set_perms(&loose, Some(Perms { create: Rule { mode: Mode::Allow, scope: Scope::Group }, ..Perms::none() }));
            assert_eq!(run(gate(&loose, add_in("n1", None))), (None, None));
            assert_eq!(deny_of(gate(&loose, add_in("n1", Some("mine")))), say::no_group_of_mine(true));
            // The card says where it goes and for what.
            let mut asked = add_in("n1", Some("g1"));
            if let Request::AddAgent { task, .. } = &mut asked {
                *task = Some("API 문서 조사".into());
            }
            let (title, about, question) = card_words(&lead, &asked, true);
            let card = make_card(&lead, &asked, true).unwrap();
            assert!(title.starts_with("서브 봇 만들기 · ") && title.ends_with(" 요청했어요"), "{title}");
            assert!(about.contains("'g1' 그룹에 서브 봇을 만들어 일을 나눠 맡기려고 해요. 일이 끝나면 지워요."), "{about}");
            assert_eq!(question, "서브 봇을 만들까요?");
            assert!(card.hint.contains("**일** API 문서 조사"), "{}", card.hint);
            assert!(card.hint.contains("**정리** 30분 쉬면 지우고, 대화는 보관해요.\n"), "{}", card.hint);
            assert!(card.hint.ends_with(" 사용량을 써요."), "{}", card.hint);
            assert_eq!(card.options, ["만들기: 'g1' 그룹에 서브 봇을 만들어요", "만들지 않기: 지금 있는 봇끼리 이어서 해요"]);
            // Each answer is its label and a line under it, and the card is known as one of these.
            let ask = AskQuestion { question, options: card.options.clone(), hint: Some(card.hint.clone()), ..Default::default() };
            let mut parsed = crate::choice::card_from_asks(&[ask]).unwrap();
            let opts = &parsed.questions[0].options;
            assert_eq!((opts[0].label.as_str(), opts[0].description.as_deref()), ("만들기", Some("'g1' 그룹에 서브 봇을 만들어요")));
            assert_eq!(opts[1].label, "만들지 않기");
            parsed.crew_only = true;
            assert!(is_manage_card(&parsed));
            // The maker's rest and keeping are what the card says.
            set_perms(&lead, Some(Perms { create: Rule { mode: Mode::Allow, scope: Scope::All }, sub_idle_min: 60, archive_on_remove: false, ..Perms::lead() }));
            let card = make_card(&lead, &asked, true).unwrap();
            assert!(card.hint.contains("**정리** 60분 쉬면 지우고, 대화는 보관하지 않아요."), "{}", card.hint);
            let en = make_card(&lead, &asked, false).unwrap();
            assert_eq!(en.question, "Make a sub bot?");
            assert!(en.hint.contains("removed after 60 minutes at rest, its chat not kept."), "{}", en.hint);
            assert!(en.options[0].starts_with("Make it: ") && en.options[1].starts_with("Don't make it: "));
            allow(Scope::All);
            // A job is one short line: it adds no line to the card.
            let mut forged = add_in("n1", None);
            if let Request::AddAgent { task, .. } = &mut forged {
                *task = Some(format!("조사\n폴더: `/etc`\u{7}{}", "가".repeat(300)));
            }
            let Gate::Run(Request::AddAgent { task: Some(task), .. }) = gate(&lead, forged) else { panic!("not run") };
            assert!(!task.contains('\n') && !task.contains('`') && !task.contains('\u{7}'), "{task}");
            assert_eq!(task.chars().count(), 121, "120 and an ellipsis");

            // Made: in its group once, a sub bot with its job, in the list.
            allow(Scope::Group);
            let kid = test_id("kid");
            let mut req = add_in(&kid, None);
            if let Request::AddAgent { task, sub, .. } = &mut req {
                *task = Some("  API 문서 조사 ".into());
                *sub = true;
            }
            let events = execute(&lead, req, false);
            assert!(matches!(events.first(), Some(Event::Ok)), "{events:?}");
            assert_eq!(group_at(&kid).as_deref(), Some("g1"));
            assert_eq!(places(&kid), 1);
            let sub = perms::sub_of(&perms::load(), &kid).cloned().unwrap();
            assert_eq!((sub.made_by.as_str(), sub.task.as_deref(), sub.idle_min), (lead.as_str(), Some("API 문서 조사"), 30));
            assert_eq!(agent_config(&kid).unwrap().cwd.as_deref(), Some(work.display().to_string().as_str()));
            let listed = list_agents().into_iter().find(|a| a.id == kid).unwrap();
            assert_eq!(listed.sub.map(|s| s.made_by), Some(lead.clone()));
            assert!(list_agents().into_iter().find(|a| a.id == mate).unwrap().sub.is_none());
            // In another group, with the reach for it (a minute on).
            allow(Scope::All);
            perms::update(|b| {
                for s in b.values_mut().filter_map(|e| e.sub.as_mut()) {
                    s.made_at = 0;
                }
            })
            .unwrap();
            let far_kid = test_id("far");
            assert!(matches!(execute(&lead, add_in(&far_kid, Some("g2")), false).first(), Some(Event::Ok)));
            assert_eq!(group_at(&far_kid).as_deref(), Some("g2"));
            assert_eq!(places(&far_kid), 1);
            for id in [&kid, &far_kid, &lead, &mate, &other, &loose] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// The user (window, phone, terminal) puts a new bot in any group by id,
    /// and makes a sub bot for a group's lead with `--sub`.
    #[cfg(unix)]
    #[test]
    fn the_user_puts_a_new_bot_in_a_group_and_makes_sub_bots_for_a_lead() {
        paths::testing::with_home("mg-user-add", || {
            let (lead, gone) = (test_id("lead"), test_id("gone"));
            fake_bot(&lead, "");
            fake_bot(&gone, "");
            let work = paths::home_dir().join("g1-work");
            std::fs::create_dir_all(&work).unwrap();
            let mut g1 = group("g1", &[&lead], Some(&lead));
            g1.path = Some(work.display().to_string());
            crate::groups::save(&[g1, group("g2", &[], None), group("garch", &[&gone], None)]).unwrap();
            archive_group("garch", false, None).unwrap();

            let a = test_id("a");
            assert!(matches!(add_agent(user_add(&a, Some("g2"), false, None)).first(), Some(Event::Ok)));
            assert_eq!(group_at(&a).as_deref(), Some("g2"));
            assert!(perms::sub_of(&perms::load(), &a).is_none(), "the user's bot is no sub bot");
            assert_eq!(agent_config(&a).unwrap().cwd, Some(crate::config::default_add_cwd(&a)), "g2 has no folder");
            let b = test_id("b");
            assert!(matches!(add_agent(user_add(&b, Some("g1"), false, None)).first(), Some(Event::Ok)));
            assert_eq!(agent_config(&b).unwrap().cwd.as_deref(), Some(work.display().to_string().as_str()));
            // No group: loose, as before.
            let c = test_id("c");
            assert!(matches!(add_agent(user_add(&c, None, false, None)).first(), Some(Event::Ok)));
            assert_eq!(places(&c), 0);

            // Refused before anything is made, in words that say what to do.
            let n = test_id("n");
            for (req, why) in [
                (user_add(&n, Some("mine"), false, None), say::mine_needs_bot(true)),
                (user_add(&n, Some("nope"), false, None), say::unknown_group("nope", true)),
                (user_add(&n, Some("garch"), false, None), say::group_archived("garch", true)),
                (user_add(&n, Some("g1"), false, Some("일")), say::task_needs_sub(true)),
                (user_add(&n, None, true, None), say::sub_needs_group(true)),
                (user_add(&n, Some("g2"), true, None), say::sub_needs_lead("g2", true)),
                (user_add(&a, Some("g1"), true, None), say::id_taken(&a, true)),
            ] {
                assert_eq!(error_of(add_agent(req)), why);
                assert!(!known_agent(&n));
            }
            assert_eq!(group_at(&a).as_deref(), Some("g2"), "a refused add moved no bot");

            // `--sub`: the lead's sub bot, with its job, in the lead's group.
            let kid = test_id("kid");
            assert!(matches!(add_agent(user_add(&kid, Some("g1"), true, Some("테스트 보강"))).first(), Some(Event::Ok)));
            let sub = perms::sub_of(&perms::load(), &kid).cloned().unwrap();
            assert_eq!((sub.made_by.as_str(), sub.task.as_deref()), (lead.as_str(), Some("테스트 보강")));
            assert_eq!(group_at(&kid).as_deref(), Some("g1"));
            // A lead that is a sub bot has none of its own.
            let grand = test_id("grand");
            crate::groups::update(|gs| {
                gs.iter_mut().find(|g| g.id == "g2").unwrap().lead = None;
                crate::groups::move_member(gs, &kid, Some("g2"))?;
                gs.iter_mut().find(|g| g.id == "g2").unwrap().lead = Some(kid.clone());
                Ok(())
            })
            .unwrap();
            assert_eq!(error_of(add_agent(user_add(&grand, Some("g2"), true, None))), say::lead_is_sub(&kid, true));

            // The window writes the layout it had before the daemon put `b`
            // in g1: `b` stays there, and the window's own moves stand.
            let stale: Vec<SidebarGroup> = crate::groups::load()
                .unwrap()
                .into_iter()
                .map(|mut g| {
                    g.items.retain(|i| *i != format!("agent:{b}"));
                    g
                })
                .collect();
            crate::desktop::set_groups(stale.clone(), None).unwrap();
            assert_eq!(group_at(&b).as_deref(), Some("g1"));
            // A window that says what it last read: the daemon's move of a
            // bot it left alone stands, and so does its own.
            let base = crate::groups::load().unwrap();
            group_member(&a, Some("g1".into()));
            let mut window = base.clone();
            window.iter_mut().find(|g| g.id == "g2").unwrap().name = "새 이름".into();
            crate::desktop::set_groups(window, Some(base)).unwrap();
            assert_eq!(group_at(&a).as_deref(), Some("g1"));
            assert!(crate::groups::load().unwrap().iter().any(|g| g.name == "새 이름"));
            for id in [&a, &b, &c, &kid, &lead] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// Moving a bot is changing it: the rights and their reach decide, the
    /// place it goes has to be in reach too, and a bot reaches itself.
    #[cfg(unix)]
    #[test]
    fn moving_bots_between_groups_follows_the_rights() {
        paths::testing::with_home("mg-move", || {
            let (lead, mate, kid, far_kid, other, gone) =
                (test_id("lead"), test_id("mate"), test_id("kid"), test_id("farkid"), test_id("other"), test_id("gone"));
            for b in [&lead, &mate, &other, &gone] {
                fake_bot(b, "");
            }
            make_sub(&kid, &lead);
            make_sub(&far_kid, &lead);
            crate::groups::save(&[
                group("g1", &[&lead, &mate, &kid], Some(&lead)),
                group("g2", &[&other, &far_kid], None),
                group("garch", &[&gone], None),
            ])
            .unwrap();
            archive_group("garch", false, None).unwrap();

            // A plain bot moves nothing, itself included.
            assert_eq!(deny_of(gate(&mate, member(&kid, None))), say::no_right(Action::Edit, true));
            assert_eq!(deny_of(gate(&mate, member(&mate, Some("g2")))), say::no_right(Action::Edit, true));
            // A sub bot has no rights.
            assert_eq!(deny_of(gate(&kid, member(&kid, None))), say::no_right(Action::Edit, true));

            // The lead: its own sub bots and itself, into its own group.
            assert!(matches!(gate(&lead, member(&kid, None)), Gate::Run(_)));
            match gate(&lead, member(&far_kid, Some("mine"))) {
                Gate::Run(Request::GroupMember { group, .. }) => assert_eq!(group.as_deref(), Some("g1")),
                _ => panic!("not run"),
            }
            // A lead does not walk out of the group the user gave it.
            assert_eq!(deny_of(gate(&lead, member(&lead, None))), say::lead_stays(true));
            assert_eq!(deny_of(gate(&lead, member(&lead, Some("g2")))), say::lead_stays(true));
            assert_eq!(deny_of(gate(&lead, member(&kid, Some("g2")))), say::move_out_of_reach(true));
            assert!(deny_of(gate(&lead, member(&mate, None))).contains("범위"), "not its sub bot");
            assert!(deny_of(gate(&lead, member(&other, Some("g1")))).contains("범위"));
            // Already there: nothing moves, looked at again under the lock.
            assert!(matches!(gate(&lead, member(&kid, Some("g1"))), Gate::Run(_)));
            assert!(matches!(gate(&mate, member(&kid, Some("mine"))), Gate::Run(_)));
            // What is not there.
            assert_eq!(deny_of(gate(&lead, member("nobody", None))), say::unknown_bot("nobody", true));
            assert_eq!(deny_of(gate(&lead, member(&kid, Some("nope")))), say::unknown_group("nope", true));
            assert_eq!(deny_of(gate(&lead, member(&kid, Some("garch")))), say::group_archived("garch", true));

            // Asked on a card when the rights say so; its group's bots.
            set_perms(&lead, Some(Perms { edit: Rule { mode: Mode::Ask, scope: Scope::Group }, ..Perms::lead() }));
            assert!(matches!(gate(&lead, member(&mate, None)), Gate::Ask(_)));
            assert!(deny_of(gate(&lead, member(&other, Some("g1")))).contains("범위"));
            // Every bot, anywhere.
            set_perms(&lead, Some(Perms { edit: Rule { mode: Mode::Allow, scope: Scope::All }, ..Perms::lead() }));
            assert!(matches!(gate(&lead, member(&other, Some("g1"))), Gate::Run(_)));
            assert!(matches!(gate(&lead, member(&mate, Some("g2"))), Gate::Run(_)));

            // Run: one group at a time.
            assert!(matches!(execute(&lead, member(&other, Some("mine")), false).first(), Some(Event::Group { .. })));
            assert_eq!(group_at(&other).as_deref(), Some("g1"));
            assert_eq!(places(&other), 1);
            // A bot that leads nothing reaches itself.
            set_perms(&mate, Some(Perms { edit: Rule { mode: Mode::Allow, scope: Scope::Own }, ..Perms::none() }));
            assert!(matches!(gate(&mate, member(&mate, None)), Gate::Run(_)));
            assert_eq!(deny_of(gate(&mate, member(&mate, Some("g2")))), say::move_out_of_reach(true));

            // A router representative stays where the user put it, and its
            // group takes no bot from outside; a sub bot takes a group's
            // folder only within its maker's.
            let rep = test_id("rep");
            fake_bot(&rep, "");
            crate::groups::update(|gs| {
                gs.push(group("grep", &[&rep], None));
                Ok(())
            })
            .unwrap();
            let _router = crate::remote::test_rep("mg-move-router", &rep);
            assert_eq!(deny_of(gate(&lead, member(&rep, Some("g1")))), say::rep_stays_put(&rep, true));
            assert_eq!(deny_of(gate(&lead, member(&mate, Some("grep")))), say::rep_group_closed(true));
            set_perms(&lead, Some(Perms { create: Rule { mode: Mode::Allow, scope: Scope::All }, ..Perms::lead() }));
            assert_eq!(deny_of(gate(&lead, add_in("n9", Some("grep")))), say::rep_group_closed(true));
            crate::remote::drop_test_link("mg-move-router");
            // Outside every folder the lead has.
            let far = std::env::temp_dir().join(format!("cw-far-{}", std::process::id()));
            std::fs::create_dir_all(&far).unwrap();
            crate::groups::update(|gs| {
                gs.iter_mut().find(|g| g.id == "g2").unwrap().path = Some(far.display().to_string());
                Ok(())
            })
            .unwrap();
            set_perms(&lead, Some(Perms { edit: Rule { mode: Mode::Allow, scope: Scope::All }, ..Perms::lead() }));
            assert_eq!(deny_of(gate(&lead, member(&kid, Some("g2")))), say::folder_cap(&lead, true));
            assert!(matches!(gate(&lead, member(&mate, Some("g2"))), Gate::Run(_)), "not a sub bot: no maker's cap");
            for id in [&lead, &mate, &kid, &far_kid, &other, &rep] {
                remove_agent(id).unwrap();
            }
            let _ = std::fs::remove_dir_all(&far);
        });
    }

    /// `crew group join|leave` as the user runs it: one group at a time, a
    /// lead that leaves leads no more, a group's folder becomes the bot's.
    #[cfg(unix)]
    #[test]
    fn a_join_moves_one_bot_with_its_lead_and_folder() {
        paths::testing::with_home("mg-join", || {
            let (lead, mate) = (test_id("lead"), test_id("mate"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            let far = paths::home_dir().join("g2-work");
            std::fs::create_dir_all(&far).unwrap();
            let mut g2 = group("g2", &[], None);
            g2.path = Some(far.display().to_string());
            crate::groups::save(&[group("g1", &[&lead, &mate], Some(&lead)), g2]).unwrap();
            let before = agent_config(&lead).unwrap().cwd;

            match group_member(&lead, Some("g2".into())).remove(0) {
                Event::Group { group } => assert_eq!(group.items, vec![format!("agent:{lead}")]),
                other => panic!("{other:?}"),
            }
            let gs = crate::groups::load().unwrap();
            assert_eq!(gs[0].lead, None, "it leads g1 no more");
            assert_eq!(places(&lead), 1);
            assert_eq!(agent_config(&lead).unwrap().cwd.as_deref(), Some(far.display().to_string().as_str()));
            assert_ne!(agent_config(&lead).unwrap().cwd, before);
            // Into a group with no folder: its folder stays.
            assert!(matches!(group_member(&lead, Some("g1".into())).remove(0), Event::Group { .. }));
            assert_eq!(agent_config(&lead).unwrap().cwd.as_deref(), Some(far.display().to_string().as_str()));
            // Out: in no group, last among the loose rows.
            assert!(matches!(group_member(&mate, None).remove(0), Event::Ok));
            assert_eq!(group_at(&mate), None);
            assert_eq!(places(&mate), 1, "in the loose rows");
            assert!(matches!(group_member(&mate, None).remove(0), Event::Ok), "out already");
            assert_eq!(error_of(group_member("nobody", None)), say::unknown_bot("nobody", true));
            assert_eq!(error_of(group_member(&mate, Some("nope".into()))), say::unknown_group("nope", true));
            assert_eq!(error_of(group_member(&mate, Some("mine".into()))), say::mine_needs_bot(true));
            remove_agent(&lead).unwrap();
            remove_agent(&mate).unwrap();
        });
    }

    /// A copy is nobody's sub bot and has no rights of its own: not the
    /// user's copy of a sub bot or of a bot with rights. A bot's copy of
    /// itself is its sub bot, in its group.
    #[cfg(unix)]
    #[test]
    fn a_copy_takes_no_sub_and_no_rights() {
        paths::testing::with_home("mg-copy", || {
            let (lead, kid) = (test_id("lead"), test_id("kid"));
            fake_bot(&lead, "");
            make_sub(&kid, &lead);
            crate::groups::save(&[group("g1", &[&lead, &kid], Some(&lead))]).unwrap();
            set_perms(&lead, Some(Perms { create: Rule { mode: Mode::Allow, scope: Scope::Group }, ..Perms::lead() }));
            let mut copies = Vec::new();
            for src in [&lead, &kid] {
                let id = clone_agent(src, None, Default::default()).unwrap();
                assert!(!perms::load().contains_key(&id), "{src}'s copy took its line");
                assert_eq!(perms::effective(&perms::load(), &crate::groups::load().unwrap(), &id), Perms::none());
                copies.push(id);
            }
            let events = execute(&lead, Request::CloneAgent { id: lead.clone(), name: None, parts: Default::default() }, false);
            let Some(Event::Cloned { id }) = events.first() else { panic!("{events:?}") };
            let entry = perms::load().get(id).cloned().unwrap();
            assert_eq!(entry.sub.map(|s| s.made_by), Some(lead.clone()));
            assert!(entry.perms.is_none(), "the maker's rights are not the copy's");
            assert_eq!(group_at(id).as_deref(), Some("g1"));
            copies.push(id.clone());
            for id in copies.iter().chain([&lead, &kid]) {
                remove_agent(id).unwrap();
            }
        });
    }

    #[cfg(unix)]
    #[test]
    fn group_add_checks_its_bots() {
        paths::testing::with_home("mg-group", || {
            let a = test_id("a");
            fake_bot(&a, "");
            assert!(group_add("x", &["nobody".into()]).is_err());
            let g = group_add("팀", std::slice::from_ref(&a)).unwrap();
            assert_eq!(g.items, vec![format!("agent:{a}")]);
            assert_eq!(crate::groups::load().unwrap().len(), 1);
            remove_agent(&a).unwrap();
        });
    }
}
