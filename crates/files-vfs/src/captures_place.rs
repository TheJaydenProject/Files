//! The Captures place (DESIGN 7.7 `captures://Captures`, FR-16): every capture in the
//! captures folder and its monthly `YYYY-MM` folders, newest first, each row in the
//! folder it is really in, as a search's results are.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use files_core::{Address, IpcError};

use crate::{Found, ListingEvent, PlaceCaps};

/// The captures folder (`captures.folder`, or Captures in Pictures), as a place.
pub struct CapturesPlace {
    folder: PathBuf,
}

impl CapturesPlace {
    pub fn new(folder: PathBuf) -> CapturesPlace {
        CapturesPlace { folder }
    }
}

/// Hidden and system files (a folder's desktop.ini) are no captures.
const NOT_CAPTURES: u32 = 0x2 | 0x4;

/// A month's folder, as captures are filed: `2026-12`.
fn is_month(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 7
        && bytes[4] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || b.is_ascii_digit())
}

/// What `dir` holds.
fn entries_of(dir: &Path) -> std::io::Result<Vec<files_win::RawEntry>> {
    let verbatim = Address::Local(dir.display().to_string())
        .verbatim()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let mut entries = Vec::new();
    files_win::read_dir_batches(&verbatim, &mut |batch| {
        entries.extend_from_slice(batch);
        ControlFlow::Continue(())
    })?;
    Ok(entries)
}

/// Whether `folder` simply isn't made yet (the first capture makes it): it isn't there,
/// though its drive or share is.
fn is_not_made_yet(folder: &Path) -> bool {
    let missing =
        std::fs::symlink_metadata(folder).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    missing && folder.ancestors().last().is_some_and(Path::exists)
}

/// Whether the unfinished file at `path` is being written now: some program holds it
/// open, so it can't be opened alone.
fn is_being_written(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .is_err()
}

/// Windows' words for `e`, without the code std adds.
fn windows_words(e: &std::io::Error) -> String {
    let text = e.to_string();
    text.split(" (os error")
        .next()
        .unwrap_or(&text)
        .trim()
        .to_owned()
}

/// The note for `count` unfinished recordings shown.
fn unfinished_note(count: usize) -> String {
    if count == 1 {
        "1 unfinished recording is in the captures folder: Files stopped before it was \
         finished. It is listed with “.files-partial” at the end of its name, and may not \
         play."
            .to_owned()
    } else {
        format!(
            "{count} unfinished recordings are in the captures folder: Files stopped before \
             they were finished. They are listed with “.files-partial” at the end of their \
             names, and may not play."
        )
    }
}

impl crate::Place for CapturesPlace {
    fn list(&self, _at: &Address, cancel: &AtomicBool, on_event: &mut dyn FnMut(ListingEvent)) {
        let at_root = match entries_of(&self.folder) {
            Ok(entries) => entries,
            // No captures folder yet: an empty place, not an error.
            Err(_) if is_not_made_yet(&self.folder) => Vec::new(),
            // An offline share, or a folder without access: why, not an empty list that
            // reads as "no captures" (B-11).
            Err(e) => {
                let words = format!(
                    "The captures folder couldn't be read: {}",
                    windows_words(&e)
                );
                let mut failed = IpcError::from(e);
                failed.message = words;
                on_event(ListingEvent::Failed(failed));
                return;
            }
        };
        let months: Vec<PathBuf> = at_root
            .iter()
            .filter(|e| e.is_dir() && is_month(&String::from_utf16_lossy(&e.name)))
            .map(|e| self.folder.join(String::from_utf16_lossy(&e.name)))
            .collect();
        let mut found = Vec::new();
        let mut unfinished = 0;
        let mut take = |folder: &Path, entries: Vec<files_win::RawEntry>| {
            for entry in entries {
                let name = String::from_utf16_lossy(&entry.name);
                if entry.is_dir() || entry.attributes & NOT_CAPTURES != 0 {
                    continue;
                }
                // One being written now isn't a capture yet; one no program holds was left
                // when Files stopped mid-recording, and is offered back (A-M11).
                if name.ends_with(".files-partial") {
                    if is_being_written(&folder.join(&name)) {
                        continue;
                    }
                    unfinished += 1;
                }
                found.push(Found {
                    folder: folder.to_path_buf(),
                    entry,
                    detail: None,
                });
            }
        };
        take(&self.folder, at_root);
        for month in &months {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            take(month, entries_of(month).unwrap_or_default());
        }
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        found.sort_by_key(|f| std::cmp::Reverse(f.entry.modified));
        on_event(ListingEvent::Found(found));
        if unfinished > 0 {
            on_event(ListingEvent::Note(unfinished_note(unfinished)));
        }
        on_event(ListingEvent::Done);
    }

    fn caps(&self, _at: &Address) -> PlaceCaps {
        // Each row is a real file in its folder: changed and deleted as there.
        PlaceCaps {
            writable: true,
            recycle_bin: true,
            watch: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::Place;

    /// A file at `path` last changed `minutes_ago`.
    fn file(path: &std::path::Path, minutes_ago: u64) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
        let then = SystemTime::now() - Duration::from_secs(minutes_ago * 60);
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(then)
            .unwrap();
    }

    fn listed(place: &CapturesPlace) -> Vec<(String, String)> {
        let cancel = AtomicBool::new(false);
        let mut rows = Vec::new();
        let mut done = false;
        place.list(&Address::Captures, &cancel, &mut |event| match event {
            ListingEvent::Found(batch) => rows.extend(batch.into_iter().map(|found| {
                let folder = found
                    .folder
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                (folder, String::from_utf16_lossy(&found.entry.name))
            })),
            ListingEvent::Done => done = true,
            _ => panic!("only results, then the end"),
        });
        assert!(done, "the listing ends");
        rows
    }

    #[test]
    fn captures_place_lists_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Captures");
        file(
            &root.join("2026-11").join("2026-11-30 09-00-00.png"),
            60 * 24 * 30,
        );
        file(&root.join("2026-12").join("2026-12-30 10-00-00.png"), 10);
        file(&root.join("2026-12").join("2026-12-30 10-05-00.mp4"), 5);
        file(&root.join("loose.gif"), 60);
        // Not captures: a recording being written now (its file held open), a folder of
        // the person's own, and its files.
        let recording = root
            .join("2026-12")
            .join("2026-12-30 10-06-00.mp4.files-partial");
        file(&recording, 1);
        let _being_written = std::fs::File::options()
            .write(true)
            .open(&recording)
            .unwrap();
        file(&root.join("Holiday").join("filed.png"), 2);
        let place = CapturesPlace::new(root.clone());
        assert_eq!(
            listed(&place),
            [
                ("2026-12".to_owned(), "2026-12-30 10-05-00.mp4".to_owned()),
                ("2026-12".to_owned(), "2026-12-30 10-00-00.png".to_owned()),
                ("Captures".to_owned(), "loose.gif".to_owned()),
                ("2026-11".to_owned(), "2026-11-30 09-00-00.png".to_owned()),
            ]
        );
        assert_eq!(
            place.caps(&Address::Captures),
            PlaceCaps {
                writable: true,
                recycle_bin: true,
                watch: false
            }
        );
        // No captures folder yet: an empty place, not an error.
        let none = CapturesPlace::new(dir.path().join("not yet"));
        assert!(listed(&none).is_empty());
    }

    /// Everything listing `place` says: its rows' names, its notes, and why it failed.
    fn listing(place: &CapturesPlace) -> (Vec<String>, Vec<String>, Option<String>) {
        let cancel = AtomicBool::new(false);
        let (mut rows, mut notes, mut failed) = (Vec::new(), Vec::new(), None);
        place.list(&Address::Captures, &cancel, &mut |event| match event {
            ListingEvent::Found(batch) => rows.extend(
                batch
                    .into_iter()
                    .map(|found| String::from_utf16_lossy(&found.entry.name)),
            ),
            ListingEvent::Note(note) => notes.push(note),
            ListingEvent::Failed(e) => failed = Some(e.message),
            ListingEvent::Done => {}
            _ => panic!("only results, notes, a failure or the end"),
        });
        (rows, notes, failed)
    }

    #[test]
    fn an_unfinished_recording_left_by_a_crash_is_shown_with_a_note() {
        // A .files-partial that no program holds was left when Files stopped mid-recording
        // (a crash, a forced restart): it is offered back, not hidden (A-M11, B-11).
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Captures");
        file(
            &root
                .join("2026-12")
                .join("2026-12-30 10-00-00.mp4.files-partial"),
            30,
        );
        file(&root.join("2026-12").join("2026-12-30 09-00-00.png"), 60);
        let (rows, notes, failed) = listing(&CapturesPlace::new(root));
        assert_eq!(
            rows,
            [
                "2026-12-30 10-00-00.mp4.files-partial",
                "2026-12-30 09-00-00.png"
            ]
        );
        assert_eq!(
            notes,
            [
                "1 unfinished recording is in the captures folder: Files stopped before it was finished. It is listed with “.files-partial” at the end of its name, and may not play."
            ]
        );
        assert_eq!(failed, None);
    }

    #[test]
    fn a_captures_folder_that_cant_be_read_says_why() {
        // An offline share or a folder without access shows its reason, not an empty
        // list that reads as "no captures" (B-11). A file where the folder should be is
        // one Windows can't list either.
        let dir = tempfile::tempdir().unwrap();
        let not_a_folder = dir.path().join("Captures");
        std::fs::write(&not_a_folder, b"x").unwrap();
        let (rows, _, failed) = listing(&CapturesPlace::new(not_a_folder));
        assert!(rows.is_empty());
        let failed = failed.expect("the listing fails, with why");
        assert!(
            failed.starts_with("The captures folder couldn't be read:"),
            "{failed}"
        );
    }
}
