//! Which of several accounts for one site a bot's `crew secret` command
//! uses: the ones the bot may use there, and the picks the user told Crew to
//! keep. Only the daemon reads and writes the picks, sealed in its home.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::secrets::{domain_allowed, AccountInfo, SecretInfo};

const FILE: &str = "account-picks.enc";

/// "This bot uses this account on this site from now on."
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountPick {
    pub agent: String,
    pub site: String,
    /// [`AccountInfo::key`].
    pub account: String,
}

/// The accounts a bot that sees `visible` may use on `host`: both names are
/// the ones it would get, and the account allows the site.
pub fn candidates(accounts: Vec<AccountInfo>, visible: &[SecretInfo], host: &str) -> Vec<AccountInfo> {
    let seen = |name: &str, account: &AccountInfo| {
        visible.iter().any(|i| i.name == name && i.scope == account.scope)
    };
    accounts
        .into_iter()
        .filter(|a| domain_allowed(&a.domains, host) && seen(&a.pass_name, a) && seen(&a.user_name, a))
        .collect()
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn load() -> Vec<AccountPick> {
    crate::secrets::read_sealed(FILE)
        .and_then(|plain| serde_json::from_slice(&plain).ok())
        .unwrap_or_default()
}

fn save(picks: &[AccountPick]) -> anyhow::Result<()> {
    crate::secrets::write_sealed(FILE, &serde_json::to_vec(picks)?)
}

fn change(keep: impl Fn(&AccountPick) -> bool) -> anyhow::Result<()> {
    let _lock = lock();
    let mut picks = load();
    let had = picks.len();
    picks.retain(|p| keep(p));
    if picks.len() == had {
        return Ok(());
    }
    save(&picks)
}

/// The account among `candidates` the user told `agent` to use on `host`:
/// the pick for the closest site, if its account is still one of them.
pub fn remembered(agent: &str, host: &str, candidates: &[AccountInfo]) -> Option<AccountInfo> {
    let _lock = lock();
    load()
        .into_iter()
        .filter(|p| p.agent == agent && domain_allowed(std::slice::from_ref(&p.site), host))
        .filter_map(|p| candidates.iter().find(|a| a.key == p.account).map(|a| (p.site.len(), a)))
        .max_by_key(|(len, _)| *len)
        .map(|(_, a)| a.clone())
}

pub fn remember(agent: &str, site: &str, account: &str) -> anyhow::Result<()> {
    let _lock = lock();
    let mut picks = load();
    picks.retain(|p| !(p.agent == agent && p.site == site));
    picks.push(AccountPick {
        agent: agent.into(),
        site: site.into(),
        account: account.into(),
    });
    save(&picks)
}

/// The picks whose account is still there.
pub fn list(accounts: &[AccountInfo]) -> Vec<AccountPick> {
    let _lock = lock();
    load()
        .into_iter()
        .filter(|p| accounts.iter().any(|a| a.key == p.account))
        .collect()
}

pub fn forget(agent: &str, site: &str) -> anyhow::Result<()> {
    change(|p| !(p.agent == agent && p.site == site))
}

/// An account saved under other names or in another scope keeps its picks.
pub fn moved(old: &str, new: &str) -> anyhow::Result<()> {
    let _lock = lock();
    let mut picks = load();
    let mut any = false;
    for pick in picks.iter_mut().filter(|p| p.account == old) {
        pick.account = new.into();
        any = true;
    }
    if any {
        save(&picks)?;
    }
    Ok(())
}

/// A removed bot takes its picks with it.
pub fn forget_bot(agent: &str) -> anyhow::Result<()> {
    change(|p| p.agent != agent)
}

/// A deleted account takes the picks of it, so one made later under the same
/// names is asked about.
pub fn forget_account(key: &str) -> anyhow::Result<()> {
    change(|p| p.account != key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Scope;

    fn account(scope: Scope, stem: &str, domain: &str) -> AccountInfo {
        AccountInfo {
            key: format!("{}/{stem}_PW", scope.key()),
            domains: vec![domain.into()],
            about: None,
            scope,
            keychain: false,
            user_name: format!("{stem}_ID"),
            user: format!("{}@x", stem.to_lowercase()),
            pass_name: format!("{stem}_PW"),
            last_activity: None,
        }
    }

    #[test]
    fn a_kept_pick_is_for_its_bot_and_site_and_goes_with_its_account() {
        crate::paths::testing::with_home("picks", || {
            let home = account(Scope::All, "HOME", "github.com");
            let work = account(Scope::All, "WORK", "github.com");
            let both = [home.clone(), work.clone()];
            assert_eq!(remembered("a", "github.com", &both), None);
            remember("a", "github.com", &work.key).unwrap();
            assert_eq!(remembered("a", "api.github.com", &both), Some(work.clone()));
            assert_eq!(remembered("b", "github.com", &both), None);
            assert_eq!(remembered("a", "gitlab.com", &both), None);
            // The account it names is not among the ones the bot may use now.
            assert_eq!(remembered("a", "github.com", std::slice::from_ref(&home)), None);
            assert_eq!(list(&both).len(), 1);
            assert!(list(std::slice::from_ref(&home)).is_empty());

            remember("a", "github.com", &home.key).unwrap();
            assert_eq!(list(&both).len(), 1);
            moved(&home.key, &work.key).unwrap();
            assert_eq!(remembered("a", "github.com", &both), Some(work.clone()));
            moved(&work.key, &home.key).unwrap();
            forget_account(&home.key).unwrap();
            assert_eq!(remembered("a", "github.com", &both), None);
            remember("a", "github.com", &home.key).unwrap();
            forget_bot("a").unwrap();
            assert!(list(&both).is_empty());
            remember("a", "github.com", &home.key).unwrap();
            forget("a", "github.com").unwrap();
            assert!(list(&both).is_empty());
        });
    }

    /// Every file in the Crew home but the picks' own, with its bytes.
    fn home_but_picks() -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
        let mut out = std::collections::BTreeMap::new();
        let mut stack = vec![crate::paths::home_dir()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if !path.file_name().is_some_and(|n| n.to_string_lossy().starts_with("account-picks")) {
                    out.insert(path.clone(), std::fs::read(&path).unwrap_or_default());
                }
            }
        }
        out
    }

    /// "This bot uses this account from now on" and Settings' 기억 해제 write
    /// the pick and nothing else: the kept secrets and accounts stay as they are.
    #[test]
    fn keeping_and_forgetting_a_pick_leaves_the_secrets_alone() {
        crate::paths::testing::with_home("picks-alone", || {
            let home = crate::paths::home_dir();
            std::fs::create_dir_all(&home).unwrap();
            std::fs::write(home.join("secrets.enc"), b"sealed secrets stand-in").unwrap();
            let work = account(Scope::All, "WORK", "github.com");
            let before = home_but_picks();
            remember("a", "github.com", &work.key).unwrap();
            assert_eq!(home_but_picks(), before);
            forget("a", "github.com").unwrap();
            assert_eq!(home_but_picks(), before);
            assert_eq!(std::fs::read(home.join("secrets.enc")).unwrap(), b"sealed secrets stand-in");
        });
    }
}
