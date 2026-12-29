//! Reading a local folder as a stream of batches.

use std::ops::ControlFlow;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use files_core::IpcError;
use files_win::RawEntry;

use crate::listing::Change;

pub enum ListingEvent {
    Batch(Vec<RawEntry>),
    /// Entries from many folders, each with its own (search results).
    Found(Vec<Found>),
    Done,
    Failed(IpcError),
    /// After the read: what changed since, gathered over 50 ms.
    Changes(Vec<Change>),
    /// After the watch lost track, or on a poll: the whole folder, read again.
    Replace(Vec<RawEntry>),
    /// Something to tell the person (DESIGN 13 alerts), such as a switch to polling.
    Note(String),
}

/// An entry found somewhere under a search's folder: the folder it is in, in display
/// form (`C:\Users\u\Documents`), and the entry as its folder lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub folder: std::path::PathBuf,
    pub entry: RawEntry,
    /// What a content search matched in it ("12: the line"), for the Match column; for an
    /// item in the Recycle Bin, its own `$R…` file there, for Restore; None for a name
    /// search.
    pub detail: Option<String>,
}

/// Sends each batch as Windows returns it, then `Done`, or `Failed` with the reason.
/// `dir` is a verbatim (`\\?\`) path. Once `cancel` is set, nothing more is sent, not
/// even `Done`: a newer read for the same pane has taken over.
pub fn read_local(dir: &Path, cancel: &AtomicBool, on_event: &mut dyn FnMut(ListingEvent)) {
    let is_cancelled = || cancel.load(Ordering::Relaxed);
    if is_cancelled() {
        return;
    }
    let result = files_win::read_dir_batches(dir, &mut |batch| {
        if is_cancelled() {
            return ControlFlow::Break(());
        }
        on_event(ListingEvent::Batch(batch.to_vec()));
        ControlFlow::Continue(())
    });
    if is_cancelled() {
        return;
    }
    on_event(match result {
        Ok(()) => ListingEvent::Done,
        Err(e) => ListingEvent::Failed(IpcError::from(e)),
    });
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use files_core::ErrorCode;

    use super::*;

    fn verbatim(p: &Path) -> PathBuf {
        PathBuf::from(format!(r"\\?\{}", p.display()))
    }

    #[test]
    fn reads_a_folder_then_reports_done() {
        let d = tempfile::tempdir().unwrap();
        for n in ["a", "b", "c"] {
            std::fs::write(d.path().join(n), "").unwrap();
        }
        let mut got = Vec::new();
        read_local(&verbatim(d.path()), &AtomicBool::new(false), &mut |e| {
            got.push(e)
        });
        let entries: usize = got
            .iter()
            .map(|e| match e {
                ListingEvent::Batch(b) => b.len(),
                _ => 0,
            })
            .sum();
        assert_eq!(entries, 3);
        assert!(matches!(got.last(), Some(ListingEvent::Done)));
    }

    #[test]
    fn missing_folder_fails_with_not_found() {
        let mut got = Vec::new();
        read_local(
            Path::new(r"\\?\C:\does-not-exist-files-test"),
            &AtomicBool::new(false),
            &mut |e| got.push(e),
        );
        assert!(
            matches!(got.as_slice(), [ListingEvent::Failed(e)] if e.code == ErrorCode::NotFound)
        );
    }

    #[test]
    fn cancel_stops_without_done() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a"), "").unwrap();
        let mut got = Vec::new();
        read_local(&verbatim(d.path()), &AtomicBool::new(true), &mut |e| {
            got.push(e)
        });
        assert!(got.is_empty());
    }
}
