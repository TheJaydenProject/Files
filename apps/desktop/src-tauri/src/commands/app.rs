use files_core::{ErrorCode, IpcError};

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

/// Quits Files (`app.exit`).
#[tauri::command]
pub fn app_exit(app: tauri::AppHandle) -> Result<(), IpcError> {
    tracing::info!("exit requested");
    app.exit(0);
    Ok(())
}
