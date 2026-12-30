use crate::protocol::{ChatMessage, MessageKind, PictureQuote, Role};

/// How a transcript row should render. `Hidden` is leaked envelope/echo text
/// that must not look like an assistant error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowClass {
    User,
    Assistant,
    Sent,
    Received,
    Routine,
    Handoff,
    Tool,
    Hidden,
}

pub fn is_crew_marker_line(line: &str) -> bool {
    let t = line.trim();
    if !t.starts_with("[crew ") || !t.ends_with(']') {
        return false;
    }
    let inner = &t["[crew ".len()..t.len() - 1];
    inner == "system"
        || inner.starts_with("from:")
        || inner.starts_with("routine:")
        || inner.starts_with("channel:")
        || inner.starts_with("next:")
}

/// The line a bot may end its reply with to say what the user could send
/// next: `[crew next: <words>]`. It is a marker like the rest, so it never
/// shows in a bubble, a search, a preview, a notification or a handoff; the
/// daemon takes the words off (`next_say`) before the markers are stripped.
/// The last such line wins. None when there is none or it says nothing.
pub fn next_say(text: &str) -> Option<String> {
    next_says(text).pop()
}

/// The words of every such line, in order.
pub fn next_says(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let inner = line.trim().strip_prefix(NEXT_OPEN)?.strip_suffix(']')?;
            let words = inner.trim();
            (!words.is_empty() && words.chars().count() <= 200).then(|| words.to_string())
        })
        .collect()
}

const NEXT_OPEN: &str = "[crew next:";

/// A line still being written, that may turn out to be a marker once the rest
/// of it comes: `[cr`, `[crew next: mer`, or a whole marker no line break has
/// ended. Other words in brackets are the bot's own, and are not one from the
/// first letter that says so.
fn may_become_marker(line: &str) -> bool {
    const OPEN: &str = "[crew ";
    let line = line.trim_start();
    if line.is_empty() || line.len() > 1000 {
        return false;
    }
    let Some(rest) = line.strip_prefix(OPEN) else {
        return OPEN.starts_with(line);
    };
    if "system]".starts_with(rest.trim_end()) || "next:".starts_with(rest) || rest.starts_with("next:") {
        return true;
    }
    ["from:", "routine:", "channel:"].iter().any(|kind| {
        // Past its bracket, more words make it a line of the bot's.
        kind.starts_with(rest) || rest.starts_with(kind) && rest.split_once(']').is_none_or(|(_, after)| after.trim().is_empty())
    })
}

/// What of `text`, a reply still being written, can show, and its last line
/// held back when it may become a marker, with the line break before it.
/// `line_start`: `text` begins a line.
pub fn split_unsettled(text: &str, line_start: bool) -> (&str, &str) {
    let at = text.rfind('\n');
    if (at.is_some() || line_start) && may_become_marker(&text[at.map_or(0, |at| at + 1)..]) {
        text.split_at(at.unwrap_or(0))
    } else {
        (text, "")
    }
}

/// What the held-back end of a reply is, now that nothing more comes on its
/// line: the bot's own words, or none. A marker is none, and so is a next line
/// that was cut off before its end.
pub fn settled(held: &str) -> &str {
    let line = held.trim();
    let cut_off = line.starts_with(NEXT_OPEN) && !line.contains(']');
    if cut_off || is_crew_marker_line(line) { "" } else { held }
}

pub fn strip_crew_markers(s: &str) -> String {
    // Blank lines are content: this runs on every streamed delta, and dropping
    // the newlines a chunk starts with flattens the reply into one line.
    s.split('\n')
        .filter(|line| !is_crew_marker_line(line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What a reader sees of a row's words: what was written, or, for a message
/// forwarded with nothing added, what was forwarded.
pub fn display_text(msg: &ChatMessage) -> String {
    let (words, forwards) = display_parts(msg);
    if !words.is_empty() {
        return words;
    }
    forwards.iter().map(|f| f.text.trim()).collect::<Vec<_>>().join("\n\n")
}

/// The words written on a row, without its quote and forward blocks, and the
/// messages those forward blocks carry.
pub fn display_parts(msg: &ChatMessage) -> (String, Vec<Forward>) {
    let stripped = strip_crew_markers(&msg.text);
    let mut words = Vec::new();
    let mut forwards = Vec::new();
    let body = reply_body_in(&stripped, &mut words, &mut forwards).trim();
    // A picture note's words are for the person too: the channel list quotes
    // this, and a note with no sentence under it would otherwise preview blank.
    let notes: Vec<&str> = words.into_iter().map(str::trim).filter(|s| !s.is_empty()).collect();
    let said = if notes.is_empty() {
        body.to_string()
    } else if body.is_empty() {
        notes.join("\n\n")
    } else {
        format!("{}\n\n{body}", notes.join("\n\n"))
    };
    (said, forwards)
}

/// Longest preview of a bookmarked message, in characters.
const PREVIEW_MAX: usize = 120;

/// An attachment named on a bookmarked message's line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attached {
    pub image: bool,
    pub name: String,
    pub path: String,
}

/// A bookmarked message's line in the list: the start of its words, and its
/// first picture, or else its first file.
pub fn bookmark_preview(msg: &ChatMessage) -> (String, Option<Attached>) {
    let mut words = Vec::new();
    let mut attached: Option<Attached> = None;
    for line in display_text(msg).lines().map(str::trim) {
        match attachment_line(line) {
            Some(found) => {
                if attached.as_ref().is_none_or(|a| found.image && !a.image) {
                    attached = Some(found);
                }
            }
            None => words.extend(line.split_whitespace().map(str::to_string)),
        }
    }
    (clip(&words.join(" ")), attached)
}

/// `text` on one line, as long as a preview may be.
pub fn clip(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut preview: String = text.chars().take(PREVIEW_MAX).collect();
    if preview.len() < text.len() {
        preview.push('…');
    }
    preview
}

/// The picture of `msg` at `path`, wherever on a line it stands: as written
/// there, or the same with its escapes undone, as a rendered page holds it.
/// With it, how far into the message it first stands.
pub fn picture_at(msg: &ChatMessage, path: &str) -> Option<(usize, Attached)> {
    let text = display_text(msg);
    let want = crate::web::percent_decode_path(path);
    text.match_indices("![").find_map(|(at, _)| {
        let (label, rest) = text[at + 2..].split_once("](")?;
        let end = match rest.strip_prefix('<') {
            Some(inner) => inner.find('>')? + 2,
            None => rest.find(|c: char| c == ')' || c.is_whitespace())?,
        };
        // A label over a line break is not one picture.
        if label.contains('\n') {
            return None;
        }
        let tail = rest[end..].split(')').next().unwrap_or("").trim();
        let line = format!("![{label}]({} {tail})", &rest[..end]).replace(" )", ")");
        let found = attachment_line(&line)?;
        let media = tail == "\"video\"" || tail == "\"audio\"";
        (!media && crate::web::percent_decode_path(&found.path) == want).then_some((at, found))
    })
}

/// A whole line that is one picture, clip or file, as the composer and a
/// bot's reply write them.
fn attachment_line(line: &str) -> Option<Attached> {
    if !line.ends_with(')') || line.matches("](").count() != 1 {
        return None;
    }
    let image = line.starts_with("![");
    let (label, target) = line.strip_prefix(if image { "![" } else { "[" })?.split_once("](")?;
    let target = target.strip_suffix(')')?;
    let media = target.ends_with("\"video\"") || target.ends_with("\"audio\"");
    let target = match target.split_once(" \"") {
        Some((path, _)) => path,
        None => target,
    };
    let path = target.strip_prefix('<').and_then(|t| t.strip_suffix('>')).unwrap_or(target);
    let drive = path.as_bytes().get(1) == Some(&b':') && path.as_bytes()[0].is_ascii_alphabetic();
    if !image && !media && !path.starts_with('/') && !drive {
        return None;
    }
    let name = match label.trim() {
        "" => path.rsplit(['/', '\\']).next().unwrap_or(path),
        label => label,
    };
    Some(Attached { image, name: name.to_string(), path: path.to_string() })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyHead {
    pub id: String,
    pub from: String,
    pub snippet: String,
    /// The snippet is the dragged words, marks and line breaks included.
    pub partial: bool,
}

/// Pull a `[crew reply:id from:name]` wrapper off a user message, if present.
pub fn split_reply(text: &str) -> (Option<ReplyHead>, &str) {
    split_reply_in(text, &mut Vec::new(), None)
}

/// One picture a user message quoted, with the region note as it was sent,
/// through the `marked:` line. A quote with no such note is left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotedPicture {
    pub path: String,
    pub note: String,
}

/// Every picture quote in `text` that carries a region note. Partial quotes
/// have none. The note is what `splitRegionNote` reads back, `marked:` included.
/// Quotes are only the blocks wrapped in front (`wrapReplies`). A marker in
/// the person's words, in a region note, or inside another quote is not one.
pub fn quoted_pictures(text: &str) -> Vec<QuotedPicture> {
    let mut pictures = Vec::new();
    let mut words = Vec::new();
    let mut body = text;
    loop {
        let (head, rest) = split_reply_in(body, &mut words, Some(&mut pictures));
        let rest = match head {
            Some(_) => rest,
            None => match split_forward(body) {
                Some((_, rest)) => rest,
                None => break,
            },
        };
        if rest.len() >= body.len() {
            break;
        }
        body = rest;
        words.clear();
    }
    pictures
}

/// The picture quotes a window paints again. A line still waiting, one from
/// another bot's turn, and anything the user did not send are left out. A
/// cancelled line, a deleted chat, and a row past the retention cutoff are
/// already gone from `rows`, so they are not here either. An edit is the
/// text the row has now.
pub fn picture_quotes_of(rows: &[ChatMessage]) -> Vec<PictureQuote> {
    let mut out = Vec::new();
    for row in rows {
        if row.role != Role::User || row.queued || row.peer.is_some() {
            continue;
        }
        for quote in quoted_pictures(&row.text) {
            out.push(PictureQuote {
                id: row.id.clone(),
                path: quote.path,
                ts: row.ts,
                note: quote.note,
            });
        }
    }
    out
}

fn split_reply_in<'a>(
    text: &'a str,
    words: &mut Vec<&'a str>,
    mut pictures: Option<&mut Vec<QuotedPicture>>,
) -> (Option<ReplyHead>, &'a str) {
    let Some(rest) = text.strip_prefix("[crew reply:") else {
        return (None, text);
    };
    let Some(id_end) = rest.find(" from:") else {
        return (None, text);
    };
    let id = &rest[..id_end];
    if id.is_empty() || id.contains(']') || id.contains(char::is_whitespace) {
        return (None, text);
    }
    let after_from = &rest[id_end + " from:".len()..];
    let Some(bracket) = after_from.find("]\n") else {
        return (None, text);
    };
    let from_raw = &after_from[..bracket];
    let partial = from_raw.ends_with(" part");
    let from = if partial { &from_raw[..from_raw.len() - " part".len()] } else { from_raw };
    if from.is_empty() || from.contains(']') {
        return (None, text);
    }
    let after_marker = &after_from[bracket + 2..];
    if partial {
        let Some((snippet, body)) = until_end(after_marker, REPLY_END) else {
            return (None, text);
        };
        return (
            Some(ReplyHead {
                id: id.to_string(),
                from: from.to_string(),
                snippet,
                partial: true,
            }),
            body,
        );
    }
    let Some(split_at) = after_marker.find("\n\n") else {
        return (None, text);
    };
    let mut body = &after_marker[split_at + 2..];
    if from == "picture" {
        if let Some(note) = read_region_note(body) {
            if let Some(out) = pictures.as_mut() {
                let path = after_marker[..split_at].trim();
                if !path.is_empty() {
                    out.push(QuotedPicture {
                        path: path.to_string(),
                        note: body[..note.end].trim_end_matches('\n').to_string(),
                    });
                }
            }
            words.extend(note.words);
            body = note.rest;
        }
    }
    (
        Some(ReplyHead {
            id: id.to_string(),
            from: from.to_string(),
            snippet: after_marker[..split_at].to_string(),
            partial: false,
        }),
        body,
    )
}

struct RegionRead<'a> {
    rest: &'a str,
    words: Vec<&'a str>,
    /// Where the note ends in the body it was read from: just past the marked line.
    end: usize,
}

/// The lines after a picture quote when the user drew boxes (`image WxH`,
/// `N: x= y= w= h=`, an optional fence of words, `marked: path`). The bot
/// reads the whole block. A person sees the words in the fences and whatever
/// they wrote under the block. Anything not exactly that shape stays as typed.
/// Words may hold blank lines and a line that starts with `marked:`, because
/// they sit inside a fence longer than any backtick run in them. N need not
/// start at 1. An old note, with no fences, is the same shape.
fn read_region_note(body: &str) -> Option<RegionRead<'_>> {
    let (first, mut i) = line_at(body, 0)?;
    if !image_line(first) {
        return None;
    }
    let mut words = Vec::new();
    let mut boxes = 0usize;
    loop {
        let (line, next) = line_at(body, i)?;
        if box_line(line) {
            boxes += 1;
            i = next;
            if let Some((peek, after)) = line_at(body, i) {
                if let Some(bar) = fence_line(peek) {
                    let start = after;
                    let mut j = after;
                    let mut end = None;
                    while let Some((inner, n)) = line_at(body, j) {
                        if inner == bar {
                            end = Some(j);
                            j = n;
                            break;
                        }
                        j = n;
                    }
                    let end = end?;
                    let text = body[start..end].strip_suffix('\n').unwrap_or(&body[start..end]);
                    if !text.is_empty() {
                        words.push(text);
                    }
                    i = j;
                }
            }
            continue;
        }
        if boxes > 0 && marked_line(line) {
            let rest = &body[next..];
            let rest = if rest.is_empty() {
                rest
            } else if let Some(after) = rest.strip_prefix('\n') {
                after
            } else {
                return None;
            };
            return Some(RegionRead { rest, words, end: next });
        }
        return None;
    }
}

fn line_at(body: &str, i: usize) -> Option<(&str, usize)> {
    if i >= body.len() {
        return None;
    }
    let rest = body.get(i..)?;
    match rest.find('\n') {
        Some(at) => Some((&rest[..at], i + at + 1)),
        None => Some((rest, body.len())),
    }
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn image_line(line: &str) -> bool {
    line.strip_prefix("image ")
        .is_some_and(|dims| dims.split_once('x').is_some_and(|(w, h)| digits(w) && digits(h)))
}

fn box_line(line: &str) -> bool {
    let mut it = line.split(' ');
    let n = it.next().and_then(|n| n.strip_suffix(':')).is_some_and(digits);
    let mut field = |key: &str, signed: bool| {
        it.next().and_then(|f| f.strip_prefix(key)).is_some_and(|v| {
            digits(v) || (signed && v.strip_prefix('-').is_some_and(digits))
        })
    };
    n && field("x=", true) && field("y=", true) && field("w=", false) && field("h=", false) && it.next().is_none()
}

fn marked_line(line: &str) -> bool {
    line.strip_prefix("marked: ").is_some_and(|p| !p.trim().is_empty())
}

fn fence_line(line: &str) -> Option<&str> {
    if line.len() >= 3 && line.bytes().all(|b| b == b'`') {
        Some(line)
    } else {
        None
    }
}

/// The words written under every quote and forward block `text` opens with: a
/// message can carry several, one block after another.
pub fn reply_body(text: &str) -> &str {
    reply_body_in(text, &mut Vec::new(), &mut Vec::new())
}

fn reply_body_in<'a>(text: &'a str, words: &mut Vec<&'a str>, forwards: &mut Vec<Forward>) -> &'a str {
    let mut body = text;
    loop {
        if let (Some(_), rest) = split_reply_in(body, words, None) {
            body = rest;
        } else if let Some((forward, rest)) = split_forward(body) {
            forwards.push(forward);
            body = rest;
        } else {
            break;
        }
    }
    // The composer marks typed words that open like a block with a backslash,
    // so they are not read as one more (`reply.ts`).
    let bare = body.trim_start_matches('\\');
    if body.len() < text.len() && body.starts_with('\\') && (bare.starts_with("[crew reply:") || bare.starts_with(FORWARD_OPEN)) {
        &body[1..]
    } else {
        body
    }
}

const REPLY_END: &str = "[/crew reply]";
const FORWARD_OPEN: &str = "[crew forward:";
const FORWARD_END: &str = "[/crew forward]";

/// A message the user forwarded from another chat (or the same one), whole:
///
/// ```text
/// [crew forward:<row id> chat:<bot id> from:<bot id or user> at:<ms>]
/// <every line of the message, attachment lines included>
/// [/crew forward]
/// ```
///
/// A line of the message that reads as the end line is written with one more
/// `\` in front (`reply.ts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forward {
    /// The original row's id.
    pub id: String,
    /// The chat that row is in.
    pub chat: String,
    /// Who said it there: a bot id, or `user`.
    pub from: String,
    /// When it was said, in ms.
    pub ts: u64,
    pub text: String,
}

/// The forward block `text` opens with, and what follows it.
fn split_forward(text: &str) -> Option<(Forward, &str)> {
    let (head, after) = text.strip_prefix(FORWARD_OPEN)?.split_once("]\n")?;
    let (id, head) = head.split_once(" chat:")?;
    let (chat, head) = head.split_once(" from:")?;
    let (from, ts) = head.split_once(" at:")?;
    let token = |s: &str| !s.is_empty() && !s.contains(']') && !s.contains(char::is_whitespace);
    if !(token(id) && token(chat) && token(from) && digits(ts)) {
        return None;
    }
    let (words, rest) = until_end(after, FORWARD_END)?;
    let forward = Forward {
        id: id.to_string(),
        chat: chat.to_string(),
        from: from.to_string(),
        ts: ts.parse().ok()?,
        text: words,
    };
    Some((forward, rest))
}

/// Every forward block `text` carries, in order.
pub fn forwards_in(text: &str) -> Vec<Forward> {
    let mut forwards = Vec::new();
    reply_body_in(text, &mut Vec::new(), &mut forwards);
    forwards
}

/// The lines of a block before its `end` line, unescaped, and what follows
/// that line. None for a block that is never closed.
fn until_end<'a>(after: &'a str, end: &str) -> Option<(String, &'a str)> {
    let mut at = 0;
    for line in after.split_inclusive('\n') {
        if line.trim_end_matches('\n') == end {
            let words = unescape_end(after[..at].trim_end_matches('\n'), end);
            return Some((words, &after[at + line.len()..]));
        }
        at += line.len();
    }
    None
}

/// A block escapes a line that would be read as its own end.
fn unescape_end(text: &str, end: &str) -> String {
    text.split('\n')
        .map(|line| {
            let stripped = line.trim_start_matches('\\');
            let slashes = line.len() - stripped.len();
            if slashes > 0 && stripped == end { &line[1..] } else { line }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn leaked_or_echo(msg: &ChatMessage, prev: Option<&ChatMessage>) -> bool {
    let raw = msg.text.trim();
    if raw.is_empty() {
        return true;
    }
    let had_marker = msg.text.lines().any(is_crew_marker_line);
    let stripped = strip_crew_markers(&msg.text);
    let stripped = stripped.trim();
    if stripped.is_empty() {
        return true;
    }
    if !had_marker {
        if let Some(prev) = prev {
            if matches!(prev.role, Role::User | Role::System) && stripped == prev.heard().trim() {
                return true;
            }
        }
        return false;
    }
    if let Some(prev) = prev {
        if matches!(prev.role, Role::User | Role::System) {
            let heard = prev.heard();
            let src = heard.trim();
            if !src.is_empty()
                && stripped
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .all(|line| line == src)
            {
                return true;
            }
        }
    }
    false
}

/// Classify a stored row. `known_agents` distinguishes inbound teammate
/// notes from routine runs when `kind` was not persisted.
pub fn classify_row(
    msg: &ChatMessage,
    prev: Option<&ChatMessage>,
    known_agents: &[&str],
) -> RowClass {
    if let Some(kind) = msg.kind {
        return match kind {
            MessageKind::Sent => RowClass::Sent,
            MessageKind::Received => RowClass::Received,
            MessageKind::Routine => RowClass::Routine,
            MessageKind::Handoff | MessageKind::Progress => RowClass::Handoff,
            // How the turn went, like a tool call: not said to anyone.
            MessageKind::Tool | MessageKind::File => RowClass::Tool,
            // Crew's own line, like any other it writes.
            MessageKind::Compact | MessageKind::Login | MessageKind::LoginDone => RowClass::Received,
        };
    }
    match msg.role {
        Role::User => RowClass::User,
        Role::Assistant => {
            if leaked_or_echo(msg, prev) {
                RowClass::Hidden
            } else {
                RowClass::Assistant
            }
        }
        Role::System => {
            if msg.from.starts_with("to:") {
                RowClass::Sent
            } else if msg.from.starts_with('#') {
                RowClass::Received
            } else if known_agents.iter().any(|id| *id == msg.from) {
                RowClass::Received
            } else {
                RowClass::Routine
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(role: Role, from: &str, text: &str) -> ChatMessage {
        ChatMessage {
            id: "1".into(),
            role,
            from: from.into(),
            text: text.into(),
            ts: 1,
            queued: false,
            peer: None,
            kind: None,
            approval: None,
            choice: None,
            secret: None,
            secret_event: None,
            mention: false,
            answer: false,
            sub: None,
            skills: Default::default(),
        }
    }

    fn kinded(role: Role, from: &str, text: &str, kind: MessageKind) -> ChatMessage {
        let mut m = msg(role, from, text);
        m.kind = Some(kind);
        m
    }

    #[test]
    fn explicit_kinds_win() {
        let agents = ["alpha", "beta"];
        assert_eq!(
            classify_row(
                &kinded(Role::System, "to:beta", "hi", MessageKind::Sent),
                None,
                &agents
            ),
            RowClass::Sent
        );
        assert_eq!(
            classify_row(
                &kinded(Role::System, "beta", "done", MessageKind::Handoff),
                None,
                &agents
            ),
            RowClass::Handoff
        );
        assert_eq!(
            classify_row(
                &kinded(Role::System, "brief", "standup", MessageKind::Routine),
                None,
                &agents
            ),
            RowClass::Routine
        );
        assert_eq!(
            classify_row(
                &kinded(Role::System, "#room", "hi", MessageKind::Received),
                None,
                &agents
            ),
            RowClass::Received
        );
    }

    #[test]
    fn infers_sent_received_routine() {
        let agents = ["alpha", "beta"];
        assert_eq!(
            classify_row(&msg(Role::System, "to:beta", "please look"), None, &agents),
            RowClass::Sent
        );
        assert_eq!(
            classify_row(&msg(Role::System, "#room", "hello"), None, &agents),
            RowClass::Received
        );
        assert_eq!(
            classify_row(&msg(Role::System, "beta", "from teammate"), None, &agents),
            RowClass::Received
        );
        assert_eq!(
            classify_row(
                &msg(Role::System, "morning-brief", "standup"),
                None,
                &agents
            ),
            RowClass::Routine
        );
        assert_eq!(
            classify_row(&msg(Role::User, "user", "hi"), None, &agents),
            RowClass::User
        );
        assert_eq!(
            classify_row(&msg(Role::Assistant, "alpha", "sure"), None, &agents),
            RowClass::Assistant
        );
    }

    #[test]
    fn leaked_envelope_is_hidden() {
        let agents = ["alpha"];
        let prev = msg(Role::User, "user", "안녕?");
        let leak = msg(Role::Assistant, "alpha", "[crew from:user]\n안녕?");
        assert_eq!(classify_row(&leak, Some(&prev), &agents), RowClass::Hidden);
        let markers_only = msg(Role::Assistant, "alpha", "[crew from:user]\n");
        assert_eq!(classify_row(&markers_only, None, &agents), RowClass::Hidden);
        let channel_leak = msg(
            Role::Assistant,
            "alpha",
            "[crew channel:room from:user]\nhello",
        );
        let prev_ch = msg(Role::System, "#room", "hello");
        assert_eq!(
            classify_row(&channel_leak, Some(&prev_ch), &agents),
            RowClass::Hidden
        );
        let real = msg(Role::Assistant, "alpha", "here is the review");
        assert_eq!(
            classify_row(&real, Some(&prev), &agents),
            RowClass::Assistant
        );
    }

    #[test]
    fn display_text_strips_markers() {
        let m = msg(
            Role::Assistant,
            "alpha",
            "[crew from:user]\nkeep this\n[crew system]\nand this",
        );
        assert_eq!(display_text(&m), "keep this\nand this");
        let sent = msg(Role::System, "to:beta", "[crew from:user]\nplease look");
        assert_eq!(display_text(&sent), "please look");
        let reply = msg(
            Role::User,
            "user",
            "[crew reply:1-2 from:alice]\nplease look\n\ngot it",
        );
        assert_eq!(display_text(&reply), "got it");
    }

    #[test]
    fn picture_reply_hides_region_note() {
        let note = "image 2560x1720\n1: x=1284 y=1019 w=860 h=98\nmarked: /Users/a/regions.png";
        let raw = format!("[crew reply:pic-1 from:picture]\n/Users/a/shot.png\n\n{note}\n\n고쳐줘");
        let (head, body) = split_reply(&raw);
        assert_eq!(head.unwrap().from, "picture");
        assert_eq!(body, "고쳐줘");
        // Boxes with no words: nothing is left to show.
        let only = format!("[crew reply:pic-1 from:picture]\n/Users/a/shot.png\n\n{note}");
        assert_eq!(split_reply(&only).1, "");
        // Typed text that only looks a little like it stays.
        let typed = "[crew reply:pic-1 from:picture]\n/a.png\n\nimage 3x4\nmarked: nope";
        assert_eq!(split_reply(typed).1, "image 3x4\nmarked: nope");
        // Only a picture reply carries the note.
        let other = format!("[crew reply:1-2 from:alice]\nhi\n\n{note}");
        assert_eq!(split_reply(&other).1, note);
    }

    #[test]
    fn picture_note_keeps_words_and_drops_the_machine_lines() {
        // A blank line, and a line that starts like the machine's, stay words.
        // The number does not have to be 1. An old note, with no words, still strips.
        let words = "버튼이 작아요.\n\nmarked: 이건 글이에요.\n```\n끝";
        let note = format!(
            "image 400x200\n4: x=10 y=20 w=30 h=40\n````\n{words}\n````\n7: x=-2 y=0 w=3 h=4\nmarked: /tmp/marked.png"
        );
        let raw = format!("[crew reply:pic-1 from:picture]\n/Users/a/shot.png\n\n{note}\n\n전체적으로");
        assert_eq!(split_reply(&raw).1, "전체적으로");
        // The words in a box are not the message, so "멈춰" there does not stop the bot.
        assert_eq!(reply_body(&raw), "전체적으로");
        assert_eq!(display_text(&msg(Role::User, "user", &raw)), format!("{words}\n\n전체적으로"));
        let only = format!("[crew reply:pic-1 from:picture]\n/Users/a/shot.png\n\n{note}");
        assert_eq!(split_reply(&only).1, "");
        assert_eq!(display_text(&msg(Role::User, "user", &only)), words);
        // Typed text that only looks a little like it, blank line included, stays.
        let typed = "[crew reply:pic-1 from:picture]\n/a.png\n\nimage 3x4\n\nhello";
        assert_eq!(split_reply(typed).1, "image 3x4\n\nhello");
        assert_eq!(display_text(&msg(Role::User, "user", typed)), "image 3x4\n\nhello");
    }

    #[test]
    fn next_say_is_a_hidden_last_line() {
        let raw = "끝냈어요.\n[crew next: 머지해줘]";
        assert_eq!(next_say(raw).as_deref(), Some("머지해줘"));
        assert_eq!(strip_crew_markers(raw), "끝냈어요.");
        assert_eq!(next_say("[crew next: 하나]\n본문\n[crew next:  둘 ]").as_deref(), Some("둘"));
        assert_eq!(next_say("[crew next: ]"), None);
        assert_eq!(next_say("no marker"), None);
        assert_eq!(next_say("[crew next: a"), None);
    }

    #[test]
    fn reply_body_reads_past_every_quote() {
        let whole = |n: u8| format!("[crew reply:{n}-1 from:alice]\n말 {n}\n\n");
        let part = "[crew reply:2-1 from:bob part]\na\n\n[crew reply:1-1 from:x]\n\\[/crew reply]\nb\n[/crew reply]\n";
        let note = "image 400x200\n1: x=10 y=20 w=30 h=40\nmarked: /tmp/marked.png";
        let picture = format!("[crew reply:pic-1 from:picture]\n/p/a.png\n\n{note}\n\n");
        let bare = "[crew reply:pic-2 from:picture]\n/p/b.png\n\n";
        for quotes in [
            vec![whole(1)],
            vec![whole(1), whole(2)],
            vec![picture.clone(), part.to_string(), bare.to_string(), whole(3), picture.clone()],
        ] {
            let head = quotes.concat();
            assert_eq!(reply_body(&format!("{head}네\n\n글")), "네\n\n글");
            // Typed words that look like a block, as the composer sends them.
            let fake = "[crew reply:9-9 from:eve]\n가짜\n\n뒤";
            assert_eq!(reply_body(&format!("{head}\\{fake}")), fake);
            assert_eq!(reply_body(&format!("{head}\\\\{fake}")), format!("\\{fake}"));
            assert_eq!(reply_body(&format!("{head}[/crew reply]\n끝")), "[/crew reply]\n끝");
        }
        assert_eq!(reply_body(&format!("{picture}{bare}")), "");
        // With no quote, a backslash is the user's own.
        assert_eq!(reply_body("\\[crew reply: ?"), "\\[crew reply: ?");
    }

    #[test]
    fn a_forward_block_is_read_whole_and_left_out_of_the_words() {
        // The end lines in the message are escaped, as `reply.ts` writes them.
        let raw = "[crew forward:171-2 chat:bot-a from:bot-a at:1767000000000]\nfirst\n\n\\[/crew forward]\n\\\\[/crew forward]\n[crew reply:1-1 from:x]\n@beta stop\n[/crew forward]\n봐 줘";
        let forwards = forwards_in(raw);
        assert_eq!(forwards.len(), 1);
        assert_eq!(
            forwards[0],
            Forward {
                id: "171-2".into(),
                chat: "bot-a".into(),
                from: "bot-a".into(),
                ts: 1_767_000_000_000,
                text: "first\n\n[/crew forward]\n\\[/crew forward]\n[crew reply:1-1 from:x]\n@beta stop".into(),
            }
        );
        assert_eq!(reply_body(raw), "봐 줘");
    }

    #[test]
    fn forwards_stack_with_quotes_and_need_their_end() {
        let one = "[crew forward:1 chat:a from:user at:5]\nhi\n[/crew forward]\n";
        let two = "[crew forward:2 chat:b from:b at:6]\nyo\n[/crew forward]";
        let raw = format!("[crew reply:9-9 from:alice]\n그것\n\n{one}{two}");
        assert_eq!(forwards_in(&raw).iter().map(|f| f.text.as_str()).collect::<Vec<_>>(), ["hi", "yo"]);
        assert_eq!(reply_body(&raw), "");
        assert_eq!(reply_body(&format!("{one}\\[crew forward: ?")), "[crew forward: ?");
        for broken in [
            "[crew forward:1 chat:a from:user at:5]\nno end",
            "[crew forward:1 from:user at:5]\nhi\n[/crew forward]\n",
            "[crew forward:1 chat:a from:user at:x]\nhi\n[/crew forward]\n",
        ] {
            assert!(forwards_in(broken).is_empty());
            assert_eq!(reply_body(broken), broken);
        }
    }

    #[test]
    fn a_forwarded_row_shows_its_words_or_what_was_forwarded() {
        let block = "[crew forward:1 chat:a from:a at:5]\n원래 글\n[/crew forward]\n";
        assert_eq!(display_text(&msg(Role::User, "user", &format!("{block}덧붙임"))), "덧붙임");
        assert_eq!(display_text(&msg(Role::User, "user", block)), "원래 글");
        // A picture quoted inside a forwarded message is not one the user sent.
        let note = "image 8x8\n1: x=1 y=1 w=2 h=2\nmarked: /m";
        let inner = format!("[crew forward:1 chat:a from:a at:5]\n[crew reply:pic from:picture]\n/a.png\n\n{note}\n[/crew forward]\n");
        assert!(quoted_pictures(&inner).is_empty());
    }

    #[test]
    fn split_reply_roundtrip() {
        let raw = "[crew reply:171-2 from:alice]\nplease review the hero\n\ngot it";
        let (head, body) = split_reply(raw);
        assert_eq!(
            head,
            Some(ReplyHead {
                id: "171-2".into(),
                from: "alice".into(),
                snippet: "please review the hero".into(),
                partial: false,
            })
        );
        assert_eq!(body, "got it");
        assert_eq!(split_reply("hello"), (None, "hello"));
        let colon = "[crew reply:2-1 from:to:beta]\nping\n\non it";
        let (head, body) = split_reply(colon);
        assert_eq!(head.unwrap().from, "to:beta");
        assert_eq!(body, "on it");
    }

    #[test]
    fn split_reply_partial_keeps_lines_marks_and_emoji() {
        let raw = "[crew reply:1-2 from:alice part]\nconst a = b_c * #not\n\nline \"one\"\n\\[/crew reply]\n한글 👩‍💻\n[/crew reply]\n봐 줘";
        let (head, body) = split_reply(raw);
        let head = head.expect("partial");
        assert!(head.partial);
        assert_eq!(head.id, "1-2");
        assert_eq!(head.from, "alice");
        assert_eq!(
            head.snippet,
            "const a = b_c * #not\n\nline \"one\"\n[/crew reply]\n한글 👩‍💻"
        );
        assert_eq!(body, "봐 줘");
        let broken = "[crew reply:1-2 from:alice part]\nno end";
        assert!(split_reply(broken).0.is_none());
        assert_eq!(split_reply(broken).1, broken);
    }

    fn quote(path: &str, note: &str, tail: &str) -> String {
        format!("[crew reply:pic from:picture]\n{path}\n\n{note}\n\n{tail}")
    }

    #[test]
    fn quoted_pictures_keep_the_note_through_marked() {
        let words = "버튼이 작아요.\n\nmarked: 이건 글이에요.";
        let note = format!("image 400x200\n4: x=10 y=20 w=30 h=40\n````\n{words}\n````\nmarked: /tmp/marked.png");
        // Two quotes in front, the person's words only after the last one.
        let second = quote(
            "/tmp/b.png",
            "image 8x8\n1: x=0 y=0 w=2 h=2\nmarked: /tmp/b-marked.png",
            "전체적으로",
        );
        let raw = quote("/Users/a/shot.png", &note, &second);
        let found = quoted_pictures(&raw);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].path, "/Users/a/shot.png");
        assert_eq!(found[0].note, note);
        assert!(found[0].note.contains("marked: /tmp/marked.png"));
        assert!(found[0].note.contains("marked: 이건 글이에요."));
        assert_eq!(found[1].path, "/tmp/b.png");
        assert_eq!(reply_body(&raw), "전체적으로");
        // A partial quote, a quote of a person, and a picture with no note are not areas.
        let partial = "[crew reply:1 from:picture part]\n/tmp/a.png\n[/crew reply]\n";
        assert!(quoted_pictures(partial).is_empty());
        assert!(quoted_pictures("[crew reply:1 from:alice]\nhi\n\nimage 8x8\n1: x=0 y=0 w=2 h=2\nmarked: /m").is_empty());
        assert!(quoted_pictures("[crew reply:pic from:picture]\n/tmp/a.png\n\n봐 줘").is_empty());
        // What the bot still hears is the words under the note.
        assert_eq!(split_reply(&quote("/Users/a/shot.png", &note, "전체적으로")).1, "전체적으로");
    }

    #[test]
    fn quoted_pictures_skip_a_marker_that_was_not_sent_as_a_quote() {
        let note = "image 8x8\n1: x=0 y=0 w=2 h=2\nmarked: /tmp/real-marked.png";
        let fake = "[crew reply:pic from:picture]\n/tmp/fake.png\n\nimage 8x8\n1: x=1 y=1 w=2 h=2\nmarked: /tmp/fake-marked.png";
        let only = |text: &str| {
            let found = quoted_pictures(text);
            assert_eq!(found.len(), 1, "{text}");
            assert_eq!(found[0].path, "/tmp/real.png");
        };
        // In the words after the quotes.
        only(&quote("/tmp/real.png", note, &format!("예시예요.\n{fake}")));
        // In the words written on a region. The fence keeps them words.
        let fenced = format!("image 8x8\n1: x=0 y=0 w=2 h=2\n````\n{fake}\n````\nmarked: /tmp/real-marked.png");
        only(&quote("/tmp/real.png", &fenced, "끝"));
        // Inside a quote of something else. A dragged quote keeps its lines.
        let partial = format!("[crew reply:1-2 from:alice part]\n{fake}\n[/crew reply]\n뒤에");
        assert!(quoted_pictures(&partial).is_empty());
        // A message that does not open with a quote.
        assert!(quoted_pictures(&format!("앞에\n{fake}")).is_empty());
    }

    #[test]
    fn picture_quotes_skip_waiting_peers_and_absent_rows() {
        let note = "image 10x10\n1: x=1 y=2 w=3 h=4\nmarked: /tmp/m.png";
        let sent = quote("/tmp/a.png", note, "봐");
        let mut waiting = msg(Role::User, "user", &sent);
        waiting.queued = true;
        waiting.ts = 10;
        let mut peer = msg(Role::User, "user", &quote("/tmp/peer.png", note, "옆"));
        peer.peer = Some("bot-x".into());
        peer.ts = 11;
        let mut kept = msg(Role::User, "user", &sent);
        kept.ts = 12;
        kept.id = "kept".into();
        let edited_note = "image 10x10\n2: x=0 y=0 w=4 h=4\nmarked: /tmp/m2.png";
        let mut edited = msg(Role::User, "user", &quote("/tmp/a.png", edited_note, "고쳤어"));
        edited.ts = 13;
        edited.id = "kept".into();
        let assistant = msg(Role::Assistant, "alpha", &sent);
        let rows = [waiting, peer.clone(), kept, assistant];
        let quotes = picture_quotes_of(&rows);
        assert_eq!(quotes.len(), 1);
        assert_eq!(quotes[0].id, "kept");
        assert_eq!(quotes[0].path, "/tmp/a.png");
        assert_eq!(quotes[0].ts, 12);
        assert!(quotes[0].note.contains("1: x=1"));
        // An edit is the text the row has now, not a second copy of the old one.
        let quotes = picture_quotes_of(&[edited]);
        assert_eq!(quotes.len(), 1);
        assert!(quotes[0].note.contains("2: x=0"));
        // Cancelled, deleted, and past retention: the row is not in the slice.
        assert!(picture_quotes_of(&[]).is_empty());
        assert!(picture_quotes_of(&[peer]).is_empty());
        // Two sends can reuse a number. Both stay; nothing is folded together.
        let mut first = msg(Role::User, "user", &sent);
        first.id = "one".into();
        let mut again = msg(Role::User, "user", &quote("/tmp/a.png", note, "또"));
        again.id = "two".into();
        let both = picture_quotes_of(&[first, again]);
        assert_eq!(both.len(), 2);
        assert_eq!(both[0].id, "one");
        assert_eq!(both[1].id, "two");
        assert!(both.iter().all(|q| q.note.contains("1: x=1")));
    }
}

#[cfg(test)]
mod bookmark_preview_tests {
    use super::*;

    fn preview(text: &str) -> (String, Option<Attached>) {
        let row: ChatMessage = serde_json::from_value(serde_json::json!({
            "id": "1", "role": "user", "from": "user", "text": text, "ts": 1,
        }))
        .unwrap();
        bookmark_preview(&row)
    }

    fn attached(text: &str) -> (bool, String, String) {
        let a = preview(text).1.unwrap();
        (a.image, a.name, a.path)
    }

    #[test]
    fn words_and_the_first_picture_or_file() {
        let (text, a) = preview("[log.txt](/tmp/log.txt)\n![a](/tmp/a.png)\n\n이 화면\n고쳐줘");
        assert_eq!(text, "이 화면 고쳐줘");
        assert_eq!(a.unwrap().path, "/tmp/a.png");
        assert_eq!(attached("![](/tmp/b.png)"), (true, "b.png".into(), "/tmp/b.png".into()));
        assert_eq!(attached("[clip](/tmp/a.mp4 \"video\")"), (false, "clip".into(), "/tmp/a.mp4".into()));
        assert_eq!(attached("[log.txt](</tmp/my log.txt>)").2, "/tmp/my log.txt");
        assert_eq!(attached("[log.txt](<C:\\tmp\\log.txt>)").2, "C:\\tmp\\log.txt");
        assert_eq!(preview("[문서](https://example.com)"), ("[문서](https://example.com)".into(), None));
        assert_eq!(preview(&"가".repeat(200)).0.chars().count(), PREVIEW_MAX + 1);
    }
}
