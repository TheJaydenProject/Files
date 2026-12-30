//! Where a listing's entries come from (DESIGN 7.7): folders on this PC now; archives,
//! search results and the Recycle Bin in this slice; remote places later. Each place
//! reads on the caller's thread and tells it what it finds as `ListingEvent`s.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use files_core::{Address, ErrorCode, IpcError};

use crate::{ListingEvent, read_and_watch};

/// What a place allows where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaceCaps {
    /// Files can be made, changed and removed there.
    pub writable: bool,
    /// What is deleted there goes to the Recycle Bin.
    pub recycle_bin: bool,
    /// The listing follows changes as they happen.
    pub watch: bool,
}

/// A kind of place a pane can show.
pub trait Place: Send + Sync {
    /// Reads `at`, telling `on_event` its entries, and keeps the listing live while the
    /// place can, until `cancel` is set.
    fn list(&self, at: &Address, cancel: &AtomicBool, on_event: &mut dyn FnMut(ListingEvent));
    fn caps(&self, at: &Address) -> PlaceCaps;
}

/// The place that lists `address`; None for This PC, whose drives the app reads itself,
/// for searches, which the app keeps, for the Recycle Bin, which the app reads through
/// files-shell (not a crate files-vfs may use), for remote places, which the app reads
/// through files-net, and for the Captures and the Books shelf, whose folders are settings
/// the app knows (it makes a `CapturesPlace` or a `BooksPlace`). An archive is read without
/// a password here; the app makes its own
/// `ArchivePlace` with one.
pub fn place_for(address: &Address) -> Option<Arc<dyn Place>> {
    match address {
        Address::Local(_) => Some(Arc::new(LocalPlace)),
        Address::Archive { .. } => Some(Arc::new(crate::ArchivePlace::new(None))),
        Address::Pc
        | Address::Search(_)
        | Address::Bin
        | Address::Captures
        | Address::Ssh { .. }
        | Address::Dav { .. }
        | Address::Books => None,
    }
}

/// Folders on this PC's drives and on shares, read in batches and watched.
struct LocalPlace;

impl Place for LocalPlace {
    fn list(&self, at: &Address, cancel: &AtomicBool, on_event: &mut dyn FnMut(ListingEvent)) {
        match at.verbatim() {
            Some(dir) => read_and_watch(&dir, cancel, on_event),
            None => on_event(ListingEvent::Failed(IpcError::new(
                ErrorCode::Unsupported,
                "That kind of place can't be listed yet.",
            ))),
        }
    }

    fn caps(&self, at: &Address) -> PlaceCaps {
        // Windows deletes from a share at once: shares have no Recycle Bin.
        let is_share = matches!(at, Address::Local(path) if path.starts_with(r"\\"));
        PlaceCaps {
            writable: true,
            recycle_bin: !is_share,
            watch: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::*;

    #[test]
    fn local_place_lists_like_before() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.txt"), "x").unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        let address = Address::Local(d.path().display().to_string());
        let place = place_for(&address).expect("a folder on disk is a place");
        assert_eq!(
            place.caps(&address),
            PlaceCaps {
                writable: true,
                recycle_bin: true,
                watch: true
            }
        );
        let cancel = AtomicBool::new(false);
        let mut names = Vec::new();
        place.list(&address, &cancel, &mut |event| match event {
            ListingEvent::Batch(batch) => names.extend(
                batch
                    .iter()
                    .map(|entry| String::from_utf16_lossy(&entry.name)),
            ),
            // Read once: stop watching.
            ListingEvent::Done => cancel.store(true, Ordering::Relaxed),
            _ => {}
        });
        names.sort();
        assert_eq!(names, ["a.txt", "sub"]);
        assert!(place_for(&Address::Pc).is_none());
    }
}
