//! The readers (DESIGN FR-12, FR-13): a window of their own per PDF or book opened, its
//! document read by the page in parts through a `files-file` token.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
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

/// The windows that show one document, the picture viewer's and the readers' (and Link's,
/// each showing another PC): they close rather than hide to the tray, and keep no place
/// in state.toml.
pub fn is_document_window(label: &str) -> bool {
    ["viewer-", "pdf-", "book-", "link-"].iter().any(|prefix| {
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

/// One ink save at a time per PDF (final review C1): the modified-time check, the write
/// and the swap all happen under it, so two saves (Esc twice, the same PDF in two
/// windows) can't both pass the check and write over each other.
fn save_lock(path: &Path) -> Arc<Mutex<()>> {
    static LOCKS: LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = LazyLock::new(Mutex::default);
    let key = path.display().to_string().to_lowercase();
    let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    // A lock no save holds goes, so the map stays as small as the saves under way.
    locks.retain(|_, lock| Arc::strong_count(lock) > 1);
    Arc::clone(locks.entry(key).or_default())
}

/// `<name>` plus `suffix`, beside `path`.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!("{name}{suffix}"))
}

/// Saves ink into the PDF at `path`: its first `base_size` bytes (what pdf.js read), then
/// `tail`, pdf.js's update holding every stroke there is now, so each save replaces the
/// last one's update. Written to a partial of its own beside it and swapped in whole
/// (DESIGN 8.1), the Mark of the Web kept; refused on a read-only place, and when the
/// file changed since `modified_ms` (someone else's save). A save that would leave the
/// file as it is writes nothing (final review I1). The file's modified time after.
pub fn save_ink(
    path: &Path,
    base_size: u64,
    modified_at: i64,
    tail: &[u8],
) -> Result<i64, IpcError> {
    use std::io::{Read, Write};
    let lock = save_lock(path);
    let _saving = lock.lock().unwrap_or_else(PoisonError::into_inner);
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
    // No ink, and none saved before: the file already is what this save would write.
    if tail.is_empty() && meta.len() == base_size {
        return Ok(modified_at);
    }
    let expected = base_size + tail.len() as u64;
    let partial = beside(path, &format!(".{}.files-partial", unique_part()));
    let backup = beside(path, ".files-backup");
    let written = (|| -> std::io::Result<()> {
        // A name no other save uses, made new: nothing else writes into it.
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)?;
        std::io::copy(&mut std::fs::File::open(path)?.take(base_size), &mut out)?;
        out.write_all(tail)?;
        out.sync_all()?;
        // SIMPLIFICATION: the mark is written by the stream's path, which std can't open
        // through the partial's handle; the partial is still open, its name is this
        // save's alone, and its length is checked before the swap. Upgrade: an NT
        // relative open in files-win.
        if let Some(zone) = files_archive::zone_of(path) {
            files_archive::mark(&partial, &zone)?;
        }
        drop(out);
        if std::fs::metadata(&partial)?.len() != expected {
            return Err(std::io::Error::other("the copy written isn't whole"));
        }
        files_win::replace_file(&partial, path, &backup)
    })();
    if let Err(e) = written {
        undo_failed_swap(path, &partial, &backup);
        return Err(IpcError::new(
            ErrorCode::Internal,
            format!("The ink wasn't saved: {e}"),
        ));
    }
    // The original goes only once the file in its place is whole.
    let after = std::fs::metadata(path)?;
    if after.len() != expected {
        let _ = std::fs::rename(&backup, path);
        return Err(IpcError::new(
            ErrorCode::Internal,
            "The ink wasn't saved: the PDF wasn't whole after the save, so it was put back.",
        ));
    }
    let _ = std::fs::remove_file(&backup);
    Ok(modified_ms(&after))
}

/// Eight random hex digits: a partial's own name.
fn unique_part() -> String {
    crate::protocols::random_token()[..8].to_owned()
}

/// After a save that failed: the original back in place first when the swap stopped
/// half way (ReplaceFileW is two renames: antivirus holding the partial, or power lost,
/// leaves the PDF only as its backup, final review I2), then the partial gone.
fn undo_failed_swap(path: &Path, partial: &Path, backup: &Path) {
    if !path.exists()
        && backup.exists()
        && let Err(e) = std::fs::rename(backup, path)
    {
        tracing::warn!(error = %e, "the PDF couldn't be put back; it opens from its backup next time");
    }
    let _ = std::fs::remove_file(partial);
}

/// What an ink save stopped part way leaves beside a PDF, put right as it opens (final
/// review I2): the PDF back from its backup when only the backup is there, a backup
/// whose swap finished gone, and partials no save is writing gone.
pub fn recover_ink_leftovers(path: &Path) {
    let lock = save_lock(path);
    let _saving = lock.lock().unwrap_or_else(PoisonError::into_inner);
    let backup = beside(path, ".files-backup");
    if backup.exists() {
        let fixed = if path.exists() {
            std::fs::remove_file(&backup)
        } else {
            std::fs::rename(&backup, path)
        };
        if let Err(e) = fixed {
            tracing::warn!(error = %e, "an ink save's backup couldn't be put right");
        }
    }
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let prefix = format!("{}.", name.to_string_lossy()).to_lowercase();
    let Ok(beside_it) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in beside_it.flatten() {
        let other = entry.file_name().to_string_lossy().to_lowercase();
        if other.starts_with(&prefix) && other.ends_with(".files-partial") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether ink can be saved into `path`, asked when ink is first turned on rather than
/// as the PDF opens (final review M2: opening for writing on every open can raise a
/// Controlled Folder Access notice): the file opens for writing and its folder takes a
/// new file, as a save needs. Refused before anything is drawn.
pub fn ink_check(path: &Path) -> Result<(), IpcError> {
    let read_only = || IpcError::new(ErrorCode::AccessDenied, INK_READ_ONLY);
    if is_read_only(path) {
        return Err(read_only());
    }
    let is_refusal = |e: &std::io::Error| {
        matches!(
            e.kind(),
            ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem
        ) || e.raw_os_error() == Some(ERROR_WRITE_PROTECT)
    };
    if let Err(e) = std::fs::OpenOptions::new().write(true).open(path)
        && is_refusal(&e)
    {
        return Err(read_only());
    }
    let probe = beside(path, &format!(".{}.files-partial", unique_part()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(e) if is_refusal(&e) => Err(read_only()),
        Err(e) => Err(IpcError::new(
            ErrorCode::AccessDenied,
            format!("Ink can't be saved here: {e}"),
        )),
    }
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct InkCheckRequest {
    pub token: String,
}

/// Whether ink can be saved into this window's PDF, asked as ink is first turned on.
#[tauri::command(async)]
pub fn pdf_ink_check(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: InkCheckRequest,
) -> Result<(), IpcError> {
    let path = state
        .file_tokens
        .path(window.label(), &request.token)
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "This PDF isn't open here any more."))?;
    ink_check(&path)
}

/// What a close request does to a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseStep {
    /// It closes now.
    Close,
    /// Its page is asked first: a PDF reader saves its ink, then closes itself.
    AskPage,
    /// Its page was asked already and is still on it.
    Wait,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseAsk {
    Asked,
    Answered,
    Allowed,
}

/// The PDF readers asked to close (final review C3: Alt+F4, the taskbar or X closing the
/// window lost a drawing): the page saves its ink and closes itself; a page that doesn't
/// answer within `CLOSE_WAIT` (its script stuck) is closed anyway.
#[derive(Default)]
pub struct ReaderCloses(Mutex<HashMap<String, CloseAsk>>);

/// How long a reader's page has to answer a close before the window closes anyway.
pub const CLOSE_WAIT: Duration = Duration::from_secs(3);

impl ReaderCloses {
    pub fn on_close_requested(&self, label: &str) -> CloseStep {
        if !(label.starts_with("pdf-") && is_document_window(label)) {
            return CloseStep::Close;
        }
        let mut asks = self.lock();
        match asks.get(label) {
            Some(CloseAsk::Allowed) => {
                asks.remove(label);
                CloseStep::Close
            }
            Some(CloseAsk::Asked | CloseAsk::Answered) => CloseStep::Wait,
            None => {
                asks.insert(label.to_owned(), CloseAsk::Asked);
                CloseStep::AskPage
            }
        }
    }

    /// The page heard the ask and is saving: it closes itself.
    pub fn answered(&self, label: &str) {
        if let Some(ask) = self.lock().get_mut(label) {
            *ask = CloseAsk::Answered;
        }
    }

    /// The page is done, or never answered: the next close request closes.
    pub fn allow(&self, label: &str) {
        self.lock().insert(label.to_owned(), CloseAsk::Allowed);
    }

    /// `CLOSE_WAIT` after the ask: true, and allowed, when the page never answered.
    pub fn unanswered(&self, label: &str) -> bool {
        let mut asks = self.lock();
        if asks.get(label) == Some(&CloseAsk::Asked) {
            asks.insert(label.to_owned(), CloseAsk::Allowed);
            return true;
        }
        false
    }

    /// The page asked, then kept the window open (a save failed): ask again next time.
    pub fn kept_open(&self, label: &str) {
        self.lock().remove(label);
    }

    pub fn forget(&self, label: &str) {
        self.lock().remove(label);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, CloseAsk>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Sent to a PDF reader asked to close: it saves its ink, then closes itself.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct ReaderCloseAsked;

/// A PDF reader asked to close (Alt+F4, the taskbar, Windows ending the session): its
/// page is asked to save first; a page that doesn't answer is closed after `CLOSE_WAIT`.
/// True when the close waits.
pub fn hold_close(window: &tauri::Window) -> bool {
    use tauri_specta::Event;
    let state = window.state::<AppState>();
    match state.reader_closes.on_close_requested(window.label()) {
        CloseStep::Close => false,
        CloseStep::Wait => true,
        CloseStep::AskPage => {
            if let Err(e) = ReaderCloseAsked.emit_to(window, window.label()) {
                tracing::warn!(error = %e, "the reader wasn't asked to save before closing");
            }
            let (app, label) = (window.app_handle().clone(), window.label().to_owned());
            std::thread::spawn(move || {
                std::thread::sleep(CLOSE_WAIT);
                let state = app.state::<AppState>();
                if state.reader_closes.unanswered(&label)
                    && let Some(stuck) = app.get_webview_window(&label)
                {
                    // A page that can't answer can't answer the quit question either.
                    state.reader_ink.forget(&label);
                    let _ = stuck.close();
                }
            });
            true
        }
    }
}

/// The reader heard it was asked to close, and saves its ink before closing itself.
#[tauri::command]
pub fn reader_close_answer(window: tauri::Window, state: tauri::State<'_, AppState>) {
    state.reader_closes.answered(window.label());
}

/// The reader kept its window open after all (the ink didn't save): a later close asks
/// again.
#[tauri::command]
pub fn reader_close_kept(window: tauri::Window, state: tauri::State<'_, AppState>) {
    state.reader_closes.kept_open(window.label());
}

/// The PDF readers holding ink their file doesn't yet (review H1): a drawing not yet
/// committed, a save not yet made, or one refused. Quitting asks about it, and Quit anyway
/// asks each reader to save first.
#[derive(Default)]
pub struct ReaderInk(Mutex<InkMarks>);

#[derive(Default)]
struct InkMarks {
    unsaved: std::collections::BTreeSet<String>,
    /// Asked to save as Files quits, and not answered yet.
    asked: std::collections::BTreeSet<String>,
}

/// How long Quit anyway waits for the PDF readers to save their ink.
pub const INK_SAVE_WAIT: Duration = Duration::from_secs(5);

impl ReaderInk {
    /// The reader `label` says whether it holds ink not saved yet; said after an ask to
    /// save, it is the answer.
    pub fn mark(&self, label: &str, unsaved: bool) {
        let mut marks = self.lock();
        marks.asked.remove(label);
        if unsaved {
            marks.unsaved.insert(label.to_owned());
        } else {
            marks.unsaved.remove(label);
        }
    }

    /// How many readers hold ink not saved yet.
    pub fn count(&self) -> usize {
        self.lock().unsaved.len()
    }

    /// The reader closed: its ink was saved, or let go by Close without saving.
    pub fn forget(&self, label: &str) {
        let mut marks = self.lock();
        marks.unsaved.remove(label);
        marks.asked.remove(label);
    }

    /// Quit anyway: each reader holding ink not saved yet is asked to save it now (`ask`),
    /// then Files waits until each has answered, or `longest` passes. The readers whose ink
    /// is still not saved then: it is lost, as the quit question said.
    pub fn save_before_quitting(
        &self,
        ask: &dyn Fn(&str),
        longest: Duration,
        every: Duration,
    ) -> Vec<String> {
        let asked: Vec<String> = {
            let mut guard = self.lock();
            let marks = &mut *guard;
            marks.asked.clone_from(&marks.unsaved);
            marks.asked.iter().cloned().collect()
        };
        for label in &asked {
            ask(label);
        }
        let until = std::time::Instant::now() + longest;
        while !self.lock().asked.is_empty() && std::time::Instant::now() < until {
            std::thread::sleep(every);
        }
        self.lock().unsaved.iter().cloned().collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, InkMarks> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Sent to a PDF reader holding ink not saved yet as Files quits anyway: it saves now,
/// and says how that went (`reader_mark_ink`).
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct ReaderSaveAsked;

#[derive(Debug, Deserialize, specta::Type)]
pub struct ReaderInkRequest {
    pub unsaved: bool,
}

/// The reader says whether it holds ink its file doesn't yet (review H1).
#[tauri::command(async)]
pub fn reader_mark_ink(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ReaderInkRequest,
) {
    state.reader_ink.mark(window.label(), request.unsaved);
}

/// Quit anyway, with readers holding ink not saved yet: each saves now, waited for at
/// most `INK_SAVE_WAIT`. Call off the main thread: the readers answer through it.
pub fn save_ink_before_quitting(app: &tauri::AppHandle) {
    use tauri_specta::Event;
    let state = app.state::<AppState>();
    let lost = state.reader_ink.save_before_quitting(
        &|label| {
            if let Err(e) = ReaderSaveAsked.emit_to(app, label) {
                tracing::warn!(error = %e, "a reader wasn't asked to save its ink");
            }
        },
        INK_SAVE_WAIT,
        Duration::from_millis(50),
    );
    if !lost.is_empty() {
        tracing::warn!(readers = lost.len(), "ink not saved as Files quit");
    }
}

/// Closes this window without asking its page again: the reader saved its ink, or was
/// told to close without saving.
#[tauri::command]
pub fn window_close_now(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
) -> Result<(), IpcError> {
    // Its ink is saved, or let go: an exit question that holds this close doesn't count it.
    state.reader_ink.forget(window.label());
    state.reader_closes.allow(window.label());
    window.close().map_err(|e| {
        IpcError::new(ErrorCode::Internal, "The window didn't close.").with_detail(e.to_string())
    })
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

/// What reading.toml left out as it loaded (entries that didn't read, the file kept as
/// `.broken`), said once: the first window to ask shows it (final review M7).
#[tauri::command]
pub fn reading_problem(state: tauri::State<'_, AppState>) -> Option<String> {
    state
        .reading_problem
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

/// Opens a PDF for this window's page, with where it was left.
#[tauri::command(async)]
pub fn pdf_open(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: PathRequest,
) -> Result<DocToken, IpcError> {
    let path = full_path(&request.path)?;
    recover_ink_leftovers(&path);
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
    let not_zip = || {
        IpcError::new(
            ErrorCode::Invalid,
            "This book is damaged: it isn't the zip EPUB and comic books are.",
        )
    };
    // Only a zip: a .tar.gz named .epub would be unpacked whole for every page asked
    // for (final review M3).
    if !files_archive::is_zip(path) {
        return Err(not_zip());
    }
    let index = files_archive::ArchiveIndex::open(path, None).map_err(|e| match e {
        files_archive::ArchiveError::Unsupported => not_zip(),
        other => IpcError::new(
            ErrorCode::Invalid,
            format!("This book couldn't be opened: it {other}."),
        ),
    })?;
    // One open archive for every page the window asks for, not one per request.
    let zip = files_archive::OpenZip::open(path).map_err(|e| {
        IpcError::new(
            ErrorCode::Invalid,
            format!("This book couldn't be opened: it {e}."),
        )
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
    let token = contents.mint(window, path.to_path_buf(), index, zip);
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

/// The longest place in a book kept: a real one is a few dozen characters, and a book
/// whose element ids run to megabytes would otherwise send and store them every page
/// (final review B-14).
pub const BOOK_POSITION_MAX: usize = 2048;

/// A place in a book as reading.toml keeps it, or why not.
pub fn checked_book_pos(pos: BookPos) -> Result<BookPos, IpcError> {
    if pos.cfi.len() > BOOK_POSITION_MAX {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "This place in the book is too long to keep.",
        ));
    }
    Ok(pos)
}

/// Keeps where this window's book is now, for the next time it opens.
#[tauri::command(async)]
pub fn book_position(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: BookPositionRequest,
) -> Result<(), IpcError> {
    let pos = checked_book_pos(request.pos)?;
    let path = state
        .content_tokens
        .path(window.label(), &request.token)
        .or_else(|| state.file_tokens.path(window.label(), &request.token))
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "This book isn't open here any more."))?;
    state
        .reading
        .set_book(&path, pos, crate::commands::places::now_ms());
    Ok(())
}

/// Windows' code for a write-protected disk.
const ERROR_WRITE_PROTECT: i32 = 19;

/// Whether nothing can be saved into `path` (Part II Gotcha 4), as far as can be told
/// without opening it for writing: it's gone, marked read-only, or a copy taken out of an
/// archive. Its permissions and its disk are asked when ink is turned on (`ink_check`).
pub fn is_read_only(path: &Path) -> bool {
    if is_archive_copy(path) {
        return true;
    }
    let Ok(meta) = std::fs::metadata(path) else {
        return true;
    };
    meta.is_dir() || meta.permissions().readonly()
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
        assert!(is_read_only(&dir.path().join("gone.pdf")));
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

    /// The names left beside `path` in its folder, other than its own.
    fn left_beside(path: &Path) -> Vec<String> {
        let own = path.file_name().unwrap().to_string_lossy().into_owned();
        std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| *name != own)
            .collect()
    }

    #[test]
    fn two_saves_at_once_of_one_marked_pdf_never_lose_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("downloaded.pdf");
        let original = b"%PDF-1.7 the original bytes".to_vec();
        std::fs::write(&path, &original).unwrap();
        let zone = b"[ZoneTransfer]\r\nZoneId=3\r\n";
        std::fs::write(format!("{}:Zone.Identifier", path.display()), zone).unwrap();
        // Written a day ago, so a save's new time always differs from it.
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(86_400))
            .unwrap();
        let opened = modified_ms_of(&path);
        let base = original.len() as u64;
        // Esc twice, or the same PDF drawn on in two windows: two saves from one opening.
        let saves: Vec<_> = [b" stroke from the first".as_slice(), b" second".as_slice()]
            .into_iter()
            .map(|tail| {
                let path = path.clone();
                std::thread::spawn(move || save_ink(&path, base, opened, tail))
            })
            .collect();
        let results: Vec<_> = saves.into_iter().map(|s| s.join().unwrap()).collect();
        // One wins; the other finds the file changed under it, and writes nothing.
        let won = results.iter().filter(|r| r.is_ok()).count();
        assert_eq!(won, 1, "{results:?}");
        let refused = results.iter().find_map(|r| r.as_ref().err()).unwrap();
        assert!(refused.message.contains("changed"), "{}", refused.message);
        let kept = std::fs::read(&path).unwrap();
        assert!(kept.starts_with(&original), "never zeroed: {kept:?}");
        let with = |tail: &[u8]| [original.as_slice(), tail].concat();
        assert!(
            kept == with(b" stroke from the first") || kept == with(b" second"),
            "one whole save: {kept:?}"
        );
        let mark = std::fs::read(format!("{}:Zone.Identifier", path.display())).unwrap();
        assert_eq!(mark, zone);
        assert_eq!(
            left_beside(&path),
            Vec::<String>::new(),
            "no partial, no backup"
        );
    }

    #[test]
    fn a_save_with_nothing_to_change_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("read.pdf");
        std::fs::write(&path, b"%PDF-1.7 untouched").unwrap();
        let opened = modified_ms_of(&path);
        // Opened, read, and closed (or ink turned on and off): no stroke, none before.
        let after = save_ink(&path, 18, opened, b"").unwrap();
        assert_eq!(after, opened, "its date stays");
        assert_eq!(modified_ms_of(&path), opened);
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.7 untouched");
        // Strokes saved, then all undone: the update goes, back to the bytes read.
        let inked = save_ink(&path, 18, opened, b" stroke").unwrap();
        save_ink(&path, 18, inked, b"").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.7 untouched");
    }

    #[test]
    fn a_swap_stopped_half_way_puts_the_pdf_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.pdf");
        let partial = dir.path().join("notes.pdf.1a2b3c4d.files-partial");
        let backup = dir.path().join("notes.pdf.files-backup");
        // ReplaceFileW stopped between its renames: the PDF is only its backup.
        std::fs::write(&backup, b"%PDF the original").unwrap();
        std::fs::write(&partial, b"%PDF the original and ink").unwrap();
        undo_failed_swap(&path, &partial, &backup);
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF the original");
        assert_eq!(left_beside(&path), Vec::<String>::new());
        // Files stopped altogether there: the next opening puts it right.
        std::fs::rename(&path, &backup).unwrap();
        std::fs::write(&partial, b"half").unwrap();
        recover_ink_leftovers(&path);
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF the original");
        assert_eq!(left_beside(&path), Vec::<String>::new());
        // A swap that finished but whose backup stayed: the backup goes, the PDF stays.
        std::fs::write(&backup, b"%PDF older").unwrap();
        recover_ink_leftovers(&path);
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF the original");
        assert_eq!(left_beside(&path), Vec::<String>::new());
    }

    #[test]
    fn ink_is_checked_when_it_is_turned_on_not_when_the_pdf_opens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.pdf");
        std::fs::write(&path, b"%PDF").unwrap();
        // The file opens for writing and its folder takes a new file: ink may be drawn,
        // and the check leaves nothing behind.
        ink_check(&path).unwrap();
        assert_eq!(left_beside(&path), Vec::<String>::new());
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions.clone()).unwrap();
        assert_eq!(ink_check(&path).unwrap_err().message, INK_READ_ONLY);
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&path, permissions).unwrap();
        assert_eq!(
            ink_check(&dir.path().join("gone.pdf")).unwrap_err().message,
            INK_READ_ONLY
        );
    }

    #[test]
    fn a_place_in_a_book_is_kept_only_while_it_is_a_sensible_length() {
        let kept = checked_book_pos(BookPos {
            cfi: "epubcfi(/6/14!/4/2/1:0)".to_owned(),
            progress: 0.5,
        })
        .unwrap();
        assert_eq!(kept.cfi, "epubcfi(/6/14!/4/2/1:0)");
        let hostile = BookPos {
            cfi: format!("epubcfi(/6/2!/4[{}])", "x".repeat(1 << 20)),
            progress: 0.1,
        };
        assert_eq!(
            checked_book_pos(hostile).unwrap_err().code,
            ErrorCode::Invalid
        );
    }

    #[test]
    fn only_a_zip_opens_as_an_epub_or_comic() {
        use crate::protocols::ContentTokens;
        let d = tempfile::tempdir().unwrap();
        // A gzip stream named .epub (its magic bytes, then anything): its pages would be
        // unpacked whole for every one asked for.
        let fake = d.path().join("packed.epub");
        let mut gz = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
        gz.extend_from_slice(b"compressed pages");
        std::fs::write(&fake, gz).unwrap();
        let (files, contents) = (FileTokens::default(), ContentTokens::default());
        let refused = book_token(&files, &contents, "book-1", &fake).unwrap_err();
        assert!(
            refused.message.contains("isn't the zip"),
            "{}",
            refused.message
        );
    }

    #[test]
    fn a_pdf_reader_asked_to_close_saves_first_and_a_stuck_one_closes_anyway() {
        let closes = ReaderCloses::default();
        // Not a PDF reader: it closes as it always did.
        assert_eq!(closes.on_close_requested("main"), CloseStep::Close);
        assert_eq!(closes.on_close_requested("book-2"), CloseStep::Close);
        // Alt+F4 on a reader: its page is asked once; a second Alt+F4 waits for it.
        assert_eq!(closes.on_close_requested("pdf-3"), CloseStep::AskPage);
        assert_eq!(closes.on_close_requested("pdf-3"), CloseStep::Wait);
        closes.answered("pdf-3");
        assert!(!closes.unanswered("pdf-3"), "it answered: no forced close");
        // The ink saved: the page closes for real.
        closes.allow("pdf-3");
        assert_eq!(closes.on_close_requested("pdf-3"), CloseStep::Close);
        // A page that never answers (its script stuck) is closed after the wait.
        assert_eq!(closes.on_close_requested("pdf-4"), CloseStep::AskPage);
        assert!(closes.unanswered("pdf-4"));
        assert_eq!(closes.on_close_requested("pdf-4"), CloseStep::Close);
        // A save that failed kept the window open: the next close asks again.
        assert_eq!(closes.on_close_requested("pdf-5"), CloseStep::AskPage);
        closes.answered("pdf-5");
        closes.kept_open("pdf-5");
        assert_eq!(closes.on_close_requested("pdf-5"), CloseStep::AskPage);
    }

    #[test]
    fn quit_anyway_asks_each_reader_to_save_its_ink_and_waits_for_the_answers() {
        // Review H1: Exit, the tray's Exit, --exit and Switch lost ink not saved yet.
        let ink = ReaderInk::default();
        ink.mark("pdf-1", true);
        ink.mark("pdf-2", true);
        ink.mark("pdf-3", true);
        ink.mark("pdf-3", false);
        assert_eq!(ink.count(), 2, "pdf-3 saved its ink");
        // Each reader asked answers at once: pdf-1 saved, pdf-2's save refused.
        let asked = std::cell::RefCell::new(Vec::new());
        let left = ink.save_before_quitting(
            &|label| {
                asked.borrow_mut().push(label.to_owned());
                ink.mark(label, label == "pdf-2");
            },
            Duration::from_secs(5),
            Duration::from_millis(1),
        );
        assert_eq!(*asked.borrow(), ["pdf-1", "pdf-2"]);
        assert_eq!(left, ["pdf-2"], "what the quit question said is lost");
        // A reader that never answers (its page stuck) is waited for so long only.
        let started = std::time::Instant::now();
        let left =
            ink.save_before_quitting(&|_| {}, Duration::from_millis(30), Duration::from_millis(1));
        assert_eq!(left, ["pdf-2"]);
        assert!(started.elapsed() >= Duration::from_millis(30));
        // A reader that closed holds nothing.
        ink.forget("pdf-2");
        assert_eq!(ink.count(), 0);
    }
}
