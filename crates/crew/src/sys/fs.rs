//! Files: who may open them, which file a path is, and reading at an offset.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::path::Path;

/// Close a folder to its owner when it is open to others. A folder already
/// closed is left alone.
#[cfg(unix)]
pub fn close_dir_to_others(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::metadata(dir) {
        if meta.permissions().mode() & 0o077 != 0 {
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
    }
}

/// A folder under the user's profile is the user's by its access list and is
/// left alone. One outside it (`CREW_HOME` on another drive, whose list the
/// drive's root gives to `Users`) is given to this user and the system.
#[cfg(windows)]
pub fn close_dir_to_others(dir: &Path) {
    let _ = super::acl::make_private(dir, true);
}

/// A folder only its owner can enter, whatever it was before.
#[cfg(unix)]
pub fn make_dir_private(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

#[cfg(windows)]
pub fn make_dir_private(dir: &Path) -> io::Result<()> {
    super::acl::make_private(dir, true)
}

/// A file only its owner can read or write, whatever it was before.
#[cfg(unix)]
pub fn make_file_private(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(windows)]
pub fn make_file_private(path: &Path) -> io::Result<()> {
    super::acl::make_private(path, false)
}

/// A file made by `opts` is only its owner's.
#[cfg(unix)]
pub fn owner_only(opts: &mut OpenOptions) -> &mut OpenOptions {
    use std::os::unix::fs::OpenOptionsExt;
    opts.mode(0o600)
}

/// `OpenOptions` cannot carry an access list, so a new file takes its folder's:
/// every folder that holds a secret is closed by `close_dir_to_others` or
/// `make_dir_private` first, and a file made inside it inherits that.
#[cfg(windows)]
pub fn owner_only(opts: &mut OpenOptions) -> &mut OpenOptions {
    opts
}

/// `opts` fails on a symlink instead of following it.
#[cfg(unix)]
pub fn refuse_symlink(opts: &mut OpenOptions) -> &mut OpenOptions {
    use std::os::unix::fs::OpenOptionsExt;
    opts.custom_flags(libc::O_NOFOLLOW)
}

/// `create_new` already fails on a link that is there, and a link is not
/// followed by the open of a new name.
#[cfg(windows)]
pub fn refuse_symlink(opts: &mut OpenOptions) -> &mut OpenOptions {
    opts
}

/// Which file `path` is, as the disk sees it: the device and the file on it.
/// Two paths that give the same id are one file.
#[cfg(unix)]
pub fn file_id(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(path).ok()?;
    Some((meta.dev(), meta.ino()))
}

#[cfg(windows)]
pub fn file_id(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS,
    };
    // Backup semantics opens a folder too.
    let file = OpenOptions::new().read(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path).ok()?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle is open for as long as `file` lives, and `info` is
    // the size the call writes.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return None;
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Some((u64::from(info.dwVolumeSerialNumber), index))
}

/// When the file at `path` came to this disk, in seconds since the epoch. A
/// copy keeps its source's modification time, so this is the disk's own: the
/// change time on Unix, the creation time on Windows.
#[cfg(unix)]
pub fn added_secs(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(path).ok()?;
    u64::try_from(meta.ctime()).ok()
}

#[cfg(windows)]
pub fn added_secs(path: &Path) -> Option<u64> {
    let meta = fs::symlink_metadata(path).ok()?;
    let made = meta.created().ok()?;
    Some(made.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs())
}

/// Read up to `buf.len()` bytes at `offset`, without moving the file's own
/// position.
#[cfg(unix)]
pub fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::os::unix::fs::FileExt;
    file.read_at(buf, offset)
}

#[cfg(windows)]
pub fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::os::windows::fs::FileExt;
    file.seek_read(buf, offset)
}

/// The file is one a program can be run from. Windows has no such bit, and
/// runs a file by its name's ending.
#[cfg(unix)]
pub fn is_executable(meta: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.mode() & 0o111 != 0
}

#[cfg(windows)]
pub fn is_executable(_meta: &Metadata) -> bool {
    false
}

/// Someone other than this user (and the system) can change `meta`'s file or
/// folder. A link is the user's to point, and goes by its target.
#[cfg(unix)]
pub fn changeable_by_others(_path: &Path, meta: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    let me = unsafe { libc::getuid() };
    if meta.uid() != me && meta.uid() != 0 {
        return true;
    }
    if meta.file_type().is_symlink() {
        return false;
    }
    let mode = meta.mode();
    // Group "staff" is every user here: a group write is anyone's.
    let shared = mode & 0o022 != 0;
    // `/tmp`: anyone adds to it, but only its owner changes what is there.
    let sticky_root = meta.is_dir() && mode & 0o1000 != 0 && meta.uid() == 0;
    shared && !sticky_root
}

/// Windows keeps this in access lists (`acl`). A link is the user's to point,
/// as on Unix. When the list cannot be read, the answer is yes: this guards
/// what Crew runs with a password, so a doubt refuses.
#[cfg(windows)]
pub fn changeable_by_others(path: &Path, meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return false;
    }
    super::acl::changeable_by_others(path, meta.is_dir()).unwrap_or(true)
}
