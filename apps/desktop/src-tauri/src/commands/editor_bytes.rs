//! The editor's byte view (Ctrl+Shift+H, Part II "Text editor window"): a file's bytes
//! read a window at a time, edited over pieces, saved whole or in part.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use base64::Engine as _;
use files_core::{ErrorCode, IpcError};
use files_text::{CopyAs, EditRefused, PieceTable};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::commands::editor::{
    FileStamp, SaveOutcome, recover_interrupted_save, stamp_of, write_document_with,
};
use crate::commands::ops::full_path;

/// Writes the table, as edited, to `target`: beside it first, then swapped in whole, so a
/// failed save leaves the old file as it was (the editor's own save, write_document_with).
pub(crate) fn save_table(
    table: &PieceTable,
    target: &Path,
    offset: u64,
    len: u64,
) -> std::io::Result<()> {
    write_document_with(target, |file| {
        let mut out = std::io::BufWriter::new(file);
        table.write_to(&mut out, offset, len)?;
        out.flush()
    })
}

/// A file open in the byte view: its edits over pieces of the file, and the file as it
/// was when they started.
struct Table {
    table: PieceTable,
    stamp: Option<FileStamp>,
}

/// The byte view's open files, by lowercased path.
#[derive(Default)]
pub struct ByteFiles(Mutex<HashMap<String, Table>>);

fn key_of(path: &Path) -> String {
    path.display().to_string().to_lowercase()
}

fn disk(text: &str) -> Result<std::path::PathBuf, IpcError> {
    Ok(files_win::verbatim(&full_path(text)?))
}

fn io_error(path: &str, e: std::io::Error) -> IpcError {
    let error = IpcError::from(e);
    IpcError {
        message: format!("“{path}”: {}", error.message),
        ..error
    }
}

fn refused(e: EditRefused) -> IpcError {
    match e {
        EditRefused::TooBigToInsert { limit_gib } => IpcError::new(
            ErrorCode::TooBig,
            format!(
                "Not inserted: the file is bigger than {limit_gib} GiB, the byte view's insert limit (Editor settings, Files). Overwriting works."
            ),
        ),
        EditRefused::OutOfRange => {
            IpcError::new(ErrorCode::Invalid, "That's past the end of the file.")
        }
    }
}

impl ByteFiles {
    /// Runs `with` on the table of `path`, opening it first if it isn't open. A file
    /// another program changed meanwhile is read again when the table holds no edits;
    /// with edits, the table's pieces no longer fit the file, and it's refused (final
    /// review I6).
    fn with<T>(
        &self,
        path: &str,
        insert_limit: u64,
        with: impl FnOnce(&mut PieceTable) -> Result<T, IpcError>,
    ) -> Result<T, IpcError> {
        let disk_path = disk(path)?;
        let mut tables = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let key = key_of(&disk_path);
        let now = stamp_of(&disk_path).ok();
        if let Some(open) = tables.get(&key)
            && open.stamp != now
        {
            if open.table.is_changed() {
                return Err(IpcError::new(
                    ErrorCode::Invalid,
                    "The file changed on disk since the byte view read it: its edits can't be saved over it. Reload it (F5) to see the file as it is now.",
                ));
            }
            tables.remove(&key);
        }
        if !tables.contains_key(&key) {
            // A save of this file stopped between its two renames is undone first.
            if let Err(e) = recover_interrupted_save(&disk_path) {
                tracing::warn!(error = %e, "a stopped save of the file couldn't be undone");
            }
            let table =
                PieceTable::open(&disk_path, insert_limit).map_err(|e| io_error(path, e))?;
            let stamp = stamp_of(&disk_path).ok();
            tables.insert(key.clone(), Table { table, stamp });
        }
        with(&mut tables.get_mut(&key).expect("just put there").table)
    }

    /// Save range as… (and the byte view's Save as): the range of `path`'s table, as
    /// edited, in `target`; a file already there waits for Replace (`replace`).
    fn save_range(
        &self,
        path: &str,
        insert_limit: u64,
        offset: u64,
        len: u64,
        target_text: &str,
        replace: bool,
    ) -> Result<SaveOutcome, IpcError> {
        let target = disk(target_text)?;
        if key_of(&target) == key_of(&disk(path)?) {
            return Err(IpcError::new(
                ErrorCode::Invalid,
                "Save the range in another file (Ctrl+S saves this one).",
            ));
        }
        if !replace && target.try_exists().unwrap_or(false) {
            return Ok(SaveOutcome::Exists);
        }
        self.with(path, insert_limit, |t| {
            save_table(t, &target, offset, len).map_err(|e| io_error(target_text, e))
        })?;
        let stamp = stamp_of(&target).map_err(|e| io_error(target_text, e))?;
        Ok(SaveOutcome::Saved { stamp })
    }

    fn forget(&self, path: &str) {
        if let Ok(disk_path) = disk(path) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&key_of(&disk_path));
        }
    }

    pub fn clear(&self) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

/// `[editor] bytes_copy` in bytes: inserting into a bigger file is refused.
fn insert_limit(state: &AppState) -> u64 {
    u64::from(state.settings.config().editor.bytes_copy.clamp(1, 4096)) << 30
}

/// A file in the byte view: its length and whether it holds unsaved edits.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BytesInfo {
    #[specta(type = u32)]
    pub len: u64,
    pub is_changed: bool,
}

fn info(table: &PieceTable) -> BytesInfo {
    BytesInfo {
        len: table.len(),
        is_changed: table.is_changed(),
    }
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct BytesPathRequest {
    pub path: String,
}

/// Opens a file in the byte view (or tells how it stands there).
#[tauri::command(async)]
pub fn bytes_open(
    state: tauri::State<'_, AppState>,
    request: BytesPathRequest,
) -> Result<BytesInfo, IpcError> {
    let limit = insert_limit(&state);
    state.byte_files.with(&request.path, limit, |t| Ok(info(t)))
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct BytesReadRequest {
    pub path: String,
    #[specta(type = f64)]
    pub offset: u64,
    pub len: u32,
}

/// Some bytes, as base64 (a window of rows; at most 1 MB).
#[tauri::command(async)]
pub fn bytes_read(
    state: tauri::State<'_, AppState>,
    request: BytesReadRequest,
) -> Result<String, IpcError> {
    let limit = insert_limit(&state);
    let len = request.len.min(1 << 20) as usize;
    state.byte_files.with(&request.path, limit, |t| {
        let bytes = t
            .read(request.offset, len)
            .map_err(|e| io_error(&request.path, e))?;
        Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
    })
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct BytesEditRequest {
    pub path: String,
    #[specta(type = f64)]
    pub offset: u64,
    /// The bytes, as base64.
    pub bytes: String,
    /// Insert (the Insert key's mode) rather than overwrite.
    pub insert: bool,
}

/// Overwrites or inserts bytes.
#[tauri::command(async)]
pub fn bytes_edit(
    state: tauri::State<'_, AppState>,
    request: BytesEditRequest,
) -> Result<BytesInfo, IpcError> {
    let limit = insert_limit(&state);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&request.bytes)
        .map_err(|_| IpcError::new(ErrorCode::Invalid, "Those aren't bytes."))?;
    state.byte_files.with(&request.path, limit, |t| {
        let done = if request.insert {
            t.insert(request.offset, &bytes)
        } else {
            t.overwrite(request.offset, &bytes)
        };
        done.map_err(refused)?;
        Ok(info(t))
    })
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct BytesRangeRequest {
    pub path: String,
    #[specta(type = f64)]
    pub offset: u64,
    #[specta(type = f64)]
    pub len: u64,
}

/// Fill with zeros: the range's bytes become 0.
#[tauri::command(async)]
pub fn bytes_fill_zero(
    state: tauri::State<'_, AppState>,
    request: BytesRangeRequest,
) -> Result<BytesInfo, IpcError> {
    let limit = insert_limit(&state);
    if request.len > 64 << 20 {
        return Err(IpcError::new(
            ErrorCode::TooBig,
            "Fill with zeros takes up to 64 MB at a time.",
        ));
    }
    state.byte_files.with(&request.path, limit, |t| {
        let len = request.len.min(t.len().saturating_sub(request.offset));
        let zeros = vec![0u8; usize::try_from(len).unwrap_or(0)];
        t.overwrite(request.offset, &zeros).map_err(refused)?;
        Ok(info(t))
    })
}

/// Saves the byte view's edits to the file (Ctrl+S in the byte view).
#[tauri::command(async)]
pub fn bytes_save(
    state: tauri::State<'_, AppState>,
    request: BytesPathRequest,
) -> Result<BytesInfo, IpcError> {
    let limit = insert_limit(&state);
    let target = disk(&request.path)?;
    state.byte_files.with(&request.path, limit, |t| {
        save_table(t, &target, 0, t.len()).map_err(|e| io_error(&request.path, e))
    })?;
    // The file is new now: its table starts again from it.
    state.byte_files.forget(&request.path);
    state.byte_files.with(&request.path, limit, |t| Ok(info(t)))
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct BytesSaveRangeRequest {
    pub path: String,
    #[specta(type = f64)]
    pub offset: u64,
    #[specta(type = f64)]
    pub len: u64,
    pub target: String,
    /// Replace chosen: a file already under `target` may go.
    pub replace: bool,
}

/// Save range as… (and the byte view's Save as): the range's bytes, as edited, in a
/// file of their own; a name that's taken waits for Replace it? (final review C2).
#[tauri::command(async)]
pub fn bytes_save_range(
    state: tauri::State<'_, AppState>,
    request: BytesSaveRangeRequest,
) -> Result<SaveOutcome, IpcError> {
    let limit = insert_limit(&state);
    state.byte_files.save_range(
        &request.path,
        limit,
        request.offset,
        request.len,
        &request.target,
        request.replace,
    )
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct BytesDifferenceRequest {
    pub path: String,
    pub other: String,
    #[specta(type = f64)]
    pub from: u64,
    pub forward: bool,
}

/// F7 and Shift+F7 after Compare with…: the next or previous byte where the two differ.
#[tauri::command(async)]
pub fn bytes_next_difference(
    state: tauri::State<'_, AppState>,
    request: BytesDifferenceRequest,
) -> Result<Option<f64>, IpcError> {
    let limit = insert_limit(&state);
    let other = disk(&request.other)?;
    let other_table = PieceTable::open(&other, limit).map_err(|e| io_error(&request.other, e))?;
    state.byte_files.with(&request.path, limit, |t| {
        files_text::next_difference(t, &other_table, request.from, request.forward)
            .map(|found| found.map(|at| at as f64))
            .map_err(|e| io_error(&request.path, e))
    })
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct BytesCopyAsRequest {
    pub path: String,
    #[specta(type = f64)]
    pub offset: u64,
    pub len: u32,
    pub form: CopyAs,
    pub upper: bool,
}

/// Copy as…: the selection, as a paste-ready literal, on the clipboard.
#[tauri::command(async)]
pub fn bytes_copy_as(
    state: tauri::State<'_, AppState>,
    request: BytesCopyAsRequest,
) -> Result<(), IpcError> {
    let limit = insert_limit(&state);
    let text = state.byte_files.with(&request.path, limit, |t| {
        let bytes = t
            .read(request.offset, request.len.min(16 << 20) as usize)
            .map_err(|e| io_error(&request.path, e))?;
        Ok(files_text::copy_as(&bytes, request.form, request.upper))
    })?;
    let mut clip: Vec<u8> = text
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    clip.shrink_to_fit();
    files_win::clipboard_set(&[(files_win::ClipFormat::Text, clip)])?;
    Ok(())
}

/// Leaves a file's byte view, dropping its unsaved edits.
#[tauri::command(async)]
pub fn bytes_close(state: tauri::State<'_, AppState>, request: BytesPathRequest) {
    state.byte_files.forget(&request.path);
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn an_edited_file_saves_whole_or_in_part_leaving_nothing_beside_it() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("data.bin");
        fs::write(&path, b"0123456789").unwrap();
        let mut table = PieceTable::open(&path, 1 << 30).unwrap();
        table.insert(3, b"abc").unwrap();
        // While the table holds the file open, it is still replaced.
        save_table(&table, &path, 0, table.len()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"012abc3456789");
        let part = d.path().join("part.bin");
        save_table(&table, &part, 2, 4).unwrap();
        assert_eq!(fs::read(&part).unwrap(), b"2abc");
        let mut names: Vec<String> = fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["data.bin", "part.bin"]);
    }

    #[test]
    fn a_table_whose_file_changed_is_read_again_or_refused() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("data.bin");
        fs::write(&path, [1u8, 2, 3, 4]).unwrap();
        let files = ByteFiles::default();
        let at = path.display().to_string();
        let len = |files: &ByteFiles| files.with(&at, 1 << 30, |t| Ok(t.len()));
        assert_eq!(len(&files).unwrap(), 4);
        // Another program wrote the file: a table with no edits reads it again.
        fs::write(&path, [9u8; 10]).unwrap();
        assert_eq!(len(&files).unwrap(), 10);
        // With edits, the table can't be laid over a file that changed under it.
        files
            .with(&at, 1 << 30, |t| t.overwrite(0, &[7]).map_err(refused))
            .unwrap();
        fs::write(&path, [5u8; 3]).unwrap();
        let e = len(&files).unwrap_err();
        assert!(e.message.contains("changed"), "{}", e.message);
    }

    #[test]
    fn save_range_as_asks_before_replacing_a_file() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("data.bin");
        let part = d.path().join("part.bin");
        fs::write(&path, b"0123456789").unwrap();
        fs::write(&part, b"keep me").unwrap();
        let files = ByteFiles::default();
        let (at, to) = (path.display().to_string(), part.display().to_string());
        assert_eq!(
            files.save_range(&at, 1 << 30, 2, 4, &to, false).unwrap(),
            SaveOutcome::Exists
        );
        assert_eq!(fs::read(&part).unwrap(), b"keep me");
        // Replace chosen: written.
        assert!(matches!(
            files.save_range(&at, 1 << 30, 2, 4, &to, true).unwrap(),
            SaveOutcome::Saved { .. }
        ));
        assert_eq!(fs::read(&part).unwrap(), b"2345");
    }
}
