//! The folder tree's commands (DESIGN Part II, "Panes, tabs, views"): the drives under
//! This PC and a folder's subfolders.

use files_core::{Address, ErrorCode, IpcError};
use files_win::{DriveInfo, DriveKind};
use serde::{Deserialize, Serialize};

use crate::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum DriveKindDto {
    Fixed,
    Removable,
    Network,
    Optical,
    Ram,
    Unknown,
}

/// One drive. The byte counts carry `#[specta(type = u32)]` only so TypeScript sees a
/// plain `number` (specta writes f64 as `number | null`); they stay below 2^53.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DriveDto {
    /// "C".
    pub letter: String,
    /// Empty when the drive has none or didn't answer in time.
    pub label: String,
    pub filesystem: String,
    pub kind: DriveKindDto,
    #[specta(type = u32)]
    pub total: u64,
    #[specta(type = u32)]
    pub free: u64,
}

impl From<DriveInfo> for DriveDto {
    fn from(d: DriveInfo) -> Self {
        Self {
            letter: d.letter.to_string(),
            label: d.label,
            filesystem: d.filesystem,
            kind: match d.kind {
                DriveKind::Fixed => DriveKindDto::Fixed,
                DriveKind::Removable => DriveKindDto::Removable,
                DriveKind::Network => DriveKindDto::Network,
                DriveKind::Optical => DriveKindDto::Optical,
                DriveKind::Ram => DriveKindDto::Ram,
                DriveKind::Unknown => DriveKindDto::Unknown,
            },
            total: d.total,
            free: d.free,
        }
    }
}

// async: drives can take a while to answer, and folders to read (DESIGN 6.1).
#[tauri::command(async)]
pub fn drives_list() -> Result<Vec<DriveDto>, IpcError> {
    Ok(files_win::drives()
        .into_iter()
        .map(DriveDto::from)
        .collect())
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DriveGetRequest {
    /// "C".
    pub letter: String,
}

/// One drive's space, for the drive bar at the end of a pane's status line.
#[tauri::command(async)]
pub fn drive_get(request: DriveGetRequest) -> Result<DriveDto, IpcError> {
    drive_of(&request.letter)
}

fn drive_of(letter: &str) -> Result<DriveDto, IpcError> {
    let mut chars = letter.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphabetic() => Ok(DriveDto::from(files_win::drive_info(c))),
        _ => Err(IpcError::new(
            ErrorCode::Invalid,
            "A drive is one letter, such as C.",
        )),
    }
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TreeChildrenRequest {
    /// A folder, as an address the panes accept.
    pub path: String,
}

/// The folder's subfolders, hidden and system ones as `[folders]` says, like the panes.
#[tauri::command(async)]
pub fn tree_children(
    state: tauri::State<'_, AppState>,
    request: TreeChildrenRequest,
) -> Result<Vec<String>, IpcError> {
    let folders = state.settings.config().folders.clone();
    children_of(&request.path, folders.hidden, folders.system)
}

pub(crate) fn children_of(
    path: &str,
    show_hidden: bool,
    show_system: bool,
) -> Result<Vec<String>, IpcError> {
    let address =
        Address::parse(path).map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?;
    let dir = address.verbatim().ok_or_else(|| {
        IpcError::new(
            ErrorCode::Unsupported,
            "That kind of place has no folders to show yet.",
        )
    })?;
    Ok(files_vfs::subfolders(&dir, show_hidden, show_system)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_lists_its_subfolders_as_the_settings_show_them() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("inner")).unwrap();
        std::fs::create_dir(d.path().join(".git")).unwrap();
        let path = d.path().display().to_string();
        assert_eq!(children_of(&path, false, false).unwrap(), ["inner"]);
        assert_eq!(children_of(&path, true, true).unwrap(), [".git", "inner"]);
    }

    #[test]
    fn one_drive_answers_alone() {
        let c = drive_of("c").unwrap();
        assert_eq!(c.letter, "C");
        assert!(c.total > c.free && c.free > 0);
        for bad in ["", "CD", "1"] {
            assert_eq!(drive_of(bad).unwrap_err().code, ErrorCode::Invalid, "{bad}");
        }
    }

    #[test]
    fn a_relative_path_is_refused() {
        let e = children_of("relative", true, true).unwrap_err();
        assert_eq!(e.code, ErrorCode::Invalid);
    }
}
