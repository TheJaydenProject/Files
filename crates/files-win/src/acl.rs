//! Files only this user may open (DESIGN 8.1: "link.key: file ACL grants only you"), and
//! a file's access list read back, so a test can prove it.

use std::fs::File;
use std::io;
use std::iter::once;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::path::Path;

use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, GetAce, PSECURITY_DESCRIPTOR,
    PSID, SECURITY_ATTRIBUTES,
};
use windows::Win32::Storage::FileSystem::{
    CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE,
};
use windows_core::{PCWSTR, PWSTR};

use crate::process::user_sid;

/// ACCESS_ALLOWED_ACE_TYPE and ACCESS_DENIED_ACE_TYPE: both put the SID at `SidStart`.
const ALLOWED: u8 = 0;
const DENIED: u8 = 1;

/// One entry of a file's access list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AceEntry {
    /// Whose entry it is (`S-1-5-21-…`).
    pub sid: String,
    /// It allows (else denies) `mask`.
    pub allows: bool,
    pub mask: u32,
}

/// A security descriptor made from SDDL, freed when dropped.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated for LocalFree by the call that made it, freed once here.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0.0)));
        }
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(once(0)).collect()
}

/// Makes the new file `path`, open for writing, whose access list grants this user full
/// access and nobody else anything: nothing is inherited from its folder. A file that is
/// there already is never touched (`AlreadyExists`).
pub fn create_private_file(path: &Path) -> io::Result<File> {
    // A protected DACL (P): full file access (FA) for this user alone.
    let sddl: Vec<u16> = format!("D:P(A;;FA;;;{})", user_sid()?)
        .encode_utf16()
        .chain(once(0))
        .collect();
    let mut raw = PSECURITY_DESCRIPTOR::default();
    // SAFETY: `sddl` is NUL-terminated; the descriptor is written through a valid pointer
    // and freed by `Descriptor`.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut raw,
            None,
        )
    }?;
    let descriptor = Descriptor(raw);
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0.0,
        bInheritHandle: false.into(),
    };
    let name = wide(path);
    // SAFETY: `name` and `attributes` (with the descriptor it points at) outlive the call.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            Some(&raw const attributes),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .map_err(io::Error::from)?;
    // SAFETY: a fresh, valid handle, owned from here by the File.
    Ok(unsafe { File::from_raw_handle(handle.0) })
}

/// The entries of `path`'s access list (its DACL), in order: allow and deny entries; any
/// other kind is left out.
pub fn dacl_entries(path: &Path) -> io::Result<Vec<AceEntry>> {
    let name = wide(path);
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut raw = PSECURITY_DESCRIPTOR::default();
    // SAFETY: `name` is NUL-terminated; the DACL points into the descriptor written
    // through `raw`, which `Descriptor` frees after the last read below.
    let status = unsafe {
        GetNamedSecurityInfoW(
            PCWSTR(name.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&raw mut dacl),
            None,
            &raw mut raw,
        )
    };
    if status.0 != 0 {
        return Err(io::Error::from_raw_os_error(status.0 as i32));
    }
    let descriptor = Descriptor(raw);
    let mut entries = Vec::new();
    if dacl.is_null() {
        // No DACL at all lets everyone in: not a private file, and said as nothing here.
        drop(descriptor);
        return Ok(entries);
    }
    // SAFETY: GetNamedSecurityInfoW succeeded, so `dacl` points at a valid ACL inside the
    // descriptor, alive until `descriptor` drops at the end of this function.
    let count = unsafe { (*dacl).AceCount };
    for index in 0..u32::from(count) {
        let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: `index` is below the ACL's count; the ACE stays inside the descriptor.
        unsafe { GetAce(dacl, index, &raw mut ace) }?;
        // SAFETY: every ACE starts with an ACE_HEADER.
        let header = unsafe { &*ace.cast::<ACE_HEADER>() };
        if header.AceType != ALLOWED && header.AceType != DENIED {
            continue;
        }
        // SAFETY: allow and deny ACEs share ACCESS_ALLOWED_ACE's layout, the SID starting
        // at SidStart inside the ACE.
        let (mask, sid) = unsafe {
            let entry = &*ace.cast::<ACCESS_ALLOWED_ACE>();
            (
                entry.Mask,
                PSID((&raw const entry.SidStart).cast_mut().cast()),
            )
        };
        entries.push(AceEntry {
            sid: sid_text(sid)?,
            allows: header.AceType == ALLOWED,
            mask,
        });
    }
    drop(descriptor);
    Ok(entries)
}

/// `sid` as text (`S-1-5-…`).
fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = PWSTR::null();
    // SAFETY: `sid` points at a valid SID for the call; the string is LocalFree'd below.
    unsafe { ConvertSidToStringSidW(sid, &mut text) }?;
    // SAFETY: ConvertSidToStringSidW wrote a NUL-terminated string.
    let written = unsafe { text.to_string() }.map_err(io::Error::other);
    // SAFETY: the string was allocated by ConvertSidToStringSidW for LocalFree.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
    }
    written
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn a_private_file_grants_this_user_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("private.bin");
        let mut file = create_private_file(&path).unwrap();
        file.write_all(b"secret").unwrap();
        drop(file);
        let entries = dacl_entries(&path).unwrap();
        assert_eq!(entries.len(), 1, "{entries:?}");
        assert_eq!(entries[0].sid, crate::user_sid().unwrap());
        assert!(entries[0].allows);
        // Nothing inherited from the folder: no Administrators, no SYSTEM.
        assert!(
            !entries
                .iter()
                .any(|e| e.sid == "S-1-5-18" || e.sid == "S-1-5-32-544")
        );
        // It is never made over a file that is there already.
        let again = create_private_file(&path).expect_err("refused");
        assert_eq!(again.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"secret");
    }
}
