//! Sub bots Crew clears away by itself: one that has rested `Sub.idle_min`
//! minutes, one a day old, and one whose maker is gone. Never while it
//! works or anything waits on it or for it. Its maker hears two minutes
//! before (a plain tell, which starts its turn, so it can still hand the bot
//! more work). The chat shows a short line with the name. The prompt still
//! has the id and how to send more work. Its chat is kept first under
//! `archive/<id>/<stamp>` when
//! the maker keeps them (`Cleanup.archive_on_remove`, on by default). A chat
//! that cannot be kept stops the removal: the bot stays, and is tried again
//! a few minutes later.
//!
//! The clock is the bot's newest row, or now while it is busy, never the
//! time the sidebar shows (`last_ts` leaves a teammate's lines out, and a
//! sub bot hears only those). What was said and when lives in memory: after
//! a restart the maker is told again before anything goes.

use super::*;
use crate::perms::{self, Sub};

/// The maker hears this long before its sub bot goes.
pub(super) const WARN_BEFORE_MS: u64 = 2 * 60_000;
/// A sub bot goes this long after it was made, rested or not.
pub(super) const LIFETIME_MS: u64 = 24 * 60 * 60_000;
/// A removal that failed is tried again after this.
const RETRY_MS: u64 = 5 * 60_000;
/// Kept chats of sub bots are looked over this often.
const PRUNE_MS: u64 = 60 * 60_000;

/// Why a sub bot went, as its kept chat says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Why {
    Idle,
    Lifetime,
    MakerGone,
    /// Its maker removed it (`crew agent remove`).
    Lead,
    /// Another bot with the right removed it.
    Bot,
    /// The window, the phone or a terminal.
    User,
}

impl Why {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Why::Idle => "idle",
            Why::Lifetime => "24h",
            Why::MakerGone => "maker gone",
            Why::Lead => "removed by lead",
            Why::Bot => "removed by bot",
            Why::User => "removed by user",
        }
    }
}

/// The warning given to the maker, and the time it was about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Warned {
    pub due_at: u64,
    pub at: u64,
}

/// What `due` reads of a sub bot besides its line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct State {
    /// Working, waiting on the user or a teammate, or with work waiting for
    /// it: it stays, however long.
    pub busy: bool,
    /// It leads a group or speaks for this PC on a router: Crew leaves it.
    pub kept: bool,
    pub maker_here: bool,
    /// Its maker is in a turn, with a line waiting, or on a card: a line to
    /// it is read when that ends, which may be after two minutes. Nothing is
    /// said to it, and nothing goes, until it has a moment to read.
    pub maker_busy: bool,
    /// When anything last happened in it (ms).
    pub active_at: u64,
    pub warned: Option<Warned>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Due {
    Keep,
    /// Tell the maker it goes at `due_at`.
    Warn {
        why: Why,
        due_at: u64,
    },
    Remove(Why),
}

/// When the sub bot goes as things stand, and why: `idle_min` after it was
/// last active, or a day after it was made, whichever comes first.
pub(super) fn due_at(sub: &Sub, active_at: u64) -> (u64, Why) {
    let idle = sub
        .made_at
        .max(active_at)
        .saturating_add(u64::from(sub.idle_min) * 60_000);
    // A line with no time (none is written so) has no day's end.
    if sub.made_at > 0 && sub.made_at.saturating_add(LIFETIME_MS) <= idle {
        return (sub.made_at.saturating_add(LIFETIME_MS), Why::Lifetime);
    }
    (idle, Why::Idle)
}

/// What to do with a sub bot now. It goes only once its maker was told,
/// two minutes before, about this very time: when it was busy again since,
/// the time moved and the maker is told again. A maker that is busy is told
/// and let go on when it is not, or it would read the warning after the bot
/// went. A bot whose maker is gone goes once it is done, with no one to tell.
pub(super) fn due(sub: &Sub, st: &State, now: u64) -> Due {
    if st.kept || st.busy {
        return Due::Keep;
    }
    if !st.maker_here || sub.maker_gone {
        return Due::Remove(Why::MakerGone);
    }
    let (at, why) = due_at(sub, st.active_at);
    match st.warned.filter(|w| w.due_at == at) {
        None if st.maker_busy => Due::Keep,
        None if now.saturating_add(WARN_BEFORE_MS) >= at => Due::Warn { why, due_at: at },
        None => Due::Keep,
        Some(w) if now >= at && now >= w.at.saturating_add(WARN_BEFORE_MS) && !st.maker_busy => {
            Due::Remove(why)
        }
        Some(_) => Due::Keep,
    }
}

/// What the ticker keeps of each sub bot, in memory.
#[derive(Debug, Clone, Copy, Default)]
struct Track {
    active_at: u64,
    warned: Option<Warned>,
    /// A failed removal waits until then.
    retry_at: u64,
    /// When it goes, as the sidebar shows it. None while busy.
    clears_at: Option<u64>,
}

fn tracks() -> &'static Mutex<HashMap<String, Track>> {
    static TRACKS: OnceLock<Mutex<HashMap<String, Track>>> = OnceLock::new();
    TRACKS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `id` is no longer a sub bot: what the ticker knew of it goes.
pub(super) fn forget_track(id: &str) {
    if let Ok(mut map) = tracks().lock() {
        map.remove(id);
    }
}

/// `id` is a sub bot no more (the user kept it, or made it a group's lead):
/// the ticker forgets it, and a maker already told that it goes hears that
/// it stays, in a line that starts no turn. `sub` is the line it had.
pub(super) fn no_longer_sub(id: &str, sub: &Sub) {
    let warned = tracks()
        .lock()
        .ok()
        .and_then(|mut map| map.remove(id))
        .is_some_and(|t| t.warned.is_some());
    if warned && !sub.maker_gone && known_agent(&sub.made_by) && !is_closing(&sub.made_by) {
        crate::transcript::push_crew_note(&sub.made_by, &stays_words(id, paths::locale() == "ko"));
    }
}

pub(super) fn stays_words(id: &str, ko: bool) -> String {
    let name = quoted(id);
    if ko {
        format!("{name} 봇은 이제 서브 봇이 아니어서 지우지 않아요.")
    } else {
        format!("{name} is no longer a sub bot, so Crew does not remove it.")
    }
}

/// When sub bot `id` goes, for the bot list.
pub(super) fn clears_at(id: &str) -> Option<u64> {
    tracks().lock().ok()?.get(id)?.clears_at
}

/// Working, about to, or asking: what a look at the bot itself says,
/// cheaply.
fn working(id: &str) -> bool {
    matches!(
        live_status(id),
        Ok(AgentStatus::Working | AgentStatus::Blocked)
    ) || !inbox_is_empty(id)
        || is_starting(id)
        || crate::transcript::has_pending_choice(id)
        || agents()
            .lock()
            .ok()
            .and_then(|m| m.get(id).map(|a| !a.watch().is_empty()))
            .unwrap_or(false)
}

/// Nothing runs in `id` and nothing waits on it or for it: no turn, no line
/// queued anywhere, no card or approval open, no background work, no
/// teammate it waits on, no line held for its plan, no compacting. Being
/// removed is not looked at: the removal itself marks that first.
pub(super) fn busy(id: &str) -> bool {
    working(id)
        || task_queued(id)
        || !crate::held::of(id).is_empty()
        || is_compacting(id)
        || working_in_background(id)
        || crate::transcript::pending_approval(id).is_some()
        || !crate::transcript::pending_choices(id).is_empty()
        || waiting_map().get(id).is_some_and(|w| !w.is_empty())
}

/// Bots that are here: in the daemon, or kept with an archived group. None
/// when the archived groups cannot be read: then nobody can say.
fn here_now() -> Option<impl Fn(&str) -> bool> {
    let archived: HashSet<String> = crate::group_archive::try_load()?
        .into_iter()
        .flat_map(|g| g.bots.into_iter().map(|b| b.id))
        .collect();
    Some(move |id: &str| known_agent(id) || archived.contains(id))
}

/// Once, as the daemon starts and before it takes requests: lines of bots
/// that are gone leave `perms.json`, and sub bots whose maker is one of them
/// are marked so; the first tick clears those away once they are done.
pub(super) fn sweep_at_start() {
    let Some(here) = here_now() else {
        eprintln!("[crew] archived-groups.json cannot be read, so perms.json was not swept");
        return;
    };
    match perms::prune(here) {
        Ok(0) => {}
        Ok(n) => eprintln!("[crew] perms.json: {n} lines of removed bots dropped"),
        Err(err) => eprintln!("[crew] perms.json: {err:#}"),
    }
}

/// The 15-second tick.
pub(super) fn tick() {
    tick_at(now_ms_u64());
}

pub(super) fn tick_at(now: u64) {
    prune_archives(now);
    // Read again only when it changed: a broken file is said once.
    let book = perms::load_cached();
    // Running ones: one that did not open has no chat to keep or turn to
    // wait for, and nothing would remove it.
    let live: HashSet<String> = agents()
        .lock()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let subs: Vec<(String, Sub)> = book
        .iter()
        .filter_map(|(id, e)| {
            e.sub
                .clone()
                .filter(|_| live.contains(id))
                .map(|s| (id.clone(), s))
        })
        .collect();
    if let Ok(mut map) = tracks().lock() {
        map.retain(|id, _| subs.iter().any(|(s, _)| s == id));
    }
    if subs.is_empty() {
        return;
    }
    let groups = crate::groups::load().unwrap_or_default();
    for (id, sub) in subs {
        // A lead is no sub bot: one made lead another way than
        // `set_group_lead` (while Crew was off, or by an older Crew) is let
        // go here.
        if perms::is_lead(&groups, &id) {
            manage::sub_leads(&id);
            continue;
        }
        let kept = crate::remote::is_rep(&id);
        let maker_here = known_agent(&sub.made_by);
        // Its maker leads nothing now, so no one may change or remove it:
        // it goes to the lead of its group, or is left with no maker.
        if maker_here && !sub.maker_gone && !perms::is_lead(&groups, &sub.made_by) {
            manage::maker_no_longer_leads(&sub.made_by, &id);
            continue;
        }
        let mut track = tracks()
            .lock()
            .ok()
            .and_then(|m| m.get(&id).copied())
            .unwrap_or_else(|| Track {
                // First seen (a restart, or a new bot): its chat's last rows.
                active_at: crate::transcript::last_rows(&id, 8)
                    .iter()
                    .map(|m| m.ts)
                    .max()
                    .unwrap_or(0),
                ..Track::default()
            });
        if let Some(ts) = crate::transcript::newest_row_ts(&id) {
            track.active_at = track.active_at.max(ts);
        }
        // One being removed already is left to that removal.
        let closing = is_closing(&id);
        let mut st = State {
            busy: closing || working(&id),
            kept,
            maker_here,
            maker_busy: false,
            active_at: track.active_at,
            warned: track.warned,
        };
        let mut due_now = due(&sub, &st, now);
        // The long look only when something would be done.
        if due_now != Due::Keep {
            st.busy = closing || busy(&id);
            st.maker_busy = maker_here && working(&sub.made_by);
            due_now = due(&sub, &st, now);
        }
        if st.busy {
            track.active_at = track.active_at.max(now);
        }
        match due_now {
            Due::Keep => {}
            Due::Warn { why, due_at } => {
                // Told only if it is still this sub bot once nothing else
                // runs: one kept, made lead or handed on since the look above
                // is not. Written down before the lock goes, so a keep or a
                // lead that comes next tells the maker it stays.
                let _one = manage::run_lock().lock().unwrap_or_else(|e| e.into_inner());
                let still = perms::sub_of(&perms::load(), &id)
                    .is_some_and(|now| same_line(now, &sub))
                    && !crate::groups::load().is_ok_and(|gs| perms::is_lead(&gs, &id));
                if !still {
                    continue;
                }
                warn_maker(&id, &sub, why);
                track.warned = Some(Warned { due_at, at: now });
                if let Ok(mut map) = tracks().lock() {
                    map.insert(id.clone(), track);
                }
            }
            Due::Remove(_) if now < track.retry_at => {}
            Due::Remove(why) => {
                // Gone for rest only if nothing came since this look.
                let seen = (why == Why::Idle).then_some(track.active_at);
                match retire(&id, why, Some(sub.clone()), seen) {
                    Ok(true) => {
                        if let Ok(mut map) = tracks().lock() {
                            map.remove(&id);
                        }
                        continue;
                    }
                    Ok(false) => track.active_at = track.active_at.max(now),
                    Err(err) => {
                        eprintln!("[crew] sub bot {id} not removed ({}): {err:#}; trying again in 5 minutes", why.as_str());
                        track.retry_at = now + RETRY_MS;
                    }
                }
            }
        }
        track.clears_at = (!st.busy && !kept).then(|| {
            if !maker_here || sub.maker_gone {
                return now.max(track.retry_at);
            }
            let (at, _) = due_at(&sub, track.active_at);
            let at = match track.warned {
                Some(w) if w.due_at == at => at.max(w.at + WARN_BEFORE_MS),
                _ => at,
            };
            at.max(track.retry_at)
        });
        if let Ok(mut map) = tracks().lock() {
            map.insert(id, track);
        }
    }
}

fn prune_archives(now: u64) {
    static LAST: Mutex<u64> = Mutex::new(0);
    let Ok(mut last) = LAST.lock() else { return };
    if *last != 0 && now.saturating_sub(*last) < PRUNE_MS {
        return;
    }
    *last = now;
    drop(last);
    let gone = crate::storage::prune_sub_archives(&paths::home_dir(), now);
    if gone > 0 {
        eprintln!(
            "[crew] {gone} kept sub bot chats over {} days old removed",
            crate::storage::SUB_ARCHIVE_DAYS
        );
    }
}

/// `name` in quotes, as the lines here write it.
fn quoted(id: &str) -> String {
    format!("'{}'", bot_name(id))
}

/// The maker keeps the chats of sub bots it loses.
fn keeps_chats(made_by: &str) -> bool {
    perms::cleanup_of(&perms::load(), made_by).archive_on_remove
}

/// What the maker's prompt says. The chat shows [`warn_shown`].
pub(super) fn warn_words(id: &str, sub: &Sub, why: Why, keeps: bool, ko: bool) -> String {
    let name = quoted(id);
    let kept = match (keeps, ko) {
        (true, true) => "대화는 보관해요.",
        (false, true) => "대화는 보관하지 않아요.",
        (true, false) => "Its chat is kept.",
        (false, false) => "Its chat is not kept.",
    };
    match (why, ko) {
        (Why::Lifetime, true) => format!(
            "서브 봇 {} 만든 지 24시간이 지나서 2분 뒤에 지워요. 일하는 중이면 끝난 뒤에 지워요. {kept} 그 봇({id})에게 받을 결과가 있으면 지금 받아 두세요.",
            crate::ko_particle::object(&name)
        ),
        (Why::Lifetime, false) => format!(
            "The sub bot {name} ({id}) was made 24 hours ago, so Crew removes it in 2 minutes, or once it finishes what it is doing. {kept} Get any result you need from it now."
        ),
        (_, true) => format!(
            "서브 봇 {} {}분 동안 쉬어서 2분 뒤에 지워요. {kept} 더 맡길 일이 있으면 지금 보내세요(`crew tell {id} ...`). 그러면 지우지 않아요.",
            crate::ko_particle::subject(&name),
            sub.idle_min
        ),
        (_, false) => format!(
            "The sub bot {name} ({id}) has been idle for {} minutes, so Crew removes it in 2 minutes. {kept} If you have more work for it, send it now with `crew tell {id}` and it stays.",
            sub.idle_min
        ),
    }
}

/// What the chat shows. No id, no command. The maker still hears [`warn_words`].
pub(super) fn warn_shown(id: &str, sub: &Sub, why: Why, keeps: bool, ko: bool) -> String {
    let name = quoted(id);
    let kept = match (keeps, ko) {
        (true, true) => "대화는 보관해요.",
        (false, true) => "대화는 보관하지 않아요.",
        (true, false) => "Its chat is kept.",
        (false, false) => "Its chat is not kept.",
    };
    match (why, ko) {
        (Why::Lifetime, true) => format!(
            "서브 봇 {} 만든 지 24시간이 지나서 2분 뒤에 지워요. 일하는 중이면 끝난 뒤에 지워요. {kept}",
            crate::ko_particle::object(&name)
        ),
        (Why::Lifetime, false) => format!(
            "The sub bot {name} was made 24 hours ago, so Crew removes it in 2 minutes, or once it finishes what it is doing. {kept}"
        ),
        (_, true) => format!(
            "서브 봇 {} {}분 동안 쉬고 있어서 2분 뒤에 지워요. {kept}",
            crate::ko_particle::subject(&name),
            sub.idle_min
        ),
        (_, false) => format!(
            "The sub bot {name} has been idle for {} minutes, so Crew removes it in 2 minutes. {kept}",
            sub.idle_min
        ),
    }
}

/// The maker hears, in a line that starts its turn, that its sub bot goes
/// in two minutes. The chat shows the short line. When it cannot take a
/// turn, only that short line waits in its chat.
fn warn_maker(id: &str, sub: &Sub, why: Why) {
    let ko = paths::locale() == "ko";
    let keeps = keeps_chats(&sub.made_by);
    let heard = warn_words(id, sub, why, keeps, ko);
    let shown = warn_shown(id, sub, why, keeps, ko);
    if let Err(err) = wake_from_crew_shown(&sub.made_by, &heard, &shown) {
        // It cannot take a turn now (it exited): the line waits in its chat.
        eprintln!(
            "[crew] sub bot {id}: its maker {} was not woken: {err:#}",
            sub.made_by
        );
        if known_agent(&sub.made_by) {
            crate::transcript::push_crew_note(&sub.made_by, &shown);
        }
    }
}

/// The line a look read still says the same maker, rest and maker-gone.
fn same_line(now: &Sub, read: &Sub) -> bool {
    (now.made_by.as_str(), now.idle_min, now.maker_gone)
        == (read.made_by.as_str(), read.idle_min, read.maker_gone)
}

/// Sub bot `id` goes now, when it is still not busy once nothing more can
/// come to it, and, with `seen`, nothing came into its chat since then.
/// `false`: it stays. `sub` is its line as the tick read it.
pub(super) fn retire(
    id: &str,
    why: Why,
    sub: Option<Sub>,
    seen: Option<u64>,
) -> anyhow::Result<bool> {
    // One change about bots at a time: a bot's own request about this one
    // waits, or this does.
    let _one = manage::run_lock().lock().unwrap_or_else(|e| e.into_inner());
    // Marked first, inside the inbox lock: a tell from here on is refused
    // with an error instead of said "sent", and no turn starts, so idle
    // stays idle until it is gone (the order `crew agent remove` keeps).
    let Some(closing) = Closing::mark(id) else {
        // Another removal has it.
        return Ok(false);
    };
    if !known_agent(id) {
        return Ok(true);
    }
    // The user kept it or made it a lead while this tick looked: it is a bot
    // like any other now.
    let book = perms::load();
    let Some(now) = perms::sub_of(&book, id) else {
        unmark_and_pump(closing);
        return Ok(false);
    };
    // Its lead was handed on while this tick looked: the next tick judges it
    // by its new maker's rest.
    if sub.as_ref().is_some_and(|read| !same_line(read, now)) {
        unmark_and_pump(closing);
        return Ok(false);
    }
    let moved =
        seen.is_some_and(|seen| crate::transcript::newest_row_ts(id).is_some_and(|ts| ts > seen));
    if moved || busy(id) {
        unmark_and_pump(closing);
        return Ok(false);
    }
    if let Err(err) = remove_marked(&closing, why, sub) {
        unmark_and_pump(closing);
        return Err(err);
    }
    // No request asked for it: the window and phones hear it here.
    let _ = events().send(snapshot_event());
    Ok(true)
}

/// What is said once a sub bot went.
pub(super) struct Kept {
    maker: String,
    name: String,
    archived: bool,
}

impl Kept {
    pub(super) fn words(&self, ko: bool) -> String {
        match (self.archived, ko) {
            (true, true) => format!(
                "서브 봇 {} 정리했어요. 대화는 보관해 뒀어요.",
                crate::ko_particle::object(&self.name)
            ),
            (false, true) => format!(
                "서브 봇 {} 정리했어요. 대화는 보관하지 않았어요.",
                crate::ko_particle::object(&self.name)
            ),
            (true, false) => format!(
                "Crew cleared away the sub bot {}. Its chat is kept.",
                self.name
            ),
            (false, false) => format!(
                "Crew cleared away the sub bot {}. Its chat was not kept.",
                self.name
            ),
        }
    }

    /// A line in the maker's chat, which starts no turn.
    pub(super) fn say(&self) {
        if known_agent(&self.maker) && !is_closing(&self.maker) {
            crate::transcript::push_crew_note(&self.maker, &self.words(paths::locale() == "ko"));
        }
    }
}

/// Before sub bot `id` is removed: its chat is kept when its maker keeps
/// them. `sub` is its line as the caller read it; without one it is read
/// now. A plain bot is left as it always was (`None`). An error stops the
/// removal.
pub(super) fn keep_chat(id: &str, why: Why, sub: Option<Sub>) -> anyhow::Result<Option<Kept>> {
    let Some(sub) = sub.or_else(|| perms::sub_of(&perms::load(), id).cloned()) else {
        return Ok(None);
    };
    let archived = keeps_chats(&sub.made_by);
    if archived {
        archive_chat(id, &sub, why)?;
    }
    Ok(Some(Kept {
        maker: sub.made_by,
        name: quoted(id),
        archived,
    }))
}

/// The chat, its memory and a `meta.json` (`"sub": true`, its maker, job and
/// why it went) under `archive/<id>/<stamp>`, the way a reset keeps one.
/// The chat is emptied only once all of it is written.
fn archive_chat(id: &str, sub: &Sub, why: Why) -> anyhow::Result<std::path::PathBuf> {
    let stamp = paths::utc_timestamp();
    // Its own folder, never one a reset in the same second writes into.
    let dir = paths::new_archive_dir(id, &stamp).with_context(|| {
        format!(
            "its chat could not be kept under {}",
            paths::archive_agent_dir(id, "").display()
        )
    })?;
    let written = (|| -> anyhow::Result<()> {
        let meta = serde_json::json!({
            "agent": id,
            "name": bot_name(id),
            "sub": true,
            "made_by": sub.made_by,
            "made_at": sub.made_at,
            "task": sub.task.as_deref().map(crate::secrets::redact),
            "reason": why.as_str(),
            "archived_at": stamp,
            "archived_ms": now_ms_u64(),
        });
        fs::write(
            dir.join("meta.json"),
            serde_json::to_string_pretty(&meta)? + "\n",
        )?;
        let memory = crate::memory::read(id);
        if !memory.trim().is_empty() {
            fs::write(dir.join("memory.md"), memory)?;
        }
        crate::transcript::archive_and_clear(id, &dir)
    })();
    if let Err(err) = written {
        // A copy made before the failure may be all that is left of the
        // chat: only a folder without one goes.
        if !dir.join("messages.jsonl").exists() {
            let _ = fs::remove_dir_all(&dir);
        }
        return Err(err.context(format!("its chat could not be kept in {}", dir.display())));
    }
    eprintln!(
        "[crew] sub bot {id} ({}): chat kept in {}",
        why.as_str(),
        dir.display()
    );
    Ok(dir)
}

/// Who hears that sub bot `id` came or went: the bots of its group and its
/// maker. `None` for any other bot: everyone, as before.
pub(super) fn roster_audience(id: &str) -> Option<HashSet<String>> {
    let sub = perms::sub_of(&perms::load(), id).cloned()?;
    let groups = crate::groups::load().unwrap_or_default();
    let mut who: HashSet<String> = crate::groups::group_of(&groups, id)
        .map(|g| crate::group_archive::bot_ids(g).into_iter().collect())
        .unwrap_or_default();
    who.insert(sub.made_by);
    Some(who)
}

#[cfg(test)]
mod tests {
    use super::super::daemon_tests::fake_bot;
    use super::super::daemon_tests::{eventually, test_id, wait_idle};
    use super::*;
    use crate::groups::{SidebarGroup, WorktreeChoice};
    use crate::perms::Cleanup;

    const MIN: u64 = 60_000;
    const T: u64 = 1_000 * 24 * 60 * MIN;

    fn sub_made(at: u64) -> Sub {
        Sub::new("lead", at)
    }

    fn here(active_at: u64) -> State {
        State {
            maker_here: true,
            active_at,
            ..State::default()
        }
    }

    fn warned(due_at: u64, at: u64) -> Option<Warned> {
        Some(Warned { due_at, at })
    }

    #[test]
    fn a_sub_bot_goes_after_it_rested_and_its_maker_heard_once() {
        let sub = sub_made(T);
        let st = here(0);
        assert_eq!(due(&sub, &st, T + 27 * MIN), Due::Keep);
        // Two minutes before: the maker hears, once.
        assert_eq!(
            due(&sub, &st, T + 28 * MIN),
            Due::Warn {
                why: Why::Idle,
                due_at: T + 30 * MIN
            }
        );
        let told = State {
            warned: warned(T + 30 * MIN, T + 28 * MIN),
            ..st
        };
        assert_eq!(
            due(&sub, &told, T + 29 * MIN),
            Due::Keep,
            "no second warning"
        );
        assert_eq!(
            due(&sub, &told, T + 30 * MIN - 1),
            Due::Keep,
            "not a moment early"
        );
        assert_eq!(due(&sub, &told, T + 30 * MIN), Due::Remove(Why::Idle));
        // Its own time: 10 minutes.
        let short = Sub {
            idle_min: 10,
            ..sub.clone()
        };
        assert_eq!(
            due(&short, &st, T + 8 * MIN),
            Due::Warn {
                why: Why::Idle,
                due_at: T + 10 * MIN
            }
        );
    }

    #[test]
    fn a_maker_in_a_turn_is_not_warned_and_nothing_goes_before_it_could_read() {
        let sub = sub_made(T);
        let busy = State {
            maker_busy: true,
            ..here(0)
        };
        // Its line would wait out the turn: not told, so not clocked.
        assert_eq!(due(&sub, &busy, T + 29 * MIN), Due::Keep);
        assert_eq!(due(&sub, &busy, T + 5 * 60 * MIN), Due::Keep);
        // Told while it was free, then busy again past the time: it stays
        // until the maker has a moment.
        let told = State {
            maker_busy: true,
            warned: warned(T + 30 * MIN, T + 28 * MIN),
            ..here(0)
        };
        assert_eq!(due(&sub, &told, T + 40 * MIN), Due::Keep);
        let free = State {
            maker_busy: false,
            ..told
        };
        assert_eq!(due(&sub, &free, T + 40 * MIN), Due::Remove(Why::Idle));
        // Free: told as before.
        assert_eq!(
            due(
                &sub,
                &State {
                    maker_busy: false,
                    ..here(0)
                },
                T + 28 * MIN
            ),
            Due::Warn {
                why: Why::Idle,
                due_at: T + 30 * MIN
            }
        );
    }

    #[test]
    fn nothing_goes_while_it_works_and_a_new_line_starts_the_clock_again() {
        let sub = sub_made(T);
        let busy = State {
            busy: true,
            warned: warned(T + 30 * MIN, T + 28 * MIN),
            ..here(0)
        };
        for now in [T + 30 * MIN, T + 5 * 60 * MIN, T + LIFETIME_MS + 60 * MIN] {
            assert_eq!(due(&sub, &busy, now), Due::Keep, "{now}");
        }
        // A line at 29 minutes: it rests from then, and the warning given
        // for the old time is spent.
        let again = State {
            warned: warned(T + 30 * MIN, T + 28 * MIN),
            ..here(T + 29 * MIN)
        };
        assert_eq!(due(&sub, &again, T + 31 * MIN), Due::Keep);
        assert_eq!(
            due(&sub, &again, T + 57 * MIN),
            Due::Warn {
                why: Why::Idle,
                due_at: T + 59 * MIN
            }
        );
        // A group's lead and a router representative stay.
        let kept = State {
            kept: true,
            ..here(0)
        };
        assert_eq!(due(&sub, &kept, T + LIFETIME_MS * 2), Due::Keep);
        assert_eq!(
            due(
                &sub,
                &State {
                    maker_here: false,
                    ..kept
                },
                T + LIFETIME_MS * 2
            ),
            Due::Keep
        );
    }

    #[test]
    fn after_a_restart_the_maker_hears_before_anything_goes() {
        let sub = sub_made(T);
        // Long past its time, nothing said yet in this daemon.
        let now = T + 5 * 60 * MIN;
        assert_eq!(
            due(&sub, &here(0), now),
            Due::Warn {
                why: Why::Idle,
                due_at: T + 30 * MIN
            }
        );
        let told = State {
            warned: warned(T + 30 * MIN, now),
            ..here(0)
        };
        assert_eq!(due(&sub, &told, now + MIN), Due::Keep);
        assert_eq!(
            due(&sub, &told, now + WARN_BEFORE_MS),
            Due::Remove(Why::Idle)
        );
    }

    #[test]
    fn a_day_old_sub_bot_goes_once_it_is_done() {
        let sub = sub_made(T);
        let day = T + LIFETIME_MS;
        // Busy all day, then a line just now: the day is up first.
        let st = here(day - 10 * MIN);
        assert_eq!(due_at(&sub, st.active_at), (day, Why::Lifetime));
        assert_eq!(due(&sub, &st, day - 3 * MIN), Due::Keep);
        assert_eq!(
            due(&sub, &st, day - 2 * MIN),
            Due::Warn {
                why: Why::Lifetime,
                due_at: day
            }
        );
        let told = State {
            warned: warned(day, day - 2 * MIN),
            ..st
        };
        // Working past its day: it waits.
        assert_eq!(
            due(&sub, &State { busy: true, ..told }, day + 60 * MIN),
            Due::Keep
        );
        // Done since (busy again moved `active_at`): it goes, no new warning.
        let done = State {
            warned: warned(day, day - 2 * MIN),
            ..here(day + 60 * MIN)
        };
        assert_eq!(due(&sub, &done, day + 61 * MIN), Due::Remove(Why::Lifetime));
        // A line with no time has no day's end.
        assert_eq!(due_at(&sub_made(0), T), (T + 30 * MIN, Why::Idle));
    }

    #[test]
    fn a_sub_bot_whose_maker_is_gone_goes_once_done_with_no_one_to_tell() {
        let sub = sub_made(T);
        let gone = State {
            maker_here: false,
            ..here(T)
        };
        assert_eq!(due(&sub, &gone, T + MIN), Due::Remove(Why::MakerGone));
        assert_eq!(
            due(&sub, &State { busy: true, ..gone }, T + MIN),
            Due::Keep,
            "working: after it is done"
        );
        // A bot that took the maker's id later is not its maker.
        let reused = Sub {
            maker_gone: true,
            ..sub
        };
        assert_eq!(due(&reused, &here(T), T + MIN), Due::Remove(Why::MakerGone));
    }

    fn plain_chat(text: &str) {
        assert!(!text.contains("crew "), "{text}");
        assert!(!text.contains('`'), "{text}");
        assert!(!text.contains("--"), "{text}");
    }

    #[test]
    fn the_words_are_whole_sentences() {
        let sub = Sub {
            idle_min: 30,
            ..sub_made(T)
        };
        for ko in [true, false] {
            for why in [Why::Idle, Why::Lifetime] {
                for keeps in [true, false] {
                    let words = warn_words("kid", &sub, why, keeps, ko);
                    assert!(words.ends_with('.'), "{words}");
                    assert!(words.contains("kid"), "{words}");
                    let shown = warn_shown("kid", &sub, why, keeps, ko);
                    assert!(shown.ends_with('.'), "{shown}");
                    plain_chat(&shown);
                }
            }
        }
        let heard = warn_words("kid", &sub, Why::Idle, true, true);
        assert!(heard.contains("30분 동안 쉬어서 2분 뒤에 지워요. 대화는 보관해요."));
        assert!(heard.contains("`crew tell kid"));
        assert_eq!(
            warn_shown("kid", &sub, Why::Idle, true, true),
            "서브 봇 'kid'가 30분 동안 쉬고 있어서 2분 뒤에 지워요. 대화는 보관해요."
        );
        assert_eq!(
            warn_shown("kid", &sub, Why::Idle, false, true),
            "서브 봇 'kid'가 30분 동안 쉬고 있어서 2분 뒤에 지워요. 대화는 보관하지 않아요."
        );
        assert_eq!(
            warn_shown("kid", &sub, Why::Lifetime, true, true),
            "서브 봇 'kid'를 만든 지 24시간이 지나서 2분 뒤에 지워요. 일하는 중이면 끝난 뒤에 지워요. 대화는 보관해요."
        );
        assert_eq!(
            warn_shown("kid", &sub, Why::Lifetime, false, true),
            "서브 봇 'kid'를 만든 지 24시간이 지나서 2분 뒤에 지워요. 일하는 중이면 끝난 뒤에 지워요. 대화는 보관하지 않아요."
        );
        assert!(warn_words("kid", &sub, Why::Lifetime, true, true).contains("그 봇(kid)"));
        assert_eq!(
            warn_shown("kid", &sub, Why::Idle, true, false),
            "The sub bot 'kid' has been idle for 30 minutes, so Crew removes it in 2 minutes. Its chat is kept."
        );
        assert_eq!(
            warn_shown("kid", &sub, Why::Idle, false, false),
            "The sub bot 'kid' has been idle for 30 minutes, so Crew removes it in 2 minutes. Its chat is not kept."
        );
        assert_eq!(
            warn_shown("kid", &sub, Why::Lifetime, true, false),
            "The sub bot 'kid' was made 24 hours ago, so Crew removes it in 2 minutes, or once it finishes what it is doing. Its chat is kept."
        );
        assert_eq!(
            warn_shown("kid", &sub, Why::Lifetime, false, false),
            "The sub bot 'kid' was made 24 hours ago, so Crew removes it in 2 minutes, or once it finishes what it is doing. Its chat is not kept."
        );
        assert!(warn_words("kid", &sub, Why::Idle, true, false).contains("`crew tell kid`"));
        assert!(warn_words("kid", &sub, Why::Lifetime, true, false).contains("Get any result"));
        let kept = |archived| Kept {
            maker: "lead".into(),
            name: "'API 조사'".into(),
            archived,
        };
        assert_eq!(
            kept(true).words(true),
            "서브 봇 'API 조사'를 정리했어요. 대화는 보관해 뒀어요."
        );
        assert_eq!(
            kept(false).words(true),
            "서브 봇 'API 조사'를 정리했어요. 대화는 보관하지 않았어요."
        );
        assert_eq!(
            kept(true).words(false),
            "Crew cleared away the sub bot 'API 조사'. Its chat is kept."
        );
    }

    /// A name with a batchim takes 이/을. A name that ends in a vowel takes 가/를.
    /// The chat line names the bot and leaves out the id and the command.
    #[test]
    fn the_shown_line_follows_the_name_and_leaves_the_id_out() {
        paths::testing::with_home("subs-shown", || {
            let sub = Sub {
                idle_min: 30,
                ..sub_made(T)
            };
            let photo = test_id("photo");
            let api = test_id("api");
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
            assert_eq!(
                warn_shown(&photo, &sub, Why::Idle, true, true),
                "서브 봇 '1:1 문의 사진'이 30분 동안 쉬고 있어서 2분 뒤에 지워요. 대화는 보관해요."
            );
            assert_eq!(
                warn_shown(&api, &sub, Why::Idle, false, true),
                "서브 봇 'API 조사'가 30분 동안 쉬고 있어서 2분 뒤에 지워요. 대화는 보관하지 않아요."
            );
            assert_eq!(
                warn_shown(&photo, &sub, Why::Lifetime, true, true),
                "서브 봇 '1:1 문의 사진'을 만든 지 24시간이 지나서 2분 뒤에 지워요. 일하는 중이면 끝난 뒤에 지워요. 대화는 보관해요."
            );
            assert_eq!(
                warn_shown(&api, &sub, Why::Lifetime, false, true),
                "서브 봇 'API 조사'를 만든 지 24시간이 지나서 2분 뒤에 지워요. 일하는 중이면 끝난 뒤에 지워요. 대화는 보관하지 않아요."
            );
            assert_eq!(
                warn_shown(&photo, &sub, Why::Idle, true, false),
                "The sub bot '1:1 문의 사진' has been idle for 30 minutes, so Crew removes it in 2 minutes. Its chat is kept."
            );
            assert_eq!(
                warn_shown(&api, &sub, Why::Lifetime, false, false),
                "The sub bot 'API 조사' was made 24 hours ago, so Crew removes it in 2 minutes, or once it finishes what it is doing. Its chat is not kept."
            );
            assert_eq!(
                stays_words(&photo, false),
                "'1:1 문의 사진' is no longer a sub bot, so Crew does not remove it."
            );
            for id in [&photo, &api] {
                for ko in [true, false] {
                    for why in [Why::Idle, Why::Lifetime] {
                        for keeps in [true, false] {
                            let shown = warn_shown(id, &sub, why, keeps, ko);
                            plain_chat(&shown);
                            assert!(!shown.contains(id.as_str()), "{shown}");
                            let heard = warn_words(id, &sub, why, keeps, ko);
                            assert!(heard.contains(id.as_str()), "{heard}");
                        }
                    }
                }
                let idle = warn_words(id, &sub, Why::Idle, true, true);
                assert!(idle.contains("`crew tell"), "{idle}");
            }
            configs().lock().unwrap().remove(&photo);
            configs().lock().unwrap().remove(&api);
        });
    }

    /// The maker cannot take a turn. The chat keeps the short line, and nothing
    /// is queued for a later prompt.
    #[test]
    fn a_maker_that_cannot_be_woken_keeps_only_the_short_line() {
        paths::testing::with_home("subs-unwoken", || {
            let maker = test_id("lead");
            let kid = test_id("photo");
            persist_config(&AgentConfig::new(
                maker.clone(),
                "대표".into(),
                vec!["echo".into()],
                None,
            ))
            .unwrap();
            persist_config(&AgentConfig::new(
                kid.clone(),
                "1:1 문의 사진".into(),
                vec!["echo".into()],
                None,
            ))
            .unwrap();
            let sub = Sub {
                made_by: maker.clone(),
                idle_min: 30,
                ..Sub::new(&maker, T)
            };
            warn_maker(&kid, &sub, Why::Idle);
            let texts: Vec<String> = crate::transcript::messages(&maker)
                .iter()
                .map(|m| m.text.clone())
                .collect();
            assert_eq!(
                texts,
                vec!["서브 봇 '1:1 문의 사진'이 30분 동안 쉬고 있어서 2분 뒤에 지워요. 대화는 보관해요.".to_string()]
            );
            plain_chat(&texts[0]);
            assert!(!texts[0].contains(&kid));
            assert!(prompts().lock().unwrap().get(&maker).is_none());
            paths::write_locale("en");
            warn_maker(&kid, &sub, Why::Lifetime);
            let texts: Vec<String> = crate::transcript::messages(&maker)
                .iter()
                .map(|m| m.text.clone())
                .collect();
            assert_eq!(
                texts[1],
                "The sub bot '1:1 문의 사진' was made 24 hours ago, so Crew removes it in 2 minutes, or once it finishes what it is doing. Its chat is kept."
            );
            plain_chat(&texts[1]);
            assert!(!texts[1].contains(&kid));
            configs().lock().unwrap().remove(&maker);
            configs().lock().unwrap().remove(&kid);
        });
    }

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

    /// `kid` is `lead`'s sub bot, made `ago` ms back.
    fn make_sub(lead: &str, kid: &str, ago: u64) -> u64 {
        let made_at = now_ms_u64() - ago;
        perms::update(|book| {
            book.entry(kid.to_string()).or_default().sub = Some(Sub::new(lead, made_at))
        })
        .unwrap();
        made_at
    }

    fn kept_dirs(id: &str) -> Vec<std::path::PathBuf> {
        let root = paths::home_dir()
            .join("archive")
            .join(paths::safe_agent_id(id));
        std::fs::read_dir(root)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    }

    fn meta(dir: &std::path::Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).unwrap()).unwrap()
    }

    fn said(id: &str, text: &str) -> bool {
        crate::transcript::messages(id)
            .iter()
            .any(|m| m.text.contains(text))
    }

    fn forget_track(id: &str) {
        tracks().lock().unwrap().remove(id);
    }

    #[test]
    fn a_resting_sub_bot_is_cleared_away_with_its_chat_kept_and_its_maker_told() {
        paths::testing::with_home("subs-rest", || {
            let ko = paths::locale() == "ko";
            let (lead, kid, plain) = (test_id("lead"), test_id("kid"), test_id("plain"));
            for id in [&lead, &kid, &plain] {
                fake_bot(id, "");
            }
            crate::groups::save(&[group("g1", &[&lead, &kid, &plain], Some(&lead))]).unwrap();
            crate::transcript::push_crew_note(&kid, "found the API docs");
            let made_at = make_sub(&lead, &kid, 0);
            let t0 = now_ms_u64();

            tick_at(t0 + 27 * MIN);
            assert!(
                !crate::transcript::messages(&lead)
                    .iter()
                    .any(|m| m.from == "crew"),
                "too early to tell"
            );
            // 28 minutes rested: the maker hears, once, and nothing goes yet.
            tick_at(t0 + 28 * MIN);
            let line = perms::sub_of(&perms::load(), &kid).unwrap().clone();
            let heard = warn_words(&kid, &line, Why::Idle, true, ko);
            let warning = warn_shown(&kid, &line, Why::Idle, true, ko);
            assert!(said(&lead, &warning), "the maker was told");
            plain_chat(&warning);
            assert!(
                heard.contains(&kid) && heard.contains("crew tell"),
                "{heard}"
            );
            assert!(known_agent(&kid));
            let due = clears_at(&kid).unwrap();
            assert!(due >= made_at + 30 * MIN && due <= t0 + 30 * MIN, "{due}");
            tick_at(t0 + 29 * MIN);
            let told = crate::transcript::messages(&lead)
                .iter()
                .filter(|m| m.text == warning)
                .count();
            assert_eq!(told, 1, "told once");
            assert!(known_agent(&kid));

            // Its time and the two minutes are up: gone, its chat kept, once
            // the maker has read the warning (its turn is over).
            let kid_heard = kid.clone();
            eventually(
                Duration::from_secs(10),
                "the prompt was not written",
                || {
                    std::fs::read_to_string(paths::home_dir().join("prompt"))
                        .ok()
                        .is_some_and(|prompt| {
                            prompt.contains(&kid_heard) && prompt.contains("crew tell")
                        })
                },
            );
            wait_idle(&lead);
            tick_at(t0 + 30 * MIN);
            assert!(!known_agent(&kid));
            assert!(perms::sub_of(&perms::load(), &kid).is_none());
            let dirs = kept_dirs(&kid);
            assert_eq!(dirs.len(), 1);
            let m = meta(&dirs[0]);
            assert_eq!(
                (
                    m["sub"].as_bool(),
                    m["reason"].as_str(),
                    m["made_by"].as_str()
                ),
                (Some(true), Some("idle"), Some(lead.as_str()))
            );
            assert!(std::fs::read_to_string(dirs[0].join("messages.jsonl"))
                .unwrap()
                .contains("found the API docs"));
            let note = Kept {
                maker: lead.clone(),
                name: format!("'{kid}'"),
                archived: true,
            }
            .words(ko);
            assert!(said(&lead, &note), "the maker's chat says so");
            assert!(clears_at(&kid).is_none());

            // A plain bot is never cleared away, however long it rests.
            tick_at(t0 + 10 * LIFETIME_MS);
            assert!(known_agent(&plain) && known_agent(&lead));
            for id in [&lead, &plain] {
                remove_agent(id).unwrap();
            }
        });
    }

    #[test]
    fn a_busy_sub_bot_stays_and_a_line_to_it_starts_its_clock_again() {
        paths::testing::with_home("subs-busy", || {
            let (lead, kid, kid2) = (test_id("lead"), test_id("kid"), test_id("kid2"));
            for id in [&lead, &kid, &kid2] {
                fake_bot(id, "");
            }
            crate::groups::save(&[group("g1", &[&lead, &kid, &kid2], Some(&lead))]).unwrap();
            make_sub(&lead, &kid, 0);
            let t0 = now_ms_u64();

            // A card open in its chat, then a line waiting for it: it stays,
            // and its maker hears nothing.
            let ask = AskQuestion {
                question: "Which API?".into(),
                options: vec!["A".into(), "B".into()],
                ..Default::default()
            };
            let (card, _rx) = start_card(&kid, &[ask], None, None, false, None, None).unwrap();
            for at in [t0 + 40 * MIN, t0 + LIFETIME_MS + MIN] {
                tick_at(at);
                assert!(known_agent(&kid), "an open card keeps it");
            }
            assert!(clears_at(&kid).is_none(), "no time while busy");
            close_crew_card(&kid, &card, "done");
            forget_track(&kid);
            inbox()
                .lock()
                .unwrap()
                .entry(kid.clone())
                .or_default()
                .push_back(PendingDelivery {
                    text: "more work".into(),
                    newline: true,
                    msg_id: None,
                    joins: false,
                    origin: TurnOrigin::user(),
                    then: VecDeque::new(),
                    parked: false,
                    report: false,
                });
            tick_at(t0 + 40 * MIN);
            tick_at(t0 + 42 * MIN);
            assert!(known_agent(&kid), "a waiting line keeps it");
            assert!(
                !crate::transcript::messages(&lead)
                    .iter()
                    .any(|m| m.from == "crew"),
                "nobody told"
            );
            clear_inbox(&kid);
            forget_track(&kid);
            tick_at(t0 + 40 * MIN);
            wait_idle(&lead);
            // The warning wakes its maker on its own thread: a turn that has
            // not begun yet, or has not let go, holds the removal back, so
            // the tick comes again until the maker is free.
            eventually(Duration::from_secs(10), "done: cleared away", || {
                tick_at(t0 + 42 * MIN);
                !known_agent(&kid)
            });

            // Warned, then a line comes: the clock starts again from it, and
            // the old warning does not let it go.
            make_sub(&lead, &kid2, 29 * MIN);
            let now = now_ms_u64();
            wait_idle(&lead);
            eventually(Duration::from_secs(10), "warned", || {
                tick_at(now);
                tracks().lock().unwrap()[&kid2].warned.is_some()
            });
            crate::transcript::push_crew_note(&kid2, "a new job");
            tick_at(now + WARN_BEFORE_MS);
            assert!(known_agent(&kid2));
            assert!(
                clears_at(&kid2).unwrap() >= now + 29 * MIN,
                "rests from the new line"
            );

            // Being removed by someone else, or a turn starting: left alone.
            let closing = Closing::mark(&kid2).unwrap();
            tick_at(now + LIFETIME_MS * 2);
            assert!(known_agent(&kid2));
            drop(closing);
            let start = claim_start(&kid2).unwrap();
            assert!(busy(&kid2));
            tick_at(now + LIFETIME_MS * 2);
            tick_at(now + LIFETIME_MS * 2 + WARN_BEFORE_MS);
            assert!(known_agent(&kid2), "a start under way keeps it");
            drop(start);
            for id in [&lead, &kid2] {
                remove_agent(id).unwrap();
            }
        });
    }

    #[test]
    fn a_sub_bot_outlives_a_maker_removed_while_it_works_and_goes_once_done() {
        paths::testing::with_home("subs-maker", || {
            let (lead, kid, other) = (test_id("lead"), test_id("kid"), test_id("other"));
            for id in [&lead, &kid, &other] {
                fake_bot(id, "");
            }
            make_sub(&lead, &kid, MIN);
            let ask = AskQuestion {
                question: "Go on?".into(),
                options: vec!["Yes".into(), "No".into()],
                ..Default::default()
            };
            let (card, _rx) = start_card(&kid, &[ask], None, None, false, None, None).unwrap();
            remove_agent(&lead).unwrap();
            assert!(
                perms::sub_of(&perms::load(), &kid).unwrap().maker_gone,
                "its line says its maker is gone"
            );
            tick_at(now_ms_u64());
            assert!(known_agent(&kid), "working: not touched");
            close_crew_card(&kid, &card, "done");
            tick_at(now_ms_u64());
            assert!(!known_agent(&kid), "done: cleared away");
            assert_eq!(meta(&kept_dirs(&kid)[0])["reason"], "maker gone");
            remove_agent(&other).unwrap();
        });
    }

    #[test]
    fn the_start_drops_lines_of_gone_bots_and_clears_away_orphans() {
        paths::testing::with_home("subs-start", || {
            let (orphan, lead, kid, held) = (
                test_id("orphan"),
                test_id("lead"),
                test_id("kid"),
                test_id("held"),
            );
            for id in [&orphan, &lead, &kid, &held] {
                fake_bot(id, "");
            }
            make_sub("nobody-left", &orphan, MIN);
            make_sub(&lead, &kid, MIN);
            perms::update(|book| {
                book.entry("ghost".into()).or_default().cleanup = Some(Cleanup {
                    idle_min: 60,
                    ..Cleanup::default()
                });
                book.entry(held.clone()).or_default().cleanup = Some(Cleanup {
                    idle_min: 60,
                    ..Cleanup::default()
                });
            })
            .unwrap();
            // `held` is kept with an archived group: its line stays.
            crate::groups::save(&[group("ga", &[&held], None)]).unwrap();
            archive_group("ga", false, None).unwrap();
            // With the archived groups unreadable, nothing is swept.
            let archived = paths::home_dir().join("archived-groups.json");
            let raw = std::fs::read_to_string(&archived).unwrap();
            std::fs::write(&archived, "{broken").unwrap();
            sweep_at_start();
            assert!(perms::load().contains_key("ghost") && perms::load().contains_key(&held));
            std::fs::write(&archived, raw).unwrap();
            sweep_at_start();
            let book = perms::load();
            assert!(!book.contains_key("ghost"));
            assert!(
                book.contains_key(&held),
                "a bot kept with its group is still here"
            );
            assert!(book[&orphan].sub.as_ref().unwrap().maker_gone);
            assert!(!book[&kid].sub.as_ref().unwrap().maker_gone);
            tick_at(now_ms_u64());
            assert!(!known_agent(&orphan), "the orphan is cleared away");
            assert!(known_agent(&kid), "a sub bot with its maker stays");
            for id in [&lead, &kid] {
                remove_agent(id).unwrap();
            }
        });
    }

    #[test]
    fn a_maker_that_keeps_no_chats_and_a_chat_that_cannot_be_kept() {
        paths::testing::with_home("subs-keep", || {
            let ko = paths::locale() == "ko";
            let (lead, kid, kid2) = (test_id("lead"), test_id("kid"), test_id("kid2"));
            for id in [&lead, &kid, &kid2] {
                fake_bot(id, "");
            }
            crate::groups::save(&[group("g1", &[&lead, &kid, &kid2], Some(&lead))]).unwrap();
            crate::transcript::push_crew_note(&kid2, "keep me");
            make_sub(&lead, &kid2, 0);
            let t0 = now_ms_u64();

            // The kept chat cannot be written: the bot stays with its chat,
            // and is not tried again for a while.
            let blocker = paths::home_dir()
                .join("archive")
                .join(paths::safe_agent_id(&kid2));
            std::fs::create_dir_all(blocker.parent().unwrap()).unwrap();
            std::fs::write(&blocker, "in the way").unwrap();
            tick_at(t0 + 28 * MIN);
            wait_idle(&lead);
            tick_at(t0 + 30 * MIN);
            assert!(known_agent(&kid2), "not removed");
            assert!(said(&kid2, "keep me"), "its chat is all there");
            std::fs::remove_file(&blocker).unwrap();
            tick_at(t0 + 31 * MIN);
            assert!(known_agent(&kid2), "it waits before trying again");
            tick_at(t0 + 30 * MIN + RETRY_MS);
            assert!(!known_agent(&kid2), "tried again");
            assert_eq!(kept_dirs(&kid2).len(), 1);

            // Its maker keeps none: gone with no copy, and the note says so.
            perms::update(|book| {
                book.entry(lead.clone()).or_default().cleanup = Some(Cleanup {
                    archive_on_remove: false,
                    ..Cleanup::default()
                })
            })
            .unwrap();
            make_sub(&lead, &kid, 0);
            let t1 = now_ms_u64();
            tick_at(t1 + 28 * MIN);
            let line = perms::sub_of(&perms::load(), &kid).unwrap().clone();
            let heard = warn_words(&kid, &line, Why::Idle, false, ko);
            let shown = warn_shown(&kid, &line, Why::Idle, false, ko);
            assert!(said(&lead, &shown));
            plain_chat(&shown);
            assert!(
                shown.contains(if ko {
                    "보관하지 않아요"
                } else {
                    "not kept"
                }),
                "{shown}"
            );
            assert!(
                heard.contains(&kid) && heard.contains("crew tell"),
                "{heard}"
            );
            let kid_heard = kid.clone();
            eventually(
                Duration::from_secs(10),
                "the prompt was not written",
                || {
                    std::fs::read_to_string(paths::home_dir().join("prompt"))
                        .ok()
                        .is_some_and(|prompt| {
                            prompt.contains(&kid_heard) && prompt.contains("crew tell")
                        })
                },
            );
            wait_idle(&lead);
            tick_at(t1 + 30 * MIN);
            assert!(!known_agent(&kid));
            assert!(kept_dirs(&kid).is_empty(), "no copy kept");
            let note = Kept {
                maker: lead.clone(),
                name: format!("'{kid}'"),
                archived: false,
            }
            .words(ko);
            assert!(said(&lead, &note));
            remove_agent(&lead).unwrap();
        });
    }

    #[test]
    fn removing_a_sub_bot_keeps_its_chat_and_a_plain_bot_goes_as_before() {
        paths::testing::with_home("subs-remove", || {
            let (lead, kid, kid2, plain) = (
                test_id("lead"),
                test_id("kid"),
                test_id("kid2"),
                test_id("plain"),
            );
            for id in [&lead, &kid, &kid2, &plain] {
                fake_bot(id, "");
            }
            crate::groups::save(&[
                group("g1", &[&lead, &kid, &kid2], Some(&lead)),
                group("g2", &[&plain], None),
            ])
            .unwrap();
            make_sub(&lead, &kid, MIN);
            make_sub(&lead, &kid2, MIN);
            crate::transcript::push_crew_note(&kid, "kept line");

            // Who hears a sub bot come and go: its group and its maker.
            let heard = roster_audience(&kid).unwrap();
            assert!(heard.contains(&lead) && heard.contains(&kid2) && !heard.contains(&plain));
            assert!(roster_audience(&plain).is_none(), "any other bot: everyone");

            // The card for removing it says its chat is kept.
            let ko = paths::locale() == "ko";
            let (_, about, _) =
                manage::card_words(&lead, &Request::RemoveAgent { id: kid.clone() }, ko);
            assert!(
                about.contains(if ko {
                    "대화는 보관하고"
                } else {
                    "chat is kept"
                }),
                "{about}"
            );
            let (_, about, _) =
                manage::card_words(&lead, &Request::RemoveAgent { id: plain.clone() }, ko);
            assert!(!about.contains(if ko { "보관" } else { "kept" }), "{about}");

            // Its maker removes it.
            assert!(matches!(
                manage::execute(&lead, Request::RemoveAgent { id: kid.clone() }, false).first(),
                Some(Event::Ok)
            ));
            assert!(!known_agent(&kid));
            let dirs = kept_dirs(&kid);
            assert_eq!(meta(&dirs[0])["reason"], "removed by lead");
            assert!(std::fs::read_to_string(dirs[0].join("messages.jsonl"))
                .unwrap()
                .contains("kept line"));
            // The user removes one.
            remove_agent(&kid2).unwrap();
            assert_eq!(meta(&kept_dirs(&kid2)[0])["reason"], "removed by user");
            // A plain bot: nothing kept, as before.
            remove_agent(&plain).unwrap();
            assert!(kept_dirs(&plain).is_empty());
            remove_agent(&lead).unwrap();
        });
    }
}
