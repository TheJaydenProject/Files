//! The checksum columns' groups (DESIGN Part II): Folders, each value two or more files
//! share, "No other file the same", "Not read yet". Part II's rule: only files with the
//! same size and the same modified time count as the same.

use std::collections::HashMap;

use files_vfs::GroupLabel;

/// What a row's checksum group comes from.
#[derive(Debug, Clone, Copy)]
pub struct ChecksumEntry<'a> {
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: i64,
    /// The checksum, when it has been read.
    pub hash: Option<&'a str>,
}

/// Each entry's group, in the same order: folders first, then each shared value (sorted
/// by value), then the files alone, then the files not read yet.
pub fn checksum_groups(entries: &[ChecksumEntry<'_>]) -> Vec<GroupLabel> {
    let mut shared: HashMap<(&str, u64, i64), usize> = HashMap::new();
    for entry in entries.iter().filter(|e| !e.is_dir) {
        if let Some(hash) = entry.hash {
            *shared
                .entry((hash, entry.size, entry.modified_ms))
                .or_default() += 1;
        }
    }
    entries
        .iter()
        .map(|entry| match entry.hash {
            _ if entry.is_dir => label(0, "Folders"),
            None => label(3, "Not read yet"),
            Some(hash) if shared.get(&(hash, entry.size, entry.modified_ms)) > Some(&1) => {
                label(1, hash)
            }
            Some(_) => label(2, "No other file the same"),
        })
        .collect()
}

fn label(rank: u32, title: &str) -> GroupLabel {
    GroupLabel {
        rank,
        title: title.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(size: u64, modified_ms: i64, hash: Option<&str>) -> ChecksumEntry<'_> {
        ChecksumEntry {
            is_dir: false,
            size,
            modified_ms,
            hash,
        }
    }

    #[test]
    fn parity_grouping_needs_equal_mtime() {
        let entries = [
            file(10, 100, Some("aaa")),
            file(10, 100, Some("aaa")),
            // The same bytes, touched at another time: not counted the same.
            file(10, 999, Some("aaa")),
            file(20, 100, Some("bbb")),
            file(30, 100, None),
            ChecksumEntry {
                is_dir: true,
                size: 0,
                modified_ms: 0,
                hash: None,
            },
        ];
        let titles: Vec<String> = checksum_groups(&entries)
            .into_iter()
            .map(|label| label.title)
            .collect();
        assert_eq!(
            titles,
            [
                "aaa",
                "aaa",
                "No other file the same",
                "No other file the same",
                "Not read yet",
                "Folders"
            ]
        );
        // Shown in this order: folders, twins, the files alone, the files not read.
        let labels = checksum_groups(&entries);
        assert!(labels[5] < labels[0]);
        assert!(labels[0] < labels[2]);
        assert!(labels[2] < labels[4]);
    }
}
