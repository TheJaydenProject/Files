//! Remote places (DESIGN FR-10): saved connections, the sessions Files holds to remote
//! servers, and the places that list them. Nothing here connects on its own.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use files_core::{Address, ErrorCode, IpcError};
use files_net::{
    Answer, ConnKind, ConnProblem, Connection, Question, QuestionQueue, Remotes, SFTP_CAPS,
    SshContext, new_connection_id, server_key, unknown_kind_problem, validate_connections,
};
use files_settings::ConnectionConfig;
use files_vfs::ListingEvent;
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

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

/// The connection an `ssh://` address reaches: a saved one for the same server (with the
/// address's user, when it names one), or one made from the address alone.
pub fn connection_for(address: &Address, saved: &[Connection]) -> Option<Connection> {
    let Address::Ssh {
        user, host, port, ..
    } = address
    else {
        return None;
    };
    let port = port.unwrap_or(22);
    let same_server = |c: &&Connection| {
        c.kind == ConnKind::Ssh
            && c.host.trim().eq_ignore_ascii_case(host)
            && c.port.unwrap_or(22) == port
            && (user.is_empty() || c.user == *user)
    };
    Some(match saved.iter().find(same_server) {
        Some(c) => Connection {
            user: if user.is_empty() {
                c.user.clone()
            } else {
                user.clone()
            },
            ..c.clone()
        },
        None => Connection {
            id: String::new(),
            kind: ConnKind::Ssh,
            name: host.clone(),
            host: host.clone(),
            user: user.clone(),
            port: (port != 22).then_some(port),
            path: None,
            options: std::collections::BTreeMap::new(),
        },
    })
}

/// Where a pane goes once connected: `~` resolved against the home folder, and the user
/// who signed in named, so the pane's address finds the connection again.
pub fn address_after_connect(address: &Address, user: &str, home: &str) -> Address {
    let Address::Ssh {
        host, port, path, ..
    } = address
    else {
        return address.clone();
    };
    let home = home.trim_end_matches('/');
    let resolved = match path.strip_prefix('~') {
        Some("") => {
            if home.is_empty() {
                "/".to_owned()
            } else {
                home.to_owned()
            }
        }
        Some(under) => format!("{home}{under}"),
        None => path.clone(),
    };
    Address::Ssh {
        user: user.to_owned(),
        host: host.clone(),
        port: *port,
        path: resolved,
    }
}

/// `ssh://user@host[:port]`, the server part of a remote address.
fn server_of(at: &Address) -> String {
    match at {
        Address::Ssh {
            user, host, port, ..
        } => Address::Ssh {
            user: user.clone(),
            host: host.clone(),
            port: *port,
            path: "/".to_owned(),
        }
        .display()
        .trim_end_matches('/')
        .to_owned(),
        other => other.display(),
    }
}

/// A cold remote pane's words (Part II "Remote folders").
pub fn not_connected(at: &Address) -> IpcError {
    IpcError::new(
        ErrorCode::RemoteDown,
        format!(
            "{} is not connected. Files connects only when you ask.",
            server_of(at)
        ),
    )
}

/// A question as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NetQuestionDto {
    /// A server whose key Files has never seen.
    HostKey {
        host: String,
        port: u16,
        #[serde(rename = "keyType")]
        key_type: String,
        fingerprint: String,
    },
    Passphrase {
        #[serde(rename = "keyFile")]
        key_file: String,
        wrong: bool,
    },
    Password {
        user: String,
        host: String,
        wrong: bool,
    },
    /// A server's own prompts.
    Prompts {
        host: String,
        name: String,
        instructions: String,
        prompts: Vec<NetPromptDto>,
    },
    /// The server's copy changed while you edited yours.
    UploadClash { name: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetPromptDto {
    pub text: String,
    /// False hides what is typed.
    pub echo: bool,
}

/// What arrives on a connect's channel: a question, by its id.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetEvent {
    pub id: u32,
    pub question: NetQuestionDto,
}

/// The window's answer.
#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NetAnswerDto {
    Yes,
    No,
    Text { text: String, save: bool },
    Texts { texts: Vec<String> },
    Choice { choice: NetClashChoice },
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum NetClashChoice {
    OverwriteTheirs,
    KeepBoth,
    DownloadTheirsAndCompare,
}

pub fn question_dto(question: &Question) -> NetQuestionDto {
    match question.clone() {
        Question::HostKey {
            host,
            port,
            key_type,
            fingerprint,
        } => NetQuestionDto::HostKey {
            host,
            port,
            key_type,
            fingerprint,
        },
        Question::Passphrase { key_file, wrong } => NetQuestionDto::Passphrase { key_file, wrong },
        Question::Password { user, host, wrong } => NetQuestionDto::Password { user, host, wrong },
        Question::Prompts {
            host,
            name,
            instructions,
            prompts,
        } => NetQuestionDto::Prompts {
            host,
            name,
            instructions,
            prompts: prompts
                .into_iter()
                .map(|p| NetPromptDto {
                    text: p.text,
                    echo: p.echo,
                })
                .collect(),
        },
        Question::UploadClash { name } => NetQuestionDto::UploadClash { name },
    }
}

pub fn answer_of(answer: NetAnswerDto) -> Answer {
    match answer {
        NetAnswerDto::Yes => Answer::Yes,
        NetAnswerDto::No => Answer::No,
        NetAnswerDto::Text { text, save } => Answer::Text {
            text: files_net::Secret::new(text),
            save,
        },
        NetAnswerDto::Texts { texts } => {
            Answer::Texts(texts.into_iter().map(files_net::Secret::new).collect())
        }
        NetAnswerDto::Choice { choice } => Answer::Choice(match choice {
            NetClashChoice::OverwriteTheirs => files_net::ClashChoice::OverwriteTheirs,
            NetClashChoice::KeepBoth => files_net::ClashChoice::KeepBoth,
            NetClashChoice::DownloadTheirsAndCompare => {
                files_net::ClashChoice::DownloadTheirsAndCompare
            }
        }),
        NetAnswerDto::Cancel => Answer::Cancel,
    }
}

/// The Windows OpenSSH agent's pipe (DESIGN 10): asked first when signing in.
const AGENT_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";

/// The remote places Files holds: the live connections, the host keys it trusts, and the
/// questions waiting for the window.
pub struct Net {
    remotes: Option<Arc<Remotes>>,
    host_keys: Arc<Mutex<files_net::HostKeys>>,
    questions: Arc<QuestionQueue>,
    settings: Arc<files_settings::Settings>,
}

impl Net {
    /// `pinned` is state.toml's `[ssh_keys]`; `~/.ssh/known_hosts` is read as it stands.
    pub fn new(settings: Arc<files_settings::Settings>, pinned: BTreeMap<String, String>) -> Net {
        let known_hosts = home()
            .map(|h| vec![h.join(".ssh").join("known_hosts")])
            .unwrap_or_default();
        let remotes = match Remotes::new() {
            Ok(remotes) => Some(Arc::new(remotes)),
            Err(e) => {
                tracing::warn!(problem = %e.message, "remote places can't start");
                None
            }
        };
        Net {
            remotes,
            host_keys: Arc::new(Mutex::new(files_net::HostKeys::new(known_hosts, pinned))),
            questions: QuestionQueue::new(),
            settings,
        }
    }

    /// What the listing threads read remote folders through.
    pub fn remotes(&self) -> Option<Arc<Remotes>> {
        self.remotes.clone()
    }

    fn running(&self) -> Result<Arc<Remotes>, IpcError> {
        self.remotes.clone().ok_or_else(|| {
            IpcError::new(
                ErrorCode::Internal,
                "Remote places couldn't start in this run of Files.",
            )
        })
    }

    /// What connecting reads: `~/.ssh/config` as it stands now, the trusted keys, the
    /// agent, Credential Manager; a pinned key is kept in state.toml at once.
    fn ssh_context(&self) -> Arc<SshContext> {
        let home = home();
        let config = home
            .as_ref()
            .and_then(|h| std::fs::read_to_string(h.join(".ssh").join("config")).ok())
            .map(|text| files_net::parse_ssh_config(&text))
            .unwrap_or_default();
        let settings = self.settings.clone();
        let keep: files_net::KeepPins = Arc::new(move |table: &BTreeMap<String, String>| {
            if let Err(e) = files_settings::save_ssh_keys(settings.dir(), table) {
                tracing::warn!(error = %e, "a pinned host key wasn't kept in state.toml");
            }
        });
        Arc::new(SshContext {
            config,
            home,
            host_keys: self.host_keys.clone(),
            on_pin: Some(keep),
            secrets: Arc::new(files_net::CredentialStore::default()),
            agent: agent_from(std::env::var("FILES_SSH_AGENT").ok()),
            connect_timeout: files_net::CONNECT_TIMEOUT,
        })
    }
}

/// The folder `~` stands for: the Windows profile folder.
fn home() -> Option<PathBuf> {
    ssh_home_from(
        std::env::var_os("FILES_SSH_HOME"),
        std::env::var_os("USERPROFILE"),
    )
}

/// The folder whose `.ssh` Files reads: `FILES_SSH_HOME` when set (a portable setup, or a
/// test run kept away from your own keys), else the profile folder.
fn ssh_home_from(
    files_ssh_home: Option<std::ffi::OsString>,
    profile: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    [files_ssh_home, profile]
        .into_iter()
        .flatten()
        .find(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// The agent asked first: `FILES_SSH_AGENT` names another pipe, or `off` asks none.
fn agent_from(value: Option<String>) -> Option<String> {
    match value {
        None => Some(AGENT_PIPE.to_owned()),
        Some(v) if v.trim().is_empty() || v.trim().eq_ignore_ascii_case("off") => None,
        Some(v) => Some(v),
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// An SSH server's folder as a place a pane lists: from the live connection, or, with
/// none, the words that Files connects only when asked. Never connects on its own.
pub struct RemotePlace {
    remotes: Option<Arc<Remotes>>,
}

impl RemotePlace {
    pub fn new(remotes: Option<Arc<Remotes>>) -> RemotePlace {
        RemotePlace { remotes }
    }
}

impl files_vfs::Place for RemotePlace {
    fn list(&self, at: &Address, cancel: &AtomicBool, on_event: &mut dyn FnMut(ListingEvent)) {
        let Address::Ssh {
            user,
            host,
            port,
            path,
        } = at
        else {
            on_event(ListingEvent::Failed(IpcError::new(
                ErrorCode::Unsupported,
                "That isn't a remote folder.",
            )));
            return;
        };
        let key = server_key(user, host, port.unwrap_or(22));
        let live = self.remotes.as_ref().and_then(|r| r.get(&key));
        let (Some(remotes), Some(live)) = (&self.remotes, live) else {
            on_event(ListingEvent::Failed(not_connected(at)));
            return;
        };
        let result = remotes.list(&live, path, cancel, &mut |batch| {
            on_event(ListingEvent::Batch(batch));
        });
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        on_event(match result {
            Ok(()) => ListingEvent::Done,
            Err(e) => ListingEvent::Failed(e),
        });
    }

    fn caps(&self, _at: &Address) -> files_vfs::PlaceCaps {
        files_vfs::PlaceCaps {
            writable: SFTP_CAPS.writable,
            recycle_bin: SFTP_CAPS.recycle_bin,
            watch: SFTP_CAPS.watch,
        }
    }
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetConnectRequest {
    /// The place to open, such as `ssh://me@box.lan` (no folder: the home folder).
    pub address: String,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetConnected {
    /// Where to open the pane: the folder the server named, and the user who signed in.
    pub address: String,
    /// Things to tell the person that didn't stop the connection.
    pub notes: Vec<String>,
}

/// Connect…: connects to an `ssh://` place, asking on `channel` what the server asks
/// (a new host key, a password), and says where to open the pane.
#[tauri::command(async)]
pub fn net_connect(
    state: tauri::State<'_, AppState>,
    request: NetConnectRequest,
    channel: Channel<NetEvent>,
) -> Result<NetConnected, IpcError> {
    let address = Address::parse(&request.address)
        .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?;
    let (saved, _) = connections_of(&state.settings.config().connections);
    let connection = connection_for(&address, &saved).ok_or_else(|| {
        IpcError::new(
            ErrorCode::Unsupported,
            "Connect opens ssh:// places; WebDAV and SMB places open as folders.",
        )
    })?;
    let remotes = state.net.running()?;
    let tell: files_net::Tell = Arc::new(move |id, question: &Question| {
        let event = NetEvent {
            id: u32::try_from(id).unwrap_or(u32::MAX),
            question: question_dto(question),
        };
        channel.send(event).is_ok()
    });
    let asker = state.net.questions.asker(tell);
    let live = remotes.connect_ssh(connection, state.net.ssh_context(), asker)?;
    let opened = address_after_connect(&address, live.session.user(), &live.home);
    Ok(NetConnected {
        address: opened.display(),
        notes: live.session.notes().to_vec(),
    })
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetAnswerRequest {
    pub id: u32,
    pub answer: NetAnswerDto,
}

/// The window's answer to a question a connection waits on; false when none waits.
#[tauri::command(async)]
pub fn net_answer(
    state: tauri::State<'_, AppState>,
    request: NetAnswerRequest,
) -> Result<bool, IpcError> {
    Ok(state
        .net
        .questions
        .answer(u64::from(request.id), answer_of(request.answer)))
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LiveConnectionDto {
    /// `user@host:port`.
    pub server: String,
    /// When it connected, in milliseconds since 1970.
    #[specta(type = u32)]
    pub since_ms: i64,
}

/// The connections Files holds now.
#[tauri::command(async)]
pub fn net_live(state: tauri::State<'_, AppState>) -> Result<Vec<LiveConnectionDto>, IpcError> {
    Ok(state
        .net
        .remotes()
        .map(|r| r.live())
        .unwrap_or_default()
        .into_iter()
        .map(|(server, since_ms)| LiveConnectionDto { server, since_ms })
        .collect())
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetDisconnectRequest {
    pub server: String,
}

/// Ends a live connection; its panes show their cached listings.
#[tauri::command(async)]
pub fn net_disconnect(
    state: tauri::State<'_, AppState>,
    request: NetDisconnectRequest,
) -> Result<bool, IpcError> {
    Ok(state
        .net
        .remotes()
        .is_some_and(|r| r.disconnect(&request.server)))
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetForgetKeyRequest {
    pub host: String,
    pub port: u16,
}

/// Forgets the key pinned for a server, the deliberate step after a changed key: the next
/// connection asks about the key as a new one.
#[tauri::command(async)]
pub fn net_forget_key(
    state: tauri::State<'_, AppState>,
    request: NetForgetKeyRequest,
) -> Result<bool, IpcError> {
    let (forgot, table) = {
        let mut keys = lock(&state.net.host_keys);
        let forgot = keys.forget(&request.host, request.port);
        (forgot, keys.pinned().clone())
    };
    if forgot {
        files_settings::save_ssh_keys(state.settings.dir(), &table).map_err(to_ipc_error)?;
    }
    Ok(forgot)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ssh(user: &str, host: &str, port: Option<u16>, path: &str) -> Address {
        Address::Ssh {
            user: user.to_owned(),
            host: host.to_owned(),
            port,
            path: path.to_owned(),
        }
    }

    fn saved(id: &str, host: &str, user: &str, port: Option<u16>) -> Connection {
        Connection {
            id: id.to_owned(),
            kind: ConnKind::Ssh,
            name: format!("{id} name"),
            host: host.to_owned(),
            user: user.to_owned(),
            port,
            path: None,
            options: std::collections::BTreeMap::from([(
                "compression".to_owned(),
                "yes".to_owned(),
            )]),
        }
    }

    #[test]
    fn an_address_reaches_its_saved_connection_or_one_of_its_own() {
        let list = [
            saved("home", "box.lan", "me", None),
            saved("other", "box.lan", "me", Some(2222)),
        ];
        // Same server, port 22 written or not: the saved one, with its options.
        let found = connection_for(&ssh("", "box.lan", None, "/srv"), &list).unwrap();
        assert_eq!(found.id, "home");
        assert_eq!(found.options["compression"], "yes");
        let found = connection_for(&ssh("", "box.lan", Some(22), "/"), &list).unwrap();
        assert_eq!(found.id, "home");
        assert_eq!(
            connection_for(&ssh("me", "box.lan", Some(2222), "/"), &list)
                .unwrap()
                .id,
            "other"
        );
        // Another user on the same server signs in as that user.
        let them = connection_for(&ssh("them", "box.lan", None, "/"), &list).unwrap();
        assert_eq!((them.id.as_str(), them.user.as_str()), ("", "them"));
        // A server nothing names: made from the address.
        let typed = connection_for(&ssh("me", "nas", Some(2200), "/"), &list).unwrap();
        assert_eq!(
            (
                typed.kind,
                typed.host.as_str(),
                typed.user.as_str(),
                typed.port
            ),
            (ConnKind::Ssh, "nas", "me", Some(2200))
        );
        assert!(typed.options.is_empty());
        assert_eq!(connection_for(&Address::Pc, &list), None);
    }

    #[test]
    fn a_connected_pane_names_its_user_and_its_real_folder() {
        assert_eq!(
            address_after_connect(&ssh("", "box.lan", None, "~"), "me", "/home/me"),
            ssh("me", "box.lan", None, "/home/me")
        );
        assert_eq!(
            address_after_connect(
                &ssh("me", "box.lan", Some(2222), "~/docs"),
                "me",
                "/home/me"
            ),
            ssh("me", "box.lan", Some(2222), "/home/me/docs")
        );
        assert_eq!(
            address_after_connect(&ssh("", "box.lan", None, "/var/log"), "me", "/home/me"),
            ssh("me", "box.lan", None, "/var/log")
        );
        // A home at the root.
        assert_eq!(
            address_after_connect(&ssh("", "h", None, "~/x"), "me", "/"),
            ssh("me", "h", None, "/x")
        );
    }

    #[test]
    fn a_cold_remote_pane_says_files_connects_only_when_asked() {
        let cold = not_connected(&ssh("me", "box.lan", Some(2222), "/srv/files"));
        assert_eq!(cold.code, ErrorCode::RemoteDown);
        assert_eq!(
            cold.message,
            "ssh://me@box.lan:2222 is not connected. Files connects only when you ask."
        );
    }

    #[test]
    fn ssh_home_and_agent_can_be_pointed_elsewhere() {
        use std::ffi::OsString;
        let profile = Some(OsString::from(r"C:\Users\me"));
        // FILES_SSH_HOME, when set, is the folder whose .ssh Files reads.
        assert_eq!(
            ssh_home_from(Some(OsString::from(r"D:\portable")), profile.clone()),
            Some(PathBuf::from(r"D:\portable"))
        );
        assert_eq!(
            ssh_home_from(None, profile.clone()),
            Some(PathBuf::from(r"C:\Users\me"))
        );
        assert_eq!(
            ssh_home_from(Some(OsString::new()), profile),
            Some(PathBuf::from(r"C:\Users\me"))
        );
        assert_eq!(ssh_home_from(None, None), None);
        // FILES_SSH_AGENT: off (or empty) asks no agent; a pipe path asks that one.
        assert_eq!(agent_from(None).as_deref(), Some(r"\\.\pipe\openssh-ssh-agent"));
        assert_eq!(agent_from(Some("off".to_owned())), None);
        assert_eq!(agent_from(Some(String::new())), None);
        assert_eq!(
            agent_from(Some(r"\\.\pipe\other-agent".to_owned())).as_deref(),
            Some(r"\\.\pipe\other-agent")
        );
    }

    #[test]
    fn a_remote_pane_with_no_connection_never_connects_on_its_own() {
        use files_vfs::Place;
        let at = ssh("me", "box.lan", None, "/srv");
        for remotes in [None, Some(Arc::new(Remotes::new().unwrap()))] {
            let place = RemotePlace::new(remotes);
            let mut events = Vec::new();
            place.list(&at, &AtomicBool::new(false), &mut |e| events.push(e));
            match events.as_slice() {
                [ListingEvent::Failed(e)] => assert_eq!(
                    e.message,
                    "ssh://me@box.lan is not connected. Files connects only when you ask."
                ),
                _ => panic!("expected one failure, got {} events", events.len()),
            }
        }
        // No recycle bin there, so deletes always ask.
        let caps = RemotePlace::new(None).caps(&at);
        assert!(caps.writable && !caps.recycle_bin && !caps.watch);
    }

    #[test]
    fn questions_and_answers_cross_to_the_window_and_back() {
        let asked = question_dto(&Question::HostKey {
            host: "box.lan".to_owned(),
            port: 22,
            key_type: "ssh-ed25519".to_owned(),
            fingerprint: "SHA256:abc".to_owned(),
        });
        let json = serde_json::to_value(&asked).unwrap();
        assert_eq!(json["kind"], "hostKey");
        assert_eq!(json["keyType"], "ssh-ed25519");
        assert_eq!(json["fingerprint"], "SHA256:abc");
        let prompts = question_dto(&Question::Prompts {
            host: "h".to_owned(),
            name: "OTP".to_owned(),
            instructions: String::new(),
            prompts: vec![files_net::Prompt {
                text: "Code: ".to_owned(),
                echo: false,
            }],
        });
        assert_eq!(
            prompts,
            NetQuestionDto::Prompts {
                host: "h".to_owned(),
                name: "OTP".to_owned(),
                instructions: String::new(),
                prompts: vec![NetPromptDto {
                    text: "Code: ".to_owned(),
                    echo: false
                }],
            }
        );
        let typed: NetAnswerDto =
            serde_json::from_value(serde_json::json!({"kind": "text", "text": "pw", "save": true}))
                .unwrap();
        assert_eq!(
            answer_of(typed),
            Answer::Text {
                text: files_net::Secret::new("pw"),
                save: true
            }
        );
        let yes: NetAnswerDto = serde_json::from_value(serde_json::json!({"kind": "yes"})).unwrap();
        assert_eq!(answer_of(yes), Answer::Yes);
        let texts: NetAnswerDto =
            serde_json::from_value(serde_json::json!({"kind": "texts", "texts": ["1", "2"]}))
                .unwrap();
        assert_eq!(
            answer_of(texts),
            Answer::Texts(vec![
                files_net::Secret::new("1"),
                files_net::Secret::new("2")
            ])
        );
    }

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
