//! Windows Credential Manager (DESIGN 11 "Secrets"): generic credentials under targets
//! Files names exactly. A secret is kept as UTF-16 text, as Windows' own Credential
//! Manager dialog writes one, so a password changed there reads back here.

use std::io;

use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows_core::{PCWSTR, PWSTR};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn is_not_found(e: &windows_core::Error) -> bool {
    e.code() == ERROR_NOT_FOUND.to_hresult()
}

/// Writes `secret` under `target` for `user`, replacing what was there.
pub fn cred_write(target: &str, user: &str, secret: &str) -> io::Result<()> {
    let mut target_w = wide(target);
    let mut user_w = wide(user);
    let mut blob: Vec<u8> = secret.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let size = u32::try_from(blob.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the secret is too long"))?;
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target_w.as_mut_ptr()),
        UserName: PWSTR(user_w.as_mut_ptr()),
        CredentialBlobSize: size,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: every pointer in `credential` points into a buffer above that outlives the
    // call, and CredWriteW copies what it keeps.
    let written = unsafe { CredWriteW(&credential, 0) };
    // Our copy of the secret goes as soon as Windows has its own.
    blob.fill(0);
    written.map_err(io::Error::from)
}

/// The secret kept under `target`; None when there is none.
pub fn cred_read(target: &str) -> io::Result<Option<String>> {
    let target_w = wide(target);
    let mut found: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: the target is NUL-terminated and lives for the call; on success Windows
    // hands back one allocation, freed below.
    let read = unsafe {
        CredReadW(
            PCWSTR(target_w.as_ptr()),
            CRED_TYPE_GENERIC,
            None,
            &mut found,
        )
    };
    if let Err(e) = read {
        return if is_not_found(&e) {
            Ok(None)
        } else {
            Err(io::Error::from(e))
        };
    }
    // SAFETY: CredReadW succeeded, so `found` points to a CREDENTIALW whose blob holds
    // CredentialBlobSize bytes; both stay valid until CredFree, after the last read.
    let text = unsafe {
        let credential = &*found;
        let bytes: &[u8] = if credential.CredentialBlob.is_null() {
            &[]
        } else {
            std::slice::from_raw_parts(
                credential.CredentialBlob,
                credential.CredentialBlobSize as usize,
            )
        };
        let mut units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        let text = String::from_utf16_lossy(&units);
        units.fill(0);
        CredFree(found.cast());
        text
    };
    Ok(Some(text))
}

/// Removes `target`'s secret; false when there was none.
pub fn cred_delete(target: &str) -> io::Result<bool> {
    let target_w = wide(target);
    // SAFETY: the target is NUL-terminated and lives for the call.
    match unsafe { CredDeleteW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Ok(()) => Ok(true),
        Err(e) if is_not_found(&e) => Ok(false),
        Err(e) => Err(io::Error::from(e)),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    /// A target no real entry can have: the app id, `.test.` and this run's own part.
    fn test_target() -> String {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        format!(
            "io.github.thejaydenproject.files.test.{}.{nanos}",
            std::process::id()
        )
    }

    #[test]
    fn a_secret_round_trips_and_deletes() {
        let target = test_target();
        assert_eq!(cred_read(&target).unwrap(), None);
        cred_write(&target, "tester", "pässwörd ✓ 1").unwrap();
        assert_eq!(cred_read(&target).unwrap().as_deref(), Some("pässwörd ✓ 1"));
        // Writing again replaces it.
        cred_write(&target, "tester", "second").unwrap();
        assert_eq!(cred_read(&target).unwrap().as_deref(), Some("second"));
        assert!(cred_delete(&target).unwrap());
        assert_eq!(cred_read(&target).unwrap(), None);
        assert!(!cred_delete(&target).unwrap(), "gone already");
    }
}
