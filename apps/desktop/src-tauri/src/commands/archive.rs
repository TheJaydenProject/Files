//! Archives (DESIGN Part II "Archives"): what the archive.password dialog hands back.

use serde::Deserialize;

#[derive(Debug, Deserialize, specta::Type)]
pub struct ArchivePasswordRequest {
    /// The archive's path, as its `zip://` address names it.
    pub file: String,
    pub password: String,
}

/// The password typed in archive.password: what Files reads from that archive next uses
/// it. Kept only while Files runs.
#[tauri::command]
pub fn archive_password_set(
    state: tauri::State<'_, crate::AppState>,
    request: ArchivePasswordRequest,
) {
    state
        .panes
        .set_archive_password(&request.file, request.password);
}
