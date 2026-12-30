//! Crew on the phone. The daemon serves the window's own UI and answers its
//! commands over HTTP, so a phone browser runs the same screens. It is off
//! until the user turns it on in Settings, and then it listens on this Mac's
//! loopback and Tailscale addresses only, never on every interface.
//!
//! A phone pairs once with a short-lived code from Settings and keeps a
//! device token in a cookie. Only the token's hash is kept here. Over
//! Tailscale a request must also come from the same Tailscale user as this
//! Mac: the tailnet may hold other people's machines.
//!
//! HTTP contract (the web layer in the UI is written against it):
//! - `GET /…` the built UI; unknown paths fall back to `index.html`, which
//!   loads `/crew-web.js` first (`window.__CREW_WEB__ = true`).
//! - `GET /api/session` 200 `{ device }` when paired, else 401.
//! - `POST /api/pair { code, name? }` sets the device cookie.
//! - `POST /api/invoke/<command>` the `invoke` args object as JSON; 200 with
//!   the return value as JSON, or 4xx/5xx `{ error }`. 401 without a device.
//! - `GET /api/file?path=<absolute>` a file to show (Range works), from the
//!   allowed places only.
//! - `POST /api/upload?name=<file name>` the raw bytes as the body; 200
//!   `{ path }`, the path a desktop attachment would have.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use crate::paths::Canonical;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

/// The port Crew listens on unless the settings name another.
pub const DEFAULT_PORT: u16 = 47823;
/// A pairing code is good this long.
const PAIR_TTL: Duration = Duration::from_secs(5 * 60);
/// Wrong codes before a code is thrown away.
const PAIR_TRIES: u32 = 5;
/// Wrong codes from everywhere, in `FAIL_WINDOW`, before pairing stops until
/// a new code is made.
const FAIL_LIMIT: u32 = 20;
const FAIL_WINDOW: Duration = Duration::from_secs(10 * 60);
/// The largest upload. The window sends attachments of any size; a phone's
/// videos stay well under this.
pub const UPLOAD_LIMIT: u64 = 100 * 1024 * 1024;
const COOKIE: &str = "crew_device";
const WORKERS: usize = 4;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub port: Option<u16>,
    /// Listen on 127.0.0.1 alone, never on the Tailscale address: the phone
    /// E2E's throwaway daemon, which no other device should reach.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub loopback: bool,
    /// Also listen with https on the Tailscale name, for web notifications:
    /// a browser only allows them on a secure page.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub https: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub https_port: Option<u16>,
}

impl Settings {
    fn port(&self) -> u16 {
        self.port.unwrap_or(DEFAULT_PORT)
    }

    fn https_port(&self) -> u16 {
        self.https_port.unwrap_or(DEFAULT_HTTPS_PORT)
    }
}

/// The https port beside the http one (47823), for web notifications.
const DEFAULT_HTTPS_PORT: u16 = 47824;
/// A paired phone's token, in seconds. The same length as its cookie.
const DEVICE_MAX_AGE: u64 = 31_536_000;
/// How often a running https listener asks Tailscale for a fresher
/// certificate (Let's Encrypt's last 90 days; `tailscale cert` renews near the end).
const CERT_REFRESH: Duration = Duration::from_secs(24 * 60 * 60);
/// How soon https that could not start is tried again.
const CERT_RETRY: Duration = Duration::from_secs(5 * 60);

/// A phone that paired. `hash` is the SHA-256 of its token.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub hash: String,
    pub created: u64,
    #[serde(default)]
    pub last_seen: u64,
    /// Where this device's browser takes web notifications, if it asked to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub push: Option<DevicePush>,
    /// Unix seconds after which this token is refused. 0 on a record written
    /// before expiry existed: then it lasts a year from `created`.
    #[serde(default)]
    pub expires: u64,
}

/// When `device`'s token stops working. A missing `expires` is a year from
/// the day it paired, not from the last visit.
fn device_deadline(device: &Device) -> u64 {
    if device.expires == 0 {
        device.created.saturating_add(DEVICE_MAX_AGE)
    } else {
        device.expires
    }
}

fn device_live(device: &Device, now: u64) -> bool {
    now <= device_deadline(device)
}

/// A device browser's push subscription, and how it wants notifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicePush {
    #[serde(flatten)]
    pub sub: crate::webpush::Subscription,
    /// The start of the bot's last message in the notification. Encrypted on
    /// the way, so the push service does not see it.
    #[serde(default = "yes")]
    pub preview: bool,
    /// Turned off from the Mac's list of devices: kept, but not sent to.
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

fn settings_path() -> PathBuf {
    crate::paths::home_dir().join("mobile.json")
}

fn devices_path() -> PathBuf {
    crate::paths::home_dir().join("mobile-devices.json")
}

pub fn load_settings() -> Settings {
    fs::read(settings_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_settings(s: &Settings) -> anyhow::Result<()> {
    crate::paths::ensure_home()?;
    crate::paths::write_atomic(&settings_path(), &serde_json::to_vec_pretty(s)?)?;
    Ok(())
}

/// The paired devices as a file holds them: none yet, a list, or a file that
/// cannot be read or parsed (which is not the same as an empty list).
enum Stored {
    Missing,
    List(Vec<Device>),
    Broken,
}

fn read_devices_file(path: &Path) -> Stored {
    match fs::read(path) {
        Ok(bytes) => match serde_json::from_slice::<Vec<Device>>(&bytes) {
            Ok(list) => Stored::List(list),
            Err(_) => Stored::Broken,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Stored::Missing,
        Err(_) => Stored::Broken,
    }
}

/// The copy kept of the last list written, for when the file cannot be read.
fn devices_backup_path() -> PathBuf {
    crate::paths::home_dir().join("mobile-devices.json.bak")
}

/// The paired devices. A file that cannot be read once is read again, then the
/// copy of the last good list stands in: a phone must not be turned away as
/// unknown because the list could not be read this time.
fn load_devices() -> Vec<Device> {
    for attempt in 0..3 {
        match read_devices_file(&devices_path()) {
            Stored::List(list) => return list,
            Stored::Missing => return Vec::new(),
            Stored::Broken if attempt < 2 => std::thread::sleep(Duration::from_millis(30)),
            Stored::Broken => {}
        }
    }
    match read_devices_file(&devices_backup_path()) {
        Stored::List(list) => list,
        _ => Vec::new(),
    }
}

/// The list to change and write back, or None when neither it nor its copy can
/// be read: writing then would drop every paired device but the one added.
fn devices_to_change() -> Option<Vec<Device>> {
    match read_devices_file(&devices_path()) {
        Stored::List(list) => Some(list),
        Stored::Missing => Some(Vec::new()),
        Stored::Broken => match read_devices_file(&devices_backup_path()) {
            Stored::List(list) => Some(list),
            _ => None,
        },
    }
}

fn save_devices(list: &[Device]) -> anyhow::Result<()> {
    crate::paths::ensure_home()?;
    let bytes = serde_json::to_vec_pretty(list)?;
    crate::paths::write_atomic(&devices_path(), &bytes)?;
    // The copy follows each write, so it is the latest good list.
    let _ = crate::paths::write_atomic(&devices_backup_path(), &bytes);
    Ok(())
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `n` random bytes from the system. A failure is an error: a pairing code,
/// a device token or a key made from a stand-in could be guessed.
pub(crate) fn random_bytes(n: usize) -> anyhow::Result<Vec<u8>> {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf).map_err(|e| anyhow::anyhow!("no random bytes from the system: {e}"))?;
    Ok(buf)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_token(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

struct PairCode {
    code: String,
    expires: Instant,
    tries: u32,
}

/// A server listening on one address, and the flag that sends its workers
/// home. The last of them to let go closes the port.
struct Listener {
    server: Arc<Server>,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

#[derive(Default)]
struct State {
    servers: Vec<Listener>,
    bound: Vec<SocketAddr>,
    code: Option<PairCode>,
    fails: Vec<Instant>,
    whois: HashMap<IpAddr, (bool, Instant)>,
    tailnet: Option<(Tailnet, Instant)>,
    /// Tailscale did not answer at this time: not asked again at once.
    tailnet_missed: Option<Instant>,
    /// What was last known of this Mac on its tailnet (`mobile-net.json`).
    kept: Option<Option<KeptNet>>,
    /// When a rejected phone was last written to the log, by who and why.
    unauthorized: HashMap<String, Instant>,
    error: Option<String>,
    /// The https listener on the Tailscale name, and the certificate it runs.
    https: Option<HttpsListener>,
    /// Why https is not running, when it was asked for.
    https_error: Option<String>,
    https_tried: Option<Instant>,
}

struct HttpsListener {
    listener: Listener,
    addr: SocketAddr,
    url: String,
    /// The certificate and key it was started with, to see a renewal.
    pem: Vec<u8>,
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Default::default)
}

// ---------------------------------------------------------------- Tailscale

/// This Mac on its tailnet.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tailnet {
    pub ips: Vec<IpAddr>,
    /// The MagicDNS name, without the trailing dot.
    pub dns: Option<String>,
    /// The Tailscale login that owns this Mac.
    pub owner: Option<String>,
}

fn tailscale_cli() -> Option<PathBuf> {
    let found = crate::paths::resolve_program("tailscale");
    if found.is_file() {
        return Some(found);
    }
    [
        "/usr/local/bin/tailscale",
        "/opt/homebrew/bin/tailscale",
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
}

fn tailscale_json(args: &[&str]) -> Option<Value> {
    let cli = tailscale_cli()?;
    let out = std::process::Command::new(cli)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

/// Whether the tailnet hands out certificates for `name` (its admin turned on
/// HTTPS Certificates): Tailscale lists it in `CertDomains`.
fn cert_domain_ok(status: &Value, name: &str) -> bool {
    status["CertDomains"]
        .as_array()
        .is_some_and(|a| a.iter().any(|d| d.as_str().is_some_and(|d| d.eq_ignore_ascii_case(name))))
}

/// The login Tailscale gives every tagged device.
const TAGGED_LOGIN: &str = "tagged-devices";

fn parse_status(v: &Value) -> Tailnet {
    let me = &v["Self"];
    let ips = me["TailscaleIPs"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str()?.parse().ok()).collect())
        .unwrap_or_default();
    let dns = me["DNSName"]
        .as_str()
        .map(|s| s.trim_end_matches('.').to_string())
        .filter(|s| !s.is_empty());
    // A tagged Mac belongs to no person: Tailscale gives every tagged device
    // one user, so "the same user" would be every tagged server and never
    // the owner's phone. No owner: phones are not paired, and only a device
    // token already given opens the API.
    let tagged = me["Tags"].as_array().is_some_and(|t| !t.is_empty());
    let owner = me["UserID"]
        .as_u64()
        .map(|id| id.to_string())
        .and_then(|id| v["User"][&id]["LoginName"].as_str().map(str::to_string))
        .filter(|login| !tagged && login != TAGGED_LOGIN);
    Tailnet { ips, dns, owner }
}

/// What was last seen of this Mac on its tailnet. Tailscale can be slow to
/// answer for a while after an update restarts Crew, and the address the phone
/// was paired on (and the Tailscale user that owns this Mac) must not change
/// with it: a browser keeps its device cookie per host name, so a pairing link
/// that says `100.x.y.z` one time and the MagicDNS name the next is two
/// sites, and the phone is asked to connect again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct KeptNet {
    #[serde(default)]
    dns: Option<String>,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    ips: Vec<IpAddr>,
}

fn kept_path() -> PathBuf {
    crate::paths::home_dir().join("mobile-net.json")
}

fn kept_net() -> Option<KeptNet> {
    if let Ok(st) = state().lock() {
        if let Some(cached) = &st.kept {
            return cached.clone();
        }
    }
    let read = fs::read(kept_path())
        .ok()
        .and_then(|b| serde_json::from_slice::<KeptNet>(&b).ok());
    if let Ok(mut st) = state().lock() {
        st.kept = Some(read.clone());
    }
    read
}

/// Remember `t` when it says something different from what is kept. A part
/// Tailscale did not give this time keeps its earlier value.
fn keep_net(t: &Tailnet) {
    let old = kept_net().unwrap_or_default();
    let next = KeptNet {
        dns: t.dns.clone().or(old.dns.clone()),
        owner: t.owner.clone().or(old.owner.clone()),
        ips: if t.ips.is_empty() { old.ips.clone() } else { t.ips.clone() },
    };
    if next == old {
        return;
    }
    if let Ok(mut st) = state().lock() {
        st.kept = Some(Some(next.clone()));
    }
    if let (Ok(bytes), Ok(_)) = (serde_json::to_vec_pretty(&next), crate::paths::ensure_home()) {
        let _ = crate::paths::write_atomic(&kept_path(), &bytes);
    }
}

/// This Mac's tailnet as Tailscale says now: read at most every half minute,
/// and not asked again for five seconds after it did not answer. None without
/// Tailscale, or while it is not connected.
fn tailnet() -> Option<Tailnet> {
    // Tests listen on loopback only, never on this Mac's tailnet.
    if cfg!(test) {
        return None;
    }
    if let Ok(st) = state().lock() {
        if let Some((t, at)) = &st.tailnet {
            if at.elapsed() < Duration::from_secs(30) {
                return Some(t.clone());
            }
        }
        if st.tailnet_missed.is_some_and(|at| at.elapsed() < Duration::from_secs(5)) {
            return None;
        }
    }
    let t = tailscale_json(&["status", "--json"])
        .map(|v| parse_status(&v))
        .filter(|t| !t.ips.is_empty());
    let Some(t) = t else {
        if let Ok(mut st) = state().lock() {
            st.tailnet_missed = Some(Instant::now());
        }
        return None;
    };
    keep_net(&t);
    if let Ok(mut st) = state().lock() {
        st.tailnet = Some((t.clone(), Instant::now()));
        st.tailnet_missed = None;
    }
    Some(t)
}

/// The tailnet as now, or as last seen when Tailscale does not answer.
fn known_tailnet() -> Option<Tailnet> {
    tailnet().or_else(|| {
        kept_net().map(|k| Tailnet {
            ips: k.ips,
            dns: k.dns,
            owner: k.owner,
        })
    })
}

fn is_tailnet_ip(ip: &IpAddr) -> bool {
    match ip {
        // 100.64.0.0/10
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 100 && (o[1] & 0xc0) == 64
        }
        // fd7a:115c:a1e0::/48
        IpAddr::V6(v6) => {
            let s = v6.segments();
            s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
        }
    }
}

/// Whether a peer is this Mac's own Tailscale user: yes, no, or not known
/// because Tailscale did not answer the question this time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PeerCheck {
    Yes,
    No,
    Unknown,
}

/// What `owner` (the Tailscale login of this Mac) and `login` (the peer's, as
/// `whois` says) come to. A login that cannot be read is no answer, not a
/// stranger. A tagged node (`tag:…`) is not this person's phone, even when
/// `whois` still names the owner.
fn owner_verdict(owner: Option<&str>, login: Option<&str>, tagged: bool) -> PeerCheck {
    if tagged {
        return PeerCheck::No;
    }
    match (owner, login) {
        // A tagged device is no person's, so never this Mac's user.
        (_, Some(TAGGED_LOGIN)) => PeerCheck::No,
        (Some(TAGGED_LOGIN), _) => PeerCheck::Unknown,
        (Some(owner), Some(login)) if owner == login => PeerCheck::Yes,
        (Some(_), Some(_)) => PeerCheck::No,
        _ => PeerCheck::Unknown,
    }
}

/// `whois --json`: the peer's login, and whether the node carries a tag.
fn whois_verdict(owner: Option<&str>, whois: &Value) -> PeerCheck {
    let login = whois["UserProfile"]["LoginName"].as_str();
    let tagged = whois["Node"]["Tags"].as_array().is_some_and(|tags| !tags.is_empty());
    owner_verdict(owner, login, tagged)
}

/// Whether a request may be answered at all, given the peer check. A peer
/// known not to be this Mac's user gets nothing. One Tailscale could not
/// vouch for this time (it was slow after an update, say) gets the app's own
/// files and, with a paired device's cookie, the API; it never gets to pair.
/// The device token is what guards the API either way.
fn admitted(check: PeerCheck, is_api: bool, is_pair: bool, paired: bool) -> bool {
    match check {
        PeerCheck::Yes => true,
        PeerCheck::No => false,
        PeerCheck::Unknown => !is_pair && (!is_api || paired),
    }
}

/// A tailnet peer may come in when it is this Mac's own Tailscale user. With
/// no CLI to ask, the device token alone decides.
fn tailnet_peer_check(ip: IpAddr) -> PeerCheck {
    if let Ok(st) = state().lock() {
        if let Some((ok, at)) = st.whois.get(&ip) {
            if at.elapsed() < Duration::from_secs(5 * 60) {
                return if *ok { PeerCheck::Yes } else { PeerCheck::No };
            }
        }
    }
    let Some(owner) = known_tailnet().and_then(|t| t.owner) else {
        return if tailscale_cli().is_none() { PeerCheck::Yes } else { PeerCheck::Unknown };
    };
    let verdict = match tailscale_json(&["whois", "--json", &ip.to_string()]) {
        Some(v) => whois_verdict(Some(&owner), &v),
        None => PeerCheck::Unknown,
    };
    // Only an answer is kept; a question that failed is asked again.
    if verdict != PeerCheck::Unknown {
        if let Ok(mut st) = state().lock() {
            st.whois.insert(ip, (verdict == PeerCheck::Yes, Instant::now()));
        }
    }
    verdict
}

// ------------------------------------------------------------ start and stop

/// At daemon start: listen when the user left it on.
pub fn start_if_enabled() {
    if load_settings().enabled {
        if let Err(err) = bind_all() {
            eprintln!("[crew] mobile: {err:#}");
        }
        // Tailscale's certificate can take a few seconds: not on the start path.
        std::thread::spawn(|| ensure_https(true));
    }
    retry_binding();
}

/// Tailscale can connect after Crew starts, as it does after an update restarts
/// the app. The Tailscale address is listened on as soon as it is there,
/// without waiting for Settings to be opened on the Mac.
fn retry_binding() {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.set(()).is_err() {
        return;
    }
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(30));
        if load_settings().enabled {
            let _ = bind_all();
        }
        ensure_https(false);
    });
}

/// Turn mobile access on or off, and say where it stands.
pub fn set_enabled(on: bool) -> anyhow::Result<Value> {
    let mut s = load_settings();
    s.enabled = on;
    save_settings(&s)?;
    if on {
        bind_all()?;
    } else {
        stop_all();
    }
    ensure_https(true);
    Ok(status())
}

fn stop_all() {
    let servers = state()
        .lock()
        .map(|mut st| {
            st.bound.clear();
            st.code = None;
            std::mem::take(&mut st.servers)
        })
        .unwrap_or_default();
    // `unblock` wakes one waiting worker at a time.
    for l in servers {
        stop_listener(l);
    }
    stop_https();
}

/// The addresses to listen on: loopback, and this Mac's Tailscale IPv4
/// address. Its IPv6 one is left out: the phone reaches the Mac over IPv4
/// all the same, and a server there could not be shut down (it unblocks
/// itself by connecting to its own address, which macOS does not route).
fn wanted(s: &Settings) -> Vec<SocketAddr> {
    // A loopback-only daemon does not even ask Tailscale where it is.
    let tailnet_ips = if s.loopback {
        Vec::new()
    } else {
        known_tailnet().map(|t| t.ips).unwrap_or_default()
    };
    listen_addrs(s.port(), &tailnet_ips)
}

fn listen_addrs(port: u16, tailnet_ips: &[IpAddr]) -> Vec<SocketAddr> {
    let mut out = vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)];
    out.extend(
        tailnet_ips
            .iter()
            .filter(|ip| ip.is_ipv4())
            .map(|ip| SocketAddr::new(*ip, port)),
    );
    out
}

/// Listen on each wanted address not listened on yet. Tailscale may connect
/// after Crew starts; `status` calls this again.
fn bind_all() -> anyhow::Result<()> {
    let settings = load_settings();
    let mut failed = Vec::new();
    for addr in wanted(&settings) {
        let have = state()
            .lock()
            .map(|st| st.bound.contains(&addr))
            .unwrap_or(false);
        if have {
            continue;
        }
        match Server::http(addr) {
            Ok(server) => {
                let server = Arc::new(server);
                let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
                for _ in 0..WORKERS {
                    let (server, stop) = (server.clone(), stop.clone());
                    std::thread::spawn(move || serve(server, stop));
                }
                if let Ok(mut st) = state().lock() {
                    st.servers.push(Listener { server, stop });
                    st.bound.push(addr);
                }
                eprintln!("[crew] mobile: listening on http://{addr}");
            }
            Err(err) => failed.push(format!("{addr}: {err}")),
        }
    }
    let error = (!failed.is_empty()).then(|| failed.join("; "));
    let none = state().lock().map(|st| st.bound.is_empty()).unwrap_or(true);
    if let Ok(mut st) = state().lock() {
        st.error = error.clone();
    }
    if none {
        anyhow::bail!("could not listen: {}", error.unwrap_or_default());
    }
    Ok(())
}

// ------------------------------------------------------------------ https

fn tls_dir() -> PathBuf {
    crate::paths::home_dir().join("tls")
}

/// A certificate for `name` from Tailscale, as PEM certificate and key. The
/// key stays in the Crew home, readable by this user only.
fn fetch_cert(name: &str) -> anyhow::Result<(Vec<u8>, Vec<u8>)> {
    let cli = tailscale_cli().ok_or_else(|| anyhow::anyhow!("Tailscale is not installed"))?;
    let dir = tls_dir();
    fs::create_dir_all(&dir)?;
    let _ = crate::sys::fs::make_dir_private(&dir);
    let cert = dir.join(format!("{name}.crt"));
    let key = dir.join(format!("{name}.key"));
    let out = std::process::Command::new(cli)
        .arg("cert")
        .arg("--cert-file")
        .arg(&cert)
        .arg("--key-file")
        .arg(&key)
        .arg(name)
        .stdin(std::process::Stdio::null())
        .output()?;
    if !out.status.success() {
        anyhow::bail!(
            "tailscale cert failed: {}",
            String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or("no reason given")
        );
    }
    crate::sys::fs::make_file_private(&key)?;
    Ok((fs::read(&cert)?, fs::read(&key)?))
}

fn stop_listener(l: Listener) {
    l.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    for _ in 0..WORKERS {
        l.server.unblock();
    }
}

fn stop_https() {
    let old = state().lock().ok().and_then(|mut st| st.https.take());
    if let Some(h) = old {
        stop_listener(h.listener);
    }
}

/// Start, renew or stop the https listener as the settings ask. Run when
/// settings change and from the binding loop. The http listeners are never
/// touched: if anything here fails, only https is off, and the reason shows
/// in Settings.
fn ensure_https(force: bool) {
    let s = load_settings();
    if !(s.enabled && s.https && !s.loopback) {
        stop_https();
        if let Ok(mut st) = state().lock() {
            st.https_error = None;
            st.https_tried = None;
        }
        return;
    }
    let (running, tried) = state()
        .lock()
        .map(|st| (st.https.is_some(), st.https_tried))
        .unwrap_or((false, None));
    let wait = if running { CERT_REFRESH } else { CERT_RETRY };
    if !force && tried.is_some_and(|t| t.elapsed() < wait) {
        return;
    }
    if let Ok(mut st) = state().lock() {
        st.https_tried = Some(Instant::now());
    }
    match start_https(&s) {
        Ok(()) => {
            if let Ok(mut st) = state().lock() {
                st.https_error = None;
            }
        }
        Err(err) => {
            stop_https();
            eprintln!("[crew] mobile: https is off: {err:#}");
            if let Ok(mut st) = state().lock() {
                st.https_error = Some(format!("{err:#}"));
            }
        }
    }
}

fn start_https(s: &Settings) -> anyhow::Result<()> {
    let net = known_tailnet().ok_or_else(|| anyhow::anyhow!("Tailscale is not connected"))?;
    let name = net.dns.clone().ok_or_else(|| anyhow::anyhow!("this Mac has no MagicDNS name"))?;
    let ip = net
        .ips
        .iter()
        .copied()
        .find(IpAddr::is_ipv4)
        .ok_or_else(|| anyhow::anyhow!("this Mac has no Tailscale IPv4 address"))?;
    if let Some(status) = tailscale_json(&["status", "--json"]) {
        if !cert_domain_ok(&status, &name) {
            anyhow::bail!("HTTPS certificates are off for this tailnet: turn on HTTPS Certificates in the Tailscale admin console (DNS)");
        }
    }
    let (certificate, private_key) = fetch_cert(&name)?;
    let mut pem = certificate.clone();
    pem.extend_from_slice(&private_key);
    let addr = SocketAddr::new(ip, s.https_port());
    let same = state()
        .lock()
        .map(|st| st.https.as_ref().is_some_and(|h| h.pem == pem && h.addr == addr))
        .unwrap_or(false);
    if same {
        return Ok(());
    }
    // A renewed certificate, or a new address: start over with it.
    stop_https();
    let server = Server::https(addr, tiny_http::SslConfig { certificate, private_key })
        .map_err(|e| anyhow::anyhow!("listen on https://{addr}: {e}"))?;
    let server = Arc::new(server);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    for _ in 0..WORKERS {
        let (server, stop) = (server.clone(), stop.clone());
        std::thread::spawn(move || serve(server, stop));
    }
    let url = https_url(&name, s.https_port());
    eprintln!("[crew] mobile: listening on {url}");
    if let Ok(mut st) = state().lock() {
        st.https = Some(HttpsListener { listener: Listener { server, stop }, addr, url, pem });
    }
    Ok(())
}

fn https_url(name: &str, port: u16) -> String {
    format!("https://{name}:{port}")
}

fn https_ready_url() -> Option<String> {
    state().lock().ok().and_then(|st| st.https.as_ref().map(|h| h.url.clone()))
}

/// Turn the https listener (for web notifications) on or off.
pub fn set_https(on: bool) -> anyhow::Result<Value> {
    let mut s = load_settings();
    s.https = on;
    save_settings(&s)?;
    ensure_https(true);
    Ok(status())
}

fn serve(server: Arc<Server>, stop: Arc<std::sync::atomic::AtomicBool>) {
    loop {
        let next = server.recv();
        if stop.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        match next {
            // One bad request must not take a worker down.
            Ok(req) => {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(req)));
            }
            // A connection that failed; the server goes on.
            Err(_) => continue,
        }
    }
}

// ----------------------------------------------------- status and pairing

fn urls(port: u16) -> Vec<String> {
    let bound = state()
        .lock()
        .map(|st| st.bound.clone())
        .unwrap_or_default();
    let mut out = Vec::new();
    if let Some(dns) = known_tailnet().and_then(|t| t.dns) {
        if bound.iter().any(|a| is_tailnet_ip(&a.ip())) {
            out.push(format!("http://{dns}:{port}"));
        }
    }
    for a in &bound {
        match a.ip() {
            IpAddr::V6(v6) => out.push(format!("http://[{v6}]:{port}")),
            IpAddr::V4(v4) => out.push(format!("http://{v4}:{port}")),
        }
    }
    out
}

/// Where mobile access stands, for Settings.
pub fn status() -> Value {
    let s = load_settings();
    if s.enabled {
        let _ = bind_all();
    }
    let devices: Vec<Value> = load_devices()
        .into_iter()
        .map(|d| {
            json!({
                "id": d.id,
                "name": d.name,
                "created": d.created,
                "lastSeen": d.last_seen,
                "push": d.push.as_ref().map(|p| json!({ "enabled": p.enabled, "preview": p.preview })),
            })
        })
        .collect();
    let error = state().lock().ok().and_then(|st| st.error.clone());
    let https_error = state().lock().ok().and_then(|st| st.https_error.clone());
    json!({
        "https": {
            "on": s.https,
            "port": s.https_port(),
            "url": https_ready_url(),
            "error": https_error,
        },
        "enabled": s.enabled,
        "password": crate::mobile_password::is_on(),
        "passwordSaved": crate::mobile_password::is_saved(),
        "port": s.port(),
        "urls": if s.enabled { urls(s.port()) } else { Vec::new() },
        "tailnet": tailnet(),
        "tailscale": tailscale_cli().is_some(),
        "devices": devices,
        "error": error,
    })
}

/// A new pairing code, good for a few minutes, with the address and a QR
/// code of it that opens Crew on the phone and pairs it.
pub fn new_pair_code() -> anyhow::Result<Value> {
    let s = load_settings();
    if !s.enabled {
        anyhow::bail!("mobile access is off");
    }
    let n = u32::from_le_bytes(random_bytes(4)?.try_into().unwrap_or([0; 4])) % 1_000_000;
    let code = format!("{n:06}");
    if let Ok(mut st) = state().lock() {
        st.code = Some(PairCode {
            code: code.clone(),
            expires: Instant::now() + PAIR_TTL,
            tries: 0,
        });
        st.fails.clear();
    }
    // With https on, a phone pairs on the address web notifications work on.
    let base = https_ready_url()
        .or_else(|| urls(s.port()).into_iter().next())
        .unwrap_or_default();
    let link = format!("{base}/?pair={code}");
    let svg = qrcode::QrCode::new(link.as_bytes())
        .map(|q| {
            q.render::<qrcode::render::svg::Color>()
                .min_dimensions(200, 200)
                .quiet_zone(true)
                .build()
        })
        .unwrap_or_default();
    Ok(json!({
        "code": code,
        "expiresIn": PAIR_TTL.as_secs(),
        "url": link,
        "qrSvg": svg,
    }))
}

/// Set or change the password a new phone gives with its code (which turns
/// it on), or with none given turn the saved one on or off. `drop_devices`
/// disconnects every phone already connected, so each one connects again with
/// the password; otherwise they stay as they are.
pub fn set_password(password: Option<&str>, on: bool, drop_devices: bool) -> anyhow::Result<Value> {
    match password {
        Some(p) => crate::mobile_password::set(p)?,
        None => crate::mobile_password::turn(on)?,
    }
    if drop_devices {
        if devices_to_change().is_none() {
            anyhow::bail!("the password is saved, but the list of connected devices could not be read; nothing was disconnected");
        }
        save_devices(&[])?;
    }
    Ok(status())
}

pub fn revoke(id: &str) -> anyhow::Result<Value> {
    let Some(mut list) = devices_to_change() else {
        anyhow::bail!("the list of connected devices could not be read; nothing was changed");
    };
    list.retain(|d| d.id != id);
    save_devices(&list)?;
    Ok(status())
}

/// Change one device in the list, refusing when the list cannot be read.
fn change_device(id: &str, f: impl FnOnce(&mut Device)) -> anyhow::Result<()> {
    let Some(mut list) = devices_to_change() else {
        anyhow::bail!("the list of connected devices could not be read; nothing was changed");
    };
    let device = list
        .iter_mut()
        .find(|d| d.id == id)
        .ok_or_else(|| anyhow::anyhow!("no connected device {id}"))?;
    f(device);
    save_devices(&list)
}

/// The calling device's browser subscribed (or subscribed again).
pub fn push_subscribe(id: &str, sub: crate::webpush::Subscription, preview: bool) -> anyhow::Result<()> {
    sub.check()?;
    change_device(id, |d| {
        let enabled = d.push.as_ref().is_none_or(|p| p.enabled);
        d.push = Some(DevicePush { sub, preview, enabled });
    })
}

pub fn push_unsubscribe(id: &str) -> anyhow::Result<()> {
    change_device(id, |d| d.push = None)
}

pub fn push_preview(id: &str, on: bool) -> anyhow::Result<()> {
    change_device(id, |d| {
        if let Some(p) = d.push.as_mut() {
            p.preview = on;
        }
    })
}

/// From the Mac's list: stop or resume sending to a device, keeping its
/// subscription.
pub fn push_enabled(id: &str, on: bool) -> anyhow::Result<Value> {
    change_device(id, |d| {
        if let Some(p) = d.push.as_mut() {
            p.enabled = on;
        }
    })?;
    Ok(status())
}

/// The push service said this subscription is gone. Only that one: the
/// browser may have subscribed again meanwhile.
pub fn push_gone(id: &str, endpoint: &str) {
    let _ = change_device(id, |d| {
        if d.push.as_ref().is_some_and(|p| p.sub.endpoint == endpoint) {
            d.push = None;
        }
    });
}

/// Devices that take web notifications now, by id. An expired token's
/// subscription is not posted to.
pub fn push_targets() -> Vec<(String, DevicePush)> {
    let now = now_secs();
    load_devices()
        .into_iter()
        .filter(|d| device_live(d, now))
        .filter_map(|d| d.push.filter(|p| p.enabled).map(|p| (d.id, p)))
        .collect()
}

/// Every device with a subscription, turned off from the Mac or not.
pub fn push_targets_all() -> Vec<(String, DevicePush)> {
    load_devices()
        .into_iter()
        .filter_map(|d| d.push.map(|p| (d.id, p)))
        .collect()
}

fn device_push(id: &str) -> Option<DevicePush> {
    load_devices().into_iter().find(|d| d.id == id).and_then(|d| d.push)
}

#[derive(Debug, PartialEq)]
enum PairError {
    Locked,
    Wrong,
    /// The list of devices cannot be read. Adding one would write it over.
    Unreadable,
    /// The system gave no random bytes for the token.
    NoRandom,
    /// The code is right, and a password is set: the phone asks for it. The
    /// code is kept for that try.
    NeedPassword,
    /// The password is wrong; the next try waits this long.
    WrongPassword(Duration),
    /// Too many wrong passwords: not checked; try again after this long.
    PasswordWait(Duration),
}

/// Trade a code for a device token. A code is used once.
fn pair(code: &str, name: &str) -> Result<String, PairError> {
    pair_replacing(code, name, None)
}

/// `pair`, for a browser that still holds a device's token and connects again
/// (a new address, an expired pairing): that device's entry gets the new token
/// instead of a second one beside it, so Settings does not fill up with the
/// same phone.
fn pair_replacing(code: &str, name: &str, old_token: Option<&str>) -> Result<String, PairError> {
    pair_with(code, name, old_token, None, None)
}

/// `pair_replacing`, with the password the phone gave and where it is. With
/// a password set, a right code alone answers `NeedPassword` and keeps the
/// code; the token comes only with the right password too.
fn pair_with(
    code: &str,
    name: &str,
    old_token: Option<&str>,
    password: Option<&str>,
    addr: Option<IpAddr>,
) -> Result<String, PairError> {
    let code_ok = |st: &State| {
        st.code
            .as_ref()
            .is_some_and(|c| c.expires > Instant::now() && c.code == code.trim())
    };
    let mut st = state().lock().map_err(|_| PairError::Locked)?;
    st.fails.retain(|t| t.elapsed() < FAIL_WINDOW);
    if st.fails.len() as u32 >= FAIL_LIMIT {
        return Err(PairError::Locked);
    }
    if code_ok(&st) && crate::mobile_password::is_on() {
        let Some(given) = password.filter(|p| !p.is_empty()) else {
            return Err(PairError::NeedPassword);
        };
        // The check is slow on purpose: not under the server's lock.
        drop(st);
        match crate::mobile_password::check(given, addr) {
            crate::mobile_password::Check::Right => {}
            crate::mobile_password::Check::Wrong(wait) => return Err(PairError::WrongPassword(wait)),
            crate::mobile_password::Check::Wait(wait) => return Err(PairError::PasswordWait(wait)),
        }
        st = state().lock().map_err(|_| PairError::Locked)?;
    }
    let good = code_ok(&st);
    if !good {
        st.fails.push(Instant::now());
        if let Some(c) = st.code.as_mut() {
            c.tries += 1;
            if c.tries >= PAIR_TRIES || c.expires <= Instant::now() {
                st.code = None;
            }
        }
        return Err(PairError::Wrong);
    }
    let (Ok(token), Ok(id)) = (random_bytes(32), random_bytes(6)) else {
        return Err(PairError::NoRandom);
    };
    st.code = None;
    drop(st);
    let token = hex(&token);
    let Some(mut list) = devices_to_change() else {
        return Err(PairError::Unreadable);
    };
    let now = now_secs();
    let old = old_token.map(hash_token);
    match old.and_then(|h| list.iter_mut().find(|d| d.hash == h)) {
        Some(device) => {
            device.hash = hash_token(&token);
            device.name = name.to_string();
            device.last_seen = now;
            device.expires = now.saturating_add(DEVICE_MAX_AGE);
        }
        None => list.push(Device {
            id: hex(&id),
            name: name.to_string(),
            hash: hash_token(&token),
            created: now,
            last_seen: now,
            push: None,
            expires: now.saturating_add(DEVICE_MAX_AGE),
        }),
    }
    save_devices(&list).map_err(|_| PairError::Locked)?;
    Ok(token)
}

/// A device not seen for this long is let go: its token is refused, and the
/// phone connects again with a new code.
const DEVICE_IDLE_LIMIT: u64 = 30 * 24 * 3600;

/// Why a token opens nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoDevice {
    /// No cookie, a token this Mac does not know, or one past its year.
    Unknown,
    /// Its device was not used for `DEVICE_IDLE_LIMIT`; it is gone now.
    Expired,
}

/// The paired device this token belongs to. A token past its year is refused,
/// the same as one this Mac never issued. A phone idle for 30 days is told
/// why and dropped from the list.
fn device_for(token: &str) -> Option<Device> {
    device_or_why(token).ok()
}

fn device_or_why(token: &str) -> Result<Device, NoDevice> {
    let hash = hash_token(token);
    let mut list = load_devices();
    let Some(at) = list.iter().position(|d| d.hash == hash) else {
        return Err(NoDevice::Unknown);
    };
    let now = now_secs();
    if now.saturating_sub(list[at].last_seen) > DEVICE_IDLE_LIMIT {
        let gone = list.remove(at);
        if save_devices(&list).is_ok() {
            eprintln!("[crew] mobile: {} ({}) was not used for 30 days; it connects again with a new code", gone.name, gone.id);
        }
        return Err(NoDevice::Expired);
    }
    if !device_live(&list[at], now) {
        return Err(NoDevice::Unknown);
    }
    // Written at most hourly, so a busy phone does not rewrite the file.
    // A record with no expiry is stamped on the next visit that is still
    // inside its year, and that year then runs from this visit.
    let stamp = list[at].expires == 0 || now.saturating_sub(list[at].last_seen) > 3600;
    if stamp {
        list[at].last_seen = now;
        list[at].expires = now.saturating_add(DEVICE_MAX_AGE);
        let d = list[at].clone();
        let _ = save_devices(&list);
        return Ok(d);
    }
    Ok(list[at].clone())
}

fn device_name(user_agent: &str) -> String {
    let ua = user_agent.to_ascii_lowercase();
    let kind = if ua.contains("iphone") {
        "iPhone"
    } else if ua.contains("ipad") {
        "iPad"
    } else if ua.contains("android") {
        "Android"
    } else {
        "Browser"
    };
    kind.to_string()
}

// ------------------------------------------------------------------ files

/// The places a file may be shown from: the Crew home, the user's home and
/// the temp folders.
pub(crate) fn file_roots() -> Vec<PathBuf> {
    let mut roots = vec![crate::paths::home_dir()];
    // Not on Windows: `C:\tmp` is a folder any user there can make, so it is
    // no place to show files from.
    if cfg!(not(windows)) {
        roots.extend([
            PathBuf::from("/tmp"),
            PathBuf::from("/private/tmp"),
            PathBuf::from("/private/var/folders"),
            // How the temp folder is written before the system's link is followed.
            PathBuf::from("/var/folders"),
        ]);
    }
    if let Ok(home) = std::env::var("HOME") {
        roots.push(PathBuf::from(home));
    }
    if cfg!(windows) {
        // Windows has no `HOME` or `/tmp`: the user's folder and the temp
        // folder are where files are, and the temp folder is inside the
        // first only by default.
        roots.extend(crate::sys::user_home());
        roots.push(std::env::temp_dir());
    }
    roots
}

/// The part of `path` under the deepest of `roots` that holds it, or None when
/// no root does. Nothing hidden is under it (`.ssh`, `.aws`, `.git` …).
pub(crate) fn shown_under<'a>(path: &'a Path, roots: &[PathBuf]) -> Option<&'a Path> {
    let root = roots
        .iter()
        .filter(|r| path.starts_with(r))
        .max_by_key(|r| r.components().count())?;
    path.strip_prefix(root).ok()
}

/// What in the Crew home a file may be shown from: attachments and the copies
/// Crew makes (`uploads/`), the bots' worktrees and remote work folders, and
/// avatars. The rest of it is Crew's own (`tls/`, `mobile-devices.json`,
/// `webpush-vapid.json`, transcripts …) and never shown.
pub(crate) const SHOWN_IN_CREW_HOME: &[&str] = &["uploads", "worktrees", "remote-work", "avatars"];

/// Whether `path` is in the Crew home outside [`SHOWN_IN_CREW_HOME`], as
/// written and with links followed.
pub(crate) fn crew_own(path: &Path) -> bool {
    let home = crate::paths::home_dir();
    let mut homes = vec![home.clone()];
    if let Ok(real) = home.canon() {
        homes.push(real);
    }
    homes.iter().any(|h| match path.strip_prefix(h) {
        Ok(rest) => match rest.components().next() {
            Some(first) => !SHOWN_IN_CREW_HOME.iter().any(|ok| first.as_os_str() == *ok),
            None => true,
        },
        Err(_) => false,
    })
}

pub(crate) fn is_hidden(rest: &Path) -> bool {
    rest.components()
        .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
}

/// A folder that holds keys or credentials (`~/Library/Keychains`, `.ssh` …),
/// by the list hidden pictures are refused by.
pub(crate) fn is_sensitive(path: &Path) -> bool {
    crate::hidden_media::is_sensitive(path, &crate::hidden_media::user_homes())
}

/// Where `/api/file`, and every window command that reads a file or says
/// whether one is there, may read: the Crew home, the user's home and the temp
/// folders, and inside them nothing hidden (`.ssh`, `.aws`, `.git` …) and no
/// folder of keys or credentials. Links are followed first, so one cannot
/// lead out. A `%20` in the name is the file with a space when no file is
/// really spelled that way.
pub(crate) fn file_allowed(path: &Path) -> Option<PathBuf> {
    let chosen = choose_local_path(path);
    // The written-path block is only for a path `%` decoding changed, so
    // `%2e` cannot spell `.ssh`. A path with no escape still follows its
    // link first: one outside the allowed folders may point at a file inside.
    if chosen.as_path() != path && blocked_as_written(&chosen) {
        return None;
    }
    let real = chosen.canon().ok()?;
    if !real.is_file() || is_sensitive(&real) || crew_own(&real) {
        return None;
    }
    let roots: Vec<PathBuf> = file_roots()
        .iter()
        .filter_map(|r| r.canon().ok())
        .collect();
    let rest = shown_under(&real, &roots)?;
    (!is_hidden(rest)).then_some(real)
}

/// What the archive learns of a file it lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum FileState {
    /// A file `/api/file` shows.
    Exists,
    /// Not there, or not a file.
    Missing,
    /// Where files are not shown: a hidden folder, or outside the Crew home,
    /// the user's home and the temp folders. Whether it exists is not looked
    /// at, so the answer says nothing of it.
    Blocked,
}

/// `file_state` remembered by the path and when the file was last written. The
/// archive asks of the same files on every open, and one look at the time is
/// much less work than the whole judgment. A file that is written again,
/// appears or goes is judged again.
pub(crate) fn file_state_remembered(path: &Path) -> FileState {
    /// Kept at most; past it the memory starts over.
    const KEPT: usize = 20_000;
    type Memory = HashMap<PathBuf, (Option<SystemTime>, FileState)>;
    static MEMORY: OnceLock<Mutex<Memory>> = OnceLock::new();
    let memory = MEMORY.get_or_init(|| Mutex::new(HashMap::new()));
    // None: nothing is there, or it cannot be looked at.
    let written = fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Some((then, state)) = memory.lock().unwrap_or_else(|e| e.into_inner()).get(path) {
        if *then == written {
            return *state;
        }
    }
    let state = file_state(path);
    let mut memory = memory.lock().unwrap_or_else(|e| e.into_inner());
    if memory.len() >= KEPT {
        memory.clear();
    }
    memory.insert(path.to_path_buf(), (written, state));
    state
}

/// `path` with `.` and `..` read as written, with no help from the disk.
fn lexical_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut written = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                written.pop();
            }
            Component::CurDir => {}
            other => written.push(other.as_os_str()),
        }
    }
    written
}

/// Whether `path`, as written, is somewhere files are not shown. A relative
/// path is not: [`file_state`] calls that missing. `path` itself is not looked
/// at on disk.
fn blocked_as_written(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let written = lexical_path(path);
    let mut roots = file_roots();
    roots.extend(roots.clone().iter().filter_map(|r| r.canon().ok()));
    match shown_under(&written, &roots) {
        Some(rest) if !is_hidden(rest) && !is_sensitive(&written) && !crew_own(&written) => false,
        _ => true,
    }
}

/// `%HH` in a file name, as those bytes. `+` stays a plus. A run of escapes
/// is decoded whole: when those bytes are not UTF-8, the run stays as
/// written. One pass, and the two hex digits are read as bytes, so a `%`
/// before a non-ASCII character does not slice the string.
fn unescape_percents(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        if let Some(b) = percent_byte(bytes, i) {
            let start = i;
            let mut raw = vec![b];
            i += 3;
            while let Some(next) = percent_byte(bytes, i) {
                raw.push(next);
                i += 3;
            }
            match String::from_utf8(raw) {
                Ok(text) => out.push_str(&text),
                Err(_) => out.push_str(&s[start..i]),
            }
            continue;
        }
        let ch = s[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// One `%HH` at `i`, or None when `%` is not followed by two hex bytes.
/// `+` is not hex, so `from_str_radix` never sees it.
fn percent_byte(bytes: &[u8], i: usize) -> Option<u8> {
    if i + 2 >= bytes.len() || bytes[i] != b'%' {
        return None;
    }
    let (hi, lo) = (bytes[i + 1], bytes[i + 2]);
    if !hi.is_ascii_hexdigit() || !lo.is_ascii_hexdigit() {
        return None;
    }
    let value = |b: u8| match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        _ => b - b'A' + 10,
    };
    Some((value(hi) << 4) | value(lo))
}

/// `path` with its `%HH` read, when that is a different path.
fn percent_path(path: &Path) -> Option<PathBuf> {
    let text = path.to_string_lossy();
    if !text.contains('%') {
        return None;
    }
    let decoded = unescape_percents(&text);
    (decoded != text.as_ref()).then(|| PathBuf::from(decoded))
}

/// The file a percent-encoded path names. The written spelling wins when that
/// file or folder is there (`a%20b` is a real name). Otherwise `%20` is a
/// space. When the decoded path is a hidden or key folder, that path is the
/// answer and it is not looked up: `%2e` and `%2f` cannot skip the check.
pub(crate) fn choose_local_path(path: &Path) -> PathBuf {
    let Some(decoded) = percent_path(path) else {
        return path.to_path_buf();
    };
    if blocked_as_written(&decoded) {
        return decoded;
    }
    if path.metadata().is_ok() {
        return path.to_path_buf();
    }
    decoded
}

/// `path` as `/api/file` would take it, said three ways. A path that is
/// blocked by where it is written never touches the disk; only a link that
/// leads out of the allowed places is found by looking. An encoded path whose
/// decoded form is blocked is blocked too, and the answer stays about the
/// written path otherwise: a missing `%20` name is missing even when the file
/// with the space is there.
pub(crate) fn file_state(path: &Path) -> FileState {
    if let Some(decoded) = percent_path(path) {
        if blocked_as_written(&decoded) {
            return FileState::Blocked;
        }
    }
    if !path.is_absolute() {
        return FileState::Missing;
    }
    if blocked_as_written(path) {
        return FileState::Blocked;
    }
    let Ok(real) = path.canon() else {
        return FileState::Missing;
    };
    let canon: Vec<PathBuf> = file_roots()
        .iter()
        .filter_map(|r| r.canon().ok())
        .collect();
    match shown_under(&real, &canon) {
        Some(rest) if !is_hidden(rest) && !is_sensitive(&real) && !crew_own(&real) => {}
        _ => return FileState::Blocked,
    }
    if real.is_file() {
        FileState::Exists
    } else {
        FileState::Missing
    }
}

fn content_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "txt" | "md" | "log" | "csv" | "rs" | "ts" | "tsx" | "py" | "sh" | "toml" | "yaml"
        | "yml" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// `bytes=a-b` against a file of `len` bytes: the inclusive range to send.
fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    let (a, b) = spec.split(',').next()?.split_once('-')?;
    if len == 0 {
        return None;
    }
    let (start, end) = match (a.trim(), b.trim()) {
        ("", n) => {
            let n: u64 = n.parse().ok()?;
            (len.saturating_sub(n), len - 1)
        }
        (s, "") => (s.parse().ok()?, len - 1),
        (s, e) => (s.parse().ok()?, e.parse::<u64>().ok()?.min(len - 1)),
    };
    (start <= end && start < len).then_some((start, end))
}

// ------------------------------------------------------------ static UI

struct NoAssets;

impl tauri::Assets<tauri::Wry> for NoAssets {
    fn get(&self, _key: &tauri::utils::assets::AssetKey) -> Option<std::borrow::Cow<'_, [u8]>> {
        None
    }
    fn iter(&self) -> Box<tauri::utils::assets::AssetsIter<'_>> {
        Box::new(std::iter::empty())
    }
    fn csp_hashes(
        &self,
        _html_path: &tauri::utils::assets::AssetKey,
    ) -> Box<dyn Iterator<Item = tauri::utils::assets::CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

/// The UI built into this binary. A dev build may have none; then
/// `CREW_WEB_DIST` names a built `ui/dist` to serve instead.
fn embedded() -> &'static Option<Box<dyn tauri::Assets<tauri::Wry>>> {
    static ASSETS: OnceLock<Option<Box<dyn tauri::Assets<tauri::Wry>>>> = OnceLock::new();
    ASSETS.get_or_init(|| {
        let mut ctx = crate::desktop::context();
        let assets = ctx.set_assets(Box::new(NoAssets));
        let key = tauri::utils::assets::AssetKey::from("/index.html");
        assets.get(&key).is_some().then_some(assets)
    })
}

fn asset(path: &str) -> Option<Vec<u8>> {
    if let Ok(dir) = std::env::var("CREW_WEB_DIST") {
        let dir = PathBuf::from(dir);
        let file = dir.join(path.trim_start_matches('/'));
        let real = file.canon().ok()?;
        if real.starts_with(dir.canon().ok()?) && real.is_file() {
            return fs::read(real).ok();
        }
        return None;
    }
    let assets = embedded().as_ref()?;
    assets
        .get(&tauri::utils::assets::AssetKey::from(path))
        .map(|c| c.into_owned())
}

/// `index.html` with the web flag loaded before the app's own scripts.
fn index_html() -> Option<Vec<u8>> {
    let html = String::from_utf8(asset("/index.html")?).ok()?;
    let tag = r#"<script src="/crew-web.js"></script>"#;
    let out = match html.find("<script") {
        Some(at) => format!("{}{tag}{}", &html[..at], &html[at..]),
        None => html.replacen("</head>", &format!("{tag}</head>"), 1),
    };
    Some(out.into_bytes())
}

// ---------------------------------------------------------------- requests

type Reply = Response<std::io::Cursor<Vec<u8>>>;

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid header")
}

fn json_reply(code: u16, v: &Value) -> Reply {
    Response::from_data(serde_json::to_vec(v).unwrap_or_default())
        .with_status_code(code)
        .with_header(header("Content-Type", "application/json"))
        .with_header(header("Cache-Control", "no-store"))
}

/// Below this a reply goes as it is: gzip would save next to nothing.
const GZIP_FROM: usize = 1024;

/// A command's answer, gzipped when the phone takes it and it is worth it. A
/// chat page is a few hundred KB of JSON, asked for every couple of seconds
/// over Tailscale, and JSON shrinks to a tenth or so.
fn json_reply_packed(v: &Value, gzip: bool) -> Reply {
    let body = serde_json::to_vec(v).unwrap_or_default();
    let packed = (gzip && body.len() >= GZIP_FROM).then(|| gzip_bytes(&body)).flatten();
    let reply = match packed {
        Some(packed) => Response::from_data(packed).with_header(header("Content-Encoding", "gzip")),
        None => Response::from_data(body),
    };
    reply
        .with_status_code(200)
        .with_header(header("Content-Type", "application/json"))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("Vary", "Accept-Encoding"))
}

fn gzip_bytes(body: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    enc.write_all(body).ok()?;
    enc.finish().ok()
}

/// The request says it reads gzip (`Accept-Encoding: gzip`, not `gzip;q=0`).
fn accepts_gzip(req: &Request) -> bool {
    takes_gzip(request_header(req, "Accept-Encoding"))
}

fn takes_gzip(accept: Option<&str>) -> bool {
    accept.is_some_and(|v| {
        v.split(',').any(|part| {
            let mut bits = part.split(';').map(str::trim);
            let name = bits.next().unwrap_or_default();
            let refused = bits.any(|b| b.replace(' ', "") == "q=0" || b.replace(' ', "") == "q=0.0");
            (name.eq_ignore_ascii_case("gzip") || name == "*") && !refused
        })
    })
}

fn error(code: u16, msg: &str) -> Reply {
    json_reply(code, &json!({ "error": msg }))
}

fn request_header<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

fn cookie_token(req: &Request) -> Option<String> {
    let raw = request_header(req, "Cookie")?;
    raw.split(';').find_map(|part| {
        let (k, v) = part.trim().split_once('=')?;
        (k == COOKIE).then(|| v.to_string())
    })
}

fn query(url: &str, key: &str) -> Option<String> {
    let q = url.split_once('?')?.1;
    q.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

/// A path or address with its `%XX` escapes undone; `+` stays.
pub(crate) fn percent_decode_path(s: &str) -> String {
    percent_decode(&s.replace('+', "%2B"))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => match s.get(i + 1..i + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                Some(b) => {
                    out.push(b);
                    i += 2;
                }
                None => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A request for this server by a name it answers to. Anything else is a
/// page elsewhere pointing a browser at it (DNS rebinding).
fn host_allowed(host: Option<&str>) -> bool {
    let Some(host) = host else {
        return false;
    };
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.rsplit_once(':').map_or(host, |(h, _)| h)
    };
    if matches!(name, "localhost" | "127.0.0.1" | "::1") {
        return true;
    }
    if let Ok(ip) = name.parse::<IpAddr>() {
        return state()
            .lock()
            .map(|st| st.bound.iter().any(|a| a.ip() == ip))
            .unwrap_or(false);
    }
    known_tailnet()
        .and_then(|t| t.dns)
        .is_some_and(|dns| dns.eq_ignore_ascii_case(name))
}

fn peer_check(addr: Option<&SocketAddr>) -> PeerCheck {
    let Some(addr) = addr else {
        return PeerCheck::No;
    };
    let ip = match addr.ip() {
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
        ip => ip,
    };
    if ip.is_loopback() {
        return PeerCheck::Yes;
    }
    if is_tailnet_ip(&ip) {
        tailnet_peer_check(ip)
    } else {
        PeerCheck::No
    }
}

/// The device cookie as the server sets it. Sent again when a paired phone
/// opens the app, so a year runs from the last visit, not from pairing.
fn device_cookie(token: &str, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={DEVICE_MAX_AGE}{secure}")
}

/// The header only the app's own pages put on a request that changes
/// something. A page elsewhere cannot add it without a CORS preflight, which
/// this server never answers, so a forged form or fetch never gets through.
pub(crate) const APP_HEADER: &str = "X-Crew";

/// Whether a request that changes something came from this server's own
/// page: not from another site (or another port on the same host) riding the
/// device cookie. `Err` is why it was refused.
fn own_page_write(
    origin: Option<&str>,
    fetch_site: Option<&str>,
    app_header: Option<&str>,
    content_type: Option<&str>,
    host: Option<&str>,
    secure: bool,
    upload: bool,
) -> Result<(), &'static str> {
    if let Some(site) = fetch_site {
        if !site.eq_ignore_ascii_case("same-origin") {
            return Err("not from this page");
        }
    }
    if let Some(origin) = origin {
        let scheme = if secure { "https" } else { "http" };
        let own = host.map(|h| format!("{scheme}://{h}"));
        if !own.is_some_and(|own| own.eq_ignore_ascii_case(origin.trim_end_matches('/'))) {
            return Err("not from this page");
        }
    }
    if app_header.map(str::trim) != Some("1") {
        return Err("not from the app");
    }
    let kind = content_type
        .and_then(|c| c.split(';').next())
        .map(|c| c.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let want = if upload { "application/octet-stream" } else { "application/json" };
    if kind != want {
        return Err("wrong content type");
    }
    Ok(())
}

/// Whether a rejected request is worth a line in the log now: once in ten
/// minutes for each peer and reason, so a phone that retries does not fill it.
fn should_log_unauthorized(
    seen: &mut HashMap<String, Instant>,
    key: &str,
    now: Instant,
) -> bool {
    seen.retain(|_, at| now.duration_since(*at) < Duration::from_secs(600));
    if seen.contains_key(key) {
        return false;
    }
    seen.insert(key.to_string(), now);
    true
}

/// Why a phone was told to connect again, for the log: it sent no device
/// cookie (a new browser or home screen app, or another address, which keeps
/// its own cookies), or one this Mac does not know.
fn note_unauthorized(req: &Request, token: Option<&str>) {
    let reason = if token.is_none() { "no device cookie" } else { "unknown device token" };
    let from = req
        .remote_addr()
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|| "?".into());
    let host = request_header(req, "Host").unwrap_or("?").to_string();
    let key = format!("{from}|{reason}|{host}");
    let log = state()
        .lock()
        .map(|mut st| should_log_unauthorized(&mut st.unauthorized, &key, Instant::now()))
        .unwrap_or(false);
    if log {
        eprintln!(
            "[crew] mobile: asked {from} to connect again ({reason}; host {host}; {} devices known)",
            load_devices().len()
        );
    }
}

fn handle(mut req: Request) {
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("/").to_string();
    let method = req.method().clone();
    let check = peer_check(req.remote_addr());
    if check == PeerCheck::No {
        let _ = req.respond(error(403, "not this Mac's Tailscale user"));
        return;
    }
    if check == PeerCheck::Unknown {
        let is_pair = path == "/api/pair";
        let is_api = path.starts_with("/api/");
        let paired = is_api
            && !is_pair
            && cookie_token(&req).and_then(|t| device_for(&t)).is_some();
        if !admitted(check, is_api, is_pair, paired) {
            let _ = req.respond(error(403, "Tailscale did not say whose device this is; try again in a moment"));
            return;
        }
    }
    if !host_allowed(request_header(&req, "Host")) {
        let _ = req.respond(error(421, "unknown host"));
        return;
    }
    // Everything that changes something is a POST under /api/: it has to come
    // from this server's own page.
    if path.starts_with("/api/") && method == Method::Post {
        let refused = own_page_write(
            request_header(&req, "Origin"),
            request_header(&req, "Sec-Fetch-Site"),
            request_header(&req, APP_HEADER),
            request_header(&req, "Content-Type"),
            request_header(&req, "Host"),
            req.secure(),
            path == "/api/upload",
        );
        if let Err(why) = refused {
            let _ = req.respond(error(403, why));
            return;
        }
    }
    if path == "/api/pair" && method == Method::Post {
        let reply = pair_request(&mut req);
        let _ = req.respond(reply);
        return;
    }
    if path.starts_with("/api/") {
        let token = cookie_token(&req);
        let device = token.as_deref().map_or(Err(NoDevice::Unknown), device_or_why);
        let device = match device {
            Ok(device) => device,
            Err(NoDevice::Unknown) => {
                note_unauthorized(&req, token.as_deref());
                let _ = req.respond(error(401, "connect this device first"));
                return;
            }
            Err(NoDevice::Expired) => {
                // The phone says why, and how to connect again.
                let _ = req.respond(json_reply(
                    401,
                    &json!({ "error": "this device was not used for 30 days; connect it again", "reason": "expired" }),
                ));
                return;
            }
        };
        if path == "/api/session" {
            let mut reply = json_reply(200, &json!({ "device": device.name }));
            if let Some(token) = token.as_deref() {
                reply = reply.with_header(header("Set-Cookie", &device_cookie(token, req.secure())));
            }
            let _ = req.respond(reply);
            return;
        }
        if let Some(what) = path.strip_prefix("/api/push/") {
            if method != Method::Post {
                let _ = req.respond(error(405, "POST"));
                return;
            }
            let reply = push_request(&mut req, what, &device);
            let _ = req.respond(reply);
            return;
        }
        if let Some(cmd) = path.strip_prefix("/api/invoke/") {
            if method != Method::Post {
                let _ = req.respond(error(405, "POST"));
                return;
            }
            let gzip = accepts_gzip(&req);
            let reply = invoke_request(&mut req, cmd, gzip);
            let _ = req.respond(reply);
            return;
        }
        if path == "/api/upload" && method == Method::Post {
            let reply = upload_request(&mut req, &url);
            let _ = req.respond(reply);
            return;
        }
        if path == "/api/file" && method == Method::Get {
            file_request(req, &url);
            return;
        }
        let _ = req.respond(error(404, "no such endpoint"));
        return;
    }
    if method != Method::Get && method != Method::Head {
        let _ = req.respond(error(405, "GET"));
        return;
    }
    let _ = req.respond(static_reply(&path));
}

/// Web notifications for the device making the request: they belong to that
/// device, so they are not window commands.
fn push_request(req: &mut Request, what: &str, device: &Device) -> Reply {
    let body = match read_body(req, 16 * 1024) {
        Ok(b) => b,
        Err(reply) => return reply,
    };
    let args: Value = if body.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(err) => return error(400, &format!("bad JSON: {err}")),
        }
    };
    let state = |id: &str| {
        let push = device_push(id);
        json!({
            "key": crate::webpush::public_key().ok(),
            "subscribed": push.is_some(),
            "endpoint": push.as_ref().map(|p| p.sub.endpoint.clone()),
            "preview": push.as_ref().is_none_or(|p| p.preview),
            "enabled": push.as_ref().is_none_or(|p| p.enabled),
            "notifications": crate::paths::notifications_enabled(),
        })
    };
    let done = match what {
        "state" => Ok(()),
        "subscribe" => {
            // The browser's own PushSubscription JSON: endpoint and keys.
            let sub = crate::webpush::Subscription {
                endpoint: args["subscription"]["endpoint"].as_str().unwrap_or_default().to_string(),
                p256dh: args["subscription"]["keys"]["p256dh"].as_str().unwrap_or_default().to_string(),
                auth: args["subscription"]["keys"]["auth"].as_str().unwrap_or_default().to_string(),
            };
            push_subscribe(&device.id, sub, args["preview"].as_bool().unwrap_or(true))
        }
        "unsubscribe" => push_unsubscribe(&device.id),
        "preview" => push_preview(&device.id, args["preview"].as_bool().unwrap_or(true)),
        "test" => crate::webpush::send_test(&device.id),
        _ => return error(404, "no such push action"),
    };
    match done {
        Ok(()) => json_reply(200, &state(&device.id)),
        Err(err) => error(400, &err.to_string()),
    }
}

fn static_reply(path: &str) -> Reply {
    if path == "/crew-web.js" {
        return Response::from_data(b"window.__CREW_WEB__ = true;\n".to_vec())
            .with_header(header("Content-Type", "text/javascript; charset=utf-8"))
            .with_header(header("Cache-Control", "no-store"));
    }
    let clean = path.split('#').next().unwrap_or("/");
    let is_index = clean == "/" || clean == "/index.html";
    let found = if is_index { None } else { asset(clean) };
    // Unknown paths without an extension are the app's own; they get the app.
    let (body, ctype, cache) = match found {
        // The browser checks the notification worker for a new copy each
        // time; it holds no app, so nothing old is served from it.
        Some(b) if clean == "/push-sw.js" => (b, content_type(Path::new(clean)), "no-cache"),
        Some(b) => (b, content_type(Path::new(clean)), "public, max-age=3600"),
        None if is_index || !clean.rsplit('/').next().unwrap_or("").contains('.') => {
            match index_html() {
                Some(b) => (b, "text/html; charset=utf-8", "no-store"),
                None => return error(503, "this build has no web UI"),
            }
        }
        None => return error(404, "not found"),
    };
    Response::from_data(body)
        .with_header(header("Content-Type", ctype))
        .with_header(header("Cache-Control", cache))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        // No other page may hold the app in a frame and steer taps on it.
        .with_header(header("Content-Security-Policy", NO_FRAMING))
        .with_header(header("X-Frame-Options", "DENY"))
}

/// The CSP that keeps every page here out of another site's frame.
const NO_FRAMING: &str = "frame-ancestors 'none'";

fn read_body(req: &mut Request, limit: u64) -> Result<Vec<u8>, Reply> {
    if req.body_length().is_some_and(|n| n as u64 > limit) {
        return Err(error(413, "too large"));
    }
    let mut buf = Vec::new();
    let mut reader = req.as_reader().take(limit + 1);
    if reader.read_to_end(&mut buf).is_err() {
        return Err(error(400, "could not read the body"));
    }
    if buf.len() as u64 > limit {
        return Err(error(413, "too large"));
    }
    Ok(buf)
}

fn pair_request(req: &mut Request) -> Reply {
    let body = match read_body(req, 4096) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let code = v["code"].as_str().unwrap_or("");
    let ua = request_header(req, "User-Agent").unwrap_or("");
    let name = v["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(40).collect())
        .unwrap_or_else(|| device_name(ua));
    let old = cookie_token(req);
    let password = v["password"].as_str();
    let addr = req.remote_addr().map(|a| a.ip());
    match pair_with(code, &name, old.as_deref(), password, addr) {
        Ok(token) => json_reply(200, &json!({ "device": name }))
            .with_header(header("Set-Cookie", &device_cookie(&token, req.secure()))),
        Err(PairError::Wrong) => error(403, "wrong or expired code"),
        Err(PairError::NeedPassword) => json_reply(401, &json!({ "error": "password needed", "password": "needed" })),
        Err(PairError::WrongPassword(wait)) => json_reply(
            401,
            &json!({ "error": "wrong password", "password": "wrong", "retryAfter": wait.as_secs() }),
        ),
        Err(PairError::PasswordWait(wait)) => json_reply(
            429,
            &json!({ "error": "too many wrong passwords", "password": "wait", "retryAfter": wait.as_secs().max(1) }),
        ),
        Err(PairError::Locked) => error(429, "too many wrong codes; make a new one on the Mac"),
        Err(PairError::Unreadable) => error(
            500,
            "the list of connected devices could not be read; nothing was changed",
        ),
        Err(PairError::NoRandom) => error(500, "the Mac gave no random bytes for a token; try again"),
    }
}

fn invoke_request(req: &mut Request, cmd: &str, gzip: bool) -> Reply {
    let body = match read_body(req, UPLOAD_LIMIT * 2) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let args: Value = if body.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(err) => return error(400, &format!("arguments are not JSON: {err}")),
        }
    };
    match run_command(cmd, args) {
        Some(Ok(v)) => json_reply_packed(&v, gzip),
        Some(Err(msg)) => error(500, &msg),
        None => error(404, &format!("unknown command {cmd}")),
    }
}

/// A window command, run for the phone. The ones that need the window, or
/// that would open something on the Mac, answer for the web instead.
pub fn run_command(cmd: &str, args: Value) -> Option<Result<Value, String>> {
    match cmd {
        // The phone has no dock or menu bar of this Mac's to change.
        // A phone is not the Mac's window: it neither has a dock nor stands
        // in front of the Mac.
        "set_dock_badge" | "set_escape_layer" | "set_window_active" => Some(Ok(Value::Null)),
        // The Crew running on this Mac. The phone shows it, and one more line
        // when the page it received is a different version. Not a window
        // command, so it is not in the generated dispatch table.
        "app_version" => Some(Ok(json!(env!("CARGO_PKG_VERSION")))),
        "set_locale" => {
            let locale = args["locale"].as_str().unwrap_or("ko");
            crate::paths::write_locale(locale);
            Some(Ok(Value::Null))
        }
        // What a dropped path is: the phone learns nothing of a place files
        // are not shown from.
        "path_kinds" => {
            let paths: Vec<String> = serde_json::from_value(args["paths"].clone()).unwrap_or_default();
            let kinds: Vec<&str> = paths
                .iter()
                .map(|p| {
                    let path = crate::paths::expand_tilde(p.trim());
                    if file_state(&path) == FileState::Blocked {
                        "missing"
                    } else {
                        crate::desktop::path_kinds(vec![p.clone()]).into_iter().next().unwrap_or("missing")
                    }
                })
                .collect();
            Some(Ok(serde_json::json!(kinds)))
        }
        // Saved values in the Mac's files are looked for and masked there.
        "sweep_find" | "sweep_mask" | "sweep_cancel" | "sweep_open" => {
            Some(Err("only the Crew window on this computer does that".into()))
        }
        "pick_folder" | "open_path" | "reveal_path" | "open_url" | "relaunch_app" => Some(Err(format!(
            "{cmd} opens something on the Mac and is not available from the phone"
        ))),
        _ => crate::web_dispatch::dispatch(cmd, args),
    }
}

/// An upload as the raw bytes with `?name=`, or as `multipart/form-data`
/// with the file in its first file part (a browser `FormData`).
fn upload_request(req: &mut Request, url: &str) -> Reply {
    let ctype = request_header(req, "Content-Type")
        .unwrap_or("")
        .to_string();
    let body = match read_body(req, UPLOAD_LIMIT + 64 * 1024) {
        Ok(b) => b,
        Err(r) => return r,
    };
    let (name, bytes) = if ctype
        .to_ascii_lowercase()
        .starts_with("multipart/form-data")
    {
        match multipart_file(&ctype, &body) {
            Some((name, bytes)) => (name, bytes.to_vec()),
            None => return error(400, "no file in the form"),
        }
    } else {
        (query(url, "name").unwrap_or_else(|| "upload".into()), body)
    };
    if bytes.len() as u64 > UPLOAD_LIMIT {
        return error(413, "too large");
    }
    let name = query(url, "name").unwrap_or(name);
    match save_bytes(&name, &bytes) {
        Ok(path) => json_reply(200, &json!({ "path": path })),
        Err(err) => error(500, &err.to_string()),
    }
}

/// The first part of a `multipart/form-data` body that carries a file: its
/// file name and its bytes.
fn multipart_file<'a>(ctype: &str, body: &'a [u8]) -> Option<(String, &'a [u8])> {
    let boundary = ctype
        .split(';')
        .map(str::trim)
        .find_map(|p| p.strip_prefix("boundary="))?
        .trim_matches('"');
    let delim = format!("--{boundary}");
    let delim = delim.as_bytes();
    let find = |hay: &[u8], needle: &[u8], from: usize| -> Option<usize> {
        hay.get(from..)?
            .windows(needle.len())
            .position(|w| w == needle)
            .map(|i| i + from)
    };
    let mut at = find(body, delim, 0)?;
    loop {
        let start = at + delim.len();
        if body.get(start..start + 2) == Some(b"--") {
            return None;
        }
        let head_end = find(body, b"\r\n\r\n", start)?;
        let head = String::from_utf8_lossy(&body[start..head_end]).to_string();
        let data_start = head_end + 4;
        let next = find(body, delim, data_start)?;
        // The part ends with CRLF before the next delimiter.
        let data_end = next.saturating_sub(2).max(data_start);
        let disposition = head
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("content-disposition"))
            .unwrap_or("");
        if let Some(name) = disposition
            .split(';')
            .map(str::trim)
            .find_map(|p| p.strip_prefix("filename="))
        {
            let name = name.trim_matches('"').to_string();
            return Some((
                if name.is_empty() {
                    "upload".into()
                } else {
                    name
                },
                &body[data_start..data_end],
            ));
        }
        at = next;
    }
}

/// Like the window's `save_upload`, from raw bytes.
pub fn save_bytes(name: &str, bytes: &[u8]) -> anyhow::Result<String> {
    save_bytes_as(&crate::paths::safe_agent_id(name), bytes)
}

/// `save_bytes` under a file name Crew made itself, kept as it is.
pub(crate) fn save_bytes_as(name: &str, bytes: &[u8]) -> anyhow::Result<String> {
    let dir = crate::paths::home_dir().join("uploads");
    fs::create_dir_all(&dir)?;
    let stamp = crate::paths::utc_timestamp();
    let path = crate::paths::write_new_file(&dir, &stamp, name, bytes)?;
    Ok(path.to_string_lossy().into_owned())
}

/// For a file under `uploads/asks` that is not a picture or a PDF, its name
/// as `Content-Disposition` wants it (percent-encoded); None for the rest.
fn attached_download(real: &Path) -> Option<String> {
    let asks = crate::ask_images::asks_dir().canon().ok()?;
    if !real.starts_with(&asks) {
        return None;
    }
    let ext = real.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "pdf") {
        return None;
    }
    let name = real.file_name()?.to_string_lossy().into_owned();
    Some(
        name.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect(),
    )
}

fn file_request(req: Request, url: &str) {
    let Some(raw) = query(url, "path") else {
        let _ = req.respond(error(400, "path is required"));
        return;
    };
    // The window sends a path as a bot wrote it, `~/…` included. `%20` is the
    // file with a space when nothing is named with the percent spelling.
    // Decode once, from this path. `file_allowed` decodes from it too, so
    // `%2520` is not decoded a second time into a space.
    let asked = crate::paths::expand_tilde(&raw);
    let chosen = choose_local_path(&asked);
    // A picture or video under a hidden folder is served from Crew's copy.
    let Some(real) = file_allowed(&asked).or_else(|| crate::hidden_media::shown_path(&chosen).ok()) else {
        let _ = req.respond(error(404, "not found"));
        return;
    };
    let Ok(mut file) = fs::File::open(&real) else {
        let _ = req.respond(error(404, "not found"));
        return;
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let range = request_header(&req, "Range").and_then(|h| parse_range(h, len));
    let (status, start, count) = match range {
        Some((a, b)) => (206, a, b - a + 1),
        None => (200, 0, len),
    };
    if start > 0 && file.seek(SeekFrom::Start(start)).is_err() {
        let _ = req.respond(error(500, "seek failed"));
        return;
    }
    let mut headers = vec![
        header("Content-Type", content_type(&real)),
        header("Accept-Ranges", "bytes"),
        header("Cache-Control", "private, max-age=300"),
        header("X-Content-Type-Options", "nosniff"),
        // A file shown from here never runs script, whatever it holds.
        header("Content-Security-Policy", "default-src 'none'; img-src 'self' data:; media-src 'self'; style-src 'unsafe-inline'; sandbox; frame-ancestors 'none'"),
        header("X-Frame-Options", "DENY"),
    ];
    // A file a user attached to an answer is handed over, not shown: only a
    // picture or a PDF opens in the browser, never a page or an SVG on its own.
    if let Some(name) = attached_download(&real) {
        headers.push(header("Content-Disposition", &format!("attachment; filename*=UTF-8''{name}")));
    }
    if status == 206 {
        headers.push(header(
            "Content-Range",
            &format!("bytes {start}-{}/{len}", start + count - 1),
        ));
    }
    let reply = Response::new(
        StatusCode(status),
        headers,
        file.take(count),
        Some(count as usize),
        None,
    );
    let _ = req.respond(reply);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths;

    /// The phone E2E's daemon is reached from this Mac alone. Mobile access
    /// as the user turns it on also listens on the Tailscale IPv4 address.
    #[test]
    fn a_remembered_file_state_is_judged_again_when_the_file_changes() {
        let _home = crate::paths::testing::temp_home("web");
        let dir = std::env::temp_dir().join(format!("cw-remembered-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        assert_eq!(file_state_remembered(&file), FileState::Missing);
        std::fs::write(&file, "a").unwrap();
        assert_eq!(file_state_remembered(&file), FileState::Exists);
        assert_eq!(file_state_remembered(&file), FileState::Exists);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(file_state_remembered(&file), FileState::Missing);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loopback_only_listens_on_127_0_0_1_alone() {
        let ts: Vec<IpAddr> = vec!["100.111.145.71".parse().unwrap(), "fd7a::1".parse().unwrap()];
        let lo = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 47899);
        assert_eq!(listen_addrs(47899, &[]), [lo]);
        assert_eq!(
            listen_addrs(47899, &ts),
            [lo, "100.111.145.71:47899".parse().unwrap()]
        );
        let on = Settings {
            enabled: true,
            port: Some(47899),
            loopback: true,
            ..Default::default()
        };
        assert_eq!(wanted(&on), [lo]);
    }

    #[test]
    fn loopback_is_read_from_mobile_json_and_left_out_when_off() {
        paths::testing::with_home("web-loopback", || {
            fs::write(settings_path(), br#"{"enabled":true,"port":47899,"loopback":true}"#).unwrap();
            assert!(load_settings().loopback);
            save_settings(&Settings {
                enabled: true,
                port: None,
                loopback: false,
                ..Default::default()
            })
            .unwrap();
            let raw = fs::read_to_string(settings_path()).unwrap();
            assert!(!raw.contains("loopback"), "{raw}");
        });
    }

    #[test]
    fn a_code_pairs_once_and_wrong_codes_run_out() {
        paths::testing::with_home("web-pair", || {
            save_settings(&Settings {
                enabled: true,
                port: Some(0),
                loopback: true,
                ..Default::default()
            })
            .unwrap();
            let made = new_pair_code().unwrap();
            let code = made["code"].as_str().unwrap().to_string();
            assert_eq!(code.len(), 6);
            assert!(made["qrSvg"].as_str().unwrap().contains("<svg"));
            assert_eq!(pair("000000x", "iPhone"), Err(PairError::Wrong));
            let token = pair(&code, "iPhone").unwrap();
            assert_eq!(device_for(&token).unwrap().name, "iPhone");
            assert!(device_for("nope").is_none());
            assert_eq!(
                pair(&code, "again"),
                Err(PairError::Wrong),
                "a code is used once"
            );
            let stored = fs::read_to_string(devices_path()).unwrap();
            assert!(!stored.contains(&token), "only the hash is kept");

            let code = new_pair_code().unwrap()["code"]
                .as_str()
                .unwrap()
                .to_string();
            for _ in 0..PAIR_TRIES {
                let _ = pair("999999x", "x");
            }
            assert_eq!(
                pair(&code, "late"),
                Err(PairError::Wrong),
                "the code ran out of tries"
            );

            let id = load_devices()[0].id.clone();
            revoke(&id).unwrap();
            assert!(device_for(&token).is_none(), "a removed device is out");

            // Not used for 30 days: refused as expired, and let go.
            let code = new_pair_code().unwrap()["code"].as_str().unwrap().to_string();
            let idle = pair(&code, "iPad").unwrap();
            let mut list = load_devices();
            list[0].last_seen = now_secs() - DEVICE_IDLE_LIMIT + 3600;
            save_devices(&list).unwrap();
            assert!(device_or_why(&idle).is_ok(), "29 days is still in");
            let mut list = load_devices();
            list[0].last_seen = now_secs() - DEVICE_IDLE_LIMIT - 1;
            save_devices(&list).unwrap();
            assert_eq!(device_or_why(&idle).unwrap_err(), NoDevice::Expired);
            assert!(load_devices().is_empty(), "the expired device is gone");
            assert_eq!(device_or_why(&idle).unwrap_err(), NoDevice::Unknown);
            stop_all();
        });
    }

    /// With a password set, a right code alone does not connect: the phone is
    /// asked for the password, the code waits for it, and only both give a
    /// token. Phones already connected stay unless asked to go.
    #[test]
    fn a_password_stands_beside_the_code() {
        paths::testing::with_home("web-pair-password", || {
            save_settings(&Settings { enabled: true, port: Some(0), loopback: true, ..Default::default() }).unwrap();
            let code = || new_pair_code().unwrap()["code"].as_str().unwrap().to_string();
            let before = pair(&code(), "old iPhone").unwrap();
            assert_eq!(status()["password"], false);

            set_password(Some("open sesame"), true, false).unwrap();
            assert_eq!(status()["password"], true);
            assert!(device_for(&before).is_some(), "a phone already connected stays");
            let ip: IpAddr = "100.64.0.7".parse().unwrap();
            let c = code();
            assert_eq!(pair_with(&c, "iPad", None, None, Some(ip)), Err(PairError::NeedPassword));
            assert_eq!(pair_with(&c, "iPad", None, Some(""), Some(ip)), Err(PairError::NeedPassword));
            assert_eq!(
                pair_with(&c, "iPad", None, Some("nope"), Some(ip)),
                Err(PairError::WrongPassword(Duration::ZERO))
            );
            // A wrong code is a wrong code, whatever the password.
            assert_eq!(pair_with("000000x", "iPad", None, Some("open sesame"), Some(ip)), Err(PairError::Wrong));
            // The code waited for the password.
            let token = pair_with(&c, "iPad", None, Some("open sesame"), Some(ip)).unwrap();
            assert_eq!(device_for(&token).unwrap().name, "iPad");
            assert_eq!(pair_with(&c, "again", None, Some("open sesame"), Some(ip)), Err(PairError::Wrong), "used once");
            // Reconnecting after the token ran out asks for it too.
            assert_eq!(pair_with(&code(), "iPad", Some(&token), None, Some(ip)), Err(PairError::NeedPassword));

            // Changing it can disconnect every phone.
            set_password(Some("new password"), true, true).unwrap();
            assert!(load_devices().is_empty());
            assert!(device_for(&before).is_none() && device_for(&token).is_none());

            // Off: the code alone connects again, and the password is kept.
            set_password(None, false, false).unwrap();
            assert_eq!((status()["password"].clone(), status()["passwordSaved"].clone()), (json!(false), json!(true)));
            assert!(pair_with(&code(), "Android", None, None, Some(ip)).is_ok());
            // On again: the same password, no new one.
            set_password(None, true, false).unwrap();
            assert_eq!(status()["password"], true);
            let c = code();
            assert_eq!(pair_with(&c, "Pixel", None, None, Some(ip)), Err(PairError::NeedPassword));
            assert!(pair_with(&c, "Pixel", None, Some("new password"), Some(ip)).is_ok());
            set_password(None, false, false).unwrap();
            assert!(set_password(Some("short"), true, false).is_err());
            stop_all();
        });
    }

    /// A phone reached any file through the window commands: `read_text_file`
    /// read `~/.ssh` before anything looked at the path. Every command that
    /// reads a file, or says whether one is there, now keeps `/api/file`'s rule,
    /// from the window and from the phone alike.
    #[cfg(unix)]
    #[test]
    fn window_commands_read_only_what_the_file_rule_shows() {
        paths::testing::with_home("web-guard", || {
            let root = std::env::temp_dir().join(format!("crew-guard-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let ok = root.join("work/src/main.rs");
            let ssh = root.join(".ssh/id_ed25519");
            let aws = root.join("proj/.aws/credentials");
            let keychain = root.join("Library/Keychains/login.keychain-db");
            for f in [&ok, &ssh, &aws, &keychain] {
                fs::create_dir_all(f.parent().unwrap()).unwrap();
                fs::write(f, "secret\n").unwrap();
            }
            fs::write(&ok, "fn main() {}\n").unwrap();
            // Links that lead into a refused place, or out of the allowed ones.
            let to_key = root.join("work/key.txt");
            let to_etc = root.join("work/hosts.txt");
            std::os::unix::fs::symlink(&ssh, &to_key).unwrap();
            std::os::unix::fs::symlink("/etc/hosts", &to_etc).unwrap();
            let s = |p: &std::path::Path| p.display().to_string();
            let refused = [s(&ssh), s(&aws), s(&keychain), s(&to_key), s(&to_etc), "/etc/hosts".to_string()];

            // The window.
            let read = crate::desktop::read_text_file(s(&ok), None, None).expect("a file in a work folder");
            assert_eq!(read.text, "fn main() {}\n");
            assert!(crate::desktop::file_stamp(s(&ok), None, None).exists);
            for path in &refused {
                let err = crate::desktop::read_text_file(path.clone(), None, None).unwrap_err();
                assert!(err.starts_with("blocked") || err.starts_with("not found"), "{path}: {err}");
                assert!(!err.contains("secret"), "{path}");
                assert!(!crate::desktop::file_stamp(path.clone(), None, None).exists, "{path}");
                let saved = crate::desktop::save_to_downloads(Some(path.clone()), "x".into(), None);
                assert!(saved.unwrap_err().starts_with("blocked"), "{path}");
            }
            // A relative path found under the bot's folder keeps the rule too.
            let near = crate::desktop::read_text_file(s(&root.join("nope/id_ed25519")), Some(s(&root)), Some("id_ed25519".into()));
            assert!(near.is_err(), "the key is not found from the bot's folder");

            // The phone, through the same dispatch `/api/invoke` uses.
            let read = run_command("read_text_file", serde_json::json!({ "path": s(&ok) })).unwrap().unwrap();
            assert_eq!(read["text"], "fn main() {}\n");
            for path in &refused {
                let err = run_command("read_text_file", serde_json::json!({ "path": path })).unwrap().unwrap_err();
                assert!(!err.contains("secret"), "{path}: {err}");
                let stamp = run_command("file_stamp", serde_json::json!({ "path": path })).unwrap().unwrap();
                assert_eq!(stamp["exists"], false, "{path}");
                let saved = run_command("save_to_downloads", serde_json::json!({ "path": path, "name": "x" })).unwrap();
                assert!(saved.is_err(), "{path}");
            }
            let kinds = run_command("path_kinds", serde_json::json!({ "paths": [s(&ok), s(&root.join(".ssh")), s(&ssh)] }))
                .unwrap()
                .unwrap();
            assert_eq!(kinds, serde_json::json!(["file", "missing", "missing"]));
            // `/api/file` refuses a credentials folder that is not hidden.
            assert!(file_allowed(&keychain).is_none());
            assert!(file_allowed(&ok).is_some());
            let _ = fs::remove_dir_all(&root);
        });
    }

    /// A bot writes a space in a path as `%20`. That is the file with the space,
    /// unless a file is really named with those characters. `%2e` and `%2f` are
    /// the dot and the slash before the hidden-folder check, so they cannot
    /// point at a key folder by staying encoded.
    #[cfg(unix)]
    #[test]
    fn a_percent_encoded_local_path_names_the_file_it_spells() {
        paths::testing::with_home("web-percent", || {
            let home = paths::home_dir();
            let space = home.join("uploads/a b.png");
            let literal = home.join("uploads/a%20b.png");
            let korean = home.join("uploads/한글.png");
            let plus = home.join("uploads/a+b.png");
            let ssh = home.join(".ssh/id");
            let keys = home.join("Library/Keychains/login.keychain-db");
            fs::create_dir_all(space.parent().unwrap()).unwrap();
            fs::create_dir_all(ssh.parent().unwrap()).unwrap();
            fs::create_dir_all(keys.parent().unwrap()).unwrap();
            fs::write(&space, b"space-bytes").unwrap();
            fs::write(&korean, b"hangul").unwrap();
            fs::write(&plus, b"plus").unwrap();
            fs::write(&ssh, b"ssh-secret").unwrap();
            fs::write(&keys, b"key-secret").unwrap();

            let enc = home.join("uploads/a%20b.png");
            assert_eq!(file_allowed(&enc).as_deref(), Some(space.canon().unwrap().as_path()));
            // `%2520` is one pass: the name `%20`, not the file with a space.
            let twice = home.join("uploads/a%2520b.png");
            assert!(file_allowed(&twice).is_none(), "decoded once, the %20 file is not there");
            let twice_read = crate::files::read_text(&twice.display().to_string()).unwrap_err();
            assert!(twice_read.starts_with("not found"), "{twice_read}");
            assert!(!twice_read.contains("space-bytes"), "{twice_read}");
            // The written path is not the space file, so it is not "there".
            assert_eq!(file_state(&enc), FileState::Missing);
            let read = crate::files::read_text(&enc.display().to_string()).unwrap();
            assert_eq!(read.text, "space-bytes");

            fs::write(&literal, b"literal-bytes").unwrap();
            assert_eq!(file_allowed(&enc).as_deref(), Some(literal.canon().unwrap().as_path()));
            assert_eq!(file_state(&enc), FileState::Exists);
            assert_eq!(crate::files::read_text(&enc.display().to_string()).unwrap().text, "literal-bytes");

            let enc_ssh = home.join("%2essh/id");
            assert_eq!(file_state(&enc_ssh), FileState::Blocked);
            assert!(file_allowed(&enc_ssh).is_none());
            let err = crate::files::read_text(&enc_ssh.display().to_string()).unwrap_err();
            assert!(err.starts_with("blocked"), "{err}");
            assert!(!err.contains("ssh-secret"), "{err}");

            let climb = home.join("uploads/%2e%2e%2f%2essh%2fid");
            assert_eq!(file_state(&climb), FileState::Blocked);
            assert!(file_allowed(&climb).is_none());
            let err = crate::files::read_text(&climb.display().to_string()).unwrap_err();
            assert!(err.starts_with("blocked"), "{err}");
            assert!(!err.contains("ssh-secret"), "{err}");

            let enc_keys = home.join("Library%2FKeychains%2Flogin.keychain-db");
            assert_eq!(file_state(&enc_keys), FileState::Blocked);
            assert!(file_allowed(&enc_keys).is_none());
            let err = crate::files::read_text(&enc_keys.display().to_string()).unwrap_err();
            assert!(err.starts_with("blocked"), "{err}");
            assert!(!err.contains("key-secret"), "{err}");

            let zz = home.join("uploads/a%zz.png");
            assert!(file_allowed(&zz).is_none());
            assert_eq!(file_state(&zz), FileState::Missing);
            assert!(file_allowed(&korean).is_some());
            assert_eq!(file_allowed(&plus).as_deref(), Some(plus.canon().unwrap().as_path()));

            // A `%` before Hangul, a short escape, and `+` are not hex escapes.
            for (name, bytes) in [
                ("100%한글.png", &b"hangul-pct"[..]),
                ("a%", &b"trail"[..]),
                ("a%2", &b"one"[..]),
                ("a%+5.png", &b"plushex"[..]),
            ] {
                let file = home.join("uploads").join(name);
                fs::write(&file, bytes).unwrap();
                assert_eq!(file_allowed(&file).as_deref(), Some(file.canon().unwrap().as_path()), "{name}");
                assert_eq!(crate::files::read_text(&file.display().to_string()).unwrap().text, std::str::from_utf8(bytes).unwrap(), "{name}");
            }
            // Once the `%20` file exists, one pass of `%2520` names that file, not the space.
            assert_eq!(file_allowed(&twice).as_deref(), Some(literal.canon().unwrap().as_path()));
            assert_eq!(crate::files::read_text(&twice.display().to_string()).unwrap().text, "literal-bytes");

            // A link outside the allowed folders that points at a file inside
            // still opens. The written path has no `%`, so it is not blocked
            // before the link is followed.
            let inside = home.join("uploads/inside.png");
            fs::write(&inside, b"inside").unwrap();
            // `/tmp` and the user temp folder are allowed roots. `/private/var/tmp` is not.
            let outside = PathBuf::from(format!("/private/var/tmp/crew-pct-link-{}", std::process::id()));
            let _ = fs::remove_file(&outside);
            std::os::unix::fs::symlink(&inside, &outside).unwrap();
            let opened = file_allowed(&outside);
            let _ = fs::remove_file(&outside);
            assert_eq!(opened.as_deref(), Some(inside.canon().unwrap().as_path()));
        });
    }

    #[test]
    fn only_allowed_files_are_served() {
        paths::testing::with_home("web-file", || {
            let home = paths::home_dir();
            let ok = home.join("uploads/pic.png");
            fs::create_dir_all(ok.parent().unwrap()).unwrap();
            fs::write(&ok, b"x").unwrap();
            assert!(file_allowed(&ok).is_some());
            let hidden = home.join(".secret/key");
            fs::create_dir_all(hidden.parent().unwrap()).unwrap();
            fs::write(&hidden, b"x").unwrap();
            assert!(file_allowed(&hidden).is_none(), "a hidden folder");
            let escape = home.join("uploads/../.secret/key");
            assert!(file_allowed(&escape).is_none(), "a path that climbs out");
            assert!(
                file_allowed(Path::new("/etc/hosts")).is_none(),
                "outside the roots"
            );
            assert!(file_allowed(&home.join("uploads")).is_none(), "a folder");
            assert_eq!(
                content_type(Path::new("/manifest.webmanifest")),
                "application/manifest+json"
            );
        });
    }

    /// The Crew home holds Crew's own keys and logs next to what the chat
    /// shows. Only attachments, worktrees, remote work folders and avatars
    /// are shown from it, by `/api/file` and every window command.
    #[cfg(unix)]
    #[test]
    fn crews_own_files_are_never_shown() {
        paths::testing::with_home("web-crew-own", || {
            let home = paths::home_dir();
            let own = [
                home.join("tls/key.pem"),
                home.join("mobile-devices.json"),
                home.join("webpush-vapid.json"),
                home.join("transcripts/bot.jsonl"),
                home.join("crew.log"),
                home.join("tls/shot.png"),
            ];
            let shown = [
                home.join("uploads/pic.png"),
                home.join("uploads/asks/card.png"),
                home.join("worktrees/repo/bot/src/main.rs"),
                home.join("remote-work/srv/notes.md"),
            ];
            for f in own.iter().chain(shown.iter()) {
                fs::create_dir_all(f.parent().unwrap()).unwrap();
                fs::write(f, b"\x89PNG\r\n\x1a\n secret").unwrap();
            }
            // A link from an attachment into Crew's own part.
            let link = home.join("uploads/key.png");
            std::os::unix::fs::symlink(home.join("tls/key.pem"), &link).unwrap();
            for f in own.iter().chain([&link]) {
                assert!(file_allowed(f).is_none(), "{}", f.display());
                assert_eq!(file_state(f), FileState::Blocked, "{}", f.display());
                assert!(crate::hidden_media::shown_path(f).is_err(), "{}", f.display());
                let p = f.display().to_string();
                assert!(crate::desktop::read_text_file(p.clone(), None, None).is_err(), "{p}");
                assert!(!crate::desktop::file_stamp(p.clone(), None, None).exists, "{p}");
                let err = run_command("read_text_file", serde_json::json!({ "path": p })).unwrap().unwrap_err();
                assert!(!err.contains("secret"), "{err}");
            }
            for f in &shown {
                assert!(file_allowed(f).is_some(), "{}", f.display());
                assert_eq!(file_state(f), FileState::Exists, "{}", f.display());
            }
        });
    }

    #[test]
    fn a_form_upload_gives_its_file() {
        let body = b"--XyZ\r\nContent-Disposition: form-data; name=\"note\"\r\n\r\nhi\r\n--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a b.png\"\r\nContent-Type: image/png\r\n\r\n\x89PNG\r\nrest\r\n--XyZ--\r\n";
        let (name, bytes) = multipart_file("multipart/form-data; boundary=XyZ", body).unwrap();
        assert_eq!(name, "a b.png");
        assert_eq!(bytes, b"\x89PNG\r\nrest");
        assert!(multipart_file("multipart/form-data; boundary=XyZ", b"--XyZ--\r\n").is_none());
    }

    #[test]
    fn ranges_and_names() {
        assert_eq!(parse_range("bytes=0-9", 100), Some((0, 9)));
        assert_eq!(parse_range("bytes=90-", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=50-500", 100), Some((50, 99)));
        assert_eq!(parse_range("bytes=200-", 100), None);
        assert_eq!(percent_decode("%2Ftmp%2Fa%20b.png"), "/tmp/a b.png");
        assert_eq!(
            query("/api/file?path=%2Ftmp%2Fx&y=1", "path").as_deref(),
            Some("/tmp/x")
        );
        assert!(is_tailnet_ip(&"100.111.145.71".parse().unwrap()));
        assert!(!is_tailnet_ip(&"100.200.0.1".parse().unwrap()));
        assert!(is_tailnet_ip(&"fd7a:115c:a1e0::a935:9148".parse().unwrap()));
        assert!(host_allowed(Some("localhost:47823")));
        assert!(host_allowed(Some("127.0.0.1:47823")));
        assert!(!host_allowed(Some("evil.example:47823")));
        assert!(!host_allowed(None));
    }

    #[test]
    fn tailscale_status_names_the_owner() {
        let v: Value = serde_json::from_str(
            r#"{"Self":{"DNSName":"mac.tail1.ts.net.","TailscaleIPs":["100.111.145.71","fd7a:115c:a1e0::1"],"UserID":7},
                "User":{"7":{"LoginName":"ada@example.com"}}}"#,
        )
        .unwrap();
        let t = parse_status(&v);
        assert_eq!(t.dns.as_deref(), Some("mac.tail1.ts.net"));
        assert_eq!(t.owner.as_deref(), Some("ada@example.com"));
        assert_eq!(t.ips.len(), 2);
        // A tagged Mac has no owner to compare phones with.
        let tagged: Value = serde_json::from_str(
            r#"{"Self":{"DNSName":"mac.tail1.ts.net.","TailscaleIPs":["100.111.145.71"],"UserID":2147455555,"Tags":["tag:server"]},
                "User":{"2147455555":{"LoginName":"tagged-devices"}}}"#,
        )
        .unwrap();
        assert_eq!(parse_status(&tagged).owner, None);
    }

    #[test]
    fn the_phone_runs_window_commands_and_not_the_macs_dialogs() {
        paths::testing::with_home("web-dispatch", || {
            assert!(run_command("list_templates", json!({})).unwrap().is_ok());
            assert!(run_command("pick_folder", json!({})).unwrap().is_err());
            assert!(run_command("open_url", json!({"url": "https://x"}))
                .unwrap()
                .is_err());
            assert_eq!(
                run_command("set_dock_badge", json!({"count": 3})),
                Some(Ok(Value::Null))
            );
            assert!(run_command("no_such_command", json!({})).is_none());
            assert_eq!(
                run_command("app_version", json!({})).unwrap().unwrap(),
                json!(env!("CARGO_PKG_VERSION"))
            );
            let err = run_command("remove_template", json!({}))
                .unwrap()
                .unwrap_err();
            assert!(err.contains("argument id"), "{err}");
        });
    }

    /// `(status, headers, body)` for one request to `addr`.
    fn http(addr: SocketAddr, raw: &[u8]) -> (u16, String, Vec<u8>) {
        use std::io::Write;
        let mut conn = std::net::TcpStream::connect(addr).unwrap();
        conn.set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        conn.write_all(raw).unwrap();
        let mut out = Vec::new();
        conn.read_to_end(&mut out).unwrap();
        let split = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&out[..split]).to_string();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, head, out[split + 4..].to_vec())
    }

    fn get(addr: SocketAddr, path: &str, extra: &str) -> (u16, String, Vec<u8>) {
        http(
            addr,
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n{extra}\r\n")
                .as_bytes(),
        )
    }

    /// A write as the app's own page sends it: its header and content type.
    fn post(addr: SocketAddr, path: &str, extra: &str, body: &[u8]) -> (u16, String, Vec<u8>) {
        let kind = if path.starts_with("/api/upload") { "application/octet-stream" } else { "application/json" };
        let app = if extra.contains("Content-Type") { "X-Crew: 1\r\n".to_string() } else { format!("X-Crew: 1\r\nContent-Type: {kind}\r\n") };
        post_raw(addr, path, &format!("{app}{extra}"), body)
    }

    /// A POST with exactly the headers given, for what a page elsewhere sends.
    /// A command's answer is gzipped only when the phone reads gzip and it is
    /// big enough to be worth it, and unpacks to the same JSON.
    #[test]
    fn a_big_answer_goes_gzipped_to_a_phone_that_reads_it() {
        assert!(takes_gzip(Some("gzip, deflate, br")));
        assert!(takes_gzip(Some("br;q=1.0, GZIP;q=0.5")));
        assert!(takes_gzip(Some("*")));
        assert!(!takes_gzip(Some("gzip;q=0, br")));
        assert!(!takes_gzip(Some("br")));
        assert!(!takes_gzip(None));
        let big = json!({ "messages": vec!["작업 중인 줄이에요"; 400] });
        let raw = serde_json::to_vec(&big).unwrap();
        let packed = gzip_bytes(&raw).unwrap();
        assert!(packed.len() * 5 < raw.len(), "{} -> {}", raw.len(), packed.len());
        let mut back = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&packed[..]), &mut back).unwrap();
        assert_eq!(back, raw);
        let has_encoding = |r: &Reply| r.headers().iter().any(|h| h.field.equiv("Content-Encoding"));
        assert!(has_encoding(&json_reply_packed(&big, true)));
        assert!(!has_encoding(&json_reply_packed(&big, false)));
        assert!(!has_encoding(&json_reply_packed(&json!({ "ok": true }), true)));
    }

    fn post_raw(addr: SocketAddr, path: &str, extra: &str, body: &[u8]) -> (u16, String, Vec<u8>) {
        let mut raw = format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n{extra}\r\n",
            body.len()
        )
        .into_bytes();
        raw.extend_from_slice(body);
        http(addr, &raw)
    }

    /// A write that did not come from this server's own page is refused:
    /// another origin (another port on the same host too), a cross-site
    /// fetch, a missing app header, a form's content type.
    #[test]
    fn own_page_write_refuses_what_another_page_sends() {
        let ok = |origin: Option<&str>, site: Option<&str>, app: Option<&str>, kind: Option<&str>| {
            own_page_write(origin, site, app, kind, Some("crew.tailnet.ts.net:47824"), true, false)
        };
        let json = Some("application/json");
        assert!(ok(Some("https://crew.tailnet.ts.net:47824"), Some("same-origin"), Some("1"), json).is_ok());
        assert!(ok(None, None, Some("1"), Some("application/json; charset=utf-8")).is_ok());
        // Another site, or the same host on another port or scheme.
        assert!(ok(Some("https://evil.example"), None, Some("1"), json).is_err());
        assert!(ok(Some("https://crew.tailnet.ts.net:8080"), None, Some("1"), json).is_err());
        assert!(ok(Some("http://crew.tailnet.ts.net:47824"), None, Some("1"), json).is_err());
        assert!(ok(Some("null"), None, Some("1"), json).is_err());
        // No Origin, but the browser says it came from elsewhere.
        assert!(ok(None, Some("cross-site"), Some("1"), json).is_err());
        assert!(ok(None, Some("same-site"), Some("1"), json).is_err());
        // What a form or a plain fetch can send without a preflight.
        assert!(ok(None, None, None, json).is_err());
        assert!(ok(None, None, Some("1"), Some("text/plain")).is_err());
        assert!(ok(None, None, Some("1"), Some("application/x-www-form-urlencoded")).is_err());
        assert!(ok(None, None, Some("1"), None).is_err());
        // An upload is the file's bytes.
        let up = |kind: &str| own_page_write(None, None, Some("1"), Some(kind), Some("localhost"), false, true);
        assert!(up("application/octet-stream").is_ok());
        assert!(up("multipart/form-data; boundary=x").is_err());
    }

    /// The device cookie is Secure when it goes out over https.
    #[test]
    fn the_device_cookie_is_secure_over_https() {
        let plain = device_cookie("t", false);
        let tls = device_cookie("t", true);
        for c in [&plain, &tls] {
            assert!(c.contains("HttpOnly") && c.contains("SameSite=Strict"), "{c}");
        }
        assert!(!plain.contains("Secure"));
        assert!(tls.ends_with("; Secure"));
    }

    /// A phone's whole first visit, over a real socket: the app, pairing,
    /// a command, a file, an upload.
    #[test]
    fn a_phone_pairs_and_runs_the_app() {
        paths::testing::with_home("web-e2e", || {
            let dist = paths::home_dir().join("dist");
            fs::create_dir_all(dist.join("assets")).unwrap();
            fs::write(
                dist.join("index.html"),
                "<html><head><script src=\"/assets/app.js\"></script></head></html>",
            )
            .unwrap();
            fs::write(dist.join("assets/app.js"), "console.log(1)").unwrap();
            std::env::set_var("CREW_WEB_DIST", &dist);
            save_settings(&Settings {
                enabled: true,
                port: Some(0),
                loopback: true,
                ..Default::default()
            })
            .unwrap();
            bind_all().unwrap();
            let addr = state().lock().unwrap().servers[0]
                .server
                .server_addr()
                .to_ip()
                .unwrap();

            let (code, head, body) = get(addr, "/", "");
            assert_eq!(code, 200);
            let lower = head.to_ascii_lowercase();
            assert!(
                lower.contains("frame-ancestors 'none'") && lower.contains("x-frame-options: deny"),
                "no other page may frame the app: {head}"
            );
            let html = String::from_utf8(body).unwrap();
            assert!(
                html.find("/crew-web.js").unwrap() < html.find("/assets/app.js").unwrap(),
                "{html}"
            );
            let (code, _, body) = get(addr, "/crew-web.js", "");
            assert_eq!(
                (
                    code,
                    String::from_utf8(body).unwrap().contains("__CREW_WEB__")
                ),
                (200, true)
            );
            assert_eq!(get(addr, "/assets/app.js", "").0, 200);
            assert_eq!(
                get(addr, "/settings", "").0,
                200,
                "an app path gets the app"
            );

            assert_eq!(get(addr, "/api/session", "").0, 401);
            assert_eq!(post(addr, "/api/invoke/list_templates", "", b"{}").0, 401);
            let rebind = http(
                addr,
                b"GET / HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n",
            );
            assert_eq!(rebind.0, 421, "a page elsewhere pointing at this server");

            let pin = new_pair_code().unwrap()["code"]
                .as_str()
                .unwrap()
                .to_string();
            assert_eq!(post(addr, "/api/pair", "", br#"{"code":"123"}"#).0, 403);
            // With a password: the right code alone is asked for it, a wrong
            // one is told so, and the code waits for the right one.
            set_password(Some("open sesame"), true, false).unwrap();
            let (code, _, body) = post(addr, "/api/pair", "", format!(r#"{{"code":"{pin}"}}"#).as_bytes());
            let v: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!((code, v["password"].as_str()), (401, Some("needed")));
            let (code, _, body) = post(addr, "/api/pair", "", format!(r#"{{"code":"{pin}","password":"nope"}}"#).as_bytes());
            let v: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!((code, v["password"].as_str()), (401, Some("wrong")));
            assert_eq!(v["retryAfter"], 0);
            let (code, head, _) = post(
                addr,
                "/api/pair",
                "User-Agent: Mozilla (iPhone)\r\n",
                format!(r#"{{"code":"{pin}","password":"open sesame"}}"#).as_bytes(),
            );
            set_password(None, false, false).unwrap();
            assert_eq!(code, 200);
            let cookie_line = head
                .lines()
                .find(|l| l.to_ascii_lowercase().starts_with("set-cookie"))
                .unwrap();
            assert!(
                cookie_line.contains("HttpOnly") && cookie_line.contains("SameSite=Strict"),
                "{cookie_line}"
            );
            let token = cookie_line
                .split("crew_device=")
                .nth(1)
                .unwrap()
                .split(';')
                .next()
                .unwrap();
            let auth = format!("Cookie: crew_device={token}\r\n");

            let (code, _, body) = get(addr, "/api/session", &auth);
            assert_eq!(code, 200);
            assert!(String::from_utf8(body).unwrap().contains("iPhone"));
            // A page elsewhere riding the device cookie gets nothing done.
            assert_eq!(post_raw(addr, "/api/invoke/list_templates", &format!("Content-Type: application/json\r\n{auth}"), b"{}").0, 403, "no app header");
            assert_eq!(
                post_raw(addr, "/api/invoke/list_templates", &format!("X-Crew: 1\r\nContent-Type: text/plain\r\n{auth}"), b"{}").0,
                403,
                "a form's content type"
            );
            assert_eq!(
                post(addr, "/api/invoke/list_templates", &format!("Origin: http://evil.example\r\n{auth}"), b"{}").0,
                403,
                "another origin"
            );
            assert_eq!(
                post(addr, "/api/invoke/list_templates", &format!("Sec-Fetch-Site: cross-site\r\n{auth}"), b"{}").0,
                403,
                "a cross-site fetch"
            );
            assert_eq!(
                post(addr, "/api/invoke/list_templates", &format!("Origin: http://localhost\r\nSec-Fetch-Site: same-origin\r\n{auth}"), b"{}").0,
                200,
                "the app's own page"
            );
            let (code, _, body) = post(addr, "/api/invoke/list_templates", &auth, b"{}");
            assert_eq!(code, 200);
            let v: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(v.as_array().unwrap().len(), 4, "Crew's templates");
            let (code, _, body) = post(addr, "/api/invoke/pick_folder", &auth, b"{}");
            assert_eq!(code, 500);
            assert!(String::from_utf8(body).unwrap().contains("\"error\""));
            assert_eq!(post(addr, "/api/invoke/nope", &auth, b"{}").0, 404);

            let (code, _, body) = post(
                addr,
                "/api/upload?name=%EC%82%AC%EC%A7%84.png",
                &auth,
                b"0123456789",
            );
            assert_eq!(code, 200);
            let path = serde_json::from_slice::<Value>(&body).unwrap()["path"]
                .as_str()
                .unwrap()
                .to_string();
            assert!(path.replace('\\', "/").contains("/uploads/"), "{path}");
            let q = path.replace('%', "%25").replace(' ', "%20");
            let (code, head, body) = get(
                addr,
                &format!("/api/file?path={q}"),
                &format!("{auth}Range: bytes=2-5\r\n"),
            );
            assert_eq!((code, body), (206, b"2345".to_vec()));
            assert!(head.contains("sandbox"), "{head}");
            assert_eq!(get(addr, "/api/file?path=/etc/hosts", &auth).0, 404);
            // A question card's SVG goes out as a picture that cannot run.
            let svg = paths::home_dir().join("uploads/asks/1-x/1.svg");
            fs::create_dir_all(svg.parent().unwrap()).unwrap();
            fs::write(&svg, b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>").unwrap();
            let q = svg.to_string_lossy().replace('%', "%25").replace(' ', "%20");
            let (code, head, _) = get(addr, &format!("/api/file?path={q}"), &auth);
            assert_eq!(code, 200);
            let lower = head.to_ascii_lowercase();
            assert!(lower.contains("content-type: image/svg+xml"), "{head}");
            assert!(lower.contains("x-content-type-options: nosniff"), "{head}");
            assert!(lower.contains("default-src 'none'") && lower.contains("sandbox"), "{head}");
            assert!(lower.contains("frame-ancestors 'none'"), "{head}");
            assert!(lower.contains("content-disposition: attachment"), "an SVG on its own is handed over: {head}");
            // A page a user attached is handed over too; a PDF opens.
            let page = paths::home_dir().join("uploads/asks/1-x/2-보고서.html");
            fs::write(&page, b"<script>alert(1)</script>").unwrap();
            let q: String = page
                .to_string_lossy()
                .bytes()
                .map(|b| if b.is_ascii_alphanumeric() || b"/-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
                .collect();
            let (code, head, _) = get(addr, &format!("/api/file?path={q}"), &auth);
            assert_eq!(code, 200);
            assert!(head.contains("filename*=UTF-8''2-%EB%B3%B4%EA%B3%A0%EC%84%9C.html"), "{head}");
            let pdf = paths::home_dir().join("uploads/asks/1-x/3-a.pdf");
            fs::write(&pdf, b"%PDF-1.7").unwrap();
            let q = pdf.to_string_lossy().replace('%', "%25").replace(' ', "%20");
            let (_, head, _) = get(addr, &format!("/api/file?path={q}"), &auth);
            assert!(!head.to_ascii_lowercase().contains("content-disposition"), "{head}");
            // A path as a bot wrote it, from the home folder.
            let file = Path::new(&path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_string();
            let old_home = std::env::var("HOME").ok();
            std::env::set_var("HOME", paths::home_dir());
            let tilde = get(
                addr,
                &format!(
                    "/api/file?path=%7E%2Fuploads%2F{}",
                    file.replace('%', "%25")
                ),
                &auth,
            );
            match old_home {
                Some(h) => std::env::set_var("HOME", h),
                None => std::env::remove_var("HOME"),
            }
            assert_eq!(
                (tilde.0, tilde.2),
                (200, b"0123456789".to_vec()),
                "a ~ path"
            );

            set_enabled(false).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            assert!(
                std::net::TcpStream::connect(addr).is_err(),
                "turning it off closes the port"
            );
            std::env::remove_var("CREW_WEB_DIST");
        });
    }

    /// A new window command has a phone answer, or a reason it has none.
    #[test]
    fn every_window_command_has_a_web_answer() {
        let src = include_str!("desktop.rs");
        let start = src.find("generate_handler![").expect("handler") + "generate_handler![".len();
        let end = src[start..].find("])").expect("handler end");
        for name in src[start..start + end]
            .lines()
            .map(|l| l.trim().trim_end_matches(','))
            .filter(|l| !l.is_empty() && !l.starts_with("//"))
        {
            assert!(
                crate::web_dispatch::NAMES.contains(&name)
                    || crate::web_dispatch::SPECIAL.contains(&name)
                    || name.starts_with("mobile_"),
                "{name}: run scripts/gen_web_dispatch.py"
            );
        }
    }

    // --------------------------------------------- a phone stays connected

    /// Pair once and return the device cookie value, on the server at `addr`.
    fn pair_over_http(addr: SocketAddr) -> String {
        let pin = new_pair_code().unwrap()["code"].as_str().unwrap().to_string();
        let (code, head, _) = post(
            addr,
            "/api/pair",
            "User-Agent: Mozilla (iPhone)\r\n",
            format!(r#"{{"code":"{pin}"}}"#).as_bytes(),
        );
        assert_eq!(code, 200);
        let line = head
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("set-cookie"))
            .unwrap();
        line.split("crew_device=").nth(1).unwrap().split(';').next().unwrap().to_string()
    }

    fn only_server_addr() -> SocketAddr {
        state().lock().unwrap().servers[0].server.server_addr().to_ip().unwrap()
    }

    fn forget_kept() {
        if let Ok(mut st) = state().lock() {
            st.kept = None;
        }
    }

    /// The Crew update that restarts the daemon, and a daemon that comes back on
    /// the same files: the device cookie from before is still this phone.
    #[test]
    fn a_connected_phone_is_known_after_the_server_restarts() {
        paths::testing::with_home("web-restart", || {
            save_settings(&Settings { enabled: true, port: Some(0), loopback: true, ..Default::default() }).unwrap();
            bind_all().unwrap();
            let token = pair_over_http(only_server_addr());
            stop_all();
            // A new daemon: nothing in memory, the same home.
            if let Ok(mut st) = state().lock() {
                *st = State::default();
            }
            bind_all().unwrap();
            let addr = only_server_addr();
            let (code, head, body) = get(addr, "/api/session", &format!("Cookie: crew_device={token}\r\n"));
            assert_eq!(code, 200, "{}", String::from_utf8_lossy(&body));
            // And it is asked to keep the cookie another year from this visit.
            let renewed = head
                .lines()
                .find(|l| l.to_ascii_lowercase().starts_with("set-cookie"))
                .expect("the session answer renews the cookie");
            assert!(renewed.contains(&format!("crew_device={token}")) && renewed.contains("Max-Age=31536000"), "{renewed}");
            assert_eq!(get(addr, "/api/session", "").0, 401, "no cookie is no device");
            assert_eq!(
                get(addr, "/api/session", "Cookie: crew_device=0000\r\n").0,
                401,
                "a token this Mac does not know"
            );
            stop_all();
        });
    }

    /// The pairing link and the address Settings shows are the MagicDNS name,
    /// the same one every time. When Tailscale does not answer (slow after an
    /// update) the name last seen stands in, instead of a bare IP: a browser
    /// keeps its cookie per host, so an IP link is another site and the phone
    /// would be asked to connect again.
    #[test]
    fn the_address_stays_the_dns_name_when_tailscale_does_not_answer() {
        paths::testing::with_home("web-dns", || {
            forget_kept();
            let ip: IpAddr = "100.111.145.71".parse().unwrap();
            let bound = |addr: SocketAddr| {
                state().lock().unwrap().bound = vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 47823), addr];
            };
            bound(SocketAddr::new(ip, 47823));
            // Never seen: only the IP can be offered.
            assert_eq!(urls(47823)[0], "http://127.0.0.1:47823");
            assert!(!urls(47823).iter().any(|u| u.contains("ts.net")));
            // Tailscale answered once.
            keep_net(&Tailnet {
                ips: vec![ip],
                dns: Some("mac.tail55bae5.ts.net".into()),
                owner: Some("me@example.com".into()),
            });
            assert_eq!(urls(47823)[0], "http://mac.tail55bae5.ts.net:47823");
            // It does not answer now (a test's `tailnet()` never does).
            assert!(tailnet().is_none());
            assert_eq!(urls(47823)[0], "http://mac.tail55bae5.ts.net:47823");
            assert!(host_allowed(Some("mac.tail55bae5.ts.net:47823")));
            assert!(host_allowed(Some("MAC.tail55bae5.ts.net")), "names are not case sensitive");
            assert!(!host_allowed(Some("evil.example:47823")), "no other name");
            // Kept across a restart, and a later answer that lacks a part keeps it.
            forget_kept();
            assert_eq!(known_tailnet().unwrap().dns.as_deref(), Some("mac.tail55bae5.ts.net"));
            keep_net(&Tailnet { ips: vec![], dns: None, owner: None });
            let kept = known_tailnet().unwrap();
            assert_eq!(
                (kept.dns.as_deref(), kept.owner.as_deref(), kept.ips),
                (Some("mac.tail55bae5.ts.net"), Some("me@example.com"), vec![ip])
            );
            // A new name replaces the old one.
            keep_net(&Tailnet { ips: vec![ip], dns: Some("renamed.tail55bae5.ts.net".into()), owner: None });
            assert_eq!(urls(47823)[0], "http://renamed.tail55bae5.ts.net:47823");
            state().lock().unwrap().bound.clear();
            forget_kept();
        });
    }

    #[test]
    fn a_peer_tailscale_could_not_vouch_for_gets_the_app_and_its_own_session_but_never_pairing() {
        // Who whois names against whose Mac this is.
        assert_eq!(owner_verdict(Some("a@x"), Some("a@x"), false), PeerCheck::Yes);
        assert_eq!(owner_verdict(Some("a@x"), Some("b@x"), false), PeerCheck::No);
        // No answer is not a stranger.
        assert_eq!(owner_verdict(Some("a@x"), None, false), PeerCheck::Unknown);
        assert_eq!(owner_verdict(None, Some("a@x"), false), PeerCheck::Unknown);
        assert_eq!(owner_verdict(None, None, false), PeerCheck::Unknown);
        // A tagged peer is nobody's; a tagged owner vouches for nobody.
        assert_eq!(owner_verdict(Some("a@x"), Some("tagged-devices"), false), PeerCheck::No);
        assert_eq!(owner_verdict(Some("tagged-devices"), Some("tagged-devices"), false), PeerCheck::No);
        assert_eq!(owner_verdict(Some("tagged-devices"), Some("a@x"), false), PeerCheck::Unknown);
        // A tag is not this person's phone, even when the login matches.
        let tagged = json!({"Node": {"Tags": ["tag:server"]}, "UserProfile": {"LoginName": "a@x"}});
        assert_eq!(whois_verdict(Some("a@x"), &tagged), PeerCheck::No);
        let plain = json!({"Node": {"Tags": []}, "UserProfile": {"LoginName": "a@x"}});
        assert_eq!(whois_verdict(Some("a@x"), &plain), PeerCheck::Yes);
        assert_eq!(whois_verdict(Some("a@x"), &json!({"Node": {}})), PeerCheck::Unknown);
        for (is_api, is_pair, paired) in [(false, false, false), (true, false, true), (true, true, true)] {
            assert!(admitted(PeerCheck::Yes, is_api, is_pair, paired));
            assert!(!admitted(PeerCheck::No, is_api, is_pair, paired));
        }
        let unknown = |is_api, is_pair, paired| admitted(PeerCheck::Unknown, is_api, is_pair, paired);
        assert!(unknown(false, false, false), "the app's files");
        assert!(unknown(true, false, true), "the API with a paired device's cookie");
        assert!(!unknown(true, false, false), "the API without one");
        assert!(!unknown(true, true, true), "pairing, even from a paired device");
    }

    /// The cookie's year is also the server's. A token that has not been used
    /// for a year is refused. One written before expiry existed lasts a year
    /// from the day it paired, then the next visit inside that year starts a
    /// new year.
    #[test]
    fn a_device_token_expires_a_year_after_it_was_last_used() {
        paths::testing::with_home("web-expire", || {
            save_settings(&Settings { enabled: true, port: Some(0), loopback: true, ..Default::default() }).unwrap();
            let code = || new_pair_code().unwrap()["code"].as_str().unwrap().to_string();
            let token = pair(&code(), "iPhone").unwrap();
            let fresh = device_for(&token).unwrap();
            assert!(fresh.expires >= fresh.created.saturating_add(DEVICE_MAX_AGE) - 5);
            let mut list = load_devices();
            list[0].expires = 0;
            list[0].created = 1_000;
            list[0].last_seen = 1_000;
            save_devices(&list).unwrap();
            assert!(device_for(&token).is_none(), "a year from pairing has passed");

            let again = pair(&code(), "iPhone").unwrap();
            let now = now_secs();
            let mut list = load_devices();
            let idx = list.iter().position(|d| d.hash == hash_token(&again)).unwrap();
            list[idx].expires = 0;
            list[idx].created = now.saturating_sub(1_000);
            list[idx].last_seen = now;
            save_devices(&list).unwrap();
            let stamped = device_for(&again).unwrap();
            assert!(stamped.expires >= now.saturating_add(DEVICE_MAX_AGE) - 5);
        });
    }

    /// A phone is not turned away as unknown because the device list could not
    /// be read once, and no new device is written over a list that cannot be.
    #[test]
    fn the_device_list_is_not_lost_to_a_file_that_cannot_be_read() {
        paths::testing::with_home("web-devices", || {
            save_settings(&Settings { enabled: true, port: Some(0), loopback: true, ..Default::default() }).unwrap();
            let make = |name: &str| {
                let code = new_pair_code().unwrap()["code"].as_str().unwrap().to_string();
                pair(&code, name).unwrap()
            };
            let first = make("iPhone");
            let second = make("iPad");
            assert_eq!(load_devices().len(), 2);
            assert!(devices_backup_path().exists(), "the list is copied with each change");

            // The file is damaged: the copy of the last good list stands in.
            fs::write(devices_path(), b"{ not json").unwrap();
            assert_eq!(device_for(&first).map(|d| d.name), Some("iPhone".into()));
            assert!(device_for("nope").is_none());
            // Adding a device restores from the copy instead of dropping the others.
            let third = make("Android");
            assert_eq!(load_devices().len(), 3);
            assert!(device_for(&second).is_some() && device_for(&third).is_some());

            // Neither readable: a pairing is refused and nothing is written over it.
            fs::write(devices_path(), b"{ not json").unwrap();
            fs::write(devices_backup_path(), b"[ also not").unwrap();
            let code = new_pair_code().unwrap()["code"].as_str().unwrap().to_string();
            assert_eq!(pair(&code, "Browser"), Err(PairError::Unreadable));
            assert_eq!(fs::read(devices_path()).unwrap(), b"{ not json");
            assert!(revoke("x").is_err());

            // A missing file is simply no devices yet.
            fs::remove_file(devices_path()).unwrap();
            fs::remove_file(devices_backup_path()).unwrap();
            assert!(load_devices().is_empty());
            let code = new_pair_code().unwrap()["code"].as_str().unwrap().to_string();
            assert!(pair(&code, "Browser").is_ok());
            stop_all();
        });
    }

    /// Connecting again from a browser that still holds a device's token keeps
    /// one entry for the phone, with the new token; a browser that holds none
    /// (or one this Mac lost) adds one.
    #[test]
    fn connecting_again_from_the_same_browser_keeps_one_entry() {
        paths::testing::with_home("web-repair", || {
            save_settings(&Settings { enabled: true, port: Some(0), loopback: true, ..Default::default() }).unwrap();
            let code = || new_pair_code().unwrap()["code"].as_str().unwrap().to_string();
            let first = pair_replacing(&code(), "iPhone", None).unwrap();
            let other = pair_replacing(&code(), "iPad", None).unwrap();
            assert_eq!(load_devices().len(), 2);
            let id = device_for(&first).unwrap().id;
            let again = pair_replacing(&code(), "iPhone", Some(&first)).unwrap();
            assert_eq!(load_devices().len(), 2, "the phone's own entry was given the new token");
            assert!(device_for(&first).is_none(), "the old token is out");
            assert_eq!(device_for(&again).unwrap().id, id);
            assert!(device_for(&other).is_some(), "the other device is untouched");
            // A token this Mac does not know replaces nothing.
            pair_replacing(&code(), "iPhone", Some("not-a-token")).unwrap();
            assert_eq!(load_devices().len(), 3);
            stop_all();
        });
    }

    /// A device's web notifications live on its entry: subscribing adds them,
    /// the Mac can turn them off and on, a push service's "gone" for that
    /// address removes them, and unpairing removes them with the device.
    /// Pairing again from the same browser keeps them.
    #[test]
    fn a_devices_web_notifications_live_and_go_with_it() {
        paths::testing::with_home("web-push", || {
            save_settings(&Settings { enabled: true, port: Some(0), loopback: true, ..Default::default() }).unwrap();
            let code = || new_pair_code().unwrap()["code"].as_str().unwrap().to_string();
            let token = pair_replacing(&code(), "iPhone", None).unwrap();
            let id = device_for(&token).unwrap().id;
            let sub = crate::webpush::Subscription {
                endpoint: "https://web.push.apple.com/QG-a".into(),
                p256dh: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4".into(),
                auth: "BTBZMqHH6r4Tts7J_aSIgg".into(),
            };
            assert!(push_targets().is_empty());
            // A subscription that is not https, or has bad keys, is refused.
            let bad = crate::webpush::Subscription { endpoint: "http://evil.example/".into(), ..sub.clone() };
            assert!(push_subscribe(&id, bad, true).is_err());
            push_subscribe(&id, sub.clone(), true).unwrap();
            assert_eq!(push_targets(), vec![(id.clone(), DevicePush { sub: sub.clone(), preview: true, enabled: true })]);
            push_preview(&id, false).unwrap();
            assert!(!push_targets()[0].1.preview);

            // Off from the Mac: kept, not sent to; on again needs nothing.
            let listed = push_enabled(&id, false).unwrap();
            assert_eq!(listed["devices"][0]["push"]["enabled"], false);
            assert!(push_targets().is_empty());
            assert_eq!(push_targets_all().len(), 1);
            push_enabled(&id, true).unwrap();
            assert_eq!(push_targets().len(), 1);

            // Subscribing again keeps the Mac's choice.
            push_enabled(&id, false).unwrap();
            push_subscribe(&id, sub.clone(), true).unwrap();
            assert!(push_targets().is_empty(), "turned off on the Mac stays off");
            push_enabled(&id, true).unwrap();

            // "Gone" for another address leaves the new one alone.
            push_gone(&id, "https://web.push.apple.com/old");
            assert_eq!(push_targets().len(), 1);
            push_gone(&id, &sub.endpoint);
            assert!(push_targets_all().is_empty());

            // Pairing the same browser again keeps its subscription.
            push_subscribe(&id, sub.clone(), true).unwrap();
            let again = pair_replacing(&code(), "iPhone", Some(&token)).unwrap();
            assert_eq!(device_for(&again).unwrap().push.map(|p| p.sub), Some(sub.clone()));

            push_unsubscribe(&id).unwrap();
            assert!(push_targets_all().is_empty());
            push_subscribe(&id, sub, true).unwrap();
            revoke(&id).unwrap();
            assert!(push_targets_all().is_empty(), "unpairing removes the subscription");
            stop_all();
        });
    }

    /// https needs the tailnet to hand out certificates for this Mac's name.
    #[test]
    fn https_waits_for_the_tailnets_certificates() {
        let on = json!({ "CertDomains": ["mac.tail55bae5.ts.net"] });
        assert!(cert_domain_ok(&on, "mac.tail55bae5.ts.net"));
        assert!(cert_domain_ok(&on, "MAC.tail55bae5.ts.net"));
        assert!(!cert_domain_ok(&on, "other.tail55bae5.ts.net"));
        assert!(!cert_domain_ok(&json!({ "CertDomains": null }), "mac.tail55bae5.ts.net"));
        assert!(!cert_domain_ok(&json!({}), "mac.tail55bae5.ts.net"));
        assert_eq!(https_url("mac.tail55bae5.ts.net", 47824), "https://mac.tail55bae5.ts.net:47824");
    }

    /// The https setting is kept in mobile.json, off unless asked, and a
    /// loopback-only daemon never starts it (the E2E's daemon must not reach
    /// Tailscale). Status says where it stands.
    #[test]
    fn https_is_a_setting_and_off_on_loopback() {
        paths::testing::with_home("web-https", || {
            save_settings(&Settings { enabled: true, port: Some(0), loopback: true, ..Default::default() }).unwrap();
            assert!(!fs::read_to_string(settings_path()).unwrap().contains("https"));
            let st = set_https(true).unwrap();
            assert!(load_settings().https);
            assert_eq!(st["https"]["on"], true);
            assert_eq!(st["https"]["port"], 47824);
            assert!(st["https"]["url"].is_null(), "loopback: no https listener");
            assert!(st["https"]["error"].is_null());
            assert!(state().lock().unwrap().https.is_none());
            set_https(false).unwrap();
            assert!(!load_settings().https);
            stop_all();
        });
    }

    /// The TLS listener answers with the certificate it was given. Run by
    /// hand: it needs the openssl and curl commands.
    #[test]
    #[ignore]
    fn an_https_listener_answers_over_tls() {
        let dir = std::env::temp_dir().join(format!("crew-tls-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (cert, key) = (dir.join("c.pem"), dir.join("k.pem"));
        let ok = std::process::Command::new("openssl")
            .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-subj", "/CN=localhost"])
            .arg("-keyout").arg(&key).arg("-out").arg(&cert)
            .output().unwrap().status.success();
        assert!(ok);
        let server = Server::https(
            "127.0.0.1:0",
            tiny_http::SslConfig { certificate: fs::read(&cert).unwrap(), private_key: fs::read(&key).unwrap() },
        )
        .unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            if let Ok(req) = server.recv() {
                let _ = req.respond(Response::from_string("tls ok"));
            }
        });
        let out = std::process::Command::new("curl")
            .args(["-sk", &format!("https://127.0.0.1:{port}/")])
            .output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "tls ok");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rejected_phone_is_logged_once_in_ten_minutes_for_each_peer_and_reason() {
        let mut seen = HashMap::new();
        let t0 = Instant::now();
        assert!(should_log_unauthorized(&mut seen, "1.2.3.4|no device cookie|h", t0));
        assert!(!should_log_unauthorized(&mut seen, "1.2.3.4|no device cookie|h", t0 + Duration::from_secs(60)));
        assert!(should_log_unauthorized(&mut seen, "1.2.3.4|unknown device token|h", t0));
        assert!(should_log_unauthorized(&mut seen, "5.6.7.8|no device cookie|h", t0));
        assert!(should_log_unauthorized(&mut seen, "1.2.3.4|no device cookie|h", t0 + Duration::from_secs(601)));
    }
}
