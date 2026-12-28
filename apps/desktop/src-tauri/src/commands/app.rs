use std::sync::atomic::Ordering;

use files_core::{ErrorCode, IpcError};
use tauri::Manager;
use tauri_specta::Event;

use crate::AppState;

/// The folder a new pane starts in: your profile folder, as in Explorer.
#[tauri::command]
pub fn app_home() -> Result<String, IpcError> {
    std::env::var("USERPROFILE").map_err(|_| {
        IpcError::new(
            ErrorCode::NotFound,
            "Windows didn't say where your profile folder is.",
        )
    })
}

/// Sent to a window when quitting would stop jobs still running: it asks first.
#[derive(Debug, Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct QuitAsked {
    pub jobs: u32,
}

/// Whether a close or an exit asks first (final review I8): it `quits` Files while jobs
/// still run, and nobody has said to quit anyway.
pub fn asks_before_quitting(quits: bool, jobs_running: usize, confirmed: bool) -> bool {
    quits && jobs_running > 0 && !confirmed
}

/// Tells `window` to ask whether to quit with `jobs` running.
pub fn ask_before_quitting(window: &tauri::Window, jobs: usize) {
    let asked = QuitAsked {
        jobs: u32::try_from(jobs).unwrap_or(u32::MAX),
    };
    if let Err(e) = asked.emit_to(window, window.label()) {
        tracing::warn!(error = %e, "the window wasn't asked before quitting");
    }
}

/// Quits Files (`app.exit`); with jobs still running, the window asks first.
#[tauri::command]
pub fn app_exit(window: tauri::Window, state: tauri::State<'_, AppState>) -> Result<(), IpcError> {
    // Not Exit Files from the tray: a tray exit asked for earlier, then cancelled, is gone.
    state.tray_exit.store(false, Ordering::SeqCst);
    let running = state.running_jobs.list().len();
    if asks_before_quitting(true, running, state.quit_anyway.load(Ordering::SeqCst)) {
        ask_before_quitting(&window, running);
        return Ok(());
    }
    tracing::info!("exit requested");
    window.app_handle().exit(0);
    Ok(())
}

/// Quit anyway: the running jobs stop where they are.
#[tauri::command]
pub fn app_quit_anyway(app: tauri::AppHandle, state: tauri::State<'_, AppState>) {
    state.quit_anyway.store(true, Ordering::SeqCst);
    tracing::info!("exit requested with jobs running");
    app.exit(0);
}

#[cfg(test)]
mod quit_tests {
    use super::*;

    #[test]
    fn quitting_with_jobs_running_asks_first() {
        assert!(asks_before_quitting(true, 2, false));
        assert!(!asks_before_quitting(true, 2, true), "told to quit anyway");
        assert!(!asks_before_quitting(true, 0, false), "nothing running");
        assert!(
            !asks_before_quitting(false, 2, false),
            "another window stays open"
        );
    }
}
