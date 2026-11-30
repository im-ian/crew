//! Secrets the user types into Crew for a bot to use without seeing
//! (docs/design/secrets.md).
//!
//! A value lives here and nowhere else: in this process's memory, and in the
//! macOS Keychain when the user picked "기억하기". Nothing in this module
//! hands a value to a socket client. What leaves the daemon goes through
//! [`redact`] first, which turns any live value, and the forms it is commonly
//! written in, into `•••`.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context};
use base64::Engine;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// What a value is replaced with wherever it would have shown.
pub const MASK: &str = "•••";
/// Shorter values are not looked for: `1234` would mask half a log.
pub const MIN_REDACT: usize = 6;
pub const DEFAULT_PERIOD_SECS: u64 = 8 * 3600;
pub const DEFAULT_MAX_SECS: u64 = 7 * 86400;
const KEYCHAIN_SERVICE: &str = "Crew Secret";

/// Who may use a secret.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Scope {
    Bot(String),
    Group(String),
    All,
}

impl Scope {
    /// How it is named in the Keychain account and in requests.
    pub fn key(&self) -> String {
        match self {
            Scope::Bot(id) => format!("bot/{id}"),
            Scope::Group(id) => format!("group/{id}"),
            Scope::All => "all".into(),
        }
    }

    pub fn parse_key(key: &str) -> Option<Scope> {
        if key == "all" {
            return Some(Scope::All);
        }
        let (kind, id) = key.split_once('/')?;
        if id.is_empty() {
            return None;
        }
        match kind {
            "bot" => Some(Scope::Bot(id.into())),
            "group" => Some(Scope::Group(id.into())),
            _ => None,
        }
    }

    /// `bot` / `group` / `all`, for the bot `agent` in `group`.
    pub fn for_agent(kind: &str, agent: &str, group: Option<&str>) -> anyhow::Result<Scope> {
        match kind {
            "" | "bot" => Ok(Scope::Bot(agent.into())),
            "group" => match group {
                Some(g) => Ok(Scope::Group(g.into())),
                None => bail!("{agent} is not in a group; use --scope bot or all"),
            },
            "all" => Ok(Scope::All),
            other => bail!("unknown scope {other:?}: bot, group, or all"),
        }
    }

    fn covers(&self, agent: &str, group: Option<&str>) -> bool {
        match self {
            Scope::Bot(id) => id == agent,
            Scope::Group(id) => group == Some(id.as_str()),
            Scope::All => true,
        }
    }

    /// The narrowest wins when one name is saved at several scopes.
    fn rank(&self) -> u8 {
        match self {
            Scope::Bot(_) => 0,
            Scope::Group(_) => 1,
            Scope::All => 2,
        }
    }
}

/// A use of a secret, kept without its value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretUse {
    pub at: u64,
    pub agent: String,
    pub how: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
}

/// Everything about a secret but its value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    pub scope: Scope,
    /// Unix ms. `None`: until it is deleted (only when there is no maximum).
    #[serde(default)]
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub remember: bool,
    #[serde(default)]
    pub domains: Vec<String>,
    pub created_at: u64,
    /// Too short to be looked for in output.
    #[serde(default)]
    pub short: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<SecretUse>,
}

/// Settings › Secrets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prefs {
    pub default_secs: u64,
    /// `None`: no maximum, and "until deleted" means that.
    pub max_secs: Option<u64>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            default_secs: DEFAULT_PERIOD_SECS,
            max_secs: Some(DEFAULT_MAX_SECS),
        }
    }
}

/// How long the user asked to keep a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    For(u64),
    /// Unix ms.
    Until(u64),
    Forever,
}

/// `30m`, `8h`, `7d`, `2026-12-07` (to the end of that day here),
/// `2026-12-07T18:00`, or `forever`.
pub fn parse_period(text: &str) -> anyhow::Result<Period> {
    let t = text.trim().to_ascii_lowercase();
    if matches!(t.as_str(), "forever" | "until-deleted" | "until_deleted") {
        return Ok(Period::Forever);
    }
    if let Some(unit) = t.chars().last().filter(|c| c.is_ascii_alphabetic()) {
        let num: u64 = t[..t.len() - 1]
            .trim()
            .parse()
            .with_context(|| format!("period {text:?}: a number then m, h, or d"))?;
        let secs = match unit {
            'm' => num * 60,
            'h' => num * 3600,
            'd' => num * 86400,
            _ => bail!("period {text:?}: use m, h, or d"),
        };
        if secs == 0 {
            bail!("period {text:?} is zero");
        }
        return Ok(Period::For(secs));
    }
    let (date, time) = match t.split_once('t') {
        Some((d, tm)) => (d, Some(tm)),
        None => (t.as_str(), None),
    };
    let mut parts = date.split('-').map(|p| p.parse::<i64>());
    let (Some(Ok(y)), Some(Ok(mo)), Some(Ok(d)), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        bail!("period {text:?}: like 30m, 8h, 7d, 2026-12-07, or forever");
    };
    let (h, mi, s) = match time {
        Some(tm) => {
            let (h, mi) = tm.split_once(':').context("time like 18:00")?;
            (h.parse::<i64>()?, mi.parse::<i64>()?, 0)
        }
        None => (23, 59, 59),
    };
    let at = local_unix(y, mo, d, h, mi, s).with_context(|| format!("no such date {text:?}"))?;
    Ok(Period::Until(at as u64 * 1000))
}

fn local_unix(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> Option<i64> {
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || !(0..24).contains(&h) || !(0..60).contains(&mi) {
        return None;
    }
    // SAFETY: `mktime` reads and normalises the `tm` it is given, nothing else.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = (y - 1900) as i32;
        tm.tm_mon = (mo - 1) as i32;
        tm.tm_mday = d as i32;
        tm.tm_hour = h as i32;
        tm.tm_min = mi as i32;
        tm.tm_sec = s as i32;
        tm.tm_isdst = -1;
        let t = libc::mktime(&mut tm);
        (t != -1).then_some(t as i64)
    }
}

/// When a value asked to be kept for `period` from `now` expires, held to
/// the maximum. With a maximum, "until deleted" is the maximum.
pub fn expiry(period: Period, now: u64, max_secs: Option<u64>) -> anyhow::Result<Option<u64>> {
    let wanted = match period {
        Period::For(secs) => Some(now + secs * 1000),
        Period::Until(at) => {
            if at <= now {
                bail!("that time has already passed");
            }
            Some(at)
        }
        Period::Forever => None,
    };
    Ok(match (wanted, max_secs) {
        (w, None) => w,
        (None, Some(max)) => Some(now + max * 1000),
        (Some(w), Some(max)) => Some(w.min(now + max * 1000)),
    })
}

/// `GITHUB_PW`: what a bot names it, and what env would call it.
pub fn check_name(name: &str) -> anyhow::Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name.chars().next().is_some_and(|c| c.is_ascii_uppercase() || c == '_')
        && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if !ok {
        bail!("secret name {name:?}: capitals, digits and _, like GITHUB_PW");
    }
    Ok(())
}

/// `github.com`, from what a bot or the card typed: no scheme, path, or port.
pub fn clean_domain(text: &str) -> anyhow::Result<String> {
    let t = text.trim().to_ascii_lowercase();
    let t = t.split_once("://").map(|(_, rest)| rest).unwrap_or(&t);
    let host = t.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
    let host = host.split(':').next().unwrap_or("").trim_end_matches('.');
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        bail!("domain {text:?}: like github.com");
    }
    Ok(host.to_string())
}

/// Whether `host` is one of `domains` or under one (`api.github.com` under
/// `github.com`).
pub fn domain_allowed(domains: &[String], host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    domains
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// The forms a value is commonly written in. Each is masked.
fn variants(value: &str) -> Vec<Zeroizing<String>> {
    let b = value.as_bytes();
    let mut out: Vec<Zeroizing<String>> = vec![
        Zeroizing::new(value.to_string()),
        Zeroizing::new(base64::engine::general_purpose::STANDARD.encode(b)),
        Zeroizing::new(base64::engine::general_purpose::STANDARD_NO_PAD.encode(b)),
        Zeroizing::new(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)),
        Zeroizing::new(url_encode(value)),
        Zeroizing::new(b.iter().map(|x| format!("{x:02x}")).collect()),
        Zeroizing::new(b.iter().map(|x| format!("{x:02X}")).collect()),
    ];
    if let Ok(json) = serde_json::to_string(value) {
        out.push(Zeroizing::new(json[1..json.len() - 1].to_string()));
    }
    out.retain(|v| v.chars().count() >= MIN_REDACT);
    out.sort_by_key(|v| std::cmp::Reverse(v.len()));
    out.dedup_by(|a, b| a.as_str() == b.as_str());
    out
}

fn url_encode(value: &str) -> String {
    let mut out = String::new();
    for &b in value.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Where remembered values go. The Keychain in the app; a map in tests.
pub trait Vault: Send + Sync {
    fn set(&self, account: &str, value: &str) -> anyhow::Result<()>;
    fn get(&self, account: &str) -> anyhow::Result<Option<Zeroizing<String>>>;
    fn delete(&self, account: &str) -> anyhow::Result<()>;
}

/// The login Keychain, service `Crew Secret`, account `<scope>/<name>`.
pub struct Keychain {
    pub service: String,
}

impl Default for Keychain {
    fn default() -> Self {
        Keychain {
            service: KEYCHAIN_SERVICE.into(),
        }
    }
}

#[cfg(target_os = "macos")]
impl Vault for Keychain {
    fn set(&self, account: &str, value: &str) -> anyhow::Result<()> {
        security_framework::passwords::set_generic_password(&self.service, account, value.as_bytes())
            .context("save to Keychain")
    }
    fn get(&self, account: &str) -> anyhow::Result<Option<Zeroizing<String>>> {
        match security_framework::passwords::get_generic_password(&self.service, account) {
            Ok(bytes) => {
                let bytes = Zeroizing::new(bytes);
                Ok(Some(Zeroizing::new(String::from_utf8(bytes.to_vec()).context("Keychain value")?)))
            }
            // errSecItemNotFound
            Err(err) if err.code() == -25300 => Ok(None),
            Err(err) => Err(err).context("read Keychain"),
        }
    }
    fn delete(&self, account: &str) -> anyhow::Result<()> {
        match security_framework::passwords::delete_generic_password(&self.service, account) {
            Ok(()) => Ok(()),
            Err(err) if err.code() == -25300 => Ok(()),
            Err(err) => Err(err).context("delete from Keychain"),
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl Vault for Keychain {
    fn set(&self, _: &str, _: &str) -> anyhow::Result<()> {
        bail!("기억하기 needs the macOS Keychain")
    }
    fn get(&self, _: &str) -> anyhow::Result<Option<Zeroizing<String>>> {
        Ok(None)
    }
    fn delete(&self, _: &str) -> anyhow::Result<()> {
        Ok(())
    }
}

struct Entry {
    info: SecretInfo,
    value: Zeroizing<String>,
    masks: Vec<Zeroizing<String>>,
}

impl Entry {
    fn new(info: SecretInfo, value: Zeroizing<String>) -> Entry {
        let masks = variants(&value);
        Entry { info, value, masks }
    }
    fn account(&self) -> String {
        account(&self.info.scope, &self.info.name)
    }
}

fn account(scope: &Scope, name: &str) -> String {
    format!("{}/{name}", scope.key())
}

/// What `secrets.json` holds: settings, and the remembered secrets without
/// their values (those are in the Keychain).
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    prefs: Prefs,
    #[serde(default)]
    remembered: Vec<SecretInfo>,
}

/// All secrets of this daemon.
#[derive(Default)]
pub struct Store {
    entries: Vec<Entry>,
    prefs: Prefs,
}

/// A new secret from the card.
pub struct NewSecret {
    pub name: String,
    pub about: Option<String>,
    pub scope: Scope,
    pub period: Period,
    pub remember: bool,
    pub domains: Vec<String>,
    pub value: Zeroizing<String>,
}

impl Store {
    pub fn prefs(&self) -> Prefs {
        self.prefs
    }

    pub fn set_prefs(&mut self, prefs: Prefs) -> anyhow::Result<()> {
        if prefs.default_secs == 0 || prefs.max_secs == Some(0) {
            bail!("a period of zero");
        }
        // A smaller maximum leaves the saved ones as they are.
        self.prefs = prefs;
        Ok(())
    }

    /// Save one, replacing a secret of the same name and scope.
    pub fn put(&mut self, new: NewSecret, now: u64, vault: &dyn Vault) -> anyhow::Result<SecretInfo> {
        check_name(&new.name)?;
        if new.value.is_empty() {
            bail!("{} is empty", new.name);
        }
        let expires_at = expiry(new.period, now, self.prefs.max_secs)?;
        let info = SecretInfo {
            name: new.name,
            about: new.about.filter(|a| !a.trim().is_empty()),
            scope: new.scope,
            expires_at,
            remember: new.remember,
            domains: new.domains,
            created_at: now,
            short: new.value.chars().count() < MIN_REDACT,
            last_used: None,
        };
        let key = account(&info.scope, &info.name);
        if info.remember {
            vault.set(&key, &new.value)?;
        } else if self.entries.iter().any(|e| e.account() == key && e.info.remember) {
            vault.delete(&key)?;
        }
        self.entries.retain(|e| e.account() != key);
        self.entries.push(Entry::new(info.clone(), new.value));
        Ok(info)
    }

    pub fn forget(&mut self, scope: &Scope, name: &str, vault: &dyn Vault) -> anyhow::Result<bool> {
        let key = account(scope, name);
        let Some(at) = self.entries.iter().position(|e| e.account() == key) else {
            return Ok(false);
        };
        if self.entries[at].info.remember {
            vault.delete(&key)?;
        }
        self.entries.remove(at);
        Ok(true)
    }

    /// Every secret at a bot's scope goes with the bot.
    pub fn forget_bot(&mut self, agent: &str, vault: &dyn Vault) {
        let scope = Scope::Bot(agent.into());
        let names: Vec<String> = self
            .entries
            .iter()
            .filter(|e| e.info.scope == scope)
            .map(|e| e.info.name.clone())
            .collect();
        for name in names {
            let _ = self.forget(&scope, &name, vault);
        }
    }

    /// Lengthen, shorten, or keep it in (or take it out of) the Keychain.
    pub fn update(
        &mut self,
        scope: &Scope,
        name: &str,
        period: Option<Period>,
        remember: Option<bool>,
        now: u64,
        vault: &dyn Vault,
    ) -> anyhow::Result<SecretInfo> {
        let key = account(scope, name);
        let max = self.prefs.max_secs;
        let Some(entry) = self.entries.iter_mut().find(|e| e.account() == key) else {
            bail!("no secret {name} at {}", scope.key());
        };
        if let Some(period) = period {
            entry.info.expires_at = expiry(period, now, max)?;
        }
        if let Some(remember) = remember {
            if remember && !entry.info.remember {
                vault.set(&key, &entry.value)?;
            } else if !remember && entry.info.remember {
                vault.delete(&key)?;
            }
            entry.info.remember = remember;
        }
        Ok(entry.info.clone())
    }

    /// Drop what has expired, from the Keychain too. Returns their names.
    pub fn sweep(&mut self, now: u64, vault: &dyn Vault) -> Vec<String> {
        let mut gone = Vec::new();
        self.entries.retain(|e| {
            let live = e.info.expires_at.is_none_or(|at| at > now);
            if !live {
                if e.info.remember {
                    let _ = vault.delete(&e.account());
                }
                gone.push(e.info.name.clone());
            }
            live
        });
        gone
    }

    /// What `agent` (in `group`) may use, narrowest scope first.
    pub fn visible(&self, agent: &str, group: Option<&str>, now: u64) -> Vec<SecretInfo> {
        let mut out: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| e.info.expires_at.is_none_or(|at| at > now))
            .filter(|e| e.info.scope.covers(agent, group))
            .collect();
        out.sort_by(|a, b| a.info.name.cmp(&b.info.name).then(a.info.scope.rank().cmp(&b.info.scope.rank())));
        out.dedup_by(|a, b| a.info.name == b.info.name);
        out.into_iter().map(|e| e.info.clone()).collect()
    }

    /// Every secret, for Settings.
    pub fn all(&self, now: u64) -> Vec<SecretInfo> {
        let mut out: Vec<SecretInfo> = self
            .entries
            .iter()
            .filter(|e| e.info.expires_at.is_none_or(|at| at > now))
            .map(|e| e.info.clone())
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name).then(a.scope.key().cmp(&b.scope.key())));
        out
    }

    /// The value `agent` gets for `name`, for Crew's own helpers in this
    /// process. Recorded as a use. Never sent to a socket client.
    pub fn take_for_use(
        &mut self,
        agent: &str,
        group: Option<&str>,
        name: &str,
        how: &str,
        domain: Option<&str>,
        now: u64,
    ) -> anyhow::Result<(SecretInfo, Zeroizing<String>)> {
        let entry = self
            .entries
            .iter_mut()
            .filter(|e| e.info.name == name && e.info.expires_at.is_none_or(|at| at > now))
            .filter(|e| e.info.scope.covers(agent, group))
            .min_by_key(|e| e.info.scope.rank())
            .with_context(|| format!("no secret {name} for {agent}: ask for it with crew secret request {name}"))?;
        entry.info.last_used = Some(SecretUse {
            at: now,
            agent: agent.into(),
            how: how.into(),
            domain: domain.map(str::to_string),
        });
        Ok((entry.info.clone(), entry.value.clone()))
    }

    /// `text` with every live value masked.
    pub fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let mut out: Cow<'a, str> = Cow::Borrowed(text);
        for e in &self.entries {
            for m in &e.masks {
                if out.contains(m.as_str()) {
                    out = Cow::Owned(out.replace(m.as_str(), MASK));
                }
            }
        }
        out
    }

    /// The secret whose value `text` holds, if one does.
    pub fn found_in(&self, text: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|e| e.masks.iter().any(|m| text.contains(m.as_str())))
            .map(|e| e.info.name.clone())
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn saved(&self) -> Saved {
        Saved {
            prefs: self.prefs,
            remembered: self
                .entries
                .iter()
                .filter(|e| e.info.remember)
                .map(|e| e.info.clone())
                .collect(),
        }
    }

    /// Settings and the remembered secrets, their values from the Keychain.
    /// An expired one is deleted there.
    pub fn load(path: &Path, now: u64, vault: &dyn Vault) -> Store {
        let saved: Saved = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut store = Store {
            entries: Vec::new(),
            prefs: saved.prefs,
        };
        for info in saved.remembered {
            let key = account(&info.scope, &info.name);
            if info.expires_at.is_some_and(|at| at <= now) {
                let _ = vault.delete(&key);
                continue;
            }
            if let Ok(Some(value)) = vault.get(&key) {
                store.entries.push(Entry::new(info, value));
            }
        }
        store
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.saved())?;
        write_private(path, &bytes)
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn store_path() -> PathBuf {
    crate::paths::home_dir().join("secrets.json")
}

fn vault() -> &'static dyn Vault {
    static VAULT: OnceLock<Keychain> = OnceLock::new();
    VAULT.get_or_init(Keychain::default)
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Store::default()))
}

/// Loaded once, when the daemon starts. Other processes (the window, `crew`)
/// never hold values: they ask the daemon.
pub fn start() {
    let loaded = Store::load(&store_path(), now_ms(), vault());
    if let Ok(mut s) = store().lock() {
        *s = loaded;
    }
}

/// Runs `f` on the daemon's store, saving afterwards when it changed.
pub fn with_store<T>(f: impl FnOnce(&mut Store, &dyn Vault) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    let out = f(&mut s, vault())?;
    s.save(&store_path())?;
    Ok(out)
}

/// The expired ones out, from memory and the Keychain.
pub fn sweep() -> Vec<String> {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    if s.is_empty() {
        return Vec::new();
    }
    let gone = s.sweep(now_ms(), vault());
    if !gone.is_empty() {
        let _ = s.save(&store_path());
    }
    gone
}

/// `text` with every live value masked. Cheap when there are none.
pub fn redact(text: &str) -> Cow<'_, str> {
    let s = store().lock().unwrap_or_else(|e| e.into_inner());
    if s.is_empty() {
        return Cow::Borrowed(text);
    }
    Cow::Owned(s.redact(text).into_owned())
}

/// Every string in `value`, masked.
pub fn redact_json(value: &mut serde_json::Value) {
    let s = store().lock().unwrap_or_else(|e| e.into_inner());
    if s.is_empty() {
        return;
    }
    redact_json_with(&s, value);
}

fn redact_json_with(s: &Store, value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => {
            if let Cow::Owned(masked) = s.redact(text) {
                *text = masked;
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(|v| redact_json_with(s, v)),
        serde_json::Value::Object(map) => map.values_mut().for_each(|v| redact_json_with(s, v)),
        _ => {}
    }
}

/// Whether any secret is live: callers skip their masking work when not.
pub fn active() -> bool {
    store().lock().map(|s| !s.is_empty()).unwrap_or(true)
}

/// The secret whose value `text` holds.
pub fn found_in(text: &str) -> Option<String> {
    let s = store().lock().unwrap_or_else(|e| e.into_inner());
    s.found_in(text)
}

/// `2026-12-01 18:00`, here.
pub fn local_label(ms: u64) -> String {
    match crate::cron::local_at((ms / 1000) as libc::time_t) {
        Ok(t) => format!("{:04}-{:02}-{:02} {:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute),
        Err(_) => ms.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct FakeVault(Mutex<HashMap<String, String>>);

    impl Vault for FakeVault {
        fn set(&self, account: &str, value: &str) -> anyhow::Result<()> {
            self.0.lock().unwrap().insert(account.into(), value.into());
            Ok(())
        }
        fn get(&self, account: &str) -> anyhow::Result<Option<Zeroizing<String>>> {
            Ok(self.0.lock().unwrap().get(account).cloned().map(Zeroizing::new))
        }
        fn delete(&self, account: &str) -> anyhow::Result<()> {
            self.0.lock().unwrap().remove(account);
            Ok(())
        }
    }

    const H: u64 = 3600 * 1000;

    fn new(name: &str, value: &str, scope: Scope, period: Period, remember: bool) -> NewSecret {
        NewSecret {
            name: name.into(),
            about: Some("GitHub 비밀번호".into()),
            scope,
            period,
            remember,
            domains: vec!["github.com".into()],
            value: Zeroizing::new(value.into()),
        }
    }

    #[test]
    fn periods_parse() {
        assert_eq!(parse_period("30m").unwrap(), Period::For(1800));
        assert_eq!(parse_period("8h").unwrap(), Period::For(8 * 3600));
        assert_eq!(parse_period("7d").unwrap(), Period::For(7 * 86400));
        assert_eq!(parse_period("forever").unwrap(), Period::Forever);
        assert!(matches!(parse_period("2030-01-02").unwrap(), Period::Until(_)));
        assert!(matches!(parse_period("2030-01-02T18:00").unwrap(), Period::Until(_)));
        assert!(parse_period("0h").is_err());
        assert!(parse_period("3w").is_err());
        assert!(parse_period("soon").is_err());
        assert!(parse_period("2030-13-02").is_err());
    }

    #[test]
    fn a_period_is_held_to_the_maximum_and_forever_means_the_maximum() {
        let max = Some(7 * 86400);
        assert_eq!(expiry(Period::For(3600), 0, max).unwrap(), Some(H));
        assert_eq!(expiry(Period::For(30 * 86400), 0, max).unwrap(), Some(7 * 24 * H));
        assert_eq!(expiry(Period::Forever, 0, max).unwrap(), Some(7 * 24 * H));
        // No maximum: until deleted is until deleted.
        assert_eq!(expiry(Period::Forever, 0, None).unwrap(), None);
        assert!(expiry(Period::Until(5), 10, max).is_err());
    }

    #[test]
    fn a_smaller_maximum_leaves_saved_secrets_alone() {
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("A_TOKEN", "abcdef123", Scope::All, Period::For(5 * 86400), false), 0, &v)
            .unwrap();
        s.set_prefs(Prefs { default_secs: 3600, max_secs: Some(86400) }).unwrap();
        assert_eq!(s.all(0)[0].expires_at, Some(5 * 24 * H));
        // A change from now on follows the new maximum.
        let info = s.update(&Scope::All, "A_TOKEN", Some(Period::For(3 * 86400)), None, 0, &v).unwrap();
        assert_eq!(info.expires_at, Some(24 * H));
    }

    #[test]
    fn names_are_env_names() {
        assert!(check_name("GITHUB_PW").is_ok());
        assert!(check_name("_X1").is_ok());
        for bad in ["", "github_pw", "1X", "A-B", "A B", &"A".repeat(65)] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn domains_are_hosts_and_cover_their_subdomains() {
        assert_eq!(clean_domain("https://GitHub.com/login?x=1").unwrap(), "github.com");
        assert_eq!(clean_domain("user@github.com:443").unwrap(), "github.com");
        assert!(clean_domain("").is_err());
        assert!(clean_domain("a b").is_err());
        let d = vec!["github.com".to_string()];
        assert!(domain_allowed(&d, "github.com"));
        assert!(domain_allowed(&d, "api.github.com"));
        assert!(!domain_allowed(&d, "evilgithub.com"));
        assert!(!domain_allowed(&d, "github.com.evil.io"));
    }

    #[test]
    fn every_common_form_of_a_value_is_masked() {
        let v = FakeVault::default();
        let mut s = Store::default();
        let value = "p@ss w/rd\"42";
        s.put(new("GITHUB_PW", value, Scope::All, Period::For(3600), false), 0, &v).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(value);
        let b64url = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value);
        let hex: String = value.bytes().map(|b| format!("{b:02x}")).collect();
        let json = serde_json::to_string(value).unwrap();
        for text in [
            value.to_string(),
            b64,
            b64url,
            url_encode(value),
            hex,
            hex_upper(value),
            json[1..json.len() - 1].to_string(),
        ] {
            let line = format!("before {text} after");
            let masked = s.redact(&line);
            assert!(!masked.contains(&text), "{text} left in {masked}");
            assert_eq!(masked, format!("before {MASK} after"));
            assert_eq!(s.found_in(&line).as_deref(), Some("GITHUB_PW"));
        }
        assert_eq!(s.redact("nothing here"), "nothing here");
    }

    fn hex_upper(v: &str) -> String {
        v.bytes().map(|b| format!("{b:02X}")).collect()
    }

    #[test]
    fn a_short_value_is_not_looked_for_and_says_so() {
        let v = FakeVault::default();
        let mut s = Store::default();
        let info = s.put(new("PIN", "1234", Scope::All, Period::For(3600), false), 0, &v).unwrap();
        assert!(info.short);
        assert_eq!(s.redact("call 1234"), "call 1234");
    }

    #[test]
    fn json_strings_are_masked_and_the_json_stays_whole() {
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("TOKEN", "ghp_secretvalue", Scope::All, Period::For(3600), false), 0, &v).unwrap();
        let mut j = serde_json::json!({"type": "message", "text": "token ghp_secretvalue", "rows": [{"t": "ghp_secretvalue"}]});
        redact_json_with(&s, &mut j);
        assert_eq!(j["text"], format!("token {MASK}"));
        assert_eq!(j["rows"][0]["t"], MASK);
        assert_eq!(j["type"], "message");
    }

    #[test]
    fn a_bot_sees_its_own_its_groups_and_everyones_narrowest_first() {
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("PW", "all-value-1", Scope::All, Period::For(3600), false), 0, &v).unwrap();
        s.put(new("PW", "bot-value-1", Scope::Bot("b1".into()), Period::For(3600), false), 0, &v).unwrap();
        s.put(new("G_ONLY", "group-value", Scope::Group("g1".into()), Period::For(3600), false), 0, &v).unwrap();
        s.put(new("OTHER", "other-value", Scope::Bot("b2".into()), Period::For(3600), false), 0, &v).unwrap();
        let seen: Vec<(String, Scope)> = s.visible("b1", Some("g1"), 0).into_iter().map(|i| (i.name, i.scope)).collect();
        assert_eq!(
            seen,
            vec![("G_ONLY".into(), Scope::Group("g1".into())), ("PW".into(), Scope::Bot("b1".into()))]
        );
        let (_, value) = s.take_for_use("b1", Some("g1"), "PW", "fill", Some("github.com"), 5).unwrap();
        assert_eq!(value.as_str(), "bot-value-1");
        let (_, value) = s.take_for_use("b3", None, "PW", "fill", None, 5).unwrap();
        assert_eq!(value.as_str(), "all-value-1");
        assert!(s.take_for_use("b1", None, "OTHER", "fill", None, 5).is_err());
        assert!(s.take_for_use("b3", None, "G_ONLY", "fill", None, 5).is_err());
        let used = s.visible("b1", Some("g1"), 6).into_iter().find(|i| i.name == "PW").unwrap();
        assert_eq!(used.last_used.unwrap().how, "fill");
    }

    #[test]
    fn expired_secrets_cannot_be_used_and_leave_the_keychain() {
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("PW", "remembered-1", Scope::All, Period::For(3600), true), 0, &v).unwrap();
        assert!(v.get("all/PW").unwrap().is_some());
        assert!(s.take_for_use("b", None, "PW", "fill", None, H + 1).is_err());
        assert_eq!(s.sweep(H + 1, &v), vec!["PW".to_string()]);
        assert!(v.get("all/PW").unwrap().is_none());
        assert_eq!(s.redact("remembered-1"), "remembered-1");
    }

    #[test]
    fn remembered_secrets_come_back_from_the_keychain_and_others_do_not() {
        let dir = std::env::temp_dir().join(format!("crew-secrets-{}-{}", std::process::id(), line!()));
        let path = dir.join("secrets.json");
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("KEPT", "kept-value-1", Scope::Bot("b1".into()), Period::For(3600), true), 0, &v).unwrap();
        s.put(new("MEMORY", "memory-value", Scope::Bot("b1".into()), Period::For(3600), false), 0, &v).unwrap();
        s.save(&path).unwrap();
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(!file.contains("kept-value-1") && !file.contains("memory-value"));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let back = Store::load(&path, 1, &v);
        let names: Vec<String> = back.all(1).into_iter().map(|i| i.name).collect();
        assert_eq!(names, vec!["KEPT".to_string()]);
        // Expired while the daemon was down: deleted from the Keychain at load.
        let gone = Store::load(&path, H + 1, &v);
        assert!(gone.all(H + 1).is_empty());
        assert!(v.get("bot/b1/KEPT").unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn forgetting_and_unremembering_delete_from_the_keychain() {
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("PW", "remembered-2", Scope::All, Period::For(3600), true), 0, &v).unwrap();
        s.update(&Scope::All, "PW", None, Some(false), 0, &v).unwrap();
        assert!(v.get("all/PW").unwrap().is_none());
        s.update(&Scope::All, "PW", None, Some(true), 0, &v).unwrap();
        assert!(v.get("all/PW").unwrap().is_some());
        assert!(s.forget(&Scope::All, "PW", &v).unwrap());
        assert!(v.get("all/PW").unwrap().is_none());
        assert!(s.all(0).is_empty());
        s.put(new("PW", "bot-only-value", Scope::Bot("b1".into()), Period::For(3600), true), 0, &v).unwrap();
        s.forget_bot("b1", &v);
        assert!(s.all(0).is_empty());
        assert!(v.get("bot/b1/PW").unwrap().is_none());
    }

    /// The real login Keychain. Run with `CREW_KEYCHAIN_TEST=1`: CI's
    /// Keychain may be locked.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_keychain_saves_reads_and_deletes() {
        if std::env::var("CREW_KEYCHAIN_TEST").is_err() {
            return;
        }
        let k = Keychain {
            service: format!("Crew Secret Test {}", std::process::id()),
        };
        k.set("all/TEST_PW", "keychain-value-1").unwrap();
        assert_eq!(k.get("all/TEST_PW").unwrap().unwrap().as_str(), "keychain-value-1");
        k.set("all/TEST_PW", "keychain-value-2").unwrap();
        assert_eq!(k.get("all/TEST_PW").unwrap().unwrap().as_str(), "keychain-value-2");
        k.delete("all/TEST_PW").unwrap();
        assert!(k.get("all/TEST_PW").unwrap().is_none());
        k.delete("all/TEST_PW").unwrap();
    }
}
