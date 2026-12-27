//! "What is holding this?" (DESIGN Part II `held.what`).

use files_core::IpcError;
use files_jobs::{Held, what_holds};

use crate::AppState;
use crate::commands::ops::{ItemsRequest, resolve};

/// The programs holding what is chosen, or the folder shown. Off the window's thread: a
/// folder's check reads every handle open in the system.
#[tauri::command(async)]
pub fn held_what(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ItemsRequest,
) -> Result<Held, IpcError> {
    let paths = resolve(request.items, &window, &state)?;
    what_holds(&paths)
}
