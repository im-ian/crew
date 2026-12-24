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
}

impl TurnOrigin {
    pub fn user() -> Self {
        Self {
            from: "user".into(),
            ..Self::default()
        }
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

/// Fold a sender's in-flight origin into a newly parsed envelope origin so a
/// bot-to-bot tell still posts back to the bot who asked.
pub fn inherit_origin(parent: Option<&TurnOrigin>, mut child: TurnOrigin) -> TurnOrigin {
    if child.reply_agent.is_none() {
        if let Some(agent) = parent.and_then(|p| p.reply_agent.clone()) {
            child.reply_agent = Some(agent);
        }
    }
    if child.reply_agent.is_none()
        && child.routine.is_none()
        && child.from != "user"
        && !child.from.is_empty()
    {
        child.reply_agent = Some(child.from.clone());
    }
    child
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

/// The bot to wake with the speaker's reply: one that ran `crew tell` itself
/// and is waiting on the answer. A reply passed on to the chat a chain started
/// in waits for that chat's next prompt instead.
pub fn waiting_asker(origin: &TurnOrigin, speaker: &str) -> Option<String> {
    postback_targets(origin, speaker)
        .agent
        .filter(|asker| *asker == origin.from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot_hop(parent: &TurnOrigin) -> TurnOrigin {
        inherit_origin(
            Some(parent),
            TurnOrigin {
                from: "beta".into(),
                ..TurnOrigin::default()
            },
        )
    }

    #[test]
    fn only_the_bot_that_told_waits_for_the_reply() {
        let told = bot_hop(&TurnOrigin::user());
        assert_eq!(waiting_asker(&told, "gamma").as_deref(), Some("beta"));
        assert_eq!(waiting_asker(&TurnOrigin::reply_to("alpha"), "beta"), None);
        // A reply goes to alpha's chat, but alpha did not run the tell, so it
        // is not woken; beta is not woken either, since the reply is not sent
        // to it.
        let passed = bot_hop(&TurnOrigin::reply_to("alpha"));
        assert_eq!(passed.reply_agent.as_deref(), Some("alpha"));
        assert_eq!(waiting_asker(&passed, "gamma"), None);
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
    fn inherit_sets_reply_agent_for_peer_tell() {
        let child = origin_from_envelope("[crew from:alpha]\nplease review");
        let merged = inherit_origin(None, child);
        assert_eq!(merged.reply_agent.as_deref(), Some("alpha"));
        let user = origin_from_envelope("[crew from:user]\nhello");
        let merged = inherit_origin(None, user);
        assert!(merged.reply_agent.is_none());
        let parent = TurnOrigin::reply_to("alpha");
        let merged = inherit_origin(Some(&parent), origin_from_envelope("[crew from:user]\nhey"));
        assert_eq!(merged.reply_agent.as_deref(), Some("alpha"));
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
