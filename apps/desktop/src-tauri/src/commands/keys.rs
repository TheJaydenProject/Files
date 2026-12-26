//! The Keyboard shortcuts page's one write: a `[keys]` line in config.toml (DESIGN 7.6).

use files_core::{ErrorCode, IpcError};
use files_settings::KeyBinding;
use serde::Deserialize;

use crate::AppState;
use crate::commands::settings::{SettingsDto, announce, to_ipc_error};

/// Longer than any command id in the registry.
const MAX_ID_LEN: usize = 100;
/// Longer than any key the grammar spells, four modifiers and a sequence included.
const MAX_KEY_LEN: usize = 64;

/// What the page asks for: a key beside the command's own (`Add`), exactly these keys,
/// none unbinding it (`Replace`), or the command's own keys back (`Reset` removes the line).
#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(tag = "kind", content = "keys", rename_all = "camelCase")]
pub enum KeyBindingDto {
    Add(String),
    Replace(Vec<String>),
    Reset,
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSetKeyRequest {
    pub command_id: String,
    pub binding: KeyBindingDto,
}

/// The line to write for a request, or why it can't be written. The key grammar itself is
/// the keymap's to judge: a key it can't read is reported on the page, never fatal.
fn checked(request: SettingsSetKeyRequest) -> Result<(String, Option<KeyBinding>), IpcError> {
    let id = request.command_id;
    let is_id = !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if !is_id {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            format!("\"{}\" isn't a command name.", id.escape_debug()),
        ));
    }
    let check_key = |keys: &str| {
        let is_key = !keys.trim().is_empty()
            && keys.len() <= MAX_KEY_LEN
            && !keys.chars().any(char::is_control);
        if is_key {
            Ok(())
        } else {
            Err(IpcError::new(
                ErrorCode::Invalid,
                format!("\"{}\" isn't a key.", keys.escape_debug()),
            ))
        }
    };
    let binding = match request.binding {
        KeyBindingDto::Add(keys) => {
            check_key(&keys)?;
            Some(KeyBinding::Add(keys))
        }
        KeyBindingDto::Replace(list) => {
            list.iter().try_for_each(|keys| check_key(keys))?;
            Some(KeyBinding::Replace(list))
        }
        KeyBindingDto::Reset => None,
    };
    Ok((id, binding))
}

/// Writes or removes the command's `[keys]` line. The new keys work at once: every window
/// hears of the change and rebuilds its keymap from it.
#[tauri::command(async)]
pub fn settings_set_key(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    request: SettingsSetKeyRequest,
) -> Result<SettingsDto, IpcError> {
    let (id, binding) = checked(request)?;
    state
        .settings
        .set_key(&id, binding.as_ref())
        .map_err(to_ipc_error)?;
    Ok(announce(&app, &state))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(id: &str, binding: KeyBindingDto) -> SettingsSetKeyRequest {
        SettingsSetKeyRequest {
            command_id: id.into(),
            binding,
        }
    }

    #[test]
    fn the_page_s_requests_become_key_lines() {
        assert_eq!(
            checked(request("ops.duplicate", KeyBindingDto::Add("Q".into()))).unwrap(),
            (
                "ops.duplicate".to_owned(),
                Some(KeyBinding::Add("Q".into()))
            )
        );
        assert_eq!(
            checked(request("ops.copy", KeyBindingDto::Replace(Vec::new())))
                .unwrap()
                .1,
            Some(KeyBinding::Replace(Vec::new())),
            "no keys at all unbinds the command"
        );
        assert_eq!(
            checked(request("frame.split-equally", KeyBindingDto::Reset))
                .unwrap()
                .1,
            None
        );
    }

    #[test]
    fn a_bad_command_name_or_key_is_refused() {
        assert!(checked(request("", KeyBindingDto::Reset)).is_err());
        assert!(checked(request("ops.copy\n[look]", KeyBindingDto::Reset)).is_err());
        assert!(checked(request(&"a".repeat(101), KeyBindingDto::Reset)).is_err());
        assert!(checked(request("ops.copy", KeyBindingDto::Add(" ".into()))).is_err());
        assert!(
            checked(request(
                "ops.copy",
                KeyBindingDto::Replace(vec!["Q".into(), "x".repeat(65)])
            ))
            .is_err()
        );
        let refused = checked(request("ops.copy", KeyBindingDto::Add("Q\u{7}".into())));
        assert_eq!(refused.unwrap_err().code, ErrorCode::Invalid);
    }
}
