//! The preview panel (DESIGN Part II "Panes, tabs, views"): a file opened for the
//! window's page through the `files-file` protocol, by token; other kinds through the
//! preview handlers Windows has for them (B-26).

use std::path::Path;
use std::sync::OnceLock;

use files_core::{ErrorCode, IpcError};
use files_win::{HostError, PreviewHosting};
use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::AppState;
use crate::commands::net::off_the_workers;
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

/// Where the preview panel's empty area sits, in the window's client pixels.
#[derive(Debug, Clone, Copy, Deserialize, specta::Type)]
pub struct HostRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct PreviewHostRequest {
    pub path: String,
    pub rect: HostRect,
    /// The showing asking, as it numbers itself: its late hide leaves a newer one's handler.
    pub owner: u32,
    /// The panel, as it numbers itself: each panel has its own handler (13A fix X7).
    pub panel: u32,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct PreviewHostHideRequest {
    pub owner: u32,
    pub panel: u32,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct PreviewHostConcealRequest {
    pub panel: u32,
    pub hidden: bool,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct PreviewHostCheckRequest {
    pub path: String,
    pub owner: u32,
    pub panel: u32,
}

/// The preview thread, started the first time a handler shows.
static HOSTING: OnceLock<PreviewHosting> = OnceLock::new();

fn hosting() -> Result<&'static PreviewHosting, IpcError> {
    if let Some(hosting) = HOSTING.get() {
        return Ok(hosting);
    }
    let started = PreviewHosting::start().map_err(|e| {
        IpcError::new(ErrorCode::Internal, "Preview handlers couldn't start.")
            .with_detail(e.to_string())
    })?;
    // Two first calls at once: one thread is kept, the other ends as it drops.
    Ok(HOSTING.get_or_init(|| started))
}

/// Shows `path` over `rect` through the preview handler Windows has for its kind
/// (B-26): true when one shows, false when its kind has none or `[folders]
/// preview_handlers` is off. Asked again for the same file, it only moves it. Off the
/// async workers: a slow handler holds the call up to 20 s (13A second round, Y2).
#[tauri::command]
pub async fn preview_host_show(
    app: tauri::AppHandle,
    window: tauri::Window,
    request: PreviewHostRequest,
) -> Result<bool, IpcError> {
    let parent = parent_of(&window)?;
    off_the_workers(move || show_now(&app, parent, &request)).await
}

fn show_now(
    app: &tauri::AppHandle,
    parent: isize,
    request: &PreviewHostRequest,
) -> Result<bool, IpcError> {
    if !app
        .state::<AppState>()
        .settings
        .config()
        .folders
        .preview_handlers
    {
        return Ok(false);
    }
    // A file on a server (SFTP, WebDAV) has no handler here: the kind's usual words (X23).
    let Ok(path) = full_path(&request.path) else {
        return Ok(false);
    };
    let Some(extension) = extension_of(&path) else {
        return Ok(false);
    };
    if !path.is_file() {
        return Ok(false);
    }
    let Some(clsid) = files_shell::registered_preview_handler(&extension) else {
        return Ok(false);
    };
    hosting()?
        .show(
            (parent, request.panel),
            request.owner,
            &clsid,
            &path,
            rect_of(request.rect),
        )
        .map_err(|e| host_error(&extension, e))?;
    Ok(true)
}

/// Unloads the handler shown in this window for `owner`, if any.
#[tauri::command(async)]
pub fn preview_host_hide(
    window: tauri::Window,
    request: PreviewHostHideRequest,
) -> Result<(), IpcError> {
    if let Some(hosting) = HOSTING.get() {
        hosting.hide((parent_of(&window)?, request.panel), request.owner);
    }
    Ok(())
}

/// Hides or shows again the panel's handler window, keeping it loaded: one of Files'
/// dialogs, menus, job cards or notes is over the panel (13A fix X6).
#[tauri::command(async)]
pub fn preview_host_conceal(
    window: tauri::Window,
    request: PreviewHostConcealRequest,
) -> Result<(), IpcError> {
    if let Some(hosting) = HOSTING.get() {
        hosting.conceal((parent_of(&window)?, request.panel), request.hidden);
    }
    Ok(())
}

/// Unloads every handler showing one of `paths`, or something inside one, before Files
/// changes it: a rename, move, delete, Free up space, a copy that replaces it, a batch
/// rename or an undo. A handler given the path holds the file its own way (13A fix X5);
/// every command that changes files goes through this one (Y5).
pub fn release(paths: &[std::path::PathBuf]) {
    #[cfg(test)]
    RELEASED.with(|released| released.borrow_mut().extend_from_slice(paths));
    if let Some(hosting) = HOSTING.get() {
        hosting.release(paths);
    }
}

#[cfg(test)]
thread_local! {
    /// What `release` was given on this thread, for the commands' tests.
    static RELEASED: std::cell::RefCell<Vec<std::path::PathBuf>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// What `release` was given on this thread since the last time this was asked.
#[cfg(test)]
pub fn take_released() -> Vec<std::path::PathBuf> {
    RELEASED.with(|released| std::mem::take(&mut *released.borrow_mut()))
}

/// Unloads every handler, without waiting: the window hid to the tray, on the thread
/// every window needs (13A fix X5, Y2).
pub fn release_all() {
    if let Some(hosting) = HOSTING.get() {
        hosting.release_all();
    }
}

/// Whether the handler shown in this window for `owner` is still there: false when none
/// of theirs shows; an error saying so when it stopped. Off the async workers, as it can
/// wait a moment on a busy preview thread (Y2).
#[tauri::command]
pub async fn preview_host_check(
    window: tauri::Window,
    request: PreviewHostCheckRequest,
) -> Result<bool, IpcError> {
    let Some(hosting) = HOSTING.get() else {
        return Ok(false);
    };
    let spot = (parent_of(&window)?, request.panel);
    let extension = extension_of(Path::new(&request.path)).unwrap_or_default();
    off_the_workers(move || {
        hosting
            .check(spot, request.owner)
            .map_err(|e| host_error(&extension, e))
    })
    .await
}

fn parent_of(window: &tauri::Window) -> Result<isize, IpcError> {
    let hwnd = window.hwnd().map_err(|e| {
        IpcError::new(ErrorCode::Internal, "The window has no handle.").with_detail(e.to_string())
    })?;
    Ok(hwnd.0 as isize)
}

/// ".docx": the extension a handler is registered for.
fn extension_of(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?;
    Some(format!(".{}", extension.to_lowercase()))
}

fn rect_of(rect: HostRect) -> files_win::Rect {
    files_win::Rect {
        left: rect.x,
        top: rect.y,
        right: rect.x.saturating_add(rect.width.max(0)),
        bottom: rect.y.saturating_add(rect.height.max(0)),
    }
}

/// What the preview panel says when a handler isn't showing.
fn host_error(extension: &str, e: HostError) -> IpcError {
    match e {
        HostError::Stopped => IpcError::new(
            ErrorCode::Internal,
            format!("The preview handler for {extension} stopped."),
        ),
        HostError::NotAnswering => IpcError::new(
            ErrorCode::Busy,
            format!("The preview handler for {extension} isn't answering."),
        ),
        HostError::Failed(e) => IpcError::new(
            ErrorCode::Unsupported,
            format!("The preview handler for {extension} couldn't show this file."),
        )
        .with_detail(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_handler_says_so() {
        let said = host_error(".xyz", HostError::Stopped);
        assert_eq!(said.message, "The preview handler for .xyz stopped.");
        let said = host_error(".docx", HostError::Failed(std::io::Error::other("no")));
        assert_eq!(
            said.message,
            "The preview handler for .docx couldn't show this file."
        );
        assert_eq!(said.detail.as_deref(), Some("no"));
    }

    #[test]
    fn handlers_are_found_by_lower_case_extension() {
        assert_eq!(
            extension_of(Path::new(r"C:\a\Report.DOCX")).as_deref(),
            Some(".docx")
        );
        assert_eq!(extension_of(Path::new(r"C:\a\Makefile")), None);
        let rect = rect_of(HostRect {
            x: 10,
            y: 20,
            width: 300,
            height: -5,
        });
        assert_eq!((rect.width(), rect.height()), (300, 0));
    }
}
