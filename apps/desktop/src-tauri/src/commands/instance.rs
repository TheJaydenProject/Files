//! One Files per data folder (DESIGN §7.3, B-3): a later launch hands its work to the
//! running instance and exits; a different copy of Files is asked about first.

use std::path::Path;
use std::sync::PoisonError;
use std::time::Duration;

use files_core::{ErrorCode, IpcError};
use files_ipc::{ForwardError, LaunchRequest, SecondaryLink};
use tauri::Manager;
use tauri_specta::Event;

use crate::AppState;

/// How long a later launch waits for the running instance (DESIGN §7.1: exit code 3).
const ANSWER_WITHIN: Duration = Duration::from_secs(5);

/// Sent to the windows when a different copy of Files was launched (B-3).
#[derive(Debug, Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
pub struct StaleCopy {
    pub message: String,
}

/// Which instance this Files is: `main` for the usual data folder. A folder chosen with
/// FILES_HOME is a Files of its own, named by the folder's hash, so a scratch or portable
/// copy never hands its launches to the one you use every day.
pub fn instance_role(files_home: Option<&str>, root: &Path) -> String {
    if files_home.is_none_or(|home| home.trim().is_empty()) {
        return "main".to_owned();
    }
    let folder = root.to_string_lossy().to_lowercase();
    let hash: String = files_win::sha256(folder.as_bytes())[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("main-{hash}")
}

fn own_exe() -> String {
    std::env::current_exe()
        .map(|exe| exe.display().to_string())
        .unwrap_or_default()
}

/// This process's launch, as the running instance takes it.
fn this_launch() -> LaunchRequest {
    LaunchRequest {
        args: std::env::args().skip(1).collect(),
        cwd: std::env::current_dir()
            .map(|dir| dir.display().to_string())
            .unwrap_or_default(),
        exe_path: own_exe(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    }
}

/// A later launch hands its work over; the process's exit code (DESIGN §7.1).
pub fn hand_over(link: &SecondaryLink) -> i32 {
    match link.forward(&this_launch(), ANSWER_WITHIN) {
        Ok(()) => 0,
        Err(e @ ForwardError::NoAnswer(_)) => {
            eprintln!("{e}");
            3
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

/// The running instance takes a later launch: its window comes forward, and a different
/// copy of Files is asked about.
pub fn take_launch(app: &tauri::AppHandle, request: LaunchRequest) {
    crate::window::bring_forward(app);
    let notice = files_ipc::stale_notice(
        (&own_exe(), env!("CARGO_PKG_VERSION")),
        (&request.exe_path, &request.version),
    );
    let Some(message) = notice else {
        return;
    };
    let state = app.state::<AppState>();
    *state
        .stale_launch
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(request);
    if let Err(e) = (StaleCopy { message }).emit(app) {
        tracing::warn!(error = %e, "the windows weren't told of a different copy of Files");
    }
}

/// Switch: the copy just launched starts once this one has quit. Refused while jobs run,
/// since quitting would stop them.
#[tauri::command]
pub fn instance_switch(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), IpcError> {
    if !state.running_jobs.list().is_empty() {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Jobs are still running. Let them finish, or cancel them, then switch.",
        ));
    }
    let pending = state
        .stale_launch
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(next) = pending else {
        return Ok(());
    };
    *state
        .switch_to
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(next);
    tracing::info!("switching to the copy of Files just launched");
    app.exit(0);
    Ok(())
}

/// At exit, after Switch: lets go of the instance, then starts the copy launched with the
/// arguments it was given.
pub fn finish_switch(state: &AppState) {
    let Some(next) = state
        .switch_to
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    else {
        return;
    };
    drop(
        state
            .instance
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take(),
    );
    let mut command = std::process::Command::new(&next.exe_path);
    command.args(&next.args);
    if Path::new(&next.cwd).is_dir() {
        command.current_dir(&next.cwd);
    }
    if let Err(e) = command.spawn() {
        tracing::warn!(error = %e, exe = %next.exe_path, "the copy switched to didn't start");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_data_folder_is_an_instance_of_its_own() {
        let usual = Path::new(r"C:\Users\me\.files");
        assert_eq!(instance_role(None, usual), "main");
        assert_eq!(
            instance_role(Some("  "), usual),
            "main",
            "a blank FILES_HOME is no choice"
        );
        let scratch = instance_role(Some(r"D:\scratch"), Path::new(r"D:\scratch"));
        assert!(
            scratch.starts_with("main-") && scratch.len() == "main-".len() + 8,
            "{scratch}"
        );
        assert_eq!(
            scratch,
            instance_role(Some(r"d:\SCRATCH"), Path::new(r"d:\SCRATCH")),
            "one folder, however it's spelled"
        );
        assert_ne!(
            scratch,
            instance_role(Some(r"D:\other"), Path::new(r"D:\other"))
        );
    }
}
