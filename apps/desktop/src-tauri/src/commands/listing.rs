//! Folder listings for the UI (DESIGN 7.2, 9.1, D-13): Rust reads and sorts; the UI
//! gets counts through a channel and asks for only the rows it shows.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use files_core::{Address, ErrorCode, IpcError};
use files_index::{GitBadge, HashStore, RepoMap};
use files_vfs::{
    Change, ColumnValue, DriveColumns, EntryFacts, EntryId, GroupBy, Listing, ListingEvent,
    PaneSession, Row, SortSpec, Tz, git_group, place_for,
};
use files_win::DriveInfo;
use serde::{Deserialize, Serialize};
use tauri::Manager;
use tauri::ipc::Channel;

use crate::AppState;
use crate::commands::git::{GitLine, git_line};
use crate::commands::search::{SearchPlace, Searches, search_is_over};

/// After the first batch, deltas go out at most once per 60 Hz frame.
const DELTA_EVERY: Duration = Duration::from_millis(16);

/// The most rows a window asked for counts as the rows on screen.
const SHOWN_MAX: u32 = 1000;

/// How many pictures' sizes are remembered.
const DIMS_KEPT: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
pub struct TabId(pub u32);

/// A tab's listing, named by its window and the id that window gave the tab, so every
/// window can number its tabs from 1.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TabKey {
    pub window: String,
    pub tab: TabId,
}

impl TabKey {
    pub(crate) fn of(window: &tauri::Window, tab: TabId) -> TabKey {
        TabKey {
            window: window.label().to_owned(),
            tab,
        }
    }
}

/// What changed in a tab's listing; the UI fetches rows for the new version.
///
/// Here and below, 64-bit counts carry `#[specta(type = u32)]` only so TypeScript sees a
/// plain `number` (specta writes f64 as `number | null`); they stay below 2^53.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ListingDelta {
    /// Rises with every change, also across navigation, so the UI can drop stale answers.
    #[specta(type = u32)]
    pub version: u64,
    /// The listing this belongs to (its first version). A new one means a new folder or
    /// a refresh: the UI starts again from the top or from select_row.
    #[specta(type = u32)]
    pub generation: u64,
    pub total: u32,
    pub rows_in_view: u32,
    pub folders: u32,
    pub files: u32,
    #[specta(type = u32)]
    pub bytes: u64,
    pub done: bool,
    pub error: Option<IpcError>,
    /// What the place said about the read, shown under the list: a search that read every
    /// folder because Everything didn't answer.
    pub note: Option<String>,
    /// On the last delta after going up: the row of the folder you came from.
    pub select_row: Option<u32>,
    /// Made by a change on disk, not by the read or by Files: the UI keeps its cursor on
    /// the entry it was on (final review I-4).
    pub live: bool,
    /// What is chosen among the rows shown; None while the selection follows the cursor,
    /// whose row the window counts (DESIGN Part II's status line).
    pub selected: Option<SelectedCounts>,
    /// The status line's git words, once the state of the repository holding the folder
    /// has been read; None outside git and while git state is hidden.
    pub git: Option<GitLine>,
}

/// Folders, files and the bytes of the files chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
pub struct SelectedCounts {
    pub folders: u32,
    pub files: u32,
    #[specta(type = u32)]
    pub bytes: u64,
}

/// A change to a tab's selection; rows are view rows of the listing shown now.
#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SelectChange {
    /// Plain movement: the row under the cursor is the selection again.
    FollowCursor,
    /// Ctrl+A: every row shown.
    All,
    /// Ctrl+D: nothing.
    Clear,
    /// Ctrl+movement: the cursor's row stays chosen as the cursor leaves it.
    Keep { cursor: Option<u32> },
    /// Space, Ctrl+click: one row in or out; the cursor's row stays chosen when the
    /// selection followed it.
    Toggle { row: u32, cursor: Option<u32> },
    /// Ctrl+Shift+I: the rows shown swap chosen and not chosen.
    Invert { cursor: Option<u32> },
    /// Shift+movement, Shift+click: exactly the rows from one to the other.
    Range { from: u32, to: u32 },
    /// "Select the marked files": exactly the entries with these names.
    Names { names: Vec<String> },
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WindowDto {
    #[specta(type = u32)]
    pub version: u64,
    pub first_row: u32,
    pub rows: Vec<Row>,
    /// Where the entry the request followed is now; None when it is gone or filtered out.
    pub follow_row: Option<u32>,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PaneView {
    pub address: String,
    pub can_back: bool,
    pub can_forward: bool,
    /// Up has somewhere to go: a parent folder, or This PC above a drive.
    pub can_up: bool,
    /// After going up: the folder to put the cursor on once it is listed.
    pub select_name: Option<String>,
    /// The listing now shown (its first version), as in every ListingDelta.
    #[specta(type = u32)]
    pub generation: u64,
    /// The quick filter as typed; F5 keeps it, and so does a step that went nowhere.
    pub filter: String,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum OpenOutcome {
    Navigated {
        view: PaneView,
    },
    Launched,
    /// A picture, for Files' viewer (`[pictures] open_in_viewer`).
    Picture {
        path: String,
    },
    /// A text file, for Files' editor (`[editor] enter`).
    Text {
        path: String,
    },
    /// A PDF, for Files' reader (`[pictures] open_in_viewer`: "pictures and PDFs").
    Pdf {
        path: String,
    },
    /// A book, for Files' books reader.
    Book {
        path: String,
    },
}

/// The listing's version after a sort or filter change.
#[derive(Debug, Serialize, specta::Type)]
pub struct VersionDto {
    #[specta(type = u32)]
    pub version: u64,
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ListingOpenRequest {
    pub tab: TabId,
    /// As typed or pasted; parsed with `Address::parse`.
    pub address: String,
    /// The tab's sort, so the first rows already come in its order; none keeps the
    /// sort the tab's listing has.
    pub sort: Option<SortSpec>,
    /// The tab's grouping, likewise; none keeps the listing's.
    #[serde(default)]
    pub group: Option<GroupSpec>,
}

/// What a tab groups by, and whether its view shows a header row per group (the
/// details views do; the icon views keep the grouped order without them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GroupSpec {
    pub by: GroupBy,
    pub headers: bool,
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ListingGroupRequest {
    pub tab: TabId,
    pub group: GroupSpec,
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ListingWindowRequest {
    pub tab: TabId,
    pub first_row: u32,
    pub count: u32,
    /// An entry whose row to report too: the cursor's, after a change on disk.
    pub follow: Option<EntryId>,
    /// The tab's columns in the order shown (Part II's ids); each row's `values` follow
    /// them. None asked for, none sent.
    #[serde(default)]
    pub columns: Vec<String>,
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ListingSortRequest {
    pub tab: TabId,
    pub sort: SortSpec,
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ListingFilterRequest {
    pub tab: TabId,
    pub text: String,
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EntryOpenRequest {
    pub tab: TabId,
    pub entry: EntryId,
    /// The listing the row came from; ids mean nothing in another one.
    #[specta(type = u32)]
    pub generation: u64,
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ListingSelectRequest {
    pub tab: TabId,
    pub change: SelectChange,
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ListingRefreshRequest {
    pub tab: TabId,
    /// The row the cursor is on, to keep it there once the folder is read again.
    pub select_name: Option<String>,
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TabRequest {
    pub tab: TabId,
}

type Sink = Arc<dyn Fn(ListingDelta) + Send + Sync>;

struct PaneEntry {
    session: PaneSession,
    /// The tab's channel; every read reuses it.
    sink: Sink,
    /// Set to stop the read in progress; each read gets a fresh flag.
    cancel: Arc<AtomicBool>,
    is_done: bool,
    error: Option<IpcError>,
    /// What the place said about this read (`ListingDelta::note`).
    note: Option<String>,
    /// The folder to report as `select_row` once the read is done.
    select_name: Option<String>,
    /// In This PC: each drive by its row's name; empty elsewhere.
    drives: HashMap<String, DriveInfo>,
    /// The entries of the rows the window asked for last: the ones on screen, whose
    /// thumbnails go first.
    shown: Vec<EntryId>,
    /// hashes.db, for the checksum groups worked out when a read ends.
    hashes: Option<Arc<HashStore>>,
    /// The repository map while git state shows; None hides it.
    repos: Option<Arc<RepoMap>>,
    /// The tab, as the repository map knows its viewers.
    viewer: String,
    /// The work tree holding the folder, found when its read ends; None outside git.
    work_tree: Option<PathBuf>,
    /// The searches this session ran, for `search://` addresses.
    searches: Arc<Searches>,
    /// The archives' passwords given this session.
    passwords: Arc<ArchivePasswords>,
    /// The captures folder, which `captures://Captures` lists.
    captures: Arc<Mutex<PathBuf>>,
    /// What `ssh://` addresses list from: live connections and the offline cache.
    remote: Option<Arc<crate::commands::net::RemoteSource>>,
    /// The Books shelf, for `books://Books`.
    shelf: Arc<Shelf>,
}

/// The Captures place's order: the newest first, whatever the tab sorts folders by.
const NEWEST_FIRST: SortSpec = SortSpec {
    field: files_core::SortField::Modified,
    descending: true,
    folders_first: true,
};

/// Archives' passwords given this session, by the archive's lower-cased path; kept until
/// Files quits, never written anywhere.
type ArchivePasswords = Mutex<HashMap<String, String>>;

/// Entries chosen in a tab inside an archive, for Extract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveChosen {
    /// The archive's path.
    pub file: String,
    /// The folder inside it the tab shows ("" at its top).
    pub base: String,
    /// Each chosen entry's path inside ("docs\guide.md").
    pub inner: Vec<String>,
}

/// Git state in the tabs (DESIGN Part II "Git overlays"): the repository map and `[git]`.
struct GitUse {
    map: Option<Arc<RepoMap>>,
    /// `git.show`.
    show: bool,
    /// `git.clean`: clean entries carry their badge too.
    clean: bool,
}

impl Default for GitUse {
    fn default() -> Self {
        // config.toml's defaults.
        Self {
            map: None,
            show: true,
            clean: false,
        }
    }
}

/// Where a row's thumbnail comes from.
#[derive(Debug)]
pub struct ThumbTarget {
    pub path: PathBuf,
    pub facts: EntryFacts,
    /// Its row is on screen.
    pub visible: bool,
}

/// Every open pane tab, in every window.
#[derive(Default)]
pub struct Panes {
    tabs: Mutex<HashMap<TabKey, Arc<Mutex<PaneEntry>>>>,
    /// `[folders] hidden` and `system`, for every tab: (show hidden, show system). The
    /// default hides both, as config.toml's defaults do.
    visibility: Mutex<(bool, bool)>,
    /// Pictures' sizes for the Dimensions column, by path, size and modified time.
    dims: Mutex<HashMap<PictureKey, PictureSize>>,
    /// hashes.db (DESIGN 8.5): the checksum columns' values, once the app has opened it.
    hashes: Mutex<Option<Arc<HashStore>>>,
    git: Mutex<GitUse>,
    /// The searches run this session (DESIGN 7.7 `search://<id>`).
    searches: Arc<Searches>,
    passwords: Arc<ArchivePasswords>,
    /// The captures folder (`captures.folder`, or Captures in Pictures).
    captures: Arc<Mutex<PathBuf>>,
    /// Remote places (DESIGN FR-10), once the app has them.
    remote: Mutex<Option<Arc<crate::commands::net::RemoteSource>>>,
    /// The Books shelf's folder, and what its columns read.
    shelf: Arc<Shelf>,
}

/// What opens a file from a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opener {
    Viewer,
    PdfReader,
    BookReader,
    /// The program Windows gives it.
    Windows,
}

/// What opens the file at `path`: with `[pictures] open_in_viewer` ("Open pictures, PDFs
/// and books in Files' viewer"), Files' viewer and readers; without it, Windows' program,
/// books included (final review F30).
pub(crate) fn opener_of(path: &Path, in_viewer: bool) -> Opener {
    if !in_viewer {
        return Opener::Windows;
    }
    let extension = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase());
    if extension.as_deref().is_some_and(files_media::is_picture) {
        Opener::Viewer
    } else if extension.as_deref() == Some("pdf") {
        Opener::PdfReader
    } else if crate::commands::readers::book_format(path).is_some() {
        Opener::BookReader
    } else {
        Opener::Windows
    }
}

/// The Books shelf (`books://Books`): the folder it shows (`books.folder`, else Files'
/// own), the reading positions its Progress column reads, and each book's title and
/// author, read once per version of the file.
#[derive(Default)]
pub struct Shelf {
    folder: Mutex<PathBuf>,
    reading: Mutex<Option<Arc<crate::commands::readers::Reading>>>,
    meta: Mutex<HashMap<PictureKey, Option<(String, String)>>>,
}

impl Shelf {
    /// How far through the book at `path` the reader is, in whole percent.
    fn progress(&self, path: &Path) -> Option<u32> {
        let reading = lock(&self.reading).clone()?;
        let pos = reading.book(path)?;
        // In 0..=100 by the clamp, so the cast keeps it whole.
        Some((pos.progress.clamp(0.0, 1.0) * 100.0).round() as u32)
    }

    /// What the shelf sorts a book by (Title, Author, Progress): read as its columns are.
    pub fn sort_keys(&self, path: &Path, size: u64, modified_ms: i64) -> files_vfs::BookKeys {
        let (title, author) = self.meta(path, size, modified_ms).unwrap_or_default();
        files_vfs::BookKeys {
            title,
            author,
            progress: self.progress(path),
        }
    }

    /// The book's title and author, from the book itself, read once per version of it.
    fn meta(&self, path: &Path, size: u64, modified_ms: i64) -> Option<(String, String)> {
        let key = (path.display().to_string(), size, modified_ms);
        if let Some(known) = lock(&self.meta).get(&key) {
            return known.clone();
        }
        let found = files_media::book_metadata(path)
            .ok()
            .map(|meta| (meta.title, meta.author));
        let mut meta = lock(&self.meta);
        // SIMPLIFICATION: as the picture sizes, past the cap the cache starts again.
        if meta.len() >= DIMS_KEPT {
            meta.clear();
        }
        meta.insert(key, found.clone());
        found
    }
}

/// What a row's cells are worked out from, besides the row.
#[derive(Clone, Copy)]
struct Place<'a> {
    facts: Option<&'a EntryFacts>,
    /// The row's entry on disk; None in This PC.
    path: Option<&'a Path>,
    drive: Option<&'a DriveInfo>,
    hashes: Option<&'a HashStore>,
    /// The row's git state, clean included.
    git: Option<GitBadge>,
    /// What a content search matched in the row's file.
    detail: Option<&'a str>,
}

/// A picture's path, size and modified time: the version of it a size was read from.
type PictureKey = (String, u64, i64);
/// Width and height; None when its header couldn't be read.
type PictureSize = Option<(u32, u32)>;

impl Panes {
    /// Parses the address, keeps `sink` as the tab's channel for every later read, and
    /// starts reading; a read already running for the tab stops.
    pub fn open(
        &self,
        key: &TabKey,
        address: &str,
        sort: Option<SortSpec>,
        group: Option<GroupSpec>,
        sink: impl Fn(ListingDelta) + Send + Sync + 'static,
    ) -> Result<PaneView, IpcError> {
        let address = Address::parse(address)
            .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?;
        let sort = if address == Address::Captures {
            Some(NEWEST_FIRST)
        } else {
            sort
        };
        let sink: Sink = Arc::new(sink);
        let (shared, next) = {
            let mut tabs = lock(&self.tabs);
            if let Some(existing) = tabs.get(key) {
                let existing = existing.clone();
                let mut entry = lock(&existing);
                entry.sink = sink;
                entry.session.navigate(address);
                if let Some(sort) = sort {
                    entry.session.listing.set_sort(sort);
                }
                if let Some(group) = group {
                    group_listing(&mut entry.session.listing, group);
                }
                let next = begin_read(&mut entry)?;
                drop(entry);
                (existing, next)
            } else {
                let mut session = PaneSession::new(address, sort.unwrap_or_default());
                let (show_hidden, show_system) = *lock(&self.visibility);
                session.listing.set_visibility(show_hidden, show_system);
                if let Some(group) = group {
                    group_listing(&mut session.listing, group);
                }
                let mut entry = PaneEntry {
                    session,
                    sink,
                    cancel: Arc::new(AtomicBool::new(false)),
                    is_done: false,
                    error: None,
                    note: None,
                    select_name: None,
                    drives: HashMap::new(),
                    shown: Vec::new(),
                    hashes: lock(&self.hashes).clone(),
                    repos: self.repos_shown(),
                    viewer: format!("{}/{}", key.window, key.tab.0),
                    work_tree: None,
                    searches: Arc::clone(&self.searches),
                    passwords: Arc::clone(&self.passwords),
                    captures: Arc::clone(&self.captures),
                    remote: lock(&self.remote).clone(),
                    shelf: Arc::clone(&self.shelf),
                };
                let next = begin_read(&mut entry)?;
                let shared = Arc::new(Mutex::new(entry));
                tabs.insert(key.clone(), shared.clone());
                (shared, next)
            }
        };
        spawn_read(&shared, next)
    }

    /// Stops the tab's read and forgets the tab. Closing a tab that isn't open is fine:
    /// a remount or a closing window may get there first.
    pub fn close(&self, key: &TabKey) {
        if let Some(shared) = lock(&self.tabs).remove(key) {
            let_go(&lock(&shared));
        }
    }

    /// Forgets every tab of a window that closed.
    pub fn close_window(&self, window: &str) {
        lock(&self.tabs).retain(|key, shared| {
            let keep = key.window != window;
            if !keep {
                let_go(&lock(shared));
            }
            keep
        });
    }

    /// The searches run this session, which `search://` tabs list.
    pub fn searches(&self) -> &Arc<Searches> {
        &self.searches
    }

    /// The captures folder `captures://Captures` lists from its next read.
    pub fn set_captures_folder(&self, folder: PathBuf) {
        *lock(&self.captures) = folder;
    }

    /// What `ssh://` tabs list from; tabs opened from now on use it.
    pub fn use_remotes(&self, source: Arc<crate::commands::net::RemoteSource>) {
        *lock(&self.remote) = Some(source);
    }

    /// The password for the archive at `file`, for what is read from it next.
    pub fn set_archive_password(&self, file: &str, password: String) {
        lock(&self.passwords).insert(file.to_lowercase(), password);
    }

    /// `[folders] hidden` and `system` as the tabs show them now.
    pub fn visibility(&self) -> (bool, bool) {
        *lock(&self.visibility)
    }

    /// The repository map the tabs read git state from (DESIGN Part II "Git overlays").
    pub fn use_repos(&self, map: Arc<RepoMap>) {
        lock(&self.git).map = Some(map);
        self.regit_tabs();
    }

    /// `[git] show` and `clean`, for every tab.
    pub fn set_git(&self, show: bool, clean: bool) {
        {
            let mut git = lock(&self.git);
            if (git.show, git.clean) == (show, clean) {
                return;
            }
            (git.show, git.clean) = (show, clean);
        }
        self.regit_tabs();
    }

    /// The map for a tab while git state shows.
    fn repos_shown(&self) -> Option<Arc<RepoMap>> {
        let git = lock(&self.git);
        git.map.clone().filter(|_| git.show)
    }

    /// Every tab takes git state as `[git]` says now, and asks for its rows again.
    fn regit_tabs(&self) {
        let repos = self.repos_shown();
        let tabs: Vec<_> = lock(&self.tabs).values().cloned().collect();
        for shared in tabs {
            let mut entry = lock(&shared);
            if repos.is_none() {
                let_go(&entry);
                entry.work_tree = None;
            }
            entry.repos.clone_from(&repos);
            if entry.is_done {
                notice_repo(&mut entry);
            }
            relabel(&mut entry);
            entry.session.listing.touch();
            (entry.sink)(delta_of(&entry, false));
        }
    }

    /// A repository's state was read again: every tab showing a folder in it asks for
    /// its rows and status line again, and a git grouping follows.
    pub fn git_read(&self, work_tree: &Path) {
        let tabs: Vec<_> = lock(&self.tabs).values().cloned().collect();
        for shared in tabs {
            let mut entry = lock(&shared);
            if entry.work_tree.as_deref() != Some(work_tree) {
                continue;
            }
            relabel(&mut entry);
            entry.session.listing.touch();
            (entry.sink)(delta_of(&entry, false));
        }
    }

    /// The tree's badges for `names` in `folder`, as the rows of a tab there would carry
    /// them; None for each when no tab's repository holds the folder.
    pub fn git_badges(&self, folder: &Address, names: &[String]) -> Vec<Option<GitBadge>> {
        let clean = lock(&self.git).clean;
        let none = vec![None; names.len()];
        let (Some(map), Address::Local(folder)) = (self.repos_shown(), folder) else {
            return none;
        };
        let folder = Path::new(folder);
        let Some(work_tree) = files_index::work_tree_of(folder) else {
            return none;
        };
        let (Some(status), Some(prefix)) = (
            map.status(&work_tree),
            files_index::relative_to(&work_tree, folder),
        ) else {
            return none;
        };
        names
            .iter()
            .map(|name| shown_badge(status.badge(&join_relative(&prefix, name)), clean))
            .collect()
    }

    /// Rows of the current version; the UI drops windows older than its newest delta.
    pub fn window(&self, key: &TabKey, first_row: u32, count: u32) -> Result<WindowDto, IpcError> {
        self.window_with(key, first_row, count, None, &[])
    }

    /// As `window`, also saying where `follow` is now, read under the same lock as the
    /// rows so the two agree, and with each row's cells for `columns` (Part II's ids).
    pub fn window_with(
        &self,
        key: &TabKey,
        first_row: u32,
        count: u32,
        follow: Option<EntryId>,
        columns: &[String],
    ) -> Result<WindowDto, IpcError> {
        let shared = self.tab(key)?;
        let (
            version,
            mut rows,
            drives,
            follow_row,
            (facts, details),
            (folder, is_bin),
            repo,
            paths,
        ) = {
            let mut entry = lock(&shared);
            let listing = &entry.session.listing;
            let rows = listing.window(first_row as usize, count as usize);
            // Created and accessed times come with the facts, read under the same lock, as
            // do the content search's matches.
            let facts: Vec<Option<EntryFacts>> = if columns.is_empty() {
                Vec::new()
            } else {
                rows.iter().map(|row| listing.facts(row.id)).collect()
            };
            let details: Vec<Option<String>> = if columns.iter().any(|id| id == "match") {
                rows.iter()
                    .map(|row| listing.found_detail(row.id).map(str::to_owned))
                    .collect()
            } else {
                vec![None; rows.len()]
            };
            let folder = matches!(entry.session.address, Address::Local(_))
                .then(|| entry.session.address.clone());
            let paths: Vec<Option<PathBuf>> = rows
                .iter()
                .map(|row| path_of_row(&entry, row.id, &row.name))
                .collect();
            let answer = (
                listing.version(),
                rows,
                entry.drives.clone(),
                follow.and_then(|id| listing.row_of(id)).map(self::count),
                (facts, details),
                (folder, entry.session.address == Address::Bin),
                entry.repos.clone().zip(entry.work_tree.clone()),
                paths,
            );
            // A screenful, not a whole folder read in one go.
            if count <= SHOWN_MAX {
                entry.shown = answer.1.iter().map(|row| row.id).collect();
            }
            answer
        };
        // Each row's git state, clean included (the Git column shows it); the row itself
        // carries a clean one only when `git.clean` marks clean entries.
        let states = git_states(repo, folder.as_ref(), &rows);
        let marks_clean = lock(&self.git).clean;
        for (row, &state) in rows.iter_mut().zip(&states) {
            row.git = shown_badge(state, marks_clean);
        }
        // After the tab's lock: a type the cache doesn't know yet asks the shell.
        for row in &mut rows {
            match drives.get(&row.name) {
                Some(drive) => {
                    row.type_name = files_vfs::kind_name(drive.kind).to_owned();
                    row.drive = Some(DriveColumns {
                        letter: drive.letter.to_string(),
                        total: drive.total,
                        free: drive.free,
                        percent_full: files_vfs::percent_full(drive.total, drive.free),
                        filesystem: drive.filesystem.clone(),
                    });
                }
                None => row.type_name = files_shell::type_name_of(&row.name, row.is_dir),
            }
        }
        // Still outside the lock: Dimensions reads picture headers.
        if !columns.is_empty() {
            let hashes = lock(&self.hashes).clone();
            for ((((row, facts), &git), path), detail) in rows
                .iter_mut()
                .zip(&facts)
                .zip(&states)
                .zip(&paths)
                .zip(&details)
            {
                let drive = drives.get(&row.name);
                let place = Place {
                    facts: facts.as_ref(),
                    path: path.as_deref(),
                    drive,
                    hashes: hashes.as_deref(),
                    git,
                    detail: detail.as_deref(),
                };
                row.values = columns
                    .iter()
                    .map(|id| self.cell(id, row, &place))
                    .collect();
            }
        }
        // An item in the bin isn't in the folder it came from: that goes only as its
        // Original location cell, so nothing in the window takes it for the item's place.
        if is_bin {
            for row in &mut rows {
                row.folder = None;
            }
        }
        Ok(WindowDto {
            version,
            first_row,
            rows,
            follow_row,
        })
    }

    /// Row `row`'s cell for column `id`; nothing for a column with nothing to show here
    /// (checksums and git until they're read, Books columns outside the shelf).
    fn cell(&self, id: &str, row: &Row, place: &Place<'_>) -> ColumnValue {
        use ColumnValue as V;
        let Place {
            facts,
            path,
            drive,
            hashes,
            git,
            detail,
        } = *place;
        if let Some(algo) = files_index::Algo::from_id(id) {
            return match (hashes, path, facts) {
                (Some(hashes), Some(path), Some(facts)) if !row.is_dir => hashes
                    .get(
                        &path.display().to_string(),
                        algo,
                        facts.size,
                        facts.modified_ms,
                    )
                    .map_or(V::None, |text| V::Text { text }),
                _ => V::None,
            };
        }
        if let Some(drive) = drive {
            return match id {
                "size" => V::Amount { bytes: drive.total },
                "free" => V::Amount { bytes: drive.free },
                "full" => V::Percent {
                    percent: files_vfs::percent_full(drive.total, drive.free),
                },
                "fs" => V::Text {
                    text: drive.filesystem.clone(),
                },
                "type" => V::Text {
                    text: row.type_name.clone(),
                },
                _ => V::None,
            };
        }
        match id {
            "size" => row.size.map_or(V::None, |bytes| V::Amount { bytes }),
            "type" => V::Text {
                text: row.type_name.clone(),
            },
            "modified" => V::Date {
                ms: row.modified_ms,
            },
            "created" => facts.map_or(V::None, |f| V::Date { ms: f.created_ms }),
            "accessed" => facts.map_or(V::None, |f| V::Date { ms: f.accessed_ms }),
            "attr" => V::Text {
                text: files_vfs::attr_letters(row.attributes),
            },
            "git" => git.map_or(V::None, |badge| V::Badge { badge }),
            "ext" if !row.is_dir => row
                .name
                .rsplit_once('.')
                .map_or(V::None, |(_, ext)| V::Text {
                    text: ext.to_owned(),
                }),
            "path" => path.map_or(V::None, |path| V::Text {
                text: path.display().to_string(),
            }),
            // A search result's own folder (Part II's search columns).
            "folder" => path
                .and_then(Path::parent)
                .map_or(V::None, |folder| V::Text {
                    text: folder.display().to_string(),
                }),
            "match" => detail.map_or(V::None, |text| V::Text {
                text: text.to_owned(),
            }),
            // An item in the Recycle Bin: the folder it was deleted from, and when.
            "origin" => row.folder.as_ref().map_or(V::None, |folder| V::Text {
                text: folder.clone(),
            }),
            "deleted" => facts.map_or(V::None, |f| V::Date { ms: f.created_ms }),
            // The Books shelf's columns: how far the book is read, and what it says it is.
            "progress" => path
                .and_then(|p| self.shelf.progress(p))
                .map_or(V::None, |percent| V::Percent { percent }),
            "title" | "author" => match (path, facts) {
                (Some(path), Some(facts)) if !row.is_dir => self
                    .shelf
                    .meta(path, facts.size, facts.modified_ms)
                    .map_or(V::None, |(title, author)| {
                        let text = if id == "title" { title } else { author };
                        if text.is_empty() {
                            V::None
                        } else {
                            V::Text { text }
                        }
                    }),
                _ => V::None,
            },
            "dims" if !row.is_dir && files_vfs::is_picture(&row.name) => match (path, facts) {
                (Some(path), Some(facts)) => self
                    .picture_size(&path.display().to_string(), facts)
                    .map_or(V::None, |(width, height)| V::Dims { width, height }),
                _ => V::None,
            },
            _ => V::None,
        }
    }

    /// A picture's width and height, read from its header once per version of the file.
    fn picture_size(&self, path: &str, facts: &EntryFacts) -> Option<(u32, u32)> {
        let key = (path.to_owned(), facts.size, facts.modified_ms);
        if let Some(&known) = lock(&self.dims).get(&key) {
            return known;
        }
        let found = files_vfs::picture_dims(Path::new(path));
        let mut dims = lock(&self.dims);
        // SIMPLIFICATION: past the cap the whole cache starts again; a busy session reads
        // a few headers twice. Upgrade: least recently used eviction.
        if dims.len() >= DIMS_KEPT {
            dims.clear();
        }
        dims.insert(key, found);
        found
    }

    pub fn set_sort(&self, key: &TabKey, sort: SortSpec) -> Result<u64, IpcError> {
        self.change(key, |listing| listing.set_sort(sort))
    }

    /// Groups the tab's rows (DESIGN Part II), the date groups counted from now and the
    /// checksum groups from the checksums known.
    pub fn set_group(&self, key: &TabKey, group: GroupSpec) -> Result<u64, IpcError> {
        let shared = self.tab(key)?;
        let mut entry = lock(&shared);
        group_listing(&mut entry.session.listing, group);
        relabel(&mut entry);
        (entry.sink)(delta_of(&entry, false));
        Ok(entry.session.listing.version())
    }

    /// Uses `store` for the checksum columns and groups, in tabs open now and later.
    /// Where the Books shelf reads its books: `books.folder`, or Files' own.
    pub fn set_books_folder(&self, folder: PathBuf) {
        *lock(&self.shelf.folder) = folder;
    }

    /// The reading positions the Books shelf's Progress column reads.
    pub fn use_reading(&self, reading: Arc<crate::commands::readers::Reading>) {
        *lock(&self.shelf.reading) = Some(reading);
    }

    /// The Books shelf, whose keys the listings sort its columns by.
    pub fn shelf(&self) -> Arc<Shelf> {
        Arc::clone(&self.shelf)
    }

    pub fn use_hashes(&self, store: Arc<HashStore>) {
        *lock(&self.hashes) = Some(Arc::clone(&store));
        for shared in lock(&self.tabs).values() {
            lock(shared).hashes = Some(Arc::clone(&store));
        }
    }

    /// Checksums were read for files in `folder`: every tab showing it asks for its rows
    /// again, and a checksum grouping follows them.
    pub fn touch_folder(&self, folder: &Address) {
        let showing: Vec<_> = lock(&self.tabs).values().cloned().collect();
        for shared in showing {
            let mut entry = lock(&shared);
            if entry.session.address != *folder {
                continue;
            }
            relabel(&mut entry);
            entry.session.listing.touch();
            (entry.sink)(delta_of(&entry, false));
        }
    }

    /// The files whose checksums "Read the checksums" reads: the chosen ones, else every
    /// file shown. Folders are left out.
    pub fn files_to_hash(&self, key: &TabKey) -> Result<Vec<PathBuf>, IpcError> {
        let shared = self.tab(key)?;
        let entry = lock(&shared);
        if !matches!(
            &entry.session.address,
            Address::Local(_) | Address::Search(_)
        ) {
            return Err(IpcError::new(
                ErrorCode::Unsupported,
                "Checksums are read for a folder's files, not for drives.",
            ));
        }
        let listing = &entry.session.listing;
        let is_chosen = !listing.selection().is_following();
        let files = listing
            .window(0, usize::MAX)
            .into_iter()
            .filter(|row| row.group.is_none() && !row.is_dir && (!is_chosen || row.selected))
            .filter_map(|row| path_of_row(&entry, row.id, &row.name))
            .collect();
        Ok(files)
    }

    pub fn set_filter(&self, key: &TabKey, text: &str) -> Result<u64, IpcError> {
        self.change(key, |listing| listing.set_filter(text))
    }

    pub fn select(&self, key: &TabKey, change: SelectChange) -> Result<u64, IpcError> {
        let row = |r: u32| r as usize;
        self.change(key, |listing| match change {
            SelectChange::FollowCursor => listing.follow_cursor(),
            SelectChange::All => listing.select_all(),
            SelectChange::Clear => listing.select_none(),
            SelectChange::Keep { cursor } => listing.keep_cursor(cursor.map(row)),
            SelectChange::Toggle { row: at, cursor } => {
                listing.toggle_row(row(at), cursor.map(row));
            }
            SelectChange::Invert { cursor } => listing.invert_selection(cursor.map(row)),
            SelectChange::Range { from, to } => listing.select_rows(row(from), row(to)),
            SelectChange::Names { names } => listing.select_names(&names),
        })
    }

    /// Every folder the tab shows, as full paths: "Calculate sizes of all folders".
    pub fn folders_shown(&self, key: &TabKey) -> Result<Vec<PathBuf>, IpcError> {
        let shared = self.tab(key)?;
        let entry = lock(&shared);
        Ok(entry
            .session
            .listing
            .window(0, usize::MAX)
            .into_iter()
            .filter(|row| row.group.is_none() && row.is_dir)
            .filter_map(|row| path_of_row(&entry, row.id, &row.name))
            .collect())
    }

    /// A folder's counted size, shown in every tab showing its parent; `counted_ms` is when
    /// its walk began.
    pub fn set_folder_size(&self, folder: &Path, bytes: u64, counted_ms: i64) {
        let (Some(parent), Some(name)) = (folder.parent(), folder.file_name()) else {
            return;
        };
        let parent = Address::Local(parent.display().to_string());
        let name = name.to_string_lossy();
        let showing: Vec<_> = lock(&self.tabs).values().cloned().collect();
        for shared in showing {
            let mut entry = lock(&shared);
            let is_there = matches!(
                (&entry.session.address, &parent),
                (Address::Local(a), Address::Local(b)) if a.eq_ignore_ascii_case(b)
            );
            if is_there
                && entry
                    .session
                    .listing
                    .set_folder_size(&name, bytes, counted_ms)
            {
                (entry.sink)(delta_of(&entry, false));
            }
        }
    }

    /// The row showing `name` now, ignoring case; None when it isn't shown.
    pub fn row_of_name(&self, key: &TabKey, name: &str) -> Result<Option<u32>, IpcError> {
        let shared = self.tab(key)?;
        let entry = lock(&shared);
        Ok(entry
            .session
            .listing
            .find_row_by_name(name)
            .and_then(|row| u32::try_from(row).ok()))
    }

    /// What an operation on the tab acts on, as full paths: the chosen rows shown, or the
    /// entry under the cursor (`cursor`) while nothing is chosen. The id must come from
    /// the listing shown now (`generation`); drives in This PC aren't acted on.
    pub fn chosen(
        &self,
        key: &TabKey,
        generation: u64,
        cursor: Option<EntryId>,
    ) -> Result<Vec<PathBuf>, IpcError> {
        let shared = self.tab(key)?;
        let entry = lock(&shared);
        check_chosen(&entry, generation)?;
        // A server's rows have no path on this PC: said, instead of "Nothing is selected".
        if let Some(refused) = local_only_refusal(&entry.session.address) {
            return Err(refused);
        }
        let listing = &entry.session.listing;
        // By entry: a search result is in its own folder, not the tab's.
        Ok(listing
            .chosen_ids(cursor)
            .into_iter()
            .filter_map(|id| path_of_row(&entry, id, &listing.facts(id)?.name))
            .collect())
    }

    /// What a remote job acts on in a server's tab: its address, and the chosen rows'
    /// names (the cursor's while none is chosen).
    pub fn remote_chosen(
        &self,
        key: &TabKey,
        generation: u64,
        cursor: Option<EntryId>,
    ) -> Result<(Address, Vec<String>), IpcError> {
        let shared = self.tab(key)?;
        let entry = lock(&shared);
        check_chosen(&entry, generation)?;
        if local_only_refusal(&entry.session.address).is_none() {
            return Err(IpcError::new(
                ErrorCode::Unsupported,
                "That works on files on a server.",
            ));
        }
        let listing = &entry.session.listing;
        let names: Vec<String> = listing
            .chosen_ids(cursor)
            .into_iter()
            .filter_map(|id| Some(listing.facts(id)?.name))
            .collect();
        // A name a server sent that isn't one name would point elsewhere once joined to
        // the folder (review G24): refused, never acted on.
        if let Some(bad) = names.iter().find(|name| !files_net::is_one_name(name)) {
            return Err(IpcError::new(
                ErrorCode::Invalid,
                format!("“{bad}” isn't a single name, so Files won't act on it."),
            ));
        }
        Ok((entry.session.address.clone(), names))
    }

    /// What Restore acts on in the Recycle Bin's tab: the chosen items (or the cursor's
    /// while none is), each with its name and its own file in the bin.
    pub fn bin_chosen(
        &self,
        key: &TabKey,
        generation: u64,
        cursor: Option<EntryId>,
    ) -> Result<Vec<(String, String)>, IpcError> {
        let shared = self.tab(key)?;
        let entry = lock(&shared);
        if entry.session.address != Address::Bin {
            return Err(IpcError::new(
                ErrorCode::Unsupported,
                "Restore is for items in the Recycle Bin.",
            ));
        }
        let listing = &entry.session.listing;
        if listing.first_version() != generation {
            return Err(IpcError::new(
                ErrorCode::Busy,
                "The list changed before that could start. Try again.",
            )
            .retryable());
        }
        Ok(listing
            .chosen_ids(cursor)
            .into_iter()
            .filter_map(|id| {
                Some((
                    listing.facts(id)?.name,
                    listing.found_detail(id)?.to_owned(),
                ))
            })
            .collect())
    }

    /// What Extract acts on in a tab inside an archive: the chosen rows (the cursor's while
    /// none is), as paths inside; None when the tab isn't inside an archive.
    pub fn archive_chosen(
        &self,
        key: &TabKey,
        generation: u64,
        cursor: Option<EntryId>,
    ) -> Result<Option<ArchiveChosen>, IpcError> {
        let shared = self.tab(key)?;
        let entry = lock(&shared);
        let Address::Archive { file, inner } = &entry.session.address else {
            return Ok(None);
        };
        let listing = &entry.session.listing;
        if listing.first_version() != generation {
            return Err(IpcError::new(
                ErrorCode::Busy,
                "The list changed before that could start. Try again.",
            )
            .retryable());
        }
        let paths = listing
            .chosen_ids(cursor)
            .into_iter()
            .filter_map(|id| listing.facts(id))
            .map(|facts| {
                if inner.is_empty() {
                    facts.name
                } else {
                    format!(r"{inner}\{}", facts.name)
                }
            })
            .collect();
        Ok(Some(ArchiveChosen {
            file: file.clone(),
            base: inner.clone(),
            inner: paths,
        }))
    }

    /// The password given for the archive at `file` this session, if any.
    pub fn archive_password(&self, file: &str) -> Option<String> {
        lock(&self.passwords).get(&file.to_lowercase()).cloned()
    }

    /// How many items an operation on the tab acts on, and the one's name when there is
    /// one: what Del asks about, without listing a million paths.
    pub fn describe(
        &self,
        key: &TabKey,
        generation: u64,
        cursor: Option<EntryId>,
    ) -> Result<(u32, Option<String>), IpcError> {
        self.with_chosen(key, generation, |listing, _| {
            let chosen = listing.chosen_count(cursor);
            let name = (chosen == 1)
                .then(|| listing.chosen_names(cursor).pop())
                .flatten();
            (count(chosen), name)
        })
    }

    /// Reads the tab's listing for an operation: refused when the window's ids come
    /// from another listing than the one shown, or the tab is in This PC.
    fn with_chosen<T>(
        &self,
        key: &TabKey,
        generation: u64,
        read: impl FnOnce(&Listing, &Address) -> T,
    ) -> Result<T, IpcError> {
        let shared = self.tab(key)?;
        let entry = lock(&shared);
        check_chosen(&entry, generation)?;
        Ok(read(&entry.session.listing, &entry.session.address))
    }

    /// Reads the folder again with the same sort and filter; select_name, when given,
    /// is where the cursor goes once the read is done.
    pub fn refresh(&self, key: &TabKey, select_name: Option<String>) -> Result<PaneView, IpcError> {
        let shared = self.tab(key)?;
        let next = {
            let mut entry = lock(&shared);
            let old = &entry.session.listing;
            // The same sort, visibility and grouping, and here the same filter too.
            let filter = old.filter().to_owned();
            let mut fresh = old.fresh();
            if !filter.is_empty() {
                fresh.set_filter(&filter);
            }
            entry.session.listing = fresh;
            let next = begin_read(&mut entry)?;
            entry.select_name = select_name;
            next
        };
        spawn_read(&shared, next)
    }

    /// A folder opens in the pane, and so does an archive (B-18); a file opens in its
    /// program, one inside an archive from a copy outside it.
    pub fn entry_open(
        &self,
        key: &TabKey,
        id: EntryId,
        generation: u64,
        pictures_in_viewer: bool,
        texts_in_editor: bool,
    ) -> Result<OpenOutcome, IpcError> {
        let shared = self.tab(key)?;
        let (file, password) = {
            let mut entry = lock(&shared);
            let (target, is_dir) = entry_target(&entry, id, generation)?;
            // By its name: a .docx or .jar is a zip too, and opens in its own program.
            let archive = match &target {
                Address::Local(path) if !is_dir && files_archive::is_archive_name(path) => {
                    Some(Address::Archive {
                        file: path.clone(),
                        inner: String::new(),
                    })
                }
                _ => None,
            };
            if is_dir || archive.is_some() {
                entry.session.navigate(archive.unwrap_or(target));
                let next = begin_read(&mut entry)?;
                drop(entry);
                return Ok(OpenOutcome::Navigated {
                    view: spawn_read(&shared, next)?,
                });
            }
            // A file on a server is never handed to the shell as an address: it opens
            // through a local copy (Edit, Shift+F4), which refuses programs.
            if matches!(target, Address::Ssh { .. } | Address::Dav { .. }) {
                return Err(IpcError::new(
                    ErrorCode::Unsupported,
                    "A file on a server opens with Edit (Shift+F4), through a copy on this PC.",
                ));
            }
            let password = match &target {
                Address::Archive { file, .. } => {
                    lock(&entry.passwords).get(&file.to_lowercase()).cloned()
                }
                _ => None,
            };
            (target, password)
        };
        let path = match &file {
            Address::Archive { file, inner } => copy_out(file, inner, password.as_deref())?
                .display()
                .to_string(),
            other => other.display(),
        };
        // Programs and the viewer take plain paths, which would reach another file (B-19);
        // the editor reaches every name, as F3 does, so a name no program can open (nul.txt,
        // a.) opens there when Enter opens texts in the editor.
        let unreachable = crate::commands::ops::refuse_unreachable(
            &[PathBuf::from(&path)],
            crate::commands::ops::PROGRAMS_CANT_OPEN,
        );
        let is_text = Path::new(&path)
            .file_name()
            .is_some_and(|name| files_text::is_text_name(&name.to_string_lossy()));
        if texts_in_editor && (is_text || unreachable.is_err()) {
            return Ok(OpenOutcome::Text { path });
        }
        unreachable?;
        match opener_of(Path::new(&path), pictures_in_viewer) {
            Opener::Viewer => Ok(OpenOutcome::Picture { path }),
            Opener::PdfReader => Ok(OpenOutcome::Pdf { path }),
            Opener::BookReader => Ok(OpenOutcome::Book { path }),
            Opener::Windows => {
                launch(Path::new(&path))?;
                Ok(OpenOutcome::Launched)
            }
        }
    }

    /// Where a folder's row leads, without going there; None for a file. Ctrl+Enter and
    /// Shift+Enter open it in the other pane or a new tab.
    pub fn entry_place(
        &self,
        key: &TabKey,
        id: EntryId,
        generation: u64,
    ) -> Result<Option<String>, IpcError> {
        let shared = self.tab(key)?;
        let entry = lock(&shared);
        let (target, is_dir) = entry_target(&entry, id, generation)?;
        Ok(is_dir.then(|| target.display()))
    }

    /// A row's file, for its thumbnail: a file of a local folder, in the listing shown
    /// now. None for folders, drives and rows of another listing.
    pub fn thumb_target(&self, key: &TabKey, generation: u64, id: EntryId) -> Option<ThumbTarget> {
        let shared = self.tab(key).ok()?;
        let entry = lock(&shared);
        let listing = &entry.session.listing;
        if listing.first_version() != generation {
            return None;
        }
        let facts = listing.facts(id).filter(|facts| !facts.is_dir)?;
        Some(ThumbTarget {
            path: path_of_row(&entry, id, &facts.name)?,
            visible: entry.shown.contains(&id),
            facts,
        })
    }

    pub fn back(&self, key: &TabKey) -> Result<PaneView, IpcError> {
        self.step(key, PaneSession::back)
    }

    pub fn forward(&self, key: &TabKey) -> Result<PaneView, IpcError> {
        self.step(key, PaneSession::forward)
    }

    pub fn up(&self, key: &TabKey) -> Result<PaneView, IpcError> {
        self.step(key, PaneSession::up)
    }

    /// `[folders] hidden` and `system` changed: every open tab follows at once, and so do
    /// tabs opened later.
    pub fn set_visibility(&self, show_hidden: bool, show_system: bool) {
        *lock(&self.visibility) = (show_hidden, show_system);
        for shared in lock(&self.tabs).values() {
            let mut entry = lock(shared);
            if entry.session.listing.visibility() != (show_hidden, show_system) {
                entry
                    .session
                    .listing
                    .set_visibility(show_hidden, show_system);
                (entry.sink)(delta_of(&entry, false));
            }
        }
    }

    fn cancel_all(&self) {
        for shared in lock(&self.tabs).values() {
            lock(shared).cancel.store(true, Ordering::Relaxed);
        }
    }

    fn tab(&self, key: &TabKey) -> Result<Arc<Mutex<PaneEntry>>, IpcError> {
        lock(&self.tabs)
            .get(key)
            .cloned()
            .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "That pane isn't open."))
    }

    /// Changes the listing and announces it, so counts and the version stay in one stream.
    fn change(&self, key: &TabKey, edit: impl FnOnce(&mut Listing)) -> Result<u64, IpcError> {
        let shared = self.tab(key)?;
        let mut entry = lock(&shared);
        edit(&mut entry.session.listing);
        (entry.sink)(delta_of(&entry, false));
        Ok(entry.session.listing.version())
    }

    /// Back, forward or up; at the end of history or a root nothing changes.
    fn step(
        &self,
        key: &TabKey,
        go: fn(&mut PaneSession) -> Option<Address>,
    ) -> Result<PaneView, IpcError> {
        let shared = self.tab(key)?;
        let next = {
            let mut entry = lock(&shared);
            if go(&mut entry.session).is_none() {
                return Ok(view_of(&mut entry.session));
            }
            begin_read(&mut entry)?
        };
        spawn_read(&shared, next)
    }
}

/// Each open tab's thread watches its folder until told to stop; nothing else would.
impl Drop for Panes {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

/// What `spawn_read` needs to start the read `begin_read` prepared.
struct NextRead {
    /// The place and where in it, or None for This PC, whose rows are the drives.
    place: Option<(Arc<dyn files_vfs::Place>, Address)>,
    cancel: Arc<AtomicBool>,
    view: PaneView,
}

/// Stops the running read and prepares the next. The caller holds the tab's lock from
/// the moment it changes the session until this returns: if the old read's flag were
/// set later, under a second lock, the old read could slip a batch into the new
/// listing in between (final review C-1: 13 of 3,000 navigations).
fn begin_read(entry: &mut PaneEntry) -> Result<NextRead, IpcError> {
    entry.cancel.store(true, Ordering::Relaxed);
    let cancel = Arc::new(AtomicBool::new(false));
    entry.cancel = cancel.clone();
    entry.is_done = false;
    entry.error = None;
    entry.note = None;
    let view = view_of(&mut entry.session);
    entry.select_name = view.select_name.clone();
    entry.drives.clear();
    let place = match &entry.session.address {
        Address::Pc => None,
        Address::Search(id) => {
            let spec = entry.searches.get(id).ok_or_else(search_is_over)?;
            let place: Arc<dyn files_vfs::Place> = Arc::new(SearchPlace(spec));
            Some((place, entry.session.address.clone()))
        }
        // With the password given for it, if any: a 7z can hide its names behind one.
        Address::Archive { file, .. } => {
            let password = lock(&entry.passwords).get(&file.to_lowercase()).cloned();
            let place: Arc<dyn files_vfs::Place> = Arc::new(files_vfs::ArchivePlace::new(password));
            Some((place, entry.session.address.clone()))
        }
        Address::Bin => {
            let place: Arc<dyn files_vfs::Place> = Arc::new(crate::commands::bin::BinPlace);
            Some((place, Address::Bin))
        }
        Address::Captures => {
            let folder = lock(&entry.captures).clone();
            let place: Arc<dyn files_vfs::Place> = Arc::new(files_vfs::CapturesPlace::new(folder));
            Some((place, Address::Captures))
        }
        // From the live connection, or the words that Files connects only when asked.
        Address::Ssh { .. } | Address::Dav { .. } => {
            let place: Arc<dyn files_vfs::Place> =
                Arc::new(crate::commands::net::RemotePlace::new(entry.remote.clone()));
            Some((place, entry.session.address.clone()))
        }
        Address::Books => {
            let folder = lock(&entry.shelf.folder).clone();
            let place: Arc<dyn files_vfs::Place> = Arc::new(files_vfs::BooksPlace::new(folder));
            Some((place, Address::Books))
        }
        address => {
            let place = place_for(address).ok_or_else(|| {
                IpcError::new(
                    ErrorCode::Unsupported,
                    "That kind of place can't be listed yet.",
                )
            })?;
            Some((place, address.clone()))
        }
    };
    Ok(NextRead {
        place,
        cancel,
        view,
    })
}

/// Tabs whose reads tests hold back, by viewer ("window/tab"), and for how long: a test
/// that waits for its read to end passes however slow the read; one that waits for a
/// clock fails.
#[cfg(test)]
static SLOW_READS: Mutex<Vec<(String, Duration)>> = Mutex::new(Vec::new());

/// Starts the prepared read; called after the tab's lock is released. The thread then
/// keeps a folder live until the tab moves on or closes (its `cancel` is set).
fn spawn_read(shared: &Arc<Mutex<PaneEntry>>, next: NextRead) -> Result<PaneView, IpcError> {
    let NextRead {
        place,
        cancel,
        view,
    } = next;
    #[cfg(test)]
    let held_back = {
        let viewer = lock(shared).viewer.clone();
        lock(&SLOW_READS)
            .iter()
            .find_map(|(slow, wait)| (*slow == viewer).then_some(*wait))
    };
    let shared = shared.clone();
    std::thread::Builder::new()
        .name("listing".into())
        .spawn(move || {
            #[cfg(test)]
            if let Some(wait) = held_back {
                std::thread::sleep(wait);
            }
            match place {
                Some((place, at)) => read_into(&shared, place.as_ref(), &at, &cancel),
                None => read_pc(&shared, &cancel),
            }
        })?;
    Ok(view)
}

/// This PC: one row per drive, read once (F5 reads them again).
fn read_pc(shared: &Mutex<PaneEntry>, cancel: &AtomicBool) {
    let drives = files_win::drives();
    let entries = files_vfs::pc_entries(&drives);
    let mut entry = lock(shared);
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    entry.drives = drives
        .into_iter()
        .map(|d| (files_vfs::drive_label(&d), d))
        .collect();
    // By letter, as Explorer lists drives, whatever their labels (final review M-19).
    entry.session.listing.set_name_key(files_vfs::pc_name_key);
    entry.session.listing.push_batch(&entries);
    entry.is_done = true;
    (entry.sink)(delta_of(&entry, false));
    entry.select_name = None;
}

fn read_into(
    shared: &Mutex<PaneEntry>,
    place: &dyn files_vfs::Place,
    at: &Address,
    cancel: &AtomicBool,
) {
    // SIMPLIFICATION: a batch that lands within 16 ms of the last delta waits for the next
    // batch or the end of the read, so a slow drive that pauses mid-folder shows those
    // rows late. Upgrade: a timer that flushes a pending delta after 16 ms.
    let mut last_sent: Option<Instant> = None;
    place.list(at, cancel, &mut |event| {
        // A change on disk rather than the read: the UI keeps its cursor on its entry.
        let is_live = matches!(event, ListingEvent::Changes(_) | ListingEvent::Replace(_));
        let is_replace = matches!(event, ListingEvent::Replace(_));
        let mut entry = lock(shared);
        // A newer read took over while this one waited for the lock.
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        match event {
            ListingEvent::Batch(batch) => {
                entry.session.listing.push_batch(&batch);
                if last_sent.is_some_and(|at| at.elapsed() < DELTA_EVERY) {
                    return;
                }
            }
            // Search results: each entry keeps the folder it was found in.
            ListingEvent::Found(found) => {
                entry.session.listing.push_found(found);
                if last_sent.is_some_and(|at| at.elapsed() < DELTA_EVERY) {
                    return;
                }
            }
            ListingEvent::Done => {
                entry.is_done = true;
                notice_repo(&mut entry);
                // Every entry is here now: a checksum grouping can say who has a twin.
                relabel(&mut entry);
            }
            ListingEvent::Failed(error) => {
                entry.is_done = true;
                entry.error = Some(error);
            }
            // Already gathered over 50 ms by the watch, so each goes out at once.
            ListingEvent::Changes(changes) => {
                // A change on disk never moves the cursor to a name the read looked for.
                entry.select_name = None;
                // A .git made or removed moves the work tree; nothing else does, so the
                // folders above aren't looked through again on every change.
                let moves_work_tree = touches_git(&changes);
                // Every change applies; `|=` doesn't stop at the first that changed something.
                let mut changed = false;
                for change in changes {
                    changed |= entry.session.listing.apply(change);
                }
                if !changed {
                    return;
                }
                if moves_work_tree {
                    notice_repo(&mut entry);
                }
                // A changed file's kept checksum no longer applies; a new one has none.
                relabel(&mut entry);
            }
            ListingEvent::Replace(entries) => {
                if !entry.session.listing.replace_all(entries) {
                    return;
                }
                notice_repo(&mut entry);
                relabel(&mut entry);
            }
            // Logged, and shown under the list with the listing it is about.
            ListingEvent::Note(note) => {
                tracing::warn!(folder = %at.display(), "{note}");
                entry.note = Some(note);
            }
        }
        last_sent = Some(Instant::now());
        // Sent under the tab's lock, so a tab's deltas always arrive in version order.
        let delta = delta_of(&entry, is_live);
        let is_found = delta.select_row.is_some();
        (entry.sink)(delta);
        // Once a delta carried select_row, later ones must not move the cursor back. A
        // server's cached rows are done before its own rows replace them, so a name only
        // those hold (one renamed or made there) is looked for until they arrive.
        if entry.is_done && (is_found || is_replace || entry.error.is_some()) {
            entry.select_name = None;
        }
    });
}

fn delta_of(entry: &PaneEntry, live: bool) -> ListingDelta {
    let listing = &entry.session.listing;
    let (folders, files, bytes) = listing.counts();
    ListingDelta {
        version: listing.version(),
        generation: listing.first_version(),
        total: count(listing.total()),
        rows_in_view: count(listing.rows_in_view()),
        folders,
        files,
        bytes,
        done: entry.is_done,
        error: entry.error.clone(),
        note: entry.note.clone(),
        // Only once every row is in: until then the folder's place can still move.
        select_row: entry
            .select_name
            .as_deref()
            .filter(|_| entry.is_done)
            .and_then(|name| listing.find_row_by_name(name))
            .map(count),
        live,
        selected: listing
            .selected_counts()
            .map(|(folders, files, bytes)| SelectedCounts {
                folders,
                files,
                bytes,
            }),
        git: entry
            .repos
            .as_deref()
            .zip(entry.work_tree.as_deref())
            .and_then(|(map, work_tree)| git_line(map, work_tree)),
    }
}

fn view_of(session: &mut PaneSession) -> PaneView {
    PaneView {
        address: session.address.display(),
        can_back: session.can_back(),
        can_forward: session.can_forward(),
        can_up: session.address.parent().is_some(),
        select_name: session.take_select_name(),
        generation: session.listing.first_version(),
        filter: session.listing.filter().to_owned(),
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// async: off the window's main thread (DESIGN 6.1); every one of these can touch disk.

// Each command also gets the window that called it (Tauri passes it; the UI doesn't),
// which names the tab together with the tab id.

#[tauri::command(async)]
pub fn listing_open(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ListingOpenRequest,
    channel: Channel<ListingDelta>,
) -> Result<PaneView, IpcError> {
    let key = TabKey::of(&window, request.tab);
    state.panes.open(
        &key,
        &request.address,
        request.sort,
        request.group,
        move |delta| {
            if let Err(e) = channel.send(delta) {
                tracing::warn!(error = %e, "couldn't send a listing update to the window");
            }
        },
    )
}

/// The tab closed: its read and its quiet size count stop, and its listing is dropped.
#[tauri::command(async)]
pub fn listing_close(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: TabRequest,
) -> Result<(), IpcError> {
    let key = TabKey::of(&window, request.tab);
    state.size_walks.stop_quiet(&key);
    state.panes.close(&key);
    Ok(())
}

#[tauri::command(async)]
pub fn listing_window(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ListingWindowRequest,
) -> Result<WindowDto, IpcError> {
    let key = TabKey::of(&window, request.tab);
    // A checksum column shows the values kept in hashes.db.
    if request
        .columns
        .iter()
        .any(|id| files_index::Algo::from_id(id).is_some())
    {
        state.hash_store();
    }
    state.panes.window_with(
        &key,
        request.first_row,
        request.count,
        request.follow,
        &request.columns,
    )
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct RowOfNameRequest {
    pub tab: TabId,
    pub name: String,
}

/// Where `name` is in the tab's rows: a linked viewer's picture, for the cursor.
#[tauri::command(async)]
pub fn listing_row_of_name(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: RowOfNameRequest,
) -> Result<Option<u32>, IpcError> {
    state
        .panes
        .row_of_name(&TabKey::of(&window, request.tab), &request.name)
}

#[tauri::command(async)]
pub fn listing_set_group(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ListingGroupRequest,
) -> Result<VersionDto, IpcError> {
    let key = TabKey::of(&window, request.tab);
    if request.group.by.is_checksum() {
        state.hash_store();
    }
    let version = state.panes.set_group(&key, request.group)?;
    Ok(VersionDto { version })
}

#[tauri::command(async)]
pub fn listing_set_sort(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ListingSortRequest,
) -> Result<VersionDto, IpcError> {
    let key = TabKey::of(&window, request.tab);
    let version = state.panes.set_sort(&key, request.sort)?;
    Ok(VersionDto { version })
}

#[tauri::command(async)]
pub fn listing_set_filter(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ListingFilterRequest,
) -> Result<VersionDto, IpcError> {
    let key = TabKey::of(&window, request.tab);
    let version = state.panes.set_filter(&key, &request.text)?;
    Ok(VersionDto { version })
}

#[tauri::command(async)]
pub fn listing_select(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ListingSelectRequest,
) -> Result<VersionDto, IpcError> {
    let key = TabKey::of(&window, request.tab);
    let version = state.panes.select(&key, request.change)?;
    Ok(VersionDto { version })
}

#[tauri::command(async)]
pub fn listing_refresh(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ListingRefreshRequest,
) -> Result<PaneView, IpcError> {
    let key = TabKey::of(&window, request.tab);
    state.panes.refresh(&key, request.select_name)
}

/// Opens a file in its own program. A test never starts one: it gets an error naming the
/// file instead, so a test that reaches here by mistake fails rather than opening a window.
fn launch(path: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    return Err(std::io::Error::other(format!(
        "a test would have opened {} in its program",
        path.display()
    )));
    #[cfg(not(test))]
    files_win::shell_open(path)
}

#[tauri::command(async)]
pub fn entry_open(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: EntryOpenRequest,
) -> Result<OpenOutcome, IpcError> {
    let key = TabKey::of(&window, request.tab);
    let config = state.settings.config();
    let (in_viewer, in_editor) = (config.pictures.open_in_viewer, config.editor.enter);
    drop(config);
    match state.panes.entry_open(
        &key,
        request.entry,
        request.generation,
        in_viewer,
        in_editor,
    )? {
        OpenOutcome::Picture { path } => {
            crate::commands::viewer::open_viewer(
                window.app_handle(),
                Path::new(&path),
                Some(window.label()),
            );
            Ok(OpenOutcome::Launched)
        }
        OpenOutcome::Text { path } => {
            crate::commands::editor::open_in_editor(window.app_handle(), vec![path]);
            Ok(OpenOutcome::Launched)
        }
        OpenOutcome::Pdf { path } => {
            crate::commands::readers::open_reader(
                window.app_handle(),
                crate::commands::readers::ReaderKind::Pdf,
                Path::new(&path),
                Some(window.label()),
            );
            Ok(OpenOutcome::Launched)
        }
        OpenOutcome::Book { path } => {
            crate::commands::readers::open_reader(
                window.app_handle(),
                crate::commands::readers::ReaderKind::Book,
                Path::new(&path),
                Some(window.label()),
            );
            Ok(OpenOutcome::Launched)
        }
        outcome => Ok(outcome),
    }
}

#[tauri::command(async)]
pub fn entry_place(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: EntryOpenRequest,
) -> Result<Option<String>, IpcError> {
    let key = TabKey::of(&window, request.tab);
    state
        .panes
        .entry_place(&key, request.entry, request.generation)
}

/// A checksum or git grouping's labels again, from the checksums known now (Part II's
/// rule: twins need the same size and modified time) or the git state read last. Other
/// groupings are left as they are.
fn relabel(entry: &mut PaneEntry) {
    if entry.session.listing.group().0 == GroupBy::Git {
        relabel_git(entry);
        return;
    }
    let Some(algo) = crate::commands::index::algo_of(entry.session.listing.group().0) else {
        return;
    };
    let Some(store) = entry.hashes.clone() else {
        return;
    };
    if !matches!(entry.session.address, Address::Local(_)) {
        return;
    }
    let labels = crate::commands::index::checksum_labels(
        &entry.session.listing,
        &entry.session.address,
        algo,
        &store,
    );
    entry.session.listing.set_group_labels(labels);
}

/// A git grouping's labels from the state read last: every row "Not in git" outside a
/// repository (and while git state is hidden), none ("Not read yet") until a read lands.
fn relabel_git(entry: &mut PaneEntry) {
    let names = || {
        entry
            .session
            .listing
            .window(0, usize::MAX)
            .into_iter()
            .filter(|row| row.group.is_none())
            .map(|row| row.name)
    };
    let folder = local_folder(&entry.session.address);
    let labels: HashMap<String, files_vfs::GroupLabel> =
        match (&entry.repos, &entry.work_tree, folder) {
            (Some(map), Some(work_tree), Some(folder)) => {
                match (
                    map.status(work_tree),
                    files_index::relative_to(work_tree, &folder),
                ) {
                    (Some(status), Some(prefix)) => names()
                        .map(|name| {
                            let state = status.badge(&join_relative(&prefix, &name));
                            (name, git_group(state))
                        })
                        .collect(),
                    _ => HashMap::new(),
                }
            }
            _ if entry.is_done => names().map(|name| (name, git_group(None))).collect(),
            _ => HashMap::new(),
        };
    entry.session.listing.set_group_labels(labels);
}

/// An operation may act on the tab's chosen rows: they're of the listing shown now
/// (`generation`), and not This PC's drives.
fn check_chosen(entry: &PaneEntry, generation: u64) -> Result<(), IpcError> {
    if entry.session.listing.first_version() != generation {
        return Err(IpcError::new(
            ErrorCode::Busy,
            "The list changed before that could start. Try again.",
        )
        .retryable());
    }
    if matches!(entry.session.address, Address::Pc) {
        return Err(IpcError::new(
            ErrorCode::Unsupported,
            "Drives aren't copied, moved or deleted from This PC.",
        ));
    }
    if matches!(entry.session.address, Address::Archive { .. }) {
        return Err(IpcError::new(
            ErrorCode::Unsupported,
            "What is inside an archive can't be changed. Extract it first.",
        ));
    }
    if matches!(entry.session.address, Address::Bin) {
        return Err(IpcError::new(
            ErrorCode::Unsupported,
            "Items in the Recycle Bin are restored first: Restore is in their menu.",
        ));
    }
    Ok(())
}

/// A file inside an archive, copied out to Files' temporary folder so its program can open
/// it: each entry has a folder of its own there, and the copy's name is one Windows takes
/// whatever the archive called it.
//
// SIMPLIFICATION: copies stay until Windows clears its temporary folder; the program that
// opened one may still hold it when Files quits. Upgrade: clear copies older than a day.
/// Where files opened from inside archives are copied to: what's saved there is lost
/// to the archive, so the readers and the editor treat it as read-only.
pub(crate) fn archive_copies() -> PathBuf {
    std::env::temp_dir().join("Files").join("archive")
}

fn copy_out(file: &str, inner: &str, password: Option<&str>) -> Result<PathBuf, IpcError> {
    use std::hash::{Hash, Hasher};
    let archive = Path::new(file);
    let index = files_vfs::archive_index(archive, password)
        .map_err(|e| files_vfs::archive_error(archive, e))?;
    let mut hasher = std::hash::DefaultHasher::new();
    file.to_lowercase().hash(&mut hasher);
    inner.hash(&mut hasher);
    let folder = archive_copies().join(format!("{:016x}", hasher.finish()));
    std::fs::create_dir_all(&folder)?;
    let name = inner.rsplit('\\').next().unwrap_or(inner);
    let name = files_core::safe_name(name, files_core::SafeStyle::LookAlike);
    let (copy, mut out) = new_copy(&folder, &name)?;
    match index.extract_entry(inner, password, &mut out) {
        Ok(_) => {
            drop(out);
            // A downloaded archive's file stays "from the internet", as Explorer keeps it,
            // so Protected View and SmartScreen still look at the copy.
            if let Some(zone) = files_archive::zone_of(&files_win::verbatim(archive))
                && let Err(e) = files_archive::mark(&copy, &zone)
            {
                tracing::warn!("the Mark of the Web couldn't be kept on a copy: {e}");
            }
            Ok(copy)
        }
        Err(e) => {
            drop(out);
            let _ = std::fs::remove_file(&copy);
            Err(files_vfs::archive_error(archive, e))
        }
    }
}

/// How many names a copy out of an archive tries before it gives up.
const COPY_TRIES: u32 = 1000;

/// A new file named `name` in `folder`, or "name (2)" and on when an earlier copy is
/// there: that one may have been edited and saved in its program, so it is never emptied.
fn new_copy(folder: &Path, name: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    let (stem, ending) = match name.rfind('.') {
        Some(at) if at > 0 => name.split_at(at),
        _ => (name, ""),
    };
    for n in 1..=COPY_TRIES {
        let candidate = if n == 1 {
            name.to_owned()
        } else {
            format!("{stem} ({n}){ending}")
        };
        let path = folder.join(candidate);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
}

/// Why a command for files on this PC can't act in a server's folder, saying what does
/// (review F8); None anywhere else.
pub fn local_only_refusal(address: &Address) -> Option<IpcError> {
    matches!(address, Address::Ssh { .. } | Address::Dav { .. }).then(|| {
        IpcError::new(
            ErrorCode::Unsupported,
            "That works on files on this PC. In a server's folder, F7 copies and F8 moves \
             to the other pane, F2 renames, Del deletes and Shift+F4 edits.",
        )
    })
}

/// Where entry `id` named `name` is on disk: in the folder it was found in for a search
/// result, else in the tab's folder; None in This PC and in the Recycle Bin.
fn path_of_row(entry: &PaneEntry, id: EntryId, name: &str) -> Option<PathBuf> {
    // An item in the Recycle Bin is found in the folder it came from, but isn't there:
    // nothing may act on that path (something new could be there now).
    if matches!(entry.session.address, Address::Bin) {
        return None;
    }
    match (
        entry.session.listing.found_folder(id),
        &entry.session.address,
    ) {
        (Some(folder), _) => Some(folder.join(name)),
        (None, Address::Local(_)) => {
            Some(PathBuf::from(entry.session.address.join(name).display()))
        }
        _ => None,
    }
}

/// The folder a tab shows, when it is one on disk.
fn local_folder(address: &Address) -> Option<PathBuf> {
    match address {
        Address::Local(folder) => Some(PathBuf::from(folder)),
        _ => None,
    }
}

/// Finds the work tree holding the tab's folder, and tells the repository map which one
/// the tab shows now.
fn notice_repo(entry: &mut PaneEntry) {
    let Some(map) = entry.repos.clone() else {
        return;
    };
    let work_tree =
        local_folder(&entry.session.address).and_then(|folder| files_index::work_tree_of(&folder));
    if work_tree != entry.work_tree {
        map.show(&entry.viewer, work_tree.as_deref());
        entry.work_tree = work_tree;
    }
}

/// A change to an entry named `.git`: the folder may have become, or stopped being, the
/// top of a work tree. Other changes leave the work tree where it was found.
fn touches_git(changes: &[Change]) -> bool {
    let is_git = |name: &[u16]| String::from_utf16_lossy(name).eq_ignore_ascii_case(".git");
    changes.iter().any(|change| match change {
        Change::Upsert(entry) => is_git(&entry.name),
        Change::Removed(name) => is_git(name),
        Change::Renamed { from, to } => is_git(from) || is_git(&to.name),
    })
}

/// A closing tab stops its read and no longer holds its repository.
fn let_go(entry: &PaneEntry) {
    entry.cancel.store(true, Ordering::Relaxed);
    if let Some(map) = &entry.repos {
        map.show(&entry.viewer, None);
    }
}

/// `name` in the folder at `prefix` within a work tree ("" for its top).
fn join_relative(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}/{name}")
    }
}

/// A row's badge: a clean entry carries one only when `git.clean` marks them.
fn shown_badge(state: Option<GitBadge>, marks_clean: bool) -> Option<GitBadge> {
    state.filter(|&state| marks_clean || state != GitBadge::Clean)
}

/// The git state of each of `rows` in `folder`, from the last read of the repository the
/// tab shows; all None until one lands.
fn git_states(
    repo: Option<(Arc<RepoMap>, PathBuf)>,
    folder: Option<&Address>,
    rows: &[Row],
) -> Vec<Option<GitBadge>> {
    let found = repo
        .zip(folder.and_then(local_folder))
        .and_then(|((map, work_tree), folder)| {
            Some((
                map.status(&work_tree)?,
                files_index::relative_to(&work_tree, &folder)?,
            ))
        });
    let Some((status, prefix)) = found else {
        return vec![None; rows.len()];
    };
    rows.iter()
        .map(|row| {
            row.group
                .is_none()
                .then(|| status.badge(&join_relative(&prefix, &row.name)))
                .flatten()
        })
        .collect()
}

/// Groups `listing` as asked, its date groups counted from now in the local time zone.
fn group_listing(listing: &mut Listing, group: GroupSpec) {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        });
    // Each date read with its own day's offset (summer time stays summer time).
    let tz = Tz {
        offset_at: files_win::utc_offset_minutes_at,
    };
    listing.set_group(group.by, group.headers, now_ms, tz);
}

/// Where a row of the tab's listing leads, and whether it is a folder. The id must come
/// from the listing shown now: an older one could name something else (final review I-6).
fn entry_target(
    entry: &PaneEntry,
    id: EntryId,
    generation: u64,
) -> Result<(Address, bool), IpcError> {
    if entry.session.listing.first_version() != generation {
        return Err(IpcError::new(
            ErrorCode::Busy,
            "The list changed before that could open. Try again.",
        )
        .retryable());
    }
    if matches!(entry.session.address, Address::Bin) {
        return Err(IpcError::new(
            ErrorCode::Unsupported,
            "Restore it to open it: Restore is in its menu.",
        ));
    }
    let row =
        entry.session.listing.entry(id).ok_or_else(|| {
            IpcError::new(ErrorCode::NotFound, "That item is no longer in the list.")
        })?;
    // A drive's row in This PC is named by its label; it opens the drive's root.
    let target = match (
        entry.drives.get(&row.name),
        path_of_row(entry, id, &row.name),
    ) {
        (Some(drive), _) => Address::parse(&format!(r"{}:\", drive.letter))
            .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?,
        // A search result opens where it really is.
        (None, Some(path)) => Address::Local(path.display().to_string()),
        (None, None) => entry.session.address.join(&row.name),
    };
    Ok((target, row.is_dir))
}

#[tauri::command(async)]
pub fn pane_back(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: TabRequest,
) -> Result<PaneView, IpcError> {
    state.panes.back(&TabKey::of(&window, request.tab))
}

#[tauri::command(async)]
pub fn pane_forward(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: TabRequest,
) -> Result<PaneView, IpcError> {
    state.panes.forward(&TabKey::of(&window, request.tab))
}

#[tauri::command(async)]
pub fn pane_up(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: TabRequest,
) -> Result<PaneView, IpcError> {
    state.panes.up(&TabKey::of(&window, request.tab))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    #[test]
    fn this_pc_only_commands_say_what_works_in_a_remote_folder() {
        let at = Address::parse("ssh://me@box.lan/srv").unwrap();
        let refused = local_only_refusal(&at).expect("a remote folder is refused");
        assert_eq!(refused.code, ErrorCode::Unsupported);
        for words in ["F7", "F8", "F2", "Del"] {
            assert!(refused.message.contains(words), "{}", refused.message);
        }
        let dav = Address::parse("https://dav.example.com/docs").unwrap();
        assert!(local_only_refusal(&dav).is_some());
        assert!(local_only_refusal(&Address::parse(r"C:\x").unwrap()).is_none());
    }

    /// Tab `n` of the main window.
    fn tab(n: u32) -> TabKey {
        TabKey {
            window: "main".into(),
            tab: TabId(n),
        }
    }

    fn open(panes: &Panes, key: &TabKey, address: &str) -> mpsc::Receiver<ListingDelta> {
        let (tx, rx) = mpsc::channel();
        panes
            .open(key, address, None, None, move |delta| {
                let _ = tx.send(delta);
            })
            .unwrap();
        rx
    }

    fn folder_with(names: &[&str]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for n in names {
            std::fs::write(d.path().join(n), "x").unwrap();
        }
        d
    }

    #[test]
    fn a_tab_groups_with_header_rows_and_keeps_them_after_a_refresh() {
        let d = folder_with(&["a.txt", "b.txt"]);
        std::fs::create_dir(d.path().join("sub")).unwrap();
        let panes = Panes::default();
        let by_size = GroupSpec {
            by: GroupBy::Size,
            headers: true,
        };
        let (tx, rx) = mpsc::channel();
        panes
            .open(
                &tab(1),
                &d.path().display().to_string(),
                None,
                Some(by_size),
                move |delta| {
                    let _ = tx.send(delta);
                },
            )
            .unwrap();
        assert_eq!(last(&rx).rows_in_view, 5, "two headers, three entries");
        let shown = |panes: &Panes| {
            panes
                .window(&tab(1), 0, 10)
                .unwrap()
                .rows
                .into_iter()
                .map(|r| r.group.map_or(r.name, |g| format!("[{}]", g.title)))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shown(&panes),
            ["[Folders]", "sub", "[Tiny]", "a.txt", "b.txt"]
        );
        // F5 reads the folder again, grouped the same way.
        panes.refresh(&tab(1), None).unwrap();
        assert_eq!(last(&rx).rows_in_view, 5);
        panes
            .set_group(
                &tab(1),
                GroupSpec {
                    by: GroupBy::None,
                    headers: true,
                },
            )
            .unwrap();
        assert_eq!(shown(&panes), ["sub", "a.txt", "b.txt"]);
    }

    #[test]
    fn a_window_carries_the_cells_of_the_columns_asked_for() {
        let d = folder_with(&["notes.txt"]);
        // A PNG header naming 640 x 480 is all the Dimensions column reads.
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&640u32.to_be_bytes());
        png.extend_from_slice(&480u32.to_be_bytes());
        png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
        std::fs::write(d.path().join("pic.png"), &png).unwrap();
        let panes = Panes::default();
        last(&open(&panes, &tab(1), &d.path().display().to_string()));
        let columns: Vec<String> = [
            "size", "type", "attr", "ext", "dims", "created", "path", "sha256", "nope",
        ]
        .map(String::from)
        .to_vec();
        let rows = panes
            .window_with(&tab(1), 0, 10, None, &columns)
            .unwrap()
            .rows;
        let pic = rows.iter().find(|r| r.name == "pic.png").unwrap();
        assert_eq!(pic.values.len(), columns.len());
        assert_eq!(
            pic.values[0],
            ColumnValue::Amount {
                bytes: png.len() as u64
            }
        );
        assert!(matches!(&pic.values[1], ColumnValue::Text { text } if !text.is_empty()));
        assert!(matches!(&pic.values[2], ColumnValue::Text { text } if text.contains('A')));
        assert_eq!(pic.values[3], ColumnValue::Text { text: "png".into() });
        assert_eq!(
            pic.values[4],
            ColumnValue::Dims {
                width: 640,
                height: 480
            }
        );
        assert!(matches!(pic.values[5], ColumnValue::Date { ms } if ms > 0));
        match &pic.values[6] {
            ColumnValue::Text { text } => assert_eq!(
                std::fs::canonicalize(text).unwrap(),
                std::fs::canonicalize(d.path().join("pic.png")).unwrap()
            ),
            other => panic!("path: {other:?}"),
        }
        // Checksums are read in Task 5.5; an unknown column has nothing.
        assert_eq!(pic.values[7], ColumnValue::None);
        assert_eq!(pic.values[8], ColumnValue::None);
        let notes = rows.iter().find(|r| r.name == "notes.txt").unwrap();
        assert_eq!(notes.values[4], ColumnValue::None, "not a picture");
        // Asking for no columns sends no cells.
        let plain = panes.window(&tab(1), 0, 10).unwrap().rows;
        assert!(plain.iter().all(|r| r.values.is_empty()));
    }

    #[test]
    fn a_thumbnail_comes_only_from_a_file_of_the_listing_shown() {
        let d = folder_with(&["a.png", "b.txt"]);
        std::fs::create_dir(d.path().join("sub")).unwrap();
        let panes = Panes::default();
        let done = last(&open(&panes, &tab(1), &d.path().display().to_string()));
        let rows = panes.window(&tab(1), 0, 10).unwrap().rows;
        let id = |name: &str| rows.iter().find(|r| r.name == name).unwrap().id;
        let target = panes
            .thumb_target(&tab(1), done.generation, id("a.png"))
            .unwrap();
        assert_eq!(
            std::fs::canonicalize(&target.path).unwrap(),
            std::fs::canonicalize(d.path().join("a.png")).unwrap()
        );
        assert_eq!(target.facts.size, 1);
        assert!(target.visible, "its row was in the window asked for");
        assert!(
            panes
                .thumb_target(&tab(1), done.generation, id("sub"))
                .is_none(),
            "folders keep their icons"
        );
        assert!(
            panes
                .thumb_target(&tab(1), done.generation + 1, id("a.png"))
                .is_none(),
            "another listing's ids name nothing"
        );
        // Scrolled so only the first row (the folder) shows: still served, behind.
        panes.window(&tab(1), 0, 1).unwrap();
        let behind = panes
            .thumb_target(&tab(1), done.generation, id("b.txt"))
            .unwrap();
        assert!(!behind.visible);
    }

    #[test]
    fn closing_a_tab_forgets_it() {
        let d = folder_with(&["a.txt"]);
        let panes = Panes::default();
        last(&open(&panes, &tab(1), &d.path().display().to_string()));
        panes.close(&tab(1));
        let e = panes.window(&tab(1), 0, 10).unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound);
        // A tab closed twice (a remount, a window closing) is not an error.
        panes.close(&tab(1));
    }

    #[test]
    fn each_window_has_its_own_tab_ids() {
        let a = folder_with(&["a.txt"]);
        let b = folder_with(&["b.txt", "c.txt"]);
        let panes = Panes::default();
        let other = TabKey {
            window: "files-2".into(),
            tab: TabId(1),
        };
        last(&open(&panes, &tab(1), &a.path().display().to_string()));
        last(&open(&panes, &other, &b.path().display().to_string()));
        assert_eq!(panes.window(&tab(1), 0, 10).unwrap().rows.len(), 1);
        assert_eq!(panes.window(&other, 0, 10).unwrap().rows.len(), 2);
        panes.close_window("files-2");
        assert!(panes.window(&other, 0, 10).is_err());
        assert!(panes.window(&tab(1), 0, 10).is_ok());
    }

    /// How long a test waits for a read or a change to reach the tab: generous, since a
    /// loaded machine (a CI runner) is slow, and passing tests never wait it out.
    const WAIT: Duration = Duration::from_secs(30);

    /// The delta that ends the read.
    fn last(rx: &mpsc::Receiver<ListingDelta>) -> ListingDelta {
        let until = Instant::now() + WAIT;
        loop {
            let delta = rx
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .expect("the read ends");
            if delta.done {
                return delta;
            }
        }
    }

    /// A zip in `dir` holding docs\pic.png and readme.txt; encrypted with `password` (AES).
    fn zip_in(dir: &Path, password: Option<&str>) -> PathBuf {
        use std::io::Write as _;
        let path = dir.join("pack.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let plain = zip::write::SimpleFileOptions::default();
        for (name, data) in [
            ("docs/pic.png", b"not really a png".as_slice()),
            ("readme.txt", b"hello"),
        ] {
            match password {
                Some(password) => writer
                    .start_file(
                        name,
                        plain.with_aes_encryption(zip::AesMode::Aes256, password),
                    )
                    .unwrap(),
                None => writer.start_file(name, plain).unwrap(),
            }
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
        path
    }

    /// The id of the row named `name` in tab 1's listing.
    fn row_id(panes: &Panes, name: &str) -> EntryId {
        panes
            .window(&tab(1), 0, 50)
            .unwrap()
            .rows
            .into_iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("no row {name}"))
            .id
    }

    #[test]
    fn an_archive_opens_as_a_folder_and_its_files_open_from_a_copy() {
        let d = tempfile::tempdir().unwrap();
        let zip = zip_in(d.path(), None);
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let generation = last(&rx).generation;
        // Enter on the zip goes inside it.
        let outcome = panes
            .entry_open(&tab(1), row_id(&panes, "pack.zip"), generation, true, false)
            .unwrap();
        let OpenOutcome::Navigated { view } = outcome else {
            panic!("an archive opens as a folder");
        };
        assert_eq!(view.address, format!("zip://{}|", zip.display()));
        let generation = last(&rx).generation;
        let mut names: Vec<String> = panes
            .window(&tab(1), 0, 50)
            .unwrap()
            .rows
            .into_iter()
            .map(|r| r.name)
            .collect();
        names.sort();
        assert_eq!(names, ["docs", "readme.txt"]);
        // A folder inside opens as one too.
        panes
            .entry_open(&tab(1), row_id(&panes, "docs"), generation, true, false)
            .unwrap();
        let generation = last(&rx).generation;
        // A file inside opens from a copy outside the archive (a picture, so nothing runs here).
        let OpenOutcome::Picture { path } = panes
            .entry_open(&tab(1), row_id(&panes, "pic.png"), generation, true, false)
            .unwrap()
        else {
            panic!("a picture inside opens in the viewer");
        };
        assert!(Path::new(&path).is_absolute(), "{path}");
        assert!(path.ends_with("pic.png"), "{path}");
        assert_eq!(std::fs::read(&path).unwrap(), b"not really a png");
        // Nothing inside an archive is a file on disk the operations could change.
        assert!(
            panes
                .chosen(&tab(1), generation, Some(row_id(&panes, "pic.png")))
                .is_err()
        );
        panes.close(&tab(1));
    }

    #[test]
    fn a_pdf_opens_in_files_reader_while_pictures_and_pdfs_open_in_files() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("manual.PDF"), b"%PDF-1.7").unwrap();
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let generation = last(&rx).generation;
        let OpenOutcome::Pdf { path } = panes
            .entry_open(
                &tab(1),
                row_id(&panes, "manual.PDF"),
                generation,
                true,
                true,
            )
            .unwrap()
        else {
            panic!("a PDF opens in Files' reader");
        };
        assert_eq!(Path::new(&path), d.path().join("manual.PDF"));
        panes.close(&tab(1));
    }

    #[test]
    fn shelf_shows_progress_from_reading_store() {
        use crate::commands::readers::Reading;
        let d = tempfile::tempdir().unwrap();
        let container: &[u8] = br#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#;
        let opf: &[u8] = br#"<package xmlns="http://www.idpf.org/2007/opf"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>The Quiet Town</dc:title><dc:creator>A. Writer</dc:creator></metadata></package>"#;
        let novel = crate::protocols::tests::epub_in(
            d.path(),
            &[
                ("mimetype", b"application/epub+zip"),
                ("META-INF/container.xml", container),
                ("OEBPS/content.opf", opf),
            ],
        );
        std::fs::write(d.path().join("notes.txt"), "not a book").unwrap();
        let reading = Arc::new(Reading::new(
            files_settings::ReadingStore::default(),
            std::time::Duration::from_secs(60),
            |_: &files_settings::ReadingStore| {},
        ));
        let pos = files_settings::BookPos {
            cfi: "epubcfi(/6/4!/4/2/1:0)".to_owned(),
            progress: 0.62,
        };
        reading.set_book(&novel, pos, 1_000);
        let panes = Panes::default();
        panes.use_reading(Arc::clone(&reading));
        panes.set_books_folder(d.path().to_path_buf());
        let rx = open(&panes, &tab(1), "books://Books");
        let done = last(&rx);
        let columns = ["progress", "title", "author", "server"].map(str::to_owned);
        let rows = panes
            .window_with(&tab(1), 0, done.rows_in_view, None, &columns)
            .unwrap()
            .rows;
        // A book on the shelf opens as itself, from where it is.
        let opened = rows
            .first()
            .map(|r| panes.entry_open(&tab(1), r.id, done.generation, true, true));
        panes.close(&tab(1));
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["novel.epub"], "books only");
        let values = &rows[0].values;
        assert!(
            matches!(values[0], ColumnValue::Percent { percent: 62 }),
            "{values:?}"
        );
        assert!(matches!(&values[1], ColumnValue::Text { text } if text == "The Quiet Town"));
        assert!(matches!(&values[2], ColumnValue::Text { text } if text == "A. Writer"));
        // The books' server isn't set up yet (Q-4).
        assert!(matches!(values[3], ColumnValue::None));
        let Some(Ok(OpenOutcome::Book { path })) = opened else {
            panic!("the shelf's book opens in the books reader: {opened:?}");
        };
        assert_eq!(Path::new(&path), novel);
    }

    #[test]
    fn books_open_in_files_reader_from_any_pane() {
        let d = tempfile::tempdir().unwrap();
        for name in [
            "novel.EPUB",
            "comic.cbz",
            "old.mobi",
            "kindle.azw3",
            "tale.fb2",
        ] {
            std::fs::write(d.path().join(name), b"a book").unwrap();
        }
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let generation = last(&rx).generation;
        for name in [
            "novel.EPUB",
            "comic.cbz",
            "old.mobi",
            "kindle.azw3",
            "tale.fb2",
        ] {
            let opened = panes
                .entry_open(&tab(1), row_id(&panes, name), generation, true, true)
                .unwrap();
            let OpenOutcome::Book { path } = opened else {
                panic!("{name} opens in Files' books reader");
            };
            assert_eq!(Path::new(&path), d.path().join(name));
        }
        panes.close(&tab(1));
    }

    #[test]
    fn books_follow_the_viewer_switch_as_pictures_and_pdfs_do() {
        // On: Files' viewer and readers. (Off launches Windows' program, which a test
        // never does: only the choice is checked.)
        let cases = [
            ("photo.JPG", Opener::Viewer),
            ("manual.pdf", Opener::PdfReader),
            ("novel.epub", Opener::BookReader),
            ("kindle.azw3", Opener::BookReader),
            ("notes.txt", Opener::Windows),
        ];
        for (name, on) in cases {
            assert_eq!(opener_of(Path::new(name), true), on, "{name}");
            // Off, every one of them goes to the program Windows gives it.
            assert_eq!(opener_of(Path::new(name), false), Opener::Windows, "{name}");
        }
    }

    #[test]
    fn a_file_opened_from_a_downloaded_archive_keeps_its_mark() {
        // Explorer keeps a downloaded zip's Mark of the Web on what it opens from it, so
        // Protected View and SmartScreen still look at the copy.
        let d = tempfile::tempdir().unwrap();
        let zip = zip_in(d.path(), None);
        let zone = "[ZoneTransfer]\r\nZoneId=3\r\n";
        std::fs::write(format!("{}:Zone.Identifier", zip.display()), zone).unwrap();
        let copy = copy_out(&zip.display().to_string(), "readme.txt", None).unwrap();
        let marked = format!("{}:Zone.Identifier", copy.display());
        assert_eq!(std::fs::read_to_string(marked).unwrap(), zone);
    }

    #[test]
    fn opening_a_file_from_an_archive_again_keeps_the_first_copy() {
        // The first copy may have been edited and saved in its program; opening the entry
        // again gives a copy of its own and leaves that one as it is.
        let d = tempfile::tempdir().unwrap();
        let zip = zip_in(d.path(), None);
        let file = zip.display().to_string();
        let first = copy_out(&file, "readme.txt", None).unwrap();
        std::fs::write(&first, "edited in its program").unwrap();
        let second = copy_out(&file, "readme.txt", None).unwrap();
        assert_ne!(first, second);
        assert_eq!(
            std::fs::read_to_string(&first).unwrap(),
            "edited in its program"
        );
        assert_eq!(std::fs::read(&second).unwrap(), b"hello");
    }

    #[test]
    fn entries_chosen_inside_an_archive_name_their_paths_inside() {
        let d = tempfile::tempdir().unwrap();
        let zip = zip_in(d.path(), None);
        let panes = Panes::default();
        // A folder pane isn't inside an archive.
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let generation = last(&rx).generation;
        assert_eq!(
            panes.archive_chosen(&tab(1), generation, None).unwrap(),
            None
        );
        // At the archive's top: the cursor's row while nothing is chosen.
        let rx = open(&panes, &tab(1), &format!("zip://{}|", zip.display()));
        let generation = last(&rx).generation;
        let docs = row_id(&panes, "docs");
        assert_eq!(
            panes
                .archive_chosen(&tab(1), generation, Some(docs))
                .unwrap(),
            Some(ArchiveChosen {
                file: zip.display().to_string(),
                base: String::new(),
                inner: vec!["docs".to_owned()],
            })
        );
        // In a folder inside, named from the top.
        let rx = open(&panes, &tab(1), &format!("zip://{}|docs", zip.display()));
        let generation = last(&rx).generation;
        let pic = row_id(&panes, "pic.png");
        let chosen = panes
            .archive_chosen(&tab(1), generation, Some(pic))
            .unwrap()
            .unwrap();
        assert_eq!(
            (chosen.base.as_str(), chosen.inner),
            ("docs", vec![r"docs\pic.png".to_owned()])
        );
        // A listing replaced since is refused, as for any operation.
        assert!(
            panes
                .archive_chosen(&tab(1), generation + 99, Some(pic))
                .is_err()
        );
        // The password given for it is kept for the extraction too.
        assert_eq!(panes.archive_password(&zip.display().to_string()), None);
        panes.set_archive_password(&zip.display().to_string().to_uppercase(), "pw".into());
        assert_eq!(
            panes
                .archive_password(&zip.display().to_string())
                .as_deref(),
            Some("pw")
        );
        panes.close(&tab(1));
    }

    #[test]
    fn an_encrypted_entry_asks_for_the_password_and_then_opens() {
        let d = tempfile::tempdir().unwrap();
        let zip = zip_in(d.path(), Some("right"));
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &format!("zip://{}|docs", zip.display()));
        let generation = last(&rx).generation;
        let pic = row_id(&panes, "pic.png");
        let asked = panes
            .entry_open(&tab(1), pic, generation, true, false)
            .unwrap_err();
        assert_eq!(asked.code, ErrorCode::NeedsPassword);
        assert_eq!(asked.message, "pack.zip needs a password.");
        panes.set_archive_password(&zip.display().to_string(), "wrong".to_owned());
        let wrong = panes
            .entry_open(&tab(1), pic, generation, true, false)
            .unwrap_err();
        assert_eq!(wrong.message, "Wrong password for pack.zip.");
        panes.set_archive_password(&zip.display().to_string(), "right".to_owned());
        let OpenOutcome::Picture { path } = panes
            .entry_open(&tab(1), pic, generation, true, false)
            .unwrap()
        else {
            panic!("the right password opens it");
        };
        assert_eq!(std::fs::read(path).unwrap(), b"not really a png");
        panes.close(&tab(1));
    }

    #[test]
    fn a_contents_search_lists_files_with_their_first_match() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("a")).unwrap();
        std::fs::write(
            d.path().join("a").join("notes.txt"),
            "first\nthe needle line\nneedle again\n",
        )
        .unwrap();
        std::fs::write(d.path().join("other.txt"), "nothing here\n").unwrap();
        let panes = Panes::default();
        let query = files_index::ContentQuery {
            text: "needle".to_owned(),
            ..files_index::ContentQuery::default()
        };
        let id = panes
            .searches()
            .add(crate::commands::search::SearchSpec::under(
                d.path(),
                crate::commands::search::SearchQuery::Contents(query),
                files_index::Visible::default(),
            ));
        let rx = open(&panes, &tab(1), &format!("search://{id}"));
        assert_eq!(last(&rx).total, 1);
        let rows = panes
            .window_with(
                &tab(1),
                0,
                10,
                None,
                &["match".to_owned(), "folder".to_owned()],
            )
            .unwrap()
            .rows;
        assert_eq!(rows[0].name, "notes.txt");
        assert_eq!(
            rows[0].values,
            [
                ColumnValue::Text {
                    text: "2: the needle line".to_owned()
                },
                ColumnValue::Text {
                    text: d.path().join("a").display().to_string()
                },
            ]
        );
        panes.close(&tab(1));
    }

    /// Puts a recycled file back when dropped, if it isn't back yet, so a failing test
    /// leaves nothing in the Recycle Bin.
    struct BackOnDrop {
        file: PathBuf,
        id: String,
    }

    impl Drop for BackOnDrop {
        fn drop(&mut self) {
            if !self.file.exists() {
                let _ = files_shell::restore_from_bin(&self.id);
            }
        }
    }

    #[test]
    fn the_bin_lists_where_items_were_and_restores_them() {
        let _com = files_win::ComApartment::enter();
        let d = tempfile::tempdir().unwrap();
        let name = format!("files-bin-pane-{}.txt", std::process::id());
        let file = d.path().join(&name);
        std::fs::write(&file, "pane").unwrap();
        let files_win::Recycled::Bin(item) = files_win::recycle(&file).unwrap() else {
            panic!("{name} didn't go to the bin");
        };
        let _back = BackOnDrop {
            file: file.clone(),
            id: item.in_bin.display().to_string(),
        };
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), "bin://Recycle Bin");
        let done = last(&rx);
        let columns = ["origin".to_owned(), "deleted".to_owned()];
        let rows = panes
            .window_with(&tab(1), 0, done.rows_in_view, None, &columns)
            .unwrap()
            .rows;
        let row = rows.iter().find(|r| r.name == name).cloned();
        let cursor = row.as_ref().map(|r| r.id);
        let copied = panes.chosen(&tab(1), done.generation, cursor);
        let opened = cursor.map(|at| panes.entry_open(&tab(1), at, done.generation, false, false));
        let restored =
            crate::commands::bin::restore_chosen(&panes, &tab(1), done.generation, cursor);
        panes.close(&tab(1));
        let row = row.expect("the recycled file is listed");
        // Where it came from goes as its cell only, never as its place.
        assert_eq!(row.folder, None);
        let ColumnValue::Text { text: origin } = &row.values[0] else {
            panic!("an item says where it was: {:?}", row.values);
        };
        // As the shell wrote it: compare the folders themselves (a temp path may be short).
        assert_eq!(
            std::fs::canonicalize(origin).unwrap(),
            std::fs::canonicalize(d.path()).unwrap()
        );
        let ColumnValue::Date { ms: deleted } = row.values[1] else {
            panic!("an item says when it was deleted: {:?}", row.values);
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        assert!((now_ms - deleted).abs() < 60_000, "deleted just now");
        // Restore is what the bin does; copying and opening wait until it's back.
        assert_eq!(copied.unwrap_err().code, ErrorCode::Unsupported);
        assert_eq!(opened.unwrap().unwrap_err().code, ErrorCode::Unsupported);
        let restored = restored.unwrap();
        assert_eq!((restored.restored, restored.problems.len()), (1, 0));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "pane");
    }

    #[test]
    fn a_place_s_note_shows_with_its_listing() {
        struct Noting;
        impl files_vfs::Place for Noting {
            fn list(
                &self,
                _at: &Address,
                _cancel: &AtomicBool,
                on_event: &mut dyn FnMut(ListingEvent),
            ) {
                on_event(ListingEvent::Note("Everything didn't answer.".to_owned()));
                on_event(ListingEvent::Done);
            }
            fn caps(&self, _at: &Address) -> files_vfs::PlaceCaps {
                files_vfs::PlaceCaps {
                    writable: false,
                    recycle_bin: false,
                    watch: false,
                }
            }
        }
        let d = folder_with(&["a.txt"]);
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        assert_eq!(last(&rx).note, None);
        let shared = panes.tab(&tab(1)).unwrap();
        read_into(
            &shared,
            &Noting,
            &Address::Search("1".to_owned()),
            &AtomicBool::new(false),
        );
        let noted = rx.try_iter().last().unwrap();
        assert_eq!(noted.note.as_deref(), Some("Everything didn't answer."));
        panes.close(&tab(1));
    }

    #[test]
    fn open_streams_deltas_and_serves_windows() {
        let d = tempfile::tempdir().unwrap();
        for n in ["b.txt", "a.txt"] {
            std::fs::write(d.path().join(n), "x").unwrap();
        }
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let done = last(&rx);
        assert_eq!((done.total, done.files, done.error.is_none()), (2, 2, true));
        let w = panes.window(&tab(1), 0, 10).unwrap();
        assert_eq!(
            w.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["a.txt", "b.txt"]
        );
    }

    /// Final review C-1: navigating while a read streams must never put the old folder's
    /// entries into the new listing. A timing stress test, so it needs a big folder:
    /// `$env:FILES_BIG_FOLDER = "$env:TEMP\files-100k"; cargo test -p files-desktop --lib
    /// navigating_during_a_read -- --ignored`
    #[test]
    #[ignore = "needs FILES_BIG_FOLDER (the make-big-folder output)"]
    fn navigating_during_a_read_never_mixes_folders() {
        let big = std::env::var("FILES_BIG_FOLDER").expect("set FILES_BIG_FOLDER");
        let empty = tempfile::tempdir().unwrap();
        let empty = empty.path().display().to_string();
        let panes = Panes::default();
        let mut mixed = Vec::new();
        for i in 0..3000u64 {
            let rx = open(&panes, &tab(1), &big);
            rx.recv().unwrap(); // the big read is streaming
            let wait = Instant::now();
            while wait.elapsed() < Duration::from_micros((i % 9) * 120) {}
            let done = last(&open(&panes, &tab(1), &empty));
            if done.total != 0 {
                mixed.push((i, done.total));
            }
        }
        assert!(
            mixed.is_empty(),
            "{} of 3000 navigations mixed folders, e.g. {:?}",
            mixed.len(),
            &mixed[..mixed.len().min(5)]
        );
    }

    #[test]
    fn this_pc_lists_the_drives_and_a_drive_opens_its_root() {
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), "pc://This PC");
        let done = last(&rx);
        assert!(done.total >= 1, "at least the system drive");
        let rows = panes.window(&tab(1), 0, 30).unwrap().rows;
        let c = rows.iter().find(|r| r.name.ends_with("(C:)")).unwrap();
        let columns = c.drive.as_ref().unwrap();
        assert_eq!(columns.letter, "C");
        assert!(columns.total > columns.free && columns.free > 0);
        assert!(columns.percent_full <= 100);
        assert!(!c.type_name.is_empty());
        let view = match panes
            .entry_open(&tab(1), c.id, done.generation, false, false)
            .unwrap()
        {
            OpenOutcome::Navigated { view } => view,
            OpenOutcome::Launched
            | OpenOutcome::Picture { .. }
            | OpenOutcome::Text { .. }
            | OpenOutcome::Pdf { .. }
            | OpenOutcome::Book { .. } => {
                panic!("a drive must open in the pane")
            }
        };
        assert_eq!(view.address, r"C:\");
        assert!(view.can_up, "C: goes up to This PC");
        let up = panes.up(&tab(1)).unwrap();
        assert_eq!(up.address, "pc://This PC");
        assert!(!up.can_up);
        panes.close(&tab(1));
    }

    #[test]
    fn rows_carry_their_type_names() {
        let d = folder_with(&["a.txt"]);
        std::fs::create_dir(d.path().join("inner")).unwrap();
        let panes = Panes::default();
        last(&open(&panes, &tab(1), &d.path().display().to_string()));
        let rows = panes.window(&tab(1), 0, 10).unwrap().rows;
        let types: Vec<(String, String)> =
            rows.into_iter().map(|r| (r.name, r.type_name)).collect();
        assert_eq!(
            types,
            [
                ("inner".to_owned(), files_shell::type_name_of("inner", true)),
                ("a.txt".to_owned(), files_shell::type_name(".txt")),
            ]
        );
        panes.close(&tab(1));
    }

    #[test]
    fn the_captures_place_lists_newest_first_whatever_the_tab_sorts_by() {
        let d = tempfile::tempdir().unwrap();
        let month = d.path().join("2026-12");
        std::fs::create_dir(&month).unwrap();
        for (name, minutes_ago) in [("a old.png", 30u64), ("b new.png", 1), ("c mid.mp4", 10)] {
            let path = month.join(name);
            std::fs::write(&path, b"x").unwrap();
            let then = std::time::SystemTime::now() - Duration::from_secs(minutes_ago * 60);
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(then)
                .unwrap();
        }
        let panes = Panes::default();
        panes.set_captures_folder(d.path().to_path_buf());
        // The tab sorts by name; the Captures still show the newest first.
        last(&open(&panes, &tab(1), "captures://Captures"));
        let names: Vec<String> = panes
            .window(&tab(1), 0, 10)
            .unwrap()
            .rows
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(names, ["b new.png", "c mid.mp4", "a old.png"]);
        panes.close(&tab(1));
    }

    #[test]
    fn a_tab_hides_what_the_settings_hide_and_follows_a_change() {
        let d = folder_with(&["a.txt", ".env"]);
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let done = last(&rx);
        assert_eq!(
            (done.rows_in_view, done.files),
            (1, 2),
            "hidden by default, still counted"
        );
        panes.set_visibility(true, true);
        let shown = rx.recv_timeout(WAIT).unwrap();
        assert_eq!(shown.rows_in_view, 2);
        panes.close(&tab(1));
    }

    #[test]
    fn a_tab_opens_with_the_sort_it_asks_for_and_keeps_it() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("small.txt"), "x").unwrap();
        std::fs::write(d.path().join("big.txt"), "x".repeat(100)).unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        std::fs::write(d.path().join("sub").join("one.txt"), "x").unwrap();
        std::fs::write(d.path().join("sub").join("two.txt"), "xx").unwrap();
        let panes = Panes::default();
        // Each read held back a second, as on a loaded machine.
        let slow = TabKey {
            window: "slow".into(),
            tab: TabId(1),
        };
        lock(&SLOW_READS).push(("slow/1".into(), Duration::from_secs(1)));
        let (tx, rx) = mpsc::channel();
        let biggest_first = SortSpec {
            field: files_vfs::SortField::Size,
            descending: true,
            folders_first: false,
        };
        let address = d.path().display().to_string();
        panes
            .open(&slow, &address, Some(biggest_first), None, move |delta| {
                let _ = tx.send(delta);
            })
            .unwrap();
        last(&rx);
        let names = |panes: &Panes| -> Vec<String> {
            let rows = panes.window(&slow, 0, 10).unwrap().rows;
            rows.into_iter().map(|r| r.name).collect()
        };
        assert_eq!(names(&panes), ["big.txt", "small.txt", "sub"]);
        let (tx, rx) = mpsc::channel();
        panes
            .open(
                &slow,
                &format!(r"{address}\sub"),
                None,
                None,
                move |delta| {
                    let _ = tx.send(delta);
                },
            )
            .unwrap();
        last(&rx);
        assert_eq!(names(&panes), ["two.txt", "one.txt"]);
        panes.close(&slow);
    }

    #[test]
    fn a_file_made_in_an_open_folder_reaches_the_tab() {
        let d = folder_with(&["a.txt"]);
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let first = last(&rx);
        std::fs::write(d.path().join("b.txt"), "x").unwrap();
        let live = rx.recv_timeout(WAIT).expect("a delta for the new file");
        assert_eq!((live.total, live.generation), (2, first.generation));
        let names: Vec<String> = panes
            .window(&tab(1), 0, 10)
            .unwrap()
            .rows
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(names, ["a.txt", "b.txt"]);
        panes.close(&tab(1));
    }

    /// Final review I-4: a live change moves rows, and the window says where the cursor's
    /// entry is now, so the cursor stays on the file it was on. A read's deltas aren't
    /// live; a change on disk is.
    #[test]
    fn a_window_says_where_a_followed_entry_is_now() {
        let d = folder_with(&["b.txt", "c.txt"]);
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        assert!(!last(&rx).live, "a read's deltas are not live changes");
        let rows = panes.window(&tab(1), 0, 10).unwrap().rows;
        let c = rows.iter().find(|r| r.name == "c.txt").unwrap().id;
        std::fs::write(d.path().join("a.txt"), "x").unwrap();
        let live = rx.recv_timeout(WAIT).expect("a delta for the new file");
        assert!(live.live);
        let w = panes.window_with(&tab(1), 0, 10, Some(c), &[]).unwrap();
        assert_eq!(w.follow_row, Some(2), "c.txt moved down a row");
        assert_eq!(panes.window(&tab(1), 0, 10).unwrap().follow_row, None);
        panes.close(&tab(1));
    }
    #[test]
    fn a_search_tab_lists_what_it_finds_each_with_its_folder() {
        let d = tempfile::tempdir().unwrap();
        for folder in ["a", "b", "c"] {
            std::fs::create_dir(d.path().join(folder)).unwrap();
        }
        for file in [r"a\report.txt", r"b\report.txt", r"c\other.txt"] {
            std::fs::write(d.path().join(file), "x").unwrap();
        }
        let panes = Panes::default();
        let query = files_index::NameQuery {
            text: "report".to_owned(),
            ..files_index::NameQuery::default()
        };
        let id = panes
            .searches()
            .add(crate::commands::search::SearchSpec::under(
                d.path(),
                crate::commands::search::SearchQuery::Names(query),
                files_index::Visible::default(),
            ));
        let rx = open(&panes, &tab(1), &format!("search://{id}"));
        let done = last(&rx);
        assert_eq!((done.total, done.error.is_none()), (2, true));
        let rows = panes
            .window_with(&tab(1), 0, 10, None, &["folder".to_owned()])
            .unwrap()
            .rows;
        let mut seen: Vec<(String, ColumnValue)> = rows
            .iter()
            .map(|row| (row.name.clone(), row.values[0].clone()))
            .collect();
        seen.sort_by(|x, y| format!("{x:?}").cmp(&format!("{y:?}")));
        let folder = |name: &str| ColumnValue::Text {
            text: d.path().join(name).display().to_string(),
        };
        assert_eq!(
            seen,
            [
                ("report.txt".to_owned(), folder("a")),
                ("report.txt".to_owned(), folder("b")),
            ]
        );
        // An operation acts on a result where it really is.
        let first = &rows[0];
        let ColumnValue::Text { text: its_folder } = &first.values[0] else {
            panic!("a result names its folder");
        };
        assert_eq!(
            panes
                .chosen(&tab(1), done.generation, Some(first.id))
                .unwrap(),
            [Path::new(its_folder).join("report.txt")]
        );
        // Each row says its folder even without the Folder column: the preview, an inline
        // rename and "Go to the result's folder" need it.
        let bare = panes.window_with(&tab(1), 0, 10, None, &[]).unwrap().rows;
        assert!(
            bare.iter().all(|row| row
                .folder
                .as_deref()
                .is_some_and(|f| f.starts_with(&*d.path().display().to_string()))),
            "{bare:?}"
        );
        panes.close(&tab(1));
    }

    #[test]
    fn only_a_change_to_dot_git_looks_for_the_work_tree_again() {
        let entry = |name: &str| files_win::RawEntry {
            name: name.encode_utf16().collect(),
            attributes: 0x10,
            size: 0,
            created: 0,
            modified: 0,
            accessed: 0,
            file_id: 0,
            reparse_tag: 0,
        };
        let name = |name: &str| name.encode_utf16().collect::<Vec<u16>>();
        assert!(!touches_git(&[Change::Upsert(entry("src"))]));
        assert!(touches_git(&[Change::Upsert(entry(".git"))]));
        assert!(touches_git(&[Change::Removed(name(".GIT"))]));
        assert!(touches_git(&[
            Change::Upsert(entry("a.txt")),
            Change::Renamed {
                from: name("old"),
                to: entry(".git"),
            }
        ]));
    }

    #[test]
    fn status_does_not_block_listing() {
        let d = folder_with(&["a.txt", "b.txt"]);
        std::fs::create_dir(d.path().join(".git")).unwrap();
        // git's read is held until the listing is done: the listing mustn't wait for it.
        let (release, held) = mpsc::channel::<()>();
        let held = Mutex::new(held);
        let (told_tx, told) = mpsc::channel();
        let map = files_index::RepoMap::with_reader(
            move |_| {
                let _ = lock(&held).recv_timeout(WAIT);
                let summary = files_index::RepoSummary {
                    branch: "main".to_owned(),
                    ..files_index::RepoSummary::default()
                };
                Ok(files_index::RepoStatus::from_report(
                    summary,
                    [("a.txt".to_owned(), GitBadge::Untracked)],
                    [],
                    ["b.txt".to_owned()],
                ))
            },
            move |work_tree: &Path| {
                let _ = told_tx.send(work_tree.to_owned());
            },
        );
        let panes = Panes::default();
        panes.use_repos(map);
        panes.set_git(true, false);
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let done = last(&rx);
        assert_eq!(done.git, None, "git's state is still being read");
        let rows = panes.window(&tab(1), 0, 3).unwrap().rows;
        assert!(rows.iter().all(|row| row.git.is_none()));
        release.send(()).unwrap();
        let work_tree = told.recv_timeout(WAIT).unwrap();
        panes.git_read(&work_tree);
        let read = std::iter::from_fn(|| rx.recv_timeout(WAIT).ok())
            .find(|delta| delta.git.is_some())
            .expect("a delta with the git line");
        assert_eq!(read.git.unwrap().branch, "main");
        let rows = panes
            .window_with(&tab(1), 0, 3, None, &["git".to_owned()])
            .unwrap()
            .rows;
        let git_of = |name: &str| {
            let row = rows.iter().find(|row| row.name == name).unwrap();
            (row.git, row.values[0].clone())
        };
        let badge = |badge| ColumnValue::Badge { badge };
        assert_eq!(
            git_of("a.txt"),
            (Some(GitBadge::Untracked), badge(GitBadge::Untracked))
        );
        // Clean shows in the Git column, and on the row itself only with git.clean.
        assert_eq!(git_of("b.txt"), (None, badge(GitBadge::Clean)));
        panes.set_git(true, true);
        let rows = panes.window(&tab(1), 0, 3).unwrap().rows;
        let b = rows.iter().find(|row| row.name == "b.txt").unwrap();
        assert_eq!(b.git, Some(GitBadge::Clean));
        panes.close(&tab(1));
    }

    #[test]
    fn counted_folders_show_their_sizes_in_the_tabs_showing_them() {
        let d = folder_with(&["a.txt"]);
        std::fs::create_dir(d.path().join("x")).unwrap();
        std::fs::create_dir(d.path().join("y")).unwrap();
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let _ = last(&rx);
        let shown = panes.folders_shown(&tab(1)).unwrap();
        assert_eq!(shown, [d.path().join("x"), d.path().join("y")]);
        panes.set_folder_size(&d.path().join("x"), 500, 0);
        let rows = panes.window(&tab(1), 0, 3).unwrap().rows;
        let x = rows.iter().find(|r| r.name == "x").unwrap();
        assert_eq!(x.size, Some(500));
        panes.close(&tab(1));
    }

    #[test]
    fn a_picture_opened_in_a_pane_goes_to_the_viewer_when_set() {
        let d = folder_with(&["photo.JPG", "notes.txt"]);
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let done = last(&rx);
        let rows = panes.window(&tab(1), 0, 2).unwrap().rows;
        let photo = rows.iter().find(|r| r.name == "photo.JPG").unwrap().id;
        match panes
            .entry_open(&tab(1), photo, done.generation, true, false)
            .unwrap()
        {
            OpenOutcome::Picture { path } => {
                assert_eq!(path, d.path().join("photo.JPG").display().to_string());
            }
            other => panic!("expected the viewer, got {other:?}"),
        }
        panes.close(&tab(1));
    }

    #[test]
    fn a_text_file_opened_in_a_pane_goes_to_the_editor_when_set() {
        // `[editor] enter`: Enter on a text file opens it in Files' editor.
        let d = folder_with(&["notes.txt", "photo.jpg"]);
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let done = last(&rx);
        let rows = panes.window(&tab(1), 0, 2).unwrap().rows;
        let id = |name: &str| rows.iter().find(|r| r.name == name).unwrap().id;
        match panes
            .entry_open(&tab(1), id("notes.txt"), done.generation, true, true)
            .unwrap()
        {
            OpenOutcome::Text { path } => {
                assert_eq!(path, d.path().join("notes.txt").display().to_string());
            }
            other => panic!("expected the editor, got {other:?}"),
        }
        // A picture still goes to the viewer.
        assert!(matches!(
            panes
                .entry_open(&tab(1), id("photo.jpg"), done.generation, true, true)
                .unwrap(),
            OpenOutcome::Picture { .. }
        ));
        panes.close(&tab(1));
    }

    #[test]
    fn enter_opens_names_programs_cant_reach_in_the_editor() {
        // nul.txt and a. reach another file (or none) through a plain path (B-19): no
        // program can open them, but the editor reaches them, as F3 does.
        let d = tempfile::tempdir().unwrap();
        for name in ["nul.txt", "a."] {
            std::fs::write(files_win::verbatim(&d.path().join(name)), "x").unwrap();
        }
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let done = last(&rx);
        let rows = panes.window(&tab(1), 0, 2).unwrap().rows;
        let id = |name: &str| rows.iter().find(|r| r.name == name).unwrap().id;
        for name in ["nul.txt", "a."] {
            match panes.entry_open(&tab(1), id(name), done.generation, true, true) {
                Ok(OpenOutcome::Text { path }) => {
                    assert_eq!(path, d.path().join(name).display().to_string());
                }
                other => panic!("{name}: expected the editor, got {other:?}"),
            }
            // With Enter-to-editor off, still refused: no program can open it.
            assert!(
                panes
                    .entry_open(&tab(1), id(name), done.generation, true, false)
                    .is_err(),
                "{name}"
            );
        }
        panes.close(&tab(1));
    }

    #[test]
    fn marked_names_are_chosen_and_a_name_says_its_row() {
        let d = folder_with(&["a.txt", "b.txt", "c.txt"]);
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let _ = last(&rx);
        panes
            .select(
                &tab(1),
                SelectChange::Names {
                    names: vec!["c.txt".into(), "A.TXT".into()],
                },
            )
            .unwrap();
        let rows = panes.window(&tab(1), 0, 3).unwrap().rows;
        let selected: Vec<bool> = rows.iter().map(|r| r.selected).collect();
        assert_eq!(selected, [true, false, true]);
        assert_eq!(panes.row_of_name(&tab(1), "C.txt").unwrap(), Some(2));
        assert_eq!(panes.row_of_name(&tab(1), "gone.txt").unwrap(), None);
        panes.close(&tab(1));
    }

    #[test]
    fn chosen_rows_send_their_counts_and_name_what_an_operation_acts_on() {
        let d = folder_with(&["a.txt", "b.txt", "c.txt"]);
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let done = last(&rx);
        assert_eq!(
            done.selected, None,
            "the cursor's row until something is chosen"
        );
        panes
            .select(&tab(1), SelectChange::Range { from: 0, to: 1 })
            .unwrap();
        let delta = rx.recv().unwrap();
        assert_eq!(
            delta.selected,
            Some(SelectedCounts {
                folders: 0,
                files: 2,
                bytes: 2
            })
        );
        let rows = panes.window(&tab(1), 0, 3).unwrap().rows;
        let selected: Vec<bool> = rows.iter().map(|r| r.selected).collect();
        assert_eq!(selected, [true, true, false]);
        let chosen = panes.chosen(&tab(1), done.generation, None).unwrap();
        assert_eq!(chosen, [d.path().join("a.txt"), d.path().join("b.txt")]);
        assert_eq!(
            panes.describe(&tab(1), done.generation, None).unwrap(),
            (2, None)
        );
        // Back to the cursor's row: the entry the window names by its id.
        panes.select(&tab(1), SelectChange::FollowCursor).unwrap();
        let at_cursor = panes
            .chosen(&tab(1), done.generation, Some(rows[2].id))
            .unwrap();
        assert_eq!(at_cursor, [d.path().join("c.txt")]);
        let one = panes.describe(&tab(1), done.generation, Some(rows[2].id));
        assert_eq!(one.unwrap(), (1, Some("c.txt".to_owned())));
        let stale = panes.chosen(&tab(1), done.generation + 99, Some(rows[2].id));
        assert_eq!(stale.unwrap_err().code, ErrorCode::Busy);
    }

    #[test]
    fn drives_in_this_pc_are_not_acted_on() {
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), "pc://This PC");
        let done = last(&rx);
        panes.select(&tab(1), SelectChange::All).unwrap();
        let e = panes.chosen(&tab(1), done.generation, None).unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported);
    }
    #[test]
    fn bad_address_is_invalid() {
        let e = Panes::default()
            .open(&tab(1), "relative\\path", None, None, |_| {})
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::Invalid);
    }

    /// Review Focus 3: a favourite whose folder is gone opens with the pane's usual
    /// message, not a crash.
    #[test]
    fn a_missing_folder_sends_an_error_delta() {
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), r"C:\does-not-exist-files-test");
        let error = last(&rx).error.unwrap();
        assert_eq!(error.code, ErrorCode::NotFound);
        assert_eq!(error.message, "That file or folder doesn't exist.");
    }

    #[test]
    fn opening_a_folder_navigates_and_up_selects_it() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("inner")).unwrap();
        std::fs::write(d.path().join("inner").join("x.txt"), "x").unwrap();
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let parent = last(&rx).generation;
        let inner = panes.window(&tab(1), 0, 10).unwrap().rows[0].id;
        let view = match panes
            .entry_open(&tab(1), inner, parent, false, false)
            .unwrap()
        {
            OpenOutcome::Navigated { view } => view,
            OpenOutcome::Launched
            | OpenOutcome::Picture { .. }
            | OpenOutcome::Text { .. }
            | OpenOutcome::Pdf { .. }
            | OpenOutcome::Book { .. } => {
                panic!("a folder must navigate")
            }
        };
        assert!(view.address.ends_with("inner"));
        let done = last(&rx);
        assert_eq!(done.files, 1);
        // Every delta names the listing it belongs to, the one the view announced.
        assert_eq!(done.generation, view.generation);
        let up = panes.up(&tab(1)).unwrap();
        assert_eq!(up.select_name.as_deref(), Some("inner"));
        assert!(up.can_back);
        // The UI only holds windows of rows, so the read tells it where that folder is.
        assert_eq!(last(&rx).select_row, Some(0));
    }

    /// Ctrl+Enter and Shift+Enter (Part II): a folder's row says where it leads, so the
    /// other pane or a new tab can open it; the tab itself goes nowhere.
    #[test]
    fn a_folder_row_names_its_place_without_navigating() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("inner")).unwrap();
        std::fs::write(d.path().join("note.txt"), "x").unwrap();
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        let generation = last(&rx).generation;
        let rows = panes.window(&tab(1), 0, 10).unwrap().rows;
        let id_of = |name: &str| rows.iter().find(|r| r.name == name).unwrap().id;
        let place = panes
            .entry_place(&tab(1), id_of("inner"), generation)
            .unwrap()
            .expect("a folder leads somewhere");
        assert!(place.ends_with(r"\inner"), "{place}");
        assert_eq!(
            panes
                .entry_place(&tab(1), id_of("note.txt"), generation)
                .unwrap(),
            None,
            "a file has no place to show in a pane"
        );
        assert_eq!(panes.window(&tab(1), 0, 10).unwrap().rows.len(), 2);
    }
    /// Final review I-6: between a navigation and the new listing's first delta the UI
    /// still shows the old rows; an id from them must not open something else.
    #[test]
    fn an_id_from_an_old_listing_is_refused() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        std::fs::write(a.path().join("one.txt"), "x").unwrap();
        std::fs::create_dir(b.path().join("other")).unwrap();
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &a.path().display().to_string());
        let old = last(&rx).generation;
        let id = panes.window(&tab(1), 0, 1).unwrap().rows[0].id;
        last(&open(&panes, &tab(1), &b.path().display().to_string()));
        let e = panes
            .entry_open(&tab(1), id, old, false, false)
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::Busy);
        assert!(e.retryable);
    }

    /// Final review M-1: the row to select after Up goes out once, not with every later
    /// filter or sort change.
    #[test]
    fn select_row_is_sent_once() {
        let d = tempfile::tempdir().unwrap();
        for name in ["a", "b"] {
            std::fs::create_dir(d.path().join(name)).unwrap();
        }
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().join("b").display().to_string());
        last(&rx);
        panes.up(&tab(1)).unwrap();
        assert_eq!(last(&rx).select_row, Some(1));
        panes.set_filter(&tab(1), "").unwrap();
        assert_eq!(rx.recv().unwrap().select_row, None);
    }

    /// Final review I-1: F5 keeps the filter (the view says so, for the UI) and the row
    /// the cursor was on, as Explorer does.
    #[test]
    fn refresh_keeps_the_filter_and_the_focused_row() {
        let d = tempfile::tempdir().unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(d.path().join(name), "x").unwrap();
        }
        let panes = Panes::default();
        let rx = open(&panes, &tab(1), &d.path().display().to_string());
        last(&rx);
        let view = panes.refresh(&tab(1), Some("c.txt".into())).unwrap();
        assert_eq!(view.filter, "");
        assert_eq!(last(&rx).select_row, Some(2));
        panes.set_filter(&tab(1), "B").unwrap();
        let view = panes.refresh(&tab(1), None).unwrap();
        assert_eq!(view.filter, "B");
        assert_eq!(last(&rx).rows_in_view, 1);
    }
}
