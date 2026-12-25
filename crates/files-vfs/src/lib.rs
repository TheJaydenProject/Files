#![forbid(unsafe_code)]
//! Folder listings: the model each pane shows, built from batches as they arrive.

mod listing;
mod local;
mod pane;
mod tree;

pub use files_core::SortField;
pub use listing::{EntryId, Listing, Row, SortSpec};
pub use local::{ListingEvent, read_local};
pub use pane::PaneSession;
pub use tree::subfolders;
