//! Pictures and videos a chat shows from under a hidden folder.
//!
//! Neither the window's file scope nor the phone's `/api/file` serves a path
//! with a part that starts with a dot (`~/.grok/…`, a project's `.claude/…`).
//! A bot still makes its screenshots there. So when the chat asks for such a
//! picture or video, Crew copies just that file into `uploads/hidden-media`
//! under the Crew home and the chat shows the copy instead.
//!
//! The copy is made only after its real path (links followed) is checked: it
//! is under the Crew home, the user's home or the temp folders, it is not in a
//! folder that holds keys or credentials ([`SENSITIVE_ANYWHERE`],
//! [`SENSITIVE_UNDER_HOME`]), its bytes say it is a picture or a video, and it
//! is no larger than [`MAX_BYTES`]. One source (real path, modification time,
//! size) is copied once; a changed file gets a new copy and the old one goes.

use std::fs;
use std::io::{Read, Write};
use crate::paths::Canonical;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::ask_images;

/// The largest picture or video copied out of a hidden folder.
pub const MAX_BYTES: u64 = 50 * 1024 * 1024;

/// Hidden folders (and dot files) that hold keys, tokens or other
/// credentials. Nothing inside one is ever copied out, wherever on the disk it
/// is, a link that leads into one included. Each entry is matched as whole,
/// consecutive path parts, without regard to case (the Mac's disk ignores it):
/// `.git` is any repository's `.git` folder, objects and all, but not
/// `.github`.
pub const SENSITIVE_ANYWHERE: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".aws",
    ".azure",
    ".kube",
    ".docker",
    ".password-store",
    ".git",
    ".config/gcloud",
    ".config/gh",
    ".terraform.d",
    ".netrc",
    ".git-credentials",
    ".npmrc",
    ".pypirc",
    ".pgpass",
    ".vault-token",
    "Library/Keychains",
    // Windows keeps these under `AppData`, which the whole profile root
    // reaches: `gcloud`'s credentials.db, the GitHub CLI's hosts.yml, and the
    // system's stored logins, keys and vault. `_netrc` is `.netrc` there.
    "AppData/Roaming/gcloud",
    "AppData/Roaming/GitHub CLI",
    "AppData/Roaming/Microsoft/Credentials",
    "AppData/Roaming/Microsoft/Protect",
    "AppData/Roaming/Microsoft/Vault",
    "AppData/Local/Microsoft/Credentials",
    "AppData/Local/Microsoft/Vault",
    "_netrc",
];

/// Hidden folders that are refused when they sit directly in the user's home:
/// all of `~/.config` (tools keep their logins there under many names) and
/// the desktop keyring.
pub const SENSITIVE_UNDER_HOME: &[&str] = &[".config", ".local/share/keyrings"];

/// Why a picture or video cannot be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Refusal {
    /// Not there, or not a file.
    Missing,
    /// Outside the Crew home, the user's home and the temp folders.
    Hidden,
    /// In a folder that holds keys or credentials.
    Sensitive,
    /// Its bytes are not a picture or a video.
    NotMedia,
    /// Larger than [`MAX_BYTES`].
    TooLarge,
}

/// What the chat loads for a path: where to load it from, or why it cannot.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct MediaPath {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<Refusal>,
}

impl From<Result<PathBuf, Refusal>> for MediaPath {
    fn from(r: Result<PathBuf, Refusal>) -> Self {
        match r {
            Ok(p) => MediaPath { path: Some(p.to_string_lossy().into_owned()), reason: None },
            Err(why) => MediaPath { path: None, reason: Some(why) },
        }
    }
}

/// The folder the copies go in.
pub fn dir() -> PathBuf {
    crate::paths::home_dir().join("uploads").join("hidden-media")
}

/// What a video's bytes say it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Video {
    Mp4,
    Mov,
    Webm,
    Mkv,
    Ogv,
}

/// A picture or a video, told by its first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    Image(ask_images::Kind),
    Video(Video),
}

impl Media {
    pub fn ext(self) -> &'static str {
        match self {
            Media::Image(kind) => kind.ext(),
            Media::Video(Video::Mp4) => "mp4",
            Media::Video(Video::Mov) => "mov",
            Media::Video(Video::Webm) => "webm",
            Media::Video(Video::Mkv) => "mkv",
            Media::Video(Video::Ogv) => "ogv",
        }
    }
}

/// The video container `bytes` start with: an ISO box file (mp4, mov), a
/// Matroska file (webm, mkv) or an Ogg file with a Theora stream. Sound alone
/// (m4a, ogg audio) and still pictures in the same boxes (heic, avif) are not.
pub fn sniff_video(bytes: &[u8]) -> Option<Video> {
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        const NOT_VIDEO: [&[u8; 4]; 14] = [
            b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"mif1", b"msf1", b"avif", b"avis", b"M4A ", b"M4B ",
            b"M4P ", b"F4A ",
        ];
        if NOT_VIDEO.iter().any(|b| brand == *b) {
            return None;
        }
        return Some(if brand == b"qt  " { Video::Mov } else { Video::Mp4 });
    }
    if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        let head = &bytes[..bytes.len().min(64)];
        return Some(if head.windows(4).any(|w| w == b"webm") { Video::Webm } else { Video::Mkv });
    }
    if bytes.starts_with(b"OggS") && bytes.windows(7).any(|w| w == b"\x80theora") {
        return Some(Video::Ogv);
    }
    None
}

/// A picture first, then a video.
pub fn sniff(bytes: &[u8]) -> Option<Media> {
    ask_images::sniff(bytes)
        .map(Media::Image)
        .or_else(|| sniff_video(bytes).map(Media::Video))
}

/// `path` with `.` and `..` read as written, with no help from the disk.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn parts(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect()
}

fn entry_parts(entry: &str) -> Vec<String> {
    entry.split('/').map(str::to_lowercase).collect()
}

/// Whether `path` is in a folder that holds keys or credentials: one of
/// [`SENSITIVE_ANYWHERE`] anywhere in it, or one of [`SENSITIVE_UNDER_HOME`]
/// right under one of `homes`.
pub fn is_sensitive(path: &Path, homes: &[PathBuf]) -> bool {
    let all = parts(path);
    let anywhere = SENSITIVE_ANYWHERE.iter().any(|entry| {
        let want = entry_parts(entry);
        all.windows(want.len()).any(|w| w == want.as_slice())
    });
    if anywhere {
        return true;
    }
    homes.iter().any(|home| {
        let home = parts(home);
        if all.len() <= home.len() || all[..home.len()] != home[..] {
            return false;
        }
        let rest = &all[home.len()..];
        SENSITIVE_UNDER_HOME.iter().any(|entry| rest.starts_with(&entry_parts(entry)))
    })
}

/// The user's home, as written and with its links followed.
pub(crate) fn user_homes() -> Vec<PathBuf> {
    let mut homes = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        let home = PathBuf::from(home);
        if let Ok(real) = home.canon() {
            homes.push(real);
        }
        homes.push(home);
    }
    if cfg!(windows) {
        if let Some(home) = crate::sys::user_home() {
            if let Ok(real) = home.canon() {
                homes.push(real);
            }
            homes.push(home);
        }
    }
    homes
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The copy's name: a hash of the real path, then a hash of the path,
/// modification time and size, then the extension its bytes call for. Every
/// version of one file starts the same, so a new one can put the old away.
pub fn copy_name(real: &Path, modified: SystemTime, len: u64, media: Media) -> String {
    let path = real.to_string_lossy();
    let stem = hex(&Sha256::digest(path.as_bytes())[..8]);
    let nanos = modified.duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let version = hex(&Sha256::digest(format!("{path}\0{nanos}\0{len}").as_bytes())[..8]);
    format!("{stem}-{version}.{}", media.ext())
}

/// Where the chat loads the picture or video at `path` from. A path no
/// hidden folder is in comes back as it really is; one under a hidden folder
/// comes back as its copy, made now when there is none yet.
pub fn shown_path(path: &Path) -> Result<PathBuf, Refusal> {
    shown_path_in(path, &dir(), &user_homes())
}

fn shown_path_in(path: &Path, cache: &Path, homes: &[PathBuf]) -> Result<PathBuf, Refusal> {
    if !path.is_absolute() {
        return Err(Refusal::Missing);
    }
    // A sensitive folder by how it is written is refused without a look at
    // the disk, so the answer says nothing of what is in it.
    let written = lexical(path);
    if is_sensitive(&written, homes) {
        return Err(Refusal::Sensitive);
    }
    let real = path.canon().map_err(|_| Refusal::Missing)?;
    let roots: Vec<PathBuf> = crate::web::file_roots()
        .iter()
        .filter_map(|r| r.canon().ok())
        .collect();
    let rest = crate::web::shown_under(&real, &roots).ok_or(Refusal::Hidden)?;
    // A link that leads into one is refused the same, and so is Crew's own
    // part of its home (`tls/`, `mobile-devices.json` …).
    if is_sensitive(&real, homes) || crate::web::crew_own(&real) {
        return Err(Refusal::Sensitive);
    }
    let meta = fs::metadata(&real).map_err(|_| Refusal::Missing)?;
    if !meta.is_file() {
        return Err(Refusal::Missing);
    }
    if !crate::web::is_hidden(rest) {
        // Shown where it is: what a link out of a hidden folder points at.
        return Ok(real);
    }
    let mut file = fs::File::open(&real).map_err(|_| Refusal::Missing)?;
    let mut head = Vec::with_capacity(4096);
    (&mut file).take(4096).read_to_end(&mut head).map_err(|_| Refusal::Missing)?;
    let media = sniff(&head).ok_or(Refusal::NotMedia)?;
    if meta.len() > MAX_BYTES {
        return Err(Refusal::TooLarge);
    }
    let modified = meta.modified().unwrap_or(UNIX_EPOCH);
    let name = copy_name(&real, modified, meta.len(), media);
    let dest = cache.join(&name);
    if fs::metadata(&dest).is_ok_and(|m| m.is_file() && m.len() == meta.len()) {
        // Shown again: a clean-up of old copies counts from now.
        if let Ok(f) = fs::File::options().write(true).open(&dest) {
            let _ = f.set_modified(SystemTime::now());
        }
        return Ok(dest);
    }
    fs::create_dir_all(cache).map_err(|_| Refusal::Missing)?;
    copy_into(&mut file, meta.len(), cache, &dest).map_err(|_| Refusal::Missing)?;
    // Older copies of the same file are not shown any more.
    let stem = name.split('-').next().unwrap_or_default();
    if let Ok(entries) = fs::read_dir(cache) {
        for entry in entries.flatten() {
            let other = entry.file_name().to_string_lossy().into_owned();
            if other != name && other.starts_with(&format!("{stem}-")) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok(dest)
}

/// Copy `len` bytes of `file` to `dest` through a temp file beside it, so a
/// reader never sees half a copy and two copiers do not trip on each other.
fn copy_into(file: &mut fs::File, len: u64, cache: &Path, dest: &Path) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom};
    file.seek(SeekFrom::Start(0))?;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let tmp = cache.join(format!(".part-{}-{nonce}", std::process::id()));
    let res = (|| {
        let mut opts = fs::File::options();
        opts.write(true).create_new(true);
        let mut out = crate::sys::fs::owner_only(&mut opts).open(&tmp)?;
        let copied = std::io::copy(&mut file.take(MAX_BYTES + 1), &mut out)?;
        out.flush()?;
        if copied != len {
            return Err(std::io::Error::other("the file changed while it was copied"));
        }
        fs::rename(&tmp, dest)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 2, 8,
        6, 0, 0, 0,
    ];

    /// A folder the tests work in, inside the test's Crew home where files
    /// are shown from (its `worktrees/`, as a bot's would be): the rest of the
    /// Crew home is Crew's own and never shown.
    fn home() -> PathBuf {
        let work = crate::paths::home_dir().join("worktrees");
        fs::create_dir_all(&work).unwrap();
        work.canon().unwrap()
    }

    fn put(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn copies(cache: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(cache)
            .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn refuses_folders_that_hold_keys() {
        let homes = [PathBuf::from("/Users/me")];
        let no = |p: &str| assert!(is_sensitive(Path::new(p), &homes), "{p} should be refused");
        let yes = |p: &str| assert!(!is_sensitive(Path::new(p), &homes), "{p} should be shown");
        no("/Users/me/.ssh/id_ed25519.png");
        no("/tmp/x/.SSH/a.png");
        no("/Users/me/proj/.git/objects/ab/cdef");
        no("/Users/me/.aws/shot.png");
        no("/Users/me/.gnupg/a.png");
        no("/Users/me/.kube/a.png");
        no("/Users/me/.docker/a.png");
        no("/Users/me/.azure/a.png");
        no("/Users/me/.password-store/a.png");
        no("/Users/me/.netrc");
        no("/Users/me/Library/Keychains/login.keychain-db");
        no("/tmp/z/.config/gh/hosts.png");
        // What Windows keeps under AppData, and its `.netrc`.
        no("/Users/me/AppData/Roaming/gcloud/credentials.db");
        no("/Users/me/AppData/Roaming/GitHub CLI/hosts.yml");
        no("/Users/me/AppData/Roaming/Microsoft/Credentials/ab12");
        no("/Users/me/AppData/Roaming/Microsoft/Protect/S-1-5/key");
        no("/Users/me/AppData/Local/Microsoft/Vault/x");
        no("/Users/me/_netrc");
        yes("/Users/me/AppData/Roaming/Code/a.png");
        no("/tmp/z/.config/gcloud/a.png");
        // Under the home only: all of ~/.config, and the keyring.
        no("/Users/me/.config/anything/a.png");
        no("/Users/me/.local/share/keyrings/a.png");
        yes("/tmp/z/.config/anything/a.png");
        yes("/Users/me/.local/share/other/a.png");
        yes("/Users/me/proj/figma/.claude/artifacts/shot.png");
        yes("/Users/me/.grok/shots/a.png");
        yes("/Users/me/proj/.github/a.png");
        yes("/Users/me/proj/.gitignore");
    }

    #[test]
    fn tells_videos_by_their_bytes() {
        assert_eq!(sniff_video(b"\0\0\0\x20ftypisom\0\0\x02\0"), Some(Video::Mp4));
        assert_eq!(sniff_video(b"\0\0\0\x14ftypqt  \0\0\0\0"), Some(Video::Mov));
        assert_eq!(sniff_video(b"\x1A\x45\xDF\xA3\x9F\x42\x86\x81\x01\x42\x82\x84webm"), Some(Video::Webm));
        assert_eq!(sniff_video(b"\x1A\x45\xDF\xA3\x9F\x42\x86\x81\x01\x42\x82\x88matroska"), Some(Video::Mkv));
        assert_eq!(sniff_video(b"OggS\0\x02\0\0\0\0\0\0\0\0\x80theora"), Some(Video::Ogv));
        assert_eq!(sniff_video(b"OggS\0\x02\0\0\0\0\0\0\0\0\x01vorbis"), None, "sound alone");
        assert_eq!(sniff_video(b"\0\0\0\x20ftypM4A \0\0\0\0"), None, "sound alone");
        assert_eq!(sniff_video(b"\0\0\0\x18ftypavif"), None, "a still picture");
        assert_eq!(sniff(b"\0\0\0\x18ftypheic"), Some(Media::Image(ask_images::Kind::Heic)));
        assert_eq!(sniff(PNG), Some(Media::Image(ask_images::Kind::Png)));
        assert_eq!(sniff(b"-----BEGIN OPENSSH PRIVATE KEY-----"), None);
    }

    #[test]
    fn names_a_copy_by_its_source_and_version() {
        let t = UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
        let png = Media::Image(ask_images::Kind::Png);
        let a = copy_name(Path::new("/tmp/.x/a.png"), t, 10, png);
        assert_eq!(a, copy_name(Path::new("/tmp/.x/a.png"), t, 10, png), "the same source, the same name");
        assert!(a.ends_with(".png") && a.len() == 16 + 1 + 16 + 4, "{a}");
        let later = copy_name(Path::new("/tmp/.x/a.png"), t + std::time::Duration::from_secs(1), 10, png);
        let longer = copy_name(Path::new("/tmp/.x/a.png"), t, 11, png);
        let other = copy_name(Path::new("/tmp/.x/b.png"), t, 10, png);
        assert!(a != later && a != longer && a != other);
        // One file's versions share the part before the dash.
        assert_eq!(a.split('-').next(), later.split('-').next());
        assert_ne!(a.split('-').next(), other.split('-').next());
        assert!(copy_name(Path::new("/tmp/.x/r.mov"), t, 1, Media::Video(Video::Mov)).ends_with(".mov"));
    }

    #[cfg(unix)]
    #[test]
    fn copies_a_hidden_picture_once_and_again_when_it_changes() {
        crate::paths::testing::with_home("hm-copy", || {
            let cache = dir();
            let src = home().join("proj/.claude/artifacts/shot.png");
            put(&src, PNG);
            let first = shown_path(&src).unwrap();
            assert!(first.starts_with(&cache), "{}", first.display());
            assert!(first.to_string_lossy().ends_with(".png"));
            assert_eq!(fs::read(&first).unwrap(), PNG);
            let ino = |p: &Path| std::os::unix::fs::MetadataExt::ino(&fs::metadata(p).unwrap());
            let made = ino(&first);
            // Asked again: the same copy, not made again.
            assert_eq!(shown_path(&src).unwrap(), first);
            assert_eq!(ino(&first), made);
            assert_eq!(copies(&cache).len(), 1);
            // The copy is served by the window's and the phone's rule.
            assert!(crate::web::file_allowed(&first).is_some());
            // Changed: a new copy, and the old one goes.
            let mut bigger = PNG.to_vec();
            bigger.extend_from_slice(b"more");
            std::thread::sleep(std::time::Duration::from_millis(20));
            fs::write(&src, &bigger).unwrap();
            let second = shown_path(&src).unwrap();
            assert_ne!(second, first);
            assert_eq!(fs::read(&second).unwrap(), bigger);
            assert_eq!(copies(&cache).len(), 1, "{:?}", copies(&cache));
            // Two files, two copies.
            let other = home().join("proj/.claude/artifacts/other.png");
            put(&other, PNG);
            assert_ne!(shown_path(&other).unwrap(), second);
            assert_eq!(copies(&cache).len(), 2);
            // Cleared in Settings, it is made again on the next ask.
            fs::remove_dir_all(dir()).unwrap();
            assert!(shown_path(&src).unwrap().exists());
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_path_no_hidden_folder_is_in_is_shown_where_it_is() {
        crate::paths::testing::with_home("hm-plain", || {
            let src = home().join("proj/shots/a.png");
            put(&src, PNG);
            assert_eq!(shown_path(&src).unwrap(), src);
            assert!(copies(&dir()).is_empty());
            // A link out of a hidden folder shows what it points at.
            let link = home().join("proj/.claude/a.png");
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&src, &link).unwrap();
            assert_eq!(shown_path(&link).unwrap(), src);
        });
    }

    #[test]
    fn refuses_what_is_not_a_picture_too_large_missing_or_outside() {
        crate::paths::testing::with_home("hm-refuse", || {
            let text = home().join("proj/.claude/notes.png");
            put(&text, b"# just text, named like a picture");
            assert_eq!(shown_path(&text), Err(Refusal::NotMedia));
            let big = home().join("proj/.claude/big.png");
            put(&big, PNG);
            fs::File::options().write(true).open(&big).unwrap().set_len(MAX_BYTES + 1).unwrap();
            assert_eq!(shown_path(&big), Err(Refusal::TooLarge));
            assert_eq!(shown_path(&home().join("proj/.claude/none.png")), Err(Refusal::Missing));
            assert_eq!(shown_path(&home().join("proj/.claude")), Err(Refusal::Missing), "a folder");
            assert_eq!(shown_path(Path::new("proj/.claude/a.png")), Err(Refusal::Missing), "not absolute");
            assert_eq!(shown_path(Path::new("/etc/.x/hosts")), Err(Refusal::Missing));
            let outside = if cfg!(windows) { r"C:\Windows\win.ini" } else { "/etc/hosts" };
            assert_eq!(shown_path(Path::new(outside)), Err(Refusal::Hidden), "outside the roots");
            assert!(copies(&dir()).is_empty(), "nothing was copied");
        });
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_sensitive_folder_and_a_link_into_one() {
        crate::paths::testing::with_home("hm-keys", || {
            let key = home().join("vault/.ssh/shot.png");
            put(&key, PNG);
            assert_eq!(shown_path(&key), Err(Refusal::Sensitive));
            // Not there either: refused the same, without a look.
            assert_eq!(shown_path(&home().join("vault/.ssh/none.png")), Err(Refusal::Sensitive));
            let objects = home().join("repo/.git/objects/ab/pic.png");
            put(&objects, PNG);
            assert_eq!(shown_path(&objects), Err(Refusal::Sensitive));
            // A link in a harmless hidden folder that leads into `.ssh`.
            let link = home().join("proj/.claude/innocent.png");
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&key, &link).unwrap();
            assert_eq!(shown_path(&link), Err(Refusal::Sensitive));
            // A whole folder linked in.
            let folder = home().join("proj/.cache");
            std::os::unix::fs::symlink(key.parent().unwrap(), &folder).unwrap();
            assert_eq!(shown_path(&folder.join("shot.png")), Err(Refusal::Sensitive));
            assert!(copies(&dir()).is_empty(), "nothing was copied");
        });
    }

    #[test]
    fn refuses_the_home_config_folder() {
        crate::paths::testing::with_home("hm-home", || {
            let me = home().join("me");
            let shot = me.join(".config/tool/a.png");
            put(&shot, PNG);
            let homes = [me.clone()];
            assert_eq!(shown_path_in(&shot, &dir(), &homes), Err(Refusal::Sensitive));
            let fine = me.join("proj/.config/a.png");
            put(&fine, PNG);
            assert!(shown_path_in(&fine, &dir(), &homes).unwrap().starts_with(dir()));
        });
    }
}
