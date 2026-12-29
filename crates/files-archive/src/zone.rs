//! The Mark of the Web: the `Zone.Identifier` stream Windows writes beside a file that came
//! from the internet. What is taken out of a marked archive keeps the mark, as Explorer's
//! own extraction does, so Office's Protected View and SmartScreen still look at it.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// `path`'s Mark of the Web, when it has one.
pub fn zone_of(path: &Path) -> Option<Vec<u8>> {
    fs::read(stream_of(path))
        .ok()
        .filter(|zone| !zone.is_empty())
}

/// Marks `path` with `zone`, as the archive it came out of is marked. A drive that keeps
/// no streams (FAT32, exFAT) can't hold the mark: that fails, as it does for Explorer.
pub fn mark(path: &Path, zone: &[u8]) -> io::Result<()> {
    fs::write(stream_of(path), zone)
}

fn stream_of(path: &Path) -> PathBuf {
    let mut named = OsString::from(path.as_os_str());
    named.push(":Zone.Identifier");
    PathBuf::from(named)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_is_read_and_given_through_the_stream() {
        let d = tempfile::tempdir().unwrap();
        let from = d.path().join("download.zip");
        let to = d.path().join("inside.txt");
        fs::write(&from, b"zip").unwrap();
        fs::write(&to, b"text").unwrap();
        assert_eq!(zone_of(&from), None);
        let zone = b"[ZoneTransfer]\r\nZoneId=3\r\n";
        fs::write(d.path().join("download.zip:Zone.Identifier"), zone).unwrap();
        assert_eq!(zone_of(&from).as_deref(), Some(&zone[..]));
        mark(&to, zone).unwrap();
        assert_eq!(zone_of(&to).as_deref(), Some(&zone[..]));
        // The file's own bytes are untouched.
        assert_eq!(fs::read(&to).unwrap(), b"text");
    }
}
