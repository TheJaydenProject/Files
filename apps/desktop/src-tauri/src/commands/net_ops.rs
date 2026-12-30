//! Remote panes behave like folders (review F8): copies and moves between a server and
//! this PC, and deletes on a server, run as jobs with progress and cancel; rename and
//! new folder act at once, as they do on this PC.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use files_core::{Address, ErrorCode, IpcError, format_size};
use files_jobs::{
    CopyMode, JobId, JobProgress, JobState, JobWork, RemoteCopyJob, RemoteDeleteJob, RemoteItem,
    RemoteSide,
};
use files_net::{RemoteLink, Remotes};
use serde::Deserialize;
use tauri::Manager;
use tauri::ipc::Channel;

use crate::AppState;
use crate::commands::listing::TabKey;
use crate::commands::net::{not_connected, off_the_workers, server_and_path};
use crate::commands::ops::{Items, job_sink};

/// The largest remote file Edit (and Enter) fetches at once; a bigger one is copied to
/// this PC with F7, a job with progress and cancel.
const EDIT_AT_ONCE: u64 = 64 * 1024 * 1024;

/// Why Edit won't fetch `name` (`size` bytes) at once, with `free` bytes free here; None
/// when it can.
pub fn edit_refusal(name: &str, size: u64, free: u64) -> Option<IpcError> {
    if size > EDIT_AT_ONCE {
        return Some(IpcError::new(
            ErrorCode::TooBig,
            format!(
                "{name} is {}: Edit opens files up to 64 MB from a server. Copy it to this \
                 PC with F7, which shows its progress and can be cancelled, then open it there.",
                format_size(size)
            ),
        ));
    }
    (size > free).then(|| {
        IpcError::new(
            ErrorCode::TooBig,
            format!(
                "Not enough space on this PC for {name} (needs {}, {} free).",
                format_size(size),
                format_size(free)
            ),
        )
    })
}

/// Free bytes on the disk that holds `path`, asked of its nearest folder that exists: a
/// folder Files hasn't made yet has no free space of its own (review G34). u64::MAX when
/// Windows can't say, so nothing is refused on a guess.
pub fn free_space_near(path: &Path) -> u64 {
    path.ancestors()
        .find(|folder| folder.is_dir())
        .and_then(|folder| files_win::free_space(folder).ok())
        .unwrap_or(u64::MAX)
}

/// A new name for a server's file: one name, never a path, and no control characters
/// (NUL included), which no listing could show (review G25).
fn checked_name(name: &str) -> Result<&str, IpcError> {
    let name = name.trim();
    if !files_net::is_one_name(name) || name.chars().any(char::is_control) {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "A name can't be empty, “.” or “..”, or hold “/” or control characters.",
        ));
    }
    Ok(name)
}

/// "New folder", or the first free "New folder (N)" among `taken`.
fn new_folder_name(taken: &[String]) -> String {
    let is_taken = |name: &str| taken.iter().any(|t| t == name);
    if is_taken("New folder") {
        files_jobs::keep_both_name("New folder", &is_taken)
    } else {
        "New folder".to_owned()
    }
}

/// Windows' 100 ns ticks since 1601, as a listing row holds a time, in milliseconds
/// since 1970.
fn ticks_to_ms(ticks: i64) -> i64 {
    const EPOCH_GAP_MS: i64 = 11_644_473_600_000;
    ticks / 10_000 - EPOCH_GAP_MS
}

/// `name` inside the server folder `folder`.
fn join_remote(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches('/'))
}

/// A live server as the remote jobs reach it: each call finds the connection anew, so a
/// Reconnect during a job's wait is used by its next try.
struct LinkSide {
    remotes: Arc<Remotes>,
    server: String,
    /// Where fetched files say they came from (their Mark of the Web).
    host_url: String,
}

impl LinkSide {
    fn link(&self) -> Result<RemoteLink, IpcError> {
        self.remotes.link(&self.server).ok_or_else(|| {
            IpcError::new(
                ErrorCode::RemoteDown,
                format!(
                    "{} isn't connected. Reconnect, then try again.",
                    self.server
                ),
            )
            .retryable()
        })
    }

    fn run<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, IpcError>> + Send + 'static,
    ) -> Result<T, IpcError> {
        self.remotes.block_on(work)?
    }

    /// Runs a transfer the job watches; after one given up mid-flight, the SFTP session is
    /// opened again so no late reply is taken for the next request's (review G32).
    fn watched<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, IpcError>> + Send + 'static,
        moved: &AtomicU64,
        watch: &mut dyn FnMut(u64) -> bool,
    ) -> Result<T, IpcError> {
        let result = self.remotes.run_watched(work, moved, watch);
        if matches!(&result, Err(e) if e.code == ErrorCode::Cancelled) {
            let _ = self.remotes.reopen_sftp(&self.server);
        }
        result
    }
}

/// A server's answer about `path` as the jobs take it.
fn item_of(path: &str, stat: &files_net::RemoteStat) -> RemoteItem {
    RemoteItem {
        name: path
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(path)
            .to_owned(),
        is_dir: stat.is_dir,
        is_link: stat.is_link,
        size: stat.size,
        modified_ms: stat.mtime.saturating_mul(1000),
    }
}

impl RemoteSide for LinkSide {
    fn host(&self) -> String {
        self.link()
            .map_or_else(|_| self.server.clone(), |link| link.host().to_owned())
    }

    fn can_resume(&self) -> bool {
        self.link().is_ok_and(|link| link.can_resume())
    }

    fn stat(&self, path: &str) -> Result<RemoteItem, IpcError> {
        let (link, at) = (self.link()?, path.to_owned());
        let stat = self.run(async move { link.lstat_path(&at).await })?;
        Ok(item_of(path, &stat))
    }

    fn stat_target(&self, path: &str) -> Result<RemoteItem, IpcError> {
        let (link, at) = (self.link()?, path.to_owned());
        let stat = self.run(async move { link.stat_path(&at).await })?;
        Ok(item_of(path, &stat))
    }

    fn list(&self, path: &str) -> Result<Vec<RemoteItem>, IpcError> {
        let (link, at) = (self.link()?, path.to_owned());
        let entries = self.run(async move { link.entries(&at).await })?;
        Ok(entries
            .iter()
            .map(|entry| RemoteItem {
                name: String::from_utf16_lossy(&entry.name),
                // For a link, whether it points at a folder; the job never goes through it.
                is_dir: entry.is_dir(),
                is_link: entry.is_link(),
                size: entry.size,
                modified_ms: ticks_to_ms(entry.modified),
            })
            .collect())
    }

    fn download(
        &self,
        path: &str,
        local: &Path,
        from: u64,
        watch: &mut dyn FnMut(u64) -> bool,
    ) -> Result<u64, IpcError> {
        let link = self.link()?;
        let moved = Arc::new(AtomicU64::new(0));
        let (counted, at, into) = (moved.clone(), path.to_owned(), local.to_path_buf());
        self.watched(
            async move { link.download_counted(&at, &into, from, &counted).await },
            &moved,
            watch,
        )
    }

    fn partial_size(&self, partial: &str) -> u64 {
        let Ok(link) = self.link() else {
            return 0;
        };
        let at = partial.to_owned();
        self.remotes
            .block_on(async move { link.partial_size(&at).await })
            .unwrap_or(0)
    }

    fn upload_into(
        &self,
        local: &Path,
        partial: &str,
        path: &str,
        from: u64,
        watch: &mut dyn FnMut(u64) -> bool,
    ) -> Result<(), IpcError> {
        let link = self.link()?;
        let moved = Arc::new(AtomicU64::new(0));
        let (counted, file) = (moved.clone(), local.to_path_buf());
        let (partial, at) = (partial.to_owned(), path.to_owned());
        self.watched(
            async move {
                link.upload_into_counted(&file, &partial, &at, from, &counted)
                    .await
            },
            &moved,
            watch,
        )
    }

    fn make_folder(&self, path: &str) -> Result<(), IpcError> {
        let (link, at) = (self.link()?, path.to_owned());
        self.run(async move { link.make_folder(&at).await })
    }

    fn rename(&self, from: &str, to: &str) -> Result<(), IpcError> {
        let (link, from, to) = (self.link()?, from.to_owned(), to.to_owned());
        self.run(async move { link.rename_path(&from, &to).await })
    }

    fn remove_file(&self, path: &str) -> Result<(), IpcError> {
        let (link, at) = (self.link()?, path.to_owned());
        self.run(async move { link.remove_file(&at).await })
    }

    fn remove_empty_folder(&self, path: &str) -> Result<(), IpcError> {
        let (link, at) = (self.link()?, path.to_owned());
        self.run(async move { link.remove_empty_folder(&at).await })
    }

    fn remove_tree(&self, path: &str, watch: &mut dyn FnMut(u64) -> bool) -> Result<(), IpcError> {
        let link = self.link()?;
        let removed = Arc::new(AtomicU64::new(0));
        let (counted, at) = (removed.clone(), path.to_owned());
        self.watched(
            async move { link.remove_tree_counted(&at, &counted).await },
            &removed,
            watch,
        )
    }

    fn remove_partial(&self, partial: &str) {
        if let Ok(link) = self.link() {
            let at = partial.to_owned();
            let _ = self.run(async move {
                link.remove_partial_file(&at).await;
                Ok(())
            });
        }
    }

    fn mark_downloaded(&self, local: &Path) {
        files_net::mark_of_the_web(local, &self.host_url);
    }

    fn set_modified(&self, path: &str, modified_ms: i64) {
        if let Ok(link) = self.link() {
            let at = path.to_owned();
            let _ = self.run(async move {
                link.set_modified(&at, modified_ms).await;
                Ok(())
            });
        }
    }
}

/// The live server behind the remote place `at`, for a job: its key and folder too.
fn side_for(state: &AppState, at: &Address) -> Result<(Arc<LinkSide>, String, String), IpcError> {
    let (server, folder) = server_and_path(at)
        .ok_or_else(|| IpcError::new(ErrorCode::Unsupported, "That works on a server's folder."))?;
    let remotes = state.net.running()?;
    if remotes.link(&server).is_none() {
        return Err(not_connected(at));
    }
    let side = LinkSide {
        remotes,
        host_url: files_net::host_url(&server, &folder),
        server: server.clone(),
    };
    Ok((Arc::new(side), server, folder))
}

/// The chosen rows of a server's tab in `window`: its address and their names.
fn remote_items(
    state: &AppState,
    window: &str,
    items: Items,
) -> Result<(Address, Vec<String>), IpcError> {
    let Items::Chosen {
        tab,
        generation,
        cursor,
    } = items
    else {
        return Err(IpcError::new(
            ErrorCode::Unsupported,
            "That works on a server's folder.",
        ));
    };
    let key = TabKey {
        window: window.to_owned(),
        tab,
    };
    let (at, names) = state.panes.remote_chosen(&key, generation, cursor)?;
    if names.is_empty() {
        return Err(IpcError::new(ErrorCode::Invalid, "Nothing is selected."));
    }
    Ok((at, names))
}

/// The chosen rows of a tab on this PC in `window`, as full paths.
fn local_items(state: &AppState, window: &str, items: Items) -> Result<Vec<PathBuf>, IpcError> {
    match items {
        Items::Paths { paths } => Ok(paths.into_iter().map(PathBuf::from).collect()),
        Items::Chosen {
            tab,
            generation,
            cursor,
        } => {
            let key = TabKey {
                window: window.to_owned(),
                tab,
            };
            state.panes.chosen(&key, generation, cursor)
        }
    }
}

/// What a remote job is to do.
#[derive(Debug, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NetOpSpec {
    /// What is chosen in a server's tab, copied or moved into `target`, a folder here.
    Download {
        items: Items,
        target: String,
        mode: CopyMode,
    },
    /// What is chosen in a tab on this PC, copied or moved into `target`, a server
    /// folder's address.
    Upload {
        items: Items,
        target: String,
        mode: CopyMode,
    },
    /// What is chosen in a server's tab, deleted for good (the window has asked).
    Delete { items: Items },
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct NetOpsRequest {
    pub spec: NetOpSpec,
}

/// Queues a remote job; its progress, questions included, arrives on `channel` and on
/// every window's job cards, as a job on this PC does.
#[tauri::command(async)]
pub fn net_ops_start(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: NetOpsRequest,
    channel: Channel<JobProgress>,
) -> Result<JobId, IpcError> {
    let label = window.label().to_owned();
    let word = |mode: CopyMode| match mode {
        CopyMode::Copy => "Copy",
        CopyMode::Move => "Move",
    };
    let (work, word, server, folder): (Box<dyn JobWork>, &'static str, String, String) =
        match request.spec {
            NetOpSpec::Download {
                items,
                target,
                mode,
            } => {
                let (at, names) = remote_items(&state, &label, items)?;
                let (side, server, folder) = side_for(&state, &at)?;
                let sources = names.iter().map(|n| join_remote(&folder, n)).collect();
                // In journal.db while it runs, so a stop half way offers its partial files
                // at the next start (review G27).
                let job =
                    RemoteCopyJob::download(side, sources, PathBuf::from(target.trim()), mode)
                        .journal(state.journal.clone());
                (Box::new(job), word(mode), server, folder)
            }
            NetOpSpec::Upload {
                items,
                target,
                mode,
            } => {
                let sources = local_items(&state, &label, items)?;
                let at = Address::parse(target.trim())
                    .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?;
                let (side, server, folder) = side_for(&state, &at)?;
                let job = RemoteCopyJob::upload(side, sources, folder.clone(), mode);
                (Box::new(job), word(mode), server, folder)
            }
            NetOpSpec::Delete { items } => {
                let (at, names) = remote_items(&state, &label, items)?;
                let (side, server, folder) = side_for(&state, &at)?;
                let paths = names.iter().map(|n| join_remote(&folder, n)).collect();
                (
                    Box::new(RemoteDeleteJob::new(side, paths)),
                    "Delete",
                    server,
                    folder,
                )
            }
        };
    let app = window.app_handle().clone();
    // Once it ends, the server folder's next read asks the server: what changed shows.
    let ended = app.clone();
    let sink = job_sink(&app, word, channel, move |progress: &JobProgress| {
        if matches!(
            progress.state,
            JobState::Done | JobState::Failed | JobState::Cancelled
        ) {
            ended.state::<AppState>().net.check_folder(&server, &folder);
        }
    });
    Ok(state.jobs.start(work, sink))
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NetRenameRequest {
    /// The item's address.
    pub address: String,
    pub name: String,
}

/// F2 in a server's folder: renames at once, never over a name taken; the new name.
#[tauri::command]
pub async fn net_rename(
    app: tauri::AppHandle,
    request: NetRenameRequest,
) -> Result<String, IpcError> {
    off_the_workers(move || {
        let state = app.state::<AppState>();
        let name = checked_name(&request.name)?.to_owned();
        let at = Address::parse(&request.address)
            .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?;
        let (side, server, path) = side_for(&state, &at)?;
        let folder = path
            .rsplit_once('/')
            .map_or("", |(folder, _)| folder)
            .to_owned();
        side.rename(&path, &join_remote(&folder, &name))?;
        state
            .net
            .check_folder(&server, if folder.is_empty() { "/" } else { &folder });
        Ok(name)
    })
    .await
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct NetFolderRequest {
    /// A server folder's address.
    pub folder: String,
}

/// New folder in a server's folder: "New folder", or the first free "New folder (N)";
/// its name.
#[tauri::command]
pub async fn net_new_folder(
    app: tauri::AppHandle,
    request: NetFolderRequest,
) -> Result<String, IpcError> {
    off_the_workers(move || {
        let state = app.state::<AppState>();
        let at = Address::parse(&request.folder)
            .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?;
        let (side, server, folder) = side_for(&state, &at)?;
        let taken: Vec<String> = side.list(&folder)?.into_iter().map(|i| i.name).collect();
        let name = new_folder_name(&taken);
        side.make_folder(&join_remote(&folder, &name))?;
        state.net.check_folder(&server, &folder);
        Ok(name)
    })
    .await
}

// Jobs driven through LinkSide against the WebDAV test server, and Panes' server tabs
// (review G12): their own file, so they also run against the first round's code.
#[cfg(test)]
#[path = "net_ops_tests.rs"]
mod server_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_space_is_asked_of_the_nearest_folder_that_exists() {
        // Review G34: remote-edits\ doesn't exist before the first edit, and Windows has
        // no free space for a folder that isn't there.
        let d = tempfile::tempdir().unwrap();
        let unmade = d.path().join("remote-edits").join("box");
        assert!(files_win::free_space(&unmade).is_err());
        let near = free_space_near(&unmade);
        assert!(near > 0 && near < u64::MAX, "{near}");
    }

    #[test]
    fn edit_fetches_at_once_only_files_up_to_64_mb_with_room_for_them() {
        assert!(edit_refusal("a.txt", 1024, u64::MAX).is_none());
        let big = edit_refusal("film.mkv", 65 * 1024 * 1024, u64::MAX).expect("too big");
        assert_eq!(big.code, ErrorCode::TooBig);
        // It says what does handle it: a copy to this PC with progress and cancel.
        assert!(big.message.contains("F7"), "{}", big.message);
        let full = edit_refusal("a.txt", 4096, 100).expect("no room");
        assert!(
            full.message.starts_with("Not enough space"),
            "{}",
            full.message
        );
    }

    #[test]
    fn a_new_name_on_a_server_is_one_name() {
        assert_eq!(checked_name(" notes.txt ").unwrap(), "notes.txt");
        for bad in ["", "  ", "a/b", ".", ".."] {
            assert_eq!(
                checked_name(bad).unwrap_err().code,
                ErrorCode::Invalid,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_new_folder_on_a_server_takes_the_first_free_name() {
        assert_eq!(new_folder_name(&[]), "New folder");
        let taken = ["New folder".to_owned(), "New folder (2)".to_owned()];
        assert_eq!(new_folder_name(&taken), "New folder (3)");
    }
}
