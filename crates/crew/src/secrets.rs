//! Secrets the user types into Crew for a bot to use without seeing
//! (docs/design/secrets.md).
//!
//! A value lives here and nowhere else: in this process's memory, and, when
//! the user keeps it, in `secrets.enc` (AES-256-GCM, its key one Keychain
//! item), with a Keychain copy of its own when asked. Nothing in this module
//! hands a value to a socket client; only a login id, which the user may
//! see, is listed. What leaves the daemon goes through [`redact`] first,
//! which turns any live value, and the forms it is commonly written in,
//! into `•••`.
//!
//! A kept secret stays until it is deleted. One that is not kept is for the
//! bot that asked, and goes when that turn ends.
//!
//! A value that goes can no longer be used at once, and is masked a while
//! longer (`LATE`): what is masked is the values in the store and those late
//! ones, in a list of its own (`masks`). A chat's rows hold what was said, and
//! are masked each time they are written, so a value is taken off that list
//! only once no row in memory holds it and no write that began before is
//! still under way (`drop_late`).

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock, TryLockError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{bail, Context};
use base64::Engine;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// What a value is replaced with wherever it would have shown.
pub const MASK: &str = "•••";
/// Shorter values are not looked for: `1234` would mask half a log.
pub const MIN_REDACT: usize = 6;
/// How long a value is still masked after it went: what background work says
/// after its turn, and rows on their way to a file, come in within it.
const LATE: Duration = Duration::from_secs(10 * 60);
const KEYCHAIN_SERVICE: &str = "Crew Secret";
/// The Keychain account holding the key of `secrets.enc`. A secret's own
/// account always has a `/`, so they cannot meet.
const STORE_KEY_ACCOUNT: &str = "store-key";

/// Who may use a secret.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Scope {
    Bot(String),
    Group(String),
    All,
}

impl Scope {
    /// How it is named in a Keychain account and in requests.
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
        if id.is_empty() || id.contains('/') {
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

/// Where a value is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Storage {
    /// Not kept: this daemon's memory, for the bot that asked, until its
    /// turn ends.
    #[default]
    Memory,
    /// Kept: `secrets.enc` in the Crew home, encrypted with a key in the
    /// Keychain, until deleted.
    Saved,
}

impl Storage {
    pub fn parse(text: &str) -> anyhow::Result<Storage> {
        match text {
            "" | "memory" => Ok(Storage::Memory),
            "saved" => Ok(Storage::Saved),
            other => bail!("unknown storage {other:?}: memory or saved"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Storage::Memory => "memory",
            Storage::Saved => "saved",
        }
    }
}

/// The last thing that happened to a secret, kept without its value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretActivity {
    /// `saved`, `updated`, `used`.
    pub kind: String,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// For a use: which helper (`fill`, `git`, `curl`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
}

/// Everything about a secret but its value, unless it is a login id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    pub scope: Scope,
    #[serde(default)]
    pub storage: Storage,
    /// A copy in a Keychain item of its own, besides `secrets.enc`.
    #[serde(default)]
    pub keychain: bool,
    #[serde(default)]
    pub domains: Vec<String>,
    pub created_at: u64,
    /// Too short to be looked for in output.
    #[serde(default)]
    pub short: bool,
    /// A login id the user may see again. Not masked: it is not a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<String>,
    /// The account it belongs to: its password's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity: Option<SecretActivity>,
}

/// A login: a site, an id the user may see, and a password never shown
/// again. Two secrets underneath (`GITHUB_ID`, `GITHUB_PW`), kept and
/// scoped together.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountInfo {
    /// `<scope>/<password name>`: how Settings names it.
    pub key: String,
    pub domains: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    pub scope: Scope,
    pub keychain: bool,
    /// `GITHUB_ID` and its value.
    pub user_name: String,
    pub user: String,
    /// `GITHUB_PW`; its value is never listed.
    pub pass_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_activity: Option<SecretActivity>,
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

/// The sites a secret may go to, each a domain a single owner holds: not
/// one word (`com`) and not a public suffix (`github.io`, `co.kr`), which
/// would let the value go to any site under it. `localhost` and addresses
/// are a site of their own.
pub fn clean_domains(list: &[String]) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    for d in list {
        let d = clean_domain(d)?;
        let own = d == "localhost" || d.parse::<std::net::IpAddr>().is_ok() || psl::domain_str(&d).is_some();
        if !own {
            bail!("domain {d:?} is shared by many sites; name the site itself, like github.com or me.github.io");
        }
        if !out.contains(&d) {
            out.push(d);
        }
    }
    Ok(out)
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
        let inner = &json[1..json.len() - 1];
        out.push(Zeroizing::new(inner.to_string()));
        // `\/`, and `\u0026` for `&`, `<`, `>` as Go writes JSON.
        out.push(Zeroizing::new(inner.replace('/', "\\/")));
        let go: String = inner
            .chars()
            .map(|c| match c {
                '&' | '<' | '>' => format!("\\u{:04x}", c as u32),
                c => c.to_string(),
            })
            .collect();
        out.push(Zeroizing::new(go));
    }
    // Percent-encoded with small hex, and a form's `+` for a space.
    out.push(Zeroizing::new(lower_percent(&url_encode(value))));
    out.push(Zeroizing::new(url_encode(value).replace("%20", "+")));
    // Base64 of the value with other bytes around it (`Basic user:pass`):
    // the characters that come from the value alone, at each of the three
    // places it can start in a block of three bytes.
    for engine in [&base64::engine::general_purpose::STANDARD_NO_PAD, &base64::engine::general_purpose::URL_SAFE_NO_PAD] {
        for lead in 0..3usize {
            let mut buf = Zeroizing::new(vec![0u8; lead]);
            buf.extend_from_slice(b);
            let whole = buf.len() / 3 * 3;
            let enc = Zeroizing::new(base64::Engine::encode(engine, &buf[..whole]));
            let skip = [0, 2, 3][lead];
            if enc.len() > skip {
                out.push(Zeroizing::new(enc[skip..].to_string()));
            }
        }
    }
    out.retain(|v| v.chars().count() >= MIN_REDACT);
    out.sort_by_key(|v| std::cmp::Reverse(v.len()));
    out.dedup_by(|a, b| a.as_str() == b.as_str());
    out
}

/// `%2F` written `%2f`.
fn lower_percent(encoded: &str) -> String {
    let mut out = String::with_capacity(encoded.len());
    let mut left = 0;
    for c in encoded.chars() {
        if c == '%' {
            left = 2;
            out.push(c);
        } else if left > 0 {
            left -= 1;
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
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

/// A Keychain item as Crew writes it: the value as its password, a label
/// people can read in Keychain Access, and what Crew needs to bring it back
/// in its comment.
pub struct VaultItem<'a> {
    pub account: &'a str,
    pub value: &'a str,
    pub label: &'a str,
    pub comment: Option<&'a str>,
}

/// Where Keychain copies and the file's key go. The Keychain in the app; a
/// map in tests.
pub trait Vault: Send + Sync {
    fn set(&self, item: VaultItem<'_>) -> anyhow::Result<()>;
    fn get(&self, account: &str) -> anyhow::Result<Option<Zeroizing<String>>>;
    fn delete(&self, account: &str) -> anyhow::Result<()>;
    /// Every item of the service: its account and its comment.
    fn list(&self) -> anyhow::Result<Vec<(String, Option<String>)>>;
}

/// The login Keychain, service `Crew Secret` (see `service_for`), on this Mac only (not
/// synchronized to iCloud).
pub struct Keychain {
    pub service: String,
}

impl Default for Keychain {
    fn default() -> Self {
        let home = crate::paths::home_dir();
        let default = user_home().map(|h| h.join("Library/Application Support/crew"));
        Keychain {
            service: service_for(&home, default.as_deref()),
        }
    }
}

/// The Keychain service for a Crew home. The usual home keeps
/// `Crew Secret`, the name its items have always had; any other home (a
/// `CREW_HOME` a bot may set) gets a service of its own, so a daemon started
/// there finds no key and no copy of the user's secrets.
fn service_for(home: &Path, default: Option<&Path>) -> String {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let home = real(home);
    if default.is_some_and(|d| real(d) == home) {
        return KEYCHAIN_SERVICE.into();
    }
    use sha2::Digest;
    let hash = sha2::Sha256::digest(home.as_os_str().as_encoded_bytes());
    let short: String = hash[..6].iter().map(|b| format!("{b:02x}")).collect();
    format!("{KEYCHAIN_SERVICE} {short}")
}

/// The user's home from the user database, not `$HOME`, which a caller sets.
fn user_home() -> Option<PathBuf> {
    crate::sys::user_home()
}

#[cfg(target_os = "macos")]
impl Vault for Keychain {
    fn set(&self, item: VaultItem<'_>) -> anyhow::Result<()> {
        use security_framework::passwords::{set_generic_password_options, PasswordOptions};
        // An update keeps the old label and comment, so it is written anew.
        self.delete(item.account)?;
        let mut options = PasswordOptions::new_generic_password(&self.service, item.account);
        options.set_label(item.label);
        options.set_description("Crew secret");
        if let Some(comment) = item.comment {
            options.set_comment(comment);
        }
        set_generic_password_options(item.value.as_bytes(), options).context("save to Keychain")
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
    fn list(&self) -> anyhow::Result<Vec<(String, Option<String>)>> {
        use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
        let found = match ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .service(&self.service)
            .load_attributes(true)
            .limit(Limit::All)
            .search()
        {
            Ok(found) => found,
            Err(err) if err.code() == -25300 => return Ok(Vec::new()),
            Err(err) => return Err(err).context("list Keychain"),
        };
        Ok(found
            .iter()
            .filter_map(|r| r.simplify_dict())
            .filter_map(|d| Some((d.get("acct")?.clone(), d.get("icmt").cloned())))
            .collect())
    }
}

#[cfg(not(target_os = "macos"))]
impl Vault for Keychain {
    fn set(&self, _: VaultItem<'_>) -> anyhow::Result<()> {
        bail!("keeping a secret needs the macOS Keychain")
    }
    fn get(&self, _: &str) -> anyhow::Result<Option<Zeroizing<String>>> {
        Ok(None)
    }
    fn delete(&self, _: &str) -> anyhow::Result<()> {
        Ok(())
    }
    fn list(&self) -> anyhow::Result<Vec<(String, Option<String>)>> {
        Ok(Vec::new())
    }
}

/// The forms one value is looked for in (`variants`).
type Forms = Arc<Vec<Zeroizing<String>>>;

struct Entry {
    info: SecretInfo,
    value: Zeroizing<String>,
    masks: Forms,
}

/// A value that went, still masked until then.
struct Late {
    masks: Forms,
    until: Instant,
}

impl Entry {
    fn new(info: SecretInfo, value: Zeroizing<String>) -> Entry {
        // A login id is shown, so it is not looked for.
        let masks = if info.shown.is_some() { Vec::new() } else { variants(&value) };
        Entry { info, value, masks: Arc::new(masks) }
    }
    fn account(&self) -> String {
        account(&self.info.scope, &self.info.name)
    }
    fn kept(&self) -> bool {
        self.info.storage == Storage::Saved
    }
}

fn account(scope: &Scope, name: &str) -> String {
    format!("{}/{name}", scope.key())
}

/// A Keychain copy: the value, `Crew · NAME`, and the rest in its comment
/// (no value there), so a Crew whose home was deleted can bring it back.
fn write_copy(vault: &dyn Vault, info: &SecretInfo, value: &str) -> anyhow::Result<()> {
    let comment = serde_json::to_string(&SecretInfo {
        last_activity: None,
        ..info.clone()
    })?;
    vault.set(VaultItem {
        account: &account(&info.scope, &info.name),
        value,
        label: &format!("Crew · {}", info.name),
        comment: Some(&comment),
    })
}

/// `secrets.json`: the kept secrets without their values.
#[derive(Default, Serialize, Deserialize)]
struct Index {
    #[serde(default)]
    kept: Vec<SecretInfo>,
}

/// Where the store keeps its files.
pub struct Files {
    pub index: PathBuf,
    pub sealed: PathBuf,
}

impl Files {
    pub fn in_dir(dir: &Path) -> Files {
        Files {
            index: dir.join("secrets.json"),
            sealed: dir.join("secrets.enc"),
        }
    }
}

/// All secrets of this daemon.
#[derive(Default)]
pub struct Store {
    entries: Vec<Entry>,
    /// `secrets.enc` was there and did not open (the Keychain locked, or
    /// its key gone). Saving moves it aside first instead of writing over
    /// the values it still holds.
    unread: bool,
    late: Vec<Late>,
}

/// A secret to save, from a card or Settings.
pub struct NewSecret {
    pub name: String,
    pub about: Option<String>,
    pub scope: Scope,
    pub storage: Storage,
    pub keychain: bool,
    pub domains: Vec<String>,
    pub value: Zeroizing<String>,
    /// A login id: listed with its value.
    pub shown: bool,
    pub account: Option<String>,
    /// Who saved it, for its activity.
    pub agent: Option<String>,
}

/// An account to add or change from Settings or a card. `pass: None` keeps
/// the password it has.
pub struct NewAccount {
    pub domains: Vec<String>,
    pub about: Option<String>,
    pub scope: Scope,
    pub storage: Storage,
    pub keychain: bool,
    /// The bots' names. `None`: the old account's, or new ones after the site.
    pub user_name: Option<String>,
    pub user: String,
    pub pass_name: Option<String>,
    pub pass: Option<Zeroizing<String>>,
    pub agent: Option<String>,
}

struct NewAccountNamed {
    new: NewAccount,
    user_name: String,
    pass_name: String,
}

/// `GITHUB_COM`: a site as the start of an env name.
fn site_stem(domain: &str) -> String {
    let host = domain.strip_prefix("www.").unwrap_or(domain);
    let mut stem: String = host
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' })
        .collect();
    if stem.chars().next().is_none_or(|c| c.is_ascii_digit()) {
        stem.insert(0, '_');
    }
    stem.truncate(56);
    stem
}

impl Store {
    fn find(&self, scope: &Scope, name: &str) -> Option<&Entry> {
        let key = account(scope, name);
        self.entries.iter().find(|e| e.account() == key)
    }

    /// The value kept at exactly this scope, for Settings to keep it while
    /// changing the rest. Stays in this process.
    pub fn value_at(&self, scope: &Scope, name: &str) -> Option<Zeroizing<String>> {
        self.find(scope, name).map(|e| e.value.clone())
    }

    /// Save one, replacing a secret of the same name and scope.
    pub fn put(&mut self, new: NewSecret, now: u64, vault: &dyn Vault) -> anyhow::Result<SecretInfo> {
        check_name(&new.name)?;
        if new.value.is_empty() {
            bail!("{} is empty", new.name);
        }
        if new.storage == Storage::Memory && new.keychain {
            bail!("a secret that is not kept has no Keychain copy");
        }
        let old = self.find(&new.scope, &new.name);
        let was_copied = old.is_some_and(|e| e.info.keychain);
        let kind = if old.is_some() { "updated" } else { "saved" };
        let info = SecretInfo {
            name: new.name,
            about: new.about.map(|a| a.trim().to_string()).filter(|a| !a.is_empty()),
            scope: new.scope,
            storage: new.storage,
            keychain: new.keychain,
            domains: new.domains,
            created_at: old.map(|e| e.info.created_at).unwrap_or(now),
            short: !new.shown && new.value.chars().count() < MIN_REDACT,
            shown: new.shown.then(|| new.value.to_string()),
            account: new.account,
            last_activity: Some(SecretActivity {
                kind: kind.into(),
                at: now,
                agent: new.agent,
                how: None,
                domain: None,
            }),
        };
        let key = account(&info.scope, &info.name);
        if info.keychain {
            write_copy(vault, &info, &new.value)?;
        } else if was_copied {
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
        if self.entries[at].info.keychain {
            vault.delete(&key)?;
        }
        self.entries.remove(at);
        drop_session(scope, name);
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

    /// `agent`'s turn ended: what it was given only for that turn goes.
    pub fn end_turn(&mut self, agent: &str) -> Vec<String> {
        let scope = Scope::Bot(agent.into());
        let (gone, kept): (Vec<Entry>, Vec<Entry>) =
            std::mem::take(&mut self.entries).into_iter().partition(|e| !e.kept() && e.info.scope == scope);
        self.entries = kept;
        for e in &gone {
            drop_session(&scope, &e.info.name);
        }
        gone.into_iter().map(|e| e.info.name).collect()
    }

    /// Keep a Keychain copy, or drop it. An account does it as one.
    pub fn set_keychain(&mut self, scope: &Scope, name: &str, on: bool, vault: &dyn Vault) -> anyhow::Result<SecretInfo> {
        let names = self.account_names(scope, name);
        let mut out = None;
        for n in names {
            let key = account(scope, &n);
            let Some(entry) = self.entries.iter_mut().find(|e| e.account() == key) else {
                bail!("no secret {n} at {}", scope.key());
            };
            if !entry.kept() {
                bail!("{n} is not kept, so it has no Keychain copy");
            }
            if on && !entry.info.keychain {
                entry.info.keychain = true;
                write_copy(vault, &entry.info, &entry.value)?;
            } else if !on && entry.info.keychain {
                vault.delete(&key)?;
                entry.info.keychain = false;
            }
            if n == name {
                out = Some(entry.info.clone());
            }
        }
        out.with_context(|| format!("no secret {name} at {}", scope.key()))
    }

    /// `name`, or every name of the account it is in.
    fn account_names(&self, scope: &Scope, name: &str) -> Vec<String> {
        match self.find(scope, name).and_then(|e| e.info.account.clone()) {
            Some(pass) => self
                .entries
                .iter()
                .filter(|e| e.info.scope == *scope && e.info.account.as_deref() == Some(&pass))
                .map(|e| e.info.name.clone())
                .collect(),
            None => vec![name.to_string()],
        }
    }

    /// Add an account, or change one: its site, id, password (or keep it),
    /// scope, or Keychain copy.
    pub fn put_account(&mut self, new: NewAccount, old: Option<&str>, now: u64, vault: &dyn Vault) -> anyhow::Result<AccountInfo> {
        let (user_name, pass_name) = self.account_names_for(&new, old)?;
        self.put_named_account(NewAccountNamed { new, user_name, pass_name }, old, now, vault)
    }

    /// The names an account goes by: given, the old account's, or new ones
    /// after its site that no other secret at that scope has.
    fn account_names_for(&self, new: &NewAccount, old: Option<&str>) -> anyhow::Result<(String, String)> {
        if let (Some(u), Some(p)) = (&new.user_name, &new.pass_name) {
            return Ok((u.clone(), p.clone()));
        }
        if let Some(old) = old {
            let (scope, pass) = split_account_key(old)?;
            if let Some(user) = self
                .entries
                .iter()
                .find(|e| e.info.scope == scope && e.info.account.as_deref() == Some(&pass) && e.info.shown.is_some())
            {
                return Ok((
                    new.user_name.clone().unwrap_or_else(|| user.info.name.clone()),
                    new.pass_name.clone().unwrap_or(pass),
                ));
            }
        }
        let stem = site_stem(new.domains.first().context("an account needs its site, like github.com")?);
        let taken = |n: &str| self.find(&new.scope, n).is_some();
        for i in 1.. {
            let suffix = if i == 1 { String::new() } else { format!("_{i}") };
            let (u, p) = (format!("{stem}{suffix}_ID"), format!("{stem}{suffix}_PW"));
            if !taken(&u) && !taken(&p) {
                return Ok((u, p));
            }
        }
        unreachable!("an unused suffix is always found")
    }

    fn put_named_account(&mut self, named: NewAccountNamed, old: Option<&str>, now: u64, vault: &dyn Vault) -> anyhow::Result<AccountInfo> {
        let NewAccountNamed { new, user_name, pass_name } = named;
        check_name(&user_name)?;
        check_name(&pass_name)?;
        if user_name == pass_name {
            bail!("the id and the password need names of their own");
        }
        if new.user.trim().is_empty() {
            bail!("the id is empty");
        }
        if new.domains.is_empty() {
            bail!("an account needs its site, like github.com");
        }
        let kept = match new.pass {
            Some(p) => p,
            None => {
                let old = old.context("a new account needs its password")?;
                let (scope, pass) = split_account_key(old)?;
                self.find(&scope, &pass)
                    .map(|e| e.value.clone())
                    .with_context(|| format!("no account {old}"))?
            }
        };
        let created = old
            .and_then(|o| split_account_key(o).ok())
            .and_then(|(scope, pass)| self.find(&scope, &pass).map(|e| e.info.created_at));
        if let Some(old) = old {
            self.forget_account(old, vault)?;
        }
        let shared = |name: String, value: Zeroizing<String>, shown: bool| NewSecret {
            name,
            about: new.about.clone(),
            scope: new.scope.clone(),
            storage: new.storage,
            keychain: new.keychain,
            domains: new.domains.clone(),
            value,
            shown,
            account: Some(pass_name.clone()),
            agent: new.agent.clone(),
        };
        self.put(shared(user_name.clone(), Zeroizing::new(new.user.trim().to_string()), true), now, vault)?;
        self.put(shared(pass_name.clone(), kept, false), now, vault)?;
        if let Some(created) = created {
            for e in self.entries.iter_mut().filter(|e| {
                e.info.scope == new.scope && e.info.account.as_deref() == Some(pass_name.as_str())
            }) {
                e.info.created_at = created;
                if let Some(a) = e.info.last_activity.as_mut() {
                    a.kind = "updated".into();
                }
            }
        }
        self.account(&account(&new.scope, &pass_name))
            .context("the account was not saved")
    }

    pub fn forget_account(&mut self, key: &str, vault: &dyn Vault) -> anyhow::Result<bool> {
        let (scope, pass) = split_account_key(key)?;
        let names: Vec<String> = self
            .entries
            .iter()
            .filter(|e| e.info.scope == scope && e.info.account.as_deref() == Some(&pass))
            .map(|e| e.info.name.clone())
            .collect();
        for n in &names {
            self.forget(&scope, n, vault)?;
        }
        Ok(!names.is_empty())
    }

    fn account(&self, key: &str) -> Option<AccountInfo> {
        self.all_accounts().into_iter().find(|a| a.key == key)
    }

    /// Every account, one-offs included: what the daemon uses a login by.
    /// Settings lists only the kept ones (`accounts`).
    pub fn all_accounts(&self) -> Vec<AccountInfo> {
        let mut out = Vec::new();
        for pass in self.entries.iter().filter(|e| e.info.shown.is_none()) {
            let Some(acct) = pass.info.account.as_deref().filter(|a| *a == pass.info.name) else {
                continue;
            };
            let Some(user) = self.entries.iter().find(|e| {
                e.info.scope == pass.info.scope && e.info.account.as_deref() == Some(acct) && e.info.shown.is_some()
            }) else {
                continue;
            };
            out.push(AccountInfo {
                key: pass.account(),
                domains: pass.info.domains.clone(),
                about: pass.info.about.clone(),
                scope: pass.info.scope.clone(),
                keychain: pass.info.keychain,
                user_name: user.info.name.clone(),
                user: user.info.shown.clone().unwrap_or_default(),
                pass_name: pass.info.name.clone(),
                last_activity: pass.info.last_activity.clone(),
            });
        }
        out.sort_by(|a, b| a.domains.cmp(&b.domains).then(a.key.cmp(&b.key)));
        out
    }

    /// The kept accounts, for Settings: an id and a password under one site.
    pub fn accounts(&self) -> Vec<AccountInfo> {
        let kept: Vec<String> = self.entries.iter().filter(|e| e.kept()).map(|e| e.account()).collect();
        self.all_accounts()
            .into_iter()
            .filter(|a| kept.contains(&a.key))
            .collect()
    }

    /// The value of `name` that `agent` (in `group`) may use, the narrowest
    /// scope first. Only kept secrets: a one-off belongs to its own turn. For
    /// Crew starting a process with it; never sent to a socket client.
    pub fn value_for(
        &self,
        agent: &str,
        group: Option<&str>,
        name: &str,
    ) -> Option<Zeroizing<String>> {
        self.entries
            .iter()
            .filter(|e| e.kept() && e.info.name == name && e.info.scope.covers(agent, group))
            .min_by_key(|e| e.info.scope.rank())
            .map(|e| e.value.clone())
    }

    /// A number that changes when the value of any secret named `name` does,
    /// for noting that a key was refused. Not stored anywhere.
    pub fn fingerprint(&self, name: &str) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let mut values: Vec<(String, &str)> = self
            .entries
            .iter()
            .filter(|e| e.kept() && e.info.name == name)
            .map(|e| (e.info.scope.key(), e.value.as_str()))
            .collect();
        if values.is_empty() {
            return None;
        }
        values.sort();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        values.hash(&mut h);
        Some(h.finish())
    }

    /// What `agent` (in `group`) may use, narrowest scope first.
    pub fn visible(&self, agent: &str, group: Option<&str>) -> Vec<SecretInfo> {
        let mut out: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| e.info.scope.covers(agent, group))
            .collect();
        out.sort_by(|a, b| a.info.name.cmp(&b.info.name).then(a.info.scope.rank().cmp(&b.info.scope.rank())));
        out.dedup_by(|a, b| a.info.name == b.info.name);
        out.into_iter().map(|e| e.info.clone()).collect()
    }

    /// Every kept secret, for Settings. One-off ones are not listed.
    pub fn all(&self) -> Vec<SecretInfo> {
        let mut out: Vec<SecretInfo> = self.entries.iter().filter(|e| e.kept()).map(|e| e.info.clone()).collect();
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
            .filter(|e| e.info.name == name && e.info.scope.covers(agent, group))
            .min_by_key(|e| e.info.scope.rank())
            .with_context(|| format!("no secret {name} for {agent}: ask for it with crew secret request {name}"))?;
        entry.info.last_activity = Some(SecretActivity {
            kind: "used".into(),
            at: now,
            agent: Some(agent.into()),
            how: Some(how.into()),
            domain: domain.map(str::to_string),
        });
        Ok((entry.info.clone(), entry.value.clone()))
    }

    /// What is masked: every value here, and those that went a moment ago.
    fn masks(&self) -> Masks {
        let live = self.entries.iter().map(|e| &e.masks);
        Masks(live.chain(self.late.iter().map(|l| &l.masks)).filter(|m| !m.is_empty()).cloned().collect())
    }

    /// What each value is looked for in, for `keep_late`.
    fn forms(&self) -> Vec<Forms> {
        self.entries.iter().map(|e| e.masks.clone()).filter(|m| !m.is_empty()).collect()
    }

    /// Of `before`, the values no entry has any more: each is masked until
    /// `until`.
    fn keep_late(&mut self, before: Vec<Forms>, until: Instant) -> Masks {
        let gone: Vec<Forms> = before.into_iter().filter(|m| !self.entries.iter().any(|e| e.masks == *m)).collect();
        for masks in &gone {
            match self.late.iter_mut().find(|l| l.masks == *masks) {
                Some(late) => late.until = until,
                None => self.late.push(Late { masks: masks.clone(), until }),
            }
        }
        Masks(gone.into())
    }

    #[cfg(test)]
    pub fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        self.masks().redact(text)
    }

    /// One registered value for a sweep. Not a value that went (`late`):
    /// those are already being masked, and a deleted value cannot be found.
    /// A login id (`shown`) is empty on purpose.
    pub fn sweep_snap(&self) -> SweepSnap {
        let secrets = self
            .entries
            .iter()
            .filter(|e| e.info.shown.is_none() && !e.masks.is_empty())
            .map(|e| SweepSecret {
                id: e.account(),
                name: e.info.name.clone(),
                forms: e.masks.clone(),
            })
            .collect();
        SweepSnap { ticket: SWEEP_TICKET.fetch_add(1, Ordering::Relaxed), secrets }
    }

    /// Whether the registered set is still the one `snap` took: same ids,
    /// same forms. A change means the sweep has to look again.
    pub fn sweep_unchanged(&self, snap: &SweepSnap) -> bool {
        let live: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| e.info.shown.is_none() && !e.masks.is_empty())
            .collect();
        if live.len() != snap.secrets.len() {
            return false;
        }
        live.iter().all(|e| snap.secrets.iter().any(|s| s.id == e.account() && s.forms == e.masks))
    }

    /// The secret whose value `text` holds, if one does.
    pub fn found_in(&self, text: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|e| e.masks.iter().any(|m| text.contains(m.as_str())))
            .map(|e| e.info.name.clone())
    }

    /// The secret whose value `text` starts with.
    fn name_at(&self, text: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|e| e.masks.iter().any(|m| text.starts_with(m.as_str())))
            .map(|e| e.info.name.clone())
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The kept secrets: names from `secrets.json`, values from
    /// `secrets.enc`, and any Keychain copy Crew no longer lists (a deleted
    /// Crew home) brought back from its own comment. One whose value cannot
    /// be read is left out, and said.
    pub fn load(files: &Files, vault: &dyn Vault) -> Store {
        let index: Index = std::fs::read(&files.index)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let copies: HashMap<String, Option<String>> = match vault.list() {
            Ok(list) => list.into_iter().collect(),
            Err(err) => {
                eprintln!("[crew] secrets: {err:#}");
                HashMap::new()
            }
        };
        let mut unread = false;
        let sealed = if index.kept.iter().any(|i| i.storage == Storage::Saved) || files.sealed.exists() {
            match open_sealed(&files.sealed, vault) {
                Ok(sealed) => sealed,
                Err(err) => {
                    eprintln!("[crew] secrets: {err:#}");
                    unread = true;
                    Sealed::default()
                }
            }
        } else {
            Sealed::default()
        };
        // Which secrets there are, and where each may be used: the sealed
        // copy when there is one. The index is only a list for reading.
        let sealed_infos = sealed.infos.is_some();
        let kept = match sealed.infos {
            Some(infos) => {
                for i in &index.kept {
                    let same = infos.iter().any(|s| s.name == i.name && guarded(s) == guarded(i));
                    if !same {
                        eprintln!("[crew] secrets: secrets.json was changed for {}; the sealed copy is used", i.name);
                    }
                }
                infos
            }
            None => index.kept,
        };
        let sealed = sealed.values;
        let mut store = Store { unread, ..Store::default() };
        for mut info in kept.into_iter().filter(|i| i.storage == Storage::Saved) {
            let key = account(&info.scope, &info.name);
            // Deleted in Keychain Access: Crew's own copy goes on.
            info.keychain = info.keychain && copies.contains_key(&key);
            let value = sealed.get(&key).cloned().or_else(|| {
                if info.keychain {
                    vault.get(&key).ok().flatten()
                } else {
                    None
                }
            });
            match value {
                Some(value) => store.entries.push(Entry::new(info, value)),
                None => eprintln!("[crew] secrets: {} could not be read back; ask for it again", info.name),
            }
        }
        for (key, comment) in copies {
            // Brought back from its own copy only with no sealed list to go
            // by (a Crew home deleted): a sealed list names all there are.
            if sealed_infos || key == STORE_KEY_ACCOUNT || store.entries.iter().any(|e| e.account() == key) {
                continue;
            }
            let Some(mut info) = comment.and_then(|c| serde_json::from_str::<SecretInfo>(&c).ok()) else {
                continue;
            };
            if account(&info.scope, &info.name) != key {
                continue;
            }
            info.storage = Storage::Saved;
            info.keychain = true;
            if let Ok(Some(value)) = vault.get(&key) {
                store.entries.push(Entry::new(info, value));
            }
        }
        store
    }

    pub fn save(&mut self, files: &Files, vault: &dyn Vault) -> anyhow::Result<()> {
        if self.unread {
            // Kept beside, never written over: once the Keychain opens it
            // again, the values in it can be brought back.
            let at = now_ms();
            for path in [&files.sealed, &files.index] {
                if path.exists() {
                    let mut aside = path.as_os_str().to_owned();
                    aside.push(format!(".unread-{at}"));
                    std::fs::rename(path, &aside).with_context(|| format!("keep {} aside", path.display()))?;
                    eprintln!("[crew] secrets: {} did not open; kept as {}", path.display(), PathBuf::from(&aside).display());
                }
            }
            self.unread = false;
        }
        let index = Index {
            kept: self.entries.iter().filter(|e| e.kept()).map(|e| e.info.clone()).collect(),
        };
        let saved: HashMap<String, String> = self
            .entries
            .iter()
            .filter(|e| e.kept())
            .map(|e| (e.account(), e.value.to_string()))
            .collect();
        if saved.is_empty() {
            let _ = std::fs::remove_file(&files.sealed);
        } else {
            let sealed = SealedV2 { v: 2, values: saved, infos: index.kept.clone() };
            let plain = Zeroizing::new(serde_json::to_vec(&sealed)?);
            // The values' copies in `sealed` are wiped as it goes.
            let SealedV2 { values, .. } = sealed;
            for (_, mut v) in values {
                zeroize::Zeroize::zeroize(&mut v);
            }
            write_private(&files.sealed, &seal(&plain, &*store_key(vault, true)?)?)?;
        }
        write_private(&files.index, &serde_json::to_vec_pretty(&index)?)
    }
}

/// `bot/<id>/GITHUB_PW` → its scope and the password's name.
fn split_account_key(key: &str) -> anyhow::Result<(Scope, String)> {
    let (scope, name) = key.rsplit_once('/').with_context(|| format!("no such account {key:?}"))?;
    let scope = Scope::parse_key(scope).with_context(|| format!("no such account {key:?}"))?;
    check_name(name)?;
    Ok((scope, name.to_string()))
}

/// The key of `secrets.enc`, from its Keychain item; made once when `make`.
fn store_key(vault: &dyn Vault, make: bool) -> anyhow::Result<Zeroizing<[u8; 32]>> {
    let engine = base64::engine::general_purpose::STANDARD;
    if let Some(b64) = vault.get(STORE_KEY_ACCOUNT)? {
        let bytes = Zeroizing::new(engine.decode(b64.as_bytes()).context("secrets key")?);
        let mut key = Zeroizing::new([0u8; 32]);
        if bytes.len() != 32 {
            bail!("the secrets key in the Keychain is not 32 bytes");
        }
        key.copy_from_slice(&bytes);
        return Ok(key);
    }
    if !make {
        bail!("no secrets key in the Keychain");
    }
    let mut key = Zeroizing::new([0u8; 32]);
    random(&mut key[..])?;
    vault.set(VaultItem {
        account: STORE_KEY_ACCOUNT,
        value: &Zeroizing::new(engine.encode(&key[..])),
        label: "Crew · secrets key",
        comment: None,
    })?;
    Ok(key)
}

fn random(buf: &mut [u8]) -> anyhow::Result<()> {
    getrandom::fill(buf).map_err(|e| anyhow::anyhow!("no random bytes from the system: {e}"))
}

/// `nonce ‖ AES-256-GCM(plain)`.
fn seal(plain: &[u8], key: &[u8; 32]) -> anyhow::Result<Vec<u8>> {
    let mut nonce = [0u8; 12];
    random(&mut nonce)?;
    let sealed = Aes256Gcm::new_from_slice(key)
        .map_err(|_| anyhow::anyhow!("secrets key"))?
        .encrypt(Nonce::from_slice(&nonce), plain)
        .map_err(|_| anyhow::anyhow!("encrypt secrets"))?;
    Ok([nonce.to_vec(), sealed].concat())
}

fn unseal(bytes: &[u8], key: &[u8; 32]) -> anyhow::Result<Zeroizing<Vec<u8>>> {
    if bytes.len() < 12 {
        bail!("secrets.enc is cut short");
    }
    let plain = Aes256Gcm::new_from_slice(key)
        .map_err(|_| anyhow::anyhow!("secrets key"))?
        .decrypt(Nonce::from_slice(&bytes[..12]), &bytes[12..])
        .map_err(|_| anyhow::anyhow!("secrets.enc does not open with the key in the Keychain"))?;
    Ok(Zeroizing::new(plain))
}

/// What `secrets.enc` holds. Since v2, also each kept secret's info
/// (scope, sites, account): sealed with the values, so editing
/// `secrets.json` cannot move a secret to another bot or another site.
#[derive(Default)]
struct Sealed {
    values: HashMap<String, Zeroizing<String>>,
    /// `None` for a file written before v2: its infos come from the index
    /// once more, and the next save seals them.
    infos: Option<Vec<SecretInfo>>,
}

#[derive(Serialize, Deserialize)]
struct SealedV2 {
    v: u32,
    values: HashMap<String, String>,
    infos: Vec<SecretInfo>,
}

fn open_sealed(path: &Path, vault: &dyn Vault) -> anyhow::Result<Sealed> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Sealed::default()),
        Err(err) => return Err(err).context("read secrets.enc"),
    };
    let plain = unseal(&bytes, &*store_key(vault, false)?)?;
    let json: serde_json::Value = serde_json::from_slice(&plain).context("secrets.enc")?;
    if json.get("v").is_some() {
        let v2: SealedV2 = serde_json::from_value(json).context("secrets.enc")?;
        return Ok(Sealed {
            values: v2.values.into_iter().map(|(k, v)| (k, Zeroizing::new(v))).collect(),
            infos: Some(v2.infos),
        });
    }
    let map: HashMap<String, String> = serde_json::from_value(json).context("secrets.enc")?;
    Ok(Sealed {
        values: map.into_iter().map(|(k, v)| (k, Zeroizing::new(v))).collect(),
        infos: None,
    })
}

/// The parts of an info that say where and by whom a secret may be used.
fn guarded(i: &SecretInfo) -> (&Scope, &Vec<String>, &Option<String>, &Option<String>) {
    (&i.scope, &i.domains, &i.account, &i.shown)
}

fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        // Session cookies sit beside the bot's folder. The directory itself
        // is this user only, including one an older build left at 0755.
        if dir.file_name().is_some_and(|name| name == "secret-sessions") {
            crate::sys::fs::make_dir_private(dir)?;
        }
    }
    // Unique temp name, not followed if that name is a symlink.
    crate::paths::write_atomic(path, bytes)?;
    Ok(())
}

/// A small file in the Crew home that only this daemon could have written:
/// sealed with the key of `secrets.enc`, its name bound in, so neither a file
/// a bot wrote nor another sealed file put in its place opens. `None` when
/// there is none, or it does not open.
pub fn read_sealed(name: &str) -> Option<Zeroizing<Vec<u8>>> {
    let bytes = std::fs::read(crate::paths::home_dir().join(name)).ok()?;
    let key = store_key(vault(), false).ok()?;
    if bytes.len() < 12 {
        return None;
    }
    let plain = Aes256Gcm::new_from_slice(&key[..])
        .ok()?
        .decrypt(
            Nonce::from_slice(&bytes[..12]),
            aes_gcm::aead::Payload { msg: &bytes[12..], aad: name.as_bytes() },
        )
        .ok()?;
    Some(Zeroizing::new(plain))
}

/// Writes what [`read_sealed`] reads.
pub fn write_sealed(name: &str, plain: &[u8]) -> anyhow::Result<()> {
    let key = store_key(vault(), true)?;
    let mut nonce = [0u8; 12];
    random(&mut nonce)?;
    let sealed = Aes256Gcm::new_from_slice(&key[..])
        .map_err(|_| anyhow::anyhow!("secrets key"))?
        .encrypt(Nonce::from_slice(&nonce), aes_gcm::aead::Payload { msg: plain, aad: name.as_bytes() })
        .map_err(|_| anyhow::anyhow!("seal {name}"))?;
    write_private(&crate::paths::home_dir().join(name), &[nonce.to_vec(), sealed].concat())
}

/// Where a sign-in with `name` keeps its session (cookies and storage, for
/// Playwright's `storageState`): in the Crew home, outside any bot's
/// folder, and deleted with the secret.
pub fn session_path(scope: &Scope, name: &str) -> PathBuf {
    let scope = scope.key().replace('/', "_");
    crate::paths::home_dir().join("secret-sessions").join(format!("{scope}__{name}.json"))
}

fn drop_session(scope: &Scope, name: &str) {
    let _ = std::fs::remove_file(session_path(scope, name));
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn files() -> Files {
    Files::in_dir(&crate::paths::home_dir())
}

#[cfg(not(test))]
fn vault() -> &'static dyn Vault {
    static VAULT: OnceLock<Keychain> = OnceLock::new();
    VAULT.get_or_init(Keychain::default)
}

/// Tests never touch the login Keychain through the daemon's store.
#[cfg(test)]
fn vault() -> &'static dyn Vault {
    static VAULT: OnceLock<tests::FakeVault> = OnceLock::new();
    VAULT.get_or_init(tests::FakeVault::default)
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Store::default()))
}

fn lock() -> MutexGuard<'static, Store> {
    store().lock().unwrap_or_else(|e| e.into_inner())
}

/// The store's lock, when it is free.
fn lock_now() -> Option<MutexGuard<'static, Store>> {
    match store().try_lock() {
        Ok(s) => Some(s),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// The list the masking reads, apart from the store: a save of the secrets
/// holds the store's lock while it reads the Keychain, which can wait on a
/// dialog, and no chat's output, page or save waits on that.
fn masked() -> &'static RwLock<Masks> {
    static MASKED: OnceLock<RwLock<Masks>> = OnceLock::new();
    MASKED.get_or_init(RwLock::default)
}

/// The masking goes by `s` from here on. With the store's lock held, so two
/// changes land in order.
fn publish(s: &Store) {
    *masked().write().unwrap_or_else(|e| e.into_inner()) = s.masks();
}

/// Loaded once, when the daemon starts. Other processes (the window, `crew`)
/// never hold values: they ask the daemon.
pub fn start() {
    let loaded = Store::load(&files(), vault());
    let mut s = lock();
    *s = loaded;
    publish(&s);
    drop(s);
    crate::cli_copies::mask_all();
}

/// Runs `f` on the daemon's store, saving afterwards. A value `f` takes out
/// (deleted, written over, gone with its bot) is masked a while longer, and
/// the chats in memory lose it now. One it puts in leaves the copies of the
/// notes a bot was told.
pub fn with_store<T>(f: impl FnOnce(&mut Store, &dyn Vault) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let (out, gone, new) = {
        let mut s = lock();
        let before = s.forms();
        let out = f(&mut s, vault());
        let new = s.forms().iter().any(|m| !before.contains(m));
        // On an error too: `f` may have taken some out before it.
        let gone = s.keep_late(before, Instant::now() + LATE);
        publish(&s);
        (out.and_then(|out| s.save(&files(), vault()).map(|()| out)), gone, new)
    };
    scrub(&gone);
    if new {
        crate::cli_copies::mask_all();
    }
    out
}

/// Reads the store without saving.
pub fn read_store<T>(f: impl FnOnce(&Store) -> T) -> T {
    f(&lock())
}

/// `agent`'s turn ended: its one-off secrets go.
pub fn end_turn(agent: &str) -> Vec<String> {
    let (names, gone) = {
        let mut s = lock();
        if s.is_empty() {
            return Vec::new();
        }
        let before = s.forms();
        let names = s.end_turn(agent);
        let gone = s.keep_late(before, Instant::now() + LATE);
        publish(&s);
        (names, gone)
    };
    scrub(&gone);
    names
}

/// The chats in memory, and what the archive holds of them, lose the values
/// of `gone`. False when a reply being written still has one.
fn scrub(gone: &Masks) -> bool {
    if gone.is_empty() {
        return true;
    }
    crate::archive_index::scrub(gone);
    crate::transcript::scrub(gone)
}

/// The values that went by `now` less `LATE` are masked no longer. The rows
/// that came with one since it went lose it first. No chat is saved from then
/// until the list is without it: a save has the rows and the list of before,
/// or those of after. When the store is busy (its lock may wait on a Keychain
/// dialog, which the saves must not), this is left for the next round.
pub fn drop_late(now: Instant) {
    let Some(due) = lock_now().map(|s| s.late.iter().filter(|l| l.until <= now).map(|l| l.masks.clone()).collect())
    else {
        return;
    };
    let due = Masks(due);
    if due.is_empty() {
        return;
    }
    crate::transcript::between_saves(|| {
        if !scrub(&due) {
            return;
        }
        let Some(mut s) = lock_now() else { return };
        s.late.retain(|l| l.until > now || !due.0.contains(&l.masks));
        publish(&s);
    });
}

/// `text` with every value masked. Cheap when there are none.
pub fn redact(text: &str) -> Cow<'_, str> {
    masks().redact(text)
}

/// Spans a leftmost-longest pass would mask. One scan per form, then the
/// longer span when two start together, and none that overlaps an earlier one.
pub(crate) fn spans(hay: &[u8], forms: &[&[u8]]) -> Vec<(usize, usize)> {
    let mut hits = Vec::new();
    for form in forms {
        let n = form.len();
        if n == 0 || hay.len() < n {
            continue;
        }
        let last = hay.len() - n;
        let b0 = form[0];
        let mut i = 0;
        while i <= last {
            if hay[i] == b0 && &hay[i..i + n] == *form {
                hits.push((i, i + n));
                i += n;
            } else {
                i += 1;
            }
        }
    }
    if hits.is_empty() {
        return hits;
    }
    hits.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut out = Vec::new();
    let mut taken = 0usize;
    let mut i = 0;
    while i < hits.len() {
        if hits[i].0 < taken {
            i += 1;
            continue;
        }
        let start = hits[i].0;
        let mut best = i;
        let mut j = i;
        while j < hits.len() && hits[j].0 == start {
            if hits[j].1 > hits[best].1 {
                best = j;
            }
            j += 1;
        }
        out.push(hits[best]);
        taken = hits[best].1;
        i = j;
    }
    out
}

/// `text` with each value masked, longer spans first so a short value that
/// sits inside a longer one does not leave the tail.
fn mask_with<'a, 'm>(masks: impl Iterator<Item = &'m Zeroizing<String>>, text: &'a str) -> (Cow<'a, str>, usize) {
    let owned: Vec<&str> = masks.map(|m| m.as_str()).filter(|s| !s.is_empty()).collect();
    if owned.is_empty() || text.is_empty() {
        return (Cow::Borrowed(text), 0);
    }
    let forms: Vec<&[u8]> = owned.iter().map(|s| s.as_bytes()).collect();
    let found = spans(text.as_bytes(), &forms);
    if found.is_empty() {
        return (Cow::Borrowed(text), 0);
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    let mut count = 0usize;
    for (start, end) in found {
        if !text.is_char_boundary(start) || !text.is_char_boundary(end) || start < last {
            continue;
        }
        out.push_str(&text[last..start]);
        out.push_str(MASK);
        last = end;
        count += 1;
    }
    if count == 0 {
        return (Cow::Borrowed(text), 0);
    }
    out.push_str(&text[last..]);
    note_places(count as u64);
    (Cow::Owned(out), count)
}

/// While a sweep's in-memory pass is rewriting, each replacement adds up.
/// The disk walk counts its own places and leaves this off, so a file is
/// not counted twice.
static COUNT_PLACES: AtomicBool = AtomicBool::new(false);
static PLACES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn places_on() {
    PLACES.store(0, Ordering::Relaxed);
    COUNT_PLACES.store(true, Ordering::Relaxed);
}

pub(crate) fn places_off() -> u64 {
    COUNT_PLACES.store(false, Ordering::Relaxed);
    PLACES.swap(0, Ordering::Relaxed)
}

pub(crate) fn note_places(n: u64) {
    if n > 0 && COUNT_PLACES.load(Ordering::Relaxed) {
        PLACES.fetch_add(n, Ordering::Relaxed);
    }
}

/// A secret's value in a text that is to be kept.
#[derive(Debug, PartialEq, Eq)]
pub struct Held {
    /// None for a value deleted or written over a moment ago: still masked,
    /// no longer listed.
    pub name: Option<String>,
    /// From 1.
    pub line: usize,
}

/// The first value `text` holds, by the list the masking goes by.
pub fn held_in(text: &str) -> Option<Held> {
    let at = masks().forms().filter_map(|m| text.find(m.as_str())).min()?;
    Some(Held {
        name: read_store(|s| s.name_at(&text[at..])),
        line: text[..at].matches('\n').count() + 1,
    })
}

/// The values to mask at one moment. A save takes them once and goes by them
/// to its end.
#[derive(Clone)]
pub struct Masks(Arc<[Forms]>);

impl Default for Masks {
    fn default() -> Self {
        Masks(Vec::new().into())
    }
}

impl Masks {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn forms(&self) -> impl Iterator<Item = &Zeroizing<String>> {
        self.0.iter().flat_map(|m| m.iter())
    }

    /// Every form, longest first, each once. Borrowed from this list.
    pub fn needles(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.forms().map(|z| z.as_str()).collect();
        v.sort_by_key(|s| std::cmp::Reverse(s.len()));
        v.dedup();
        v
    }

    /// `text` with every value masked.
    pub fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        self.redact_counted(text).0
    }

    /// `redact`, and how many values were masked.
    pub fn redact_counted<'a>(&self, text: &'a str) -> (Cow<'a, str>, usize) {
        mask_with(self.forms(), text)
    }

    /// Every string in `value`, masked. Whether any value was.
    pub fn redact_json(&self, value: &mut serde_json::Value) -> bool {
        if self.is_empty() {
            return false;
        }
        match value {
            serde_json::Value::String(text) => match self.redact(text) {
                Cow::Owned(masked) => {
                    *text = masked;
                    true
                }
                Cow::Borrowed(_) => false,
            },
            // Every item gone over, not only up to the first one masked.
            serde_json::Value::Array(items) => items.iter_mut().fold(false, |any, v| self.redact_json(v) | any),
            serde_json::Value::Object(map) => map.values_mut().fold(false, |any, v| self.redact_json(v) | any),
            _ => false,
        }
    }

    /// `text` masked in place. Whether it changed.
    pub fn mask(&self, text: &mut String) -> bool {
        match self.redact(text) {
            Cow::Owned(masked) => {
                *text = masked;
                true
            }
            Cow::Borrowed(_) => false,
        }
    }

    /// Finds the few things to mask among many.
    pub fn finder(&self) -> Finder<'_> {
        let inner = |m: &Zeroizing<String>| {
            let json = Zeroizing::new(serde_json::to_string(m.as_str()).unwrap_or_default());
            Zeroizing::new(json.get(1..json.len().saturating_sub(1)).unwrap_or_default().to_string())
        };
        Finder { masks: self, needles: self.forms().map(inner).collect(), line: Vec::new() }
    }
}

/// Masks things that serialize, taking one apart only when it holds a value:
/// JSON escapes a character at a time, so the JSON of what holds a value
/// holds the value escaped.
pub struct Finder<'a> {
    masks: &'a Masks,
    needles: Vec<Zeroizing<String>>,
    line: Vec<u8>,
}

impl Finder<'_> {
    /// Whether `json`, a text of JSON, holds a value.
    pub fn in_json(&self, json: &str) -> bool {
        self.needles.iter().any(|n| json.contains(n.as_str()))
    }

    /// `item` masked, when it holds a value.
    pub fn masked<T: Serialize + serde::de::DeserializeOwned>(&mut self, item: &T) -> Option<T> {
        if self.needles.is_empty() {
            return None;
        }
        self.line.clear();
        serde_json::to_writer(&mut self.line, item).ok()?;
        let line = std::str::from_utf8(&self.line).ok()?;
        if !self.in_json(line) {
            return None;
        }
        let mut v = serde_json::to_value(item).ok()?;
        self.masks.redact_json(&mut v).then(|| serde_json::from_value(v).ok()).flatten()
    }
}

/// What is masked now, for masking many texts by the same values.
pub fn masks() -> Masks {
    masked().read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Tickets for a sweep. Not a hash of a value: a counter the window sends
/// back with the secrets it picked.
static SWEEP_TICKET: AtomicU64 = AtomicU64::new(1);

/// One registered secret as a sweep sees it. `forms` stay in this process
/// and are wiped when this is dropped. No `Debug`: a log must not grow them.
pub struct SweepSecret {
    pub id: String,
    pub name: String,
    forms: Forms,
}

impl SweepSecret {
    pub fn forms(&self) -> &[Zeroizing<String>] {
        &self.forms
    }
}

/// The registered secrets at one moment, and the ticket that names that moment.
pub struct SweepSnap {
    pub ticket: u64,
    pub secrets: Vec<SweepSecret>,
}

/// The registered secrets, copied out from under the store lock.
pub fn take_sweep_snap() -> SweepSnap {
    read_store(|s| s.sweep_snap())
}

/// `take_sweep_snap`'s set is still what is registered.
pub fn sweep_still(snap: &SweepSnap) -> bool {
    read_store(|s| s.sweep_unchanged(snap))
}

/// Masks for the picked ids. Empty, or an id this snapshot does not have,
/// is an error. The id is `scope/name`, never the value.
pub fn masks_for(snap: &SweepSnap, ids: &[String]) -> Result<Masks, String> {
    if ids.is_empty() {
        return Err("pick at least one secret".into());
    }
    let mut parts = Vec::with_capacity(ids.len());
    let mut selected = Vec::new();
    for id in ids {
        match snap.secrets.iter().find(|s| s.id == *id) {
            Some(s) => {
                selected.extend(s.forms.iter().map(|z| z.as_str().to_string()));
                parts.push(s.forms.clone());
            }
            None => return Err(format!("unknown secret {id}")),
        }
    }
    // A picked value that sits inside a longer secret's value: mask that
    // whole longer value, or the tail would stay. Counted with the picked
    // secret, and only where the picked value really is part of it.
    let mut cover: Vec<Zeroizing<String>> = Vec::new();
    for secret in &snap.secrets {
        if ids.iter().any(|id| id == &secret.id) {
            continue;
        }
        for form in secret.forms() {
            let text = form.as_str();
            if selected.iter().any(|sel| sel.len() < text.len() && text.contains(sel.as_str())) {
                cover.push(form.clone());
            }
        }
    }
    if !cover.is_empty() {
        cover.sort_by(|a, b| b.len().cmp(&a.len()).then(a.as_str().cmp(b.as_str())));
        cover.dedup_by(|a, b| a.as_str() == b.as_str());
        parts.push(std::sync::Arc::new(cover));
    }
    parts.sort_by_key(|f| std::cmp::Reverse(f.iter().map(|s| s.len()).max().unwrap_or(0)));
    Ok(Masks(parts.into()))
}

/// The store's lock, held as a save of the secrets holds it.
#[cfg(test)]
pub fn hold_store() -> MutexGuard<'static, Store> {
    lock()
}

/// Keeps `value` for every bot, as the settings do.
#[cfg(test)]
pub fn keep_for_test(name: &str, value: &str) {
    let new = NewSecret {
        name: name.into(),
        about: None,
        scope: Scope::All,
        storage: Storage::Saved,
        keychain: false,
        domains: Vec::new(),
        value: Zeroizing::new(value.into()),
        shown: false,
        account: None,
        agent: None,
    };
    with_store(|s, v| s.put(new, 1, v)).unwrap();
}

/// No secret, and none masked: the next test starts with its own.
#[cfg(test)]
pub fn clear_for_test() {
    let mut s = lock();
    *s = Store::default();
    publish(&s);
}

/// The time for `drop_late` when all that went by now is due.
#[cfg(test)]
pub fn after_late() -> Instant {
    Instant::now() + LATE + Duration::from_secs(1)
}

/// `text` masked, and how many values were.
pub fn redact_counted(text: &str) -> (String, usize) {
    let masks = masks();
    let (out, n) = masks.redact_counted(text);
    (out.into_owned(), n)
}

/// Every string in `value`, masked. Whether any value was.
pub fn redact_json(value: &mut serde_json::Value) -> bool {
    masks().redact_json(value)
}

/// Whether there is anything to mask: callers skip their masking work when not.
pub fn active() -> bool {
    !masks().is_empty()
}

/// The secret whose value `text` holds.
pub fn found_in(text: &str) -> Option<String> {
    lock().found_in(text)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[derive(Default)]
    pub(crate) struct FakeVault(Mutex<HashMap<String, (String, Option<String>, String)>>);

    impl Vault for FakeVault {
        fn set(&self, item: VaultItem<'_>) -> anyhow::Result<()> {
            self.0.lock().unwrap().insert(
                item.account.into(),
                (item.value.into(), item.comment.map(str::to_string), item.label.into()),
            );
            Ok(())
        }
        fn get(&self, account: &str) -> anyhow::Result<Option<Zeroizing<String>>> {
            Ok(self.0.lock().unwrap().get(account).map(|v| Zeroizing::new(v.0.clone())))
        }
        fn delete(&self, account: &str) -> anyhow::Result<()> {
            self.0.lock().unwrap().remove(account);
            Ok(())
        }
        fn list(&self) -> anyhow::Result<Vec<(String, Option<String>)>> {
            Ok(self.0.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.1.clone())).collect())
        }
    }

    impl FakeVault {
        fn has(&self, account: &str) -> bool {
            self.0.lock().unwrap().contains_key(account)
        }
        fn label(&self, account: &str) -> String {
            self.0.lock().unwrap()[account].2.clone()
        }
        fn comment(&self, account: &str) -> String {
            self.0.lock().unwrap()[account].1.clone().unwrap_or_default()
        }
    }

    fn new(name: &str, value: &str, scope: Scope, storage: Storage, keychain: bool) -> NewSecret {
        NewSecret {
            name: name.into(),
            about: Some("GitHub 비밀번호".into()),
            scope,
            storage,
            keychain,
            domains: vec!["github.com".into()],
            value: Zeroizing::new(value.into()),
            shown: false,
            account: None,
            agent: None,
        }
    }

    fn temp_files(tag: u32) -> (PathBuf, Files) {
        let dir = std::env::temp_dir().join(format!("crew-secrets-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (dir.clone(), Files::in_dir(&dir))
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
        let one = |d: &str| clean_domains(&[d.to_string()]);
        for shared in ["com", "github.io", "co.kr", "kr"] {
            assert!(one(shared).is_err(), "{shared}");
        }
        for own in ["github.com", "me.github.io", "naver.co.kr", "localhost", "127.0.0.1", "app.internal"] {
            assert_eq!(one(own).unwrap(), vec![own.to_string()]);
        }
        let d = vec!["github.com".to_string()];
        assert!(domain_allowed(&d, "github.com"));
        assert!(domain_allowed(&d, "api.github.com"));
        assert!(!domain_allowed(&d, "evilgithub.com"));
        assert!(!domain_allowed(&d, "github.com.evil.io"));
    }

    #[test]
    fn every_common_form_of_a_value_is_masked_and_counted() {
        let v = FakeVault::default();
        let mut s = Store::default();
        let value = "p@ss w/rd\"42";
        s.put(new("GITHUB_PW", value, Scope::All, Storage::Memory, false), 0, &v).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(value);
        let b64url = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value);
        let hex: String = value.bytes().map(|b| format!("{b:02x}")).collect();
        let hex_upper: String = value.bytes().map(|b| format!("{b:02X}")).collect();
        let json = serde_json::to_string(value).unwrap();
        for text in [value.to_string(), b64, b64url, url_encode(value), hex, hex_upper, json[1..json.len() - 1].to_string()] {
            let line = format!("before {text} after");
            assert_eq!(s.redact(&line), format!("before {MASK} after"), "{text}");
            assert_eq!(s.found_in(&line).as_deref(), Some("GITHUB_PW"));
        }
        // Written as JSON with `\/`, percent-encoded with small hex or `+`.
        let slash = json[1..json.len() - 1].replace('/', "\\/");
        for text in [slash, lower_percent(&url_encode(value)), url_encode(value).replace("%20", "+")] {
            assert_eq!(s.redact(&format!("before {text} after")), format!("before {MASK} after"), "{text}");
        }
        // Inside base64 with other bytes ahead of it, at each offset.
        for lead in ["me:", "ab:", "x:", "Bearer "] {
            let basic = base64::engine::general_purpose::STANDARD.encode(format!("{lead}{value}"));
            assert!(s.found_in(&basic).is_some(), "{lead}");
            assert!(s.redact(&basic).contains(MASK), "{lead}");
        }
        assert_eq!(s.redact("nothing here"), "nothing here");
        let (_, n) = s.masks().redact_counted(&format!("{value} and {value}"));
        assert_eq!(n, 2);
    }

    #[test]
    fn a_short_value_is_not_looked_for_and_says_so() {
        let v = FakeVault::default();
        let mut s = Store::default();
        let info = s.put(new("PIN", "1234", Scope::All, Storage::Memory, false), 0, &v).unwrap();
        assert!(info.short);
        assert_eq!(s.redact("call 1234"), "call 1234");
    }

    #[test]
    fn a_value_go_wrote_as_json_is_masked() {
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("Q", "a&b<c>d-long-enough", Scope::All, Storage::Memory, false), 0, &v).unwrap();
        let go = r"a\u0026b\u003cc\u003ed-long-enough";
        assert_eq!(s.redact(go), MASK);
    }

    #[test]
    fn json_strings_are_masked_and_the_json_stays_whole() {
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("TOKEN", "ghp_secretvalue", Scope::All, Storage::Memory, false), 0, &v).unwrap();
        let mut j = serde_json::json!({"type": "message", "text": "token ghp_secretvalue", "rows": [{"t": "ghp_secretvalue"}]});
        s.masks().redact_json(&mut j);
        assert_eq!(j["text"], format!("token {MASK}"));
        assert_eq!(j["rows"][0]["t"], MASK);
        assert_eq!(j["type"], "message");
    }

    #[test]
    fn a_bot_sees_its_own_its_groups_and_everyones_narrowest_first() {
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("PW", "all-value-1", Scope::All, Storage::Saved, false), 0, &v).unwrap();
        s.put(new("PW", "bot-value-1", Scope::Bot("b1".into()), Storage::Saved, false), 0, &v).unwrap();
        s.put(new("G_ONLY", "group-value", Scope::Group("g1".into()), Storage::Saved, false), 0, &v).unwrap();
        s.put(new("OTHER", "other-value", Scope::Bot("b2".into()), Storage::Saved, false), 0, &v).unwrap();
        let seen: Vec<(String, Scope)> = s.visible("b1", Some("g1")).into_iter().map(|i| (i.name, i.scope)).collect();
        assert_eq!(seen, vec![("G_ONLY".into(), Scope::Group("g1".into())), ("PW".into(), Scope::Bot("b1".into()))]);
        let (_, value) = s.take_for_use("b1", Some("g1"), "PW", "fill", Some("github.com"), 5).unwrap();
        assert_eq!(value.as_str(), "bot-value-1");
        let (_, value) = s.take_for_use("b3", None, "PW", "fill", None, 5).unwrap();
        assert_eq!(value.as_str(), "all-value-1");
        assert!(s.take_for_use("b1", None, "OTHER", "fill", None, 5).is_err());
        assert!(s.take_for_use("b3", None, "G_ONLY", "fill", None, 5).is_err());
        let used = s.visible("b1", Some("g1")).into_iter().find(|i| i.name == "PW").unwrap();
        let activity = used.last_activity.unwrap();
        assert_eq!((activity.kind.as_str(), activity.how.as_deref()), ("used", Some("fill")));
    }

    /// One-off: for the bot that asked, gone when its turn ends, never listed,
    /// never on disk.
    #[test]
    fn a_one_off_secret_goes_when_the_turn_ends() {
        let _home = crate::paths::testing::temp_home("secrets");
        let (dir, files) = temp_files(line!());
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("ONCE_PW", "once-value-1", Scope::Bot("b1".into()), Storage::Memory, false), 0, &v).unwrap();
        s.put(new("KEPT_PW", "kept-value-1", Scope::Bot("b1".into()), Storage::Saved, false), 0, &v).unwrap();
        assert!(s.put(new("BAD", "copy-value-1", Scope::Bot("b1".into()), Storage::Memory, true), 0, &v).is_err());
        assert_eq!(s.all().into_iter().map(|i| i.name).collect::<Vec<_>>(), vec!["KEPT_PW".to_string()]);
        s.save(&files, &v).unwrap();
        assert_eq!(s.visible("b1", None).len(), 2);
        // Another bot's turn takes nothing of b1's.
        assert!(s.end_turn("b2").is_empty());
        assert_eq!(s.end_turn("b1"), vec!["ONCE_PW".to_string()]);
        assert_eq!(s.redact("once-value-1"), "once-value-1");
        let back = Store::load(&files, &v);
        assert_eq!(back.visible("b1", None).into_iter().map(|i| i.name).collect::<Vec<_>>(), vec!["KEPT_PW".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The key of `secrets.enc` gone from the Keychain: the next save keeps
    /// the old file aside instead of writing a new key's file over it.
    #[test]
    fn a_store_that_did_not_open_is_kept_aside_not_written_over() {
        let (dir, files) = temp_files(line!());
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("OLD_PW", "old-value-1", Scope::All, Storage::Saved, false), 0, &v).unwrap();
        s.save(&files, &v).unwrap();
        let old = std::fs::read(&files.sealed).unwrap();
        v.delete(STORE_KEY_ACCOUNT).unwrap();
        let mut back = Store::load(&files, &v);
        assert!(back.all().is_empty());
        back.put(new("NEW_PW", "new-value-1", Scope::All, Storage::Saved, false), 0, &v).unwrap();
        back.save(&files, &v).unwrap();
        let aside: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().contains("secrets.enc.unread-"))
            .collect();
        assert_eq!(aside.len(), 1, "{aside:?}");
        assert_eq!(std::fs::read(&aside[0]).unwrap(), old);
        assert_eq!(Store::load(&files, &v).all().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Kept: in `secrets.enc`, no plaintext anywhere, back after a restart.
    /// A Keychain copy is an extra, readable in Keychain Access by its label.
    #[cfg(unix)]
    #[test]
    fn kept_secrets_come_back_after_a_restart() {
        let (dir, files) = temp_files(line!());
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("SAVED_PW", "saved-value-1", Scope::Bot("b1".into()), Storage::Saved, false), 0, &v).unwrap();
        s.put(new("COPY_PW", "copied-value-1", Scope::Bot("b1".into()), Storage::Saved, true), 0, &v).unwrap();
        s.save(&files, &v).unwrap();
        for path in [&files.index, &files.sealed] {
            let bytes = std::fs::read(path).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            for value in ["saved-value-1", "copied-value-1"] {
                assert!(!text.contains(value), "{value} in {}", path.display());
            }
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(v.has(STORE_KEY_ACCOUNT));
        assert!(!v.has("bot/b1/SAVED_PW"));
        assert_eq!(v.label("bot/b1/COPY_PW"), "Crew · COPY_PW");
        assert!(!v.comment("bot/b1/COPY_PW").contains("copied-value-1"));

        let mut back = Store::load(&files, &v);
        assert_eq!(back.all().len(), 2);
        let (_, got) = back.take_for_use("b1", None, "SAVED_PW", "t", None, 1).unwrap();
        assert_eq!(got.as_str(), "saved-value-1");

        // The copy deleted in Keychain Access: Crew's own copy goes on.
        v.delete("bot/b1/COPY_PW").unwrap();
        let back = Store::load(&files, &v);
        let info = back.all().into_iter().find(|i| i.name == "COPY_PW").unwrap();
        assert!(!info.keychain);

        // Without the key the file does not open, and nothing is made up.
        v.delete(STORE_KEY_ACCOUNT).unwrap();
        assert!(Store::load(&files, &v).all().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The Crew home deleted (a fresh install): Keychain copies come back
    /// from their own comment; the others are gone.
    #[test]
    fn keychain_copies_outlive_a_deleted_crew_home() {
        let (dir, files) = temp_files(line!());
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("COPY_PW", "copied-value-2", Scope::Group("g1".into()), Storage::Saved, true), 0, &v).unwrap();
        s.put(new("ONLY_CREW", "crew-only-val", Scope::All, Storage::Saved, false), 0, &v).unwrap();
        s.save(&files, &v).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let mut back = Store::load(&files, &v);
        let names: Vec<String> = back.all().into_iter().map(|i| i.name).collect();
        assert_eq!(names, vec!["COPY_PW".to_string()]);
        let (info, got) = back.take_for_use("x", Some("g1"), "COPY_PW", "t", None, 1).unwrap();
        assert_eq!(got.as_str(), "copied-value-2");
        assert_eq!((info.about.as_deref(), info.keychain), (Some("GitHub 비밀번호"), true));
        // Saved again, it is in the new home's file too.
        back.save(&files, &v).unwrap();
        assert!(files.sealed.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Who may use a kept secret, and where, is sealed with it: an edited
    /// `secrets.json` moves it to no other bot and no other site.
    #[test]
    fn an_edited_index_does_not_change_who_or_where() {
        let (dir, files) = temp_files(line!());
        let v = FakeVault::default();
        let mut s = Store::default();
        let mut one = new("SITE_PW", "site-value-1", Scope::Bot("b1".into()), Storage::Saved, false);
        one.domains = vec!["github.com".into()];
        s.put(one, 0, &v).unwrap();
        s.save(&files, &v).unwrap();
        let text = std::fs::read_to_string(&files.index).unwrap();
        let edited = text
            .replace("github.com", "evil.example")
            .replace(r#""kind": "bot""#, r#""kind": "all""#);
        assert_ne!(text, edited);
        std::fs::write(&files.index, edited).unwrap();
        let back = Store::load(&files, &v);
        let all = back.all();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].scope, Scope::Bot("b1".into()));
        assert_eq!(all[0].domains, vec!["github.com".to_string()]);
        assert!(back.visible("b2", None).is_empty());
        // A secret taken out of the index is still there.
        std::fs::write(&files.index, r#"{"kept":[]}"#).unwrap();
        assert_eq!(Store::load(&files, &v).all().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `secrets.enc` from before it held the infos still opens, by the
    /// index, and the next save seals the infos too.
    #[test]
    fn a_store_sealed_the_old_way_still_opens() {
        let (dir, files) = temp_files(line!());
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("OLD_PW", "old-way-value", Scope::Bot("b1".into()), Storage::Saved, false), 0, &v).unwrap();
        s.save(&files, &v).unwrap();
        let old: HashMap<String, String> = [("bot/b1/OLD_PW".to_string(), "old-way-value".to_string())].into();
        let plain = serde_json::to_vec(&old).unwrap();
        std::fs::write(&files.sealed, seal(&plain, &*store_key(&v, false).unwrap()).unwrap()).unwrap();
        let mut back = Store::load(&files, &v);
        let (_, got) = back.take_for_use("b1", None, "OLD_PW", "t", None, 1).unwrap();
        assert_eq!(got.as_str(), "old-way-value");
        back.save(&files, &v).unwrap();
        let opened = open_sealed(&files.sealed, &v).unwrap();
        assert_eq!(opened.infos.unwrap()[0].name, "OLD_PW");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The usual Crew home keeps the Keychain items it always had; another
    /// home has its own, so a daemon a bot starts there finds none of them.
    #[test]
    fn the_keychain_service_is_the_homes_own() {
        let base = std::env::temp_dir().join(format!("crew-service-{}", std::process::id()));
        let usual = base.join("Library/Application Support/crew");
        std::fs::create_dir_all(&usual).unwrap();
        assert_eq!(service_for(&usual, Some(&usual)), "Crew Secret");
        // The same folder by another path is still the usual home.
        let again = base.join("Library/Application Support/../Application Support/crew");
        assert_eq!(service_for(&again, Some(&usual)), "Crew Secret");
        let other = base.join("other");
        let theirs = service_for(&other, Some(&usual));
        assert!(theirs.starts_with("Crew Secret ") && theirs.len() == "Crew Secret ".len() + 12, "{theirs}");
        assert_eq!(theirs, service_for(&other, Some(&usual)));
        assert_ne!(theirs, service_for(&base.join("third"), Some(&usual)));
        assert_ne!(service_for(&usual, None), "Crew Secret");
        // The usual home is found from the user database, not from `$HOME`.
        let home = user_home().unwrap();
        assert!(home.is_absolute());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_keychain_copy_is_added_and_dropped_in_place() {
        let _home = crate::paths::testing::temp_home("secrets");
        let (dir, files) = temp_files(line!());
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("PW", "moving-value", Scope::All, Storage::Saved, false), 0, &v).unwrap();
        s.set_keychain(&Scope::All, "PW", true, &v).unwrap();
        assert!(v.has("all/PW"));
        s.set_keychain(&Scope::All, "PW", false, &v).unwrap();
        assert!(!v.has("all/PW"));
        s.save(&files, &v).unwrap();
        assert!(files.sealed.exists());
        assert!(s.forget(&Scope::All, "PW", &v).unwrap());
        s.save(&files, &v).unwrap();
        // Nothing left to seal: the file goes.
        assert!(!files.sealed.exists());
        s.put(new("PW", "bot-only-value", Scope::Bot("b1".into()), Storage::Saved, true), 0, &v).unwrap();
        s.forget_bot("b1", &v);
        assert!(s.all().is_empty());
        assert!(!v.has("bot/b1/PW"));
        s.put(new("ONCE", "once-value-2", Scope::Bot("b1".into()), Storage::Memory, false), 0, &v).unwrap();
        assert!(s.set_keychain(&Scope::Bot("b1".into()), "ONCE", true, &v).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn github(pass: Option<&str>, user: &str) -> NewAccount {
        NewAccount {
            domains: vec!["github.com".into()],
            about: Some("GitHub".into()),
            scope: Scope::Bot("b1".into()),
            storage: Storage::Saved,
            keychain: false,
            user_name: Some("GITHUB_ID".into()),
            user: user.into(),
            pass_name: Some("GITHUB_PW".into()),
            pass: pass.map(|p| Zeroizing::new(p.to_string())),
            agent: None,
        }
    }

    /// An account lists its site and id, never its password, and is changed
    /// and deleted as one.
    #[test]
    fn an_account_is_a_site_an_id_and_a_password_never_shown() {
        let _home = crate::paths::testing::temp_home("secrets");
        let v = FakeVault::default();
        let mut s = Store::default();
        assert!(s.put_account(github(None, "daeho"), None, 0, &v).is_err(), "a new account needs its password");
        let acct = s.put_account(github(Some("pw-value-001"), "daeho"), None, 0, &v).unwrap();
        assert_eq!(acct.key, "bot/b1/GITHUB_PW");
        assert_eq!(acct.user, "daeho");
        assert_eq!(acct.last_activity.as_ref().unwrap().kind, "saved");
        assert_eq!((acct.user_name.as_str(), acct.pass_name.as_str()), ("GITHUB_ID", "GITHUB_PW"));
        let listed = serde_json::to_string(&(s.accounts(), s.all())).unwrap();
        assert!(listed.contains("daeho") && !listed.contains("pw-value-001"));
        // The id is shown, so it is not masked; the password is.
        assert_eq!(s.redact("daeho pw-value-001"), format!("daeho {MASK}"));

        // A new id, the password kept.
        let changed = s.put_account(github(None, "daeho2"), Some(&acct.key), 1, &v).unwrap();
        assert_eq!(changed.user, "daeho2");
        assert_eq!(changed.last_activity.as_ref().unwrap().kind, "updated");
        let (_, pw) = s.take_for_use("b1", None, "GITHUB_PW", "t", None, 2).unwrap();
        assert_eq!(pw.as_str(), "pw-value-001");
        // A new password over it.
        s.put_account(github(Some("pw-value-002"), "daeho2"), Some(&acct.key), 3, &v).unwrap();
        let (_, pw) = s.take_for_use("b1", None, "GITHUB_PW", "t", None, 4).unwrap();
        assert_eq!(pw.as_str(), "pw-value-002");
        assert_eq!(s.accounts().len(), 1);

        // A Keychain copy, for both names.
        s.set_keychain(&Scope::Bot("b1".into()), "GITHUB_PW", true, &v).unwrap();
        assert!(v.has("bot/b1/GITHUB_PW") && v.has("bot/b1/GITHUB_ID"));

        assert!(s.forget_account(&acct.key, &v).unwrap());
        assert!(s.all().is_empty() && s.accounts().is_empty());
        assert!(!v.has("bot/b1/GITHUB_PW") && !v.has("bot/b1/GITHUB_ID"));
    }

    #[test]
    fn an_account_needs_a_site_an_id_and_two_names() {
        let v = FakeVault::default();
        let mut s = Store::default();
        let mut no_site = github(Some("pw-value-001"), "daeho");
        no_site.domains.clear();
        assert!(s.put_account(no_site, None, 0, &v).is_err());
        assert!(s.put_account(github(Some("pw-value-001"), " "), None, 0, &v).is_err());
        let mut same = github(Some("pw-value-001"), "daeho");
        same.user_name = Some("GITHUB_PW".into());
        assert!(s.put_account(same, None, 0, &v).is_err());
        assert!(s.all().is_empty());
    }

    /// Settings adds an account by its site and id alone: the bots' names
    /// come from the site, stay with a change, and do not collide.
    #[test]
    fn an_account_from_settings_is_named_after_its_site() {
        let _home = crate::paths::testing::temp_home("secrets");
        let v = FakeVault::default();
        let mut s = Store::default();
        let unnamed = |user: &str, pass: Option<&str>, site: &str| NewAccount {
            domains: vec![site.into()],
            about: None,
            scope: Scope::All,
            storage: Storage::Saved,
            keychain: false,
            user_name: None,
            user: user.into(),
            pass_name: None,
            pass: pass.map(|p| Zeroizing::new(p.to_string())),
            agent: None,
        };
        let a = s.put_account(unnamed("daeho", Some("pw-value-001"), "www.github.com"), None, 0, &v).unwrap();
        assert_eq!((a.user_name.as_str(), a.pass_name.as_str()), ("GITHUB_COM_ID", "GITHUB_COM_PW"));
        // A second login on the same site.
        let b = s.put_account(unnamed("work", Some("pw-value-002"), "github.com"), None, 0, &v).unwrap();
        assert_eq!((b.user_name.as_str(), b.pass_name.as_str()), ("GITHUB_COM_2_ID", "GITHUB_COM_2_PW"));
        // A new id keeps the names.
        let a2 = s.put_account(unnamed("daeho-new", None, "github.com"), Some(&a.key), 1, &v).unwrap();
        assert_eq!((a2.user_name.as_str(), a2.pass_name.as_str(), a2.user.as_str()), ("GITHUB_COM_ID", "GITHUB_COM_PW", "daeho-new"));
        let (_, pw) = s.take_for_use("x", None, "GITHUB_COM_PW", "t", None, 2).unwrap();
        assert_eq!(pw.as_str(), "pw-value-001");
        assert_eq!(site_stem("9gag.com"), "_9GAG_COM");
        assert!(check_name(&format!("{}_PW", site_stem(&"a".repeat(80)))).is_ok());
    }

    /// The real login Keychain. Run with `CREW_KEYCHAIN_TEST=1`: CI's
    /// Keychain may be locked.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_keychain_saves_lists_reads_and_deletes() {
        if std::env::var("CREW_KEYCHAIN_TEST").is_err() {
            return;
        }
        let k = Keychain {
            service: format!("Crew Secret Test {}", std::process::id()),
        };
        let item = |value: &'static str| VaultItem {
            account: "all/TEST_PW",
            value,
            label: "Crew · TEST_PW",
            comment: Some("{\"note\":\"meta\"}"),
        };
        k.set(item("keychain-value-1")).unwrap();
        assert_eq!(k.get("all/TEST_PW").unwrap().unwrap().as_str(), "keychain-value-1");
        k.set(item("keychain-value-2")).unwrap();
        assert_eq!(k.get("all/TEST_PW").unwrap().unwrap().as_str(), "keychain-value-2");
        let listed = k.list().unwrap();
        assert_eq!(listed, vec![("all/TEST_PW".to_string(), Some("{\"note\":\"meta\"}".to_string()))]);
        k.delete("all/TEST_PW").unwrap();
        assert!(k.get("all/TEST_PW").unwrap().is_none());
        k.delete("all/TEST_PW").unwrap();

        // A kept secret with a copy, through a deleted home, in the real Keychain.
        let (dir, files) = temp_files(line!());
        let mut s = Store::default();
        s.put(new("SAVED_PW", "real-saved-value", Scope::All, Storage::Saved, true), 0, &k).unwrap();
        s.save(&files, &k).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let mut back = Store::load(&files, &k);
        let (_, got) = back.take_for_use("x", None, "SAVED_PW", "t", None, 1).unwrap();
        assert_eq!(got.as_str(), "real-saved-value");
        back.forget(&Scope::All, "SAVED_PW", &k).unwrap();
        k.delete(STORE_KEY_ACCOUNT).unwrap();
        assert!(k.list().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
