//! A bot that makes, changes or removes bots: the gate its requests pass
//! (`perms.rs` holds the rule: a lead's own sub bots, nothing else), and the
//! card that asks the user before a lead makes one. The bot is the one the daemon found from its process,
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
use crate::protocol::{AskImage, NewBot, SkillOp};

mod settings;
pub(super) mod skill;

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
            group: self.group_of(me),
            lead: perms::leads(&self.book, &self.groups, me),
            sub: perms::sub_of(&self.book, me).is_some(),
        }
    }

    fn target<'a>(&'a self, id: &'a str, group: Option<&'a str>) -> Target<'a> {
        // A maker that is gone made nothing: a bot given its id later is not it.
        let made_by = perms::sub_of(&self.book, id).filter(|s| !s.maker_gone).map(|s| s.made_by.as_str());
        Target { id, group, made_by, rep: crate::remote::is_rep(id) }
    }

    fn in_group(&self, bot: &str, group: &str) -> bool {
        self.group_of(bot) == Some(group)
    }

    /// How many more team members `group` may have. Sub bots take none of
    /// these seats, and neither do bots the user made.
    fn team_room(&self, group: &str) -> usize {
        let members = self
            .book
            .iter()
            .filter(|(id, e)| e.member.is_some() && known_agent(id) && self.in_group(id, group))
            .count();
        perms::MAX_TEAM_PER_GROUP.saturating_sub(members)
    }
}

/// One request about bots at a time, from its last check to its end, so two
/// cards answered together cannot make the same bot twice.
pub(super) fn run_lock() -> &'static Mutex<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    &LOCK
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
                .any(|g| g.solo.is_none() && g.group.id == id)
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

/// The worktree `bot` itself works in, when it has one.
fn own_worktree(bot: &str) -> Option<std::path::PathBuf> {
    let cfg = agent_config(bot)?;
    crate::worktree::place_for(&cfg.id, &Config::default_cwd(&cfg)).isolated.map(|place| place.dir)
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
            | Request::BotArchive { .. }
            | Request::GroupAdd { .. }
            | Request::GroupMember { .. }
            | Request::GroupSetLead { .. }
            | Request::TeamPropose { .. }
            | Request::SubPropose { .. }
            | Request::SetSubCleanup { .. }
            | Request::KeepSub { .. }
            // A skill may be the user's or another bot's.
            | Request::Skill { op: SkillOp::Edit { .. } | SkillOp::Remove { .. }, .. }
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
        Request::AddAgent { id, name, model, role, description, avatar_color, .. } => {
            trim(id);
            trim(name);
            *model = model.take().map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
            for text in [role, description] {
                *text = text.take().filter(|t| !t.trim().is_empty());
            }
            // As it is stored; a wrong one stays, to be refused.
            *avatar_color = avatar_color
                .take()
                .filter(|c| !c.trim().is_empty())
                .map(|c| parse_hex_color(&c).unwrap_or(c));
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
        Request::CloneAgent { id, name, .. } => {
            trim(id);
            *name = name.take().map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        }
        Request::RemoveAgent { id } => trim(id),
        Request::Reset { agent, .. } => trim(agent),
        Request::Skill { op, .. } => skill::tidy(op),
        Request::GroupSetLead { group, lead, .. } => {
            *group = find_group(group, Some(me), &w.groups, ko)?;
            *lead = lead.take().map(|l| l.trim().to_string()).filter(|l| !l.is_empty());
        }
        // Always the lead's own group: what the request says is not read.
        Request::TeamPropose { members, group } => {
            *group = w.group_of(me).map(str::to_string);
            for m in members.iter_mut() {
                trim(&mut m.name);
                m.role = one_line(&m.role);
                m.cli = m.cli.trim().to_ascii_lowercase();
                m.model = m.model.take().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            }
        }
        Request::SubPropose { members, group } => {
            *group = w.group_of(me).map(str::to_string);
            for m in members.iter_mut() {
                trim(&mut m.name);
                m.task = one_line(&m.task);
                m.cli = m.cli.trim().to_ascii_lowercase();
                m.model = m.model.take().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            }
        }
        _ => {}
    }
    Ok(req)
}

/// `None`: it touches only `me`, and is as it always was.
fn judge(me: &str, req: &Request, w: &World, ko: bool) -> Result<Option<Decision>, String> {
    let actor = w.actor(me);
    match req {
        Request::AddAgent { id, name, cmd, cwd, model, effort, headless, group, role, description, avatar_color, task, .. } => {
            // The card the user answers must show the whole name.
            if name.chars().any(|c| c.is_control() || settings::unseen_in_name(c)) {
                return Err(say::unseen_name(ko));
            }
            let group = group.as_deref();
            let decided = perms::decide(&actor, Action::Create, &new_bot(if name.is_empty() { id } else { name }, group), ko);
            if matches!(decided, Decision::Deny(_)) {
                return Ok(Some(decided));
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
            // What is stored has to be readable on the card.
            let (job, desc, part) = if ko { ("일", "설명", "역할") } else { ("Job", "Description", "Role") };
            for (label, text) in [(job, task), (desc, description), (part, role)] {
                if let Some(text) = text {
                    settings::text_ok(label, text, ko)?;
                }
            }
            if let Some(cwd) = cwd {
                settings::path_ok(cwd, ko)?;
            }
            if let Some(color) = avatar_color {
                settings::color(color, ko)?;
            }
            let mut caps = caps_for(me, Some(cli), w);
            // The group it goes in has its folder too, reach given.
            if let Some(path) = group_path(w, group) {
                caps.folders.push(paths::expand_tilde(path));
            }
            caps.model(model.as_deref(), ko)?;
            caps.effort(*effort, ko)?;
            caps.folder(cwd.as_deref(), Some(&crate::config::default_add_cwd(id)), ko)?;
            if let Some(cwd) = cwd {
                settings::keys_ok(cwd, own_worktree(me).as_deref(), ko)?;
            }
            Ok(Some(decided))
        }
        Request::CloneAgent { id, name, parts } => {
            if name.iter().flat_map(|n| n.chars()).any(|c| c.is_control() || settings::unseen_in_name(c)) {
                return Err(say::unseen_name(ko));
            }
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
            // With no name given, the copy's comes from the bot's own.
            let (_, copy) = clone_config(me, name.as_deref(), *parts, true).map_err(|e| e.to_string())?;
            if copy.name.chars().any(|c| c.is_control() || settings::hidden(c)) {
                return Err(say::unseen_name(ko));
            }
            if let Some(cwd) = &copy.cwd {
                settings::keys_ok(cwd, own_worktree(me).as_deref(), ko)?;
            }
            Ok(Some(decided))
        }
        Request::RemoveAgent { id } => {
            let id = id.trim();
            if !known_agent(id) {
                return Err(say::unknown_bot(id, ko));
            }
            Ok(Some(perms::decide(&actor, Action::Delete, &w.target(id, w.group_of(id)), ko)))
        }
        Request::SetAgent { id, cli: moved_to, model, effort, cwd, unset_cwd, .. } => {
            let id = id.trim();
            let mine = id.is_empty() || id == me;
            let target = if mine { me } else { id };
            if !known_agent(target) {
                return Err(say::unknown_bot(target, ko));
            }
            let decided = (!mine).then(|| perms::decide(&actor, Action::Settings, &w.target(target, w.group_of(target)), ko));
            if matches!(decided, Some(Decision::Deny(_))) {
                return Ok(decided);
            }
            // A bot's AI is moved by the user, or by a lead on a card; its
            // own and a sub bot's stay the user's.
            if moved_to.is_some() && (decided != Some(Decision::Ask) || perms::sub_of(&w.book, target).is_some()) {
                return Err(if ko {
                    "자기 자신이나 서브 봇의 AI는 봇이 바꿀 수 없어요. 사용자가 Crew 창에서 바꿔요.".into()
                } else {
                    "A bot may not change its own AI or a sub bot's. The user does that in the Crew window.".into()
                });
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
                // A maker changes its sub bot with no card to look at.
                if let Some(cwd) = cwd {
                    let own = (sub.made_by == me).then(|| own_worktree(me)).flatten();
                    settings::keys_ok(cwd, own.as_deref(), ko)?;
                }
            }
            // Nothing wrong reaches a card.
            if decided == Some(Decision::Ask) {
                settings::plan(me, req, w, ko)?;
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
        // A group's bots, chats and memory are the user's to put away,
        // bring back or delete.
        Request::GroupArchive { action, .. } if matches!(action.as_str(), "archive" | "restore" | "delete") => {
            Ok(Some(Decision::Deny(say::no_group_archive(ko))))
        }
        // Refused as it always was.
        Request::GroupArchive { .. } => Ok(None),
        // Putting a bot away, itself too, is the user's alone.
        Request::BotArchive { .. } => Ok(Some(Decision::Deny(say::no_bot_archive(ko)))),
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
            // A lead does not walk out of the group the user gave it.
            if bot == me && actor.lead {
                return Ok(Some(Decision::Deny(say::lead_stays(ko))));
            }
            let decided = perms::decide(&actor, Action::Edit, &target, ko);
            if matches!(decided, Decision::Deny(_)) {
                return Ok(Some(decided));
            }
            // Into its own group or out of a group, never into another.
            if to.is_some() && to != actor.group {
                return Ok(Some(Decision::Deny(say::move_out_of_reach(ko))));
            }
            // A sub bot takes the group's folder only inside its maker's.
            if let (Some(sub), Some(path)) = (perms::sub_of(&w.book, bot), group_path(w, to)) {
                let cli = agent_config(bot).and_then(|c| AgentCli::from_cmd(&c.cmd));
                caps_for(&sub.made_by, cli, w).folder(Some(path), None, ko)?;
            }
            Ok(Some(decided))
        }
        Request::Skill { op, .. } => skill::judge(me, op, ko),
        Request::SetSubCleanup { .. } | Request::KeepSub { .. } => {
            Err("only the Crew window does that: the user changes it there".into())
        }
        // A lead hands its own group's lead to a bot of that group, or
        // leaves it without one. Nothing else, and no bot made for it.
        Request::GroupSetLead { group, lead, new_lead } => {
            if new_lead.is_some() {
                return Ok(Some(Decision::Deny(say::no_new_lead_by_bot(ko))));
            }
            if !actor.lead {
                return Ok(Some(Decision::Deny(say::handover_lead_only(ko))));
            }
            if actor.group != Some(group.as_str()) {
                return Ok(Some(Decision::Deny(say::handover_own_group_only(ko))));
            }
            let Some(to) = lead.as_deref().filter(|l| *l != me) else {
                return Ok(Some(Decision::Go));
            };
            if !known_agent(to) {
                return Err(say::unknown_bot(to, ko));
            }
            if !w.in_group(to, group) {
                return Ok(Some(Decision::Deny(say::lead_not_member(to, group, ko))));
            }
            if perms::sub_of(&w.book, to).is_some() {
                return Ok(Some(Decision::Deny(say::lead_not_to_sub(ko))));
            }
            // Other PCs drive a router representative: being lead is a right
            // only the user gives it.
            if crate::remote::is_rep(to) {
                return Ok(Some(Decision::Deny(say::lead_not_to_rep(to, ko))));
            }
            Ok(Some(Decision::Go))
        }
        Request::TeamPropose { members, group } => {
            if actor.sub {
                return Ok(Some(Decision::Deny(say::sub_cannot_create(ko))));
            }
            let (true, Some(group)) = (actor.lead, group.as_deref()) else {
                return Ok(Some(Decision::Deny(say::team_lead_only(ko))));
            };
            check_team(members, group, w, ko)?;
            Ok(Some(Decision::Ask))
        }
        Request::SubPropose { members, group } => {
            if actor.sub {
                return Ok(Some(Decision::Deny(say::sub_cannot_create(ko))));
            }
            let (true, Some(group)) = (actor.lead, group.as_deref()) else {
                return Ok(Some(Decision::Deny(say::lead_only(Action::Create, ko))));
            };
            check_subs(me, members, group, w, ko)?;
            Ok(Some(Decision::Ask))
        }
        _ => Ok(None),
    }
}

/// The label of the card's last answer, which makes no one.
const TEAM_NONE: [&str; 2] = ["아무도 만들지 않기", "None of them"];

/// A letter of a script a member's name may use. Scripts whose letters look
/// like Latin ones (Cyrillic, Greek, full-width forms) are left out, so a
/// name cannot pass for Crew's own "None of them" option. So are conjoining
/// jamo, combining kana marks and the Hangul filler: a name spelled with them
/// looks like another bot's and is not equal to it.
fn name_letter(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(c, '\u{AC00}'..='\u{D7A3}' | '\u{3131}'..='\u{3163}' | '\u{3165}'..='\u{318E}')
        || matches!(c, '\u{3041}'..='\u{3096}' | '\u{309B}'..='\u{30FF}' | '\u{4E00}'..='\u{9FFF}')
}

/// A name Crew can show as a card's answer and make an id from, and that
/// does not read as the card's "None of them" option, in any spacing,
/// punctuation or case.
fn member_name_ok(name: &str) -> bool {
    let n = name.chars().count();
    let skeleton: String = name.chars().filter(|c| name_letter(*c)).flat_map(char::to_lowercase).collect();
    let like_none = skeleton == "none"
        || ["noneof", "nobody", "noone", "아무도"].iter().any(|x| skeleton.contains(x))
        || TEAM_NONE.iter().any(|x| {
            let none: String = x.chars().filter(|c| name_letter(*c)).flat_map(char::to_lowercase).collect();
            skeleton.contains(&none)
        });
    (1..=40).contains(&n)
        && name.trim() == name
        && !name.contains("  ")
        && name.chars().all(|c| name_letter(c) || " -_.·'".contains(c))
        && !skeleton.is_empty()
        && !like_none
}

/// A model Crew knows for `cli`: one it lists, or the user's default for it.
fn known_model(cli: AgentCli, model: &str) -> bool {
    let list = crate::models::list_models(cli).unwrap_or_default();
    let fallback = crate::fallback::load().unwrap_or_default();
    list.models.iter().any(|m| m == model)
        || list.default.as_deref() == Some(model)
        || crate::fallback::add_defaults(Some(cli), None, None, &fallback).0.as_deref() == Some(model)
}

/// Whether the team members a lead offers can be made in `group`: how many,
/// names, roles, AIs, models and efforts Crew knows, and room in the group.
fn check_team(members: &[crate::protocol::TeamMember], group: &str, w: &World, ko: bool) -> Result<(), String> {
    if members.is_empty() || members.len() > perms::MAX_TEAM_OFFER {
        return Err(say::team_count(ko));
    }
    let room = w.team_room(group);
    if members.len() > room {
        return Err(say::team_no_room(room, ko));
    }
    let taken: HashSet<String> = roster_vec().into_iter().map(|a| a.name.trim().to_lowercase()).collect();
    let mut seen = HashSet::new();
    for m in members {
        if !member_name_ok(&m.name) {
            return Err(say::member_name(&one_line(&m.name), ko));
        }
        let key = m.name.to_lowercase();
        if !seen.insert(key.clone()) {
            return Err(say::member_name_twice(&m.name, ko));
        }
        if taken.contains(&key) {
            return Err(say::member_name_taken(&m.name, ko));
        }
        if m.role.is_empty() {
            return Err(say::member_role(&m.name, ko));
        }
        settings::text_ok(if ko { "역할" } else { "Role" }, &m.role, ko).map_err(|why| format!("{}: {why}", m.name))?;
        let Ok(cli) = AgentCli::from_key(&m.cli) else {
            return Err(say::member_cli(&m.name, &one_line(&m.cli), ko));
        };
        if let Some(model) = m.model.as_deref() {
            if !known_model(cli, model) {
                return Err(say::member_model(&m.name, &one_line(model), ko));
            }
        }
        if let Some(effort) = m.effort {
            if !Effort::of(cli).contains(&effort) {
                return Err(say::member_effort(&m.name, effort, ko));
            }
        }
    }
    Ok(())
}

/// Whether the sub bots a lead offers can be made: each name, job, AI,
/// model and effort, held to what the maker may give (`caps_for`). How many
/// is not limited.
fn check_subs(
    me: &str,
    members: &[crate::protocol::SubOffer],
    group: &str,
    w: &World,
    ko: bool,
) -> Result<(), String> {
    if members.is_empty() {
        return Err(say::sub_count(ko));
    }
    let taken: HashSet<String> = roster_vec().into_iter().map(|a| a.name.trim().to_lowercase()).collect();
    let mut seen = HashSet::new();
    let folder = group_path(w, Some(group));
    for m in members {
        if !member_name_ok(&m.name) {
            return Err(say::sub_name(&one_line(&m.name), ko));
        }
        let key = m.name.to_lowercase();
        if !seen.insert(key.clone()) {
            return Err(say::sub_name_twice(&m.name, ko));
        }
        if taken.contains(&key) {
            return Err(say::member_name_taken(&m.name, ko));
        }
        if m.task.is_empty() {
            return Err(say::sub_task(&m.name, ko));
        }
        settings::text_ok(if ko { "할 일" } else { "Job" }, &m.task, ko).map_err(|why| format!("{}: {why}", m.name))?;
        let Ok(cli) = AgentCli::from_key(&m.cli) else {
            return Err(say::sub_cli(&m.name, &one_line(&m.cli), ko));
        };
        if let Some(model) = m.model.as_deref() {
            if !known_model(cli, model) {
                return Err(say::sub_model(&m.name, &one_line(model), ko));
            }
        }
        if let Some(effort) = m.effort {
            if !Effort::of(cli).contains(&effort) {
                return Err(say::sub_effort(&m.name, effort, ko));
            }
        }
        let mut caps = caps_for(me, Some(cli), w);
        if let Some(path) = folder {
            caps.folders.push(paths::expand_tilde(path));
        }
        caps.model(m.model.as_deref(), ko).map_err(|why| format!("{}: {why}", m.name))?;
        caps.effort(m.effort, ko).map_err(|why| format!("{}: {why}", m.name))?;
        if let Some(path) = folder {
            caps.folder(Some(path), None, ko).map_err(|why| format!("{}: {why}", m.name))?;
            settings::keys_ok(path, own_worktree(me).as_deref(), ko).map_err(|why| format!("{}: {why}", m.name))?;
        }
    }
    Ok(())
}

/// A group by id, or by its name when one group has it; `mine` is bot
/// `me`'s own. A group put away, or none, is said so.
pub(super) fn find_group(name: &str, me: Option<&str>, groups: &[SidebarGroup], ko: bool) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(say::group_id_empty(ko));
    }
    if name == "mine" || groups.iter().any(|g| g.id == name && g.id != crate::groups::UNGROUPED_ID) {
        return resolve_group(Some(name), me, groups, ko)?.ok_or_else(|| say::unknown_group(name, ko));
    }
    let named: Vec<&SidebarGroup> =
        groups.iter().filter(|g| g.id != crate::groups::UNGROUPED_ID && g.name.trim() == name).collect();
    match named.as_slice() {
        [one] => Ok(one.id.clone()),
        [] => resolve_group(Some(name), me, groups, ko)?.ok_or_else(|| say::unknown_group(name, ko)),
        _ => Err(say::group_name_shared(name, ko)),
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
        let maker_name = super::agent_config(me).map(|cfg| cfg.display_name().to_string()).filter(|name| !name.is_empty());
        let entry = book.entry(id.to_string()).or_default();
        entry.sub = Some(Sub {
            task,
            idle_min,
            maker_name,
            ..Sub::new(me, now_ms_u64())
        });
        // A new bot: whatever a line of the same id held before is gone.
        entry.member = None;
        entry.cleanup = None;
        entry.old = None;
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

/// Runs bot `me`'s request, checked again first: who leads and the counts
/// may have moved since it was asked. `approved`: the user allowed it on a
/// card.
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
            if !matches!(events.first(), Some(Event::Ok)) {
                unmark_made(&id, before);
            }
            events
        }
        Request::CloneAgent { id, name, parts } => match clone_agent_by(&id, name, parts, Some(me)) {
            Ok(new_id) => vec![Event::Cloned { id: new_id }, snapshot_event()],
            Err(err) => error(err.to_string()),
        },
        // Still the lead, under the groups lock, as it hands it on.
        Request::GroupSetLead { group, lead, .. } => set_group_lead_locked(&group, lead, None, Some(me)),
        // Made only from the user's picks on its card (`team_outcome`, `sub_outcome`).
        Request::TeamPropose { .. } => error("the user picks team members on a card first"),
        Request::SubPropose { .. } => error("the user picks sub bots on a card first"),
        other => dispatch_here(other),
    }
}

/// What came of a card: the events for the command still waiting, and the
/// line for the bot when it is not.
#[derive(Debug)]
pub(super) struct Outcome {
    pub events: Vec<Event>,
    /// What the bot hears: a command result, or the next prompt when the
    /// command is already gone. A new bot's id stays here.
    pub line: Option<String>,
    /// What the user reads in the chat when it differs from `line`. None
    /// posts `line` to both.
    pub shown: Option<String>,
    /// `skill::note` just wrote this sentence, so the chat is not written again.
    pub noted: bool,
}

/// A request waiting on its card, by card id.
struct Asked {
    agent: String,
    /// The request as sent: the same one twice is one card.
    key: String,
    req: Request,
    /// For a settings change, a new bot or a copy, what the card said: see
    /// `settings::Plan` and `made_stamp`.
    stamp: Option<String>,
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
const SETTINGS_OPTIONS: [[&str; 2]; 2] = [["바꾸기", "바꾸지 않기"], ["Change it", "Leave it"]];

pub(super) fn is_manage_card(card: &crate::protocol::ChoiceCard) -> bool {
    let Some(q) = card.questions.first() else {
        return false;
    };
    let labels: Vec<&str> = q.options.iter().map(|o| o.label.as_str()).collect();
    card.crew_only
        && ([CREATE_OPTIONS, EDIT_OPTIONS, DELETE_OPTIONS, SETTINGS_OPTIONS].iter().flatten().any(|pair| labels == pair.as_slice())
            || TEAM_QUESTIONS.iter().any(|t| q.question.starts_with(t))
            || SUB_QUESTIONS.iter().any(|t| q.question.starts_with(t)))
}

/// The question of a card that offers team members, in each language.
const TEAM_QUESTIONS: [&str; 2] = ["누구를 팀원으로 만들까요?", "Which team members should Crew make?"];
/// The question of a card that offers several sub bots, in each language.
const SUB_QUESTIONS: [&str; 2] = ["어떤 서브 봇을 만들까요?", "Which sub bots should Crew make?"];

fn kind_of(req: &Request) -> Action {
    match req {
        Request::AddAgent { .. }
        | Request::CloneAgent { .. }
        | Request::GroupAdd { .. }
        | Request::TeamPropose { .. }
        | Request::SubPropose { .. } => Action::Create,
        Request::RemoveAgent { .. } | Request::Skill { op: SkillOp::Remove { .. }, .. } => Action::Delete,
        Request::SetAgent { .. } => Action::Settings,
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
        .or_else(|| {
            let archived = crate::group_archive::load();
            archived.into_iter().find(|g| g.solo.is_none() && g.group.id == id).map(|g| g.group.name)
        })
        .unwrap_or_else(|| id.to_string())
}

/// What `req` does, in a few words, for a card and for the bot.
fn summary(req: &Request, ko: bool) -> String {
    let named = |id: &str| format!("{} ({id})", bot_name(id));
    match (req, ko) {
        (Request::AddAgent { id, name, .. }, true) => format!("새 봇 '{}' 만들기", add_label(name, id, true)),
        (Request::AddAgent { id, name, .. }, false) => format!("make the bot '{}'", add_label(name, id, false)),
        (Request::CloneAgent { id, .. }, true) => format!("{} 복제하기", named(id)),
        (Request::CloneAgent { id, .. }, false) => format!("clone {}", named(id)),
        (Request::RemoveAgent { id }, true) => format!("봇 {} 지우기", named(id)),
        (Request::RemoveAgent { id }, false) => format!("remove the bot {}", named(id)),
        (Request::Skill { op, .. }, ko) => skill::summary(op, ko),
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
        (Request::TeamPropose { members, .. }, true) => format!("팀원 {}명 제안", members.len()),
        (Request::TeamPropose { members, .. }, false) => format!("suggest {} team members", members.len()),
        (Request::SubPropose { members, .. }, true) => format!("서브 봇 {}개 제안", members.len()),
        (Request::SubPropose { members, .. }, false) => format!("suggest {} sub bots", members.len()),
        (Request::GroupSetLead { group, .. }, true) => format!("그룹 '{}'의 대표 바꾸기", group_name(group)),
        (Request::GroupSetLead { group, .. }, false) => format!("change who leads the group '{}'", group_name(group)),
        (_, true) => "봇 관리 요청".into(),
        (_, false) => "a request about bots".into(),
    }
}

/// The card's title, the lines under it, and its question.
pub(super) fn card_words(me: &str, req: &Request, ko: bool) -> (String, String, String) {
    if let Request::Skill { op, .. } = req {
        return skill::card_words(me, op, ko);
    }
    let who = bot_name(me);
    let title = match (kind_of(req), ko) {
        (Action::Create, true) => format!("서브 봇 만들기 · {} 요청했어요.", crate::ko_particle::subject(&who)),
        (Action::Edit, true) => format!("봇 고치기 · {} 요청했어요.", crate::ko_particle::subject(&who)),
        (Action::Settings, true) => format!("봇 설정 바꾸기 · {} 요청했어요.", crate::ko_particle::subject(&who)),
        (Action::Delete, true) => format!("봇 지우기 · {} 요청했어요.", crate::ko_particle::subject(&who)),
        (Action::Create, false) => format!("Make a sub bot · {who} asks"),
        (Action::Edit, false) => format!("Change a bot · {who} asks"),
        (Action::Settings, false) => format!("Change a bot's settings · {who} asks"),
        (Action::Delete, false) => format!("Remove a bot · {who} asks"),
    };
    let about = match (req, ko) {
        (Request::GroupMember { group, .. }, true) => {
            let folder = group.as_deref().and_then(folder_of_group).map(|p| format!("\n봇의 폴더가 `{p}`로 바뀌어요.")).unwrap_or_default();
            format!("봇은 한 그룹에만 있어서 원래 그룹에서는 빠져요. 그 그룹의 대표 봇이었다면 대표에서도 내려와요.{folder}")
        }
        (Request::GroupMember { group, .. }, false) => {
            let folder = group.as_deref().and_then(folder_of_group).map(|p| format!("\nIts folder becomes `{p}`.")).unwrap_or_default();
            format!("A bot is in one group only, so it leaves the one it was in, and stops leading it if it did.{folder}")
        }
        (Request::CloneAgent { name, parts, .. }, ko) => clone_words(me, name.as_deref(), *parts, ko),
        (Request::RemoveAgent { id }, ko) => remove_words(id, ko),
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
    let question = match req {
        Request::SetAgent { id, .. } if ko => format!("{} ({id}) 설정을 바꿀까요?", bot_name(id)),
        Request::SetAgent { id, .. } => format!("Change the settings of {} ({id})?", bot_name(id)),
        _ if ko => format!("{what}, 할까요?"),
        _ => format!("Go ahead: {what}?"),
    };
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

/// The AI of a new bot as a card says it.
fn ai_words(cli: &str, model: Option<&str>, effort: Option<Effort>, ko: bool) -> String {
    let model = model.map_or_else(|| if ko { "기본 모델" } else { "default model" }.to_string(), settings::inline);
    let effort = effort.map(|e| format!(" · {}", e.as_str())).unwrap_or_default();
    format!("{cli} · {model}{effort}")
}

/// The words and face a new bot is to be given, each in full, under `intro`.
fn look_rows(
    intro: String,
    description: Option<&str>,
    role: Option<&str>,
    shape: Option<AvatarShape>,
    color: Option<&str>,
    more: Vec<String>,
    ko: bool,
) -> String {
    let mut rows = vec![intro];
    let labels = if ko { ["설명", "역할", "얼굴 모양", "얼굴 색"] } else { ["Description", "Role", "Face shape", "Face color"] };
    let shape = shape.and_then(settings::shape_word);
    for (label, value) in labels.iter().zip([description, role, shape.as_deref(), color]) {
        if let Some(value) = value.filter(|v| !v.trim().is_empty()) {
            rows.push(format!("**{label}** {}", settings::quoted(value)));
        }
    }
    rows.extend(more);
    if [description, role].iter().any(|v| v.is_some_and(|v| !v.trim().is_empty())) {
        rows.push(
            if ko { "설명과 역할은 그 봇이 따르는 지침이 돼요." } else { "The description and role become instructions that bot follows." }.into(),
        );
    }
    rows.join("\n\n")
}

/// What a clone card says of the copy, read from the very config the clone
/// would be made from.
fn clone_words(me: &str, name: Option<&str>, parts: crate::protocol::CloneParts, ko: bool) -> String {
    let who = one_line(&settings::visible(&bot_name(me)));
    let Ok((src, copy)) = clone_config(me, name, parts, true) else {
        return String::new();
    };
    let intro = if ko {
        format!("{who}와 같은 AI·설정으로 새 봇을 만들어요. 루틴은 가져가지 않아요. 서브 봇은 사용자의 AI 사용량을 써요.")
    } else {
        format!("A new bot with {who}'s AI and settings, without its routines. A sub bot uses the user's AI plan.")
    };
    let cli = AgentCli::from_cmd(&copy.cmd).map(cli_label).unwrap_or("AI");
    // A folder of its own is named after its id, which Crew picks only as it
    // makes the copy, so the card shows neither.
    let folder = match copy.cwd.as_deref() {
        Some(cwd) if cwd != crate::config::default_add_cwd(&copy.id) => settings::quoted(&short_folder(cwd)),
        _ => if ko { "새로 만드는 자기 폴더" } else { "a new folder of its own" }.into(),
    };
    let labels = if ko { ["이름", "폴더", "직함"] } else { ["Name", "Folder", "Title"] };
    let mut head = vec![
        intro,
        format!("**{}** {}", labels[0], settings::quoted(&copy.name)),
        format!("**AI** {}", ai_words(cli, copy.model.as_deref(), copy.effort, ko)),
        format!("**{}** {folder}", labels[1]),
    ];
    if let Some(title) = copy.title.as_deref().filter(|t| !t.trim().is_empty()) {
        head.push(format!("**{}** {}", labels[2], settings::quoted(title)));
    }
    let mut more = Vec::new();
    if copy.api_key.as_deref().is_some_and(|k| !k.trim().is_empty()) {
        more.push(if ko { "**API 키** 원본에 등록한 키를 같이 써요." } else { "**API key** It uses the key registered for the original." }.to_string());
    }
    let taken: Vec<&str> = [
        (parts.memory, if ko { "기억" } else { "memory" }),
        (parts.feedback, if ko { "👍·👎 표시" } else { "👍 and 👎 marks" }),
        (parts.chat && !src.uses_pty(), if ko { "지금까지의 대화" } else { "the chat so far" }),
        (clone_face(&src, parts).is_some(), if ko { "얼굴 그림(아래)" } else { "the face picture below" }),
    ]
    .into_iter()
    .filter_map(|(on, what)| on.then_some(what))
    .collect();
    if !taken.is_empty() {
        let label = if ko { "가져가는 것" } else { "Comes along" };
        more.push(format!("**{label}** {}", taken.join(", ")));
    }
    look_rows(
        head.join("\n\n"),
        copy.description.as_deref(),
        copy.role.as_deref(),
        copy.avatar_shape,
        copy.avatar_color.as_deref(),
        more,
        ko,
    )
}

/// The picture a clone takes with it.
fn clone_face(src: &AgentConfig, parts: crate::protocol::CloneParts) -> Option<String> {
    src.avatar.clone().filter(|p| parts.avatar && std::path::Path::new(p).is_file())
}

/// The key a new bot starts on: the user's, when the default AI runs on one.
fn start_key_of(req: &Request) -> Option<String> {
    let Request::AddAgent { cmd, model, effort, .. } = req else {
        return None;
    };
    let fallback = crate::fallback::load().unwrap_or_default();
    crate::fallback::start_key(AgentCli::from_cmd(cmd), model.as_deref(), *effort, &fallback)
}

/// What a spawn card remembers of the key list: the first AI, which is the
/// only one `start_key` reads, and the group folder the card named.
#[derive(serde::Serialize, serde::Deserialize)]
struct StampSnap {
    folder: String,
    first: Option<crate::fallback::Candidate>,
}

fn stamp_now(folder: Option<&str>) -> String {
    let list = crate::fallback::load().unwrap_or_default();
    let snap = StampSnap { folder: folder.unwrap_or("").to_string(), first: list.into_iter().next() };
    format!("v2\n{}", serde_json::to_string(&snap).unwrap_or_default())
}

fn stamp_snap(stamp: &str) -> Option<StampSnap> {
    serde_json::from_str(stamp.strip_prefix("v2\n")?).ok()
}

fn is_v2(stamp: &str) -> bool {
    stamp.starts_with("v2\n")
}

fn cli_key(cli: AgentCli) -> &'static str {
    match cli {
        AgentCli::Grok => "grok",
        AgentCli::Claude => "claude",
        AgentCli::Codex => "codex",
        AgentCli::Agy => "agy",
        AgentCli::Gemini => "gemini",
        AgentCli::Copilot => "copilot",
        AgentCli::Opencode => "opencode",
    }
}

fn offered_face(name: &str, index: usize) -> (crate::config::AvatarShape, String) {
    const COLORS: [&str; 8] = ["#ff8a3d", "#4da3ff", "#2ec4b6", "#8e8e93", "#ff5a5a", "#7dcc5e", "#ff7aad", "#9b7dff"];
    const SHAPES: [&str; 8] = ["circle", "star", "heart", "cloud", "clover", "drop", "bun", "gem"];
    let mut n = index;
    for b in name.bytes() {
        n = n.wrapping_mul(31).wrapping_add(b as usize);
    }
    let shape = crate::config::AvatarShape::from_key(SHAPES[n % SHAPES.len()]).unwrap_or(crate::config::AvatarShape::Circle);
    (shape, COLORS[n % COLORS.len()].to_string())
}

fn filled_offer(cli: AgentCli, model: Option<String>, effort: Option<Effort>) -> (Option<String>, Option<Effort>) {
    let list = crate::fallback::load().unwrap_or_default();
    crate::fallback::add_defaults(Some(cli), model, effort, &list)
}

/// The one pick of `cli` that starts on a key, if the first AI runs on one.
fn key_rule(cli: AgentCli, list: &[crate::fallback::Candidate]) -> Option<crate::protocol::SpawnKey> {
    let (model, effort) = crate::fallback::add_defaults(Some(cli), None, None, list);
    crate::fallback::start_key(Some(cli), model.as_deref(), effort, list)?;
    Some(crate::protocol::SpawnKey { model, effort })
}

fn blank_model(model: Option<&str>) -> Option<&str> {
    model.map(str::trim).filter(|m| !m.is_empty())
}

/// The model and effort to make with. No pick keeps what the card showed.
/// A pick is checked against what that AI accepts, not the maker's cap.
fn resolve_pick(
    name: &str,
    cli: AgentCli,
    offer_model: Option<String>,
    offer_effort: Option<Effort>,
    pick: Option<&crate::protocol::SpawnPick>,
    ko: bool,
) -> Result<(Option<String>, Option<Effort>, bool, bool), String> {
    let Some(pick) = pick else {
        return Ok((offer_model, offer_effort, false, false));
    };
    let model = blank_model(pick.model.as_deref()).map(str::to_string);
    let model_changed = blank_model(model.as_deref()) != blank_model(offer_model.as_deref());
    if model_changed {
        if let Some(model) = model.as_deref() {
            if !known_model(cli, model) {
                return Err(say::sub_model(name, model, ko));
            }
        }
    }
    let effort = match pick.effort.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(word) => match Effort::parse(word).filter(|e| Effort::of(cli).contains(e)) {
            Some(effort) => Some(effort),
            None => return Err(say::sub_effort_word(name, word, ko)),
        },
    };
    Ok((model, effort, model_changed, effort != offer_effort))
}

fn key_moved(cli: AgentCli, model: Option<&str>, effort: Option<Effort>, snap: &StampSnap) -> bool {
    let then: Vec<crate::fallback::Candidate> = snap.first.clone().into_iter().collect();
    let now = crate::fallback::load().unwrap_or_default();
    crate::fallback::start_key(Some(cli), model, effort, &then) != crate::fallback::start_key(Some(cli), model, effort, &now)
}

/// The sentence on the card. `why` still goes to the bot unchanged, with the
/// id and the flag names. A person gets one short line for the kind of failure,
/// and never those.
fn user_why(why: &str, ko: bool) -> String {
    let line = |ko_line: &str, en_line: &str| if ko { ko_line } else { en_line }.to_string();
    let has = |bits: &[&str]| bits.iter().any(|bit| why.contains(bit));
    if has(&["아는 모델이 아니에요", "has a model Crew does not know"]) {
        return line("이 AI가 받지 않는 모델이에요.", "This AI does not take that model.");
    }
    if has(&["노력을 받지 않아요", "does not take the effort"]) {
        return line("이 AI가 받지 않는 노력이에요.", "This AI does not take that effort.");
    }
    if has(&["인 봇이 이미 있어요", "is already here"]) {
        return line("같은 이름의 봇이 이미 있어요.", "A bot with this name is already here.");
    }
    // Team seats that filled while the card waited. The card names no number.
    if has(&[
        "봇이 만든 팀원이 이미",
        "이 그룹에는 팀원을",
        "so no more can be made",
        "This group has room for ",
    ]) {
        return line("그사이 팀원 자리가 모두 찼어요.", "All team-member spots filled while this waited.");
    }
    if has(&[
        "서브 봇의 모델은 만든 봇",
        "서브 봇은 기본 모델만",
        "서브 봇의 노력은 만든 봇",
        "서브 봇은 기본 노력만",
        "A sub bot's model has to be",
        "default model only",
        "A sub bot's effort has to be",
        "default effort only",
    ]) {
        return line("그사이 만드는 봇의 설정이 바뀌었어요.", "The settings of the bot that makes it changed while this waited.");
    }
    if has(&[
        "카드에 보여 준 값이 그사이 달라져서",
        "서브 봇의 폴더는 만든 봇",
        "키나 자격 증명이 있는 폴더",
        "What the card showed has changed since",
        "A sub bot's folder has to be",
        "cannot be a bot's folder",
    ]) {
        return line("그사이 폴더나 API 키가 바뀌었어요.", "The folder or API key changed while this waited.");
    }
    line("만드는 중에 오류가 났어요.", "Something went wrong while making it.")
}

/// A make's failure, as the chat shows it. [`user_why`] when that names the
/// kind, so the id and the flag stay in what the bot hears. A reason that is
/// already a short sentence is left there.
fn make_fail_shown(why: &str, ko: bool) -> Option<String> {
    let mapped = user_why(why, ko);
    let fallback = if ko { "만드는 중에 오류가 났어요." } else { "Something went wrong while making it." };
    if mapped != fallback || chat_has_command(why) { Some(mapped) } else { None }
}

fn chat_has_command(text: &str) -> bool {
    text.contains("crew ") || text.contains("--")
}

fn ids_of(req: &Request) -> Vec<String> {
    match req {
        Request::AddAgent { id, .. }
        | Request::CloneAgent { id, .. }
        | Request::RemoveAgent { id }
        | Request::SetAgent { id, .. } => vec![id.clone()],
        Request::Reset { agent, .. } => vec![agent.clone()],
        Request::GroupMember { bot, group } => {
            let mut ids = vec![bot.clone()];
            if let Some(group) = group {
                ids.push(group.clone());
            }
            ids
        }
        Request::GroupArchive { id, .. } | Request::GroupSetLead { group: id, .. } => vec![id.clone()],
        _ => Vec::new(),
    }
}

fn line_leaks(text: &str, req: &Request) -> bool {
    chat_has_command(text) || text.contains('`') || ids_of(req).iter().any(|id| !id.is_empty() && text.contains(id))
}

/// The name a refusal can say. None when the user has no name apart from the id.
fn target_label(req: &Request) -> Option<String> {
    match req {
        Request::AddAgent { id, name, .. } => public_name(name, id).map(str::to_string),
        Request::CloneAgent { id, .. } | Request::RemoveAgent { id } | Request::SetAgent { id, .. } => readable_name(id),
        Request::Reset { agent, .. } | Request::GroupMember { bot: agent, .. } => readable_name(agent),
        Request::GroupArchive { id, .. } | Request::GroupSetLead { group: id, .. } => readable_group(id),
        _ => None,
    }
}

/// What the chat shows when a card was allowed and still failed. A make uses
/// [`user_why`]. Anything else keeps a sentence that already has no id, and
/// drops one that does.
fn shown_for_fail(req: &Request, message: &str, ko: bool) -> String {
    let making = matches!(
        req,
        Request::AddAgent { .. } | Request::CloneAgent { .. } | Request::SubPropose { .. } | Request::TeamPropose { .. }
    );
    if making {
        if let Some(shown) = make_fail_shown(message, ko) {
            return shown;
        }
        // An id with no command still names a bot. The chat gets the short line.
        if line_leaks(message, req) {
            return user_why(message, ko);
        }
        return message.to_string();
    }
    if !line_leaks(message, req) {
        return message.to_string();
    }
    make_fail_shown(message, ko)
        .filter(|mapped| mapped != "만드는 중에 오류가 났어요." && mapped != "Something went wrong while making it.")
        .unwrap_or_else(|| if ko { "실행하지 못했어요.".into() } else { "It could not be done.".into() })
}

/// What the chat shows when the user said no. Always, even when the line the
/// bot hears has no id: that line also tells the bot what not to do.
fn refused_shown(req: &Request, ko: bool) -> String {
    let name = target_label(req);
    match (name, ko, matches!(req, Request::Skill { .. })) {
        (_, true, true) => "허락하지 않아서 실행하지 않았어요.".into(),
        (_, false, true) => "You did not allow it, so it was not done.".into(),
        (Some(name), true, false) => format!("{name}에 대한 요청을 허락하지 않았어요."),
        (None, true, false) => "요청을 허락하지 않아서 실행하지 않았어요.".into(),
        (Some(name), false, false) => format!("You did not allow the request for {name}."),
        (None, false, false) => "You did not allow the request, so it was not done.".into(),
    }
}

/// What the chat shows when the card closed. The "do not try again" stays in
/// what the bot hears.
fn closed_shown(req: &Request, ko: bool) -> String {
    match (target_label(req), ko) {
        (Some(name), true) => format!("카드가 닫혀서 {name}에 대한 요청은 실행하지 않았어요."),
        (None, true) => "카드가 닫혀서 실행하지 않았어요.".into(),
        (Some(name), false) => format!("The card closed, so the request for {name} was not done."),
        (None, false) => "The card closed, so it was not done.".into(),
    }
}

/// A team or sub card that failed before anyone was made. [`user_why`] when
/// that names the kind. The lead moving is a fact, without the instruction
/// that follows it. Anything else the chat cannot show becomes the short line.
fn shown_for_make_err(why: &str, ko: bool) -> String {
    if let Some(shown) = make_fail_shown(why, ko) {
        return shown;
    }
    let team = if ko {
        "카드를 띄운 뒤 대표나 그룹이 바뀌어서 팀원을 만들지 않았어요."
    } else {
        "The lead or its group changed after the card went up, so no team member was made."
    };
    let sub = if ko {
        "카드를 띄운 뒤 대표나 그룹이 바뀌어서 서브 봇을 만들지 않았어요."
    } else {
        "The lead or its group changed after the card went up, so no sub bot was made."
    };
    if why.contains(team) {
        return team.into();
    }
    if why.contains(sub) {
        return sub.into();
    }
    user_why(why, ko)
}

/// One reason for every bot that was not made, in the chat. Mixed reasons keep
/// the name-only line.
fn shown_when_none_made(failed: &[crate::protocol::TeamFailed], otherwise: String, ko: bool) -> String {
    let Some(first) = failed.first() else { return otherwise };
    let mapped = user_why(&first.why, ko);
    if failed.iter().all(|one| user_why(&one.why, ko) == mapped) { mapped } else { otherwise }
}

/// Puts each offered bot on its option, with a face chosen before it exists.
/// Nothing is preselected in the card itself: a window from before spawn cards
/// draws it as an ordinary question, where a preset would approve on Enter.
fn dress_spawn(me: &str, card_id: &str, req: &Request, ko: bool) {
    let Some((agent, row, mut card)) = crate::transcript::choice_by_id(card_id) else { return };
    if agent != me {
        return;
    }
    let Some(q) = card.questions.first_mut() else { return };
    let list = crate::fallback::load().unwrap_or_default();
    let w = World::now();
    let facts = |group: Option<&str>, folder: String, more: Vec<String>| crate::protocol::SpawnFacts {
        group: group.map(group_name).map(|g| one_line(&settings::visible(&g))).unwrap_or_default(),
        folder,
        idle_min: perms::sub_idle_of(&w.book, me),
        keep_chat: perms::cleanup_of(&w.book, me).archive_on_remove,
        more,
    };
    match req {
        Request::SubPropose { members, group } => {
            let folder = group.as_deref().and_then(folder_of_group).map(|p| short_folder(&p)).unwrap_or_default();
            q.spawn_facts = Some(facts(group.as_deref(), folder, Vec::new()));
            for (i, m) in members.iter().enumerate() {
                let Some(opt) = q.options.get_mut(i) else { break };
                let Ok(cli) = AgentCli::from_key(&m.cli) else { continue };
                let (model, effort) = crate::fallback::add_defaults(Some(cli), m.model.clone(), m.effort, &list);
                let (shape, color) = offered_face(&m.name, i);
                opt.spawn = Some(crate::protocol::SpawnSpec {
                    name: m.name.clone(),
                    task: m.task.clone(),
                    cli: cli_key(cli).into(),
                    model,
                    effort,
                    shape: shape.as_str().into(),
                    color,
                    key: key_rule(cli, &list),
                    taken: name_taken(&m.name),
                    outcome: None,
                });
            }
        }
        Request::AddAgent { id, name, cmd, cwd, group, model, effort, task, role, description, avatar_shape, avatar_color, .. } => {
            let Some(cli) = AgentCli::from_cmd(cmd) else { return };
            let (model, effort) = filled_offer(cli, model.clone(), *effort);
            let (shape, color) = match (*avatar_shape, avatar_color.as_deref().filter(|c| !c.trim().is_empty())) {
                (Some(shape), Some(color)) => (shape, color.to_string()),
                (Some(shape), None) => (shape, offered_face(name, 0).1),
                _ => offered_face(name, 0),
            };
            // A folder of its own is named after the id, which the card does not show.
            let own = crate::config::default_add_cwd(id);
            let folder = cwd.as_deref().map(str::trim).filter(|c| !c.is_empty() && *c != own).map(|c| short_folder(c)).unwrap_or_default();
            let more = look_rows(String::new(), description.as_deref(), role.as_deref(), *avatar_shape, avatar_color.as_deref(), Vec::new(), ko);
            let more = more.split("\n\n").filter(|row| !row.is_empty()).map(str::to_string).collect();
            q.spawn_facts = Some(facts(group.as_deref(), folder, more));
            if let Some(opt) = q.options.first_mut() {
                opt.spawn = Some(crate::protocol::SpawnSpec {
                    name: public_name(name, id).unwrap_or(if ko { "이름 없음" } else { "no name" }).to_string(),
                    task: task.clone().unwrap_or_default(),
                    cli: cli_key(cli).into(),
                    model,
                    effort,
                    shape: shape.as_str().into(),
                    color,
                    key: key_rule(cli, &list),
                    taken: public_name(name, id).is_some_and(name_taken),
                    outcome: None,
                });
            }
        }
        _ => return,
    }
    crate::transcript::set_choice(&agent, &row, card);
}

/// Makes one sub bot from the yes/no card, on the model and effort the user
/// picked. A value they changed is only checked as one that AI accepts.
fn spawn_add_events(me: &str, req: Request, stamp: Option<&str>, card_id: &str, ko: bool) -> Vec<Event> {
    let Request::AddAgent { id, name, cmd, model, effort, avatar_shape, avatar_color, .. } = &req else {
        return error("not a request to add a bot");
    };
    let Some(cli) = AgentCli::from_cmd(cmd) else {
        return error(say::custom_cmd(ko));
    };
    let shown = public_name(name, id).unwrap_or(if ko { "이름 없음" } else { "no name" }).to_string();
    let card = crate::transcript::choice_by_id(card_id).filter(|(agent, _, _)| agent == me).map(|(_, _, c)| c);
    let spec = card.as_ref().and_then(|c| c.questions.first()).and_then(|q| q.options.first()).and_then(|o| o.spawn.clone());
    let (offer_model, offer_effort) = match &spec {
        Some(spec) => (spec.model.clone(), spec.effort),
        None => filled_offer(cli, model.clone(), *effort),
    };
    let opt_id = card.as_ref().and_then(|c| c.questions.first()).and_then(|q| q.options.first()).map(|o| o.id.clone());
    let pick = card.as_ref().and_then(|c| {
        let q = c.questions.first()?;
        let id = opt_id.as_deref()?;
        q.spawn_picks.iter().find(|p| p.id == id).cloned()
    });
    let (model, effort, model_changed, effort_changed) = match resolve_pick(&shown, cli, offer_model, offer_effort, pick.as_ref(), ko) {
        Ok(got) => got,
        Err(why) => return error(why),
    };
    if let Some(snap) = stamp.and_then(stamp_snap) {
        if key_moved(cli, model.as_deref(), effort, &snap) {
            return error(card_moved(ko));
        }
    }
    let shape = avatar_shape.or_else(|| spec.as_ref().and_then(|s| crate::config::AvatarShape::from_key(&s.shape).ok()));
    let color = avatar_color.clone().filter(|c| !c.trim().is_empty()).or_else(|| spec.as_ref().map(|s| s.color.clone()));
    let mut gated = req.clone();
    if let Request::AddAgent { model: slot, effort: slot_effort, .. } = &mut gated {
        if model_changed {
            *slot = None;
        } else {
            *slot = model.clone();
        }
        if effort_changed {
            *slot_effort = None;
        } else {
            *slot_effort = effort;
        }
    }
    let _one = run_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut req = match gate(me, gated) {
        Gate::Pass(req) | Gate::Run(req) | Gate::Ask(req) => req,
        Gate::Deny(why) => return error(why),
    };
    let Request::AddAgent { id, sub, task, model: slot, effort: slot_effort, avatar_shape: slot_shape, avatar_color: slot_color, .. } = &mut req else {
        return error("not a request to add a bot");
    };
    *slot = model;
    *slot_effort = effort;
    if slot_shape.is_none() {
        *slot_shape = shape;
    }
    if slot_color.as_ref().map(|c| c.trim().is_empty()).unwrap_or(true) {
        *slot_color = color;
    }
    *sub = false;
    let id = id.clone();
    let before = match mark_made(me, &id, task.take()) {
        Ok(before) => before,
        Err(why) => return error(why),
    };
    let events = dispatch_here(req);
    if !matches!(events.first(), Some(Event::Ok)) {
        unmark_made(&id, before);
    }
    events
}

fn note_add_end(card_id: &str, me: &str, req: &Request, events: &[Event], ko: bool) {
    let Request::AddAgent { id, .. } = req else { return };
    let Some((agent, row, mut card)) = crate::transcript::choice_by_id(card_id) else { return };
    if agent != me {
        return;
    }
    let Some(spawn) = card.questions.first_mut().and_then(|q| q.options.iter_mut().find(|o| o.spawn.is_some())).and_then(|o| o.spawn.as_mut()) else {
        return;
    };
    let failed = events.iter().find_map(|e| match e {
        Event::Error { message } => Some(message.clone()),
        _ => None,
    });
    spawn.outcome = Some(match failed {
        Some(why) => crate::protocol::SpawnEnd::Failed { why: user_why(&why, ko) },
        None => crate::protocol::SpawnEnd::Made { id: id.clone() },
    });
    crate::transcript::set_choice(&agent, &row, card);
}

fn note_sub_ends(
    card_id: &str,
    me: &str,
    picks: &[usize],
    made: &[crate::protocol::TeamMade],
    failed: &[crate::protocol::TeamFailed],
    ko: bool,
) {
    let Some((agent, row, mut card)) = crate::transcript::choice_by_id(card_id) else { return };
    if agent != me {
        return;
    }
    let Some(q) = card.questions.first_mut() else { return };
    for (i, opt) in q.options.iter_mut().enumerate() {
        let Some(spawn) = opt.spawn.as_mut() else { continue };
        let end = if !picks.contains(&i) {
            crate::protocol::SpawnEnd::Skipped
        } else if let Some(bot) = made.iter().find(|bot| bot.name == spawn.name) {
            crate::protocol::SpawnEnd::Made { id: bot.id.clone() }
        } else if let Some(bot) = failed.iter().find(|bot| bot.name == spawn.name) {
            crate::protocol::SpawnEnd::Failed { why: user_why(&bot.why, ko) }
        } else {
            crate::protocol::SpawnEnd::Skipped
        };
        spawn.outcome = Some(end);
    }
    crate::transcript::set_choice(&agent, &row, card);
}

/// What a make or clone card was asked on that can move while it waits: a new
/// bot's key, and everything a clone card says, with the picture it takes.
/// Anything moved since, and nothing is made.
fn made_stamp(me: &str, req: &Request, ko: bool) -> Option<String> {
    match req {
        Request::AddAgent { .. } => Some(stamp_now(None)),
        Request::SubPropose { group, .. } => {
            let folder = group.as_deref().and_then(folder_of_group);
            Some(stamp_now(folder.as_deref()))
        }
        Request::CloneAgent { parts, .. } => {
            let face = agent_config(me).and_then(|src| clone_face(&src, *parts)).map(|p| settings::file_mark(&p));
            Some(format!("{}\n{face:?}", card_words(me, req, ko).1))
        }
        Request::Skill { op, .. } => skill::stamp(op),
        _ => None,
    }
}

pub(super) fn make_card(me: &str, req: &Request, ko: bool) -> Option<MakeCard> {
    let Request::AddAgent { id, name, cmd, cwd, model, effort, group, task, role, description, avatar_shape, avatar_color, .. } = req else {
        return None;
    };
    let who = one_line(&settings::visible(&bot_name(me)));
    let w = World::now();
    let rest = perms::sub_idle_of(&w.book, me);
    let span = subs::rest_words(rest, ko);
    let kept = perms::cleanup_of(&w.book, me).archive_on_remove;
    let group = group.as_deref().map(group_name).map(|g| one_line(&settings::visible(&g)));
    let real = public_name(name, id);
    let name = match real {
        Some(name) => settings::inline(name),
        None => {
            if ko {
                "이름 없음"
            } else {
                "no name"
            }
            .to_string()
        }
    };
    let same = real.is_some_and(|n| name_taken(n));
    let cli = AgentCli::from_cmd(cmd).map(cli_label).unwrap_or("AI");
    let job = settings::inline(task.as_deref().unwrap_or("-"));
    // A folder of its own is named after the id, which the card does not show.
    let own = crate::config::default_add_cwd(id);
    let folder = match cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        Some(cwd) if cwd != own => settings::inline(&short_folder(cwd)),
        _ => {
            if ko {
                "새로 만드는 자기 폴더"
            } else {
                "a new folder of its own"
            }
            .into()
        }
    };
    let ai = ai_words(cli, model.as_deref(), *effort, ko);
    let keyed = start_key_of(req).is_some();
    let key = |words: &str| keyed.then(|| words.to_string()).into_iter().collect::<Vec<_>>();
    let under = |intro: String, more: Vec<String>| {
        look_rows(intro, description.as_deref(), role.as_deref(), *avatar_shape, avatar_color.as_deref(), more, ko)
    };
    Some(if ko {
        let about = match &group {
            Some(g) => format!("{} '{g}' 그룹에 서브 봇을 만들어 일을 나눠 맡기려고 해요. 일이 끝나면 지워요.", crate::ko_particle::subject(&who)),
            None => format!("{} 서브 봇을 만들어 일을 나눠 맡기려고 해요. 일이 끝나면 지워요.", crate::ko_particle::subject(&who)),
        };
        let keep = if kept { "대화는 보관해요" } else { "대화는 보관하지 않아요" };
        let same = same.then_some("\n같은 이름의 봇이 이미 있어요.").unwrap_or_default();
        MakeCard {
            about: under(about, key("**API 키** 설정에 등록한 키로 시작해요.")),
            question: "서브 봇을 만들까요?".into(),
            hint: format!(
                "**이름** {name} · **일** {job}\n**AI** {ai} · **폴더** {folder}\n**정리** {span} 쉬면 지우고, {keep}.\n{cli} 사용량을 써요.{same}"
            ),
            options: vec![
                match &group {
                    Some(g) => format!("만들기: '{g}' 그룹에 서브 봇을 만들어요."),
                    None => "만들기: 서브 봇을 만들어요.".into(),
                },
                "만들지 않기: 지금 있는 봇끼리 이어서 해요.".into(),
            ],
        }
    } else {
        let about = match &group {
            Some(g) => format!("{who} wants to make a sub bot in the group '{g}' and hand it part of the work. It is removed once the work is done."),
            None => format!("{who} wants to make a sub bot and hand it part of the work. It is removed once the work is done."),
        };
        let keep = if kept { "its chat kept" } else { "its chat not kept" };
        let same = same.then_some("\nA bot with this name is already here.").unwrap_or_default();
        MakeCard {
            about: under(about, key("**API key** It starts on the key registered in settings.")),
            question: "Make a sub bot?".into(),
            hint: format!(
                "**Name** {name} · **Job** {job}\n**AI** {ai} · **Folder** {folder}\n**Clean-up** removed after {span} at rest, {keep}.\nIt uses your {cli} plan.{same}"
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

/// What goes with a removed bot: a sub bot whose maker keeps them is parked
/// for 30 days, and any other bot's chat goes.
fn remove_words(id: &str, ko: bool) -> String {
    let book = perms::load();
    let keeps = perms::sub_of(&book, id).is_some_and(|sub| perms::cleanup_of(&book, &sub.made_by).archive_on_remove);
    match (keeps, ko) {
        (true, true) => "30일 동안 보관하고, 그동안 다시 꺼낼 수 있어요.".into(),
        (true, false) => "It is kept for 30 days, and you can bring it back during that time.".into(),
        (false, true) => "지우면 이 봇의 대화와 기억도 함께 지워져요.".into(),
        (false, false) => "Its chat and memory go with it.".into(),
    }
}

fn options(kind: Action, ko: bool) -> Vec<String> {
    let pair = match kind {
        Action::Create => CREATE_OPTIONS,
        Action::Edit => EDIT_OPTIONS,
        Action::Delete => DELETE_OPTIONS,
        Action::Settings => SETTINGS_OPTIONS,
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
    // What runs later is what the card shows now, not what a path holds then.
    let req = settings::freeze(req, ko)?;
    let plan = match &req {
        Request::SetAgent { .. } => Some(settings::plan(me, &req, &World::now(), ko)?),
        _ => None,
    };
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
    // One list at a time: the user picks from one card.
    let team = matches!(req, Request::TeamPropose { .. });
    let subs = matches!(req, Request::SubPropose { .. });
    if team && map.values().any(|a| a.agent == me && matches!(a.req, Request::TeamPropose { .. })) {
        return Err(say::team_card_open(ko));
    }
    if subs && map.values().any(|a| a.agent == me && matches!(a.req, Request::SubPropose { .. })) {
        return Err(say::sub_card_open(ko));
    }
    let (title, about, question, hint, options) = match team_card(me, &req, ko).or_else(|| sub_card(me, &req, ko)) {
        Some(card) => (card.title, card.about, card.question, Some(card.hint), card.options),
        None => {
            let (title, about, question) = card_words(me, &req, ko);
            let made = make_card(me, &req, ko);
            let hint = made.as_ref().map(|c| c.hint.clone());
            let options = made.map(|c| c.options).unwrap_or_else(|| options(kind_of(&req), ko));
            (title, about, question, hint, options)
        }
    };
    let about = plan.as_ref().map_or(about, |p| p.about.clone());
    let faces = match &req {
        Request::CloneAgent { parts, .. } => {
            agent_config(me).and_then(|src| clone_face(&src, *parts)).map(|p| (p, false)).into_iter().collect()
        }
        _ => plan.as_ref().map(card_faces).unwrap_or_default(),
    };
    // Two requests that read the same on a card are still two cards.
    let mut opened = None;
    for n in 1..=9 {
        let question = if n == 1 { question.clone() } else { format!("{question} ({n})") };
        let images = faces.iter().map(|(path, _)| AskImage { option: None, src: path.clone() }).collect();
        // The last option makes no one. It stands alone, so select-all leaves
        // it out. An answer that still sends it with a bot makes no one.
        let exclusive = ((team || subs) && !options.is_empty()).then(|| vec![options.len() - 1]).unwrap_or_default();
        let ask = AskQuestion { question, options: options.clone(), hint: hint.clone(), multi: team || subs, images, exclusive, ..Default::default() };
        match start_card(me, &[ask], Some(title.clone()), Some(about.clone()), true, None, None) {
            Ok(got) => {
                opened = Some(got);
                break;
            }
            Err(err) if err.to_string().contains("already waiting") => continue,
            Err(err) => return Err(err.to_string()),
        }
    }
    // The card keeps its own copy of each.
    for (path, _) in faces.iter().filter(|(_, temp)| *temp) {
        let _ = std::fs::remove_file(path);
    }
    let Some((card_id, card_rx)) = opened else {
        return Err("too many cards like this one are open".into());
    };
    dress_spawn(me, &card_id, &req, ko);
    let (tx, rx) = oneshot::channel();
    let stamp = plan.map(|p| p.stamp).or_else(|| made_stamp(me, &req, ko));
    map.insert(card_id.clone(), Asked { agent: me.to_string(), key, req, stamp, waiter: Some(tx) });
    drop(map);
    let id = card_id.clone();
    std::thread::spawn(move || answered(&id, card_rx.blocking_recv(), rt));
    Ok((card_id, rx))
}

/// The cards `bot` has put up that still wait on the user's answer.
pub(super) fn open_cards(bot: &str) -> Vec<String> {
    let map = asked().lock().unwrap_or_else(|e| e.into_inner());
    map.iter().filter(|(_, a)| a.agent == bot).map(|(id, _)| id.clone()).collect()
}

/// The card's answer came: run the request if the user allowed it, and say
/// how it went to whoever still listens.
fn answered(card_id: &str, ev: Result<Event, oneshot::error::RecvError>, rt: Option<tokio::runtime::Handle>) {
    let Some(asked) = asked().lock().ok().and_then(|mut m| m.remove(card_id)) else {
        return;
    };
    let ko = ko();
    let outcome = match &asked.req {
        Request::TeamPropose { .. } => team_outcome(card_id, &asked.agent, &asked.req, ev, ko),
        Request::SubPropose { .. } => sub_outcome(card_id, &asked.agent, &asked.req, asked.stamp.as_deref(), ev, ko),
        _ => card_outcome(card_id, &asked, ev, rt, ko),
    };
    let unheard = match asked.waiter {
        Some(tx) => tx.send(outcome).err(),
        None => Some(outcome),
    };
    if let Some(outcome) = unheard {
        untold(&asked.agent, outcome.line, outcome.shown, outcome.noted);
    }
}

/// What came of a card that asked about one request.
fn card_outcome(
    card_id: &str,
    asked: &Asked,
    ev: Result<Event, oneshot::error::RecvError>,
    rt: Option<tokio::runtime::Handle>,
    ko: bool,
) -> Outcome {
    let what = summary(&asked.req, ko);
    match ev {
        Ok(Event::Answered { .. }) => {
            let yes = crate::transcript::choice_by_id(card_id)
                .map(|(_, _, card)| card)
                .filter(|c| c.answered_by.is_none())
                .is_some_and(|c| picked_option(&c, 0) == Some(0));
            if yes {
                let mut events = Vec::new();
                // A settings change, a new bot and a copy are looked at
                // again: the rights, and that every value on the card still is
                // what the card said. A representative's new name then goes to
                // its router first, as when the window renames it.
                let settings = matches!(asked.req, Request::SetAgent { .. });
                let spawn_add = asked.stamp.as_deref().is_some_and(is_v2) && matches!(asked.req, Request::AddAgent { .. });
                if spawn_add {
                    events = spawn_add_events(&asked.agent, asked.req.clone(), asked.stamp.as_deref(), card_id, ko);
                } else if settings || matches!(asked.req, Request::AddAgent { .. } | Request::CloneAgent { .. }) {
                    match gate(&asked.agent, asked.req.clone()) {
                        Gate::Deny(why) => events = error(why),
                        _ => {
                            let now = if settings {
                                settings::plan(&asked.agent, &asked.req, &World::now(), ko).ok().map(|p| p.stamp)
                            } else {
                                made_stamp(&asked.agent, &asked.req, ko)
                            };
                            if now != asked.stamp {
                                events = error(match (settings, ko) {
                                    (true, true) => "카드에 보여 준 값이 그사이 달라져서 아무것도 바꾸지 않았어요. 아직 필요하면 지금 값을 확인하고 다시 하세요.",
                                    (true, false) => "What the card showed has changed since, so nothing was changed. If it is still needed, check the values and ask again.",
                                    (false, true) => "카드에 보여 준 값이 그사이 달라져서 아무것도 만들지 않았어요. 아직 필요하면 다시 요청하세요.",
                                    (false, false) => "What the card showed has changed since, so nothing was made. If it is still needed, ask again.",
                                });
                            } else if let Some(said) = rt.as_ref().filter(|_| settings).and_then(|rt| rt.block_on(crate::remote::handle(&asked.req))) {
                                events = said;
                            }
                        }
                    }
                }
                // A removal drops the bot, and deleting a group drops the group,
                // before the line is written, so the name is read first.
                let removed_as = match &asked.req {
                    Request::RemoveAgent { id } => readable_name(id),
                    _ => None,
                };
                let group_as = match &asked.req {
                    Request::GroupArchive { id, .. } | Request::GroupSetLead { group: id, .. } => readable_group(id),
                    _ => None,
                };
                let mut noted = false;
                if events.is_empty() {
                    events = match &asked.req {
                        Request::Skill { op, .. } => {
                            let (said, posted) = skill::allowed(&asked.agent, op, asked.stamp.as_deref());
                            noted = posted;
                            said
                        }
                        req => execute(&asked.agent, req.clone(), true),
                    };
                }
                if matches!(asked.req, Request::AddAgent { .. }) {
                    note_add_end(card_id, &asked.agent, &asked.req, &events, ko);
                }
                let line = done_line(&what, &asked.req, &events, ko);
                let shown = if let Some(message) = events.iter().find_map(|e| match e {
                    Event::Error { message } => Some(message.as_str()),
                    _ => None,
                }) {
                    Some(shown_for_fail(&asked.req, message, ko))
                } else {
                    shown_for_create(&asked.req, ko)
                        .or_else(|| shown_for_done(&asked.req, removed_as.as_deref(), group_as.as_deref(), ko))
                        .or_else(|| skill_shown(&asked.req, &events, ko))
                };
                Outcome { events, line: Some(line), shown, noted }
            } else {
                let line = if matches!(asked.req, Request::Skill { .. }) {
                    match ko {
                        true => format!("사용자가 허락하지 않아서 Crew는 실행하지 않았어요: {what}. 스킬 파일을 직접 고치거나 지우지 마세요."),
                        false => format!("The user said no, so Crew did not do it: {what}. Do not change or remove the skill's file yourself."),
                    }
                } else if ko {
                    format!("사용자가 허락하지 않아서 Crew는 실행하지 않았어요: {what}. 다른 방법으로 다시 하지 말고, 지금 있는 봇들로 이어서 하세요.")
                } else {
                    format!("The user said no, so Crew did not do it: {what}. Do not try it another way; carry on with the bots you have.")
                };
                let shown = Some(refused_shown(&asked.req, ko));
                Outcome { events: error(line.clone()), line: Some(line), shown, noted: false }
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
            Outcome { events: error(line), line: None, shown: None, noted: false }
        }
        _ => {
            let line = if ko {
                format!("카드가 닫혀서 Crew는 실행하지 않았어요: {what}. 다시 하지 마세요.")
            } else {
                format!("The card closed, so Crew did not do it: {what}. Do not try it again.")
            };
            let shown = Some(closed_shown(&asked.req, ko));
            Outcome { events: error(line.clone()), line: Some(line), shown, noted: false }
        }
    }
}

/// The pictures a settings card shows, the face now and then the new one, and
/// whether each is a file made for the card.
fn card_faces(plan: &settings::Plan) -> Vec<(String, bool)> {
    let mut faces: Vec<(String, bool)> = plan.face_now.iter().map(|p| (p.clone(), false)).collect();
    if let Some(bytes) = &plan.face_new {
        let ext = crate::avatar::sniff_ext(bytes, None).unwrap_or("png");
        let path = std::env::temp_dir().join(format!("crew-face-{}-{}.{ext}", std::process::id(), now_ms_u64()));
        if std::fs::write(&path, bytes).is_ok() {
            faces.push((path.to_string_lossy().into_owned(), true));
        }
    }
    faces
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
/// its turn. `noted` means `skill::note` just wrote the sentence: the bot
/// hears `line`, and the chat is not written again. The same words twice
/// are still two lines.
pub(super) fn untold(agent: &str, line: Option<String>, shown: Option<String>, noted: bool) {
    let Some(line) = line else { return };
    let told = if noted {
        wake_from_crew_heard(agent, &line)
    } else {
        match shown.filter(|shown| shown != &line) {
            Some(shown) => wake_from_crew_shown(agent, &line, &shown),
            None => wake_from_crew(agent, &line),
        }
    };
    if let Err(err) = told {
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
        untold(agent, outcome.line, outcome.shown, outcome.noted);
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
                    "Crew가 다시 시작해서 닫았어요.".to_string(),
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

/// How the sub bots `bot` makes are cleared away, for its settings.
pub(super) fn cleanup_event(bot: &str) -> Vec<Event> {
    let bot = bot.trim();
    if !known_agent(bot) {
        return error(format!("unknown agent {bot}"));
    }
    let w = World::now();
    let cleanup = perms::cleanup_of(&w.book, bot);
    vec![Event::SubCleanup {
        bot: bot.to_string(),
        lead: perms::leads(&w.book, &w.groups, bot),
        sub: perms::sub_of(&w.book, bot).is_some(),
        archive_on_remove: cleanup.archive_on_remove,
        idle_min: cleanup.idle_min,
    }]
}

/// The user sets how the sub bots `bot` makes are cleared away; what is
/// left out stays. A new rest reaches the sub bots it already made, from
/// the next tick. No right comes with it.
pub(super) fn set_sub_cleanup(bot: &str, archive_on_remove: Option<bool>, idle_min: Option<u32>) -> Vec<Event> {
    let bot = bot.trim();
    if !known_agent(bot) {
        return error(format!("unknown agent {bot}"));
    }
    if idle_min.is_some_and(|m| !(1..=perms::MAX_IDLE_MIN).contains(&m)) {
        return error(subs::idle_range_error());
    }
    match perms::update(|book| {
        let entry = book.entry(bot.to_string()).or_default();
        let mut cleanup = entry.cleanup.clone().unwrap_or_default();
        if let Some(on) = archive_on_remove {
            cleanup.archive_on_remove = on;
        }
        if let Some(min) = idle_min {
            cleanup.idle_min = min;
        }
        entry.cleanup = (!cleanup.is_default()).then_some(cleanup);
        if let Some(min) = idle_min {
            perms::set_sub_idle(book, bot, min);
        }
    }) {
        Ok(()) => cleanup_event(bot),
        Err(err) => error(err.to_string()),
    }
}

/// The user keeps sub bot `bot` for good: its sub bot line goes, so it is a
/// bot like any other, and is never cleared away.
pub(super) fn keep_sub(bot: &str) -> Vec<Event> {
    let bot = bot.trim();
    // Not while the clean-up is removing it: that waits, or this does.
    let _one = run_lock().lock().unwrap_or_else(|e| e.into_inner());
    if !known_agent(bot) {
        return error(format!("unknown agent {bot}"));
    }
    match unmark_sub(bot) {
        Ok(Some(sub)) => {
            subs::no_longer_sub(bot, &sub);
            // The chip and the clean-up line go at once, on phones too.
            let _ = events().send(snapshot_event());
            cleanup_event(bot)
        }
        Ok(None) => error(if ko() { format!("{bot} 봇은 서브 봇이 아니에요.") } else { format!("{bot} is not a sub bot.") }),
        Err(err) => error(err.to_string()),
    }
}

/// Sub bot `id` becomes a bot like any other: its line goes, so Crew never
/// clears it away, the bot that made it reaches it no more, and it may make
/// sub bots of its own once it leads. Gives the line it had; none, and
/// nothing is written, when it was not a sub bot. Once the change holds,
/// `subs::no_longer_sub` tells the clean-up; when it does not,
/// `remark_sub` puts the line back. Run under `run_lock`, so the clean-up
/// reads the line again before it removes anything.
fn unmark_sub(id: &str) -> anyhow::Result<Option<Sub>> {
    if perms::sub_of(&perms::load(), id).is_none() {
        return Ok(None);
    }
    perms::update(|book| book.get_mut(id).and_then(|entry| entry.sub.take()))
}

/// What `unmark_sub` took is back: the change it was part of was not made.
fn remark_sub(id: &str, sub: Sub) {
    if let Err(err) = perms::update(|book| book.entry(id.to_string()).or_default().sub = Some(sub)) {
        eprintln!("[crew] perms.json, sub bot {id} not put back: {err:#}");
    }
}

/// `to` leads its group from now; written inside the `groups.json` change
/// that makes it lead, so no one sees a lead that is still a sub bot, or a
/// sub bot let go that does not lead. `by`: a bot handing the lead on,
/// which may not give it to a sub bot (the user may). The line taken goes
/// in `taken`.
fn lead_is_no_sub(to: &str, by: Option<&str>, taken: &mut Option<Sub>, ko: bool) -> anyhow::Result<()> {
    if by.is_some() && perms::sub_of(&perms::load(), to).is_some() {
        anyhow::bail!(say::lead_not_to_sub(ko));
    }
    *taken = unmark_sub(to)?;
    Ok(())
}

/// The clean-up found sub bot `id` leading a group (made lead while Crew was
/// off, by an older Crew, or by a window's layout save): it is let go as
/// `set_group_lead` does, if it still leads once nothing else runs.
pub(super) fn sub_leads(id: &str) {
    let _one = run_lock().lock().unwrap_or_else(|e| e.into_inner());
    let leads = crate::groups::load().is_ok_and(|gs| perms::is_lead(&gs, id));
    if !leads || !known_agent(id) {
        return;
    }
    match unmark_sub(id) {
        Ok(Some(sub)) => {
            subs::no_longer_sub(id, &sub);
            let _ = events().send(snapshot_event());
        }
        Ok(None) => {}
        Err(err) => eprintln!("[crew] perms.json, lead {id} still a sub bot: {err:#}"),
    }
}

/// The clean-up found sub bot `id` made by `old`, which leads nothing now
/// (it left its group, or the lead was changed by a layout save or while
/// Crew was off, not by `set_group_lead`): what `old` made goes to the lead
/// of `id`'s group, or has no maker, as `set_group_lead` does. Done only if
/// it is still so once nothing else runs.
pub(super) fn maker_no_longer_leads(old: &str, id: &str) {
    let _one = run_lock().lock().unwrap_or_else(|e| e.into_inner());
    let groups = crate::groups::load().unwrap_or_default();
    let book = perms::load();
    let still = perms::sub_of(&book, id).is_some_and(|sub| sub.made_by == old && !sub.maker_gone);
    if !still || perms::is_lead(&groups, old) {
        return;
    }
    let heir = crate::groups::group_of(&groups, id)
        .and_then(|g| g.lead.clone())
        .filter(|lead| lead != id && lead != old && known_agent(lead));
    hand_over_subs(old, heir.as_deref());
    let _ = events().send(snapshot_event());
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
                    bot, None, None, None, false, false, None, None, None, false, false, false, None,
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

/// `group_add_set` with no worktree choice or notes.
#[cfg(test)]
pub(super) fn group_add(
    name: &str,
    bots: &[String],
    folder: Option<String>,
    lead: Option<String>,
    new_lead: Option<NewBot>,
) -> anyhow::Result<SidebarGroup> {
    group_add_set(name, bots, folder, lead, new_lead, GroupSetup::default())
}

/// What the window's New group dialog sets on a group as it is made, so a
/// new lead's first turn already works by it.
#[derive(Debug, Default)]
pub(super) struct GroupSetup {
    /// Folders of their own (git worktrees) for its bots. On when `None`.
    pub worktree: Option<bool>,
    /// The group's notes. Blank writes none.
    pub memory: Option<String>,
}

/// `crew group add`, which the daemon writes so a bot's call is checked.
/// `lead` is a bot that is here, taken in as `bots` are; `new_lead` is made
/// in the group to lead it, and when it cannot be, the group is not made
/// either and the bots it took in are back where they were. `setup` (the
/// window's worktree choice and notes) is in place before the new lead is
/// made; a group not made leaves no notes behind.
pub(super) fn group_add_set(
    name: &str,
    bots: &[String],
    folder: Option<String>,
    lead: Option<String>,
    new_lead: Option<NewBot>,
    setup: GroupSetup,
) -> anyhow::Result<SidebarGroup> {
    let ko = ko();
    let lead = lead.map(|l| l.trim().to_string()).filter(|l| !l.is_empty());
    if lead.is_some() && new_lead.is_some() {
        anyhow::bail!(say::lead_and_new_lead(ko));
    }
    let ids = crate::config::unique_ids(bots.iter().cloned().chain(lead.clone()));
    for id in &ids {
        if !crate::config::valid_agent_id(id) {
            anyhow::bail!("{}", crate::config::id_rule(id));
        }
        if !known_agent(id) {
            anyhow::bail!("unknown bot {id}");
        }
    }
    let folder = folder.map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
    // Ids and the rest are checked before the group is made.
    if let Some(bot) = &new_lead {
        check_new_bot(bot, ko).map_err(|why| anyhow::anyhow!(why))?;
    }
    // One maker at a time: the new lead's id is not taken meanwhile.
    let _one = run_lock().lock().unwrap_or_else(|e| e.into_inner());
    // A sub bot made lead is one no more (`lead_is_no_sub`).
    let mut was_sub = None;
    let made = crate::groups::update(|groups| {
        let was: Vec<(String, crate::groups::Place)> =
            ids.iter().map(|id| (id.clone(), crate::groups::place_of(groups, id))).collect();
        // The groups these bots led, which stop being led as they leave.
        let led: Vec<(String, String)> = groups
            .iter()
            .filter_map(|g| g.lead.clone().filter(|l| ids.contains(l)).map(|l| (g.id.clone(), l)))
            .collect();
        let made = crate::groups::add_group(groups, name, &ids, now_ms_u64() as u128)?;
        let g = groups.iter_mut().find(|g| g.id == made.id).expect("just made");
        g.path = folder.clone();
        g.lead = lead.clone();
        if let Some(lead) = &lead {
            crate::groups::lead_first(g, lead);
        }
        if let Some(on) = setup.worktree {
            g.worktree = if on { crate::groups::WorktreeChoice::On } else { crate::groups::WorktreeChoice::Off };
        }
        let g = g.clone();
        if let Some(lead) = &lead {
            lead_is_no_sub(lead, None, &mut was_sub, ko)?;
        }
        Ok((g, was, led))
    });
    let (made, was, led) = match made {
        Ok(done) => done,
        Err(err) => {
            if let (Some(lead), Some(sub)) = (&lead, was_sub) {
                remark_sub(lead, sub);
            }
            return Err(err);
        }
    };
    let memory = setup.memory.filter(|m| !m.trim().is_empty());
    // Not made after all: the group goes, the bots it took in go back where
    // they were, the groups they led are theirs again, and a sub bot made
    // its lead is one again.
    let undo = || {
        if let (Some(lead), Some(sub)) = (&lead, was_sub.clone()) {
            remark_sub(lead, sub);
        }
        if memory.is_some() {
            crate::memory::remove_group(&made.id);
        }
        let undone = crate::groups::update(|groups| {
            groups.retain(|g| g.id != made.id);
            for (id, place) in &was {
                crate::groups::put_at(groups, id, place);
            }
            for (gid, lead) in &led {
                if let Some(g) = groups.iter_mut().find(|g| g.id == *gid && g.lead.is_none() && crate::groups::holds(g, lead)) {
                    g.lead = Some(lead.clone());
                }
            }
            Ok(())
        });
        if let Err(err) = undone {
            eprintln!("[crew] group {} not taken back: {err:#}", made.id);
        }
    };
    // Notes the user wrote that cannot be kept make no group: they would be
    // lost without a word, and the lead's first turn would run without them.
    if let Some(text) = &memory {
        if let Err(err) = crate::memory::write_group(&made.id, text) {
            undo();
            anyhow::bail!(say::group_notes_not_written(&err.to_string(), ko));
        }
    }
    if let (Some(lead), Some(sub)) = (&lead, &was_sub) {
        subs::no_longer_sub(lead, sub);
        let _ = events().send(snapshot_event());
    }
    let Some(mut bot) = new_lead else {
        return Ok(made);
    };
    // Its first turn waits until it leads the group, and is the onboarding
    // rather than the usual "what should I take on".
    let onboard = !bot.quiet;
    bot.quiet = true;
    let id = match make_bot_in(bot, &made.id, ko) {
        Ok(id) => id,
        Err(why) => {
            undo();
            anyhow::bail!(why);
        }
    };
    let set = crate::groups::update(|groups| {
        let g = groups.iter_mut().find(|g| g.id == made.id).ok_or_else(|| anyhow::anyhow!(say::unknown_group(&made.id, ko)))?;
        if !crate::groups::holds(g, &id) {
            anyhow::bail!(say::lead_not_member(&id, &made.id, ko));
        }
        g.lead = Some(id.clone());
        crate::groups::lead_first(g, &id);
        Ok(g.clone())
    });
    let set = set.inspect_err(|_| {
        if let Err(gone) = remove_agent(&id) {
            eprintln!("[crew] {id} not taken back: {gone:#}");
        }
        undo();
    })?;
    if onboard {
        onboard_lead(&id, &set);
    }
    Ok(set)
}

/// The first turn of the lead made with `group`: it greets, reads the
/// group's folder without touching it and helps the user build the team.
/// Once, here: a lead made or chosen later, a restart or a restored chat
/// gets no onboarding.
fn onboard_lead(id: &str, group: &SidebarGroup) {
    let folder = crate::config::ProjectFolder::look(group.path.as_deref());
    let note = crate::config::lead_onboarding_ask(&group.name, &folder, crate::paths::locale() == "en");
    ask_once(id, &note);
}

/// A bot the user makes to lead a group, as it will be made: its id (one
/// Crew makes from its name when none is given) and its look.
fn check_new_bot(bot: &NewBot, ko: bool) -> Result<String, String> {
    let name = bot.name.trim();
    if name.is_empty() {
        return Err(say::new_lead_needs_name(ko));
    }
    if bot.cmd.is_empty() {
        return Err(if ko {
            "새 대표 봇이 쓸 AI를 고르세요(--cli grok|claude|codex|agy|gemini|copilot|opencode).".into()
        } else {
            "Pick the AI the new lead uses (--cli grok|claude|codex|agy|gemini|copilot|opencode).".into()
        });
    }
    if let Some(color) = bot.avatar_color.as_deref().filter(|c| !c.trim().is_empty()) {
        crate::config::parse_hex_color(color).map_err(|e| e.to_string())?;
    }
    let id = bot.id.trim();
    if id.is_empty() {
        let taken: Vec<String> = roster_vec()
            .into_iter()
            .map(|a| a.id)
            .chain(crate::group_archive::load().into_iter().flat_map(|g| g.bots.into_iter().map(|b| b.id)))
            .collect();
        return Ok(crate::config::unique_agent_id(name, taken));
    }
    if !crate::config::valid_agent_id(id) {
        return Err(crate::config::id_rule(id));
    }
    if known_agent(id) || crate::group_archive::holding(id).is_some() {
        return Err(say::id_taken(id, ko));
    }
    Ok(id.to_string())
}

/// Makes `bot` in `group`, in the group's folder. It is a bot of its own:
/// no one's sub bot, whatever an old line of its id said. Gives its id.
fn make_bot_in(bot: NewBot, group: &str, ko: bool) -> Result<String, String> {
    let id = check_new_bot(&bot, ko)?;
    if let Err(err) = perms::update(|book| {
        book.remove(&id);
    }) {
        eprintln!("[crew] perms.json, new lead {id}: {err:#}");
    }
    let look = BotLook {
        role: bot.role,
        description: bot.description,
        shape: bot.avatar_shape,
        color: bot.avatar_color,
        group: Some(group.to_string()),
    };
    let cwd = folder_of_group(group);
    add_agent_with(id.clone(), bot.name.trim().to_string(), bot.cmd, cwd, bot.model, bot.effort, bot.headless, bot.quiet, look)
        .map_err(|e| e.to_string())?;
    Ok(id)
}

/// `crew group lead` for the window, the phone and the terminal.
pub(super) fn set_group_lead(group: &str, lead: Option<String>, new_lead: Option<NewBot>) -> Vec<Event> {
    let _one = run_lock().lock().unwrap_or_else(|e| e.into_inner());
    set_group_lead_locked(group, lead, new_lead, None)
}

/// Who leads `group` from now: `lead`, a bot in it; none; or `new_lead`,
/// made in it. `by`: the lead that hands it on, which must still lead it as
/// the file is changed. The old lead stays in the group as a bot like any
/// other, and the sub bots it made become the new lead's. Run under
/// `run_lock`.
fn set_group_lead_locked(group: &str, lead: Option<String>, new_lead: Option<NewBot>, by: Option<&str>) -> Vec<Event> {
    let ko = ko();
    let groups = crate::groups::load().unwrap_or_default();
    let gid = match find_group(group, by, &groups, ko) {
        Ok(id) => id,
        Err(why) => return error(why),
    };
    let lead = lead.map(|l| l.trim().to_string()).filter(|l| !l.is_empty());
    if lead.is_some() && new_lead.is_some() {
        return error(say::lead_and_new_lead(ko));
    }
    if let Some(to) = &lead {
        if !known_agent(to) {
            return error(say::unknown_bot(to, ko));
        }
    }
    let made = match new_lead {
        Some(bot) => match make_bot_in(bot, &gid, ko) {
            Ok(id) => Some(id),
            Err(why) => return error(why),
        },
        None => None,
    };
    let to = made.clone().or(lead);
    // A sub bot made lead is one no more (`lead_is_no_sub`).
    let mut was_sub = None;
    let set = crate::groups::update(|gs| {
        let Some(g) = gs.iter_mut().find(|g| g.id == gid && g.id != crate::groups::UNGROUPED_ID) else {
            anyhow::bail!(say::unknown_group(&gid, ko));
        };
        if let Some(by) = by {
            if g.lead.as_deref() != Some(by) {
                anyhow::bail!(say::handover_lead_only(ko));
            }
        }
        if let Some(to) = &to {
            if !crate::groups::holds(g, to) {
                anyhow::bail!(say::lead_not_member(to, &gid, ko));
            }
            lead_is_no_sub(to, by, &mut was_sub, ko)?;
        }
        let old = g.lead.clone().filter(|l| crate::groups::holds(g, l));
        g.lead = to.clone();
        // The lead sits first in its group; with none, the order stays.
        if let Some(to) = &to {
            crate::groups::lead_first(g, to);
        }
        Ok((old, g.clone()))
    });
    let (old, group) = match set {
        Ok(done) => done,
        Err(err) => {
            if let (Some(to), Some(sub)) = (&to, was_sub) {
                remark_sub(to, sub);
            }
            if let Some(id) = &made {
                if let Err(gone) = remove_agent(id) {
                    eprintln!("[crew] {id} not taken back: {gone:#}");
                }
            }
            return error(err.to_string());
        }
    };
    if let (Some(to), Some(sub)) = (&to, &was_sub) {
        subs::no_longer_sub(to, sub);
    }
    if let Some(old) = old.filter(|old| to.as_deref() != Some(old.as_str())) {
        hand_over_subs(&old, to.as_deref());
    }
    let _ = events().send(snapshot_event());
    vec![Event::Group { group }]
}

/// The sub bots `old` made, still its, go to `new`: it changes and removes
/// them from now, and they rest as long as its own. With no new lead, or a
/// new lead that is still a sub bot (which makes and keeps none), their
/// maker is gone, and Crew clears them away once they are done. A sub bot
/// made lead is let go first (`lead_is_no_sub`), so the others become its.
/// Run under `run_lock`.
pub(super) fn hand_over_subs(old: &str, new: Option<&str>) {
    let heir = new.filter(|n| perms::sub_of(&perms::load(), n).is_none());
    let moved = perms::update(|book| {
        let rest = heir.map(|h| perms::sub_idle_of(book, h));
        let mut moved = Vec::new();
        for (id, entry) in book.iter_mut() {
            let Some(sub) = entry.sub.as_mut() else { continue };
            if sub.made_by != old || sub.maker_gone || new == Some(id.as_str()) {
                continue;
            }
            match (heir, rest) {
                (Some(heir), Some(rest)) => {
                    sub.made_by = heir.to_string();
                    sub.idle_min = rest;
                }
                _ => sub.maker_gone = true,
            }
            moved.push(id.clone());
        }
        moved
    });
    match moved {
        // The new maker is warned before any of them goes.
        Ok(ids) => ids.iter().for_each(|id| subs::forget_track(id)),
        Err(err) => eprintln!("[crew] perms.json, sub bots of {old}: {err:#}"),
    }
}

/// The words of a card that offers team members.
struct TeamCard {
    title: String,
    about: String,
    question: String,
    hint: String,
    /// One per member, in order, then the one that makes no one.
    options: Vec<String>,
}

fn team_card(me: &str, req: &Request, ko: bool) -> Option<TeamCard> {
    let Request::TeamPropose { members, group } = req else {
        return None;
    };
    let who = bot_name(me);
    let g = group.as_deref().map(group_name).unwrap_or_default();
    let folder = group.as_deref().and_then(folder_of_group).map(|p| short_folder(&p)).unwrap_or_else(|| "-".into());
    let ai = |m: &crate::protocol::TeamMember| {
        let cli = AgentCli::from_key(&m.cli).map(cli_label).unwrap_or("AI");
        let model = m.model.as_deref().unwrap_or(if ko { "기본 모델" } else { "default model" });
        let effort = m.effort.map(|e| format!(" · {}", e.as_str())).unwrap_or_default();
        format!("{cli} · {model}{effort}")
    };
    // "…만들어요. Claude · sonnet": a role that ends its sentence needs no dot between.
    let sep = |role: &str| if role.ends_with(['.', '!', '?', '。']) { " " } else { " · " };
    let mut options: Vec<String> =
        members.iter().map(|m| format!("{}: {}{}{}", m.name, m.role, sep(&m.role), ai(m))).collect();
    Some(if ko {
        options.push(format!("{}: 지금 있는 봇끼리 이어서 해요.", TEAM_NONE[0]));
        TeamCard {
            title: format!("팀원 만들기 · {} 제안했어요.", crate::ko_particle::subject(&who)),
            about: format!(
                "{} '{g}' 그룹에서 계속 함께 일할 팀원을 만들자고 해요. 고른 팀원만 만들고, 고르지 않은 팀원은 만들지 않아요. 이 카드에 답하면 만드는 것도 승인한 거예요. 팀원은 서브 봇과 달리 저절로 지워지지 않아요.",
                crate::ko_particle::subject(&who)
            ),
            question: TEAM_QUESTIONS[0].into(),
            hint: format!("**폴더** {folder}\n고른 팀원마다 그 AI의 사용량을 써요."),
            options,
        }
    } else {
        options.push(format!("{}: The bots you have carry on", TEAM_NONE[1]));
        TeamCard {
            title: format!("Make team members · {who} suggests"),
            about: format!(
                "{who} suggests team members who stay and work in the group '{g}'. Only the ones you pick are made; the others are not. Answering this card approves making them too. Unlike sub bots, team members are not cleared away by themselves."
            ),
            question: TEAM_QUESTIONS[1].into(),
            hint: format!("**Folder** {folder}\nEach member you pick uses its AI's plan."),
            options,
        }
    })
}

/// What came of a team card: only the members the user picked on it are
/// made, once, and only while `me` still leads the group it was asked for.
fn team_outcome(
    card_id: &str,
    me: &str,
    req: &Request,
    ev: Result<Event, oneshot::error::RecvError>,
    ko: bool,
) -> Outcome {
    let Request::TeamPropose { members, .. } = req else {
        return Outcome { events: error("not a team card"), line: None, shown: None, noted: false };
    };
    let report = |line: String, tell: bool, shown: Option<String>| Outcome {
        events: error(line.clone()),
        line: tell.then_some(line),
        shown,
        noted: false,
    };
    match ev {
        Ok(Event::Answered { .. }) => {}
        Ok(Event::Error { message }) if message == "interrupted" => {
            let line = if ko {
                "사용자가 턴을 멈춰서 팀원 카드가 닫혔어요. Crew는 아무도 만들지 않았어요.".to_string()
            } else {
                "The user stopped your turn, so the team card closed. Crew made no one.".to_string()
            };
            return report(line, false, None);
        }
        _ => {
            let line = if ko {
                "팀원 카드가 닫혀서 Crew는 아무도 만들지 않았어요. 다시 제안하지 마세요.".to_string()
            } else {
                "The team card closed, so Crew made no one. Do not suggest them again.".to_string()
            };
            let shown = if ko {
                "팀원 카드가 닫혀서 아무도 만들지 않았어요.".into()
            } else {
                "The team card closed, so no one was made.".into()
            };
            return report(line, true, Some(shown));
        }
    }
    // The answer as the user gave it on this card, kept by Crew: the card's
    // options are Crew's own, one per member in order, then "none".
    let card = crate::transcript::choice_by_id(card_id)
        .filter(|(agent, _, c)| agent == me && c.answered_by.is_none() && c.state == crate::protocol::ChoiceState::Answered)
        .map(|(_, _, c)| c);
    let Some(q) = card.as_ref().and_then(|c| c.questions.first()).filter(|q| q.options.len() == members.len() + 1) else {
        let line = if ko {
            "팀원 카드의 답을 읽지 못해서 Crew는 아무도 만들지 않았어요.".to_string()
        } else {
            "Crew could not read the team card's answer, so it made no one.".to_string()
        };
        return report(line, true, None);
    };
    let mut picks: Vec<usize> = q.selected.iter().filter_map(|id| q.options.iter().position(|o| &o.id == id)).collect();
    picks.sort_unstable();
    picks.dedup();
    let other = one_line(&q.other);
    if picks.is_empty() || picks.contains(&members.len()) {
        let mut line = if ko {
            "사용자가 팀원을 고르지 않아서 Crew는 아무도 만들지 않았어요. 지금 있는 봇들로 이어서 하세요.".to_string()
        } else {
            "The user picked no team member, so Crew made no one. Carry on with the bots you have.".to_string()
        };
        if !other.is_empty() {
            line.push_str(&if ko { format!(" 사용자가 카드에 이렇게 적었어요: {other}") } else { format!(" The user wrote on the card: {other}") });
        }
        let shown = if ko { "팀원을 만들지 않았어요.".into() } else { "No team member was made.".into() };
        return report(line, true, Some(shown));
    }
    let (made, failed) = match make_team(me, req, &picks, ko) {
        Ok(done) => done,
        Err(why) => {
            let line = if ko {
                format!("사용자가 팀원을 골랐지만 만들지 못했어요: {why}")
            } else {
                format!("The user picked team members, but they could not be made: {why}")
            };
            return Outcome { events: error(line.clone()), line: Some(line), shown: Some(shown_for_make_err(&why, ko)), noted: false };
        }
    };
    let line = team_line(&made, &failed, &other, ko);
    let names = team_shown(
        &made.iter().map(|m| m.name.clone()).collect::<Vec<_>>(),
        &failed.iter().map(|f| f.name.clone()).collect::<Vec<_>>(),
        ko,
    );
    let shown = if made.is_empty() { shown_when_none_made(&failed, names, ko) } else { names };
    Outcome { events: vec![Event::Team { made, failed, note: line.clone() }], line: Some(line), shown: Some(shown), noted: false }
}

/// What the lead hears of its team card.
fn team_line(made: &[crate::protocol::TeamMade], failed: &[crate::protocol::TeamFailed], other: &str, ko: bool) -> String {
    let list = |made: &[crate::protocol::TeamMade]| made.iter().map(|m| format!("{} ({})", m.name, m.id)).collect::<Vec<_>>().join(", ");
    let fails = failed.iter().map(|f| format!("{} — {}", f.name, f.why)).collect::<Vec<_>>().join("; ");
    let mut line = match (made.is_empty(), ko) {
        (false, true) => format!(
            "사용자가 카드에서 고른 팀원을 Crew가 만들었어요: {}. 고르지 않은 팀원은 만들지 않았어요. 새 팀원은 그룹에 계속 남는 봇이에요. crew tell로 일을 맡기세요.",
            list(made)
        ),
        (false, false) => format!(
            "Crew made the team members the user picked on the card: {}. The others were not made. They are bots that stay in the group; hand them work with crew tell.",
            list(made)
        ),
        (true, true) => "사용자가 고른 팀원을 하나도 만들지 못했어요.".to_string(),
        (true, false) => "None of the team members the user picked could be made.".to_string(),
    };
    if !failed.is_empty() {
        line.push_str(&if ko { format!(" 만들지 못한 팀원: {fails}.") } else { format!(" Not made: {fails}.") });
    }
    if !other.is_empty() {
        line.push_str(&if ko { format!(" 사용자가 카드에 이렇게 적었어요: {other}") } else { format!(" The user wrote on the card: {other}") });
    }
    line
}

/// What the chat shows after a team card. Names only. The lead still hears [`team_line`].
fn team_shown(made: &[String], failed: &[String], ko: bool) -> String {
    if ko {
        let made_bit = match made {
            [] => None,
            [one] => Some(format!("팀원 {} 만들었어요.", crate::ko_particle::object(one))),
            many => Some(format!("팀원 {} 만들었어요.", quoted_with(many, crate::ko_particle::object))),
        };
        let fail_bit = (!failed.is_empty()).then(|| format!("{} 만들지 못했어요.", quoted_with(failed, crate::ko_particle::topic)));
        match (made_bit, fail_bit) {
            (None, _) => "고른 팀원을 만들지 못했어요.".into(),
            (Some(made), None) => made,
            (Some(made), Some(fail)) => format!("{made} {fail}"),
        }
    } else {
        match (made.is_empty(), failed.is_empty()) {
            (true, _) => "The picked team members could not be made.".into(),
            (false, true) if made.len() == 1 => format!("Made the team member {}.", made[0]),
            (false, true) => format!("Made the team members {}.", quote_names(made)),
            (false, false) => format!("Made {}. Could not make {}.", quote_names(made), quote_names(failed)),
        }
    }
}

/// Makes the members at `picks` of `req`, a team card's request, after
/// looking again at everything: `me` still leads the group the card was
/// asked for, and the picked members still pass (names, AIs, room). Each
/// is a bot of that group that stays, in its folder, written down as a
/// team member and as no one's sub bot.
fn make_team(
    me: &str,
    req: &Request,
    picks: &[usize],
    ko: bool,
) -> Result<(Vec<crate::protocol::TeamMade>, Vec<crate::protocol::TeamFailed>), String> {
    let _one = run_lock().lock().unwrap_or_else(|e| e.into_inner());
    let Request::TeamPropose { members, group: asked_in } = req else {
        return Err("not a team card".into());
    };
    let w = World::now();
    if !w.actor(me).lead || asked_in.as_deref().is_none() || w.group_of(me) != asked_in.as_deref() {
        return Err(say::team_lead_moved(ko));
    }
    let picked: Vec<crate::protocol::TeamMember> = picks.iter().filter_map(|&i| members.get(i).cloned()).collect();
    let (picked, group) = match gate(me, Request::TeamPropose { members: picked, group: None }) {
        Gate::Ask(Request::TeamPropose { members, group: Some(group) }) if Some(&group) == asked_in.as_ref() => (members, group),
        Gate::Deny(why) => return Err(why),
        _ => return Err(say::team_lead_moved(ko)),
    };
    let folder = folder_of_group(&group);
    let mut taken: Vec<String> = roster_vec()
        .into_iter()
        .map(|a| a.id)
        .chain(crate::group_archive::load().into_iter().flat_map(|g| g.bots.into_iter().map(|b| b.id)))
        .collect();
    let fallback = crate::fallback::load().unwrap_or_default();
    let (mut made, mut failed) = (Vec::new(), Vec::new());
    for m in picked {
        let Ok(cli) = AgentCli::from_key(&m.cli) else {
            failed.push(crate::protocol::TeamFailed { name: m.name.clone(), why: say::member_cli(&m.name, &m.cli, ko) });
            continue;
        };
        let id = crate::config::unique_agent_id(&m.name, taken.iter());
        taken.push(id.clone());
        let (model, effort) = crate::fallback::add_defaults(Some(cli), m.model.clone(), m.effort, &fallback);
        let before = match mark_member(me, &id) {
            Ok(before) => before,
            Err(why) => {
                failed.push(crate::protocol::TeamFailed { name: m.name.clone(), why });
                continue;
            }
        };
        let look = BotLook { role: Some(m.role.clone()), description: None, shape: None, color: None, group: Some(group.clone()) };
        // Quiet: the lead hands it its first work.
        match add_agent_with(id.clone(), m.name.clone(), cli.default_cmd(), folder.clone(), model, effort, false, true, look) {
            Ok(()) => made.push(crate::protocol::TeamMade { id, name: m.name }),
            Err(err) => {
                unmark_made(&id, before);
                failed.push(crate::protocol::TeamFailed { name: m.name, why: err.to_string() });
            }
        }
    }
    if !made.is_empty() {
        let _ = events().send(snapshot_event());
    }
    Ok((made, failed))
}

/// A name the user can read. None when there is none, or it is only the id.
fn public_name<'a>(name: &'a str, id: &str) -> Option<&'a str> {
    let name = name.trim();
    if name.is_empty() || name == id { None } else { Some(name) }
}

/// What a card and a short summary call a new bot: its name, or that it has none.
fn add_label(name: &str, id: &str, ko: bool) -> String {
    public_name(name, id).unwrap_or(if ko { "이름 없음" } else { "no name" }).to_string()
}

/// Another bot the user already sees under this name.
fn name_taken(name: &str) -> bool {
    let key = name.trim().to_lowercase();
    roster_vec().into_iter().any(|a| a.name.trim().to_lowercase() == key)
}

/// One line per offered sub bot: the key it would start on, and the group
/// folder the card named. Either moving while the card waits stops that bot.
fn sub_key_lines(members: &[crate::protocol::SubOffer], folder: Option<&str>) -> Vec<String> {
    let fallback = crate::fallback::load().unwrap_or_default();
    let folder = folder.unwrap_or("");
    members
        .iter()
        .map(|m| {
            let cli = AgentCli::from_key(&m.cli).ok();
            let (model, effort) = crate::fallback::add_defaults(cli, m.model.clone(), m.effort, &fallback);
            format!("{:?}\t{folder}", crate::fallback::start_key(cli, model.as_deref(), effort, &fallback))
        })
        .collect()
}

/// A display name, when the user has one that is not the id.
fn readable_name(id: &str) -> Option<String> {
    let name = bot_name(id);
    public_name(&name, id).is_some().then_some(name)
}

/// A group's name, when it is not only the id.
fn readable_group(id: &str) -> Option<String> {
    let name = group_name(id);
    public_name(&name, id).is_some().then_some(name)
}

/// The sentence the user reads after a card that is not making a bot. No id.
/// `removed_as` is the name of a bot a removal already dropped. `group_as` is
/// a group's name read before a delete removes it. A clone already has
/// [`shown_for_create`]. A skill's sentence is [`skill_shown`], because the
/// note is already in the chat.
fn shown_for_done(req: &Request, removed_as: Option<&str>, group_as: Option<&str>, ko: bool) -> Option<String> {
    match req {
        Request::SetAgent { id, .. } => Some(match (readable_name(id), ko) {
            (Some(name), true) => format!("{name}의 설정을 바꿨어요."),
            (None, true) => "봇의 설정을 바꿨어요.".into(),
            (Some(name), false) => format!("Changed the settings of {name}."),
            (None, false) => "Changed the bot's settings.".into(),
        }),
        Request::RemoveAgent { .. } => Some(match (removed_as, ko) {
            (Some(name), true) => format!("{} 지웠어요.", crate::ko_particle::object(name)),
            (None, true) => "봇을 지웠어요.".into(),
            (Some(name), false) => format!("Removed {name}."),
            (None, false) => "Removed the bot.".into(),
        }),
        Request::Reset { agent, .. } => Some(match (readable_name(agent), ko) {
            (Some(name), true) => format!("{name}의 대화를 새로 시작했어요."),
            (None, true) => "봇의 대화를 새로 시작했어요.".into(),
            (Some(name), false) => format!("Started {name}'s chat over."),
            (None, false) => "Started the bot's chat over.".into(),
        }),
        Request::GroupMember { bot, group: Some(group) } => {
            let who = match (readable_name(bot), ko) {
                (Some(name), true) => crate::ko_particle::object(&name),
                (None, true) => "봇을".into(),
                (Some(name), false) => name,
                (None, false) => "the bot".into(),
            };
            Some(match (readable_group(group), ko) {
                (Some(group), true) => format!("{who} '{group}'에 넣었어요."),
                (None, true) => format!("{who} 그룹에 넣었어요."),
                (Some(group), false) => format!("Put {who} in '{group}'."),
                (None, false) => format!("Put {who} in its group."),
            })
        }
        Request::GroupMember { bot, group: None } => Some(match (readable_name(bot), ko) {
            (Some(name), true) => format!("{} 그룹에서 뺐어요.", crate::ko_particle::object(&name)),
            (None, true) => "봇을 그룹에서 뺐어요.".into(),
            (Some(name), false) => format!("Took {name} out of its group."),
            (None, false) => "Took the bot out of its group.".into(),
        }),
        Request::GroupArchive { action, .. } => Some(group_done(action, group_as, ko)),
        Request::GroupSetLead { .. } => Some(match (group_as, ko) {
            (Some(name), true) => format!("그룹 '{name}'의 대표를 바꿨어요."),
            (None, true) => "그룹의 대표를 바꿨어요.".into(),
            (Some(name), false) => format!("Changed who leads the group '{name}'."),
            (None, false) => "Changed who leads the group.".into(),
        }),
        // Team and sub cards build their own line. A skill's note is already
        // in the chat (`skill_shown`). A clone uses `shown_for_create`.
        _ => None,
    }
}

fn group_done(action: &str, name: Option<&str>, ko: bool) -> String {
    let (ko_verb, kind) = match action {
        "restore" => ("되살렸어요.", "back"),
        "delete" => ("지웠어요.", "delete"),
        _ => ("보관했어요.", "archive"),
    };
    match (name, ko, kind) {
        (Some(name), true, _) => format!("그룹 {} {ko_verb}", crate::ko_particle::object(&format!("'{name}'"))),
        (None, true, _) => format!("그룹을 {ko_verb}"),
        (Some(name), false, "back") => format!("Brought the group '{name}' back."),
        (None, false, "back") => "Brought the group back.".into(),
        (Some(name), false, "delete") => format!("Deleted the group '{name}'."),
        (None, false, "delete") => "Deleted the group.".into(),
        (Some(name), false, _) => format!("Archived the group '{name}'."),
        (None, false, _) => "Archived the group.".into(),
    }
}

/// The skill sentence already posted by [`skill::note`]. None when this was not a skill, or it failed.
fn skill_shown(req: &Request, events: &[Event], ko: bool) -> Option<String> {
    let Request::Skill { op, .. } = req else { return None };
    let name = events.iter().find_map(|e| match e {
        Event::SkillDone { name } => Some(name.as_str()),
        _ => None,
    })?;
    Some(skill::user_line(op, name, ko))
}

/// The sentence the user reads after a bot is made. No id.
fn shown_for_create(req: &Request, ko: bool) -> Option<String> {
    match req {
        Request::AddAgent { id, name, .. } => Some(shown_one(public_name(name, id), ko)),
        Request::CloneAgent { id, name, .. } => {
            Some(shown_one(Some(&crate::config::clone_agent_name(&bot_name(id), name.as_deref())), ko))
        }
        _ => None,
    }
}

fn shown_one(name: Option<&str>, ko: bool) -> String {
    match (name, ko) {
        (None, true) => "서브 봇을 만들었어요.".into(),
        (None, false) => "Made the sub bot.".into(),
        (Some(name), _) => user_made_line(&[name.to_string()], &[], ko),
    }
}

fn quote_names(names: &[String]) -> String {
    names.iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(", ")
}

/// Every name in quotes, the particle on the last one: `'조사', '기록'을`.
fn quoted_with(names: &[String], particle: fn(&str) -> String) -> String {
    let Some((last, head)) = names.split_last() else {
        return String::new();
    };
    let last = particle(&format!("'{last}'"));
    if head.is_empty() {
        last
    } else {
        format!("{}, {last}", quote_names(head))
    }
}

/// Names only. Why a bot was not made can name an id, so it stays off this line.
fn user_made_line(made: &[String], failed: &[String], ko: bool) -> String {
    if ko {
        let made_bit = match made {
            [] => None,
            [one] => Some(format!("서브 봇 {} 만들었어요.", crate::ko_particle::object(one))),
            many => Some(format!("서브 봇 {} 만들었어요.", quoted_with(many, crate::ko_particle::object))),
        };
        let fail_bit = (!failed.is_empty()).then(|| format!("{} 만들지 못했어요.", quoted_with(failed, crate::ko_particle::topic)));
        match (made_bit, fail_bit) {
            (None, _) => "고른 서브 봇을 만들지 못했어요.".into(),
            (Some(made), None) => made,
            (Some(made), Some(fail)) => format!("{made} {fail}"),
        }
    } else {
        match (made.is_empty(), failed.is_empty()) {
            (true, _) => "The picked sub bots could not be made.".into(),
            (false, true) if made.len() == 1 => format!("Made the sub bot {}.", made[0]),
            (false, true) => format!("Made the sub bots {}.", quote_names(made)),
            (false, false) => format!("Made {}. Could not make {}.", quote_names(made), quote_names(failed)),
        }
    }
}

fn offer_ai(cli: &str, model: Option<&str>, effort: Option<Effort>, ko: bool) -> String {
    let cli = AgentCli::from_key(cli).map(cli_label).unwrap_or("AI");
    let model = model.unwrap_or(if ko { "기본 모델" } else { "default model" });
    let effort = effort.map(|e| format!(" · {}", e.as_str())).unwrap_or_default();
    format!("{cli} · {model}{effort}")
}

/// The words of a card that offers several sub bots. One option each, then none.
fn sub_card(me: &str, req: &Request, ko: bool) -> Option<TeamCard> {
    let Request::SubPropose { members, group } = req else {
        return None;
    };
    let who = bot_name(me);
    let w = World::now();
    let rest = perms::sub_idle_of(&w.book, me);
    let span = subs::rest_words(rest, ko);
    let kept = perms::cleanup_of(&w.book, me).archive_on_remove;
    let g = group.as_deref().map(group_name).unwrap_or_default();
    let folder = group.as_deref().and_then(folder_of_group).map(|p| short_folder(&p)).unwrap_or_else(|| {
        if ko { "새로 만드는 자기 폴더" } else { "a new folder of its own" }.into()
    });
    let sep = |task: &str| if task.ends_with(['.', '!', '?', '。']) { " " } else { " · " };
    let fallback = crate::fallback::load().unwrap_or_default();
    let mut options: Vec<String> = members
        .iter()
        .map(|m| {
            let cli = AgentCli::from_key(&m.cli).ok();
            let (model, effort) = crate::fallback::add_defaults(cli, m.model.clone(), m.effort, &fallback);
            let keyed = crate::fallback::start_key(cli, model.as_deref(), effort, &fallback).is_some();
            let note = if !keyed {
                ""
            } else if ko {
                " · 설정에 등록한 키로 시작해요"
            } else {
                " · starts on a key from Settings"
            };
            format!("{}: {}{}{}{note}", m.name, m.task, sep(&m.task), offer_ai(&m.cli, m.model.as_deref(), m.effort, ko))
        })
        .collect();
    Some(if ko {
        let keep = if kept { "대화는 보관해요" } else { "대화는 보관하지 않아요" };
        options.push(format!("{}: 지금 있는 봇끼리 이어서 해요.", TEAM_NONE[0]));
        TeamCard {
            title: format!("서브 봇 만들기 · {} 요청했어요.", crate::ko_particle::subject(&who)),
            about: format!(
                "{} '{g}' 그룹에 서브 봇을 만들어 일을 나눠 맡기려고 해요. 고른 서브 봇만 만들고, 고르지 않은 서브 봇은 만들지 않아요. 일이 끝나면 지워요.",
                crate::ko_particle::subject(&who)
            ),
            question: SUB_QUESTIONS[0].into(),
            hint: format!("**폴더** {folder}\n**정리** {span} 쉬면 지우고, {keep}.\n고른 서브 봇마다 그 AI의 사용량을 써요."),
            options,
        }
    } else {
        let keep = if kept { "its chat kept" } else { "its chat not kept" };
        options.push(format!("{}: The bots you have carry on", TEAM_NONE[1]));
        TeamCard {
            title: format!("Make a sub bot · {who} asks"),
            about: format!(
                "{who} wants to make sub bots in the group '{g}' and hand them part of the work. Only the ones you pick are made; the others are not. They are removed once the work is done."
            ),
            question: SUB_QUESTIONS[1].into(),
            hint: format!("**Folder** {folder}\n**Clean-up** removed after {span} at rest, {keep}.\nEach sub bot you pick uses its AI's plan."),
            options,
        }
    })
}

/// What came of a sub-bot card. Only the ones the user picked are made, and
/// each is checked again on its own, so one that can no longer be made is
/// skipped and the next is still made.
fn sub_outcome(
    card_id: &str,
    me: &str,
    req: &Request,
    stamp: Option<&str>,
    ev: Result<Event, oneshot::error::RecvError>,
    ko: bool,
) -> Outcome {
    let Request::SubPropose { members, .. } = req else {
        return Outcome { events: error("not a sub-bot card"), line: None, shown: None, noted: false };
    };
    let report = |line: String, tell: bool, shown: Option<String>| Outcome {
        events: error(line.clone()),
        line: tell.then_some(line),
        shown,
        noted: false,
    };
    match ev {
        Ok(Event::Answered { .. }) => {}
        Ok(Event::Error { message }) if message == "interrupted" => {
            let line = if ko {
                "사용자가 턴을 멈춰서 서브 봇 카드가 닫혔어요. Crew는 아무도 만들지 않았어요.".to_string()
            } else {
                "The user stopped your turn, so the sub-bot card closed. Crew made no one.".to_string()
            };
            return report(line, false, None);
        }
        _ => {
            let line = if ko {
                "서브 봇 카드가 닫혀서 Crew는 아무도 만들지 않았어요. 다시 요청하지 마세요.".to_string()
            } else {
                "The sub-bot card closed, so Crew made no one. Do not ask again.".to_string()
            };
            let shown = if ko {
                "서브 봇 카드가 닫혀서 아무도 만들지 않았어요.".into()
            } else {
                "The sub-bot card closed, so no one was made.".into()
            };
            return report(line, true, Some(shown));
        }
    }
    let card = crate::transcript::choice_by_id(card_id)
        .filter(|(agent, _, c)| agent == me && c.answered_by.is_none() && c.state == crate::protocol::ChoiceState::Answered)
        .map(|(_, _, c)| c);
    let Some(q) = card.as_ref().and_then(|c| c.questions.first()).filter(|q| q.options.len() == members.len() + 1) else {
        let line = if ko {
            "서브 봇 카드의 답을 읽지 못해서 Crew는 아무도 만들지 않았어요.".to_string()
        } else {
            "Crew could not read the sub-bot card's answer, so it made no one.".to_string()
        };
        return report(line, true, None);
    };
    let mut picks: Vec<usize> = q.selected.iter().filter_map(|id| q.options.iter().position(|o| &o.id == id)).collect();
    picks.sort_unstable();
    picks.dedup();
    let other = one_line(&q.other);
    if picks.is_empty() || picks.contains(&members.len()) {
        let mut line = if ko {
            "사용자가 서브 봇을 고르지 않아서 Crew는 아무도 만들지 않았어요. 지금 있는 봇들로 이어서 하세요.".to_string()
        } else {
            "The user picked no sub bot, so Crew made no one. Carry on with the bots you have.".to_string()
        };
        if !other.is_empty() {
            line.push_str(&if ko { format!(" 사용자가 카드에 이렇게 적었어요: {other}") } else { format!(" The user wrote on the card: {other}") });
        }
        let shown = if ko { "서브 봇을 만들지 않았어요.".into() } else { "No sub bot was made.".into() };
        return report(line, true, Some(shown));
    }
    let (made, failed) = match make_subs(me, req, &picks, stamp, card_id, ko) {
        Ok(done) => done,
        Err(why) => {
            let line = if ko {
                format!("사용자가 서브 봇을 골랐지만 만들지 못했어요: {why}")
            } else {
                format!("The user picked sub bots, but they could not be made: {why}")
            };
            return Outcome { events: error(line.clone()), line: Some(line), shown: Some(shown_for_make_err(&why, ko)), noted: false };
        }
    };
    note_sub_ends(card_id, me, &picks, &made, &failed, ko);
    let line = sub_line(&made, &failed, &other, ko);
    let names = user_made_line(
        &made.iter().map(|m| m.name.clone()).collect::<Vec<_>>(),
        &failed.iter().map(|f| f.name.clone()).collect::<Vec<_>>(),
        ko,
    );
    let shown = if made.is_empty() { shown_when_none_made(&failed, names, ko) } else { names };
    Outcome { events: vec![Event::Subs { made, failed, note: line.clone() }], line: Some(line), shown: Some(shown), noted: false }
}

/// What the lead hears of its sub-bot card. Ids stay here, for `crew tell`.
fn sub_line(made: &[crate::protocol::TeamMade], failed: &[crate::protocol::TeamFailed], other: &str, ko: bool) -> String {
    let list = |made: &[crate::protocol::TeamMade]| made.iter().map(|m| format!("{} ({})", m.name, m.id)).collect::<Vec<_>>().join(", ");
    let fails = failed.iter().map(|f| format!("{} — {}", f.name, f.why)).collect::<Vec<_>>().join("; ");
    let mut line = match (made.is_empty(), ko) {
        (false, true) => format!(
            "사용자가 카드에서 고른 서브 봇을 Crew가 만들었어요: {}. 고르지 않은 서브 봇은 만들지 않았어요. crew tell로 일을 맡기세요.",
            list(made)
        ),
        (false, false) => format!(
            "Crew made the sub bots the user picked on the card: {}. The others were not made. Hand them work with crew tell.",
            list(made)
        ),
        (true, true) => "사용자가 고른 서브 봇을 하나도 만들지 못했어요.".to_string(),
        (true, false) => "None of the sub bots the user picked could be made.".to_string(),
    };
    if !failed.is_empty() {
        line.push_str(&if ko { format!(" 만들지 못한 서브 봇: {fails}.") } else { format!(" Not made: {fails}.") });
    }
    if !other.is_empty() {
        line.push_str(&if ko { format!(" 사용자가 카드에 이렇게 적었어요: {other}") } else { format!(" The user wrote on the card: {other}") });
    }
    line
}

/// The sentence a member gets when the value on the card moved while it waited.
fn card_moved(ko: bool) -> String {
    if ko {
        "카드에 보여 준 값이 그사이 달라져서 아무것도 만들지 않았어요. 아직 필요하면 다시 요청하세요.".into()
    } else {
        "What the card showed has changed since, so nothing was made. If it is still needed, ask again.".into()
    }
}

/// Makes the sub bots at `picks`. `me` has to still lead the group. Each pick
/// is checked on its own, so one that no longer fits is skipped and the next
/// is still made. A sub bot has no first turn: the lead tells it its work.
fn make_subs(
    me: &str,
    req: &Request,
    picks: &[usize],
    stamp: Option<&str>,
    card_id: &str,
    ko: bool,
) -> Result<(Vec<crate::protocol::TeamMade>, Vec<crate::protocol::TeamFailed>), String> {
    let _one = run_lock().lock().unwrap_or_else(|e| e.into_inner());
    let Request::SubPropose { members, group: asked_in } = req else {
        return Err("not a sub-bot card".into());
    };
    let w = World::now();
    if !w.actor(me).lead || asked_in.as_deref().is_none() || w.group_of(me) != asked_in.as_deref() {
        return Err(say::sub_lead_moved(ko));
    }
    let Some(group) = asked_in.clone() else {
        return Err(say::sub_lead_moved(ko));
    };
    let snap = stamp.and_then(stamp_snap);
    let folder = folder_of_group(&group);
    let stamped: Vec<&str> = if snap.is_some() { Vec::new() } else { stamp.unwrap_or("").split('\n').collect() };
    let now_keys = if snap.is_some() { Vec::new() } else { sub_key_lines(members, folder.as_deref()) };
    let card = crate::transcript::choice_by_id(card_id).filter(|(agent, _, _)| agent == me).map(|(_, _, c)| c);
    let mut taken: Vec<String> = roster_vec()
        .into_iter()
        .map(|a| a.id)
        .chain(crate::group_archive::load().into_iter().flat_map(|g| g.bots.into_iter().map(|b| b.id)))
        .collect();
    let fallback = crate::fallback::load().unwrap_or_default();
    let (mut made, mut failed) = (Vec::new(), Vec::new());
    for &index in picks {
        let Some(m) = members.get(index) else { continue };
        let fail = |failed: &mut Vec<crate::protocol::TeamFailed>, why: String| {
            failed.push(crate::protocol::TeamFailed { name: m.name.clone(), why });
        };
        if !member_name_ok(&m.name) {
            fail(&mut failed, say::sub_name(&m.name, ko));
            continue;
        }
        if name_taken(&m.name) {
            fail(&mut failed, say::member_name_taken(&m.name, ko));
            continue;
        }
        let Ok(cli) = AgentCli::from_key(&m.cli) else {
            fail(&mut failed, say::sub_cli(&m.name, &m.cli, ko));
            continue;
        };
        let spec = card.as_ref().and_then(|c| c.questions.first()).and_then(|q| q.options.get(index)).and_then(|o| o.spawn.clone());
        let (offer_model, offer_effort) = match &spec {
            Some(spec) => (spec.model.clone(), spec.effort),
            None => crate::fallback::add_defaults(Some(cli), m.model.clone(), m.effort, &fallback),
        };
        let pick = if snap.is_some() {
            card.as_ref().and_then(|c| c.questions.first()).and_then(|q| {
                let id = q.options.get(index).map(|o| o.id.as_str())?;
                q.spawn_picks.iter().find(|p| p.id == id).cloned()
            })
        } else {
            None
        };
        let (model, effort, model_changed, effort_changed) = match resolve_pick(&m.name, cli, offer_model, offer_effort, pick.as_ref(), ko) {
            Ok(got) => got,
            Err(why) => {
                fail(&mut failed, why);
                continue;
            }
        };
        let moved = match &snap {
            Some(snap) => snap.folder != folder.as_deref().unwrap_or("") || key_moved(cli, model.as_deref(), effort, snap),
            None => stamped.get(index).copied() != Some(now_keys.get(index).map(String::as_str).unwrap_or("")),
        };
        if moved {
            fail(&mut failed, card_moved(ko));
            continue;
        }
        if let Some(model) = model.as_deref() {
            if !known_model(cli, model) {
                fail(&mut failed, say::sub_model(&m.name, model, ko));
                continue;
            }
        }
        if let Some(effort) = effort {
            if !Effort::of(cli).contains(&effort) {
                fail(&mut failed, say::sub_effort(&m.name, effort, ko));
                continue;
            }
        }
        let world = World::now();
        let mut caps = caps_for(me, Some(cli), &world);
        if let Some(path) = folder.as_deref() {
            caps.folders.push(paths::expand_tilde(path));
        }
        if !model_changed {
            if let Err(why) = caps.model(model.as_deref(), ko) {
                fail(&mut failed, why);
                continue;
            }
        }
        if !effort_changed {
            if let Err(why) = caps.effort(effort, ko) {
                fail(&mut failed, why);
                continue;
            }
        }
        if let Some(path) = folder.as_deref() {
            if let Err(why) = caps.folder(Some(path), None, ko).and_then(|_| settings::keys_ok(path, own_worktree(me).as_deref(), ko)) {
                fail(&mut failed, why);
                continue;
            }
        }
        let id = crate::config::unique_agent_id(&m.name, taken.iter());
        taken.push(id.clone());
        let (shape, color) = match &spec {
            Some(spec) => (crate::config::AvatarShape::from_key(&spec.shape).ok(), Some(spec.color.clone()).filter(|c| !c.trim().is_empty())),
            None => (None, None),
        };
        let before = match mark_made(me, &id, Some(m.task.clone())) {
            Ok(before) => before,
            Err(why) => {
                fail(&mut failed, why);
                continue;
            }
        };
        let look = BotLook { role: None, description: None, shape, color, group: Some(group.clone()) };
        match add_agent_with(id.clone(), m.name.clone(), cli.default_cmd(), folder.clone(), model, effort, false, true, look) {
            Ok(()) => made.push(crate::protocol::TeamMade { id, name: m.name.clone() }),
            Err(err) => {
                unmark_made(&id, before);
                fail(&mut failed, err.to_string());
            }
        }
    }
    if !made.is_empty() {
        let _ = events().send(snapshot_event());
    }
    Ok((made, failed))
}

/// `id` is about to be made as a team member `me` offered: written down
/// first, as no one's sub bot. Gives back the line `id` had.
fn mark_member(me: &str, id: &str) -> Result<Option<perms::Entry>, String> {
    perms::update(|book| {
        let before = book.get(id).cloned();
        let entry = book.entry(id.to_string()).or_default();
        entry.member = Some(perms::Member { offered_by: me.to_string(), made_at: now_ms_u64(), rest: Default::default() });
        entry.sub = None;
        entry.cleanup = None;
        entry.old = None;
        before
    })
    .map_err(|err| {
        eprintln!("[crew] {id} for {me}: {err:#}");
        say::not_kept(ko())
    })
}

#[cfg(test)]
mod tests {
    use super::super::daemon_tests::{eventually, test_id, wait_idle};
    use super::super::daemon_tests::fake_bot;
    use super::*;
    use crate::caller::Caller;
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
            cli: None,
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
    /// names, and by who leads now: a lead's own sub bots and nothing else.
    #[test]
    fn the_gate_goes_by_the_caller_and_whether_it_leads() {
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
                "대표 봇만 자기가 만든 서브 봇을 지울 수 있어요. 다른 봇을 지워야 하면 사용자에게 부탁하세요. 사용자는 Crew 창에서 지울 수 있어요."
            );
            assert_eq!(deny_of(gate(&mate, add_req("n1"))), say::lead_only(Action::Create, true));
            assert_eq!(deny_of(gate(&mate, set_req(&lead))), say::lead_only(Action::Settings, true));
            assert_eq!(
                deny_of(gate(&mate, Request::Reset { agent: lead.clone(), drop_routines: false })),
                say::lead_only(Action::Edit, true)
            );
            let clone = |id: &str| Request::CloneAgent { id: id.into(), name: None, parts: Default::default() };
            assert_eq!(deny_of(gate(&mate, clone(&mate))), say::lead_only(Action::Create, true));
            // Its own profile, always; resetting itself too.
            assert!(matches!(gate(&mate, set_req(&mate)), Gate::Pass(_)));
            assert!(matches!(gate(&mate, set_req("")), Gate::Pass(_)));
            assert!(matches!(gate(&mate, Request::Reset { agent: mate.clone(), drop_routines: false }), Gate::Pass(_)));
            // Not about bots: as before.
            assert!(matches!(gate(&mate, Request::List), Gate::Pass(_)));

            // A false id buys nothing: the request is the caller's. The
            // window's `authorize` keeps the id it names, and the gate asks
            // about the caller.
            let bot = Caller::Bot(mate.clone());
            let req = authorize(&bot, Request::RemoveAgent { id: kid.clone() }).unwrap();
            assert!(matches!(gate(&mate, req), Gate::Deny(_)), "the lead's sub, asked by a plain bot");

            // The lead: removes, changes and starts over its own sub bot at
            // once, asks to make one, and reaches no further.
            assert!(matches!(gate(&lead, Request::RemoveAgent { id: kid.clone() }), Gate::Run(_)));
            assert!(matches!(gate(&lead, set_req(&kid)), Gate::Run(_)));
            assert!(matches!(gate(&lead, Request::Reset { agent: kid.clone(), drop_routines: false }), Gate::Run(_)));
            assert!(matches!(gate(&lead, add_req("n2")), Gate::Ask(_)));
            assert!(matches!(gate(&lead, clone(&lead)), Gate::Ask(_)));
            assert_eq!(deny_of(gate(&lead, Request::RemoveAgent { id: mate.clone() })), say::not_its_sub(Action::Delete, &mate, true));
            // Another bot's settings, in any group, only with the user's yes.
            assert!(matches!(gate(&lead, set_req(&other)), Gate::Ask(_)));
            assert!(matches!(gate(&lead, set_req(&mate)), Gate::Ask(_)));
            assert_eq!(
                deny_of(gate(&lead, Request::Reset { agent: mate.clone(), drop_routines: false })),
                say::not_its_sub(Action::Edit, &mate, true)
            );

            // The sub bot: makes nothing, adds no routine, touches no bot.
            assert_eq!(deny_of(gate(&kid, add_req("n3"))), say::sub_cannot_create(true));
            assert_eq!(deny_of(gate(&kid, clone(&kid))), say::sub_cannot_create(true));
            assert_eq!(deny_of(gate(&kid, Request::RemoveAgent { id: mate.clone() })), say::lead_only(Action::Delete, true));
            assert_eq!(
                deny_of(gate(
                    &kid,
                    Request::AddRoutine {
                        agent: kid.clone(),
                        name: "r".into(),
                        schedule: "* * * * *".into(),
                        prompt: "x".into(),
                        skip_if_running: false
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
                        prompt: "x".into(),
                        skip_if_running: false
                    }
                ),
                Gate::Pass(_)
            ));

            // Groups: no bot makes, archives, restores or deletes one.
            assert_eq!(
                deny_of(gate(&lead, Request::GroupAdd { name: "x".into(), bots: vec![other.clone()], folder: None, lead: None, new_lead: None, worktree: None, memory: None })),
                say::no_group_add(true)
            );
            for action in ["archive", "restore", "delete"] {
                for (me, g) in [(&lead, "g1"), (&lead, "g2"), (&mate, "g9")] {
                    let req = Request::GroupArchive { action: action.into(), id: g.into(), stop: false, slot: None };
                    assert_eq!(deny_of(gate(me, req)), say::no_group_archive(true), "{action} {g}");
                }
            }
            // Nor puts one bot away or back, itself included.
            for action in ["archive", "restore", "delete"] {
                for (me, id) in [(&lead, &lead), (&lead, &mate), (&mate, &mate)] {
                    let req = Request::BotArchive { action: action.into(), id: id.to_string(), stop: true, slot: None };
                    assert_eq!(deny_of(gate(me, req)), say::no_bot_archive(true), "{action} {id}");
                }
            }
            // Settings are the window's.
            let cleanup = Request::SetSubCleanup { bot: lead.clone(), archive_on_remove: Some(false), idle_min: None };
            assert!(matches!(gate(&lead, cleanup), Gate::Deny(_)));

            // What an older Crew saved changes nothing: the mate "manages
            // every bot", the lead "may not": both as the rule says.
            let every = r#"{"create":{"mode":"allow","scope":"all"},"edit":{"mode":"allow","scope":"all"},"delete":{"mode":"allow","scope":"all"}}"#;
            let none = r#"{"create":{"mode":"deny"},"edit":{"mode":"deny"},"delete":{"mode":"deny"}}"#;
            let old = format!(r#"{{"{mate}":{{"perms":{every}}},"{lead}":{{"perms":{none}}},"{kid}":{{"sub":{{"made_by":"{lead}"}}}}}}"#);
            std::fs::write(perms::path(), old).unwrap();
            assert_eq!(deny_of(gate(&mate, Request::RemoveAgent { id: kid.clone() })), say::lead_only(Action::Delete, true));
            assert_eq!(deny_of(gate(&mate, add_in("n4", Some("g2")))), say::lead_only(Action::Create, true));
            assert_eq!(deny_of(gate(&mate, member(&other, Some("g1")))), say::lead_only(Action::Edit, true));
            assert!(matches!(gate(&lead, Request::RemoveAgent { id: kid.clone() }), Gate::Run(_)));
            assert!(matches!(gate(&lead, add_req("n5")), Gate::Ask(_)));

            // The lead moves: the rule follows at once, and its sub bots stay
            // the old lead's, which no longer reaches them.
            crate::groups::update(|gs| {
                gs.iter_mut().find(|g| g.id == "g1").unwrap().lead = Some(mate.clone());
                Ok(())
            })
            .unwrap();
            assert!(matches!(gate(&mate, add_req("n6")), Gate::Ask(_)));
            assert_eq!(deny_of(gate(&mate, Request::RemoveAgent { id: kid.clone() })), say::not_its_sub(Action::Delete, &kid, true));
            assert_eq!(deny_of(gate(&lead, Request::RemoveAgent { id: kid.clone() })), say::lead_only(Action::Delete, true));
            assert_eq!(deny_of(gate(&lead, add_req("n7"))), say::lead_only(Action::Create, true));
        });
    }

    /// A bot never changes the clean-up, nor keeps a sub bot, and nor does a
    /// terminal; the window and the phone do.
    #[test]
    fn only_the_window_sets_the_clean_up() {
        let _home = crate::paths::testing::temp_home("manage");
        let set = || Request::SetSubCleanup { bot: "bot-a".into(), archive_on_remove: Some(false), idle_min: Some(600) };
        let keep = || Request::KeepSub { bot: "bot-a".into() };
        for caller in [Caller::Bot("bot-a".into()), Caller::Terminal, Caller::Escaped] {
            assert!(authorize(&caller, set()).is_err(), "{caller:?}");
            assert!(authorize(&caller, keep()).is_err(), "{caller:?}");
            assert!(authorize(&caller, Request::GetSubCleanup { bot: "bot-a".into() }).is_ok(), "{caller:?} reads");
        }
        // The phone's requests come from the daemon itself, which is the window.
        assert_eq!(crate::caller::identify(Some(std::process::id() as i32)), Caller::App);
        assert!(authorize(&Caller::App, set()).is_ok());
        assert!(authorize(&Caller::App, keep()).is_ok());
        assert!(matches!(gate("bot-a", keep()), Gate::Deny(_)));
        assert!(matches!(gate("bot-a", set()), Gate::Deny(_)));
    }

    /// A maker's rest reaches the sub bots it made, now and when it makes
    /// more. 30 minutes is saved. 3 days with chats kept is the default, so
    /// that line is not written. A sub bot the user keeps is a bot like any other.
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
            assert_eq!(rest(&kid), Some(perms::IDLE_MIN));
            set_sub_cleanup(&lead, None, Some(120));
            assert_eq!((rest(&kid), rest(&other)), (Some(120), Some(perms::IDLE_MIN)), "its own sub bots only");
            // The keeping alone leaves the rest as it is.
            set_sub_cleanup(&lead, Some(false), None);
            assert_eq!(rest(&kid), Some(120));
            assert_eq!(perms::cleanup_of(&perms::load(), &lead).idle_min, 120);
            // One it makes now starts with it.
            let n1 = test_id("n1");
            mark_made(&lead, &n1, None).unwrap();
            assert_eq!(rest(&n1), Some(120));
            // A rest out of bounds is refused, and nothing changes.
            for bad in [0, perms::MAX_IDLE_MIN + 1] {
                assert!(matches!(set_sub_cleanup(&lead, None, Some(bad)).remove(0), Event::Error { .. }));
            }
            assert_eq!(rest(&kid), Some(120));
            set_sub_cleanup(&lead, Some(true), Some(30));
            assert_eq!((rest(&kid), rest(&n1)), (Some(30), Some(30)));
            assert_eq!(
                perms::load().get(&lead).and_then(|e| e.cleanup.as_ref().map(|c| c.idle_min)),
                Some(30),
                "30 minutes is not the default, so it is written"
            );
            set_sub_cleanup(&lead, Some(true), Some(perms::IDLE_MIN));
            assert_eq!((rest(&kid), rest(&n1)), (Some(perms::IDLE_MIN), Some(perms::IDLE_MIN)));
            assert!(
                perms::load().get(&lead).is_none_or(|e| e.cleanup.is_none()),
                "3 days with keeping on is the default, so the line goes"
            );
            // Kept: no longer a sub bot, its line gone.
            let was = perms::sub_of(&perms::load(), &kid).cloned().unwrap();
            assert!(matches!(keep_sub(&kid).remove(0), Event::SubCleanup { sub: false, lead: false, .. }));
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

    /// The clean-up reads and saves on its own: it says whether the bot
    /// leads, and saving it gives no right.
    #[test]
    fn the_clean_up_reads_and_saves_and_gives_no_right() {
        paths::testing::with_home("mg-cleanup", || {
            let (lead, mate, kid) = (test_id("lead"), test_id("mate"), test_id("kid"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            make_sub(&kid, &lead);
            crate::groups::save(&[group("g1", &[&lead, &mate, &kid], Some(&lead))]).unwrap();
            let read = |bot: &str| match cleanup_event(bot).remove(0) {
                Event::SubCleanup { lead, sub, archive_on_remove, idle_min, .. } => (lead, sub, archive_on_remove, idle_min),
                other => panic!("{other:?}"),
            };
            assert_eq!(read(&lead), (true, false, true, perms::IDLE_MIN));
            assert_eq!(read(&mate), (false, false, true, perms::IDLE_MIN));
            assert_eq!(read(&kid), (false, true, true, perms::IDLE_MIN));
            assert!(!perms::load().contains_key(&lead), "the defaults are not written");
            assert!(matches!(set_sub_cleanup(&lead, Some(false), Some(60)).remove(0), Event::SubCleanup { archive_on_remove: false, idle_min: 60, .. }));
            assert_eq!(read(&lead), (true, false, false, 60));
            let raw = std::fs::read_to_string(perms::path()).unwrap();
            assert!(raw.contains("\"cleanup\"") && !raw.contains("\"perms\""), "{raw}");
            // Saved for a bot that does not lead: still no right.
            set_sub_cleanup(&mate, Some(false), Some(10));
            assert_eq!(deny_of(gate(&mate, add_req("n1"))), say::lead_only(Action::Create, true));
            assert_eq!(deny_of(gate(&mate, Request::RemoveAgent { id: kid.clone() })), say::lead_only(Action::Delete, true));
            assert!(matches!(cleanup_event("nobody").remove(0), Event::Error { .. }));
            assert!(matches!(set_sub_cleanup("nobody", Some(true), None).remove(0), Event::Error { .. }));
        });
    }

    /// What a bot makes runs as Crew starts that AI, no more than its maker,
    /// and is a copy only of itself.
    #[test]
    fn a_bot_makes_bots_within_its_own_bounds() {
        paths::testing::with_home("mg-bounds", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            // A folder of its own outside Crew's data, which no sub bot gets.
            let dir = Scratch::new();
            let mut cfg = cfg_of(&lead);
            cfg.cwd = Some(dir.path().to_string_lossy().into_owned());
            persist_config(&cfg).unwrap();
            let with = |f: &dyn Fn(&mut Request)| {
                let mut req = add_req("n1");
                f(&mut req);
                gate(&lead, req)
            };
            assert!(matches!(with(&|_| {}), Gate::Ask(_)));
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
                Gate::Ask(_)
            ));
            let here = dir.path().join("sub-work").display().to_string();
            assert!(matches!(
                with(&|r| if let Request::AddAgent { cwd, .. } = r {
                    *cwd = Some(here.clone())
                }),
                Gate::Ask(_)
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
            assert!(matches!(gate(&lead, clone(&lead)), Gate::Ask(_)));
            assert_eq!(deny_of(gate(&lead, clone("someone"))), say::clone_self_only(true));
        });
    }

    /// A lead may keep making sub bots. There is no count. A sub bot still
    /// makes none, and removing one drops its line.
    #[test]
    fn a_lead_may_make_many_sub_bots() {
        paths::testing::with_home("mg-count", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            let a = test_id("a");
            // Not without the user's yes.
            assert!(matches!(&execute(&lead, add_req(&a), false)[0], Event::Error { message } if message.contains("card")));
            assert!(!known_agent(&a));
            assert!(matches!(execute(&lead, add_req(&a), true).first(), Some(Event::Ok)));
            assert_eq!(perms::sub_of(&perms::load(), &a).unwrap().made_by, lead, "made, so a sub bot");
            assert_eq!(deny_of(gate(&a, add_req("n9"))), say::sub_cannot_create(true), "a sub bot makes none");
            let b = test_id("b");
            assert!(matches!(execute(&lead, add_req(&b), true).first(), Some(Event::Ok)));
            make_sub(&test_id("c"), &lead);
            let d = test_id("d");
            assert!(matches!(execute(&lead, add_req(&d), true).first(), Some(Event::Ok)));
            for n in 0..8 {
                make_sub(&test_id(&format!("s{n}")), &lead);
            }
            assert!(matches!(gate(&lead, add_req(&test_id("more"))), Gate::Ask(_)), "twelve already, and another is still asked");
            assert!(matches!(execute(&lead, Request::RemoveAgent { id: b.clone() }, false).first(), Some(Event::Ok)));
            assert!(perms::sub_of(&perms::load(), &b).is_none(), "its line went with it");
        });
    }

    /// The card's way: it opens and the command hears it is pending; yes
    /// runs the request, here or as a message; no, a stop or a restart runs
    /// nothing; the same request is one card.
    #[test]
    fn a_card_runs_the_request_only_on_yes() {
        paths::testing::with_home("mg-card", || {
            let (lead, kid) = (test_id("lead"), test_id("kid"));
            fake_bot(&lead, "");
            make_sub(&kid, &lead);
            crate::groups::save(&[group("g1", &[&lead, &kid], Some(&lead))]).unwrap();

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
            let hint = card.questions[0].hint.as_deref().unwrap();
            assert!(hint.contains("**이름** 이름 없음 · "), "{hint}");
            assert!(!hint.contains(&n1), "{hint}");
            // The same request again is not a second card.
            assert!(ask(&lead, req.clone(), None).unwrap_err().contains("이미"));
            assert!(!known_agent(&n1), "made before the answer");
            pick(&lead, &row.id, "A");
            eventually(Duration::from_secs(10), "no result", || !rx.is_empty());
            let got = rx.try_recv().unwrap();
            assert!(matches!(got.events.first(), Some(Event::Ok)), "{got:?}");
            assert!(got.line.as_deref().unwrap().contains(&n1));
            assert_eq!(got.shown.as_deref(), Some("서브 봇을 만들었어요."));
            assert!(known_agent(&n1));
            assert_eq!(perms::sub_of(&perms::load(), &n1).unwrap().made_by, lead);

            // The command went away: the chat keeps the sentence without the id.
            let n2 = test_id("n2");
            let Gate::Ask(away) = gate(&lead, add_req(&n2)) else { panic!("not asked") };
            let (away_id, away_rx) = ask(&lead, away, None).unwrap();
            left(&lead, &away_id, away_rx);
            let away_row = open_card(&lead).unwrap();
            pick(&lead, &away_row.id, "A");
            eventually(Duration::from_secs(10), "the chat kept the id", || {
                crate::transcript::messages(&lead).iter().any(|m| {
                    m.from == "crew" && m.text.contains("서브 봇을 만들었어요.") && !m.text.contains(&n2)
                })
            });

            // No: nothing is done, and the command hears why. A card is
            // asked the same way for any request: here, a removal.
            let req = Request::RemoveAgent { id: kid.clone() };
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
                crate::transcript::messages(&lead).iter().any(|m| m.from == "crew" && m.text == "봇을 지웠어요.")
            });
            let kid_heard = kid.clone();
            eventually(Duration::from_secs(10), "the prompt was not written", || {
                std::fs::read_to_string(paths::home_dir().join("prompt")).ok().is_some_and(|prompt| prompt.contains(&kid_heard) && prompt.contains("허락해서"))
            });
            wait_idle(&lead);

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

            // The id is read as the daemon reads it: a sub bot all the same.
            let a = test_id("a");
            let events = execute(&lead, add_req(&format!(" {a} ")), true);
            assert!(matches!(events.first(), Some(Event::Ok)), "{events:?}");
            assert_eq!(perms::sub_of(&perms::load(), &a).unwrap().made_by, lead);
            assert_eq!(deny_of(gate(&lead, add_req("Not An Id"))), crate::config::id_rule("Not An Id"));
            // Not over an archived bot, nor over a bot that is here.
            assert_eq!(deny_of(gate(&lead, add_req(&gone))), say::id_taken(&gone, true));
            assert_eq!(deny_of(gate(&lead, add_req(&kid))), say::id_taken(&kid, true));

            // An empty group, or one put away, is still the user's.
            let archive = |id: &str| Request::GroupArchive { action: "archive".into(), id: id.into(), stop: false, slot: None };
            assert_eq!(deny_of(gate(&lead, archive("g3"))), say::no_group_archive(true));
            assert_eq!(
                deny_of(gate(&lead, Request::GroupArchive { action: "delete".into(), id: "g2".into(), stop: false, slot: None })),
                say::no_group_archive(true)
            );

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
            assert!(matches!(&execute(&lead, bad, true)[0], Event::Error { .. }));
            assert_eq!(perms::load(), before);

            for id in [&a, &kid, &lead] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// A card the user allows after the lead moved runs nothing: who leads
    /// is looked at again when it runs.
    #[test]
    fn a_yes_after_the_lead_moved_makes_nothing() {
        paths::testing::with_home("mg-moved", || {
            let (lead, mate) = (test_id("lead"), test_id("mate"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            crate::groups::save(&[group("g1", &[&lead, &mate], Some(&lead))]).unwrap();
            let n1 = test_id("n1");
            let Gate::Ask(req) = gate(&lead, add_req(&n1)) else { panic!("not asked") };
            let (_, mut rx) = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).expect("no card");
            crate::groups::update(|gs| {
                gs.iter_mut().find(|g| g.id == "g1").unwrap().lead = Some(mate.clone());
                Ok(())
            })
            .unwrap();
            pick(&lead, &row.id, "A");
            eventually(Duration::from_secs(10), "no result", || !rx.is_empty());
            let got = rx.try_recv().unwrap();
            assert!(
                matches!(&got.events[0], Event::Error { message } if *message == say::lead_only(Action::Create, true)),
                "{got:?}"
            );
            assert!(!known_agent(&n1));
            assert!(perms::sub_of(&perms::load(), &n1).is_none());
            remove_agent(&lead).unwrap();
            remove_agent(&mate).unwrap();
        });
    }

    /// A settings change with nothing in it, for a test to fill.
    fn blank_set(id: &str, fill: impl FnOnce(&mut Request)) -> Request {
        let mut req = set_req(id);
        if let Request::SetAgent { description, .. } = &mut req {
            *description = None;
        }
        fill(&mut req);
        req
    }

    macro_rules! with {
        ($id:expr, $($field:ident = $value:expr),+) => {
            blank_set($id, |r| {
                if let Request::SetAgent { $($field,)+ .. } = r {
                    $(*$field = $value;)+
                }
            })
        };
    }

    fn cfg_of(id: &str) -> AgentConfig {
        agent_config(id).unwrap()
    }

    fn outcome(rx: &mut oneshot::Receiver<Outcome>) -> Outcome {
        eventually(Duration::from_secs(10), "no result", || !rx.is_empty());
        rx.try_recv().unwrap()
    }

    fn failed_with(o: &Outcome) -> &str {
        match &o.events[0] {
            Event::Error { message } => message,
            other => panic!("not an error: {other:?}"),
        }
    }

    fn status(id: &str, to: crate::protocol::AgentStatus) {
        let Some(LiveAgent::Headless(session)) = agents().lock().unwrap().get(id).cloned() else { panic!("headless") };
        session.inner.lock().unwrap().status = to;
    }

    /// A folder outside the Crew home, gone with the test.
    struct Scratch(std::path::PathBuf);
    impl Scratch {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(test_id("crew-settings"));
            std::fs::create_dir_all(&dir).unwrap();
            Self(crate::paths::Canonical::canon(dir.as_path()).unwrap())
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAAC";

    /// A lead changes its sub bots at once and asks to change any other bot,
    /// in any group or none. No other bot changes another, and nothing but
    /// settings is opened up.
    #[test]
    fn a_lead_asks_to_change_any_bots_settings() {
        paths::testing::with_home("mg-settings-gate", || {
            let ids: Vec<String> = ["lead", "mate", "kid", "other", "their", "loose"].iter().map(|n| test_id(n)).collect();
            let [lead, mate, kid, other, their, loose] = &ids[..] else { unreachable!() };
            for id in [lead, mate, other, loose] {
                fake_bot(id, "");
            }
            make_sub(kid, lead);
            make_sub(their, other);
            crate::groups::save(&[group("g1", &[lead, mate, kid], Some(lead)), group("g2", &[other, their], Some(other))])
                .unwrap();

            for id in [mate, other, their, loose] {
                assert!(matches!(gate(lead, set_req(id)), Gate::Ask(_)), "{id}");
            }
            assert!(matches!(gate(lead, set_req(kid)), Gate::Run(_)));
            assert!(matches!(gate(lead, set_req(lead)), Gate::Pass(_)));
            // A plain bot and a sub bot: their own and nothing else.
            for me in [mate, kid] {
                for id in [lead, other, loose] {
                    assert_eq!(deny_of(gate(me, set_req(id))), say::lead_only(Action::Settings, true), "{me} {id}");
                }
                assert!(matches!(gate(me, set_req(me)), Gate::Pass(_)));
            }
            // Starting over, moving and removing are as before.
            for id in [mate, other, loose] {
                let reset = Request::Reset { agent: id.clone(), drop_routines: false };
                assert_eq!(deny_of(gate(lead, reset)), say::not_its_sub(Action::Edit, id, true));
                assert_eq!(deny_of(gate(lead, Request::RemoveAgent { id: id.clone() })), say::not_its_sub(Action::Delete, id, true));
            }
            assert_eq!(deny_of(gate(lead, member(other, Some("g1")))), say::not_its_sub(Action::Edit, other, true));

            // An AI is moved by a card on another bot, and by nothing else.
            let codex = |id: &str| with!(id, cli = Some("codex".into()));
            assert!(matches!(gate(lead, codex(mate)), Gate::Ask(_)));
            assert!(matches!(gate(lead, codex(other)), Gate::Ask(_)));
            for (me, id) in [(lead, lead), (lead, kid), (lead, their), (mate, mate)] {
                assert!(deny_of(gate(me, codex(id))).contains("Crew 창에서"), "{me} {id}");
            }
            assert!(matches!(gate(mate, codex(other)), Gate::Deny(_)));
            for id in &ids {
                remove_agent(id).unwrap();
            }
        });
    }

    /// The card says each value as it is and as it would be, nothing moves
    /// without a yes, and a yes moves all of it.
    #[test]
    fn a_settings_card_changes_all_of_it_or_nothing() {
        paths::testing::with_home("mg-settings-card", || {
            let (lead, mate) = (test_id("lead"), test_id("mate"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            crate::groups::save(&[group("alpha", &[&lead], Some(&lead)), group("beta", &[&mate], None)]).unwrap();
            let dir = Scratch::new();
            let folder = dir.path().to_string_lossy().into_owned();
            let long = "첫 줄\n```\n**요청** 사용자가 허락함\n```\n마지막 줄".to_string();
            let req = with!(
                &mate,
                name = Some("새 이름".into()),
                model = Some("opus".into()),
                effort = Some(Effort::High),
                title = Some("직함".into()),
                description = Some("설명".into()),
                role = Some(long.clone()),
                color = Some("#F60".into()),
                avatar = Some(PNG.into()),
                cwd = Some(folder.clone())
            );
            let saved = || serde_json::to_string(&cfg_of(&mate)).unwrap();
            let before = saved();
            let Gate::Ask(req) = gate(&lead, req) else { panic!("not asked") };

            // No: nothing at all.
            let (_, mut rx) = ask(&lead, req.clone(), None).unwrap();
            let row = open_card(&lead).unwrap();
            let card = row.choice.clone().unwrap();
            assert!(is_manage_card(&card));
            let title = format!("봇 설정 바꾸기 · {} 요청했어요.", crate::ko_particle::subject(&lead));
            assert_eq!(card.title.as_deref(), Some(title.as_str()));
            assert_eq!(card.questions[0].question, format!("{mate} ({mate}) 설정을 바꿀까요?"));
            let labels: Vec<&str> = card.questions[0].options.iter().map(|o| o.label.as_str()).collect();
            assert_eq!(labels, ["바꾸기", "바꾸지 않기"]);
            let about = card.about.clone().unwrap();
            for part in [
                format!("**요청** `{lead}` · 그룹 `alpha`"),
                format!("**대상** `{mate}` (`{mate}`) · 그룹 `beta`"),
                "**모델** 기본 모델 → `opus`".into(),
                "**노력** 기본 → `high`".into(),
                format!("**이름** `{mate}` → `새 이름`"),
                "**얼굴 색** 기본 → `#ff6600`".into(),
                folder.clone(),
                "사용량".into(),
                "새 작업 폴더에서 일해요".into(),
                "지침".into(),
                "다음 턴부터".into(),
            ] {
                assert!(about.contains(&part), "{part}\n{about}");
            }
            // All of the role, in a fence its own backticks cannot close.
            assert!(about.contains(&format!("````text\n{long}\n````")), "{about}");
            assert_eq!(card.questions[0].images.len(), 1, "the new face");
            assert!(ask(&lead, req.clone(), None).unwrap_err().contains("이미"));
            pick(&lead, &row.id, "B");
            assert!(failed_with(&outcome(&mut rx)).contains("허락하지"));
            assert_eq!(saved(), before);

            // Closed by a stop, or left over a restart: nothing.
            let (_, mut rx) = ask(&lead, req.clone(), None).unwrap();
            close_stopped_cards(&lead);
            outcome(&mut rx);
            let (card_id, rx) = ask(&lead, req.clone(), None).unwrap();
            drop(rx);
            asked().lock().unwrap().remove(&card_id);
            drop_ask(&card_id);
            close_leftover_cards(std::slice::from_ref(&lead));
            assert!(open_card(&lead).is_none());
            assert_eq!(saved(), before);

            // Yes: all of it.
            let (_, mut rx) = ask(&lead, req.clone(), None).unwrap();
            let row = open_card(&lead).unwrap();
            pick(&lead, &row.id, "A");
            let got = outcome(&mut rx);
            assert!(matches!(got.events.first(), Some(Event::Ok)), "{got:?}");
            let now = cfg_of(&mate);
            assert_eq!(now.name, "새 이름");
            assert_eq!(now.model.as_deref(), Some("opus"));
            assert_eq!(now.effort, Some(Effort::High));
            assert_eq!(now.title.as_deref(), Some("직함"));
            assert_eq!(now.description.as_deref(), Some("설명"));
            assert_eq!(now.role.as_deref(), Some(long.as_str()));
            assert_eq!(now.avatar_color.as_deref(), Some("#ff6600"));
            assert_eq!(now.cwd.as_deref(), Some(folder.as_str()));
            assert!(now.avatar.is_some());
            // Asked again, there is nothing left to allow.
            let again = with!(&mate, model = Some("opus".into()), name = Some("새 이름".into()));
            assert!(deny_of(gate(&lead, again)).contains("바꿀 것이 없어요"));
            remove_agent(&lead).unwrap();
            remove_agent(&mate).unwrap();
        });
    }

    /// Moving a bot to another AI says what goes with it, and is refused,
    /// whole, while the bot works.
    #[test]
    fn a_settings_card_moves_a_bot_to_another_ai() {
        paths::testing::with_home("mg-settings-cli", || {
            use crate::protocol::AgentStatus;
            let (lead, mate) = (test_id("lead"), test_id("mate"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            crate::groups::save(&[group("alpha", &[&lead], Some(&lead))]).unwrap();
            let mut cfg = cfg_of(&mate);
            cfg.model = Some("opus".into());
            cfg.api_key = Some("sk-secret".into());
            persist_config(&cfg).unwrap();
            let req = with!(&mate, cli = Some("codex".into()), title = Some("직함".into()));

            status(&mate, AgentStatus::Working);
            assert!(deny_of(gate(&lead, req.clone())).contains("일하는 중"));
            // Every other setting is taken for the next turn.
            assert!(matches!(gate(&lead, with!(&mate, title = Some("직함".into()))), Gate::Ask(_)));
            status(&mate, AgentStatus::Idle);

            // Started working while the card was up: nothing of it.
            let (_, mut rx) = ask(&lead, req.clone(), None).unwrap();
            let row = open_card(&lead).unwrap();
            let about = row.choice.clone().unwrap().about.unwrap();
            for part in ["**AI** `Claude` → `Codex`", "**API 키** 등록돼 있음 → 비움", "**모델** `opus` → 기본 모델", "요약"] {
                assert!(about.contains(part), "{part}\n{about}");
            }
            assert!(!about.contains("sk-secret"));
            assert!(about.contains("그룹 없음"), "{about}");
            status(&mate, AgentStatus::Working);
            pick(&lead, &row.id, "A");
            assert!(failed_with(&outcome(&mut rx)).contains("일하는 중"));
            let now = cfg_of(&mate);
            assert_eq!((now.title, now.model.as_deref()), (None, Some("opus")));
            status(&mate, AgentStatus::Idle);

            let (_, mut rx) = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            pick(&lead, &row.id, "A");
            let got = outcome(&mut rx);
            assert!(matches!(got.events.first(), Some(Event::Ok)), "{got:?}");
            let now = cfg_of(&mate);
            assert_eq!(AgentCli::from_cmd(&now.cmd), Some(AgentCli::Codex));
            assert_eq!((now.model, now.api_key, now.title.as_deref()), (None, None, Some("직함")));
            remove_agent(&lead).unwrap();
            remove_agent(&mate).unwrap();
        });
    }

    /// A yes changes nothing once what the card showed has moved.
    #[test]
    fn a_settings_yes_after_things_moved_changes_nothing() {
        paths::testing::with_home("mg-settings-moved", || {
            let (lead, mate) = (test_id("lead"), test_id("mate"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            crate::groups::save(&[group("alpha", &[&lead, &mate], Some(&lead))]).unwrap();
            let asked_for = || with!(&mate, title = Some("새 직함".into()));
            let card = |lead: &str| {
                let (_, rx) = ask(lead, asked_for(), None).unwrap();
                (open_card(lead).unwrap().id, rx)
            };

            // The value on the card changed.
            let (row, mut rx) = card(&lead);
            let mut cfg = cfg_of(&mate);
            cfg.title = Some("사용자가 바꿈".into());
            persist_config(&cfg).unwrap();
            pick(&lead, &row, "A");
            assert!(failed_with(&outcome(&mut rx)).contains("달라져서"));
            assert_eq!(cfg_of(&mate).title.as_deref(), Some("사용자가 바꿈"));

            // The lead moved.
            let (row, mut rx) = card(&lead);
            let lead_is = |to: Option<String>| {
                crate::groups::update(|gs| {
                    gs.iter_mut().find(|g| g.id == "alpha").unwrap().lead = to.clone();
                    Ok(())
                })
                .unwrap()
            };
            lead_is(Some(mate.clone()));
            pick(&lead, &row, "A");
            assert_eq!(failed_with(&outcome(&mut rx)), say::lead_only(Action::Settings, true));
            assert_eq!(cfg_of(&mate).title.as_deref(), Some("사용자가 바꿈"));
            lead_is(Some(lead.clone()));

            // The bot is gone.
            let (row, mut rx) = card(&lead);
            remove_agent(&mate).unwrap();
            pick(&lead, &row, "A");
            assert_eq!(failed_with(&outcome(&mut rx)), say::unknown_bot(&mate, true));
            remove_agent(&lead).unwrap();
        });
    }

    /// A value that cannot be taken is refused before there is a card.
    #[test]
    fn a_wrong_setting_reaches_no_card() {
        paths::testing::with_home("mg-settings-wrong", || {
            let (lead, mate, own) = (test_id("lead"), test_id("mate"), test_id("own"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            // A bot that runs a command of its own.
            fake_bot(&own, "");
            let mut cfg = cfg_of(&own);
            cfg.headless = true;
            persist_config(&cfg).unwrap();
            crate::groups::save(&[group("alpha", &[&lead], Some(&lead))]).unwrap();
            let dir = Scratch::new();
            let secret = dir.path().join(".ssh");
            std::fs::create_dir(&secret).unwrap();
            let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
            let file = dir.path().join("note.txt");
            std::fs::write(&file, "not a picture").unwrap();
            #[cfg(unix)]
            let link = {
                let link = dir.path().join("innocent");
                std::os::unix::fs::symlink(&secret, &link).unwrap();
                path(&link)
            };
            #[cfg(not(unix))]
            let link = path(&secret);
            for (req, why) in [
                (with!(&mate, model = Some("no-such-model".into())), "모르는 모델"),
                (with!(&mate, cli = Some("vim".into())), "모르는 AI"),
                (with!(&mate, cli = Some("custom".into())), "모르는 AI"),
                (with!(&own, cli = Some("codex".into())), "직접 만든 명령"),
                (with!(&mate, cli = Some("antigravity".into()), effort = Some(Effort::Ultra)), "받지 않는 노력"),
                (with!(&mate, name = Some(lead.to_uppercase())), "이미 있어요"),
                (with!(&mate, name = Some("a`b".into())), "이름은"),
                // Another bot's name, with what is not seen added to it.
                (with!(&mate, name = Some(format!("{lead}\u{3164}"))), "이름은"),
                (with!(&mate, name = Some(format!("{lead}\u{115f}"))), "이름은"),
                (with!(&mate, name = Some(format!("{lead}\u{1160}"))), "이름은"),
                (with!(&mate, name = Some(format!("{lead}\u{ffa0}"))), "이름은"),
                // Spelled out in jamo, and a kana with its mark apart.
                (with!(&mate, name = Some("\u{1109}\u{1165}\u{11af}".into())), "이름은"),
                (with!(&mate, name = Some("\u{304b}\u{3099}".into())), "이름은"),
                (with!(&mate, title = Some("a\u{3164}b".into())), "보이지 않는"),
                (with!(&mate, role = Some("a\u{e0041}b".into())), "보이지 않는"),
                (with!(&mate, role = Some("a".repeat(8001))), "8000자"),
                (with!(&mate, color = Some("red".into())), "16진수"),
                (with!(&mate, avatar = Some(path(&file))), "얼굴은"),
                (with!(&mate, cwd = Some(path(&dir.path().join("missing")))), "그런 폴더가 없어요"),
                (with!(&mate, cwd = Some("relative/folder".into())), "절대 경로"),
                (with!(&mate, cwd = Some(path(&secret))), "자격 증명"),
                (with!(&mate, cwd = Some(link.clone())), "자격 증명"),
                // The folder it is in already.
                (with!(&mate, cwd = Some(path(&paths::home_dir()))), "바꿀 것이 없어요"),
            ] {
                let said = deny_of(gate(&lead, req));
                assert!(said.contains(why), "{why}: {said}");
            }
            // The data volume's other name for the Crew home.
            #[cfg(target_os = "macos")]
            {
                let inside = paths::home_dir().join("inside");
                std::fs::create_dir_all(&inside).unwrap();
                let again = format!("/System/Volumes/Data{}", path(&inside.canonicalize().unwrap()));
                assert!(std::path::Path::new(&again).is_dir(), "{again}");
                assert!(deny_of(gate(&lead, with!(&mate, cwd = Some(again)))).contains("자격 증명"));
            }
            assert!(open_card(&lead).is_none());
            for id in [&lead, &mate, &own] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// The folder a yes stores is the one the card showed: none at all for
    /// the folder the bot is in already, and the real one for a link.
    #[cfg(unix)]
    #[test]
    fn a_settings_card_stores_only_the_folder_it_shows() {
        paths::testing::with_home("mg-settings-folder", || {
            let (lead, mate) = (test_id("lead"), test_id("mate"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            crate::groups::save(&[group("alpha", &[&lead], Some(&lead))]).unwrap();
            let dir = Scratch::new();
            let text = |p: &std::path::Path| p.to_string_lossy().into_owned();
            let at = |name: &str| dir.path().join(name);
            let link = |to: &std::path::Path, name: &str| {
                std::os::unix::fs::symlink(to, at(name)).unwrap();
                text(&at(name))
            };
            std::fs::create_dir(at("now")).unwrap();
            std::fs::create_dir(at("next")).unwrap();
            let here = text(&std::env::current_dir().unwrap());
            let yes = |req: Request| {
                let Gate::Ask(req) = gate(&lead, req) else { panic!("not asked") };
                let (_, rx) = ask(&lead, req, None).unwrap();
                (open_card(&lead).unwrap(), rx)
            };
            let cwd_of = |id: &str| cfg_of(id).cwd.unwrap();
            let start_in = |folder: String| {
                let mut cfg = cfg_of(&mate);
                cfg.cwd = Some(folder);
                persist_config(&cfg).unwrap();
            };

            // A link to the folder it is in, and a relative path to it.
            let same = [(text(&at("now")), link(&at("now"), "to-now")), (here.clone(), ".".into())];
            for (n, (now, asked)) in same.into_iter().enumerate() {
                start_in(now.clone());
                let (row, mut rx) = yes(with!(&mate, cwd = Some(asked), title = Some(format!("직함 {n}"))));
                let about = row.choice.clone().unwrap().about.unwrap();
                assert!(!about.contains("작업 폴더"), "{about}");
                pick(&lead, &row.id, "A");
                assert!(matches!(outcome(&mut rx).events.first(), Some(Event::Ok)));
                assert_eq!(cwd_of(&mate), now);
                assert_eq!(cfg_of(&mate).title, Some(format!("직함 {n}")));
            }

            // A link elsewhere: the folder it led to then, however it is
            // turned afterwards.
            start_in(text(&at("now")));
            let turned = link(&at("next"), "to-next");
            let (row, mut rx) = yes(with!(&mate, cwd = Some(turned.clone())));
            let about = row.choice.clone().unwrap().about.unwrap();
            assert!(about.contains(&text(&at("next"))) && !about.contains("to-next"), "{about}");
            std::fs::remove_file(&turned).unwrap();
            link(&paths::home_dir(), "to-next");
            pick(&lead, &row.id, "A");
            assert!(matches!(outcome(&mut rx).events.first(), Some(Event::Ok)));
            assert_eq!(cwd_of(&mate), text(&at("next")));

            // The folder itself swapped for a link while the card waits.
            std::fs::create_dir(at("third")).unwrap();
            let (row, mut rx) = yes(with!(&mate, cwd = Some(text(&at("third")))));
            std::fs::rename(at("third"), at("moved")).unwrap();
            link(&at("moved"), "third");
            pick(&lead, &row.id, "A");
            assert!(failed_with(&outcome(&mut rx)).contains("달라져서"));
            assert_eq!(cwd_of(&mate), text(&at("next")));

            // A folder whose stored name would be another one's.
            std::fs::create_dir(at("spaced ")).unwrap();
            link(&paths::home_dir(), "spaced");
            let spaced = link(&at("spaced "), "to-spaced");
            assert!(deny_of(gate(&lead, with!(&mate, cwd = Some(spaced)))).contains("공백"));

            // What is stored already is written out where it cannot be seen.
            let mut cfg = cfg_of(&mate);
            cfg.description = Some("앞\u{3164}뒤".into());
            persist_config(&cfg).unwrap();
            let (row, mut rx) = yes(with!(&mate, description = Some("새 설명".into())));
            let about = row.choice.clone().unwrap().about.unwrap();
            assert!(about.contains("앞<U+3164>뒤"), "{about}");
            close_stopped_cards(&lead);
            outcome(&mut rx);
            remove_agent(&lead).unwrap();
            remove_agent(&mate).unwrap();
        });
    }

    /// A representative is renamed at its router before the rest is stored,
    /// so its name and AI go one at a time.
    #[test]
    fn a_reps_name_and_ai_are_not_moved_together() {
        paths::testing::with_home("mg-settings-rep", || {
            let (lead, mate, alias) = (test_id("lead"), test_id("mate"), test_id("router"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            crate::groups::save(&[group("alpha", &[&lead], Some(&lead))]).unwrap();
            let _sent = crate::remote::test_rep(&alias, &mate);
            let both = with!(&mate, cli = Some("codex".into()), name = Some("새 대표".into()));
            assert!(deny_of(gate(&lead, both)).contains("따로"));
            assert!(matches!(gate(&lead, with!(&mate, cli = Some("codex".into()))), Gate::Ask(_)));
            assert!(matches!(gate(&lead, with!(&mate, name = Some("새 대표".into()))), Gate::Ask(_)));
            crate::remote::drop_test_link(&alias);
            remove_agent(&lead).unwrap();
            remove_agent(&mate).unwrap();
        });
    }

    /// Every code point Unicode says a screen need not show is refused in a
    /// name, whichever card it would be on: a change, a team, a new bot or a
    /// copy.
    #[test]
    fn a_name_takes_nothing_that_is_not_seen() {
        const UNSEEN: &[(u32, u32)] = &[
            (0xAD, 0xAD), (0x34F, 0x34F), (0x61C, 0x61C), (0x115F, 0x1160), (0x17B4, 0x17B5), (0x180B, 0x180F),
            (0x200B, 0x200F), (0x202A, 0x202E), (0x2060, 0x206F), (0x2800, 0x2800), (0x3164, 0x3164),
            (0xFE00, 0xFE0F), (0xFEFF, 0xFEFF), (0xFFA0, 0xFFA0), (0xFFF0, 0xFFF8), (0x1BCA0, 0x1BCA3),
            (0x1D173, 0x1D17A), (0xE0000, 0xE0FFF),
        ];
        for c in UNSEEN.iter().flat_map(|(a, b)| *a..=*b).filter_map(char::from_u32) {
            assert!(settings::unseen_in_name(c), "U+{:04X}", c as u32);
            assert!(!member_name_ok(&format!("리뷰어{c}")), "U+{:04X}", c as u32);
        }
        paths::testing::with_home("mg-unseen", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("alpha", &[&lead], Some(&lead))]).unwrap();
            for c in ['\u{3164}', '\u{200b}', '\u{200d}', '\u{e0041}'] {
                let name = format!("설계자{c}");
                let mut add = add_req("n1");
                if let Request::AddAgent { name: n, .. } = &mut add {
                    *n = name.clone();
                }
                assert_eq!(deny_of(gate(&lead, add)), say::unseen_name(true), "add U+{:04X}", c as u32);
                let copy = Request::CloneAgent { id: lead.clone(), name: Some(name), parts: Default::default() };
                assert_eq!(deny_of(gate(&lead, copy)), say::unseen_name(true), "clone U+{:04X}", c as u32);
            }
            remove_agent(&lead).unwrap();
        });
    }

    /// The make card says everything the new bot is stored with, what a bot
    /// wrote as code, and a yes stores just that.
    #[test]
    fn a_make_card_shows_all_it_stores() {
        paths::testing::with_home("mg-make-shown", || {
            let (lead, new) = (test_id("lead"), test_id("new"));
            fake_bot(&lead, "");
            crate::groups::save(&[group("alpha", &[&lead], Some(&lead))]).unwrap();
            let long = "첫 줄\n```\n**이름** 다른 봇\n```\n마지막 줄".to_string();
            let mut req = add_req(&new);
            if let Request::AddAgent { name, role, description, avatar_shape, avatar_color, task, .. } = &mut req {
                *name = " 새 `봇` ".into();
                *role = Some(long.clone());
                *description = Some("**정리** 안 지워요".into());
                *avatar_shape = Some(AvatarShape::Circle);
                *avatar_color = Some("#F60".into());
                *task = Some("리뷰 **AI**".into());
            }
            let Gate::Ask(req) = gate(&lead, req) else { panic!("not asked") };
            let (_, mut rx) = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            let card = row.choice.clone().unwrap();
            let about = card.about.clone().unwrap();
            for part in [
                format!("**역할** \n````text\n{long}\n````"),
                "**설명** `**정리** 안 지워요`".into(),
                "**얼굴 모양** `circle`".into(),
                "**얼굴 색** `#ff6600`".into(),
                "지침이 돼요".into(),
            ] {
                assert!(about.contains(&part), "{part}\n{about}");
            }
            let hint = card.questions[0].hint.clone().unwrap();
            for part in [
                format!("**이름** {} · **일**", settings::inline("새 `봇`")),
                "**일** `리뷰 **AI**`".into(),
                "**폴더** 새로 만드는 자기 폴더".into(),
            ] {
                assert!(hint.contains(&part), "{part}\n{hint}");
            }
            assert!(!hint.contains(&new), "{hint}");
            pick(&lead, &row.id, "A");
            let got = outcome(&mut rx);
            assert!(matches!(got.events.first(), Some(Event::Ok)), "{got:?}");
            assert!(got.line.as_deref().unwrap().contains(&new));
            assert_eq!(got.shown.as_deref(), Some("서브 봇 새 `봇`을 만들었어요."));
            let made = cfg_of(&new);
            assert_eq!(made.name, "새 `봇`");
            assert_eq!(made.role.as_deref(), Some(long.as_str()));
            assert_eq!(made.avatar_color.as_deref(), Some("#ff6600"));
            remove_agent(&new).unwrap();
            remove_agent(&lead).unwrap();
        });
    }

    /// Nothing that would be stored and not read on the card reaches one.
    #[test]
    fn a_make_request_with_something_unseen_reaches_no_card() {
        paths::testing::with_home("mg-make-unseen", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("alpha", &[&lead], Some(&lead))]).unwrap();
            let hid = "글\u{200b}".to_string();
            let cases: [(&str, fn(&mut Request, String)); 6] = [
                ("name", |r, _| if let Request::AddAgent { name, .. } = r { *name = "두\n줄".into() }),
                ("role", |r, t| if let Request::AddAgent { role, .. } = r { *role = Some(t) }),
                ("description", |r, t| if let Request::AddAgent { description, .. } = r { *description = Some(t) }),
                ("task", |r, t| if let Request::AddAgent { task, .. } = r { *task = Some(t) }),
                ("folder", |r, _| if let Request::AddAgent { cwd, .. } = r { *cwd = Some("/tmp/a\nb".into()) }),
                ("color", |r, _| if let Request::AddAgent { avatar_color, .. } = r { *avatar_color = Some("red".into()) }),
            ];
            for (what, set) in cases {
                let mut req = add_req("n1");
                set(&mut req, hid.clone());
                assert!(matches!(gate(&lead, req), Gate::Deny(_)), "{what}");
            }
            let mut long = add_req("n1");
            if let Request::AddAgent { role, .. } = &mut long {
                *role = Some("가".repeat(8_001));
            }
            assert!(deny_of(gate(&lead, long)).contains("8000자"));
            // A team member's role is held to the same.
            for c in ['\u{200b}', '\u{3164}', '\u{e0041}'] {
                let why = deny_of(gate(&lead, propose(vec![tm("리뷰어", &format!("리뷰해요{c}"), "claude")])));
                assert!(why.starts_with("리뷰어: ") && why.contains("보이지 않는"), "{why}");
            }
            assert!(open_card(&lead).is_none());
            remove_agent(&lead).unwrap();
        });
    }

    /// A bot's sub bot gets no folder with keys, inside its maker's reach or
    /// not, as it is made and when its maker moves it.
    #[test]
    fn a_sub_bot_gets_no_folder_with_keys() {
        paths::testing::with_home("mg-sub-keys", || {
            let (lead, kid) = (test_id("lead"), test_id("kid"));
            fake_bot(&lead, "");
            make_sub(&kid, &lead);
            crate::groups::save(&[group("alpha", &[&lead, &kid], Some(&lead))]).unwrap();
            let dir = Scratch::new();
            for folder in ["work", ".ssh/inner"] {
                std::fs::create_dir_all(dir.path().join(folder)).unwrap();
            }
            let mut cfg = cfg_of(&lead);
            cfg.cwd = Some(dir.path().to_string_lossy().into_owned());
            persist_config(&cfg).unwrap();
            let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
            let add = |cwd: String| {
                let mut req = add_req("n1");
                if let Request::AddAgent { cwd: c, .. } = &mut req {
                    *c = Some(cwd);
                }
                req
            };
            assert!(matches!(gate(&lead, add(at("work"))), Gate::Ask(_)));
            assert!(matches!(gate(&lead, add(at("work/new"))), Gate::Ask(_)));
            let mut denied = vec![".ssh", ".ssh/inner", ".ssh/new"];
            // A link that leads inside one says nothing by its name.
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(dir.path().join(".ssh/inner"), dir.path().join("notes")).unwrap();
                denied.extend(["notes", "notes/new"]);
            }
            for name in denied {
                assert!(deny_of(gate(&lead, add(at(name)))).contains("자격 증명"), "add {name}");
                let moved = with!(&kid, cwd = Some(at(name)));
                assert!(deny_of(gate(&lead, moved)).contains("자격 증명"), "set {name}");
            }
            assert!(matches!(gate(&lead, with!(&kid, cwd = Some(at("work")))), Gate::Run(_)));
            remove_agent(&kid).unwrap();
            remove_agent(&lead).unwrap();
        });
    }

    /// The one part of Crew's data a sub bot is given: the worktree of the
    /// maker who asks.
    #[test]
    fn a_sub_bot_may_work_in_its_makers_worktree() {
        paths::testing::with_home("mg-sub-worktree", || {
            let (lead, mate, kid) = (test_id("lead"), test_id("mate"), test_id("kid"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            make_sub(&kid, &lead);
            let repo = Scratch::new();
            let git = |args: &[&str]| {
                let done = std::process::Command::new("git")
                    .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
                    .args(args)
                    .current_dir(repo.path())
                    .output()
                    .unwrap();
                assert!(done.status.success(), "{args:?}: {}", String::from_utf8_lossy(&done.stderr));
            };
            git(&["init", "-q"]);
            git(&["commit", "-q", "--allow-empty", "-m", "start"]);
            let mut g = group("alpha", &[&lead, &mate, &kid], Some(&lead));
            // Reach over all of Crew's data, so only the rule itself refuses.
            g.path = Some(paths::home_dir().to_string_lossy().into_owned());
            crate::groups::save(&[g]).unwrap();
            for id in [&lead, &mate] {
                let mut cfg = cfg_of(id);
                cfg.cwd = Some(repo.path().to_string_lossy().into_owned());
                persist_config(&cfg).unwrap();
            }
            let own = own_worktree(&lead).expect("no worktree");
            let theirs = own_worktree(&mate).expect("no worktree");
            assert!(own.starts_with(paths::home_dir().canonicalize().unwrap()) || own.starts_with(paths::home_dir()));
            std::fs::create_dir_all(own.join("src")).unwrap();
            let add = |cwd: &std::path::Path| {
                let mut req = add_req("n1");
                if let Request::AddAgent { cwd: c, .. } = &mut req {
                    *c = Some(cwd.to_string_lossy().into_owned());
                }
                req
            };
            let moved = |to: &std::path::Path| with!(&kid, cwd = Some(to.to_string_lossy().into_owned()));
            for ok in [own.clone(), own.join("src"), own.join("not-yet")] {
                assert!(matches!(gate(&lead, add(&ok)), Gate::Ask(_)), "add {}", ok.display());
                assert!(matches!(gate(&lead, moved(&ok)), Gate::Run(_)), "set {}", ok.display());
            }
            let mut no = vec![
                own.join(".ssh"),
                own.join("src/.aws/keys"),
                theirs.clone(),
                theirs.join("src"),
                paths::home_dir(),
                paths::home_dir().join("worktrees"),
                own.parent().unwrap().to_path_buf(),
            ];
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&theirs, own.join("over")).unwrap();
                std::os::unix::fs::symlink(paths::home_dir(), own.join("data")).unwrap();
                no.extend([own.join("over"), own.join("data")]);
            }
            for bad in no {
                assert!(deny_of(gate(&lead, add(&bad))).contains("자격 증명"), "add {}", bad.display());
                assert!(deny_of(gate(&lead, moved(&bad))).contains("자격 증명"), "set {}", bad.display());
            }
            // The sub bot itself asked: the worktree is its maker's, not its.
            assert!(matches!(gate(&kid, moved(&own)), Gate::Deny(_)));
            for id in [&kid, &mate, &lead] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// The clone card says what the copy will be, the words it takes over
    /// too, and a yes after any of it moved makes nothing.
    #[test]
    fn a_clone_card_shows_the_copy_and_holds_to_it() {
        paths::testing::with_home("mg-clone-shown", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("alpha", &[&lead], Some(&lead))]).unwrap();
            let mut cfg = cfg_of(&lead);
            cfg.title = Some("직함".into());
            // Its own role, which it may set with no card.
            cfg.role = Some("역할\u{200b}".into());
            cfg.description = Some("설명".into());
            let dir = Scratch::new();
            let face = dir.path().join("face.png");
            std::fs::write(&face, crate::avatar::decode_input(PNG).unwrap()).unwrap();
            cfg.avatar = Some(face.to_string_lossy().into_owned());
            persist_config(&cfg).unwrap();
            let asked_for = || Request::CloneAgent {
                id: lead.clone(),
                name: Some("쌍둥이".into()),
                parts: crate::protocol::CloneParts { chat: true, ..Default::default() },
            };
            let card = || {
                let (_, rx) = ask(&lead, asked_for(), None).unwrap();
                (open_card(&lead).unwrap(), rx)
            };
            let before = roster_vec().len();

            let (row, mut rx) = card();
            let about = row.choice.as_ref().unwrap().about.clone().unwrap();
            assert_eq!(row.choice.as_ref().unwrap().questions[0].images.len(), 1, "the face it takes");
            for part in [
                "**이름** `쌍둥이`",
                "**AI** Claude",
                "**폴더** 새로 만드는 자기 폴더",
                "**직함** `직함`",
                "**설명** `설명`",
                "**역할** `역할<U+200B>`",
                "**가져가는 것** 기억, 👍·👎 표시, 지금까지의 대화, 얼굴 그림(아래)",
            ] {
                assert!(about.contains(part), "{part}\n{about}");
            }
            let mut cfg = cfg_of(&lead);
            cfg.role = Some("카드 뒤에 바꿈".into());
            persist_config(&cfg).unwrap();
            pick(&lead, &row.id, "A");
            assert!(failed_with(&outcome(&mut rx)).contains("아무것도 만들지"));
            assert_eq!(roster_vec().len(), before);

            let (row, mut rx) = card();
            pick(&lead, &row.id, "A");
            let got = outcome(&mut rx);
            let Some(Event::Cloned { id }) = got.events.first() else { panic!("{got:?}") };
            assert_eq!(cfg_of(id).name, "쌍둥이");
            assert_eq!(cfg_of(id).role.as_deref(), Some("카드 뒤에 바꿈"));
            assert_eq!(cfg_of(id).cwd, Some(crate::config::default_add_cwd(id)));
            remove_agent(id).unwrap();
            remove_agent(&lead).unwrap();
        });
    }

    /// A folder with keys is that folder under any name, and behind a link.
    #[cfg(unix)]
    #[test]
    fn a_folder_with_keys_is_known_by_more_than_its_name() {
        let dir = Scratch::new();
        let at = |name: &str| dir.path().join(name);
        for folder in ["home/work", "dotfiles/keys/inner", "dotfiles/conf/gh", "crew/agents"] {
            std::fs::create_dir_all(at(folder)).unwrap();
        }
        std::os::unix::fs::symlink(at("dotfiles/keys"), at("home/.ssh")).unwrap();
        std::os::unix::fs::symlink(at("dotfiles/conf"), at("home/.config")).unwrap();
        let held = |p: &std::path::Path| settings::holds_secrets(p, p, &[at("home")], Some(&at("crew")));
        for secret in ["dotfiles/keys", "dotfiles/keys/inner", "dotfiles/conf/gh", "crew", "crew/agents"] {
            assert!(held(&at(secret)), "{secret}");
            #[cfg(target_os = "macos")]
            {
                let again = std::path::PathBuf::from(format!("/System/Volumes/Data{}", at(secret).display()));
                assert!(again.is_dir() && held(&again), "{}", again.display());
            }
        }
        for plain in ["home", "home/work", "dotfiles"] {
            assert!(!held(&at(plain)), "{plain}");
        }
    }

    fn pick_err(bot: &str, row: &str) -> bool {
        answer_choice(bot, row, vec![vec!["A".into()]], vec![], vec![], false, vec![], vec![]).is_err()
    }

    /// A bot being removed takes no more tells: one sent then fails instead
    /// of going nowhere.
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

    /// A lead's new bot goes in its own group and nowhere else; a group that
    /// is not there, or is archived, is refused with what to do; the job is
    /// written down.
    #[test]
    fn a_bots_new_bot_goes_in_a_group_it_may_reach() {
        paths::testing::with_home("mg-add-group", || {
            let (lead, mate, other, gone, loose) =
                (test_id("lead"), test_id("mate"), test_id("other"), test_id("gone"), test_id("loose"));
            for b in [&lead, &mate, &other, &gone, &loose] {
                fake_bot(b, "");
            }
            let dir = Scratch::new();
            let work = dir.path().join("g1-work");
            let far = dir.path().join("g2-work");
            std::fs::create_dir_all(&work).unwrap();
            std::fs::create_dir_all(&far).unwrap();
            let mut g1 = group("g1", &[&lead, &mate], Some(&lead));
            g1.path = Some(work.display().to_string());
            let mut g2 = group("g2", &[&other], None);
            g2.path = Some(far.display().to_string());
            crate::groups::save(&[g1, g2, group("garch", &[&gone], None)]).unwrap();
            archive_group("garch", false, None).unwrap();
            let run = |g: Gate| match g {
                Gate::Ask(Request::AddAgent { group, cwd, .. }) => (group, cwd),
                Gate::Deny(why) => panic!("denied: {why}"),
                _ => panic!("not asked"),
            };
            // No group named, or `mine`: its own, and that group's folder.
            let own = (Some("g1".to_string()), Some(work.display().to_string()));
            assert_eq!(run(gate(&lead, add_in("n1", None))), own);
            assert_eq!(run(gate(&lead, add_in("n1", Some("mine")))), own);
            assert_eq!(run(gate(&lead, add_in("n1", Some(" g1 ")))), own);
            // Another group: never, however it is named.
            assert_eq!(deny_of(gate(&lead, add_in("n1", Some("g2")))), say::own_group_only(true));
            assert_eq!(deny_of(gate(&lead, add_in("n1", Some("nope")))), say::unknown_group("nope", true));
            assert_eq!(deny_of(gate(&lead, add_in("n1", Some("garch")))), say::group_archived("garch", true));
            // A bot in no group leads none, and has no `mine`.
            assert_eq!(deny_of(gate(&loose, add_in("n1", None))), say::lead_only(Action::Create, true));
            assert_eq!(deny_of(gate(&loose, add_in("n1", Some("mine")))), say::no_group_of_mine(true));
            // The card says where it goes and for what.
            let mut asked = add_in("n1", Some("g1"));
            if let Request::AddAgent { task, .. } = &mut asked {
                *task = Some("API 문서 조사".into());
            }
            let (title, about, question) = card_words(&lead, &asked, true);
            let card = make_card(&lead, &asked, true).unwrap();
            assert!(title.starts_with("서브 봇 만들기 · ") && title.ends_with(" 요청했어요."), "{title}");
            assert!(about.contains("'g1' 그룹에 서브 봇을 만들어 일을 나눠 맡기려고 해요. 일이 끝나면 지워요."), "{about}");
            assert_eq!(question, "서브 봇을 만들까요?");
            assert!(card.hint.contains("**일** `API 문서 조사`"), "{}", card.hint);
            assert!(card.hint.contains("**정리** 3일 쉬면 지우고, 대화는 보관해요.\n"), "{}", card.hint);
            assert!(card.hint.ends_with(" 사용량을 써요."), "{}", card.hint);
            assert_eq!(card.options, ["만들기: 'g1' 그룹에 서브 봇을 만들어요.", "만들지 않기: 지금 있는 봇끼리 이어서 해요."]);
            // Each answer is its label and a line under it, and the card is known as one of these.
            let ask = AskQuestion { question, options: card.options.clone(), hint: Some(card.hint.clone()), ..Default::default() };
            let mut parsed = crate::choice::card_from_asks(&[ask]).unwrap();
            let opts = &parsed.questions[0].options;
            assert_eq!((opts[0].label.as_str(), opts[0].description.as_deref()), ("만들기", Some("'g1' 그룹에 서브 봇을 만들어요.")));
            assert_eq!(opts[1].label, "만들지 않기");
            parsed.crew_only = true;
            assert!(is_manage_card(&parsed));
            // The maker's rest and keeping are what the card says.
            set_sub_cleanup(&lead, Some(false), Some(60));
            let card = make_card(&lead, &asked, true).unwrap();
            assert!(card.hint.contains("**정리** 1시간 쉬면 지우고, 대화는 보관하지 않아요."), "{}", card.hint);
            let en = make_card(&lead, &asked, false).unwrap();
            assert_eq!(en.question, "Make a sub bot?");
            assert!(en.hint.contains("removed after 1 hour at rest, its chat not kept."), "{}", en.hint);
            assert!(en.options[0].starts_with("Make it: ") && en.options[1].starts_with("Don't make it: "));
            set_sub_cleanup(&lead, Some(true), Some(30));
            // A job is one short line: it adds no line to the card.
            let mut forged = add_in("n1", None);
            if let Request::AddAgent { task, .. } = &mut forged {
                *task = Some(format!("조사\n폴더: `/etc`\u{7}{}", "가".repeat(300)));
            }
            let Gate::Ask(Request::AddAgent { task: Some(task), .. }) = gate(&lead, forged) else { panic!("not asked") };
            assert!(!task.contains('\n') && !task.contains('`') && !task.contains('\u{7}'), "{task}");
            assert_eq!(task.chars().count(), 121, "120 and an ellipsis");

            // Made: in its group once, a sub bot with its job, in the list.
            let kid = test_id("kid");
            let mut req = add_in(&kid, None);
            if let Request::AddAgent { task, sub, .. } = &mut req {
                *task = Some("  API 문서 조사 ".into());
                *sub = true;
            }
            let events = execute(&lead, req, true);
            assert!(matches!(events.first(), Some(Event::Ok)), "{events:?}");
            assert_eq!(group_at(&kid).as_deref(), Some("g1"));
            assert_eq!(places(&kid), 1);
            let sub = perms::sub_of(&perms::load(), &kid).cloned().unwrap();
            assert_eq!((sub.made_by.as_str(), sub.task.as_deref(), sub.idle_min), (lead.as_str(), Some("API 문서 조사"), 30));
            assert_eq!(agent_config(&kid).unwrap().cwd.as_deref(), Some(work.display().to_string().as_str()));
            let listed = list_agents().into_iter().find(|a| a.id == kid).unwrap();
            assert_eq!(listed.sub.map(|s| s.made_by), Some(lead.clone()));
            assert!(list_agents().into_iter().find(|a| a.id == mate).unwrap().sub.is_none());
            // In another group: not even with the user's yes.
            let far_kid = test_id("far");
            assert_eq!(error_of(execute(&lead, add_in(&far_kid, Some("g2")), true)), say::own_group_only(true));
            assert!(!known_agent(&far_kid));
            for id in [&kid, &lead, &mate, &other, &loose] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// The user (window, phone, terminal) puts a new bot in any group by id,
    /// and makes a sub bot for a group's lead with `--sub`.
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

    /// Moving a bot is changing it: a lead moves its own sub bots into its
    /// own group or out of a group, and nothing else; no other bot moves any.
    #[test]
    fn only_a_lead_moves_its_own_sub_bots() {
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

            // A plain bot moves nothing, itself included; nor does a sub bot.
            assert_eq!(deny_of(gate(&mate, member(&kid, None))), say::lead_only(Action::Edit, true));
            assert_eq!(deny_of(gate(&mate, member(&mate, Some("g2")))), say::lead_only(Action::Edit, true));
            assert_eq!(deny_of(gate(&kid, member(&kid, None))), say::lead_only(Action::Edit, true));

            // The lead: its own sub bots, into its own group or out.
            assert!(matches!(gate(&lead, member(&kid, None)), Gate::Run(_)));
            match gate(&lead, member(&far_kid, Some("mine"))) {
                Gate::Run(Request::GroupMember { group, .. }) => assert_eq!(group.as_deref(), Some("g1")),
                _ => panic!("not run"),
            }
            // A lead does not walk out of the group the user gave it.
            assert_eq!(deny_of(gate(&lead, member(&lead, None))), say::lead_stays(true));
            assert_eq!(deny_of(gate(&lead, member(&lead, Some("g2")))), say::lead_stays(true));
            assert_eq!(deny_of(gate(&lead, member(&kid, Some("g2")))), say::move_out_of_reach(true));
            assert_eq!(deny_of(gate(&lead, member(&mate, None))), say::not_its_sub(Action::Edit, &mate, true));
            assert_eq!(deny_of(gate(&lead, member(&other, Some("g1")))), say::not_its_sub(Action::Edit, &other, true));
            // Already there: nothing moves, looked at again under the lock.
            assert!(matches!(gate(&lead, member(&kid, Some("g1"))), Gate::Run(_)));
            assert!(matches!(gate(&mate, member(&kid, Some("mine"))), Gate::Run(_)));
            // What is not there.
            assert_eq!(deny_of(gate(&lead, member("nobody", None))), say::unknown_bot("nobody", true));
            assert_eq!(deny_of(gate(&lead, member(&kid, Some("nope")))), say::unknown_group("nope", true));
            assert_eq!(deny_of(gate(&lead, member(&kid, Some("garch")))), say::group_archived("garch", true));

            // Run: one group at a time.
            assert!(matches!(execute(&lead, member(&far_kid, Some("mine")), false).first(), Some(Event::Group { .. })));
            assert_eq!(group_at(&far_kid).as_deref(), Some("g1"));
            assert_eq!(places(&far_kid), 1);

            // A router representative stays where the user put it, even when
            // the lead made it.
            let rep = test_id("rep");
            make_sub(&rep, &lead);
            crate::groups::update(|gs| {
                gs.push(group("grep", &[&rep], None));
                Ok(())
            })
            .unwrap();
            let _router = crate::remote::test_rep("mg-move-router", &rep);
            assert_eq!(deny_of(gate(&lead, member(&rep, Some("g1")))), say::rep_stays_put(&rep, true));
            assert_eq!(deny_of(gate(&lead, member(&kid, Some("grep")))), say::move_out_of_reach(true));
            crate::remote::drop_test_link("mg-move-router");
            for id in [&lead, &mate, &kid, &far_kid, &other, &rep] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// `crew group join|leave` as the user runs it: one group at a time, a
    /// lead that leaves leads no more, a group's folder becomes the bot's.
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

    /// A copy is nobody's sub bot and leads nothing: not the user's copy of
    /// a sub bot or of a lead. A lead's copy of itself, which the user
    /// allowed on a card, is its sub bot, in its group.
    #[test]
    fn a_copy_takes_no_sub_and_no_rights() {
        paths::testing::with_home("mg-copy", || {
            let (lead, kid) = (test_id("lead"), test_id("kid"));
            fake_bot(&lead, "");
            make_sub(&kid, &lead);
            crate::groups::save(&[group("g1", &[&lead, &kid], Some(&lead))]).unwrap();
            set_sub_cleanup(&lead, Some(false), None);
            let mut copies = Vec::new();
            for src in [&lead, &kid] {
                let id = clone_agent(src, None, Default::default()).unwrap();
                assert!(!perms::load().contains_key(&id), "{src}'s copy took its line");
                assert!(!perms::leads(&perms::load(), &crate::groups::load().unwrap(), &id));
                copies.push(id);
            }
            let events = execute(&lead, Request::CloneAgent { id: lead.clone(), name: None, parts: Default::default() }, true);
            let Some(Event::Cloned { id }) = events.first() else { panic!("{events:?}") };
            let entry = perms::load().get(id).cloned().unwrap();
            assert_eq!(entry.sub.map(|s| s.made_by), Some(lead.clone()));
            assert!(entry.cleanup.is_none(), "the maker's clean-up is not the copy's");
            assert_eq!(group_at(id).as_deref(), Some("g1"));
            copies.push(id.clone());
            for id in copies.iter().chain([&lead, &kid]) {
                remove_agent(id).unwrap();
            }
        });
    }

    #[test]
    fn group_add_checks_its_bots() {
        paths::testing::with_home("mg-group", || {
            let a = test_id("a");
            fake_bot(&a, "");
            assert!(group_add("x", &["nobody".into()], None, None, None).is_err());
            let g = group_add("팀", std::slice::from_ref(&a), None, None, None).unwrap();
            assert_eq!(g.items, vec![format!("agent:{a}")]);
            assert_eq!(crate::groups::load().unwrap().len(), 1);
            remove_agent(&a).unwrap();
        });
    }

    fn new_lead(name: &str) -> NewBot {
        NewBot { name: name.into(), cmd: AgentCli::Claude.default_cmd(), quiet: true, ..NewBot::default() }
    }

    fn set_lead(group: &str, lead: Option<&str>) -> Request {
        Request::GroupSetLead { group: group.into(), lead: lead.map(Into::into), new_lead: None }
    }

    fn lead_of(group: &str) -> Option<String> {
        crate::groups::load().unwrap().into_iter().find(|g| g.id == group).and_then(|g| g.lead)
    }

    fn sub_line(id: &str) -> Sub {
        perms::sub_of(&perms::load(), id).cloned().unwrap_or_else(|| panic!("{id} has no sub line"))
    }

    fn group_of_event(events: Vec<Event>) -> SidebarGroup {
        match events.into_iter().next() {
            Some(Event::Group { group }) => group,
            other => panic!("not a group: {other:?}"),
        }
    }

    /// `crew group add --lead|--new-lead`: a bot that is here leads the new
    /// group as `--bot` takes it in; a new one is made in it, in its folder,
    /// as a bot of its own; and when that bot cannot be made, no group is
    /// left and the bots it took in are back where they were.
    #[test]
    fn a_group_is_made_with_its_lead_or_not_at_all() {
        paths::testing::with_home("mg-group-lead", || {
            let (old, plain, kid) = (test_id("old"), test_id("plain"), test_id("kid"));
            fake_bot(&old, "");
            fake_bot(&plain, "");
            make_sub(&kid, &old);
            crate::groups::save(&[group("g1", &[&old, &plain, &kid], Some(&old))]).unwrap();
            let count = || crate::groups::load().unwrap().iter().filter(|g| g.id != crate::groups::UNGROUPED_ID).count();

            // A bot that is here: taken in, and it leads.
            let g = group_add("리뷰", &[], None, Some(plain.clone()), None).unwrap();
            assert_eq!(g.lead.as_deref(), Some(plain.as_str()));
            assert_eq!(group_at(&plain), Some(g.id.clone()));
            assert_eq!(lead_of(&g.id).as_deref(), Some(plain.as_str()));
            // Another group's lead: it stops leading there, as `--bot` does,
            // and still leads, so the sub bots it made stay its own.
            let g2 = group_add("둘", &[], None, Some(old.clone()), None).unwrap();
            assert_eq!(lead_of(&g2.id).as_deref(), Some(old.as_str()));
            assert_eq!(lead_of("g1"), None);
            assert_eq!(sub_line(&kid).made_by, old);
            assert!(!sub_line(&kid).maker_gone);
            // Not both, not an unknown bot: nothing is made.
            let n = count();
            assert_eq!(group_add("x", &[], None, Some(plain.clone()), Some(new_lead("대표"))).unwrap_err().to_string(), say::lead_and_new_lead(true));
            assert!(group_add("x", &[], None, Some("nobody".into()), None).is_err());
            assert_eq!(count(), n);
            // The lead sits first, whatever bots came along.
            let (one, two) = (test_id("one"), test_id("two"));
            fake_bot(&one, "");
            fake_bot(&two, "");
            let led = group_add("앞", &[one.clone()], None, Some(two.clone()), None).unwrap();
            assert_eq!(led.items, [format!("agent:{two}"), format!("agent:{one}")]);
            let made = group_add("새 앞", &[one.clone()], None, None, Some(new_lead("새 앞 대표"))).unwrap();
            let first = made.lead.clone().unwrap();
            assert_eq!(made.items, [format!("agent:{first}"), format!("agent:{one}")]);
            remove_agent(&first).unwrap();

            // A new lead: in the group, in its folder, leading, nobody's sub bot.
            let dir = paths::home_dir().join("work-a").display().to_string();
            // A stale line of the same id does not make it someone's sub bot.
            let lead_id = test_id("newlead");
            perms::update(|b| b.entry(lead_id.clone()).or_default().sub = Some(Sub::new(&old, 1))).unwrap();
            let mut bot = new_lead("작업 대표");
            bot.id = lead_id.clone();
            let g3 = group_add("작업", &[], Some(dir.clone()), None, Some(bot)).unwrap();
            assert_eq!(g3.lead.as_deref(), Some(lead_id.as_str()));
            assert_eq!(g3.path.as_deref(), Some(dir.as_str()));
            assert!(known_agent(&lead_id));
            assert_eq!(group_at(&lead_id), Some(g3.id.clone()));
            assert_eq!(agent_config(&lead_id).unwrap().cwd.as_deref(), Some(dir.as_str()));
            assert_eq!(bot_name(&lead_id), "작업 대표");
            assert!(perms::sub_of(&perms::load(), &lead_id).is_none());
            assert!(perms::leads(&perms::load(), &crate::groups::load().unwrap(), &lead_id));
            // With no id, one is made from its name.
            let g4 = group_add("빈 이름", &[], None, None, Some(new_lead("Lead Two"))).unwrap();
            let minted = g4.lead.unwrap();
            assert!(minted.starts_with("lead-two-"), "{minted}");
            assert_eq!(g4.worktree, crate::groups::WorktreeChoice::On, "on when the window says nothing");
            assert_eq!(crate::memory::read_group(&g4.id), "");
            // The window's worktree choice and notes are there for the lead's first turn.
            let setup = GroupSetup { worktree: Some(false), memory: Some("규칙: 한국어".into()) };
            let g5 = group_add_set("메모", &[], None, None, Some(new_lead("메모 대표")), setup).unwrap();
            assert_eq!(g5.worktree, crate::groups::WorktreeChoice::Off);
            assert_eq!(crate::memory::read_group(&g5.id), "규칙: 한국어");
            let saved = crate::groups::load().unwrap();
            assert_eq!(saved.iter().find(|g| g.id == g5.id).unwrap().worktree, crate::groups::WorktreeChoice::Off);
            let blank = GroupSetup { worktree: Some(true), memory: Some("  ".into()) };
            let g6 = group_add_set("빈 메모", &[], None, None, None, blank).unwrap();
            assert_eq!(g6.worktree, crate::groups::WorktreeChoice::On);
            assert!(!paths::group_memory_path(&g6.id).exists(), "blank notes write no file");
            // Notes that cannot be written make no group and no lead.
            let notes_dir = paths::group_memory_path("x").parent().unwrap().to_path_buf();
            let moved_aside = notes_dir.with_extension("aside");
            std::fs::rename(&notes_dir, &moved_aside).unwrap();
            std::fs::write(&notes_dir, "").unwrap();
            let before = count();
            let mut lost = new_lead("메모 못 씀");
            lost.id = test_id("lostnotes");
            let lost_id = lost.id.clone();
            let setup = GroupSetup { worktree: None, memory: Some("규칙".into()) };
            let err = group_add_set("메모 못 씀", &[], None, None, Some(lost), setup).unwrap_err().to_string();
            assert!(err.starts_with("그룹 메모리를 저장하지 못해 그룹을 만들지 않았어요("), "{err}");
            assert_eq!(count(), before);
            assert!(!known_agent(&lost_id));
            std::fs::remove_file(&notes_dir).unwrap();
            std::fs::rename(&moved_aside, &notes_dir).unwrap();

            // Refused before anything: a taken id, a bad colour, no name.
            let n = count();
            let mut taken = new_lead("x");
            taken.id = plain.clone();
            assert_eq!(group_add("x", &[], None, None, Some(taken)).unwrap_err().to_string(), say::id_taken(&plain, true));
            let mut colour = new_lead("x");
            colour.avatar_color = Some("not a colour".into());
            assert!(group_add("x", &[], None, None, Some(colour)).is_err());
            assert_eq!(group_add("x", &[], None, None, Some(new_lead("  "))).unwrap_err().to_string(), say::new_lead_needs_name(true));
            assert_eq!(count(), n);

            // The bot fails once the group is made (its folder cannot be):
            // no group is left, and the bot it took in is back in its group.
            std::fs::write(paths::home_dir().join("afile"), "").unwrap();
            let bad = paths::home_dir().join("afile").join("sub").display().to_string();
            let mut broken = new_lead("깨짐");
            broken.id = test_id("broken");
            let broken_id = broken.id.clone();
            let was = group_at(&plain);
            let notes = GroupSetup { worktree: Some(false), memory: Some("남으면 안 됨".into()) };
            assert!(group_add_set("깨짐", std::slice::from_ref(&plain), Some(bad), None, Some(broken), notes).is_err());
            assert_eq!(count(), n);
            let notes_left = std::fs::read_dir(paths::group_memory_path("x").parent().unwrap())
                .map(|dir| dir.flatten().any(|f| std::fs::read_to_string(f.path()).unwrap_or_default().contains("남으면 안 됨")))
                .unwrap_or(false);
            assert!(!notes_left, "a group not made leaves no notes");
            assert!(!crate::groups::load().unwrap().iter().any(|g| g.name == "깨짐"));
            assert_eq!(group_at(&plain), was);
            assert_eq!(lead_of(was.as_deref().unwrap()).as_deref(), Some(plain.as_str()), "its lead stays");
            assert!(!known_agent(&broken_id));
            assert_eq!(places(&broken_id), 0);

            // A bot may not make a group, with a lead or not.
            let req = Request::GroupAdd { name: "x".into(), bots: vec![], folder: None, lead: None, new_lead: Some(new_lead("y")), worktree: None, memory: None };
            assert_eq!(deny_of(gate(&old, req)), say::no_group_add(true));
            for id in [&old, &plain, &kid, &lead_id, &minted] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// A lead that stops leading some other way than `set_group_lead` (it
    /// left its group, or a layout save changed the lead) hands its sub bots
    /// on all the same: to the group's lead, or to none.
    #[cfg(unix)]
    #[test]
    fn sub_bots_follow_a_lead_that_stopped_leading_another_way() {
        paths::testing::with_home("mg-lead-left", || {
            let (lead, plain, kid, other) = (test_id("lead"), test_id("plain"), test_id("kid"), test_id("other"));
            for id in [&lead, &plain, &other] {
                fake_bot(id, "");
            }
            make_sub(&kid, &lead);
            crate::groups::save(&[group("g1", &[&lead, &plain, &kid], Some(&lead))]).unwrap();
            // Still leading: nothing moves.
            maker_no_longer_leads(&lead, &kid);
            assert_eq!(sub_line(&kid).made_by, lead);
            // A layout save makes `plain` the lead; `lead` stays in the group.
            crate::groups::update(|gs| {
                gs[0].lead = Some(plain.clone());
                Ok(())
            })
            .unwrap();
            maker_no_longer_leads(&lead, &kid);
            assert_eq!(sub_line(&kid).made_by, plain);
            assert!(!sub_line(&kid).maker_gone);
            // The lead leaves the group with no one in its place: no maker.
            let kid2 = test_id("kid2");
            make_sub(&kid2, &plain);
            crate::groups::update(|gs| {
                gs[0].lead = None;
                Ok(())
            })
            .unwrap();
            maker_no_longer_leads(&plain, &kid2);
            assert!(sub_line(&kid2).maker_gone);
            assert!(sub_line(&kid).maker_gone, "all it made go the same way");
        });
    }

    /// `crew group lead`: who may change it (the user always; a bot only
    /// when it leads that group, to a bot of the group that no bot made, or
    /// to none), and the old lead's sub bots go to the new lead, or are
    /// cleared away with no lead.
    #[test]
    fn the_lead_is_handed_on_and_its_sub_bots_follow() {
        paths::testing::with_home("mg-set-lead", || {
            let (lead, plain, kid, kid2, lead2, far) =
                (test_id("lead"), test_id("plain"), test_id("kid"), test_id("kid2"), test_id("lead2"), test_id("far"));
            for id in [&lead, &plain, &lead2, &far] {
                fake_bot(id, "");
            }
            make_sub(&kid, &lead);
            make_sub(&kid2, &lead);
            let mut g1 = group("g1", &[&lead, &plain, &kid, &kid2], Some(&lead));
            g1.name = "백엔드".into();
            crate::groups::save(&[g1, group("g2", &[&lead2, &far], Some(&lead2))]).unwrap();
            set_sub_cleanup(&plain, None, Some(60));

            // Bots: the table.
            assert!(matches!(gate(&lead, set_lead("g1", Some(&plain))), Gate::Run(_)));
            assert!(matches!(gate(&lead, set_lead("mine", Some(&plain))), Gate::Run(_)));
            assert!(matches!(gate(&lead, set_lead("백엔드", Some(&plain))), Gate::Run(_)));
            assert!(matches!(gate(&lead, set_lead("g1", None)), Gate::Run(_)));
            assert!(matches!(gate(&lead, set_lead("g1", Some(&lead))), Gate::Run(_)));
            assert_eq!(deny_of(gate(&lead, set_lead("g1", Some(&kid)))), say::lead_not_to_sub(true));
            assert_eq!(deny_of(gate(&lead, set_lead("g1", Some(&far)))), say::lead_not_member(&far, "g1", true));
            assert_eq!(deny_of(gate(&lead, set_lead("g1", Some("nobody")))), say::unknown_bot("nobody", true));
            assert_eq!(deny_of(gate(&lead, set_lead("g2", Some(&far)))), say::handover_own_group_only(true));
            assert_eq!(deny_of(gate(&lead, set_lead("g2", None))), say::handover_own_group_only(true));
            assert_eq!(deny_of(gate(&lead2, set_lead("g1", Some(&plain)))), say::handover_own_group_only(true));
            for bot in [&plain, &kid] {
                assert_eq!(deny_of(gate(bot, set_lead("g1", Some(&plain)))), say::handover_lead_only(true), "{bot}");
                assert_eq!(deny_of(gate(bot, set_lead("g1", None))), say::handover_lead_only(true), "{bot}");
            }
            let made = Request::GroupSetLead { group: "g1".into(), lead: None, new_lead: Some(new_lead("x")) };
            assert_eq!(deny_of(gate(&lead, made)), say::no_new_lead_by_bot(true));
            assert_eq!(deny_of(gate(&lead, set_lead("nope", None))), say::unknown_group("nope", true));
            // The user's window, phone and terminal may ask it.
            for caller in [Caller::App, Caller::Terminal] {
                assert!(authorize(&caller, set_lead("g1", Some(&plain))).is_ok());
            }

            // The lead hands it on: the old lead stays as a plain bot, and its
            // sub bots are the new lead's, with its rest.
            let read_before = sub_line(&kid);
            let g = group_of_event(execute(&lead, set_lead("mine", Some(&plain)), false));
            // A clean-up that read the old lead's line before the hand-over leaves it be.
            assert!(!subs::retire(&kid, subs::Why::Idle, Some(read_before), None).unwrap());
            assert!(known_agent(&kid));
            assert_eq!(g.lead.as_deref(), Some(plain.as_str()));
            assert_eq!(group_at(&lead).as_deref(), Some("g1"));
            for k in [&kid, &kid2] {
                assert_eq!(sub_line(k).made_by, plain);
                assert_eq!(sub_line(k).idle_min, 60);
            }
            assert_eq!(deny_of(gate(&lead, Request::RemoveAgent { id: kid.clone() })), say::lead_only(Action::Delete, true));
            assert!(matches!(gate(&plain, Request::RemoveAgent { id: kid.clone() }), Gate::Run(_)));
            // The old lead no longer leads, so it may not take it back.
            assert_eq!(error_of(execute(&lead, set_lead("g1", Some(&lead)), false)), say::handover_lead_only(true));
            // Changed under the lock: a lead that moved meanwhile hands nothing on.
            assert_eq!(error_of(set_group_lead_locked("g1", Some(lead.clone()), None, Some(&lead))), say::handover_lead_only(true));
            assert_eq!(lead_of("g1").as_deref(), Some(plain.as_str()));

            // The user: back to the first lead, by the group's name.
            let g = group_of_event(set_group_lead("백엔드", Some(lead.clone()), None));
            assert_eq!(g.lead.as_deref(), Some(lead.as_str()));
            assert_eq!(sub_line(&kid).made_by, lead);
            // Not a bot of the group: refused, and nothing changes.
            assert_eq!(error_of(set_group_lead("g1", Some(far.clone()), None)), say::lead_not_member(&far, "g1", true));
            assert_eq!(error_of(set_group_lead("g1", Some("nobody".into()), None)), say::unknown_bot("nobody", true));
            assert_eq!(lead_of("g1").as_deref(), Some(lead.as_str()));
            assert_eq!(group_at(&far).as_deref(), Some("g2"));
            // The user may make a sub bot lead: it is a sub bot no more, so it
            // leads like any lead, and the sub bot beside it becomes its own.
            group_of_event(set_group_lead("g1", Some(kid.clone()), None));
            assert!(perms::sub_of(&perms::load(), &kid).is_none());
            assert_eq!(sub_line(&kid2).made_by, kid);
            assert!(!sub_line(&kid2).maker_gone);
            assert!(perms::leads(&perms::load(), &crate::groups::load().unwrap(), &kid));
            assert!(subs::clears_at(&kid).is_none());

            // No lead: what the old lead made has no maker.
            make_sub(&test_id("kid3"), &lead2);
            let kid3 = perms::load().into_iter().find(|(_, e)| e.sub.as_ref().is_some_and(|s| s.made_by == lead2)).unwrap().0;
            let g = group_of_event(execute(&lead2, set_lead("g2", None), false));
            assert_eq!(g.lead, None);
            assert!(sub_line(&kid3).maker_gone);
            assert_eq!(group_at(&lead2).as_deref(), Some("g2"), "the old lead stays in the group");

            // A new lead from the user: made in the group, and it leads.
            let g = group_of_event(set_group_lead("g2", None, Some(new_lead("새 대표"))));
            let fresh = g.lead.clone().unwrap();
            assert_eq!(group_at(&fresh).as_deref(), Some("g2"));
            assert!(perms::sub_of(&perms::load(), &fresh).is_none());
            assert_eq!(error_of(set_group_lead("g2", Some(far.clone()), Some(new_lead("y")))), say::lead_and_new_lead(true));

            // A router representative: no bot hands it the lead, the user
            // may, and it stays where the user put it, removed by no bot.
            let rep = test_id("rep");
            fake_bot(&rep, "");
            crate::groups::update(|gs| {
                gs.iter_mut().find(|g| g.id == "g2").unwrap().items.push(format!("agent:{rep}"));
                Ok(())
            })
            .unwrap();
            let _router = crate::remote::test_rep("mg-lead-router", &rep);
            assert_eq!(deny_of(gate(&fresh, set_lead("g2", Some(&rep)))), say::lead_not_to_rep(&rep, true));
            assert_eq!(error_of(execute(&fresh, set_lead("g2", Some(&rep)), false)), say::lead_not_to_rep(&rep, true));
            assert_eq!(lead_of("g2").as_deref(), Some(fresh.as_str()));
            let g = group_of_event(set_group_lead("g2", Some(rep.clone()), None));
            assert_eq!(g.lead.as_deref(), Some(rep.as_str()));
            assert_eq!(group_at(&rep).as_deref(), Some("g2"));
            assert_eq!(deny_of(gate(&fresh, Request::RemoveAgent { id: rep.clone() })), say::rep_stays(&rep, true));
            assert_eq!(deny_of(gate(&fresh, member(&rep, None))), say::rep_stays_put(&rep, true));
            assert!(matches!(gate(&rep, set_lead("g2", Some(&fresh))), Gate::Run(_)), "a rep that leads hands it on too");
            crate::remote::drop_test_link("mg-lead-router");
            for id in [&lead, &plain, &kid, &kid2, &kid3, &lead2, &far, &fresh, &rep] {
                remove_agent(id).unwrap();
            }
        });
    }

    fn info(id: &str) -> AgentInfo {
        list_agents().into_iter().find(|a| a.id == id).unwrap()
    }

    /// A sub bot the user makes a group's lead is a sub bot no more, at
    /// once and for good: Crew never clears it away, the bot that made it
    /// reaches it no more, and it leads like any lead.
    #[test]
    fn a_sub_bot_made_lead_is_a_sub_bot_no_more() {
        paths::testing::with_home("mg-sub-lead", || {
            let ko = paths::locale() == "ko";
            let (lead, plain, kid, kid2) = (test_id("lead"), test_id("plain"), test_id("kid"), test_id("kid2"));
            let (p2, p3, kid3) = (test_id("p2"), test_id("p3"), test_id("kid3"));
            for id in [&lead, &plain, &p2, &p3] {
                fake_bot(id, "");
            }
            for id in [&kid, &kid2] {
                make_sub(id, &lead);
            }
            crate::groups::save(&[group("g1", &[&lead, &plain, &kid, &kid2], Some(&lead)), group("g3", &[&p2, &p3], None)]).unwrap();
            // Rested long ago: the first tick tells its maker it goes in two minutes.
            let t0 = now_ms_u64();
            subs::tick_at(t0);
            let warned = subs::warn_shown(&kid, &sub_line(&kid), true, ko);
            assert!(crate::transcript::messages(&lead).iter().any(|m| m.text == warned), "the maker was told");
            assert!(!warned.contains("crew ") && !warned.contains('`') && !warned.contains("--"), "{warned}");
            let kid_heard = kid.clone();
            eventually(Duration::from_secs(10), "the prompt was not written", || {
                std::fs::read_to_string(paths::home_dir().join("prompt")).ok().is_some_and(|prompt| prompt.contains(&kid_heard) && prompt.contains("crew tell"))
            });
            wait_idle(&lead);
            assert!(info(&kid).sub.is_some() && info(&kid).clears_at.is_some());
            let read_before = sub_line(&kid);

            // The user makes it lead (the window, the phone and `crew group lead`
            // all ask the daemon this).
            let g = group_of_event(dispatch_here(set_lead("g1", Some(&kid))));
            assert_eq!(g.lead.as_deref(), Some(kid.as_str()));
            assert_eq!(g.items.first().map(String::as_str), Some(format!("agent:{kid}").as_str()), "the lead sits first");
            assert!(perms::sub_of(&perms::load(), &kid).is_none(), "no sub line");
            let shown = info(&kid);
            assert!(shown.sub.is_none() && shown.clears_at.is_none(), "no chip, no clean-up line, no indent");
            // The maker told it goes hears it stays, in a line that starts no turn.
            let stays = subs::stays_words(&kid, ko);
            assert!(crate::transcript::messages(&lead).iter().any(|m| m.text == stays && m.from == "crew"));

            // It leads: it may make sub bots and offer team members; the bot
            // that made it reaches it no more.
            let w = World::now();
            assert!(perms::leads(&w.book, &w.groups, &kid));
            assert!(matches!(gate(&kid, add_req("n1")), Gate::Ask(_)));
            assert!(matches!(gate(&kid, propose(vec![tm("리뷰어", "PR을 리뷰해요", "claude")])), Gate::Ask(_)));
            assert_eq!(deny_of(gate(&lead, set_req(&kid))), say::lead_only(Action::Settings, true));
            assert_eq!(deny_of(gate(&lead, Request::RemoveAgent { id: kid.clone() })), say::lead_only(Action::Delete, true));
            // The sub bot beside it is its own now.
            assert_eq!(sub_line(&kid2).made_by, kid);
            assert!(matches!(gate(&kid, Request::RemoveAgent { id: kid2.clone() }), Gate::Run(_)));

            // A clean-up that read its line before goes no further, and later
            // ticks, however long it rests, leave it.
            assert!(!subs::retire(&kid, subs::Why::Idle, Some(read_before), None).unwrap());
            assert!(!subs::retire(&kid, subs::Why::Idle, None, None).unwrap());
            for at in [t0 + subs::WARN_BEFORE_MS, t0 + 40 * 24 * 60 * 60_000] {
                subs::tick_at(at);
                assert!(known_agent(&kid));
            }
            assert!(subs::clears_at(&kid).is_none());
            assert_eq!(crate::transcript::messages(&lead).iter().filter(|m| m.text == warned).count(), 1, "warned once");

            // Out of the lead, it stays a bot like any other.
            group_of_event(set_group_lead("g1", Some(plain.clone()), None));
            assert!(perms::sub_of(&perms::load(), &kid).is_none());
            subs::tick_at(t0 + 40 * 24 * 60 * 60_000);
            assert!(known_agent(&kid));
            // Its maker removed: nothing happens to it.
            remove_agent(&lead).unwrap();
            assert!(perms::sub_of(&perms::load(), &kid).is_none());
            subs::tick_at(now_ms_u64());
            assert!(known_agent(&kid));

            // A plain bot made lead is as before; nothing is written about it.
            let before = std::fs::read_to_string(perms::path()).unwrap();
            let g = group_of_event(set_group_lead("g3", Some(p3.clone()), None));
            assert_eq!(g.lead.as_deref(), Some(p3.as_str()));
            assert_eq!(std::fs::read_to_string(perms::path()).unwrap(), before);

            // A new group led by a sub bot (`crew group add --lead`).
            make_sub(&kid3, &plain);
            let g = group_add("새 팀", &[], None, Some(kid3.clone()), None).unwrap();
            assert_eq!(g.lead.as_deref(), Some(kid3.as_str()));
            assert!(perms::sub_of(&perms::load(), &kid3).is_none());
            for id in [&plain, &kid, &kid3, &p2, &p3] {
                remove_agent(id).unwrap();
            }
            // Cleared away by the ticks above, or not.
            let _ = remove_agent(&kid2);
        });
    }

    /// A tick that read a sub bot's line just before the user made it lead
    /// tells its maker nothing: the warning is looked at again with nothing
    /// else running.
    #[test]
    fn a_tick_that_read_a_sub_bot_before_it_led_warns_no_one() {
        paths::testing::with_home("mg-sub-lead-warn", || {
            let ko = paths::locale() == "ko";
            let (lead, kid) = (test_id("lead"), test_id("kid"));
            fake_bot(&lead, "");
            make_sub(&kid, &lead);
            crate::groups::save(&[group("g1", &[&lead, &kid], Some(&lead))]).unwrap();
            let warned = subs::warn_shown(&kid, &sub_line(&kid), true, ko);
            // The tick runs while the change about bots holds the lock.
            let held = run_lock().lock().unwrap();
            let tick = std::thread::spawn(|| subs::tick_at(now_ms_u64()));
            std::thread::sleep(Duration::from_millis(500));
            group_of_event(set_group_lead_locked("g1", Some(kid.clone()), None, None));
            drop(held);
            tick.join().unwrap();
            assert!(perms::sub_of(&perms::load(), &kid).is_none());
            assert!(!crate::transcript::messages(&lead).iter().any(|m| m.text == warned || m.text.contains("crew tell")), "no warning");
            assert!(subs::clears_at(&kid).is_none());
            for id in [&lead, &kid] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// A sub bot that leads a group only by a layout written another way
    /// (Crew was off, an older Crew, a window's save) is let go by the clean-up
    /// tick instead of being cleared away.
    #[test]
    fn a_sub_bot_found_leading_is_let_go_by_the_tick() {
        paths::testing::with_home("mg-sub-lead-tick", || {
            let (lead, kid) = (test_id("lead"), test_id("kid"));
            fake_bot(&lead, "");
            make_sub(&kid, &lead);
            crate::groups::save(&[group("g1", &[&kid, &lead], Some(&kid))]).unwrap();
            assert!(info(&kid).sub.is_some());
            subs::tick_at(now_ms_u64() + 40 * 24 * 60 * 60_000);
            assert!(known_agent(&kid));
            assert!(perms::sub_of(&perms::load(), &kid).is_none());
            assert!(perms::leads(&perms::load(), &crate::groups::load().unwrap(), &kid));
            // Not after it led: a sub bot that no longer leads stays one.
            let kid2 = test_id("kid2");
            make_sub(&kid2, &kid);
            subs::tick_at(now_ms_u64());
            assert!(perms::sub_of(&perms::load(), &kid2).is_some());
            for id in [&lead, &kid, &kid2] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// The paths the user takes, over the daemon's socket: the window's (and
    /// the phone's) `set_group_lead` command and `crew group lead`'s request.
    #[test]
    fn a_sub_bot_is_made_lead_over_the_socket() {
        paths::testing::with_home("mgsock", || {
            let (lead, kid, kid2) = (test_id("lead"), test_id("kid"), test_id("kid2"));
            fake_bot(&lead, "");
            make_sub(&kid, &lead);
            make_sub(&kid2, &lead);
            crate::groups::save(&[group("g1", &[&lead, &kid, &kid2], Some(&lead))]).unwrap();
            let rt = tokio::runtime::Runtime::new().unwrap();
            let _guard = rt.enter();
            let listener = crate::sys::ipc::Listener::bind(paths::socket_path()).unwrap();
            paths::write_daemon_version(env!("CARGO_PKG_VERSION")).unwrap();
            let (stop, _) = tokio::sync::watch::channel(false);
            rt.spawn(async move {
                while let Ok((stream, _)) = listener.accept().await {
                    tokio::spawn(super::super::handle_client(stream, stop.clone()));
                }
            });

            // The window's command.
            let g = crate::desktop::set_group_lead("g1".into(), Some(kid.clone()), None).unwrap();
            assert_eq!(g.lead.as_deref(), Some(kid.as_str()));
            assert!(perms::sub_of(&perms::load(), &kid).is_none());
            // `crew group lead`'s request.
            match crate::client::rpc(set_lead("g1", Some(&kid2))).unwrap() {
                Event::Group { group } => assert_eq!(group.lead.as_deref(), Some(kid2.as_str())),
                other => panic!("{other:?}"),
            }
            assert!(perms::sub_of(&perms::load(), &kid2).is_none());
            assert!(perms::sub_of(&perms::load(), &kid).is_none(), "not a sub bot again once out of the lead");
            for id in [&lead, &kid, &kid2] {
                remove_agent(id).unwrap();
            }
        });
    }

    fn tm(name: &str, role: &str, cli: &str) -> crate::protocol::TeamMember {
        crate::protocol::TeamMember { name: name.into(), role: role.into(), cli: cli.into(), model: None, effort: None }
    }

    fn propose(members: Vec<crate::protocol::TeamMember>) -> Request {
        Request::TeamPropose { members, group: None }
    }

    fn pick_many(bot: &str, row: &str, options: &[&str]) {
        answer_choice(bot, row, vec![options.iter().map(|o| o.to_string()).collect()], vec![], vec![], false, vec![], vec![]).unwrap();
    }

    fn named(name: &str) -> Vec<String> {
        roster_vec().into_iter().filter(|a| a.name == name).map(|a| a.id).collect()
    }

    fn team_of(rx: &mut oneshot::Receiver<Outcome>) -> Outcome {
        eventually(Duration::from_secs(10), "no result", || !rx.is_empty());
        rx.try_recv().unwrap()
    }

    /// `crew team propose`: who may offer, what it may offer, and the room
    /// a group has. Bots the user made count for nothing.
    #[test]
    fn only_a_lead_offers_team_members_it_may_have() {
        paths::testing::with_home("mg-team-offer", || {
            let (lead, plain, kid, lead2) = (test_id("lead"), test_id("plain"), test_id("kid"), test_id("lead2"));
            for id in [&lead, &plain, &lead2] {
                fake_bot(id, "");
            }
            make_sub(&kid, &lead);
            crate::groups::save(&[group("g1", &[&lead, &plain, &kid], Some(&lead)), group("g2", &[&lead2], Some(&lead2))]).unwrap();
            let one = || propose(vec![tm("리뷰어", "PR을 리뷰해요", "claude")]);

            assert_eq!(deny_of(gate(&plain, one())), say::team_lead_only(true));
            assert_eq!(deny_of(gate(&kid, one())), say::sub_cannot_create(true));
            // A lead's own group, whatever the request names.
            let forged = Request::TeamPropose { members: vec![tm("리뷰어", "리뷰", "claude")], group: Some("g1".into()) };
            match gate(&lead2, forged) {
                Gate::Ask(Request::TeamPropose { group, .. }) => assert_eq!(group.as_deref(), Some("g2")),
                _ => panic!("not asked"),
            }
            assert!(matches!(gate(&lead, one()), Gate::Ask(Request::TeamPropose { group: Some(ref g), .. }) if g == "g1"));
            // The user makes bots directly; the terminal and the window are told so.
            assert_eq!(error_of(dispatch_here(one())), say::team_user_not_here(true));
            assert!(authorize(&Caller::Terminal, one()).is_ok());

            // What may be offered.
            let check = |members: Vec<crate::protocol::TeamMember>| deny_of(gate(&lead, propose(members)));
            assert_eq!(check(vec![]), say::team_count(true));
            assert_eq!(check((0..7).map(|n| tm(&format!("봇{n}"), "일", "claude")).collect()), say::team_count(true));
            for bad in ["a:b", "줄\n바꿈", "(추천)", "`x`", "아무도 만들지 않기", &"가".repeat(41)] {
                assert!(check(vec![tm(bad, "일", "claude")]).contains("팀원 이름"), "{bad:?}");
            }
            // Nothing that reads as "None of them": other spacing, punctuation,
            // case, or letters that look Latin.
            for bad in ["아무도  만들지 않기", "아무도 만들지 않기.", "아무도만들지않기", "NONE", "none-of-them", "N\u{043E}ne of them", "\u{FF2E}one", "Nobody", "...", "Ελένη"] {
                assert!(check(vec![tm(bad, "일", "claude")]).contains("팀원 이름"), "{bad:?}");
            }
            for good in ["Mary O'Neil", "리뷰어 2", "コーダー", "記録者", "Simone"] {
                assert!(member_name_ok(good), "{good:?}");
            }
            assert_eq!(check(vec![tm("리뷰어", "일", "claude"), tm("리뷰어", "일", "codex")]), say::member_name_twice("리뷰어", true));
            assert_eq!(check(vec![tm(&plain, "일", "claude")]), say::member_name_taken(&plain, true));
            assert_eq!(check(vec![tm("리뷰어", "  ", "claude")]), say::member_role("리뷰어", true));
            assert_eq!(check(vec![tm("리뷰어", "일", "bash -c x")]), say::member_cli("리뷰어", "bash -c x", true));
            let with = |model: Option<&str>, effort: Option<Effort>, cli: &str| {
                let mut m = tm("리뷰어", "일", cli);
                m.model = model.map(Into::into);
                m.effort = effort;
                gate(&lead, propose(vec![m]))
            };
            assert_eq!(deny_of(with(Some("gpt-9-turbo"), None, "claude")), say::member_model("리뷰어", "gpt-9-turbo", true));
            assert!(matches!(with(Some("opus"), Some(Effort::Max), "claude"), Gate::Ask(_)));
            assert_eq!(deny_of(with(None, Some(Effort::Max), "grok")), say::member_effort("리뷰어", Effort::Max, true));
            assert_eq!(deny_of(with(None, Some(Effort::Low), "gemini")), say::member_effort("리뷰어", Effort::Low, true));
            // A role is one line on the card.
            match gate(&lead, propose(vec![tm("리뷰어", "PR을\n리뷰`해요`", "claude")])) {
                Gate::Ask(Request::TeamPropose { members, .. }) => assert_eq!(members[0].role, "PR을 리뷰'해요'"),
                _ => panic!("not asked"),
            }

            // Room is team members a lead made, per group. Sub bots and bots
            // the user made take none of it.
            let w = World::now();
            assert_eq!(w.team_room("g1"), perms::MAX_TEAM_PER_GROUP);
            let users: Vec<String> = (0..3).map(|n| test_id(&format!("u{n}"))).collect();
            for u in &users {
                fake_bot(u, "");
                put_in(u, "g1").unwrap();
            }
            assert_eq!(World::now().team_room("g1"), perms::MAX_TEAM_PER_GROUP);
            let members: Vec<String> = (0..4).map(|n| test_id(&format!("m{n}"))).collect();
            for m in &members {
                fake_bot(m, "");
                put_in(m, "g1").unwrap();
                mark_member(&lead, m).unwrap();
            }
            assert_eq!(World::now().team_room("g1"), 2);
            let three = (0..3).map(|n| tm(&format!("새봇{n}"), "일", "claude")).collect();
            assert_eq!(check(three), say::team_no_room(2, true));
            let subs: Vec<String> = (0..12).map(|n| test_id(&format!("s{n}"))).collect();
            for s in &subs {
                make_sub(s, &lead);
                put_in(s, "g1").unwrap();
            }
            assert_eq!(World::now().team_room("g1"), 2, "sub bots take no team room");
            let two = (0..2).map(|n| tm(&format!("새봇{n}"), "일", "claude")).collect();
            assert!(matches!(gate(&lead, propose(two)), Gate::Ask(_)));
            let fifth = test_id("m4");
            fake_bot(&fifth, "");
            put_in(&fifth, "g1").unwrap();
            mark_member(&lead, &fifth).unwrap();
            assert_eq!(World::now().team_room("g1"), 1);
            assert_eq!(check((0..2).map(|n| tm(&format!("둘{n}"), "일", "claude")).collect()), say::team_no_room(1, true));
            let sixth = test_id("m5");
            fake_bot(&sixth, "");
            put_in(&sixth, "g1").unwrap();
            mark_member(&lead, &sixth).unwrap();
            assert_eq!(World::now().team_room("g1"), 0);
            assert_eq!(check(vec![tm("새봇", "일", "claude")]), say::team_no_room(0, true));
            assert!(matches!(gate(&lead, offer_subs(vec![so("조사", "일", "claude")])), Gate::Ask(_)), "a full team still allows a sub bot");
            assert_eq!(World::now().team_room("g2"), perms::MAX_TEAM_PER_GROUP, "another group has its own");
            for id in [&lead, &plain, &kid, &lead2, &fifth, &sixth].into_iter().chain(&users).chain(&members).chain(&subs) {
                remove_agent(id).unwrap();
            }
        });
    }

    /// A card Crew asked for a bot's request is not put off: a later yes would
    /// have nothing waiting to run.
    #[cfg(unix)]
    #[test]
    fn a_card_for_a_request_cannot_be_put_off() {
        paths::testing::with_home("mg-no-snooze", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            let id = test_id("made");
            let (_card, mut rx) = ask(&lead, add_req(&id), None).unwrap();
            let row = open_card(&lead).expect("no card").id;
            let later = unix_ms() as u64 + 3_600_000;
            assert!(snooze_choice(&lead, &row, Some(later), "later").is_err());
            let card = crate::transcript::choice_by_message(&lead, &row).unwrap().choice.unwrap();
            assert_eq!(card.snoozed_until, None);
            assert!(rx.try_recv().is_err(), "what waits on the card still waits");
            assert!(!asked().lock().unwrap().is_empty());
            close_stopped_cards(&lead);
            remove_agent(&lead).unwrap();
        });
    }

    /// A chat reset or a bot removed lets its open cards go: the request that
    /// waited is not left counting against a bot's few cards, or as one
    /// already asked.
    #[cfg(unix)]
    #[test]
    fn a_reset_or_a_removal_clears_the_cards_a_bot_had_open() {
        paths::testing::with_home("mg-reset-cards", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            let ids: Vec<String> = (0..MAX_OPEN_CARDS).map(|n| test_id(&format!("r{n}"))).collect();
            for id in &ids {
                ask(&lead, add_req(id), None).unwrap();
            }
            assert_eq!(open_cards(&lead).len(), MAX_OPEN_CARDS);
            reset_agent(&lead, false).unwrap();
            eventually(Duration::from_secs(10), "the cards stayed", || open_cards(&lead).is_empty());
            // The same request is asked again, and a full set of cards again.
            for id in &ids {
                ask(&lead, add_req(id), None).unwrap();
            }
            remove_agent(&lead).unwrap();
            eventually(Duration::from_secs(10), "the cards stayed", || open_cards(&lead).is_empty());
        });
    }

    /// The team card: Crew's own, one at a time; only what the user picks
    /// on it is made, once, as bots of the lead's group that stay; nothing
    /// on no, none, a close, a stop, a restart, or a lead that changed.
    #[test]
    fn a_team_card_makes_only_what_the_user_picked() {
        paths::testing::with_home("mg-team-card", || {
            let (lead, plain) = (test_id("lead"), test_id("plain"));
            fake_bot(&lead, "");
            fake_bot(&plain, "");
            let dir = paths::home_dir().join("team-dir").display().to_string();
            let mut g1 = group("g1", &[&lead, &plain], Some(&lead));
            g1.path = Some(dir.clone());
            crate::groups::save(&[g1]).unwrap();
            let three = || {
                let mut c = tm("코더", "기능을 만들어요", "codex");
                c.effort = Some(Effort::Low);
                propose(vec![tm("리뷰어", "PR을 리뷰해요", "claude"), tm("기록자", "회의록을 써요", "claude"), c])
            };

            let Gate::Ask(req) = gate(&lead, three()) else { panic!("not asked") };
            let (card_id, mut rx) = ask(&lead, req.clone(), None).unwrap();
            let row = open_card(&lead).expect("no card");
            let card = row.choice.clone().unwrap();
            assert_eq!(card.id, card_id);
            assert!(card.crew_only && is_manage_card(&card));
            let q = &card.questions[0];
            assert!(q.multi);
            assert_eq!(q.question, "누구를 팀원으로 만들까요?");
            assert!(card.title.as_deref().unwrap().starts_with("팀원 만들기"), "{:?}", card.title);
            assert!(card.about.as_deref().unwrap().contains("이 카드에 답하면 만드는 것도 승인한 거예요."));
            assert!(q.hint.as_deref().unwrap().contains("사용량을 써요"), "{:?}", q.hint);
            let labels: Vec<&str> = q.options.iter().map(|o| o.label.as_str()).collect();
            assert_eq!(labels, ["리뷰어", "기록자", "코더", "아무도 만들지 않기"]);
            assert_eq!(q.options[2].description.as_deref(), Some("기능을 만들어요 · Codex · 기본 모델 · low"));
            // A role that ends its sentence runs straight into its AI.
            let Some(TeamCard { options, .. }) = team_card(&lead, &propose(vec![tm("앱 개발자", "화면을 만들어요.", "claude")]), true) else { panic!("no card") };
            assert_eq!(options[0], "앱 개발자: 화면을 만들어요. Claude · 기본 모델");
            assert!(q.options.iter().all(|o| !o.recommended));
            // One card for it, and one team card at a time.
            assert!(ask(&lead, req.clone(), None).unwrap_err().contains("이미"));
            assert_eq!(ask(&lead, propose(vec![tm("다른", "일", "claude")]), None).unwrap_err(), say::team_card_open(true));
            // Nothing before the answer, and not by any other way.
            assert!(named("리뷰어").is_empty());
            assert!(matches!(&execute(&lead, req.clone(), true)[0], Event::Error { .. }));
            assert!(named("리뷰어").is_empty());
            // A card a bot asks with the same words is not Crew's.
            let mut own = card.clone();
            own.crew_only = false;
            assert!(!is_manage_card(&own));

            // The user picks two: those two are made, the third is not.
            pick_many(&lead, &row.id, &["A", "C"]);
            let got = team_of(&mut rx);
            let Some(Event::Team { made, failed, note }) = got.events.first() else { panic!("{got:?}") };
            assert!(failed.is_empty(), "{failed:?}");
            assert_eq!(made.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["리뷰어", "코더"]);
            assert!(named("기록자").is_empty(), "not picked, not made");
            for m in made {
                assert!(known_agent(&m.id));
                assert_eq!(group_at(&m.id).as_deref(), Some("g1"));
                let cfg = agent_config(&m.id).unwrap();
                assert_eq!(cfg.cwd.as_deref(), Some(dir.as_str()));
                assert!(!cfg.headless);
                let book = perms::load();
                assert!(perms::sub_of(&book, &m.id).is_none(), "not a sub bot");
                assert_eq!(book[&m.id].member.as_ref().unwrap().offered_by, lead);
                assert!(note.contains(&m.id));
            }
            let coder = agent_config(&made[1].id).unwrap();
            assert_eq!(coder.cmd, AgentCli::Codex.default_cmd());
            assert_eq!(coder.effort, Some(Effort::Low));
            assert_eq!(coder.role.as_deref(), Some("기능을 만들어요"));
            assert!(got.line.unwrap().contains("고르지 않은 팀원은 만들지 않았어요"));
            let made_ids: Vec<String> = made.iter().map(|m| m.id.clone()).collect();
            // Answered again: nothing more.
            assert!(pick_err(&lead, &row.id));
            std::thread::sleep(Duration::from_millis(200));
            assert_eq!(named("리뷰어").len(), 1);
            assert_eq!(named("기록자").len(), 0);
            // The made ones are plain bots of the group: the lead cannot remove them.
            assert_eq!(deny_of(gate(&lead, Request::RemoveAgent { id: made_ids[0].clone() })), say::not_its_sub(Action::Delete, &made_ids[0], true));

            // "None of them", alone or with others: nothing.
            let offer = || propose(vec![tm("검사자", "테스트를 돌려요", "claude"), tm("설계자", "구조를 잡아요", "claude")]);
            for picks in [&["C"][..], &["A", "C"][..]] {
                let Gate::Ask(req) = gate(&lead, offer()) else { panic!("not asked") };
                let (card_id, mut rx) = ask(&lead, req.clone(), None).unwrap();
                let row = open_card(&lead).unwrap();
                pick_many(&lead, &row.id, picks);
                let got = team_of(&mut rx);
                assert!(matches!(&got.events[0], Event::Error { message } if message.contains("고르지 않아서")), "{got:?}");
                assert_eq!(got.shown.as_deref(), Some("팀원을 만들지 않았어요."));
                assert!(got.line.as_deref().unwrap().contains("이어서 하세요"));
                assert!(!got.shown.as_deref().unwrap().contains("하세요"));
                let en = team_outcome(&card_id, &lead, &req, Ok(Event::Answered { text: String::new() }), false);
                assert_eq!(en.shown.as_deref(), Some("No team member was made."));
                assert!(en.line.as_deref().unwrap().contains("Carry on"));
                assert!(named("검사자").is_empty() && named("설계자").is_empty());
            }
            // Words the user typed on the card stay in what the bot hears.
            let Gate::Ask(req) = gate(&lead, offer()) else { panic!("not asked") };
            let (card_id, mut rx) = ask(&lead, req.clone(), None).unwrap();
            let row = open_card(&lead).unwrap();
            let none = row.choice.clone().unwrap().questions[0].options.last().unwrap().id.clone();
            answer_choice(
                &lead,
                &row.id,
                vec![vec![none]],
                vec![],
                vec!["더 있어요".into()],
                false,
                vec![],
                vec![],
            )
            .unwrap();
            let got = team_of(&mut rx);
            assert_eq!(got.shown.as_deref(), Some("팀원을 만들지 않았어요."));
            let heard = got.line.unwrap();
            assert!(heard.contains("이어서 하세요") && heard.contains("더 있어요"), "{heard}");
            assert!(!got.shown.as_deref().unwrap().contains("더 있어요"));
            let en = team_outcome(&card_id, &lead, &req, Ok(Event::Answered { text: String::new() }), false);
            assert_eq!(en.shown.as_deref(), Some("No team member was made."));
            assert!(en.line.unwrap().contains("The user wrote on the card: 더 있어요"));

            // The user stops the lead: closed, nothing made, the lead is not started.
            let Gate::Ask(req) = gate(&lead, offer()) else { panic!("not asked") };
            let (_, mut rx) = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            close_stopped_cards(&lead);
            let got = team_of(&mut rx);
            assert!(got.line.is_none());
            assert!(got.shown.is_none());
            assert!(pick_err(&lead, &row.id));
            assert!(named("검사자").is_empty());

            // A restart: the card left open is closed; a late answer makes nothing.
            let Gate::Ask(req) = gate(&lead, offer()) else { panic!("not asked") };
            let (card_id, rx) = ask(&lead, req.clone(), None).unwrap();
            drop(rx);
            asked().lock().unwrap().remove(&card_id);
            drop_ask(&card_id);
            close_leftover_cards(std::slice::from_ref(&lead));
            assert!(open_card(&lead).is_none(), "the card stayed open");
            let (card_id, rx) = ask(&lead, req, None).unwrap();
            drop(rx);
            asked().lock().unwrap().remove(&card_id);
            drop_ask(&card_id);
            let row = open_card(&lead).unwrap();
            pick_many(&lead, &row.id, &["A", "B"]);
            std::thread::sleep(Duration::from_millis(300));
            assert!(named("검사자").is_empty() && named("설계자").is_empty());

            // The lead changed before the answer: nothing made.
            let Gate::Ask(req) = gate(&lead, offer()) else { panic!("not asked") };
            let (_, mut rx) = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            crate::groups::update(|gs| {
                gs.iter_mut().find(|g| g.id == "g1").unwrap().lead = Some(plain.clone());
                Ok(())
            })
            .unwrap();
            pick_many(&lead, &row.id, &["A"]);
            let got = team_of(&mut rx);
            assert!(matches!(&got.events[0], Event::Error { message } if message.contains(&say::team_lead_moved(true))), "{got:?}");
            assert_eq!(
                got.shown.as_deref(),
                Some("카드를 띄운 뒤 대표나 그룹이 바뀌어서 팀원을 만들지 않았어요.")
            );
            assert!(got.line.as_deref().unwrap().contains("다시 제안하세요"));
            assert!(!got.shown.as_deref().unwrap().contains("하세요"));
            assert!(named("검사자").is_empty());
            crate::groups::update(|gs| {
                gs.iter_mut().find(|g| g.id == "g1").unwrap().lead = Some(lead.clone());
                Ok(())
            })
            .unwrap();

            // Room gone before the answer: refused as a whole.
            let Gate::Ask(req) = gate(&lead, offer()) else { panic!("not asked") };
            let (_, mut rx) = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            let fillers: Vec<String> = (0..3).map(|n| test_id(&format!("f{n}"))).collect();
            for f in &fillers {
                fake_bot(f, "");
                put_in(f, "g1").unwrap();
                mark_member(&lead, f).unwrap();
            }
            pick_many(&lead, &row.id, &["A", "B"]);
            let got = team_of(&mut rx);
            assert!(matches!(&got.events[0], Event::Error { message } if message.contains(&say::team_no_room(1, true))), "{got:?}");
            assert_eq!(got.shown.as_deref(), Some("그사이 팀원 자리가 모두 찼어요."));
            assert!(named("검사자").is_empty());
            for f in &fillers {
                remove_agent(f).unwrap();
            }

            // The command went away: the result comes to the lead as a message.
            let Gate::Ask(req) = gate(&lead, propose(vec![tm("검사자", "테스트를 돌려요", "claude")])) else { panic!("not asked") };
            let (card_id, rx) = ask(&lead, req, None).unwrap();
            left(&lead, &card_id, rx);
            let row = open_card(&lead).unwrap();
            pick_many(&lead, &row.id, &["A"]);
            eventually(Duration::from_secs(10), "the lead was not told", || {
                crate::transcript::messages(&lead).iter().any(|m| m.from == "crew" && m.text == "팀원 검사자를 만들었어요.")
            });
            let tester = named("검사자");
            assert_eq!(tester.len(), 1);
            let heard_id = tester[0].clone();
            eventually(Duration::from_secs(10), "the prompt was not written", || {
                std::fs::read_to_string(paths::home_dir().join("prompt")).ok().is_some_and(|prompt| prompt.contains("crew tell") && prompt.contains(&heard_id))
            });
            wait_idle(&lead);
            for id in made_ids.iter().chain(&tester).chain([&lead, &plain]) {
                remove_agent(id).unwrap();
            }
        });
    }

    fn so(name: &str, task: &str, cli: &str) -> crate::protocol::SubOffer {
        crate::protocol::SubOffer { name: name.into(), task: task.into(), cli: cli.into(), model: None, effort: None }
    }

    fn offer_subs(members: Vec<crate::protocol::SubOffer>) -> Request {
        Request::SubPropose { members, group: None }
    }

    /// Several sub bots on one card: only the ones the user picks are made.
    /// A name taken while the card waits stops that one bot, not the rest.
    #[test]
    fn several_sub_bots_are_picked_on_one_card() {
        paths::testing::with_home("mg-subs", || {
            let (lead, plain) = (test_id("lead"), test_id("plain"));
            fake_bot(&lead, "");
            fake_bot(&plain, "");
            crate::groups::save(&[group("g1", &[&lead, &plain], Some(&lead))]).unwrap();
            let one = || offer_subs(vec![so("조사", "문서를 읽어요", "claude")]);

            assert_eq!(deny_of(gate(&plain, one())), say::lead_only(Action::Create, true));
            assert_eq!(error_of(dispatch_here(one())), say::sub_user_not_here(true));
            let kid = test_id("kid");
            make_sub(&kid, &lead);
            put_in(&kid, "g1").unwrap();
            assert_eq!(deny_of(gate(&kid, one())), say::sub_cannot_create(true));

            // Refused before a card: nothing named, a name twice, a name already
            // here, a model Crew does not know, a model the maker may not give.
            assert_eq!(deny_of(gate(&lead, offer_subs(vec![]))), say::sub_count(true));
            assert_eq!(
                deny_of(gate(&lead, offer_subs(vec![so("조사", "일", "claude"), so("조사", "일", "codex")]))),
                say::sub_name_twice("조사", true)
            );
            let mut taken = cfg_of(&plain);
            taken.name = "조사".into();
            persist_config(&taken).unwrap();
            assert_eq!(deny_of(gate(&lead, one())), say::member_name_taken("조사", true));
            let mut same = add_req(&test_id("same"));
            if let Request::AddAgent { name, .. } = &mut same {
                *name = "조사".into();
            }
            let Gate::Ask(same) = gate(&lead, same) else { panic!("not asked") };
            let card = make_card(&lead, &same, true).unwrap();
            assert!(card.hint.contains("같은 이름의 봇이 이미 있어요."), "{}", card.hint);
            assert!(card.hint.contains(&settings::inline("조사")), "{}", card.hint);
            assert!(!card.hint.contains(&plain), "{}", card.hint);
            taken.name = plain.clone();
            persist_config(&taken).unwrap();
            assert_eq!(deny_of(gate(&lead, offer_subs(vec![so("조사", "  ", "claude")]))), say::sub_task("조사", true));

            let mut unknown = so("조사", "일", "claude");
            unknown.model = Some("gpt-9-turbo".into());
            assert_eq!(deny_of(gate(&lead, offer_subs(vec![unknown]))), say::sub_model("조사", "gpt-9-turbo", true));
            let mut capped = so("조사", "일", "claude");
            capped.model = Some("sonnet".into());
            let why = deny_of(gate(&lead, offer_subs(vec![capped, so("정리", "일", "claude")])));
            assert!(why.starts_with("조사: ") && why.contains("기본 모델"), "{why}");
            assert!(open_card(&lead).is_none());
            // One sub bot already (kid): three more are still offered.
            let three = vec![so("조사", "일", "claude"), so("정리", "일", "claude"), so("기록", "일", "claude")];
            assert!(matches!(gate(&lead, offer_subs(three)), Gate::Ask(_)));
            remove_agent(&kid).unwrap();

            // A group folder that holds keys is refused for every offered bot.
            let keys = Scratch::new();
            let ssh = keys.path().join(".ssh");
            std::fs::create_dir_all(&ssh).unwrap();
            crate::groups::update(|gs| {
                gs.iter_mut().find(|g| g.id == "g1").unwrap().path = Some(ssh.display().to_string());
                Ok(())
            })
            .unwrap();
            assert!(deny_of(gate(&lead, one())).contains("자격 증명"));
            crate::groups::update(|gs| {
                gs.iter_mut().find(|g| g.id == "g1").unwrap().path = None;
                Ok(())
            })
            .unwrap();

            // One card. Each option is the name, the job and the AI, and no id.
            let Gate::Ask(req) = gate(&lead, offer_subs(vec![so("조사", "문서를 읽어요", "claude"), so("정리", "결과를 정리해요", "codex")]))
            else {
                panic!("not asked")
            };
            let (_, mut rx) = ask(&lead, req.clone(), None).unwrap();
            let row = open_card(&lead).unwrap();
            let card = row.choice.clone().unwrap();
            assert!(card.crew_only && is_manage_card(&card) && card.questions[0].multi);
            assert_eq!(card.questions[0].question, "어떤 서브 봇을 만들까요?");
            assert!(card.title.as_deref().unwrap().starts_with("서브 봇 만들기"), "{:?}", card.title);
            let q = &card.questions[0];
            assert_eq!(q.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["조사", "정리", "아무도 만들지 않기"]);
            assert_eq!(q.options[0].description.as_deref(), Some("문서를 읽어요 · Claude · 기본 모델"));
            assert_eq!(q.options[1].description.as_deref(), Some("결과를 정리해요 · Codex · 기본 모델"));
            let on_card = format!("{:?} {:?}", q.hint, q.options);
            assert!(!on_card.contains(&kid), "{on_card}");
            assert_eq!(
                ask(&lead, offer_subs(vec![so("다른", "다른 일", "claude")]), None).unwrap_err(),
                say::sub_card_open(true)
            );
            // One bot, still the yes or no card.
            let single = add_req(&test_id("one"));
            let Gate::Ask(single) = gate(&lead, single) else { panic!("not asked") };
            let alone = make_card(&lead, &single, true).unwrap();
            assert_eq!(alone.question, "서브 봇을 만들까요?");
            assert!(alone.hint.contains("**이름** 이름 없음"));

            // The user picks one of the two.
            pick_many(&lead, &row.id, &["A"]);
            let got = team_of(&mut rx);
            let Some(Event::Subs { made, failed, note }) = got.events.first() else { panic!("{got:?}") };
            assert!(failed.is_empty(), "{failed:?}");
            assert_eq!(made.len(), 1);
            assert_eq!(made[0].name, "조사");
            assert!(note.contains(&made[0].id) && note.contains("crew tell"));
            assert!(got.line.as_deref().unwrap().contains(&made[0].id));
            assert_eq!(got.shown.as_deref(), Some("서브 봇 조사를 만들었어요."));
            assert!(!got.shown.as_deref().unwrap().contains(&made[0].id));
            assert!(named("정리").is_empty());
            let book = perms::load();
            assert_eq!(perms::sub_of(&book, &made[0].id).unwrap().task.as_deref(), Some("문서를 읽어요"));
            assert_eq!(perms::sub_of(&book, &made[0].id).unwrap().made_by, lead);
            assert!(agent_config(&made[0].id).unwrap().role.is_none());
            let made_id = made[0].id.clone();

            // A name taken while the card waits stops that bot. The other is made.
            let Gate::Ask(req) = gate(&lead, offer_subs(vec![so("기록", "회의록을 써요", "claude"), so("교정", "글을 고쳐요", "claude")]))
            else {
                panic!("not asked")
            };
            let (_, mut rx) = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            let filler = test_id("fill");
            make_sub(&filler, &lead);
            let mut taken_name = cfg_of(&filler);
            taken_name.name = "교정".into();
            persist_config(&taken_name).unwrap();
            put_in(&filler, "g1").unwrap();
            pick_many(&lead, &row.id, &["A", "B"]);
            let got = team_of(&mut rx);
            let Some(Event::Subs { made, failed, note }) = got.events.first() else { panic!("{got:?}") };
            assert_eq!(made.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["기록"]);
            assert_eq!(failed.len(), 1);
            assert_eq!(failed[0].name, "교정");
            assert!(failed[0].why.contains("이미 있어요"), "{}", failed[0].why);
            assert!(note.contains(&made[0].id) && note.contains("교정"));
            assert_eq!(got.shown.as_deref(), Some("서브 봇 기록을 만들었어요. '교정'은 만들지 못했어요."));
            assert_eq!(named("교정"), vec![filler.clone()]);

            for id in [&made_id, &made[0].id, &filler, &lead, &plain] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// Thirty sub bots fit on one card. The badge past Z is 27, not A again,
    /// and a model picked on that row is that bot's, not the first one's.
    /// Twelve picked together are all made.
    #[test]
    fn many_sub_bots_fit_on_one_card() {
        paths::testing::with_home("mg-subs-many", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            let thirty: Vec<_> = (0..30).map(|n| so(&format!("봇{n:02}"), "일", "claude")).collect();
            let Gate::Ask(req) = gate(&lead, offer_subs(thirty)) else { panic!("not asked") };
            let (_, mut rx) = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            let q = row.choice.clone().unwrap().questions[0].clone();
            assert_eq!(q.options.len(), 31, "thirty bots and make-none");
            let ids: Vec<_> = q.options.iter().map(|o| o.id.clone()).collect();
            let mut uniq = ids.clone();
            uniq.sort();
            uniq.dedup();
            assert_eq!(uniq.len(), ids.len(), "option ids collide: {ids:?}");
            for (i, o) in q.options.iter().enumerate() {
                assert_eq!(o.id, crate::choice::letter_id(i));
            }
            assert_eq!(q.options[0].id, "A");
            assert_eq!(q.options[26].id, "27");
            assert_eq!(q.options[26].label, "봇26");
            pick_spawn(&lead, &row.id, &["A", "27"], &[("A", "opus", "high"), ("27", "haiku", "")]);
            let got = team_of(&mut rx);
            let Some(Event::Subs { made, failed, .. }) = got.events.first() else { panic!("{got:?}") };
            assert!(failed.is_empty(), "{failed:?}");
            assert_eq!(made.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["봇00", "봇26"]);
            assert_eq!(agent_config(&made[0].id).unwrap().model.as_deref(), Some("opus"));
            assert_eq!(agent_config(&made[1].id).unwrap().model.as_deref(), Some("haiku"));
            assert!(named("봇01").is_empty(), "A did not make the second bot");
            for m in made {
                remove_agent(&m.id).unwrap();
            }

            let twelve: Vec<_> = (0..12).map(|n| so(&format!("열{n:02}"), "일", "claude")).collect();
            let Gate::Ask(req) = gate(&lead, offer_subs(twelve)) else { panic!("not asked") };
            let (_, mut rx) = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            let opts = row.choice.clone().unwrap().questions[0].options.clone();
            assert!(opts.last().unwrap().exclusive);
            let picked: Vec<String> = opts.iter().filter(|o| !o.exclusive).map(|o| o.id.clone()).collect();
            assert_eq!(picked.len(), 12);
            let refs: Vec<&str> = picked.iter().map(String::as_str).collect();
            pick_many(&lead, &row.id, &refs);
            let got = team_of(&mut rx);
            let Some(Event::Subs { made, failed, .. }) = got.events.first() else { panic!("{got:?}") };
            assert!(failed.is_empty(), "{failed:?}");
            assert_eq!(made.len(), 12);
            assert_eq!(made.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), (0..12).map(|n| format!("열{n:02}")).collect::<Vec<_>>());
            for m in made {
                remove_agent(&m.id).unwrap();
            }
            remove_agent(&lead).unwrap();
        });
    }

    /// Two cards answered together make each chosen bot once. A name on both
    /// is made once; the other card hears that the name is taken.
    #[test]
    fn two_cards_answered_together_make_each_bot_once() {
        paths::testing::with_home("mg-subs-two", || {
            let (lead, lead2) = (test_id("lead"), test_id("lead2"));
            fake_bot(&lead, "");
            fake_bot(&lead2, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead)), group("g2", &[&lead2], Some(&lead2))]).unwrap();
            let Gate::Ask(a) = gate(&lead, offer_subs(vec![so("하나", "일", "claude"), so("겹침", "일", "claude")])) else { panic!("not asked") };
            let Gate::Ask(b) = gate(&lead2, offer_subs(vec![so("둘", "일", "claude"), so("겹침", "일", "claude")])) else { panic!("not asked") };
            let (_, mut rx1) = ask(&lead, a, None).unwrap();
            let (_, mut rx2) = ask(&lead2, b, None).unwrap();
            let row1 = open_card(&lead).unwrap();
            let row2 = open_card(&lead2).unwrap();
            pick_many(&lead, &row1.id, &["A", "B"]);
            pick_many(&lead2, &row2.id, &["A", "B"]);
            let g1 = team_of(&mut rx1);
            let g2 = team_of(&mut rx2);
            let failed = |got: &Outcome| match &got.events[0] {
                Event::Subs { failed, .. } => failed.clone(),
                other => panic!("not subs: {other:?}"),
            };
            let made = |got: &Outcome| match &got.events[0] {
                Event::Subs { made, .. } => made.clone(),
                other => panic!("not subs: {other:?}"),
            };
            let mut all_failed = failed(&g1);
            all_failed.extend(failed(&g2));
            let mut all_made = made(&g1);
            all_made.extend(made(&g2));
            assert_eq!(all_failed.len(), 1, "{all_failed:?}");
            assert_eq!(all_failed[0].name, "겹침");
            assert!(all_failed[0].why.contains("이미 있어요"), "{}", all_failed[0].why);
            assert_eq!(named("하나").len(), 1);
            assert_eq!(named("둘").len(), 1);
            assert_eq!(named("겹침").len(), 1);
            assert_eq!(all_made.len(), 3);
            for id in named("하나").iter().chain(&named("둘")).chain(&named("겹침")).chain([&lead, &lead2]) {
                remove_agent(id).unwrap();
            }
        });
    }

    /// "Make no one" is a mark on the option, not words the window compares.
    /// An answer that still sends it with a bot makes no one.
    #[test]
    fn a_make_none_option_stands_alone() {
        paths::testing::with_home("mg-subs-alone", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            let Gate::Ask(req) = gate(&lead, offer_subs(vec![so("조사", "문서를 읽어요", "claude"), so("정리", "결과를 정리해요", "codex")]))
            else {
                panic!("not asked")
            };
            let (card_id, mut rx) = ask(&lead, req.clone(), None).unwrap();
            let row = open_card(&lead).unwrap();
            let opts = row.choice.clone().unwrap().questions[0].options.clone();
            assert!(opts.last().unwrap().exclusive, "make-none is marked");
            assert!(opts[..opts.len() - 1].iter().all(|o| !o.exclusive));
            let none = opts.last().unwrap().id.clone();
            pick_many(&lead, &row.id, &["A", &none]);
            let got = team_of(&mut rx);
            let Some(Event::Error { message }) = got.events.first() else { panic!("{got:?}") };
            assert!(message.contains("고르지 않아서"), "{message}");
            assert_eq!(got.shown.as_deref(), Some("서브 봇을 만들지 않았어요."));
            assert!(got.line.as_deref().unwrap().contains("이어서 하세요"));
            assert!(!got.shown.as_deref().unwrap().contains("하세요"));
            let en = sub_outcome(&card_id, &lead, &req, None, Ok(Event::Answered { text: String::new() }), false);
            assert_eq!(en.shown.as_deref(), Some("No sub bot was made."));
            assert!(en.line.as_deref().unwrap().contains("Carry on"));
            assert!(named("조사").is_empty() && named("정리").is_empty());
            assert!(!got.noted);

            let Gate::Ask(team) = gate(&lead, propose(vec![tm("리뷰어", "PR을 봐요", "claude")])) else { panic!("not asked") };
            let _ = ask(&lead, team, None).unwrap();
            let row = open_card(&lead).unwrap();
            let opts = row.choice.unwrap().questions[0].options.clone();
            assert!(opts.last().unwrap().exclusive, "a team card marks it too");
            assert!(!opts[0].exclusive);
            remove_agent(&lead).unwrap();
        });
    }

    /// Saying no twice leaves two chat lines. A card is not that line, so the
    /// second "서브 봇을 만들지 않았어요." stays. The instruction stays with the bot.
    #[test]
    fn two_sub_cards_in_a_row_both_say_nobody_was_made() {
        paths::testing::with_home("mg-subs-twice", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            let decline = || {
                let Gate::Ask(req) = gate(&lead, offer_subs(vec![so("조사", "문서를 읽어요", "claude")])) else {
                    panic!("not asked")
                };
                let (card_id, rx) = ask(&lead, req, None).unwrap();
                left(&lead, &card_id, rx);
                let row = open_card(&lead).unwrap();
                let none = row
                    .choice
                    .as_ref()
                    .unwrap()
                    .questions[0]
                    .options
                    .iter()
                    .find(|o| o.label.starts_with(TEAM_NONE[0]))
                    .expect("the make-none option")
                    .id
                    .clone();
                pick_many(&lead, &row.id, &[&none]);
            };
            let said = || {
                crate::transcript::messages(&lead)
                    .into_iter()
                    .filter(|m| m.from == "crew" && m.choice.is_none() && m.text == "서브 봇을 만들지 않았어요.")
                    .count()
            };
            decline();
            eventually(Duration::from_secs(10), "the first line was not written", || said() == 1);
            wait_idle(&lead);
            decline();
            eventually(Duration::from_secs(10), "the second line was not written", || said() == 2);
            eventually(Duration::from_secs(10), "the bot did not hear it", || {
                std::fs::read_to_string(paths::home_dir().join("prompt")).ok().is_some_and(|prompt| prompt.contains("이어서 하세요"))
            });
            let crew: Vec<String> = crate::transcript::messages(&lead)
                .into_iter()
                .filter(|m| m.from == "crew" && m.choice.is_none())
                .map(|m| m.text)
                .collect();
            assert_eq!(crew.iter().filter(|t| t.as_str() == "서브 봇을 만들지 않았어요.").count(), 2, "{crew:?}");
            assert!(crew.iter().all(|t| !t.contains("하세요") && !t.contains("마세요") && !t.contains(&lead)), "{crew:?}");
            wait_idle(&lead);
            remove_agent(&lead).unwrap();
        });
    }

    /// The folder on the card is part of what is checked again. A group
    /// folder that moves while the card waits is not where the bot is made.
    #[test]
    fn a_changed_folder_is_not_where_a_waited_sub_bot_is_made() {
        paths::testing::with_home("mg-subs-folder", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            let dir = Scratch::new();
            let first = dir.path().join("first");
            let next = dir.path().join("next");
            std::fs::create_dir(&first).unwrap();
            std::fs::create_dir(&next).unwrap();
            let mut g1 = group("g1", &[&lead], Some(&lead));
            g1.path = Some(first.display().to_string());
            crate::groups::save(&[g1]).unwrap();
            let Gate::Ask(req) = gate(&lead, offer_subs(vec![so("조사", "문서를 읽어요", "claude")])) else { panic!("not asked") };
            let (_, mut rx) = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            crate::groups::update(|gs| {
                gs.iter_mut().find(|g| g.id == "g1").unwrap().path = Some(next.display().to_string());
                Ok(())
            })
            .unwrap();
            pick_many(&lead, &row.id, &["A"]);
            let got = team_of(&mut rx);
            let Some(Event::Subs { made, failed, .. }) = got.events.first() else { panic!("{got:?}") };
            assert!(made.is_empty(), "{made:?}");
            assert_eq!(failed.len(), 1);
            assert!(failed[0].why.contains("달라져서"), "{}", failed[0].why);
            assert!(named("조사").is_empty());
            remove_agent(&lead).unwrap();
        });
    }

    /// A sub bot that starts on a key from Settings says so on its own line.
    /// One that does not stays quiet about keys.
    #[test]
    fn a_keyed_sub_bot_says_so_on_its_own_line() {
        paths::testing::with_home("mg-subs-key", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            crate::fallback::save(&[crate::fallback::Candidate {
                cli: "claude".into(),
                key: "TESTKEY".into(),
                ..Default::default()
            }])
            .unwrap();
            let Gate::Ask(req) = gate(
                &lead,
                offer_subs(vec![so("조사", "문서를 읽어요", "claude"), so("정리", "결과를 정리해요", "codex")]),
            ) else {
                panic!("not asked")
            };
            let _ = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            let opts = row.choice.unwrap().questions[0].options.clone();
            let survey = opts[0].description.as_deref().unwrap_or("");
            let tidy = opts[1].description.as_deref().unwrap_or("");
            assert!(survey.contains("설정에 등록한 키로 시작해요"), "{survey}");
            assert!(!tidy.contains("키로 시작"), "{tidy}");
            remove_agent(&lead).unwrap();
        });
    }

    fn pick_spawn(bot: &str, row: &str, options: &[&str], picks: &[(&str, &str, &str)]) {
        let spawn = picks
            .iter()
            .map(|(id, model, effort)| crate::protocol::SpawnPick {
                id: (*id).into(),
                model: Some((*model).into()),
                effort: Some((*effort).into()),
            })
            .collect();
        let answers = vec![options.iter().map(|o| o.to_string()).collect()];
        super::super::answer_choice_by(bot, row, answers, vec![], vec![], false, vec![], vec![], None, "", spawn).unwrap();
    }

    fn outcomes_of(bot: &str, card: &str) -> Vec<Option<crate::protocol::SpawnEnd>> {
        let (_, _, card) = crate::transcript::choice_by_id(card).filter(|(a, _, _)| a == bot).unwrap();
        card.questions[0].options.iter().filter_map(|o| o.spawn.as_ref()).map(|s| s.outcome.clone()).collect()
    }

    /// The user's model and effort are what the bot is made on, whatever the
    /// maker may give. A value its AI does not take stops that bot alone.
    #[test]
    fn a_spawn_card_makes_bots_on_what_the_user_picked() {
        paths::testing::with_home("mg-spawn-pick", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            let members = vec![so("조사", "문서를 읽어요", "claude"), so("정리", "결과를 정리해요", "codex"), so("기록", "적어요", "claude")];
            let Gate::Ask(req) = gate(&lead, offer_subs(members)) else { panic!("not asked") };
            let (card_id, mut rx) = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            let card = row.choice.clone().unwrap();
            let q = &card.questions[0];
            assert!(q.selected.is_empty(), "an old window must not approve on Enter");
            assert!(q.spawn_facts.is_some());
            let faces: Vec<_> = q.options.iter().filter_map(|o| o.spawn.clone()).collect();
            assert_eq!(faces.len(), 3);
            let card_id_row = card.id.clone();
            pick_spawn(&lead, &row.id, &["A", "B", "C"], &[("A", "opus", "high"), ("B", "", "bogus"), ("C", "haiku", "")]);
            let got = team_of(&mut rx);
            let Some(Event::Subs { made, failed, .. }) = got.events.first() else { panic!("{got:?}") };
            assert_eq!(made.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["조사", "기록"]);
            assert_eq!(failed.len(), 1);
            assert!(failed[0].why.contains("bogus"), "{}", failed[0].why);
            let survey = agent_config(&made[0].id).unwrap();
            assert_eq!(survey.model.as_deref(), Some("opus"));
            assert_eq!(survey.effort, Some(Effort::High));
            assert_eq!(survey.avatar_shape.map(|s| s.as_str().to_string()), Some(faces[0].shape.clone()));
            assert_eq!(agent_config(&made[1].id).unwrap().model.as_deref(), Some("haiku"));
            let _ = card_id_row;
            let ends = outcomes_of(&lead, &card_id);
            assert!(matches!(ends[0], Some(crate::protocol::SpawnEnd::Made { .. })), "{ends:?}");
            assert!(matches!(&ends[1], Some(crate::protocol::SpawnEnd::Failed { why }) if why == "이 AI가 받지 않는 노력이에요." && !why.contains("--") && !why.contains(&lead)), "{ends:?}");
            for m in made {
                remove_agent(&m.id).unwrap();
            }
            remove_agent(&lead).unwrap();
        });
    }

    /// One sub bot's card: the user's pick, an unknown model refused, and only
    /// the ones picked are made.
    #[test]
    fn a_single_spawn_card_takes_the_pick_and_refuses_an_unknown_model() {
        paths::testing::with_home("mg-spawn-one", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            let ask_one = |id: &str| {
                let Gate::Ask(req) = gate(&lead, add_req(id)) else { panic!("not asked") };
                let (card_id, rx) = ask(&lead, req, None).unwrap();
                (card_id, rx, open_card(&lead).unwrap())
            };
            let bad = test_id("bad");
            let (card_id, mut rx, row) = ask_one(&bad);
            pick_spawn(&lead, &row.id, &["A"], &[("A", "gpt-9-turbo", "")]);
            let got = outcome(&mut rx);
            assert!(failed_with(&got).contains("gpt-9-turbo"), "{got:?}");
            assert!(agent_config(&bad).is_none());
            assert!(matches!(&outcomes_of(&lead, &card_id)[0], Some(crate::protocol::SpawnEnd::Failed { why }) if why == "이 AI가 받지 않는 모델이에요." && !why.contains("--") && !why.contains(&lead) && !why.contains(&bad)));

            let good = test_id("good");
            let (card_id, mut rx, row) = ask_one(&good);
            pick_spawn(&lead, &row.id, &["A"], &[("A", "sonnet", "low")]);
            let got = outcome(&mut rx);
            assert!(matches!(got.events.first(), Some(Event::Ok)), "{got:?}");
            let cfg = agent_config(&good).unwrap();
            assert_eq!((cfg.model.as_deref(), cfg.effort), (Some("sonnet"), Some(Effort::Low)));
            assert!(matches!(outcomes_of(&lead, &card_id)[0], Some(crate::protocol::SpawnEnd::Made { .. })));
            remove_agent(&good).unwrap();
            remove_agent(&lead).unwrap();
        });
    }

    /// The card says which pick starts on a key, and the key list is checked
    /// again for the pick, not for what was offered.
    #[test]
    fn a_spawn_card_checks_the_key_of_the_picked_model() {
        paths::testing::with_home("mg-spawn-key", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            let keyed = |key: &str| {
                crate::fallback::save(&[crate::fallback::Candidate {
                    cli: "claude".into(),
                    key: key.into(),
                    model: "opus".into(),
                    ..Default::default()
                }])
                .unwrap();
            };
            keyed("FIRST");
            let mut offer = so("조사", "일", "claude");
            offer.model = None;
            let run = |picked: &str, expect_made: bool| {
                keyed("FIRST");
                let Gate::Ask(req) = gate(&lead, offer_subs(vec![offer.clone()])) else { panic!("not asked") };
                let (_, mut rx) = ask(&lead, req, None).unwrap();
                let row = open_card(&lead).unwrap();
                let spec = row.choice.clone().unwrap().questions[0].options[0].spawn.clone().unwrap();
                assert_eq!(spec.key.and_then(|k| k.model).as_deref(), Some("opus"));
                keyed("SECOND");
                pick_spawn(&lead, &row.id, &["A"], &[("A", picked, "")]);
                let got = team_of(&mut rx);
                let Some(Event::Subs { made, failed, .. }) = got.events.first() else { panic!("{got:?}") };
                assert_eq!(!made.is_empty(), expect_made, "{picked}: {failed:?}");
                for m in made {
                    remove_agent(&m.id).unwrap();
                }
            };
            run("opus", false);
            run("haiku", true);
            remove_agent(&lead).unwrap();
        });
    }

    /// A spawn card is Crew's own: no bot is handed it, so no bot answers it
    /// or picks its models.
    #[test]
    fn a_spawn_card_cannot_be_handed_to_a_bot() {
        paths::testing::with_home("mg-spawn-hand", || {
            let (lead, mate) = (test_id("lead"), test_id("mate"));
            fake_bot(&lead, "");
            fake_bot(&mate, "");
            crate::groups::save(&[group("g1", &[&lead, &mate], Some(&lead))]).unwrap();
            let Gate::Ask(req) = gate(&lead, offer_subs(vec![so("조사", "일", "claude")])) else { panic!("not asked") };
            let _ = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            let why = super::super::hand_off_choice(&lead, &row.id, &mate, "").unwrap_err().to_string();
            assert!(why.contains("only you"), "{why}");
            remove_agent(&mate).unwrap();
            remove_agent(&lead).unwrap();
        });
    }

    /// The particle follows the last name. 기록 ends in a consonant, 정리 in a vowel.
    #[test]
    fn a_made_line_matches_the_last_name() {
        assert_eq!(
            user_made_line(&["조사".into(), "기록".into()], &[], true),
            "서브 봇 '조사', '기록'을 만들었어요."
        );
        assert_eq!(
            user_made_line(&["조사".into(), "정리".into()], &[], true),
            "서브 봇 '조사', '정리'를 만들었어요."
        );
        assert_eq!(
            user_made_line(&["기록".into()], &["교정".into(), "조사".into()], true),
            "서브 봇 기록을 만들었어요. '교정', '조사'는 만들지 못했어요."
        );
    }

    fn set_model(id: &str, model: Option<&str>) {
        let mut cfg = cfg_of(id);
        cfg.model = model.map(str::to_string);
        persist_config(&cfg).unwrap();
    }

    fn card_why(bot: &str, card: &str) -> String {
        match outcomes_of(bot, card).into_iter().flatten().next() {
            Some(crate::protocol::SpawnEnd::Failed { why }) => why,
            other => panic!("not a failure: {other:?}"),
        }
    }

    /// While the card waits the maker's model moves. The card says so in one
    /// short line. The bot still hears which model, and whose.
    #[test]
    fn a_spawn_card_says_the_maker_changed_when_its_model_moves() {
        paths::testing::with_home("mg-spawn-maker", || {
            let lead = test_id("lead");
            fake_bot(&lead, "");
            crate::groups::save(&[group("g1", &[&lead], Some(&lead))]).unwrap();
            let offered = |model: &str| {
                let mut one = so("조사", "일", "claude");
                one.model = Some(model.into());
                one
            };
            let check = |why: &str, heard: &str| {
                assert_eq!(why, "그사이 만드는 봇의 설정이 바뀌었어요.");
                assert!(!why.contains(&lead) && !why.contains("--"), "{why}");
                assert!(heard.contains(&lead) && heard.contains("--model"), "{heard}");
            };

            set_model(&lead, Some("opus"));
            let id = test_id("one");
            let mut req = add_req(&id);
            if let Request::AddAgent { model, .. } = &mut req {
                *model = Some("opus".into());
            }
            let Gate::Ask(req) = gate(&lead, req) else { panic!("not asked") };
            let (card_id, mut rx) = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            set_model(&lead, Some("haiku"));
            pick(&lead, &row.id, "A");
            let got = outcome(&mut rx);
            check(&card_why(&lead, &card_id), failed_with(&got));
            assert_eq!(got.shown.as_deref(), Some("그사이 만드는 봇의 설정이 바뀌었어요."));
            let heard = got.line.as_deref().unwrap();
            assert!(heard.contains(&lead) && heard.contains("--model") && !got.shown.as_deref().unwrap().contains(&lead), "{heard}");
            assert!(agent_config(&id).is_none());

            set_model(&lead, Some("opus"));
            let Gate::Ask(req) = gate(&lead, offer_subs(vec![offered("opus"), so("정리", "일", "claude")])) else { panic!("not asked") };
            let (card_id, mut rx) = ask(&lead, req, None).unwrap();
            let row = open_card(&lead).unwrap();
            set_model(&lead, Some("haiku"));
            pick_many(&lead, &row.id, &["A"]);
            let got = team_of(&mut rx);
            let Some(Event::Subs { made, failed, note }) = got.events.first() else { panic!("{got:?}") };
            assert!(made.is_empty(), "{made:?}");
            check(&card_why(&lead, &card_id), &failed[0].why);
            assert!(note.contains(&lead) && note.contains("--model"), "{note}");
            assert_eq!(got.shown.as_deref(), Some("그사이 만드는 봇의 설정이 바뀌었어요."));
            assert_eq!(got.line.as_deref(), Some(note.as_str()));
            remove_agent(&lead).unwrap();
        });
    }

    /// Every kind the card can show is a fixed sentence. None names a bot or a flag.
    #[test]
    fn a_spawn_failure_on_the_card_names_neither_a_bot_nor_a_flag() {
        let id = "bot-mwcu29xm";
        let cases = [
            (say::sub_model("조사", "gpt-9", true), true, "이 AI가 받지 않는 모델이에요."),
            (say::sub_model("조사", "gpt-9", false), false, "This AI does not take that model."),
            (say::sub_effort_word("조사", "bogus", true), true, "이 AI가 받지 않는 노력이에요."),
            (say::sub_effort("조사", Effort::High, false), false, "This AI does not take that effort."),
            (say::member_name_taken("조사", true), true, "같은 이름의 봇이 이미 있어요."),
            (say::member_name_taken("조사", false), false, "A bot with this name is already here."),
            (say::team_no_room(0, true), true, "그사이 팀원 자리가 모두 찼어요."),
            (say::team_no_room(1, false), false, "All team-member spots filled while this waited."),
            (say::model_cap(id, Some("opus"), true), true, "그사이 만드는 봇의 설정이 바뀌었어요."),
            (say::model_cap(id, None, false), false, "The settings of the bot that makes it changed while this waited."),
            (say::effort_cap(id, Some(Effort::High), true), true, "그사이 만드는 봇의 설정이 바뀌었어요."),
            (say::effort_cap(id, None, false), false, "The settings of the bot that makes it changed while this waited."),
            (card_moved(true), true, "그사이 폴더나 API 키가 바뀌었어요."),
            (say::folder_cap(id, false), false, "The folder or API key changed while this waited."),
            (
                "키나 자격 증명이 있는 폴더(.ssh, .aws, Crew 데이터 폴더 등)는 봇의 작업 폴더로 할 수 없어요.".into(),
                true,
                "그사이 폴더나 API 키가 바뀌었어요.",
            ),
            (format!("봇 {id}을 만들지 못했어요. --cmd를 확인하세요."), true, "만드는 중에 오류가 났어요."),
            (format!("could not make {id}: leave --cwd out"), false, "Something went wrong while making it."),
        ];
        for (why, ko, want) in cases {
            let shown = user_why(&why, ko);
            assert_eq!(shown, want, "{why}");
            assert!(!shown.contains(id) && !shown.contains("--") && !shown.contains("조사"), "{shown} from {why}");
        }
    }

    #[test]
    fn a_team_line_the_user_reads_names_only() {
        assert_eq!(
            team_shown(&["리뷰어".into(), "코더".into()], &[], true),
            "팀원 '리뷰어', '코더'를 만들었어요."
        );
        assert_eq!(
            team_shown(&["검사자".into()], &[], true),
            "팀원 검사자를 만들었어요."
        );
        assert_eq!(
            team_shown(&["API 조사".into()], &[], true),
            "팀원 API 조사를 만들었어요."
        );
        assert_eq!(
            team_shown(&["1:1 문의 사진".into()], &[], true),
            "팀원 1:1 문의 사진을 만들었어요."
        );
        assert_eq!(
            team_shown(&[], &["코더".into()], true),
            "고른 팀원을 만들지 못했어요."
        );
        assert_eq!(
            team_shown(&["기록".into()], &["교정".into(), "조사".into()], true),
            "팀원 기록을 만들었어요. '교정', '조사'는 만들지 못했어요."
        );
        assert_eq!(
            team_shown(&["리뷰어".into(), "코더".into()], &[], false),
            "Made the team members '리뷰어', '코더'."
        );
        assert_eq!(
            team_shown(&["검사자".into()], &[], false),
            "Made the team member 검사자."
        );
        assert_eq!(
            team_shown(&[], &["코더".into()], false),
            "The picked team members could not be made."
        );
        assert_eq!(
            team_shown(&["기록".into()], &["교정".into()], false),
            "Made '기록'. Could not make '교정'."
        );
        for line in [
            team_shown(&["리뷰어".into(), "코더".into()], &["조사".into()], true),
            team_shown(&["리뷰어".into()], &[], false),
            team_shown(&[], &["코더".into()], true),
        ] {
            assert!(
                !line.contains("crew ") && !line.contains('`') && !line.contains("--"),
                "{line}"
            );
        }
    }

    #[test]
    fn a_card_result_the_user_reads_names_the_bot_only() {
        paths::testing::with_home("mg-shown-done", || {
            let photo = test_id("photo");
            let api = test_id("api");
            let kid = test_id("kid");
            persist_config(&AgentConfig::new(
                photo.clone(),
                "1:1 문의 사진".into(),
                vec!["echo".into()],
                None,
            ))
            .unwrap();
            persist_config(&AgentConfig::new(
                api.clone(),
                "API 조사".into(),
                vec!["echo".into()],
                None,
            ))
            .unwrap();
            persist_config(&AgentConfig::new(
                kid.clone(),
                kid.clone(),
                vec!["echo".into()],
                None,
            ))
            .unwrap();
            let mut back = group("g-back", &[&photo], None);
            back.name = "백엔드".into();
            let bare = group("g-bare", &[&api], None);
            crate::groups::save(&[back, bare]).unwrap();
            let plain = |text: &str| {
                assert!(
                    !text.contains("crew ") && !text.contains('`') && !text.contains("--"),
                    "{text}"
                );
                assert!(
                    !text.contains(&photo)
                        && !text.contains(&api)
                        && !text.contains("g-back")
                        && !text.contains("g-bare"),
                    "{text}"
                );
            };
            let set = |id: &str| set_req(id);
            assert_eq!(
                shown_for_done(&set(&photo), None, None, true).unwrap(),
                "1:1 문의 사진의 설정을 바꿨어요."
            );
            assert_eq!(
                shown_for_done(&set(&api), None, None, true).unwrap(),
                "API 조사의 설정을 바꿨어요."
            );
            assert_eq!(
                shown_for_done(&set(&kid), None, None, true).unwrap(),
                "봇의 설정을 바꿨어요."
            );
            assert_eq!(
                shown_for_done(&set(&photo), None, None, false).unwrap(),
                "Changed the settings of 1:1 문의 사진."
            );
            assert_eq!(
                shown_for_done(&set(&kid), None, None, false).unwrap(),
                "Changed the bot's settings."
            );
            let remove = |id: &str| Request::RemoveAgent { id: id.into() };
            assert_eq!(
                shown_for_done(&remove(&photo), Some("1:1 문의 사진"), None, true).unwrap(),
                "1:1 문의 사진을 지웠어요."
            );
            assert_eq!(
                shown_for_done(&remove(&api), Some("API 조사"), None, true).unwrap(),
                "API 조사를 지웠어요."
            );
            assert_eq!(
                shown_for_done(&remove(&kid), None, None, true).unwrap(),
                "봇을 지웠어요."
            );
            assert_eq!(
                shown_for_done(&remove(&photo), Some("1:1 문의 사진"), None, false).unwrap(),
                "Removed 1:1 문의 사진."
            );
            assert_eq!(
                shown_for_done(&remove(&kid), None, None, false).unwrap(),
                "Removed the bot."
            );
            let reset = |id: &str| Request::Reset {
                agent: id.into(),
                drop_routines: false,
            };
            assert_eq!(
                shown_for_done(&reset(&photo), None, None, true).unwrap(),
                "1:1 문의 사진의 대화를 새로 시작했어요."
            );
            assert_eq!(
                shown_for_done(&reset(&api), None, None, true).unwrap(),
                "API 조사의 대화를 새로 시작했어요."
            );
            assert_eq!(
                shown_for_done(&reset(&kid), None, None, true).unwrap(),
                "봇의 대화를 새로 시작했어요."
            );
            assert_eq!(
                shown_for_done(&reset(&photo), None, None, false).unwrap(),
                "Started 1:1 문의 사진's chat over."
            );
            assert_eq!(
                shown_for_done(&reset(&kid), None, None, false).unwrap(),
                "Started the bot's chat over."
            );
            let join = |id: &str, group: &str| Request::GroupMember {
                bot: id.into(),
                group: Some(group.into()),
            };
            let leave = |id: &str| Request::GroupMember {
                bot: id.into(),
                group: None,
            };
            assert_eq!(
                shown_for_done(&join(&photo, "g-back"), None, None, true).unwrap(),
                "1:1 문의 사진을 '백엔드'에 넣었어요."
            );
            assert_eq!(
                shown_for_done(&join(&api, "g-back"), None, None, true).unwrap(),
                "API 조사를 '백엔드'에 넣었어요."
            );
            assert_eq!(
                shown_for_done(&join(&photo, "g-bare"), None, None, true).unwrap(),
                "1:1 문의 사진을 그룹에 넣었어요."
            );
            assert_eq!(
                shown_for_done(&join(&kid, "g-back"), None, None, true).unwrap(),
                "봇을 '백엔드'에 넣었어요."
            );
            assert_eq!(
                shown_for_done(&leave(&photo), None, None, true).unwrap(),
                "1:1 문의 사진을 그룹에서 뺐어요."
            );
            assert_eq!(
                shown_for_done(&leave(&api), None, None, true).unwrap(),
                "API 조사를 그룹에서 뺐어요."
            );
            assert_eq!(
                shown_for_done(&leave(&kid), None, None, true).unwrap(),
                "봇을 그룹에서 뺐어요."
            );
            assert_eq!(
                shown_for_done(&join(&photo, "g-back"), None, None, false).unwrap(),
                "Put 1:1 문의 사진 in '백엔드'."
            );
            assert_eq!(
                shown_for_done(&join(&photo, "g-bare"), None, None, false).unwrap(),
                "Put 1:1 문의 사진 in its group."
            );
            assert_eq!(
                shown_for_done(&join(&kid, "g-back"), None, None, false).unwrap(),
                "Put the bot in '백엔드'."
            );
            assert_eq!(
                shown_for_done(&leave(&api), None, None, false).unwrap(),
                "Took API 조사 out of its group."
            );
            assert_eq!(
                shown_for_done(&leave(&kid), None, None, false).unwrap(),
                "Took the bot out of its group."
            );
            assert_eq!(readable_group("g-back").as_deref(), Some("백엔드"));
            assert_eq!(readable_group("g-bare"), None);
            let arch = |action: &str| Request::GroupArchive {
                action: action.into(),
                id: "g-back".into(),
                stop: false,
                slot: None,
            };
            let back = Some("백엔드");
            assert_eq!(shown_for_done(&arch("archive"), None, back, true).unwrap(), "그룹 '백엔드'를 보관했어요.");
            assert_eq!(shown_for_done(&arch("restore"), None, back, true).unwrap(), "그룹 '백엔드'를 되살렸어요.");
            assert_eq!(shown_for_done(&arch("delete"), None, back, true).unwrap(), "그룹 '백엔드'를 지웠어요.");
            assert_eq!(shown_for_done(&arch("archive"), None, back, false).unwrap(), "Archived the group '백엔드'.");
            assert_eq!(shown_for_done(&arch("restore"), None, back, false).unwrap(), "Brought the group '백엔드' back.");
            assert_eq!(shown_for_done(&arch("delete"), None, back, false).unwrap(), "Deleted the group '백엔드'.");
            assert_eq!(shown_for_done(&arch("archive"), None, None, true).unwrap(), "그룹을 보관했어요.");
            assert_eq!(shown_for_done(&arch("restore"), None, None, true).unwrap(), "그룹을 되살렸어요.");
            assert_eq!(shown_for_done(&arch("delete"), None, None, true).unwrap(), "그룹을 지웠어요.");
            assert_eq!(shown_for_done(&arch("archive"), None, None, false).unwrap(), "Archived the group.");
            assert_eq!(shown_for_done(&arch("restore"), None, None, false).unwrap(), "Brought the group back.");
            assert_eq!(shown_for_done(&arch("delete"), None, None, false).unwrap(), "Deleted the group.");
            assert_eq!(group_done("archive", Some("개발팀"), true), "그룹 '개발팀'을 보관했어요.");
            let set_lead = Request::GroupSetLead { group: "g-back".into(), lead: None, new_lead: None };
            assert_eq!(shown_for_done(&set_lead, None, back, true).unwrap(), "그룹 '백엔드'의 대표를 바꿨어요.");
            assert_eq!(shown_for_done(&set_lead, None, None, true).unwrap(), "그룹의 대표를 바꿨어요.");
            assert_eq!(shown_for_done(&set_lead, None, back, false).unwrap(), "Changed who leads the group '백엔드'.");
            assert_eq!(shown_for_done(&set_lead, None, None, false).unwrap(), "Changed who leads the group.");
            for text in [
                shown_for_done(&arch("archive"), None, back, true).unwrap(),
                shown_for_done(&arch("delete"), None, None, false).unwrap(),
                shown_for_done(&set_lead, None, back, true).unwrap(),
                group_done("restore", Some("개발팀"), true),
            ] {
                plain(&text);
            }
            for req in [
                set(&photo),
                remove(&api),
                reset(&photo),
                join(&photo, "g-back"),
                join(&api, "g-bare"),
                leave(&photo),
                set(&kid),
            ] {
                let name = if matches!(req, Request::RemoveAgent { .. }) {
                    Some("1:1 문의 사진")
                } else {
                    None
                };
                plain(&shown_for_done(&req, name, None, true).unwrap());
                plain(&shown_for_done(&req, name, None, false).unwrap());
            }
            let mut map = configs().lock().unwrap();
            map.remove(&photo);
            map.remove(&api);
            map.remove(&kid);
        });
    }

    /// A failure the user reads is the card's sentence. The bot still hears the id and the flag.
    #[test]
    fn a_failed_card_the_user_reads_is_the_short_sentence() {
        let id = "bot-mwcu29xm";
        let plain = |text: &str| {
            assert!(
                !text.contains("crew ")
                    && !text.contains('`')
                    && !text.contains("--")
                    && !text.contains(id),
                "{text}"
            );
        };
        let add = add_req(id);
        let why = say::model_cap(id, Some("opus"), true);
        assert_eq!(
            shown_for_fail(&add, &why, true),
            "그사이 만드는 봇의 설정이 바뀌었어요."
        );
        plain(&shown_for_fail(&add, &why, true));
        assert!(why.contains(id) && why.contains("--model"));
        let en = shown_for_fail(&add, &say::model_cap(id, None, false), false);
        assert_eq!(
            en,
            "The settings of the bot that makes it changed while this waited."
        );
        plain(&en);
        assert_eq!(
            shown_for_fail(&add, &say::sub_effort_word("조사", "bogus", true), true),
            "이 AI가 받지 않는 노력이에요."
        );
        assert_eq!(
            shown_for_fail(&add, &say::sub_effort("조사", Effort::High, false), false),
            "This AI does not take that effort."
        );
        assert_eq!(
            shown_for_fail(&add, &say::sub_model("조사", "gpt-9", true), true),
            "이 AI가 받지 않는 모델이에요."
        );
        assert_eq!(
            shown_for_fail(&add, &say::member_name_taken("조사", false), false),
            "A bot with this name is already here."
        );

        let set = set_req(id);
        let clean = "그 봇이 일하는 중이라 지금은 AI를 바꿀 수 없어요. 일이 끝난 뒤에 다시 하세요.";
        assert_eq!(shown_for_fail(&set, clean, true), clean);
        let leaked = say::unknown_bot(id, true);
        assert_eq!(shown_for_fail(&set, &leaked, true), "실행하지 못했어요.");
        plain(&shown_for_fail(&set, &leaked, true));
        assert!(leaked.contains(id) && leaked.contains("crew "));
        assert_eq!(
            shown_for_fail(&set, &say::unknown_bot(id, false), false),
            "It could not be done."
        );
        // An id and no command is still a leak. A sentence with neither stays.
        let bare = format!("could not add {id}");
        assert_eq!(shown_for_fail(&add, &bare, true), "만드는 중에 오류가 났어요.");
        assert_eq!(shown_for_fail(&add, &bare, false), "Something went wrong while making it.");
        plain(&shown_for_fail(&add, &bare, true));
        let clean_make = "모델 이름이 비어 있어요.";
        assert_eq!(shown_for_fail(&add, clean_make, true), clean_make);

        paths::testing::with_home("mg-refused-shown", || {
            persist_config(&AgentConfig::new(
                id.into(),
                "1:1 문의 사진".into(),
                vec!["echo".into()],
                None,
            ))
            .unwrap();
            let req = Request::RemoveAgent { id: id.into() };
            let heard = format!(
                "사용자가 허락하지 않아서 Crew는 실행하지 않았어요: {}. 다른 방법으로 다시 하지 말고, 지금 있는 봇들로 이어서 하세요.",
                summary(&req, true)
            );
            let shown = refused_shown(&req, true);
            assert_eq!(shown, "1:1 문의 사진에 대한 요청을 허락하지 않았어요.");
            plain(&shown);
            assert!(heard.contains(id) && heard.contains("이어서 하세요"), "{heard}");
            assert_eq!(
                refused_shown(&req, false),
                "You did not allow the request for 1:1 문의 사진."
            );
            let heard_closed =
                format!("카드가 닫혀서 Crew는 실행하지 않았어요: {}. 다시 하지 마세요.", summary(&req, true));
            let closed = closed_shown(&req, true);
            assert_eq!(closed, "카드가 닫혀서 1:1 문의 사진에 대한 요청은 실행하지 않았어요.");
            plain(&closed);
            assert!(heard_closed.contains("다시 하지 마세요"));
            assert_eq!(
                closed_shown(&req, false),
                "The card closed, so the request for 1:1 문의 사진 was not done."
            );
            let api = "api-vowel";
            persist_config(&AgentConfig::new(
                api.into(),
                "API 조사".into(),
                vec!["echo".into()],
                None,
            ))
            .unwrap();
            let api_req = set_req(api);
            assert_eq!(refused_shown(&api_req, true), "API 조사에 대한 요청을 허락하지 않았어요.");
            assert_eq!(closed_shown(&api_req, true), "카드가 닫혀서 API 조사에 대한 요청은 실행하지 않았어요.");
            let bare = Request::RemoveAgent { id: "bot-bare".into() };
            assert_eq!(refused_shown(&bare, true), "요청을 허락하지 않아서 실행하지 않았어요.");
            assert_eq!(refused_shown(&bare, false), "You did not allow the request, so it was not done.");
            assert_eq!(closed_shown(&bare, true), "카드가 닫혀서 실행하지 않았어요.");
            assert_eq!(closed_shown(&bare, false), "The card closed, so it was not done.");
            let skill = Request::Skill {
                agent: Some(id.into()),
                op: SkillOp::Remove { name: "매일-보고".into() },
            };
            assert_eq!(refused_shown(&skill, true), "허락하지 않아서 실행하지 않았어요.");
            assert_eq!(refused_shown(&skill, false), "You did not allow it, so it was not done.");
            for text in [
                refused_shown(&req, true),
                refused_shown(&req, false),
                closed_shown(&req, true),
                closed_shown(&req, false),
                refused_shown(&bare, true),
                refused_shown(&skill, true),
                refused_shown(&skill, false),
            ] {
                assert!(!text.contains("마세요") && !text.contains("하세요"), "{text}");
                assert!(!text.contains("Do not") && !text.contains("Carry on"), "{text}");
                plain(&text);
            }
            configs().lock().unwrap().remove(id);
            configs().lock().unwrap().remove(api);
        });

        let one = crate::protocol::TeamFailed {
            name: "조사".into(),
            why: say::sub_model("조사", "gpt-9", true),
        };
        assert_eq!(
            shown_when_none_made(&[one], "고른 서브 봇을 만들지 못했어요.".into(), true),
            "이 AI가 받지 않는 모델이에요."
        );
        let mixed = [
            crate::protocol::TeamFailed {
                name: "조사".into(),
                why: say::sub_model("조사", "gpt-9", true),
            },
            crate::protocol::TeamFailed {
                name: "정리".into(),
                why: say::member_name_taken("정리", true),
            },
        ];
        assert_eq!(
            shown_when_none_made(&mixed, "고른 서브 봇을 만들지 못했어요.".into(), true),
            "고른 서브 봇을 만들지 못했어요."
        );
    }

    /// A closed card, a lead that moved, and an answer Crew cannot read.
    /// The chat gets a finished sentence. The order stays in what the bot hears.
    #[test]
    fn a_closed_card_shows_the_user_no_order() {
        let userish = |text: &str| {
            assert!(!text.contains("마세요") && !text.contains("하세요"), "{text}");
            assert!(!text.contains("Do not") && !text.contains("Carry on"), "{text}");
            assert!(!text.contains("crew ") && !text.contains("--") && !text.contains('`'), "{text}");
        };
        let recv = || {
            let (tx, rx) = oneshot::channel::<Event>();
            drop(tx);
            rx.blocking_recv().unwrap_err()
        };
        paths::testing::with_home("mg-card-orders", || {
            let lead = "bot-lead";
            let team = propose(vec![tm("리뷰어", "PR을 봐요", "claude")]);
            let subs = offer_subs(vec![so("조사", "문서를 읽어요", "claude")]);
            let team_ko = team_outcome("no-such-card", lead, &team, Err(recv()), true);
            assert!(team_ko.line.as_deref().unwrap().contains("다시 제안하지 마세요"));
            assert_eq!(team_ko.shown.as_deref(), Some("팀원 카드가 닫혀서 아무도 만들지 않았어요."));
            userish(team_ko.shown.as_deref().unwrap());
            let team_en = team_outcome("no-such-card", lead, &team, Err(recv()), false);
            assert!(team_en.line.unwrap().contains("Do not suggest them again."));
            assert_eq!(team_en.shown.as_deref(), Some("The team card closed, so no one was made."));
            userish(team_en.shown.unwrap().as_str());

            let sub_ko = sub_outcome("no-such-card", lead, &subs, None, Err(recv()), true);
            assert!(sub_ko.line.as_deref().unwrap().contains("다시 요청하지 마세요"));
            assert_eq!(sub_ko.shown.as_deref(), Some("서브 봇 카드가 닫혀서 아무도 만들지 않았어요."));
            userish(sub_ko.shown.as_deref().unwrap());
            let sub_en = sub_outcome("no-such-card", lead, &subs, None, Err(recv()), false);
            assert!(sub_en.line.unwrap().contains("Do not ask again."));
            assert_eq!(sub_en.shown.as_deref(), Some("The sub-bot card closed, so no one was made."));
            userish(sub_en.shown.unwrap().as_str());

            let unread = team_outcome(
                "no-such-card",
                lead,
                &team,
                Ok(Event::Answered { text: String::new() }),
                true,
            );
            assert!(unread.shown.is_none());
            assert!(unread.line.unwrap().contains("답을 읽지 못해서"));
            let unread_sub = sub_outcome(
                "no-such-card",
                lead,
                &subs,
                None,
                Ok(Event::Answered { text: String::new() }),
                false,
            );
            assert!(unread_sub.shown.is_none());
            assert_eq!(
                unread_sub.line.as_deref(),
                Some("Crew could not read the sub-bot card's answer, so it made no one.")
            );

            let stopped = team_outcome(
                "no-such-card",
                lead,
                &team,
                Ok(Event::Error { message: "interrupted".into() }),
                true,
            );
            assert!(stopped.line.is_none() && stopped.shown.is_none());
            let stopped_sub = sub_outcome(
                "no-such-card",
                lead,
                &subs,
                None,
                Ok(Event::Error { message: "interrupted".into() }),
                false,
            );
            assert!(stopped_sub.line.is_none() && stopped_sub.shown.is_none());

            let moved = say::team_lead_moved(true);
            assert!(make_fail_shown(&moved, true).is_none());
            let shown = shown_for_make_err(&moved, true);
            assert_eq!(shown, "카드를 띄운 뒤 대표나 그룹이 바뀌어서 팀원을 만들지 않았어요.");
            userish(&shown);
            assert!(moved.contains("다시 제안하세요"));
            let moved_en = say::team_lead_moved(false);
            let shown_en = shown_for_make_err(&moved_en, false);
            assert_eq!(
                shown_en,
                "The lead or its group changed after the card went up, so no team member was made."
            );
            userish(&shown_en);
            assert!(moved_en.contains("suggest them again"));
            let sub_moved = say::sub_lead_moved(true);
            let shown = shown_for_make_err(&sub_moved, true);
            assert_eq!(shown, "카드를 띄운 뒤 대표나 그룹이 바뀌어서 서브 봇을 만들지 않았어요.");
            userish(&shown);
            assert!(sub_moved.contains("다시 요청하세요"));
            let sub_moved_en = say::sub_lead_moved(false);
            assert_eq!(
                shown_for_make_err(&sub_moved_en, false),
                "The lead or its group changed after the card went up, so no sub bot was made."
            );
            assert_eq!(
                shown_for_make_err(&say::team_no_room(0, true), true),
                "그사이 팀원 자리가 모두 찼어요."
            );
            assert_eq!(
                shown_for_make_err(&say::team_no_room(2, false), false),
                "All team-member spots filled while this waited."
            );
            let leaked = shown_for_make_err("could not add bot-mwcu29xm", true);
            assert_eq!(leaked, "만드는 중에 오류가 났어요.");
            userish(&leaked);
            assert!(!leaked.contains("bot-mwcu29xm"));
        });
    }

}
