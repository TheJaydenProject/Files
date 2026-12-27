//! Properties and Open with (DESIGN Part II `shell.props`, `Ctrl+Shift+O`): Files' own
//! Properties, Windows' property sheet, and Windows' Open with dialog.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use files_core::{ErrorCode, IpcError};
use serde::Serialize;

use crate::AppState;
use crate::commands::ops::{ItemsRequest, resolve};

/// What Properties shows. The 64-bit counts are typed as numbers, as Row's are.
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PropertiesDto {
    /// How many items were chosen; one has a name, an address and dates of its own.
    pub count: u32,
    pub name: Option<String>,
    pub is_dir: bool,
    /// The folder they are in.
    pub in_folder: String,
    pub address: Option<String>,
    /// The bytes of every file counted.
    #[specta(type = u32)]
    pub bytes: u64,
    /// The chosen files and what the chosen folders hold.
    #[specta(type = u32)]
    pub folders: u64,
    #[specta(type = u32)]
    pub files: u64,
    #[specta(type = Option<u32>)]
    pub created_ms: Option<i64>,
    #[specta(type = Option<u32>)]
    pub modified_ms: Option<i64>,
    #[specta(type = Option<u32>)]
    pub accessed_ms: Option<i64>,
    /// Why counting stopped short ("Stopped at 16 levels deep").
    pub stopped: Option<String>,
}

/// What is selected, counted: off the window's thread, as a big folder takes a while.
#[tauri::command(async)]
pub fn properties_get(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ItemsRequest,
) -> Result<PropertiesDto, IpcError> {
    let paths = resolve(request.items, &window, &state)?;
    Ok(properties_of(&paths))
}

/// Windows' own property sheet for what is selected.
#[tauri::command(async)]
pub fn properties_windows(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ItemsRequest,
) -> Result<(), IpcError> {
    let paths = resolve(request.items, &window, &state)?;
    on_window_thread(&window, move |hwnd| {
        files_win::show_properties(hwnd, &paths)
    })
}

/// Open with… (Ctrl+Shift+O): Windows' dialog for the file under the cursor or chosen.
#[tauri::command(async)]
pub fn ops_open_with(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ItemsRequest,
) -> Result<(), IpcError> {
    let paths = resolve(request.items, &window, &state)?;
    let [file] = paths.as_slice() else {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Open with opens one file: choose just one.",
        ));
    };
    if file.is_dir() {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Open with opens files; a folder opens in Files.",
        ));
    }
    let file = file.clone();
    on_window_thread(&window, move |hwnd| files_win::open_with(hwnd, &file))
}

/// Runs `show` with the window's handle on its own thread, where Windows' dialogs and
/// sheets get their messages.
fn on_window_thread(
    window: &tauri::Window,
    show: impl FnOnce(isize) -> std::io::Result<()> + Send + 'static,
) -> Result<(), IpcError> {
    let hwnd = window.hwnd().map_err(window_error)?.0 as isize;
    window
        .run_on_main_thread(move || {
            if let Err(e) = show(hwnd) {
                tracing::warn!(error = %e, "a Windows dialog didn't open");
            }
        })
        .map_err(window_error)
}

fn window_error(e: tauri::Error) -> IpcError {
    IpcError::new(ErrorCode::Internal, "The window couldn't open that.").with_detail(e.to_string())
}

/// Properties of `paths`, which share a folder: counted with Part II's caps.
fn properties_of(paths: &[PathBuf]) -> PropertiesDto {
    let contents = files_shell::count(paths, &files_shell::CAPS);
    let one = match paths {
        [one] => Some(one),
        _ => None,
    };
    let meta = one.and_then(|p| std::fs::metadata(p).ok());
    let millis = |time: std::io::Result<SystemTime>| {
        let since = time.ok()?.duration_since(UNIX_EPOCH).ok()?;
        i64::try_from(since.as_millis()).ok()
    };
    PropertiesDto {
        count: u32::try_from(paths.len()).unwrap_or(u32::MAX),
        name: one
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned()),
        is_dir: meta.as_ref().is_some_and(std::fs::Metadata::is_dir),
        in_folder: paths
            .first()
            .and_then(|p| p.parent())
            .map(Path::display)
            .map(|d| d.to_string())
            .unwrap_or_default(),
        address: one.map(|p| p.display().to_string()),
        bytes: contents.bytes,
        folders: contents.folders,
        files: contents.files,
        created_ms: meta.as_ref().and_then(|m| millis(m.created())),
        modified_ms: meta.as_ref().and_then(|m| millis(m.modified())),
        accessed_ms: meta.as_ref().and_then(|m| millis(m.accessed())),
        stopped: contents.stopped,
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_item_has_its_own_name_address_and_dates() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "12345").unwrap();
        let one = properties_of(std::slice::from_ref(&file));
        assert_eq!(one.count, 1);
        assert_eq!(one.name.as_deref(), Some("a.txt"));
        assert_eq!(
            one.address.as_deref(),
            Some(file.display().to_string().as_str())
        );
        assert_eq!(one.in_folder, dir.path().display().to_string());
        assert_eq!((one.bytes, one.files, one.is_dir), (5, 1, false));
        assert!(one.modified_ms.is_some() && one.created_ms.is_some());

        let folder = dir.path().join("docs");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("b.txt"), "xy").unwrap();
        let both = properties_of(&[file, folder.clone()]);
        assert_eq!((both.count, both.name, both.address), (2, None, None));
        assert_eq!((both.files, both.bytes), (2, 7));
        let docs = properties_of(&[folder]);
        assert_eq!(
            (docs.is_dir, docs.folders, docs.files, docs.bytes),
            (true, 0, 1, 2)
        );
    }
}
