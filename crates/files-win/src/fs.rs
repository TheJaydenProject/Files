use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf, Prefix};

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

/// `path` in `\\?\` form (`\\?\C:\x`, `\\?\UNC\server\share\x`), so Windows takes every
/// name in it as written (B-19): a plain path loses a trailing dot or space and reads
/// `nul` or `con.txt` as a device, reaching another file or none. The path is made
/// absolute and its `.`, `..` and `/` resolved here, as that form doesn't, without
/// GetFullPathNameW, which would drop those names' dots and spaces. A path already in
/// that form, or a device path (`\\.\pipe\x`), stays as it is.
pub fn verbatim(path: &Path) -> PathBuf {
    let prefix = match path.components().next() {
        Some(Component::Prefix(p)) => Some(p.kind()),
        _ => None,
    };
    if prefix.is_some_and(|p| p.is_verbatim() || matches!(p, Prefix::DeviceNS(_))) {
        return path.to_path_buf();
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else if prefix.is_none() && !path.has_root() && !path.as_os_str().is_empty() {
        // Joined to the current folder as written.
        match std::env::current_dir() {
            Ok(here) => here.join(path),
            Err(_) => return path.to_path_buf(),
        }
    } else {
        // `C:x` and `\x` need Windows to say which folder they mean.
        match std::path::absolute(path) {
            Ok(absolute) => absolute,
            Err(_) => return path.to_path_buf(),
        }
    };
    let mut out = OsString::new();
    let mut names: Vec<&OsStr> = Vec::new();
    for part in absolute.components() {
        match part {
            Component::Prefix(p) => match p.kind() {
                Prefix::Disk(_) => {
                    out.push(r"\\?\");
                    out.push(p.as_os_str());
                }
                Prefix::UNC(server, share) => {
                    out.push(r"\\?\UNC\");
                    out.push(server);
                    out.push(r"\");
                    out.push(share);
                }
                // Absolute paths have one of the two above.
                _ => return absolute.clone(),
            },
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir => {
                names.pop();
            }
            Component::Normal(name) => names.push(name),
        }
    }
    if names.is_empty() {
        // `\\?\C:` alone names the volume, not its root folder.
        out.push(r"\");
    }
    for name in names {
        out.push(r"\");
        out.push(name);
    }
    PathBuf::from(out)
}

/// `path` without the `\\?\` form, as the shell's parsing names and programs take it:
/// `C:\x` for `\\?\C:\x`, `\\server\share` for `\\?\UNC\server\share`.
pub fn plain(path: &Path) -> PathBuf {
    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    let unc: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
    let disk: Vec<u16> = r"\\?\".encode_utf16().collect();
    let kept: Vec<u16> = if let Some(rest) = units.strip_prefix(unc.as_slice()) {
        r"\\".encode_utf16().chain(rest.iter().copied()).collect()
    } else if let Some(rest) = units.strip_prefix(disk.as_slice()) {
        rest.to_vec()
    } else {
        units
    };
    PathBuf::from(OsString::from_wide(&kept))
}

/// NUL-terminated UTF-16 in `\\?\` form (`verbatim`), which lifts the 260-character
/// MAX_PATH limit as std::fs does and reaches every name as written.
pub(crate) fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let mut out: Vec<u16> = verbatim(path).as_os_str().encode_wide().collect();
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
    fn verbatim_keeps_the_names_plain_paths_lose() {
        let v = |p: &str| verbatim(Path::new(p)).display().to_string();
        // A trailing dot or space and a device name stay part of the name (B-19).
        assert_eq!(v(r"C:\x\a."), r"\\?\C:\x\a.");
        assert_eq!(v(r"C:\x\b "), r"\\?\C:\x\b ");
        assert_eq!(v(r"C:\x\nul"), r"\\?\C:\x\nul");
        assert_eq!(v(r"C:\x.\con.txt"), r"\\?\C:\x.\con.txt");
        // `.`, `..` and `/` read as Windows reads them, without its clean-up of names.
        assert_eq!(v(r"C:\x\.\y\..\z"), r"\\?\C:\x\z");
        assert_eq!(v("C:/x/y"), r"\\?\C:\x\y");
        assert_eq!(v(r"C:\.."), r"\\?\C:\");
        assert_eq!(v(r"C:\"), r"\\?\C:\");
        assert_eq!(v(r"\\server\share\a."), r"\\?\UNC\server\share\a.");
        // Already verbatim, or a device: as it is.
        assert_eq!(v(r"\\?\C:\x\a."), r"\\?\C:\x\a.");
        assert_eq!(v(r"\\.\pipe\x"), r"\\.\pipe\x");
    }

    #[test]
    fn plain_is_the_form_the_shell_takes() {
        let p = |s: &str| plain(Path::new(s)).display().to_string();
        assert_eq!(p(r"\\?\C:\x\a.txt"), r"C:\x\a.txt");
        assert_eq!(p(r"\\?\UNC\server\share\a"), r"\\server\share\a");
        assert_eq!(p(r"C:\x"), r"C:\x");
        assert_eq!(p(r"\\server\share"), r"\\server\share");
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
