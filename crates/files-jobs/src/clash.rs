//! What happens when a name is taken (DESIGN Part II `ops.ask:<job>`): the names Keep
//! both and a copy beside the original take, and a clash's two sides.

use std::fs;
use std::io;
use std::os::windows::fs::FileTypeExt;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::ItemInfo;

/// `name` with the lowest free number before its extension: "a (2).txt", then "a (3).txt".
pub fn keep_both_name(name: &str, taken: &dyn Fn(&str) -> bool) -> String {
    let (stem, ext) = split_extension(name);
    (2..)
        .map(|n| format!("{stem} ({n}){ext}"))
        .find(|candidate| !taken(candidate))
        .expect("some number is free")
}

/// A copy beside the original, named as Explorer names one: "a - Copy.txt", then
/// "a - Copy (2).txt".
pub fn copy_name(name: &str, taken: &dyn Fn(&str) -> bool) -> String {
    let (stem, ext) = split_extension(name);
    std::iter::once(format!("{stem} - Copy{ext}"))
        .chain((2..).map(|n| format!("{stem} - Copy ({n}){ext}")))
        .find(|candidate| !taken(candidate))
        .expect("some number is free")
}

/// The extension a number goes before: the last one, or ".tar.gz" and its kin whole. A
/// name whose only dot comes first (".gitignore") has none.
pub(crate) fn split_extension(name: &str) -> (&str, &str) {
    let Some(dot) = name.rfind('.').filter(|&at| at > 0) else {
        return (name, "");
    };
    let at = match name[..dot].rfind('.') {
        Some(tar) if tar > 0 && name[tar..dot].eq_ignore_ascii_case(".tar") => tar,
        _ => dot,
    };
    (&name[..at], &name[at..])
}

/// One side of a clash: name, size (none for a folder) and modified time. A link to a
/// folder counts as a folder.
pub(crate) fn item_info(path: &Path) -> io::Result<ItemInfo> {
    let meta = fs::symlink_metadata(path)?;
    let is_dir = meta.is_dir() || meta.file_type().is_symlink_dir();
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    Ok(ItemInfo {
        name: path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        is_dir,
        size: (!is_dir).then_some(meta.len()),
        modified_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_both_adds_the_lowest_free_number() {
        assert_eq!(keep_both_name("a.txt", &|n| n == "a.txt"), "a (2).txt");
        assert_eq!(
            keep_both_name("a.txt", &|n| ["a.txt", "a (2).txt"].contains(&n)),
            "a (3).txt"
        );
        assert_eq!(
            keep_both_name("archive.tar.gz", &|n| n == "archive.tar.gz"),
            "archive (2).tar.gz"
        );
    }

    #[test]
    fn keep_both_keeps_the_last_extension_and_handles_names_without_one() {
        assert_eq!(
            keep_both_name("my.report.v2.txt", &|_| false),
            "my.report.v2 (2).txt"
        );
        assert_eq!(keep_both_name("folder", &|_| false), "folder (2)");
        assert_eq!(keep_both_name(".gitignore", &|_| false), ".gitignore (2)");
    }

    #[test]
    fn a_copy_beside_counts_up() {
        assert_eq!(copy_name("a.txt", &|_| false), "a - Copy.txt");
        assert_eq!(
            copy_name("a.txt", &|n| n == "a - Copy.txt"),
            "a - Copy (2).txt"
        );
        assert_eq!(copy_name("tree", &|_| false), "tree - Copy");
    }
}
