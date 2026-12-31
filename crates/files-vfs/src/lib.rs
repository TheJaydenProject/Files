#![forbid(unsafe_code)]
//! Folder listings: the model each pane shows, built from batches as they arrive.

mod archive_place;
mod books_place;
mod captures_place;
mod columns;
mod groups;
mod listing;
mod local;
mod pane;
mod pc;
mod place;
mod selection;
mod tree;
mod watch;
mod wsl;

pub use archive_place::{
    ArchivePlace, archive_index, archive_index_until, error_of as archive_error,
};
pub use books_place::{BOOK_EXTENSIONS, BooksPlace, is_book_name};
pub use captures_place::CapturesPlace;
pub use columns::{
    BookKeys, COLUMNS, ColumnDef, ColumnKind, ColumnValue, GitBadge, Places, Subject, attr_letters,
    column, dims_of, is_picture, picture_dims, type_name, use_book_keys, use_type_names,
};
pub use files_core::SortField;
pub use groups::{GroupBy, GroupFacts, GroupLabel, Tz, git_group, group_of, unread_group};
pub use listing::{
    Change, CloudBadge, DriveColumns, EntryFacts, EntryId, GroupHeader, Listing, Row, SortSpec,
};
pub use local::{Found, ListingEvent, read_local};
pub use pane::PaneSession;
pub use pc::{drive_label, kind_name, pc_entries, pc_name_key, percent_full};
pub use place::{Place, PlaceCaps, place_for};
pub use selection::Selection;
pub use tree::subfolders;
pub use watch::read_and_watch;
pub use wsl::{distros_under, wsl_distros, wsl_place};
