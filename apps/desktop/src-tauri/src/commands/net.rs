//! Remote places (DESIGN FR-10): saved connections, the sessions Files holds to remote
//! servers, and the places that list them. Nothing here connects on its own.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use files_core::{Address, ErrorCode, IpcError};
use files_net::{
    Answer, ConnKind, ConnProblem, Connection, Question, QuestionQueue, Remotes, SFTP_CAPS,
    SshContext, dav_key, new_connection_id, server_key, unknown_kind_problem, validate_connections,
};
use files_settings::ConnectionConfig;
use files_vfs::ListingEvent;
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
    let list = state.settings.config().connections.clone();
    let entry = connection_to_save(&list, &request)?;
    // Only the new [[connection]] is written: every other entry, its comments, unknown
    // keys and anything Files refused in it, stays exactly as written.
    state
        .settings
        .save_connection(&entry)
        .map_err(to_ipc_error)?;
    announce(&app, &state);
    // A Link PC saved shows under the tray's Connect to.
    crate::commands::link::push_tray(&state);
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
    // Only that [[connection]] goes; the others stay exactly as written.
    state
        .settings
        .remove_connection(&request.id)
        .map_err(to_ipc_error)?;
    announce(&app, &state);
    crate::commands::link::push_tray(&state);
    if let Some(connection) = gone {
        // Under the entry's own user and the one it signed in as (F24).
        for target in files_net::secret_targets_to_forget(&connection, &ssh_config()) {
            files_net::delete_secret(&target)?;
        }
    }
    Ok(())
}

/// Runs `work` on the blocking threads: a remote call waits on the network, or on a
/// window's answer, without holding one of the few async workers every command shares.
pub(crate) async fn off_the_workers<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, IpcError> + Send + 'static,
) -> Result<T, IpcError> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| {
            IpcError::new(ErrorCode::Internal, "Something unexpected went wrong.")
                .with_detail(e.to_string())
        })?
}

/// Tells each question to `window` alone: other windows neither see nor answer it.
fn tell_window(app: &tauri::AppHandle, window: &str) -> files_net::Tell {
    use tauri::Manager;
    use tauri_specta::Event;
    let (app, window) = (app.clone(), window.to_owned());
    Arc::new(move |id, question: &Question| {
        // emit_to says Ok when no window has the label: a question for a window that's
        // gone would wait for an answer nobody can give (review G29).
        if app.get_webview_window(&window).is_none() {
            return false;
        }
        let event = NetQuestionEvent {
            id: u32::try_from(id).unwrap_or(u32::MAX),
            question: question_dto(question),
        };
        event.emit_to(&app, window.as_str()).is_ok()
    })
}

/// From now on, every window hears when a question stops waiting (answered in any window,
/// its window closed, or its work gave up), and closes it.
pub fn tell_question_ends(app: &tauri::AppHandle) {
    use tauri_specta::Event;
    let handle = app.clone();
    let state = tauri::Manager::state::<AppState>(app);
    state.net.questions.on_closed(Arc::new(move |id| {
        let ended = NetQuestionClosed {
            id: u32::try_from(id).unwrap_or(u32::MAX),
        };
        if let Err(e) = ended.emit(&handle) {
            tracing::warn!(error = %e, "a question's end didn't reach the windows");
        }
    }));
}

/// What config.toml's connections hold that Files left out (an entry, or a secret-looking
/// option), as notes beside the other settings notes (the 7.1 ruling): never the value.
pub fn connection_notes(
    entries: &[ConnectionConfig],
    file: &str,
) -> Vec<files_settings::SettingsProblem> {
    let (_, problems) = connections_of(entries);
    problems
        .into_iter()
        .map(|problem| files_settings::SettingsProblem {
            file: file.to_owned(),
            line: 0,
            column: 0,
            message: problem.message,
        })
        .collect()
}

/// `~/.ssh/config` (under FILES_SSH_HOME when set), parsed; empty when there is none.
fn ssh_config() -> files_net::SshConfig {
    home()
        .and_then(|h| std::fs::read_to_string(h.join(".ssh").join("config")).ok())
        .map(|text| files_net::parse_ssh_config(&text))
        .unwrap_or_default()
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

/// Where a WebDAV pane goes once connected: the same folder, naming the user who signed
/// in, so the pane's address finds the connection again.
pub fn dav_after_connect(address: &Address, user: &str) -> Address {
    let mut opened = address.clone();
    if let Address::Dav { user: named, .. } = &mut opened {
        user.clone_into(named);
    }
    opened
}

/// A WebDAV address as Windows' WebClient redirector names it for a drive letter:
/// `https://host:8443/a` is `\\host@SSL@8443\a`, a server's root `\\host@SSL\DavWWWRoot`.
pub fn dav_unc(address: &str) -> Option<String> {
    let Ok(Address::Dav {
        tls,
        host,
        port,
        path,
        ..
    }) = Address::parse(address)
    else {
        return None;
    };
    let mut unc = format!(r"\\{host}");
    if tls {
        unc.push_str("@SSL");
    }
    if let Some(port) = port {
        unc.push_str(&format!("@{port}"));
    }
    let folder = path.trim_matches('/');
    if folder.is_empty() {
        unc.push_str(r"\DavWWWRoot");
    } else {
        unc.push('\\');
        unc.push_str(&folder.replace('/', "\\"));
    }
    Some(unc)
}

/// `ssh://user@host[:port]`, the server part of a remote address.
fn server_of(at: &Address) -> String {
    match at {
        Address::Dav {
            tls,
            user,
            host,
            port,
            ..
        } => dav_key(*tls, user, host, *port),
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

/// The remote places Files holds: the live connections and the cache they list through,
/// the host keys it trusts, and the questions waiting for the window.
pub struct Net {
    source: Arc<RemoteSource>,
    host_keys: Arc<Mutex<files_net::HostKeys>>,
    questions: Arc<QuestionQueue>,
    settings: Arc<files_settings::Settings>,
    /// The last cleanup: when, and what it removed.
    last_cleanup: Mutex<Option<(i64, files_net::CleanupReport)>>,
    /// Windows' own networking, for SMB shares.
    wnet: files_net::WindowsWnet,
    /// The drives Files mapped this run: the only ones it disconnects.
    drives: files_net::DriveMaps,
    /// journal.db's `edits`; None when journal.db can't be opened.
    edits: Option<Arc<files_net::EditStore>>,
    /// `remote-edits\` in the data folder: edited copies, never the cache.
    edits_dir: PathBuf,
    /// Each edited copy's size and time the watch last tried to send, so a save that
    /// couldn't go isn't tried every look; only a later, different one is.
    tried: Mutex<HashMap<(String, String), (u64, i64)>>,
    /// Edits whose copy is being fetched: the watch leaves them alone while the new copy
    /// is swapped in.
    fetching: Mutex<HashSet<(String, String)>>,
}

impl Net {
    /// A window closed: the questions it asked are answered Cancel, so the work waiting
    /// on them ends instead of waiting for an answer nobody can give.
    pub fn window_closed(&self, label: &str) {
        self.questions.cancel_window(label);
    }

    /// A window opened under `label`, which a closed window may have had (the editor's
    /// always comes back as "editor", the main window's can): it is asked questions again.
    pub fn window_opened(&self, label: &str) {
        self.questions.window_opened(label);
    }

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
        let cache = match files_net::NetCache::open(&settings.dir().cache()) {
            Ok(cache) => Some(Arc::new(cache)),
            Err(e) => {
                tracing::warn!(problem = %e.detail.as_deref().unwrap_or(&e.message), "the offline cache can't open; remote panes list without it");
                None
            }
        };
        let root = settings.dir().root().to_path_buf();
        let edits = files_net::EditStore::open(&root.join("journal.db"))
            .inspect_err(|e| {
                tracing::warn!(problem = %e.message, "remote edits can't be recorded");
            })
            .ok()
            .map(Arc::new);
        // An upload cut short by an exit, or a copy saved while Files wasn't running,
        // reads as a change to send, never as clean.
        if let Some(store) = &edits {
            let changed = store.recover();
            if changed > 0 {
                tracing::info!(changed, "remote edits with unsent changes found at start");
            }
        }
        Net {
            source: Arc::new(RemoteSource::new(remotes, cache, settings.clone())),
            host_keys: Arc::new(Mutex::new(files_net::HostKeys::new(known_hosts, pinned))),
            questions: QuestionQueue::new(),
            settings,
            last_cleanup: Mutex::new(None),
            wnet: files_net::WindowsWnet,
            drives: files_net::DriveMaps::default(),
            edits,
            edits_dir: root.join("remote-edits"),
            tried: Mutex::new(HashMap::new()),
            fetching: Mutex::new(HashSet::new()),
        }
    }

    fn edit_store(&self) -> Result<Arc<files_net::EditStore>, IpcError> {
        self.edits.clone().ok_or_else(|| {
            IpcError::new(
                ErrorCode::Internal,
                "Files can't record remote edits: journal.db couldn't be opened.",
            )
        })
    }

    /// What the listing threads read remote folders through.
    pub fn source(&self) -> Arc<RemoteSource> {
        self.source.clone()
    }

    fn remotes(&self) -> Option<Arc<Remotes>> {
        self.source.remotes.clone()
    }

    /// The next read of a server's folder asks the server, as after a change Files made.
    pub(crate) fn check_folder(&self, server: &str, path: &str) {
        self.source.check_now(server, path);
    }

    pub(crate) fn running(&self) -> Result<Arc<Remotes>, IpcError> {
        self.remotes().ok_or_else(|| {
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
        let config = ssh_config();
        let settings = self.settings.clone();
        // Only the entry pinned is written, onto state.toml as it is now.
        let keep: files_net::KeepPins = Arc::new(move |name: &str, value: &str| {
            if let Err(e) = files_settings::update_ssh_key(settings.dir(), name, Some(value)) {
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
            // After the OpenSSH agent, PuTTY's Pageant when it runs and is allowed (B-32,
            // 13A fix X11).
            pageant: self.settings.config().net.pageant,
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

/// What remote panes list from: the live connections, the offline cache, `[cache]` and
/// `[net]`, and the folders Check now asked about.
pub struct RemoteSource {
    remotes: Option<Arc<Remotes>>,
    cache: Option<Arc<files_net::NetCache>>,
    settings: Arc<files_settings::Settings>,
    /// (server, path) pairs whose next listing asks the server whatever its age.
    checks: Mutex<std::collections::HashSet<(String, String)>>,
}

impl RemoteSource {
    pub fn new(
        remotes: Option<Arc<Remotes>>,
        cache: Option<Arc<files_net::NetCache>>,
        settings: Arc<files_settings::Settings>,
    ) -> RemoteSource {
        RemoteSource {
            remotes,
            cache,
            settings,
            checks: Mutex::new(std::collections::HashSet::new()),
        }
    }

    /// Check now: the next listing of `path` on `server` asks the server.
    pub fn check_now(&self, server: &str, path: &str) {
        lock(&self.checks).insert((server.to_owned(), path.to_owned()));
    }

    fn take_check(&self, server: &str, path: &str) -> bool {
        lock(&self.checks).remove(&(server.to_owned(), path.to_owned()))
    }
}

/// The `(server key, path)` of a remote address.
pub(crate) fn server_and_path(at: &Address) -> Option<(String, String)> {
    match at {
        Address::Ssh {
            user,
            host,
            port,
            path,
        } => Some((server_key(user, host, port.unwrap_or(22)), path.clone())),
        Address::Dav {
            tls,
            user,
            host,
            port,
            path,
        } => Some((dav_key(*tls, user, host, *port), path.clone())),
        _ => None,
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// An SSH server's folder as a place a pane lists: the cached listing at once, then the
/// server's when connected; with no connection, the words that Files connects only when
/// asked, above the cached rows when there are some. Never connects on its own.
pub struct RemotePlace {
    source: Option<Arc<RemoteSource>>,
}

impl RemotePlace {
    pub fn new(source: Option<Arc<RemoteSource>>) -> RemotePlace {
        RemotePlace { source }
    }
}

impl files_vfs::Place for RemotePlace {
    fn list(&self, at: &Address, cancel: &AtomicBool, on_event: &mut dyn FnMut(ListingEvent)) {
        let Some((key, path)) = server_and_path(at) else {
            on_event(ListingEvent::Failed(IpcError::new(
                ErrorCode::Unsupported,
                "That isn't a remote folder.",
            )));
            return;
        };
        let Some(source) = &self.source else {
            on_event(ListingEvent::Failed(not_connected(at)));
            return;
        };
        let Some(remotes) = &source.remotes else {
            on_event(ListingEvent::Failed(not_connected(at)));
            return;
        };
        let config = source.settings.config();
        // `[net] find` as it is now (B-31): read at each listing, so a change applies next.
        remotes.set_find(config.net.find);
        let rules = files_net::ListingRules {
            use_cache: config.net.cache,
            trust_seconds: config.cache.trust_listing_seconds.min(86_400),
            force_check: source.take_check(&key, &path),
        };
        let mut shown = false;
        remotes.list_cached(
            source.cache.as_deref(),
            &key,
            &path,
            rules,
            now_ms(),
            cancel,
            &mut |event| match event {
                files_net::RemoteEvent::Batch(batch) => {
                    shown = true;
                    on_event(ListingEvent::Batch(batch));
                }
                files_net::RemoteEvent::Replace(entries) => {
                    on_event(ListingEvent::Replace(entries));
                }
                files_net::RemoteEvent::Done => on_event(ListingEvent::Done),
                // Rows already shown stay in view; the words go above them.
                files_net::RemoteEvent::NotConnected if shown => {
                    on_event(ListingEvent::Note(not_connected(at).message));
                    on_event(ListingEvent::Done);
                }
                files_net::RemoteEvent::NotConnected => {
                    on_event(ListingEvent::Failed(not_connected(at)));
                }
                files_net::RemoteEvent::Failed(e) => on_event(ListingEvent::Failed(e)),
            },
        );
    }

    fn caps(&self, at: &Address) -> files_vfs::PlaceCaps {
        let caps = match at {
            Address::Dav { .. } => files_net::DAV_CAPS,
            _ => SFTP_CAPS,
        };
        files_vfs::PlaceCaps {
            writable: caps.writable,
            recycle_bin: caps.recycle_bin,
            watch: caps.watch,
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

/// Connect…: connects to an `ssh://` or WebDAV place, asking the window that asked what
/// the server asks (a new host key, a password), and says where to open the pane.
#[tauri::command]
pub async fn net_connect(
    app: tauri::AppHandle,
    window: tauri::Window,
    request: NetConnectRequest,
) -> Result<NetConnected, IpcError> {
    let window = window.label().to_owned();
    off_the_workers(move || connect_now(&app, &window, &request)).await
}

fn connect_now(
    app: &tauri::AppHandle,
    window: &str,
    request: &NetConnectRequest,
) -> Result<NetConnected, IpcError> {
    let state = tauri::Manager::state::<AppState>(app);
    let address = Address::parse(&request.address)
        .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?;
    let remotes = state.net.running()?;
    let asker = state
        .net
        .questions
        .asker_for(Some(window.to_owned()), tell_window(app, window));
    if matches!(address, Address::Dav { .. }) {
        let secrets: Arc<dyn files_net::SecretStore> =
            Arc::new(files_net::CredentialStore::default());
        let live = remotes.connect_dav(&address, secrets, asker)?;
        return Ok(NetConnected {
            address: dav_after_connect(&address, live.client.user()).display(),
            notes: Vec::new(),
        });
    }
    let (saved, _) = connections_of(&state.settings.config().connections);
    let connection = connection_for(&address, &saved).ok_or_else(|| {
        IpcError::new(
            ErrorCode::Unsupported,
            "Connect opens ssh://, https:// and http:// places; SMB shares open as folders.",
        )
    })?;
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

/// This window's answer to a question waiting on it; false when none waits under that id,
/// or another window asked it.
#[tauri::command(async)]
pub fn net_answer(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: NetAnswerRequest,
) -> Result<bool, IpcError> {
    Ok(state.net.questions.answer_from(
        window.label(),
        u64::from(request.id),
        answer_of(request.answer),
    ))
}

/// The questions waiting for this window (its own and the edit watch's), oldest first,
/// for a window that loads or reloads while they wait.
#[tauri::command(async)]
pub fn net_pending_questions(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<NetQuestionEvent>, IpcError> {
    Ok(state
        .net
        .questions
        .pending_for(window.label())
        .into_iter()
        .map(|(id, question)| NetQuestionEvent {
            id: u32::try_from(id).unwrap_or(u32::MAX),
            question: question_dto(&question),
        })
        .collect())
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
    /// The server's key as Connections lists it, or a remote place's address (Reconnect).
    pub server: String,
}

/// Ends a live connection; its panes show their cached listings.
#[tauri::command]
pub async fn net_disconnect(
    app: tauri::AppHandle,
    request: NetDisconnectRequest,
) -> Result<bool, IpcError> {
    off_the_workers(move || {
        let state = tauri::Manager::state::<AppState>(&app);
        let key = Address::parse(&request.server)
            .ok()
            .and_then(|at| server_and_path(&at))
            .map_or(request.server, |(key, _)| key);
        // Saying goodbye waits on the server.
        Ok(state.net.remotes().is_some_and(|r| r.disconnect(&key)))
    })
    .await
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetForgetKeyRequest {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetPlaceRequest {
    pub address: String,
}

/// What a remote pane's chips show (Part II "Remote folders").
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetPlaceState {
    /// `ssh` or `webdav`; None when the address isn't a remote place.
    pub kind: Option<String>,
    pub connected: bool,
    /// When the cached listing was read, in milliseconds since 1970; None with none.
    #[specta(type = Option<u32>)]
    pub cached_ms: Option<i64>,
}

/// The connection chip's word for a remote place's kind.
fn place_kind(at: &Address) -> Option<&'static str> {
    match at {
        Address::Ssh { .. } => Some("ssh"),
        Address::Dav { .. } => Some("webdav"),
        _ => None,
    }
}

/// The connection chip, the cache-age chip and whether to offer Connect.
#[tauri::command(async)]
pub fn net_place_state(
    state: tauri::State<'_, AppState>,
    request: NetPlaceRequest,
) -> Result<NetPlaceState, IpcError> {
    let address = Address::parse(&request.address)
        .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?;
    let Some((key, path)) = server_and_path(&address) else {
        return Ok(NetPlaceState {
            kind: None,
            connected: false,
            cached_ms: None,
        });
    };
    let source = &state.net.source;
    Ok(NetPlaceState {
        kind: place_kind(&address).map(str::to_owned),
        connected: source
            .remotes
            .as_ref()
            .is_some_and(|r| r.get(&key).is_some() || r.get_dav(&key).is_some()),
        cached_ms: source
            .cache
            .as_ref()
            .filter(|_| state.settings.config().net.cache)
            .and_then(|c| c.listing(&key, &path))
            .map(|l| l.fetched_ms),
    })
}

/// Check now: the pane's next read asks the server, whatever its listing's age.
#[tauri::command(async)]
pub fn net_check_now(
    state: tauri::State<'_, AppState>,
    request: NetPlaceRequest,
) -> Result<(), IpcError> {
    let address = Address::parse(&request.address)
        .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?;
    if let Some((key, path)) = server_and_path(&address) {
        state.net.source.check_now(&key, &path);
    }
    Ok(())
}

/// One cached copy, as the Cache dialog lists it.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CacheRowDto {
    pub server: String,
    pub path: String,
    #[specta(type = u32)]
    pub size: u64,
    #[specta(type = u32)]
    pub last_used_ms: i64,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CleanupReportDto {
    #[specta(type = u32)]
    pub at_ms: i64,
    pub removed: u32,
    #[specta(type = u32)]
    pub bytes: u64,
    /// When the next cleanup runs.
    #[specta(type = u32)]
    pub next_ms: i64,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetCacheDto {
    pub files: Vec<CacheRowDto>,
    /// None until a cleanup has run ("Not run yet.").
    pub last: Option<CleanupReportDto>,
    /// "at most X each": a server's share of the cache, in bytes.
    #[specta(type = u32)]
    pub max_each: u64,
}

const GIB: u64 = 1024 * 1024 * 1024;

/// `[cache]` as cleanup reads it, with DESIGN 8.2's ranges kept.
fn policy_of(config: &files_settings::CacheConfig) -> files_net::CachePolicy {
    files_net::CachePolicy {
        max_age_days: config.max_age_days.min(3650),
        max_size_bytes: u64::from(config.max_size_gib.min(100_000)) * GIB,
        min_free_bytes: u64::from(config.min_free_gib.min(100_000)) * GIB,
    }
}

/// How often cleanup runs: `cache.look_seconds`, 5 to 86,400.
fn look_ms(config: &files_settings::CacheConfig) -> i64 {
    i64::from(config.look_seconds.clamp(5, 86_400)) * 1000
}

impl Net {
    /// Cleans up the cache by `[cache]` now; the report, kept for the Cache dialog.
    pub fn clean_up(&self) -> Option<(i64, files_net::CleanupReport)> {
        let cache = self.source.cache.as_ref()?;
        let config = self.settings.config();
        let free = files_win::free_space(&self.settings.dir().cache()).unwrap_or(u64::MAX);
        let report = cache.cleanup(&policy_of(&config.cache), now_ms(), free);
        let done = (now_ms(), report);
        *lock(&self.last_cleanup) = Some(done);
        Some(done)
    }
}

/// Cache…: the cached copies and the last cleanup.
#[tauri::command(async)]
pub fn net_cache_list(state: tauri::State<'_, AppState>) -> Result<NetCacheDto, IpcError> {
    let config = state.settings.config();
    let files = state
        .net
        .source
        .cache
        .as_ref()
        .map(|c| c.files())
        .unwrap_or_default();
    Ok(NetCacheDto {
        files: files
            .into_iter()
            .map(|f| CacheRowDto {
                server: f.server,
                path: f.path,
                size: f.size,
                last_used_ms: f.last_used_ms,
            })
            .collect(),
        last: (*lock(&state.net.last_cleanup)).map(|(at_ms, r)| CleanupReportDto {
            at_ms,
            removed: r.removed,
            bytes: r.bytes,
            next_ms: at_ms + look_ms(&config.cache),
        }),
        max_each: policy_of(&config.cache).max_size_bytes,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum CacheScope {
    /// Clear file from cache.
    File,
    /// Clear folder from cache; Refresh from server.
    Folder,
    /// Refresh from server with subfolders.
    FolderDeep,
    /// Clear cache: everything.
    All,
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetCacheClearRequest {
    /// The remote file or folder; ignored for All.
    pub address: String,
    pub scope: CacheScope,
}

/// Clear file from cache, Clear folder from cache, Clear cache, and the forgetting half of
/// Refresh from server; how many copies went.
#[tauri::command(async)]
pub fn net_cache_clear(
    state: tauri::State<'_, AppState>,
    request: NetCacheClearRequest,
) -> Result<u32, IpcError> {
    let Some(cache) = state.net.source.cache.as_ref() else {
        return Ok(0);
    };
    if request.scope == CacheScope::All {
        return Ok(cache.clear("", "", true)?.removed);
    }
    let address = Address::parse(&request.address)
        .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?;
    let Some((key, path)) = server_and_path(&address) else {
        return Err(IpcError::new(
            ErrorCode::Unsupported,
            "Only remote places have a cache.",
        ));
    };
    Ok(cache
        .clear(&key, &path, request.scope == CacheScope::FolderDeep)?
        .removed)
}

/// Clean up cache: now, by `[cache]`.
#[tauri::command(async)]
pub fn net_cache_cleanup(state: tauri::State<'_, AppState>) -> Result<NetCacheDto, IpcError> {
    state.net.clean_up();
    net_cache_list(state)
}

/// A remote edit as the window lists it (the Cache dialog's edited copies).
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteEditDto {
    /// The server's key: `user@host:port`, or `https://user@host`.
    pub server: String,
    pub path: String,
    /// The copy on this PC, under `remote-edits\`.
    pub local: String,
    /// `clean`, `edited`, `uploading` or `failed`.
    pub state: String,
    pub tries: u32,
}

fn edit_dto(edit: &files_net::RemoteEdit) -> RemoteEditDto {
    use files_net::EditState;
    let (state, tries) = match edit.state {
        // A copy saved since it was fetched or sent holds a change, whatever the record
        // has caught up with.
        EditState::Clean if files_net::has_unsent_change(edit) => ("edited", 0),
        EditState::Clean => ("clean", 0),
        EditState::Edited => ("edited", 0),
        EditState::Uploading => ("uploading", 0),
        EditState::Failed { tries } => ("failed", tries),
    };
    RemoteEditDto {
        server: edit.server.clone(),
        path: edit.path.clone(),
        local: edit.local.display().to_string(),
        state: state.to_owned(),
        tries,
    }
}

/// The edits whose copies were saved since last fetched or sent (their size and time
/// differ from what the record keeps), each once: a save already tried isn't tried again
/// until it changes. An edit being fetched or sending is left alone.
fn due_copies(
    edits: &[files_net::RemoteEdit],
    tried: &mut HashMap<(String, String), (u64, i64)>,
    fetching: &HashSet<(String, String)>,
    stamp_of: &dyn Fn(&std::path::Path) -> Option<(u64, i64)>,
) -> Vec<files_net::RemoteEdit> {
    let mut due = Vec::new();
    for edit in edits {
        let key = (edit.server.clone(), edit.path.clone());
        if edit.state == files_net::EditState::Uploading || fetching.contains(&key) {
            continue;
        }
        let Some(now) = stamp_of(&edit.local) else {
            continue;
        };
        if now == (edit.local_size, edit.local_mtime) || tried.get(&key) == Some(&now) {
            continue;
        }
        tried.insert(key, now);
        due.push(edit.clone());
    }
    due
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetEditRequest {
    pub server: String,
    pub path: String,
}

/// Edit (Shift+F4): fetches a remote file into its copy under `remote-edits\` and opens
/// the copy in its program; programs and types that run one are refused first. Each save
/// of the copy goes back (the edit watch sends it).
#[tauri::command]
pub async fn net_edit(
    app: tauri::AppHandle,
    request: NetPlaceRequest,
) -> Result<RemoteEditDto, IpcError> {
    off_the_workers(move || edit_now(&tauri::Manager::state::<AppState>(&app), &request)).await
}

fn edit_now(state: &AppState, request: &NetPlaceRequest) -> Result<RemoteEditDto, IpcError> {
    let address = Address::parse(&request.address)
        .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?;
    let (server, path) = server_and_path(&address).ok_or_else(|| {
        IpcError::new(
            ErrorCode::Unsupported,
            "Edit (Shift+F4) here works on files on a server.",
        )
    })?;
    // A file no program is set to open can't open from its copy: said before fetching
    // (a program is refused by start_edit, in its own words).
    let name = address.file_name().unwrap_or_default();
    let assoc = files_net::WindowsAssociations;
    if !files_net::is_program(&name) && !files_net::has_program_to_open(&name, &assoc) {
        return Err(IpcError::new(
            ErrorCode::Unsupported,
            format!(
                "No program on this PC is set to open {name}. Copy it to this PC (Copy to \
                 other pane), then open it with Open with."
            ),
        ));
    }
    let remotes = state.net.running()?;
    let link = remotes
        .link(&server)
        .ok_or_else(|| not_connected(&address))?;
    // Fetched at once, so only up to 64 MB and with room for it; a bigger file is copied
    // with F7, a job with progress and cancel (review F8).
    if edit_fetches(state.net.edits.as_deref(), &server, &path) {
        let (looked, at) = (link.clone(), path.clone());
        let size = remotes
            .block_on(async move { looked.stat_path(&at).await })??
            .size;
        let free = crate::commands::net_ops::free_space_near(&state.net.edits_dir);
        if let Some(refused) = crate::commands::net_ops::edit_refusal(&name, size, free) {
            return Err(refused);
        }
    }
    let store = state.net.edit_store()?;
    let dir = state.net.edits_dir.clone();
    // While the copy is fetched and swapped in, the watch leaves it alone.
    let key = (server.clone(), path.clone());
    lock(&state.net.fetching).insert(key.clone());
    let fetched = remotes
        .block_on(async move { files_net::start_edit(&link, &store, &dir, &server, &path).await });
    lock(&state.net.fetching).remove(&key);
    let edit = fetched??;
    files_win::shell_open(&edit.local)?;
    Ok(edit_dto(&edit))
}

/// Whether Edit fetches `path` from `server` anew, so its size and the room for it are
/// checked first: not when its copy holds changes the server hasn't got, which opens as
/// it is however big the server's file grew (review G26).
fn edit_fetches(store: Option<&files_net::EditStore>, server: &str, path: &str) -> bool {
    !store
        .and_then(|store| store.get(server, path))
        .is_some_and(|open| open.local.exists() && files_net::has_unsent_change(&open))
}

/// The remote edits Files keeps, for the Cache dialog.
#[tauri::command(async)]
pub fn net_edits(state: tauri::State<'_, AppState>) -> Result<Vec<RemoteEditDto>, IpcError> {
    Ok(state
        .net
        .edits
        .as_ref()
        .map(|store| store.all().iter().map(edit_dto).collect())
        .unwrap_or_default())
}

/// Sends an edited copy now, asking `ask` when the server's copy changed meanwhile.
fn upload_now(
    net: &Net,
    server: &str,
    path: &str,
    ask: Arc<dyn files_net::Questions>,
) -> Result<files_net::RemoteEdit, IpcError> {
    let remotes = net.running()?;
    let store = net.edit_store()?;
    let name = path.rsplit('/').next().unwrap_or(path);
    let Some(link) = remotes.link(server) else {
        // Not sent: the record says the copy holds a change, so nothing fetches over it
        // and the Cache dialog offers Upload again.
        store.mark_unsent(server, path)?;
        return Err(IpcError::new(
            ErrorCode::RemoteDown,
            format!(
                "{name} wasn't uploaded: its server isn't connected. Its change is kept on \
                 this PC; connect, then Upload again."
            ),
        ));
    };
    let (server, path) = (server.to_owned(), path.to_owned());
    remotes.block_on(async move {
        files_net::upload_edit(&link, &store, &server, &path, ask.as_ref()).await
    })?
}

/// Upload again: sends an edited copy whose upload failed or waited, asking the window
/// that asked when the server's copy changed meanwhile.
#[tauri::command]
pub async fn net_edit_upload(
    app: tauri::AppHandle,
    window: tauri::Window,
    request: NetEditRequest,
) -> Result<RemoteEditDto, IpcError> {
    let window = window.label().to_owned();
    off_the_workers(move || {
        let state = tauri::Manager::state::<AppState>(&app);
        let asker = state
            .net
            .questions
            .asker_for(Some(window.clone()), tell_window(&app, &window));
        upload_now(&state.net, &request.server, &request.path, asker).map(|e| edit_dto(&e))
    })
    .await
}

/// Delete here: the copy and its record go (the window has said "Its changes are lost"
/// when the copy held changes not sent).
#[tauri::command(async)]
pub fn net_edit_discard(
    state: tauri::State<'_, AppState>,
    request: NetEditRequest,
) -> Result<(), IpcError> {
    let store = state.net.edit_store()?;
    files_net::discard_edit(&store, &request.server, &request.path)?;
    lock(&state.net.tried).remove(&(request.server, request.path));
    Ok(())
}

/// A question from the edit watch, which no command's channel carries.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct NetQuestionEvent {
    pub id: u32,
    pub question: NetQuestionDto,
}

/// A question stopped waiting (answered in some window, its window closed, or its work
/// gave up): every window showing it closes it.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct NetQuestionClosed {
    pub id: u32,
}

/// Words from the edit watch for the window to show ("Uploaded a.conf").
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct NetNote {
    pub text: String,
}

/// Every 2 seconds, sends each edited copy that was saved since it was last fetched or
/// sent; a save is marked as a change before anything is tried, so a send that can't
/// happen leaves it unsent, never clean.
// SIMPLIFICATION: a 2-second look at each copy's time, not a ReadDirectoryChangesW watch;
// the ceiling is a stat per open edit per look (a handful). Upgrade: watch remote-edits\.
pub fn start_edit_watch(app: tauri::AppHandle) {
    use tauri_specta::Event;
    let spawned = std::thread::Builder::new()
        .name("net-edits".into())
        .spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                let state = tauri::Manager::state::<AppState>(&app);
                let Some(store) = state.net.edits.clone() else {
                    continue;
                };
                let fetching = lock(&state.net.fetching).clone();
                let due = due_copies(&store.all(), &mut lock(&state.net.tried), &fetching, &|p| {
                    files_net::copy_stamp(p)
                });
                for edit in due {
                    if let Err(e) = store.mark_unsent(&edit.server, &edit.path) {
                        tracing::warn!(error = %e.message, "a saved copy couldn't be marked");
                    }
                    let handle = app.clone();
                    let tell: files_net::Tell = Arc::new(move |id, question: &Question| {
                        let event = NetQuestionEvent {
                            id: u32::try_from(id).unwrap_or(u32::MAX),
                            question: question_dto(question),
                        };
                        event.emit(&handle).is_ok()
                    });
                    let asker = state.net.questions.asker(tell);
                    let name = edit.path.rsplit('/').next().unwrap_or(&edit.path);
                    let text = match upload_now(&state.net, &edit.server, &edit.path, asker) {
                        Ok(done) if done.state == files_net::EditState::Clean => {
                            format!("Uploaded {name}")
                        }
                        Ok(_) => format!("{name} wasn't uploaded; its change is kept on this PC."),
                        Err(e) => e.message,
                    };
                    if let Err(e) = (NetNote { text }).emit(&app) {
                        tracing::warn!(error = %e, "an edit's note didn't reach the window");
                    }
                }
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "the remote edit watch couldn't start");
    }
}

/// Cleans the cache up every `cache.look_seconds` while Files runs.
pub fn start_cleanups(app: tauri::AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("net-cache".into())
        .spawn(move || {
            loop {
                let wait = {
                    let state = tauri::Manager::state::<AppState>(&app);
                    state.net.clean_up();
                    look_ms(&state.settings.config().cache)
                };
                std::thread::sleep(std::time::Duration::from_millis(
                    u64::try_from(wait).unwrap_or(300_000),
                ));
            }
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "the cache's cleanups couldn't start");
    }
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SmbServerRequest {
    /// A server name, or `\\server`.
    pub server: String,
}

/// A server's disk shares; one that wants a sign-in answers needs_answer with Part II's
/// words, and the window opens smb.signin.
#[tauri::command]
pub async fn smb_shares(
    app: tauri::AppHandle,
    request: SmbServerRequest,
) -> Result<Vec<String>, IpcError> {
    off_the_workers(move || {
        let state = tauri::Manager::state::<AppState>(&app);
        let server = request.server.trim().trim_start_matches(['\\', '/']);
        let server = server.split(['\\', '/']).next().unwrap_or(server);
        files_net::list_shares(&state.net.wnet, server)
    })
    .await
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SmbSignInRequest {
    /// `\\server\share`, or `\\server` to sign in to the server itself.
    pub place: String,
    pub user: String,
    pub password: String,
    /// Keep the password in Credential Manager for the next sign-in.
    pub save: bool,
}

/// smb.signin: "<place> wants a sign-in".
#[tauri::command]
pub async fn smb_sign_in(app: tauri::AppHandle, request: SmbSignInRequest) -> Result<(), IpcError> {
    off_the_workers(move || sign_in_now(&tauri::Manager::state::<AppState>(&app), &request)).await
}

fn sign_in_now(state: &AppState, request: &SmbSignInRequest) -> Result<(), IpcError> {
    let place = request.place.trim().to_owned();
    // A server alone is signed in to through its IPC$ share, as Windows does.
    let unc = match files_net::server_and_share(&place) {
        Some(_) => place.clone(),
        None => format!(r"\\{}\IPC$", place.trim_start_matches('\\')),
    };
    let server = files_net::server_and_share(&unc)
        .map(|(s, _)| s)
        .unwrap_or_default();
    // Left empty, the password kept for this user on this server signs in; with none kept,
    // the empty password is sent as typed (a guest sign-in).
    let password = smb_password(&request.password, &request.user, &server, &kept_secret)
        .unwrap_or_else(|| files_net::Secret::new(""));
    files_net::sign_in(&state.net.wnet, &unc, &request.user, &password)?;
    if request.save && !request.password.is_empty() {
        let target = files_net::credential_target(ConnKind::Smb, request.user.trim(), &server);
        files_net::save_secret(&target, &password)?;
    }
    Ok(())
}

/// The password a share is signed in or mapped with: the one typed, else the one kept for
/// `user` on `server` (smb.map's "the kept one, if any"); None with neither, or no user
/// (Windows' own sign-in then).
fn smb_password(
    typed: &str,
    user: &str,
    server: &str,
    kept: &dyn Fn(&str) -> Option<files_net::Secret>,
) -> Option<files_net::Secret> {
    if !typed.is_empty() {
        return Some(files_net::Secret::new(typed));
    }
    let user = user.trim();
    if user.is_empty() {
        return None;
    }
    kept(&files_net::credential_target(ConnKind::Smb, user, server))
}

/// Credential Manager's password under `target`, when one is kept and readable.
fn kept_secret(target: &str) -> Option<files_net::Secret> {
    files_net::load_secret(target).ok().flatten()
}

/// The letters a drive could be mapped to now, `Z:` first.
#[tauri::command(async)]
pub fn smb_free_letters(state: tauri::State<'_, AppState>) -> Result<Vec<String>, IpcError> {
    use files_net::Wnet;
    Ok(files_net::free_letters(state.net.wnet.used_letters())
        .into_iter()
        .map(|l| format!("{l}:"))
        .collect())
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SmbMapRequest {
    /// `\\server\share`, or a WebDAV place's `https://` address (mapped through Windows'
    /// WebClient redirector).
    pub unc: String,
    /// `M` or `M:`.
    pub letter: String,
    /// Empty: Windows' saved sign-in, or the one you're signed in with.
    pub user: String,
    pub password: String,
}

/// smb.map: maps a share to a free letter.
#[tauri::command]
pub async fn smb_map(app: tauri::AppHandle, request: SmbMapRequest) -> Result<(), IpcError> {
    off_the_workers(move || map_now(&tauri::Manager::state::<AppState>(&app), &request)).await
}

fn map_now(state: &AppState, request: &SmbMapRequest) -> Result<(), IpcError> {
    let letter = request
        .letter
        .trim()
        .chars()
        .next()
        .ok_or_else(|| IpcError::new(ErrorCode::Invalid, "Pick a drive letter."))?;
    let user = (!request.user.trim().is_empty()).then(|| request.user.trim().to_owned());
    let unc = dav_unc(request.unc.trim()).unwrap_or_else(|| request.unc.trim().to_owned());
    // "the kept one, if any": left empty with a user named, the kept password is used.
    let server = files_net::server_and_share(&unc)
        .map(|(s, _)| s)
        .unwrap_or_default();
    let password = smb_password(
        &request.password,
        user.as_deref().unwrap_or_default(),
        &server,
        &kept_secret,
    );
    files_net::map_drive(
        &state.net.wnet,
        &state.net.drives,
        &unc,
        letter,
        user.as_deref(),
        password.as_ref(),
    )
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SmbDisconnectRequest {
    pub letter: String,
    /// "Disconnect anyway": with files open.
    pub force: bool,
}

/// Disconnect drive: only a drive Files mapped; with open files it answers needs_answer
/// and the window asks smb.ask's "Disconnect M: anyway?".
#[tauri::command]
pub async fn smb_disconnect(
    app: tauri::AppHandle,
    request: SmbDisconnectRequest,
) -> Result<(), IpcError> {
    off_the_workers(move || {
        let state = tauri::Manager::state::<AppState>(&app);
        let letter = request
            .letter
            .trim()
            .chars()
            .next()
            .ok_or_else(|| IpcError::new(ErrorCode::Invalid, "Which drive?"))?;
        files_net::disconnect_drive(&state.net.wnet, &state.net.drives, letter, request.force)
    })
    .await
}

/// Whether Files mapped `letter` (the Disconnect drive item shows for those only).
#[tauri::command(async)]
pub fn smb_mapped(state: tauri::State<'_, AppState>) -> Result<Vec<String>, IpcError> {
    Ok(('D'..='Z')
        .filter(|&l| state.net.drives.is_files(l))
        .map(|l| format!("{l}:"))
        .collect())
}

/// Forgets the key pinned for a server, the deliberate step after a changed key: the next
/// connection asks about the key as a new one.
#[tauri::command(async)]
pub fn net_forget_key(
    state: tauri::State<'_, AppState>,
    request: NetForgetKeyRequest,
) -> Result<bool, IpcError> {
    let (forgot, (name, value)) = {
        let mut keys = lock(&state.net.host_keys);
        let forgot = keys.forget(&request.host, request.port);
        (forgot, keys.entry(&request.host, request.port))
    };
    // Only this server's entry is written, onto state.toml as it is now.
    files_settings::update_ssh_key(state.settings.dir(), &name, value.as_deref())
        .map_err(to_ipc_error)?;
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
    fn edit_checks_size_and_room_only_when_it_fetches() {
        // Review G26: a copy with changes the server hasn't got opens as it is, so its
        // server file growing past 64 MB never keeps it from opening.
        let d = tempfile::tempdir().unwrap();
        let store = files_net::EditStore::open_in_memory().unwrap();
        let local = d.path().join("big.log");
        std::fs::write(&local, "mine").unwrap();
        let mut edit = files_net::RemoteEdit {
            server: "me@box.lan:22".to_owned(),
            path: "/srv/big.log".to_owned(),
            local: local.clone(),
            base_size: 4,
            base_mtime: 0,
            local_size: 4,
            local_mtime: 0,
            state: files_net::EditState::Edited,
        };
        store.put(&edit).unwrap();
        assert!(!edit_fetches(Some(&store), "me@box.lan:22", "/srv/big.log"));
        // Clean and unchanged since it was fetched: fetched again, so checked.
        let (size, mtime) = files_net::copy_stamp(&local).unwrap();
        edit.state = files_net::EditState::Clean;
        edit.local_size = size;
        edit.local_mtime = mtime;
        store.put(&edit).unwrap();
        assert!(edit_fetches(Some(&store), "me@box.lan:22", "/srv/big.log"));
        assert!(edit_fetches(
            Some(&store),
            "me@box.lan:22",
            "/srv/other.txt"
        ));
        assert!(edit_fetches(None, "me@box.lan:22", "/srv/big.log"));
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
        assert_eq!(
            agent_from(None).as_deref(),
            Some(r"\\.\pipe\openssh-ssh-agent")
        );
        assert_eq!(agent_from(Some("off".to_owned())), None);
        assert_eq!(agent_from(Some(String::new())), None);
        assert_eq!(
            agent_from(Some(r"\\.\pipe\other-agent".to_owned())).as_deref(),
            Some(r"\\.\pipe\other-agent")
        );
    }

    /// A source over a fresh data folder: its own cache, nothing connected.
    fn source(dir: &std::path::Path, remotes: Option<Arc<Remotes>>) -> Arc<RemoteSource> {
        let settings = Arc::new(files_settings::Settings::load(files_settings::DataDir::at(
            dir,
        )));
        let cache = files_net::NetCache::open(&dir.join("cache"))
            .ok()
            .map(Arc::new);
        Arc::new(RemoteSource::new(remotes, cache, settings))
    }

    /// Each event as words: "batch N", "note …", "done", "failed …".
    fn listed(place: &RemotePlace, at: &Address) -> Vec<String> {
        use files_vfs::Place;
        let mut out = Vec::new();
        place.list(at, &AtomicBool::new(false), &mut |e| {
            out.push(match e {
                ListingEvent::Batch(b) => format!("batch {}", b.len()),
                ListingEvent::Note(n) => format!("note {n}"),
                ListingEvent::Done => "done".to_owned(),
                ListingEvent::Failed(e) => format!("failed {}", e.message),
                _ => "other".to_owned(),
            });
        });
        out
    }

    #[test]
    fn a_remote_pane_with_no_connection_never_connects_on_its_own() {
        use files_vfs::Place;
        let at = ssh("me", "box.lan", None, "/srv");
        let d = tempfile::tempdir().unwrap();
        for remotes in [None, Some(Arc::new(Remotes::new().unwrap()))] {
            let place = RemotePlace::new(Some(source(d.path(), remotes)));
            assert_eq!(
                listed(&place, &at),
                ["failed ssh://me@box.lan is not connected. Files connects only when you ask."]
            );
        }
        // No recycle bin there, so deletes always ask.
        let caps = RemotePlace::new(None).caps(&at);
        assert!(caps.writable && !caps.recycle_bin && !caps.watch);
    }

    #[test]
    fn a_cold_remote_pane_shows_its_cached_rows_and_says_it_isnt_connected() {
        let at = ssh("me", "box.lan", None, "/srv");
        let d = tempfile::tempdir().unwrap();
        let source = source(d.path(), Some(Arc::new(Remotes::new().unwrap())));
        let row = files_win::RawEntry {
            name: "kept.txt".encode_utf16().collect(),
            attributes: 0,
            size: 5,
            created: 0,
            modified: 0,
            accessed: 0,
            file_id: 0,
            reparse_tag: 0,
        };
        source
            .cache
            .as_ref()
            .unwrap()
            .store_listing("me@box.lan:22", "/srv", &[row], 1)
            .unwrap();
        // The rows stay in view, with the words above them rather than in their place.
        assert_eq!(
            listed(&RemotePlace::new(Some(source.clone())), &at),
            [
                "batch 1",
                "note ssh://me@box.lan is not connected. Files connects only when you ask.",
                "done"
            ]
        );
        // net.cache off: nothing cached is shown.
        source
            .settings
            .set_config("net.cache", toml_edit::value(false))
            .unwrap();
        assert_eq!(
            listed(&RemotePlace::new(Some(source)), &at),
            ["failed ssh://me@box.lan is not connected. Files connects only when you ask."]
        );
    }

    #[test]
    fn a_webdav_pane_is_cold_until_asked_and_has_no_recycle_bin() {
        use files_vfs::Place;
        let at = Address::parse("https://me@dav.example.com:8443/files/docs").unwrap();
        let d = tempfile::tempdir().unwrap();
        let place = RemotePlace::new(Some(source(
            d.path(),
            Some(Arc::new(Remotes::new().unwrap())),
        )));
        assert_eq!(
            listed(&place, &at),
            [
                "failed https://me@dav.example.com:8443 is not connected. Files connects \
                 only when you ask."
            ]
        );
        assert_eq!(
            server_and_path(&at),
            Some((
                "https://me@dav.example.com:8443".to_owned(),
                "/files/docs".to_owned()
            ))
        );
        let caps = place.caps(&at);
        assert!(caps.writable && !caps.recycle_bin && !caps.watch);
        // The connection chip names the kind.
        assert_eq!(place_kind(&at), Some("webdav"));
        assert_eq!(place_kind(&ssh("me", "h", None, "/")), Some("ssh"));
        assert_eq!(place_kind(&Address::Pc), None);
        // After connecting, the pane names the user who signed in.
        assert_eq!(
            dav_after_connect(&Address::parse("https://dav.example.com/x").unwrap(), "me"),
            Address::parse("https://me@dav.example.com/x").unwrap()
        );
    }

    #[test]
    fn a_saved_copy_is_sent_once_and_never_while_it_is_fetched_or_sending() {
        let edit = |path: &str, state: files_net::EditState| files_net::RemoteEdit {
            server: "me@box.lan:22".to_owned(),
            path: path.to_owned(),
            local: PathBuf::from(format!(r"C:\edits{}", path.replace('/', r"\"))),
            base_size: 1,
            base_mtime: 1,
            // What was last fetched or sent.
            local_size: 10,
            local_mtime: 100,
            state,
        };
        let edits = [
            edit("/a.txt", files_net::EditState::Clean),
            edit("/b.txt", files_net::EditState::Uploading),
            edit("/c.txt", files_net::EditState::Clean),
        ];
        let fetching =
            std::collections::HashSet::from([("me@box.lan:22".to_owned(), "/c.txt".to_owned())]);
        let mut tried = HashMap::new();
        // As fetched or sent: nothing to do.
        assert!(due_copies(&edits, &mut tried, &fetching, &|_| Some((10, 100))).is_empty());
        // Saved (a later, different time): sent once; not one already sending, nor one
        // being fetched (its copy is being swapped in).
        let saved = due_copies(&edits, &mut tried, &fetching, &|_| Some((12, 150)));
        assert_eq!(
            saved.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(),
            ["/a.txt"]
        );
        // The same save isn't sent again after a failure; a newer one is.
        assert!(due_copies(&edits, &mut tried, &fetching, &|_| Some((12, 150))).is_empty());
        assert_eq!(
            due_copies(&edits, &mut tried, &fetching, &|_| Some((13, 160))).len(),
            1
        );
        // A copy that's gone is skipped.
        assert!(due_copies(&edits, &mut tried, &fetching, &|_| None).is_empty());
    }

    #[test]
    fn long_remote_work_never_holds_the_thread_that_awaits_it() {
        use std::sync::mpsc::{Receiver, Sender, channel};
        use std::task::Poll;
        // Each waits for the other: run on the thread polling them, the first would hold
        // it and the second never start (as commands holding Tauri's workers do).
        let waits_for = |tell: Sender<()>, heard: Receiver<()>, other: &'static str| {
            move || {
                tell.send(()).ok();
                heard
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .map_err(|_| IpcError::new(ErrorCode::Internal, format!("{other} never ran")))
            }
        };
        let (to_b, from_a) = channel();
        let (to_a, from_b) = channel();
        let (a, b) = tauri::async_runtime::block_on(async move {
            let mut a = std::pin::pin!(off_the_workers(waits_for(to_b, from_b, "b")));
            let mut b = std::pin::pin!(off_the_workers(waits_for(to_a, from_a, "a")));
            let (mut done_a, mut done_b) = (None, None);
            std::future::poll_fn(|cx| {
                if done_a.is_none()
                    && let Poll::Ready(r) = a.as_mut().poll(cx)
                {
                    done_a = Some(r);
                }
                if done_b.is_none()
                    && let Poll::Ready(r) = b.as_mut().poll(cx)
                {
                    done_b = Some(r);
                }
                if done_a.is_some() && done_b.is_some() {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
            (done_a, done_b)
        });
        assert!(matches!(a, Some(Ok(()))), "{a:?}");
        assert!(matches!(b, Some(Ok(()))), "{b:?}");
    }

    #[test]
    fn a_share_uses_the_password_typed_else_the_one_kept_for_its_user() {
        let asked = Mutex::new(Vec::new());
        let kept = |target: &str| {
            lock(&asked).push(target.to_owned());
            Some(files_net::Secret::new("kept-pw"))
        };
        // Typed wins, and nothing is looked up.
        assert_eq!(
            smb_password("typed", "me", "nas", &kept).map(|s| s.expose().to_owned()),
            Some("typed".to_owned())
        );
        assert!(lock(&asked).is_empty());
        // Left empty: the one Credential Manager keeps for me on nas.
        assert_eq!(
            smb_password("", "me", "NAS", &kept).map(|s| s.expose().to_owned()),
            Some("kept-pw".to_owned())
        );
        assert_eq!(
            lock(&asked).as_slice(),
            ["io.github.thejaydenproject.files:smb:me@nas"]
        );
        // No user: Windows' own sign-in, nothing looked up.
        assert!(smb_password("", " ", "nas", &kept).is_none());
    }

    #[test]
    fn refused_connection_entries_are_reported_with_the_settings_notes() {
        let mut work = entry("w", "ssh", "Work", "work.lan");
        work.options
            .insert("password".to_owned(), "hunter2".to_owned());
        let notes = connection_notes(&[work], r"C:\data\config.toml");
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0].file, r"C:\data\config.toml");
        assert!(
            notes[0]
                .message
                .contains("no secret is written to the config"),
            "{}",
            notes[0].message
        );
        // The secret itself is never in the note.
        assert!(!notes[0].message.contains("hunter2"));
    }

    #[test]
    fn the_cache_dialog_shows_a_changed_copy_as_edited() {
        let d = tempfile::tempdir().unwrap();
        let local = d.path().join("a.txt");
        std::fs::write(&local, "saved").unwrap();
        let (size, mtime) = files_net::copy_stamp(&local).unwrap();
        let edit = |local_size| files_net::RemoteEdit {
            server: "me@h:22".to_owned(),
            path: "/a.txt".to_owned(),
            local: local.clone(),
            base_size: 1,
            base_mtime: 1,
            local_size,
            local_mtime: mtime,
            state: files_net::EditState::Clean,
        };
        assert_eq!(edit_dto(&edit(size)).state, "clean");
        // The copy differs from what was fetched or sent: Upload again shows, and Delete
        // here asks first.
        assert_eq!(edit_dto(&edit(size + 1)).state, "edited");
    }

    #[test]
    fn a_webdav_place_maps_through_the_webclient_redirector() {
        assert_eq!(
            dav_unc("https://dav.example.com:8443/files/My Docs").as_deref(),
            Some(r"\\dav.example.com@SSL@8443\files\My Docs")
        );
        assert_eq!(
            dav_unc("https://me@dav.example.com/").as_deref(),
            Some(r"\\dav.example.com@SSL\DavWWWRoot")
        );
        assert_eq!(
            dav_unc("http://nas:8080/share").as_deref(),
            Some(r"\\nas@8080\share")
        );
        assert_eq!(dav_unc(r"\\nas\share"), None);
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
