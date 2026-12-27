//! What the elevated helper does for each request (DESIGN §7.4): the same operations jobs
//! do, with every request checked again here, since only checked requests may use an
//! administrator's rights.

use std::fs;
use std::path::{Path, PathBuf};

use files_core::{ErrorCode, IpcError};
use files_ipc::{AdminDone, AdminRequest};
use files_win::{CopyControl, Recycled, copy_file, move_path, move_replacing};

use crate::copy::{partial_path, verify_copy};

/// Carries out `request` as the helper does, after checking it again.
pub fn perform(request: AdminRequest) -> Result<AdminDone, IpcError> {
    request.check()?;
    let done = AdminDone::default();
    match request {
        AdminRequest::Copy { from, to, replace } => {
            copy_through_partial(Path::new(&from), Path::new(&to), replace)?;
        }
        AdminRequest::Move { from, to, replace } => {
            let (from, to) = (Path::new(&from), Path::new(&to));
            if replace {
                move_replacing(from, to)?;
            } else {
                move_path(from, to)?;
            }
        }
        AdminRequest::Rename { from, to } => move_path(Path::new(&from), Path::new(&to))?,
        AdminRequest::Recycle { path } => {
            // The shell names items without the `\\?\` form.
            if let Recycled::Bin(item) = files_win::recycle(&plain(&path))? {
                return Ok(AdminDone {
                    in_bin: Some(item.in_bin.to_string_lossy().into_owned()),
                });
            }
        }
        AdminRequest::DeletePermanently { path } => {
            files_win::delete_permanently(Path::new(&path))?;
        }
        AdminRequest::MakeFolder { path } => fs::create_dir(&path)?,
        AdminRequest::SetAttributes { path, attributes } => {
            files_win::set_attributes(Path::new(&path), attributes)?;
        }
        AdminRequest::WriteFile { path, bytes } => {
            write_through_partial(Path::new(&path), &bytes)?;
        }
        AdminRequest::ExtractTo { .. } => {
            return Err(IpcError::new(
                ErrorCode::Unsupported,
                "Extracting as administrator comes with archive support.",
            ));
        }
    }
    Ok(done)
}

/// `C:\x` for `\\?\C:\x`, `\\server\share` for `\\?\UNC\server\share`.
fn plain(path: &str) -> PathBuf {
    match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => PathBuf::from(format!(r"\\{share}")),
        None => PathBuf::from(path.strip_prefix(r"\\?\").unwrap_or(path)),
    }
}

/// As every copy goes (D-16): into `<name>.files-partial`, its size checked, then renamed
/// into place; a taken name is replaced only when asked.
fn copy_through_partial(from: &Path, to: &Path, replace: bool) -> Result<(), IpcError> {
    let partial = partial_path(to);
    let copied = copy_file(from, &partial, &mut |_, _| CopyControl::Continue)
        .and_then(|()| verify_copy(from, &partial, false))
        .and_then(|()| {
            if replace {
                move_replacing(&partial, to)
            } else {
                move_path(&partial, to)
            }
        });
    if copied.is_err() {
        let _ = fs::remove_file(&partial);
    }
    Ok(copied?)
}

/// An edited file saved: written beside its name first, then renamed over it.
fn write_through_partial(path: &Path, bytes: &[u8]) -> Result<(), IpcError> {
    let partial = partial_path(path);
    let written = fs::write(&partial, bytes).and_then(|()| move_replacing(&partial, path));
    if written.is_err() {
        let _ = fs::remove_file(&partial);
    }
    Ok(written?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use files_core::ErrorCode;
    use files_ipc::admin_path;
    use std::fs;

    #[test]
    fn the_helper_makes_writes_copies_and_marks() {
        let place = tempfile::tempdir().unwrap();
        let folder = place.path().join("new");
        let file = folder.join("a.txt");
        let copy = folder.join("b.txt");

        perform(AdminRequest::MakeFolder {
            path: admin_path(&folder),
        })
        .unwrap();
        assert!(folder.is_dir());

        perform(AdminRequest::WriteFile {
            path: admin_path(&file),
            bytes: b"alpha".to_vec(),
        })
        .unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "alpha");

        let copy_it = |replace| AdminRequest::Copy {
            from: admin_path(&file),
            to: admin_path(&copy),
            replace,
        };
        perform(copy_it(false)).unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), "alpha");
        // A copy never lands on a name taken unless told to replace it.
        assert!(perform(copy_it(false)).is_err());
        perform(copy_it(true)).unwrap();
        let names: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), 2, "no partial file is left: {names:?}");

        perform(AdminRequest::SetAttributes {
            path: admin_path(&copy),
            attributes: 1,
        })
        .unwrap();
        assert!(fs::metadata(&copy).unwrap().permissions().readonly());
        perform(AdminRequest::SetAttributes {
            path: admin_path(&copy),
            attributes: 0x80,
        })
        .unwrap();
    }

    #[test]
    fn the_helper_refuses_what_it_must_not_do() {
        let outside = perform(AdminRequest::MakeFolder {
            path: r"C:\not-long-form".into(),
        });
        assert_eq!(outside.unwrap_err().code, ErrorCode::Invalid);
        let extract = perform(AdminRequest::ExtractTo {
            archive: r"\\?\C:\a.zip".into(),
            folder: r"\\?\C:\a".into(),
        });
        assert_eq!(extract.unwrap_err().code, ErrorCode::Unsupported);
    }
}
