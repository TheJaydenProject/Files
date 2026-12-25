use files_core::{ErrorCode, IpcError};
use files_settings::{Config, EditError, FoldersConfig, Settings, SettingsProblem};
use serde::{Deserialize, Serialize};
use tauri_specta::Event;

use crate::AppState;

/// The live preferences, what stops `config.toml` from loading, and the keys in it
/// that Files doesn't know (notes never block anything).
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct SettingsDto {
    pub config: Config,
    pub problems: Vec<SettingsProblem>,
    pub notes: Vec<SettingsProblem>,
}

impl SettingsDto {
    pub fn of(settings: &Settings) -> Self {
        Self {
            config: (*settings.config()).clone(),
            problems: settings.problems(),
            notes: settings.notes(),
        }
    }
}

/// One setting's new value, as the UI sends it.
#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum SettingValue {
    Bool(bool),
    /// Every integer setting fits in 32 bits, which a JavaScript number holds exactly.
    Int(i32),
    Float(f64),
    Str(String),
    StrList(Vec<String>),
}

impl SettingValue {
    fn into_item(self) -> toml_edit::Item {
        match self {
            Self::Bool(v) => toml_edit::value(v),
            Self::Int(v) => toml_edit::value(i64::from(v)),
            Self::Float(v) => toml_edit::value(v),
            Self::Str(v) => toml_edit::value(v),
            Self::StrList(v) => toml_edit::value(v.into_iter().collect::<toml_edit::Array>()),
        }
    }
}

/// Sent whenever `config.toml` changes on disk, or gains or loses a problem.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct SettingsChanged {
    pub settings: SettingsDto,
}

// async: off the window's main thread, which only dispatches (DESIGN 6.1); these touch disk.
#[tauri::command(async)]
pub fn settings_get(state: tauri::State<'_, AppState>) -> Result<SettingsDto, IpcError> {
    Ok(SettingsDto::of(&state.settings))
}

/// Changes one setting; every command takes one request struct (DESIGN 7.2).
#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSetRequest {
    /// The dotted name, such as `look.theme`.
    pub key: String,
    pub value: SettingValue,
}

#[tauri::command(async)]
pub fn settings_set(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    request: SettingsSetRequest,
) -> Result<SettingsDto, IpcError> {
    let config = state
        .settings
        .set_config(&request.key, request.value.into_item())
        .map_err(to_ipc_error)?;
    // The file watcher skips Files' own saves, so what they change applies here.
    crate::window::apply_look_everywhere(&app, &config.look);
    state
        .panes
        .set_visibility(config.folders.hidden, config.folders.system);
    Ok(SettingsDto::of(&state.settings))
}

/// What Ctrl+H sets both `[folders] hidden` and `system` to: shown, unless both already
/// show, so one press always shows everything.
fn shows_after_toggle(folders: &FoldersConfig) -> bool {
    !(folders.hidden && folders.system)
}

/// Ctrl+H: shows or hides hidden and system files together, in one save; every window
/// hears of it as of an edit on disk.
#[tauri::command(async)]
pub fn folders_toggle_hidden(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<SettingsDto, IpcError> {
    let show = shows_after_toggle(&state.settings.config().folders);
    let config = state
        .settings
        .set_configs(vec![
            ("folders.hidden", toml_edit::value(show)),
            ("folders.system", toml_edit::value(show)),
        ])
        .map_err(to_ipc_error)?;
    state
        .panes
        .set_visibility(config.folders.hidden, config.folders.system);
    let settings = SettingsDto::of(&state.settings);
    let changed = SettingsChanged {
        settings: settings.clone(),
    };
    if let Err(e) = changed.emit(&app) {
        tracing::warn!(error = %e, "couldn't send the new settings to the windows");
    }
    Ok(settings)
}

/// Keeps what kind of failure a save was, so the UI can offer Retry or "Retry as admin".
fn to_ipc_error(error: EditError) -> IpcError {
    match error {
        EditError::Problem(problem) => IpcError::new(ErrorCode::Invalid, problem.to_string()),
        EditError::Io { path, error } => {
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let detail = format!("{}: {error}", path.display());
            let ipc = IpcError::from(error);
            IpcError {
                message: format!("{name} wasn't saved. {}", ipc.message),
                detail: Some(detail),
                ..ipc
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;

    #[test]
    fn ctrl_h_shows_both_unless_both_already_show() {
        let folders = |hidden, system| files_settings::FoldersConfig {
            hidden,
            system,
            ..Default::default()
        };
        assert!(shows_after_toggle(&folders(false, false)));
        assert!(shows_after_toggle(&folders(true, false)));
        assert!(shows_after_toggle(&folders(false, true)));
        assert!(!shows_after_toggle(&folders(true, true)));
    }

    #[test]
    fn the_request_is_one_struct() {
        let request: SettingsSetRequest = serde_json::from_value(serde_json::json!({
            "key": "look.theme",
            "value": { "kind": "str", "value": "light" }
        }))
        .unwrap();
        assert_eq!(request.key, "look.theme");
    }

    fn io_failure(error: io::Error) -> IpcError {
        to_ipc_error(EditError::Io {
            path: r"C:\Users\u\.files\config.toml".into(),
            error,
        })
    }

    #[test]
    fn a_file_in_use_can_be_retried() {
        let e = io_failure(io::Error::from_raw_os_error(32)); // ERROR_SHARING_VIOLATION
        assert_eq!(e.code, ErrorCode::InUse);
        assert!(e.retryable);
        assert!(e.message.contains("config.toml"), "{}", e.message);
    }

    #[test]
    fn a_refused_save_offers_admin() {
        let e = io_failure(io::Error::from(io::ErrorKind::PermissionDenied));
        assert_eq!(e.code, ErrorCode::AccessDenied);
        assert!(e.admin_would_help);
    }

    #[test]
    fn a_bad_value_is_invalid() {
        let problem = files_settings::SettingsProblem {
            file: "config.toml".into(),
            line: 2,
            column: 9,
            message: "bad".into(),
        };
        assert_eq!(
            to_ipc_error(EditError::Problem(problem)).code,
            ErrorCode::Invalid
        );
    }
}
