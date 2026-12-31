use files_core::{ErrorCode, IpcError};
use files_settings::{Config, EditError, Favourite, FoldersConfig, Settings, SettingsProblem};
use serde::{Deserialize, Serialize};
use tauri::Manager;
use tauri_specta::Event;

use crate::AppState;

/// The live preferences, what stops `config.toml` from loading, and the keys in it
/// that Files doesn't know (notes never block anything).
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct SettingsDto {
    pub config: Config,
    pub problems: Vec<SettingsProblem>,
    pub notes: Vec<SettingsProblem>,
    /// The settings folder and its config.toml, for the Settings file panel.
    pub folder: String,
    pub file: String,
}

impl SettingsDto {
    pub fn of(settings: &Settings) -> Self {
        let config = settings.config();
        let file = settings.dir().config().display().to_string();
        // What config.toml's connections hold that Files left out shows with the notes.
        let mut notes = settings.notes();
        notes.extend(crate::commands::net::connection_notes(
            &config.connections,
            &file,
        ));
        Self {
            config: (*config).clone(),
            problems: settings.problems(),
            notes,
            folder: settings.dir().root().display().to_string(),
            file: settings.dir().config().display().to_string(),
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
    // The captures folder is a full path or Files' own: a relative one would send
    // captures to the helper's start folder (B-I5).
    let value = match (request.key.as_str(), request.value) {
        ("captures.folder", SettingValue::Str(text)) => {
            SettingValue::Str(crate::commands::capture::captures_folder_setting(&text)?)
        }
        (_, value) => value,
    };
    let config = state
        .settings
        .set_config(&request.key, value.into_item())
        .map_err(to_ipc_error)?;
    // The file watcher skips Files' own saves, so what they change applies here.
    crate::window::apply_look_everywhere(&app, &config.look);
    state
        .panes
        .set_visibility(config.folders.hidden, config.folders.system);
    state.panes.set_git(config.git.show, config.git.clean);
    state
        .panes
        .set_books_folder(crate::commands::readers::books_folder(
            state.settings.dir(),
            &config.books,
        ));
    apply(&state, after_setting(&request.key));
    if request.key == "captures.folder" {
        crate::commands::capture::captures_changed(&app);
    }
    // Every window hears of it, as of an edit on disk: another window's copy of the
    // settings would otherwise stay as it was.
    Ok(announce(&app, &state))
}

/// A setting Files changes itself (a tray choice): saved, applied and announced as one
/// changed in Settings is.
pub fn set_from_files(
    app: &tauri::AppHandle,
    key: &str,
    value: SettingValue,
) -> Result<(), IpcError> {
    let state = app.state::<AppState>();
    state
        .settings
        .set_config(key, value.into_item())
        .map_err(to_ipc_error)?;
    apply(&state, after_setting(key));
    announce(app, &state);
    Ok(())
}

/// What a setting changes beyond config.toml once it is saved: the file watcher skips
/// Files' own saves, so `settings_set` applies these itself (B-I4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AfterSetting {
    /// The snip key: S in DisabledHotkeys, or out again.
    pub snip: bool,
    /// The helper's start at sign-in, which the snip key and the tray's Win+E change too.
    pub at_login: bool,
    /// The capture settings the helper works by.
    pub captures: bool,
    /// Link: server mode, what viewers may do, blanking, and what the tray shows.
    pub link: bool,
}

/// What changing `key` changes at once.
pub fn after_setting(key: &str) -> AfterSetting {
    AfterSetting {
        snip: key == "captures.snip",
        at_login: matches!(
            key,
            "captures.at_login" | "captures.snip" | "explorer.tray_holds_win_e"
        ),
        captures: key.starts_with("captures."),
        link: ["link.", "blank.", "awake."]
            .iter()
            .any(|section| key.starts_with(section)),
    }
}

/// What start applies: all of it, so a setting edited by hand while Files was closed
/// takes effect (B-10).
pub fn on_start() -> AfterSetting {
    AfterSetting {
        snip: true,
        at_login: true,
        captures: true,
        link: true,
    }
}

/// Applies `after` for the settings as they stand now.
pub fn apply(state: &AppState, after: AfterSetting) {
    if after.snip {
        crate::commands::capture::sync_snip(state);
    }
    if after.at_login {
        crate::commands::tray::apply_at_login(&state.role, &state.settings.config());
    }
    if after.captures {
        crate::commands::capture::push_settings(state);
    }
    if after.link {
        crate::commands::link::apply_settings(state);
    }
}

/// The favourites with `place` added at the end, unless it is one already (places match
/// ignoring case, as Windows paths do).
fn with_favourite(list: &[Favourite], name: &str, place: &str) -> Vec<Favourite> {
    let mut list = list.to_vec();
    if !list.iter().any(|f| f.place.eq_ignore_ascii_case(place)) {
        list.push(Favourite {
            name: name.to_owned(),
            place: place.to_owned(),
        });
    }
    list
}

/// The favourites without `place`. Nothing looks at the disk, so a favourite whose folder
/// is gone (Review Focus 3) removes like any other.
fn without_favourite(list: &[Favourite], place: &str) -> Vec<Favourite> {
    list.iter()
        .filter(|f| !f.place.eq_ignore_ascii_case(place))
        .cloned()
        .collect()
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FavouriteAddRequest {
    pub name: String,
    pub place: String,
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FavouriteRemoveRequest {
    pub place: String,
}

/// "Add this folder to the favourites".
#[tauri::command(async)]
pub fn favourites_add(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    request: FavouriteAddRequest,
) -> Result<SettingsDto, IpcError> {
    let list = with_favourite(
        &state.settings.config().favourites,
        &request.name,
        &request.place,
    );
    save_favourites(&app, &state, &list)
}

/// "Remove this folder from the favourites".
#[tauri::command(async)]
pub fn favourites_remove(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    request: FavouriteRemoveRequest,
) -> Result<SettingsDto, IpcError> {
    let list = without_favourite(&state.settings.config().favourites, &request.place);
    save_favourites(&app, &state, &list)
}

/// Saves the list and tells every window, as after an edit on disk.
fn save_favourites(
    app: &tauri::AppHandle,
    state: &AppState,
    list: &[Favourite],
) -> Result<SettingsDto, IpcError> {
    state.settings.set_favourites(list).map_err(to_ipc_error)?;
    Ok(announce(app, state))
}

/// The settings now, sent to every window and returned.
pub(crate) fn announce(app: &tauri::AppHandle, state: &AppState) -> SettingsDto {
    let settings = SettingsDto::of(&state.settings);
    let changed = SettingsChanged {
        settings: settings.clone(),
    };
    if let Err(e) = changed.emit(app) {
        tracing::warn!(error = %e, "couldn't send the new settings to the windows");
    }
    settings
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
    state.panes.set_git(config.git.show, config.git.clean);
    Ok(announce(&app, &state))
}

/// Keeps what kind of failure a save was, so the UI can offer Retry or "Retry as admin".
pub(crate) fn to_ipc_error(error: EditError) -> IpcError {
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

    fn fav(name: &str, place: &str) -> files_settings::Favourite {
        files_settings::Favourite {
            name: name.into(),
            place: place.into(),
        }
    }
    /// Review Focus 3 (Task 2.11): a favourite whose folder is gone opens with the pane's
    /// usual message, gives the tree an error it shows as no subfolders (never a panic),
    /// and still removes, since removing never looks at the disk.
    #[test]
    fn missing_favourite_opens_with_error_not_crash() {
        use crate::commands::listing::{Panes, TabId, TabKey};
        let d = tempfile::tempdir().unwrap();
        let gone = d.path().join("gone");
        std::fs::create_dir(&gone).unwrap();
        let place = gone.display().to_string();
        std::fs::remove_dir(&gone).unwrap();

        let panes = Panes::default();
        let key = TabKey {
            window: "main".into(),
            tab: TabId(1),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        panes
            .open(&key, &place, None, None, move |delta| {
                let _ = tx.send(delta);
            })
            .unwrap();
        let done = rx.iter().find(|delta| delta.done).unwrap();
        assert_eq!(
            done.error.map(|e| e.message).as_deref(),
            Some("That file or folder doesn't exist.")
        );
        panes.close(&key);

        let tree = crate::commands::tree::children_of(&place, false, false);
        assert_eq!(tree.unwrap_err().code, ErrorCode::NotFound);

        let list = vec![fav("gone", &place), fav("src", r"C:\src")];
        assert_eq!(
            without_favourite(&list, &place),
            vec![fav("src", r"C:\src")]
        );
    }

    #[test]
    fn a_folder_is_a_favourite_once_and_removes_by_its_place() {
        let list = with_favourite(&[], "src", r"C:\src");
        assert_eq!(list, [fav("src", r"C:\src")]);
        assert_eq!(with_favourite(&list, "again", r"c:\SRC"), list, "once");
        let two = with_favourite(&list, "gone", r"C:\no-longer-there");
        // A favourite whose folder is gone still removes: nothing looks at the disk.
        assert_eq!(without_favourite(&two, r"c:\no-longer-there"), list);
        assert_eq!(without_favourite(&list, r"C:\other"), list);
    }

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
    fn what_a_setting_changes_at_once() {
        // The file watcher skips Files' own saves, so what they change applies here: the
        // sign-in start at once (B-I4), and the helper's residency with the snip key (A-5).
        let at_login = after_setting("captures.at_login");
        assert!(at_login.at_login && at_login.captures && !at_login.snip);
        let snip = after_setting("captures.snip");
        assert!(snip.snip && snip.at_login && snip.captures);
        assert!(after_setting("explorer.tray_holds_win_e").at_login);
        assert_eq!(after_setting("look.theme"), AfterSetting::default());
        // Server mode and take over apply at once too, and blanking and keep awake, which
        // sessions and the tray go by.
        assert!(after_setting("link.serve").link && after_setting("link.take_over").link);
        assert!(after_setting("blank.while_viewing").link && after_setting("awake.hours").link);
        assert!(!after_setting("captures.keys").link);
        // At start Files applies them all: a hand-edited snip = true takes effect (B-10).
        assert_eq!(
            on_start(),
            AfterSetting {
                snip: true,
                at_login: true,
                captures: true,
                link: true
            }
        );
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
