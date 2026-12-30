//! The text editor (DESIGN FR-14): one window, many files, each saved in the encoding and
//! line ends it came with; a file bigger than `[editor] bound` opens read-only, its lines
//! read through a line index.

use std::collections::HashMap;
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

/// The editor window's label: there is one, holding every file as a tab.
pub const EDITOR: &str = "editor";

/// Files waiting for the editor window, indexes of files too big to edit, and whether a
/// tab holds unsaved changes (closing the window then asks first).
#[derive(Default)]
pub struct Editors {
    pending: Mutex<Vec<String>>,
    indexes: Mutex<HashMap<String, Arc<LineIndex>>>,
    unsaved: AtomicBool,
    json: Mutex<JsonTrees>,
}

impl Editors {
    /// Whether closing the editor window waits for the person's answer.
    fn holds_window(&self) -> bool {
        self.unsaved.load(Ordering::SeqCst)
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

/// True when the editor window must not close yet: it holds unsaved changes, and has
/// been asked to let the person decide.
pub fn ask_before_closing(app: &tauri::AppHandle) -> bool {
    if !app.state::<AppState>().editors.holds_window() {
        return false;
    }
    let asked = EditorCloseAsked { asked: true };
    if let Err(e) = asked.emit_to(app, EventTarget::webview_window(EDITOR)) {
        // Unasked, it closes: a window that can't be closed is worse than lost changes.
        tracing::warn!(error = %e, "the editor wasn't asked about its unsaved changes");
        return false;
    }
    true
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sent to the editor window when files are opened while it's open.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct EditorOpenFiles {
    pub paths: Vec<String>,
}

/// Opens `paths` as tabs: in the editor window when it's open (brought forward), else in
/// a new one beside the window in front.
pub fn open_in_editor(app: &tauri::AppHandle, paths: Vec<String>) {
    if let Some(window) = app.get_webview_window(EDITOR) {
        let event = EditorOpenFiles { paths };
        if let Err(e) = event.emit_to(app, EventTarget::webview_window(EDITOR)) {
            tracing::warn!(error = %e, "the editor wasn't told of the files to open");
        }
        let _ = window.unminimize();
        let _ = window.set_focus();
        return;
    }
    let state = app.state::<AppState>();
    lock(&state.editors.pending).extend(paths);
    let place = crate::window::front_window(app).and_then(|w| crate::commands::viewer::near(&w));
    let look = state.settings.config().look.clone();
    if let Err(e) = crate::window::build_window(app, EDITOR, &look, place.as_ref()) {
        tracing::warn!(error = %e, "the editor window didn't open");
    }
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

/// What the editor window starts with: the tabs saved last time and files waiting for it.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct EditorSession {
    pub saved: EditorState,
    pub open: Vec<String>,
}

#[tauri::command(async)]
pub fn editor_session(state: tauri::State<'_, AppState>) -> EditorSession {
    let saved = files_settings::State::load(state.settings.dir()).0.editor;
    let open = std::mem::take(&mut *lock(&state.editors.pending));
    EditorSession { saved, open }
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

/// A file for the editor (and F5's reload).
#[tauri::command(async)]
pub fn editor_open(
    state: tauri::State<'_, AppState>,
    request: EditorPathRequest,
) -> Result<OpenedText, IpcError> {
    let path = disk_path(&request.path)?;
    let bound = u64::from(state.settings.config().editor.bound.clamp(8, 1024)) << 20;
    files_text::open_text(&path, bound).map_err(|e| about(&path, e))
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
}

/// A file's size and last change, after a save or when followed.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FileStamp {
    #[specta(type = u32)]
    pub size: u64,
    #[specta(type = u32)]
    pub modified_ms: i64,
}

fn stamp_of(path: &Path) -> std::io::Result<FileStamp> {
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
/// file first and swapped in whole, so a failed save leaves the old file as it was.
#[tauri::command(async)]
pub fn editor_save(request: EditorSaveRequest) -> Result<FileStamp, IpcError> {
    let path = disk_path(&request.path)?;
    let bytes =
        files_text::prepare_save(&request.text, &request.encoding, request.bom, request.eol)
            .map_err(|e| {
                IpcError::new(
                    ErrorCode::Invalid,
                    format!("Not saved: {e}. Save it as UTF-8 to keep every character."),
                )
            })?;
    write_document(&path, &bytes).map_err(|e| about(&path, e))?;
    stamp_of(&path).map_err(|e| about(&path, e))
}

/// Writes `bytes` to `<name>.files-partial` beside `path`, flushed to disk, then puts it
/// in `path`'s place in one step, which keeps the file's attributes and permissions.
pub(crate) fn write_document(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?
        .to_string_lossy()
        .into_owned();
    let beside = |suffix: &str| path.with_file_name(format!("{name}.{suffix}"));
    let (partial, old) = (beside("files-partial"), beside("files-old"));
    let written = std::fs::File::create(&partial).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if let Err(e) = written.and_then(|()| files_win::replace_file(&partial, path, &old)) {
        let _ = std::fs::remove_file(&partial);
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
    if let Some(index) = lock(&state.editors.indexes).get(&key)
        && index.len() == size
    {
        return Ok(Arc::clone(index));
    }
    let index = Arc::new(LineIndex::build(path).map_err(|e| about(path, e))?);
    lock(&state.editors.indexes).insert(key, Arc::clone(&index));
    Ok(index)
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
fn clip_to_text(bytes: &[u8]) -> String {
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

/// A closed editor window's indexes go.
pub fn forget(app: &tauri::AppHandle) {
    let editors = &app.state::<AppState>().editors;
    lock(&editors.indexes).clear();
    lock(&editors.json).0.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn unsaved_changes_hold_the_window_until_let_go() {
        let editors = Editors::default();
        assert!(!editors.holds_window());
        editors.unsaved.store(true, Ordering::SeqCst);
        assert!(editors.holds_window());
        editors.unsaved.store(false, Ordering::SeqCst);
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
