use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub kind: String,
    pub id: String,
    pub title: String,
    pub snippet: String,
    /// The bot the hit belongs to, so the list can show its face.
    #[serde(default)]
    pub bot: String,
    /// When a message was written. Zero for bots and routines.
    #[serde(default)]
    pub ts: u64,
}

#[derive(Debug, Clone)]
pub struct SearchBot<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub role: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct SearchRoutine<'a> {
    pub agent: &'a str,
    pub id: &'a str,
    pub name: &'a str,
    pub prompt: &'a str,
}

#[derive(Debug, Clone)]
pub struct SearchMessage<'a> {
    pub scope: &'a str,
    pub id: &'a str,
    /// Who wrote it; for a tool card, the tool's name.
    pub from: &'a str,
    pub text: &'a str,
    pub ts: u64,
    /// A tool card, so the UI can drop it while tool cards are hidden.
    pub tool: bool,
}

/// Message hits past this many are dropped, newest kept. Tool cards count
/// apart, so a hidden pile of them does not push messages out.
const MAX_MESSAGES: usize = 100;
/// Characters kept ahead of the match, so the snippet reads in context.
const LEAD: usize = 24;
const SNIPPET: usize = 120;

pub fn search(
    query: &str,
    bots: &[SearchBot<'_>],
    routines: &[SearchRoutine<'_>],
    messages: &[SearchMessage<'_>],
) -> Vec<SearchHit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let name_of = |id: &str| {
        bots.iter()
            .find(|b| b.id == id)
            .map(|b| if b.name.is_empty() { b.id } else { b.name })
    };
    let mut hits = Vec::new();
    for b in bots {
        if matches_q(&q, &[b.id, b.name, b.role.unwrap_or("")]) {
            hits.push(SearchHit {
                kind: "bot".into(),
                id: b.id.to_string(),
                title: name_of(b.id).unwrap_or(b.id).to_string(),
                snippet: b.role.unwrap_or("").to_string(),
                bot: b.id.to_string(),
                ts: 0,
            });
        }
    }
    for r in routines {
        // A routine of a bot that is gone is not on screen anywhere.
        if name_of(r.agent).is_none() {
            continue;
        }
        if matches_q(&q, &[r.id, r.name, r.prompt]) {
            hits.push(SearchHit {
                kind: "routine".into(),
                id: format!("{}:{}", r.agent, r.id),
                title: r.name.to_string(),
                snippet: snippet(r.prompt, &q),
                bot: r.agent.to_string(),
                ts: 0,
            });
        }
    }
    let mut found = Vec::new();
    for m in messages {
        // A removed bot's chat can linger in memory; only chats in the list count.
        let Some(name) = name_of(m.scope) else {
            continue;
        };
        if message_matches(&q, m) {
            found.push(SearchHit {
                kind: if m.tool { "tool" } else { "message" }.into(),
                id: format!("{}:{}", m.scope, m.id),
                title: name.to_string(),
                snippet: snippet(m.text, &q),
                bot: m.scope.to_string(),
                ts: m.ts,
            });
        }
    }
    found.sort_by(|a, b| b.ts.cmp(&a.ts));
    let (mut said, mut tools) = (0, 0);
    found.retain(|h| {
        let n = if h.kind == "tool" {
            &mut tools
        } else {
            &mut said
        };
        *n += 1;
        *n <= MAX_MESSAGES
    });
    hits.extend(found);
    hits
}

/// Split a message hit id `{scope}:{messageId}`.
pub fn parse_message_hit(id: &str) -> Option<(&str, &str)> {
    let (scope, msg) = id.rsplit_once(':')?;
    if scope.is_empty() || msg.is_empty() {
        None
    } else {
        Some((scope, msg))
    }
}

fn matches_q(q: &str, fields: &[&str]) -> bool {
    fields.iter().any(|f| f.to_lowercase().contains(q))
}

/// A message kept for `search`, its own copy of what it looks at.
#[derive(Debug, Clone)]
pub struct FoundMessage {
    scope: String,
    id: String,
    from: String,
    text: String,
    ts: u64,
    tool: bool,
}

impl FoundMessage {
    pub fn as_message(&self) -> SearchMessage<'_> {
        SearchMessage {
            scope: &self.scope,
            id: &self.id,
            from: &self.from,
            text: &self.text,
            ts: self.ts,
            tool: self.tool,
        }
    }
}

/// The messages `search` would show for a query, gathered while every
/// chat's rows go by: of the ones a bot in the list wrote that match, only
/// the newest `MAX_MESSAGES` of each kind, so a broad query holds a few
/// hundred rows instead of a copy of every one that matches. Given to
/// `search` in the order they came, they come out as every match would
/// have: the same hits, in the same order.
pub struct NewestHits<'b> {
    q: String,
    bots: HashSet<&'b str>,
    said: BinaryHeap<Kept>,
    tools: BinaryHeap<Kept>,
    came: u64,
}

/// A message kept, ranked so the heap's top is the first to go: the oldest,
/// and of those as old the one that came last, as `search`'s stable sort
/// puts it last.
struct Kept {
    came: u64,
    m: FoundMessage,
}

impl Kept {
    fn rank(&self) -> (Reverse<u64>, u64) {
        (Reverse(self.m.ts), self.came)
    }
}

impl PartialEq for Kept {
    fn eq(&self, other: &Self) -> bool {
        self.rank() == other.rank()
    }
}

impl Eq for Kept {}

impl PartialOrd for Kept {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Kept {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.rank().cmp(&other.rank())
    }
}

impl<'b> NewestHits<'b> {
    /// For `query` over the chats of `bots`, the ones `search` is given.
    /// The query is made ready once, not again for every row.
    pub fn new(query: &str, bots: &[SearchBot<'b>]) -> Self {
        Self {
            q: query.trim().to_lowercase(),
            bots: bots.iter().map(|b| b.id).collect(),
            said: BinaryHeap::new(),
            tools: BinaryHeap::new(),
            came: 0,
        }
    }

    /// `m`, copied when `search` would show it among what came so far.
    pub fn offer(&mut self, m: &SearchMessage<'_>) {
        // As `search` takes them: a chat of a bot in the list, a match.
        if self.q.is_empty() || !self.bots.contains(m.scope) || !message_matches(&self.q, m) {
            return;
        }
        let came = self.came;
        self.came += 1;
        let kept = if m.tool {
            &mut self.tools
        } else {
            &mut self.said
        };
        if kept.len() >= MAX_MESSAGES {
            // Older than every one kept, or as old and later: dropped.
            if kept
                .peek()
                .is_some_and(|last| (Reverse(m.ts), came) > last.rank())
            {
                return;
            }
            kept.pop();
        }
        let m = FoundMessage {
            scope: m.scope.to_string(),
            id: m.id.to_string(),
            from: m.from.to_string(),
            text: m.text.to_string(),
            ts: m.ts,
            tool: m.tool,
        };
        kept.push(Kept { came, m });
    }

    /// The messages kept, in the order they came.
    pub fn into_kept(self) -> Vec<FoundMessage> {
        let mut kept: Vec<Kept> = self.said.into_iter().chain(self.tools).collect();
        kept.sort_unstable_by_key(|k| k.came);
        kept.into_iter().map(|k| k.m).collect()
    }
}

fn message_matches(q: &str, m: &SearchMessage<'_>) -> bool {
    // A message's sender is a name or "user", which every row would match;
    // a tool card's is the tool, which is worth finding by.
    let from = if m.tool { m.from } else { "" };
    matches_q(q, &[m.text, from])
}

/// One line of the text around the first match, with a little lead-in.
fn snippet(text: &str, q: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = flat.to_lowercase();
    // Lowercasing keeps the character count for all but a few letters, so the
    // match's character index in `lower` is close enough to `flat`'s.
    let at = lower
        .find(q)
        .map(|i| lower[..i].chars().count())
        .unwrap_or(0);
    let start = at.saturating_sub(LEAD);
    let clipped: String = flat.chars().skip(start).take(SNIPPET).collect();
    if start > 0 {
        format!("…{clipped}")
    } else {
        clipped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_bots_routines_and_messages() {
        let bots = [SearchBot {
            id: "alpha",
            name: "Alpha",
            role: Some("reviewer"),
        }];
        let routines = [SearchRoutine {
            agent: "alpha",
            id: "r1",
            name: "브리핑",
            prompt: "weekday standup notes",
        }];
        let messages = [
            SearchMessage {
                scope: "alpha",
                id: "m1",
                from: "user",
                text: "please review the login bug",
                ts: 1,
                tool: false,
            },
            SearchMessage {
                scope: "alpha",
                id: "m2",
                from: "Read",
                text: "{\"file_path\":\"login.rs\"}",
                ts: 2,
                tool: true,
            },
        ];
        let bots_hits = search("review", &bots, &routines, &messages);
        assert!(
            bots_hits.iter().any(|h| h.kind == "bot" && h.id == "alpha"),
            "{bots_hits:?}"
        );
        assert!(
            bots_hits
                .iter()
                .any(|h| h.kind == "message" && h.snippet.contains("login")),
            "{bots_hits:?}"
        );
        let file = search("login.rs", &bots, &routines, &messages);
        assert_eq!(file.len(), 1);
        assert_eq!(file[0].kind, "tool");
        let by_tool = search("read", &bots, &routines, &messages);
        assert_eq!(by_tool.len(), 1, "{by_tool:?}");
        assert_eq!(by_tool[0].kind, "tool");
        // "user" wrote m1, but a sender is not what a search is after.
        assert!(search("user", &bots, &routines, &messages).is_empty());
        let brief = search("브리핑", &bots, &routines, &messages);
        assert_eq!(brief.len(), 1);
        assert_eq!(brief[0].kind, "routine");
        assert!(search("   ", &bots, &routines, &messages).is_empty());
        assert!(search("nope-xyz", &bots, &routines, &messages).is_empty());
    }

    #[test]
    fn a_region_note_is_found_by_the_words_inside_it() {
        let bots = [SearchBot {
            id: "alpha",
            name: "Alpha",
            role: None,
        }];
        let text = "image 10x10\n4: x=0 y=0 w=1 h=1\n```\n버튼이 작아요\n```\nmarked: /tmp/m.png";
        let messages = [SearchMessage {
            scope: "alpha",
            id: "m1",
            from: "user",
            text,
            ts: 1,
            tool: false,
        }];
        let hits = search("작아요", &bots, &[], &messages);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("작아요"), "{hits:?}");
        assert!(search("marked:", &bots, &[], &messages).len() == 1);
    }

    #[test]
    fn skips_chats_of_bots_not_in_the_list() {
        let bots = [SearchBot {
            id: "alpha",
            name: "Alpha",
            role: None,
        }];
        let routines = [SearchRoutine {
            agent: "gone",
            id: "r1",
            name: "daily",
            prompt: "1초 report",
        }];
        let msg = |scope, id, text, ts| SearchMessage {
            scope,
            id,
            from: "user",
            text,
            ts,
            tool: false,
        };
        let messages = [
            msg("gone", "m1", "1초 뒤에 다시", 3),
            msg("alpha", "m2", "older 1초", 1),
            msg("alpha", "m3", "newer 1초", 2),
        ];
        let hits = search("1초", &bots, &routines, &messages);
        let ids: Vec<_> = hits.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, ["alpha:m3", "alpha:m2"], "{hits:?}");
        assert!(hits.iter().all(|h| h.title == "Alpha" && h.bot == "alpha"));
        assert_eq!(hits[0].ts, 2);
    }

    #[test]
    fn tool_cards_do_not_crowd_out_messages() {
        let bots = [SearchBot {
            id: "alpha",
            name: "Alpha",
            role: None,
        }];
        let ids: Vec<String> = (0..MAX_MESSAGES + 5).map(|i| format!("t{i}")).collect();
        let mut messages: Vec<_> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| SearchMessage {
                scope: "alpha",
                id,
                from: "Bash",
                text: "grep needle",
                ts: 100 + i as u64,
                tool: true,
            })
            .collect();
        messages.push(SearchMessage {
            scope: "alpha",
            id: "m1",
            from: "user",
            text: "the needle is here",
            ts: 1,
            tool: false,
        });
        let hits = search("needle", &bots, &[], &messages);
        assert_eq!(
            hits.iter().filter(|h| h.kind == "tool").count(),
            MAX_MESSAGES
        );
        assert!(hits.iter().any(|h| h.id == "alpha:m1"), "{}", hits.len());
    }

    /// Keeping only the newest hits of each kind while the rows go by gives
    /// what keeping every hit gives: the same hits in the same order, over
    /// more than a hundred hits of each kind, many of them as old as one
    /// another within a chat and across chats, a chat of a bot not in the
    /// list with the newest rows of all, and rows that do not match.
    #[test]
    fn the_newest_hits_are_what_every_hit_gives() {
        let bots = [
            SearchBot {
                id: "alpha",
                name: "Alpha",
                role: None,
            },
            SearchBot {
                id: "beta",
                name: "",
                role: None,
            },
        ];
        let scopes = ["alpha", "beta", "gone"];
        let ids: Vec<String> = (0..1200).map(|i| format!("m{i}")).collect();
        let messages: Vec<SearchMessage<'_>> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let scope = scopes[i % 3];
                SearchMessage {
                    scope,
                    id,
                    from: if i % 5 < 2 { "Bash" } else { "user" },
                    text: match i % 7 {
                        0 => "nothing to see",
                        1 => "the Needle\nis here",
                        _ => "a needle",
                    },
                    // Few times, so many hits share one; the bot not in the
                    // list has the newest.
                    ts: if scope == "gone" {
                        1_000 + i as u64
                    } else {
                        (i as u64 * 7919) % 53
                    },
                    tool: i % 5 < 2,
                }
            })
            .collect();
        for query in [" NEEDLE ", "bash", "nothing", "", "nope-xyz"] {
            let every = search(query, &bots, &[], &messages);
            let mut newest = NewestHits::new(query, &bots);
            for m in &messages {
                newest.offer(m);
            }
            let kept = newest.into_kept();
            assert!(
                kept.len() <= 2 * MAX_MESSAGES,
                "{query}: {} kept",
                kept.len()
            );
            let kept: Vec<_> = kept.iter().map(FoundMessage::as_message).collect();
            assert_eq!(search(query, &bots, &[], &kept), every, "{query}");
        }
        let every = search("needle", &bots, &[], &messages);
        for kind in ["message", "tool"] {
            assert_eq!(
                every.iter().filter(|h| h.kind == kind).count(),
                MAX_MESSAGES,
                "{kind}"
            );
        }
        assert!(every.iter().all(|h| h.bot != "gone"));
    }

    #[test]
    fn snippet_leads_in_and_flattens_lines() {
        let text = format!("{}\nthe 1초 limit", "x".repeat(60));
        let got = snippet(&text, "1초");
        assert!(got.starts_with('…'), "{got}");
        assert!(got.contains("x the 1초 limit"), "{got}");
        assert_eq!(snippet("short 1초", "1초"), "short 1초");
    }

    #[test]
    fn message_hit_id_splits_scope_and_message() {
        let id = format!("{}:{}", "alpha", "171000-3");
        let (scope, msg) = parse_message_hit(&id).expect("split");
        assert_eq!(scope, "alpha");
        assert_eq!(msg, "171000-3");
        assert!(parse_message_hit("nocolon").is_none());
        assert!(parse_message_hit(":only").is_none());
    }
}
