//! The bot info sheet's 보관함: the links and files a bot's chat brought up,
//! one entry per address, at the first time it came up.
//!
//! The daemon keeps them as an index per bot, so opening the sheet reads the
//! index and not the whole chat. A row is read for what it brings up when it
//! is saved (`note`, from the chat writer); a chat that has no index yet is
//! read once, the first time its sheet is asked for (`ensure_built`). The
//! index is a file, `archive-index/<bot>.json` in the Crew home, and goes
//! with the chat when it is reset or the bot is removed (`forget`).
//!
//! What a row brings up (`found_in`) is one rule, kept here; the window used
//! to apply the same rule itself to every row of every chat it opened.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::paths;
use crate::protocol::{ChatMessage, MessageKind, Role};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Section {
    Links,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Pr,
    Issue,
    Release,
    Doc,
    Link,
    Text,
    Code,
    Image,
    File,
}

/// Where a file came from: shown with `crew show`, attached by the user, or
/// named in a reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum From {
    Shown,
    Attached,
    Named,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// One per link (the address) or file (the path); also the pin key.
    pub key: String,
    pub section: Section,
    pub kind: Kind,
    pub title: String,
    /// Where it is: `owner/repo`, a host, or a folder.
    #[serde(rename = "where")]
    pub place: String,
    /// A GitHub PR's or issue's number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub num: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<From>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The first time it came up, and the line that said it.
    pub ts: u64,
    #[serde(rename = "msgId")]
    pub msg_id: String,
    /// The bot whose chat it came from.
    pub agent: String,
}

const IMAGE: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "heic", "avif"];
const CODE: &[&str] = &[
    "ts", "tsx", "js", "jsx", "rs", "py", "go", "sh", "json", "toml", "yml", "yaml", "css", "html", "sql", "swift",
    "kt", "java", "c", "cpp", "h",
];
const TEXT: &[&str] = &["md", "txt", "csv", "log", "pdf", "docx", "xlsx", "pptx"];

/// A query parameter named like this may hold a credential. Such a link is
/// not kept.
const SECRET_PARAMS: &[&str] = &[
    "token", "key", "secret", "password", "passwd", "pwd", "sig", "signature", "auth", "session", "code",
    "credential", "jwt",
];

fn secret_param(name: &str) -> bool {
    let name = name.to_lowercase();
    SECRET_PARAMS.iter().any(|word| {
        name == *word || name.strip_suffix(word).is_some_and(|rest| rest.ends_with('_') || rest.ends_with('-'))
    })
}

/// A path segment long and random enough to be a credential, not a word.
fn secret_segment(part: &str) -> bool {
    part.chars().count() >= 40
        && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && part.chars().any(|c| c.is_ascii_digit())
        && part.chars().any(|c| c.is_ascii_alphabetic())
}

/// Whether a link could carry a secret: a user name or password in it, a
/// query value named like a token, or a path segment that reads like one.
/// Such links are left out of the archive rather than shown on a sheet.
pub fn looks_secret(url: &Url) -> bool {
    if !url.username().is_empty() || url.password().is_some_and(|p| !p.is_empty()) {
        return true;
    }
    if url.query_pairs().any(|(name, _)| secret_param(&name)) {
        return true;
    }
    url.path().split('/').any(secret_segment)
}

/// Fenced code is commands and logs: its addresses are not what the bot
/// pointed at. An open fence runs to the end.
fn without_fences(text: &str) -> String {
    fn strip(text: &str, mark: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        while let Some(open) = text[at..].find(mark) {
            let open = at + open;
            out.push_str(&text[at..open]);
            out.push(' ');
            let body = open + mark.len();
            at = match text[body..].find(mark) {
                Some(close) => body + close + mark.len(),
                None => text.len(),
            };
        }
        out.push_str(&text[at..]);
        out
    }
    strip(&strip(text, "```"), "~~~")
}

/// `\s` of a JavaScript pattern.
fn is_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// A backslash ends a link too: a reply that wrote `\n` as two characters.
fn url_char(c: char) -> bool {
    !is_space(c) && !matches!(c, '<' | '>' | '(' | ')' | '[' | ']' | '"' | '\'' | '`' | '\\')
}

/// The `http(s)://…` runs in `text`, left to right.
fn urls_in(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(found) = text[at..].find("http") {
        let start = at + found;
        let rest = &text[start + 4..];
        let scheme = if rest.starts_with("://") {
            7
        } else if rest.starts_with("s://") {
            8
        } else {
            at = start + 4;
            continue;
        };
        let body = &text[start + scheme..];
        let len: usize = body.chars().take_while(|c| url_char(*c)).map(char::len_utf8).sum();
        if len == 0 {
            at = start + 4;
            continue;
        }
        out.push(&text[start..start + scheme + len]);
        at = start + scheme + len;
    }
    out
}

fn trim_url(raw: &str) -> &str {
    raw.trim_end_matches(|c: char| ".,;:!?)]}>'\"*_".contains(c))
}

/// `decodeURIComponent`: none when an escape is not one.
fn decode_uri_component(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn safe_decode(s: &str) -> String {
    decode_uri_component(s).unwrap_or_else(|| s.to_string())
}

/// What `url.host` is in a browser: the name, and the port when it is not the scheme's own.
fn host_of(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

fn link(key: String, kind: Kind, title: String, place: String, num: Option<String>) -> Item {
    Item {
        url: Some(key.clone()),
        key,
        section: Section::Links,
        kind,
        title,
        place,
        num,
        from: None,
        path: None,
        ts: 0,
        msg_id: String::new(),
        agent: String::new(),
    }
}

/// The entry for a link, or none when it is not one the archive keeps.
pub fn link_item(raw: &str) -> Option<Item> {
    let mut url = Url::parse(trim_url(raw)).ok()?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return None;
    }
    if looks_secret(&url) {
        return None;
    }
    url.set_fragment(None);
    let key = url.as_str().strip_suffix('/').unwrap_or(url.as_str()).to_string();
    let host_full = host_of(&url);
    let host = host_full.strip_prefix("www.").unwrap_or(&host_full).to_string();
    let parts: Vec<String> = url.path().split('/').filter(|p| !p.is_empty()).map(safe_decode).collect();
    if host == "github.com" && parts.len() >= 4 {
        let repo = format!("{}/{}", parts[0], parts[1]);
        let number = parts[3].chars().all(|c| c.is_ascii_digit()) && !parts[3].is_empty();
        if parts[2] == "pull" && number {
            let base = format!("https://github.com/{repo}/pull/{}", parts[3]);
            return Some(link(base, Kind::Pr, format!("{repo} #{}", parts[3]), repo, Some(parts[3].clone())));
        }
        if parts[2] == "issues" && number {
            let base = format!("https://github.com/{repo}/issues/{}", parts[3]);
            return Some(link(base, Kind::Issue, format!("{repo} #{}", parts[3]), repo, Some(parts[3].clone())));
        }
        if parts[2] == "releases" && parts[3] == "tag" && parts.len() > 4 {
            return Some(link(key, Kind::Release, parts[4].clone(), repo, None));
        }
    }
    let at = format!("{host}{}", url.path());
    let is_doc = at.starts_with("doc.")
        || at.starts_with("docs.")
        || at.contains(".doc.")
        || at.contains(".docs.")
        || at.contains("/doc/")
        || at.contains("/docs/");
    let kind = if is_doc { Kind::Doc } else { Kind::Link };
    let (title, place) = match parts.split_last() {
        Some((last, rest)) => {
            let mut all = vec![host.clone()];
            all.extend(rest.iter().cloned());
            (last.clone(), all.join("/"))
        }
        None => (host.clone(), host),
    };
    Some(link(key, kind, title, place, None))
}

/// Where the `:12` or `:12:3` that ends `s` starts. The first colon that
/// leaves only that after it.
fn line_suffix(s: &str) -> Option<usize> {
    for (i, c) in s.char_indices() {
        if c != ':' {
            continue;
        }
        let mut parts = s[i + 1..].splitn(3, ':');
        let first = parts.next()?;
        let digits = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit());
        let ok = match (parts.next(), parts.next()) {
            (None, _) => digits(first),
            (Some(second), None) => digits(first) && digits(second),
            (Some(_), Some(_)) => false,
        };
        if ok {
            return Some(i);
        }
    }
    None
}

/// `path` or `path:12` as `crew show` writes it: the path.
fn file_ref_path(text: &str) -> &str {
    let raw = text.trim();
    match line_suffix(raw) {
        Some(at) if at > 0 => &raw[..at],
        _ => raw,
    }
}

/// `C:\…` or `C:/…`. `C:name` is that drive's current folder, not a path.
fn is_drive_path(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')
}

/// `\\server\share\…`. `\\?\` and `\\.\` name a device, not a share.
fn is_unc_path(path: &str) -> bool {
    let b = path.as_bytes();
    if b.len() < 5 || b[0] != b'\\' || b[1] != b'\\' || b[2] == b'?' || b[2] == b'.' {
        return false;
    }
    let rest = &path[2..];
    let Some(sep) = rest.find(['\\', '/']) else {
        return false;
    };
    sep > 0 && !rest[sep + 1..].is_empty() && !rest[sep + 1..].starts_with(['\\', '/'])
}

fn is_windows_path(path: &str) -> bool {
    is_drive_path(path) || is_unc_path(path)
}

/// Where the file's name starts. A Windows path splits on `\` too. A Mac path
/// does not, so a `\` that is part of a name stays in the name.
fn file_cut(path: &str) -> Option<usize> {
    if is_windows_path(path) { path.rfind(['/', '\\']) } else { path.rfind('/') }
}

fn ext_of(path: &str) -> String {
    let name = match file_cut(path) {
        Some(cut) => &path[cut + 1..],
        None => path,
    };
    match name.rfind('.') {
        Some(dot) if dot > 0 => name[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

/// The entry for a file, or none when it is not one someone would open again.
pub fn file_item(path: &str, from: From) -> Option<Item> {
    let without_line = match line_suffix(path) {
        Some(at) => &path[..at],
        None => path,
    };
    let clean = without_line.trim_end_matches('/');
    let windows = is_windows_path(clean);
    if !clean.starts_with('/') && !clean.starts_with("~/") && !windows {
        return None;
    }
    let ext = ext_of(clean);
    // A folder or a bare command, not a file someone would open again.
    if ext.is_empty() {
        return None;
    }
    let kind = if IMAGE.contains(&ext.as_str()) {
        Kind::Image
    } else if CODE.contains(&ext.as_str()) {
        Kind::Code
    } else if TEXT.contains(&ext.as_str()) {
        Kind::Text
    } else {
        Kind::File
    };
    let cut = file_cut(clean)?;
    // `C:\a.png` lives in `C:\`. `C:` alone is the drive's current folder.
    let place = if windows && is_drive_path(clean) && cut == 2 {
        clean[..=cut].to_string()
    } else if cut == 0 {
        "/".to_string()
    } else {
        clean[..cut].to_string()
    };
    Some(Item {
        key: clean.to_string(),
        section: Section::Files,
        kind,
        title: clean[cut + 1..].to_string(),
        place,
        num: None,
        from: Some(from),
        url: None,
        path: Some(clean.to_string()),
        ts: 0,
        msg_id: String::new(),
        agent: String::new(),
    })
}

/// A local path a link or picture target names, or none: any scheme but
/// `file:` is not a path; `~` is the user's home; a relative path has no
/// folder to be read from here.
fn local_path(src: &str) -> Option<String> {
    let s = src.trim();
    if s.is_empty() || s.starts_with('#') {
        return None;
    }
    let scheme = s.find(':').is_some_and(|i| {
        i > 0
            && s.as_bytes()[0].is_ascii_alphabetic()
            && s[..i].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    });
    let drive = is_drive_path(s);
    // Byte 5 may be inside a character: `get` says no, a slice panics.
    let file_scheme = s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("file:"));
    if scheme && !file_scheme && !drive {
        return None;
    }
    let mut path = s.to_string();
    if let Some(rest) = path.strip_prefix("file://") {
        let rest = rest.get(..9).filter(|h| h.eq_ignore_ascii_case("localhost")).map_or(rest, |_| &rest[9..]);
        path = decode_uri_component(rest).unwrap_or_else(|| rest.to_string());
    }
    if path.starts_with('~') {
        return Some(if path == "~" || path.starts_with("~/") {
            paths::expand_tilde(&path).to_string_lossy().into_owned()
        } else {
            path
        });
    }
    if path.starts_with('/') || drive || is_unc_path(&path) {
        return Some(path);
    }
    None
}

/// The targets of `[text](target)` and `![alt](target)`.
fn md_targets(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'[' {
            i += 1;
            continue;
        }
        match md_target_at(text, i) {
            Some((target, end)) => {
                out.push(target);
                i = end;
            }
            None => i += 1,
        }
    }
    out
}

/// `[…](target "title")` starting at the `[` at `at`: the target, and where the match ends.
fn md_target_at(text: &str, at: usize) -> Option<(String, usize)> {
    let close = at + 1 + text[at + 1..].find(']')?;
    let open = close + 1;
    if text.as_bytes().get(open) != Some(&b'(') {
        return None;
    }
    let body = open + 1;
    let tail = |from: usize| -> Option<usize> {
        // An optional ` "title"`, then the parenthesis.
        let rest = &text[from..];
        if rest.starts_with(')') {
            return Some(from + 1);
        }
        let spaces: usize = rest.chars().take_while(|c| is_space(*c)).map(char::len_utf8).sum();
        let quoted = rest[spaces..].strip_prefix('"')?;
        let end = quoted.find('"')?;
        let after = from + spaces + 1 + end + 1;
        text[after..].starts_with(')').then_some(after + 1)
    };
    let rest = &text[body..];
    if let Some(inner) = rest.strip_prefix('<') {
        let len = inner.find(|c| c == '>' || c == '\n').filter(|i| inner.as_bytes()[*i] == b'>').unwrap_or(0);
        if len > 0 {
            if let Some(end) = tail(body + 1 + len + 1) {
                return Some((inner[..len].to_string(), end));
            }
        }
    }
    let len: usize = rest.chars().take_while(|c| *c != ')' && !is_space(*c)).map(char::len_utf8).sum();
    if len == 0 {
        return None;
    }
    let end = tail(body + len)?;
    Some((rest[..len].to_string(), end))
}

/// `` `code` `` spans on one line.
fn inline_codes(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'`' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < bytes.len() && bytes[j] != b'`' && bytes[j] != b'\n' {
            j += 1;
        }
        if j > i + 1 && j < bytes.len() && bytes[j] == b'`' {
            out.push(&text[i + 1..j]);
            i = j + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// What one message brings up. The same text always gives the same list.
/// `ts` and `msg_id` are the message's; `agent` is left for the index.
pub fn found_in(m: &ChatMessage) -> Vec<Item> {
    #[cfg(test)]
    assert!(!m.text.contains(BREAKS), "a row a test breaks the reading on");
    let mut out = Vec::new();
    if m.kind == Some(MessageKind::File) {
        out.extend(file_item(file_ref_path(&m.text), From::Shown));
    } else {
        let mine = m.role == Role::User || m.from == "user";
        let bot = m.role == Role::Assistant;
        if !mine && !bot {
            return out;
        }
        let text = without_fences(&m.text);
        if bot {
            out.extend(urls_in(&text).into_iter().filter_map(link_item));
        }
        for target in md_targets(&text) {
            let from = if mine { From::Attached } else { From::Named };
            out.extend(local_path(&target).and_then(|path| file_item(&path, from)));
        }
        if bot {
            for word in inline_codes(&text) {
                let word = word.trim();
                if word.chars().any(is_space) {
                    continue;
                }
                out.extend(file_item(file_ref_path(word), From::Named));
            }
        }
    }
    for item in &mut out {
        item.ts = m.ts;
        item.msg_id = m.id.clone();
    }
    out
}

/// A row a test has the reading break on, as a bug in it would.
#[cfg(test)]
const BREAKS: &str = "crew-test-row-that-breaks";

/// A row worth reading for what it brings up, before the work of reading it.
pub fn worth_reading(m: &ChatMessage) -> bool {
    !m.queued
        && (m.kind == Some(MessageKind::File)
            || m.text.contains('/')
            || m.text.contains('~')
            || m.text.contains('\\'))
}

// ---- the index -----------------------------------------------------------

#[derive(Default)]
struct Bot {
    items: Vec<Item>,
    at: HashMap<String, usize>,
    /// Every row of the chat has been read, not only those saved since the index began.
    built: bool,
    dirty: bool,
}

impl Bot {
    fn of(stored: Stored) -> Bot {
        let mut bot = Bot { built: stored.built, ..Bot::default() };
        for item in stored.items {
            bot.add(item);
        }
        bot
    }

    /// Its items lose what `finder` finds. How many places that rewrote.
    fn mask(&mut self, finder: &mut crate::secrets::Finder) -> u64 {
        let masked: Vec<Option<(Item, u64)>> = self.items.iter().map(|item| finder.masked_counted(item)).collect();
        if masked.iter().all(Option::is_none) {
            return 0;
        }
        let places = masked.iter().map(|item| item.as_ref().map(|(_, n)| *n).unwrap_or(0)).sum();
        let items = std::mem::take(&mut self.items);
        self.at.clear();
        for (item, masked) in items.into_iter().zip(masked) {
            self.add(masked.map(|(item, _)| item).unwrap_or(item));
        }
        places
    }

    /// Adds `item`, or when its address is here already, keeps the earlier
    /// time. True when something changed.
    fn add(&mut self, item: Item) -> bool {
        match self.at.get(&item.key) {
            Some(&i) => {
                if item.ts < self.items[i].ts {
                    self.items[i] = item;
                    true
                } else {
                    false
                }
            }
            None => {
                self.at.insert(item.key.clone(), self.items.len());
                self.items.push(item);
                true
            }
        }
    }
}

/// 2 keeps a Windows drive or UNC path. 1 left those out, so it is read again.
/// 3 reads past a target that broke the reading of 2, which left out the rows
/// saved with it. 4 holds rows as the chat's file does.
const INDEX_VERSION: u32 = 4;

#[derive(Serialize, Deserialize)]
struct Stored {
    v: u32,
    built: bool,
    items: Vec<Item>,
}

struct Registry {
    bots: Mutex<HashMap<String, Bot>>,
    wake: Condvar,
}

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| Registry { bots: Mutex::new(HashMap::new()), wake: Condvar::new() })
}

fn lock() -> std::sync::MutexGuard<'static, HashMap<String, Bot>> {
    registry().bots.lock().unwrap_or_else(|e| e.into_inner())
}

fn file_name(agent: &str) -> String {
    let safe: String = agent.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    format!("{safe}.json")
}

fn path_of(agent: &str) -> PathBuf {
    paths::home_dir().join("archive-index").join(file_name(agent))
}

fn read_file(agent: &str) -> Bot {
    let stored: Option<Stored> =
        std::fs::read_to_string(path_of(agent)).ok().and_then(|raw| serde_json::from_str(&raw).ok());
    stored.filter(|s| s.v == INDEX_VERSION).map(Bot::of).unwrap_or_default()
}

fn write_file(agent: &str, bot: &Bot) -> std::io::Result<()> {
    write_to(&path_of(agent), bot)
}

fn write_to(path: &Path, bot: &Bot) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let raw = serde_json::to_vec(&Stored { v: INDEX_VERSION, built: bot.built, items: bot.items.clone() })?;
    paths::write_atomic(path, &raw)
}

fn bot_in<'a>(map: &'a mut HashMap<String, Bot>, agent: &str) -> &'a mut Bot {
    map.entry(agent.to_string()).or_insert_with(|| read_file(agent))
}

/// Writes every index that changed. Held across the writes, so `forget`
/// cannot be undone by one.
fn save_dirty(map: &mut HashMap<String, Bot>) {
    for (agent, bot) in map.iter_mut().filter(|(_, bot)| bot.dirty) {
        if write_file(agent, bot).is_ok() {
            bot.dirty = false;
        }
    }
}

fn start_writer() {
    static WRITER: OnceLock<()> = OnceLock::new();
    WRITER.get_or_init(|| {
        let _ = std::thread::Builder::new().name("crew-archive-index".into()).spawn(|| loop {
            let reg = registry();
            let mut map = reg.bots.lock().unwrap_or_else(|e| e.into_inner());
            while !map.values().any(|bot| bot.dirty) {
                map = reg.wake.wait(map).unwrap_or_else(|e| e.into_inner());
            }
            drop(map);
            // What a turn brings up comes in a burst.
            std::thread::sleep(Duration::from_millis(500));
            save_dirty(&mut lock());
        });
    });
}

fn changed(map: &mut HashMap<String, Bot>, agent: &str) {
    if let Some(bot) = map.get_mut(agent) {
        bot.dirty = true;
    }
    start_writer();
    registry().wake.notify_one();
}

/// What a row of `agent`'s chat brings up, read as the chat's file has it. A
/// row that breaks the reading is left out alone: the sheets of its bot and
/// group, and the thread that saves every chat, read through here.
fn read_row(agent: &str, m: &ChatMessage, finder: &mut crate::secrets::Finder) -> Vec<Item> {
    if !worth_reading(m) {
        return Vec::new();
    }
    let masked = finder.masked(m);
    let m = masked.as_ref().unwrap_or(m);
    let mut found = std::panic::catch_unwind(|| found_in(m)).unwrap_or_else(|_| {
        eprintln!("crew: the archive of {agent} leaves out row {}: reading it broke", m.id);
        Vec::new()
    });
    for item in &mut found {
        item.agent = agent.to_string();
    }
    found
}

/// Rows of `agent`'s chat that were saved: what they bring up joins the index.
pub fn note(agent: &str, rows: &[ChatMessage]) {
    let masks = crate::secrets::masks();
    let mut finder = masks.finder();
    let found: Vec<Item> = rows
        .iter()
        .flat_map(|m| read_row(agent, m, &mut finder))
        .collect();
    if found.is_empty() {
        return;
    }
    let mut map = lock();
    let bot = bot_in(&mut map, agent);
    let mut any = false;
    for item in found {
        any |= bot.add(item);
    }
    if any {
        changed(&mut map, agent);
    }
}

/// `agent`'s chat is read through once, if it has not been, for what it
/// brought up before there was an index. Nothing is read twice: after this the
/// rows come in as they are saved.
pub fn ensure_built(agent: &str) {
    if bot_in(&mut lock(), agent).built {
        return;
    }
    let masks = crate::secrets::masks();
    let mut finder = masks.finder();
    let found = crate::transcript::scan_final_rows(agent, |m| {
        let items = read_row(agent, m, &mut finder);
        (!items.is_empty()).then_some(items)
    });
    let mut map = lock();
    let bot = bot_in(&mut map, agent);
    for item in found.into_iter().flatten() {
        bot.add(item);
    }
    bot.built = true;
    changed(&mut map, agent);
}

/// Rows went from `agent`'s chat (chat retention): the index is read again
/// from those left. A `pinned` entry stays though its row went.
pub fn rebuild(agent: &str, pinned: &HashSet<String>) {
    // Never asked for, and nothing to keep: it is built when it is.
    if !path_of(agent).exists() && !lock().contains_key(agent) {
        return;
    }
    let kept: Vec<Item> = bot_in(&mut lock(), agent)
        .items
        .iter()
        .filter(|item| pinned.contains(&item.key))
        .cloned()
        .collect();
    forget(agent);
    ensure_built(agent);
    let mut map = lock();
    let bot = bot_in(&mut map, agent);
    let mut any = false;
    for item in kept {
        // Said again in a row that stays: that one, which can be shown.
        if !bot.at.contains_key(&item.key) {
            any |= bot.add(item);
        }
    }
    if any {
        changed(&mut map, agent);
    }
}

/// The chat was reset or the bot removed: its index goes too.
pub fn forget(agent: &str) {
    let mut map = lock();
    map.remove(agent);
    let _ = std::fs::remove_file(path_of(agent));
}

/// The indexes lose the values of `gone`, and are saved again before this
/// returns: one said before its value was known has it. Those not in memory
/// first. `(places, files written)`.
pub fn scrub(gone: &crate::secrets::Masks) -> (u64, u64) {
    let mut finder = gone.finder();
    let mut places = 0u64;
    let mut files = 0u64;
    for path in index_files() {
        // One file at a time: the chat writer notes its rows under this lock.
        let map = lock();
        if map.keys().any(|agent| path_of(agent) == path) {
            continue;
        }
        let Some(raw) = std::fs::read_to_string(&path).ok().filter(|raw| finder.in_json(raw)) else { continue };
        // Its items are masked and not the file dropped: read again from the
        // chat, it would lose what is pinned.
        let mut wrote = 0u64;
        let saved = serde_json::from_str::<Stored>(&raw).ok().is_some_and(|stored| {
            let mut bot = Bot::of(stored);
            let n = bot.mask(&mut finder);
            if write_to(&path, &bot).is_ok() {
                wrote = n;
                true
            } else {
                false
            }
        });
        if saved && wrote > 0 {
            places += wrote;
            files += 1;
        } else if !saved {
            let _ = std::fs::remove_file(&path);
        }
    }
    let mut map = lock();
    let mut hit = Vec::new();
    for (agent, bot) in map.iter_mut() {
        let n = bot.mask(&mut finder);
        if n > 0 {
            hit.push((agent.clone(), n));
        }
    }
    for (agent, n) in hit {
        let wrote = map.get(&agent).is_some_and(|bot| write_file(&agent, bot).is_ok());
        if wrote {
            if let Some(bot) = map.get_mut(&agent) {
                bot.dirty = false;
            }
            places += n;
            files += 1;
        } else {
            changed(&mut map, &agent);
        }
    }
    (places, files)
}

fn index_files() -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir(paths::home_dir().join("archive-index")) else { return Vec::new() };
    dir.flatten().map(|file| file.path()).filter(|path| path.extension().is_some_and(|e| e == "json")).collect()
}

/// Index files an older Crew wrote go, whoever's sheet is opened or not: the
/// chat is read again when its sheet is.
pub fn drop_old_files() {
    #[derive(Deserialize)]
    struct Head {
        v: u32,
    }
    for path in index_files() {
        // No index is written meanwhile, so what is read is what goes.
        let _map = lock();
        let v = std::fs::read(&path).ok().and_then(|raw| serde_json::from_slice::<Head>(&raw).ok()).map(|head| head.v);
        if v != Some(INDEX_VERSION) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Saves what has not been saved yet. For the daemon on its way down.
pub fn flush() {
    save_dirty(&mut lock());
}

/// The index out of memory, its file kept: what a restart finds.
#[cfg(test)]
pub fn forget_memory(agent: &str) {
    lock().remove(agent);
}

// ---- the sheet -------------------------------------------------------------

/// Where the next page starts: after the entry with this time and address, in
/// the newest-first order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub ts: u64,
    pub key: String,
}

/// How many entries each tab holds, not counting those taken off the sheet.
/// A search does not change them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub links: usize,
    pub files: usize,
    pub images: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    /// The tab's entries after `after`, newest first, without the pinned ones.
    pub items: Vec<Item>,
    /// The pinned entries of the tab, newest first. On the first page only.
    pub pinned: Vec<Item>,
    pub counts: Counts,
    /// Where the page after this one starts, when there is one.
    pub next: Option<Cursor>,
}

/// Most entries a page holds.
pub const MAX_PAGE: usize = 200;

#[derive(Debug, Clone, Default)]
pub struct Ask {
    pub agent: String,
    /// A lead's sheet holds what its group's bots brought up too.
    pub team: bool,
    /// `links`, `files` or `images`; or `gone`, every file that is no longer
    /// on disk, all at once, for the button that takes them off the sheet.
    pub tab: String,
    pub query: String,
    pub after: Option<Cursor>,
    pub limit: usize,
}

/// What `matches` of the window said of a search: the title, the place, the
/// number and the address hold the words.
fn matches(item: &Item, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let reference = match &item.num {
        Some(num) => format!("{} #{num}", kind_word(item.kind)),
        None => String::new(),
    };
    let all = format!("{} {} {} {}", item.title, item.place, reference, item.url.as_deref().unwrap_or_default());
    all.to_lowercase().contains(&q)
}

fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::Pr => "pr",
        Kind::Issue => "issue",
        Kind::Release => "release",
        Kind::Doc => "doc",
        Kind::Link => "link",
        Kind::Text => "text",
        Kind::Code => "code",
        Kind::Image => "image",
        Kind::File => "file",
    }
}

/// The bots whose chats a lead's sheet gathers with its own: the others in
/// the group it leads, in the group's order.
fn mates(agent: &str) -> Vec<String> {
    let Ok(groups) = crate::groups::load() else {
        return Vec::new();
    };
    let me = format!("agent:{agent}");
    let held = crate::transcript::held_keys();
    groups
        .iter()
        .find(|g| g.lead.as_deref() == Some(agent) && g.items.contains(&me))
        .map(|g| {
            crate::group_archive::bot_ids(g)
                .into_iter()
                .filter(|id| id != agent && held.contains(id))
                .collect()
        })
        .unwrap_or_default()
}

/// The sheet of `ask.agent`, a page of it.
pub fn items(ask: &Ask) -> Page {
    let mut bots = vec![ask.agent.clone()];
    if ask.team {
        bots.extend(mates(&ask.agent));
    }
    for bot in &bots {
        ensure_built(bot);
    }
    let dropped: HashSet<String> = crate::archive_drops::get(&ask.agent).into_iter().collect();
    let pins: HashSet<String> = crate::pins::get(&ask.agent).into_iter().collect();
    let limit = ask.limit.clamp(1, MAX_PAGE);

    let mut map = lock();
    for bot in &bots {
        bot_in(&mut map, bot);
    }
    // One entry per address across the bots: the first time any of them said it wins.
    let mut merged: HashMap<&str, &Item> = HashMap::new();
    for bot in &bots {
        for item in &map[bot].items {
            match merged.get(item.key.as_str()) {
                Some(had) if had.ts <= item.ts => {}
                _ => {
                    merged.insert(&item.key, item);
                }
            }
        }
    }
    let mut counts = Counts::default();
    let mut shown: Vec<&Item> = Vec::new();
    for item in merged.into_values().filter(|item| !dropped.contains(&item.key)) {
        match item.section {
            Section::Links => counts.links += 1,
            Section::Files => {
                counts.files += 1;
                if item.kind == Kind::Image {
                    counts.images += 1;
                }
            }
        }
        let on_tab = match ask.tab.as_str() {
            "links" => item.section == Section::Links,
            "images" => item.section == Section::Files && item.kind == Kind::Image,
            _ => item.section == Section::Files,
        };
        if on_tab && (ask.tab == "gone" || matches(item, &ask.query)) {
            shown.push(item);
        }
    }
    shown.sort_by(|a, b| b.ts.cmp(&a.ts).then_with(|| a.key.cmp(&b.key)));
    if ask.tab == "gone" {
        // Looked at off the index lock: a disk may be slow.
        let files: Vec<Item> = shown.into_iter().cloned().collect();
        drop(map);
        let gone = |item: &Item| {
            let path = paths::expand_tilde(item.path.as_deref().unwrap_or_default().trim());
            // A file that is there is not gone, and one look says so. The rest
            // are judged as the rows are (a place no file is shown from is not
            // "gone"), and the judgment is remembered for the next open.
            !std::fs::metadata(&path).is_ok_and(|m| m.is_file())
                && crate::web::file_state_remembered(&path) == crate::web::FileState::Missing
        };
        return Page { items: files.into_iter().filter(|item| gone(item)).collect(), counts, ..Page::default() };
    }

    let pinnable = ask.tab != "images";
    let pinned: Vec<Item> = if pinnable && ask.after.is_none() {
        shown.iter().filter(|item| pins.contains(&item.key)).map(|item| (*item).clone()).collect()
    } else {
        Vec::new()
    };
    let rest = shown.iter().filter(|item| !(pinnable && pins.contains(&item.key)));
    let after = |item: &&&Item| match &ask.after {
        None => true,
        Some(cursor) => item.ts < cursor.ts || (item.ts == cursor.ts && item.key > cursor.key),
    };
    let mut page: Vec<&&Item> = rest.filter(|item| after(item)).take(limit + 1).collect();
    let more = page.len() > limit;
    page.truncate(limit);
    let next = if more { page.last().map(|item| Cursor { ts: item.ts, key: item.key.clone() }) } else { None };
    Page { items: page.into_iter().map(|item| (**item).clone()).collect(), pinned, counts, next }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::testing::with_home;
    use crate::protocol::{ChatMessage, MessageKind, Role};

    fn at(id: &str, role: Role, text: &str, ts: u64, kind: Option<MessageKind>) -> ChatMessage {
        ChatMessage {
            id: id.into(),
            role,
            from: if role == Role::User { "user".into() } else { "bot-a".into() },
            text: text.into(),
            ts,
            queued: false,
            peer: None,
            kind,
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

    /// What a chat gathers, the way the index does: one entry per address, the first time.
    fn collect(rows: &[ChatMessage], agent: &str) -> Vec<Item> {
        let mut bot = Bot::default();
        for m in rows.iter().filter(|m| worth_reading(m)) {
            for item in found_in(m) {
                bot.add(Item { agent: agent.into(), ..item });
            }
        }
        bot.items
    }

    fn chat() -> Vec<ChatMessage> {
        vec![
            at("1", Role::User, "이거 봐 줘\n\n![image.png](</Users/me/Library/Application Support/crew/uploads/2026-11-20-image_png.png>)", 10, None),
            at("2", Role::Assistant, "PR을 열었어요: https://github.com/im-ian/crew/pull/377. 문서는 https://v2.tauri.app/security/scope/ 에 있어요.", 20, None),
            at("3", Role::Assistant, "다시 링크: https://github.com/im-ian/crew/pull/377#issuecomment-1 그리고 `/tmp/bo-shots/handle.png` 와 `src/app.ts:12`", 30, None),
            at("4", Role::System, "/Users/me/docs/mobile.md:40", 40, Some(MessageKind::File)),
            at("5", Role::Assistant, "```sh\ncurl https://api.example.com/x?token=abc\n```\n그리고 https://example.com/reset?token=abc123", 50, None),
        ]
    }

    fn find<'a>(items: &'a [Item], key: &str) -> &'a Item {
        items.iter().find(|i| i.key == key).unwrap_or_else(|| panic!("no {key} in {:?}", items.iter().map(|i| &i.key).collect::<Vec<_>>()))
    }

    #[test]
    fn keeps_one_entry_per_address_at_the_first_line_that_said_it() {
        let items = collect(&chat(), "bot-a");
        let pulls: Vec<_> = items.iter().filter(|i| i.key.contains("/pull/377")).collect();
        assert_eq!(pulls.len(), 1);
        let pr = find(&items, "https://github.com/im-ian/crew/pull/377");
        assert_eq!((pr.kind, pr.msg_id.as_str(), pr.ts, pr.place.as_str(), pr.num.as_deref(), pr.agent.as_str()), (Kind::Pr, "2", 20, "im-ian/crew", Some("377"), "bot-a"));
    }

    #[test]
    fn names_a_docs_page_by_its_last_part_under_its_host() {
        let items = collect(&chat(), "bot-a");
        let page = find(&items, "https://v2.tauri.app/security/scope");
        assert_eq!((page.kind, page.title.as_str(), page.place.as_str()), (Kind::Link, "scope", "v2.tauri.app/security"));
        let doc = link_item("https://docs.github.com/en/rest").unwrap();
        assert_eq!((doc.kind, doc.title.as_str()), (Kind::Doc, "rest"));
    }

    #[test]
    fn finds_files_attached_named_and_shown() {
        let items = collect(&chat(), "bot-a");
        let attached = items.iter().find(|i| i.key.ends_with("image_png.png")).unwrap();
        assert_eq!((attached.section, attached.kind, attached.from), (Section::Files, Kind::Image, Some(From::Attached)));
        let named = find(&items, "/tmp/bo-shots/handle.png");
        assert_eq!((named.kind, named.from, named.title.as_str(), named.place.as_str()), (Kind::Image, Some(From::Named), "handle.png", "/tmp/bo-shots"));
        let shown = find(&items, "/Users/me/docs/mobile.md");
        assert_eq!((shown.kind, shown.from, shown.msg_id.as_str()), (Kind::Text, Some(From::Shown), "4"));
    }

    #[test]
    fn leaves_out_relative_paths_code_fences_and_links_that_may_carry_a_secret() {
        let keys: Vec<String> = collect(&chat(), "bot-a").into_iter().map(|i| i.key).collect();
        assert!(!keys.iter().any(|k| k.contains("app.ts")), "{keys:?}");
        assert!(!keys.iter().any(|k| k.contains("token")), "{keys:?}");
    }

    #[test]
    fn does_not_read_a_users_own_words_for_links() {
        assert!(collect(&[at("9", Role::User, "https://example.com/mine", 1, None)], "bot-a").is_empty());
    }

    #[test]
    fn knows_issues_and_releases_on_github() {
        let issue = link_item("https://github.com/im-ian/crew/issues/375").unwrap();
        assert_eq!((issue.kind, issue.title.as_str()), (Kind::Issue, "im-ian/crew #375"));
        let release = link_item("https://github.com/im-ian/crew/releases/tag/v0.13.0").unwrap();
        assert_eq!((release.kind, release.title.as_str()), (Kind::Release, "v0.13.0"));
    }

    #[test]
    fn ends_a_link_at_a_backslash_a_reply_wrote_as_text() {
        let items = collect(&[at("1", Role::Assistant, "PR: https://github.com/a/b/pull/3\\n이슈", 1, None)], "bot-a");
        assert_eq!(items[0].key, "https://github.com/a/b/pull/3");
    }

    #[test]
    fn calls_a_link_with_a_credential_in_it_secret() {
        let secret = |s: &str| looks_secret(&Url::parse(s).unwrap());
        assert!(secret("https://u:p@example.com/"));
        assert!(secret("https://example.com/cb?access_token=1"));
        assert!(secret("https://example.com/cb?Token=1"));
        assert!(secret("https://example.com/s/ghp_aB3dE5fG7hI9jK1lM3nO5pQ7rS9tU1vW3xY5zA7b"));
        assert!(!secret("https://github.com/im-ian/crew/pull/377"));
        // Named like a token only as a whole word at its end.
        assert!(!secret("https://example.com/p?monkey=1&keyboard=2"));
        assert!(link_item("https://example.com/reset?token=abc123").is_none());
    }

    #[test]
    fn keeps_the_address_the_way_a_browser_writes_it() {
        assert_eq!(link_item("https://Example.com").unwrap().key, "https://example.com");
        assert_eq!(link_item("https://example.com:443/a/").unwrap().key, "https://example.com/a");
        assert_eq!(link_item("https://example.com:8443/a").unwrap().place, "example.com:8443");
        assert_eq!(link_item("https://www.example.com/a/b").unwrap().place, "example.com/a");
        assert_eq!(link_item("https://www.example.com/").unwrap().place, "example.com");
        assert_eq!(link_item("https://example.com/a%20b").unwrap().title, "a b");
        assert!(link_item("ftp://example.com/a").is_none());
        // The end of a sentence is not the address.
        assert_eq!(link_item("https://example.com/a).").unwrap().key, "https://example.com/a");
    }

    #[test]
    fn reads_file_paths_as_the_window_did() {
        let f = |p: &str| file_item(p, From::Named);
        assert!(f("src/app.ts").is_none());
        assert!(f("/usr/bin").is_none());
        assert_eq!(f("/tmp/a.png:12:3").unwrap().key, "/tmp/a.png");
        assert_eq!(f("~/x/y.rs:10").unwrap().place, "~/x");
        assert_eq!(f("~/y.rs").unwrap().place, "~");
        assert_eq!(f("/y.rs").unwrap().place, "/");
        assert_eq!(f("/a/b.PNG").unwrap().kind, Kind::Image);
        assert_eq!(f("/a/b.rs").unwrap().kind, Kind::Code);
        assert_eq!(f("/a/b.zip").unwrap().kind, Kind::File);
        assert!(f("/a/.hidden").is_none());
        assert_eq!(file_ref_path(" /a/b.ts:12 "), "/a/b.ts");
        assert_eq!(file_ref_path(":12"), ":12");
        assert_eq!(file_ref_path("/a:b/c.ts"), "/a:b/c.ts");
    }

    #[test]
    fn keeps_windows_drive_and_unc_paths() {
        with_home("archive-win-paths", || {
            let f = |p: &str| file_item(p, From::Named);
            let drive = f(r"C:\work\a.png").unwrap();
            assert_eq!(
                (drive.key.as_str(), drive.title.as_str(), drive.place.as_str(), drive.kind),
                (r"C:\work\a.png", "a.png", r"C:\work", Kind::Image)
            );
            assert_eq!(f(r"C:\a.png").unwrap().place, r"C:\");
            assert_eq!(f("D:/a.png").unwrap().place, "D:/");
            let slash = f("C:/work/a.RS:12").unwrap();
            assert_eq!(
                (slash.key.as_str(), slash.title.as_str(), slash.place.as_str(), slash.kind),
                ("C:/work/a.RS", "a.RS", "C:/work", Kind::Code)
            );
            let unc = f(r"\\server\share\docs\n.md").unwrap();
            assert_eq!(
                (unc.key.as_str(), unc.title.as_str(), unc.place.as_str(), unc.kind),
                (r"\\server\share\docs\n.md", "n.md", r"\\server\share\docs", Kind::Text)
            );
            assert_eq!(f(r"\\서버\공유\메모.md").unwrap().title, "메모.md");
            // Not a file to keep: the drive's current folder, a device, a share with no file.
            assert!(f(r"C:work\a.png").is_none());
            assert!(f(r"\\?\C:\work\a.png").is_none());
            assert!(f(r"\\server").is_none());
            assert!(f(r"\\server\share").is_none());
            // A Mac path is judged as before.
            assert_eq!(f("/tmp/a.png:12:3").unwrap().key, "/tmp/a.png");
            assert_eq!(f("~/x/y.rs:10").unwrap().place, "~/x");
            assert_eq!(f("/y.rs").unwrap().place, "/");
            assert!(f("src/app.ts").is_none());
            assert!(f("/usr/bin").is_none());

            let found = |text: &str| {
                let row = at("1", Role::Assistant, text, 1, None);
                found_in(&row).into_iter().map(|i| i.key).collect::<Vec<_>>()
            };
            assert_eq!(found(r"see [the doc](C:\work\a.md)"), vec![r"C:\work\a.md"]);
            assert_eq!(found("see [the doc](C:/work/a.md)"), vec!["C:/work/a.md"]);
            assert_eq!(found(r"see [the doc](\\server\share\a.md)"), vec![r"\\server\share\a.md"]);
            assert_eq!(found(r"`C:\work\b.rs:10`"), vec![r"C:\work\b.rs"]);
            assert_eq!(found(r"`\\server\share\b.rs`"), vec![r"\\server\share\b.rs"]);
            assert_eq!(found("`/tmp/a.png` and `src/app.ts`"), vec!["/tmp/a.png"]);
            let only = at("2", Role::Assistant, r"`D:\shots\a.png`", 2, None);
            assert!(worth_reading(&only));
            assert_eq!(collect(&[only], "bot-win").len(), 1);
            let shown = at("3", Role::System, r"C:\work\notes.md:40", 3, Some(MessageKind::File));
            assert_eq!(found_in(&shown)[0].key, r"C:\work\notes.md");
        });
    }

    #[test]
    fn a_windows_path_in_an_old_index_is_read_again() {
        with_home("archive-win-old", || {
            let agent = "bot-win-old";
            forget(agent);
            crate::transcript::push_file(agent, r"C:\work\shown.md:3");
            crate::transcript::flush();
            forget(agent);
            crate::transcript::forget_for_test(agent);
            crate::transcript::restore_agent(agent);
            std::fs::create_dir_all(path_of(agent).parent().unwrap()).unwrap();
            std::fs::write(path_of(agent), r#"{"v":1,"built":true,"items":[]}"#).unwrap();
            forget_memory(agent);
            assert!(keys_of(agent).is_empty(), "an index from before Windows paths is not kept");
            ensure_built(agent);
            assert_eq!(keys_of(agent), vec![r"C:\work\shown.md"]);
            forget(agent);
            crate::transcript::drop_agent(agent);
        });
    }

    #[test]
    fn reads_targets_of_links_and_pictures() {
        let found = |text: &str| {
            let row = at("1", Role::Assistant, text, 1, None);
            found_in(&row).into_iter().map(|i| (i.key, i.from)).collect::<Vec<_>>()
        };
        assert_eq!(found("see [the doc](/tmp/a.md) now"), vec![("/tmp/a.md".into(), Some(From::Named))]);
        assert_eq!(found("![shot](/tmp/s.png \"a title\")"), vec![("/tmp/s.png".into(), Some(From::Named))]);
        assert_eq!(found("![](file:///tmp/a%20b.png)"), vec![("/tmp/a b.png".into(), Some(From::Named))]);
        assert!(found("[site](https://example.com/a.png)").iter().all(|(k, _)| k == "https://example.com/a.png"));
        assert!(found("[rel](docs/a.md)").is_empty());
        assert!(found("[anchor](#top)").is_empty());
        assert!(found("[open](/tmp/a.md").is_empty());
        // `~` is this user's home. On Windows that is a `C:\` path, and it is kept.
        let home = paths::expand_tilde("~/n.md").to_string_lossy().into_owned();
        assert_eq!(found("[n](~/n.md)"), vec![(home, Some(From::Named))]);
        // Inline code names a file only as one word, and keeps `~/`.
        assert_eq!(found("`~/n.md` and `two words/a.md`"), vec![("~/n.md".into(), Some(From::Named))]);
    }

    #[test]
    fn ignores_what_a_fence_holds_and_an_open_fence_to_the_end() {
        let row = at("1", Role::Assistant, "ok https://a.dev/x\n~~~\nhttps://b.dev/y\n```\nhttps://c.dev/z", 1, None);
        let keys: Vec<_> = found_in(&row).into_iter().map(|i| i.key).collect();
        assert_eq!(keys, vec!["https://a.dev/x"]);
    }

    #[test]
    fn leaves_out_a_row_still_waiting_to_be_sent() {
        let mut row = at("1", Role::User, "![a](/tmp/a.png)", 1, None);
        row.queued = true;
        assert!(collect(&[row.clone()], "bot-a").is_empty());
        row.queued = false;
        assert_eq!(collect(&[row], "bot-a").len(), 1);
    }

    #[test]
    fn keeps_the_earliest_time_for_an_address() {
        let mut bot = Bot::default();
        let make = |ts| Item { ts, ..link_item("https://x.dev/a").unwrap() };
        assert!(bot.add(make(50)));
        assert!(!bot.add(make(60)));
        assert!(bot.add(make(20)));
        assert_eq!(bot.items.len(), 1);
        assert_eq!(bot.items[0].ts, 20);
    }

    #[test]
    fn the_index_is_a_file_and_a_reset_takes_it_away() {
        with_home("archive-index-file", || {
            forget("bot-file");
            note("bot-file", &chat());
            flush();
            forget_memory("bot-file");
            let again = bot_in(&mut lock(), "bot-file").items.len();
            assert!(again >= 4, "{again}");
            forget("bot-file");
            assert!(!path_of("bot-file").exists());
            assert!(bot_in(&mut lock(), "bot-file").items.is_empty());
            forget("bot-file");
        });
    }

    fn ask(agent: &str, tab: &str) -> Ask {
        Ask { agent: agent.into(), tab: tab.into(), limit: 60, ..Default::default() }
    }

    fn seeded(agent: &str, n: u64) {
        forget(agent);
        let rows: Vec<ChatMessage> = (0..n)
            .map(|i| at(&format!("m{i}"), Role::Assistant, &format!("https://x.dev/p/{i} and `/tmp/f{i}.png`"), 1000 + i, None))
            .collect();
        note(agent, &rows);
        bot_in(&mut lock(), agent).built = true;
    }

    #[test]
    fn a_sheet_comes_in_pages_newest_first_with_counts_and_pins() {
        with_home("archive-index-pages", || {
            seeded("bot-pages", 10);
            crate::pins::set("bot-pages", "https://x.dev/p/2", true).unwrap();
            crate::archive_drops::add("bot-pages", &["/tmp/f9.png".into()]).unwrap();

            let mut a = ask("bot-pages", "links");
            a.limit = 4;
            let first = items(&a);
            assert_eq!(first.counts, Counts { links: 10, files: 9, images: 9 });
            assert_eq!(first.pinned.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), vec!["https://x.dev/p/2"]);
            let keys = |page: &Page| page.items.iter().map(|i| i.key.rsplit('/').next().unwrap().to_string()).collect::<Vec<_>>();
            assert_eq!(keys(&first), ["9", "8", "7", "6"]);
            a.after = first.next.clone();
            let second = items(&a);
            assert!(second.pinned.is_empty(), "pins come with the first page only");
            assert_eq!(keys(&second), ["5", "4", "3", "1"]);
            a.after = second.next.clone();
            let last = items(&a);
            assert_eq!(keys(&last), ["0"]);
            assert!(last.next.is_none());

            // A dropped file is off every tab and every count; images are the pictures among the files.
            let files = items(&ask("bot-pages", "files"));
            assert_eq!(files.items.len(), 9);
            assert!(files.items.iter().all(|i| i.key != "/tmp/f9.png"));
            assert_eq!(items(&ask("bot-pages", "images")).items.len(), 9);

            // A search narrows the tab and leaves the counts.
            let mut q = ask("bot-pages", "links");
            q.query = "P/3".into();
            let found = items(&q);
            assert_eq!(keys(&found), ["3"]);
            assert_eq!(found.counts.links, 10);
            forget("bot-pages");
        });
    }

    // Unix paths: the archive keeps no other kind.
    #[cfg(unix)]
    #[test]
    fn the_gone_files_come_all_at_once_whatever_the_search() {
        with_home("archive-index-gone", || {
            forget("bot-gone");
            // Outside the Crew home, whose own files are never looked at.
            let dir = std::env::temp_dir().join(format!("archive-gone-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let here = dir.join("here.png");
            std::fs::write(&here, "x").unwrap();
            let text = format!("![a](<{}>) ![b](<{}>) and https://x.dev/a", here.display(), dir.join("gone.png").display());
            note("bot-gone", &[at("1", Role::Assistant, &text, 1, None)]);
            bot_in(&mut lock(), "bot-gone").built = true;
            let mut a = ask("bot-gone", "gone");
            a.query = "nothing".into();
            a.limit = 1;
            let found = items(&a);
            assert_eq!(found.items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), vec!["gone.png"]);
            assert!(found.next.is_none());
            forget("bot-gone");
            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    #[test]
    fn a_pinned_picture_stays_in_the_picture_grid() {
        with_home("archive-index-images", || {
            seeded("bot-grid", 3);
            crate::pins::set("bot-grid", "/tmp/f1.png", true).unwrap();
            let page = items(&ask("bot-grid", "images"));
            assert!(page.pinned.is_empty());
            assert_eq!(page.items.len(), 3);
            forget("bot-grid");
        });
    }

    fn keys_of(agent: &str) -> Vec<String> {
        let mut keys: Vec<String> = bot_in(&mut lock(), agent).items.iter().map(|i| i.key.clone()).collect();
        keys.sort();
        keys
    }

    #[test]
    fn rows_join_the_index_as_the_chat_saves_them_and_a_reply_being_written_waits_for_its_seal() {
        with_home("archive-index-live", || {
            let agent = "bot-live";
            forget(agent);
            crate::transcript::push_user(agent, "user", "![a](/tmp/a.png) and a line with no address");
            crate::transcript::begin_turn(agent);
            crate::transcript::on_assistant_delta(agent, "PR is https://github.com/a/b/pull/1");
            crate::transcript::flush();
            assert_eq!(keys_of(agent), vec!["/tmp/a.png"], "half a reply is not a link");
            crate::transcript::seal_agent(agent);
            crate::transcript::flush();
            assert_eq!(keys_of(agent), vec!["/tmp/a.png", "https://github.com/a/b/pull/1"]);
            crate::transcript::drop_agent(agent);
            assert!(keys_of(agent).is_empty(), "a bot taken away takes its index");
            assert!(!path_of(agent).exists());
        });
    }

    #[test]
    fn a_chat_with_no_index_is_read_once_even_when_it_is_parked() {
        with_home("archive-index-build", || {
            let agent = "bot-build";
            forget(agent);
            crate::transcript::push_user(agent, "user", "![a](/tmp/a.png)");
            crate::transcript::push_file(agent, "/tmp/shown.md:3");
            crate::transcript::flush();
            // Before there was an index: none of it is known, and the chat is only a file.
            forget(agent);
            crate::transcript::forget_for_test(agent);
            crate::transcript::restore_agent(agent);
            assert!(crate::transcript::is_parked(agent));
            assert!(keys_of(agent).is_empty());
            ensure_built(agent);
            assert_eq!(keys_of(agent), vec!["/tmp/a.png", "/tmp/shown.md"]);
            assert!(bot_in(&mut lock(), agent).built);
            flush();
            forget_memory(agent);
            assert!(bot_in(&mut lock(), agent).built, "built is remembered");
            // A reset starts the index over with the chat.
            let dir = paths::home_dir().join("old-chat");
            crate::transcript::archive_and_clear(agent, &dir).unwrap();
            assert!(keys_of(agent).is_empty());
            assert!(!bot_in(&mut lock(), agent).built);
            forget(agent);
        });
    }

    /// Targets a slice at a byte count would cut inside a character.
    const WIDE: [&str; 9] = [
        "[글](경로/문서.md)",
        "[글](가나.png)",
        "[a](a가나다)",
        "[a](abc가/나.md)",
        "[그림](🙂🙂.png)",
        "[a](ab🙂c/d.png)",
        "![그림](<한글 이름.png>)",
        "[a](file://로컬호스트/가.png)",
        "[a](file:///tmp/%ED%95한)",
    ];

    #[test]
    fn a_target_that_starts_in_hangul_or_an_emoji_is_read_past() {
        for text in WIDE {
            let rows = [at("m1", Role::Assistant, &format!("{text} 그리고 `/tmp/ok.png`"), 1, None)];
            assert!(collect(&rows, "bot").iter().any(|i| i.key == "/tmp/ok.png"), "{text}");
        }
        assert_eq!(local_path("FILE:/tmp/가.png"), None);
        assert_eq!(local_path("file:///tmp/%EA%B0%80.png").as_deref(), Some("/tmp/가.png"));
        assert_eq!(local_path("/문서/가🙂.md").as_deref(), Some("/문서/가🙂.md"));
    }

    /// Every cut in this file, with a wide character on each side of each mark
    /// it looks for.
    #[test]
    fn no_mix_of_marks_and_wide_characters_breaks_the_reading() {
        let marks = [
            "http", "://", "s://", "[", "](", "<", ">", ")", " \"", "\"", "`", "```", "~~~", "~", "/", "\\", "\\\\", ":", ":12", ".",
            "%", "%E", "#", "file:", "file://", "localhost", "C:", " ", "\n", "가", "🙂", "é", "\u{feff}",
        ];
        let kinds = [(Role::Assistant, None), (Role::User, None), (Role::Assistant, Some(MessageKind::File))];
        for a in marks {
            for b in marks {
                for c in marks {
                    for text in [format!("{a}{b}{c}"), format!("[x]({a}{b}{c}.png)"), format!("`/{a}{b}{c}`")] {
                        for (role, kind) in kinds {
                            found_in(&at("m", role, &text, 1, kind));
                        }
                    }
                }
            }
        }
    }

    /// The chat's save hands its rows to the index. It must not take the
    /// save, or the thread that saves every chat, down with it.
    #[test]
    fn a_chat_with_such_a_target_is_saved_and_the_ones_after_it() {
        with_home("archive-index-save", || {
            let (one, two) = ("bot-wide-1", "bot-wide-2");
            for (agent, text) in [(one, WIDE[0]), (two, BREAKS)] {
                forget(agent);
                crate::transcript::begin_turn(agent);
                crate::transcript::on_assistant_delta(agent, &format!("{text} `/tmp/{agent}.md`"));
                crate::transcript::seal_agent(agent);
                // Left to the writer thread, not saved here.
                let saved = || {
                    std::fs::read_to_string(paths::transcript_path(agent)).is_ok_and(|raw| raw.contains(&format!("/tmp/{agent}.md")))
                };
                let end = std::time::Instant::now() + Duration::from_secs(10);
                while !saved() && std::time::Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(20));
                }
                assert!(saved(), "{agent} was not saved");
            }
            crate::transcript::push_file(one, "/tmp/after.md");
            crate::transcript::flush();
            assert_eq!(keys_of(one), vec!["/tmp/after.md", "/tmp/bot-wide-1.md"]);
            for agent in [one, two] {
                crate::transcript::drop_agent(agent);
            }
        });
    }

    /// A row that cannot be read leaves out what it brings up, and nothing
    /// else: not its chat's other rows, nor the sheet of the group it is in.
    #[test]
    fn a_row_that_breaks_the_reading_is_left_out_alone() {
        with_home("archive-index-breaks", || {
            let agent = "bot-breaks";
            forget(agent);
            crate::transcript::push_file(agent, "/tmp/before.md");
            crate::transcript::push_user(agent, "user", &format!("{BREAKS} ![a](/tmp/lost.png)"));
            crate::transcript::push_file(agent, "/tmp/after.png");
            crate::transcript::flush();
            forget(agent);
            let page = items(&ask(agent, "files"));
            assert_eq!((page.counts.files, page.counts.images), (2, 1));
            assert!(bot_in(&mut lock(), agent).built);
            crate::transcript::drop_agent(agent);
        });
    }

    /// An index 0.22.2 left behind: not finished, or finished without the rows
    /// of a save that broke. Opening the sheet reads the chat again, whole.
    #[test]
    fn an_index_a_broken_reading_left_is_made_whole_when_the_sheet_opens() {
        with_home("archive-index-heals", || {
            let agent = "bot-heals";
            for (v, built) in [(2, false), (2, true), (INDEX_VERSION, false)] {
                forget(agent);
                crate::transcript::push_file(agent, "/tmp/first.md");
                crate::transcript::push_user(agent, "user", &format!("{} ![a](/tmp/second.png)", WIDE[0]));
                crate::transcript::flush();
                forget_memory(agent);
                let left = Stored { v, built, items: Vec::new() };
                std::fs::create_dir_all(path_of(agent).parent().unwrap()).unwrap();
                std::fs::write(path_of(agent), serde_json::to_vec(&left).unwrap()).unwrap();
                assert_eq!(items(&ask(agent, "files")).counts.files, 2, "left as v{v}, built {built}");
                flush();
                forget_memory(agent);
                assert!(bot_in(&mut lock(), agent).built);
                assert_eq!(keys_of(agent).len(), 2);
                crate::transcript::drop_agent(agent);
            }
        });
    }

    /// The files an older Crew wrote go at the start, opened or not; one of
    /// this version stays.
    #[test]
    fn index_files_of_an_older_crew_go() {
        with_home("archive-index-old", || {
            let write = |agent: &str, raw: &str| {
                std::fs::create_dir_all(path_of(agent).parent().unwrap()).unwrap();
                std::fs::write(path_of(agent), raw).unwrap();
            };
            write("bot-old", r#"{"v":3,"built":true,"items":[]}"#);
            write("bot-torn", r#"{"v":"#);
            write("bot-new", &format!(r#"{{"v":{INDEX_VERSION},"built":true,"items":[]}}"#));
            drop_old_files();
            assert_eq!(["bot-old", "bot-torn", "bot-new"].map(|a| path_of(a).exists()), [false, false, true]);
        });
    }

    /// How long opening a big chat's sheet takes: `cargo test -p crew --release
    /// archive_open_time -- --ignored --nocapture`. It also writes the rows as
    /// the window used to receive them, to `$ARCHIVE_BENCH_JSON` when set.
    #[test]
    #[ignore]
    fn archive_open_time() {
        with_home("archive-index-bench", || {
            let agent = "bot-bench";
            forget(agent);
            // The named and shown files are there, the attached ones are gone.
            let out = std::env::temp_dir().join(format!("archive-bench-{}", std::process::id()));
            std::fs::create_dir_all(&out).unwrap();
            for i in 0..10_000u64 {
                if i % 5 == 1 {
                    std::fs::write(out.join(format!("{i}.log")), "x").unwrap();
                }
                if i % 5 == 3 {
                    std::fs::write(out.join(format!("notes-{i}.md")), "x").unwrap();
                }
            }
            let dir = out.display();
            let rows: Vec<ChatMessage> = (0..10_000u64)
                .map(|i| match i % 5 {
                    0 => at(&format!("u{i}"), Role::User, &format!("{i}번째 부탁이에요. 이 화면을 고쳐 줘요.\n\n![shot]({dir}/shot-{i}.png)"), 1000 + i, None),
                    1 => at(&format!("a{i}"), Role::Assistant, &format!("고쳤어요. PR: https://github.com/im-ian/crew/pull/{i} 문서는 https://docs.example.com/guide/{i} 에 있어요.\n\n```sh\ncargo test --release\ncurl https://api.example.com/x?token=abc\n```\n`crates/crew/src/a{i}.rs:12` 와 `{dir}/{i}.log` 도 봤어요. 긴 설명이 이어져요. 긴 설명이 이어져요. 긴 설명이 이어져요."), 1000 + i, None),
                    2 => at(&format!("t{i}"), Role::System, "Bash  cargo check --all-targets", 1000 + i, Some(MessageKind::Tool)),
                    3 => at(&format!("f{i}"), Role::System, &format!("{dir}/notes-{i}.md:3"), 1000 + i, Some(MessageKind::File)),
                    _ => at(&format!("x{i}"), Role::Assistant, "네, 알겠어요. 바로 해 볼게요.", 1000 + i, None),
                })
                .collect();
            if let Ok(out) = std::env::var("ARCHIVE_BENCH_JSON") {
                std::fs::write(out, serde_json::to_vec(&rows).unwrap()).unwrap();
            }
            // A chat as a daemon that has just started finds it: a file, parked.
            let path = paths::transcript_path(agent);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let lines: Vec<String> = rows.iter().map(|m| serde_json::to_string(m).unwrap()).collect();
            std::fs::write(&path, lines.join("\n") + "\n").unwrap();
            crate::transcript::restore_agent(agent);

            let t = std::time::Instant::now();
            let sent = serde_json::to_vec(&crate::transcript::messages(agent)).unwrap();
            println!("before: the chat as the window got it: {} KB, {:?} in the daemon", sent.len() / 1024, t.elapsed());

            let t = std::time::Instant::now();
            let first = items(&ask(agent, "links"));
            println!("after, first open (reads the chat once): {:?}, {} links", t.elapsed(), first.counts.links);
            let t = std::time::Instant::now();
            let page = items(&ask(agent, "links"));
            let sent = serde_json::to_vec(&page).unwrap();
            println!("after, every open: {:?}, {} KB to the window", t.elapsed(), sent.len() / 1024);
            let t = std::time::Instant::now();
            let gone = items(&ask(agent, "gone"));
            println!("after, first look for the gone files: {:?}, {} of them", t.elapsed(), gone.items.len());
            let t = std::time::Instant::now();
            let gone = items(&ask(agent, "gone"));
            println!("after, later looks for the gone files: {:?}, {} of them", t.elapsed(), gone.items.len());
            forget(agent);
            let _ = std::fs::remove_dir_all(&out);
        });
    }
}
