use files_core::IpcError;

/// Quits Files (`app.exit`).
#[tauri::command]
pub fn app_exit(app: tauri::AppHandle) -> Result<(), IpcError> {
    tracing::info!("exit requested");
    app.exit(0);
    Ok(())
}
