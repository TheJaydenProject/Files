//! The readers (DESIGN FR-12, FR-13): a window of their own per PDF or book opened, its
//! document read by the page in parts through a `files-file` token.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use files_core::{ErrorCode, IpcError};
use files_settings::{BookPos, PdfPos, ReadingStore};
use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::AppState;
use crate::coalesce::Coalescer;
use crate::commands::ops::full_path;
use crate::commands::viewer::PathRequest;
use crate::protocols::FileTokens;

/// reading.toml is written at most this often, however fast the pages turn.
pub const READING_SAVE_EVERY: Duration = Duration::from_secs(2);

/// Where each PDF and book was left (reading.toml), kept here and written in the
/// background.
pub struct Reading {
    store: Mutex<ReadingStore>,
    saver: Coalescer<ReadingStore>,
}

impl Reading {
    pub fn new(
        store: ReadingStore,
        every: Duration,
        write: impl Fn(&ReadingStore) + Send + Sync + 'static,
    ) -> Self {
        Self {
            store: Mutex::new(store),
            saver: Coalescer::new(every, write),
        }
    }

    pub fn pdf(&self, path: &Path) -> Option<PdfPos> {
        self.lock().pdf(&path.display().to_string())
    }

    pub fn book(&self, path: &Path) -> Option<BookPos> {
        self.lock().book(&path.display().to_string())
    }

    /// When the book at `path` was last read, in ms since 1970.
    pub fn book_read_at(&self, path: &Path) -> Option<i64> {
        self.lock().book_read_at(&path.display().to_string())
    }

    pub fn set_pdf(&self, path: &Path, pos: PdfPos, now_ms: i64) {
        let mut store = self.lock();
        store.set_pdf(&path.display().to_string(), pos, now_ms);
        // SIMPLIFICATION: the whole store goes to the writer, at most 2,000 short entries
        // (300 KB); a writer that read the shared store would save the copy.
        self.saver.save(store.clone());
    }

    pub fn set_book(&self, path: &Path, pos: BookPos, now_ms: i64) {
        let mut store = self.lock();
        store.set_book(&path.display().to_string(), pos, now_ms);
        self.saver.save(store.clone());
    }

    /// Writes what's waiting now (Files is exiting).
    pub fn flush(&self) {
        self.saver.flush();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ReadingStore> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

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
    /// When the file last changed, in ms since 1970: a save checks no one else changed it.
    /// (Typed as the number it is in JavaScript; f64 would let it be null.)
    #[specta(type = u32)]
    pub modified_ms: i64,
    /// Where this PDF was left last time (reading.toml).
    pub resume: Option<PdfPos>,
}

/// A file's modified time in ms since 1970 (0 when Windows doesn't say).
pub fn modified_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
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
        modified_ms: modified_ms(&meta),
        resume: None,
    })
}

/// Part II Gotcha 4, in Files' words.
pub const INK_READ_ONLY: &str = "Ink can't be saved here: this place is read-only.";

/// Saves ink into the PDF at `path`: its first `base_size` bytes (what pdf.js read), then
/// `tail`, pdf.js's update holding every stroke there is now, so each save replaces the
/// last one's update. Written beside it and swapped in whole (DESIGN 8.1), the Mark of
/// the Web kept; refused on a read-only place, and when the file changed since
/// `modified_ms` (someone else's save). The file's modified time after the save.
pub fn save_ink(
    path: &Path,
    base_size: u64,
    modified_at: i64,
    tail: &[u8],
) -> Result<i64, IpcError> {
    use std::io::{Read, Write};
    if is_read_only(path) {
        return Err(IpcError::new(ErrorCode::AccessDenied, INK_READ_ONLY));
    }
    let meta = std::fs::metadata(path)?;
    if meta.len() < base_size || modified_ms(&meta) != modified_at {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "The PDF changed since it was opened, so the ink wasn't saved. Open it again to draw on the new copy.",
        ));
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let partial = path.with_file_name(format!("{name}.files-partial"));
    let backup = path.with_file_name(format!("{name}.files-backup"));
    let written = (|| -> std::io::Result<()> {
        let mut out = std::fs::File::create(&partial)?;
        std::io::copy(&mut std::fs::File::open(path)?.take(base_size), &mut out)?;
        out.write_all(tail)?;
        out.sync_all()?;
        drop(out);
        if let Some(zone) = files_archive::zone_of(path) {
            files_archive::mark(&partial, &zone)?;
        }
        files_win::replace_file(&partial, path, &backup)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&partial);
        return Err(IpcError::new(
            ErrorCode::Internal,
            format!("The ink wasn't saved: {e}"),
        ));
    }
    let _ = std::fs::remove_file(&backup);
    Ok(modified_ms(&std::fs::metadata(path)?))
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PdfSaveRequest {
    pub token: String,
    /// How many bytes pdf.js read: the saved file starts with them.
    #[specta(type = u32)]
    pub base_size: u64,
    /// The modified time from the open or the last save.
    #[specta(type = u32)]
    pub modified_ms: i64,
    /// pdf.js's update after those bytes.
    pub tail: Vec<u8>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PdfSaved {
    #[specta(type = u32)]
    pub modified_ms: i64,
}

/// Saves the ink drawn in this window's PDF into the file.
#[tauri::command(async)]
pub fn pdf_save(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: PdfSaveRequest,
) -> Result<PdfSaved, IpcError> {
    let path = state
        .file_tokens
        .path(window.label(), &request.token)
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "This PDF isn't open here any more."))?;
    let modified_ms = save_ink(&path, request.base_size, request.modified_ms, &request.tail)?;
    Ok(PdfSaved { modified_ms })
}

/// Opens a PDF for this window's page, with where it was left.
#[tauri::command(async)]
pub fn pdf_open(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: PathRequest,
) -> Result<DocToken, IpcError> {
    let path = full_path(&request.path)?;
    let mut doc = doc_token(&state.file_tokens, window.label(), &path)?;
    doc.resume = state.reading.pdf(&path);
    Ok(doc)
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct PdfPositionRequest {
    pub token: String,
    pub pos: PdfPos,
}

/// Keeps where this window's PDF is now, for the next time it opens.
#[tauri::command(async)]
pub fn pdf_position(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: PdfPositionRequest,
) -> Result<(), IpcError> {
    let path = state
        .file_tokens
        .path(window.label(), &request.token)
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "This PDF isn't open here any more."))?;
    state
        .reading
        .set_pdf(&path, request.pos, crate::commands::places::now_ms());
    Ok(())
}

/// The folder the Books shelf shows: `books.folder`, else Files' own, `<data
/// folder>\books`, made the first time it's needed.
pub fn books_folder(
    dir: &files_settings::DataDir,
    books: &files_settings::BooksConfig,
) -> std::path::PathBuf {
    let chosen = books.folder.trim();
    if !chosen.is_empty() {
        return std::path::PathBuf::from(chosen);
    }
    let own = dir.root().join("books");
    if let Err(e) = std::fs::create_dir_all(&own) {
        tracing::warn!(error = %e, "Files' own books folder wasn't made");
    }
    own
}

/// What Books folder… keeps as `books.folder`: the folder chosen, which must be one, or
/// "" for Files' own.
pub fn chosen_books_folder(path: Option<&str>) -> Result<String, IpcError> {
    let Some(path) = path.map(str::trim).filter(|p| !p.is_empty()) else {
        return Ok(String::new());
    };
    let full = full_path(path)?;
    if !full.is_dir() {
        return Err(IpcError::new(
            ErrorCode::NotFound,
            format!("There's no folder at “{}”.", full.display()),
        ));
    }
    Ok(full.display().to_string())
}

/// The folder the Books shelf reads, and whether it's Files' own (Books folder… says
/// "Files' own: <path>").
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BooksFolder {
    pub path: String,
    pub is_own: bool,
}

fn books_folder_now(state: &AppState) -> BooksFolder {
    let books = state.settings.config().books.clone();
    BooksFolder {
        path: books_folder(state.settings.dir(), &books)
            .display()
            .to_string(),
        is_own: books.folder.trim().is_empty(),
    }
}

/// Where the Books shelf reads now.
#[tauri::command(async)]
pub fn books_folder_get(state: tauri::State<'_, AppState>) -> BooksFolder {
    books_folder_now(&state)
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct BooksFolderRequest {
    /// None for Files' own.
    pub path: Option<String>,
}

/// Books folder… (`books.folder`): the shelf reads the folder chosen, or Files' own.
#[tauri::command(async)]
pub fn books_folder_set(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    request: BooksFolderRequest,
) -> Result<BooksFolder, IpcError> {
    let chosen = chosen_books_folder(request.path.as_deref())?;
    let config = state
        .settings
        .set_config("books.folder", toml_edit::value(chosen))
        .map_err(crate::commands::settings::to_ipc_error)?;
    state
        .panes
        .set_books_folder(books_folder(state.settings.dir(), &config.books));
    crate::commands::settings::announce(&app, &state);
    Ok(books_folder_now(&state))
}

/// What the books reader reads a book as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum BookFormat {
    Epub,
    /// A comic book: pictures in a zip.
    Cbz,
    /// MOBI, and Kindle's AZW3 (KF8), which is read the same way.
    Mobi,
    Fb2,
}

/// The books Files reads (DESIGN FR-13), by extension.
pub fn book_format(path: &Path) -> Option<BookFormat> {
    let extension = path.extension()?.to_string_lossy().to_ascii_lowercase();
    match extension.as_str() {
        "epub" => Some(BookFormat::Epub),
        "cbz" => Some(BookFormat::Cbz),
        "mobi" | "azw3" | "azw" | "prc" => Some(BookFormat::Mobi),
        "fb2" => Some(BookFormat::Fb2),
        _ => None,
    }
}

/// A file inside an EPUB or comic book.
#[derive(Debug, Serialize, specta::Type)]
pub struct BookPart {
    /// Folders joined by `/`, as the book names it.
    pub name: String,
    #[specta(type = u32)]
    pub size: u64,
}

/// A book opened for a window's page: where it reads the book's parts.
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BookToken {
    pub token: String,
    pub format: BookFormat,
    /// An EPUB's or comic's files are read at `http://files-content.localhost/<token>/`
    /// and their names; a MOBI or FB2 is the file itself, read in ranges.
    pub url: String,
    #[specta(type = u32)]
    pub size: u64,
    /// The files inside an EPUB or comic book; none for the others.
    pub parts: Vec<BookPart>,
    /// Where this book was left last time (reading.toml).
    pub resume: Option<BookPos>,
    /// When it was last read before this opening, in ms since 1970.
    #[specta(type = Option<u32>)]
    pub last_read_ms: Option<i64>,
}

/// A token for the book at `path` in `window`, by the book's kind.
pub fn book_token(
    files: &FileTokens,
    contents: &crate::protocols::ContentTokens,
    window: &str,
    path: &Path,
) -> Result<BookToken, IpcError> {
    let format = book_format(path).ok_or_else(|| {
        IpcError::new(
            ErrorCode::Invalid,
            format!("Files doesn't read “{}” as a book.", path.display()),
        )
    })?;
    if matches!(format, BookFormat::Mobi | BookFormat::Fb2) {
        let doc = doc_token(files, window, path)?;
        return Ok(BookToken {
            token: doc.token,
            format,
            url: doc.url,
            size: doc.size,
            parts: Vec::new(),
            resume: None,
            last_read_ms: None,
        });
    }
    let size = std::fs::metadata(path)
        .map_err(|_| {
            IpcError::new(
                ErrorCode::NotFound,
                format!("There's no file at “{}”.", path.display()),
            )
        })?
        .len();
    let index = files_archive::ArchiveIndex::open(path, None).map_err(|e| {
        let why = match e {
            files_archive::ArchiveError::Unsupported => {
                "This book is damaged: it isn't the zip EPUB and comic books are.".to_owned()
            }
            other => format!("This book couldn't be opened: it {other}."),
        };
        IpcError::new(ErrorCode::Invalid, why)
    })?;
    let parts = index
        .entries
        .iter()
        .filter(|e| !e.is_dir)
        .map(|e| BookPart {
            name: e.path.replace('\\', "/"),
            size: e.size,
        })
        .collect();
    let token = contents.mint(window, path.to_path_buf(), index);
    Ok(BookToken {
        url: format!("http://files-content.localhost/{token}/"),
        token,
        format,
        size,
        parts,
        resume: None,
        last_read_ms: None,
    })
}

/// Opens a book for this window's page, with where it was left.
#[tauri::command(async)]
pub fn book_open(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: PathRequest,
) -> Result<BookToken, IpcError> {
    let path = full_path(&request.path)?;
    let mut book = book_token(
        &state.file_tokens,
        &state.content_tokens,
        window.label(),
        &path,
    )?;
    book.resume = state.reading.book(&path);
    book.last_read_ms = state.reading.book_read_at(&path);
    Ok(book)
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct BookPositionRequest {
    pub token: String,
    pub pos: BookPos,
}

/// Keeps where this window's book is now, for the next time it opens.
#[tauri::command(async)]
pub fn book_position(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: BookPositionRequest,
) -> Result<(), IpcError> {
    let path = state
        .content_tokens
        .path(window.label(), &request.token)
        .or_else(|| state.file_tokens.path(window.label(), &request.token))
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "This book isn't open here any more."))?;
    state
        .reading
        .set_book(&path, request.pos, crate::commands::places::now_ms());
    Ok(())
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

    use files_settings::PdfZoom;

    use super::*;
    use crate::protocols::FileTokens;

    fn left_at(page: u32) -> PdfPos {
        PdfPos {
            page,
            scroll: 0.25,
            columns: 2,
            zoom: PdfZoom::FIT,
        }
    }

    #[test]
    fn the_books_folder_must_be_a_folder() {
        let d = tempfile::tempdir().unwrap();
        let folder = d.path().display().to_string();
        assert_eq!(chosen_books_folder(Some(&folder)).unwrap(), folder);
        // Nothing chosen, or only spaces: Files' own again.
        assert_eq!(chosen_books_folder(None).unwrap(), "");
        assert_eq!(chosen_books_folder(Some("  ")).unwrap(), "");
        let file = d.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        for wrong in [file.display().to_string(), r"C:\no\such\folder".to_owned()] {
            let refused = chosen_books_folder(Some(&wrong)).unwrap_err();
            assert_eq!(refused.code, ErrorCode::NotFound, "{wrong}");
        }
        assert_eq!(
            chosen_books_folder(Some("books")).unwrap_err().code,
            ErrorCode::Invalid,
            "a full path"
        );
    }

    #[test]
    fn the_shelf_reads_the_books_folder_or_files_own() {
        let d = tempfile::tempdir().unwrap();
        let data = files_settings::DataDir::at(d.path().join("data"));
        let mut books = files_settings::BooksConfig::default();
        // Files' own, made the first time the shelf needs it.
        let own = books_folder(&data, &books);
        assert_eq!(own, d.path().join("data").join("books"));
        assert!(own.is_dir());
        books.folder = r"D:\Library".to_owned();
        assert_eq!(books_folder(&data, &books), PathBuf::from(r"D:\Library"));
        books.folder = "  ".to_owned();
        assert_eq!(books_folder(&data, &books), own);
    }

    #[test]
    fn a_book_is_read_by_its_kind_through_a_token_of_its_window() {
        use crate::protocols::ContentTokens;
        let d = tempfile::tempdir().unwrap();
        let epub = crate::protocols::tests::epub_in(
            d.path(),
            &[
                ("mimetype", b"application/epub+zip"),
                ("OEBPS/content.opf", b"<package/>"),
                ("OEBPS/text/one.xhtml", b"<html/>"),
            ],
        );
        let (files, contents) = (FileTokens::default(), ContentTokens::default());
        // An EPUB's files are read one by one through files-content.
        let book = book_token(&files, &contents, "book-2", &epub).unwrap();
        assert_eq!(book.format, BookFormat::Epub);
        assert_eq!(
            book.url,
            format!("http://files-content.localhost/{}/", book.token)
        );
        assert_eq!(contents.path("book-2", &book.token), Some(epub.clone()));
        assert_eq!(contents.path("main", &book.token), None);
        let parts: Vec<(&str, u64)> = book
            .parts
            .iter()
            .map(|p| (p.name.as_str(), p.size))
            .collect();
        assert!(parts.contains(&("OEBPS/text/one.xhtml", 7)), "{parts:?}");
        assert!(
            parts
                .iter()
                .all(|(name, _)| *name != "OEBPS" && !name.contains('\\')),
            "files only, named as the book names them: {parts:?}"
        );
        // A MOBI or AZW3 is read in ranges from the file itself.
        let mobi = d.path().join("novel.AZW3");
        std::fs::write(&mobi, vec![0u8; 100]).unwrap();
        let book = book_token(&files, &contents, "book-2", &mobi).unwrap();
        assert_eq!(book.format, BookFormat::Mobi);
        assert_eq!(book.size, 100);
        assert_eq!(files.path("book-2", &book.token), Some(mobi));
        assert!(book.parts.is_empty());
        // An EPUB that isn't a zip says so.
        let broken = d.path().join("broken.epub");
        std::fs::write(&broken, b"not a zip at all").unwrap();
        let refused = book_token(&files, &contents, "book-2", &broken).unwrap_err();
        assert!(refused.message.contains("damaged"), "{}", refused.message);
        assert_eq!(book_format(Path::new("notes.txt")), None);
        assert_eq!(book_format(Path::new("A.FB2")), Some(BookFormat::Fb2));
        assert_eq!(book_format(Path::new("comic.cbz")), Some(BookFormat::Cbz));
        assert_eq!(book_format(Path::new("old.mobi")), Some(BookFormat::Mobi));
    }

    #[test]
    fn positions_are_kept_by_path_and_written_once_for_many_changes() {
        use std::sync::{Arc, Mutex};
        let written = Arc::new(Mutex::new(Vec::new()));
        let sink = written.clone();
        // Long enough that only the flush writes: the test never waits on a clock.
        let reading = Reading::new(
            ReadingStore::default(),
            std::time::Duration::from_secs(60),
            move |r: &ReadingStore| {
                sink.lock().unwrap().push(r.pdf(r"C:\books\manual.pdf"));
            },
        );
        for page in 1..=3 {
            reading.set_pdf(Path::new(r"C:\books\manual.pdf"), left_at(page), 1_000);
        }
        assert_eq!(
            reading.pdf(Path::new(r"c:\BOOKS\manual.pdf")),
            Some(left_at(3))
        );
        reading.flush();
        assert_eq!(*written.lock().unwrap(), vec![Some(left_at(3))]);
    }

    #[test]
    fn a_pdf_is_read_through_a_token_good_in_its_window_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("manual.pdf");
        std::fs::write(&path, b"%PDF-1.7 not much more").unwrap();
        let tokens = FileTokens::default();
        let doc = doc_token(&tokens, "pdf-3", &path).unwrap();
        assert_eq!(doc.size, 22);
        assert!(!doc.read_only);
        assert_eq!(doc.modified_ms, modified_ms_of(&path));
        assert_eq!(
            doc.url,
            format!("http://files-file.localhost/{}", doc.token)
        );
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

    fn modified_ms_of(path: &std::path::Path) -> i64 {
        modified_ms(&std::fs::metadata(path).unwrap())
    }

    #[test]
    fn ink_is_saved_as_the_bytes_read_and_the_latest_update() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.pdf");
        std::fs::write(&path, b"%PDF-1.7 original").unwrap();
        let base = 17;
        let first = save_ink(&path, base, modified_ms_of(&path), b" stroke one").unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"%PDF-1.7 original stroke one"
        );
        assert_eq!(first, modified_ms_of(&path));
        // pdf.js's next update holds every stroke: it replaces the last one, after the
        // same original bytes, never piled on top of it.
        save_ink(&path, base, first, b" strokes one and two").unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"%PDF-1.7 original strokes one and two"
        );
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["notes.pdf"], "nothing left beside it");
    }

    #[test]
    fn ink_keeps_the_mark_of_the_web() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("downloaded.pdf");
        std::fs::write(&path, b"%PDF").unwrap();
        let zone = b"[ZoneTransfer]\r\nZoneId=3\r\n";
        std::fs::write(format!("{}:Zone.Identifier", path.display()), zone).unwrap();
        save_ink(&path, 4, modified_ms_of(&path), b" ink").unwrap();
        let kept = std::fs::read(format!("{}:Zone.Identifier", path.display())).unwrap();
        assert_eq!(kept, zone);
    }

    #[test]
    fn ink_is_disabled_on_read_only_places() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("locked.pdf");
        std::fs::write(&path, b"%PDF").unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions.clone()).unwrap();
        let refused = save_ink(&path, 4, modified_ms_of(&path), b" ink").unwrap_err();
        assert_eq!(refused.code, files_core::ErrorCode::AccessDenied);
        assert_eq!(
            refused.message,
            "Ink can't be saved here: this place is read-only."
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF");
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&path, permissions).unwrap();
    }

    #[test]
    fn ink_is_refused_when_the_pdf_changed_since_it_was_opened() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shared.pdf");
        std::fs::write(&path, b"%PDF-1.7 v1").unwrap();
        let opened = modified_ms_of(&path) - 5_000;
        let refused = save_ink(&path, 11, opened, b" ink").unwrap_err();
        assert!(refused.message.contains("changed"), "{}", refused.message);
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.7 v1");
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
