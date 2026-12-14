//! A site's own icon, for the account card and Settings › Secrets. Crew asks
//! only the site itself (`https://<host>/favicon.ico`, then the icon its front
//! page names), with the same hardened fetch a card's web picture uses: no
//! cookies, no account, no secret, no third-party icon service; only the host
//! name leaves the machine, and it is the site the secret is for. The icon is
//! kept under the Crew home's `site-icons`, so each site is asked once a month
//! at most, and a site with no icon is asked again after a few days.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use base64::Engine;

/// The largest icon kept.
const MAX_ICON: u64 = 200 * 1024;
/// The most of a front page read to find its icon link.
const MAX_PAGE: u64 = 512 * 1024;
/// One fetch, redirects and all.
const FETCH_SECS: u64 = 8;
/// How long a found icon is kept before it is asked for again.
const KEEP: Duration = Duration::from_secs(30 * 24 * 3600);
/// How long a site with no icon is left alone.
const RETRY_MISS: Duration = Duration::from_secs(3 * 24 * 3600);

fn dir() -> PathBuf {
    crate::paths::home_dir().join("site-icons")
}

/// The bare host of `raw` (a host, a host:port, or a URL), lowercased, or
/// None when it is not a plain DNS name. An IP address is refused: an icon is
/// for a named site, and a private address must not be asked at all.
pub fn clean_host(raw: &str) -> Option<String> {
    let mut s = raw.trim().to_ascii_lowercase();
    if let Some(i) = s.find("://") {
        s = s[i + 3..].to_string();
    }
    let s = s.split(['/', '?', '#']).next().unwrap_or("");
    let s = s.rsplit('@').next().unwrap_or("");
    let s = s.split(':').next().unwrap_or("").trim_end_matches('.');
    if s.is_empty() || s.len() > 253 || !s.contains('.') {
        return None;
    }
    if s.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    let ok = s.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    // The last label is a name, not a number (that would be an address).
    let tld_ok = s.rsplit('.').next().is_some_and(|t| t.bytes().any(|b| b.is_ascii_alphabetic()));
    (ok && tld_ok).then(|| s.to_string())
}

/// The MIME type an icon's bytes say they are, or None.
fn mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0, 0, 1, 0]) && bytes.len() > 6 {
        return Some("image/x-icon");
    }
    use crate::ask_images::Kind;
    match crate::ask_images::sniff(bytes)? {
        Kind::Png => Some("image/png"),
        Kind::Jpeg => Some("image/jpeg"),
        Kind::Gif => Some("image/gif"),
        Kind::Webp => Some("image/webp"),
        Kind::Svg => Some("image/svg+xml"),
        Kind::Heic => None,
    }
}

fn data_url_of(bytes: &[u8]) -> Option<String> {
    let mime = mime(bytes)?;
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

fn fresh(path: &Path, keep: Duration) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < keep)
}

/// What the cache says about `host` without asking the network: Some(Some)
/// for a kept icon, Some(None) for a recent miss, None when it must be asked.
fn cached_in(dir: &Path, host: &str) -> Option<Option<String>> {
    let icon = dir.join(format!("{host}.icon"));
    if fresh(&icon, KEEP) {
        if let Some(url) = fs::read(&icon).ok().and_then(|b| data_url_of(&b)) {
            return Some(Some(url));
        }
    }
    if fresh(&dir.join(format!("{host}.none")), RETRY_MISS) {
        return Some(None);
    }
    None
}

/// The `href` of the first icon `<link>` in `html`, made absolute against
/// `https://<host>/`. Only an https URL is taken.
fn icon_href(html: &str, host: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    let mut best: Option<(u8, String)> = None;
    while let Some(i) = lower[at..].find("<link") {
        let start = at + i;
        let end = lower[start..].find('>').map(|e| start + e)?;
        let tag = &html[start..end];
        let tag_l = &lower[start..end];
        at = end;
        let Some(rel) = attr(tag, tag_l, "rel") else { continue };
        let rel = rel.to_ascii_lowercase();
        let words: Vec<&str> = rel.split_ascii_whitespace().collect();
        // A plain icon first, then an apple-touch-icon (bigger, still fine).
        let rank = if words.contains(&"icon") {
            0
        } else if words.iter().any(|w| w.starts_with("apple-touch-icon")) {
            1
        } else {
            continue;
        };
        let Some(href) = attr(tag, tag_l, "href") else { continue };
        let Some(url) = absolute(href.trim(), host) else { continue };
        if best.as_ref().is_none_or(|(r, _)| rank < *r) {
            best = Some((rank, url));
        }
    }
    best.map(|(_, u)| u)
}

fn attr<'a>(tag: &'a str, tag_l: &str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = tag_l[from..].find(name) {
        let pos = from + i;
        from = pos + name.len();
        let before_ok = pos == 0 || tag_l.as_bytes()[pos - 1].is_ascii_whitespace();
        let rest = tag_l[from..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let vstart = tag_l.len() - rest.len() + 1;
        let v = &tag[vstart..];
        let v_trim = v.trim_start();
        let off = vstart + (v.len() - v_trim.len());
        let q = v_trim.chars().next()?;
        return if q == '"' || q == '\'' {
            let body = &tag[off + 1..];
            body.find(q).map(|e| &body[..e])
        } else {
            let e = v_trim.find(|c: char| c.is_ascii_whitespace() || c == '/').unwrap_or(v_trim.len());
            Some(&v_trim[..e])
        };
    }
    None
}

fn absolute(href: &str, host: &str) -> Option<String> {
    let href = href.replace("&amp;", "&");
    let lower = href.to_ascii_lowercase();
    if lower.starts_with("https://") {
        Some(href)
    } else if let Some(rest) = href.strip_prefix("//") {
        Some(format!("https://{rest}"))
    } else if href.starts_with('/') {
        Some(format!("https://{host}{href}"))
    } else if lower.starts_with("data:") || lower.contains(':') {
        None
    } else {
        Some(format!("https://{host}/{href}"))
    }
}

/// Fetch `url` through `part` (removed after), the caller holding the host's lock.
fn fetch_bytes(url: &str, part: &Path, max: u64) -> Option<Vec<u8>> {
    let got = crate::ask_images::fetch_limited(url, part, max, FETCH_SECS)
        .ok()
        .and_then(|()| fs::read(part).ok());
    let _ = fs::remove_file(part);
    got
}

/// One lock per host, so two views asking at once fetch it once.
fn host_lock(host: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut map = LOCKS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    map.entry(host.to_string()).or_default().clone()
}

/// `host`'s icon as a `data:` URL, from the cache or from the site itself, or
/// None when it has none (the caller draws its initial instead).
pub fn data_url(raw_host: &str) -> Option<String> {
    let host = clean_host(raw_host)?;
    let dir = dir();
    if let Some(hit) = cached_in(&dir, &host) {
        return hit;
    }
    let lock = host_lock(&host);
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(hit) = cached_in(&dir, &host) {
        return hit;
    }
    let _ = fs::create_dir_all(&dir);
    let part = dir.join(format!("{host}.part"));
    let found = fetch_bytes(&format!("https://{host}/favicon.ico"), &part, MAX_ICON)
        .filter(|b| mime(b).is_some())
        .or_else(|| {
            let page = fetch_bytes(&format!("https://{host}/"), &part, MAX_PAGE)?;
            let href = icon_href(&String::from_utf8_lossy(&page), &host)?;
            fetch_bytes(&href, &part, MAX_ICON).filter(|b| mime(b).is_some())
        });
    match found {
        Some(bytes) => {
            let _ = fs::write(dir.join(format!("{host}.icon")), &bytes);
            let _ = fs::remove_file(dir.join(format!("{host}.none")));
            data_url_of(&bytes)
        }
        None => {
            let _ = fs::write(dir.join(format!("{host}.none")), b"");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_host_takes_names_only() {
        assert_eq!(clean_host("GitHub.com").as_deref(), Some("github.com"));
        assert_eq!(clean_host("https://user@gitlab.acme.io:8443/x?y").as_deref(), Some("gitlab.acme.io"));
        assert_eq!(clean_host("github.com."), Some("github.com".into()));
        assert_eq!(clean_host("localhost"), None);
        assert_eq!(clean_host("10.0.0.1"), None);
        assert_eq!(clean_host("[::1]"), None);
        assert_eq!(clean_host("a..b.com"), None);
        assert_eq!(clean_host("evil.com/../x").as_deref(), Some("evil.com"));
        assert_eq!(clean_host("ex ample.com"), None);
        assert_eq!(clean_host("1.2.3.4.5"), None);
    }

    #[test]
    fn icon_href_finds_the_icon_link() {
        let html = r#"<html><head>
            <link rel="stylesheet" href="/a.css">
            <link rel="apple-touch-icon" href="/touch.png">
            <LINK REL='shortcut icon' HREF='/static/fav.png?v=1&amp;x=2'>
        </head></html>"#;
        assert_eq!(icon_href(html, "acme.io").as_deref(), Some("https://acme.io/static/fav.png?v=1&x=2"));
        let only_touch = r#"<link href="//cdn.acme.io/t.png" rel="apple-touch-icon-precomposed">"#;
        assert_eq!(icon_href(only_touch, "acme.io").as_deref(), Some("https://cdn.acme.io/t.png"));
        assert_eq!(icon_href(r#"<link rel=icon href=fav.ico>"#, "acme.io").as_deref(), Some("https://acme.io/fav.ico"));
        assert_eq!(icon_href(r#"<link rel="icon" href="http://acme.io/f.ico">"#, "acme.io"), None);
        assert_eq!(icon_href(r#"<link rel="icon" href="data:image/png;base64,AAA">"#, "acme.io"), None);
        assert_eq!(icon_href("<p>no links</p>", "acme.io"), None);
    }

    #[test]
    fn cache_answers_without_the_network() {
        let tmp = std::env::temp_dir().join(format!("crew-site-icon-{}", std::process::id()));
        fs::create_dir_all(&tmp).unwrap();
        assert_eq!(cached_in(&tmp, "acme.io"), None);
        fs::write(&tmp.join("acme.io.none"), b"").unwrap();
        assert_eq!(cached_in(&tmp, "acme.io"), Some(None));
        let png = b"\x89PNG\r\n\x1a\n0000rest";
        fs::write(&tmp.join("acme.io.icon"), png).unwrap();
        let hit = cached_in(&tmp, "acme.io").unwrap().unwrap();
        assert!(hit.starts_with("data:image/png;base64,"), "{hit}");
        // Bytes that are not a picture are not served.
        fs::write(&tmp.join("bad.io.icon"), b"<html>").unwrap();
        assert_eq!(cached_in(&tmp, "bad.io"), None);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn ico_bytes_are_an_icon() {
        assert_eq!(mime(&[0, 0, 1, 0, 1, 0, 16, 16]), Some("image/x-icon"));
        assert_eq!(mime(b"GIF89a....."), Some("image/gif"));
        assert_eq!(mime(b"hello"), None);
    }
}
