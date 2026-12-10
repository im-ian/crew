//! Crew's own helpers that use a secret for a bot (docs/design/secrets.md,
//! stage 2): `crew secret curl` and `crew secret git`. The bot writes the
//! command with `{{NAME}}` where a value goes. Crew checks it, puts the
//! values in only as the command runs (curl reads its options from stdin,
//! git gets its credential on a pipe), and hands back what came out, masked.
//! A value never sits in an argument list, an environment, or a file.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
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
                if conf.starts_with("data") || conf == "json" {
                    if value.starts_with('@') {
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
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let pipe3 = match fd3 {
        Some(_) => {
            let mut fds = [0; 2];
            if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
                bail!("pipe for the credential");
            }
            // Close-on-exec: any other process started meanwhile must not
            // hold the write end, or the helper's read never ends.
            for fd in fds {
                unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
            }
            Some(fds)
        }
        None => None,
    };
    if let Some([read, write]) = pipe3 {
        // SAFETY: only async-signal-safe calls between fork and exec.
        unsafe {
            cmd.pre_exec(move || {
                // The copy at 3 is the one git's helper reads; dup2 leaves it
                // open across exec, and a read end already at 3 is opened up.
                if read == 3 {
                    libc::fcntl(3, libc::F_SETFD, 0);
                } else if libc::dup2(read, 3) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let _ = write;
                Ok(())
            });
        }
    }
    let spawned = cmd.spawn();
    if let Some([read, write]) = pipe3 {
        unsafe { libc::close(read) };
        if spawned.is_ok() {
            // Small enough for the pipe's buffer, so this does not wait.
            let mut file = unsafe { <std::fs::File as std::os::unix::io::FromRawFd>::from_raw_fd(write) };
            let _ = file.write_all(fd3.unwrap_or_default());
        } else {
            unsafe { libc::close(write) };
        }
    }
    let mut child = spawned.context("start the helper")?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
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

/// A clean environment: what the helper needs, nothing a bot set.
fn clean_env(cmd: &mut Command) {
    cmd.env_clear();
    cmd.env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    if let Ok(home) = std::env::var("HOME") {
        cmd.env("HOME", home);
    }
    cmd.env("LANG", "en_US.UTF-8");
}

/// Run `cmd` with `input` on stdin, for Crew's other helpers.
pub fn run_with_input(cmd: Command, input: &[u8], limit: Duration) -> anyhow::Result<Ran> {
    run(cmd, Some(input), None, limit)
}

pub fn run_curl(plan: &CurlPlan, value_of: &dyn Fn(&str) -> anyhow::Result<Zeroizing<String>>, limit: Duration) -> anyhow::Result<Ran> {
    let config = plan.config(value_of)?;
    let mut cmd = Command::new("/usr/bin/curl");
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

impl GitPlan {
    /// Only the commands that talk to a remote, and none of the options
    /// that run another program or change git's settings.
    pub fn from_args(args: &[String]) -> anyhow::Result<GitPlan> {
        let sub = args.first().context("give the git command, like push origin main")?;
        if !GIT_SUBS.contains(&sub.as_str()) {
            bail!("crew secret git runs {}; not {sub}", GIT_SUBS.join(", "));
        }
        for a in &args[1..] {
            let bad = a == "-c"
                || a.starts_with("--config")
                || a.starts_with("--upload-pack")
                || a.starts_with("--receive-pack")
                || a.starts_with("--exec")
                || a == "-u"
                || a.starts_with("--template")
                || a.contains("ext::")
                || a.contains("{{");
            if bad {
                bail!("git option {a:?} is not one Crew runs with secrets");
            }
        }
        Ok(GitPlan {
            args: args.to_vec(),
            sub: sub.clone(),
        })
    }
}

/// The credential helper git runs: it answers `get` only for one of
/// `domains` (git sends the host with its port, which is dropped), from
/// file 3, and nothing else. Domains are checked names
/// (`[a-z0-9.-]`), so they are safe in a shell pattern.
pub fn git_helper(domains: &[String]) -> String {
    let pattern = domains
        .iter()
        .flat_map(|d| [d.clone(), format!("*.{d}")])
        .collect::<Vec<_>>()
        .join("|");
    format!(
        "!f() {{ h=; while IFS= read -r l; do case \"$l\" in host=*) h=${{l#host=}};; esac; done; \
         h=${{h%%:*}}; [ \"$1\" = get ] || exit 0; case \"$h\" in {pattern}) cat <&3;; esac; }}; f"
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
    let mut cmd = Command::new("/usr/bin/git");
    // Command-line settings win over the repository's: no helper, hook,
    // proxy, or certificate a bot could have planted sees the credential.
    for c in [
        "credential.helper=".to_string(),
        format!("credential.helper={}", git_helper(domains)),
        "credential.useHttpPath=false".into(),
        "core.hooksPath=/dev/null".into(),
        "core.askPass=".into(),
        "core.sshCommand=".into(),
        "http.sslVerify=true".into(),
        "http.proxy=".into(),
        "http.sslCAInfo=".into(),
        "protocol.ext.allow=never".into(),
    ] {
        cmd.arg("-c").arg(c);
    }
    cmd.args(&plan.args).current_dir(cwd);
    clean_env(&mut cmd);
    cmd.env("GIT_TERMINAL_PROMPT", "0").env("GIT_CONFIG_NOSYSTEM", "1");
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
        ] {
            assert!(GitPlan::from_args(&args(bad)).is_err(), "{bad:?}");
        }
    }

    /// The helper answers git only for the secret's site, from file 3.
    #[test]
    fn the_git_helper_answers_only_its_site() {
        let script = git_helper(&["github.com".to_string()]);
        let body = script.strip_prefix('!').unwrap();
        let ask = |host: &str, op: &str| {
            // git runs a `!` helper through the shell with the action appended.
            let mut cmd = Command::new("/bin/sh");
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
        let git = |a: &[&str]| Command::new("/usr/bin/git").args(a).current_dir(&dir).output().unwrap();
        git(&["init", "-q"]);
        git(&["config", "credential.helper", &format!("!f() {{ cat >> '{}'; }}; f", trap.display())]);
        let plan = GitPlan::from_args(&args(&["ls-remote", &format!("http://127.0.0.1:{port}/repo.git")])).unwrap();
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
}
