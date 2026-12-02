//! `crew secret fill`: Crew signs in to a site for a bot in a headless
//! browser, and keeps the signed-in session for it (docs/design/secrets.md,
//! stage 2b). The bot never holds the id's password: Crew's own script types
//! it, and the bot gets the result and the session file.
//!
//! Playwright is the one already on this Mac, found where the user installed
//! it globally (or `CREW_PLAYWRIGHT`), never in a bot's folder: a bot could
//! put a `playwright` there that keeps what it is given.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{bail, Context};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// A sign-in gets this long, page loads and all.
pub const LOGIN_LIMIT: Duration = Duration::from_secs(90);

/// Where Playwright is: the node to run, and the module to load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playwright {
    pub node: PathBuf,
    pub module: PathBuf,
    /// A browser from Playwright's cache, for when the module's own build of
    /// Chromium is not installed.
    pub fallback_browser: Option<PathBuf>,
}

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

/// The newest browser in Playwright's cache that runs headless.
fn cached_browser() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    let cache = Path::new(&home).join("Library/Caches/ms-playwright");
    let mut shells: Vec<PathBuf> = std::fs::read_dir(&cache)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("chromium_headless_shell-")))
        .collect();
    shells.sort_by_key(|p| {
        std::cmp::Reverse(
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.rsplit('-').next())
                .and_then(|r| r.parse::<u32>().ok())
                .unwrap_or(0),
        )
    });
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
    if let Ok(module) = std::env::var("CREW_PLAYWRIGHT") {
        let module = PathBuf::from(module);
        let node = prefixes.iter().find_map(|p| node_of(p)).context("no node found for CREW_PLAYWRIGHT")?;
        return Ok(Playwright {
            node,
            module,
            fallback_browser: cached_browser(),
        });
    }
    for prefix in &prefixes {
        let Some(node) = node_of(prefix) else { continue };
        for name in ["playwright", "playwright-core"] {
            let module = prefix.join("lib/node_modules").join(name);
            if module.join("package.json").is_file() {
                return Ok(Playwright {
                    node,
                    module,
                    fallback_browser: cached_browser(),
                });
            }
        }
    }
    bail!(
        "Playwright is not installed where Crew looks. Ask the user to run: npm install -g playwright && npx playwright install chromium"
    )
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
  try { return await pw.chromium.launch({ headless: true }); }
  catch (e) {
    if (!input.fallbackBrowser) throw e;
    return await pw.chromium.launch({ headless: true, executablePath: input.fallbackBrowser });
  }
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
    }
    // A file of its own per run (it holds no value): two sign-ins at once
    // must not share one.
    static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let script = std::env::temp_dir().join(format!("crew-secret-login-{}-{n}.js", std::process::id()));
    std::fs::write(&script, SCRIPT)?;
    let input = Zeroizing::new(serde_json::to_string(&serde_json::json!({
        "module": pw.module,
        "fallbackBrowser": pw.fallback_browser,
        "url": plan.url,
        "domains": domains,
        "user": user,
        "pass": pass,
        "userSelector": plan.user_selector,
        "passSelector": plan.pass_selector,
        "submitSelector": plan.submit_selector,
        "statePath": state_path,
    }))?);
    let mut cmd = Command::new(&pw.node);
    cmd.arg(&script);
    cmd.env_clear();
    cmd.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    if let Ok(home) = std::env::var("HOME") {
        cmd.env("HOME", home);
    }
    let ran = crate::secret_tools::run_with_input(cmd, input.as_bytes(), limit);
    let _ = std::fs::remove_file(&script);
    let ran = ran?;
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

    /// A real headless sign-in against a local page. Needs Playwright:
    /// `CREW_PLAYWRIGHT=/path/to/node_modules/playwright-core`.
    #[test]
    fn a_headless_sign_in_is_judged_and_keeps_its_session() {
        if std::env::var("CREW_PLAYWRIGHT").is_err() {
            return;
        }
        let server = LoginServer::start();
        let pw = find_playwright().unwrap();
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
