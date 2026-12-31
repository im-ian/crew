/// Where a turn's reply should land after the speaker finishes. Saved with a
/// turn in flight, so a restart can run that turn on with the same asker.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TurnOrigin {
    pub from: String,
    pub reply_agent: Option<String>,
    pub routine: Option<String>,
    /// The turn's one wake of the bot waiting on it is used up, by the wake or
    /// by a stop. Output the turn leaves behind cannot wake that bot again.
    pub wake_spent: bool,
    /// A first question like "what should I do?" must not become an allow/deny
    /// card. Relays start a fresh origin, so they still can.
    pub skip_judgment: bool,
    /// Crew started this turn after grok stopped the watch the last one left.
    /// A watch this turn leaves gets no second such turn.
    pub watch_wake: bool,
    /// Crew started this turn because a compact cut the last one short. A
    /// compact that cuts this one short too gets no second such turn.
    pub compact_wake: bool,
    /// Crew asked for this turn: it reports background work a bot asked for
    /// and was not told of. Work it leaves gets no such turn (`owed_work`).
    pub work_report: bool,
    /// `from` answered what the bot asked it, and the turn goes on with the
    /// work the bot asked for: that of `reply_agent`, who waits on it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub goes_on: bool,
    /// The work `reply_agent` is on for another bot: the turn this one's
    /// answer wakes it with goes on with that. None when it asked for the
    /// user, or for nobody. That work may be part of another bot's in turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part_of: Option<Box<TurnOrigin>>,
    /// When `reply_agent` asked, in Unix milliseconds: a stop of the user's
    /// after that is about this work too. 0 when it is not known.
    #[serde(skip_serializing_if = "is_zero")]
    pub asked_at: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// The longest chain of askers a turn carries. It is saved, nested, in JSON,
/// which reads 128 levels at most. Bots that keep asking round in a circle
/// lose the oldest asker, not the turn.
const MAX_CHAIN: usize = 32;

impl TurnOrigin {
    pub fn user() -> Self {
        Self {
            from: "user".into(),
            ..Self::default()
        }
    }

    /// `asker` asked, in a turn that was on `work` for another bot.
    pub fn asked_by(asker: &str, work: Option<TurnOrigin>) -> Self {
        Self {
            from: asker.to_string(),
            reply_agent: Some(asker.to_string()),
            part_of: work.and_then(|work| work.cut_to(MAX_CHAIN - 1)).map(Box::new),
            ..Self::default()
        }
    }

    /// The turn `speaker`'s answer to this one wakes its asker with. It goes
    /// on with the work the asker asked for, or answers no one, so the two
    /// cannot keep waking each other.
    pub fn answered_by(&self, speaker: &str) -> Self {
        Self {
            from: speaker.to_string(),
            goes_on: self.part_of.is_some(),
            reply_agent: self.part_of.as_ref().and_then(|work| work.reply_agent.clone()),
            part_of: self.part_of.as_ref().and_then(|work| work.part_of.clone()),
            asked_at: self.part_of.as_ref().map_or(0, |work| work.asked_at),
            ..Self::default()
        }
    }

    /// The bots that wait on this turn: the one its answer goes to, the one
    /// that bot asked for, and so on.
    pub fn askers(&self) -> Vec<&str> {
        std::iter::successors(Some(self), |o| o.part_of.as_deref())
            .map_while(|o| o.reply_agent.as_deref())
            .collect()
    }

    fn cut_to(mut self, links: usize) -> Option<Self> {
        if links == 0 {
            return None;
        }
        self.part_of = self.part_of.and_then(|work| work.cut_to(links - 1)).map(Box::new);
        Some(self)
    }

    /// A turn whose reply is copied to `chat`, a bot that did not ask for it.
    #[cfg(test)]
    pub fn reply_to(chat: &str) -> Self {
        Self {
            from: "user".into(),
            reply_agent: Some(chat.to_string()),
            ..Self::default()
        }
    }

    pub fn routine(name: &str) -> Self {
        Self {
            from: "user".into(),
            routine: Some(name.to_string()),
            ..Self::default()
        }
    }
}

/// Parse the first `[crew …]` marker of an injected envelope.
/// Handoff / system blocks that may sit under the marker are skipped.
pub fn origin_from_envelope(text: &str) -> TurnOrigin {
    for line in text.lines() {
        let line = line.trim();
        let Some(inner) = line
            .strip_prefix("[crew ")
            .and_then(|s| s.strip_suffix(']'))
        else {
            continue;
        };
        if inner.starts_with("handoff")
            || inner.starts_with("progress")
            || inner.starts_with("system")
        {
            continue;
        }
        if let Some(from) = inner.strip_prefix("from:") {
            let from = envelope_from(from);
            return TurnOrigin {
                from,
                ..TurnOrigin::default()
            };
        }
        if let Some(name) = inner.strip_prefix("routine:") {
            return TurnOrigin::routine(name.trim());
        }
    }
    TurnOrigin::user()
}

fn envelope_from(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        "user".into()
    } else {
        t.to_string()
    }
}

/// The origin of what `child.from` says to `to`, in the turn `parent` stands
/// for. `work` is that turn's work, when it is another bot's.
///
/// The answer goes to the bot that asked, which goes on with its work when it
/// comes. A tell to the very bot whose work it is reports to it: that bot goes
/// on as with a reply, and what it says then goes back to nobody here, or two
/// bots reporting to each other would never stop.
pub fn told_origin(parent: Option<&TurnOrigin>, work: Option<TurnOrigin>, child: TurnOrigin, to: &str) -> TurnOrigin {
    if child.routine.is_some() || child.from == "user" || child.from.is_empty() {
        return child;
    }
    match parent.filter(|p| waiting_asker(p, &child.from).as_deref() == Some(to)) {
        Some(asked) => asked.answered_by(&child.from),
        None => TurnOrigin::asked_by(&child.from, work),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Postback {
    pub agent: Option<String>,
}

/// Where the speaker's sealed assistant text should be copied.
pub fn postback_targets(origin: &TurnOrigin, speaker: &str) -> Postback {
    let agent = origin
        .reply_agent
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != speaker && *s != "user")
        .map(str::to_string);
    Postback { agent }
}

/// The bot to wake with the speaker's reply: the one that ran `crew tell`, or
/// whose work the turn goes on with. A reply only copied to a chat waits for
/// that chat's next prompt instead.
pub fn waiting_asker(origin: &TurnOrigin, speaker: &str) -> Option<String> {
    postback_targets(origin, speaker)
        .agent
        .filter(|asker| *asker == origin.from || origin.goes_on)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `from` tells `to` in the turn `parent` stands for.
    fn tell(parent: &TurnOrigin, from: &str, to: &str) -> TurnOrigin {
        let work = waiting_asker(parent, from).map(|_| parent.clone());
        told_origin(Some(parent), work, TurnOrigin { from: from.into(), ..TurnOrigin::default() }, to)
    }

    #[test]
    fn the_answer_goes_to_the_bot_that_asked_and_then_up() {
        let told = tell(&TurnOrigin::user(), "beta", "gamma");
        assert_eq!(waiting_asker(&told, "gamma").as_deref(), Some("beta"));
        assert_eq!(told.answered_by("gamma"), TurnOrigin { from: "gamma".into(), ..TurnOrigin::default() });
        assert_eq!(waiting_asker(&TurnOrigin::reply_to("alpha"), "beta"), None);

        // user -> alpha -> beta -> gamma
        let beta = tell(&TurnOrigin::user(), "alpha", "beta");
        let gamma = tell(&beta, "beta", "gamma");
        assert_eq!(gamma.askers(), ["beta", "alpha"]);
        let beta_goes_on = gamma.answered_by("gamma");
        assert_eq!(waiting_asker(&beta_goes_on, "beta").as_deref(), Some("alpha"));
        assert_eq!(beta_goes_on.askers(), ["alpha"]);
        let alpha_goes_on = beta_goes_on.answered_by("beta");
        assert_eq!(waiting_asker(&alpha_goes_on, "alpha"), None, "alpha answers the user");
        // It asks once more on the way: the answer still finds its way up.
        assert_eq!(tell(&beta_goes_on, "beta", "delta").askers(), ["beta", "alpha"]);
    }

    /// A tell back to the bot whose work it is, is the answer.
    #[test]
    fn a_tell_to_the_bot_that_asked_reports_to_it() {
        let beta = tell(&TurnOrigin::user(), "alpha", "beta");
        let gamma = tell(&beta, "beta", "gamma");
        let report = tell(&gamma, "gamma", "beta");
        assert_eq!(report, gamma.answered_by("gamma"));
        assert_eq!(waiting_asker(&report, "beta").as_deref(), Some("alpha"));
        let done = tell(&report, "beta", "alpha");
        assert_eq!(waiting_asker(&done, "alpha"), None);
    }

    /// Bots that ask round in a circle: the chain stays short enough to save.
    #[test]
    fn a_chain_of_askers_has_an_end() {
        let ring = ["alpha", "beta", "gamma"];
        let mut turn = TurnOrigin::user();
        for i in 0..400 {
            turn = tell(&turn, ring[i % 3], ring[(i + 1) % 3]);
        }
        assert_eq!(turn.askers().len(), MAX_CHAIN);
        let saved = serde_json::to_string(&turn).unwrap();
        assert_eq!(serde_json::from_str::<TurnOrigin>(&saved).unwrap(), turn);
    }

    #[test]
    fn origin_from_envelope_markers() {
        let o = origin_from_envelope("[crew from:alpha]\nping");
        assert_eq!(
            o,
            TurnOrigin {
                from: "alpha".into(),
                ..TurnOrigin::default()
            }
        );
        let o = origin_from_envelope("[crew routine:brief]\nstandup");
        assert_eq!(o.routine.as_deref(), Some("brief"));
        let o = origin_from_envelope("[crew from:user]\n[crew handoff from:beta]\nok\nhello");
        assert_eq!(o.from, "user");
        assert!(o.reply_agent.is_none());
        let o = origin_from_envelope("[crew handoff from:beta]\nok\nplease continue");
        assert_eq!(o, TurnOrigin::user());
        let o = origin_from_envelope("[crew progress from:beta]\nworking\nplease continue");
        assert_eq!(o, TurnOrigin::user(), "a progress report is not a tell");
    }

    #[test]
    fn only_a_bot_asks_for_a_reply() {
        let bot = told_origin(None, None, origin_from_envelope("[crew from:alpha]\nplease review"), "beta");
        assert_eq!(bot.reply_agent.as_deref(), Some("alpha"));
        let user = told_origin(None, None, origin_from_envelope("[crew from:user]\nhello"), "beta");
        assert!(user.reply_agent.is_none());
    }

    #[test]
    fn postback_skips_speaker_and_user() {
        let mention = TurnOrigin::reply_to("alpha");
        assert_eq!(
            postback_targets(&mention, "beta"),
            Postback {
                agent: Some("alpha".into()),
            }
        );
        assert_eq!(postback_targets(&mention, "alpha"), Postback { agent: None });
        assert_eq!(
            postback_targets(&TurnOrigin::user(), "alpha"),
            Postback::default()
        );
        assert_eq!(
            postback_targets(&TurnOrigin::routine("brief"), "alpha"),
            Postback::default()
        );
    }
}
