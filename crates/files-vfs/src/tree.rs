//! What the folder tree shows under a folder (DESIGN Part II, "Panes, tabs, views").

use std::io;
use std::ops::ControlFlow;
use std::path::Path;

use files_win::{read_dir_batches, sort_key};

/// The subfolders of `dir` (a verbatim `\\?\` path), in Explorer's order. Read in full
/// each time: the tree asks again whenever a folder is expanded.
pub fn subfolders(dir: &Path) -> io::Result<Vec<String>> {
    let mut found: Vec<(Vec<u8>, String)> = Vec::new();
    read_dir_batches(dir, &mut |batch| {
        for entry in batch.iter().filter(|e| e.is_dir()) {
            found.push((sort_key(&entry.name), String::from_utf16_lossy(&entry.name)));
        }
        ControlFlow::Continue(())
    })?;
    found.sort();
    Ok(found.into_iter().map(|(_, name)| name).collect())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn subfolders_are_only_folders_in_explorer_order() {
        let d = tempfile::tempdir().unwrap();
        for name in ["b", "a10", "a2"] {
            std::fs::create_dir(d.path().join(name)).unwrap();
        }
        std::fs::write(d.path().join("file.txt"), "x").unwrap();
        let verbatim = PathBuf::from(format!(r"\\?\{}", d.path().display()));
        assert_eq!(subfolders(&verbatim).unwrap(), ["a2", "a10", "b"]);
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        assert!(subfolders(Path::new(r"\\?\C:\does-not-exist-files-tree")).is_err());
    }
}
