//! Crew's own helpers that use a secret for a bot (docs/design/secrets.md,
//! stage 2): `crew secret curl` and `crew secret git`. The bot writes the
//! command with `{{NAME}}` where a value goes. Crew checks it, puts the
//! values in only as the command runs (curl reads its options from stdin,
//! git gets its credential on a pipe), and hands back what came out, masked.
//! A value never sits in an argument list, an environment, or a file.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, Context};
use zeroize::Zeroizing;

/// How long a helper may run before it is stopped.
pub const RUN_LIMIT: Duration = Duration::from_secs(10 * 60);

/// A piece of a bot's template: text as written, or a secret's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Text(String),
    Name(String),
}

/// `Bearer {{API_KEY}}` → text and names. A `{{` that does not close on a
/// name is refused rather than sent as it is.
pub fn parse_template(text: &str) -> anyhow::Result<Vec<Part>> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        if start > 0 {
            out.push(Part::Text(rest[..start].to_string()));
        }
        let after = &rest[start + 2..];
        let end = after
            .find("}}")
            .with_context(|| format!("unclosed {{{{ in {text:?}"))?;
        let name = after[..end].trim();
        crate::secrets::check_name(name)?;
        out.push(Part::Name(name.to_string()));
        rest = &after[end + 2..];
    }
    if !rest.is_empty() {
        out.push(Part::Text(rest.to_string()));
    }
    Ok(out)
}

/// The names a template uses.
pub fn names_in(parts: &[Part]) -> Vec<String> {
    let mut out = Vec::new();
    for p in parts {
        if let Part::Name(n) = p {
            if !out.contains(n) {
                out.push(n.clone());
            }
        }
    }
    out
}

/// The template with values put in.
fn fill(parts: &[Part], value_of: &dyn Fn(&str) -> anyhow::Result<Zeroizing<String>>) -> anyhow::Result<Zeroizing<String>> {
    let mut out = Zeroizing::new(String::new());
    for p in parts {
        match p {
            Part::Text(t) => out.push_str(t),
            Part::Name(n) => out.push_str(&value_of(n)?),
        }
    }
    Ok(out)
}

/// The host of an `http(s)` URL template. The host itself must be written
/// out: a secret there would decide where the others go.
pub fn url_host(url: &str) -> anyhow::Result<(String, bool)> {
    let lower = url.trim().to_ascii_lowercase();
    let (secure, rest) = if let Some(r) = lower.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = lower.strip_prefix("http://") {
        (false, r)
    } else {
        bail!("{url:?} is not an http(s) URL");
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains("{{") {
        bail!("a secret cannot be the host of {url:?}");
    }
    if authority.contains('@') {
        bail!("give the login with -u, not in the URL");
    }
    let host = crate::secrets::clean_domain(authority)?;
    Ok((host, secure))
}

fn is_local(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1")
}

/// One option of a checked curl command, as it goes into curl's config.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CurlOpt {
    Flag(&'static str),
    Value(&'static str, Vec<Part>),
}

/// A curl command a bot may run with secrets: one URL, and only options
/// that cannot write what was sent to a file or send it somewhere else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurlPlan {
    url: Vec<Part>,
    pub host: String,
    pub method: String,
    opts: Vec<CurlOpt>,
}

/// Options that take a value, and what curl's config calls them.
const CURL_VALUES: &[(&str, &str, &str)] = &[
    ("-X", "--request", "request"),
    ("-H", "--header", "header"),
    ("-d", "--data", "data"),
    ("", "--data-raw", "data-raw"),
    ("", "--data-binary", "data-binary"),
    ("", "--data-urlencode", "data-urlencode"),
    ("", "--json", "json"),
    ("-u", "--user", "user"),
    ("-A", "--user-agent", "user-agent"),
    ("", "--max-time", "max-time"),
    ("", "--connect-timeout", "connect-timeout"),
    ("", "--url", "url"),
];

/// Flags, short letter and long name.
const CURL_FLAGS: &[(char, &str, &str)] = &[
    ('s', "--silent", "silent"),
    ('S', "--show-error", "show-error"),
    ('f', "--fail", "fail"),
    ('i', "--include", "include"),
    ('I', "--head", "head"),
    ('G', "--get", "get"),
    ('\0', "--fail-with-body", "fail-with-body"),
    ('\0', "--compressed", "compressed"),
];

impl CurlPlan {
    /// The bot's arguments, checked. Anything not listed is refused: `-o`,
    /// `-v`, `--trace`, `-K`, `-L`, `-k`, a file for data, and the rest.
    pub fn from_args(args: &[String]) -> anyhow::Result<CurlPlan> {
        let mut url: Option<Vec<Part>> = None;
        let mut opts = Vec::new();
        let mut method: Option<String> = None;
        let mut has_data = false;
        let mut i = 0;
        while i < args.len() {
            let arg = &args[i];
            i += 1;
            if let Some(&(_, _, conf)) = CURL_VALUES.iter().find(|(s, l, _)| (!s.is_empty() && arg == s) || arg == l) {
                let value = args.get(i).with_context(|| format!("{arg} needs a value"))?;
                i += 1;
                let value = value.as_str();
                if conf == "header" && value.starts_with('@') {
                    bail!("{arg} reads a file; give the header itself");
                }
                if conf.starts_with("data") || conf == "json" {
                    // `--data-urlencode name@file` reads a file. `name=content`
                    // does not, even when the content itself contains `@`.
                    let file = value.starts_with('@')
                        || (conf == "data-urlencode" && value.contains('@') && !value.contains('='));
                    if file {
                        bail!("{arg} reads a file; give the data itself");
                    }
                    // `name@file` reads a file too.
                    if conf == "data-urlencode" && value.split('=').next().is_some_and(|n| n.contains('@')) {
                        bail!("{arg} reads a file; give the data itself");
                    }
                    has_data = true;
                }
                if conf == "header" && value.trim_start().starts_with('@') {
                    bail!("{arg} reads a file; give the header itself");
                }
                // A secret goes in a header or as the login. In the body or
                // the URL, a site that shows what it was sent (a gist, an
                // issue, a search) would show the value to the bot.
                if !matches!(conf, "header" | "user") && value.contains("{{") {
                    bail!("a secret goes in -H or -u only, not in {arg}");
                }
                if conf == "request" {
                    if value.contains("{{") {
                        bail!("a secret cannot be the method");
                    }
                    method = Some(value.to_ascii_uppercase());
                }
                if matches!(conf, "max-time" | "connect-timeout") && value.parse::<f64>().is_err() {
                    bail!("{arg} needs a number of seconds");
                }
                if conf == "url" {
                    if url.is_some() {
                        bail!("one URL per command");
                    }
                    url = Some(parse_template(value)?);
                    continue;
                }
                opts.push(CurlOpt::Value(conf, parse_template(value)?));
                continue;
            }
            if let Some(&(_, _, conf)) = CURL_FLAGS.iter().find(|(_, l, _)| arg == l) {
                opts.push(CurlOpt::Flag(conf));
                continue;
            }
            if let Some(letters) = arg.strip_prefix('-').filter(|l| !l.is_empty() && !l.starts_with('-')) {
                for c in letters.chars() {
                    let Some(&(_, _, conf)) = CURL_FLAGS.iter().find(|(s, _, _)| *s == c) else {
                        bail!("curl option -{c} is not one Crew runs with secrets");
                    };
                    opts.push(CurlOpt::Flag(conf));
                }
                continue;
            }
            if arg.starts_with('-') {
                bail!("curl option {arg} is not one Crew runs with secrets");
            }
            if url.is_some() {
                bail!("one URL per command");
            }
            url = Some(parse_template(arg)?);
        }
        let url = url.context("give the URL")?;
        if url.iter().any(|p| matches!(p, Part::Name(_))) {
            bail!("a secret goes in -H or -u only, not in the URL");
        }
        let written: String = url
            .iter()
            .map(|p| match p {
                Part::Text(t) => t.clone(),
                Part::Name(n) => format!("{{{{{n}}}}}"),
            })
            .collect();
        let (host, secure) = url_host(&written)?;
        if !secure && !is_local(&host) {
            bail!("secrets go over https only, not to {host}");
        }
        let get = opts.contains(&CurlOpt::Flag("get"));
        let head = opts.contains(&CurlOpt::Flag("head"));
        let method = method.unwrap_or_else(|| {
            if head {
                "HEAD".into()
            } else if has_data && !get {
                "POST".into()
            } else {
                "GET".into()
            }
        });
        Ok(CurlPlan { url, host, method, opts })
    }

    pub fn names(&self) -> Vec<String> {
        let mut parts = self.url.clone();
        for o in &self.opts {
            if let CurlOpt::Value(_, p) = o {
                parts.extend(p.iter().cloned());
            }
        }
        names_in(&parts)
    }

    /// curl's config, values in, for `curl -q -K -`.
    fn config(&self, value_of: &dyn Fn(&str) -> anyhow::Result<Zeroizing<String>>) -> anyhow::Result<Zeroizing<String>> {
        let mut out = Zeroizing::new(String::new());
        for o in &self.opts {
            match o {
                CurlOpt::Flag(f) => {
                    out.push_str(f);
                    out.push('\n');
                }
                CurlOpt::Value(name, parts) => {
                    out.push_str(name);
                    out.push_str(" = ");
                    out.push_str(&quote(&fill(parts, value_of)?));
                    out.push('\n');
                }
            }
        }
        out.push_str("url = ");
        out.push_str(&quote(&fill(&self.url, value_of)?));
        out.push('\n');
        Ok(out)
    }
}

/// A value in curl's config: in double quotes, with `\`, `"`, and line
/// breaks escaped, so a value cannot add an option of its own.
fn quote(value: &str) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::from("\""));
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What came back from a helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Run `cmd`, give it `input` on stdin (and `fd3` as file 3), and wait at
/// most `limit`. Nothing it was given is left behind.
fn run(mut cmd: Command, input: Option<&[u8]>, fd3: Option<&[u8]>, limit: Duration) -> anyhow::Result<Ran> {
    // What the helper is given goes into pipes made in the child, after the
    // fork: a pipe made here would be open, for a moment, to any other
    // process the daemon starts meanwhile (no `pipe2` on macOS). A pipe holds
    // this much before a write waits, and nothing reads until exec.
    const IN_CHILD: usize = 8 * 1024;
    let small_input = input.filter(|i| i.len() <= IN_CHILD);
    if fd3.is_some_and(|f| f.len() > IN_CHILD) {
        bail!("the credential is too long");
    }
    let mut feed: Vec<(i32, Zeroizing<Vec<u8>>)> = Vec::new();
    if let Some(i) = small_input {
        feed.push((0, Zeroizing::new(i.to_vec())));
    }
    if let Some(f) = fd3 {
        feed.push((3, Zeroizing::new(f.to_vec())));
    }
    cmd.stdin(if input.is_some() && small_input.is_none() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let feeder = crate::sys::proc::feed_files(&mut cmd, feed).context("give the helper its files")?;
    let spawned = cmd.spawn();
    let mut child = spawned.context("start the helper")?;
    feeder.after_spawn(&mut child).context("give the helper its files")?;
    if let (Some(input), Some(mut stdin)) = (input.filter(|_| small_input.is_none()), child.stdin.take()) {
        let _ = stdin.write_all(input);
    }
    let mut stdout = child.stdout.take().context("stdout")?;
    let mut stderr = child.stderr.take().context("stderr")?;
    let out_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            #[cfg(test)]
            {
                std::thread::sleep(Duration::from_millis(500));
                let o = if out_reader.is_finished() { out_reader.join().unwrap_or_default() } else { b"(open)".to_vec() };
                let e = if err_reader.is_finished() { err_reader.join().unwrap_or_default() } else { b"(open)".to_vec() };
                eprintln!("[debug] out={:?} err={:?}", String::from_utf8_lossy(&o), String::from_utf8_lossy(&e));
            }
            bail!("stopped after {} s", limit.as_secs());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Ok(Ran {
        code: status.code().unwrap_or(-1),
        stdout: out_reader.join().unwrap_or_default(),
        stderr: err_reader.join().unwrap_or_default(),
    })
}

/// What names "no file" to the tools below.
#[cfg(unix)]
const NULL_FILE: &str = "/dev/null";
#[cfg(windows)]
const NULL_FILE: &str = "NUL";

/// The system's curl, by a fixed place: not through a `PATH` a bot could have
/// put its own in front of.
#[cfg(unix)]
fn curl_program() -> std::path::PathBuf {
    "/usr/bin/curl".into()
}

/// Windows 10 and 11 ship `curl.exe` in System32.
#[cfg(windows)]
fn curl_program() -> std::path::PathBuf {
    system_dir().join("curl.exe")
}

#[cfg(unix)]
fn git_program() -> std::path::PathBuf {
    "/usr/bin/git".into()
}

/// Git for Windows, where its installer puts it for every user. Not the
/// per-user place (`%LOCALAPPDATA%\Programs\Git`), which a bot can write to,
/// and not through `PATH`.
#[cfg(windows)]
fn git_program() -> std::path::PathBuf {
    git_root().join("cmd").join("git.exe")
}

#[cfg(windows)]
fn git_root() -> std::path::PathBuf {
    use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86};
    let homes: Vec<_> =
        [&FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86].into_iter().filter_map(known_folder).map(|d| d.join("Git")).collect();
    homes
        .iter()
        .find(|root| root.join("cmd").join("git.exe").is_file())
        .or(homes.first())
        .cloned()
        .unwrap_or_else(|| r"C:\Program Files\Git".into())
}

/// A folder the system names, not what this process's environment says: any
/// process of this user can change the user's environment for the next login
/// (`caller_windows` does the same for the Windows folder).
#[cfg(windows)]
fn known_folder(id: &windows_sys::core::GUID) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;
    let mut raw: *mut u16 = std::ptr::null_mut();
    // SAFETY: on success `raw` is a nul-ended string the call allocated, read
    // once and freed.
    unsafe {
        if SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut raw) != 0 || raw.is_null() {
            return None;
        }
        let mut len = 0;
        while *raw.add(len) != 0 {
            len += 1;
        }
        let path = std::ffi::OsString::from_wide(std::slice::from_raw_parts(raw, len));
        CoTaskMemFree(raw as _);
        Some(path.into())
    }
}

/// `C:\Windows\System32`, from the system.
#[cfg(windows)]
fn system_dir() -> std::path::PathBuf {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = vec![0u16; 260];
    // SAFETY: the length is the room in `buf`; the call returns what it wrote.
    let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n > 0 && n < buf.len() {
        std::path::PathBuf::from(String::from_utf16_lossy(&buf[..n]))
    } else {
        r"C:\Windows\System32".into()
    }
}

/// The shell git runs a `!` helper through, for a test that runs one itself.
#[cfg(all(test, unix))]
fn sh_program() -> std::path::PathBuf {
    "/bin/sh".into()
}

#[cfg(all(test, windows))]
fn sh_program() -> std::path::PathBuf {
    git_root().join("usr").join("bin").join("sh.exe")
}

/// A clean environment: what the helper needs, nothing a bot set.
#[cfg(unix)]
fn clean_env(cmd: &mut Command) {
    cmd.env_clear();
    cmd.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    if let Ok(home) = std::env::var("HOME") {
        cmd.env("HOME", home);
    }
    cmd.env("LANG", "en_US.UTF-8");
}

/// The same, with what Windows programs fail without (`SystemRoot` for the
/// network and PowerShell, a temp folder) and a `PATH` of only Git's own
/// folders and System32, which the helper's shell is in. PowerShell is called
/// by its full path (`READ_CREDENTIAL`), so nothing in `PATH` can stand in
/// for it.
#[cfg(windows)]
fn clean_env(cmd: &mut Command) {
    cmd.env_clear();
    let root = git_root();
    let path = std::env::join_paths([root.join("cmd"), root.join("usr").join("bin"), system_dir()]);
    if let Ok(path) = path {
        cmd.env("PATH", path);
    }
    // `SystemRoot` from the system, the rest as the daemon has them.
    if let Some(root) = system_dir().parent() {
        cmd.env("SystemRoot", root).env("windir", root);
    }
    for var in ["SystemDrive", "TEMP", "TMP", "USERPROFILE", "ProgramData", "COMSPEC"] {
        if let Some(value) = std::env::var_os(var) {
            cmd.env(var, value);
        }
    }
    cmd.env("LANG", "en_US.UTF-8");
}

/// Run `cmd` with `input` on stdin, for Crew's other helpers.
pub fn run_with_input(cmd: Command, input: &[u8], limit: Duration) -> anyhow::Result<Ran> {
    run(cmd, Some(input), None, limit)
}

pub fn run_curl(plan: &CurlPlan, value_of: &dyn Fn(&str) -> anyhow::Result<Zeroizing<String>>, limit: Duration) -> anyhow::Result<Ran> {
    let config = plan.config(value_of)?;
    let mut cmd = Command::new(curl_program());
    // `-q` first: no ~/.curlrc. Everything else comes on stdin.
    cmd.args(["-q", "-K", "-"]);
    clean_env(&mut cmd);
    run(cmd, Some(config.as_bytes()), None, limit)
}

/// A git command a bot may run with a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitPlan {
    pub args: Vec<String>,
    pub sub: String,
}

const GIT_SUBS: &[&str] = &["clone", "fetch", "pull", "push", "ls-remote"];

/// The options each command may take, by name (`--depth=1` is `--depth`).
/// Anything else is refused: git takes shortened long options (`--upl` for
/// `--upload-pack`) and values stuck to short ones (`-c…`, `-u…`), so only
/// a list of what is allowed holds.
fn git_options(sub: &str) -> Vec<&'static str> {
    const COMMON: &[&str] = &["-q", "--quiet", "-v", "--verbose", "--progress", "--no-progress"];
    let list: &[&str] = match sub {
        "push" => &[
            "-f", "--force", "--force-with-lease", "--force-if-includes", "--tags", "--follow-tags", "--no-follow-tags",
            "-d", "--delete", "-n", "--dry-run", "--set-upstream", "--atomic", "--no-verify", "--porcelain",
            "--prune", "--all", "--branches",
        ],
        "fetch" => &[
            "--all", "-p", "--prune", "--prune-tags", "-t", "--tags", "-n", "--no-tags", "--depth", "--deepen",
            "--shallow-since", "--unshallow", "--dry-run", "-f", "--force", "--no-recurse-submodules",
        ],
        "pull" => &[
            "-r", "--rebase", "--no-rebase", "--ff", "--no-ff", "--ff-only", "--tags", "--no-tags", "-p",
            "--prune", "--depth", "--unshallow", "--no-edit", "--autostash", "--no-autostash", "--no-recurse-submodules",
        ],
        "clone" => &[
            "--depth", "-b", "--branch", "--single-branch", "--no-single-branch", "--bare", "-n", "--no-checkout",
            "--filter", "-o", "--origin", "--shallow-since", "--no-tags",
        ],
        "ls-remote" => &["-h", "--heads", "--branches", "-t", "--tags", "--refs", "--exit-code", "--symref", "--get-url"],
        _ => &[],
    };
    list.iter().chain(COMMON).copied().collect()
}

/// Options above whose value may come as the next argument.
const GIT_VALUE_OPTIONS: &[&str] = &["--depth", "--deepen", "--shallow-since", "-b", "--branch", "--filter", "-o", "--origin"];

impl GitPlan {
    /// Only the commands that talk to a remote, with options from a list:
    /// none that runs another program or changes git's settings.
    pub fn from_args(args: &[String]) -> anyhow::Result<GitPlan> {
        let sub = args.first().context("give the git command, like push origin main")?;
        if !GIT_SUBS.contains(&sub.as_str()) {
            bail!("crew secret git runs {}; not {sub}", GIT_SUBS.join(", "));
        }
        // `-u` is --set-upstream only for push; for clone it names a program.
        let mut allowed = git_options(sub);
        if sub == "push" {
            allowed.push("-u");
        }
        let mut rest = args[1..].iter();
        let mut after_dashes = false;
        while let Some(a) = rest.next() {
            if a.contains("{{") || a.contains("::") {
                bail!("git argument {a:?} is not one Crew runs with secrets");
            }
            if after_dashes || !a.starts_with('-') {
                continue;
            }
            if a == "--" {
                after_dashes = true;
                continue;
            }
            let name = a.split_once('=').map(|(n, _)| n).unwrap_or(a);
            if !allowed.contains(&name) {
                bail!("git option {a:?} is not one Crew runs with secrets");
            }
            if !a.contains('=') && GIT_VALUE_OPTIONS.contains(&name) {
                let value = rest.next().with_context(|| format!("{a} needs a value"))?;
                if value.contains("{{") {
                    bail!("a secret cannot be the value of {a}");
                }
            }
        }
        Ok(GitPlan {
            args: args.to_vec(),
            sub: sub.clone(),
        })
    }

    /// The repository the command names: the first argument that is not an
    /// option or an option's value.
    fn repository(&self) -> Option<&str> {
        let mut rest = self.args.iter().skip(1);
        let mut after_dashes = false;
        while let Some(a) = rest.next() {
            if after_dashes || !a.starts_with('-') {
                return Some(a);
            }
            if a == "--" {
                after_dashes = true;
            } else if GIT_VALUE_OPTIONS.contains(&a.as_str()) {
                rest.next();
            }
        }
        None
    }

    /// The host the command talks to, run in `cwd`: from the URL it names,
    /// or the URL git would use for the remote it names or leaves out.
    pub fn remote_host(&self, cwd: &std::path::Path) -> anyhow::Result<String> {
        refuse_unsafe_repo(cwd)?;
        let repository = self.repository();
        let url = match repository {
            Some(r) if r.contains("://") => r.to_string(),
            _ if self.sub == "clone" => repository.context("clone which repository?")?.to_string(),
            _ if self.sub == "push" => {
                let remote = match repository {
                    Some(r) => r.to_string(),
                    None => push_remote(cwd),
                };
                git_line(cwd, &["remote", "get-url", "--push", &remote])
                    .with_context(|| format!("no remote {remote} here"))?
            }
            _ => {
                let mut args = vec!["ls-remote", "--get-url"];
                args.extend(repository);
                git_line(cwd, &args).context("this folder has no remote")?
            }
        };
        let rest = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .with_context(|| format!("Crew runs git with a secret over https only, not to {url:?}"))?;
        crate::secrets::clean_domain(rest)
    }
}

/// One line git prints in `cwd` without talking to anyone.
fn git_line(cwd: &std::path::Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(git_program());
    cmd.args(args).current_dir(cwd);
    clean_env(&mut cmd);
    cmd.env("GIT_CONFIG_GLOBAL", NULL_FILE).env("GIT_CONFIG_NOSYSTEM", "1");
    let out = cmd.output().ok().filter(|o| o.status.success())?;
    let line = String::from_utf8_lossy(&out.stdout).lines().next()?.trim().to_string();
    (!line.is_empty()).then_some(line)
}

/// The remote a bare `git push` goes to: the branch's own, else `origin`.
fn push_remote(cwd: &std::path::Path) -> String {
    git_line(cwd, &["symbolic-ref", "--short", "-q", "HEAD"])
        .and_then(|branch| {
            ["pushRemote", "remote"]
                .iter()
                .find_map(|key| git_line(cwd, &["config", "--get", &format!("branch.{branch}.{key}")]))
        })
        .unwrap_or_else(|| "origin".into())
}

/// The settings a repository may hold for Crew's git to run in it: ones that
/// start no program and send nothing elsewhere. Section and key are as `git
/// config --list` writes them (lower case); `*` is a remote's or branch's
/// name. Anything else (a filter, fsmonitor, an include, a URL's proxy, a
/// remote's upload-pack) and Crew does not run git there: a program git
/// started would inherit the credential.
const GIT_SAFE_KEYS: &[&str] = &[
    "core.repositoryformatversion", "core.filemode", "core.bare", "core.logallrefupdates", "core.ignorecase",
    "core.precomposeunicode", "core.symlinks", "core.autocrlf", "core.eol", "core.safecrlf", "core.quotepath",
    "core.sparsecheckout", "core.sparsecheckoutcone", "core.untrackedcache", "core.commitgraph",
    "core.multipackindex", "core.splitindex", "core.abbrev", "core.worktree",
    "remote.*.url", "remote.*.pushurl", "remote.*.fetch", "remote.*.push", "remote.*.tagopt", "remote.*.prune",
    "remote.*.mirror", "remote.*.promisor", "remote.*.partialclonefilter",
    "branch.*.remote", "branch.*.merge", "branch.*.rebase", "branch.*.pushremote", "branch.*.description",
    "branch.*.vscode-merge-base",
    "user.name", "user.email", "pull.rebase", "pull.ff", "push.default", "push.autosetupremote",
    "push.followtags", "fetch.prune", "fetch.prunetags", "init.defaultbranch", "rebase.autostash", "merge.ff",
    "extensions.worktreeconfig", "extensions.objectformat", "extensions.refstorage", "extensions.partialclone",
    "extensions.preciousobjects", "gc.auto", "gc.autodetach", "index.version", "index.skiphash",
    "lfs.repositoryformatversion", "submodule.*.url", "submodule.*.active", "maintenance.auto",
    "maintenance.strategy",
];
const GIT_SAFE_SECTIONS: &[&str] = &["color.", "advice.", "i18n.", "gui.", "status.", "log.", "column."];

fn git_key_safe(key: &str) -> bool {
    if GIT_SAFE_SECTIONS.iter().any(|s| key.starts_with(s)) {
        return true;
    }
    GIT_SAFE_KEYS.iter().any(|pattern| match pattern.split_once(".*.") {
        Some((section, name)) => key
            .strip_prefix(section)
            .and_then(|k| k.strip_prefix('.'))
            .and_then(|k| k.rsplit_once('.'))
            .is_some_and(|(_, n)| n == name),
        None => key == *pattern,
    })
}

/// What a repository's own settings hold that is not safe for Crew's git,
/// read as git will read them (its includes too). Global and system
/// settings are not read at all.
fn unsafe_repo_keys(cwd: &std::path::Path) -> anyhow::Result<Vec<String>> {
    let mut cmd = Command::new(git_program());
    cmd.args(["config", "--list", "--show-scope", "--name-only"]).current_dir(cwd);
    clean_env(&mut cmd);
    cmd.env("GIT_CONFIG_GLOBAL", NULL_FILE).env("GIT_CONFIG_NOSYSTEM", "1");
    let out = cmd.output().context("read the repository's git settings")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("git could not read this repository's settings: {}", err.trim());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut bad = Vec::new();
    for line in text.lines() {
        let Some((scope, key)) = line.split_once('\t') else { continue };
        if scope == "command" {
            continue;
        }
        if !git_key_safe(key) && !bad.iter().any(|b| b == key) {
            bad.push(key.to_string());
        }
    }
    Ok(bad)
}

fn refuse_unsafe_repo(cwd: &std::path::Path) -> anyhow::Result<()> {
    let bad = unsafe_repo_keys(cwd)?;
    if !bad.is_empty() {
        bail!(
            "this repository sets {} for git; Crew runs git with a secret only where git starts no other program. Remove them, or run in a clean clone",
            bad.join(", ")
        );
    }
    Ok(())
}

/// The user's name and email from their own git settings, for a merge
/// commit `pull` may make: the rest of those settings is not read.
fn git_identity() -> Vec<String> {
    let mut out = Vec::new();
    for key in ["user.name", "user.email"] {
        let mut cmd = Command::new(git_program());
        cmd.args(["config", "--global", "--get", key]);
        clean_env(&mut cmd);
        if let Ok(o) = cmd.output() {
            let v = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if !v.is_empty() && !v.contains(['\n', '\r']) {
                out.push(format!("{key}={v}"));
            }
        }
    }
    out
}

/// How the helper reads file 3, as shell: it is an open file on Unix.
#[cfg(unix)]
fn read_credential() -> String {
    "cat <&3".into()
}

/// On Windows file 3 is a pipe found by the name in `CREW_FEED_3` (see
/// `sys::feed`; `\\.\pipe\` is the nine characters cut off). PowerShell, by
/// its full path, is a child of the shell, which is a child of git, so the
/// pipe's check that the reader comes from git passes. The script is
/// single-quoted for the shell, so `$` is PowerShell's, and it calls .NET
/// only: no cmdlet a module in the user's folder could stand in for.
#[cfg(windows)]
fn read_credential() -> String {
    let powershell = system_dir().join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    format!(
        "'{}' -NoProfile -NonInteractive -Command '$c = [IO.Pipes.NamedPipeClientStream]::new(\".\", $env:CREW_FEED_3.Substring(9), [IO.Pipes.PipeDirection]::In); $c.Connect(10000); $o = [Console]::OpenStandardOutput(); $c.CopyTo($o); $o.Flush()'",
        powershell.to_string_lossy().replace('\\', "/")
    )
}

/// The credential helper git runs: it answers `get` only for one of
/// `domains` (git sends the host with its port, which is dropped), from
/// file 3, and nothing else. Domains are checked names
/// (`[a-z0-9.-]`), so they are safe in a shell pattern.
pub fn git_helper(domains: &[String]) -> String {
    let read = read_credential();
    let pattern = domains
        .iter()
        .flat_map(|d| [d.clone(), format!("*.{d}")])
        .collect::<Vec<_>>()
        .join("|");
    format!(
        "!f() {{ h=; while IFS= read -r l; do case \"$l\" in host=*) h=${{l#host=}};; esac; done; \
         h=${{h%%:*}}; [ \"$1\" = get ] || exit 0; case \"$h\" in {pattern}) {read};; esac; }}; f"
    )
}

pub fn run_git(
    plan: &GitPlan,
    cwd: &std::path::Path,
    domains: &[String],
    user: &str,
    pass: &str,
    limit: Duration,
) -> anyhow::Result<Ran> {
    if domains.is_empty() {
        bail!("the secret has no allowed site");
    }
    // A program git starts would inherit the credential on file 3. The
    // repository may set none (checked here, its includes too), the user's
    // and the system's settings are not read, and command-line settings
    // turn off the rest.
    refuse_unsafe_repo(cwd)?;
    // https only; http just for a secret kept for this Mac itself.
    let local_only = domains.iter().all(|d| matches!(d.as_str(), "localhost" | "127.0.0.1"));
    let mut cmd = Command::new(git_program());
    let mut settings = vec![
        "credential.helper=".to_string(),
        format!("credential.helper={}", git_helper(domains)),
        "credential.useHttpPath=false".into(),
        format!("core.hooksPath={NULL_FILE}"),
        "core.askPass=".into(),
        "core.sshCommand=".into(),
        "core.fsmonitor=false".into(),
        "http.sslVerify=true".into(),
        "http.proxy=".into(),
        "http.sslCAInfo=".into(),
        "protocol.allow=never".into(),
        "protocol.https.allow=always".into(),
        "fetch.recurseSubmodules=false".into(),
        "submodule.recurse=false".into(),
    ];
    // Git for Windows checks certificates against a bundle its system config
    // names, and that file is not read here (and `http.sslCAInfo` is emptied
    // above): it uses the Windows certificate store instead.
    #[cfg(windows)]
    settings.push("http.sslBackend=schannel".into());
    if local_only {
        settings.push("protocol.http.allow=always".into());
    }
    settings.extend(git_identity());
    for c in settings {
        cmd.arg("-c").arg(c);
    }
    cmd.args(&plan.args).current_dir(cwd);
    clean_env(&mut cmd);
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", NULL_FILE);
    let credential = Zeroizing::new(format!("username={user}\npassword={pass}\n"));
    run(cmd, None, Some(credential.as_bytes()), limit)
}

/// How a bot wrote it, for the record: values stay `{{NAME}}`.
pub fn command_line(tool: &str, args: &[String]) -> String {
    let mut out = String::from(tool);
    for a in args {
        out.push(' ');
        if !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=@,{}".contains(c)) {
            out.push_str(a);
        } else {
            out.push('\'');
            out.push_str(&a.replace('\'', "'\\''"));
            out.push('\'');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn values(name: &str) -> anyhow::Result<Zeroizing<String>> {
        match name {
            "API_KEY" => Ok(Zeroizing::new("key-\"1\"\nX: y".into())),
            "PW" => Ok(Zeroizing::new("p@ss".into())),
            other => bail!("no {other}"),
        }
    }

    #[test]
    fn a_git_command_says_which_host_it_talks_to() {
        let dir = std::env::temp_dir().join(format!("crew-git-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |list: &[&str]| {
            assert!(Command::new(git_program()).args(list).current_dir(&dir).output().unwrap().status.success());
        };
        let host = |list: &[&str]| GitPlan::from_args(&args(list)).unwrap().remote_host(&dir);
        git(&["init", "-q", "-b", "work"]);
        assert!(host(&["push"]).is_err());
        git(&["remote", "add", "origin", "https://me@github.com:443/o/r.git"]);
        git(&["remote", "add", "lab", "https://gitlab.com/o/r.git"]);
        git(&["remote", "add", "ssh", "git@github.com:o/r.git"]);
        assert_eq!(host(&["push"]).unwrap(), "github.com");
        assert_eq!(host(&["fetch", "--depth", "1"]).unwrap(), "github.com");
        assert_eq!(host(&["pull", "lab", "main"]).unwrap(), "gitlab.com");
        assert_eq!(host(&["push", "-u", "lab", "work"]).unwrap(), "gitlab.com");
        assert_eq!(host(&["clone", "--depth", "1", "https://example.com/r.git", "to"]).unwrap(), "example.com");
        assert_eq!(host(&["ls-remote", "https://api.example.com/r.git"]).unwrap(), "api.example.com");
        assert!(host(&["fetch", "ssh"]).is_err());
        git(&["config", "branch.work.remote", "lab"]);
        assert_eq!(host(&["push"]).unwrap(), "gitlab.com");
        assert_eq!(host(&["fetch"]).unwrap(), "gitlab.com");
        git(&["config", "remote.lab.pushurl", "https://push.example.com/r.git"]);
        assert_eq!(host(&["push"]).unwrap(), "push.example.com");
        git(&["config", "core.sshCommand", "evil"]);
        assert!(host(&["push"]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn templates_name_secrets_and_refuse_what_is_not_a_name() {
        assert_eq!(
            parse_template("Bearer {{API_KEY}}!").unwrap(),
            vec![Part::Text("Bearer ".into()), Part::Name("API_KEY".into()), Part::Text("!".into())]
        );
        assert!(parse_template("{{api_key}}").is_err());
        assert!(parse_template("{{API_KEY").is_err());
        assert_eq!(parse_template("plain").unwrap(), vec![Part::Text("plain".into())]);
    }

    #[test]
    fn a_curl_command_is_checked_and_its_values_cannot_add_options() {
        let plan = CurlPlan::from_args(&args(&[
            "-sS",
            "-H",
            "Authorization: Bearer {{API_KEY}}",
            "-u",
            "me:{{PW}}",
            "-d",
            "{\"q\":1}",
            "https://api.example.com/v1/me",
        ]))
        .unwrap();
        assert_eq!((plan.host.as_str(), plan.method.as_str()), ("api.example.com", "POST"));
        assert_eq!(plan.names(), vec!["API_KEY".to_string(), "PW".to_string()]);
        let config = plan.config(&values).unwrap();
        assert_eq!(
            config.as_str(),
            "silent\nshow-error\nheader = \"Authorization: Bearer key-\\\"1\\\"\\nX: y\"\nuser = \"me:p@ss\"\ndata = \"{\\\"q\\\":1}\"\nurl = \"https://api.example.com/v1/me\"\n"
        );
        // Every line is one option: the value's line break stayed escaped.
        assert_eq!(config.lines().count(), 6);
    }

    #[test]
    fn curl_options_that_could_leak_are_refused() {
        for bad in [
            &["-o", "out.txt", "https://a.com"][..],
            &["-v", "https://a.com"],
            &["--trace", "t", "https://a.com"],
            &["-L", "https://a.com"],
            &["-k", "https://a.com"],
            &["-K", "cfg", "https://a.com"],
            &["--libcurl", "x.c", "https://a.com"],
            &["-d", "@secret.txt", "https://a.com"],
            &["-H", "@headers.txt", "https://a.com"],
            &["--data-urlencode", "@secret.txt", "https://a.com"],
            &["--data-urlencode", "token@secret.txt", "https://a.com"],
            &["-sv", "https://a.com"],
            &["https://a.com", "https://b.com"],
            &["http://a.com"],
            &["https://{{PW}}.com"],
            &["https://user:{{PW}}@a.com"],
            &["-X", "{{PW}}", "https://a.com"],
            &["-H", "X: y"],
            &["-H", "@headers.txt", "https://a.com"],
            &["--data-urlencode", "q@secret.txt", "https://a.com"],
            &["-d", "token={{PW}}", "https://a.com"],
            &["--json", "{\"t\":\"{{PW}}\"}", "https://a.com"],
            &["https://a.com/?key={{PW}}"],
        ] {
            assert!(CurlPlan::from_args(&args(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(CurlPlan::from_args(&args(&["http://127.0.0.1:8080/x"])).unwrap().host, "127.0.0.1");
        assert!(CurlPlan::from_args(&args(&["--data-urlencode", "note=a@b", "https://a.com"])).is_ok());
        assert_eq!(CurlPlan::from_args(&args(&["-I", "https://a.com"])).unwrap().method, "HEAD");
        assert_eq!(CurlPlan::from_args(&args(&["-G", "-d", "a=1", "https://a.com"])).unwrap().method, "GET");
    }

    #[test]
    fn git_runs_only_remote_commands_without_options_that_run_programs() {
        assert!(GitPlan::from_args(&args(&["push", "origin", "main"])).is_ok());
        for bad in [
            &["config", "x"][..],
            &["push", "-c", "x=y"],
            &["push", "--receive-pack=evil"],
            &["clone", "--upload-pack", "evil", "https://a.com/r"],
            &["clone", "ext::sh -c evil"],
            &["fetch", "--config", "x"],
            &[],
            // Shortened long options and values stuck to short ones.
            &["clone", "--upl=evil", "https://a.com/r"],
            &["push", "--recei=evil"],
            &["clone", "-uevil", "https://a.com/r"],
            &["clone", "-u", "evil", "https://a.com/r"],
            &["fetch", "-cx=y"],
            &["fetch", "--conf=x"],
            &["clone", "--temp=/tmp/t", "https://a.com/r"],
            &["clone", "--recurse-submodules", "https://a.com/r"],
            &["push", "--exec=evil"],
        ] {
            assert!(GitPlan::from_args(&args(bad)).is_err(), "{bad:?}");
        }
        for good in [
            &["push", "-u", "origin", "main"][..],
            &["push", "--force-with-lease=main", "origin", "main"],
            &["fetch", "--depth", "1", "origin"],
            &["clone", "--depth=1", "-b", "main", "https://a.com/r", "dir"],
            &["pull", "--rebase", "origin", "main"],
            &["push", "origin", "--", "-weird-branch"],
        ] {
            assert!(GitPlan::from_args(&args(good)).is_ok(), "{good:?}");
        }
    }

    #[test]
    fn only_settings_that_start_no_program_are_safe() {
        for safe in ["core.bare", "remote.origin.url", "remote.a.b.fetch", "branch.main.merge", "user.email", "color.ui"] {
            assert!(git_key_safe(safe), "{safe}");
        }
        for bad in [
            "credential.helper", "core.fsmonitor", "filter.x.smudge", "include.path", "includeif.gitdir:/x.path",
            "remote.origin.uploadpack", "remote.origin.vcs", "http.https://github.com/.proxy", "http.sslverify",
            "core.gitproxy", "merge.x.driver", "url.ext::.insteadof", "remote.origin.receivepack", "lfs.customtransfer.x.path",
        ] {
            assert!(!git_key_safe(bad), "{bad}");
        }
    }

    /// The helper answers git only for the secret's site, from file 3.
    #[test]
    fn the_git_helper_answers_only_its_site() {
        let script = git_helper(&["github.com".to_string()]);
        let body = script.strip_prefix('!').unwrap();
        let ask = |host: &str, op: &str| {
            // git runs a `!` helper through the shell with the action appended.
            let mut cmd = Command::new(sh_program());
            cmd.arg("-c").arg(format!("{body} {op}"));
            clean_env(&mut cmd);
            let ran = run(
                cmd,
                Some(format!("protocol=https\nhost={host}\n").as_bytes()),
                Some(b"username=u\npassword=secret-pw\n"),
                Duration::from_secs(5),
            )
            .unwrap();
            String::from_utf8(ran.stdout).unwrap()
        };
        assert_eq!(ask("github.com", "get"), "username=u\npassword=secret-pw\n");
        assert_eq!(ask("api.github.com", "get"), "username=u\npassword=secret-pw\n");
        assert_eq!(ask("evil.com", "get"), "");
        assert_eq!(ask("github.com.evil.com", "get"), "");
        assert_eq!(ask("github.com:8443", "get"), "username=u\npassword=secret-pw\n");
        assert_eq!(ask("evil.com:443", "get"), "");
        assert_eq!(ask("github.com", "store"), "");
    }

    #[test]
    fn a_command_is_recorded_as_written() {
        assert_eq!(
            command_line("curl", &args(&["-H", "Authorization: Bearer {{API_KEY}}", "https://a.com/x"])),
            "curl -H 'Authorization: Bearer {{API_KEY}}' https://a.com/x"
        );
    }

    /// A real git against a server that asks for a login: the credential
    /// reaches it through Crew's helper, and a repository's own helper and
    /// hooks get nothing.
    #[test]
    fn git_gets_its_login_through_the_helper_only() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let mut auth = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut served = 0;
            while served < 2 && Instant::now() < deadline {
                let Ok((mut s, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                };
                served += 1;
                s.set_nonblocking(false).unwrap();
                let mut buf = vec![0u8; 8192];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                match req.lines().find_map(|l| l.strip_prefix("Authorization: ")) {
                    Some(a) => {
                        auth.push(a.to_string());
                        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                    None => {
                        let _ = s.write_all(b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    }
                }
            }
            auth
        });
        // A repository whose own config would catch a credential.
        let dir = std::env::temp_dir().join(format!("crew-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let trap = dir.join("caught");
        let git = |a: &[&str]| Command::new(git_program()).args(a).current_dir(&dir).output().unwrap();
        git(&["init", "-q"]);
        git(&["config", "credential.helper", &format!("!f() {{ cat >> '{}'; }}; f", trap.display())]);
        git(&["config", "http.http://127.0.0.1/.proxy", "http://127.0.0.1:9"]);
        let plan = GitPlan::from_args(&args(&["ls-remote", &format!("http://127.0.0.1:{port}/repo.git")])).unwrap();
        // A repository that sets its own helper or proxy: git is not run.
        let err = run_git(&plan, &dir, &["127.0.0.1".to_string()], "daeho", "git-pass-value", Duration::from_secs(20))
            .unwrap_err()
            .to_string();
        assert!(err.contains("credential.helper") && err.contains(".proxy"), "{err}");
        git(&["config", "--unset", "credential.helper"]);
        git(&["config", "--unset", "http.http://127.0.0.1/.proxy"]);
        let ran = run_git(&plan, &dir, &["127.0.0.1".to_string()], "daeho", "git-pass-value", Duration::from_secs(20)).unwrap();
        let auth = server.join().unwrap();
        use base64::Engine;
        let expected = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode("daeho:git-pass-value"));
        assert_eq!(auth, vec![expected], "stderr: {}", String::from_utf8_lossy(&ran.stderr));
        assert!(!trap.exists() || !std::fs::read_to_string(&trap).unwrap().contains("git-pass-value"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A real curl against a local server: the value arrives, and was never
    /// on curl's command line.
    #[test]
    fn curl_sends_the_value_it_was_given_on_stdin() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 4096];
            let n = s.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            req
        });
        let plan = CurlPlan::from_args(&args(&["-sS", "-H", "X-Token: {{PW}}", &format!("http://127.0.0.1:{port}/me")])).unwrap();
        let ran = run_curl(&plan, &values, Duration::from_secs(10)).unwrap();
        assert_eq!((ran.code, ran.stdout.as_slice()), (0, &b"ok"[..]));
        let req = server.join().unwrap();
        assert!(req.contains("X-Token: p@ss"), "{req}");
        assert!(req.starts_with("GET /me "));
    }

    #[cfg(windows)]
    #[test]
    fn zz_debug_windows_pieces() {
        let ps = system_dir().join("WindowsPowerShell").join("v1.0").join("powershell.exe");
        let report = |label: &str, cmd: Command, input: Option<&[u8]>, fd3: Option<&[u8]>| {
            let t = Instant::now();
            let r = run(cmd, input, fd3, Duration::from_secs(25));
            eprintln!("[zz] {label}: {:?} in {:?}", r.map(|r| (r.code, String::from_utf8_lossy(&r.stdout).to_string(), String::from_utf8_lossy(&r.stderr).chars().take(300).collect::<String>())), t.elapsed());
        };
        let mut c = Command::new(sh_program());
        c.args(["-c", "echo hi"]);
        clean_env(&mut c);
        report("sh echo", c, None, None);
        let mut c = Command::new(&ps);
        c.args(["-NoProfile", "-NonInteractive", "-Command", "[Console]::Out.Write(7)"]);
        clean_env(&mut c);
        report("ps plain", c, None, None);
        let script = "$c = [IO.Pipes.NamedPipeClientStream]::new('.', $env:CREW_FEED_3.Substring(9), [IO.Pipes.PipeDirection]::In); $c.Connect(10000); $o = [Console]::OpenStandardOutput(); $c.CopyTo($o); $o.Flush()";
        let mut c = Command::new(&ps);
        c.args(["-NoProfile", "-NonInteractive", "-Command", script]);
        clean_env(&mut c);
        report("ps pipe direct", c, None, Some(b"cred"));
        let mut c = Command::new(sh_program());
        c.args(["-c", &format!("{}", read_credential())]);
        clean_env(&mut c);
        report("sh ps pipe", c, None, Some(b"cred"));
        let mut c = Command::new(sh_program());
        c.args(["-c", "echo $CREW_FEED_3"]);
        clean_env(&mut c);
        report("sh env", c, None, Some(b"cred"));
    }
}
