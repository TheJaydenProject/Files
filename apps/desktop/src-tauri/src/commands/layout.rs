//! The window layout (DESIGN 8.3): the panes, their tabs and the split, kept in
//! `state.toml`. The UI owns the layout; Rust loads it once and saves what it is sent.

use std::time::Duration;

use files_core::IpcError;
use files_settings::{FrameState, PaneState, State};
use serde::{Deserialize, Serialize};

use crate::AppState;

/// While something keeps changing (a split dragged, a window moved), `state.toml` is
/// written at most once per this long.
pub const SAVE_EVERY: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct LayoutDto {
    pub frame: FrameState,
    /// Empty when no layout was saved yet: the UI opens two panes at home.
    pub panes: Vec<PaneState>,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct LayoutSaveRequest {
    pub layout: LayoutDto,
}

// async: off the window's main thread, which only dispatches (DESIGN 6.1); this reads disk.
#[tauri::command(async)]
pub fn layout_get(state: tauri::State<'_, AppState>) -> Result<LayoutDto, IpcError> {
    let (saved, problem) = State::load(state.settings.dir());
    if let Some(problem) = problem {
        tracing::warn!(%problem, "state.toml can't be read; opening the default layout");
    }
    Ok(LayoutDto {
        frame: saved.frame,
        panes: saved.panes,
    })
}

#[tauri::command(async)]
pub fn layout_save(
    state: tauri::State<'_, AppState>,
    request: LayoutSaveRequest,
) -> Result<(), IpcError> {
    state.layout.save(request.layout);
    Ok(())
}
