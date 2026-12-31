//! Whose answer a bot still owes, and what happens to one that will not come.
//!
//! A bot on another bot's work may ask a third. The answer wakes the bot that
//! asked, which goes on with the work and answers the bot it is for
//! (`TurnOrigin::part_of`). Until then what it says to that bot is a progress
//! report. A question that dies on the way (a stop, a silent CLI, a removed
//! bot) wakes the bot that asked too: nobody else watches it, and the bot
//! further up would wait for good. A bot that asked for the user is not woken
//! for it, as before: the user sees it.

use super::*;

/// Where a turn that owes an answer is.
#[derive(PartialEq)]
enum Place {
    /// It runs, or ran last.
    Turn,
    /// It waits in the bot's inbox.
    Inbox,
    /// Behind another bot's turn, or on another PC.
    Elsewhere,
    /// Answered, with background work still running. It may never end (a dev
    /// server), so nobody is kept waiting on it alone.
    Work,
}

/// Every turn that still owes a bot an answer, with the bot that owes it.
fn owing() -> Vec<(String, TurnOrigin, Place)> {
    let mut all: Vec<(String, TurnOrigin, Place)> = Vec::new();
    // One lock at a time: callers hold none of these, and nothing here may
    // tie two of them together.
    if let Ok(map) = origins().lock() {
        all.extend(map.iter().map(|(bot, o)| (bot.clone(), o.clone(), Place::Turn)));
    }
    if let Ok(map) = displaced().lock() {
        all.extend(map.iter().filter_map(|(bot, (_, o, _))| Some((bot.clone(), o.clone()?, Place::Turn))));
    }
    let tell = |job: &SerialJob| {
        let SerialKind::Tell { from, text, origin } = &job.kind;
        (job.to.clone(), tell_origin(from, &job.to, text, origin.as_ref()), Place::Elsewhere)
    };
    if let Ok(map) = inbox().lock() {
        for (bot, item) in map.iter().flat_map(|(bot, q)| q.iter().map(move |item| (bot, item))) {
            all.push((bot.clone(), item.origin.clone(), Place::Inbox));
            all.extend(item.then.iter().map(tell));
        }
    }
    if let Ok(board) = serial_board().lock() {
        all.extend(board.queues.values().flatten().map(tell));
    }
    all.retain(|(bot, o, _)| !o.wake_spent && targeting::waiting_asker(o, bot).is_some());
    all.extend(crate::remote::asked_out_origins().into_iter().map(|(bot, o)| (bot, o, Place::Elsewhere)));
    all.extend(crate::owed_work::all_asked().into_iter().map(|(bot, o)| (bot, o, Place::Work)));
    all.retain(|(bot, _, _)| is_there(bot));
    all
}

/// A bot that can answer, or go on with an answer.
fn is_there(bot: &str) -> bool {
    known_agent(bot) || crate::remote::is_remote(bot)
}

/// The bots that wait on `origin`, up to one that is gone: it passes nothing
/// on to those above it.
fn askers_of(origin: &TurnOrigin) -> Vec<&str> {
    origin.askers().into_iter().take_while(|bot| is_there(bot)).collect()
}

/// Whom `id` waits on for work of `reader`'s: the bots it asked for it, and
/// those whose answers wait in its inbox. One that answered and still runs
/// background work for it counts too.
pub(super) fn asked_for(id: &str, reader: &str) -> Vec<String> {
    asked_among(owing(), id, reader)
}

/// `asked_for`, of those that have not answered yet: one of them will bring
/// `id` another turn.
pub(super) fn unanswered(id: &str, reader: &str) -> bool {
    let mut owing = owing();
    owing.retain(|(_, _, place)| *place != Place::Work);
    !asked_among(owing, id, reader).is_empty()
}

fn asked_among(owing: Vec<(String, TurnOrigin, Place)>, id: &str, reader: &str) -> Vec<String> {
    let mut on: Vec<String> = Vec::new();
    for (bot, origin, place) in owing {
        let askers = askers_of(&origin);
        let asked = if bot != id {
            askers.windows(2).position(|pair| pair == [id, reader]).map(|at| match at {
                0 => bot.clone(),
                at => askers[at - 1].to_string(),
            })
        } else {
            let answer = place == Place::Inbox && origin.goes_on && askers.first() == Some(&reader);
            answer.then(|| origin.from.clone())
        };
        on.extend(asked.filter(|bot| !on.contains(bot)));
    }
    on
}

/// `(asker, bot)` for each bot that waits on `bot` only because `bot` waits
/// on another for its work. Background work left running counts as long as it
/// does for the bot that asked (`waiting_map`): until its bot takes another
/// message.
pub(super) fn waits_above() -> Vec<(String, String)> {
    owing()
        .iter()
        .filter(|(bot, origin, place)| {
            *place != Place::Work || get_origin(bot).is_some_and(|now| now.askers() == origin.askers())
        })
        .flat_map(|(_, origin, _)| {
            askers_of(origin).windows(2).map(|pair| (pair[1].to_string(), pair[0].to_string())).collect::<Vec<_>>()
        })
        .collect()
}

/// Two deliveries from one bot may start as one turn: it answers one bot only.
pub(super) fn go_together(a: &TurnOrigin, b: &TurnOrigin) -> bool {
    !(a.goes_on || b.goes_on) || a.reply_agent == b.reply_agent
}

/// The turn `id` is on, when its answer wakes a bot that is on another's work.
pub(super) fn owed_up(id: &str) -> Option<TurnOrigin> {
    get_origin(id).filter(|o| owes_up(id, o))
}

fn owes_up(id: &str, origin: &TurnOrigin) -> bool {
    !origin.wake_spent && origin.part_of.is_some() && targeting::waiting_asker(origin, id).is_some()
}

pub(super) enum Lost {
    /// By this bot, or by "user". None when that is not known.
    Stopped(Option<String>),
    Unheard,
    Silent,
    Cancelled,
    GaveUp,
}

impl Lost {
    pub(super) fn why(self) -> String {
        let why = match (self, paths::locale() == "en") {
            (Lost::Stopped(Some(by)), en) => {
                return match (by.as_str(), en) {
                    ("user", false) => "사용자가 봇의 턴을 중단했어요.".into(),
                    ("user", true) => "The user stopped the bot's turn.".into(),
                    (by, false) => format!("{} 봇의 턴을 중단했어요.", crate::ko_particle::subject(&bot_name(by))),
                    (by, true) => format!("{} stopped the bot's turn.", bot_name(by)),
                }
            }
            (Lost::Stopped(None), false) => "봇의 턴이 중단됐어요.",
            (Lost::Stopped(None), true) => "The bot's turn was stopped.",
            (Lost::Unheard, _) => unheard_line(),
            (Lost::Silent, false) => "봇이 아무 말 없이 턴을 끝냈어요.",
            (Lost::Silent, true) => "The bot ended its turn with nothing said.",
            (Lost::Cancelled, false) => "대기 중이던 메시지가 취소됐어요.",
            (Lost::Cancelled, true) => "The waiting message was cancelled.",
            (Lost::GaveUp, false) => "Crew가 자주 종료되어 봇의 작업을 재개하지 않았어요.",
            (Lost::GaveUp, true) => "Crew shut down too often, so the bot's work was not resumed.",
        };
        why.into()
    }
}

fn lost_line(name: &str, why: &str) -> String {
    if paths::locale() == "en" {
        format!("No answer will come from {name}.\n{why}")
    } else {
        format!("{name}의 답을 받을 수 없어요.\n{why}")
    }
}

/// `bot`, called `name`, will not answer `origin`. The bot that asked it goes
/// on with the work it asked for, or reads so with its next prompt when the
/// user stopped it since.
pub(super) fn lost(bot: &str, name: &str, origin: &TurnOrigin, why: &str) {
    if !owes_up(bot, origin) {
        return;
    }
    let line = lost_line(name, why);
    if wake_without(bot, origin, &line) {
        return;
    }
    let Some(asker) = targeting::waiting_asker(origin, bot).filter(|asker| known_agent(asker) && !is_closing(asker)) else {
        return;
    };
    let row = crate::transcript::push_system(&asker, "crew", &line, asked_by(&origin.answered_by(bot), &asker));
    enqueue_fyi(&asker, "crew", &line, Some(&row.id));
}

/// The user stopped the bot that asked `origin` of `bot`, after it asked. A
/// line of Crew's must not start it again: what it was on is stopped as well.
pub(super) fn asker_stopped(bot: &str, origin: &TurnOrigin) -> bool {
    targeting::waiting_asker(origin, bot)
        .and_then(|asker| load_waits(&asker).user_stop)
        .is_some_and(|stop| origin.asked_at <= stop)
}

/// The user stops `id` now. Noted once the tells its turn ran are out, so
/// they count as asked before it. Only when it waits on one for another bot's
/// work: nothing else asks.
pub(super) fn note_user_stop(id: &str) {
    let waits = |origin: &TurnOrigin| origin.askers().windows(2).any(|pair| pair[0] == id);
    if !owing().iter().any(|(_, origin, _)| waits(origin)) {
        return;
    }
    let now = now_ms_u64();
    update_waits(id, |saved| saved.user_stop = Some(now));
}

/// Wake the bot that asked `origin` of `bot` with `line`, in place of the
/// answer. False when it is not woken: it asked for nobody but the user, or
/// the user stopped it since.
pub(super) fn wake_without(bot: &str, origin: &TurnOrigin, line: &str) -> bool {
    let Some(asker) = targeting::waiting_asker(origin, bot) else {
        return false;
    };
    let Some(up) = origin.part_of.as_ref().and_then(|work| work.reply_agent.as_deref()) else {
        return false;
    };
    if !known_agent(&asker) || is_closing(&asker) || asker_stopped(bot, origin) {
        return false;
    }
    let wake = origin.answered_by(bot);
    let row = crate::transcript::push_system(&asker, "crew", line, asked_by(&wake, &asker));
    let text = crate::protocol::system_envelope(&format!(
        "{line}\n\nYou asked @{bot} this for work of @{up}'s, and no answer comes. If you were told since then to stop that work, to put it off or to cancel it, do not go on with it: only say so in one short line. Otherwise go on with what you have and finish it, and do not ask @{bot} the same again unless it is needed. Your reply goes to @{up}."
    ));
    if submit_delivery(&asker, &text, true, Some(row.id.clone()), wake.clone()).is_err() {
        // Still starting up: it goes with what else waits then.
        let _ = enqueue_delivery(&asker, &text, true, Some(row.id), false, wake, &mut VecDeque::new());
    }
    true
}

/// `id`'s turn was cut off, and its prompt does not go again by itself. What
/// it owed on `was`, and what went back to wait for the user, is not coming:
/// if the user sends that on later, its answer wakes nobody. `by`: the bot
/// that cut it off, which knows.
pub(super) fn cut_off_for_good(id: &str, was: Option<TurnOrigin>, by: Option<&str>, why: Lost) {
    let mut gone: Vec<TurnOrigin> = was.into_iter().collect();
    let mut rows: Vec<String> = Vec::new();
    if let Ok(mut map) = inbox().lock() {
        for item in map.get_mut(id).into_iter().flatten().filter(|item| item.parked) {
            if owes_up(id, &item.origin) {
                if !gone.contains(&item.origin) {
                    gone.push(item.origin.clone());
                }
                item.origin.wake_spent = true;
                rows.extend(item.msg_id.clone());
            }
        }
    }
    if !rows.is_empty() {
        update_waits(id, |saved| {
            saved.tells.iter_mut().filter(|tell| rows.contains(&tell.msg_id)).for_each(|tell| tell.wake_spent = true);
        });
    }
    save_wakes(id);
    let why = why.why();
    for origin in gone {
        if targeting::waiting_asker(&origin, id).as_deref() != by {
            lost(id, &bot_name(id), &origin, &why);
        }
    }
}

/// `id`, called `name`, is removed, put away or reset. `waited`: answers to
/// it that were in its inbox. `for_good`: it is not there to go on with the
/// answers it still waits for either.
pub(super) fn gone(id: &str, name: &str, waited: Vec<TurnOrigin>, why: &str, for_good: bool) {
    let mut owed = waited;
    owed.extend(owed_up(id));
    // Its turn ends with it, and nobody waits on that any more.
    take_wake(id);
    let behind = displaced().lock().ok().and_then(|map| map.get(id).and_then(|(_, o, _)| o.clone()));
    owed.extend(behind.filter(|o| owes_up(id, o)));
    if for_good {
        for (_, origin, _) in owing() {
            let mut link = Some(&origin);
            while let Some(o) = link {
                if o.reply_agent.as_deref() == Some(id) {
                    owed.extend(o.part_of.as_deref().cloned());
                }
                link = o.part_of.as_deref();
            }
        }
    }
    let mut told: Vec<Vec<String>> = Vec::new();
    for origin in owed {
        let askers: Vec<String> = origin.askers().into_iter().map(str::to_string).collect();
        if !told.contains(&askers) {
            lost(id, name, &origin, why);
            told.push(askers);
        }
    }
}

/// An answer waiting to wake a bot has its row in the chat, but no line that
/// waits: it is kept apart, so a restart does not lose it.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SavedWake {
    pub(super) text: String,
    origin: TurnOrigin,
    #[serde(default)]
    parked: bool,
}

/// The waits file follows the inbox: called after every change to what wakes
/// `id` there. A daemon going down leaves the file for the next one.
pub(super) fn save_wakes(id: &str) {
    if is_cut_off(id) {
        return;
    }
    let wakes: Vec<SavedWake> = inbox()
        .lock()
        .ok()
        .and_then(|map| {
            // A cut-off turn sent on has a record of its own.
            let wakes = map
                .get(id)?
                .iter()
                .filter(|item| item.msg_id.is_none() && from_teammate(item) && !item.text.starts_with(CUT_OFF_NOTE));
            Some(wakes.map(|item| SavedWake { text: item.text.clone(), origin: item.origin.clone(), parked: item.parked }).collect())
        })
        .unwrap_or_default();
    if wakes.is_empty() && load_waits(id).wakes.is_empty() {
        return;
    }
    update_waits(id, |saved| saved.wakes = wakes);
}

/// The answers that waited for `id` when the last daemon went down.
pub(super) fn restore_wakes(id: &str, saved: &[SavedWake]) {
    if let Ok(mut map) = inbox().lock() {
        let q = map.entry(id.to_string()).or_default();
        for wake in saved {
            if q.iter().any(|item| item.msg_id.is_none() && item.text == wake.text) {
                continue;
            }
            q.push_back(PendingDelivery {
                text: wake.text.clone(),
                newline: true,
                msg_id: None,
                joins: false,
                origin: wake.origin.clone(),
                then: VecDeque::new(),
                parked: wake.parked,
                report: false,
            });
        }
    }
}
