//! The window layout (DESIGN 8.3): each window's tabs, every window tab with its panes,
//! their tabs and the split, kept in `state.toml`. The UI owns the layout; Rust gives
//! each window its own when the page loads and saves what it is sent.

use std::time::Duration;

use files_core::IpcError;
use files_settings::{FrameState, PaneState, WindowTabState};
use serde::{Deserialize, Serialize};

use crate::AppState;

/// While something keeps changing (a split dragged, a window moved), `state.toml` is
/// written at most once per this long.
pub const SAVE_EVERY: Duration = Duration::from_millis(500);

/// One window tab: its frame and its two panes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct LayoutDto {
    pub frame: FrameState,
    /// Empty when nothing was saved: the UI opens two panes at home.
    pub panes: Vec<PaneState>,
}

/// A window's tabs (the titlebar's window tabs) and the one shown.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, specta::Type)]
pub struct WindowLayoutDto {
    /// Empty when nothing was saved: the UI opens one window tab at home.
    pub tabs: Vec<LayoutDto>,
    /// The window tab shown, as an index into `tabs`.
    pub active: u32,
}

impl From<WindowTabState> for LayoutDto {
    fn from(tab: WindowTabState) -> Self {
        LayoutDto {
            frame: tab.frame,
            panes: tab.panes,
        }
    }
}

impl From<&LayoutDto> for WindowTabState {
    fn from(layout: &LayoutDto) -> Self {
        WindowTabState {
            frame: layout.frame,
            panes: layout.panes.clone(),
        }
    }
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct LayoutSaveRequest {
    pub layout: WindowLayoutDto,
}

/// The window's tabs: what state.toml kept for it, what a torn-off tab opened it with,
/// or what its page sent last (a reload gets its own layout back).
#[tauri::command]
pub fn layout_get(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
) -> Result<WindowLayoutDto, IpcError> {
    Ok(state.windows.layout(window.label()))
}

/// Keeps the window's tabs; state.toml gets every window's at most twice a second.
#[tauri::command]
pub fn layout_save(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: LayoutSaveRequest,
) -> Result<(), IpcError> {
    state.windows.set_layout(window.label(), request.layout);
    Ok(())
}
