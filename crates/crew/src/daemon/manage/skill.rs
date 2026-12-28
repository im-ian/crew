//! `crew skill`: the skills a bot saves, reads, changes and removes. Its own it
//! changes at once. The user's, or another bot's, only after the user allows it
//! on a card (`manage::gate`), and not when the skill moved while the card
//! waited.

use super::*;
use crate::protocol::SkillOp;
use crate::skills::{self, Only, Skill};

fn say(ko: bool, korean: &str, english: &str) -> String {
    if ko { korean.into() } else { english.into() }
}

fn unknown(name: &str, ko: bool) -> String {
    let name = name.trim().trim_start_matches('/');
    if ko {
        format!("그런 스킬이 없어요: /{name}. `crew skill list`로 이름을 확인하세요.")
    } else {
        format!("No such skill: /{name}. See the names with `crew skill list`.")
    }
}

fn taken(name: &str, ko: bool) -> String {
    if ko {
        format!("이미 /{name} 스킬이 있어서 덮지 않았어요. 그 스킬을 고치려면 `crew skill edit {name}`, 새로 만들려면 다른 이름을 쓰세요.")
    } else {
        format!("The skill /{name} is already there, so it was not replaced. Change it with `crew skill edit {name}`, or use another name.")
    }
}

fn mine(skill: &Skill, me: &str) -> bool {
    skill.by.as_deref() == Some(me)
}

/// The bots and groups a skill is kept to, each one here. None of either:
/// every bot.
fn only_from(bots: &[String], groups: &[String], ko: bool) -> Result<Option<Only>, String> {
    let ids = |list: &[String]| {
        let mut out: Vec<String> = list.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        out.sort();
        out.dedup();
        out
    };
    let (bots, groups) = (ids(bots), ids(groups));
    if bots.is_empty() && groups.is_empty() {
        return Ok(None);
    }
    // A bot on a router can be picked in the window, so here too.
    let remote = crate::remote::agent_infos();
    if let Some(id) = bots.iter().find(|id| !known_agent(id) && !remote.iter().any(|a| &&a.id == id)) {
        return Err(say::unknown_bot(id, ko));
    }
    let here = crate::groups::load().unwrap_or_default();
    if let Some(id) = groups.iter().find(|id| *id == crate::groups::UNGROUPED_ID || !here.iter().any(|g| &&g.id == id)) {
        return Err(if ko {
            format!("없는 그룹이에요: {id}. `crew group list`로 id를 확인하세요.")
        } else {
            format!("No such group: {id}. See the ids with `crew group list`.")
        });
    }
    Ok(Some(Only { bots, groups }))
}

/// Words a bot writes into a skill go to a bot later: none of them unseen.
fn seen(text: &str, ko: bool) -> Result<(), String> {
    if text.chars().any(settings::hidden) {
        return Err(say(
            ko,
            "보이지 않는 제어 글자가 들어 있어서 저장하지 않았어요. 빼고 다시 하세요.",
            "Not saved: it has characters that cannot be seen. Take them out.",
        ));
    }
    Ok(())
}

fn name_of(name: &str, ko: bool) -> Result<String, String> {
    let name = skills::sanitize_name(name);
    if name.is_empty() {
        return Err(say(ko, "스킬 이름이 비었어요.", "The skill's name is empty."));
    }
    Ok(name)
}

fn body_ok(body: &str, ko: bool) -> Result<(), String> {
    if body.trim().is_empty() {
        return Err(say(ko, "스킬 본문이 비었어요. 표준 입력(heredoc)으로 주세요.", "The skill has no text. Give it on stdin (a heredoc)."));
    }
    Ok(())
}

/// `now` as `op` (an edit) leaves it.
fn edited(op: &SkillOp, now: &Skill, by_bot: bool, ko: bool) -> Result<Skill, String> {
    let SkillOp::Edit { rename, about, body, bots, groups, every_bot, .. } = op else {
        return Err("not an edit".into());
    };
    let mut next = now.clone();
    // The same name typed again is no rename, so a name from outside stays.
    if let Some(name) = rename.as_deref().filter(|n| n.trim().trim_start_matches('/') != now.name) {
        next.name = name_of(name, ko)?;
    }
    if let Some(about) = about {
        next.about = skills::one_line(about);
    }
    if let Some(body) = body {
        body_ok(body, ko)?;
        next.body = body.clone();
    }
    let only = only_from(bots, groups, ko)?;
    if *every_bot && only.is_some() {
        return Err(say(ko, "--every-bot은 --bot·--group과 함께 쓸 수 없어요.", "--every-bot does not go with --bot or --group."));
    }
    if *every_bot {
        next.only = None;
    } else if only.is_some() {
        next.only = only;
    }
    if next == *now {
        return Err(say(ko, "바뀌는 게 없어요. 바꿀 이름, 설명, 본문(`--body -`와 heredoc), 봇을 주세요.", "Nothing would change. Give a new name, description, text (`--body -` and a heredoc) or bots."));
    }
    if by_bot {
        seen(about.as_deref().unwrap_or_default(), ko)?;
        seen(body.as_deref().unwrap_or_default(), ko)?;
    }
    Ok(next)
}

/// The line left in the chat of the bot that did it. False when that bot is
/// already gone, so nothing was written.
fn note(me: &str, done: Done, name: &str, ko: bool) -> bool {
    if known_agent(me) {
        crate::transcript::push_crew_note(me, &chat_line(done, name, ko));
        return true;
    }
    false
}

fn chat_line(done: Done, name: &str, ko: bool) -> String {
    let slash = format!("/{name}");
    match (done, ko) {
        (Done::Saved, true) => format!("스킬 {} 저장했어요.", crate::ko_particle::object(&slash)),
        (Done::Changed, true) => format!("스킬 {} 고쳤어요.", crate::ko_particle::object(&slash)),
        (Done::Removed, true) => format!("스킬 {} 지웠어요.", crate::ko_particle::object(&slash)),
        (Done::Saved, false) => format!("Saved the skill {slash}."),
        (Done::Changed, false) => format!("Changed the skill {slash}."),
        (Done::Removed, false) => format!("Removed the skill {slash}."),
    }
}

/// The same sentence [`note`] leaves, for a card whose chat already has it.
pub(super) fn user_line(op: &SkillOp, name: &str, ko: bool) -> String {
    let done = match op {
        SkillOp::Remove { .. } => Done::Removed,
        SkillOp::Edit { .. } => Done::Changed,
        _ => Done::Saved,
    };
    chat_line(done, name, ko)
}

#[derive(Clone, Copy)]
enum Done {
    Saved,
    Changed,
    Removed,
}

/// Does what `op` says for `agent` (None: the user at a terminal). `allowed`:
/// the user said yes to it on a card, asked on the skill as `stamp` has it.
/// The bool is whether [`note`] just wrote the sentence into the chat.
fn apply(agent: Option<&str>, op: &SkillOp, allowed: Option<&str>, ko: bool) -> Result<(Vec<Event>, bool), String> {
    let failed = |err: anyhow::Error| err.to_string();
    // A bot is never handed a secret's value, whoever wrote it there.
    let shown = |mut skill: Skill| {
        if agent.is_some() {
            skill.about = crate::secrets::redact(&skill.about).into_owned();
            skill.body = crate::secrets::redact(&skill.body).into_owned();
        }
        skill
    };
    let usable = || match agent {
        Some(me) => skills::list_for(me),
        None => skills::list(),
    };
    match op {
        SkillOp::List => return Ok((vec![Event::Skills { skills: usable().into_iter().map(shown).collect() }], false)),
        SkillOp::Show { name } => {
            let all = usable();
            let skill = skills::find(name, &all).ok_or_else(|| unknown(name, ko))?.clone();
            return Ok((vec![Event::Skills { skills: vec![shown(skill)] }], false));
        }
        _ => {}
    }
    let held = skills::hold();
    let (done, name) = match op {
        SkillOp::Add { name, about, body, bots, groups } => {
            let name = name_of(name, ko)?;
            body_ok(body, ko)?;
            if agent.is_some() {
                seen(about, ko)?;
                seen(body, ko)?;
            }
            let only = only_from(bots, groups, ko)?;
            let by = agent.map(str::to_string);
            match skills::save_held(&held, &name, body, about, only, None, None, by).map_err(failed)? {
                skills::Saved::Saved { skill } => (Done::Saved, skill.name),
                skills::Saved::Exists { name } => return Err(taken(&name, ko)),
            }
        }
        SkillOp::Edit { name, .. } | SkillOp::Remove { name } => {
            let all = skills::list();
            let now = skills::find(name, &all);
            if allowed.is_some_and(|stamp| stamp != stamp_of(now)) {
                return Err(say(
                    ko,
                    "카드를 기다리는 동안 스킬이 바뀌어서 덮지 않았어요. 아직 필요하면 `crew skill show`로 지금 내용을 확인하고 다시 하세요.",
                    "The skill changed while the card waited, so nothing was written over it. If it is still needed, read it with `crew skill show` and run this again.",
                ));
            }
            let now = now.ok_or_else(|| unknown(name, ko))?;
            if allowed.is_none() && agent.is_some_and(|me| !mine(now, me)) {
                return Err(say(
                    ko,
                    "직접 만든 스킬이 아니라서 카드에서 허락받아야 해요. 다시 실행하세요.",
                    "You did not make this skill, so the user has to allow it on a card. Run it again.",
                ));
            }
            if matches!(op, SkillOp::Remove { .. }) {
                skills::remove_held(&held, &now.name).map_err(failed)?;
                (Done::Removed, now.name.clone())
            } else {
                let next = edited(op, now, agent.is_some(), ko)?;
                if next.name == now.name {
                    skills::rewrite_held(&held, &now.name, &next.body, &next.about, next.only).map_err(failed)?;
                } else {
                    let previous = Some(now.name.as_str());
                    match skills::save_held(&held, &next.name, &next.body, &next.about, next.only.clone(), previous, None, None)
                        .map_err(failed)?
                    {
                        skills::Saved::Saved { .. } => {}
                        skills::Saved::Exists { name } => return Err(taken(&name, ko)),
                    }
                }
                (Done::Changed, next.name)
            }
        }
        SkillOp::List | SkillOp::Show { .. } => unreachable!("answered above"),
    };
    drop(held);
    let noted = agent.is_some_and(|me| note(me, done, &name, ko));
    Ok((vec![Event::SkillDone { name }], noted))
}

/// `crew skill`, from a bot whose right to it `manage::gate` has seen, or from
/// the user's terminal.
pub(in crate::daemon) fn run(agent: Option<String>, op: SkillOp) -> Vec<Event> {
    apply(agent.as_deref(), &op, None, ko()).map(|(events, _)| events).unwrap_or_else(error)
}

/// The user allowed `op` on its card. The bool is whether [`note`] just wrote
/// the sentence, so the chat is not given that line a second time.
pub(super) fn allowed(me: &str, op: &SkillOp, stamp: Option<&str>) -> (Vec<Event>, bool) {
    let ko = ko();
    // A value may have become a secret while the card waited.
    let req = Request::Skill { agent: Some(me.to_string()), op: op.clone() };
    if let Some(why) = crate::daemon::secret_gate::refusal(&req, true) {
        return (error(why), false);
    }
    apply(Some(me), op, Some(stamp.unwrap_or_default()), ko).unwrap_or_else(|err| (error(err), false))
}

/// An edit or removal names the skill as it is stored, so the card, its line
/// and what runs later all say the same one.
pub(super) fn tidy(op: &mut SkillOp) {
    if let SkillOp::Edit { name, .. } | SkillOp::Remove { name } = op {
        if let Some(found) = skills::find(name, &skills::list()) {
            *name = found.name.clone();
        }
    }
}

/// An edit or a removal: at once for the bot that made the skill, else on a
/// card. What is wrong is said now, not on the card.
pub(super) fn judge(me: &str, op: &SkillOp, ko: bool) -> Result<Option<Decision>, String> {
    let (SkillOp::Edit { name, .. } | SkillOp::Remove { name }) = op else {
        return Ok(None);
    };
    let all = skills::list();
    let now = skills::find(name, &all).ok_or_else(|| unknown(name, ko))?;
    let own = mine(now, me);
    if let SkillOp::Edit { about, body, .. } = op {
        let next = edited(op, now, true, ko)?;
        if let Some(other) = skills::find(&next.name, &all).filter(|o| next.name != now.name && o.name != now.name) {
            return Err(taken(&other.name, ko));
        }
        // The user has to be able to read all of it.
        if !own {
            let (desc, text) = if ko { ("설명", "본문") } else { ("Description", "Text") };
            for (label, value) in [(desc, about), (text, body)] {
                if let Some(value) = value {
                    settings::text_ok(label, value, ko)?;
                }
            }
        }
    }
    Ok(Some(if own { Decision::Go } else { Decision::Ask }))
}

fn stamp_of(skill: Option<&Skill>) -> String {
    serde_json::to_string(&skill).unwrap_or_default()
}

/// What a card about `op` was asked on: the skill as it stood.
pub(super) fn stamp(op: &SkillOp) -> Option<String> {
    let (SkillOp::Edit { name, .. } | SkillOp::Remove { name }) = op else {
        return None;
    };
    Some(stamp_of(skills::find(name, &skills::list())))
}

/// `op` in a few words, for the line that says what came of its card.
pub(super) fn summary(op: &SkillOp, ko: bool) -> String {
    match op {
        SkillOp::Remove { name } if ko => format!("스킬 /{name} 지우기"),
        SkillOp::Remove { name } => format!("remove the skill /{name}"),
        SkillOp::Edit { name, rename, .. } => {
            let new = rename.as_deref().map(skills::sanitize_name).filter(|n| !n.is_empty() && n != name);
            match (new, ko) {
                (Some(new), true) => format!("스킬 /{name} 고치기 (새 이름 /{new})"),
                (Some(new), false) => format!("change the skill /{name} (now /{new})"),
                (None, true) => format!("스킬 /{name} 고치기"),
                (None, false) => format!("change the skill /{name}"),
            }
        }
        _ => say(ko, "스킬 요청", "a request about skills"),
    }
}

fn plain(name: &str) -> String {
    one_line(&settings::visible(name))
}

fn who_uses(only: Option<&Only>, ko: bool) -> String {
    let Some(only) = only else {
        return say(ko, "모든 봇", "every bot");
    };
    let remote = crate::remote::agent_infos();
    let groups = crate::groups::load().unwrap_or_default();
    let bots = only.bots.iter().map(|id| plain(&remote.iter().find(|a| &a.id == id).map_or_else(|| bot_name(id), |a| a.name.clone())));
    let groups = only.groups.iter().map(|id| {
        let name = plain(&groups.iter().find(|g| &g.id == id).map_or_else(|| id.clone(), |g| g.name.clone()));
        if ko { format!("'{name}' 그룹") } else { format!("the group '{name}'") }
    });
    let all: Vec<String> = bots.chain(groups).collect();
    if all.is_empty() {
        return say(ko, "아무 봇도 없음", "no bot");
    }
    all.join(", ")
}

/// The longest text a removal's card shows: what goes, not to be read twice.
const SHOWN_GOING: usize = 4_000;

/// A card's title, the lines under it, and its question.
pub(super) fn card_words(me: &str, op: &SkillOp, ko: bool) -> (String, String, String) {
    let who = plain(&bot_name(me));
    let (SkillOp::Edit { name, .. } | SkillOp::Remove { name }) = op else {
        return Default::default();
    };
    let all = skills::list();
    let now = skills::find(name, &all);
    let slash = settings::inline(&format!("/{name}"));
    let maker = now.and_then(|s| s.by.as_deref()).map(|id| plain(&bot_name(id)));
    let asker = if ko { crate::ko_particle::subject(&who) } else { who.clone() };
    let owner = match (&maker, ko) {
        (None, true) => "사용자가 만든".to_string(),
        (Some(bot), true) => format!("{} 만든", crate::ko_particle::subject(bot)),
        (None, false) => "the user made".to_string(),
        (Some(bot), false) => format!("{bot} made"),
    };
    if matches!(op, SkillOp::Remove { .. }) {
        let body = now.map(|s| s.body.as_str()).unwrap_or_default();
        let mut shown: String = body.chars().take(SHOWN_GOING).collect();
        if body.chars().count() > SHOWN_GOING {
            shown.push_str("\n…");
        }
        let body = settings::quoted(&shown);
        return if ko {
            (
                format!("스킬 지우기 · {asker} 요청했어요."),
                format!("{asker} {owner} {slash} 스킬을 지우려고 해요. 지우면 되돌릴 수 없어요.\n\n**지워질 본문** {body}"),
                format!("/{name} 스킬을 지울까요?"),
            )
        } else {
            (
                format!("Remove a skill · {who} asks"),
                format!("{who} wants to remove the skill {slash}, which {owner}. It cannot be brought back.\n\n**Text that goes** {body}"),
                format!("Remove the skill /{name}?"),
            )
        };
    }
    let mut rows = Vec::new();
    if let Some((now, next)) = now.and_then(|now| Some((now, edited(op, now, true, ko).ok()?))) {
        let (label_name, label_about, label_bots, label_text) = if ko {
            ("이름", "설명", "쓸 수 있는 봇", "바뀔 본문")
        } else {
            ("Name", "Description", "Bots that can use it", "New text")
        };
        let about = |text: &str| if text.is_empty() { say(ko, "없음", "none") } else { settings::quoted(text) };
        if next.name != now.name {
            rows.push(format!("**{label_name}** {slash} → {}", settings::inline(&format!("/{}", next.name))));
        }
        if next.about != now.about {
            rows.push(format!("**{label_about}** {} → {}", about(&now.about), about(&next.about)));
        }
        if next.only != now.only {
            rows.push(format!("**{label_bots}** {} → {}", who_uses(now.only.as_ref(), ko), who_uses(next.only.as_ref(), ko)));
        }
        rows.push(if next.body != now.body {
            format!("**{label_text}** {}", settings::quoted(&next.body))
        } else {
            say(ko, "본문은 그대로예요.", "The text stays as it is.")
        });
    }
    let rows = rows.join("\n\n");
    if ko {
        (
            format!("스킬 고치기 · {asker} 요청했어요."),
            format!("{asker} {owner} {slash} 스킬을 고치려고 해요.\n\n{rows}"),
            format!("/{name} 스킬을 고칠까요?"),
        )
    } else {
        (
            format!("Change a skill · {who} asks"),
            format!("{who} wants to change the skill {slash}, which {owner}.\n\n{rows}"),
            format!("Change the skill /{name}?"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caller::Caller;
    use crate::daemon::daemon_tests::{fake_bot, test_id};

    enum Said {
        Now(Vec<Event>),
        Card(String, oneshot::Receiver<Outcome>),
    }

    /// The request as `handle_client` takes it from bot `me`, whoever the
    /// request says it is from.
    fn from_bot(me: &str, op: SkillOp) -> Said {
        let req = Request::Skill { agent: Some("someone-else".into()), op };
        let req = crate::daemon::authorize(&Caller::Bot(me.into()), req).unwrap();
        if let Some(why) = crate::daemon::secret_gate::refusal(&req, true) {
            return Said::Now(error(why));
        }
        match gate(me, req) {
            Gate::Pass(req) => Said::Now(dispatch_here(req)),
            Gate::Run(req) => Said::Now(execute(me, req, false)),
            Gate::Ask(req) => {
                let (id, rx) = ask(me, req, None).unwrap();
                Said::Card(id, rx)
            }
            Gate::Deny(why) => Said::Now(error(why)),
        }
    }

    fn done(me: &str, op: SkillOp) -> String {
        match from_bot(me, op) {
            Said::Now(events) => match events.first() {
                Some(Event::SkillDone { name }) => name.clone(),
                other => panic!("not done: {other:?}"),
            },
            Said::Card(..) => panic!("asked on a card"),
        }
    }

    fn refused(me: &str, op: SkillOp) -> String {
        match from_bot(me, op) {
            Said::Now(events) => match events.into_iter().next() {
                Some(Event::Error { message }) => message,
                other => panic!("not refused: {other:?}"),
            },
            Said::Card(..) => panic!("asked on a card"),
        }
    }

    fn seen_by(me: &str, op: SkillOp) -> Vec<Skill> {
        match from_bot(me, op) {
            Said::Now(events) => match events.into_iter().next() {
                Some(Event::Skills { skills }) => skills,
                other => panic!("no skills: {other:?}"),
            },
            Said::Card(..) => panic!("asked on a card"),
        }
    }

    fn card(me: &str, id: &str) -> (crate::protocol::ChatMessage, crate::protocol::ChoiceCard) {
        let row = crate::transcript::messages(me)
            .into_iter()
            .find(|m| m.choice.as_ref().is_some_and(|c| c.id == id))
            .expect("the card is in the chat");
        let card = *row.choice.clone().unwrap();
        (row, card)
    }

    /// Bot `me` asks, the user picks `option` on the card, and what came of it.
    fn answered_with(me: &str, asked: Said, option: &str) -> Outcome {
        let Said::Card(id, rx) = asked else { panic!("no card") };
        let (row, card) = card(me, &id);
        let pick = card.questions[0].options.iter().find(|o| o.label == option).unwrap().id.clone();
        crate::daemon::answer_choice(me, &row.id, vec![vec![pick]], vec![], vec![], false, vec![], vec![]).unwrap();
        rx.blocking_recv().unwrap()
    }

    fn why(outcome: &Outcome) -> &str {
        match outcome.events.first() {
            Some(Event::Error { message }) => message,
            other => panic!("not refused: {other:?}"),
        }
    }

    fn add(name: &str, body: &str) -> SkillOp {
        SkillOp::Add { name: name.into(), about: String::new(), body: body.into(), bots: vec![], groups: vec![] }
    }

    fn add_for(name: &str, bots: &[&str], groups: &[&str]) -> SkillOp {
        let own = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        SkillOp::Add { name: name.into(), about: String::new(), body: "body".into(), bots: own(bots), groups: own(groups) }
    }

    fn edit(name: &str, rename: Option<&str>, about: Option<&str>, body: Option<&str>) -> SkillOp {
        SkillOp::Edit {
            name: name.into(),
            rename: rename.map(Into::into),
            about: about.map(Into::into),
            body: body.map(Into::into),
            bots: vec![],
            groups: vec![],
            every_bot: false,
        }
    }

    fn remove(name: &str) -> SkillOp {
        SkillOp::Remove { name: name.into() }
    }

    fn one(name: &str) -> Skill {
        skills::list().into_iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no skill {name}"))
    }

    fn names(list: Vec<Skill>) -> Vec<String> {
        list.into_iter().map(|s| s.name).collect()
    }

    fn lines(me: &str) -> Vec<String> {
        crate::transcript::messages(me)
            .into_iter()
            .filter(|m| m.from == "crew" && m.choice.is_none() && (m.text.starts_with("스킬 /")))
            .map(|m| m.text)
            .collect()
    }

    fn two_bots() -> (String, String) {
        crate::paths::write_locale("ko");
        let (a, b) = (test_id("maker"), test_id("other"));
        fake_bot(&a, "");
        fake_bot(&b, "");
        (a, b)
    }

    #[test]
    fn a_bot_saves_a_skill_and_a_taken_name_is_kept() {
        crate::paths::testing::with_home("skill-add", || {
            let (a, b) = two_bots();
            assert_eq!(done(&a, add("/주간 보고", "이번 주 한 일")), "주간-보고");
            assert_eq!(one("주간-보고").by.as_deref(), Some(a.as_str()), "the caller, not the request's word");
            assert_eq!(lines(&a), ["스킬 /주간-보고를 저장했어요."]);
            assert_eq!(done(&a, add("Report", "old")), "Report");
            for (me, name) in [(&a, "주간 보고"), (&b, "report"), (&b, "/REPORT")] {
                let why = refused(me, add(name, "new"));
                assert!(why.contains("덮지 않았어요") && why.contains("crew skill edit"), "{why}");
            }
            assert_eq!(one("Report").body, "old");
            assert_eq!(one("주간-보고").body, "이번 주 한 일");
            assert!(refused(&a, add(" / ", "x")).contains("이름이 비었어요"));
            assert!(refused(&a, add("empty", " \n ")).contains("본문이 비었어요"));
            assert!(refused(&a, add("hidden", "a\u{202e}b")).contains("보이지 않는"));
            assert_eq!(skills::list().len(), 2);
            assert!(lines(&b).is_empty());
        });
    }

    #[test]
    fn a_skill_is_kept_to_bots_and_groups_that_are_here() {
        crate::paths::testing::with_home("skill-only", || {
            let (a, b) = two_bots();
            crate::groups::save(&[crate::groups::SidebarGroup {
                id: "g1".into(),
                name: "앱".into(),
                collapsed: false,
                items: vec![format!("agent:{b}")],
                path: None,
                lead: None,
                worktree: Default::default(),
            }])
            .unwrap();
            assert!(refused(&a, add_for("x", &["nobody"], &[])).contains("nobody"));
            assert!(refused(&a, add_for("x", &[], &["g9"])).contains("없는 그룹이에요: g9"));
            assert!(refused(&a, add_for("x", &[], &[crate::groups::UNGROUPED_ID])).contains("없는 그룹"));
            assert!(skills::list().is_empty());

            done(&a, add_for("team", &[], &["g1"]));
            done(&a, add_for("theirs", &[&b], &[]));
            assert_eq!(names(seen_by(&b, SkillOp::List)), ["team", "theirs"]);
            assert!(seen_by(&a, SkillOp::List).is_empty(), "only what it can use");
            assert!(refused(&a, SkillOp::Show { name: "team".into() }).contains("그런 스킬이 없어요"));
            assert_eq!(seen_by(&b, SkillOp::Show { name: "/TEAM".into() })[0].body, "body");
            // Its own all the same: changed with no card.
            done(&a, edit("team", None, Some("kept to one group"), None));
            assert_eq!(one("team").only.unwrap().groups, ["g1"], "what was not given stays");
            let open = SkillOp::Edit {
                name: "team".into(),
                rename: None,
                about: None,
                body: None,
                bots: vec![],
                groups: vec![],
                every_bot: true,
            };
            done(&a, open);
            assert_eq!(one("team").only, None);
            assert_eq!(one("team").about, "kept to one group");
        });
    }

    #[test]
    fn its_own_at_once_and_anothers_only_after_the_user_allows() {
        crate::paths::testing::with_home("skill-card", || {
            let (a, b) = two_bots();
            done(&a, add("daily", "first"));
            done(&a, edit("Daily", None, Some("every day"), None));
            assert_eq!((one("daily").body.as_str(), one("daily").about.as_str()), ("first", "every day"));
            assert!(refused(&a, edit("daily", None, None, None)).contains("바뀌는 게 없어요"));
            done(&a, edit("daily", Some("매일 보고"), None, None));
            assert_eq!(one("매일-보고").by.as_deref(), Some(a.as_str()), "a rename keeps who made it");

            let asked = from_bot(&b, edit("/매일-보고", None, None, Some("second")));
            let Said::Card(id, _) = &asked else { panic!("no card") };
            let (_, shown) = card(&b, id);
            assert!(shown.crew_only);
            assert!(shown.title.as_deref().unwrap().starts_with("스킬 고치기"), "{:?}", shown.title);
            let about = shown.about.unwrap();
            assert!(about.contains("`/매일-보고`") && about.contains("second"), "{about}");
            assert!(about.contains(&format!("{a}")), "whose it is: {about}");
            assert_eq!(shown.questions[0].question, "/매일-보고 스킬을 고칠까요?");
            let no = answered_with(&b, asked, "고치지 않기");
            assert!(why(&no).contains("허락하지 않아서"), "{}", why(&no));
            assert!(why(&no).contains("스킬 파일을 직접 고치거나 지우지 마세요"), "{}", why(&no));
            assert_eq!(no.shown.as_deref(), Some("허락하지 않아서 실행하지 않았어요."));
            assert_eq!(one("매일-보고").body, "first");
            assert!(lines(&b).is_empty());

            let asked = from_bot(&b, edit("매일-보고", None, None, Some("second")));
            let yes = answered_with(&b, asked, "고치기");
            assert!(matches!(yes.events.first(), Some(Event::SkillDone { name }) if name == "매일-보고"), "{yes:?}");
            assert_eq!(yes.shown.as_deref(), Some("스킬 /매일-보고를 고쳤어요."));
            assert_eq!(one("매일-보고").body, "second");
            assert_eq!(one("매일-보고").by.as_deref(), Some(a.as_str()), "it stays its maker's");
            assert_eq!(lines(&b), ["스킬 /매일-보고를 고쳤어요."]);

            let asked = from_bot(&b, remove("매일-보고"));
            let Said::Card(id, _) = &asked else { panic!("no card") };
            assert!(card(&b, id).1.about.unwrap().contains("second"), "what goes is shown");
            answered_with(&b, asked, "지우지 않기");
            assert_eq!(one("매일-보고").body, "second");
            answered_with(&b, from_bot(&b, remove("매일-보고")), "지우기");
            assert!(skills::list().is_empty());
            assert_eq!(lines(&b).last().unwrap(), "스킬 /매일-보고를 지웠어요.");
            assert!(refused(&b, remove("매일-보고")).contains("그런 스킬이 없어요"));
        });
    }

    #[test]
    fn a_skill_with_no_maker_is_the_users() {
        crate::paths::testing::with_home("skill-old-file", || {
            let (a, _) = two_bots();
            std::fs::create_dir_all(skills::dir()).unwrap();
            // As an older Crew wrote one, and a name it would not give now.
            std::fs::write(skills::dir().join("my old.md"), "text").unwrap();
            let asked = from_bot(&a, edit("my old", None, None, Some("new text")));
            let Said::Card(id, _) = &asked else { panic!("no card") };
            assert!(card(&a, id).1.about.unwrap().contains("사용자가 만든"));
            answered_with(&a, asked, "고치기");
            assert_eq!(one("my old").body, "new text", "its name stays");
            assert_eq!(one("my old").by, None);
        });
    }

    #[test]
    fn a_skill_that_moved_while_the_card_waited_is_left() {
        crate::paths::testing::with_home("skill-moved", || {
            let (a, _) = two_bots();
            skills::save("mine", "the user's", "", None, None, None).unwrap();
            let asked = from_bot(&a, edit("mine", None, None, Some("the bot's")));
            skills::save("mine", "the user's, later", "", None, Some("mine"), None).unwrap();
            let late = answered_with(&a, asked, "고치기");
            assert!(why(&late).contains("바뀌어서 덮지 않았어요"), "{}", why(&late));
            assert_eq!(one("mine").body, "the user's, later");

            let asked = from_bot(&a, remove("mine"));
            skills::save("mine", "kept", "", None, Some("mine"), None).unwrap();
            assert!(why(&answered_with(&a, asked, "지우기")).contains("바뀌어서"));
            assert_eq!(one("mine").body, "kept");

            let asked = from_bot(&a, edit("mine", None, None, Some("the bot's")));
            skills::remove("mine").unwrap();
            assert!(why(&answered_with(&a, asked, "고치기")).contains("바뀌어서"));
            assert!(skills::list().is_empty());
        });
    }

    #[test]
    fn a_secrets_value_is_not_saved() {
        const VALUE: &str = "zq-skill-value-1";
        crate::paths::testing::with_home("skill-secret", || {
            let (a, b) = two_bots();
            done(&a, add("clean", "text"));
            crate::secrets::keep_for_test("KEY", VALUE);
            let held = format!("line\n{VALUE}");
            let about = SkillOp::Add { name: "x".into(), about: VALUE.into(), body: "b".into(), bots: vec![], groups: vec![] };
            for op in [
                add("x", &held),
                add(VALUE, "b"),
                about,
                edit("clean", None, None, Some(&held)),
                edit("clean", Some(VALUE), None, None),
                edit("clean", None, Some(VALUE), None),
            ] {
                for me in [&a, &b] {
                    let why = refused(me, op.clone());
                    assert_eq!(why, "시크릿 값이 들어 있어서 저장하지 않았어요. 값을 빼고 다시 저장해 주세요.");
                }
            }
            assert_eq!(names(skills::list()), ["clean"]);
            assert_eq!(one("clean").body, "text");

            // It became a secret while the card waited.
            const LATER: &str = "zq-skill-later-2";
            let asked = from_bot(&b, edit("clean", None, None, Some(LATER)));
            crate::secrets::keep_for_test("LATER", LATER);
            assert!(why(&answered_with(&b, asked, "고치기")).contains("시크릿 값"));
            assert_eq!(one("clean").body, "text");

            // Written by the user before it was a secret: a bot reads it masked.
            std::fs::write(skills::dir().join("clean.md"), format!("use {VALUE}")).unwrap();
            let read = seen_by(&a, SkillOp::Show { name: "clean".into() }).remove(0);
            assert!(!read.body.contains(VALUE), "{}", read.body);
        });
    }

    #[test]
    fn a_bot_that_is_gone_leaves_its_skills_to_the_user() {
        crate::paths::testing::with_home("skill-gone", || {
            let (a, b) = two_bots();
            done(&a, add("left", "text"));
            done(&b, add("kept", "text"));
            crate::daemon::remove_agent(&a).unwrap();
            assert_eq!(one("left").by, None);
            assert_eq!(one("kept").by.as_deref(), Some(b.as_str()));
        });
    }

    #[test]
    fn the_users_terminal_asks_no_card_and_leaves_no_line() {
        crate::paths::testing::with_home("skill-term", || {
            let (a, _) = two_bots();
            done(&a, add("bots-own", "text"));
            let events = run(None, edit("bots-own", None, None, Some("by hand")));
            assert!(matches!(events.first(), Some(Event::SkillDone { .. })), "{events:?}");
            assert_eq!(one("bots-own").by.as_deref(), Some(a.as_str()));
            run(None, add("users", "text"));
            assert_eq!(one("users").by, None);
            assert_eq!(lines(&a), ["스킬 /bots-own을 저장했어요."]);
            // Without the card, another's is not changed even past the gate.
            let past = run(Some(a.clone()), remove("users"));
            assert!(matches!(past.first(), Some(Event::Error { .. })), "{past:?}");
            assert_eq!(one("users").body, "text");
        });
    }

    /// The command is gone, so the result is told to the bot. The chat already
    /// has the skill sentence, and it is not written a second time.
    #[test]
    fn a_skill_note_stays_one_line_when_the_command_is_gone() {
        crate::paths::testing::with_home("skill-left", || {
            let (a, b) = two_bots();
            done(&a, add("daily", "first"));
            done(&a, edit("daily", Some("매일 보고"), None, None));
            let asked = from_bot(&b, edit("매일-보고", None, None, Some("second")));
            let Said::Card(id, rx) = asked else { panic!("no card") };
            super::left(&b, &id, rx);
            let (row, card) = card(&b, &id);
            let pick = card.questions[0].options.iter().find(|o| o.label == "고치기").unwrap().id.clone();
            crate::daemon::answer_choice(&b, &row.id, vec![vec![pick]], vec![], vec![], false, vec![], vec![]).unwrap();
            crate::daemon::daemon_tests::eventually(std::time::Duration::from_secs(10), "the bot did not hear it", || {
                std::fs::read_to_string(crate::paths::home_dir().join("prompt"))
                    .ok()
                    .is_some_and(|prompt| prompt.contains("허락해서"))
            });
            let crew: Vec<String> = crate::transcript::messages(&b)
                .into_iter()
                .filter(|m| m.from == "crew" && m.choice.is_none())
                .map(|m| m.text)
                .collect();
            assert_eq!(crew.iter().filter(|t| t.starts_with("스킬 /")).count(), 1, "{crew:?}");
            assert!(crew.iter().all(|t| !t.contains("허락해서")), "{crew:?}");
            assert_eq!(lines(&b), ["스킬 /매일-보고를 고쳤어요."]);
            crate::daemon::daemon_tests::wait_idle(&b);
        });
    }
}
