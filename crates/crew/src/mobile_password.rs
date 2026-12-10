//! The password a new phone gives, beside the connection code, before it gets
//! a device token. Off unless turned on in Settings › Mobile access. Turning
//! it off keeps the hash, so turning it on again needs no new password. Kept as an
//! argon2id hash with its own salt (`mobile-password.json`, 0600), checked in
//! constant time, and wrong tries wait longer and longer: per address and
//! across the daemon.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use serde::{Deserialize, Serialize};

/// The shortest and longest password taken.
pub const MIN_LEN: usize = 6;
pub const MAX_LEN: usize = 128;
/// Wrong passwords from one address, and from everywhere, before each one
/// more waits: 30 seconds, then twice as long each time, up to an hour.
const FREE_PER_ADDR: u32 = 3;
const FREE_IN_ALL: u32 = 10;
const FIRST_WAIT: Duration = Duration::from_secs(30);
const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);
/// A count with no wrong try for this long starts over.
const FORGET_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    /// The PHC string: algorithm, parameters, salt and hash.
    hash: String,
    /// Whether new phones are asked for it. Off keeps the hash for later.
    #[serde(default = "yes")]
    on: bool,
}

fn yes() -> bool {
    true
}

fn path() -> PathBuf {
    crate::paths::home_dir().join("mobile-password.json")
}

fn stored() -> Option<Stored> {
    let bytes = std::fs::read(path()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Whether a new phone has to give the password.
pub fn is_on() -> bool {
    stored().is_some_and(|s| s.on)
}

/// Whether a password was ever set, on or off: turning it on needs none new.
pub fn is_saved() -> bool {
    stored().is_some()
}

fn save(s: &Stored) -> anyhow::Result<()> {
    crate::paths::ensure_home()?;
    crate::webpush::write_private(&path(), &serde_json::to_vec_pretty(s)?)
}

/// Set or change the password, and turn it on. The old one stops working at once.
pub fn set(password: &str) -> anyhow::Result<()> {
    let n = password.chars().count();
    if n < MIN_LEN {
        anyhow::bail!("the password needs at least {MIN_LEN} characters");
    }
    if n > MAX_LEN {
        anyhow::bail!("the password can be at most {MAX_LEN} characters");
    }
    let salt = SaltString::encode_b64(&crate::web::random_bytes(16)?)
        .map_err(|e| anyhow::anyhow!("could not make a salt: {e}"))?;
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("could not hash the password: {e}"))?
        .to_string();
    save(&Stored { hash, on: true })?;
    if let Ok(mut f) = fails().lock() {
        *f = Fails::default();
    }
    Ok(())
}

/// Turn the saved password on or off. Off, new phones connect with the code
/// alone, and the hash stays for turning it on again.
pub fn turn(on: bool) -> anyhow::Result<()> {
    let Some(mut s) = stored() else {
        if on {
            anyhow::bail!("set a password first");
        }
        return Ok(());
    };
    if s.on != on {
        s.on = on;
        save(&s)?;
    }
    Ok(())
}

/// Whether `given` is the password. The hash is compared in constant time.
/// False when none is set or the file cannot be read.
fn matches(given: &str) -> bool {
    let Some(s) = stored() else { return false };
    let Ok(hash) = PasswordHash::new(&s.hash) else { return false };
    Argon2::default().verify_password(given.as_bytes(), &hash).is_ok()
}

#[derive(Debug, Default, Clone, Copy)]
struct Count {
    wrong: u32,
    last: Option<Instant>,
}

impl Count {
    fn fresh(&mut self, now: Instant) {
        if self.last.is_some_and(|t| now.duration_since(t) > FORGET_AFTER) {
            *self = Count::default();
        }
    }

    /// When the next try may come, after `free` wrong ones went unpunished.
    fn open_at(&self, free: u32) -> Option<Instant> {
        let over = self.wrong.checked_sub(free)?;
        let wait = FIRST_WAIT
            .checked_mul(1u32.checked_shl(over).unwrap_or(u32::MAX))
            .unwrap_or(LONGEST_WAIT)
            .min(LONGEST_WAIT);
        Some(self.last? + wait)
    }
}

#[derive(Default)]
struct Fails {
    by_addr: HashMap<IpAddr, Count>,
    all: Count,
}

fn fails() -> &'static Mutex<Fails> {
    static FAILS: OnceLock<Mutex<Fails>> = OnceLock::new();
    FAILS.get_or_init(Default::default)
}

/// How a password check went.
#[derive(Debug, PartialEq, Eq)]
pub enum Check {
    Right,
    /// Wrong. The next try waits this long (zero: try again now).
    Wrong(Duration),
    /// Too many wrong tries: not checked; try again after this long.
    Wait(Duration),
}

/// Check `given` for a phone at `addr` (None: an address not known, counted
/// with the others in the daemon-wide count only).
pub fn check(given: &str, addr: Option<IpAddr>) -> Check {
    check_at(given, addr, Instant::now())
}

fn check_at(given: &str, addr: Option<IpAddr>, now: Instant) -> Check {
    {
        let Ok(mut f) = fails().lock() else { return Check::Wait(FIRST_WAIT) };
        if let Some(wait) = waiting(&mut f, addr, now) {
            return Check::Wait(wait);
        }
    }
    // Slow on purpose; no lock held meanwhile.
    let right = matches(given);
    let Ok(mut f) = fails().lock() else { return Check::Wait(FIRST_WAIT) };
    if right {
        if let Some(a) = addr {
            f.by_addr.remove(&a);
        }
        f.all = Count::default();
        return Check::Right;
    }
    for c in addr.map(|a| f.by_addr.entry(a).or_default()).into_iter() {
        c.fresh(now);
        c.wrong += 1;
        c.last = Some(now);
    }
    f.all.fresh(now);
    f.all.wrong += 1;
    f.all.last = Some(now);
    Check::Wrong(waiting(&mut f, addr, now).unwrap_or_default())
}

/// How long `addr` still waits before its next try, if it does.
fn waiting(f: &mut Fails, addr: Option<IpAddr>, now: Instant) -> Option<Duration> {
    f.all.fresh(now);
    let mut until = f.all.open_at(FREE_IN_ALL);
    if let Some(c) = addr.and_then(|a| f.by_addr.get_mut(&a)) {
        c.fresh(now);
        until = until.max(c.open_at(FREE_PER_ADDR));
    }
    until.filter(|t| *t > now).map(|t| t - now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reset() {
        *fails().lock().unwrap() = Fails::default();
    }

    #[test]
    fn the_password_is_kept_as_a_salted_hash_and_checked() {
        crate::paths::testing::with_home("mobile-password", || {
            reset();
            assert!(!is_on() && !is_saved());
            assert!(turn(true).is_err(), "nothing to turn on yet");
            assert!(set("12345").is_err(), "too short");
            set("correct horse").unwrap();
            let raw = std::fs::read_to_string(path()).unwrap();
            assert!(!raw.contains("correct horse"), "{raw}");
            assert!(raw.contains("$argon2id$"), "{raw}");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(path()).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600);
            }
            let first = raw.clone();
            set("correct horse").unwrap();
            assert_ne!(std::fs::read_to_string(path()).unwrap(), first, "a new salt each time");
            let ip: IpAddr = "100.64.0.9".parse().unwrap();
            assert_eq!(check("correct horse", Some(ip)), Check::Right);
            assert!(matches!(check("wrong", Some(ip)), Check::Wrong(_)));
            set("battery staple").unwrap();
            assert!(matches!(check("correct horse", Some(ip)), Check::Wrong(_)), "the old one stops");
            // Off keeps the hash; on again takes the same password.
            turn(false).unwrap();
            assert!(!is_on() && is_saved());
            assert!(std::fs::read_to_string(path()).unwrap().contains("$argon2id$"));
            turn(true).unwrap();
            assert!(is_on());
            assert_eq!(check("battery staple", Some(ip)), Check::Right);
            reset();
        });
    }

    #[test]
    fn wrong_tries_wait_longer_each_time_per_address_and_in_all() {
        crate::paths::testing::with_home("mobile-password-fails", || {
            reset();
            set("open sesame").unwrap();
            let a: IpAddr = "100.64.0.1".parse().unwrap();
            let b: IpAddr = "100.64.0.2".parse().unwrap();
            let t0 = Instant::now();
            for _ in 0..FREE_PER_ADDR - 1 {
                assert_eq!(check_at("x", Some(a), t0), Check::Wrong(Duration::ZERO));
            }
            assert_eq!(check_at("x", Some(a), t0), Check::Wrong(FIRST_WAIT), "the third starts the wait");
            // Even the right password waits its turn, and the try is not counted.
            assert_eq!(check_at("open sesame", Some(a), t0), Check::Wait(FIRST_WAIT));
            let t1 = t0 + FIRST_WAIT;
            assert_eq!(check_at("x", Some(a), t1), Check::Wrong(FIRST_WAIT * 2), "twice as long");
            // Another address is not held up by this one.
            assert_eq!(check_at("open sesame", Some(b), t1), Check::Right);
            // The right one clears the address's count.
            let t2 = t1 + FIRST_WAIT * 2;
            assert_eq!(check_at("open sesame", Some(a), t2), Check::Right);
            assert_eq!(check_at("x", Some(a), t2), Check::Wrong(Duration::ZERO));
            reset();
            // Across the daemon: many addresses, one wrong try each.
            let t3 = Instant::now();
            for i in 0..FREE_IN_ALL {
                let ip: IpAddr = format!("100.64.1.{i}").parse().unwrap();
                let got = check_at("x", Some(ip), t3);
                if i + 1 < FREE_IN_ALL {
                    assert_eq!(got, Check::Wrong(Duration::ZERO), "{i}");
                } else {
                    assert_eq!(got, Check::Wrong(FIRST_WAIT), "{i}");
                }
            }
            let fresh: IpAddr = "100.64.2.1".parse().unwrap();
            assert_eq!(check_at("open sesame", Some(fresh), t3), Check::Wait(FIRST_WAIT), "the whole daemon waits");
            // The wait never passes an hour.
            let mut c = Count { wrong: 60, last: Some(t3) };
            assert_eq!(c.open_at(FREE_PER_ADDR), Some(t3 + LONGEST_WAIT));
            // A day without a wrong try starts over.
            c.fresh(t3 + FORGET_AFTER + Duration::from_secs(1));
            assert_eq!(c.wrong, 0);
            reset();
        });
    }
}
