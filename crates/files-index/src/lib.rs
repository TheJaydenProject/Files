#![forbid(unsafe_code)]
//! What Files works out about folders and files (DESIGN 6.2): checksums and the store
//! that keeps them, duplicate finding, and the checksum groups.

mod checksum_groups;
mod checksums;
mod dupes;
mod store;

pub use checksum_groups::{ChecksumEntry, checksum_groups};
pub use checksums::{Algo, AlgoSet, HashError, Hashes, hash_file, hash_file_watching, hash_reader};
pub use dupes::{DupeProgress, DupeSet, find_duplicates};
pub use store::{HashStore, Known};
