//! Who may change a file or folder on Windows, read from its access list.
//!
//! Crew signs in to a site with a password through a node, a Playwright and
//! a browser it found on the disk, and runs them only if nobody else could
//! have swapped them since the user allowed them (`secret_login`). On Unix
//! that is the owner and the mode bits. Here it is the owner and the DACL:
//!
//! * The owner is this user, `SYSTEM`, `Administrators` or `TrustedInstaller`
//!   (the Windows counterparts of "me or root"). Anyone else owns it, and
//!   owns the right to rewrite its list: changeable.
//! * No DACL at all lets everyone do everything: changeable.
//! * Each entry that **allows** something to a trustee other than those four
//!   (and this user) is changeable when it allows writing, deleting, or
//!   rewriting the list or the owner. Entries that only deny are ignored, so
//!   a deny can only make this answer "changeable" more, never less.
//! * An entry kept for children only (`INHERIT_ONLY_ACE`) does not apply to
//!   the folder itself, and is left to the children's own check.
//! * A folder others may only *add to* (`C:\` lets every signed-in user make
//!   a folder there) is not changeable, the way `/tmp` is not on Unix: what
//!   is already inside is not theirs to replace. A file has no such case.
//! * A kind of entry this does not read (conditional, object) counts as
//!   allowing, and a list that cannot be read counts as changeable: the
//!   check refuses when in doubt.

use std::ffi::c_void;
use std::io;
use std::path::Path;

use windows_sys::Win32::Foundation::{LocalFree, ERROR_INVALID_DATA, ERROR_SUCCESS};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW,
    SetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    AclSizeInformation, GetAce, GetAclInformation, GetSecurityDescriptorDacl, ACE_HEADER, ACL, ACL_SIZE_INFORMATION,
    DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, TOKEN_USER,
};

use super::ipc::windows::{my_user, wide};

const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
/// `ACCESS_ALLOWED_CALLBACK_ACE_TYPE` has the same start as the plain entry.
const ACCESS_ALLOWED_CALLBACK_ACE_TYPE: u8 = 9;
/// Allowing entry types for objects and conditional objects: not read.
const ACCESS_ALLOWED_OBJECT_ACE_TYPE: u8 = 5;
const ACCESS_ALLOWED_CALLBACK_OBJECT_ACE_TYPE: u8 = 11;
const INHERIT_ONLY_ACE: u8 = 0x08;

const FILE_WRITE_DATA: u32 = 0x0002; // a folder: add a file
const FILE_APPEND_DATA: u32 = 0x0004; // a folder: add a folder
const FILE_DELETE_CHILD: u32 = 0x0040;
const DELETE: u32 = 0x0001_0000;
const WRITE_DAC: u32 = 0x0004_0000;
const WRITE_OWNER: u32 = 0x0008_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_ALL: u32 = 0x1000_0000;

/// What changes a file.
const FILE_CHANGES: u32 = FILE_WRITE_DATA | FILE_APPEND_DATA | DELETE | WRITE_DAC | WRITE_OWNER | GENERIC_WRITE | GENERIC_ALL;
/// What changes or replaces what is in a folder, or the folder itself.
/// Adding a file or a folder is left out on purpose.
const DIR_CHANGES: u32 = FILE_DELETE_CHILD | DELETE | WRITE_DAC | WRITE_OWNER | GENERIC_WRITE | GENERIC_ALL;

/// `SYSTEM`, `Administrators`, `TrustedInstaller` and `CREATOR OWNER`.
const TRUSTED: [&str; 4] = [
    "S-1-5-18",
    "S-1-5-32-544",
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
    "S-1-3-0",
];

/// A SID as the text `S-1-5-…`, or `None` when it cannot be made.
fn sid_text(sid: *mut c_void) -> Option<String> {
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: `sid` is a valid SID the caller got from the system; `text` is
    // a `LocalAlloc`ed string, freed below.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return None;
    }
    // SAFETY: the string is NUL-ended.
    let out = unsafe {
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        s
    };
    Some(out)
}

/// Whether `path` (a folder when `is_dir`) can be changed by someone other
/// than this user and the system. `Err` when its list cannot be read.
pub fn changeable_by_others(path: &Path, is_dir: bool) -> io::Result<bool> {
    others_hold(path, is_dir, if is_dir { DIR_CHANGES } else { FILE_CHANGES }, false)
}

/// Whether anyone other than this user and the system holds any right on
/// `path`, a read included. `Err` when its list cannot be read.
pub fn open_to_others(path: &Path, is_dir: bool) -> io::Result<bool> {
    others_hold(path, is_dir, u32::MAX, true)
}

/// Whether the list of `path` gives a trustee other than this user and the
/// system any of `changes` (and not only through an entry for children when
/// `inherit_only_counts` is off). A foreign owner or no list at all always do.
fn others_hold(path: &Path, is_dir: bool, changes: u32, inherit_only_counts: bool) -> io::Result<bool> {
    let me = my_user()?;
    // SAFETY: `me` came from `token_user`, so it starts with a `TOKEN_USER`
    // whose SID points into the same buffer.
    let me = sid_text(unsafe { (*(me.as_ptr().cast::<TOKEN_USER>())).User.Sid })
        .ok_or_else(io::Error::last_os_error)?;
    let trusted = |sid: *mut c_void| sid_text(sid).is_some_and(|s| s == me || TRUSTED.contains(&s.as_str()));

    let name = wide(path);
    let mut owner: *mut c_void = std::ptr::null_mut();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut sd: *mut c_void = std::ptr::null_mut();
    // SAFETY: `name` is NUL-ended; `owner` and `dacl` point into `sd`, which
    // is `LocalAlloc`ed and freed below.
    let rc = unsafe {
        GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    let answer = (|| {
        if owner.is_null() || !trusted(owner) {
            return Ok(true);
        }
        if dacl.is_null() {
            return Ok(true);
        }
        let mut info: ACL_SIZE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: `info` is the size the call writes, `dacl` is a valid list.
        let ok = unsafe {
            GetAclInformation(
                dacl,
                (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let _ = is_dir;
        for i in 0..info.AceCount {
            let mut ace: *mut c_void = std::ptr::null_mut();
            // SAFETY: `i` is below the count, and `ace` points into `dacl`.
            if unsafe { GetAce(dacl, i, &mut ace) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: every entry starts with its header.
            let header = unsafe { *(ace as *const ACE_HEADER) };
            match header.AceType {
                ACCESS_ALLOWED_ACE_TYPE | ACCESS_ALLOWED_CALLBACK_ACE_TYPE => {}
                ACCESS_ALLOWED_OBJECT_ACE_TYPE | ACCESS_ALLOWED_CALLBACK_OBJECT_ACE_TYPE => return Ok(true),
                _ => continue,
            }
            if header.AceFlags & INHERIT_ONLY_ACE != 0 && !inherit_only_counts {
                continue;
            }
            // SAFETY: after the header comes the mask, then the SID, in both
            // entry types read here.
            let (mask, sid) = unsafe {
                let mask = *((ace as *const u8).add(std::mem::size_of::<ACE_HEADER>()) as *const u32);
                let sid = (ace as *mut u8).add(std::mem::size_of::<ACE_HEADER>() + 4) as *mut c_void;
                (mask, sid)
            };
            if mask & changes != 0 && !trusted(sid) {
                return Ok(true);
            }
        }
        Ok(false)
    })();
    // SAFETY: allocated by the call above, freed once.
    unsafe { LocalFree(sd) };
    answer
}

/// `path` (a folder when `is_dir`) given to this user and the system alone:
/// a list of its own that no parent's can add to (`PROTECTED`), so what a
/// folder inherited (`Users`, `Authenticated Users`) is cut off. A folder's
/// entries are for what is inside too, and the system pushes them down to
/// what is there. Nothing is done when `path` is already closed, so the usual
/// profile folder, which only this user, `SYSTEM` and `Administrators`
/// reach, is not rewritten.
pub fn make_private(path: &Path, is_dir: bool) -> io::Result<()> {
    if !open_to_others(path, is_dir)? {
        return Ok(());
    }
    let me = my_user()?;
    // SAFETY: as in `others_hold`.
    let me = sid_text(unsafe { (*(me.as_ptr().cast::<TOKEN_USER>())).User.Sid }).ok_or_else(io::Error::last_os_error)?;
    let flags = if is_dir { "OICI" } else { "" };
    let sddl = wide(format!("D:P(A;{flags};FA;;;{me})(A;{flags};FA;;;SY)"));
    set_list(path, &sddl)
}

/// Give `path` exactly the list `sddl` says, with no inheriting.
fn set_list(path: &Path, sddl: &[u16]) -> io::Result<()> {
    let mut sd: *mut c_void = std::ptr::null_mut();
    // SAFETY: `sddl` is NUL-ended; `sd` is `LocalAlloc`ed and freed below.
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut present = 0;
    let mut defaulted = 0;
    let mut dacl: *mut ACL = std::ptr::null_mut();
    // SAFETY: `sd` was just made; `dacl` points into it.
    let got = unsafe { GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) };
    let rc = if got == 0 || present == 0 || dacl.is_null() {
        // Never fall through to a NULL list, which gives everyone everything.
        ERROR_INVALID_DATA
    } else {
        let name = wide(path);
        // SAFETY: `name` is NUL-ended, and `dacl` stays valid until `LocalFree`.
        unsafe {
            SetNamedSecurityInfoW(
                name.as_ptr() as *mut u16,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                dacl,
                std::ptr::null_mut(),
            )
        }
    };
    // SAFETY: allocated above, freed once.
    unsafe { LocalFree(sd) };
    if rc != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn my_sid() -> String {
        let me = my_user().unwrap();
        sid_text(unsafe { (*(me.as_ptr().cast::<TOKEN_USER>())).User.Sid }).unwrap()
    }

    fn set_list(path: &Path, sddl: &str) {
        super::set_list(path, &wide(sddl)).unwrap();
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("crew-acl-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_file_only_this_user_and_the_system_can_change_is_not_changeable() {
        let dir = scratch("mine");
        let file = dir.join("tool.js");
        fs::write(&file, "x").unwrap();
        let me = my_sid();
        set_list(&file, &format!("D:P(A;;FA;;;{me})(A;;FA;;;SY)(A;;FA;;;BA)"));
        assert!(!changeable_by_others(&file, false).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_another_trustee_may_write_is_changeable_but_reading_it_is_not() {
        let dir = scratch("everyone");
        let file = dir.join("tool.js");
        fs::write(&file, "x").unwrap();
        let me = my_sid();
        // Everyone may read and run it.
        set_list(&file, &format!("D:P(A;;FA;;;{me})(A;;FRFX;;;WD)"));
        assert!(!changeable_by_others(&file, false).unwrap(), "reading is not changing");
        // Everyone may write it.
        set_list(&file, &format!("D:P(A;;FA;;;{me})(A;;FW;;;WD)"));
        assert!(changeable_by_others(&file, false).unwrap());
        // Users may take it over, or delete it.
        set_list(&file, &format!("D:P(A;;FA;;;{me})(A;;WO;;;BU)"));
        assert!(changeable_by_others(&file, false).unwrap(), "owner right");
        set_list(&file, &format!("D:P(A;;FA;;;{me})(A;;SD;;;AU)"));
        assert!(changeable_by_others(&file, false).unwrap(), "delete");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_others_may_only_add_to_is_not_changeable_but_one_they_may_empty_is() {
        let dir = scratch("folder");
        let me = my_sid();
        // Add a file or a folder: like a sticky `/tmp`.
        set_list(&dir, &format!("D:P(A;;FA;;;{me})(A;;0x6;;;AU)"));
        assert!(!changeable_by_others(&dir, true).unwrap());
        // Delete what is inside.
        set_list(&dir, &format!("D:P(A;;FA;;;{me})(A;;0x40;;;AU)"));
        assert!(changeable_by_others(&dir, true).unwrap());
        // Full control, but only for what is made inside later: not this folder's.
        set_list(&dir, &format!("D:P(A;;FA;;;{me})(A;OICIIO;FA;;;AU)"));
        assert!(!changeable_by_others(&dir, true).unwrap(), "inherit-only entries are the children's");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_list_that_allows_everyone_is_changeable_and_a_missing_one_is_an_error() {
        let dir = scratch("null");
        let file = dir.join("tool.js");
        fs::write(&file, "x").unwrap();
        // A NULL list gives everyone everything.
        let name = wide(&file);
        // SAFETY: a NULL list is a valid thing to set, and `name` is NUL-ended.
        let rc = unsafe {
            SetNamedSecurityInfoW(
                name.as_ptr() as *mut u16,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        assert_eq!(rc, ERROR_SUCCESS);
        assert!(changeable_by_others(&file, false).unwrap());
        assert!(changeable_by_others(&dir.join("not-there"), false).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn making_a_folder_private_closes_it_and_what_is_inside() {
        let dir = scratch("private");
        let me = my_sid();
        let inner = dir.join("key.bin");
        fs::write(&inner, "x").unwrap();
        // Open to every signed-in user, and inherited by the file.
        set_list(&dir, &format!("D:P(A;OICI;FA;;;{me})(A;OICI;FR;;;AU)"));
        assert!(open_to_others(&dir, true).unwrap());
        make_private(&dir, true).unwrap();
        assert!(!open_to_others(&dir, true).unwrap());
        assert!(!open_to_others(&inner, false).unwrap(), "what was inside follows");
        // The owner still reads it.
        assert_eq!(fs::read(&inner).unwrap(), b"x");
        // Closed already: nothing to do, and no error.
        make_private(&dir, true).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn making_a_file_private_cuts_off_what_it_inherited() {
        let dir = scratch("privfile");
        let me = my_sid();
        let file = dir.join("tls.key");
        fs::write(&file, "x").unwrap();
        set_list(&file, &format!("D:P(A;;FA;;;{me})(A;;FR;;;BU)"));
        assert!(open_to_others(&file, false).unwrap());
        make_private(&file, false).unwrap();
        assert!(!open_to_others(&file, false).unwrap());
        assert_eq!(fs::read(&file).unwrap(), b"x");
        assert!(make_private(&dir.join("not-there"), false).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
