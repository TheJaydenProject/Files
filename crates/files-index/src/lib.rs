#![forbid(unsafe_code)]
//! What Files works out about folders and files (DESIGN 6.2): checksums and the store
//! that keeps them, duplicate finding, the checksum groups, folder sizes and the
//! disk-usage treemap's layout.

mod checksum_groups;
mod checksums;
mod dupes;
mod everything;
mod git;
mod search_contents;
mod search_names;
mod sizes;
mod store;
mod treemap;
mod usage;

pub use checksum_groups::{ChecksumEntry, checksum_groups};
pub use checksums::{Algo, AlgoSet, HashError, Hashes, hash_file, hash_file_watching, hash_reader};
pub use dupes::{DupeProgress, DupeSet, find_duplicates};
pub use everything::{
    EverythingAsk, EverythingHit, EverythingStatus, ask_everything, everything_exe,
    everything_status, search_everywhere,
};
pub use git::{
    GitBadge, GitError, RepoMap, RepoStatus, RepoSummary, ahead_behind_text, conflicts_text,
    relative_to, work_tree_of,
};
pub use search_contents::{ContentHit, ContentQuery, check_contents, search_contents};
pub use search_names::{NameQuery, SearchError, Visible, check_query, search_names};
pub use sizes::{Caps, SizeResult, StopReason, walk_size};
pub use store::{HashStore, Known};
pub use treemap::{Rect, squarify};
pub use usage::{UsageNode, UsageTree, size_note, walk_tree};
