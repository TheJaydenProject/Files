//! Remote places (DESIGN FR-10): saved connections, the sessions Files holds to remote
//! servers, and the places that list them. Nothing here connects on its own.

use files_core::{ErrorCode, IpcError};
use files_net::{
    ConnKind, ConnProblem, Connection, new_connection_id, unknown_kind_problem,
    validate_connections,
};
use files_settings::ConnectionConfig;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::commands::settings::{announce, to_ipc_error};

/// The `[[connection]]` entries Files uses, and a problem for each one (or option) left
/// out, in files-net's words.
pub fn connections_of(raw: &[ConnectionConfig]) -> (Vec<Connection>, Vec<ConnProblem>) {
    let mut problems = Vec::new();
    let known: Vec<Connection> = raw
        .iter()
        .filter_map(|entry| match ConnKind::from_name(&entry.kind) {
            Some(kind) => Some(Connection {
                id: entry.id.clone(),
                kind,
                name: entry.name.clone(),
                host: entry.host.clone(),
                user: entry.user.clone(),
                port: entry.port,
                path: entry.path.clone(),
                options: entry.options.clone(),
            }),
            None => {
                problems.push(unknown_kind_problem(&entry.id, &entry.name, &entry.kind));
                None
            }
        })
        .collect();
    let (kept, mut more) = validate_connections(&known);
    problems.append(&mut more);
    (kept, problems)
}

/// A saved connection as the Connect dialog and Connections… show it.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SavedConnectionDto {
    pub id: String,
    /// `ssh`, `smb`, `webdav` or `link`.
    pub kind: String,
    pub name: String,
    pub host: String,
    pub user: String,
    pub port: Option<u16>,
    pub path: Option<String>,
}

impl SavedConnectionDto {
    fn of(c: &Connection) -> SavedConnectionDto {
        SavedConnectionDto {
            id: c.id.clone(),
            kind: c.kind.as_str().to_owned(),
            name: c.name.clone(),
            host: c.host.clone(),
            user: c.user.clone(),
            port: c.port,
            path: c.path.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetConnectionsDto {
    pub connections: Vec<SavedConnectionDto>,
    /// Entries in config.toml that were left out, each saying why.
    pub problems: Vec<String>,
}

/// The saved connections, and what config.toml holds that Files left out.
#[tauri::command(async)]
pub fn net_connections_list(
    state: tauri::State<'_, AppState>,
) -> Result<NetConnectionsDto, IpcError> {
    let (kept, problems) = connections_of(&state.settings.config().connections);
    Ok(NetConnectionsDto {
        connections: kept.iter().map(SavedConnectionDto::of).collect(),
        problems: problems.into_iter().map(|p| p.message).collect(),
    })
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionSaveRequest {
    pub kind: String,
    pub name: String,
    pub host: String,
    pub user: String,
    pub port: Option<u16>,
}

/// The entry `request` adds to `existing`, or why it can't: a name another connection has
/// (ignoring case), or an entry config.toml's rules would leave out.
pub fn connection_to_save(
    existing: &[ConnectionConfig],
    request: &ConnectionSaveRequest,
) -> Result<ConnectionConfig, IpcError> {
    let name = request.name.trim();
    let invalid = |message: String| IpcError::new(ErrorCode::Invalid, message);
    if name.is_empty() {
        return Err(invalid("Give it a name to save it.".to_owned()));
    }
    if existing
        .iter()
        .any(|c| c.name.trim().eq_ignore_ascii_case(name))
    {
        return Err(invalid(format!(
            "A connection named \"{name}\" is already there."
        )));
    }
    let taken: Vec<&str> = existing.iter().map(|c| c.id.as_str()).collect();
    let entry = ConnectionConfig {
        id: new_connection_id(name, &taken),
        kind: request.kind.trim().to_ascii_lowercase(),
        name: name.to_owned(),
        host: request.host.trim().to_owned(),
        user: request.user.trim().to_owned(),
        port: request.port,
        path: None,
        options: std::collections::BTreeMap::new(),
    };
    // The rules a hand-written entry keeps, so a saved one is never left out later.
    let (_, problems) = connections_of(std::slice::from_ref(&entry));
    match problems.into_iter().next() {
        Some(problem) => Err(invalid(problem.message)),
        None => Ok(entry),
    }
}

/// "Save and connect": keeps the connection in config.toml under a name no other has.
#[tauri::command(async)]
pub fn net_connection_save(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    request: ConnectionSaveRequest,
) -> Result<SavedConnectionDto, IpcError> {
    let mut list = state.settings.config().connections.clone();
    let entry = connection_to_save(&list, &request)?;
    list.push(entry.clone());
    state
        .settings
        .set_connections(&list)
        .map_err(to_ipc_error)?;
    announce(&app, &state);
    let (kept, _) = connections_of(std::slice::from_ref(&entry));
    kept.first()
        .map(SavedConnectionDto::of)
        .ok_or_else(|| IpcError::new(ErrorCode::Internal, "The connection wasn't kept."))
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionRemoveRequest {
    pub id: String,
}

/// Removes a saved connection and the password Credential Manager keeps for it.
#[tauri::command(async)]
pub fn net_connection_remove(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    request: ConnectionRemoveRequest,
) -> Result<(), IpcError> {
    let list = state.settings.config().connections.clone();
    let (kept, _) = connections_of(&list);
    let gone = kept.iter().find(|c| c.id == request.id).cloned();
    let rest: Vec<ConnectionConfig> = list.into_iter().filter(|c| c.id != request.id).collect();
    state
        .settings
        .set_connections(&rest)
        .map_err(to_ipc_error)?;
    announce(&app, &state);
    if let Some(connection) = gone {
        files_net::delete_secret(&files_net::secret_target(&connection))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, kind: &str, name: &str, host: &str) -> ConnectionConfig {
        ConnectionConfig {
            id: id.to_owned(),
            kind: kind.to_owned(),
            name: name.to_owned(),
            host: host.to_owned(),
            ..ConnectionConfig::default()
        }
    }

    fn request(kind: &str, name: &str, host: &str) -> ConnectionSaveRequest {
        ConnectionSaveRequest {
            kind: kind.to_owned(),
            name: name.to_owned(),
            host: host.to_owned(),
            user: " me ".to_owned(),
            port: Some(2222),
        }
    }

    #[test]
    fn an_unknown_kind_is_left_out_and_the_rest_are_judged_by_files_net() {
        let raw = [
            entry("a", "ftp", "Old", "ftp.example.com"),
            entry("b", "ssh", "Box", "box.example.com"),
            entry("b", "ssh", "Twin", "twin.example.com"),
        ];
        let (kept, problems) = connections_of(&raw);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].name, "Box");
        let messages: Vec<&str> = problems.iter().map(|p| p.message.as_str()).collect();
        assert_eq!(
            messages,
            [
                "Connection \"Old\" in config.toml was left out: its kind \"ftp\" isn't ssh, \
                 smb, webdav or link.",
                "Connection \"Twin\" in config.toml was left out: its id \"b\" is used twice.",
            ]
        );
    }

    #[test]
    fn a_saved_connection_gets_a_unique_id_and_keeps_the_rules() {
        let existing = [entry("home", "ssh", "Home", "h")];
        let saved = connection_to_save(&existing, &request("SSH", "Home box", "box")).unwrap();
        assert_eq!(saved.id, "home-box");
        assert_eq!((saved.kind.as_str(), saved.user.as_str()), ("ssh", "me"));
        assert_eq!(saved.port, Some(2222));
        let twin = connection_to_save(&existing, &request("ssh", "home", "x")).unwrap_err();
        assert_eq!(
            twin.message,
            "A connection named \"home\" is already there."
        );
        let spaced = connection_to_save(&existing, &request("ssh", "Spaced", "a b")).unwrap_err();
        assert_eq!(spaced.code, ErrorCode::Invalid);
        assert!(spaced.message.contains("no spaces"), "{}", spaced.message);
        let unnamed = connection_to_save(&existing, &request("ssh", " ", "x")).unwrap_err();
        assert_eq!(unnamed.message, "Give it a name to save it.");
    }
}
