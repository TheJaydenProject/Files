//! The Books shelf (DESIGN Part II "Books", `books://Books`): the books in the books
//! folder, each found where it is, so it opens, copies and deletes as itself.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use files_core::Address;

use crate::{Found, ListingEvent, Place, PlaceCaps, read_local};

/// The books Files reads (DESIGN FR-13), by extension.
pub const BOOK_EXTENSIONS: &[&str] = &["epub", "mobi", "azw3", "azw", "prc", "fb2", "cbz"];

/// Whether a file of this name is a book the shelf lists.
pub fn is_book_name(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        BOOK_EXTENSIONS
            .iter()
            .any(|book| extension.eq_ignore_ascii_case(book))
    })
}

/// The books folder's books, read once (Refresh, F5, reads it again).
pub struct BooksPlace {
    folder: PathBuf,
}

impl BooksPlace {
    /// The shelf of the books in `folder`, a full path in display form.
    pub fn new(folder: PathBuf) -> BooksPlace {
        BooksPlace { folder }
    }
}

impl Place for BooksPlace {
    fn list(&self, _at: &Address, cancel: &AtomicBool, on_event: &mut dyn FnMut(ListingEvent)) {
        let Some(dir) = Address::Local(self.folder.display().to_string()).verbatim() else {
            return;
        };
        read_local(&dir, cancel, &mut |event| match event {
            ListingEvent::Batch(batch) => on_event(ListingEvent::Found(
                batch
                    .into_iter()
                    .filter(|entry| {
                        !entry.is_dir() && is_book_name(&String::from_utf16_lossy(&entry.name))
                    })
                    .map(|entry| Found {
                        folder: self.folder.clone(),
                        entry,
                        detail: None,
                    })
                    .collect(),
            )),
            other => on_event(other),
        });
    }

    fn caps(&self, _at: &Address) -> PlaceCaps {
        // Books are files: each can be renamed or deleted where it is; the shelf itself
        // makes nothing new.
        PlaceCaps {
            writable: false,
            recycle_bin: true,
            watch: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shelf_lists_the_books_found_where_they_are() {
        let d = tempfile::tempdir().unwrap();
        for name in [
            "novel.epub",
            "Comic.CBZ",
            "tale.fb2",
            "notes.txt",
            "old.mobi",
        ] {
            std::fs::write(d.path().join(name), "x").unwrap();
        }
        std::fs::create_dir(d.path().join("more.epub")).unwrap();
        let place = BooksPlace::new(d.path().to_path_buf());
        let mut found = Vec::new();
        let mut is_done = false;
        place.list(
            &Address::Books,
            &AtomicBool::new(false),
            &mut |event| match event {
                ListingEvent::Found(batch) => found.extend(batch),
                ListingEvent::Done => is_done = true,
                _ => {}
            },
        );
        assert!(is_done);
        let mut names: Vec<String> = found
            .iter()
            .map(|f| String::from_utf16_lossy(&f.entry.name))
            .collect();
        names.sort();
        // Books only: not other files, nor a folder however it's named.
        assert_eq!(names, ["Comic.CBZ", "novel.epub", "old.mobi", "tale.fb2"]);
        assert!(found.iter().all(|f| f.folder == d.path()));
        assert!(!place.caps(&Address::Books).watch);
        assert!(is_book_name("x.AZW3") && !is_book_name("x.pdf") && !is_book_name("epub"));
    }

    #[test]
    fn a_books_folder_that_is_gone_says_so() {
        let d = tempfile::tempdir().unwrap();
        let place = BooksPlace::new(d.path().join("gone"));
        let mut events = Vec::new();
        place.list(&Address::Books, &AtomicBool::new(false), &mut |event| {
            events.push(event);
        });
        // No books, and the reason, as any folder that isn't there says it.
        assert!(matches!(
            events.as_slice(),
            [ListingEvent::Failed(e)] if e.code == files_core::ErrorCode::NotFound
        ));
    }
}
