//! The remote edit round trip (DESIGN 9.4): a remote file you edit is copied into
//! `remote-edits\<server>\…`, never the cache, because until it is uploaded the copy holds
//! the only version of your change (DESIGN 8.1). Its record (the server's size and time
//! when it was fetched, its state, failed tries) lives in journal.db's `edits` (8.5). Each
//! save goes back only if the server's copy is still the one fetched; otherwise you choose.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use files_core::{ErrorCode, IpcError};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{Answer, ClashChoice, Question, Questions, RemoteStat};

/// Where an edited copy stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditState {
    /// The copy matches the server's.
    Clean,
    /// Changed here, not sent.
    Edited,
    Uploading,
    Failed {
        tries: u32,
    },
}

/// One remote file being edited through a copy on this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteEdit {
    /// The server's key (`user@host:port`, `https://user@host`).
    pub server: String,
    pub path: String,
    /// The copy, under `remote-edits\`.
    pub local: PathBuf,
    /// The server's copy when it was fetched or last sent: what a save compares against.
    pub base_size: u64,
    pub base_mtime: i64,
    /// The copy's own size and time (ms since 1970) when it was last fetched or sent: a
    /// copy that differs from them holds a change the server hasn't got.
    pub local_size: u64,
    pub local_mtime: i64,
    pub state: EditState,
}

/// A local file's size and modified time (ms since 1970); None when it can't be read.
pub fn copy_stamp(path: &Path) -> Option<(u64, i64)> {
    let meta = std::fs::metadata(path).ok()?;
    let time = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some((
        meta.len(),
        i64::try_from(time.as_millis()).unwrap_or(i64::MAX),
    ))
}

/// Whether the copy holds a change the server hasn't got: its record says so, or the copy
/// differs from what was last fetched or sent.
pub fn has_unsent_change(edit: &RemoteEdit) -> bool {
    edit.state != EditState::Clean || copy_changed(edit)
}

/// Whether the copy exists and differs from what was last fetched or sent.
fn copy_changed(edit: &RemoteEdit) -> bool {
    copy_stamp(&edit.local).is_some_and(|stamp| stamp != (edit.local_size, edit.local_mtime))
}

/// What the round trip needs of a server: SFTP and WebDAV both do it.
pub trait RemoteFiles: Sync {
    /// The server as messages name it.
    fn host(&self) -> &str;
    fn stat(&self, path: &str) -> impl Future<Output = Result<RemoteStat, IpcError>> + Send;
    fn download_to(
        &self,
        path: &str,
        local: &Path,
    ) -> impl Future<Output = Result<u64, IpcError>> + Send;
    /// Sends `local` to `path` by the place's atomic upload (a partial file, then a rename).
    fn upload_from(
        &self,
        local: &Path,
        path: &str,
    ) -> impl Future<Output = Result<(), IpcError>> + Send;
}

impl RemoteFiles for crate::SftpClient {
    fn host(&self) -> &str {
        crate::SftpClient::host(self)
    }

    async fn stat(&self, path: &str) -> Result<RemoteStat, IpcError> {
        crate::SftpClient::stat(self, path).await
    }

    async fn download_to(&self, path: &str, local: &Path) -> Result<u64, IpcError> {
        self.download(path, local, 0, &mut |_| {}).await
    }

    async fn upload_from(&self, local: &Path, path: &str) -> Result<(), IpcError> {
        // From the start: a partial file left by another version of the copy can't be
        // resumed.
        self.upload(local, path, 0, &mut |_| {}).await
    }
}

impl RemoteFiles for crate::DavClient {
    fn host(&self) -> &str {
        crate::DavClient::host(self)
    }

    async fn stat(&self, path: &str) -> Result<RemoteStat, IpcError> {
        crate::DavClient::stat(self, path).await
    }

    async fn download_to(&self, path: &str, local: &Path) -> Result<u64, IpcError> {
        self.download(path, local, 0, &mut |_| {}).await
    }

    async fn upload_from(&self, local: &Path, path: &str) -> Result<(), IpcError> {
        self.upload(local, path, &mut |_| {}).await
    }
}

impl RemoteFiles for crate::RemoteLink {
    fn host(&self) -> &str {
        match self {
            crate::RemoteLink::Sftp(live) => live.session.host(),
            crate::RemoteLink::Dav(live) => live.client.host(),
        }
    }

    async fn stat(&self, path: &str) -> Result<RemoteStat, IpcError> {
        match self {
            crate::RemoteLink::Sftp(live) => RemoteFiles::stat(&*live.sftp(), path).await,
            crate::RemoteLink::Dav(live) => RemoteFiles::stat(&live.client, path).await,
        }
    }

    async fn download_to(&self, path: &str, local: &Path) -> Result<u64, IpcError> {
        match self {
            crate::RemoteLink::Sftp(live) => live.sftp().download_to(path, local).await,
            crate::RemoteLink::Dav(live) => live.client.download_to(path, local).await,
        }
    }

    async fn upload_from(&self, local: &Path, path: &str) -> Result<(), IpcError> {
        match self {
            crate::RemoteLink::Sftp(live) => live.sftp().upload_from(local, path).await,
            crate::RemoteLink::Dav(live) => live.client.upload_from(local, path).await,
        }
    }
}

/// journal.db's `edits` table.
pub struct EditStore {
    db: Mutex<Connection>,
}

fn store_error(e: rusqlite::Error) -> IpcError {
    IpcError::new(
        ErrorCode::Internal,
        "Files couldn't keep the record of a remote edit.",
    )
    .with_detail(e.to_string())
}

fn state_text(state: EditState) -> (&'static str, u32) {
    match state {
        EditState::Clean => ("clean", 0),
        EditState::Edited => ("edited", 0),
        EditState::Uploading => ("uploading", 0),
        EditState::Failed { tries } => ("failed", tries),
    }
}

fn edit_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<RemoteEdit> {
    let state: String = row.get(5)?;
    let tries: u32 = row.get(6)?;
    Ok(RemoteEdit {
        server: row.get(0)?,
        path: row.get(1)?,
        local: PathBuf::from(row.get::<_, String>(2)?),
        base_size: row.get::<_, i64>(3)?.try_into().unwrap_or(0),
        base_mtime: row.get(4)?,
        // -1 (a row from before these were kept) never matches a real copy: it reads as
        // changed, so it's sent rather than fetched over.
        local_size: row.get::<_, i64>(7)?.try_into().unwrap_or(u64::MAX),
        local_mtime: row.get(8)?,
        state: match state.as_str() {
            "clean" => EditState::Clean,
            "uploading" => EditState::Uploading,
            "failed" => EditState::Failed { tries },
            _ => EditState::Edited,
        },
    })
}

const COLUMNS: &str =
    "server, path, local_path, base_size, base_mtime, state, tries, local_size, local_mtime";

impl EditStore {
    /// The `edits` table of `journal` (journal.db), made if it isn't there.
    pub fn open(journal: &Path) -> Result<EditStore, IpcError> {
        EditStore::with(Connection::open(journal).map_err(store_error)?)
    }

    pub fn open_in_memory() -> Result<EditStore, IpcError> {
        EditStore::with(Connection::open_in_memory().map_err(store_error)?)
    }

    fn with(db: Connection) -> Result<EditStore, IpcError> {
        // journal.db is shared with the jobs' journal: wait for its writes, briefly.
        db.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(store_error)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS edits (
                server TEXT NOT NULL,
                path TEXT NOT NULL,
                local_path TEXT NOT NULL,
                base_size INTEGER NOT NULL,
                base_mtime INTEGER NOT NULL,
                state TEXT NOT NULL,
                tries INTEGER NOT NULL DEFAULT 0,
                local_size INTEGER NOT NULL DEFAULT -1,
                local_mtime INTEGER NOT NULL DEFAULT -1,
                PRIMARY KEY (server, path)
            )",
        )
        .map_err(store_error)?;
        // A table made before the copy's own size and time were kept gains them.
        for column in ["local_size", "local_mtime"] {
            let has = db
                .prepare("SELECT name FROM pragma_table_info('edits')")
                .and_then(|mut q| {
                    q.query_map([], |r| r.get::<_, String>(0))
                        .map(|names| names.flatten().any(|n| n == column))
                })
                .map_err(store_error)?;
            if !has {
                db.execute_batch(&format!(
                    "ALTER TABLE edits ADD COLUMN {column} INTEGER NOT NULL DEFAULT -1"
                ))
                .map_err(store_error)?;
            }
        }
        Ok(EditStore { db: Mutex::new(db) })
    }

    /// At start: an upload cut short by a crash or exit, or a copy changed while Files
    /// wasn't watching it, is marked edited, so it's sent rather than fetched over. How
    /// many rows changed.
    pub fn recover(&self) -> usize {
        let mut changed = 0;
        for mut edit in self.all() {
            if edit.state == EditState::Uploading
                || (edit.state == EditState::Clean && copy_changed(&edit))
            {
                edit.state = EditState::Edited;
                if self.put(&edit).is_ok() {
                    changed += 1;
                }
            }
        }
        changed
    }

    /// A save that couldn't be sent (no connection, a question not answered): the row
    /// says the copy holds a change; a failed one keeps its try count.
    pub fn mark_unsent(&self, server: &str, path: &str) -> Result<(), IpcError> {
        if let Some(mut edit) = self.get(server, path)
            && !matches!(edit.state, EditState::Failed { .. } | EditState::Edited)
        {
            edit.state = EditState::Edited;
            self.put(&edit)?;
        }
        Ok(())
    }

    /// Another edit whose copy is `local` (compared ignoring case, as NTFS does).
    fn owner_of(&self, local: &Path, except: (&str, &str)) -> Option<RemoteEdit> {
        let wanted = local.to_string_lossy().to_lowercase();
        self.all().into_iter().find(|e| {
            (e.server.as_str(), e.path.as_str()) != except
                && e.local.to_string_lossy().to_lowercase() == wanted
        })
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn put(&self, edit: &RemoteEdit) -> Result<(), IpcError> {
        let (state, tries) = state_text(edit.state);
        self.db()
            .execute(
                &format!(
                    "INSERT OR REPLACE INTO edits ({COLUMNS}) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"
                ),
                params![
                    edit.server,
                    edit.path,
                    edit.local.to_string_lossy(),
                    i64::try_from(edit.base_size).unwrap_or(i64::MAX),
                    edit.base_mtime,
                    state,
                    tries,
                    i64::try_from(edit.local_size).unwrap_or(-1),
                    edit.local_mtime
                ],
            )
            .map(|_| ())
            .map_err(store_error)
    }

    pub fn get(&self, server: &str, path: &str) -> Option<RemoteEdit> {
        self.db()
            .query_row(
                &format!("SELECT {COLUMNS} FROM edits WHERE server = ?1 AND path = ?2"),
                params![server, path],
                edit_of,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn all(&self) -> Vec<RemoteEdit> {
        let db = self.db();
        let Ok(mut query) = db.prepare(&format!(
            "SELECT {COLUMNS} FROM edits ORDER BY server, path"
        )) else {
            return Vec::new();
        };
        query
            .query_map([], edit_of)
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    pub fn remove(&self, server: &str, path: &str) -> Result<(), IpcError> {
        self.db()
            .execute(
                "DELETE FROM edits WHERE server = ?1 AND path = ?2",
                params![server, path],
            )
            .map(|_| ())
            .map_err(store_error)
    }
}

/// Extensions that are programs whatever Windows says.
const PROGRAMS: &[&str] = &[
    "exe", "com", "bat", "cmd", "ps1", "lnk", "msi", "scr", "pif",
];

/// Programs that run the file they're given as code: an "open" command naming one of
/// these runs the remote file on this PC.
const INTERPRETERS: &[&str] = &[
    "python.exe",
    "pythonw.exe",
    "py.exe",
    "pyw.exe",
    "bash.exe",
    "sh.exe",
    "git-bash.exe",
    "wsl.exe",
    "wscript.exe",
    "cscript.exe",
    "mshta.exe",
    "powershell.exe",
    "pwsh.exe",
    "cmd.exe",
    "java.exe",
    "javaw.exe",
    "perl.exe",
    "ruby.exe",
    "rubyw.exe",
    "node.exe",
    "php.exe",
    "php-win.exe",
    "tclsh.exe",
    "wish.exe",
    "lua.exe",
    "autohotkey.exe",
    "autohotkey32.exe",
    "autohotkey64.exe",
    "autohotkeyu32.exe",
    "autohotkeyu64.exe",
    "rundll32.exe",
    "regsvr32.exe",
    "msiexec.exe",
    "regedit.exe",
    "reg.exe",
    "hh.exe",
    "mmc.exe",
    "control.exe",
    "installutil.exe",
];

/// What Windows knows of a file type: whether it's on its unsafe list, and the command
/// that would "open" it. Tests answer for themselves; no file class is registered.
pub trait Associations {
    fn dangerous(&self, ext: &str) -> bool;
    fn open_command(&self, ext: &str) -> Option<String>;
}

/// This PC's own associations.
pub struct WindowsAssociations;

impl Associations for WindowsAssociations {
    fn dangerous(&self, ext: &str) -> bool {
        files_win::assoc_is_dangerous(ext)
    }

    fn open_command(&self, ext: &str) -> Option<String> {
        files_win::assoc_open_command(ext)
    }
}

/// Whether a program is set to open `name` at all; an extension-less or unassociated
/// file can't open from its copy (Copy to other pane, then Open with, can).
pub fn has_program_to_open(name: &str, assoc: &dyn Associations) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| assoc.open_command(ext).is_some())
}

/// Whether opening `name` would run a program, by this PC's associations.
pub fn is_program(name: &str) -> bool {
    is_program_with(name, &WindowsAssociations)
}

/// Whether opening `name` would run a program: a program itself, a type Windows lists as
/// unsafe, a type that runs itself ("%1" as the command), or a type an interpreter opens
/// (a .sh opened by Git Bash, a .py by the Python launcher).
pub fn is_program_with(name: &str, assoc: &dyn Associations) -> bool {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    if PROGRAMS.contains(&ext.to_ascii_lowercase().as_str()) || assoc.dangerous(ext) {
        return true;
    }
    let Some(command) = assoc.open_command(ext) else {
        return false;
    };
    let command = command.trim();
    // The program the command runs: its first word, quoted or not.
    let program = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(rest),
        None => command.split_whitespace().next().unwrap_or(command),
    };
    if program.eq_ignore_ascii_case("%1") || program.eq_ignore_ascii_case("%L") {
        return true;
    }
    let file = program.rsplit(['\\', '/']).next().unwrap_or(program);
    INTERPRETERS
        .iter()
        .any(|known| file.eq_ignore_ascii_case(known))
}

/// Part II's refusal for a remote file that would run a program when opened.
fn refuse_program(name: &str, host: &str) -> Result<(), IpcError> {
    if !is_program(name) {
        return Ok(());
    }
    Err(IpcError::new(
        ErrorCode::Unsupported,
        format!(
            "{name} would run a program when opened, and it is on {host}; Files doesn't \
             open it from there. Open it in the editor, or copy it here first."
        ),
    ))
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `remote-edits\<server>\<path…>`, each part made safe for Windows.
pub fn edit_copy_path(edits_dir: &Path, server: &str, path: &str) -> PathBuf {
    let mut out = edits_dir.join(crate::cache::safe_part(server));
    for part in path
        .split('/')
        .filter(|p| !p.is_empty() && *p != "." && *p != "..")
    {
        out.push(crate::cache::safe_part(part));
    }
    out
}

/// `a.conf` with ` (<tag>)` before its extension: `a (theirs).conf`.
fn tagged(name: &str, tag: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem} ({tag}).{ext}"),
        _ => format!("{name} ({tag})"),
    }
}

/// The first `a (2).conf`, `a (3).conf`… beside `path` that the server doesn't have.
async fn free_name<F: RemoteFiles>(files: &F, path: &str) -> Result<String, IpcError> {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    for n in 2..100 {
        let candidate = format!("{folder}/{}", tagged(name, &n.to_string()));
        match files.stat(&candidate).await {
            Err(e) if e.code == ErrorCode::NotFound => return Ok(candidate),
            Err(e) => return Err(e),
            Ok(_) => {}
        }
    }
    Err(IpcError::new(
        ErrorCode::Invalid,
        format!(
            "{} has too many copies of {name} to add another.",
            files.host()
        ),
    ))
}

/// Edit (Shift+F4): fetches `path` from `server` into its copy under `edits_dir` and
/// records the server's size and time. Programs, and types that run one when opened, are
/// refused before anything is fetched. A copy with changes not yet sent is handed back as
/// it is, never fetched over.
pub async fn start_edit<F: RemoteFiles>(
    files: &F,
    store: &EditStore,
    edits_dir: &Path,
    server: &str,
    path: &str,
) -> Result<RemoteEdit, IpcError> {
    refuse_program(name_of(path), files.host())?;
    if let Some(mut open) = store.get(server, path)
        && open.local.exists()
        && has_unsent_change(&open)
    {
        // A change the server hasn't got: handed back as it is, never fetched over.
        if open.state == EditState::Clean {
            open.state = EditState::Edited;
            store.put(&open)?;
        }
        return Ok(open);
    }
    let local = edit_copy_path(edits_dir, server, path);
    if let Some(other) = store.owner_of(&local, (server, path)) {
        return Err(IpcError::new(
            ErrorCode::InUse,
            format!(
                "{} would share its copy on this PC with {}, which is still being edited. \
                 Upload or delete that edit first (Cache…).",
                name_of(path),
                other.path
            ),
        ));
    }
    let stat = files.stat(path).await?;
    if stat.is_dir {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            format!("{} is a folder; Edit opens files.", name_of(path)),
        ));
    }
    if let Some(folder) = local.parent() {
        std::fs::create_dir_all(folder).map_err(IpcError::from)?;
    }
    // Fetched under a partial name and swapped in only when whole, so a fetch cut short
    // never leaves a torn copy for the watch to send.
    let partial = with_suffix(&local, ".files-partial");
    if let Err(e) = files.download_to(path, &partial).await {
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    std::fs::rename(&partial, &local).map_err(|e| {
        let _ = std::fs::remove_file(&partial);
        IpcError::from(e)
    })?;
    mark_of_the_web(&local, &host_url(server, path));
    let (local_size, local_mtime) = copy_stamp(&local).unwrap_or((u64::MAX, -1));
    let edit = RemoteEdit {
        server: server.to_owned(),
        path: path.to_owned(),
        local,
        base_size: stat.size,
        base_mtime: stat.mtime,
        local_size,
        local_mtime,
        state: EditState::Clean,
    };
    store.put(&edit)?;
    Ok(edit)
}

/// `path` with `suffix` added to its file name: `a.conf.files-partial`.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Where a fetched copy came from, for its Mark of the Web: the server's address with no
/// user part (`ssh://box.lan:22/srv/a.conf`, `https://dav.example.com/files/a.txt`).
pub fn host_url(server: &str, path: &str) -> String {
    let (scheme, rest) = match server.split_once("://") {
        Some((scheme, rest)) => (scheme, rest),
        None => ("ssh", server),
    };
    let host = rest.rsplit_once('@').map_or(rest, |(_, host)| host);
    let path = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    format!("{scheme}://{host}{path}")
}

/// Marks a fetched copy as from the internet zone (ZoneId=3), as a browser marks a
/// download, so Windows and other programs treat it with care. Best effort: a volume
/// without streams (FAT) keeps no mark.
pub fn mark_of_the_web(local: &Path, host_url: &str) {
    let mut stream = local.as_os_str().to_os_string();
    stream.push(":Zone.Identifier");
    let _ = std::fs::write(
        PathBuf::from(stream),
        format!("[ZoneTransfer]\r\nZoneId=3\r\nHostUrl={host_url}\r\n"),
    );
}

/// After a save of the copy (and Upload again): sends it when the server's copy is still
/// the one fetched; otherwise asks Overwrite theirs / Keep both / Download theirs and
/// compare. A failed upload keeps the copy and counts the try.
pub async fn upload_edit<F: RemoteFiles>(
    files: &F,
    store: &EditStore,
    server: &str,
    path: &str,
    ask: &dyn Questions,
) -> Result<RemoteEdit, IpcError> {
    let name = name_of(path).to_owned();
    let mut edit = store
        .get(server, path)
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, format!("No edit of {name} is open.")))?;
    let tries = match edit.state {
        EditState::Failed { tries } => tries,
        _ => 0,
    };
    let keep_unsent = |mut edit: RemoteEdit| -> Result<RemoteEdit, IpcError> {
        if !matches!(edit.state, EditState::Failed { .. }) {
            edit.state = EditState::Edited;
        }
        store.put(&edit)?;
        Ok(edit)
    };
    let theirs = match files.stat(path).await {
        Ok(stat) => Some(stat),
        Err(e) if e.code == ErrorCode::NotFound => None,
        Err(e) => {
            keep_unsent(edit)?;
            return Err(e);
        }
    };
    let unchanged = theirs.is_some_and(|s| s.size == edit.base_size && s.mtime == edit.base_mtime);
    let mut target = path.to_owned();
    if !unchanged {
        match ask.ask(Question::UploadClash { name: name.clone() }).await {
            Answer::Choice(ClashChoice::OverwriteTheirs) => {}
            Answer::Choice(ClashChoice::KeepBoth) => match free_name(files, path).await {
                Ok(free) => target = free,
                Err(e) => {
                    keep_unsent(edit)?;
                    return Err(e);
                }
            },
            Answer::Choice(ClashChoice::DownloadTheirsAndCompare) if theirs.is_some() => {
                let beside = edit.local.with_file_name(tagged(
                    &edit.local.file_name().unwrap_or_default().to_string_lossy(),
                    "theirs",
                ));
                let fetched = files.download_to(path, &beside).await;
                let edit = keep_unsent(edit)?;
                fetched?;
                return Ok(edit);
            }
            // Not now: the change stays on this PC.
            _ => return keep_unsent(edit),
        }
    }
    // The copy as it is now is what goes up: a save during the upload changes it after
    // this, so it still reads as unsent and goes next.
    let sending = copy_stamp(&edit.local).unwrap_or((u64::MAX, -1));
    edit.state = EditState::Uploading;
    store.put(&edit)?;
    if let Err(e) = files.upload_from(&edit.local, &target).await {
        let tries = tries + 1;
        edit.state = EditState::Failed { tries };
        store.put(&edit)?;
        let detail = match e.detail {
            Some(detail) => format!("{}: {detail}", e.message),
            None => e.message,
        };
        return Err(IpcError::new(
            e.code,
            format!(
                "The upload of {name} to {} failed (try {tries}). Your change is kept on this \
                 PC; Upload again sends it.",
                files.host()
            ),
        )
        .with_detail(detail)
        .retryable());
    }
    // The server's copy as sent is the base from now on.
    let sent = match files.stat(&target).await {
        Ok(stat) => stat,
        Err(_) => RemoteStat {
            size: std::fs::metadata(&edit.local).map_or(0, |m| m.len()),
            is_dir: false,
            mtime: 0,
            is_link: false,
        },
    };
    if target != path {
        // Keep both: the edit follows the new name, and so does its copy, so the old
        // name's copy path is free for opening theirs.
        let moved = edit
            .local
            .with_file_name(crate::cache::safe_part(name_of(&target)));
        if store.owner_of(&moved, (server, path)).is_none()
            && std::fs::rename(&edit.local, &moved).is_ok()
        {
            edit.local = moved;
        }
        store.remove(server, path)?;
        edit.path = target;
    }
    edit.base_size = sent.size;
    edit.base_mtime = sent.mtime;
    (edit.local_size, edit.local_mtime) = sending;
    edit.state = EditState::Clean;
    store.put(&edit)?;
    Ok(edit)
}

/// Delete here: the copy and its record go (the window warns "Its changes are lost" first
/// when the copy holds changes not sent).
pub fn discard_edit(store: &EditStore, server: &str, path: &str) -> Result<(), IpcError> {
    if let Some(edit) = store.get(server, path) {
        match std::fs::remove_file(&edit.local) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(IpcError::from(e));
            }
            _ => {}
        }
    }
    store.remove(server, path)
}
