use std::fs::OpenOptions;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, Prefix};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdInfo, GetFileInformationByHandleEx,
    MOVEFILE_WRITE_THROUGH, MoveFileExW, REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW,
};
use windows::core::PCWSTR;

/// Puts `tmp` in place of `target` in one step, keeping the previous `target` as
/// `backup`. When `target` doesn't exist yet, `tmp` is moved there instead.
pub fn replace_file(tmp: &Path, target: &Path, backup: &Path) -> io::Result<()> {
    let tmp_w = wide(tmp)?;
    let target_w = wide(target)?;
    let result = if target.try_exists()? {
        // ReplaceFileW won't overwrite an existing backup reliably, so clear it first.
        match std::fs::remove_file(backup) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let backup_w = wide(backup)?;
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

/// The file's id on its volume (`GetFileInformationByHandleEx` with `FileIdInfo`): the
/// same through renames and moves within the volume, unlike every other file's there.
/// Works for folders too.
pub fn file_id(path: &Path) -> io::Result<u128> {
    file_identity(path).map(|(_, id)| id)
}

/// The file's volume serial and its id there: what names it on this PC, through a
/// junction or a symbolic link as well (a walk's loop check). Works for folders too.
pub fn file_identity(path: &Path) -> io::Result<(u64, u128)> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)?;
    let mut info = FILE_ID_INFO::default();
    // SAFETY: `file` stays open through the call; `info` is a local of the type FileIdInfo
    // names, passed with its size.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    }
    .map_err(io::Error::from)?;
    Ok((
        info.VolumeSerialNumber,
        u128::from_le_bytes(info.FileId.Identifier),
    ))
}

/// NUL-terminated UTF-16 in `\\?\` form, which lifts the 260-character MAX_PATH limit
/// as std::fs does. That form also turns off Windows' clean-up of `.`, `..` and `/`,
/// so the path is made absolute and normalised first.
pub(crate) fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let absolute = std::path::absolute(path)?;
    let units: Vec<u16> = absolute.as_os_str().encode_wide().collect();
    let mut out: Vec<u16> = match absolute.components().next() {
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)) => {
            r"\\?\".encode_utf16().chain(units).collect()
        }
        // \\server\share\… becomes \\?\UNC\server\share\…
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..)) => r"\\?\UNC\"
            .encode_utf16()
            .chain(units.into_iter().skip(2))
            .collect(),
        // Already verbatim, or a device path such as \\.\pipe\x.
        _ => units,
    };
    out.push(0);
    Ok(out)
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

    /// A folder whose path is longer than MAX_PATH (260), where only `\\?\` paths work.
    fn deep_dir(d: &tempfile::TempDir) -> PathBuf {
        let mut dir = d.path().to_path_buf();
        while dir.as_os_str().len() <= 300 {
            dir.push("a-folder-name-that-makes-the-path-long");
        }
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn replaces_past_max_path() {
        let d = tempfile::tempdir().unwrap();
        let dir = deep_dir(&d);
        let (t, tmp, bak) = (
            dir.join("a.toml"),
            dir.join("a.toml.tmp"),
            dir.join("a.toml.bak"),
        );
        std::fs::write(&t, "old").unwrap();
        std::fs::write(&tmp, "new").unwrap();
        replace_file(&tmp, &t, &bak).unwrap();
        assert_eq!(std::fs::read_to_string(&t).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), "old");
    }

    #[test]
    fn moves_past_max_path() {
        let d = tempfile::tempdir().unwrap();
        let dir = deep_dir(&d);
        let (t, tmp, bak) = (
            dir.join("a.toml"),
            dir.join("a.toml.tmp"),
            dir.join("a.toml.bak"),
        );
        std::fs::write(&tmp, "new").unwrap();
        replace_file(&tmp, &t, &bak).unwrap();
        assert_eq!(std::fs::read_to_string(&t).unwrap(), "new");
    }

    #[test]
    fn network_paths_get_the_unc_form() {
        let w = wide(Path::new(r"\\server\share\files\config.toml")).unwrap();
        assert_eq!(
            String::from_utf16(&w[..w.len() - 1]).unwrap(),
            r"\\?\UNC\server\share\files\config.toml"
        );
    }

    #[test]
    fn a_file_keeps_its_id_when_renamed_and_another_file_has_another() {
        let d = tempfile::tempdir().unwrap();
        let (a, b, c) = (d.path().join("a"), d.path().join("b"), d.path().join("c"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        let id = file_id(&a).unwrap();
        assert_ne!(id, file_id(&b).unwrap());
        std::fs::rename(&a, &c).unwrap();
        assert_eq!(file_id(&c).unwrap(), id);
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
