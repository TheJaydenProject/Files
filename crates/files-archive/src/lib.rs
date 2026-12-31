#![forbid(unsafe_code)]
//! Archives (DESIGN Part II "Archives", B-18): zip, 7z and the tar family read through
//! Rust decoders, each listed as a folder tree; the format is told by content, not by
//! the name.

mod compress;
mod detect;
mod extract;
mod index;
mod open_zip;
mod safe_path;
mod zone;

#[cfg(test)]
mod fixtures;

pub use compress::{NewArchive, Pack, Planned, ToPack, pack, plan_pack};
pub use detect::{is_archive_name, is_zip};
pub use extract::{Item, Unpack, Unpacking, check_password, unpack};
pub use index::{ArchiveEntry, ArchiveIndex, Format, OffsetAt, When};
pub use open_zip::OpenZip;
pub use safe_path::{UnsafePath, safe_join};
pub use zone::{mark, zone_of};

/// More entries than Files lists (decided in the Slice 6 plan; Part II names the refusal).
pub const MAX_ENTRIES: u64 = 1_000_000;

/// Why an archive can't be listed or read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArchiveError {
    // MAX_ENTRIES, written as people read it.
    #[error("holds more than 1,000,000 entries, more than Files opens")]
    TooManyEntries(u64),
    #[error("needs a password")]
    NeedsPassword,
    #[error("Wrong password")]
    WrongPassword,
    #[error("isn't an archive Files can open")]
    Unsupported,
    #[error("is damaged: {0}")]
    Corrupt(String),
    #[error("isn't in the archive")]
    NotFound,
    #[error("{0}")]
    Io(String),
    /// Extracting: an entry couldn't be written where it goes, said in full.
    #[error("{0}")]
    Unwritable(String),
    /// Reading it was stopped: the pane went elsewhere, or Stop on the job.
    #[error("was stopped")]
    Stopped,
}

impl From<std::io::Error> for ArchiveError {
    fn from(e: std::io::Error) -> Self {
        ArchiveError::Io(e.to_string())
    }
}
