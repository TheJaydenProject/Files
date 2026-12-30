//! What a copy checks before the first byte moves (DESIGN 9.2): free space, and whether a
//! move is one rename within a volume.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::NO_ERROR;
use windows::Win32::NetworkManagement::WNet::WNetGetConnectionW;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumeNameForVolumeMountPointW};
use windows::core::{PCWSTR, PWSTR};

use crate::fs::wide;
use crate::volume::local_volume_root;

/// The bytes this user may still write on the volume holding `path`.
pub fn free_space(path: &Path) -> io::Result<u64> {
    let path_w = wide(path)?;
    let mut free = 0u64;
    // SAFETY: `path_w` is NUL-terminated and outlives the call; `free` is a local.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(path_w.as_ptr()), Some(&raw mut free), None, None) }
        .map_err(io::Error::from)?;
    Ok(free)
}

/// The folder the volume holding `path` is mounted on: `C:\` for a folder on C:. `None`
/// for network places.
pub fn volume_root(path: &Path) -> Option<PathBuf> {
    let mount = local_volume_root(path)?;
    let len = mount.iter().position(|&c| c == 0)?;
    let root = PathBuf::from(OsString::from_wide(&mount[..len]));
    // Asked with a verbatim path, Windows answers in kind: `\\?\C:\` reads as `C:\`.
    let plain = root
        .to_str()
        .and_then(|r| r.strip_prefix(r"\\?\"))
        .filter(|r| r.len() == 3 && r.ends_with(":\\"))
        .map(PathBuf::from);
    Some(plain.unwrap_or(root))
}

/// Whether two paths are on one volume, so moving between them is one rename. A share
/// has no local volume: two paths on one `\\server\share` (typed so, or through a drive
/// mapped to it) are on one.
pub fn same_volume(a: &Path, b: &Path) -> bool {
    match (network_root(a), network_root(b)) {
        (Some(x), Some(y)) => x.eq_ignore_ascii_case(&y),
        (Some(_), None) | (None, Some(_)) => false,
        (None, None) => matches!((volume_name(a), volume_name(b)), (Some(x), Some(y)) if x == y),
    }
}

/// `\\server\share` for a path on a share: read from the path itself for `\\server\share\…`
/// and `\\?\UNC\server\share\…` (no network is asked), or for a drive letter mapped to a
/// share, from Windows' remembered connection. None for a local path.
fn network_root(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    let unc = text.strip_prefix(r"\\?\UNC\").or_else(|| {
        text.strip_prefix(r"\\")
            .filter(|rest| !rest.starts_with(r"?\") && !rest.starts_with(r".\"))
    });
    if let Some(rest) = unc {
        let mut parts = rest.split(['\\', '/']).filter(|part| !part.is_empty());
        let (server, share) = (parts.next()?, parts.next()?);
        return Some(format!(r"\\{server}\{share}"));
    }
    let drive = text.get(..2)?;
    let bytes = drive.as_bytes();
    if !(bytes[0].is_ascii_alphabetic() && bytes[1] == b':') {
        return None;
    }
    mapped_share(drive)
}

/// The share drive `X:` is mapped to, when it is one.
fn mapped_share(drive: &str) -> Option<String> {
    let drive_w = wide(Path::new(drive)).ok()?;
    let mut remote = [0u16; 512];
    let mut length = remote.len() as u32;
    // SAFETY: `drive_w` is NUL-terminated; `remote` and `length` describe a buffer of
    // ours that WNetGetConnectionW writes at most `length` characters into.
    let asked = unsafe {
        WNetGetConnectionW(
            PCWSTR(drive_w.as_ptr()),
            Some(PWSTR(remote.as_mut_ptr())),
            &raw mut length,
        )
    };
    if asked != NO_ERROR {
        return None;
    }
    let end = remote.iter().position(|&c| c == 0)?;
    Some(String::from_utf16_lossy(&remote[..end]))
}

/// The volume's `\\?\Volume{…}\` name, the same through every folder it is mounted on.
fn volume_name(path: &Path) -> Option<Vec<u16>> {
    let mount = local_volume_root(path)?;
    let mut name = [0u16; 64];
    // SAFETY: `mount` is NUL-terminated and ends in a backslash; `name` has its length.
    unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(mount.as_ptr()), &mut name) }.ok()?;
    let len = name.iter().position(|&c| c == 0)?;
    Some(name[..len].to_vec())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn free_space_of_the_temp_folder_is_known() {
        let dir = tempfile::tempdir().unwrap();
        assert!(free_space(dir.path()).unwrap() > 0);
    }

    #[test]
    fn two_folders_on_one_drive_share_a_volume() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        assert!(same_volume(a.path(), b.path()));
    }

    #[test]
    fn two_folders_on_one_share_share_a_volume() {
        // A share has no local volume: its \\server\share root says it, read from the
        // path alone (no network is asked), so file away works there (B-12).
        assert!(same_volume(
            Path::new(r"\\server\share\Captures\a.png"),
            Path::new(r"\\SERVER\Share\Holiday")
        ));
        assert!(same_volume(
            Path::new(r"\\?\UNC\server\share\a.png"),
            Path::new(r"\\server\share\b")
        ));
        assert!(!same_volume(
            Path::new(r"\\server\share\a.png"),
            Path::new(r"\\server\other\b")
        ));
        assert!(!same_volume(
            Path::new(r"\\server\share\a.png"),
            Path::new(r"C:\Users")
        ));
    }

    #[test]
    fn the_volume_root_of_a_folder_on_a_drive_is_the_drive() {
        let dir = tempfile::tempdir().unwrap();
        let drive = &dir.path().to_string_lossy()[..3];
        assert_eq!(volume_root(dir.path()), Some(PathBuf::from(drive)));
    }
}
