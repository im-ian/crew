//! Sub bots Crew clears away by itself: one that has rested `Sub.idle_min`
//! minutes, one a day old, and one whose maker is gone. Never while it
//! works or anything waits on it or for it. Its maker hears two minutes
//! before (a plain tell, which starts its turn, so it can still hand the bot
//! more work), and its chat is kept first under `archive/<id>/<stamp>` when
//! the maker keeps them (`Perms.archive_on_remove`, on by default). A chat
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
    /// When anything last happened in it (ms).
    pub active_at: u64,
    pub warned: Option<Warned>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Due {
    Keep,
    /// Tell the maker it goes at `due_at`.
    Warn { why: Why, due_at: u64 },
    Remove(Why),
}

/// When the sub bot goes as things stand, and why: `idle_min` after it was
/// last active, or a day after it was made, whichever comes first.
pub(super) fn due_at(sub: &Sub, active_at: u64) -> (u64, Why) {
    let idle = sub.made_at.max(active_at).saturating_add(u64::from(sub.idle_min) * 60_000);
    // A line with no time (none is written so) has no day's end.
    if sub.made_at > 0 && sub.made_at.saturating_add(LIFETIME_MS) <= idle {
        return (sub.made_at + LIFETIME_MS, Why::Lifetime);
    }
    (idle, Why::Idle)
}

/// What to do with a sub bot now. It goes only once its maker was told,
/// two minutes before, about this very time: when it was busy again since,
/// the time moved and the maker is told again. A bot whose maker is gone
/// goes once it is done, with no one to tell.
pub(super) fn due(sub: &Sub, st: &State, now: u64) -> Due {
    if st.kept || st.busy {
        return Due::Keep;
    }
    if !st.maker_here || sub.maker_gone {
        return Due::Remove(Why::MakerGone);
    }
    let (at, why) = due_at(sub, st.active_at);
    match st.warned.filter(|w| w.due_at == at) {
        None if now.saturating_add(WARN_BEFORE_MS) >= at => Due::Warn { why, due_at: at },
        None => Due::Keep,
        Some(w) if now >= at && now >= w.at.saturating_add(WARN_BEFORE_MS) => Due::Remove(why),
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

/// When sub bot `id` goes, for the bot list.
pub(super) fn clears_at(id: &str) -> Option<u64> {
    tracks().lock().ok()?.get(id)?.clears_at
}

/// Working or about to: what a look at the bot itself says, cheaply.
fn working(id: &str) -> bool {
    matches!(live_status(id), Ok(AgentStatus::Working | AgentStatus::Blocked)) || !inbox_is_empty(id)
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
        || agents().lock().ok().and_then(|m| m.get(id).map(|a| !a.watch().is_empty())).unwrap_or(false)
        || crate::transcript::pending_approval(id).is_some()
        || !crate::transcript::pending_choices(id).is_empty()
        || waiting_map().get(id).is_some_and(|w| !w.is_empty())
}

/// Bots that are here: in the daemon, or kept with an archived group.
fn here_now() -> impl Fn(&str) -> bool {
    let archived: HashSet<String> =
        crate::group_archive::load().into_iter().flat_map(|g| g.bots.into_iter().map(|b| b.id)).collect();
    move |id: &str| known_agent(id) || archived.contains(id)
}

/// Once, as the daemon starts and before it takes requests: lines of bots
/// that are gone leave `perms.json`, and sub bots whose maker is one of them
/// are marked so; the first tick clears those away once they are done.
pub(super) fn sweep_at_start() {
    match perms::prune(here_now()) {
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
    let book = perms::load();
    let subs: Vec<(String, Sub)> =
        book.iter().filter_map(|(id, e)| e.sub.clone().filter(|_| known_agent(id)).map(|s| (id.clone(), s))).collect();
    if let Ok(mut map) = tracks().lock() {
        map.retain(|id, _| subs.iter().any(|(s, _)| s == id));
    }
    if subs.is_empty() {
        return;
    }
    let groups = crate::groups::load().unwrap_or_default();
    for (id, sub) in subs {
        let kept = perms::is_lead(&groups, &id) || crate::remote::is_rep(&id);
        let maker_here = known_agent(&sub.made_by);
        let mut track = tracks().lock().ok().and_then(|m| m.get(&id).copied()).unwrap_or_else(|| Track {
            // First seen (a restart, or a new bot): its chat's last rows.
            active_at: crate::transcript::last_rows(&id, 8).iter().map(|m| m.ts).max().unwrap_or(0),
            ..Track::default()
        });
        if let Some(ts) = crate::transcript::newest_row_ts(&id) {
            track.active_at = track.active_at.max(ts);
        }
        // One being removed already is left to that removal.
        let closing = is_closing(&id);
        let mut st = State { busy: closing || working(&id), kept, maker_here, active_at: track.active_at, warned: track.warned };
        let mut due_now = due(&sub, &st, now);
        // The long look only when something would be done.
        if due_now != Due::Keep {
            st.busy = closing || busy(&id);
            due_now = due(&sub, &st, now);
        }
        if st.busy {
            track.active_at = track.active_at.max(now);
        }
        match due_now {
            Due::Keep => {}
            Due::Warn { why, due_at } => {
                warn_maker(&id, &sub, why);
                track.warned = Some(Warned { due_at, at: now });
            }
            Due::Remove(_) if now < track.retry_at => {}
            Due::Remove(why) => match retire(&id, why) {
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
            },
        }
        track.clears_at = (!st.busy && !kept).then(|| {
            if !maker_here || sub.maker_gone {
                return now;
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
        eprintln!("[crew] {gone} kept sub bot chats over {} days old removed", crate::storage::SUB_ARCHIVE_DAYS);
    }
}

/// `name` in quotes, as the lines here write it.
fn quoted(id: &str) -> String {
    format!("'{}'", bot_name(id))
}

/// The maker keeps the chats of sub bots it loses.
fn keeps_chats(made_by: &str) -> bool {
    let groups = crate::groups::load().unwrap_or_default();
    perms::effective(&perms::load(), &groups, made_by).archive_on_remove
}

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

/// The maker hears, in a line that starts its turn, that its sub bot goes
/// in two minutes.
fn warn_maker(id: &str, sub: &Sub, why: Why) {
    let words = warn_words(id, sub, why, keeps_chats(&sub.made_by), paths::locale() == "ko");
    if let Err(err) = wake_from_crew(&sub.made_by, &words) {
        eprintln!("[crew] sub bot {id}: its maker {} was not told: {err:#}", sub.made_by);
    }
}

/// Sub bot `id` goes now, when it is still not busy once nothing more can
/// come to it. `false`: it was busy after all, and stays.
pub(super) fn retire(id: &str, why: Why) -> anyhow::Result<bool> {
    // One change about bots at a time: a bot's own request about this one
    // waits, or this does.
    let _one = manage::run_lock().lock().unwrap_or_else(|e| e.into_inner());
    // Marked first, inside the inbox lock: a tell from here on is refused
    // with an error instead of said "sent", so idle stays idle until it is
    // gone (the order `crew agent remove` keeps).
    let _closing = Closing::mark(id);
    if !known_agent(id) {
        return Ok(true);
    }
    if busy(id) {
        return Ok(false);
    }
    remove_agent_as(id, why)?;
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
            (true, true) => format!("서브 봇 {} 정리했어요. 대화는 보관해 뒀어요.", crate::ko_particle::object(&self.name)),
            (false, true) => format!("서브 봇 {} 정리했어요. 대화는 보관하지 않았어요.", crate::ko_particle::object(&self.name)),
            (true, false) => format!("Crew cleared away the sub bot {}. Its chat is kept.", self.name),
            (false, false) => format!("Crew cleared away the sub bot {}. Its chat was not kept.", self.name),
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
/// them. A plain bot is left as it always was (`None`). An error stops the
/// removal with nothing gone.
pub(super) fn keep_chat(id: &str, why: Why) -> anyhow::Result<Option<Kept>> {
    let Some(sub) = perms::sub_of(&perms::load(), id).cloned() else {
        return Ok(None);
    };
    let archived = keeps_chats(&sub.made_by);
    if archived {
        archive_chat(id, &sub, why)?;
    }
    Ok(Some(Kept { maker: sub.made_by, name: quoted(id), archived }))
}

/// The chat, its memory and a `meta.json` (`"sub": true`, its maker, job and
/// why it went) under `archive/<id>/<stamp>`, the way a reset keeps one.
/// The chat is emptied only once all of it is written.
fn archive_chat(id: &str, sub: &Sub, why: Why) -> anyhow::Result<std::path::PathBuf> {
    let stamp = paths::utc_timestamp();
    let mut dir = paths::archive_agent_dir(id, &stamp);
    // A reset in the same second.
    if dir.exists() {
        dir = paths::archive_agent_dir(id, &format!("{stamp}-sub"));
    }
    let written = (|| -> anyhow::Result<()> {
        fs::create_dir_all(&dir)?;
        let meta = serde_json::json!({
            "agent": id,
            "name": bot_name(id),
            "sub": true,
            "made_by": sub.made_by,
            "made_at": sub.made_at,
            "task": sub.task,
            "reason": why.as_str(),
            "archived_at": stamp,
            "archived_ms": now_ms_u64(),
        });
        fs::write(dir.join("meta.json"), serde_json::to_string_pretty(&meta)? + "\n")?;
        let memory = crate::memory::read(id);
        if !memory.trim().is_empty() {
            fs::write(dir.join("memory.md"), memory)?;
        }
        crate::transcript::archive_and_clear(id, &dir)
    })();
    if let Err(err) = written {
        let _ = fs::remove_dir_all(&dir);
        return Err(err.context(format!("its chat could not be kept in {}", dir.display())));
    }
    eprintln!("[crew] sub bot {id} ({}): chat kept in {}", why.as_str(), dir.display());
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
