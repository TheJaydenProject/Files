//! Partial files that copies left when Files stopped before they ended (DESIGN 9.2): the
//! next start looks for them where those copies were going, and lists them.

use std::fs;
use std::path::PathBuf;

use crate::copy::PARTIAL;

/// The walk caps (DESIGN Part II `shell.props`): 16 levels, 100,000 entries.
const MAX_DEPTH: usize = 16;
const MAX_ENTRIES: usize = 100_000;

/// The `.files-partial` files in `dirs` and below, with their sizes, sorted; links are
/// never followed, and the walk caps hold.
pub fn partials_in(dirs: &[PathBuf]) -> Vec<(PathBuf, u64)> {
    let mut found = Vec::new();
    let mut seen = 0usize;
    let mut folders: Vec<(PathBuf, usize)> = dirs.iter().map(|d| (d.clone(), 0)).collect();
    while let Some((folder, depth)) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > MAX_ENTRIES {
                found.sort();
                return found;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() && !meta.file_type().is_symlink() {
                if depth < MAX_DEPTH {
                    folders.push((path, depth + 1));
                }
            } else if meta.is_file() && path.to_string_lossy().ends_with(PARTIAL) {
                found.push((path, meta.len()));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_files_are_found_however_deep() {
        let place = tempfile::tempdir().unwrap();
        let top = place.path().join("a.txt.files-partial");
        let deep = place.path().join("x").join("y").join("b.bin.files-partial");
        fs::create_dir_all(deep.parent().unwrap()).unwrap();
        fs::write(&top, "aa").unwrap();
        fs::write(&deep, "bbb").unwrap();
        fs::write(place.path().join("c.txt"), "c").unwrap();

        let found = partials_in(&[place.path().to_path_buf()]);
        assert_eq!(found, vec![(top, 2), (deep, 3)]);
    }
}
