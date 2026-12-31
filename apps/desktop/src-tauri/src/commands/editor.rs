//! The text editor (DESIGN FR-14): one window, many files, each saved in the encoding and
//! line ends it came with; a file bigger than `[editor] bound` opens read-only, its lines
//! read through a line index.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use files_core::{ErrorCode, IpcError};
use files_settings::EditorState;
use files_text::{Eol, LineIndex, OpenedText};
use serde::{Deserialize, Serialize};
use tauri::{EventTarget, Manager};
use tauri_specta::Event;

use crate::AppState;
use crate::commands::ops::{ItemsRequest, full_path, resolve};
use crate::recovery::{KeptCopy, UnsavedText};

/// The editor window's label: there is one, holding every file as a tab.
pub const EDITOR: &str = "editor";

/// Files waiting for the editor window, indexes of files too big to edit, and whether a
/// tab holds unsaved changes (closing the window then asks first).
#[derive(Default)]
pub struct Editors {
    pending: Mutex<Opening>,
    /// The editor window listens for files now (it asked for its session).
    listening: AtomicBool,
    indexes: IndexCache<LineIndex>,
    unsaved: AtomicBool,
    /// Each unsaved tab's text as the window last sent it, by tab, kept as copies if
    /// Windows ends the session anyway (DESIGN 10).
    texts: Mutex<BTreeMap<u32, UnsavedText>>,
    json: Mutex<JsonTrees>,
    /// The window's closes asked of its page.
    pub closes: EditorCloses,
}

/// What the editor window is to open: files, and kept copies to put back as unsaved
/// changes to their files.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Opening {
    paths: Vec<String>,
    restores: Vec<RestoredText>,
}

impl Editors {
    /// Whether closing the editor window waits for the person's answer.
    pub(crate) fn holds_window(&self) -> bool {
        self.unsaved.load(Ordering::SeqCst)
    }

    /// The unsaved tabs' text, as the window last sent each.
    pub(crate) fn unsaved_texts(&self) -> Vec<UnsavedText> {
        lock(&self.texts).values().cloned().collect()
    }

    /// The tabs whose text changed since the window last sent it, and which tabs are
    /// still unsaved: a tab no longer unsaved is dropped.
    fn keep_tabs(&self, request: KeepUnsavedRequest) {
        let mut texts = lock(&self.texts);
        for tab in request.changed {
            texts.insert(tab.id, tab.text);
        }
        texts.retain(|id, _| request.unsaved.contains(id));
    }

    /// What to open: back to send to the window when it listens; else kept for it.
    fn deliver(&self, opening: Opening) -> Option<Opening> {
        // Under the lock listen() takes: nothing slips between kept and sent.
        let mut pending = lock(&self.pending);
        if self.listening.load(Ordering::SeqCst) {
            return Some(opening);
        }
        pending.paths.extend(opening.paths);
        pending.restores.extend(opening.restores);
        None
    }

    /// The window listens from now on: what was kept for it.
    fn listen(&self) -> Opening {
        let mut pending = lock(&self.pending);
        self.listening.store(true, Ordering::SeqCst);
        std::mem::take(&mut *pending)
    }

    /// The window closed: files wait for the next one.
    fn stop_listening(&self) {
        self.listening.store(false, Ordering::SeqCst);
    }

    /// The editor window is gone, with every tab: its indexes and JSON trees go, files
    /// wait for the next window, and nothing is unsaved any more, even when it went
    /// without its own prompt (review H11).
    fn window_closed(&self) {
        self.indexes.clear();
        lock(&self.json).0.clear();
        self.stop_listening();
        self.unsaved.store(false, Ordering::SeqCst);
        lock(&self.texts).clear();
        self.closes.reset();
    }
}

/// Indexes by file, each built again when its file's size changed, and built once
/// however many ask at the same moment (final review I1).
struct IndexCache<T> {
    entries: Mutex<HashMap<String, (u64, Arc<T>)>>,
    building: Mutex<()>,
}

impl<T> Default for IndexCache<T> {
    fn default() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            building: Mutex::new(()),
        }
    }
}

impl<T> IndexCache<T> {
    fn get_or_build(
        &self,
        key: &str,
        size: u64,
        build: impl FnOnce() -> std::io::Result<T>,
    ) -> std::io::Result<Arc<T>> {
        if let Some(index) = self.cached(key, size) {
            return Ok(index);
        }
        // One build at a time: whoever waited takes what the first one built.
        // SIMPLIFICATION: one lock for every file; two big files opening at once wait for
        // each other's index (seconds), where a lock per file would let both build.
        let _building = lock(&self.building);
        if let Some(index) = self.cached(key, size) {
            return Ok(index);
        }
        let index = Arc::new(build()?);
        lock(&self.entries).insert(key.to_owned(), (size, Arc::clone(&index)));
        Ok(index)
    }

    /// The index built for `key` at `size`, if there is one.
    fn cached(&self, key: &str, size: u64) -> Option<Arc<T>> {
        lock(&self.entries)
            .get(key)
            .filter(|(built_for, _)| *built_for == size)
            .map(|(_, index)| Arc::clone(index))
    }

    fn clear(&self) {
        lock(&self.entries).clear();
    }
}

/// Sent to the editor window when it's closed with unsaved changes: it asks what to do,
/// then closes itself again once they're saved or let go.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct EditorCloseAsked {
    pub asked: bool,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct EditorUnsavedRequest {
    pub unsaved: bool,
}

/// The editor window says whether a tab holds unsaved changes.
#[tauri::command(async)]
pub fn editor_mark_unsaved(state: tauri::State<'_, AppState>, request: EditorUnsavedRequest) {
    state
        .editors
        .unsaved
        .store(request.unsaved, Ordering::SeqCst);
}

/// An unsaved tab's text, by the tab's id in the editor window.
#[derive(Debug, Deserialize, specta::Type)]
pub struct KeptTab {
    pub id: u32,
    pub text: UnsavedText,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct KeepUnsavedRequest {
    /// The tabs whose text changed since the window last sent it.
    pub changed: Vec<KeptTab>,
    /// Every tab still unsaved; the others are dropped.
    pub unsaved: Vec<u32>,
}

/// The editor window sends what changed in its unsaved tabs (nothing left once
/// everything is saved), so a Windows restart that won't wait still leaves a copy
/// (DESIGN 10).
#[tauri::command(async)]
pub fn editor_keep_unsaved(state: tauri::State<'_, AppState>, request: KeepUnsavedRequest) {
    state.editors.keep_tabs(request);
}

/// What earlier session ends and crashed editor windows' closes kept of the editor's
/// unsaved text and nobody has answered for yet: given to one window only, the one in
/// front when the first window asked.
#[tauri::command(async)]
pub fn recovery_waiting(app: tauri::AppHandle, window: tauri::Window) -> Vec<KeptCopy> {
    let state = app.state::<AppState>();
    let is_chosen = state.recovery.offers_in(window.label(), || {
        let windows = app.webview_windows();
        asking_pane_window(
            windows
                .iter()
                .map(|(label, w)| (label.as_str(), w.is_focused().unwrap_or(false))),
        )
    });
    if !is_chosen {
        return Vec::new();
    }
    state.recovery.waiting()
}

/// The window a start-up question goes to, among those that ask them (main and the pane
/// windows; a viewer or the editor in front doesn't count).
fn asking_pane_window<'a>(windows: impl IntoIterator<Item = (&'a str, bool)>) -> Option<String> {
    crate::window::asking_label(
        windows
            .into_iter()
            .filter(|(l, _)| *l == "main" || l.starts_with("files-")),
    )
}

/// A kept copy put back in the editor: as unsaved changes to its file, written the way
/// it was, or as a new text when the file is gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct RestoredText {
    /// The original file, when it's still there; None opens a new text.
    pub path: Option<String>,
    pub name: String,
    pub text: String,
    pub encoding: String,
    pub bom: bool,
    pub eol: Eol,
    /// The file as the tab knew it when the copy was kept, which a save checks against.
    pub stamp: Option<FileStamp>,
}

/// What Open puts back, what it couldn't (each named), and the copies whose rounds are
/// answered: every round whose copies were all put back, or are gone.
#[derive(Debug, Default)]
struct PutBack {
    restores: Vec<RestoredText>,
    problems: Vec<String>,
    answered: Vec<KeptCopy>,
}

/// What Open puts back for `copies`: each copy's text, read only from the recovery folder
/// and only while it's still offered (a second answer restores nothing). The newest copy
/// of each file binds to that file while it exists, with the stamp it was kept with
/// (review W3, W4); older copies of it open as new texts named with when they were kept.
/// A copy that won't read is named and its round stays offered (W5); one that's gone is
/// named (W7).
fn put_back(recovery: &crate::recovery::Recovery, copies: &[KeptCopy]) -> PutBack {
    let offered: Vec<&KeptCopy> = copies
        .iter()
        .filter(|c| recovery.is_waiting(Path::new(&c.copy)))
        .collect();
    let round = |kept: &KeptCopy| recovery.round_of(Path::new(&kept.copy));
    let when = |kept: &KeptCopy| {
        round(kept)
            .and_then(|f| f.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default()
    };
    // Each file's newest round (case aside, as Windows compares paths).
    let mut newest: HashMap<String, String> = HashMap::new();
    for kept in &offered {
        if let Some(original) = &kept.original {
            let at = when(kept);
            let seen = newest.entry(original.to_lowercase()).or_default();
            if at > *seen {
                *seen = at;
            }
        }
    }
    let mut put = PutBack::default();
    let mut unfinished = std::collections::HashSet::new();
    for kept in &offered {
        let copy = Path::new(&kept.copy);
        let what = format!(
            "{} ({})",
            kept.name,
            kept.original.as_deref().unwrap_or("a new text")
        );
        if !copy.exists() {
            put.problems.push(format!(
                "The copy of {what} is gone, so Files couldn't put it back."
            ));
            continue;
        }
        let text = match std::fs::read_to_string(copy) {
            Ok(text) => text,
            Err(e) => {
                put.problems.push(format!(
                    "Files couldn't put back {what} from {}: {e}. It's offered again at the next start.",
                    copy.display()
                ));
                if let Some(folder) = round(kept) {
                    unfinished.insert(folder);
                }
                continue;
            }
        };
        let at = when(kept);
        let is_newest = kept
            .original
            .as_ref()
            .is_none_or(|o| newest.get(&o.to_lowercase()) == Some(&at));
        let name = if kept.name.is_empty() {
            copy.file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
        } else {
            kept.name.clone()
        };
        let (path, name, stamp) = if is_newest {
            let path = kept.original.clone().filter(|p| Path::new(p).is_file());
            (path, name, kept.stamp.clone())
        } else {
            (None, format!("{name} (kept {})", shown_time(&at)), None)
        };
        put.restores.push(RestoredText {
            path,
            name,
            text,
            encoding: kept.encoding.clone(),
            bom: kept.bom,
            eol: kept.eol,
            stamp,
        });
    }
    put.answered = offered
        .into_iter()
        .filter(|kept| round(kept).is_none_or(|f| !unfinished.contains(&f)))
        .cloned()
        .collect();
    put
}

/// A round's time as people read it: "2026-12-31 18-02-11" is "2026-12-31 18:02".
fn shown_time(kept_at: &str) -> String {
    let Some((date, time)) = kept_at.split_once(' ') else {
        return kept_at.to_owned();
    };
    let mut parts = time.split('-');
    match (parts.next(), parts.next()) {
        (Some(hours), Some(minutes)) => format!("{date} {hours}:{minutes}"),
        _ => kept_at.to_owned(),
    }
}

/// What Open couldn't put back, each named, to show in a note.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct RecoveryOpened {
    pub problems: Vec<String>,
}

/// Opens kept copies in the editor as unsaved changes to their own files (Ctrl+S saves
/// the file, never the copy), and stops offering the rounds put back whole; the copies
/// stay on disk.
#[tauri::command(async)]
pub fn recovery_open(app: tauri::AppHandle, copies: Vec<KeptCopy>) -> RecoveryOpened {
    let state = app.state::<AppState>();
    let put = put_back(&state.recovery, &copies);
    let mut problems = put.problems;
    if !put.restores.is_empty() {
        let opening = Opening {
            paths: Vec::new(),
            restores: put.restores,
        };
        if !open_in_editor_with(&app, opening) {
            problems.push(
                "The editor window didn't open, so Files offers the copies again at the next start."
                    .to_owned(),
            );
            return RecoveryOpened { problems };
        }
    }
    state.recovery.answered(&put.answered);
    RecoveryOpened { problems }
}

/// Leaves kept copies where they are and stops offering them.
#[tauri::command(async)]
pub fn recovery_leave(state: tauri::State<'_, AppState>, copies: Vec<KeptCopy>) {
    state.recovery.answered(&copies);
}

/// What a close request does to the editor window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorCloseStep {
    Close,
    /// Its page is asked, this ask's number.
    Ask(u64),
}

#[derive(Debug, Default)]
struct CloseState {
    next: u64,
    /// The ask the page hasn't said it heard yet.
    unheard: Option<u64>,
    /// The page never heard an ask: the next close goes through.
    is_let_go: bool,
}

/// The editor window's closes while it holds unsaved changes (review W2): its page is
/// asked, and a page that never says it heard (crashed, or stuck) lets the window go after
/// the wait, its unsaved text kept for the next start, as the PDF reader's does.
#[derive(Default)]
pub struct EditorCloses(Mutex<CloseState>);

impl EditorCloses {
    /// A close of the editor window: it closes, or its page is asked.
    pub fn on_close_requested(&self, holds_unsaved: bool) -> EditorCloseStep {
        let mut state = lock(&self.0);
        if !holds_unsaved || state.is_let_go {
            state.is_let_go = false;
            state.unheard = None;
            return EditorCloseStep::Close;
        }
        state.next += 1;
        state.unheard = Some(state.next);
        EditorCloseStep::Ask(state.next)
    }

    /// The page heard the ask: the person answers it.
    pub fn heard(&self) {
        lock(&self.0).unheard = None;
    }

    /// The wait for `ask` ended: true when the page never heard it, so the window goes.
    pub fn expired(&self, ask: u64) -> bool {
        let mut state = lock(&self.0);
        if state.unheard != Some(ask) {
            return false;
        }
        state.unheard = None;
        state.is_let_go = true;
        true
    }

    /// The window is gone: a new one starts afresh.
    fn reset(&self) {
        *lock(&self.0) = CloseState::default();
    }
}

/// True when the editor window must not close yet: it holds unsaved changes, and its page
/// has been asked to let the person decide.
pub fn ask_before_closing(app: &tauri::AppHandle) -> bool {
    let state = app.state::<AppState>();
    let holds_unsaved = state.editors.holds_window();
    let EditorCloseStep::Ask(ask) = state.editors.closes.on_close_requested(holds_unsaved) else {
        return false;
    };
    let asked = EditorCloseAsked { asked: true };
    if let Err(e) = asked.emit_to(app, EventTarget::webview_window(EDITOR)) {
        // Unasked, it closes: a window that can't be closed is worse than lost changes.
        tracing::warn!(error = %e, "the editor wasn't asked about its unsaved changes");
        return false;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(crate::commands::readers::CLOSE_WAIT);
        let state = app.state::<AppState>();
        if !state.editors.closes.expired(ask) {
            return;
        }
        // A page that can't answer can't save: its text is kept, and offered at the next
        // start, before the window goes.
        if let Err(e) = state.recovery.keep_apart(&state.editors.unsaved_texts()) {
            tracing::warn!(error = %e, "the unsaved text of an editor that didn't answer wasn't all kept");
        }
        if let Some(window) = app.get_webview_window(EDITOR)
            && let Err(e) = window.close()
        {
            tracing::warn!(error = %e, "an editor that didn't answer wasn't closed");
        }
    });
    true
}

/// The editor's page heard it was asked to close, and asks the person.
#[tauri::command]
pub fn editor_close_heard(state: tauri::State<'_, AppState>) {
    state.editors.closes.heard();
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sent to the editor window when files or kept copies are opened while it's open.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct EditorOpenFiles {
    pub paths: Vec<String>,
    pub restores: Vec<RestoredText>,
}

/// Opens `paths` as tabs: in the editor window when it's open (brought forward), else in
/// a new one beside the window in front.
pub fn open_in_editor(app: &tauri::AppHandle, paths: Vec<String>) {
    open_in_editor_with(
        app,
        Opening {
            paths,
            restores: Vec::new(),
        },
    );
}

/// Opens files and kept copies in the editor window, as `open_in_editor` does; false when
/// the window couldn't be built (what it was to show is dropped with it).
fn open_in_editor_with(app: &tauri::AppHandle, opening: Opening) -> bool {
    let state = app.state::<AppState>();
    if let Some(window) = app.get_webview_window(EDITOR) {
        // A window still loading takes the files with its session (final review M6).
        if let Some(Opening { paths, restores }) = state.editors.deliver(opening) {
            let event = EditorOpenFiles { paths, restores };
            if let Err(e) = event.emit_to(app, EventTarget::webview_window(EDITOR)) {
                tracing::warn!(error = %e, "the editor wasn't told of the files to open");
            }
        }
        let _ = window.unminimize();
        let _ = window.set_focus();
        return true;
    }
    {
        let mut pending = lock(&state.editors.pending);
        pending.paths.extend(opening.paths);
        pending.restores.extend(opening.restores);
    }
    let place = crate::window::front_window(app).and_then(|w| crate::commands::viewer::near(&w));
    let look = state.settings.config().look.clone();
    if let Err(e) = crate::window::build_window(app, EDITOR, &look, place.as_ref()) {
        tracing::warn!(error = %e, "the editor window didn't open");
        *lock(&state.editors.pending) = Opening::default();
        return false;
    }
    true
}

/// Opens what is chosen in a pane in Files' editor (F3, "Open in text editor"); folders
/// are left out, and a choice of folders only is refused.
#[tauri::command(async)]
pub fn editor_show(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ItemsRequest,
) -> Result<(), IpcError> {
    let paths = resolve(request.items, &window, &state)?;
    let files: Vec<String> = paths
        .iter()
        .filter(|p| !files_win::verbatim(p).is_dir())
        .map(|p| p.display().to_string())
        .collect();
    if files.is_empty() {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "The text editor opens files; a folder opens in Files.",
        ));
    }
    open_in_editor(window.app_handle(), files);
    Ok(())
}

/// What the editor window starts with: the tabs saved last time, and the files and kept
/// copies waiting for it.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct EditorSession {
    pub saved: EditorState,
    pub open: Vec<String>,
    pub restores: Vec<RestoredText>,
}

/// The window asks once it listens for files: what it starts with, and from now on
/// files come to it as they're opened.
#[tauri::command(async)]
pub fn editor_session(state: tauri::State<'_, AppState>) -> EditorSession {
    let saved = files_settings::State::load(state.settings.dir()).0.editor;
    let Opening { paths, restores } = state.editors.listen();
    EditorSession {
        saved,
        open: paths,
        restores,
    }
}

/// Keeps the editor's tabs and folder pane for next launch.
#[tauri::command(async)]
pub fn editor_keep(
    state: tauri::State<'_, AppState>,
    request: EditorState,
) -> Result<(), IpcError> {
    files_settings::save_editor(state.settings.dir(), &request).map_err(|e| {
        IpcError::new(ErrorCode::Internal, "The editor's tabs weren't kept.")
            .with_detail(e.to_string())
    })
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct EditorPathRequest {
    pub path: String,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct EditorOpenRequest {
    pub path: String,
    /// Reopen with encoding…: the encoding to read the file in; None for the one found.
    pub encoding: Option<String>,
}

/// A file for the editor (and F5's reload, and Reopen with encoding…). A copy of a file
/// inside an archive opens read-only: edits can't go back into the archive.
#[tauri::command(async)]
pub fn editor_open(
    state: tauri::State<'_, AppState>,
    request: EditorOpenRequest,
) -> Result<OpenedText, IpcError> {
    let path = disk_path(&request.path)?;
    // A save of this file stopped between its two renames is undone first.
    if let Ok(target) = through_links(&path)
        && let Err(e) = recover_interrupted_save(&target)
    {
        tracing::warn!(error = %e, "a stopped save of the file couldn't be undone");
    }
    let bound = u64::from(state.settings.config().editor.bound.clamp(8, 1024)) << 20;
    let mut opened = files_text::open_text_as(
        &path,
        files_text::editing_limit(bound),
        request.encoding.as_deref(),
    )
    .map_err(|e| about(&path, e))?;
    if let Some(note) = archive_copy_note(&path) {
        opened.read_only = true;
        opened.note = Some(note);
    }
    Ok(opened)
}

/// The path the editor reads and writes `text` through: its `\\?\` form, so a file named
/// `a.` or `nul.txt` is the one opened and saved (B-19).
fn disk_path(text: &str) -> Result<std::path::PathBuf, IpcError> {
    Ok(files_win::verbatim(&full_path(text)?))
}

/// An error about `path`, naming it as people write it (without `\\?\`).
fn about(path: &Path, e: std::io::Error) -> IpcError {
    let error = IpcError::from(e);
    let text = path.display().to_string();
    let plain = match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned(),
    };
    let message = format!("“{plain}”: {}", error.message);
    IpcError { message, ..error }
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EditorSaveRequest {
    pub path: String,
    pub text: String,
    pub encoding: String,
    pub bom: bool,
    pub eol: Eol,
    /// The file as the tab last read or saved it: a file that differs now was changed by
    /// another program, and the save asks first. None: write whatever is there (a new
    /// text, Save as, or Overwrite chosen).
    pub expected: Option<FileStamp>,
    /// Whether a file already under the name may be replaced: the tab's own file, or
    /// Replace chosen; false for Save as onto a name, which asks first when it's taken.
    pub replace: bool,
}

/// A file's size and last change, after a save or when followed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FileStamp {
    #[specta(type = u32)]
    pub size: u64,
    #[specta(type = u32)]
    pub modified_ms: i64,
}

/// What a save did, or why it waits for an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SaveOutcome {
    /// Saved: the file as it is now.
    Saved { stamp: FileStamp },
    /// Not saved: another program changed the file since the tab read it (as it is now).
    Changed { stamp: FileStamp },
    /// Not saved: Save as names a file that is there already.
    Exists,
}

/// Whether a save may write: None to write; else why it waits for the person's answer.
/// `now` is the file under the name (None: no file there).
fn save_check(
    now: Option<&FileStamp>,
    expected: Option<&FileStamp>,
    replace: bool,
) -> Option<SaveOutcome> {
    let now = now?;
    if !replace {
        return Some(SaveOutcome::Exists);
    }
    match expected {
        Some(then) if then != now => Some(SaveOutcome::Changed { stamp: now.clone() }),
        _ => None,
    }
}

pub(crate) fn stamp_of(path: &Path) -> std::io::Result<FileStamp> {
    let meta = std::fs::metadata(path)?;
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    Ok(FileStamp {
        size: meta.len(),
        modified_ms,
    })
}

/// Saves a tab: its text in the encoding and line ends it came with, written beside the
/// file first and swapped in whole, so a failed save leaves the old file as it was. A
/// file changed by another program since the tab read it, or a name Save as finds
/// taken, waits for the person's answer instead (final review C1, C2).
#[tauri::command(async)]
pub fn editor_save(request: EditorSaveRequest) -> Result<SaveOutcome, IpcError> {
    let path = disk_path(&request.path)?;
    let bytes =
        files_text::prepare_save(&request.text, &request.encoding, request.bom, request.eol)
            .map_err(|e| {
                IpcError::new(
                    ErrorCode::Invalid,
                    format!(
                        "Not saved: {e}. Save with encoding… saves it in another one (UTF-8 keeps every character)."
                    ),
                )
            })?;
    let target = through_links(&path).map_err(|e| about(&path, e))?;
    recover_interrupted_save(&target).map_err(|e| about(&path, e))?;
    let now = match stamp_of(&target) {
        Ok(stamp) => Some(stamp),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(about(&path, e)),
    };
    if let Some(wait) = save_check(now.as_ref(), request.expected.as_ref(), request.replace) {
        return Ok(wait);
    }
    write_document(&path, &bytes).map_err(|e| about(&path, e))?;
    let stamp = stamp_of(&target).map_err(|e| about(&path, e))?;
    Ok(SaveOutcome::Saved { stamp })
}

/// The temporary file and the backup a save of `target` makes beside it: short names of
/// their own (so the user's own `<name>.files-partial` is never touched, and a name of
/// 250 characters still saves), the same for the same file in any build of Files
/// (FNV-1a over the name as Windows compares it), so a save stopped between
/// ReplaceFileW's two renames is found again when the file is next opened or saved.
pub(crate) fn save_names(target: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let name = target
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let mut hash: u32 = 0x811c_9dc5;
    for byte in name.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    (
        target.with_file_name(format!("~files-{hash:08x}.tmp")),
        target.with_file_name(format!("~files-{hash:08x}.old")),
    )
}

/// ReplaceFileW is two renames. Stopped between them (a crash, or antivirus holding the
/// new file: ERROR_UNABLE_TO_MOVE_REPLACEMENT_2), no file is left under the name, only
/// the backup (the old text) and the temporary (the new): the old file goes back, as
/// files-settings does for its own files.
pub(crate) fn recover_interrupted_save(target: &Path) -> std::io::Result<()> {
    let (partial, old) = save_names(target);
    if target.try_exists()? || !old.try_exists()? || !partial.try_exists()? {
        return Ok(());
    }
    std::fs::rename(&old, target)?;
    let _ = std::fs::remove_file(&partial);
    Ok(())
}

/// After a swap that failed: the old file goes back when the name was left empty, and
/// the new text is never deleted while the name is empty (it's all there is of the file
/// then).
fn undo_failed_swap(target: &Path, partial: &Path, old: &Path) {
    if !target.try_exists().unwrap_or(true)
        && old.try_exists().unwrap_or(false)
        && let Err(e) = std::fs::rename(old, target)
    {
        tracing::warn!(error = %e, "the file's old copy couldn't go back under its name");
    }
    if target.try_exists().unwrap_or(false) {
        let _ = std::fs::remove_file(partial);
    }
}

/// The file a save of `path` writes: a symbolic link's target, so the link stays a link
/// (ReplaceFileW would put a plain file in its place).
fn through_links(path: &Path) -> std::io::Result<std::path::PathBuf> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => std::fs::canonicalize(path),
        _ => Ok(path.to_path_buf()),
    }
}

/// Writes `bytes` in `path`'s place: see write_document_with.
pub(crate) fn write_document(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_document_with(path, |file| file.write_all(bytes))
}

/// Writes what `write` puts in a short temporary file beside `path` (through a symbolic
/// link, beside its target), flushed to disk, then puts it in the file's place in one
/// step, which keeps the file's attributes and permissions. A save stopped earlier is
/// undone first; a failed swap puts the old file back.
pub(crate) fn write_document_with(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let target = through_links(path)?;
    recover_interrupted_save(&target)?;
    let (partial, old) = save_names(&target);
    // A temporary left by a save that never reached the swap holds nothing kept.
    if let Err(e) = std::fs::remove_file(&partial)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(e);
    }
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial)
        .and_then(|mut file| {
            write(&mut file)?;
            file.sync_all()
        });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    if let Err(e) = files_win::replace_file(&partial, &target, &old) {
        undo_failed_swap(&target, &partial, &old);
        return Err(e);
    }
    // ReplaceFileW kept the old file as a backup; the new one is safely in place now.
    if let Err(e) = std::fs::remove_file(&old)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(error = %e, "the editor's backup copy stayed beside the file");
    }
    Ok(())
}

/// A file's size and last change (Alt+F follows a growing file by these).
#[tauri::command(async)]
pub fn editor_stamp(request: EditorPathRequest) -> Result<FileStamp, IpcError> {
    let path = disk_path(&request.path)?;
    stamp_of(&path).map_err(|e| about(&path, e))
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EditorLinesRequest {
    pub path: String,
    #[specta(type = u32)]
    pub first: u64,
    pub count: u32,
}

/// Some lines of a file too big to edit.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EditorLines {
    pub lines: Vec<String>,
    /// The file's lines when it was last indexed.
    #[specta(type = u32)]
    pub total: u64,
}

/// The index of `path`, built again when the file's length changed (Alt+F).
fn index_of(state: &AppState, path: &Path) -> Result<Arc<LineIndex>, IpcError> {
    let key = path.display().to_string().to_lowercase();
    let size = std::fs::metadata(path).map_err(|e| about(path, e))?.len();
    state
        .editors
        .indexes
        .get_or_build(&key, size, || LineIndex::build(path))
        .map_err(|e| about(path, e))
}

#[tauri::command(async)]
pub fn editor_lines(
    state: tauri::State<'_, AppState>,
    request: EditorLinesRequest,
) -> Result<EditorLines, IpcError> {
    let path = disk_path(&request.path)?;
    let index = index_of(&state, &path)?;
    let lines = index
        .lines(request.first, request.count.min(10_000))
        .map_err(|e| about(&path, e))?;
    Ok(EditorLines {
        lines,
        total: index.line_count(),
    })
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EditorByteRequest {
    pub path: String,
    #[specta(type = u32)]
    pub offset: u64,
}

/// The line (from 0) that byte `offset` of a big file is on (Ctrl+G `@byte`).
#[tauri::command(async)]
pub fn editor_line_at_byte(
    state: tauri::State<'_, AppState>,
    request: EditorByteRequest,
) -> Result<u32, IpcError> {
    let path = disk_path(&request.path)?;
    let index = index_of(&state, &path)?;
    let line = index
        .line_at_byte(request.offset)
        .map_err(|e| about(&path, e))?;
    Ok(u32::try_from(line).unwrap_or(u32::MAX))
}

/// A path setting (`[editor] vimrc`, each of `protobuf_descriptors`) as a full path: `~\`
/// (or `~/`) is the home folder; None for none, or for a relative path, which would
/// depend on where Files happened to start.
fn setting_path(setting: &str, home: &Path) -> Option<std::path::PathBuf> {
    let setting = setting.trim();
    let rest = setting
        .strip_prefix("~\\")
        .or_else(|| setting.strip_prefix("~/"));
    let path = match rest {
        Some(rest) => home.join(rest),
        None => std::path::PathBuf::from(setting),
    };
    (!setting.is_empty() && path.is_absolute()).then_some(path)
}

/// A vimrc bigger than this isn't one (and isn't read whole into the window).
const VIMRC_LIMIT: u64 = 1 << 20;

/// The vimrc's text, invalid UTF-8 shown as U+FFFD; one over 1 MB is refused.
fn read_vimrc(path: &Path) -> std::io::Result<String> {
    if std::fs::metadata(path)?.len() > VIMRC_LIMIT {
        return Err(std::io::Error::other("it's over 1 MB, too big for a vimrc"));
    }
    Ok(String::from_utf8_lossy(&std::fs::read(path)?).into_owned())
}

/// The vimrc `[editor] vimrc` names, for vim mode.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct VimrcText {
    pub path: String,
    pub text: String,
}

/// Reads the vimrc `[editor] vimrc` names; None when it names none.
#[tauri::command(async)]
pub fn editor_vimrc(state: tauri::State<'_, AppState>) -> Result<Option<VimrcText>, IpcError> {
    let setting = state.settings.config().editor.vimrc.clone();
    let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from);
    let Some(path) = setting_path(&setting, home.as_deref().unwrap_or(Path::new(""))) else {
        if setting.trim().is_empty() {
            return Ok(None);
        }
        return Err(IpcError::new(
            ErrorCode::Invalid,
            format!("Your vimrc “{setting}” isn't a full path (or one starting at ~\\)."),
        ));
    };
    let text = read_vimrc(&files_win::verbatim(&path)).map_err(|e| {
        IpcError::new(
            ErrorCode::NotFound,
            format!("Your vimrc “{}” couldn't be read: {e}", path.display()),
        )
    })?;
    Ok(Some(VimrcText {
        path: path.display().to_string(),
        text,
    }))
}

/// The inspector reads this much of a file's start.
const INSPECT_LIMIT: u64 = 1 << 20;

/// Alt+I's look at the file at `path` (its first 1 MB), with `descriptors` (`[editor]
/// protobuf_descriptors`: `;`-separated, each a full path or one starting at `~\`) to
/// decode protobuf with. A descriptor it can't use is one of the problems it lists.
fn inspect_file(
    path: &Path,
    descriptors: &str,
    home: &Path,
) -> Result<files_text::Inspection, IpcError> {
    use std::io::Read as _;
    let mut head = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(INSPECT_LIMIT).read_to_end(&mut head))
        .map_err(|e| about(path, e))?;
    let mut problems = Vec::new();
    let mut paths = Vec::new();
    for named in descriptors
        .split(';')
        .map(str::trim)
        .filter(|n| !n.is_empty())
    {
        match setting_path(named, home) {
            Some(full) => paths.push(full),
            None => problems.push(format!(
                "“{named}” (protobuf_descriptors) isn't a full path, or one starting at ~\\."
            )),
        }
    }
    let mut found = files_text::inspect(&head, &paths);
    problems.append(&mut found.problems);
    found.problems = problems;
    Ok(found)
}

/// The inspector's look at a file (Alt+I).
#[tauri::command(async)]
pub fn editor_inspect(
    state: tauri::State<'_, AppState>,
    request: EditorPathRequest,
) -> Result<files_text::Inspection, IpcError> {
    let descriptors = state.settings.config().editor.protobuf_descriptors.clone();
    let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from);
    inspect_file(
        &disk_path(&request.path)?,
        &descriptors,
        home.as_deref().unwrap_or(Path::new("")),
    )
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ConvertIndentRequest {
    pub text: String,
    pub to: files_text::Indent,
    /// The columns a level takes in the text as it is (a tab reaches the next stop).
    pub tab_width: u8,
}

/// Convert indentation to spaces / to tabs / Indent with…: the text re-indented.
#[tauri::command(async)]
pub fn editor_convert_indent(request: ConvertIndentRequest) -> String {
    files_text::convert_indent(&request.text, request.to, request.tab_width.clamp(1, 16))
}

/// Text as the clipboard keeps it (CF_UNICODETEXT): UTF-16, ending in a NUL.
fn text_to_clip(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// The clipboard's text, up to its NUL.
pub(crate) fn clip_to_text(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|&unit| unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// The clipboard's text, for the JSON tree's paste (p, P).
#[tauri::command(async)]
pub fn editor_clipboard_get() -> Result<Option<String>, IpcError> {
    Ok(files_win::clipboard_get(files_win::ClipFormat::Text)?.map(|b| clip_to_text(&b)))
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct ClipboardTextRequest {
    pub text: String,
}

/// Puts text on the clipboard (the JSON tree's yy, ym, yk, Y; Copy JSON path).
#[tauri::command(async)]
pub fn editor_clipboard_set(request: ClipboardTextRequest) -> Result<(), IpcError> {
    files_win::clipboard_set(&[(files_win::ClipFormat::Text, text_to_clip(&request.text))])?;
    Ok(())
}

/// The trees of JSON files too big to edit, by path, each read again when its file
/// changes size.
#[derive(Default)]
pub struct JsonTrees(HashMap<String, (u64, files_text::JsonIndex)>);

impl JsonTrees {
    fn tree(&mut self, path: &Path) -> std::io::Result<&mut files_text::JsonIndex> {
        let key = path.display().to_string().to_lowercase();
        let size = std::fs::metadata(path)?.len();
        let stale = self.0.get(&key).is_none_or(|(s, _)| *s != size);
        if stale {
            self.0
                .insert(key.clone(), (size, files_text::JsonIndex::open(path)?));
        }
        Ok(&mut self.0.get_mut(&key).expect("just put there").1)
    }

    fn children(
        &mut self,
        path: &Path,
        node: Option<files_text::NodeId>,
        first: u32,
        count: u32,
    ) -> std::io::Result<Vec<files_text::NodeView>> {
        let tree = self.tree(path)?;
        let node = node.unwrap_or_else(|| tree.root());
        tree.children(node, first, count)
    }

    fn path(&self, path: &Path, node: files_text::NodeId) -> String {
        let key = path.display().to_string().to_lowercase();
        self.0
            .get(&key)
            .map(|(_, tree)| tree.path_of(node))
            .unwrap_or_default()
    }

    fn value(&mut self, path: &Path, node: files_text::NodeId) -> std::io::Result<String> {
        self.tree(path)?.value_text(node, 64 << 20)
    }
}

/// How many children a big JSON file's top level has (its records, for JSONL), so the
/// row after a page can say "5000 of N shown" (final review I12). Counting reads the
/// whole file, so it uses a tree of its own: the shown tree keeps answering meanwhile.
#[tauri::command(async)]
pub fn editor_json_total(request: EditorPathRequest) -> Result<Option<u32>, IpcError> {
    let path = disk_path(&request.path)?;
    let mut tree = files_text::JsonIndex::open(&path).map_err(|e| about(&path, e))?;
    let root = tree.root();
    tree.child_total(root).map_err(|e| about(&path, e))
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct JsonChildrenRequest {
    pub path: String,
    /// None for the top level.
    #[specta(type = Option<f64>)]
    pub node: Option<u64>,
    pub first: u32,
    pub count: u32,
}

/// A JSON file too big to edit, as a tree: one container's children at a time.
#[tauri::command(async)]
pub fn editor_json_children(
    state: tauri::State<'_, AppState>,
    request: JsonChildrenRequest,
) -> Result<Vec<files_text::NodeView>, IpcError> {
    let path = disk_path(&request.path)?;
    lock(&state.editors.json)
        .children(&path, request.node, request.first, request.count.min(5_000))
        .map_err(|e| about(&path, e))
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct JsonNodeRequest {
    pub path: String,
    #[specta(type = f64)]
    pub node: u64,
}

/// A node's path in a big JSON file's tree (Copy JSON path).
#[tauri::command(async)]
pub fn editor_json_path(
    state: tauri::State<'_, AppState>,
    request: JsonNodeRequest,
) -> Result<String, IpcError> {
    let path = disk_path(&request.path)?;
    Ok(lock(&state.editors.json).path(&path, request.node))
}

/// A node's value as written, in a big JSON file (Enter, a picture, yy).
#[tauri::command(async)]
pub fn editor_json_value(
    state: tauri::State<'_, AppState>,
    request: JsonNodeRequest,
) -> Result<String, IpcError> {
    let path = disk_path(&request.path)?;
    lock(&state.editors.json)
        .value(&path, request.node)
        .map_err(|e| about(&path, e))
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct FindPictureRequest {
    pub value: String,
    /// The node's path, for the label over the picture.
    pub path: String,
}

/// A picture inside a JSON string, and the label Part II puts over it.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct JsonPicture {
    pub picture: files_text::FoundPicture,
    pub label: String,
}

/// The picture a JSON string holds (base64 or a data: URL), if it holds one.
#[tauri::command(async)]
pub fn editor_find_picture(request: FindPictureRequest) -> Option<JsonPicture> {
    let text = request.value.trim().trim_matches('"');
    let picture = files_text::find_pictures(text)?;
    let label = files_text::picture_label(&request.path, &picture);
    Some(JsonPicture { picture, label })
}

/// Whether the Markdown preview may show `path`: a picture that is a file.
fn previewable(path: &Path) -> bool {
    let is_picture = path
        .extension()
        .is_some_and(|ext| files_media::is_picture(&ext.to_string_lossy()));
    is_picture && files_win::verbatim(path).is_file()
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct PreviewUrlsRequest {
    pub paths: Vec<String>,
}

/// Links for the Markdown preview's pictures, each through a files-file token of this
/// window (DESIGN 7.2); None for a path that isn't a picture file.
#[tauri::command(async)]
pub fn editor_preview_urls(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: PreviewUrlsRequest,
) -> Vec<Option<String>> {
    request
        .paths
        .iter()
        .map(|text| {
            let path = full_path(text).ok()?;
            previewable(&path).then(|| {
                let token = state.file_tokens.mint(window.label(), path);
                format!("http://files-file.localhost/{token}")
            })
        })
        .collect()
}

/// A closed editor window's indexes go, and its unsaved mark.
pub fn forget(app: &tauri::AppHandle) {
    app.state::<AppState>().editors.window_closed();
}

/// Why a file opened from inside an archive opens read-only: it's a copy in Files'
/// folder of archive copies, and edits can't reach the archive (final review, ruled).
fn archive_copy_note(path: &Path) -> Option<String> {
    let folder = files_win::verbatim(&crate::commands::listing::archive_copies());
    let inside = format!("{}\\", folder.display()).to_lowercase();
    path.display()
        .to_string()
        .to_lowercase()
        .starts_with(&inside)
        .then(|| {
            "Opened read-only: it's a copy of a file inside an archive, and edits can't be saved back into the archive."
                .to_owned()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::listing::archive_copies;

    #[test]
    fn clipboard_text_goes_both_ways_as_utf16() {
        let bytes = text_to_clip("é😀\n");
        assert_eq!(bytes.len() % 2, 0);
        assert_eq!(&bytes[bytes.len() - 2..], [0, 0], "ends in a NUL");
        assert_eq!(clip_to_text(&bytes), "é😀\n");
        // What follows the NUL isn't text.
        let mut padded = text_to_clip("ab");
        padded.extend_from_slice(&[0x41, 0x00]);
        assert_eq!(clip_to_text(&padded), "ab");
    }

    #[test]
    fn a_big_json_files_tree_reads_level_by_level() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("big.json");
        std::fs::write(&path, r#"{"a":{"b":[1,2]}}"#).unwrap();
        let mut trees = JsonTrees::default();
        let top = trees.children(&path, None, 0, 10).unwrap();
        assert_eq!(top[0].label(), "a: {...} 1 key");
        let b = trees.children(&path, Some(top[0].node), 0, 10).unwrap();
        let items = trees.children(&path, Some(b[0].node), 0, 10).unwrap();
        assert_eq!(trees.path(&path, items[1].node), "a.b.1");
    }

    #[test]
    fn the_preview_shows_only_pictures_that_are_files() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.png"), b"png").unwrap();
        std::fs::write(d.path().join("notes.txt"), b"text").unwrap();
        std::fs::create_dir(d.path().join("folder.png")).unwrap();
        assert!(previewable(&d.path().join("a.png")));
        assert!(!previewable(&d.path().join("notes.txt")), "not a picture");
        assert!(!previewable(&d.path().join("folder.png")), "a folder");
        assert!(!previewable(&d.path().join("gone.png")), "not there");
    }

    #[test]
    fn the_vimrc_path_may_start_at_the_home_folder() {
        let home = Path::new(r"C:\Users\someone");
        assert_eq!(setting_path("", home), None);
        assert_eq!(setting_path("  ", home), None);
        let at_home = Some(std::path::PathBuf::from(r"C:\Users\someone\_vimrc"));
        assert_eq!(setting_path(r"~\_vimrc", home), at_home);
        assert_eq!(setting_path("~/_vimrc", home), at_home);
        assert_eq!(
            setting_path(r"D:\dots\vimrc", home),
            Some(std::path::PathBuf::from(r"D:\dots\vimrc"))
        );
        assert_eq!(setting_path("relative-vimrc", home), None);
    }

    #[test]
    fn a_vimrc_is_read_from_the_path_given_and_a_huge_one_refused() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("_vimrc");
        std::fs::write(&path, "set ts=2\r\nnnoremap ; :\r\n").unwrap();
        assert_eq!(read_vimrc(&path).unwrap(), "set ts=2\r\nnnoremap ; :\r\n");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(2 << 20).unwrap();
        drop(file);
        assert!(read_vimrc(&path).is_err());
    }

    #[test]
    fn the_inspector_reads_the_files_start_and_tells_of_descriptors_it_cant_use() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("note.asc");
        let mut text =
            b"-----BEGIN PGP MESSAGE-----\n\nhQEMA\n-----END PGP MESSAGE-----\n".to_vec();
        // Past the first 1 MB nothing is read: these words aren't counted.
        text.resize(1 << 20, b' ');
        text.extend(b" later later later later");
        std::fs::write(&file, &text).unwrap();
        let found = inspect_file(&file, r" relative.desc ;; ~\gone.desc", d.path()).unwrap();
        assert!(found.pgp_armor);
        assert!(found.top_words.iter().all(|(word, _)| word != "later"));
        assert_eq!(found.problems.len(), 2, "{:?}", found.problems);
        assert!(found.problems[0].contains("relative.desc"));
        assert!(found.problems[1].contains("gone.desc"));
        assert!(inspect_file(&d.path().join("none.bin"), "", d.path()).is_err());
    }

    #[test]
    fn an_index_is_built_once_however_many_ask_at_once() {
        let cache = IndexCache::<u32>::default();
        let builds = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    cache
                        .get_or_build("big.log", 10, || {
                            builds.fetch_add(1, Ordering::SeqCst);
                            std::thread::sleep(std::time::Duration::from_millis(100));
                            Ok(7)
                        })
                        .unwrap()
                });
            }
        });
        assert_eq!(builds.load(Ordering::SeqCst), 1);
        // The file grew: built again.
        let again = cache.get_or_build("big.log", 11, || Ok(8)).unwrap();
        assert_eq!(*again, 8);
    }

    fn paths(names: &[&str]) -> Opening {
        Opening {
            paths: names.iter().map(|&n| n.to_owned()).collect(),
            restores: Vec::new(),
        }
    }

    fn restored(text: &str) -> RestoredText {
        RestoredText {
            path: None,
            name: "New text".to_owned(),
            text: text.to_owned(),
            encoding: "UTF-8".to_owned(),
            bom: false,
            eol: Eol::Lf,
            stamp: None,
        }
    }

    #[test]
    fn files_opened_while_the_editor_loads_wait_for_it() {
        let editors = Editors::default();
        lock(&editors.pending).paths.push("first.txt".into());
        assert_eq!(
            editors.deliver(paths(&["a.txt"])),
            None,
            "kept for the window"
        );
        // Kept copies to put back wait with the files.
        let copy = Opening {
            paths: Vec::new(),
            restores: vec![restored("kept")],
        };
        assert_eq!(editors.deliver(copy), None);
        let waiting = editors.listen();
        assert_eq!(waiting.paths, ["first.txt", "a.txt"]);
        assert_eq!(waiting.restores, [restored("kept")]);
        assert_eq!(
            editors.deliver(paths(&["b.txt"])),
            Some(paths(&["b.txt"])),
            "the window listens: sent"
        );
        // The window closed: the next files wait for the next window.
        editors.stop_listening();
        assert_eq!(editors.deliver(paths(&["c.txt"])), None);
        assert_eq!(editors.listen(), paths(&["c.txt"]));
    }

    fn unsaved(name: &str, text: &str) -> UnsavedText {
        UnsavedText {
            path: Some(format!(r"C:\work\{name}")),
            name: name.to_owned(),
            text: text.to_owned(),
            encoding: "UTF-8".to_owned(),
            bom: false,
            eol: Eol::Lf,
            stamp: None,
        }
    }

    #[test]
    fn the_editor_sends_only_the_tabs_that_changed() {
        let editors = Editors::default();
        editors.keep_tabs(KeepUnsavedRequest {
            changed: vec![
                KeptTab {
                    id: 1,
                    text: unsaved("a.txt", "a1"),
                },
                KeptTab {
                    id: 2,
                    text: unsaved("b.txt", "b1"),
                },
            ],
            unsaved: vec![1, 2],
        });
        // Only b changed since: a stays as it was sent.
        editors.keep_tabs(KeepUnsavedRequest {
            changed: vec![KeptTab {
                id: 2,
                text: unsaved("b.txt", "b2"),
            }],
            unsaved: vec![1, 2],
        });
        let texts: Vec<String> = editors
            .unsaved_texts()
            .into_iter()
            .map(|t| t.text)
            .collect();
        assert_eq!(texts, ["a1", "b2"]);
        // a was saved: it's no longer kept.
        editors.keep_tabs(KeepUnsavedRequest {
            changed: Vec::new(),
            unsaved: vec![2],
        });
        assert_eq!(editors.unsaved_texts(), [unsaved("b.txt", "b2")]);
    }

    /// A round kept at `when`, holding `copies` (name, original, text; a None text leaves
    /// the copy out, as a removal cut short does, and "<dir>" makes it unreadable).
    fn round(data: &Path, when: &str, copies: &[(&str, Option<&str>, Option<&str>)]) {
        let folder = data.join("recovery").join(when);
        std::fs::create_dir_all(&folder).unwrap();
        let listed: Vec<KeptCopy> = copies
            .iter()
            .map(|(name, original, body)| {
                let copy = folder.join(name);
                match body {
                    Some("<dir>") => std::fs::create_dir(&copy).unwrap(),
                    Some(text) => std::fs::write(&copy, text).unwrap(),
                    None => {}
                }
                KeptCopy {
                    copy: copy.display().to_string(),
                    original: original.map(str::to_owned),
                    name: (*name).to_owned(),
                    encoding: "UTF-8".to_owned(),
                    bom: false,
                    eol: Eol::Lf,
                    stamp: None,
                    kept_at: String::new(),
                    is_gone: false,
                }
            })
            .collect();
        std::fs::write(
            folder.join("copies.json"),
            serde_json::to_vec(&listed).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn the_newest_copy_of_a_file_takes_its_tab_and_older_ones_open_as_dated_new_texts() {
        // Review W3: Not now, more edits, another forced restart: the older text bound to
        // the file and the newer one opened untitled, so Ctrl+S wrote the older text.
        let data = tempfile::tempdir().unwrap();
        let files = tempfile::tempdir().unwrap();
        let notes = files.path().join("notes.txt");
        std::fs::write(&notes, "on disk").unwrap();
        let original = notes.display().to_string();
        round(
            data.path(),
            "2026-12-30 09-00-00",
            &[("notes.txt", Some(&original), Some("older"))],
        );
        round(
            data.path(),
            "2026-12-31 18-02-11",
            &[("notes.txt", Some(&original), Some("newer"))],
        );
        let recovery = crate::recovery::Recovery::new(data.path());
        let put = put_back(&recovery, &recovery.waiting());
        let shown: Vec<(Option<&str>, &str, &str)> = put
            .restores
            .iter()
            .map(|r| (r.path.as_deref(), r.name.as_str(), r.text.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                (None, "notes.txt (kept 2026-12-30 09:00)", "older"),
                (Some(original.as_str()), "notes.txt", "newer"),
            ]
        );
    }

    #[test]
    fn copies_that_cant_be_put_back_stay_offered_and_are_named() {
        // Review W5: a copy that didn't read still had its list removed, silently. W7: a
        // copy that's gone is named, and doesn't hold the rest back.
        let data = tempfile::tempdir().unwrap();
        round(
            data.path(),
            "2026-12-29 08-00-00",
            &[("broken.txt", None, Some("<dir>"))],
        );
        round(
            data.path(),
            "2026-12-30 09-00-00",
            &[("gone.txt", None, None), ("fine.txt", None, Some("fine"))],
        );
        let recovery = crate::recovery::Recovery::new(data.path());
        let offered = recovery.waiting();
        let put = put_back(&recovery, &offered);
        assert_eq!(put.restores.len(), 1, "{:?}", put.restores);
        assert_eq!(put.restores[0].text, "fine");
        assert_eq!(put.problems.len(), 2, "{:?}", put.problems);
        assert!(put.problems[0].contains("broken.txt"), "{:?}", put.problems);
        assert!(
            put.problems[0].contains("offered again"),
            "{:?}",
            put.problems
        );
        assert!(put.problems[1].contains("gone.txt"), "{:?}", put.problems);
        // Only the round whose copies were all dealt with is answered.
        recovery.answered(&put.answered);
        let still: Vec<String> = crate::recovery::Recovery::new(data.path())
            .waiting()
            .iter()
            .map(|c| c.name.clone())
            .collect();
        assert_eq!(still, ["broken.txt"]);
    }

    #[test]
    fn kept_copies_are_offered_in_the_window_in_front_only() {
        // The focused pane window asks; a focused viewer or editor doesn't count.
        let open = [("main", false), ("files-2", true), ("editor", false)];
        assert_eq!(asking_pane_window(open).as_deref(), Some("files-2"));
        let viewer_focused = [("main", false), ("files-2", false), ("viewer", true)];
        assert_eq!(asking_pane_window(viewer_focused).as_deref(), Some("main"));
        // Review B-1: files-2's page asks first, with main in front; the focus then moves
        // to files-2 before main's page asks. Main was chosen, and stays chosen.
        let data = tempfile::tempdir().unwrap();
        let recovery = crate::recovery::Recovery::new(data.path());
        assert!(!recovery.offers_in("files-2", || asking_pane_window(viewer_focused)));
        assert!(recovery.offers_in("main", || asking_pane_window(open)));
        assert!(!recovery.offers_in("files-2", || asking_pane_window(open)));
    }

    #[test]
    fn a_kept_copy_goes_back_to_its_file_or_to_a_new_text_when_the_file_is_gone() {
        let data = tempfile::tempdir().unwrap();
        let originals = tempfile::tempdir().unwrap();
        let here = originals.path().join("notes.txt");
        std::fs::write(&here, "old text").unwrap();
        let gone = originals.path().join("gone.txt").display().to_string();
        let recovery = crate::recovery::Recovery::new(data.path());
        let text = |path: Option<String>, name: &str, body: &str| UnsavedText {
            path,
            name: name.to_owned(),
            text: body.to_owned(),
            encoding: "windows-1252".to_owned(),
            bom: false,
            eol: Eol::CrLf,
            stamp: None,
        };
        recovery
            .keep(&[
                text(Some(here.display().to_string()), "notes.txt", "new text"),
                text(Some(gone), "gone.txt", "orphan"),
            ])
            .unwrap();
        let later = crate::recovery::Recovery::new(data.path());
        let mut copies = later.waiting();
        // A path from outside the recovery folder is never read.
        copies.push(KeptCopy {
            copy: here.display().to_string(),
            ..copies[0].clone()
        });
        let restores = put_back(&later, &copies).restores;
        assert_eq!(restores.len(), 2, "{restores:?}");
        assert_eq!(restores[0].path.as_deref(), Some(here.to_str().unwrap()));
        assert_eq!(restores[0].text, "new text");
        assert_eq!(
            (restores[0].encoding.as_str(), restores[0].eol),
            ("windows-1252", Eol::CrLf)
        );
        // The original is gone: a new text, which asks where on its first save.
        assert_eq!(restores[1].path, None);
        assert_eq!(restores[1].name, "gone.txt");
        assert_eq!(restores[1].text, "orphan");
        // Answered once (another window answered first): nothing is put back twice.
        later.answered(&copies);
        assert_eq!(put_back(&later, &copies).restores, []);
    }

    #[test]
    fn a_copy_out_of_an_archive_opens_read_only() {
        let copy = archive_copies().join("0123456789abcdef").join("notes.txt");
        let note = archive_copy_note(&files_win::verbatim(&copy));
        assert_eq!(
            note.as_deref(),
            Some(
                "Opened read-only: it's a copy of a file inside an archive, and edits can't be saved back into the archive."
            )
        );
        assert_eq!(archive_copy_note(Path::new(r"\\?\C:\work\notes.txt")), None);
    }

    #[test]
    fn a_close_the_editors_page_never_hears_lets_the_window_go_keeping_its_text() {
        // Review W2: a crashed editor page with unsaved changes left every X and Alt+F4
        // asking nobody, and the window couldn't be closed.
        let closes = EditorCloses::default();
        assert_eq!(closes.on_close_requested(false), EditorCloseStep::Close);
        let EditorCloseStep::Ask(first) = closes.on_close_requested(true) else {
            panic!("an unsaved editor asks first");
        };
        // Nobody heard it: the wait ends, the text is kept, and the close goes through.
        assert!(closes.expired(first), "an unheard ask lets the window go");
        assert_eq!(closes.on_close_requested(true), EditorCloseStep::Close);
        // A page that hears the ask keeps its window until the person answers.
        let EditorCloseStep::Ask(second) = closes.on_close_requested(true) else {
            panic!("asked again");
        };
        closes.heard();
        assert!(!closes.expired(second));
        // An older wait ending never closes a later ask's window.
        let EditorCloseStep::Ask(third) = closes.on_close_requested(true) else {
            panic!("asked again");
        };
        assert!(!closes.expired(second));
        assert!(closes.expired(third));
    }

    #[test]
    fn unsaved_changes_hold_the_window_until_let_go() {
        let editors = Editors::default();
        assert!(!editors.holds_window());
        editors.unsaved.store(true, Ordering::SeqCst);
        assert!(editors.holds_window());
        editors.unsaved.store(false, Ordering::SeqCst);
        assert!(!editors.holds_window());
    }

    #[test]
    fn a_closed_editor_window_leaves_nothing_unsaved() {
        // Gone without its own prompt (its page couldn't be asked): no tab is left, so a
        // later Exit mustn't ask about "the text editor's unsaved changes".
        let editors = Editors::default();
        editors.unsaved.store(true, Ordering::SeqCst);
        editors.window_closed();
        assert!(!editors.holds_window());
    }

    #[test]
    fn the_editor_reaches_names_plain_paths_miss() {
        // B-19: a plain path drops the trailing dot of `a.` and reads `nul` as a device.
        let disk = disk_path(r"C:\notes\a.").unwrap();
        assert_eq!(disk, std::path::PathBuf::from(r"\\?\C:\notes\a."));
        let d = tempfile::tempdir().unwrap();
        let odd = disk_path(&d.path().join("a.").display().to_string()).unwrap();
        write_document(&odd, b"kept as named").unwrap();
        assert_eq!(std::fs::read(&odd).unwrap(), b"kept as named");
        assert!(!d.path().join("a").exists(), "not the file without the dot");
        assert!(disk_path("relative.txt").is_err());
    }

    #[test]
    fn a_save_replaces_the_file_and_leaves_nothing_beside_it() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("notes.txt");
        std::fs::write(&path, "old").unwrap();
        write_document(&path, b"new words").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new words");
        // A new file is made too.
        let fresh = d.path().join("fresh.md");
        write_document(&fresh, b"# hi").unwrap();
        assert_eq!(std::fs::read(&fresh).unwrap(), b"# hi");
        let mut names: Vec<String> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["fresh.md", "notes.txt"]);
    }

    #[test]
    fn a_save_asks_when_the_file_changed_or_the_name_is_taken() {
        let stamp = |size, modified_ms| FileStamp { size, modified_ms };
        let then = stamp(10, 1_000);
        let now = stamp(12, 2_000);
        // Nothing under the name: written.
        assert_eq!(save_check(None, Some(&then), false), None);
        // The tab's own file, as it read it: written.
        assert_eq!(save_check(Some(&then), Some(&then), true), None);
        // Changed by another program meanwhile: asked first.
        assert_eq!(
            save_check(Some(&now), Some(&then), true),
            Some(SaveOutcome::Changed { stamp: now.clone() })
        );
        // Overwrite chosen (nothing to compare with): written.
        assert_eq!(save_check(Some(&now), None, true), None);
        // Save as onto a file that's there: Replace it? first.
        assert_eq!(
            save_check(Some(&then), None, false),
            Some(SaveOutcome::Exists)
        );
    }

    #[test]
    fn saving_over_a_file_changed_elsewhere_waits_for_an_answer() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("notes.txt");
        std::fs::write(&path, "theirs").unwrap();
        let request = |expected, replace| EditorSaveRequest {
            path: path.display().to_string(),
            text: "mine".into(),
            encoding: "UTF-8".into(),
            bom: false,
            eol: Eol::Lf,
            expected,
            replace,
        };
        let read_then = FileStamp {
            size: 3,
            modified_ms: 1,
        };
        assert_eq!(
            editor_save(request(Some(read_then), true)).unwrap(),
            SaveOutcome::Changed {
                stamp: stamp_of(&path).unwrap()
            }
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs");
        // Save as onto it: asked first too, and nothing written.
        assert_eq!(
            editor_save(request(None, false)).unwrap(),
            SaveOutcome::Exists
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs");
        // Overwrite or Replace chosen: written.
        let saved = editor_save(request(None, true)).unwrap();
        assert_eq!(
            saved,
            SaveOutcome::Saved {
                stamp: stamp_of(&path).unwrap()
            }
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    }

    #[test]
    fn a_save_never_touches_the_users_files_named_like_its_own() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("notes.txt");
        std::fs::write(&path, "old").unwrap();
        std::fs::write(d.path().join("notes.txt.files-partial"), "my own").unwrap();
        std::fs::write(d.path().join("notes.txt.files-old"), "mine too").unwrap();
        write_document(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(
            std::fs::read(d.path().join("notes.txt.files-partial")).unwrap(),
            b"my own"
        );
        assert_eq!(
            std::fs::read(d.path().join("notes.txt.files-old")).unwrap(),
            b"mine too"
        );
        // The names beside it are short: a name of 250 characters saves.
        let long = d.path().join(format!("{}.txt", "n".repeat(246)));
        std::fs::write(&long, "old").unwrap();
        write_document(&long, b"new").unwrap();
        assert_eq!(std::fs::read(&long).unwrap(), b"new");
        let (partial, old) = save_names(&long);
        for beside in [&partial, &old] {
            let name = beside.file_name().unwrap().to_string_lossy().into_owned();
            assert!(name.starts_with("~files-") && name.len() < 24, "{name}");
        }
        // The same file always gets the same names, so a stopped save is found again.
        assert_eq!(save_names(&long), (partial, old));
    }

    #[test]
    fn a_save_stopped_between_its_renames_is_undone() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("notes.txt");
        let (partial, old) = save_names(&path);
        // Stopped there: no file under the name, the old text in the backup.
        std::fs::write(&old, "the old text").unwrap();
        std::fs::write(&partial, "the new text").unwrap();
        recover_interrupted_save(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"the old text");
        assert!(!old.exists() && !partial.exists());
        // A swap that failed with the name left empty: the old file goes back.
        std::fs::rename(&path, &old).unwrap();
        std::fs::write(&partial, "the new text").unwrap();
        undo_failed_swap(&path, &partial, &old);
        assert_eq!(std::fs::read(&path).unwrap(), b"the old text");
        // No old file to put back: the new text is never deleted while the name is empty.
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&partial, "the new text").unwrap();
        undo_failed_swap(&path, &partial, &old);
        assert_eq!(std::fs::read(&partial).unwrap(), b"the new text");
    }

    #[test]
    fn saving_a_symbolic_link_writes_its_target_and_keeps_the_link() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("real.txt");
        let link = d.path().join("link.txt");
        std::fs::write(&target, "old").unwrap();
        if let Err(e) = std::os::windows::fs::symlink_file(&target, &link) {
            // Without Developer Mode or admin rights Windows makes no symbolic links.
            eprintln!("skipped: no symbolic link could be made here: {e}");
            return;
        }
        write_document(&link, b"new").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "still a link"
        );
        assert_eq!(
            through_links(&link).unwrap(),
            std::fs::canonicalize(&target).unwrap()
        );
    }

    #[test]
    fn a_save_that_fails_keeps_the_old_file() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("locked.txt");
        std::fs::write(&path, "kept").unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&path, perms.clone()).unwrap();
        assert!(write_document(&path, b"lost").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"kept");
        // On Windows this only clears the read-only attribute, so the folder can go.
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&path, perms).unwrap();
        let names: Vec<String> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["locked.txt"], "no partial file stays");
    }
}
