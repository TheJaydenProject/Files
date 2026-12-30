//! The image viewer (DESIGN FR-11): a window of its own per picture opened, the pictures
//! of that picture's folder, marks per folder for the session, and the link to a pane.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use files_core::{ErrorCode, IpcError};
use serde::{Deserialize, Serialize};
use tauri::{EventTarget, Manager};
use tauri_specta::Event;

use crate::AppState;
use crate::commands::ops::full_path;

/// The viewer windows open: each one's first picture, and the window that opened it.
#[derive(Default)]
pub struct Viewers {
    next: AtomicU32,
    opened: Mutex<HashMap<String, Opened>>,
}

#[derive(Debug, Clone)]
struct Opened {
    path: PathBuf,
    opener: Option<String>,
}

impl Viewers {
    /// The next number for a document window's label, shared with the readers.
    pub(crate) fn next_number(&self) -> u32 {
        self.next.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Notes what the window `label` opened at, and the window that opened it.
    pub(crate) fn record(&self, label: &str, path: &Path, opener: Option<String>) {
        self.opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                label.to_owned(),
                Opened {
                    path: path.to_path_buf(),
                    opener,
                },
            );
    }

    /// What the window `label` opened at.
    pub(crate) fn first_path(&self, label: &str) -> Option<PathBuf> {
        self.opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(label)
            .map(|o| o.path.clone())
    }
}

/// Marks (Space in the viewer), per folder, for the session (DESIGN: Part II doesn't
/// say where marks are kept; Files keeps them per folder while it runs).
#[derive(Default)]
pub struct Marks(Mutex<HashMap<String, BTreeSet<String>>>);

impl Marks {
    /// Marks `name` in `folder`, or unmarks it; true when it's marked now.
    pub fn toggle(&self, folder: &str, name: &str) -> bool {
        let mut marks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let names = marks.entry(folder.to_lowercase()).or_default();
        if names.remove(name) {
            false
        } else {
            names.insert(name.to_owned());
            true
        }
    }

    /// The names marked in `folder`, in name order.
    pub fn list(&self, folder: &str) -> Vec<String> {
        let marks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        marks
            .get(&folder.to_lowercase())
            .map(|names| names.iter().cloned().collect())
            .unwrap_or_default()
    }
}

/// One picture of a viewer's folder.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ViewerFile {
    pub name: String,
    #[specta(type = u32)]
    pub size: u64,
    #[specta(type = u32)]
    pub modified_ms: i64,
}

/// What a viewer shows: its folder's pictures, and which one is in front.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct ViewerFolder {
    pub folder: String,
    pub files: Vec<ViewerFile>,
    pub index: u32,
}

/// The pictures in `folder` (by kind, as files_media knows them), in the order the pane
/// sorts names.
fn pictures_in(folder: &Path) -> std::io::Result<Vec<ViewerFile>> {
    let mut found: Vec<(Vec<u8>, ViewerFile)> = std::fs::read_dir(folder)?
        .flatten()
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            if meta.is_dir() {
                return None;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let ext = Path::new(&name).extension()?.to_string_lossy().into_owned();
            if !files_media::is_picture(&ext) {
                return None;
            }
            let modified_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
            let key = files_win::sort_key(&name.encode_utf16().collect::<Vec<u16>>());
            Some((
                key,
                ViewerFile {
                    name,
                    size: meta.len(),
                    modified_ms,
                },
            ))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found.into_iter().map(|(_, file)| file).collect())
}

/// `path`'s folder and its pictures, with `path` in front; NotFound when it's gone.
fn folder_of(path: &Path) -> Result<ViewerFolder, IpcError> {
    let gone = || {
        IpcError::new(
            ErrorCode::NotFound,
            format!("There's no picture at “{}”.", path.display()),
        )
    };
    if !path.is_file() {
        return Err(gone());
    }
    let folder = path.parent().ok_or_else(gone)?;
    let files = pictures_in(folder).map_err(|e| {
        IpcError::new(
            ErrorCode::NotFound,
            format!("“{}” can't be read: {e}", folder.display()),
        )
    })?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let index = files
        .iter()
        .position(|f| f.name.eq_ignore_ascii_case(&name))
        .unwrap_or(0);
    Ok(ViewerFolder {
        folder: folder.display().to_string(),
        files,
        index: u32::try_from(index).unwrap_or(0),
    })
}

/// The biggest side a transcoded picture is shown at: plenty for 8x zoom of a screen.
const VIEW_PX: u32 = 8192;

/// Opens a viewer window at `path`, beside `opener` (the window that asked) or else
/// the window in front.
pub fn open_viewer(app: &tauri::AppHandle, path: &Path, opener: Option<&str>) {
    let state = app.state::<AppState>();
    let n = state.viewers.next.fetch_add(1, Ordering::Relaxed) + 1;
    let label = format!("viewer-{n}");
    let opener = opener
        .map(str::to_owned)
        .or_else(|| crate::window::front_window(app).map(|w| w.label().to_owned()));
    state
        .viewers
        .opened
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            label.clone(),
            Opened {
                path: path.to_path_buf(),
                opener: opener.clone(),
            },
        );
    let place = opener
        .as_deref()
        .and_then(|o| app.get_webview_window(o))
        .and_then(|w| near(&w));
    let look = state.settings.config().look.clone();
    if let Err(e) = crate::window::build_window(app, &label, &look, place.as_ref()) {
        tracing::warn!(error = %e, "the viewer window didn't open");
        state
            .viewers
            .opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&label);
    }
}

/// A viewer's place: over the window that opened it, a little in from its corner, so
/// it opens on that window's monitor.
pub(crate) fn near(window: &tauri::WebviewWindow) -> Option<files_settings::WindowGeometry> {
    let at = window.outer_position().ok()?;
    let size = window.outer_size().ok()?;
    let scale = window.scale_factor().unwrap_or(1.0);
    // Within the opener, whatever its size: at most 1100 x 800 CSS pixels.
    let width = (1100.0 * scale).min(f64::from(size.width)) as u32;
    let height = (800.0 * scale).min(f64::from(size.height)) as u32;
    let inset = (48.0 * scale) as i32;
    Some(files_settings::WindowGeometry {
        x: at.x + inset,
        y: at.y + inset,
        w: width,
        h: height,
        monitor: String::new(),
        maximized: false,
    })
}

/// A viewer window closed.
pub fn forget(app: &tauri::AppHandle, label: &str) {
    app.state::<AppState>()
        .viewers
        .opened
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(label);
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct PathRequest {
    pub path: String,
}

/// Opens Files' viewer at a picture, beside this window.
#[tauri::command(async)]
pub fn viewer_open(window: tauri::Window, request: PathRequest) -> Result<(), IpcError> {
    let path = full_path(&request.path)?;
    open_viewer(window.app_handle(), &path, Some(window.label()));
    Ok(())
}

/// What this viewer window shows first: its picture's folder.
#[tauri::command(async)]
pub fn viewer_first(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
) -> Result<ViewerFolder, IpcError> {
    let opened = state
        .viewers
        .opened
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(window.label())
        .cloned()
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "This window shows no picture."))?;
    folder_of(&opened.path)
}

/// A picture's folder, with it in front (Open…, and after a rename or a delete).
#[tauri::command(async)]
pub fn viewer_folder(request: PathRequest) -> Result<ViewerFolder, IpcError> {
    folder_of(&full_path(&request.path)?)
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PictureRequest {
    pub path: String,
    /// A strip's thumbnail: always WIC's PNG, this many pixels on its longer side.
    pub thumb_px: Option<u32>,
}

/// Where the window reads a picture: the file itself when it draws the kind, else WIC's
/// PNG of it.
#[derive(Debug, Serialize, specta::Type)]
pub struct ViewerPicture {
    pub url: String,
    pub transcoded: bool,
}

#[tauri::command(async)]
pub fn viewer_picture(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: PictureRequest,
) -> Result<ViewerPicture, IpcError> {
    let path = full_path(&request.path)?;
    if !path.is_file() {
        return Err(IpcError::new(
            ErrorCode::NotFound,
            format!("There's no picture at “{}”.", path.display()),
        ));
    }
    let px = match request.thumb_px {
        Some(px) => Some(px.clamp(16, 1024)),
        None => files_media::needs_transcode_file(&path).then_some(VIEW_PX),
    };
    let tokens = &state.file_tokens;
    let token = match px {
        Some(px) => tokens.mint_png(window.label(), path, px),
        None => tokens.mint(window.label(), path),
    };
    Ok(ViewerPicture {
        url: format!("http://files-file.localhost/{token}"),
        transcoded: px.is_some(),
    })
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct MarkRequest {
    pub folder: String,
    pub name: String,
}

/// Space in the viewer: marks the picture, or unmarks it; true when marked now.
#[tauri::command]
pub fn marks_toggle(state: tauri::State<'_, AppState>, request: MarkRequest) -> bool {
    state.marks.toggle(&request.folder, &request.name)
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct FolderMarksRequest {
    pub folder: String,
}

/// The pictures marked in a folder this session.
#[tauri::command]
pub fn marks_list(state: tauri::State<'_, AppState>, request: FolderMarksRequest) -> Vec<String> {
    state.marks.list(&request.folder)
}

/// Whether Files is offered for PDFs ("Offer Files for PDFs").
#[tauri::command(async)]
pub fn pdf_app_offered() -> bool {
    files_shell::pdf_app_registered(&files_shell::RegRoot::user())
}

/// "Offer Files for PDFs": Files in Open with for PDFs, and among the kinds Default apps
/// can give it; off takes the offer back. Only you can make Files the default.
#[tauri::command(async)]
pub fn pdf_app_offer(on: bool) -> Result<bool, IpcError> {
    let root = files_shell::RegRoot::user();
    let changed = if on {
        files_shell::register_pdf_app(&root, &std::env::current_exe()?)
    } else {
        files_shell::unregister_pdf_app(&root)
    };
    changed.map_err(|e| {
        IpcError::new(
            ErrorCode::AccessDenied,
            format!("Windows refused a registry change: {e}"),
        )
    })?;
    Ok(pdf_app_offered())
}

/// Whether Windows is offered Files for pictures ("Open pictures in Files' viewer").
#[tauri::command(async)]
pub fn viewer_default_app() -> bool {
    files_shell::picture_app_registered(&files_shell::RegRoot::user())
}

/// "Open pictures in Files' viewer": offers Files to Windows for every kind the viewer
/// opens, then opens Default apps at Files, since only you may choose the default; off
/// takes the offer back.
#[tauri::command(async)]
pub fn viewer_set_default_app(on: bool) -> Result<bool, IpcError> {
    let root = files_shell::RegRoot::user();
    let extensions = files_media::picture_extensions();
    let refused = |e: std::io::Error| {
        IpcError::new(
            ErrorCode::AccessDenied,
            format!("Windows refused a registry change: {e}"),
        )
    };
    if on {
        let exe = std::env::current_exe()?;
        files_shell::register_picture_app(&root, &exe, &extensions).map_err(refused)?;
        let page = format!(
            "ms-settings:defaultapps?registeredAppUser={}",
            files_shell::APP_NAME
        );
        if let Err(e) = std::process::Command::new("explorer.exe").arg(page).spawn() {
            tracing::warn!(error = %e, "Default apps didn't open");
        }
    } else {
        files_shell::unregister_picture_app(&root, &extensions).map_err(refused)?;
    }
    Ok(viewer_default_app())
}

/// Sent to the window that opened a linked viewer ("Link to pane", `L`): the picture it
/// shows now, for the pane to follow; None when the link is let go.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct ViewerShowing {
    pub path: Option<String>,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct ShowingRequest {
    pub path: Option<String>,
}

/// A linked viewer moved to another picture, or let the link go.
#[tauri::command]
pub fn viewer_showing(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ShowingRequest,
) {
    let opener = state
        .viewers
        .opened
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(window.label())
        .and_then(|o| o.opener.clone());
    let Some(opener) = opener else {
        return;
    };
    let showing = ViewerShowing { path: request.path };
    if let Err(e) = showing.emit_to(window.app_handle(), EventTarget::webview_window(&opener)) {
        tracing::warn!(error = %e, "the linked pane wasn't told of the picture");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_viewer_lists_its_folders_pictures_in_the_panes_name_order() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["b10.png", "b2.JPG", "a.heic", "notes.txt", "c.webp"] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        std::fs::create_dir(dir.path().join("sub.png")).unwrap();
        let names: Vec<String> = pictures_in(dir.path())
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect();
        // Numbers in names sort as numbers, as Explorer's do: b2 before b10.
        assert_eq!(names, ["a.heic", "b2.JPG", "b10.png", "c.webp"]);
        let opened = folder_of(&dir.path().join("b10.png")).unwrap();
        assert_eq!(opened.index, 2);
        assert_eq!(opened.folder, dir.path().display().to_string());
        assert_eq!(
            folder_of(&dir.path().join("gone.png")).unwrap_err().code,
            ErrorCode::NotFound
        );
    }

    #[test]
    fn marks_are_kept_per_folder_and_toggle() {
        let marks = Marks::default();
        assert!(marks.toggle(r"C:\pics", "b.png"));
        assert!(marks.toggle(r"C:\pics", "a.png"));
        assert!(marks.toggle(r"D:\other", "a.png"));
        assert_eq!(marks.list(r"C:\pics"), ["a.png", "b.png"]);
        assert!(!marks.toggle(r"C:\pics", "b.png"));
        assert_eq!(marks.list(r"C:\pics"), ["a.png"]);
        assert!(marks.list(r"E:\none").is_empty());
    }
}
