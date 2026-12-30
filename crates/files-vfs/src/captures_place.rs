//! The Captures place (DESIGN 7.7 `captures://Captures`, FR-16): every capture in the
//! captures folder and its monthly `YYYY-MM` folders, newest first, each row in the
//! folder it is really in, as a search's results are.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use files_core::Address;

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

/// What `dir` holds; nothing when it can't be read (not made yet, or gone).
fn entries_of(dir: &Path) -> Vec<files_win::RawEntry> {
    let Some(verbatim) = Address::Local(dir.display().to_string()).verbatim() else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    let _ = files_win::read_dir_batches(&verbatim, &mut |batch| {
        entries.extend_from_slice(batch);
        ControlFlow::Continue(())
    });
    entries
}

impl crate::Place for CapturesPlace {
    fn list(&self, _at: &Address, cancel: &AtomicBool, on_event: &mut dyn FnMut(ListingEvent)) {
        let at_root = entries_of(&self.folder);
        let months: Vec<PathBuf> = at_root
            .iter()
            .filter(|e| e.is_dir() && is_month(&String::from_utf16_lossy(&e.name)))
            .map(|e| self.folder.join(String::from_utf16_lossy(&e.name)))
            .collect();
        let mut found = Vec::new();
        let mut take = |folder: &Path, entries: Vec<files_win::RawEntry>| {
            for entry in entries {
                let name = String::from_utf16_lossy(&entry.name);
                if entry.is_dir()
                    || entry.attributes & NOT_CAPTURES != 0
                    || name.ends_with(".files-partial")
                {
                    continue;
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
            take(month, entries_of(month));
        }
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        found.sort_by_key(|f| std::cmp::Reverse(f.entry.modified));
        on_event(ListingEvent::Found(found));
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
        // Not captures: an unfinished recording, a folder of the person's own, and its files.
        file(
            &root
                .join("2026-12")
                .join("2026-12-30 10-06-00.mp4.files-partial"),
            1,
        );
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
}
