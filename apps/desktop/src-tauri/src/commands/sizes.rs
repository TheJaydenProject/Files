//! Folder sizes and the disk-usage view (DESIGN FR-8). Walks run as jobs on the queue,
//! so a hard disk takes them in turn with copies (D-33); each stops at once on "Stop
//! calculating folder sizes" (Esc), and says how its caps applied in Part II's words.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use files_core::{ErrorCode, IpcError};
use files_index::{Caps, Rect, UsageTree, size_note, squarify, walk_size, walk_tree};
use files_jobs::{DiskId, JobCtx, JobId, JobProgress, JobState, JobSummary, JobWork};
use serde::{Deserialize, Serialize};
use tauri::Manager;
use tauri::ipc::Channel;

use crate::AppState;
use crate::commands::listing::{TabId, TabKey};
use crate::commands::ops::job_sink;

/// What files' kinds are coloured by in the disk-usage view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum UsageColours {
    /// Pictures, video, audio, documents, archives, code, programs, other.
    #[default]
    Kind,
    /// How long ago they changed.
    Age,
}

/// What the view's tiles are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum UsageBy {
    /// The folder's own files and folders.
    #[default]
    Folders,
    /// Every file under the folder, by extension.
    Types,
}

/// One tile of the view.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UsageTile {
    /// The node's id (by folders) or the type's place (by types).
    pub id: u32,
    pub name: String,
    #[specta(type = u32)]
    pub bytes: u64,
    pub is_dir: bool,
    /// Its part of the folder's bytes, 0 to 1.
    pub share: f64,
    /// What it's coloured by: a kind ("pictures", "folder") or an age ("age-2").
    pub colour: String,
    pub rect: Rect,
}

/// The most tiles a view lays out: past it the smallest entries share one tile, as
/// tiles that small are only slivers anyway.
const TILES_MAX: usize = 400;

/// The id of the tile the smallest entries share; no node has it, so it zooms nowhere.
const REST_TILE: u32 = u32::MAX;

/// The tiles for `zoom` in a `rect`.
fn tiles_for(
    tree: &UsageTree,
    zoom: u32,
    by: UsageBy,
    colours: UsageColours,
    rect: Rect,
    now_ms: i64,
) -> Vec<UsageTile> {
    let Some(folder) = tree.nodes.get(zoom as usize) else {
        return Vec::new();
    };
    let total = folder.bytes.max(1) as f64;
    match by {
        UsageBy::Folders => {
            let mut items: Vec<(u32, u64)> = folder
                .children
                .iter()
                .map(|&c| (c, tree.nodes[c as usize].bytes))
                .collect();
            // Past the cap, the biggest keep their tiles and the rest share one.
            let mut rest = (0, 0);
            if items.len() > TILES_MAX {
                items.sort_by_key(|&(_, bytes)| std::cmp::Reverse(bytes));
                let left = items.split_off(TILES_MAX - 1);
                rest = (
                    left.len(),
                    left.iter().map(|&(_, bytes)| bytes).sum::<u64>(),
                );
                items.push((REST_TILE, rest.1));
            }
            squarify(&items, rect)
                .into_iter()
                .map(|(id, rect)| {
                    if id == REST_TILE {
                        let (count, bytes) = rest;
                        return UsageTile {
                            id,
                            name: format!("{count} smaller items"),
                            bytes,
                            is_dir: false,
                            share: bytes as f64 / total,
                            colour: "other".to_owned(),
                            rect,
                        };
                    }
                    let node = &tree.nodes[id as usize];
                    let colour = match colours {
                        UsageColours::Kind if node.is_dir => "folder",
                        UsageColours::Kind => kind_of(&node.name),
                        UsageColours::Age => age_of(node.modified_ms, now_ms),
                    };
                    UsageTile {
                        id,
                        name: node.name.clone(),
                        bytes: node.bytes,
                        is_dir: node.is_dir,
                        share: node.bytes as f64 / total,
                        colour: colour.to_owned(),
                        rect,
                    }
                })
                .collect()
        }
        UsageBy::Types => {
            // Every file under the folder, summed by extension; the newest of each.
            let mut types: HashMap<String, (u64, i64)> = HashMap::new();
            let mut stack = folder.children.clone();
            while let Some(id) = stack.pop() {
                let node = &tree.nodes[id as usize];
                if node.is_dir {
                    stack.extend(node.children.iter().copied());
                    continue;
                }
                let entry = types.entry(extension_of(&node.name)).or_default();
                entry.0 += node.bytes;
                entry.1 = entry.1.max(node.modified_ms);
            }
            let mut named: Vec<(String, u64, i64)> =
                types.into_iter().map(|(ext, (b, m))| (ext, b, m)).collect();
            named.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let items: Vec<(u32, u64)> = named
                .iter()
                .enumerate()
                .map(|(i, t)| (u32::try_from(i).unwrap_or(u32::MAX), t.1))
                .collect();
            squarify(&items, rect)
                .into_iter()
                .map(|(i, rect)| {
                    let (ext, bytes, modified) = &named[i as usize];
                    let colour = match colours {
                        UsageColours::Kind => kind_of(&format!("x{ext}")),
                        UsageColours::Age => age_of(*modified, now_ms),
                    };
                    UsageTile {
                        id: i,
                        name: ext.clone(),
                        bytes: *bytes,
                        is_dir: false,
                        share: *bytes as f64 / total,
                        colour: colour.to_owned(),
                        rect,
                    }
                })
                .collect()
        }
    }
}

/// ".jpg", lower case; "(no extension)" for none.
fn extension_of(name: &str) -> String {
    match name.rfind('.') {
        Some(dot) if dot > 0 => name[dot..].to_lowercase(),
        _ => "(no extension)".to_owned(),
    }
}

/// The tile under (x, y).
fn tile_at(tiles: &[UsageTile], x: f64, y: f64) -> Option<&UsageTile> {
    tiles.iter().find(|t| {
        let r = &t.rect;
        x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
    })
}

/// A file's kind, by its extension, for the Kind colours.
fn kind_of(name: &str) -> &'static str {
    const KINDS: [(&str, &[&str]); 7] = [
        (
            "pictures",
            &[
                "jpg", "jpeg", "png", "gif", "webp", "bmp", "heic", "heif", "tif", "tiff", "svg",
                "raw", "cr2", "nef", "dng", "psd", "avif", "ico",
            ],
        ),
        (
            "video",
            &[
                "mp4", "mkv", "mov", "avi", "wmv", "webm", "m4v", "mpg", "mpeg", "ts",
            ],
        ),
        (
            "audio",
            &["mp3", "flac", "wav", "aac", "m4a", "ogg", "opus", "wma"],
        ),
        (
            "documents",
            &[
                "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "txt", "md", "rtf",
                "epub", "csv",
            ],
        ),
        (
            "archives",
            &[
                "zip", "7z", "rar", "tar", "gz", "xz", "bz2", "iso", "cab", "zst",
            ],
        ),
        (
            "code",
            &[
                "rs", "ts", "tsx", "js", "py", "c", "h", "cpp", "cs", "java", "go", "json", "toml",
                "yaml", "yml", "html", "css",
            ],
        ),
        (
            "programs",
            &["exe", "dll", "msi", "sys", "bat", "cmd", "ps1"],
        ),
    ];
    let Some(dot) = name.rfind('.').filter(|&d| d > 0) else {
        return "other";
    };
    let ext = name[dot + 1..].to_lowercase();
    KINDS
        .iter()
        .find(|(_, list)| list.contains(&ext.as_str()))
        .map_or("other", |(kind, _)| kind)
}

/// How long ago something changed, for the Age colours: a week, a month, a year, older.
fn age_of(modified_ms: i64, now_ms: i64) -> &'static str {
    const DAY: i64 = 86_400_000;
    match now_ms.saturating_sub(modified_ms) {
        age if age <= 7 * DAY => "age-0",
        age if age <= 31 * DAY => "age-1",
        age if age <= 366 * DAY => "age-2",
        _ => "age-3",
    }
}

/// The walks running now, each with its own stop: "Stop calculating folder sizes" and
/// Esc set them all, and a walk sees it within a folder.
#[derive(Default)]
pub struct SizeWalks {
    stops: Mutex<Vec<Arc<AtomicBool>>>,
    /// What each counted folder's parent says of its caps (Part II's words), by path.
    notes: Mutex<HashMap<String, String>>,
    /// "Always show folder sizes": each tab's quiet count, stopped by its next one or by
    /// the tab closing.
    quiet: Mutex<HashMap<TabKey, Arc<AtomicBool>>>,
}

impl SizeWalks {
    fn begin(&self) -> Arc<AtomicBool> {
        let stop = Arc::new(AtomicBool::new(false));
        let mut stops = self.stops.lock().unwrap_or_else(PoisonError::into_inner);
        stops.retain(|s| Arc::strong_count(s) > 1);
        stops.push(Arc::clone(&stop));
        stop
    }

    /// Stops every walk running, quiet ones too.
    pub fn stop_all(&self) {
        let quiet = self.quiet.lock().unwrap_or_else(PoisonError::into_inner);
        let stops = self.stops.lock().unwrap_or_else(PoisonError::into_inner);
        for stop in stops.iter().chain(quiet.values()) {
            stop.store(true, Ordering::Relaxed);
        }
    }

    /// A quiet count for `tab`; the tab's last one stops, as the tab has moved on.
    fn begin_quiet(&self, tab: &TabKey) -> Arc<AtomicBool> {
        let stop = Arc::new(AtomicBool::new(false));
        let last = self
            .quiet
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(tab.clone(), Arc::clone(&stop));
        if let Some(last) = last {
            last.store(true, Ordering::Relaxed);
        }
        stop
    }

    /// Stops `tab`'s quiet count: the tab closed.
    pub fn stop_quiet(&self, tab: &TabKey) {
        let last = self
            .quiet
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(tab);
        if let Some(last) = last {
            last.store(true, Ordering::Relaxed);
        }
    }

    /// Stops the quiet counts of every tab of a window that closed.
    pub fn stop_quiet_window(&self, window: &str) {
        self.quiet
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|tab, stop| {
                let keep = tab.window != window;
                if !keep {
                    stop.store(true, Ordering::Relaxed);
                }
                keep
            });
    }
}

/// "Always show folder sizes": counts `folders` one after another away from the job queue
/// (no card, no note, nothing to wait for when quitting), telling each folder's bytes,
/// until `stop` is set.
fn count_quietly(
    folders: &[PathBuf],
    caps: Caps,
    stop: &AtomicBool,
    on_size: impl Fn(&std::path::Path, u64, i64),
) {
    for folder in folders {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let began = files_jobs::now_ms();
        let counted = walk_size(folder, caps, stop);
        if counted.stopped == Some(files_index::StopReason::Stopped) {
            return;
        }
        on_size(folder, counted.bytes, began);
    }
}

fn stopped() -> IpcError {
    IpcError::new(ErrorCode::Cancelled, "Counting stopped.")
}

/// Told each folder's bytes as its walk ends.
type SizeTold = Box<dyn Fn(&std::path::Path, u64, i64) + Send>;
/// Told what a walk left out, by its folder's parent.
type NoteTold = Box<dyn Fn(&std::path::Path, String) + Send>;

/// Counts folders' sizes, one walk each.
struct SizesJob {
    folders: Vec<PathBuf>,
    caps: Caps,
    stop: Arc<AtomicBool>,
    /// Told each folder's bytes as its walk ends.
    on_size: SizeTold,
    /// Where a walk that didn't count everything says so, by its folder's parent.
    on_note: NoteTold,
}

impl JobWork for SizesJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        ctx.set_state(JobState::Running);
        ctx.set_totals(self.folders.len() as u64, 0);
        let mut summary = JobSummary::default();
        let mut notes: Vec<String> = Vec::new();
        for folder in &self.folders {
            ctx.checkpoint()?;
            if self.stop.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            let name = folder
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            ctx.progress(summary.items_done, summary.bytes_done, Some(&name));
            let began = files_jobs::now_ms();
            let counted = walk_size(folder, self.caps, &self.stop);
            if counted.stopped == Some(files_index::StopReason::Stopped) {
                return Err(stopped());
            }
            (self.on_size)(folder, counted.bytes, began);
            if let Some(note) = size_note(&counted, self.caps) {
                notes.push(format!("{name}: {note}"));
                summary.items_skipped += 1;
            } else {
                summary.items_done += 1;
            }
            summary.bytes_done += counted.bytes;
            ctx.progress(summary.items_done, summary.bytes_done, Some(&name));
        }
        if let (Some(first), Some(parent)) = (notes.first(), self.folders[0].parent()) {
            let more = if notes.len() > 1 {
                format!(" ({} more folders like it)", notes.len() - 1)
            } else {
                String::new()
            };
            (self.on_note)(parent, format!("{first}{more}"));
        }
        Ok(summary)
    }

    fn disks(&self) -> Vec<DiskId> {
        let mut disks: Vec<DiskId> = self
            .folders
            .iter()
            .map(|f| DiskId(files_win::disk_of(f).unwrap_or_else(|| f.display().to_string())))
            .collect();
        disks.sort_by(|a, b| a.0.cmp(&b.0));
        disks.dedup();
        disks
    }
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct SizesRequest {
    pub tab: TabId,
    /// The folders to count; none counts every folder the tab shows.
    pub items: Option<crate::commands::ops::Items>,
}

/// Calculate folder sizes (`Shift+Alt+Enter`) or of all folders (`Ctrl+Shift+Alt+Enter`),
/// as a job; each folder's size shows in its row as its walk ends.
#[tauri::command(async)]
pub fn sizes_calculate(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: SizesRequest,
    channel: Channel<JobProgress>,
) -> Result<JobId, IpcError> {
    let key = TabKey::of(&window, request.tab);
    let folders: Vec<PathBuf> = match request.items {
        Some(items) => crate::commands::ops::resolve(items, &window, &state)?
            .into_iter()
            .filter(|p| p.is_dir())
            .collect(),
        None => state.panes.folders_shown(&key)?,
    };
    if folders.is_empty() {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "There are no folders to count here.",
        ));
    }
    let sizes = &state.settings.config().sizes;
    let caps = caps_of(sizes);
    let app = window.app_handle().clone();
    let told = app.clone();
    let noted = app.clone();
    let job = SizesJob {
        folders,
        caps,
        stop: state.size_walks.begin(),
        on_size: Box::new(move |folder, bytes, began| {
            told.state::<AppState>()
                .panes
                .set_folder_size(folder, bytes, began);
        }),
        on_note: Box::new(move |parent, note| {
            noted
                .state::<AppState>()
                .size_walks
                .notes
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(parent.display().to_string().to_lowercase(), note);
        }),
    };
    Ok(state.jobs.start(
        Box::new(job),
        job_sink(&app, "Folder sizes", channel, |_| {}),
    ))
}

/// "Stop calculating folder sizes" and Esc: every walk running stops.
#[tauri::command]
pub fn sizes_stop(state: tauri::State<'_, AppState>) {
    state.size_walks.stop_all();
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct SizesQuietRequest {
    pub tab: TabId,
}

/// "Always show folder sizes on local disks": counts every folder the tab shows, quietly,
/// on a thread of its own; the tab's next count, or its closing, stops it.
//
// SIMPLIFICATION: quiet counts stay out of the job queue, so a copy started meanwhile on
// the same hard disk shares it with them instead of going first (D-33). Upgrade: a
// background lane in files-jobs that yields to user jobs per disk.
#[tauri::command(async)]
pub fn sizes_quiet(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: SizesQuietRequest,
) -> Result<(), IpcError> {
    let key = TabKey::of(&window, request.tab);
    let folders = state.panes.folders_shown(&key)?;
    let stop = state.size_walks.begin_quiet(&key);
    if folders.is_empty() {
        return Ok(());
    }
    let sizes = &state.settings.config().sizes;
    let caps = caps_of(sizes);
    let app = window.app_handle().clone();
    std::thread::Builder::new()
        .name("quiet-sizes".into())
        .spawn(move || {
            count_quietly(&folders, caps, &stop, |folder, bytes, began| {
                app.state::<AppState>()
                    .panes
                    .set_folder_size(folder, bytes, began);
            });
        })
        .map_err(|e| IpcError::new(ErrorCode::Internal, e.to_string()))?;
    Ok(())
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct SizesNoteRequest {
    pub folder: String,
}

/// What the last count in `folder` says of its caps, once: shown under the pane.
#[tauri::command]
pub fn sizes_note(state: tauri::State<'_, AppState>, request: SizesNoteRequest) -> Option<String> {
    state
        .size_walks
        .notes
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&request.folder.to_lowercase())
}

/// One tab's disk-usage view.
struct Usage {
    tree: UsageTree,
    root: PathBuf,
    caps: Caps,
    zoom: u32,
    by: UsageBy,
    colours: UsageColours,
    rect: Rect,
    tiles: Vec<UsageTile>,
}

impl Usage {
    fn lay_out(&mut self) {
        self.tiles = tiles_for(
            &self.tree,
            self.zoom,
            self.by,
            self.colours,
            self.rect,
            files_jobs::now_ms(),
        );
    }

    fn view(&self) -> UsageView {
        let mut crumbs = Vec::new();
        let mut at = Some(self.zoom);
        while let Some(id) = at {
            let node = &self.tree.nodes[id as usize];
            crumbs.push(node.name.clone());
            at = node.parent;
        }
        crumbs.reverse();
        let mut folder = self.root.clone();
        for name in crumbs.iter().skip(1) {
            folder.push(name);
        }
        UsageView {
            folder: folder.display().to_string(),
            crumbs,
            bytes: self.tree.nodes[self.zoom as usize].bytes,
            tiles: self.tiles.clone(),
            note: size_note(&self.tree.result, self.caps),
            by: self.by,
            colours: self.colours,
            can_zoom_out: self.zoom != 0,
        }
    }
}

/// What the disk-usage view shows now.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UsageView {
    /// The folder shown, and the names from the walk's folder down to it.
    pub folder: String,
    pub crumbs: Vec<String>,
    #[specta(type = u32)]
    pub bytes: u64,
    pub tiles: Vec<UsageTile>,
    /// What the walk's caps left out, in Part II's words.
    pub note: Option<String>,
    pub by: UsageBy,
    pub colours: UsageColours,
    pub can_zoom_out: bool,
}

/// Each tab's disk-usage view, by window and tab.
#[derive(Default)]
pub struct Usages(Mutex<HashMap<String, Usage>>);

fn usage_key(window: &tauri::Window, tab: TabId) -> String {
    format!("{}/{}", window.label(), tab.0)
}

/// Walks a folder's tree for the disk-usage view.
struct UsageJob {
    root: PathBuf,
    caps: Caps,
    stop: Arc<AtomicBool>,
    done: Option<Box<dyn FnOnce(UsageTree) + Send>>,
}

impl JobWork for UsageJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        ctx.set_state(JobState::Running);
        let tree = walk_tree(&self.root, self.caps, &self.stop);
        if tree.result.stopped == Some(files_index::StopReason::Stopped) {
            return Err(stopped());
        }
        let summary = JobSummary {
            items_done: tree.result.files + tree.result.folders,
            items_skipped: u64::from(tree.result.unreadable),
            bytes_done: tree.result.bytes,
        };
        if let Some(done) = self.done.take() {
            done(tree);
        }
        Ok(summary)
    }

    fn disks(&self) -> Vec<DiskId> {
        vec![DiskId(
            files_win::disk_of(&self.root).unwrap_or_else(|| self.root.display().to_string()),
        )]
    }
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct UsageOpenRequest {
    pub tab: TabId,
    pub folder: String,
}

/// Disk usage (`Ctrl+Shift+U`): walks `folder` as a job; the view comes from
/// `usage_view` once it's done.
#[tauri::command(async)]
pub fn usage_open(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: UsageOpenRequest,
    channel: Channel<JobProgress>,
) -> Result<JobId, IpcError> {
    let root = crate::commands::ops::full_path(&request.folder)?;
    if !root.is_dir() {
        return Err(IpcError::new(
            ErrorCode::NotFound,
            format!("There's no folder at “{}”.", root.display()),
        ));
    }
    let sizes = &state.settings.config().sizes;
    let caps = caps_of(sizes);
    let key = usage_key(&window, request.tab);
    let app = window.app_handle().clone();
    let kept = app.clone();
    let walked = root.clone();
    let job = UsageJob {
        root,
        caps,
        stop: state.size_walks.begin(),
        done: Some(Box::new(move |tree| {
            let usage = Usage {
                tree,
                root: walked,
                caps,
                zoom: 0,
                by: UsageBy::default(),
                colours: UsageColours::default(),
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 0.0,
                    h: 0.0,
                },
                tiles: Vec::new(),
            };
            kept.state::<AppState>()
                .usages
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key, usage);
        })),
    };
    Ok(state
        .jobs
        .start(Box::new(job), job_sink(&app, "Disk usage", channel, |_| {})))
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UsageChange {
    pub tab: TabId,
    /// The view's size in pixels, when it changed.
    pub width: Option<f64>,
    pub height: Option<f64>,
    /// A folder tile to zoom into (`usage_zoom`); `zoom_out` goes up a level.
    pub zoom_into: Option<u32>,
    #[serde(default)]
    pub zoom_out: bool,
    pub by: Option<UsageBy>,
    pub colours: Option<UsageColours>,
}

/// The view after a change of size, zoom (`usage_zoom`), grouping (`usage_by`) or
/// colours (`usage_colours`); None before the walk is done. Off the window's thread, as
/// laying out a big folder takes a moment (DESIGN 6.1).
#[tauri::command(async)]
pub fn usage_view(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: UsageChange,
) -> Option<UsageView> {
    let mut usages = state
        .usages
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let usage = usages.get_mut(&usage_key(&window, request.tab))?;
    if let (Some(w), Some(h)) = (request.width, request.height) {
        usage.rect = Rect {
            x: 0.0,
            y: 0.0,
            w,
            h,
        };
    }
    if let Some(into) = request.zoom_into
        && usage.by == UsageBy::Folders
        && usage
            .tree
            .nodes
            .get(into as usize)
            .is_some_and(|n| n.is_dir)
    {
        usage.zoom = into;
    }
    if request.zoom_out
        && let Some(parent) = usage.tree.nodes[usage.zoom as usize].parent
    {
        usage.zoom = parent;
    }
    if let Some(by) = request.by {
        usage.by = by;
    }
    if let Some(colours) = request.colours {
        usage.colours = colours;
    }
    usage.lay_out();
    Some(usage.view())
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct UsageAtRequest {
    pub tab: TabId,
    pub x: f64,
    pub y: f64,
}

/// The tile under the pointer (`usage_at`), for the status line.
#[tauri::command(async)]
pub fn usage_at(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: UsageAtRequest,
) -> Option<UsageTile> {
    let usages = state
        .usages
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let usage = usages.get(&usage_key(&window, request.tab))?;
    tile_at(&usage.tiles, request.x, request.y).cloned()
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct UsageLocateRequest {
    pub tab: TabId,
    pub name: String,
}

/// Where the tile named `name` is (`usage_locate`): the pane's cursor entry, shown.
#[tauri::command(async)]
pub fn usage_locate(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: UsageLocateRequest,
) -> Option<Rect> {
    let usages = state
        .usages
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let usage = usages.get(&usage_key(&window, request.tab))?;
    let wanted = request.name.to_lowercase();
    usage
        .tiles
        .iter()
        .find(|t| t.name.to_lowercase() == wanted)
        .map(|t| t.rect)
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct UsageCloseRequest {
    pub tab: TabId,
}

/// Leaves the disk-usage view (`Esc`), letting its tree go.
#[tauri::command(async)]
pub fn usage_close(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: UsageCloseRequest,
) {
    state
        .usages
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&usage_key(&window, request.tab));
}

/// The walk caps `[sizes]` sets (B-34), kept where a walk can use them.
fn caps_of(sizes: &files_settings::SizesConfig) -> Caps {
    // As Settings keeps them: at least a level and some entries, and never a walk that
    // couldn't end or whose tree wouldn't fit in memory (64 levels, 5 million entries).
    Caps {
        depth: sizes.max_depth.clamp(1, 64),
        entries: sizes
            .max_entries
            .clamp(1_000, files_settings::SIZES_MAX_ENTRIES),
    }
}

#[cfg(test)]
mod tests {
    use files_index::UsageNode;

    use super::*;

    const DAY: i64 = 86_400_000;
    const NOW: i64 = 1_000 * DAY;

    #[test]
    fn caps_follow_settings() {
        let sizes = |max_depth: u32, max_entries: u64| files_settings::SizesConfig {
            max_depth,
            max_entries,
            ..files_settings::SizesConfig::default()
        };
        assert_eq!(
            caps_of(&sizes(8, 25_000)),
            Caps {
                depth: 8,
                entries: 25_000
            }
        );
        assert_eq!(
            caps_of(&files_settings::SizesConfig::default()),
            Caps::default()
        );
        // A hand-edited config.toml can't ask for a walk of nothing, nor an endless one.
        assert_eq!(
            caps_of(&sizes(0, 3)),
            Caps {
                depth: 1,
                entries: 1_000
            }
        );
        // 13A fix X19 (review A-M6): at most 5 million entries, about 1 GB of tree.
        assert_eq!(
            caps_of(&sizes(9_999, u64::MAX)),
            Caps {
                depth: 64,
                entries: files_settings::SIZES_MAX_ENTRIES,
            }
        );
        assert_eq!(files_settings::SIZES_MAX_ENTRIES, 5_000_000);
    }

    fn tab(n: u32) -> TabKey {
        TabKey {
            window: "main".into(),
            tab: TabId(n),
        }
    }

    #[test]
    fn a_tabs_new_quiet_count_stops_its_last_one() {
        let walks = SizeWalks::default();
        let first = walks.begin_quiet(&tab(1));
        let other = walks.begin_quiet(&tab(2));
        let second = walks.begin_quiet(&tab(1));
        assert!(first.load(Ordering::Relaxed), "the tab moved on");
        assert!(!second.load(Ordering::Relaxed));
        assert!(!other.load(Ordering::Relaxed));
        // A closing tab stops its own.
        walks.stop_quiet(&tab(2));
        assert!(other.load(Ordering::Relaxed));
        assert!(!second.load(Ordering::Relaxed));
    }

    #[test]
    fn a_quiet_count_tells_each_folder_and_stops_when_told() {
        let d = tempfile::tempdir().unwrap();
        for (name, bytes) in [("a", 100), ("b", 50)] {
            std::fs::create_dir(d.path().join(name)).unwrap();
            std::fs::write(d.path().join(name).join("f.bin"), vec![0u8; bytes]).unwrap();
        }
        let folders = [d.path().join("a"), d.path().join("b")];
        let told = Mutex::new(Vec::new());
        let tell = |folder: &std::path::Path, bytes: u64, _: i64| {
            let name = folder.file_name().unwrap().to_string_lossy().into_owned();
            told.lock().unwrap().push((name, bytes));
        };
        let stop = AtomicBool::new(false);
        count_quietly(&folders, Caps::default(), &stop, tell);
        assert_eq!(
            *told.lock().unwrap(),
            [("a".to_owned(), 100), ("b".to_owned(), 50)]
        );
        told.lock().unwrap().clear();
        stop.store(true, Ordering::Relaxed);
        count_quietly(&folders, Caps::default(), &stop, tell);
        assert!(told.lock().unwrap().is_empty());
    }

    fn node(
        name: &str,
        bytes: u64,
        is_dir: bool,
        parent: Option<u32>,
        children: Vec<u32>,
        age_days: i64,
    ) -> UsageNode {
        UsageNode {
            name: name.into(),
            bytes,
            is_dir,
            modified_ms: NOW - age_days * DAY,
            parent,
            children,
        }
    }

    /// root: big.mkv 600, pics/ (a.jpg 200, b.jpg 100), notes.txt 100.
    fn tree() -> UsageTree {
        UsageTree {
            nodes: vec![
                node("root", 1000, true, None, vec![1, 2, 5], 0),
                node("big.mkv", 600, false, Some(0), vec![], 400),
                node("pics", 300, true, Some(0), vec![3, 4], 2),
                node("a.jpg", 200, false, Some(2), vec![], 2),
                node("b.jpg", 100, false, Some(2), vec![], 40),
                node("notes.txt", 100, false, Some(0), vec![], 1),
            ],
            result: Default::default(),
        }
    }

    const RECT: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 400.0,
        h: 300.0,
    };

    #[test]
    fn the_view_tiles_a_folders_own_entries_by_their_bytes() {
        let tiles = tiles_for(&tree(), 0, UsageBy::Folders, UsageColours::Kind, RECT, NOW);
        let names: Vec<&str> = tiles.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["big.mkv", "pics", "notes.txt"]);
        assert!((tiles[0].share - 0.6).abs() < 1e-9);
        assert_eq!(tiles[0].colour, "video");
        assert_eq!(tiles[1].colour, "folder");
        assert!(tiles[1].is_dir);
        // Zoomed into pics.
        let pics = tiles_for(&tree(), 2, UsageBy::Folders, UsageColours::Kind, RECT, NOW);
        assert_eq!(
            pics.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["a.jpg", "b.jpg"]
        );
        assert_eq!(pics[0].colour, "pictures");
    }

    #[test]
    fn a_folder_with_many_entries_shows_its_biggest_and_one_tile_for_the_rest() {
        let count: u32 = 1000;
        let mut nodes = vec![node("root", 0, true, None, (1..=count).collect(), 0)];
        for i in 1..=count {
            nodes.push(node(
                &format!("f{i}"),
                u64::from(i),
                false,
                Some(0),
                vec![],
                0,
            ));
        }
        nodes[0].bytes = (1..=u64::from(count)).sum();
        let tree = UsageTree {
            nodes,
            result: Default::default(),
        };
        let tiles = tiles_for(&tree, 0, UsageBy::Folders, UsageColours::Kind, RECT, NOW);
        assert_eq!(tiles.len(), TILES_MAX);
        let shown = (TILES_MAX - 1) as u64;
        let rest = tiles.iter().find(|t| t.id == REST_TILE).unwrap();
        let left = u64::from(count) - shown;
        assert_eq!(rest.name, format!("{left} smaller items"));
        assert_eq!(rest.bytes, (1..=left).sum::<u64>());
        assert!(!rest.is_dir, "it can't be zoomed into");
        assert!(tiles.iter().any(|t| t.name == "f1000"));
    }

    #[test]
    fn by_types_sums_every_file_under_the_folder_by_extension() {
        let tiles = tiles_for(&tree(), 0, UsageBy::Types, UsageColours::Kind, RECT, NOW);
        let named: Vec<(&str, u64)> = tiles.iter().map(|t| (t.name.as_str(), t.bytes)).collect();
        assert_eq!(named, [(".mkv", 600), (".jpg", 300), (".txt", 100)]);
    }

    #[test]
    fn age_colours_and_hit_tests() {
        let tiles = tiles_for(&tree(), 0, UsageBy::Folders, UsageColours::Age, RECT, NOW);
        let ages: Vec<&str> = tiles.iter().map(|t| t.colour.as_str()).collect();
        // big.mkv is over a year old; pics' newest is 2 days; notes.txt a day.
        assert_eq!(ages, ["age-3", "age-0", "age-0"]);
        let first = &tiles[0].rect;
        let hit = tile_at(&tiles, first.x + first.w / 2.0, first.y + first.h / 2.0);
        assert_eq!(hit.map(|t| t.name.as_str()), Some("big.mkv"));
        assert!(tile_at(&tiles, -5.0, -5.0).is_none());
        assert_eq!(age_of(NOW - 20 * DAY, NOW), "age-1");
        assert_eq!(age_of(NOW - 200 * DAY, NOW), "age-2");
        assert_eq!(kind_of("Setup.EXE"), "programs");
        assert_eq!(kind_of("a.zip"), "archives");
        assert_eq!(kind_of("song.flac"), "audio");
        assert_eq!(kind_of("report.pdf"), "documents");
        assert_eq!(kind_of("main.rs"), "code");
        assert_eq!(kind_of("README"), "other");
    }
}
