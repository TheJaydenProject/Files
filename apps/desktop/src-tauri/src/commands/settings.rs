use files_core::{ErrorCode, IpcError};
use files_settings::{Config, Settings, SettingsProblem};
use serde::{Deserialize, Serialize};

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

#[tauri::command(async)]
pub fn settings_set(
    state: tauri::State<'_, AppState>,
    key: String,
    value: SettingValue,
) -> Result<SettingsDto, IpcError> {
    state
        .settings
        .set_config(&key, value.into_item())
        .map_err(|problem| IpcError::new(ErrorCode::Invalid, problem.to_string()))?;
    Ok(SettingsDto::of(&state.settings))
}
