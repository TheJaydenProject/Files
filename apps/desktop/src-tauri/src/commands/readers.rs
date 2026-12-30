//! The readers (DESIGN FR-12, FR-13): a window of their own per PDF or book opened, its
//! document read by the page in parts through a `files-file` token.

use std::io::ErrorKind;
use std::path::Path;

use files_core::{ErrorCode, IpcError};
use serde::Serialize;
use tauri::Manager;

use crate::AppState;
use crate::commands::ops::full_path;
use crate::commands::viewer::PathRequest;
use crate::protocols::FileTokens;

/// Which reader a document opens in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReaderKind {
    Pdf,
    Book,
}

impl ReaderKind {
    /// The label of its `n`th window, which main.tsx reads to show the reader.
    pub fn label(self, n: u32) -> String {
        match self {
            ReaderKind::Pdf => format!("pdf-{n}"),
            ReaderKind::Book => format!("book-{n}"),
        }
    }
}

/// The windows that show one document, the picture viewer's and the readers': they
/// close rather than hide to the tray, and keep no place in state.toml.
pub fn is_document_window(label: &str) -> bool {
    ["viewer-", "pdf-", "book-"].iter().any(|prefix| {
        label
            .strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Opens a reader window at `path`, beside `opener` (the window that asked) or else the
/// window in front.
pub fn open_reader(app: &tauri::AppHandle, kind: ReaderKind, path: &Path, opener: Option<&str>) {
    let state = app.state::<AppState>();
    let label = kind.label(state.viewers.next_number());
    let opener = opener
        .map(str::to_owned)
        .or_else(|| crate::window::front_window(app).map(|w| w.label().to_owned()));
    state.viewers.record(&label, path, opener.clone());
    let place = opener
        .as_deref()
        .and_then(|o| app.get_webview_window(o))
        .and_then(|w| crate::commands::viewer::near(&w));
    let look = state.settings.config().look.clone();
    if let Err(e) = crate::window::build_window(app, &label, &look, place.as_ref()) {
        tracing::warn!(error = %e, "the reader window didn't open");
        crate::commands::viewer::forget(app, &label);
    }
}

/// The document a reader window shows.
#[derive(Debug, Serialize, specta::Type)]
pub struct ReaderFile {
    pub path: String,
    pub name: String,
}

/// What this reader window opened at.
#[tauri::command(async)]
pub fn reader_first(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
) -> Result<ReaderFile, IpcError> {
    let path = state
        .viewers
        .first_path(window.label())
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "This window shows no document."))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(ReaderFile {
        path: path.display().to_string(),
        name,
    })
}

/// A document opened for a window's page: where it reads the bytes, how many there are,
/// and whether anything may be saved into it.
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DocToken {
    pub token: String,
    /// `http://files-file.localhost/<token>`, read with HTTP ranges.
    pub url: String,
    #[specta(type = u32)]
    pub size: u64,
    /// Ink can't be saved here (Part II Gotcha 4).
    pub read_only: bool,
}

/// A token for `path` in `window`, with the file's size and whether it's read-only.
pub fn doc_token(tokens: &FileTokens, window: &str, path: &Path) -> Result<DocToken, IpcError> {
    let gone = || {
        IpcError::new(
            ErrorCode::NotFound,
            format!("There's no file at “{}”.", path.display()),
        )
    };
    let meta = std::fs::metadata(path).map_err(|_| gone())?;
    if meta.is_dir() {
        return Err(gone());
    }
    let token = tokens.mint(window, path.to_path_buf());
    Ok(DocToken {
        url: format!("http://files-file.localhost/{token}"),
        token,
        size: meta.len(),
        read_only: is_read_only(path),
    })
}

/// Opens a PDF for this window's page.
#[tauri::command(async)]
pub fn pdf_open(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: PathRequest,
) -> Result<DocToken, IpcError> {
    let path = full_path(&request.path)?;
    doc_token(&state.file_tokens, window.label(), &path)
}

/// Windows' code for a write-protected disk.
const ERROR_WRITE_PROTECT: i32 = 19;

/// Whether nothing can be saved into `path` (Part II Gotcha 4): it's gone, marked
/// read-only, a copy taken out of an archive, or Windows refuses to open it for writing
/// (its permissions, a read-only disk). A program holding it open isn't read-only: the
/// save says so when it happens.
pub fn is_read_only(path: &Path) -> bool {
    if is_archive_copy(path) {
        return true;
    }
    let Ok(meta) = std::fs::metadata(path) else {
        return true;
    };
    if meta.is_dir() || meta.permissions().readonly() {
        return true;
    }
    match std::fs::OpenOptions::new().write(true).open(path) {
        Ok(_) => false,
        Err(e) => {
            matches!(
                e.kind(),
                ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem
            ) || e.raw_os_error() == Some(ERROR_WRITE_PROTECT)
        }
    }
}

/// Whether `path` is in the folder files opened from archives are copied to.
fn is_archive_copy(path: &Path) -> bool {
    let copies = crate::commands::listing::archive_copies();
    let lower = |p: &Path| p.display().to_string().to_lowercase();
    lower(path).starts_with(&format!("{}\\", lower(&copies)))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::protocols::FileTokens;

    #[test]
    fn a_pdf_is_read_through_a_token_good_in_its_window_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("manual.pdf");
        std::fs::write(&path, b"%PDF-1.7 not much more").unwrap();
        let tokens = FileTokens::default();
        let doc = doc_token(&tokens, "pdf-3", &path).unwrap();
        assert_eq!(doc.size, 22);
        assert!(!doc.read_only);
        assert_eq!(doc.url, format!("http://files-file.localhost/{}", doc.token));
        assert_eq!(tokens.path("pdf-3", &doc.token), Some(path.clone()));
        assert_eq!(tokens.path("main", &doc.token), None);
        let gone = doc_token(&tokens, "pdf-3", &dir.path().join("gone.pdf")).unwrap_err();
        assert_eq!(gone.code, files_core::ErrorCode::NotFound);
    }

    #[test]
    fn ink_cant_be_saved_into_a_read_only_file_or_an_archives_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.pdf");
        std::fs::write(&path, b"%PDF").unwrap();
        assert!(!is_read_only(&path));
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions.clone()).unwrap();
        assert!(is_read_only(&path), "the read-only attribute");
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&path, permissions).unwrap();
        // A file opened from inside an archive is a copy: ink saved there would be lost.
        let copies = crate::commands::listing::archive_copies().join("readers-test");
        std::fs::create_dir_all(&copies).unwrap();
        let copy = copies.join("inside.pdf");
        std::fs::write(&copy, b"%PDF").unwrap();
        assert!(is_read_only(&copy));
        std::fs::remove_dir_all(&copies).unwrap();
        // Nothing there: nothing to save into.
        assert!(is_read_only(&PathBuf::from(dir.path().join("gone.pdf"))));
    }

    #[test]
    fn reader_windows_are_documents_that_close_like_the_viewer() {
        for label in ["viewer-1", "pdf-2", "book-10"] {
            assert!(is_document_window(label), "{label}");
        }
        for label in ["main", "files-2", "pdfs", "book"] {
            assert!(!is_document_window(label), "{label}");
        }
        assert_eq!(ReaderKind::Pdf.label(7), "pdf-7");
        assert_eq!(ReaderKind::Book.label(7), "book-7");
    }
}
