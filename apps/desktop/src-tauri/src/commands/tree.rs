//! The folder tree's commands (DESIGN Part II, "Panes, tabs, views"): the drives under
//! This PC and a folder's subfolders.

use files_core::{Address, ErrorCode, IpcError};
use files_win::{DriveInfo, DriveKind};
use serde::{Deserialize, Serialize};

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
pub struct TreeChildrenRequest {
    /// A folder, as an address the panes accept.
    pub path: String,
}

#[tauri::command(async)]
pub fn tree_children(request: TreeChildrenRequest) -> Result<Vec<String>, IpcError> {
    let address = Address::parse(&request.path)
        .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?;
    let dir = address.verbatim().ok_or_else(|| {
        IpcError::new(
            ErrorCode::Unsupported,
            "That kind of place has no folders to show yet.",
        )
    })?;
    Ok(files_vfs::subfolders(&dir)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_lists_its_subfolders() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("inner")).unwrap();
        let names = tree_children(TreeChildrenRequest {
            path: d.path().display().to_string(),
        })
        .unwrap();
        assert_eq!(names, ["inner"]);
    }

    #[test]
    fn a_relative_path_is_refused() {
        let e = tree_children(TreeChildrenRequest {
            path: "relative".into(),
        })
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::Invalid);
    }
}
