//! The clipboard for the window (DESIGN Part II): copy, cut and paste files, paste a
//! picture as a file, copy paths and pictures.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use files_core::{ErrorCode, IpcError};
use files_jobs::{CopyJob, CopyMode, Created, JobId, JobProgress, NewContent, NewFile, UndoStep};
use files_settings::{PastedPicturesConfig, PictureType};
use files_shell::{ClipPicture, Clipboard, Pasting, SystemClipboard};
use files_win::{ClipFormat, ComApartment, LocalTime, PictureBytes, PictureFormat};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

use crate::AppState;
use crate::commands::ops::{
    Items, ItemsRequest, OTHER_PROGRAMS_GET_ANOTHER, PROGRAMS_CANT_OPEN, full_path, record_now,
    refuse_unreachable, resolve,
};

#[derive(Debug, Deserialize, specta::Type)]
pub struct ClipboardCopyRequest {
    pub items: Items,
    /// Ctrl+X: they move where they are pasted.
    pub cut: bool,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct PasteRequest {
    /// The folder to paste into.
    pub folder: String,
}

/// What a paste did.
#[derive(Debug, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PasteOutcome {
    /// Files on the clipboard: a job copying them in (moving, after a cut), on the
    /// request's channel.
    Files {
        job: JobId,
    },
    /// A picture, saved in the folder under this name.
    Picture {
        name: String,
    },
    Nothing,
}

/// What the clipboard holds: the Paste item says "Paste picture" for a picture, and is
/// greyed with nothing to paste (Part II).
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ClipboardHolds {
    Files,
    Picture,
    Nothing,
}

/// Ctrl+C and Ctrl+X: the items as files on the clipboard, copied or moved where pasted.
#[tauri::command(async)]
pub fn clipboard_copy(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ClipboardCopyRequest,
) -> Result<(), IpcError> {
    let paths = resolve(request.items, &window, &state)?;
    copy_to_clipboard(&SystemClipboard, &paths, request.cut)
}

/// `paths` as files on `clipboard`, unless one has a name only `\\?\` reaches (B-19):
/// a program pasting the plain path would get the file beside it.
fn copy_to_clipboard(
    clipboard: &dyn Clipboard,
    paths: &[PathBuf],
    cut: bool,
) -> Result<(), IpcError> {
    refuse_unreachable(paths, OTHER_PROGRAMS_GET_ANOTHER)?;
    files_shell::copy_files(clipboard, paths, cut)?;
    Ok(())
}

/// Copy path (Ctrl+Shift+C) and Copy folder path: the paths as text, one per line.
#[tauri::command(async)]
pub fn clipboard_copy_paths(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ItemsRequest,
) -> Result<(), IpcError> {
    let paths = resolve(request.items, &window, &state)?;
    files_shell::copy_paths(&SystemClipboard, &paths)?;
    Ok(())
}

/// Copy the picture (Ctrl+Alt+C): the picture in one file, as a picture.
#[tauri::command(async)]
pub fn clipboard_copy_picture(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ItemsRequest,
) -> Result<(), IpcError> {
    let paths = resolve(request.items, &window, &state)?;
    let [path] = paths.as_slice() else {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Copy the picture copies one picture: choose just one.",
        ));
    };
    // Windows' picture reader takes the plain path, which reaches the file beside it.
    refuse_unreachable(&paths, PROGRAMS_CANT_OPEN)?;
    let _com = ComApartment::enter();
    files_shell::copy_picture(&SystemClipboard, path).map_err(|e| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match e.kind() {
            std::io::ErrorKind::InvalidData => IpcError::new(
                ErrorCode::Unsupported,
                format!("“{name}” isn't a picture Windows can read."),
            ),
            std::io::ErrorKind::FileTooLarge | std::io::ErrorKind::OutOfMemory => IpcError::new(
                ErrorCode::TooBig,
                format!("“{name}” is too big to copy as a picture. Copy the file instead."),
            )
            .with_detail(e.to_string()),
            _ => e.into(),
        }
    })
}

/// Ctrl+V: files on the clipboard are copied in (moved, after a cut); a picture is saved
/// as a file named by `[pasted_pictures]`, which Ctrl+Z takes back.
#[tauri::command(async)]
pub fn clipboard_paste(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    request: PasteRequest,
    channel: Channel<JobProgress>,
) -> Result<PasteOutcome, IpcError> {
    let folder = full_path(&request.folder)?;
    let pictures = state.settings.config().pasted_pictures.clone();
    let sink = crate::commands::ops::job_sink(&app, "Paste", channel, |_| {});
    let journal = Arc::clone(&state.journal);
    // A paste is a copy within this PC: links are made as links.
    let links = crate::commands::ops::links_for_copy(false, &state.settings.config().copying.links);
    let outcome = paste_into(
        &SystemClipboard,
        &folder,
        &pictures,
        files_win::local_now(),
        &mut |job| {
            let job = job.journal(Arc::clone(&journal)).links(links);
            state.jobs.start(Box::new(job), sink.clone())
        },
    )?;
    if let PasteOutcome::Picture { name } = &outcome
        && let Ok(created) = Created::of(&folder.join(name))
    {
        let step = UndoStep::Copy {
            created: vec![created],
        };
        record_now(&state.journal, "paste picture", step, name);
    }
    Ok(outcome)
}

#[tauri::command]
pub fn clipboard_holds() -> ClipboardHolds {
    if files_win::clipboard_has(ClipFormat::Files) {
        ClipboardHolds::Files
    } else if [ClipFormat::Png, ClipFormat::DibV5, ClipFormat::Dib]
        .into_iter()
        .any(files_win::clipboard_has)
    {
        ClipboardHolds::Picture
    } else {
        ClipboardHolds::Nothing
    }
}

/// A paste from `clipboard` into `folder`: files go to a copy or move job made by
/// `start`; a picture is written as a file named from `pictures` at time `at`.
pub(crate) fn paste_into(
    clipboard: &dyn Clipboard,
    folder: &Path,
    pictures: &PastedPicturesConfig,
    at: LocalTime,
    start: &mut dyn FnMut(CopyJob) -> JobId,
) -> Result<PasteOutcome, IpcError> {
    match files_shell::what_to_paste(clipboard)? {
        Pasting::Files { paths, is_cut } => {
            let mode = if is_cut {
                CopyMode::Move
            } else {
                CopyMode::Copy
            };
            let job = start(CopyJob::new(paths, folder.to_path_buf(), mode));
            // What was cut is pasted once, as Explorer has it.
            // SIMPLIFICATION: emptied as the move starts, so a move that fails leaves
            // the items where they were but no longer on the clipboard.
            if is_cut {
                clipboard.set(&[])?;
            }
            Ok(PasteOutcome::Files { job })
        }
        Pasting::Picture(picture) => {
            let (format, extension) = match pictures.format {
                PictureType::Png => (PictureFormat::Png, "png"),
                PictureType::Jpg => (PictureFormat::Jpeg, "jpg"),
            };
            let bytes = match (&picture, format) {
                // A PNG pasted as a PNG goes in as it came.
                (ClipPicture::Png(png), PictureFormat::Png) => png.clone(),
                (ClipPicture::Png(png), _) => {
                    let _com = ComApartment::enter();
                    files_win::encode_picture(PictureBytes::Png(png), format)?
                }
                (ClipPicture::Dib(dib), _) => {
                    let _com = ComApartment::enter();
                    files_win::encode_picture(PictureBytes::Dib(dib), format)?
                }
            };
            let name = format!(
                "{}.{extension}",
                files_shell::pasted_name(&pictures.name, at)
            );
            let file = NewFile::default_named(name, NewContent::Bytes(bytes));
            let made = files_jobs::new_file(folder, &file)?;
            Ok(PasteOutcome::Picture { name: made })
        }
        Pasting::Nothing => Ok(PasteOutcome::Nothing),
    }
}
#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    use files_jobs::{JobProgress, JobState, Queue};
    use files_win::ClipFormat;

    use super::*;

    #[derive(Default)]
    struct Memory(RefCell<HashMap<ClipFormat, Vec<u8>>>);

    impl Clipboard for Memory {
        fn get(&self, format: ClipFormat) -> std::io::Result<Option<Vec<u8>>> {
            Ok(self.0.borrow().get(&format).cloned())
        }

        fn set(&self, items: &[(ClipFormat, Vec<u8>)]) -> std::io::Result<()> {
            *self.0.borrow_mut() = items.iter().cloned().collect();
            Ok(())
        }
    }

    const AT: LocalTime = LocalTime {
        year: 2026,
        month: 12,
        day: 24,
        hour: 10,
        minute: 30,
        second: 0,
    };

    /// Pastes into `folder` on a real queue; the outcome and how the job ended.
    fn paste(clipboard: &Memory, folder: &Path) -> (PasteOutcome, Option<JobState>) {
        let queue = Queue::new(|_| false);
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let sink = Arc::new(move |p: JobProgress| {
            let _ = tx.lock().unwrap().send(p.state);
        });
        let pictures = PastedPicturesConfig::default();
        let outcome = paste_into(clipboard, folder, &pictures, AT, &mut |job| {
            queue.start(Box::new(job), sink.clone())
        })
        .unwrap();
        let mut end = None;
        if matches!(outcome, PasteOutcome::Files { .. }) {
            while let Ok(state) = rx.recv_timeout(Duration::from_secs(10)) {
                if matches!(
                    state,
                    JobState::Done | JobState::Failed | JobState::Cancelled
                ) {
                    end = Some(state);
                    break;
                }
            }
        }
        (outcome, end)
    }

    #[test]
    fn copy_then_paste_files_starts_a_copy_job() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        let file = from.path().join("a.txt");
        std::fs::write(&file, "hello").unwrap();
        let clipboard = Memory::default();
        files_shell::copy_files(&clipboard, std::slice::from_ref(&file), false).unwrap();
        let (outcome, end) = paste(&clipboard, to.path());
        assert!(matches!(outcome, PasteOutcome::Files { .. }));
        assert_eq!(end, Some(JobState::Done));
        assert_eq!(
            std::fs::read_to_string(to.path().join("a.txt")).unwrap(),
            "hello"
        );
        assert!(file.exists(), "a copy leaves the original");
        assert!(
            clipboard.get(ClipFormat::Files).unwrap().is_some(),
            "and can paste again"
        );
    }

    #[test]
    fn cut_then_paste_moves() {
        let from = tempfile::tempdir().unwrap();
        let to = tempfile::tempdir().unwrap();
        let file = from.path().join("a.txt");
        std::fs::write(&file, "hello").unwrap();
        let clipboard = Memory::default();
        files_shell::copy_files(&clipboard, std::slice::from_ref(&file), true).unwrap();
        let (_, end) = paste(&clipboard, to.path());
        assert_eq!(end, Some(JobState::Done));
        assert!(to.path().join("a.txt").exists());
        assert!(!file.exists(), "a move takes the original");
        assert!(
            clipboard.get(ClipFormat::Files).unwrap().is_none(),
            "what was cut is pasted once"
        );
    }

    /// A 2 x 2 bitmap as CF_DIB holds it: 24 bits a pixel, rows padded to four bytes.
    fn dib_2x2() -> Vec<u8> {
        let mut dib = Vec::new();
        for field in [40u32, 2, 2] {
            dib.extend_from_slice(&field.to_le_bytes());
        }
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&24u16.to_le_bytes());
        for field in [0u32, 16, 0, 0, 0, 0] {
            dib.extend_from_slice(&field.to_le_bytes());
        }
        dib.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0]);
        dib.extend_from_slice(&[0, 0, 255, 255, 255, 255, 0, 0]);
        dib
    }

    #[test]
    fn pasted_bitmap_becomes_a_png_named_by_date() {
        let to = tempfile::tempdir().unwrap();
        let clipboard = Memory::default();
        clipboard.set(&[(ClipFormat::Dib, dib_2x2())]).unwrap();
        let (outcome, _) = paste(&clipboard, to.path());
        let name = "Pasted 2026-12-24 10-30-00.png";
        match outcome {
            PasteOutcome::Picture { name: made } => assert_eq!(made, name),
            other => panic!("expected a picture, got {other:?}"),
        }
        let png = std::fs::read(to.path().join(name)).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // The same second again takes the next free name.
        let (again, _) = paste(&clipboard, to.path());
        assert!(
            matches!(again, PasteOutcome::Picture { name } if name == "Pasted 2026-12-24 10-30-00 (2).png")
        );
    }

    #[test]
    fn names_other_programs_would_mistake_stay_off_the_clipboard() {
        // Explorer reads C:\d\a. as C:\d\a, so it would paste the file beside it.
        let clipboard = Memory::default();
        let paths = [std::path::PathBuf::from(r"C:\d\a.")];
        let refused = copy_to_clipboard(&clipboard, &paths, false).unwrap_err();
        assert_eq!(refused.code, ErrorCode::Unsupported);
        assert_eq!(
            refused.message,
            format!(
                "“a.” ends with a dot or a space, which Windows doesn't allow. {OTHER_PROGRAMS_GET_ANOTHER}"
            )
        );
        assert!(
            clipboard.get(ClipFormat::Files).unwrap().is_none(),
            "nothing went on the clipboard"
        );
        // A name inside such a folder, cut or copied.
        let inside = [std::path::PathBuf::from(r"C:\d\x.\f.txt")];
        assert!(copy_to_clipboard(&clipboard, &inside, true).is_err());
    }

    #[test]
    fn an_empty_clipboard_pastes_nothing() {
        let to = tempfile::tempdir().unwrap();
        assert!(matches!(
            paste(&Memory::default(), to.path()).0,
            PasteOutcome::Nothing
        ));
    }
}
