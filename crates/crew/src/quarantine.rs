//! Files that came from someone else: a remote teammate's attachments carry
//! macOS's quarantine mark, as a browser's downloads do, and a file that would
//! run something when opened is shown in Finder instead of opened.

use std::path::Path;

/// Kinds that run code, a command or an installer when opened, or open a link
/// or another app (a `.terminal` file runs its command in Terminal).
const RUNS: &[&str] = &[
    "app", "command", "tool", "terminal", "sh", "bash", "zsh", "csh", "ksh", "fish", "py", "rb", "pl",
    "php", "scpt", "scptd", "applescript", "osascript", "workflow", "action", "shortcut", "jar", "pkg",
    "mpkg", "dmg", "prefpane", "saver", "kext", "plugin", "bundle", "framework", "webloc", "inetloc",
    "fileloc", "url", "mobileconfig", "configprofile", "definition", "systemextension", "appex",
    "xpc", "service", "qlgenerator", "mdimporter", "dylib", "so", "lnk", "exe", "bat", "cmd", "ps1",
    "vbs", "desktop", "jnlp",
];

/// Whether opening `path` could run something: a kind in [`RUNS`] (an app is
/// a folder), or a plain file with an executable bit.
pub fn runs_when_opened(path: &Path) -> bool {
    let kind = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if RUNS.contains(&kind.as_str()) {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::metadata(path) {
            return meta.is_file() && meta.permissions().mode() & 0o111 != 0;
        }
    }
    false
}

/// Marks `path` as downloaded by Crew, so Gatekeeper asks before anything in
/// it runs. A no-op off macOS; a failure leaves the file as it is.
pub fn mark(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let value = format!("0081;{secs:08x};Crew;");
        let (Ok(p), Ok(name)) = (CString::new(path.as_os_str().as_bytes()), CString::new("com.apple.quarantine")) else {
            return;
        };
        // SAFETY: both strings are NUL-terminated and live through the call;
        // the value pointer and length describe `value`'s bytes.
        unsafe {
            libc::setxattr(p.as_ptr(), name.as_ptr(), value.as_ptr().cast(), value.len(), 0, 0);
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_runs_when_opened_is_told_apart() {
        let dir = std::env::temp_dir().join(format!("crew-quarantine-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["x.terminal", "x.COMMAND", "Foo.app", "x.webloc", "x.pkg"] {
            assert!(runs_when_opened(&dir.join(name)), "{name}");
        }
        let plain = dir.join("notes.pdf");
        std::fs::write(&plain, b"%PDF").unwrap();
        assert!(!runs_when_opened(&plain));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let bin = dir.join("report");
            std::fs::write(&bin, b"#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert!(runs_when_opened(&bin), "an executable bit");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_marked_file_carries_the_quarantine_flag() {
        let path = std::env::temp_dir().join(format!("crew-quarantine-mark-{}.txt", std::process::id()));
        std::fs::write(&path, b"x").unwrap();
        mark(&path);
        let out = std::process::Command::new("xattr").arg("-p").arg("com.apple.quarantine").arg(&path).output().unwrap();
        let _ = std::fs::remove_file(&path);
        let value = String::from_utf8_lossy(&out.stdout);
        assert!(value.starts_with("0081;") && value.contains(";Crew;"), "{value}");
    }
}
