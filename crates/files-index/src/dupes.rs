//! Find duplicates (DESIGN B-16): files with the same content anywhere under a folder,
//! whatever their dates: same size, then the same first and last 64 KB, then the same
//! BLAKE3 of the whole file.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom};
use std::ops::ControlFlow;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::sizes::{Kind, kind_of};

/// Files with the same content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DupeSet {
    pub size: u64,
    pub paths: Vec<PathBuf>,
}

/// How far a search has got.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DupeProgress {
    pub files_seen: u64,
    pub files_read: u64,
    pub bytes_read: u64,
    /// Files whose data is only in the cloud: never read, since reading would download
    /// them, so never compared.
    pub cloud_only: u64,
    /// Folders only in the cloud, whose listing would download them: never looked in.
    pub cloud_folders: u64,
}

/// Counts an entry only in the cloud: a file, or a folder never looked in.
fn count_cloud(progress: &mut DupeProgress, kind: Kind) {
    if kind == Kind::CloudFolder {
        progress.cloud_folders += 1;
    } else {
        progress.cloud_only += 1;
    }
}

/// How much of each end of a file the second pass reads.
const ENDS: u64 = 64 * 1024;
/// The whole-file pass reads in pieces this big, looking for a stop between them.
const CHUNK: usize = 1024 * 1024;

/// Every set of two or more files with the same content under `root`, biggest first.
/// Empty files, and links into other folders (junctions, symbolic links), are left out;
/// files only in the cloud are counted in `cloud_only`, never read, since reading would
/// download them. A stop returns the sets found so far.
pub fn find_duplicates(
    root: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(DupeProgress),
) -> Vec<DupeSet> {
    let mut progress = DupeProgress::default();
    let by_size = files_by_size(root, cancel, &mut progress, &mut on_progress);
    on_progress(progress);
    let mut sets = Vec::new();
    'sizes: for (size, paths) in by_size.into_iter().filter(|(_, p)| p.len() > 1) {
        let mut by_ends: HashMap<[u8; 32], Vec<PathBuf>> = HashMap::new();
        for path in paths {
            if cancel.load(Ordering::Relaxed) {
                break 'sizes;
            }
            if let Some(key) = ends_hash(&path, size) {
                progress.files_read += 1;
                progress.bytes_read += size.min(2 * ENDS);
                on_progress(progress);
                by_ends.entry(key).or_default().push(path);
            }
        }
        for same_ends in by_ends.into_values().filter(|p| p.len() > 1) {
            // Both ends cover every byte of a small file: nothing left to compare.
            if size <= 2 * ENDS {
                sets.push(DupeSet {
                    size,
                    paths: same_ends,
                });
                continue;
            }
            let mut by_whole: HashMap<[u8; 32], Vec<PathBuf>> = HashMap::new();
            for path in same_ends {
                if cancel.load(Ordering::Relaxed) {
                    break 'sizes;
                }
                if let Some(key) = whole_hash(&path, cancel) {
                    progress.files_read += 1;
                    progress.bytes_read += size;
                    on_progress(progress);
                    by_whole.entry(key).or_default().push(path);
                }
            }
            sets.extend(
                by_whole
                    .into_values()
                    .filter(|p| p.len() > 1)
                    .map(|paths| DupeSet { size, paths }),
            );
        }
    }
    for set in &mut sets {
        set.paths.sort();
    }
    sets.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.paths.cmp(&b.paths)));
    sets
}

/// Every non-empty file under `root` by its size, from the folders' listings: links into
/// other folders are left out, a cloud placeholder folder (OneDrive's) is walked, and a
/// file or folder only in the cloud is counted, never opened.
fn files_by_size(
    root: &Path,
    cancel: &AtomicBool,
    progress: &mut DupeProgress,
    on_progress: &mut impl FnMut(DupeProgress),
) -> HashMap<u64, Vec<PathBuf>> {
    files_by_size_with(root, cancel, progress, on_progress, &kind_of)
}

/// `files_by_size`, each entry classed by `classify` (`kind_of`, or a test's stand-in for
/// attributes only a cloud provider can set).
fn files_by_size_with(
    root: &Path,
    cancel: &AtomicBool,
    progress: &mut DupeProgress,
    on_progress: &mut impl FnMut(DupeProgress),
    classify: &dyn Fn(&files_win::RawEntry) -> Kind,
) -> HashMap<u64, Vec<PathBuf>> {
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut listed = Vec::new();
        let read = files_win::read_dir_batches(&folder, &mut |batch| {
            listed.extend_from_slice(batch);
            ControlFlow::Continue(())
        });
        // A folder that can't be read is passed over, as Explorer's search does.
        if read.is_err() {
            continue;
        }
        for entry in listed {
            let path = folder.join(OsString::from_wide(&entry.name));
            match classify(&entry) {
                Kind::Link => continue,
                Kind::Folder => {
                    folders.push(path);
                    continue;
                }
                kind @ (Kind::CloudFolder | Kind::CloudFile) => {
                    count_cloud(progress, kind);
                    continue;
                }
                Kind::File => {}
            }
            progress.files_seen += 1;
            if entry.size > 0 {
                by_size.entry(entry.size).or_default().push(path);
            }
            if progress.files_seen.is_multiple_of(1000) {
                on_progress(*progress);
            }
        }
    }
    by_size
}

/// BLAKE3 of a file's first and last 64 KB (all of it when that's less).
fn ends_hash(path: &Path, size: u64) -> Option<[u8; 32]> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let first = usize::try_from(size.min(ENDS)).ok()?;
    let mut buf = vec![0u8; first];
    file.read_exact(&mut buf).ok()?;
    hasher.update(&buf);
    if size > ENDS {
        let last = usize::try_from(ENDS).ok()?;
        buf.resize(last, 0);
        file.seek(SeekFrom::Start(size - ENDS)).ok()?;
        file.read_exact(&mut buf).ok()?;
        hasher.update(&buf);
    }
    Some(*hasher.finalize().as_bytes())
}

/// BLAKE3 of a whole file; None when it can't be read or the search was stopped.
fn whole_hash(path: &Path, cancel: &AtomicBool) -> Option<[u8; 32]> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; CHUNK];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                hasher.update(&buf[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(*hasher.finalize().as_bytes())
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::time::{Duration, SystemTime};

    use super::*;

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn duplicates_with_different_mtimes_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("sub")).unwrap();
        // Big enough that the middle decides it: same size, same first and last 64 KB.
        let mut content = vec![7u8; 300 * 1024];
        write(&root.join("a.bin"), &content);
        write(&root.join("sub").join("b.bin"), &content);
        content[150 * 1024] = 8;
        write(&root.join("c.bin"), &content);
        write(&root.join("d.bin"), b"different size");
        write(&root.join("empty1"), b"");
        write(&root.join("empty2"), b"");
        let older = SystemTime::now() - Duration::from_secs(86_400 * 30);
        File::options()
            .write(true)
            .open(root.join("sub").join("b.bin"))
            .unwrap()
            .set_modified(older)
            .unwrap();
        let mut last = DupeProgress::default();
        let sets = find_duplicates(root, &AtomicBool::new(false), |p| last = p);
        assert_eq!(sets.len(), 1, "{sets:?}");
        let mut names: Vec<String> = sets[0]
            .paths
            .iter()
            .map(|p| p.strip_prefix(root).unwrap().display().to_string())
            .collect();
        names.sort();
        assert_eq!(names, ["a.bin", r"sub\b.bin"]);
        assert_eq!(sets[0].size, 300 * 1024);
        assert_eq!(last.files_seen, 6);
    }

    #[test]
    fn files_only_in_the_cloud_are_never_read_and_are_counted() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.bin", "b.bin", "c.bin"] {
            write(&dir.path().join(name), b"same content");
        }
        // OFFLINE: data not on this PC; reading it would download it.
        files_win::set_attributes(&dir.path().join("c.bin"), 0x1000).unwrap();
        let mut last = DupeProgress::default();
        let sets = find_duplicates(dir.path(), &AtomicBool::new(false), |p| last = p);
        assert_eq!(sets.len(), 1, "{sets:?}");
        let names: Vec<_> = sets[0]
            .paths
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.bin", "b.bin"]);
        assert_eq!(last.cloud_only, 1);
    }

    #[test]
    fn folders_only_in_the_cloud_are_counted_apart_from_files() {
        // Review A-M7. A test can't make a folder only in the cloud (that attribute is the
        // cloud provider's to set), so the count is checked by kind.
        let mut progress = DupeProgress::default();
        count_cloud(&mut progress, Kind::CloudFolder);
        count_cloud(&mut progress, Kind::CloudFile);
        count_cloud(&mut progress, Kind::CloudFile);
        assert_eq!((progress.cloud_only, progress.cloud_folders), (2, 1));
    }

    #[test]
    fn the_walk_counts_a_cloud_folder_as_a_folder_and_never_looks_in_it() {
        // Review W12: the test above checks count_cloud, not the walk. Here the walk runs
        // over real folders, with "cloudy" and "away.bin" classed as only in the cloud
        // (an attribute a test can't set).
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("here.bin"), b"here");
        write(&dir.path().join("away.bin"), b"away");
        std::fs::create_dir(dir.path().join("cloudy")).unwrap();
        write(&dir.path().join("cloudy").join("inside.bin"), b"inside");
        let classify = |entry: &files_win::RawEntry| {
            let name = String::from_utf16_lossy(&entry.name);
            match name.as_str() {
                "cloudy" => Kind::CloudFolder,
                "away.bin" => Kind::CloudFile,
                _ => kind_of(entry),
            }
        };
        let mut progress = DupeProgress::default();
        let by_size = files_by_size_with(
            dir.path(),
            &AtomicBool::new(false),
            &mut progress,
            &mut |_| {},
            &classify,
        );
        assert_eq!((progress.cloud_only, progress.cloud_folders), (1, 1));
        assert_eq!(progress.files_seen, 1, "only here.bin is read");
        assert_eq!(by_size.values().flatten().count(), 1);
    }

    #[test]
    fn small_twins_need_no_second_read() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("x.txt"), b"same words");
        write(&dir.path().join("y.txt"), b"same words");
        write(&dir.path().join("z.txt"), b"sane words");
        let sets = find_duplicates(dir.path(), &AtomicBool::new(false), |_| {});
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].paths.len(), 2);
    }
}
