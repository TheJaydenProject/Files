//! What holds an item (DESIGN §10 "Locked file"): named before a move or a delete
//! touches it, and for "What is holding this?" (Part II `held.what`).

use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use files_core::{ErrorCode, IpcError};
use files_win::{DriveKind, Holder, drive_kind, folder_holders, holders};
use serde::Serialize;

/// How long a folder's scan waits for one handle's name before passing it over.
const HANDLE_TIMEOUT: Duration = Duration::from_millis(250);
/// The probe's access: DELETE, which a move (a rename) and a delete both need.
const DELETE: u32 = 0x0001_0000;
/// FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE.
const SHARE_ALL: u32 = 7;
/// FILE_FLAG_BACKUP_SEMANTICS (folders open) | FILE_FLAG_OPEN_REPARSE_POINT (a link is
/// probed itself, as the step acts on it, never its target).
const AS_ITSELF: u32 = 0x0200_0000 | 0x0020_0000;
/// ERROR_SHARING_VIOLATION.
const SHARING_VIOLATION: i32 = 32;

/// A program "What is holding this?" found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HeldBy {
    pub pid: u32,
    pub name: String,
}

/// How far an answer goes: files are checked fully; a folder's scan can't see programs
/// Files may not look into (elevated ones); Windows can't say who holds a network item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Checked {
    Files,
    Folders,
    Remote,
}

/// What "What is holding this?" found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Held {
    pub holders: Vec<HeldBy>,
    pub checked: Checked,
}

/// A network path: `\\server\share`, `\\?\UNC\…`, or a drive letter mapped to one.
fn is_remote(path: &Path) -> bool {
    let text = path.to_string_lossy();
    if text.starts_with(r"\\?\UNC\") {
        return true;
    }
    if text.starts_with(r"\\") && !text.starts_with(r"\\?\") && !text.starts_with(r"\\.\") {
        return true;
    }
    drive_kind(path) == DriveKind::Network
}

/// The programs holding `paths`, and how far the check went. Files itself isn't named: its
/// own handles (a folder it watches) never stop anything.
pub fn what_holds(paths: &[PathBuf]) -> Result<Held, IpcError> {
    if paths.iter().any(|p| is_remote(p)) {
        return Ok(Held {
            holders: Vec::new(),
            checked: Checked::Remote,
        });
    }
    let (folders, files): (Vec<PathBuf>, Vec<PathBuf>) =
        paths.iter().cloned().partition(|p| p.is_dir());
    let mut found = if files.is_empty() {
        Vec::new()
    } else {
        holders(&files)?
    };
    for folder in &folders {
        for holder in folder_holders(folder, HANDLE_TIMEOUT)? {
            if !found.iter().any(|f| f.pid == holder.pid) {
                found.push(holder);
            }
        }
    }
    let me = std::process::id();
    Ok(Held {
        holders: found
            .into_iter()
            .filter(|h| h.pid != me)
            .map(|h| HeldBy {
                pid: h.pid,
                name: h.name,
            })
            .collect(),
        checked: if folders.is_empty() {
            Checked::Files
        } else {
            Checked::Folders
        },
    })
}

/// Before a move or a delete touches `path`: an error naming the programs whose handles
/// would stop it. The probe asks for delete access while sharing everything, which only a
/// handle that refuses deletion blocks, so a program holding the item harmlessly (the
/// indexer, a thumbnail) isn't reported. Any other failure is left to the step itself.
pub(crate) fn check_free(path: &Path, label: &str) -> Result<(), IpcError> {
    let probe = OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(SHARE_ALL)
        .custom_flags(AS_ITSELF)
        .open(path);
    match probe {
        Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) => {
            let found = if path.is_dir() {
                folder_holders(path, HANDLE_TIMEOUT)
            } else {
                holders(&[path.to_path_buf()])
            };
            // Not knowing who holds it still leaves the step to ask about.
            let found = found.unwrap_or_default();
            Err(IpcError::new(ErrorCode::InUse, in_use_message(label, &found)).retryable())
        }
        _ => Ok(()),
    }
}

/// A folder move that Windows refused with "access denied" is often a file inside held
/// open, which no administrator rights would fix: when a program holds something in
/// `dir`, the refusal names it, as "in use"; otherwise it stays what it was.
pub(crate) fn explain_folder_refusal(dir: &Path, label: &str, error: std::io::Error) -> IpcError {
    if error.kind() == std::io::ErrorKind::PermissionDenied
        && dir.is_dir()
        && let Ok(found) = folder_holders(dir, HANDLE_TIMEOUT)
        && !found.is_empty()
    {
        return IpcError::new(ErrorCode::InUse, in_use_message(label, &found)).retryable();
    }
    error.into()
}

/// "“a.txt” is open in Excel (PID 4120)."
fn in_use_message(label: &str, holders: &[Holder]) -> String {
    let named: Vec<String> = holders
        .iter()
        .map(|h| format!("{} (PID {})", h.name, h.pid))
        .collect();
    let who = match named.as_slice() {
        [] => return format!("“{label}” is open in another program."),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    format!("“{label}” is open in {who}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holder(name: &str, pid: u32) -> Holder {
        Holder {
            pid,
            name: name.to_owned(),
        }
    }

    #[test]
    fn the_message_names_each_holding_program() {
        assert_eq!(
            in_use_message("a.txt", &[]),
            "“a.txt” is open in another program."
        );
        assert_eq!(
            in_use_message("a.txt", &[holder("Excel", 4120)]),
            "“a.txt” is open in Excel (PID 4120)."
        );
        assert_eq!(
            in_use_message("a.txt", &[holder("Excel", 4120), holder("Word", 77)]),
            "“a.txt” is open in Excel (PID 4120) and Word (PID 77)."
        );
        assert_eq!(
            in_use_message("a.txt", &[holder("A", 1), holder("B", 2), holder("C", 3)]),
            "“a.txt” is open in A (PID 1), B (PID 2) and C (PID 3)."
        );
    }

    #[test]
    fn network_paths_are_remote() {
        assert!(is_remote(Path::new(r"\\server\share\a.txt")));
        assert!(is_remote(Path::new(r"\\?\UNC\server\share\a.txt")));
        assert!(!is_remote(Path::new(r"\\?\C:\a.txt")));
        assert!(!is_remote(Path::new(r"C:\a.txt")));
    }
}
