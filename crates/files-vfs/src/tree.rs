//! What the folder tree shows under a folder (DESIGN Part II, "Panes, tabs, views").

use std::io;
use std::ops::ControlFlow;
use std::path::Path;

use files_win::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, read_dir_batches, sort_key};

/// The subfolders of `dir` (a verbatim `\\?\` path), in Explorer's order, leaving out
/// hidden folders (the attribute, or a name starting with a dot) and system folders as
/// `[folders] hidden` and `system` say. Read in full each time: the tree asks again
/// whenever a folder is expanded.
pub fn subfolders(dir: &Path, show_hidden: bool, show_system: bool) -> io::Result<Vec<String>> {
    let mut found: Vec<(Vec<u8>, String)> = Vec::new();
    read_dir_batches(dir, &mut |batch| {
        for entry in batch.iter().filter(|e| e.is_dir()) {
            let is_hidden = entry.attributes & FILE_ATTRIBUTE_HIDDEN != 0
                || entry.name.first() == Some(&u16::from(b'.'));
            let is_system = entry.attributes & FILE_ATTRIBUTE_SYSTEM != 0;
            if (is_hidden && !show_hidden) || (is_system && !show_system) {
                continue;
            }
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

    fn verbatim(p: &Path) -> PathBuf {
        PathBuf::from(format!(r"\\?\{}", p.display()))
    }

    #[test]
    fn subfolders_are_only_folders_in_explorer_order() {
        let d = tempfile::tempdir().unwrap();
        for name in ["b", "a10", "a2"] {
            std::fs::create_dir(d.path().join(name)).unwrap();
        }
        std::fs::write(d.path().join("file.txt"), "x").unwrap();
        assert_eq!(
            subfolders(&verbatim(d.path()), true, true).unwrap(),
            ["a2", "a10", "b"]
        );
    }

    #[test]
    fn hidden_and_system_folders_show_only_when_asked() {
        let d = tempfile::tempdir().unwrap();
        for name in ["plain", ".git", "secret", "sys"] {
            std::fs::create_dir(d.path().join(name)).unwrap();
        }
        let attrib = |flag: &str, name: &str| {
            let done = std::process::Command::new("attrib")
                .args([flag, &d.path().join(name).display().to_string()])
                .status()
                .unwrap();
            assert!(done.success());
        };
        attrib("+h", "secret");
        attrib("+s", "sys");
        let dir = verbatim(d.path());
        assert_eq!(subfolders(&dir, false, false).unwrap(), ["plain"]);
        assert_eq!(
            subfolders(&dir, true, false).unwrap(),
            [".git", "plain", "secret"]
        );
        assert_eq!(subfolders(&dir, false, true).unwrap(), ["plain", "sys"]);
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        let missing = Path::new(r"\\?\C:\does-not-exist-files-tree");
        assert!(subfolders(missing, true, true).is_err());
    }
}
