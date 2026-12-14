//! Pictures on a `crew ask` card. The daemon keeps its own copy of each under
//! the Crew home's `uploads/asks`, so a card still shows its picture when the
//! bot's file moves or a web page changes, and a phone reaches it through
//! `/api/file`. A file is checked by its bytes, not its name; a picture from
//! the web is fetched once, from a public address only.

use std::fs;
use std::io::Read;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context};

use crate::protocol::{AskQuestion, ChoiceCard, ChoiceImage, ChoiceState};

/// The largest picture a card takes.
pub const MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Pictures on one question (each option takes one more of its own).
pub const MAX_PER_QUESTION: usize = 6;
/// Redirects followed when fetching a picture.
const MAX_REDIRECTS: usize = 3;
/// The whole fetch, redirects and all.
const FETCH_SECS: u64 = 15;

/// What a picture's bytes say it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
    Gif,
    Webp,
    Heic,
    Svg,
}

impl Kind {
    pub fn ext(self) -> &'static str {
        match self {
            Kind::Png => "png",
            Kind::Jpeg => "jpg",
            Kind::Gif => "gif",
            Kind::Webp => "webp",
            Kind::Heic => "heic",
            Kind::Svg => "svg",
        }
    }
}

pub fn is_url(src: &str) -> bool {
    let lower = src.trim_start().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// The folder a card's pictures go in.
pub fn asks_dir() -> PathBuf {
    crate::paths::home_dir().join("uploads").join("asks")
}

/// The kind of picture `bytes` start with, or None for anything else. SVG is
/// text, so it is told by an `<svg` element near the top.
pub fn sniff(bytes: &[u8]) -> Option<Kind> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(Kind::Png);
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(Kind::Jpeg);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(Kind::Gif);
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(Kind::Webp);
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if [b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"mif1", b"msf1"]
            .iter()
            .any(|b| brand == *b)
        {
            return Some(Kind::Heic);
        }
    }
    let head = &bytes[..bytes.len().min(4096)];
    let text = std::str::from_utf8(head)
        .ok()
        .or_else(|| {
            // Cut in the middle of a character at the 4 KB mark.
            let end = (0..4).map(|n| head.len().saturating_sub(n)).find(|&e| std::str::from_utf8(&head[..e]).is_ok())?;
            std::str::from_utf8(&head[..end]).ok()
        })?;
    let text = text.trim_start_matches('\u{feff}').trim_start();
    let starts_xml = text.starts_with("<?xml") || text.starts_with("<!--") || text.starts_with("<!DOCTYPE svg") || text.starts_with("<svg");
    (starts_xml && text.contains("<svg")).then_some(Kind::Svg)
}

/// Width and height in pixels, where the format says it in its header.
pub fn size_of(kind: Kind, b: &[u8]) -> Option<(u32, u32)> {
    let be16 = |i: usize| -> Option<u32> { Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as u32) };
    let le16 = |i: usize| -> Option<u32> { Some(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]) as u32) };
    let be32 = |i: usize| -> Option<u32> { Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?)) };
    let le24 = |i: usize| -> Option<u32> { Some(u32::from_le_bytes([*b.get(i)?, *b.get(i + 1)?, *b.get(i + 2)?, 0])) };
    let got = match kind {
        Kind::Png => (be32(16)?, be32(20)?),
        Kind::Gif => (le16(6)?, le16(8)?),
        Kind::Webp => match b.get(12..16)? {
            b"VP8X" => (le24(24)? + 1, le24(27)? + 1),
            b"VP8L" => {
                let v = u32::from_le_bytes(b.get(21..25)?.try_into().ok()?);
                ((v & 0x3FFF) + 1, ((v >> 14) & 0x3FFF) + 1)
            }
            b"VP8 " => (le16(26)? & 0x3FFF, le16(28)? & 0x3FFF),
            _ => return None,
        },
        Kind::Jpeg => {
            let mut i = 2;
            loop {
                while *b.get(i)? != 0xFF {
                    i += 1;
                }
                while *b.get(i)? == 0xFF {
                    i += 1;
                }
                let marker = *b.get(i)?;
                i += 1;
                if matches!(marker, 0xD8 | 0x01 | 0xD0..=0xD7) {
                    continue;
                }
                let len = be16(i)? as usize;
                // Start of frame, but not the DHT/JPG/DAC markers in that range.
                if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                    break (be16(i + 5)?, be16(i + 3)?);
                }
                i += len;
            }
        }
        Kind::Heic | Kind::Svg => return None,
    };
    (got.0 > 0 && got.1 > 0).then_some(got)
}

/// Whether an address is one a picture may be fetched from: not this Mac,
/// not the local network or the tailnet, nothing reserved.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || a == 0
                // Shared address space: carrier NAT and Tailscale.
                || (a == 100 && (64..128).contains(&b))
                // Benchmarking and the reserved 240/4.
                || (a == 198 && (b == 18 || b == 19))
                // IETF protocol assignments 192.0.0.0/24, 6to4 relay 192.88.99.0/24.
                || (a == 192 && b == 0 && v4.octets()[2] == 0)
                || (a == 192 && b == 88 && v4.octets()[2] == 99)
                || a >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public(IpAddr::V4(v4));
            }
            let seg = v6.segments();
            let first = seg[0];
            // 6to4 2002::/16 carries an IPv4 address: as good as that address.
            if first == 0x2002 {
                let v4 = std::net::Ipv4Addr::new((seg[1] >> 8) as u8, seg[1] as u8, (seg[2] >> 8) as u8, seg[2] as u8);
                return is_public(IpAddr::V4(v4));
            }
            !(v6.is_loopback()
                // IPv4-compatible ::/96, which reaches an IPv4 address.
                || seg[..6].iter().all(|&s| s == 0)
                // NAT64 64:ff9b::/96 and 64:ff9b:1::/48, a way into IPv4.
                || (first == 0x0064 && seg[1] == 0xff9b)
                // Teredo 2001::/32, and the old site local fec0::/10.
                || (first == 0x2001 && seg[1] == 0)
                || (first & 0xffc0) == 0xfec0
                || v6.is_unspecified()
                || v6.is_multicast()
                // Unique local fc00::/7 and link local fe80::/10.
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
                // Documentation 2001:db8::/32.
                || (first == 0x2001 && v6.segments()[1] == 0x0db8))
        }
    }
}

/// `http(s)://host[:port]/…` taken apart: scheme, host, port. No user name in
/// the address, and nothing but http and https.
fn url_parts(url: &str) -> anyhow::Result<(String, String, u16)> {
    let (scheme, rest) = url.split_once("://").context("not a URL")?;
    let scheme = scheme.to_ascii_lowercase();
    let default_port = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        _ => bail!("only http and https"),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        bail!("no host");
    }
    let (host, port) = if let Some(inner) = authority.strip_prefix('[') {
        let (h, after) = inner.split_once(']').context("bad address")?;
        let port = after.strip_prefix(':').map(str::parse).transpose().context("bad port")?;
        (h.to_string(), port.unwrap_or(default_port))
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h.to_string(), p.parse().context("bad port")?)
    } else {
        (authority.to_string(), default_port)
    };
    if host.is_empty() {
        bail!("no host");
    }
    Ok((scheme, host, port))
}

/// The one address `host` is reached at, refused when any address it has is
/// not public, so a name that points inside cannot be used to get there.
fn public_addr(host: &str, port: u16) -> anyhow::Result<SocketAddr> {
    let addrs: Vec<SocketAddr> = (host, port).to_socket_addrs().context("cannot resolve")?.collect();
    let first = *addrs.first().context("cannot resolve")?;
    if addrs.iter().any(|a| !is_public(a.ip())) {
        bail!("not a public address");
    }
    Ok(first)
}

/// Fetch `url` into `out` with the system curl, pinned to the checked
/// address, following at most a few redirects, each checked again.
fn fetch(url: &str, out: &Path) -> anyhow::Result<()> {
    fetch_limited(url, out, MAX_BYTES, FETCH_SECS)
}

/// [`fetch`] with its own size and time limits: a site's icon is small.
pub(crate) fn fetch_limited(url: &str, out: &Path, max_bytes: u64, secs: u64) -> anyhow::Result<()> {
    let started = std::time::Instant::now();
    let mut url = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        let (_, host, port) = url_parts(&url)?;
        let addr = public_addr(&host, port)?;
        let left = Duration::from_secs(secs).saturating_sub(started.elapsed());
        if left.is_zero() {
            bail!("timed out");
        }
        let ip = match addr.ip() {
            IpAddr::V6(v6) => format!("[{v6}]"),
            IpAddr::V4(v4) => v4.to_string(),
        };
        let pinned = format!("{}:{}:{}", host.trim_start_matches('[').trim_end_matches(']'), port, ip);
        // `-q` first: no ~/.curlrc. No environment and no proxy, so the
        // address pinned with --resolve is the one connected to.
        let res = Command::new("/usr/bin/curl")
            .env_clear()
            .arg("-q")
            .args(["--noproxy", "*"])
            .args(["-sS", "--proto", "=http,https", "--max-redirs", "0", "--connect-timeout", "5"])
            .args(["--max-time", &left.as_secs().max(1).to_string()])
            .args(["--max-filesize", &max_bytes.to_string()])
            .args(["--resolve", &pinned])
            .args(["-A", "Crew"])
            .args(["-w", "%{http_code}\n%{redirect_url}"])
            .arg("-o")
            .arg(out)
            .arg("--")
            .arg(&url)
            .output()
            .context("run curl")?;
        let said = String::from_utf8_lossy(&res.stdout);
        let mut lines = said.lines();
        let code: u16 = lines.next().unwrap_or("0").trim().parse().unwrap_or(0);
        let next = lines.next().unwrap_or("").trim().to_string();
        if !res.status.success() {
            let err = String::from_utf8_lossy(&res.stderr);
            if res.status.code() == Some(63) {
                bail!("larger than {} KB", max_bytes / 1024);
            }
            bail!("{}", err.trim().trim_start_matches("curl: "));
        }
        match code {
            200..=299 => return Ok(()),
            300..=399 if !next.is_empty() => url = next,
            _ => bail!("HTTP {code}"),
        }
    }
    bail!("too many redirects")
}

/// Read a picture's bytes and check them: an image of a kind the card shows,
/// no larger than the limit.
fn checked(bytes: Vec<u8>) -> anyhow::Result<(Kind, Vec<u8>)> {
    if bytes.len() as u64 > MAX_BYTES {
        bail!("larger than {} MB", MAX_BYTES / 1024 / 1024);
    }
    let kind = sniff(&bytes).context("not a picture (png, jpg, gif, webp, heic or svg)")?;
    Ok((kind, bytes))
}

fn read_local(path: &Path) -> anyhow::Result<Vec<u8>> {
    let real = crate::web::file_allowed(path).context(
        "not found, or in a hidden folder or outside the Crew home, your home and the temp folders",
    )?;
    let len = fs::metadata(&real)?.len();
    if len > MAX_BYTES {
        bail!("larger than {} MB", MAX_BYTES / 1024 / 1024);
    }
    let mut bytes = Vec::with_capacity(len as usize);
    fs::File::open(&real)?.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn store(dir: &Path, n: usize, kind: Kind, bytes: &[u8]) -> anyhow::Result<ChoiceImage> {
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("{n}.{}", kind.ext()));
    fs::write(&path, bytes)?;
    let size = size_of(kind, bytes);
    Ok(ChoiceImage {
        path: path.to_string_lossy().into_owned(),
        w: size.map(|s| s.0),
        h: size.map(|s| s.1),
        ..ChoiceImage::default()
    })
}

/// A picture for the card. A file that is not there or not a picture is an
/// error for the bot to fix; a page that cannot be fetched becomes a link.
fn take(src: &str, dir: &Path, n: usize) -> anyhow::Result<ChoiceImage> {
    if is_url(src) {
        let url = src.trim().to_string();
        let tmp = dir.join(format!(".{n}.part"));
        let got = fs::create_dir_all(dir)
            .map_err(anyhow::Error::from)
            .and_then(|_| fetch(&url, &tmp))
            .and_then(|_| checked(fs::read(&tmp)?));
        let _ = fs::remove_file(&tmp);
        return Ok(match got.and_then(|(kind, bytes)| store(dir, n, kind, &bytes)) {
            Ok(img) => ChoiceImage { url: Some(url), ..img },
            Err(err) => ChoiceImage {
                url: Some(url),
                error: Some(format!("{err:#}")),
                ..ChoiceImage::default()
            },
        });
    }
    let (kind, bytes) = read_local(Path::new(src))
        .and_then(checked)
        .with_context(|| format!("--image {src}"))?;
    store(dir, n, kind, &bytes)
}

/// The largest file a user attaches to an answer: what the composer takes.
pub const MAX_ANSWER_FILE: u64 = 100 * 1024 * 1024;

/// A file name as a user gave it, made safe to keep: the last part only, no
/// separators or control characters, no marks that turn or hide text (so
/// `invoice\u{202E}fdp.app` cannot read as a PDF), not hidden, not too long.
pub fn safe_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let mut name: String = last
        .chars()
        .filter(|c| !turns_or_hides_text(*c))
        .map(|c| if c.is_control() || matches!(c, ':' | '/' | '\\') { '_' } else { c })
        .collect();
    name = name.trim().trim_start_matches('.').to_string();
    if name.chars().count() > 120 {
        let ext = Path::new(&name).extension().map(|e| e.to_string_lossy().into_owned());
        let keep: String = name.chars().take(100).collect();
        name = match ext {
            Some(e) if e.len() <= 10 => format!("{keep}….{e}"),
            _ => keep,
        };
    }
    if name.is_empty() {
        "file".into()
    } else {
        name
    }
}

/// A mark that draws nothing but turns the text after it around or hides
/// it: the bidi controls, zero-width characters and the byte-order mark.
fn turns_or_hides_text(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}')
}

/// The files a user attached to their answers, one list a question: a file
/// `save_upload` put under `uploads`, or one dropped from Finder, read by the
/// rule `/api/file` serves by. Any kind of file: each is copied beside the
/// card's pictures under a safe name, never executable, so clearing the cache
/// treats them alike. A picture keeps its size for the card. A question with
/// a secret field takes none.
pub fn answer_files(
    card: &ChoiceCard,
    attachments: &[Vec<String>],
    names: &[Vec<String>],
) -> anyhow::Result<Vec<Vec<ChoiceImage>>> {
    if attachments.iter().all(Vec::is_empty) {
        return Ok(Vec::new());
    }
    let dir = new_dir();
    let mut n = 0;
    let res = (|| -> anyhow::Result<Vec<Vec<ChoiceImage>>> {
        let mut out = Vec::new();
        for (qi, paths) in attachments.iter().enumerate() {
            let mut got = Vec::new();
            if !paths.is_empty() {
                let q = card.questions.get(qi).context("a file for a question that is not there")?;
                if q.fields.iter().any(|f| f.secret) {
                    bail!("a question with a secret field takes no files");
                }
                if paths.len() > MAX_PER_QUESTION {
                    bail!("an answer takes at most {MAX_PER_QUESTION} files");
                }
            }
            for (i, p) in paths.iter().enumerate() {
                n += 1;
                let given = names.get(qi).and_then(|row| row.get(i)).map(String::as_str);
                got.push(take_answer_file(p, given, &dir, n).with_context(|| format!("file {p}"))?);
            }
            out.push(got);
        }
        Ok(out)
    })();
    if res.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    res
}

/// The name a user gave a file, from `save_upload`'s `2026-11-30T02-46-46Z-[n-]name`.
fn strip_stamp(name: &str) -> &str {
    let b = name.as_bytes();
    let stamp = b.len() > 21
        && b[..20].iter().enumerate().all(|(i, c)| match i {
            4 | 7 | 13 | 16 => *c == b'-',
            10 => *c == b'T',
            19 => *c == b'Z',
            _ => c.is_ascii_digit(),
        })
        && b[20] == b'-';
    if !stamp {
        return name;
    }
    let rest = &name[21..];
    // A second file of the same name in the same second: `…Z-2-name`.
    match rest.split_once('-') {
        Some((n, tail)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) && !tail.is_empty() => tail,
        _ => rest,
    }
}

fn take_answer_file(p: &str, given: Option<&str>, dir: &Path, n: usize) -> anyhow::Result<ChoiceImage> {
    let real = crate::web::file_allowed(&crate::paths::expand_tilde(p)).context(
        "not found, or in a hidden folder or outside the Crew home, your home and the temp folders",
    )?;
    let size = fs::metadata(&real)?.len();
    if size > MAX_ANSWER_FILE {
        bail!("larger than {} MB", MAX_ANSWER_FILE / 1024 / 1024);
    }
    // The name the user saw; else the file's own, without `save_upload`'s stamp.
    let own = real.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = safe_name(given.filter(|g| !g.trim().is_empty()).unwrap_or_else(|| strip_stamp(&own)));
    fs::create_dir_all(dir)?;
    let to = dir.join(format!("{n}-{name}"));
    let mut head = Vec::with_capacity(4096);
    fs::File::open(&real)?.take(4096).read_to_end(&mut head)?;
    fs::copy(&real, &to)?;
    // Kept to be read, never run, whatever it is.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&to, fs::Permissions::from_mode(0o644))?;
    }
    let kind = sniff(&head);
    let dims = kind.and_then(|k| size_of(k, &head));
    Ok(ChoiceImage {
        path: to.to_string_lossy().into_owned(),
        w: dims.map(|d| d.0),
        h: dims.map(|d| d.1),
        name: Some(name),
        size: Some(size),
        file: kind.is_none(),
        ..ChoiceImage::default()
    })
}

fn new_dir() -> PathBuf {
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    asks_dir().join(format!("{ms}-{}-{n}", std::process::id()))
}

/// Put the pictures `asks` name on `card`, copied into a folder of its own.
/// Nothing is left behind when one of them is refused.
pub fn fill(card: &mut ChoiceCard, asks: &[AskQuestion]) -> anyhow::Result<()> {
    if asks.iter().all(|a| a.images.is_empty()) {
        return Ok(());
    }
    let dir = new_dir();
    let mut n = 0;
    let res = (|| -> anyhow::Result<()> {
        for (q, ask) in card.questions.iter_mut().zip(asks) {
            if ask.images.iter().filter(|i| i.option.is_none()).count() > MAX_PER_QUESTION {
                bail!("a question takes at most {MAX_PER_QUESTION} pictures");
            }
            for img in &ask.images {
                n += 1;
                let got = take(&img.src, &dir, n)?;
                match img.option {
                    None => q.images.push(got),
                    Some(i) => {
                        let opt = q.options.get_mut(i).context("--image for an option that is not there")?;
                        if opt.image.is_some() {
                            bail!("an option takes one picture");
                        }
                        opt.image = Some(got);
                    }
                }
            }
        }
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    res
}

pub use crate::protocol::AskImageCache as CacheStats;

/// The pictures of every card still waiting, in chats in memory and on disk.
fn open_paths() -> std::collections::HashSet<PathBuf> {
    let mut open = std::collections::HashSet::new();
    let mut add = |card: &ChoiceCard| {
        if card.state != ChoiceState::Pending {
            return;
        }
        for q in &card.questions {
            let images = q.images.iter().chain(q.options.iter().filter_map(|o| o.image.as_ref()));
            for img in images.filter(|i| !i.path.is_empty()) {
                open.insert(PathBuf::from(&img.path));
            }
        }
    };
    let mut in_memory = std::collections::HashSet::new();
    for (key, m) in crate::transcript::all_messages() {
        in_memory.insert(key);
        if let Some(card) = &m.choice {
            add(card);
        }
    }
    // A chat put away with its group is only on disk.
    if let Ok(entries) = fs::read_dir(crate::paths::transcripts_dir()) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            if !text.contains("/asks/") {
                continue;
            }
            let key = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if in_memory.contains(&key) {
                continue;
            }
            for line in text.lines() {
                if let Ok(m) = serde_json::from_str::<crate::protocol::ChatMessage>(line) {
                    if let Some(card) = &m.choice {
                        add(card);
                    }
                }
            }
        }
    }
    open
}

pub(crate) fn walk(dir: &Path, out: &mut Vec<(PathBuf, u64, SystemTime)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            walk(&entry.path(), out);
        } else if meta.is_file() {
            out.push((entry.path(), meta.len(), meta.modified().unwrap_or(UNIX_EPOCH)));
        }
    }
}

fn stats_of(files: &[(PathBuf, u64, SystemTime)], open: &std::collections::HashSet<PathBuf>) -> CacheStats {
    let mut s = CacheStats::default();
    for (path, len, _) in files {
        s.bytes += len;
        s.files += 1;
        if open.contains(path) {
            s.open_bytes += len;
            s.open_files += 1;
        }
    }
    s
}

pub fn cache_stats() -> CacheStats {
    let mut files = Vec::new();
    walk(&asks_dir(), &mut files);
    stats_of(&files, &open_paths())
}

/// Remove the pictures of answered and closed cards, or only those older
/// than `older_than_days`. A card still waiting keeps its pictures. An
/// answered card whose picture is gone shows that it was cleared.
pub fn purge(older_than_days: Option<u32>) -> CacheStats {
    purge_in(&asks_dir(), &open_paths(), older_than_days, SystemTime::now())
}

pub(crate) fn purge_in(
    root: &Path,
    open: &std::collections::HashSet<PathBuf>,
    older_than_days: Option<u32>,
    now: SystemTime,
) -> CacheStats {
    let mut files = Vec::new();
    walk(root, &mut files);
    let cutoff = older_than_days.map(|d| now - Duration::from_secs(u64::from(d) * 86_400));
    let (mut removed_files, mut removed_bytes) = (0, 0);
    for (path, len, modified) in &files {
        if open.contains(path) || cutoff.is_some_and(|c| *modified > c) {
            continue;
        }
        if fs::remove_file(path).is_ok() {
            removed_files += 1;
            removed_bytes += len;
        }
    }
    // Card folders left empty go too.
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let _ = fs::remove_dir(entry.path());
        }
    }
    let mut left = Vec::new();
    walk(root, &mut left);
    CacheStats {
        removed_files,
        removed_bytes,
        ..stats_of(&left, open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    const PNG_1X2: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 2,
        8, 6, 0, 0, 0,
    ];

    #[test]
    fn tells_pictures_by_their_bytes() {
        assert_eq!(sniff(PNG_1X2), Some(Kind::Png));
        assert_eq!(size_of(Kind::Png, PNG_1X2), Some((1, 2)));
        assert_eq!(sniff(b"\xFF\xD8\xFF\xE0rest"), Some(Kind::Jpeg));
        let gif = b"GIF89a\x03\x00\x04\x00rest";
        assert_eq!(sniff(gif), Some(Kind::Gif));
        assert_eq!(size_of(Kind::Gif, gif), Some((3, 4)));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8X"), Some(Kind::Webp));
        assert_eq!(sniff(b"\0\0\0\x18ftypheic"), Some(Kind::Heic));
        assert_eq!(sniff(b"\0\0\0\x18ftypavif"), None);
        assert_eq!(sniff(b"<?xml version=\"1.0\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>"), Some(Kind::Svg));
        assert_eq!(sniff("\u{feff}  <svg viewBox=\"0 0 1 1\"></svg>".as_bytes()), Some(Kind::Svg));
        // A name says nothing: a page, a script and a key are not pictures.
        assert_eq!(sniff(b"<!doctype html><html><svg></svg></html>"), None);
        assert_eq!(sniff(b"#!/bin/sh\necho hi"), None);
        assert_eq!(sniff(b"-----BEGIN OPENSSH PRIVATE KEY-----"), None);
    }

    #[test]
    fn reads_a_jpeg_size_past_other_markers() {
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
        // DHT comes before the frame and is skipped.
        j.extend([0xFF, 0xC4, 0x00, 0x03, 0x00]);
        j.extend([0xFF, 0xC0, 0x00, 0x11, 0x08, 0x01, 0x2C, 0x02, 0x58]);
        assert_eq!(size_of(Kind::Jpeg, &j), Some((600, 300)));
    }

    #[test]
    fn fetches_only_from_public_addresses() {
        for ip in ["127.0.0.1", "10.1.2.3", "172.16.0.9", "192.168.1.1", "169.254.169.254", "100.101.1.2", "0.0.0.0", "224.0.0.1", "255.255.255.255", "192.0.0.8", "192.88.99.1"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["::1", "fd7a:115c:a1e0::1", "fe80::1", "::ffff:127.0.0.1", "::ffff:192.168.0.1", "2001:db8::1", "::127.0.0.1", "64:ff9b::a9fe:a9fe", "64:ff9b:1::1", "2001::1", "fec0::1", "2002:7f00:1::1", "2002:c0a8:101::1"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        assert!(is_public(IpAddr::V4(Ipv4Addr::new(93, 184, 215, 14))));
        assert!(is_public(IpAddr::V6(Ipv6Addr::new(0x2606, 0x2800, 0x21f, 0xcb07, 0x6820, 0x80da, 0xaf6b, 0x8b2c))));
        // 6to4 of a public IPv4 address is as public as it.
        assert!(is_public("2002:5db8:d70e::1".parse().unwrap()));
    }

    #[test]
    fn takes_apart_only_http_addresses() {
        assert_eq!(url_parts("https://a.example/x.png").unwrap(), ("https".into(), "a.example".into(), 443));
        assert_eq!(url_parts("http://a.example:8080/x").unwrap(), ("http".into(), "a.example".into(), 8080));
        assert_eq!(url_parts("http://[::1]:9/x").unwrap().1, "::1");
        assert!(url_parts("file:///etc/passwd").is_err());
        assert!(url_parts("ftp://a.example/x").is_err());
        assert!(url_parts("http://user:pw@a.example/").is_err());
        // A name for this Mac is refused before anything is sent.
        assert!(fetch("http://localhost:9/x.png", Path::new("/dev/null")).is_err());
        assert!(fetch("http://127.0.0.1/x.png", Path::new("/dev/null")).is_err());
    }

    #[test]
    fn copies_a_picture_and_refuses_what_is_not_one() {
        let base = std::env::temp_dir().join(format!("crew-askimg-{}", std::process::id()));
        let dir = base.join("card");
        fs::create_dir_all(&base).unwrap();
        let src = base.join("a.png");
        fs::write(&src, PNG_1X2).unwrap();
        let img = take(src.to_str().unwrap(), &dir, 1).unwrap();
        assert!(img.path.ends_with("1.png"));
        assert_eq!((img.w, img.h), (Some(1), Some(2)));
        assert_eq!(fs::read(&img.path).unwrap(), PNG_1X2);
        // Named like a picture, but a script.
        let fake = base.join("b.png");
        fs::write(&fake, b"#!/bin/sh\n").unwrap();
        assert!(take(fake.to_str().unwrap(), &dir, 2).is_err());
        assert!(take(base.join("none.png").to_str().unwrap(), &dir, 3).is_err());
        // A page that cannot be fetched is a link, not an error.
        let link = take("http://127.0.0.1/x.png", &dir, 4).unwrap();
        assert_eq!(link.url.as_deref(), Some("http://127.0.0.1/x.png"));
        assert!(link.path.is_empty() && link.error.is_some());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn takes_any_file_for_an_answer_under_a_safe_name_and_never_with_a_secret() {
        crate::paths::testing::with_home("ask-answer-files", || {
            let uploads = crate::paths::home_dir().join("uploads");
            fs::create_dir_all(&uploads).unwrap();
            let shot = uploads.join("2026-11-30T02-46-46Z-a_png");
            fs::write(&shot, PNG_1X2).unwrap();
            let pdf = uploads.join("2026-11-30T02-46-47Z-2-report_pdf");
            fs::write(&pdf, b"%PDF-1.7 rest").unwrap();
            let script = uploads.join("run.sh");
            fs::write(&script, b"#!/bin/sh\necho hi").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            }
            let card = |secret: bool| ChoiceCard {
                id: "c".into(),
                state: ChoiceState::Pending,
                closed_by_bot: None,
                title: None,
                about: None,
                delivery: None,
                held_until: None,
                hold_ms: None,
                answer_row: None,
                snoozed_until: None,
                resurfaced: false,
                handed_to: None,
                handed_note: None,
                answered_by: None,
                declined: None,
                crew_only: false,
                closed_by_user: false,
                close_row: None,
                account: None,
                questions: vec![crate::protocol::ChoiceQuestion {
                    question: "Q".into(),
                    header: None,
                    hint: None,
                    options: Vec::new(),
                    fields: vec![crate::protocol::ChoiceField { id: "f".into(), label: "L".into(), value: String::new(), secret, spec: Default::default() }],
                    multi: false,
                    selected: Vec::new(),
                    other: String::new(),
                    images: Vec::new(),
                    answer_images: Vec::new(),
                    optional: false,
                    when: Vec::new(),
                }],
            };
            let s = |p: &Path| p.to_string_lossy().into_owned();
            let got = answer_files(
                &card(false),
                &[vec![s(&shot), s(&pdf), s(&script)]],
                &[vec!["사진.png".into(), "../../보고서.pdf".into()]],
            )
            .unwrap();
            let [img, doc, sh] = &got[0][..] else { panic!("three files") };
            // A picture keeps its size; a name the user gave is kept, made safe.
            assert!(!img.file && img.path.ends_with("1-사진.png") && (img.w, img.h) == (Some(1), Some(2)));
            assert!(doc.file && doc.path.ends_with("2-보고서.pdf") && doc.size == Some(13));
            assert_eq!(doc.name.as_deref(), Some("보고서.pdf"));
            // No name given: the file's own. Kept, never runnable.
            assert!(sh.file && sh.path.ends_with("3-run.sh"));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(fs::metadata(&sh.path).unwrap().permissions().mode() & 0o777, 0o644);
            }
            assert!(answer_files(&card(true), &[vec![s(&pdf)]], &[]).is_err(), "a secret field takes none");
            let hidden = crate::paths::home_dir().join(".secret/a.pdf");
            fs::create_dir_all(hidden.parent().unwrap()).unwrap();
            fs::write(&hidden, b"%PDF").unwrap();
            assert!(answer_files(&card(false), &[vec![s(&hidden)]], &[]).is_err());
            assert!(answer_files(&card(false), &[vec![]], &[]).unwrap().is_empty());
        });
    }

    #[test]
    fn makes_a_given_name_safe_to_keep() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\x\\a b.pdf"), "a b.pdf");
        assert_eq!(safe_name(".bashrc"), "bashrc");
        assert_eq!(safe_name("a\u{0}\nb.txt"), "a__b.txt");
        assert_eq!(safe_name("invoice\u{202E}fdp.app"), "invoicefdp.app");
        assert_eq!(safe_name("a\u{200B}b\u{2066}c\u{FEFF}.txt"), "abc.txt");
        assert_eq!(safe_name(""), "file");
        assert!(safe_name(&format!("{}.pdf", "가".repeat(200))).ends_with("….pdf"));
        assert_eq!(strip_stamp("2026-11-30T02-46-46Z-a_png"), "a_png");
        assert_eq!(strip_stamp("2026-11-30T02-46-46Z-2-a_png"), "a_png");
        assert_eq!(strip_stamp("plain.pdf"), "plain.pdf");
    }

    #[test]
    fn clears_answered_pictures_and_keeps_open_ones() {
        let root = std::env::temp_dir().join(format!("crew-askpurge-{}", std::process::id()));
        let (a, b) = (root.join("1-a"), root.join("2-b"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("1.png"), [0u8; 10]).unwrap();
        fs::write(b.join("1.png"), [0u8; 20]).unwrap();
        let open: std::collections::HashSet<PathBuf> = [b.join("1.png")].into();
        // Only older than 30 days: nothing here is.
        let got = purge_in(&root, &open, Some(30), SystemTime::now());
        assert_eq!((got.removed_files, got.files), (0, 2));
        let later = SystemTime::now() + Duration::from_secs(40 * 86_400);
        let got = purge_in(&root, &open, Some(30), later);
        assert_eq!((got.removed_files, got.removed_bytes), (1, 10));
        assert_eq!((got.files, got.open_files, got.open_bytes), (1, 1, 20));
        assert!(!a.exists(), "an emptied card folder goes too");
        assert!(b.join("1.png").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
