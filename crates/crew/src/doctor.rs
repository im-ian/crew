//! `crew doctor`: what a bot's CLI can reach on the network, told from the
//! process macOS holds responsible for it.
//!
//! On macOS the local network is judged by the responsible process (see
//! `sys::proc::spawn_disclaimed`). A bot's CLI under a daemon whose app has
//! quit answers only to itself, and a program that is not Apple's then gets
//! `EHOSTUNREACH` for every server on the same network while the internet
//! still works. A bot that sees an MCP server on a private address refuse it
//! used to run `crew reconnect` again and again; this says what it is.

/// Where this process stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lan {
    /// It answers to the daemon, which answers for itself.
    Fine,
    /// It answers to another running process (the app that started the
    /// daemon, a terminal): fine until that process quits.
    UntilItQuits(i32),
    /// It answers to itself: its responsible process is gone.
    Cut,
    /// The system does not say.
    Unknown,
}

/// `me` is this process, `daemon` the daemon's pid when one runs, `responsible`
/// the process macOS holds responsible for `me`.
pub fn lan_state(me: i32, daemon: Option<i32>, responsible: Option<i32>) -> Lan {
    match responsible {
        None => Lan::Unknown,
        Some(r) if Some(r) == daemon => Lan::Fine,
        Some(r) if r == me => Lan::Cut,
        Some(r) => Lan::UntilItQuits(r),
    }
}

/// What to tell the bot, and through it the user.
pub fn report(state: Lan, daemon: Option<i32>) -> String {
    let daemon = daemon.map_or("none running".to_string(), |p| format!("pid {p}"));
    match state {
        Lan::Fine => format!(
            "local network: fine. This process answers to Crew's daemon ({daemon}), which is responsible for itself, so what this CLI reaches is judged as Crew's."
        ),
        Lan::UntilItQuits(pid) => format!(
            "local network: fine for now. This process answers to process {pid}, not to the daemon ({daemon}). When that process quits, programs that are not Apple's lose the local network until the daemon is started again. A daemon of a newer Crew answers for itself and does not depend on any app."
        ),
        Lan::Cut => format!(
            "local network: probably blocked. This process answers only to itself: the app that started Crew's daemon ({daemon}) has quit, so macOS no longer counts what this CLI reaches as Crew's. Programs that are not Apple's (node, claude, codex) get EHOSTUNREACH (No route to host) at once for servers on the same network (10.x.x.x, 172.16-31.x.x, 192.168.x.x), while the internet works. The Local Network switch in System Settings > Privacy & Security does not fix it, even with Crew on. Do not run `crew reconnect` again. Tell the user: the daemon has to start anew, which stops every bot's running turn: run `crew stop` in a Terminal, then open Crew. A daemon started by a newer Crew no longer has this problem, and Crew starts one when it updates."
        ),
        Lan::Unknown => "local network: cannot tell on this system (it does not name a responsible process). Nothing wrong that Crew can see.".to_string(),
    }
}

/// `crew doctor`.
pub fn run() -> anyhow::Result<()> {
    let me = std::process::id() as i32;
    let daemon = crate::paths::daemon_pid().map(|p| p as i32);
    #[cfg(unix)]
    let responsible = crate::caller::responsible(me);
    #[cfg(not(unix))]
    let responsible = None;
    println!("{}", report(lan_state(me, daemon, responsible), daemon));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_answering_to_the_daemon_is_fine() {
        assert_eq!(lan_state(50, Some(10), Some(10)), Lan::Fine);
    }

    #[test]
    fn a_process_answering_only_to_itself_is_cut_off() {
        assert_eq!(lan_state(50, Some(10), Some(50)), Lan::Cut);
        assert_eq!(lan_state(50, None, Some(50)), Lan::Cut);
    }

    #[test]
    fn a_process_answering_to_another_running_one_is_fine_until_it_quits() {
        assert_eq!(lan_state(50, Some(10), Some(7)), Lan::UntilItQuits(7));
    }

    #[test]
    fn a_system_that_does_not_say_is_not_blamed() {
        assert_eq!(lan_state(50, Some(10), None), Lan::Unknown);
    }

    #[test]
    fn the_cut_off_report_names_the_error_and_the_fix_and_forbids_another_reconnect() {
        let text = report(Lan::Cut, Some(10));
        for part in ["EHOSTUNREACH", "same network", "crew stop", "Do not run `crew reconnect` again", "does not fix it"] {
            assert!(text.contains(part), "{part} is missing: {text}");
        }
        assert!(report(Lan::Fine, Some(10)).starts_with("local network: fine."));
        assert!(report(Lan::UntilItQuits(7), None).contains("none running"));
    }

    /// The daemon Crew starts now answers for itself, so a bot's CLI under it
    /// is fine: this is the state the fix leads to.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_child_of_a_disclaimed_process_is_fine_and_a_stray_is_not() {
        let out = std::env::temp_dir().join(format!("crew-doctor-{}", std::process::id()));
        let file = std::fs::File::create(&out).unwrap();
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "sleep 30 & echo $!; wait"]);
        let pid = crate::sys::proc::spawn_disclaimed(crate::sys::proc::disclaim_symbol().unwrap(), &cmd, &file).unwrap() as i32;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let child = loop {
            if let Some(n) = std::fs::read_to_string(&out).unwrap_or_default().lines().next().and_then(|l| l.trim().parse::<i32>().ok()) {
                break n;
            }
            assert!(std::time::Instant::now() < deadline, "the shell said nothing");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let of = |p| crate::caller::responsible(p);
        assert_eq!(lan_state(child, Some(pid), of(child)), Lan::Fine);
        unsafe { libc::kill(pid, libc::SIGKILL) };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while of(child) == Some(pid) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // The daemon is gone: its child answers to itself, which is the cut-off state.
        assert_eq!(lan_state(child, None, of(child)), Lan::Cut);
        unsafe { libc::kill(child, libc::SIGKILL) };
        let _ = std::fs::remove_file(out);
    }
}
