//! Background work a bot's CLI runs, and who asked for it.
//!
//! A CLI kept up between turns goes on with a task after the turn that started
//! it, and other messages run in between. Each task keeps the origin of the
//! turn it was started in, so what it brings goes to the bot that asked for
//! it, not to whoever spoke last.
//!
//! The CLI mostly answers once a task ends, in a turn of its own, and that turn
//! is tied to the tasks that ended (`open_own`). Two cases cannot be told
//! apart: Claude reads the end of a task inside a turn someone else asked for
//! and never answers it, or answers the tasks of several bots in one reply.
//! Those tasks stay owed, and `due` hands them out: Crew asks the bot, once for
//! each bot that is owed, to report them. A reply may have told the result all
//! the same. That cannot be seen here, and a line too many is better than a
//! result nobody hears of, so the request says to answer briefly then.
//!
//! The user's own work answers in the bot's chat. Only what ended in a turn for
//! someone else is asked for: the user does not read that turn's reply there.
//!
//! In memory only. A restart ends the CLIs and their tasks, and then nothing
//! is owed rather than guessed. Nothing here calls out while the lock is held,
//! so any caller may hold its own lock.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::targeting::TurnOrigin;

/// The turn a CLI line belongs to.
#[derive(Clone, Debug, Default)]
pub struct Turn {
    /// One number per turn of a process.
    pub no: u64,
    /// The bot whose request it answers, as an origin its background work
    /// carries on. None when no bot asked: the user's own work. With no
    /// `reply_agent` it is the user's too, reported in such a turn.
    /// `wake_spent`: a bot on another PC, whose request ended with the first
    /// answer, so no later reply reaches it.
    pub asker: Option<TurnOrigin>,
    /// What it says is for the user, in the bot's own chat.
    pub for_user: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Running,
    /// It ended, and the bot that asked has not had its result.
    Ended,
    /// Crew's request to report it waits in the bot's inbox.
    Asked,
}

#[derive(Clone, Debug)]
struct Task {
    key: String,
    what: String,
    /// The CLI's list it is on: `list` replaces that list as a whole.
    listed: bool,
    turn: Turn,
    state: State,
    /// Crew does not ask for a report: the user stopped it, the bot told the
    /// asker itself, or the turn that started it also saw it end.
    quiet: bool,
    /// It ended inside a later turn, one that was not for the user.
    unseen: bool,
    /// When it may be asked for, if the CLI has not answered it by then. None
    /// while the turn it ended in still runs.
    due: Option<Instant>,
}

impl Task {
    fn over(&self) -> bool {
        self.state != State::Running
    }

    fn asker(&self) -> Option<&str> {
        self.turn.asker.as_ref()?.reply_agent.as_deref()
    }
}

/// How a CLI tells that a task ended.
#[derive(Clone, Copy, Debug)]
pub struct Habit {
    /// How long it gets to open its own answer.
    pub grace: Duration,
    /// It answers every task itself, but only between turns, so a task is not
    /// given up on while another turn runs.
    pub waits_for_idle: bool,
    /// Its list also has the commands a turn runs and waits for, so one that
    /// ends in its own turn is no background work.
    pub lists_all: bool,
}

#[derive(Default)]
struct Work {
    tasks: Vec<Task>,
    /// The turn running now, or the last one.
    turn: Turn,
    /// A turn is running.
    open: bool,
    /// Tasks the CLI's own turn, running now, answers.
    answering: Vec<String>,
    /// A task was let go without the CLI's own answer, which may still come
    /// late. Such an answer goes to nobody rather than to the last asker.
    let_go: bool,
    /// The user stopped a turn and none ran since. What ends now is most
    /// likely ended by that stop.
    stopped: bool,
    grace: Duration,
    waits_for_idle: bool,
}

fn works() -> &'static Mutex<HashMap<String, Work>> {
    static WORKS: OnceLock<Mutex<HashMap<String, Work>>> = OnceLock::new();
    WORKS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn with<R>(bot: &str, f: impl FnOnce(&mut Work) -> R) -> Option<R> {
    works().lock().ok()?.get_mut(bot).map(f)
}

fn same_asker(a: Option<&TurnOrigin>, b: Option<&TurnOrigin>) -> bool {
    match (a, b) {
        (None, None) => true,
        // The bot it is for. `from` may be one that only answered it.
        (Some(a), Some(b)) => a.reply_agent == b.reply_agent && (a.reply_agent.is_some() || a.from == b.from),
        _ => false,
    }
}

impl Work {
    fn end(&mut self, at: usize, lists_all: bool) -> bool {
        let task = &mut self.tasks[at];
        if lists_all && self.open && task.turn.no == self.turn.no {
            self.tasks.remove(at);
            return false;
        }
        task.state = State::Ended;
        task.quiet |= self.stopped;
        task.unseen = self.open && !self.turn.for_user && task.turn.no != self.turn.no;
        task.due = (!self.open).then(|| Instant::now() + self.grace);
        task.due.is_some()
    }

    /// The tasks still owed get their time from now.
    fn arm(&mut self) -> bool {
        let at = Instant::now() + self.grace;
        let mut any = false;
        for task in self.tasks.iter_mut().filter(|t| t.state == State::Ended) {
            any = true;
            if task.due.is_none() {
                task.due = Some(at);
            }
        }
        any
    }
}

/// A prompt was written, so `turn` runs now.
pub fn opened(bot: &str, turn: Turn) {
    if let Ok(mut map) = works().lock() {
        let work = map.entry(bot.to_string()).or_default();
        work.turn = turn;
        work.open = true;
        work.stopped = false;
        work.answering.clear();
    }
}

/// The tasks the CLI lists as running now, as (key, what). A new one belongs
/// to the turn that runs. One that is gone ended. True when `due` should be
/// asked after the grace.
pub fn list(bot: &str, habit: Habit, next: &[(String, String)]) -> bool {
    let Ok(mut map) = works().lock() else {
        return false;
    };
    let work = map.entry(bot.to_string()).or_default();
    work.grace = habit.grace;
    work.waits_for_idle = habit.waits_for_idle;
    let mut ask = false;
    for at in (0..work.tasks.len()).rev() {
        let task = &work.tasks[at];
        if task.listed && !task.over() && !next.iter().any(|(key, _)| *key == task.key) {
            ask |= work.end(at, habit.lists_all);
        }
    }
    for (key, what) in next {
        start_in(work, key, what, true);
    }
    ask
}

fn start_in(work: &mut Work, key: &str, what: &str, listed: bool) {
    if let Some(task) = work.tasks.iter_mut().find(|t| t.key == key && !t.over()) {
        if !what.is_empty() {
            task.what = what.to_string();
        }
        return;
    }
    // The same key again is another task: what the old one owed is not known
    // to be this one's.
    work.tasks.retain(|t| t.key != key);
    work.tasks.push(Task {
        key: key.to_string(),
        what: what.to_string(),
        listed,
        turn: work.turn.clone(),
        state: State::Running,
        quiet: false,
        unseen: false,
        due: None,
    });
}

/// A subagent the CLI does not put on its list started.
pub fn started(bot: &str, habit: Habit, key: &str, what: &str) {
    if let Ok(mut map) = works().lock() {
        let work = map.entry(bot.to_string()).or_default();
        work.grace = habit.grace;
        work.waits_for_idle = habit.waits_for_idle;
        start_in(work, key, what, false);
    }
}

/// That subagent ended. True when `due` should be asked after the grace.
pub fn ended(bot: &str, key: &str) -> bool {
    with(bot, |work| {
        let at = work.tasks.iter().position(|t| t.key == key && !t.over());
        // One the turn itself waited for is no background work.
        at.is_some_and(|at| work.end(at, true))
    })
    .unwrap_or(false)
}

/// The CLI opened a turn of its own, `no`. `key` is the task it names, when
/// the CLI says so. Returns who that turn answers: the bot that asked for
/// every task it can be about. None when that is the user, or cannot be told.
/// To a bot on another PC its words do not go: they stay in that bot's thread.
pub fn open_own(bot: &str, no: u64, key: Option<&str>) -> Option<TurnOrigin> {
    let mut map = works().lock().ok()?;
    let work = map.entry(bot.to_string()).or_default();
    let named = |t: &&Task| key.is_none_or(|key| t.key == key);
    let mut about: Vec<&Task> = work.tasks.iter().filter(|t| t.over()).filter(named).collect();
    if about.is_empty() {
        // A monitor speaks while it runs.
        about = work.tasks.iter().filter(|t| !t.over()).filter(named).collect();
    }
    let asker = match about.split_first() {
        // Nothing it runs or ran is known: it goes on with its last turn.
        None if !work.let_go && work.tasks.is_empty() => work.turn.asker.clone(),
        None => None,
        Some((first, rest)) => {
            let asker = first.turn.asker.as_ref();
            rest.iter()
                .all(|t| same_asker(asker, t.turn.asker.as_ref()))
                .then(|| asker.cloned())
                .flatten()
        }
    };
    work.answering = about.iter().filter(|t| t.over()).map(|t| t.key.clone()).collect();
    let bot_asked = asker.clone().filter(|o| o.reply_agent.is_some());
    work.turn = Turn { no, asker, for_user: bot_asked.is_none() };
    work.open = true;
    bot_asked
}

/// What the turn the CLI opened by itself answers.
pub fn answering(bot: &str) -> Vec<String> {
    with(bot, |work| {
        work.tasks.iter().filter(|t| work.answering.contains(&t.key)).map(|t| t.what.clone()).collect()
    })
    .unwrap_or_default()
}

/// The turn that ran is over. `said`: it answered, and did not fail. A turn of
/// the CLI's own leaves what it answered settled, unless it answered more than
/// one asker at once, or one its words do not reach: each of those still gets
/// its own. What an earlier turn started stays owed though this one answered
/// the same bot: its reply may be about something else. True when `due` should
/// be asked after the grace.
pub fn closed(bot: &str, no: u64, said: bool) -> bool {
    with(bot, |work| {
        if work.turn.no != no || !work.open {
            return false;
        }
        work.open = false;
        let answering = std::mem::take(&mut work.answering);
        let asker = work.turn.asker.clone();
        if said {
            let heard = |t: &Task| {
                t.asker().is_none()
                    || same_asker(t.turn.asker.as_ref(), asker.as_ref()) && asker.as_ref().is_some_and(|o| !o.wake_spent)
            };
            work.tasks.retain(|t| !(answering.contains(&t.key) && heard(t)));
            for task in work.tasks.iter_mut().filter(|t| t.over()) {
                task.quiet |= task.turn.no == no;
            }
        }
        work.arm()
    })
    .unwrap_or(false)
}

/// `by_user`: the user pressed stop. Otherwise a message cut in. A turn that
/// was running ends with its chain: what it was answering is dropped, and work
/// it started answers nobody when a message cut in. With no turn running, only
/// a stop of the user's changes anything: nothing is asked for any more.
/// True when `due` should be asked after the grace.
pub fn halted(bot: &str, by_user: bool) -> bool {
    with(bot, |work| {
        if !work.open {
            if by_user {
                work.tasks.iter_mut().for_each(|t| t.quiet = true);
            }
            return false;
        }
        work.open = false;
        work.stopped = by_user;
        let answering = std::mem::take(&mut work.answering);
        work.let_go |= !answering.is_empty();
        work.tasks.retain(|t| !answering.contains(&t.key));
        let no = work.turn.no;
        for task in work.tasks.iter_mut().filter(|t| t.turn.no == no) {
            task.quiet = true;
            if !by_user {
                task.turn.asker = None;
            }
        }
        work.arm()
    })
    .unwrap_or(false)
}

/// `bot` ran `crew tell` to `to`: it has what ended before that.
pub fn told(bot: &str, to: &str) {
    with(bot, |work| {
        for task in work.tasks.iter_mut().filter(|t| t.over()) {
            if task.asker() == Some(to) {
                task.quiet = true;
            }
        }
    });
}

/// True when `bot` still has work its process is doing, or a report it owes.
/// Closing that process would drop it, and the next process does not know it.
/// A task already let go (`quiet`, and not running) does not count.
pub fn remains(bot: &str) -> bool {
    with(bot, |work| work.tasks.iter().any(|task| !task.over() || !task.quiet)).unwrap_or(false)
}

/// The process is gone, and what it ran with it. True when `due` should be
/// asked after the grace: the next process reads the same session, so what had
/// ended can still be reported.
pub fn process_gone(bot: &str) -> bool {
    with(bot, |work| {
        work.tasks.retain(Task::over);
        work.answering.clear();
        work.open = false;
        work.let_go = false;
        work.arm()
    })
    .unwrap_or(false)
}

/// A new session, or the bot itself is gone: nothing of the old one is owed.
pub fn forget(bot: &str) {
    if let Ok(mut map) = works().lock() {
        map.remove(bot);
    }
}

/// `asker` was removed: nobody waits for what it asked.
pub fn forget_asker(asker: &str) {
    if let Ok(mut map) = works().lock() {
        for task in map.values_mut().flat_map(|w| w.tasks.iter_mut()) {
            if task.asker() == Some(asker) {
                task.turn.asker = None;
                task.quiet = true;
            }
        }
    }
}

/// The reports to ask `bot` for now, one for each bot it owes, and one for the
/// user, as the origin of the turn that reports. What nobody needs asking for
/// is let go here.
pub fn due(bot: &str) -> Vec<TurnOrigin> {
    with(bot, |work| {
        let now = Instant::now();
        if work.open && work.waits_for_idle {
            // It answers once this turn is over: the time starts then.
            for task in work.tasks.iter_mut().filter(|t| t.state == State::Ended) {
                task.due = None;
            }
            return Vec::new();
        }
        let ripe = |t: &Task| {
            t.state == State::Ended && t.due.is_some_and(|at| at <= now) && !work.answering.contains(&t.key)
        };
        let ripe: Vec<bool> = work.tasks.iter().map(ripe).collect();
        let mut reports: Vec<TurnOrigin> = Vec::new();
        let mut keep = Vec::new();
        for (task, ripe) in std::mem::take(&mut work.tasks).into_iter().zip(ripe) {
            if !ripe {
                keep.push(task);
                continue;
            }
            // Work a report started is not asked for again, or one report
            // could bring the next.
            let asker = task.turn.asker.clone().or_else(|| task.unseen.then(TurnOrigin::user));
            let Some(asker) = asker.filter(|o| !task.quiet && !o.work_report) else {
                work.let_go = true;
                continue;
            };
            let report = TurnOrigin { work_report: true, ..asker };
            if !reports.iter().any(|r| same_asker(Some(r), Some(&report))) {
                reports.push(report.clone());
            }
            let turn = Turn { asker: Some(report), ..task.turn };
            keep.push(Task { state: State::Asked, due: None, turn, ..task });
        }
        work.tasks = keep;
        reports
    })
    .unwrap_or_default()
}

/// What a request for a report that waits in the inbox still asks for. Empty
/// when it is not needed any more.
pub fn still_asked(bot: &str, origin: &TurnOrigin) -> Vec<String> {
    with(bot, |work| {
        work.tasks
            .iter()
            .filter(|t| t.state == State::Asked && !t.quiet && same_asker(t.turn.asker.as_ref(), Some(origin)))
            .map(|t| t.what.clone())
            .collect()
    })
    .unwrap_or_default()
}

/// The report's turn began, or it could not be asked for.
pub fn report_taken(bot: &str, origin: &TurnOrigin) {
    with(bot, |work| {
        let before = work.tasks.len();
        work.tasks
            .retain(|t| !(t.state == State::Asked && same_asker(t.turn.asker.as_ref(), Some(origin))));
        work.let_go |= work.tasks.len() != before;
    });
}

/// How long to wait before `due`.
pub fn grace(bot: &str) -> Duration {
    with(bot, |work| work.grace).unwrap_or_default()
}

/// What `bot` runs in the background for `peer`. None when no task of its is
/// known here, so the caller goes by what the CLI shows.
pub fn running_for(bot: &str, peer: &str) -> Option<Vec<String>> {
    with(bot, |work| {
        let running = || work.tasks.iter().filter(|t| !t.over());
        running().next()?;
        Some(
            running()
                .filter(|t| t.asker() == Some(peer))
                .map(|t| t.what.clone())
                .collect(),
        )
    })
    .flatten()
}

/// Each bot with work a bot asked for that still runs, or whose result is still
/// to be reported, and the turn it was started in.
pub fn all_asked() -> Vec<(String, TurnOrigin)> {
    let Ok(map) = works().lock() else {
        return Vec::new();
    };
    map.iter()
        .flat_map(|(bot, work)| work.tasks.iter().map(move |task| (bot, task)))
        .filter(|(_, task)| !task.over() || !task.quiet)
        .filter_map(|(bot, task)| Some((bot.clone(), task.turn.asker.clone().filter(|o| o.reply_agent.is_some())?)))
        .collect()
}

/// Who asked for what `bot` runs in the background: `Some(None)` when that is
/// the user or more than one bot, None when no task of its is known here.
pub fn running_asker(bot: &str) -> Option<Option<TurnOrigin>> {
    with(bot, |work| {
        let mut running = work.tasks.iter().filter(|t| !t.over());
        let first = running.next()?.turn.asker.clone();
        let one = running.all(|t| same_asker(first.as_ref(), t.turn.asker.as_ref()));
        Some(first.filter(|_| one))
    })
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Habit = Habit { grace: Duration::ZERO, waits_for_idle: false, lists_all: false };
    const IDLE: Habit = Habit { waits_for_idle: true, ..NOW };

    fn by(bot: &str) -> Option<TurnOrigin> {
        Some(TurnOrigin { from: bot.into(), reply_agent: Some(bot.into()), ..TurnOrigin::default() })
    }

    fn turn(bot: &str, no: u64, asker: Option<TurnOrigin>) {
        let for_user = asker.is_none();
        opened(bot, Turn { no, asker, for_user });
    }

    fn runs(bot: &str, habit: Habit, tasks: &[&str]) {
        let tasks: Vec<_> = tasks.iter().map(|t| (t.to_string(), format!("run {t}"))).collect();
        list(bot, habit, &tasks);
    }

    fn askers(bot: &str) -> Vec<String> {
        due(bot).into_iter().map(|o| o.from).collect()
    }

    /// A and B each left a task running.
    fn two(bot: &str, habit: Habit) {
        turn(bot, 1, by("a"));
        runs(bot, habit, &["ta"]);
        closed(bot, 1, true);
        turn(bot, 2, by("b"));
        runs(bot, habit, &["ta", "tb"]);
        closed(bot, 2, true);
    }

    #[test]
    fn a_named_task_says_whose_turn_it_is() {
        let bot = "owed-named";
        two(bot, IDLE);
        runs(bot, IDLE, &[]);
        assert_eq!(open_own(bot, 3, Some("ta")), by("a"));
        closed(bot, 3, true);
        assert_eq!(open_own(bot, 4, Some("tb")), by("b"));
        closed(bot, 4, true);
        assert!(due(bot).is_empty());
        // A name that is not known is nobody's, rather than the last asker's.
        turn(bot, 5, by("b"));
        runs(bot, IDLE, &["tc"]);
        closed(bot, 5, true);
        assert_eq!(open_own(bot, 6, Some("other")), None);
    }

    #[test]
    fn a_reply_for_two_is_nobodys_and_both_are_owed() {
        let bot = "owed-two";
        two(bot, NOW);
        runs(bot, NOW, &[]);
        assert_eq!(open_own(bot, 3, None), None);
        assert!(askers(bot).is_empty(), "the CLI is answering");
        closed(bot, 3, true);
        assert_eq!(askers(bot), ["a", "b"]);
        assert!(askers(bot).is_empty(), "each is asked for once");
        let a = by("a").unwrap();
        assert_eq!(still_asked(bot, &a), ["run ta"]);
        told(bot, "a");
        assert!(still_asked(bot, &a).is_empty());
        assert_eq!(still_asked(bot, &by("b").unwrap()), ["run tb"]);
    }

    /// A CLI that answers every task itself, but only between turns.
    #[test]
    fn nothing_is_due_while_such_a_cli_is_in_a_turn() {
        let bot = "owed-idle";
        turn(bot, 1, by("a"));
        runs(bot, IDLE, &["ta"]);
        closed(bot, 1, true);
        turn(bot, 2, None);
        runs(bot, IDLE, &[]);
        assert!(due(bot).is_empty());
        assert!(closed(bot, 2, true));
        assert_eq!(askers(bot), ["a"]);
    }

    #[test]
    fn a_command_a_turn_waited_for_is_no_background_work() {
        let bot = "owed-command";
        let all = Habit { lists_all: true, ..NOW };
        turn(bot, 1, by("a"));
        runs(bot, all, &["c1"]);
        runs(bot, all, &[]);
        closed(bot, 1, false);
        assert!(due(bot).is_empty());
        // One it left running is.
        turn(bot, 2, by("a"));
        runs(bot, all, &["c2"]);
        closed(bot, 2, true);
        turn(bot, 3, None);
        runs(bot, all, &[]);
        closed(bot, 3, true);
        assert_eq!(askers(bot), ["a"]);
    }

    #[test]
    fn a_stop_ends_what_it_stopped_and_no_more() {
        // A message cut into A's turn: its chain is over.
        turn("owed-cut", 1, by("a"));
        runs("owed-cut", NOW, &["ta"]);
        halted("owed-cut", false);
        runs("owed-cut", NOW, &[]);
        assert!(due("owed-cut").is_empty());
        assert_eq!(running_for("owed-cut", "a"), None);

        // One that comes in between turns changes nothing.
        turn("owed-idle-cut", 1, by("a"));
        runs("owed-idle-cut", NOW, &["ta"]);
        closed("owed-idle-cut", 1, true);
        halted("owed-idle-cut", false);
        turn("owed-idle-cut", 2, by("b"));
        assert_eq!(running_for("owed-idle-cut", "a").unwrap(), ["run ta"]);
        assert!(running_for("owed-idle-cut", "b").unwrap().is_empty());
        runs("owed-idle-cut", NOW, &[]);
        closed("owed-idle-cut", 2, true);
        assert_eq!(askers("owed-idle-cut"), ["a"]);

        // The user's stop between turns: nothing is asked for any more.
        turn("owed-stop", 1, by("a"));
        runs("owed-stop", NOW, &["ta"]);
        closed("owed-stop", 1, true);
        halted("owed-stop", true);
        runs("owed-stop", NOW, &[]);
        assert!(due("owed-stop").is_empty());
    }

    #[test]
    fn a_process_that_goes_leaves_only_what_had_ended() {
        let bot = "owed-gone";
        two(bot, NOW);
        turn(bot, 3, None);
        runs(bot, NOW, &["tb"]);
        assert!(process_gone(bot));
        assert_eq!(askers(bot), ["a"]);
        assert_eq!(running_asker(bot), None);
    }
}
