use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Storage::FileSystem::{
    MOVEFILE_WRITE_THROUGH, MoveFileExW, REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW,
};
use windows::core::PCWSTR;

/// Puts `tmp` in place of `target` in one step, keeping the previous `target` as
/// `backup`. When `target` doesn't exist yet, `tmp` is moved there instead.
pub fn replace_file(tmp: &Path, target: &Path, backup: &Path) -> io::Result<()> {
    let tmp_w = wide(tmp);
    let target_w = wide(target);
    let result = if target.try_exists()? {
        // ReplaceFileW won't overwrite an existing backup reliably, so clear it first.
        match std::fs::remove_file(backup) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let backup_w = wide(backup);
        // SAFETY: the three buffers are NUL-terminated UTF-16 that live until the call
        // returns; the exclude and reserved pointers are null, as the API requires.
        unsafe {
            ReplaceFileW(
                PCWSTR(target_w.as_ptr()),
                PCWSTR(tmp_w.as_ptr()),
                PCWSTR(backup_w.as_ptr()),
                REPLACEFILE_IGNORE_MERGE_ERRORS,
                None,
                None,
            )
        }
    } else {
        // SAFETY: both buffers are NUL-terminated UTF-16 that live until the call returns.
        unsafe {
            MoveFileExW(
                PCWSTR(tmp_w.as_ptr()),
                PCWSTR(target_w.as_ptr()),
                MOVEFILE_WRITE_THROUGH,
            )
        }
    };
    // windows-result unwraps HRESULT_FROM_WIN32, so kind() still sees NotFound,
    // PermissionDenied and the sharing violations IpcError calls "in use".
    result.map_err(io::Error::from)
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn paths(d: &tempfile::TempDir) -> (PathBuf, PathBuf, PathBuf) {
        (
            d.path().join("a.toml"),
            d.path().join("a.toml.tmp"),
            d.path().join("a.toml.bak"),
        )
    }

    #[test]
    fn replaces_existing_and_keeps_backup() {
        let d = tempfile::tempdir().unwrap();
        let (t, tmp, bak) = paths(&d);
        std::fs::write(&t, "old").unwrap();
        std::fs::write(&tmp, "new").unwrap();
        replace_file(&tmp, &t, &bak).unwrap();
        assert_eq!(std::fs::read_to_string(&t).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), "old");
        assert!(!tmp.exists());
    }

    #[test]
    fn moves_when_target_missing() {
        let d = tempfile::tempdir().unwrap();
        let (t, tmp, bak) = paths(&d);
        std::fs::write(&tmp, "new").unwrap();
        replace_file(&tmp, &t, &bak).unwrap();
        assert_eq!(std::fs::read_to_string(&t).unwrap(), "new");
        assert!(!bak.exists());
        assert!(!tmp.exists());
    }

    #[test]
    fn overwrites_an_older_backup() {
        let d = tempfile::tempdir().unwrap();
        let (t, tmp, bak) = paths(&d);
        std::fs::write(&t, "old").unwrap();
        std::fs::write(&tmp, "new").unwrap();
        std::fs::write(&bak, "older").unwrap();
        replace_file(&tmp, &t, &bak).unwrap();
        assert_eq!(std::fs::read_to_string(&t).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), "old");
    }

    #[test]
    fn failures_keep_their_win32_meaning() {
        let d = tempfile::tempdir().unwrap();
        let (t, tmp, bak) = paths(&d);
        let e = replace_file(&tmp, &t, &bak).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
        assert_eq!(e.raw_os_error(), Some(2)); // ERROR_FILE_NOT_FOUND, not its HRESULT
    }
}
