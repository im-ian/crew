//! `crew secret fill`: Crew signs in to a site for a bot in a headless
//! browser, and keeps the signed-in session for it (docs/design/secrets.md,
//! stage 2b). The bot never holds the id's password: Crew's own script types
//! it, and the bot gets the result and the session file.
//!
//! Playwright is the one already on this Mac, found where the user installed
//! it globally (or `CREW_PLAYWRIGHT`), never in a bot's folder: a bot could
//! put a `playwright` there that keeps what it is given.
//!
//! Those folders are the user's, and so a bot's too: it could put a newer
//! node there, or change Playwright or the browser, and be handed the
//! password. So Crew signs in only with the node, Playwright and browser the
//! user let it use, by their hash ([`toolchain`], [`pinned_tools`]): a new or
//! changed one is asked about first. One that another user of this Mac can
//! change is never used.

use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{bail, Context};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// A sign-in gets this long, page loads and all.
pub const LOGIN_LIMIT: Duration = Duration::from_secs(90);

/// Where Playwright is: the node to run, the module to load, and the
/// browser it drives. Real paths, links followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playwright {
    pub node: PathBuf,
    pub module: PathBuf,
    /// Chromium's headless shell from Playwright's cache: the build the
    /// module names when it is there, else the newest.
    pub browser: PathBuf,
}

/// One program a sign-in runs, as the user is shown it and lets it be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tool {
    /// `node`, `playwright`, or `browser`.
    pub role: String,
    pub path: PathBuf,
    /// sha256, in hex: of the file for node; of every file in its folder for
    /// Playwright and the browser, which load the rest of their folder.
    pub hash: String,
}

/// The tools Crew may sign in with, as the user last let it.
const PIN_FILE: &str = "secret-fill-tools.enc";

/// What `crew secret fill` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FillPlan {
    pub url: String,
    pub host: String,
    pub user_selector: Option<String>,
    pub pass_selector: Option<String>,
    pub submit_selector: Option<String>,
}

impl FillPlan {
    /// `--url URL [--user-selector S] [--pass-selector S] [--submit-selector S]`.
    pub fn from_args(args: &[String]) -> anyhow::Result<FillPlan> {
        let mut url = None;
        let mut sel = [None, None, None];
        let mut i = 0;
        while i < args.len() {
            let key = args[i].as_str();
            let value = args.get(i + 1).with_context(|| format!("{key} needs a value"))?.clone();
            i += 2;
            match key {
                "--url" => url = Some(value),
                "--user-selector" => sel[0] = Some(value),
                "--pass-selector" => sel[1] = Some(value),
                "--submit-selector" => sel[2] = Some(value),
                other => bail!("crew secret fill does not take {other}"),
            }
        }
        let url = url.context("give the sign-in page: --url https://github.com/login")?;
        if url.contains("{{") {
            bail!("the sign-in page cannot hold a secret");
        }
        let (host, secure) = crate::secret_tools::url_host(&url)?;
        if !secure && !matches!(host.as_str(), "localhost" | "127.0.0.1") {
            bail!("sign in over https only, not to {host}");
        }
        let [user_selector, pass_selector, submit_selector] = sel;
        Ok(FillPlan {
            url,
            host,
            user_selector,
            pass_selector,
            submit_selector,
        })
    }
}

/// How a sign-in went, as Crew's script judged it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginResult {
    /// `ok`, `failed`, or `pending` (a second step the user has to take).
    pub result: String,
    /// `wrong_credentials`, `needs_2fa`, `captcha`, `timeout`, `site_error`,
    /// `unknown`.
    #[serde(default)]
    pub reason: Option<String>,
    /// The site's own words, if it showed any.
    #[serde(default)]
    pub reason_text: Option<String>,
    #[serde(default)]
    pub final_url: Option<String>,
}

/// The node install directories to look in, newest first.
fn node_prefixes() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        let nvm = Path::new(&home).join(".nvm/versions/node");
        if let Ok(read) = std::fs::read_dir(&nvm) {
            let mut versions: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
            versions.sort_by_key(|p| std::cmp::Reverse(version_key(p)));
            out.extend(versions);
        }
    }
    out.push(PathBuf::from("/opt/homebrew"));
    out.push(PathBuf::from("/usr/local"));
    out
}

/// `v24.15.0` → (24, 15, 0), for newest first.
fn version_key(path: &Path) -> (u32, u32, u32) {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let mut parts = name.trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

/// The build of Chromium's headless shell the module was made for, from its
/// own `browsers.json` (or its `playwright-core`'s).
fn wanted_revision(module: &Path) -> Option<u32> {
    let list = ["browsers.json", "node_modules/playwright-core/browsers.json", "../playwright-core/browsers.json"]
        .iter()
        .find_map(|f| std::fs::read(module.join(f)).ok())?;
    let list: serde_json::Value = serde_json::from_slice(&list).ok()?;
    list.get("browsers")?
        .as_array()?
        .iter()
        .find(|b| b.get("name").and_then(|n| n.as_str()) == Some("chromium-headless-shell"))?
        .get("revision")?
        .as_str()?
        .parse()
        .ok()
}

/// The browser in Playwright's cache that runs headless: the build `want`
/// when it is there, else the newest.
fn cached_browser(want: Option<u32>) -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    let cache = Path::new(&home).join("Library/Caches/ms-playwright");
    let revision = |p: &Path| {
        p.file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.rsplit('-').next())
            .and_then(|r| r.parse::<u32>().ok())
            .unwrap_or(0)
    };
    let mut shells: Vec<PathBuf> = std::fs::read_dir(&cache)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("chromium_headless_shell-")))
        .collect();
    shells.sort_by_key(|p| (Some(revision(p)) != want, std::cmp::Reverse(revision(p))));
    for dir in shells {
        for arch in ["chrome-headless-shell-mac-arm64", "chrome-headless-shell-mac-x64"] {
            let bin = dir.join(arch).join("chrome-headless-shell");
            if bin.is_file() {
                return Some(bin);
            }
        }
    }
    None
}

/// Playwright as installed by the user: `CREW_PLAYWRIGHT` (the module's
/// folder), else a global `playwright` or `playwright-core` next to a node.
pub fn find_playwright() -> anyhow::Result<Playwright> {
    let prefixes = node_prefixes();
    let node_of = |prefix: &Path| Some(prefix.join("bin/node")).filter(|n| n.is_file());
    let found = |node: PathBuf, module: PathBuf| -> anyhow::Result<Playwright> {
        let node = node.canonicalize().with_context(|| format!("node at {}", node.display()))?;
        let module = module.canonicalize().with_context(|| format!("Playwright at {}", module.display()))?;
        let browser = cached_browser(wanted_revision(&module)).context(
            "Playwright's browser is not installed. Ask the user to run: npx playwright install chromium",
        )?;
        let browser = browser.canonicalize()?;
        Ok(Playwright { node, module, browser })
    };
    if let Ok(module) = std::env::var("CREW_PLAYWRIGHT") {
        let node = prefixes.iter().find_map(|p| node_of(p)).context("no node found for CREW_PLAYWRIGHT")?;
        return found(node, PathBuf::from(module));
    }
    for prefix in &prefixes {
        let Some(node) = node_of(prefix) else { continue };
        for name in ["playwright", "playwright-core"] {
            let module = prefix.join("lib/node_modules").join(name);
            if module.join("package.json").is_file() {
                return found(node, module);
            }
        }
    }
    bail!(
        "Playwright is not installed where Crew looks. Ask the user to run: npm install -g playwright && npx playwright install chromium"
    )
}

/// The node, Playwright and browser a sign-in would run, each with its
/// hash. Refused when another user of this Mac could change any of them.
pub fn toolchain(pw: &Playwright) -> anyhow::Result<Vec<Tool>> {
    let browser_dir = pw.browser.parent().context("the browser has no folder")?;
    check_ancestors(&pw.node)?;
    check_entry(&pw.node, &std::fs::metadata(&pw.node)?)?;
    Ok(vec![
        Tool {
            role: "node".into(),
            path: pw.node.clone(),
            hash: hex(&hash_file(&pw.node)?),
        },
        Tool {
            role: "playwright".into(),
            path: pw.module.clone(),
            hash: hash_tree(&pw.module)?,
        },
        Tool {
            role: "browser".into(),
            path: pw.browser.clone(),
            hash: hash_tree(browser_dir)?,
        },
    ])
}

/// The tools as the user last let Crew sign in with them. Sealed with the
/// key of `secrets.enc`, so a list a bot wrote does not open.
pub fn pinned_tools() -> Vec<Tool> {
    crate::secrets::read_sealed(PIN_FILE)
        .and_then(|plain| serde_json::from_slice(&plain).ok())
        .unwrap_or_default()
}

/// The user lets Crew sign in with `tools`; any other is asked about again.
pub fn pin_tools(tools: &[Tool]) -> anyhow::Result<()> {
    crate::secrets::write_sealed(PIN_FILE, &serde_json::to_vec(tools)?)
}

/// Those of `tools` the user has not let Crew use: new, moved, or changed.
pub fn unpinned<'a>(tools: &'a [Tool], pinned: &[Tool]) -> Vec<&'a Tool> {
    tools.iter().filter(|t| !pinned.contains(t)).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn others_can_change(path: &Path) -> anyhow::Error {
    anyhow::anyhow!(
        "{} can be changed by another user of this Mac, so Crew does not sign in with it",
        path.display()
    )
}

/// One file or folder: the user's or the system's, and written by no one
/// else. A link is the user's to point, and goes by its target.
fn check_entry(path: &Path, meta: &std::fs::Metadata) -> anyhow::Result<()> {
    let me = unsafe { libc::getuid() };
    if meta.uid() != me && meta.uid() != 0 {
        return Err(others_can_change(path));
    }
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    let mode = meta.mode();
    // Group "staff" is every user here: a group write is anyone's.
    let shared = mode & 0o022 != 0;
    // `/tmp`: anyone adds to it, but only its owner changes what is there.
    let sticky_root = meta.is_dir() && mode & 0o1000 != 0 && meta.uid() == 0;
    if shared && !sticky_root {
        return Err(others_can_change(path));
    }
    Ok(())
}

/// Every folder above `path`, up to `/`: one another user can write to could
/// put something else in its place.
fn check_ancestors(path: &Path) -> anyhow::Result<()> {
    for dir in path.ancestors().skip(1) {
        check_entry(dir, &std::fs::metadata(dir)?)?;
    }
    Ok(())
}

fn hash_file(path: &Path) -> anyhow::Result<[u8; 32]> {
    let mut file = std::fs::File::open(path).with_context(|| format!("read {}", path.display()))?;
    let mut sha = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
    }
    Ok(sha.finalize().into())
}

/// One hash of a folder: every name in it, what kind it is, whether it runs,
/// and each file's own hash; a link by where it points, which has to be
/// inside the folder. Each entry is checked as [`check_entry`] does.
fn hash_tree(root: &Path) -> anyhow::Result<String> {
    check_ancestors(root)?;
    let mut sha = Sha256::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let path = root.join(&rel);
        let meta = std::fs::symlink_metadata(&path)?;
        check_entry(&path, &meta)?;
        let kind = meta.file_type();
        sha.update(rel.as_os_str().as_encoded_bytes());
        sha.update([0]);
        if kind.is_symlink() {
            let target = std::fs::read_link(&path)?;
            if let Ok(real) = path.canonicalize() {
                if !real.starts_with(root) {
                    bail!("{} links outside its folder, so Crew does not sign in with it", path.display());
                }
            }
            sha.update(b"l");
            sha.update(target.as_os_str().as_encoded_bytes());
        } else if kind.is_dir() {
            sha.update(b"d");
            let mut names: Vec<_> = std::fs::read_dir(&path)?.flatten().map(|e| e.file_name()).collect();
            // Popped from the end: reversed, so the walk goes in name order.
            names.sort_unstable_by(|a, b| b.cmp(a));
            stack.extend(names.into_iter().map(|n| rel.join(n)));
        } else if kind.is_file() {
            sha.update(if meta.mode() & 0o111 != 0 { b"x" } else { b"f" });
            sha.update(hash_file(&path)?);
        } else {
            bail!("{} is not a file or a folder, so Crew does not sign in with it", path.display());
        }
        sha.update([0]);
    }
    Ok(hex(&sha.finalize()))
}

/// Crew's sign-in script. It reads what to do, the values included, from
/// stdin, and prints one line of JSON: how it went.
const SCRIPT: &str = r#"
const fs = require("fs");
const input = JSON.parse(fs.readFileSync(0, "utf8"));
const pw = require(input.module);
const allowed = (h) => input.domains.some((d) => h === d || h.endsWith("." + d));
const hostOf = (u) => { try { return new URL(u).hostname; } catch { return ""; } };
const USER = 'input[autocomplete="username"], input[type="email"], input[name*="user" i], input[name*="login" i], input[id*="user" i], input[id*="login" i], input[name*="email" i], input[type="text"]';
const PASS = 'input[type="password"]';
const ERRORS = '[role="alert"], .flash-error, .alert-danger, .error-message, .error, [aria-live="assertive"]';
async function visible(page, sel) {
  for (const el of await page.$$(sel)) { if (await el.isVisible().catch(() => false)) return el; }
  return null;
}
async function submit(page, field) {
  const button = input.submitSelector ? await visible(page, input.submitSelector) : null;
  if (button) await button.click(); else await field.press("Enter");
  await page.waitForLoadState("networkidle", { timeout: 15000 }).catch(() => {});
}
async function launch() {
  return await pw.chromium.launch({ headless: true, executablePath: input.browser });
}
function done(out) { process.stdout.write(JSON.stringify(out) + "\n"); }
(async () => {
  let browser;
  try {
    browser = await launch();
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    await page.goto(input.url, { waitUntil: "domcontentloaded", timeout: 30000 });
    const here = () => hostOf(page.url());
    if (!allowed(here())) return done({ result: "failed", reason: "site_error", reason_text: "the page went to " + here(), final_url: page.url() });
    let pass = await visible(page, input.passSelector || PASS);
    let user = input.user != null ? await visible(page, input.userSelector || USER) : null;
    if (!pass && user) {
      // The id first, then the password on a page of its own.
      await user.fill(input.user);
      await submit(page, user);
      user = null;
      await page.waitForSelector(input.passSelector || PASS, { state: "visible", timeout: 10000 }).catch(() => {});
      pass = await visible(page, input.passSelector || PASS);
    }
    if (!pass) return done({ result: "failed", reason: "site_error", reason_text: "no password field on the page", final_url: page.url() });
    if (!allowed(here())) return done({ result: "failed", reason: "site_error", reason_text: "the page went to " + here(), final_url: page.url() });
    if (user) await user.fill(input.user);
    await pass.fill(input.pass);
    await submit(page, pass);
    const text = (await page.innerText("body").catch(() => "")) || "";
    const shown = async (sel) => { const el = await visible(page, sel); return el ? (await el.innerText().catch(() => "")).trim() : ""; };
    if (await visible(page, 'input[autocomplete="one-time-code"]') || /two-factor|2fa|verification code|authentication code|인증 코드|일회용/i.test(text)) {
      return done({ result: "pending", reason: "needs_2fa", reason_text: (await shown(ERRORS)) || null, final_url: page.url() });
    }
    if (await visible(page, 'iframe[src*="recaptcha"], iframe[src*="hcaptcha"], iframe[src*="turnstile"]') || /captcha/i.test(text)) {
      return done({ result: "pending", reason: "captcha", reason_text: null, final_url: page.url() });
    }
    if (await visible(page, input.passSelector || PASS)) {
      const said = await shown(ERRORS);
      const wrong = /incorrect|invalid|wrong|not match|틀렸|올바르지|일치하지|잘못/i.test(said || text);
      return done({ result: "failed", reason: wrong ? "wrong_credentials" : "unknown", reason_text: said || null, final_url: page.url() });
    }
    await ctx.storageState({ path: input.statePath });
    fs.chmodSync(input.statePath, 0o600);
    return done({ result: "ok", reason: null, reason_text: null, final_url: page.url() });
  } catch (e) {
    const timeout = /timeout/i.test(String(e && e.name)) || /Timeout/.test(String(e && e.message));
    return done({ result: "failed", reason: timeout ? "timeout" : "site_error", reason_text: String((e && e.message) || e).split("\n")[0].slice(0, 200), final_url: null });
  } finally {
    if (browser) await browser.close().catch(() => {});
  }
})();
"#;

/// Sign in. `user` is the id (or none for a page that asks only a
/// password), `pass` the password; the session goes to `state_path`.
pub fn sign_in(
    pw: &Playwright,
    plan: &FillPlan,
    domains: &[String],
    user: Option<&str>,
    pass: &str,
    state_path: &Path,
    limit: Duration,
) -> anyhow::Result<LoginResult> {
    if let Some(dir) = state_path.parent() {
        std::fs::create_dir_all(dir)?;
        // The session file holds cookies. Its directory is this user only,
        // including one an older build left world-readable.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let input = Zeroizing::new(serde_json::to_string(&serde_json::json!({
        "module": pw.module,
        "browser": pw.browser,
        "url": plan.url,
        "domains": domains,
        "user": user,
        "pass": pass,
        "userSelector": plan.user_selector,
        "passSelector": plan.pass_selector,
        "submitSelector": plan.submit_selector,
        "statePath": state_path,
    }))?);
    // The script goes in on the command line, not as a file: a file in the
    // temp folder could be put there, or changed, before node reads it.
    let mut cmd = Command::new(&pw.node);
    cmd.arg("-e").arg(SCRIPT);
    cmd.current_dir("/");
    cmd.env_clear();
    cmd.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    if let Ok(home) = std::env::var("HOME") {
        cmd.env("HOME", home);
    }
    let ran = crate::secret_tools::run_with_input(cmd, input.as_bytes(), limit)?;
    let line = String::from_utf8_lossy(&ran.stdout);
    let last = line.lines().rev().find(|l| l.trim_start().starts_with('{')).unwrap_or("");
    serde_json::from_str(last).with_context(|| {
        let err = String::from_utf8_lossy(&ran.stderr);
        format!("the sign-in script did not finish: {}", err.lines().next().unwrap_or("no output"))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_fill_names_its_page_over_https() {
        let plan = FillPlan::from_args(&args(&["--url", "https://github.com/login", "--pass-selector", "#password"])).unwrap();
        assert_eq!(plan.host, "github.com");
        assert_eq!(plan.pass_selector.as_deref(), Some("#password"));
        assert!(FillPlan::from_args(&args(&["--url", "http://github.com/login"])).is_err());
        assert!(FillPlan::from_args(&args(&["--url", "https://{{PW}}.com"])).is_err());
        assert!(FillPlan::from_args(&args(&["--pass-selector", "#p"])).is_err());
        assert!(FillPlan::from_args(&args(&["--url", "https://a.com", "--eval", "x"])).is_err());
        assert!(FillPlan::from_args(&args(&["--url"])).is_err());
    }

    #[test]
    fn versions_sort_newest_first() {
        assert!(version_key(Path::new("v24.15.0")) > version_key(Path::new("v24.9.9")));
        assert!(version_key(Path::new("v22.23.2")) < version_key(Path::new("v24.0.0")));
    }

    /// A folder's hash covers every file, name and run bit in it, and one
    /// that another user could change, or that links out of itself, is
    /// refused.
    #[test]
    fn a_tool_folder_is_hashed_whole_and_must_be_the_users_own() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("crew-tools-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("playwright");
        std::fs::create_dir_all(root.join("lib")).unwrap();
        std::fs::write(root.join("index.js"), "module.exports = 1").unwrap();
        std::fs::write(root.join("lib/a.js"), "a").unwrap();
        let mode = |p: &Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        for p in [&dir, &root, &root.join("lib")] {
            mode(p, 0o755);
        }
        for p in [root.join("index.js"), root.join("lib/a.js")] {
            mode(&p, 0o644);
        }
        let first = hash_tree(&root).unwrap();
        assert_eq!(hash_tree(&root).unwrap(), first);

        std::fs::write(root.join("lib/a.js"), "b").unwrap();
        let edited = hash_tree(&root).unwrap();
        assert_ne!(edited, first, "a changed file kept the hash");
        mode(&root.join("lib/a.js"), 0o755);
        assert_ne!(hash_tree(&root).unwrap(), edited, "a file made to run kept the hash");
        mode(&root.join("lib/a.js"), 0o644);
        std::fs::rename(root.join("lib/a.js"), root.join("lib/b.js")).unwrap();
        assert_ne!(hash_tree(&root).unwrap(), edited, "a renamed file kept the hash");

        mode(&root.join("lib/b.js"), 0o664);
        assert!(hash_tree(&root).is_err(), "a file the group can write");
        mode(&root.join("lib/b.js"), 0o644);
        mode(&dir, 0o777);
        assert!(hash_tree(&root).is_err(), "a folder above anyone can write");
        mode(&dir, 0o755);

        std::os::unix::fs::symlink("index.js", root.join("lib/inside.js")).unwrap();
        assert!(hash_tree(&root).is_ok(), "a link inside its folder");
        std::os::unix::fs::symlink("/etc/hosts", root.join("lib/out.js")).unwrap();
        assert!(hash_tree(&root).is_err(), "a link out of its folder");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The tools the user let Crew use stay sealed: a list written over them
    /// by anyone else does not open, and nothing is pinned.
    #[test]
    fn pinned_tools_open_only_as_crew_sealed_them() {
        crate::paths::testing::with_home("fill-pin", || {
            assert!(pinned_tools().is_empty());
            let tools = vec![Tool {
                role: "node".into(),
                path: PathBuf::from("/opt/homebrew/bin/node"),
                hash: "ab".repeat(32),
            }];
            pin_tools(&tools).unwrap();
            assert_eq!(pinned_tools(), tools);
            let file = crate::paths::home_dir().join(PIN_FILE);
            assert!(!std::fs::read(&file).unwrap().windows(4).any(|w| w == b"node"), "kept in the clear");
            std::fs::write(&file, serde_json::to_vec(&tools).unwrap()).unwrap();
            assert!(pinned_tools().is_empty(), "a list in the clear was taken");
            assert!(unpinned(&tools, &pinned_tools()).len() == 1);
        });
    }

    /// A real headless sign-in against a local page. Needs Playwright:
    /// `CREW_PLAYWRIGHT=/path/to/node_modules/playwright-core`.
    #[test]
    fn a_headless_sign_in_is_judged_and_keeps_its_session() {
        if std::env::var("CREW_PLAYWRIGHT").is_err() {
            return;
        }
        let server = LoginServer::start();
        let pw = find_playwright().unwrap();
        let started = std::time::Instant::now();
        let tools = toolchain(&pw).unwrap();
        eprintln!("toolchain in {:?}: {tools:#?}", started.elapsed());
        assert_eq!(tools.iter().map(|t| t.role.as_str()).collect::<Vec<_>>(), ["node", "playwright", "browser"]);
        assert_eq!(toolchain(&pw).unwrap(), tools, "the same tools hashed differently");
        let dir = std::env::temp_dir().join(format!("crew-login-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let state = dir.join("session.json");
        let plan = FillPlan::from_args(&args(&["--url", &format!("http://127.0.0.1:{}/login", server.port)])).unwrap();
        let domains = vec!["127.0.0.1".to_string()];

        let bad = sign_in(&pw, &plan, &domains, Some("daeho"), "wrong-pass", &state, LOGIN_LIMIT).unwrap();
        assert_eq!(bad.result, "failed", "{bad:?}");
        assert_eq!(bad.reason.as_deref(), Some("wrong_credentials"));
        assert_eq!(bad.reason_text.as_deref(), Some("Incorrect username or password."));
        assert!(!state.exists());

        let good = sign_in(&pw, &plan, &domains, Some("daeho"), "right-pass-123", &state, LOGIN_LIMIT).unwrap();
        assert_eq!(good.result, "ok", "{good:?}");
        assert!(good.final_url.unwrap().ends_with("/home"));
        let saved = std::fs::read_to_string(&state).unwrap();
        assert!(saved.contains("crew_session"));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&state).unwrap().permissions().mode() & 0o777, 0o600);

        // Not one of the allowed sites: nothing is typed.
        let elsewhere = sign_in(&pw, &plan, &["example.com".to_string()], Some("daeho"), "right-pass-123", &dir.join("x.json"), LOGIN_LIMIT).unwrap();
        assert_eq!((elsewhere.result.as_str(), elsewhere.reason.as_deref()), ("failed", Some("site_error")));
        assert_eq!(server.posts(), 2, "the sign-in to a site not allowed was posted");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A small sign-in site: a form, a wrong-password page, and a home page
    /// behind a cookie.
    pub(crate) struct LoginServer {
        pub(crate) port: u16,
        posts: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl LoginServer {
        pub(crate) fn start() -> LoginServer {
            use std::io::{Read, Write};
            use std::sync::atomic::{AtomicUsize, Ordering};
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let posts = std::sync::Arc::new(AtomicUsize::new(0));
            let counted = posts.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let counted = counted.clone();
                    std::thread::spawn(move || {
                        let mut s = stream;
                        let mut buf = vec![0u8; 16384];
                        let n = s.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]).to_string();
                        let line = req.lines().next().unwrap_or("");
                        let form = "<html><body><form method=post action=/session>\
                            <input name=login autocomplete=username><input name=password type=password>\
                            <button type=submit>Sign in</button></form>";
                        let (status, headers, body) = if line.starts_with("POST /session") {
                            counted.fetch_add(1, Ordering::SeqCst);
                            if req.contains("login=daeho") && req.contains("password=right-pass-123") {
                                ("302 Found", "Location: /home\r\nSet-Cookie: crew_session=abc123; Path=/\r\n".to_string(), String::new())
                            } else {
                                ("200 OK", String::new(), format!("{form}<div role=alert>Incorrect username or password.</div></body></html>"))
                            }
                        } else if line.starts_with("GET /home") {
                            ("200 OK", String::new(), "<html><body><h1>Welcome</h1></body></html>".to_string())
                        } else if line.starts_with("GET /login") {
                            ("200 OK", String::new(), format!("{form}</body></html>"))
                        } else {
                            ("404 Not Found", String::new(), String::new())
                        };
                        let _ = write!(
                            s,
                            "HTTP/1.1 {status}\r\n{headers}Content-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                    });
                }
            });
            LoginServer { port, posts }
        }

        fn posts(&self) -> usize {
            self.posts.load(std::sync::atomic::Ordering::SeqCst)
        }
    }
}
