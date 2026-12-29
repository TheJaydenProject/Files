//! Folder sizes (DESIGN FR-8): a walk with honest caps. Folders deeper than `depth` aren't
//! read, the walk stops after `entries`, and junctions and symbolic links are followed
//! once each, by (volume, file id), so a loop never hangs or counts twice.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::ops::ControlFlow;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use files_win::RawEntry;

/// FILE_ATTRIBUTE_REPARSE_POINT: a junction or symbolic link.
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

use serde::Serialize;

/// Where a walk stops (DESIGN: 16 levels, 100,000 entries; `[sizes]` may change them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    pub depth: u32,
    pub entries: u64,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            depth: 16,
            entries: 100_000,
        }
    }
}

/// Why a walk didn't count everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum StopReason {
    /// Some folders were deeper than the depth cap; the rest was counted.
    TooDeep,
    /// The entry cap was reached; what was counted stands.
    TooMany,
    /// Stopped by hand.
    Stopped,
}

/// What a walk counted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SizeResult {
    #[specta(type = u32)]
    pub bytes: u64,
    #[specta(type = u32)]
    pub files: u64,
    #[specta(type = u32)]
    pub folders: u64,
    pub stopped: Option<StopReason>,
    /// Folders that couldn't be read, and the first one's reason.
    pub unreadable: u32,
    pub first_error: Option<String>,
}

/// The size of everything under `root`, within `caps`.
pub fn walk_size(root: &Path, caps: Caps, cancel: &AtomicBool) -> SizeResult {
    walk(root, caps, cancel, &mut Sums)
}

/// What a walk knows of an entry it tells a visitor of.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Seen {
    pub bytes: u64,
    pub modified_ms: i64,
}

/// What a walk tells as it reads: each file and folder, under its folder's id (the
/// root's is 0). The disk-usage view builds its tree from it; a size count needs none.
pub(crate) trait Visitor {
    fn file(&mut self, folder: usize, name: &OsStr, seen: Seen);
    /// A folder in `folder`; the id its own entries come under.
    fn folder(&mut self, folder: usize, name: &OsStr, seen: Seen) -> usize;
}

/// The walk's own sums are all a size count wants.
struct Sums;

impl Visitor for Sums {
    fn file(&mut self, _: usize, _: &OsStr, _: Seen) {}
    fn folder(&mut self, _: usize, _: &OsStr, _: Seen) -> usize {
        0
    }
}

/// 1601 to 1970 in 100-nanosecond steps, as FILETIMEs count.
const UNIX_EPOCH_FILETIME: i64 = 116_444_736_000_000_000;

fn unix_ms(filetime: i64) -> i64 {
    (filetime - UNIX_EPOCH_FILETIME) / 10_000
}

/// Walks `root` within `caps`, telling `visitor` of each entry. Every folder is known
/// by (volume, file id), from the folder's own listing, so a junction or a link that
/// leads back to any folder already walked, a real one included, is followed no
/// further.
pub(crate) fn walk(
    root: &Path,
    caps: Caps,
    cancel: &AtomicBool,
    visitor: &mut impl Visitor,
) -> SizeResult {
    let mut result = SizeResult::default();
    let mut seen: HashSet<(u64, u128)> = HashSet::new();
    let volume = match files_win::file_identity(root) {
        Ok(identity) => {
            seen.insert(identity);
            identity.0
        }
        Err(e) => {
            result.unreadable = 1;
            result.first_error = Some(format!("{}: {e}", root.display()));
            return result;
        }
    };
    let mut entries = 0u64;
    // (folder, its depth, the visitor's id for it, its volume): the root's own entries
    // are at depth 1.
    let mut folders: Vec<(PathBuf, u32, usize, u64)> = vec![(root.to_path_buf(), 0, 0, volume)];
    while let Some((folder, depth, id, volume)) = folders.pop() {
        if cancel.load(Ordering::Relaxed) {
            result.stopped = Some(StopReason::Stopped);
            return result;
        }
        let mut listed: Vec<RawEntry> = Vec::new();
        let read = files_win::read_dir_batches(&folder, &mut |batch| {
            listed.extend_from_slice(batch);
            ControlFlow::Continue(())
        });
        if let Err(e) = read {
            result.unreadable += 1;
            result
                .first_error
                .get_or_insert_with(|| format!("{}: {e}", folder.display()));
            continue;
        }
        for entry in listed {
            if entries >= caps.entries {
                result.stopped = Some(StopReason::TooMany);
                return result;
            }
            entries += 1;
            let name = OsString::from_wide(&entry.name);
            let path = folder.join(&name);
            let is_link = entry.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
            // A junction or symbolic link: what it leads to, known by its own id.
            let (is_dir, bytes, modified_ms, identity) = if is_link {
                let Ok(meta) = std::fs::metadata(&path) else {
                    continue;
                };
                let modified_ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
                let identity = if meta.is_dir() {
                    match files_win::file_identity(&path) {
                        Ok(identity) => Some(identity),
                        Err(_) => continue,
                    }
                } else {
                    None
                };
                (meta.is_dir(), meta.len(), modified_ms, identity)
            } else {
                let is_dir = entry.is_dir();
                let identity = (is_dir && entry.file_id != 0).then_some((volume, entry.file_id));
                (is_dir, entry.size, unix_ms(entry.modified), identity)
            };
            let what = Seen { bytes, modified_ms };
            if !is_dir {
                result.files += 1;
                result.bytes += bytes;
                visitor.file(id, &name, what);
                continue;
            }
            if let Some(identity) = identity
                && !seen.insert(identity)
            {
                continue;
            }
            result.folders += 1;
            let child = visitor.folder(id, &name, what);
            if depth + 1 > caps.depth {
                // Its name is counted, not what it holds.
                result.stopped.get_or_insert(StopReason::TooDeep);
                continue;
            }
            let next_volume = identity.map_or(volume, |(v, _)| v);
            folders.push((path, depth + 1, child, next_volume));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: PathBuf, bytes: usize) {
        std::fs::write(path, vec![b'x'; bytes]).unwrap();
    }

    #[test]
    fn stops_at_16_levels_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let mut deep = dir.path().to_path_buf();
        for level in 1..=18 {
            deep.push(format!("d{level}"));
            std::fs::create_dir(&deep).unwrap();
            write(deep.join("f.txt"), 10);
        }
        let counted = walk_size(dir.path(), Caps::default(), &AtomicBool::new(false));
        // Levels 1 to 16 are read; d17's file and all of d18 aren't.
        assert_eq!(counted.files, 16);
        assert_eq!(counted.bytes, 160);
        assert_eq!(counted.stopped, Some(StopReason::TooDeep));
    }

    #[test]
    fn stops_at_100000_entries() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..30 {
            write(dir.path().join(format!("{n}.txt")), 1);
        }
        let caps = Caps {
            depth: 16,
            entries: 20,
        };
        let counted = walk_size(dir.path(), caps, &AtomicBool::new(false));
        assert_eq!(counted.files, 20);
        assert_eq!(counted.stopped, Some(StopReason::TooMany));
        // The default cap is Part II's.
        assert_eq!(Caps::default().entries, 100_000);
    }

    #[test]
    fn junction_loop_is_counted_once() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("inner");
        std::fs::create_dir(&inner).unwrap();
        write(inner.join("a.bin"), 100);
        // A junction inside `inner` leading back up to the root: a loop.
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(inner.join("back"))
            .arg(dir.path())
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        let counted = walk_size(dir.path(), Caps::default(), &AtomicBool::new(false));
        assert_eq!(counted.bytes, 100);
        assert_eq!(counted.files, 1);
        assert_eq!(counted.stopped, None, "a loop isn't a cap");
    }

    #[test]
    fn a_junction_up_to_the_walks_parent_counts_each_folder_once() {
        // parent/{x.bin, loop/{inside.bin, back -> parent}}, walked from loop: back leads
        // to parent, which holds loop again, a real folder already counted.
        let dir = tempfile::tempdir().unwrap();
        write(dir.path().join("x.bin"), 10);
        let walked = dir.path().join("loop");
        std::fs::create_dir(&walked).unwrap();
        write(walked.join("inside.bin"), 100);
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(walked.join("back"))
            .arg(dir.path())
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        let counted = walk_size(&walked, Caps::default(), &AtomicBool::new(false));
        assert_eq!(counted.bytes, 110, "inside.bin once, and x.bin");
        assert_eq!(counted.files, 2);
    }

    #[test]
    fn a_stopped_walk_says_so() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path().join("a.txt"), 1);
        let cancel = AtomicBool::new(true);
        assert_eq!(
            walk_size(dir.path(), Caps::default(), &cancel).stopped,
            Some(StopReason::Stopped)
        );
        cancel.store(false, Ordering::Relaxed);
        assert_eq!(walk_size(dir.path(), Caps::default(), &cancel).files, 1);
    }
}
