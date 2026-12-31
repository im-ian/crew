//! Sub bots Crew clears away by itself: one that has rested `Sub.idle_min`
//! minutes, and one whose maker is gone. Never while it works or anything
//! waits on it or for it. Its maker hears two minutes before (a plain tell,
//! which starts its turn, so it can still hand the bot more work). The chat
//! shows a short line with the name. The prompt still has the id and how to
//! send more work. When the maker keeps them (`Cleanup.archive_on_remove`,
//! on by default) the bot is parked in `archived-groups.json` instead of
//! deleted: its chat, memory, session, face and pins stay, and the user can
//! bring it back for 30 days. Writing that record is what has to succeed. If
//! it cannot, the bot stays and is tried again a few minutes later. Older
//! copies under `archive/<id>/<stamp>` stay readable and still expire after
//! 30 days. They are not brought back.
//!
//! The clock is the bot's newest row, or now while it is busy, never the
//! time the sidebar shows (`last_ts` leaves a teammate's lines out, and a
//! sub bot hears only those). What was said and when lives in memory: after
//! a restart the maker is told again before anything goes.
//!
//! A sub bot that has rested 30 minutes also drops its resident CLI, and only
//! when that process is up: the full busy check runs then, not on every tick.
//! Owed work keeps the process. The bot, its chat, its memory, its session and
//! this clock stay. The next message waits for that process to exit, then
//! starts the same session. The chat gets no line for that. A bot that is not
//! a sub bot keeps its process.

use super::*;
use crate::perms::{self, Sub};

/// The maker hears this long before its sub bot goes.
pub(super) const WARN_BEFORE_MS: u64 = 2 * 60_000;
/// A removal that failed is tried again after this.
const RETRY_MS: u64 = 5 * 60_000;
/// Kept chats of sub bots are looked over this often.
const PRUNE_MS: u64 = 60 * 60_000;
/// A resting sub bot's resident CLI is closed after this. The bot, its chat,
/// memory, session and the cleanup clock stay. The next message starts the
/// same session again.
const PROCESS_REST_MS: u64 = 30 * 60_000;

/// Why a sub bot went, as its kept chat says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Why {
    Idle,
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

/// When the sub bot goes as things stand: `idle_min` after it was last
/// active. A line with no time counts from when it was made. The product is
/// saturated, so 30 days near the top of the clock does not wrap.
pub(super) fn due_at(sub: &Sub, active_at: u64) -> (u64, Why) {
    let from = sub.made_at.max(active_at).max(sub.idle_from);
    let idle = from.saturating_add(u64::from(sub.idle_min).saturating_mul(60_000));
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
        Some(w) if now >= at && now >= w.at.saturating_add(WARN_BEFORE_MS) && !st.maker_busy => Due::Remove(why),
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
    let archived = crate::group_archive::parked_ids()?;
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
    super::sweep_parked_sub_lines();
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
    super::sweep_parked_sub_lines();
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
            Due::Warn { due_at, .. } => {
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
                warn_maker(&id, &sub);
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
        if process_rested(st.busy || kept, track.active_at, now) {
            release_resting_cli(&id);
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
    purge_cleared_subs(now);
    let gone = crate::storage::prune_sub_archives(&paths::home_dir(), now);
    if gone > 0 {
        eprintln!(
            "[crew] {gone} kept sub bot chats over {} days old removed",
            crate::storage::SUB_ARCHIVE_DAYS
        );
    }
}

/// True when a sub bot has rested long enough to drop its resident CLI.
fn process_rested(busy: bool, active_at: u64, now: u64) -> bool {
    !busy && now.saturating_sub(active_at) >= PROCESS_REST_MS
}

/// Close `id`'s resident CLI when it is idle. A live process is the cheap
/// check. The full busy look, a removal already under way, and owed work run
/// only then, just before the close. A turn that started since the tick
/// looked keeps the process: `release_idle` checks again under the session
/// lock. No chat line.
fn release_resting_cli(id: &str) {
    let Some(session) = super::agents().lock().ok().and_then(|map| match map.get(id) {
        Some(super::LiveAgent::Headless(session)) => Some(std::sync::Arc::clone(session)),
        _ => None,
    }) else {
        return;
    };
    let has_live = crate::headless::has_resident_cli(&session);
    if !has_live {
        return;
    }
    if is_closing(id) || busy(id) || crate::owed_work::remains(id) {
        return;
    }
    crate::headless::release_idle(&session);
}

/// `name` in quotes, as the lines here write it.
fn quoted(id: &str) -> String {
    format!("'{}'", bot_name(id))
}

/// The maker keeps the chats of sub bots it loses. Once the maker is gone,
/// the choice copied then wins. A missing copy keeps them.
pub(super) fn keeps_chats(sub: &Sub) -> bool {
    if sub.maker_gone {
        return sub.archive.unwrap_or(true);
    }
    perms::cleanup_of(&perms::load(), &sub.made_by).archive_on_remove
}

/// Cleared sub bots past their deadline leave the archive. A readable mark
/// with `purge_at` due is the only one. A live bot loses the record and keeps
/// its files. A mark that cannot be read, and a bot the user archived, stay.
fn purge_cleared_subs(now: u64) {
    let _held = crate::group_archive::changing();
    let Some(mut list) = crate::group_archive::try_load() else { return };
    let now_i = i64::try_from(now).unwrap_or(i64::MAX);
    let mut drop_ids = Vec::new();
    let mut changed = false;
    list.retain(|group| {
        let Some(park) = group.cleared() else { return true };
        if park.purge_at > now_i {
            return true;
        }
        if let Some(id) = group.bots.first().map(|bot| bot.id.clone()) {
            drop_ids.push(id);
        }
        changed = true;
        false
    });
    if !changed {
        return;
    }
    for id in &drop_ids {
        if !known_agent(id) {
            super::purge_parked(id);
        }
    }
    if let Err(err) = crate::group_archive::save(&list) {
        eprintln!("[crew] cleared sub bots past 30 days stayed in the archive: {err:#}");
    }
}

/// `minutes` as a person says a rest: whole days when it divides into days,
/// whole hours when it divides into hours, otherwise minutes. One of anything
/// is singular in English. The chat warning, the spawn card and the note a
/// bot hears all use this.
pub(crate) fn rest_words(minutes: u32, ko: bool) -> String {
    let (n, ko_unit, one, many) = if minutes > 0 && minutes % 1_440 == 0 {
        (minutes / 1_440, "일", "day", "days")
    } else if minutes > 0 && minutes % 60 == 0 {
        (minutes / 60, "시간", "hour", "hours")
    } else {
        (minutes, "분", "minute", "minutes")
    };
    if ko {
        format!("{n}{ko_unit}")
    } else if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// What a rest outside 1 minute .. 30 days is told. The window checks the
/// same bound before it asks, and says this too.
pub(crate) fn idle_range_error() -> String {
    format!(
        "idle_min must be {} to {}",
        rest_words(1, false),
        rest_words(perms::MAX_IDLE_MIN, false)
    )
}

/// What the maker's prompt says. The chat shows [`warn_shown`].
pub(super) fn warn_words(id: &str, sub: &Sub, keeps: bool, ko: bool) -> String {
    let name = quoted(id);
    let kept = match (keeps, ko) {
        (true, true) => "대화는 보관해요.",
        (false, true) => "대화는 보관하지 않아요.",
        (true, false) => "Its chat is kept.",
        (false, false) => "Its chat is not kept.",
    };
    let rest = rest_words(sub.idle_min, ko);
    if ko {
        format!(
            "서브 봇 {} {rest} 동안 쉬고 있어서 2분 뒤에 지워요. {kept} 더 맡길 일이 있으면 지금 보내세요(`crew tell {id} ...`). 그러면 지우지 않아요.",
            crate::ko_particle::subject(&name),
        )
    } else {
        format!(
            "The sub bot {name} ({id}) has been idle for {rest}, so Crew removes it in 2 minutes. {kept} If you have more work for it, send it now with `crew tell {id}` and it stays.",
        )
    }
}

/// What the chat shows. No id, no command. The maker still hears [`warn_words`].
pub(super) fn warn_shown(id: &str, sub: &Sub, keeps: bool, ko: bool) -> String {
    let name = quoted(id);
    let kept = match (keeps, ko) {
        (true, true) => "대화는 보관해요.",
        (false, true) => "대화는 보관하지 않아요.",
        (true, false) => "Its chat is kept.",
        (false, false) => "Its chat is not kept.",
    };
    let rest = rest_words(sub.idle_min, ko);
    if ko {
        format!(
            "서브 봇 {} {rest} 동안 쉬고 있어서 2분 뒤에 지워요. {kept}",
            crate::ko_particle::subject(&name),
        )
    } else {
        format!("The sub bot {name} has been idle for {rest}, so Crew removes it in 2 minutes. {kept}")
    }
}

/// The maker hears, in a line that starts its turn, that its sub bot goes
/// in two minutes. The chat shows the short line. When it cannot take a
/// turn, only that short line waits in its chat.
fn warn_maker(id: &str, sub: &Sub) {
    let ko = paths::locale() == "ko";
    let keeps = keeps_chats(sub);
    let heard = warn_words(id, sub, keeps, ko);
    let shown = warn_shown(id, sub, keeps, ko);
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
        // Parked, then the process died before the sub line went. The line
        // would stay: a parked id still counts as here. Read again under the
        // archive lock. A restore writes that line before the bot is back,
        // and a look from before the lock would drop it.
        let _archive = crate::group_archive::changing();
        if known_agent(id) {
            drop(_archive);
            unmark_and_pump(closing);
            return Ok(false);
        }
        let still_sub = perms::sub_of(&perms::load(), id).is_some();
        if still_sub && crate::group_archive::cleared_sub_ids().is_some_and(|ids| ids.contains(id)) {
            super::finish_parked_sub(id);
        }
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

/// The line in the maker's chat once sub bot `id` went.
pub(super) fn kept_note(id: &str, sub: &Sub, archived: bool) -> Kept {
    Kept { maker: sub.made_by.clone(), name: quoted(id), archived }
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

    #[test]
    fn a_sub_bot_rests_thirty_minutes_before_its_process_goes() {
        assert!(!process_rested(false, T, T + PROCESS_REST_MS - 1));
        assert!(process_rested(false, T, T + PROCESS_REST_MS));
        assert!(!process_rested(true, T, T + PROCESS_REST_MS));
        assert!(!process_rested(false, T, T.saturating_sub(1)));
    }

    /// `working()` does not see a teammate being waited on, a held line, or
    /// owed work. After 30 minutes those still keep the resident process.
    /// With none of them, the same tick closes it and leaves the bot.
    #[cfg(unix)]
    #[test]
    fn a_resting_sub_bot_keeps_its_process_while_something_waits() {
        paths::testing::with_home("subs-park-busy", || {
            let (lead, kid, mate) = (test_id("lead"), test_id("kid"), test_id("mate"));
            for id in [&lead, &kid, &mate] {
                fake_bot(id, "");
                wait_idle(id);
            }
            crate::groups::save(&[group("g1", &[&lead, &kid, &mate], Some(&lead))]).unwrap();
            make_sub(&lead, &kid, 0);
            let session = match agents().lock().unwrap().get(&kid).cloned() {
                Some(super::LiveAgent::Headless(session)) => session,
                _ => panic!("headless"),
            };
            let pid = crate::headless::plant_idle_sleep(&session);
            let _stop = Planted(std::sync::Arc::clone(&session));
            let tick = now_ms_u64() + PROCESS_REST_MS + 1_000;

            super::set_origin(
                &mate,
                crate::targeting::TurnOrigin {
                    from: kid.clone(),
                    reply_agent: Some(kid.clone()),
                    ..crate::targeting::TurnOrigin::default()
                },
            );
            assert!(busy(&kid) && !working(&kid), "a teammate it waits on");
            tick_at(tick);
            assert!(!crate::sys::proc::has_exited(pid), "waiting on a teammate");
            assert!(crate::headless::has_resident_cli(&session));
            super::take_origin(&mate);

            crate::held::add(&kid, "나중에", None, Vec::new());
            assert!(busy(&kid) && !working(&kid), "a held line");
            tick_at(tick);
            assert!(!crate::sys::proc::has_exited(pid), "a held line");
            crate::held::forget(&kid);

            crate::owed_work::started(
                &kid,
                crate::owed_work::Habit {
                    grace: Duration::from_secs(2),
                    waits_for_idle: false,
                    lists_all: false,
                },
                "task-1",
                "report the diff",
            );
            assert!(crate::owed_work::remains(&kid));
            assert!(!busy(&kid) && !working(&kid), "owed work is outside working()");
            tick_at(tick);
            assert!(!crate::sys::proc::has_exited(pid), "owed work");
            crate::owed_work::forget(&kid);

            assert!(!busy(&kid) && !crate::owed_work::remains(&kid));
            tick_at(tick);
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !crate::sys::proc::has_exited(pid) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(crate::sys::proc::has_exited(pid), "an idle process goes");
            assert!(!crate::headless::has_resident_cli(&session));
            assert!(known_agent(&kid), "the bot stays");
            for id in [&lead, &kid, &mate] {
                remove_agent(id).unwrap();
            }
        });
    }

    #[cfg(unix)]
    struct Planted(std::sync::Arc<crate::headless::HeadlessSession>);

    #[cfg(unix)]
    impl Drop for Planted {
        fn drop(&mut self) {
            crate::headless::stop_planted(&self.0);
        }
    }

    const T: u64 = 1_000 * 24 * 60 * MIN;
    /// Far past a day, where a life of 24 hours used to end a bot.
    const LONG: u64 = 40 * 24 * 60 * MIN;

    /// The short rest these cases were written against. A new bot's default
    /// is longer (`perms::IDLE_MIN`); the cases that follow set that themselves.
    fn sub_made(at: u64) -> Sub {
        Sub { idle_min: 30, ..Sub::new("lead", at) }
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
        let busy = State { maker_busy: true, ..here(0) };
        // Its line would wait out the turn: not told, so not clocked.
        assert_eq!(due(&sub, &busy, T + 29 * MIN), Due::Keep);
        assert_eq!(due(&sub, &busy, T + 5 * 60 * MIN), Due::Keep);
        // Told while it was free, then busy again past the time: it stays
        // until the maker has a moment.
        let told = State { maker_busy: true, warned: warned(T + 30 * MIN, T + 28 * MIN), ..here(0) };
        assert_eq!(due(&sub, &told, T + 40 * MIN), Due::Keep);
        let free = State { maker_busy: false, ..told };
        assert_eq!(due(&sub, &free, T + 40 * MIN), Due::Remove(Why::Idle));
        // Free: told as before.
        assert_eq!(
            due(&sub, &State { maker_busy: false, ..here(0) }, T + 28 * MIN),
            Due::Warn { why: Why::Idle, due_at: T + 30 * MIN }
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
        for now in [T + 30 * MIN, T + 5 * 60 * MIN, T + 40 * 24 * 60 * MIN] {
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
        assert_eq!(due(&sub, &kept, T + LONG * 2), Due::Keep);
        assert_eq!(
            due(
                &sub,
                &State {
                    maker_here: false,
                    ..kept
                },
                T + LONG * 2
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
    fn a_sub_bot_that_keeps_working_past_a_day_stays_until_it_rests() {
        let sub = sub_made(T);
        let day = 24 * 60 * MIN;
        // Made a day ago and still working, or just finished: a day is not a life.
        let busy = State { busy: true, ..here(T) };
        assert_eq!(due(&sub, &busy, T + day), Due::Keep);
        assert_eq!(due(&sub, &busy, T + 25 * 60 * MIN), Due::Keep);
        let done = here(T + 25 * 60 * MIN);
        assert_eq!(due(&sub, &done, T + 25 * 60 * MIN), Due::Keep);
        assert_eq!(due_at(&sub, done.active_at), (T + 25 * 60 * MIN + 30 * MIN, Why::Idle));
        // The default rest is 3 days. Two minutes before, the maker hears; then it goes.
        let rest = Sub { idle_min: perms::IDLE_MIN, ..Sub::new("lead", T) };
        let at = T + u64::from(perms::IDLE_MIN) * MIN;
        assert_eq!(due(&rest, &here(T), at - 3 * MIN), Due::Keep);
        assert_eq!(
            due(&rest, &here(T), at - WARN_BEFORE_MS),
            Due::Warn { why: Why::Idle, due_at: at }
        );
        let told = State { warned: warned(at, at - WARN_BEFORE_MS), ..here(T) };
        assert_eq!(due(&rest, &told, at), Due::Remove(Why::Idle));
        // 30 days is exactly 30 days, and a clock near the top does not wrap.
        let long = Sub { idle_min: perms::MAX_IDLE_MIN, ..Sub::new("lead", T) };
        assert_eq!(due_at(&long, T), (T + 30 * day, Why::Idle));
        assert_eq!(u64::from(perms::MAX_IDLE_MIN) * MIN, 30 * day);
        let top = Sub { idle_min: perms::MAX_IDLE_MIN, ..Sub::new("lead", u64::MAX - 1) };
        assert_eq!(due_at(&top, u64::MAX - 1).0, u64::MAX);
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
            for keeps in [true, false] {
                let words = warn_words("kid", &sub, keeps, ko);
                assert!(words.ends_with('.'), "{words}");
                assert!(words.contains("kid"), "{words}");
                let shown = warn_shown("kid", &sub, keeps, ko);
                assert!(shown.ends_with('.'), "{shown}");
                plain_chat(&shown);
            }
        }
        let heard = warn_words("kid", &sub, true, true);
        assert!(heard.contains("30분 동안 쉬고 있어서 2분 뒤에 지워요. 대화는 보관해요."));
        assert!(heard.contains("`crew tell kid"));
        assert_eq!(
            warn_shown("kid", &sub, true, true),
            "서브 봇 'kid'가 30분 동안 쉬고 있어서 2분 뒤에 지워요. 대화는 보관해요."
        );
        assert_eq!(
            warn_shown("kid", &sub, false, true),
            "서브 봇 'kid'가 30분 동안 쉬고 있어서 2분 뒤에 지워요. 대화는 보관하지 않아요."
        );
        let days = Sub { idle_min: 3 * 24 * 60, ..sub.clone() };
        assert_eq!(
            warn_shown("kid", &days, true, true),
            "서브 봇 'kid'가 3일 동안 쉬고 있어서 2분 뒤에 지워요. 대화는 보관해요."
        );
        assert!(warn_words("kid", &days, true, true).contains("3일 동안 쉬고 있어서 2분 뒤에 지워요."));
        let one_day = Sub { idle_min: 24 * 60, ..sub.clone() };
        let one_hour = Sub { idle_min: 60, ..sub.clone() };
        assert_eq!(
            warn_shown("kid", &one_day, true, false),
            "The sub bot 'kid' has been idle for 1 day, so Crew removes it in 2 minutes. Its chat is kept."
        );
        assert_eq!(
            warn_shown("kid", &one_hour, false, false),
            "The sub bot 'kid' has been idle for 1 hour, so Crew removes it in 2 minutes. Its chat is not kept."
        );
        assert_eq!(rest_words(3 * 24 * 60, true), "3일");
        assert_eq!(rest_words(24 * 60, false), "1 day");
        assert_eq!(rest_words(7 * 24 * 60, false), "7 days");
        assert_eq!(rest_words(60, false), "1 hour");
        assert_eq!(rest_words(120, true), "2시간");
        assert_eq!(rest_words(30, true), "30분");
        assert_eq!(rest_words(1, false), "1 minute");
        assert_eq!(rest_words(30 * 24 * 60, false), "30 days");
        assert_eq!(
            warn_shown("kid", &sub, true, false),
            "The sub bot 'kid' has been idle for 30 minutes, so Crew removes it in 2 minutes. Its chat is kept."
        );
        assert_eq!(
            warn_shown("kid", &sub, false, false),
            "The sub bot 'kid' has been idle for 30 minutes, so Crew removes it in 2 minutes. Its chat is not kept."
        );
        assert!(warn_words("kid", &sub, true, false).contains("`crew tell kid`"));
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
                warn_shown(&photo, &sub, true, true),
                "서브 봇 '1:1 문의 사진'이 30분 동안 쉬고 있어서 2분 뒤에 지워요. 대화는 보관해요."
            );
            assert_eq!(
                warn_shown(&api, &sub, false, true),
                "서브 봇 'API 조사'가 30분 동안 쉬고 있어서 2분 뒤에 지워요. 대화는 보관하지 않아요."
            );
            let day = Sub { idle_min: 24 * 60, ..sub.clone() };
            assert_eq!(
                warn_shown(&photo, &day, true, true),
                "서브 봇 '1:1 문의 사진'이 1일 동안 쉬고 있어서 2분 뒤에 지워요. 대화는 보관해요."
            );
            assert_eq!(
                warn_shown(&api, &day, false, false),
                "The sub bot 'API 조사' has been idle for 1 day, so Crew removes it in 2 minutes. Its chat is not kept."
            );
            assert_eq!(
                warn_shown(&photo, &sub, true, false),
                "The sub bot '1:1 문의 사진' has been idle for 30 minutes, so Crew removes it in 2 minutes. Its chat is kept."
            );
            assert_eq!(
                stays_words(&photo, false),
                "'1:1 문의 사진' is no longer a sub bot, so Crew does not remove it."
            );
            for id in [&photo, &api] {
                for ko in [true, false] {
                    for keeps in [true, false] {
                        let shown = warn_shown(id, &sub, keeps, ko);
                        plain_chat(&shown);
                        assert!(!shown.contains(id.as_str()), "{shown}");
                        let heard = warn_words(id, &sub, keeps, ko);
                        assert!(heard.contains(id.as_str()), "{heard}");
                    }
                }
                let idle = warn_words(id, &sub, true, true);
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
            warn_maker(&kid, &sub);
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
            let day = Sub { idle_min: 24 * 60, ..sub };
            warn_maker(&kid, &day);
            let texts: Vec<String> = crate::transcript::messages(&maker)
                .iter()
                .map(|m| m.text.clone())
                .collect();
            assert_eq!(
                texts[1],
                "The sub bot '1:1 문의 사진' has been idle for 1 day, so Crew removes it in 2 minutes. Its chat is kept."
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

    /// These cases were written against a 30-minute rest. A new bot's default
    /// is longer (`perms::IDLE_MIN`).
    fn pin_idle(id: &str, minutes: u32) {
        perms::update(|book| {
            book.get_mut(id).unwrap().sub.as_mut().unwrap().idle_min = minutes;
        })
        .unwrap();
    }

    fn kept_dirs(id: &str) -> Vec<std::path::PathBuf> {
        let root = paths::home_dir()
            .join("archive")
            .join(paths::safe_agent_id(id));
        std::fs::read_dir(root)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    }

    fn park_of(id: &str) -> crate::group_archive::SubPark {
        crate::group_archive::load()
            .into_iter()
            .find_map(|group| {
                if group.is_bot(id) {
                    group.cleared().cloned()
                } else {
                    None
                }
            })
            .unwrap_or_else(|| panic!("{id} was not parked"))
    }

    fn put_secret(id: &str) {
        crate::secrets::with_store(|store, vault| {
            store.put(
                crate::secrets::NewSecret {
                    name: "TOKEN".into(),
                    about: None,
                    scope: crate::secrets::Scope::Bot(id.into()),
                    storage: crate::secrets::Storage::Memory,
                    keychain: false,
                    domains: Vec::new(),
                    value: zeroize::Zeroizing::new("not-a-real-secret".into()),
                    shown: false,
                    account: None,
                    agent: None,
                },
                1,
                vault,
            )?;
            Ok(())
        })
        .unwrap();
    }

    fn has_secret(id: &str) -> bool {
        crate::secrets::with_store(|store, _vault| {
            Ok(store.value_at(&crate::secrets::Scope::Bot(id.into()), "TOKEN").is_some())
        })
        .unwrap()
    }

    fn said(id: &str, text: &str) -> bool {
        crate::transcript::messages(id)
            .iter()
            .any(|m| m.text.contains(text))
    }

    /// Waits until `id`'s turn is over and has let go of it. `wait_idle` is
    /// too early for a tick that must find the bot free: a turn that just went
    /// idle still looks through the bot's queue, and `working` sees that as a
    /// start for as long as it takes. The turn is counted until after that.
    fn wait_let_go(id: &str) {
        let session = match agents().lock().unwrap().get(id).cloned() {
            Some(super::LiveAgent::Headless(session)) => session,
            _ => panic!("{id} is not headless"),
        };
        eventually(Duration::from_secs(10), "its turn never let go", || {
            !crate::headless::turn_busy(&session) && !working(id)
        });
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
            pin_idle(&kid, 30);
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
            let heard = warn_words(&kid, &line, true, ko);
            let warning = warn_shown(&kid, &line, true, ko);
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
            wait_let_go(&lead);
            tick_at(t0 + 30 * MIN);
            assert!(!known_agent(&kid));
            assert!(perms::sub_of(&perms::load(), &kid).is_none());
            assert!(kept_dirs(&kid).is_empty(), "the old archive folder is not written");
            let parked = park_of(&kid);
            assert_eq!((parked.reason.as_str(), parked.made_by.as_str()), ("idle", lead.as_str()));
            assert!(said(&kid, "found the API docs"), "the chat stays where it was");
            let note = Kept {
                maker: lead.clone(),
                name: format!("'{kid}'"),
                archived: true,
            }
            .words(ko);
            assert!(said(&lead, &note), "the maker's chat says so");
            assert!(clears_at(&kid).is_none());

            // A plain bot is never cleared away, however long it rests.
            tick_at(t0 + 10 * LONG);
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
            pin_idle(&kid, 30);
            let t0 = now_ms_u64();

            // A card open in its chat, then a line waiting for it: it stays,
            // and its maker hears nothing.
            let ask = AskQuestion {
                question: "Which API?".into(),
                options: vec!["A".into(), "B".into()],
                ..Default::default()
            };
            let (card, _rx) = start_card(&kid, &[ask], None, None, false, None, None).unwrap();
            for at in [t0 + 40 * MIN, t0 + LONG + MIN] {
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
            pin_idle(&kid2, 30);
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
            tick_at(now + LONG * 2);
            assert!(known_agent(&kid2));
            drop(closing);
            let start = claim_start(&kid2).unwrap();
            assert!(busy(&kid2));
            tick_at(now + LONG * 2);
            tick_at(now + LONG * 2 + WARN_BEFORE_MS);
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
            assert_eq!(park_of(&kid).reason, "maker gone");
            assert!(kept_dirs(&kid).is_empty());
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
            pin_idle(&kid2, 30);
            let t0 = now_ms_u64();

            // The archive record cannot be written: the bot stays with its chat,
            // and is not tried again for a while.
            let blocker = paths::home_dir().join("archived-groups.json");
            std::fs::create_dir(&blocker).unwrap();
            tick_at(t0 + 28 * MIN);
            wait_let_go(&lead);
            tick_at(t0 + 30 * MIN);
            assert!(known_agent(&kid2), "not removed");
            let retry_at = tracks().lock().unwrap()[&kid2].retry_at;
            assert_eq!(retry_at, t0 + 30 * MIN + RETRY_MS, "it was tried, and failed");
            assert!(said(&kid2, "keep me"), "its chat is all there");
            std::fs::remove_dir(&blocker).unwrap();
            tick_at(t0 + 31 * MIN);
            assert!(known_agent(&kid2), "it waits before trying again");
            tick_at(t0 + 30 * MIN + RETRY_MS);
            assert!(!known_agent(&kid2), "tried again");
            assert_eq!(park_of(&kid2).reason, "idle");
            assert!(kept_dirs(&kid2).is_empty());

            // Its maker keeps none: gone with no copy, and the note says so.
            perms::update(|book| {
                book.entry(lead.clone()).or_default().cleanup = Some(Cleanup {
                    archive_on_remove: false,
                    ..Cleanup::default()
                })
            })
            .unwrap();
            make_sub(&lead, &kid, 0);
            pin_idle(&kid, 30);
            let t1 = now_ms_u64();
            tick_at(t1 + 28 * MIN);
            let line = perms::sub_of(&perms::load(), &kid).unwrap().clone();
            let heard = warn_words(&kid, &line, false, ko);
            let shown = warn_shown(&kid, &line, false, ko);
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
            wait_let_go(&lead);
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

            // The card for removing it says it can be brought back.
            let ko = paths::locale() == "ko";
            let (_, about, _) =
                manage::card_words(&lead, &Request::RemoveAgent { id: kid.clone() }, ko);
            assert!(
                about.contains(if ko {
                    "30일 동안 보관하고, 그동안 다시 꺼낼 수 있어요."
                } else {
                    "It is kept for 30 days, and you can bring it back during that time."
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
            assert_eq!(park_of(&kid).reason, "removed by lead");
            assert!(said(&kid, "kept line"), "the chat stays where it was");
            assert!(kept_dirs(&kid).is_empty());
            // The user removes one.
            remove_agent(&kid2).unwrap();
            assert_eq!(park_of(&kid2).reason, "removed by user");
            // A plain bot: nothing kept, as before.
            remove_agent(&plain).unwrap();
            assert!(kept_dirs(&plain).is_empty());
            assert!(crate::group_archive::holding(&plain).is_none());
            remove_agent(&lead).unwrap();
        });
    }

    /// A restore that died left the old record on a bot that is still here.
    /// Clearing it again writes a new 30-day deadline. A plain leftover
    /// record is replaced too, instead of failing the clear every retry.
    #[test]
    fn a_live_sub_bot_with_an_old_record_is_kept_for_another_thirty_days() {
        paths::testing::with_home("subs-repark", || {
            let (lead, kid, plain_left) = (test_id("lead"), test_id("kid"), test_id("left"));
            for id in [&lead, &kid, &plain_left] {
                fake_bot(id, "");
            }
            crate::groups::save(&[group("g1", &[&lead, &kid, &plain_left], Some(&lead))]).unwrap();
            make_sub(&lead, &kid, 0);
            make_sub(&lead, &plain_left, 0);
            let soon = unix_ms() + 60_000;
            let mut archived = crate::group_archive::load();
            let stale = |id: &str, sub: Option<crate::group_archive::SubMark>| {
                crate::group_archive::ArchivedGroup::of_bot(
                    agent_config(id).unwrap(),
                    crate::group_archive::Solo {
                        from: None,
                        from_name: None,
                        led: false,
                        sub,
                    },
                    None,
                    1,
                )
            };
            archived.push(stale(
                &kid,
                Some(crate::group_archive::SubMark::Park(crate::group_archive::SubPark {
                    made_by: lead.clone(),
                    maker_name: Some("old".into()),
                    made_at: 1,
                    idle_min: 1,
                    task: Some("old task".into()),
                    purge_at: soon,
                    reason: "idle".into(),
                    rest: Default::default(),
                })),
            ));
            archived.push(stale(&plain_left, None));
            crate::group_archive::save(&archived).unwrap();

            let before = unix_ms();
            remove_agent(&kid).unwrap();
            remove_agent(&plain_left).unwrap();
            let days = i64::try_from(crate::storage::SUB_ARCHIVE_DAYS).unwrap_or(30);
            let fresh = before.saturating_add(days.saturating_mul(86_400_000));
            for id in [&kid, &plain_left] {
                let parked = park_of(id);
                assert!(parked.purge_at >= fresh, "{id} kept the old deadline {}", parked.purge_at);
                assert_eq!(parked.idle_min, perms::IDLE_MIN);
                assert!(parked.task.is_none(), "{id} kept the old task");
                assert_eq!(parked.reason, "removed by user");
                assert_eq!(
                    crate::group_archive::load().iter().filter(|group| group.is_bot(id)).count(),
                    1,
                    "{id} has two records"
                );
            }
            remove_agent(&lead).unwrap();
        });
    }

    /// Brought back while its maker still leads: a sub bot again, the rest
    /// starting now, the chat still there, and the secret still gone.
    #[test]
    fn a_cleared_sub_bot_comes_back_to_its_maker_without_its_secret() {
        paths::testing::with_home("subs-restore", || {
            let (lead, kid) = (test_id("lead"), test_id("kid"));
            for id in [&lead, &kid] {
                fake_bot(id, "");
            }
            crate::groups::save(&[group("g1", &[&lead, &kid], Some(&lead))]).unwrap();
            crate::transcript::push_crew_note(&kid, "found the API docs");
            crate::memory::append(&kid, "remember the port").unwrap();
            let session = paths::cli_session_path(&kid);
            std::fs::create_dir_all(session.parent().unwrap()).unwrap();
            std::fs::write(&session, "session-kept\n").unwrap();
            put_secret(&kid);
            make_sub(&lead, &kid, 0);
            pin_idle(&kid, 30);
            let t0 = now_ms_u64();
            tick_at(t0 + 28 * MIN);
            wait_let_go(&lead);
            tick_at(t0 + 30 * MIN);
            assert!(!known_agent(&kid));
            assert!(!has_secret(&kid), "a cleared sub bot loses its secret at once");
            assert!(session.exists(), "the session stays");
            assert!(crate::memory::read(&kid).contains("remember the port"));

            let before = now_ms_u64();
            let back = restore_bot(&kid).unwrap();
            assert_eq!(back["group"], "g1");
            assert!(known_agent(&kid));
            assert!(!has_secret(&kid), "bringing it back does not return the secret");
            assert!(said(&kid, "found the API docs"));
            assert!(session.exists());
            let sub = perms::sub_of(&perms::load(), &kid).unwrap().clone();
            assert_eq!(sub.made_by, lead);
            assert!(sub.idle_from >= before, "the rest starts when it comes back");
            let st = State { maker_here: true, active_at: 1, ..State::default() };
            assert!(matches!(due(&sub, &st, now_ms_u64()), Due::Keep));
            assert!(crate::group_archive::holding(&kid).is_none());
            for id in [&lead, &kid] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// The maker is gone, or no longer leads: it comes back as an ordinary bot.
    #[test]
    fn a_cleared_sub_bot_comes_back_as_an_ordinary_bot_without_its_maker() {
        paths::testing::with_home("subs-restore-plain", || {
            let (lead, kid, other, kid2) = (
                test_id("lead"),
                test_id("kid"),
                test_id("other"),
                test_id("kid2"),
            );
            for id in [&lead, &kid, &other, &kid2] {
                fake_bot(id, "");
            }
            crate::groups::save(&[group("g1", &[&lead, &kid, &other, &kid2], Some(&lead))]).unwrap();
            // One at a time. Two warnings in one tick leave the maker in a
            // turn, and that tick does not clear either of them.
            let clear_idle = |id: &str| {
                make_sub(&lead, id, 0);
                pin_idle(id, 30);
                let t0 = now_ms_u64();
                tick_at(t0 + 28 * MIN);
                let heard = id.to_string();
                eventually(Duration::from_secs(10), "the prompt was not written", || {
                    std::fs::read_to_string(paths::home_dir().join("prompt"))
                        .ok()
                        .is_some_and(|prompt| prompt.contains(&heard))
                });
                wait_idle(&lead);
                eventually(Duration::from_secs(10), "not cleared", || {
                    tick_at(t0 + 30 * MIN);
                    !known_agent(id)
                });
            };
            clear_idle(&kid);
            clear_idle(&kid2);

            // The maker is still here, but no longer leads: an ordinary bot.
            let mut groups = crate::groups::load().unwrap();
            groups[0].lead = Some(other.clone());
            crate::groups::save(&groups).unwrap();
            restore_bot(&kid2).unwrap();
            assert!(known_agent(&kid2));
            assert!(
                perms::sub_of(&perms::load(), &kid2).is_none(),
                "a maker who does not lead"
            );

            remove_agent(&lead).unwrap();
            restore_bot(&kid).unwrap();
            assert!(known_agent(&kid));
            assert!(perms::sub_of(&perms::load(), &kid).is_none(), "no maker: an ordinary bot");
            tick_at(now_ms_u64() + LONG);
            assert!(known_agent(&kid), "an ordinary bot is not cleared");
            for id in [&kid, &other, &kid2] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// The maker turned keeping off, then was removed. The copy of that choice
    /// deletes the sub bot. The default, which keeps, must not win.
    #[test]
    fn a_maker_that_kept_nothing_still_keeps_nothing_after_it_is_gone() {
        paths::testing::with_home("subs-keep-gone", || {
            let (lead, kid) = (test_id("lead"), test_id("kid"));
            for id in [&lead, &kid] {
                fake_bot(id, "");
            }
            crate::groups::save(&[group("g1", &[&lead, &kid], Some(&lead))]).unwrap();
            perms::update(|book| {
                book.entry(lead.clone()).or_default().cleanup = Some(Cleanup {
                    archive_on_remove: false,
                    ..Cleanup::default()
                });
            })
            .unwrap();
            make_sub(&lead, &kid, 0);
            let ask = AskQuestion {
                question: "Go on?".into(),
                options: vec!["Yes".into(), "No".into()],
                ..Default::default()
            };
            let (card, _rx) = start_card(&kid, &[ask], None, None, false, None, None).unwrap();
            remove_agent(&lead).unwrap();
            let book = perms::load();
            let line = perms::sub_of(&book, &kid).unwrap();
            assert_eq!(line.archive, Some(false));
            close_crew_card(&kid, &card, "done");
            tick_at(now_ms_u64());
            assert!(!known_agent(&kid));
            assert!(crate::group_archive::holding(&kid).is_none(), "nothing was parked");
            assert!(kept_dirs(&kid).is_empty());
        });
    }

    /// A bad mark is not a deadline. A live bot is not deleted because a record
    /// says it is due. A user archive has no deadline. A readable one does.
    #[test]
    fn cleared_sub_bots_go_after_thirty_days_and_nothing_else_does() {
        paths::testing::with_home("subs-purge", || {
            let (lead, kid, live, plain) = (
                test_id("lead"),
                test_id("kid"),
                test_id("live"),
                test_id("plain"),
            );
            for id in [&lead, &kid, &live, &plain] {
                fake_bot(id, "");
            }
            crate::groups::save(&[group("g1", &[&lead, &kid, &live], Some(&lead))]).unwrap();
            crate::transcript::push_crew_note(&kid, "kept line");
            crate::transcript::push_crew_note(&live, "still here");
            make_sub(&lead, &kid, 0);
            pin_idle(&kid, 30);
            let t0 = now_ms_u64();
            tick_at(t0 + 28 * MIN);
            wait_let_go(&lead);
            tick_at(t0 + 30 * MIN);
            assert!(!known_agent(&kid));
            archive_bot(&plain, false, None).unwrap();

            let mut archived = crate::group_archive::load();
            let due = unix_ms() - 1;
            for group in &mut archived {
                if !group.is_bot(&kid) {
                    continue;
                }
                if let Some(crate::group_archive::SubMark::Park(park)) = group.solo.as_mut().and_then(|solo| solo.sub.as_mut()) {
                    park.purge_at = due;
                }
            }
            let live_cfg = agent_config(&live).unwrap();
            archived.push(crate::group_archive::ArchivedGroup::of_bot(
                live_cfg,
                crate::group_archive::Solo {
                    from: None,
                    from_name: None,
                    led: false,
                    sub: Some(crate::group_archive::SubMark::Park(crate::group_archive::SubPark {
                        made_by: lead.clone(),
                        maker_name: None,
                        made_at: 1,
                        idle_min: 30,
                        task: None,
                        purge_at: due,
                        reason: "idle".into(),
                        rest: Default::default(),
                    })),
                },
                None,
                1,
            ));
            crate::group_archive::save(&archived).unwrap();
            let raw_id = test_id("raw");
            let raw = crate::group_archive::load();
            let text = serde_json::to_string(&raw).unwrap();
            let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
            value.as_array_mut().unwrap().push(serde_json::json!({
                "group": {"id": format!("bot:{raw_id}"), "name": "Raw", "items": [format!("agent:{raw_id}")]},
                "bots": [{"id": raw_id, "name": "Raw", "cmd": ["sh"]}],
                "archived_at": 3,
                "solo": {"sub": {"later": true}}
            }));
            std::fs::write(paths::home_dir().join("archived-groups.json"), serde_json::to_string(&value).unwrap()).unwrap();

            let left = worktrees_left_alone(std::collections::HashSet::new()).unwrap();
            assert!(!left.contains(&kid), "a readable cleared sub bot is reclaimed");
            assert!(left.contains(&plain), "a bot the user archived stays");
            assert!(left.contains(&raw_id), "a mark that cannot be read stays");

            purge_cleared_subs(now_ms_u64());
            assert!(known_agent(&live), "a live bot is not deleted");
            assert!(said(&live, "still here"));
            assert!(crate::group_archive::holding(&live).is_none(), "the stale record goes");
            assert!(crate::group_archive::holding(&kid).is_none());
            assert!(!said(&kid, "kept line"), "a due cleared sub bot is deleted");
            assert!(crate::group_archive::holding(&plain).is_some());
            assert!(crate::group_archive::load().iter().any(|group| group.is_bot(&raw_id)));
            assert!(worktrees_left_alone(std::collections::HashSet::new()).unwrap().contains(&raw_id));

            for id in [&lead, &live] {
                remove_agent(id).unwrap();
            }
            delete_archived_bot(&plain).unwrap();
        });
    }

    /// Made 24 and 25 hours ago and still working, or idle on the 3-day
    /// default: it stays. A day is not a life.
    #[test]
    fn a_sub_bot_that_kept_working_past_a_day_stays() {
        paths::testing::with_home("subs-day", || {
            let (lead, kid, old) = (test_id("lead"), test_id("kid"), test_id("old"));
            for id in [&lead, &kid, &old] {
                fake_bot(id, "");
            }
            crate::groups::save(&[group("g1", &[&lead, &kid, &old], Some(&lead))]).unwrap();
            let made = make_sub(&lead, &kid, 25 * 60 * MIN);
            pin_idle(&kid, 30);
            let ask = AskQuestion {
                question: "Which API?".into(),
                options: vec!["A".into(), "B".into()],
                ..Default::default()
            };
            let (card, _rx) = start_card(&kid, &[ask], None, None, false, None, None).unwrap();
            for at in [made + 24 * 60 * MIN, made + 25 * 60 * MIN] {
                tick_at(at);
                assert!(known_agent(&kid), "working past a day");
            }
            assert!(
                !crate::transcript::messages(&lead).iter().any(|m| m.from == "crew"),
                "nobody told"
            );
            close_crew_card(&kid, &card, "done");
            crate::transcript::push_crew_note(&kid, "done for now");
            let now = now_ms_u64();
            tick_at(now);
            assert!(known_agent(&kid), "a fresh line starts the rest");
            assert!(clears_at(&kid).unwrap() >= now + 28 * MIN, "not cut short by its age");

            make_sub(&lead, &old, 25 * 60 * MIN);
            tick_at(now);
            assert!(known_agent(&old), "25 hours is not 3 days");
            assert!(
                clears_at(&old).unwrap() > now + 24 * 60 * MIN,
                "more than a day left"
            );
            for id in [&lead, &kid, &old] {
                remove_agent(id).unwrap();
            }
        });
    }

    /// A restart forgets the in-memory track. The rest is counted from the
    /// last line, not from the tick that sees the bot again. Three days
    /// later the maker hears two minutes before, then the bot goes.
    #[test]
    fn a_restart_counts_the_rest_from_the_last_line() {
        paths::testing::with_home("subs-restart", || {
            let ko = paths::locale() == "ko";
            let (lead, kid) = (test_id("lead"), test_id("kid"));
            for id in [&lead, &kid] {
                fake_bot(id, "");
            }
            crate::groups::save(&[group("g1", &[&lead, &kid], Some(&lead))]).unwrap();
            make_sub(&lead, &kid, 0);
            let note = crate::transcript::push_crew_note(&kid, "still on the API");
            let ts = note.ts;
            forget_track(&kid);
            let later = ts + 25 * 60 * MIN;
            tick_at(later);
            assert!(known_agent(&kid), "25 hours is not 3 days");
            let due = clears_at(&kid).unwrap();
            let rest = u64::from(perms::IDLE_MIN) * MIN;
            assert!(
                due.abs_diff(ts.saturating_add(rest)) < MIN,
                "from the last line {ts}, not from the tick {later}: {due}"
            );
            tick_at(due - WARN_BEFORE_MS);
            let line = perms::sub_of(&perms::load(), &kid).unwrap().clone();
            let warning = warn_shown(&kid, &line, true, ko);
            assert!(said(&lead, &warning), "told two minutes before");
            assert!(warning.contains(if ko { "3일 동안" } else { "3 days" }), "{warning}");
            let kid_heard = kid.clone();
            eventually(Duration::from_secs(10), "the prompt was not written", || {
                std::fs::read_to_string(paths::home_dir().join("prompt"))
                    .ok()
                    .is_some_and(|prompt| prompt.contains(&kid_heard) && prompt.contains("crew tell"))
            });
            wait_let_go(&lead);
            tick_at(due);
            assert!(!known_agent(&kid), "gone at the rest, not at a restart");
            remove_agent(&lead).unwrap();
        });
    }
}
