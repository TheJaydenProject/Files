//! What Properties shows (DESIGN Part II `shell.props`): a selection's size and what its
//! folders hold, counted with the walk's honest caps.

use std::fs;
use std::path::PathBuf;

/// How far a walk goes before it stops and says so.
#[derive(Debug, Clone, Copy)]
pub struct Caps {
    /// Levels below a selected folder.
    pub depth: usize,
    /// Entries in all.
    pub entries: u64,
}

/// Part II's caps: 16 levels, 100,000 entries.
pub const CAPS: Caps = Caps {
    depth: 16,
    entries: 100_000,
};

/// What a selection holds.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Contents {
    pub folders: u64,
    pub files: u64,
    /// The files' bytes.
    pub bytes: u64,
    /// Why the count stopped short, in Part II's words.
    pub stopped: Option<String>,
}

/// Counts the selected files, and everything inside the selected folders (not the folders
/// themselves): folders, files and the files' bytes, down to `caps.depth` levels and up
/// to `caps.entries` entries. A link counts as itself and is never followed, so no walk
/// loops; a folder that can't be read counts as empty.
pub fn count(paths: &[PathBuf], caps: &Caps) -> Contents {
    let mut contents = Contents::default();
    let mut entries = 0u64;
    // Folders still to read, with how deep their entries are.
    let mut pending: Vec<(PathBuf, usize)> = Vec::new();
    for path in paths {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() => pending.push((path.clone(), 1)),
            Ok(meta) => {
                if entries >= caps.entries {
                    contents.stopped = Some(stopped_at_entries(caps));
                    return contents;
                }
                entries += 1;
                contents.files += 1;
                contents.bytes += meta.len();
            }
            // Gone since it was chosen: nothing to count.
            Err(_) => {}
        }
    }
    let mut is_too_deep = false;
    while let Some((folder, level)) = pending.pop() {
        let Ok(listing) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in listing.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let is_folder = kind.is_dir() && !kind.is_symlink();
            if is_folder && level > caps.depth {
                is_too_deep = true;
                continue;
            }
            if entries >= caps.entries {
                contents.stopped = Some(stopped_at_entries(caps));
                return contents;
            }
            entries += 1;
            if is_folder {
                contents.folders += 1;
                pending.push((entry.path(), level + 1));
            } else {
                contents.files += 1;
                contents.bytes += entry.metadata().map_or(0, |m| m.len());
            }
        }
    }
    if is_too_deep {
        contents.stopped = Some(format!("Stopped at {} levels deep", caps.depth));
    }
    contents
}

/// "Stopped at 100,000 entries".
fn stopped_at_entries(caps: &Caps) -> String {
    let digits = caps.entries.to_string();
    let mut grouped = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    format!("Stopped at {grouped} entries")
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn properties_counts_a_tree_and_states_its_caps() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("top.txt"), "12345").unwrap();
        // Seventeen folders deep, a file at the bottom.
        let mut deep = root.path().to_path_buf();
        for level in 1..=17 {
            deep = deep.join(format!("d{level}"));
        }
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("bottom.txt"), "x").unwrap();
        let counted = count(&[root.path().to_path_buf()], &CAPS);
        assert_eq!(
            counted.stopped.as_deref(),
            Some("Stopped at 16 levels deep")
        );
        assert_eq!(
            counted.files, 1,
            "the file below the sixteenth level isn't counted"
        );
        assert_eq!(counted.bytes, 5);
        assert_eq!(
            counted.folders, 16,
            "the folders down to the sixteenth level"
        );

        let many = tempfile::tempdir().unwrap();
        for n in 0..10 {
            std::fs::write(many.path().join(format!("{n}.txt")), "ab").unwrap();
        }
        let few = Caps {
            depth: 16,
            entries: 5,
        };
        let counted = count(&[many.path().to_path_buf()], &few);
        assert_eq!(counted.stopped.as_deref(), Some("Stopped at 5 entries"));
        assert_eq!(counted.files, 5);
        let all = count(&[many.path().to_path_buf()], &CAPS);
        assert_eq!((all.files, all.bytes, all.stopped), (10, 20, None));
    }

    #[test]
    fn a_selection_counts_its_files_and_what_its_folders_hold() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("a.txt");
        std::fs::write(&file, "123").unwrap();
        let folder = root.path().join("docs");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("b.txt"), "4567").unwrap();
        std::fs::create_dir(folder.join("inner")).unwrap();
        let counted = count(&[file, folder], &CAPS);
        assert_eq!((counted.folders, counted.files, counted.bytes), (1, 2, 7));
        assert_eq!(CAPS.entries, 100_000);
        assert_eq!(
            stopped_at_entries(&Caps {
                depth: 16,
                entries: 100_000
            }),
            "Stopped at 100,000 entries"
        );
    }
}
