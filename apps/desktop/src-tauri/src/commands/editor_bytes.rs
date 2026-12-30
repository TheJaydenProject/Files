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
use crate::commands::ops::full_path;

/// Writes the table, as edited, to `target`: beside it first, then swapped in whole, so a
/// failed save leaves the old file as it was.
pub(crate) fn save_table(
    table: &PieceTable,
    target: &Path,
    offset: u64,
    len: u64,
) -> std::io::Result<()> {
    let name = target
        .file_name()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?
        .to_string_lossy()
        .into_owned();
    let beside = |suffix: &str| target.with_file_name(format!("{name}.{suffix}"));
    let (partial, old) = (beside("files-partial"), beside("files-old"));
    let written = std::fs::File::create(&partial).and_then(|file| {
        let mut out = std::io::BufWriter::new(file);
        table.write_to(&mut out, offset, len)?;
        out.flush()?;
        out.get_ref().sync_all()
    });
    if let Err(e) = written.and_then(|()| files_win::replace_file(&partial, target, &old)) {
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    if let Err(e) = std::fs::remove_file(&old)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(error = %e, "the byte view's backup copy stayed beside the file");
    }
    Ok(())
}

/// The byte view's open files, by lowercased path.
#[derive(Default)]
pub struct ByteFiles(Mutex<HashMap<String, PieceTable>>);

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
    /// Runs `with` on the table of `path`, opening it first if it isn't open.
    fn with<T>(
        &self,
        path: &str,
        insert_limit: u64,
        with: impl FnOnce(&mut PieceTable) -> Result<T, IpcError>,
    ) -> Result<T, IpcError> {
        let disk_path = disk(path)?;
        let mut tables = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let key = key_of(&disk_path);
        if !tables.contains_key(&key) {
            let table =
                PieceTable::open(&disk_path, insert_limit).map_err(|e| io_error(path, e))?;
            tables.insert(key.clone(), table);
        }
        with(tables.get_mut(&key).expect("just put there"))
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
}

/// Save range as…: the range's bytes, as edited, in a file of their own.
#[tauri::command(async)]
pub fn bytes_save_range(
    state: tauri::State<'_, AppState>,
    request: BytesSaveRangeRequest,
) -> Result<(), IpcError> {
    let limit = insert_limit(&state);
    let target = disk(&request.target)?;
    if key_of(&target) == key_of(&disk(&request.path)?) {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Save the range in another file (Ctrl+S saves this one).",
        ));
    }
    state.byte_files.with(&request.path, limit, |t| {
        save_table(t, &target, request.offset, request.len)
            .map_err(|e| io_error(&request.target, e))
    })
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
}
