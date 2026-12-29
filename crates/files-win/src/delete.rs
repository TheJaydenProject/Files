//! Deleting for good (DESIGN D-16): POSIX semantics, so a file another program holds with
//! share-delete vanishes at once, and read-only is no obstacle. A link is deleted itself,
//! never what it points at.

use std::fs::{self, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY, FILE_BASIC_INFO,
    FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
    FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX,
    FILE_DISPOSITION_INFO_EX_FLAGS, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_WRITE_ATTRIBUTES, FileBasicInfo, FileDispositionInfo, FileDispositionInfoEx,
    SetFileInformationByHandle,
};

/// Deletes `path` and, for a folder, everything in it, deepest first.
pub fn delete_permanently(path: &Path) -> io::Result<()> {
    delete_permanently_with(path, |_| Ok::<(), io::Error>(()))
}

/// As `delete_permanently`, telling `before_each` of every file, link and folder just
/// before it goes. An error from it stops the delete there; what went stays gone.
pub fn delete_permanently_with<E: From<io::Error>>(
    path: &Path,
    mut before_each: impl FnMut(&Path) -> Result<(), E>,
) -> Result<(), E> {
    // (path, whether its contents are queued already): a folder goes once they've gone.
    // In `\\?\` form, as are the paths read from it, so a name such as `nul` or `a.` is
    // the one deleted, never another a plain path would reach (B-19).
    let mut stack: Vec<(PathBuf, bool)> = vec![(crate::fs::verbatim(path), false)];
    while let Some((path, emptied)) = stack.pop() {
        let meta = fs::symlink_metadata(&path)?;
        if emptied || !meta.is_dir() || meta.file_type().is_symlink() {
            before_each(&path)?;
            delete_one(&path)?;
            continue;
        }
        stack.push((path.clone(), true));
        for entry in fs::read_dir(&path)? {
            stack.push((entry?.path(), false));
        }
    }
    Ok(())
}

/// Deletes one file, empty folder or link, read-only or not: with POSIX semantics, or the
/// classic way on a volume that has none (FAT32, exFAT).
fn delete_one(path: &Path) -> io::Result<()> {
    match delete_posix(path) {
        Err(e) if posix_unsupported(&e) => delete_classic(path),
        done => done,
    }
}

/// ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED or ERROR_INVALID_PARAMETER: how a file
/// system driver without POSIX deletes refuses one (as Rust's own std treats them).
fn posix_unsupported(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(1 | 50 | 87))
}

/// The classic delete-on-close, which can't pass over read-only: the attribute is
/// cleared first, through the same handle.
fn delete_classic(path: &Path) -> io::Result<()> {
    let file = OpenOptions::new()
        .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0 | FILE_WRITE_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)?;
    let handle = HANDLE(file.as_raw_handle());
    let attributes = file.metadata()?.file_attributes();
    if attributes & FILE_ATTRIBUTE_READONLY.0 != 0 {
        let kept = attributes & !FILE_ATTRIBUTE_READONLY.0;
        let basic = FILE_BASIC_INFO {
            // Zero leaves each time as it is.
            FileAttributes: if kept == 0 {
                FILE_ATTRIBUTE_NORMAL.0
            } else {
                kept
            },
            ..Default::default()
        };
        // SAFETY: `file` stays open, with FILE_WRITE_ATTRIBUTES; `basic` is the type
        // FileBasicInfo names, passed with its size.
        unsafe {
            SetFileInformationByHandle(
                handle,
                FileBasicInfo,
                (&raw const basic).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            )
        }?;
    }
    let info = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    // SAFETY: `file` stays open, with DELETE; `info` is the type FileDispositionInfo
    // names, passed with its size.
    unsafe {
        SetFileInformationByHandle(
            handle,
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .map_err(io::Error::from)
}

/// The POSIX delete: gone from the folder at once, read-only or not.
fn delete_posix(path: &Path) -> io::Result<()> {
    let file = OpenOptions::new()
        .access_mode(DELETE.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)?;
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
            FILE_DISPOSITION_FLAG_DELETE.0
                | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0
                | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0,
        ),
    };
    // SAFETY: `file` stays open through the call; `info` is a local of the type
    // FileDispositionInfoEx names, passed with its size.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfoEx,
            (&raw const info).cast(),
            size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    }
    .map_err(io::Error::from)
}

#[cfg(test)]
mod tests {
    use std::fs::{self, OpenOptions};
    use std::os::windows::fs::OpenOptionsExt;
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
    fn the_classic_delete_takes_read_only_files_and_empty_folders() {
        // What a volume without POSIX deletes (FAT32, exFAT) is given instead.
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("ro.txt");
        fs::write(&file, "x").unwrap();
        let mut read_only = fs::metadata(&file).unwrap().permissions();
        read_only.set_readonly(true);
        fs::set_permissions(&file, read_only).unwrap();
        let folder = place.path().join("empty");
        fs::create_dir(&folder).unwrap();
        delete_classic(&file).unwrap();
        delete_classic(&folder).unwrap();
        assert!(!file.exists() && !folder.exists());
    }

    #[test]
    fn posix_deletes_a_volume_refuses_fall_back() {
        for unsupported in [1, 50, 87] {
            assert!(posix_unsupported(&io::Error::from_raw_os_error(
                unsupported
            )));
        }
        assert!(!posix_unsupported(&io::Error::from_raw_os_error(5)));
    }

    #[test]
    fn permanent_delete_removes_read_only_and_open_with_share_delete() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("tree");
        fs::create_dir_all(tree.join("sub")).unwrap();
        let read_only = tree.join("sub").join("locked.txt");
        fs::write(&read_only, "r").unwrap();
        let mut permissions = fs::metadata(&read_only).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&read_only, permissions).unwrap();
        let open = tree.join("open.txt");
        fs::write(&open, "o").unwrap();
        // Another program holds it, sharing delete as most programs do.
        let held = OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2 | 0x4)
            .open(&open)
            .unwrap();

        delete_permanently(&tree).unwrap();
        assert!(!tree.exists(), "gone at once, though a file was still open");
        drop(held);
    }

    #[test]
    fn a_delete_told_to_stop_leaves_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("tree");
        fs::create_dir(&tree).unwrap();
        for i in 0..10 {
            fs::write(tree.join(format!("{i}.txt")), "x").unwrap();
        }
        let mut told = Vec::new();
        let stopped = delete_permanently_with(&tree, |entry| {
            told.push(entry.to_path_buf());
            if told.len() == 4 {
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
            Ok(())
        });
        assert_eq!(stopped.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert_eq!(told.len(), 4, "told of each entry just before it went");
        assert!(told[3].exists(), "the entry it stopped at stays");
        assert_eq!(
            fs::read_dir(&tree).unwrap().count(),
            7,
            "three went before it stopped"
        );
    }

    #[test]
    fn a_plain_path_deletes_the_name_it_names() {
        // Names only a `\\?\` path makes, each beside the name a plain path would reach.
        let place = tempfile::tempdir().unwrap();
        let dir = place.path();
        let made = |name: &str| PathBuf::from(format!(r"\\?\{}\{name}", dir.display()));
        fs::write(made("a."), "dot").unwrap();
        fs::write(dir.join("a"), "decoy").unwrap();
        fs::write(made("nul"), "device").unwrap();
        fs::create_dir(made("x.")).unwrap();
        fs::write(made(r"x.\inside.txt"), "in").unwrap();
        fs::create_dir(dir.join("x")).unwrap();

        for name in ["a.", "nul", "x."] {
            delete_permanently(&dir.join(name)).unwrap();
        }
        let mut left: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["a", "x"]);
        assert_eq!(fs::read_to_string(dir.join("a")).unwrap(), "decoy");
    }

    #[test]
    fn permanent_delete_removes_a_junction_not_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let kept = dir.path().join("kept");
        fs::create_dir(&kept).unwrap();
        fs::write(kept.join("k.txt"), "keep me").unwrap();
        let tree = dir.path().join("tree");
        fs::create_dir(&tree).unwrap();
        junction(&tree.join("link"), &kept);

        delete_permanently(&tree).unwrap();
        assert!(!tree.exists());
        assert_eq!(fs::read_to_string(kept.join("k.txt")).unwrap(), "keep me");
    }
}
