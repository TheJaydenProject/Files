//! Copying a link as a link: a junction stays a junction and a symbolic link stays a
//! symbolic link with the same target, so a copy never follows one into a loop.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::fs::{FileTypeExt, OpenOptionsExt, symlink_dir, symlink_file};
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows::Win32::Foundation::{GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{FSCTL_GET_REPARSE_POINT, FSCTL_SET_REPARSE_POINT};

/// The reparse tags of a junction (or volume mount point) and of a symbolic link.
const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
/// The most a reparse point holds (MAXIMUM_REPARSE_DATA_BUFFER_SIZE).
const REPARSE_MAX: usize = 16 * 1024;

/// Makes `dst` a link to whatever the link `src` points at.
pub fn copy_link(src: &Path, dst: &Path) -> io::Result<()> {
    let data = read_reparse_point(src)?;
    let tag = data.first_chunk::<4>().map(|tag| u32::from_le_bytes(*tag));
    match tag {
        Some(IO_REPARSE_TAG_MOUNT_POINT) => make_junction(dst, &data),
        // Through CreateSymbolicLinkW, which Developer Mode lets work without admin.
        Some(IO_REPARSE_TAG_SYMLINK) => {
            let target = fs::read_link(src)?;
            if fs::symlink_metadata(src)?.file_type().is_symlink_dir() {
                symlink_dir(target, dst)
            } else {
                symlink_file(target, dst)
            }
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a junction or a symbolic link",
        )),
    }
}

/// Opens the link itself, not what it points at.
fn open_link(path: &Path, access: u32) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(access)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
}

fn read_reparse_point(path: &Path) -> io::Result<Vec<u8>> {
    let link = open_link(path, 0)?;
    let mut data = vec![0u8; REPARSE_MAX];
    let mut returned = 0u32;
    // SAFETY: `link` stays open through the call; the output buffer is a live Vec passed
    // with its length; no OVERLAPPED, so the call completes before it returns.
    unsafe {
        DeviceIoControl(
            HANDLE(link.as_raw_handle()),
            FSCTL_GET_REPARSE_POINT,
            None,
            0,
            Some(data.as_mut_ptr().cast()),
            data.len() as u32,
            Some(&raw mut returned),
            None,
        )
    }
    .map_err(io::Error::from)?;
    data.truncate(returned as usize);
    Ok(data)
}

/// Writes the junction reparse point `data` onto a new empty folder `dst`.
fn make_junction(dst: &Path, data: &[u8]) -> io::Result<()> {
    fs::create_dir(dst)?;
    let set = open_link(dst, GENERIC_WRITE.0).and_then(|folder| {
        // SAFETY: `folder` stays open through the call; `data` is a reparse point as
        // FSCTL_GET_REPARSE_POINT returned it, passed with its length; no OVERLAPPED.
        unsafe {
            DeviceIoControl(
                HANDLE(folder.as_raw_handle()),
                FSCTL_SET_REPARSE_POINT,
                Some(data.as_ptr().cast()),
                data.len() as u32,
                None,
                0,
                None,
                None,
            )
        }
        .map_err(io::Error::from)
    });
    if set.is_err() {
        let _ = fs::remove_dir(dst);
    }
    set
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use super::*;

    fn junction(link: &Path, target: &Path) {
        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }

    #[test]
    fn copy_link_copies_a_junction_as_a_junction() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("t.txt"), "t").unwrap();
        let link = dir.path().join("link");
        junction(&link, &target);

        let copy = dir.path().join("copy");
        copy_link(&link, &copy).unwrap();
        assert!(
            fs::symlink_metadata(&copy)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_link(&copy).unwrap(), fs::read_link(&link).unwrap());
        assert_eq!(fs::read_to_string(copy.join("t.txt")).unwrap(), "t");
    }
}
