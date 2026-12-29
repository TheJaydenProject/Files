//! Where an archive's entry may be written (DESIGN 11, "Archives"): inside the target
//! folder and nowhere else, under a name Windows takes.

use std::path::{Path, PathBuf};

/// Why an entry's name can't be extracted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UnsafePath {
    #[error("climbs out of the folder it is extracted to")]
    Escapes,
    #[error("is a full path")]
    Absolute,
    #[error("names a drive")]
    Drive,
    #[error("is a Windows device path")]
    Verbatim,
    #[error("has no name")]
    Empty,
    /// Not a path problem: a link in a tar or zip, which could lead anywhere.
    #[error("is a link, which Files doesn't make from an archive")]
    Link,
}

/// `target` joined with the entry name `inner`, as it is stored in the archive (`/` or
/// `\` between folders). A name that would climb out (`..`), start at a root, a drive or
/// a device (`\\?\`), or that names nothing is refused. Each part is then made one Windows
/// takes ([`files_core::safe_name`], look-alike style): a `:` reads as a colon instead of
/// naming an NTFS stream, and `con.txt` or `notes.` can't reach a device or lose a dot.
pub fn safe_join(target: &Path, inner: &str) -> Result<PathBuf, UnsafePath> {
    let is_separator = |c: char| c == '/' || c == '\\';
    let mut chars = inner.chars();
    let (first, second) = (chars.next(), chars.next());
    if first.is_some_and(is_separator) && second.is_some_and(is_separator) {
        let third = chars.next();
        if matches!(third, Some('?' | '.')) && chars.next().is_some_and(is_separator) {
            return Err(UnsafePath::Verbatim);
        }
    }
    if first.is_some_and(is_separator) {
        return Err(UnsafePath::Absolute);
    }
    let parts: Vec<&str> = inner
        .split(is_separator)
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if parts.contains(&"..") {
        return Err(UnsafePath::Escapes);
    }
    let Some(head) = parts.first() else {
        return Err(UnsafePath::Empty);
    };
    let mut head = head.chars();
    if head.next().is_some_and(|c| c.is_ascii_alphabetic()) && head.next() == Some(':') {
        return Err(UnsafePath::Drive);
    }
    let mut path = target.to_path_buf();
    for part in parts {
        path.push(files_core::safe_name(
            part,
            files_core::SafeStyle::LookAlike,
        ));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: &str = r"C:\out";

    fn joined(inner: &str) -> Result<String, UnsafePath> {
        safe_join(Path::new(TARGET), inner).map(|p| p.display().to_string())
    }

    #[test]
    fn plain_names_land_inside_the_target() {
        assert_eq!(joined("readme.txt").unwrap(), r"C:\out\readme.txt");
        assert_eq!(joined("docs/guide.md").unwrap(), r"C:\out\docs\guide.md");
        assert_eq!(
            joined(r"docs\deep\data.bin").unwrap(),
            r"C:\out\docs\deep\data.bin"
        );
        // "." and empty parts say nothing.
        assert_eq!(joined("./docs//guide.md").unwrap(), r"C:\out\docs\guide.md");
        assert_eq!(joined("docs/").unwrap(), r"C:\out\docs");
    }

    #[test]
    fn names_that_leave_the_target_are_refused() {
        for inner in [
            "../evil.dll",
            r"..\..\evil.dll",
            "docs/../../evil",
            "a/..",
            "..",
        ] {
            assert_eq!(joined(inner), Err(UnsafePath::Escapes), "{inner}");
        }
        for inner in ["/etc/passwd", r"\Windows\evil.dll", r"\\server\share\evil"] {
            assert_eq!(joined(inner), Err(UnsafePath::Absolute), "{inner}");
        }
        // "a:b" is b on drive A:, wherever A:'s current folder is.
        for inner in [
            r"C:\Windows\evil.dll",
            "c:/evil.dll",
            "C:evil.dll",
            "z:",
            "a:b/c",
        ] {
            assert_eq!(joined(inner), Err(UnsafePath::Drive), "{inner}");
        }
        for inner in [r"\\?\C:\evil.dll", "//?/C:/evil.dll", r"\\.\PhysicalDrive0"] {
            assert_eq!(joined(inner), Err(UnsafePath::Verbatim), "{inner}");
        }
        for inner in ["", ".", "./", "/./"] {
            assert!(joined(inner).is_err(), "{inner:?}");
        }
        assert_eq!(joined(""), Err(UnsafePath::Empty));
        assert_eq!(joined("./"), Err(UnsafePath::Empty));
    }

    #[test]
    fn names_windows_refuses_are_mapped_and_never_make_a_stream() {
        // A colon past the first part would name an NTFS stream: it reads as a colon.
        assert_eq!(
            joined("file.txt:evil").unwrap(),
            "C:\\out\\file.txt\u{A789}evil"
        );
        assert_eq!(
            joined("ab:c/d?.txt").unwrap(),
            "C:\\out\\ab\u{A789}c\\d\u{FF1F}.txt"
        );
        assert_eq!(joined("docs/C:/x").unwrap(), "C:\\out\\docs\\C\u{A789}\\x");
        // Device names, and trailing dots and spaces, which Windows drops.
        assert_eq!(joined("con.txt").unwrap(), r"C:\out\con_.txt");
        assert_eq!(joined("aux/notes").unwrap(), r"C:\out\aux_\notes");
        assert_eq!(joined("dir./file. ").unwrap(), r"C:\out\dir\file");
        // ".. " is ".." once Windows drops the space: it becomes a plain name, not a climb.
        assert_eq!(joined(".. /x").unwrap(), r"C:\out\_\x");
    }

    #[test]
    fn every_safe_path_is_under_the_target() {
        let nasty = [
            "a/b/../../../c",
            "..../x",
            "\u{202E}gpj.exe",
            "a\u{0}b",
            "nul.tar.gz",
            " /x",
            "x/ ",
            "COM1",
            "::$DATA",
            "f::$DATA",
        ];
        for inner in nasty {
            if let Ok(path) = safe_join(Path::new(TARGET), inner) {
                assert!(
                    path.starts_with(TARGET),
                    "{inner:?} gave {}",
                    path.display()
                );
                let rest = path.strip_prefix(TARGET).unwrap();
                for part in rest.components() {
                    let part = part.as_os_str().to_string_lossy();
                    assert_eq!(files_core::name_problem(&part), None, "{inner:?}: {part:?}");
                }
            }
        }
    }
}
