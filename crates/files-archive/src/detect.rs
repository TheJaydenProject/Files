//! Telling an archive's format from its first bytes, and which names Enter opens as a
//! folder.

/// What the first bytes of a file say it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Magic {
    Zip,
    SevenZ,
    Rar,
    Gz,
    Xz,
    Zst,
    Bz2,
    Tar,
}

/// The format `head` (a file's first 512 bytes or more) starts with; None for anything
/// else.
pub(crate) fn magic(head: &[u8]) -> Option<Magic> {
    let starts = |signature: &[u8]| head.starts_with(signature);
    if starts(b"PK\x03\x04") || starts(b"PK\x05\x06") || starts(b"PK\x07\x08") {
        Some(Magic::Zip)
    } else if starts(b"7z\xBC\xAF\x27\x1C") {
        Some(Magic::SevenZ)
    } else if starts(b"Rar!\x1A\x07") {
        Some(Magic::Rar)
    } else if starts(b"\x1F\x8B") {
        Some(Magic::Gz)
    } else if starts(b"\xFD7zXZ\x00") {
        Some(Magic::Xz)
    } else if starts(b"\x28\xB5\x2F\xFD") {
        Some(Magic::Zst)
    } else if starts(b"BZh")
        && head
            .get(3)
            .is_some_and(|level| (b'1'..=b'9').contains(level))
    {
        Some(Magic::Bz2)
    } else if head.get(257..262) == Some(b"ustar".as_slice()) {
        Some(Magic::Tar)
    } else {
        None
    }
}

/// Whether the file at `path` is a zip, as its first bytes say (an EPUB or comic book must
/// be one); false when it can't be read.
pub fn is_zip(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok()
        && magic(&head) == Some(Magic::Zip)
}

/// The names Enter opens as a folder. RAR isn't among them until Files reads it.
const ARCHIVE_ENDINGS: &[&str] = &[
    ".zip", ".7z", ".tar", ".gz", ".tgz", ".xz", ".txz", ".zst", ".tzst", ".bz2", ".tbz2", ".tbz",
];

/// Whether Enter opens a file of this name as a folder: the archive extensions, so a
/// .docx or .jar (zips too) still opens in its own program.
pub fn is_archive_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    ARCHIVE_ENDINGS
        .iter()
        .any(|ending| lower.len() > ending.len() && lower.ends_with(ending))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_names_open_as_folders_and_documents_dont() {
        for name in [
            "a.zip",
            "B.7Z",
            "d.tar",
            "e.tar.gz",
            "f.tgz",
            "g.tar.xz",
            "h.txz",
            "i.tar.zst",
            "j.tzst",
            "k.tar.bz2",
            "l.tbz2",
            "m.log.gz",
            "n.xz",
            "o.zst",
            "p.bz2",
        ] {
            assert!(is_archive_name(name), "{name}");
        }
        // A RAR opens in its own program until Files reads RAR.
        for name in [
            "report.docx",
            "book.xlsx",
            "app.jar",
            "notes.txt",
            "zip",
            "archive.zipx",
            "c.rar",
        ] {
            assert!(!is_archive_name(name), "{name}");
        }
    }

    #[test]
    fn only_a_zip_is_a_zip() {
        let d = tempfile::tempdir().unwrap();
        let zip = d.path().join("book.epub");
        std::fs::write(&zip, b"PK\x03\x04 the rest of a zip").unwrap();
        assert!(is_zip(&zip));
        let gz = d.path().join("packed.epub");
        std::fs::write(&gz, b"\x1F\x8B\x08\x00 compressed").unwrap();
        assert!(!is_zip(&gz));
        let short = d.path().join("short.cbz");
        std::fs::write(&short, b"PK").unwrap();
        assert!(!is_zip(&short));
        assert!(!is_zip(&d.path().join("gone.epub")));
    }

    #[test]
    fn magic_bytes_name_the_format() {
        assert_eq!(magic(b"PK\x03\x04rest"), Some(Magic::Zip));
        assert_eq!(magic(b"PK\x05\x06"), Some(Magic::Zip));
        assert_eq!(magic(b"7z\xBC\xAF\x27\x1C\x00\x04"), Some(Magic::SevenZ));
        assert_eq!(magic(b"Rar!\x1A\x07\x01\x00"), Some(Magic::Rar));
        assert_eq!(magic(b"\x1F\x8B\x08"), Some(Magic::Gz));
        assert_eq!(magic(b"\xFD7zXZ\x00"), Some(Magic::Xz));
        assert_eq!(magic(b"\x28\xB5\x2F\xFD"), Some(Magic::Zst));
        assert_eq!(magic(b"BZh9"), Some(Magic::Bz2));
        let mut tar = vec![0u8; 512];
        tar[257..262].copy_from_slice(b"ustar");
        assert_eq!(magic(&tar), Some(Magic::Tar));
        assert_eq!(magic(b"hello"), None);
    }
}
