//! Secrets the user types into Crew for a bot to use without seeing
//! (docs/design/secrets.md).
//!
//! A value lives here and nowhere else: in this process's memory, and, when
//! the user keeps it, in `secrets.enc` (AES-256-GCM, its key one Keychain
//! item) or in a Keychain item of its own. Nothing in this module hands a
//! value to a socket client; only a login id, which the user may see, is
//! listed. What leaves the daemon goes through [`redact`] first, which turns
//! any live value, and the forms it is commonly written in, into `•••`.
//!
//! A secret stays until it is deleted. There is no expiry.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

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
    /// This daemon's memory: gone when Crew restarts.
    #[default]
    Memory,
    /// `secrets.enc` in the Crew home, encrypted with a key in the Keychain.
    Saved,
    /// A Keychain item of its own.
    Keychain,
}

impl Storage {
    pub fn parse(text: &str) -> anyhow::Result<Storage> {
        match text {
            "" | "memory" => Ok(Storage::Memory),
            "saved" => Ok(Storage::Saved),
            "keychain" => Ok(Storage::Keychain),
            other => bail!("unknown storage {other:?}: memory, saved, or keychain"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Storage::Memory => "memory",
            Storage::Saved => "saved",
            Storage::Keychain => "keychain",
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

/// Everything about a secret but its value, unless it is a login id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    pub scope: Scope,
    #[serde(default)]
    pub storage: Storage,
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
    pub last_used: Option<SecretUse>,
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
    pub storage: Storage,
    /// `GITHUB_ID` and its value.
    pub user_name: String,
    pub user: String,
    /// `GITHUB_PW`; its value is never listed.
    pub pass_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<SecretUse>,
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

pub fn clean_domains(list: &[String]) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    for d in list {
        let d = clean_domain(d)?;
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

/// Where kept values and the file's key go. The Keychain in the app; a map
/// in tests.
pub trait Vault: Send + Sync {
    fn set(&self, account: &str, value: &str) -> anyhow::Result<()>;
    fn get(&self, account: &str) -> anyhow::Result<Option<Zeroizing<String>>>;
    fn delete(&self, account: &str) -> anyhow::Result<()>;
}

/// The login Keychain, service `Crew Secret`.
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
        bail!("keeping a secret needs the macOS Keychain")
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
        // A login id is shown, so it is not looked for.
        let masks = if info.shown.is_some() { Vec::new() } else { variants(&value) };
        Entry { info, value, masks }
    }
    fn account(&self) -> String {
        account(&self.info.scope, &self.info.name)
    }
}

fn account(scope: &Scope, name: &str) -> String {
    format!("{}/{name}", scope.key())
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
}

/// A secret to save, from a card or Settings.
pub struct NewSecret {
    pub name: String,
    pub about: Option<String>,
    pub scope: Scope,
    pub storage: Storage,
    pub domains: Vec<String>,
    pub value: Zeroizing<String>,
    /// A login id: listed with its value.
    pub shown: bool,
    pub account: Option<String>,
}

/// An account to add or change from Settings. `pass: None` keeps the
/// password it has.
pub struct NewAccount {
    pub domains: Vec<String>,
    pub about: Option<String>,
    pub scope: Scope,
    pub storage: Storage,
    pub user_name: String,
    pub user: String,
    pub pass_name: String,
    pub pass: Option<Zeroizing<String>>,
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
        let info = SecretInfo {
            name: new.name,
            about: new.about.map(|a| a.trim().to_string()).filter(|a| !a.is_empty()),
            scope: new.scope,
            storage: new.storage,
            domains: new.domains,
            created_at: now,
            short: !new.shown && new.value.chars().count() < MIN_REDACT,
            shown: new.shown.then(|| new.value.to_string()),
            account: new.account,
            last_used: None,
        };
        let key = account(&info.scope, &info.name);
        if info.storage == Storage::Keychain {
            vault.set(&key, &new.value)?;
        } else if self.find(&info.scope, &info.name).is_some_and(|e| e.info.storage == Storage::Keychain) {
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
        if self.entries[at].info.storage == Storage::Keychain {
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

    /// Move it to another place to keep it. An account moves as one.
    pub fn set_storage(&mut self, scope: &Scope, name: &str, storage: Storage, vault: &dyn Vault) -> anyhow::Result<SecretInfo> {
        let names = match self.find(scope, name).and_then(|e| e.info.account.clone()) {
            Some(pass) => self
                .entries
                .iter()
                .filter(|e| e.info.scope == *scope && e.info.account.as_deref() == Some(&pass))
                .map(|e| e.info.name.clone())
                .collect(),
            None => vec![name.to_string()],
        };
        let mut out = None;
        for n in names {
            let key = account(scope, &n);
            let Some(entry) = self.entries.iter_mut().find(|e| e.account() == key) else {
                bail!("no secret {n} at {}", scope.key());
            };
            if storage == Storage::Keychain && entry.info.storage != Storage::Keychain {
                vault.set(&key, &entry.value)?;
            } else if storage != Storage::Keychain && entry.info.storage == Storage::Keychain {
                vault.delete(&key)?;
            }
            entry.info.storage = storage;
            if n == name {
                out = Some(entry.info.clone());
            }
        }
        out.with_context(|| format!("no secret {name} at {}", scope.key()))
    }

    /// Add an account, or change one: its site, id, password (or keep it),
    /// scope, or where it is kept.
    pub fn put_account(&mut self, new: NewAccount, old: Option<&str>, now: u64, vault: &dyn Vault) -> anyhow::Result<AccountInfo> {
        check_name(&new.user_name)?;
        check_name(&new.pass_name)?;
        if new.user_name == new.pass_name {
            bail!("the id and the password need names of their own");
        }
        if new.user.trim().is_empty() {
            bail!("{} is empty", new.user_name);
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
        if let Some(old) = old {
            self.forget_account(old, vault)?;
        }
        let shared = |name: String, value: Zeroizing<String>, shown: bool| NewSecret {
            name,
            about: new.about.clone(),
            scope: new.scope.clone(),
            storage: new.storage,
            domains: new.domains.clone(),
            value,
            shown,
            account: Some(new.pass_name.clone()),
        };
        self.put(shared(new.user_name.clone(), Zeroizing::new(new.user.trim().to_string()), true), now, vault)?;
        self.put(shared(new.pass_name.clone(), kept, false), now, vault)?;
        self.account(&account(&new.scope, &new.pass_name))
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
        self.accounts().into_iter().find(|a| a.key == key)
    }

    /// The accounts, for Settings: an id and a password under one site.
    pub fn accounts(&self) -> Vec<AccountInfo> {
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
                storage: pass.info.storage,
                user_name: user.info.name.clone(),
                user: user.info.shown.clone().unwrap_or_default(),
                pass_name: pass.info.name.clone(),
                last_used: pass.info.last_used.clone(),
            });
        }
        out.sort_by(|a, b| a.domains.cmp(&b.domains).then(a.key.cmp(&b.key)));
        out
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

    /// Every secret, for Settings.
    pub fn all(&self) -> Vec<SecretInfo> {
        let mut out: Vec<SecretInfo> = self.entries.iter().map(|e| e.info.clone()).collect();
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

    /// The kept secrets: names from `secrets.json`, values from
    /// `secrets.enc` or their Keychain items. One whose value cannot be read
    /// is left out, and said.
    pub fn load(files: &Files, vault: &dyn Vault) -> Store {
        let index: Index = std::fs::read(&files.index)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut sealed: Option<HashMap<String, Zeroizing<String>>> = None;
        let mut store = Store::default();
        for info in index.kept {
            let key = account(&info.scope, &info.name);
            let value = match info.storage {
                Storage::Memory => None,
                Storage::Keychain => vault.get(&key).ok().flatten(),
                Storage::Saved => {
                    if sealed.is_none() {
                        sealed = Some(match open_sealed(&files.sealed, vault) {
                            Ok(map) => map,
                            Err(err) => {
                                eprintln!("[crew] secrets: {err:#}");
                                HashMap::new()
                            }
                        });
                    }
                    sealed.as_ref().and_then(|m| m.get(&key).cloned())
                }
            };
            match value {
                Some(value) => store.entries.push(Entry::new(info, value)),
                None if info.storage != Storage::Memory => {
                    eprintln!("[crew] secrets: {} could not be read back; ask for it again", info.name);
                }
                None => {}
            }
        }
        store
    }

    pub fn save(&self, files: &Files, vault: &dyn Vault) -> anyhow::Result<()> {
        let index = Index {
            kept: self
                .entries
                .iter()
                .filter(|e| e.info.storage != Storage::Memory)
                .map(|e| e.info.clone())
                .collect(),
        };
        let saved: HashMap<String, &str> = self
            .entries
            .iter()
            .filter(|e| e.info.storage == Storage::Saved)
            .map(|e| (e.account(), e.value.as_str()))
            .collect();
        if saved.is_empty() {
            let _ = std::fs::remove_file(&files.sealed);
        } else {
            let plain = Zeroizing::new(serde_json::to_vec(&saved)?);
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
    vault.set(STORE_KEY_ACCOUNT, &Zeroizing::new(engine.encode(&key[..])))?;
    Ok(key)
}

fn random(buf: &mut [u8]) -> anyhow::Result<()> {
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(buf))
        .context("read /dev/urandom")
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

fn open_sealed(path: &Path, vault: &dyn Vault) -> anyhow::Result<HashMap<String, Zeroizing<String>>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(HashMap::new()),
        Err(err) => return Err(err).context("read secrets.enc"),
    };
    let plain = unseal(&bytes, &*store_key(vault, false)?)?;
    let map: HashMap<String, String> = serde_json::from_slice(&plain).context("secrets.enc")?;
    Ok(map.into_iter().map(|(k, v)| (k, Zeroizing::new(v))).collect())
}

fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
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

/// Loaded once, when the daemon starts. Other processes (the window, `crew`)
/// never hold values: they ask the daemon.
pub fn start() {
    let loaded = Store::load(&files(), vault());
    if let Ok(mut s) = store().lock() {
        *s = loaded;
    }
}

/// Runs `f` on the daemon's store, saving afterwards.
pub fn with_store<T>(f: impl FnOnce(&mut Store, &dyn Vault) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    let out = f(&mut s, vault())?;
    s.save(&files(), vault())?;
    Ok(out)
}

/// Reads the store without saving.
pub fn read_store<T>(f: impl FnOnce(&Store) -> T) -> T {
    let s = store().lock().unwrap_or_else(|e| e.into_inner());
    f(&s)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    pub(super) struct FakeVault(Mutex<HashMap<String, String>>);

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

    impl FakeVault {
        fn has(&self, account: &str) -> bool {
            self.0.lock().unwrap().contains_key(account)
        }
    }

    fn new(name: &str, value: &str, scope: Scope, storage: Storage) -> NewSecret {
        NewSecret {
            name: name.into(),
            about: Some("GitHub 비밀번호".into()),
            scope,
            storage,
            domains: vec!["github.com".into()],
            value: Zeroizing::new(value.into()),
            shown: false,
            account: None,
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
        s.put(new("GITHUB_PW", value, Scope::All, Storage::Memory), 0, &v).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(value);
        let b64url = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value);
        let hex: String = value.bytes().map(|b| format!("{b:02x}")).collect();
        let hex_upper: String = value.bytes().map(|b| format!("{b:02X}")).collect();
        let json = serde_json::to_string(value).unwrap();
        for text in [value.to_string(), b64, b64url, url_encode(value), hex, hex_upper, json[1..json.len() - 1].to_string()] {
            let line = format!("before {text} after");
            let masked = s.redact(&line);
            assert_eq!(masked, format!("before {MASK} after"), "{text}");
            assert_eq!(s.found_in(&line).as_deref(), Some("GITHUB_PW"));
        }
        assert_eq!(s.redact("nothing here"), "nothing here");
    }

    #[test]
    fn a_short_value_is_not_looked_for_and_says_so() {
        let v = FakeVault::default();
        let mut s = Store::default();
        let info = s.put(new("PIN", "1234", Scope::All, Storage::Memory), 0, &v).unwrap();
        assert!(info.short);
        assert_eq!(s.redact("call 1234"), "call 1234");
    }

    #[test]
    fn json_strings_are_masked_and_the_json_stays_whole() {
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("TOKEN", "ghp_secretvalue", Scope::All, Storage::Memory), 0, &v).unwrap();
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
        s.put(new("PW", "all-value-1", Scope::All, Storage::Memory), 0, &v).unwrap();
        s.put(new("PW", "bot-value-1", Scope::Bot("b1".into()), Storage::Memory), 0, &v).unwrap();
        s.put(new("G_ONLY", "group-value", Scope::Group("g1".into()), Storage::Memory), 0, &v).unwrap();
        s.put(new("OTHER", "other-value", Scope::Bot("b2".into()), Storage::Memory), 0, &v).unwrap();
        let seen: Vec<(String, Scope)> = s.visible("b1", Some("g1")).into_iter().map(|i| (i.name, i.scope)).collect();
        assert_eq!(seen, vec![("G_ONLY".into(), Scope::Group("g1".into())), ("PW".into(), Scope::Bot("b1".into()))]);
        let (_, value) = s.take_for_use("b1", Some("g1"), "PW", "fill", Some("github.com"), 5).unwrap();
        assert_eq!(value.as_str(), "bot-value-1");
        let (_, value) = s.take_for_use("b3", None, "PW", "fill", None, 5).unwrap();
        assert_eq!(value.as_str(), "all-value-1");
        assert!(s.take_for_use("b1", None, "OTHER", "fill", None, 5).is_err());
        assert!(s.take_for_use("b3", None, "G_ONLY", "fill", None, 5).is_err());
        let used = s.visible("b1", Some("g1")).into_iter().find(|i| i.name == "PW").unwrap();
        assert_eq!(used.last_used.unwrap().how, "fill");
    }

    /// Saved: survives a restart without a Keychain item per secret, and the
    /// file is no plaintext. Memory: gone. Keychain: its own item.
    #[test]
    fn kept_secrets_come_back_after_a_restart_and_memory_ones_do_not() {
        let (dir, files) = temp_files(line!());
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("SAVED_PW", "saved-value-1", Scope::Bot("b1".into()), Storage::Saved), 0, &v).unwrap();
        s.put(new("KC_PW", "keychain-value-1", Scope::Bot("b1".into()), Storage::Keychain), 0, &v).unwrap();
        s.put(new("MEM_PW", "memory-value-1", Scope::Bot("b1".into()), Storage::Memory), 0, &v).unwrap();
        s.save(&files, &v).unwrap();
        for path in [&files.index, &files.sealed] {
            let bytes = std::fs::read(path).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            for value in ["saved-value-1", "keychain-value-1", "memory-value-1"] {
                assert!(!text.contains(value), "{value} in {}", path.display());
            }
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        // One Keychain item for the file's key, one for the Keychain secret.
        assert!(v.has(STORE_KEY_ACCOUNT));
        assert!(v.has("bot/b1/KC_PW"));
        assert!(!v.has("bot/b1/SAVED_PW"));

        let mut back = Store::load(&files, &v);
        let names: Vec<String> = back.all().into_iter().map(|i| i.name).collect();
        assert_eq!(names, vec!["KC_PW".to_string(), "SAVED_PW".to_string()]);
        let (_, got) = back.take_for_use("b1", None, "SAVED_PW", "t", None, 1).unwrap();
        assert_eq!(got.as_str(), "saved-value-1");
        let (_, got) = back.take_for_use("b1", None, "KC_PW", "t", None, 1).unwrap();
        assert_eq!(got.as_str(), "keychain-value-1");

        // Without the key the file does not open, and nothing is made up.
        v.delete(STORE_KEY_ACCOUNT).unwrap();
        let lost = Store::load(&files, &v);
        assert_eq!(lost.all().into_iter().map(|i| i.name).collect::<Vec<_>>(), vec!["KC_PW".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn moving_and_forgetting_follow_the_keychain() {
        let (dir, files) = temp_files(line!());
        let v = FakeVault::default();
        let mut s = Store::default();
        s.put(new("PW", "moving-value", Scope::All, Storage::Keychain), 0, &v).unwrap();
        s.set_storage(&Scope::All, "PW", Storage::Saved, &v).unwrap();
        assert!(!v.has("all/PW"));
        s.save(&files, &v).unwrap();
        assert!(files.sealed.exists());
        s.set_storage(&Scope::All, "PW", Storage::Keychain, &v).unwrap();
        assert!(v.has("all/PW"));
        s.save(&files, &v).unwrap();
        // Nothing left to seal: the file goes.
        assert!(!files.sealed.exists());
        assert!(s.forget(&Scope::All, "PW", &v).unwrap());
        assert!(!v.has("all/PW"));
        s.put(new("PW", "bot-only-value", Scope::Bot("b1".into()), Storage::Keychain), 0, &v).unwrap();
        s.forget_bot("b1", &v);
        assert!(s.all().is_empty());
        assert!(!v.has("bot/b1/PW"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn github(pass: Option<&str>, user: &str) -> NewAccount {
        NewAccount {
            domains: vec!["github.com".into()],
            about: Some("GitHub".into()),
            scope: Scope::Bot("b1".into()),
            storage: Storage::Saved,
            user_name: "GITHUB_ID".into(),
            user: user.into(),
            pass_name: "GITHUB_PW".into(),
            pass: pass.map(|p| Zeroizing::new(p.to_string())),
        }
    }

    /// An account lists its site and id, never its password, and is changed
    /// and deleted as one.
    #[test]
    fn an_account_is_a_site_an_id_and_a_password_never_shown() {
        let v = FakeVault::default();
        let mut s = Store::default();
        assert!(s.put_account(github(None, "daeho"), None, 0, &v).is_err(), "a new account needs its password");
        let acct = s.put_account(github(Some("pw-value-001"), "daeho"), None, 0, &v).unwrap();
        assert_eq!(acct.key, "bot/b1/GITHUB_PW");
        assert_eq!(acct.user, "daeho");
        assert_eq!((acct.user_name.as_str(), acct.pass_name.as_str()), ("GITHUB_ID", "GITHUB_PW"));
        let listed = serde_json::to_string(&(s.accounts(), s.all())).unwrap();
        assert!(listed.contains("daeho") && !listed.contains("pw-value-001"));
        // The id is shown, so it is not masked; the password is.
        assert_eq!(s.redact("daeho pw-value-001"), format!("daeho {MASK}"));

        // A new id, the password kept.
        let changed = s.put_account(github(None, "daeho2"), Some(&acct.key), 1, &v).unwrap();
        assert_eq!(changed.user, "daeho2");
        let (_, pw) = s.take_for_use("b1", None, "GITHUB_PW", "t", None, 2).unwrap();
        assert_eq!(pw.as_str(), "pw-value-001");
        // A new password over it.
        s.put_account(github(Some("pw-value-002"), "daeho2"), Some(&acct.key), 3, &v).unwrap();
        let (_, pw) = s.take_for_use("b1", None, "GITHUB_PW", "t", None, 4).unwrap();
        assert_eq!(pw.as_str(), "pw-value-002");
        assert_eq!(s.accounts().len(), 1);

        // Moved to the Keychain together.
        s.set_storage(&Scope::Bot("b1".into()), "GITHUB_PW", Storage::Keychain, &v).unwrap();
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
        same.user_name = "GITHUB_PW".into();
        assert!(s.put_account(same, None, 0, &v).is_err());
        assert!(s.all().is_empty());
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

        // The sealed file with its key in the real Keychain.
        let (dir, files) = temp_files(line!());
        let mut s = Store::default();
        s.put(new("SAVED_PW", "real-saved-value", Scope::All, Storage::Saved), 0, &k).unwrap();
        s.save(&files, &k).unwrap();
        let mut back = Store::load(&files, &k);
        let (_, got) = back.take_for_use("x", None, "SAVED_PW", "t", None, 1).unwrap();
        assert_eq!(got.as_str(), "real-saved-value");
        k.delete(STORE_KEY_ACCOUNT).unwrap();
        assert!(k.get(STORE_KEY_ACCOUNT).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
