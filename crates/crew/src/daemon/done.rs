//! A bot made for one piece of work asks, once that work is merged, what
//! becomes of it: `crew agent done` puts Crew's card in its chat, and Crew
//! does what the user picks, once the bot's turn is over. The bot itself
//! archives and removes nothing.

use super::*;
use crate::perms::say;
use crate::protocol::ChoiceCard;

/// The card's question, in each language. A card of Crew's own with it is
/// this one, also after a restart.
const QUESTIONS: [&str; 2] = ["작업이 머지됐어요. 이 봇을 어떻게 할까요?", "The work is merged. What should happen to this bot?"];

/// The answers, in the order `act` reads them.
const OPTIONS: [[&str; 3]; 2] = [
    [
        "보관하기: 목록에서 빼고 대화와 기억을 남겨요. 일이 이어지면 다시 꺼내 써요.",
        "계속 두기: 그대로 두고 다시 묻지 않아요.",
        "지우기: 봇과 대화를 지워요. 되돌릴 수 없어요.",
    ],
    [
        "Archive: It leaves the list and keeps its chat and memory. Bring it back when the work goes on.",
        "Keep: It stays as it is and is not asked about again.",
        "Delete: The bot and its chat are removed. This cannot be undone.",
    ],
];

pub(super) fn is_done_card(card: &ChoiceCard) -> bool {
    card.crew_only && card.questions.first().is_some_and(|q| QUESTIONS.contains(&q.question.as_str()))
}

/// `crew agent done` from `bot`: the card, or why this bot has none.
pub(super) fn ask(bot: &str) -> anyhow::Result<String> {
    let ko = paths::locale() == "ko";
    let cfg = agent_config(bot).ok_or_else(|| unknown_agent(bot))?;
    let book = crate::perms::load();
    let groups = crate::groups::load()?;
    if let Some(why) = crate::perms::not_asked_when_done(&book, &groups, &cfg, crate::remote::is_rep(bot)) {
        anyhow::bail!(say::done_not_yours(why, ko));
    }
    if crate::transcript::pending_choices(bot).iter().any(is_done_card) {
        anyhow::bail!(say::done_asked(ko));
    }
    let at = usize::from(!ko);
    let ask = AskQuestion {
        question: QUESTIONS[at].to_string(),
        options: OPTIONS[at].iter().map(|o| o.to_string()).collect(),
        recommended: vec![0],
        ..Default::default()
    };
    let (card, _) = start_card(bot, &[ask], None, None, true, None, None)?;
    // Nothing waits on it: the command returns, and the answer is Crew's.
    take_ask(&card);
    Ok(say::done_opened(ko))
}

/// The user's answer. False when none of the three was picked: what they
/// wrote instead goes to the bot, as any card's answer does.
pub(super) fn act(bot: &str, card: &ChoiceCard) -> bool {
    let picked = picked_option(card, 0).filter(|_| card.answered_by.is_none());
    let ko = paths::locale() == "ko";
    match picked {
        Some(0) => after_turn(bot, false),
        Some(1) => {
            match crate::perms::update(|book| book.entry(bot.to_string()).or_default().kept = true) {
                Ok(()) => enqueue_fyi(bot, "crew", &say::done_kept(ko), None),
                Err(err) => eprintln!("[crew] keep {bot}: {err:#}"),
            }
        }
        Some(2) => after_turn(bot, true),
        _ => return false,
    }
    true
}

/// Archive or delete `bot` once it is between turns with nothing queued.
fn after_turn(bot: &str, delete: bool) {
    let bot = bot.to_string();
    std::thread::spawn(move || {
        let busy = || {
            matches!(live_status(&bot), Ok(AgentStatus::Working | AgentStatus::Blocked))
                || inbox().lock().is_ok_and(|q| q.get(&bot).is_some_and(|q| !q.is_empty()))
        };
        // Twice in a row, so the gap before a queued turn is not taken.
        let mut quiet = 0;
        while quiet < 2 {
            std::thread::sleep(DONE_POLL);
            if !known_agent(&bot) {
                return;
            }
            quiet = if busy() { 0 } else { quiet + 1 };
        }
        let done = if delete { remove_agent(&bot) } else { archive_bot(&bot, false, None).map(|_| ()) };
        match done {
            Ok(()) => {
                if !delete {
                    let _ = events().send(snapshot_event());
                }
            }
            Err(err) => {
                eprintln!("[crew] done {bot}: {err:#}");
                crate::transcript::push_system(&bot, "crew", &say::done_failed(delete, paths::locale() == "ko"), None);
            }
        }
    });
}
