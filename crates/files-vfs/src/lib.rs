#![forbid(unsafe_code)]
//! Folder listings: the model each pane shows, built from batches as they arrive.

mod listing;

pub use listing::{EntryId, Listing, Row, SortField, SortSpec};
