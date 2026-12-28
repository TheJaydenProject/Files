//! Admin mode (DESIGN §7.4, Part II "Toolbars"): Ctrl+Shift+A turns the elevated helper on
//! for `admin.minutes`, or off again, and the Admin pill counts down; and "Run as
//! administrator…" (`admin.choose`), which starts a program through its own UAC prompt.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use files_core::{ErrorCode, IpcError};
use files_jobs::{AdminHelper, Elevator};
use serde::Serialize;
use tauri_specta::Event;

use crate::AppState;
use crate::commands::ops::{ItemsRequest, resolve};

/// Sent to every window when admin mode turns on or off.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct AdminChanged {
    /// When admin mode ends, in ms since the epoch; None while it's off.
    #[specta(type = Option<u32>)]
    pub until_ms: Option<i64>,
}

/// Whether admin mode is on, and until when.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AdminStatus {
    #[specta(type = Option<u32>)]
    pub until_ms: Option<i64>,
}

/// ERROR_CANCELLED: the UAC prompt was answered No.
const ERROR_CANCELLED: i32 = 1223;

/// Where AdminChanged goes, once the app runs.
static WINDOWS: OnceLock<tauri::AppHandle> = OnceLock::new();

/// The helper the app's jobs use: this program, run with `--files-admin`, by its full
/// path. Without one the helper refuses to start, rather than run whatever files.exe the
/// search path finds.
pub fn new_helper(minutes: u32) -> Arc<AdminHelper> {
    let exe = std::env::current_exe().unwrap_or_default();
    AdminHelper::new(exe, minutes, |until_ms| {
        if let Some(handle) = WINDOWS.get()
            && let Err(e) = (AdminChanged { until_ms }).emit(handle)
        {
            tracing::warn!(error = %e, "the windows weren't told admin mode changed");
        }
    })
}

/// From now on, admin mode's changes reach the windows.
pub fn tell_windows(handle: &tauri::AppHandle) {
    let _ = WINDOWS.set(handle.clone());
}

#[tauri::command]
pub fn admin_status(state: tauri::State<'_, AppState>) -> AdminStatus {
    AdminStatus {
        until_ms: state.admin.until_ms(),
    }
}

/// Ctrl+Shift+A: admin mode on (one UAC prompt) or off. Off the window's thread: the
/// prompt waits for you.
#[tauri::command(async)]
pub fn admin_toggle(state: tauri::State<'_, AppState>) -> Result<AdminStatus, IpcError> {
    if state.admin.is_on() {
        state.admin.turn_off();
    } else {
        state.admin.turn_on()?;
    }
    Ok(AdminStatus {
        until_ms: state.admin.until_ms(),
    })
}

/// The files "Run as administrator…" starts: programs and scripts Windows runs.
pub fn is_program(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["exe", "msi", "bat", "cmd", "com"].contains(&e.to_lowercase().as_str()))
}

/// Run as administrator… (`admin.choose`): the chosen program, started through its own
/// UAC prompt. Files itself stays as it is: the helper has no "run a program".
#[tauri::command(async)]
pub fn admin_run_as(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ItemsRequest,
) -> Result<(), IpcError> {
    let paths = resolve(request.items, &window, &state)?;
    let [path] = paths.as_slice() else {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Choose one program to run as administrator.",
        ));
    };
    if !is_program(path) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        return Err(IpcError::new(
            ErrorCode::Invalid,
            format!("“{name}” isn't a program."),
        ));
    }
    match files_win::run_elevated(path, "", files_win::StartWindow::Shown) {
        Ok(_) => Ok(()),
        Err(e) if e.raw_os_error() == Some(ERROR_CANCELLED) => Err(IpcError::new(
            ErrorCode::AccessDenied,
            "Not done: administrator rights were refused.",
        )),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_programs_run_as_administrator() {
        for program in [
            r"C:\a\setup.exe",
            r"C:\a\SETUP.MSI",
            r"C:\a\go.bat",
            r"C:\a\go.cmd",
        ] {
            assert!(is_program(Path::new(program)), "{program}");
        }
        for other in [
            r"C:\a\notes.txt",
            r"C:\a\folder",
            r"C:\a\x.ps1",
            r"C:\a\x.lnk",
        ] {
            assert!(!is_program(Path::new(other)), "{other}");
        }
    }
}
