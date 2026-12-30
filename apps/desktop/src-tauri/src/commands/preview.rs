//! The preview panel (DESIGN Part II "Panes, tabs, views"): a file opened for the
//! window's page through the `files-file` protocol, by token.

use files_core::{ErrorCode, IpcError};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::commands::ops::full_path;

#[derive(Debug, Deserialize, specta::Type)]
pub struct PreviewOpenRequest {
    pub path: String,
}

/// Where the page reads an opened file, and its size now.
#[derive(Debug, Serialize, specta::Type)]
pub struct PreviewFile {
    pub url: String,
    #[specta(type = u32)]
    pub size: u64,
}

/// Opens `path` for this window's preview: a URL good only in this window.
#[tauri::command(async)]
pub fn preview_open(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: PreviewOpenRequest,
) -> Result<PreviewFile, IpcError> {
    let path = full_path(&request.path)?;
    let meta = std::fs::metadata(&path).map_err(|e| {
        IpcError::new(
            ErrorCode::NotFound,
            format!("“{}” can't be read: {e}", path.display()),
        )
    })?;
    if meta.is_dir() {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Folders have no preview.",
        ));
    }
    let token = state.file_tokens.mint(window.label(), path);
    Ok(PreviewFile {
        url: format!("http://files-file.localhost/{token}"),
        size: meta.len(),
    })
}

/// How big the preview panel draws a PDF's first page: sharp at the panel's widest.
const PDF_PAGE_PX: u32 = 1600;

/// Opens a PDF for this window's preview as a picture of its first page, drawn by
/// Windows.Data.Pdf (DESIGN D-19).
#[tauri::command(async)]
pub fn preview_pdf(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: PreviewOpenRequest,
) -> Result<PreviewFile, IpcError> {
    let path = full_path(&request.path)?;
    let meta = std::fs::metadata(&path).map_err(|e| {
        IpcError::new(
            ErrorCode::NotFound,
            format!("“{}” can't be read: {e}", path.display()),
        )
    })?;
    let token = state
        .file_tokens
        .mint_pdf_page(window.label(), path, PDF_PAGE_PX);
    Ok(PreviewFile {
        url: format!("http://files-file.localhost/{token}"),
        size: meta.len(),
    })
}
