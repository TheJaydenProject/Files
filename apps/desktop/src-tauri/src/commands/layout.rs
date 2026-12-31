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

/// The longest workspace name kept.
const WORKSPACE_NAME_MAX: usize = 100;

/// A workspace's name as kept: trimmed; refused when empty or longer than 100 characters.
fn workspace_name(name: &str) -> Result<String, IpcError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(IpcError::new(
            files_core::ErrorCode::Invalid,
            "Type a name for the workspace.",
        ));
    }
    if name.chars().count() > WORKSPACE_NAME_MAX {
        return Err(IpcError::new(
            files_core::ErrorCode::Invalid,
            format!("A workspace's name can be at most {WORKSPACE_NAME_MAX} characters."),
        ));
    }
    Ok(name.to_owned())
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct WorkspaceSaveRequest {
    pub name: String,
    /// The window tab to keep: its frame and panes.
    pub layout: LayoutDto,
}

/// The saved workspaces' names, in the order they were first saved (B-38), and how many
/// entries in state.toml didn't read: they stay there as they are (13A fix X28).
#[derive(Debug, Serialize, specta::Type)]
pub struct WorkspaceList {
    pub names: Vec<String>,
    pub unread: u32,
}

#[tauri::command(async)]
pub fn workspace_list(state: tauri::State<'_, AppState>) -> WorkspaceList {
    let (saved, _) = files_settings::State::load(state.settings.dir());
    WorkspaceList {
        names: saved.workspaces.into_iter().map(|w| w.name).collect(),
        unread: u32::try_from(files_settings::unreadable_workspaces(state.settings.dir()))
            .unwrap_or(u32::MAX),
    }
}

/// Save workspace…: keeps the window tab as `name`, replacing a workspace of that name.
#[tauri::command(async)]
pub fn workspace_save(
    state: tauri::State<'_, AppState>,
    request: WorkspaceSaveRequest,
) -> Result<(), IpcError> {
    let name = workspace_name(&request.name)?;
    files_settings::save_workspace(
        state.settings.dir(),
        &name,
        &WindowTabState::from(&request.layout),
    )
    .map_err(|e| IpcError::new(files_core::ErrorCode::Internal, e.to_string()))
}

/// Open workspace…: the layout kept as `name`, for the window tab shown to take.
#[tauri::command(async)]
pub fn workspace_open(
    state: tauri::State<'_, AppState>,
    name: String,
) -> Result<LayoutDto, IpcError> {
    let (saved, _) = files_settings::State::load(state.settings.dir());
    saved
        .workspaces
        .into_iter()
        .find(|w| w.name.to_lowercase() == name.to_lowercase())
        .map(|w| LayoutDto::from(w.layout))
        .ok_or_else(|| {
            IpcError::new(
                files_core::ErrorCode::NotFound,
                format!("There's no workspace “{name}” any more."),
            )
        })
}

/// Delete workspace…: takes `name` out; the others stay.
#[tauri::command(async)]
pub fn workspace_delete(state: tauri::State<'_, AppState>, name: String) -> Result<(), IpcError> {
    files_settings::delete_workspace(state.settings.dir(), &name)
        .map_err(|e| IpcError::new(files_core::ErrorCode::Internal, e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_names_are_trimmed_and_must_say_something() {
        assert_eq!(workspace_name("  work ").unwrap(), "work");
        for refused in ["", "   ", &"x".repeat(WORKSPACE_NAME_MAX + 1)] {
            let e = workspace_name(refused).unwrap_err();
            assert_eq!(e.code, files_core::ErrorCode::Invalid, "{refused:?}");
        }
        assert!(workspace_name(&"x".repeat(WORKSPACE_NAME_MAX)).is_ok());
    }
}
