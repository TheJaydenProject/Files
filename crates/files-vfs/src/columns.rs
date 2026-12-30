//! The column set (DESIGN Part II "Columns, sorting, grouping"): every column with its
//! place, default width, whether it shows by default and its subject, and the pieces of
//! a row's cells that Rust works out.

use std::io::{BufRead, Seek};
use std::path::Path;
use std::sync::OnceLock;

use serde::Serialize;

/// How the Columns menu groups a column; `General` ones stand at its top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Subject {
    General,
    NameAndPath,
    DateAndTime,
    Picture,
    Checksums,
    Book,
}

/// How a column's cells read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ColumnKind {
    Text,
    /// A size, right-aligned.
    Amount,
    Date,
    /// Attribute letters.
    Letters,
    /// A bar with a percent (This PC's Percent Full, a book's progress).
    Bar,
    /// Git's state.
    Badge,
    /// "W x H".
    Dims,
    /// A checksum.
    Hash,
}

/// Where a column is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Places {
    Folders,
    Pc,
    FoldersAndPc,
    Books,
    /// Search results, which show Name, Folder, Size and Modified (Part II).
    Search,
    /// The Recycle Bin, which shows Name, Original location, Date deleted and Size (B-17).
    Bin,
}

/// One column of Part II's table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDef {
    pub id: &'static str,
    pub title: &'static str,
    /// Where it stands among the columns, lowest first.
    pub place: u16,
    pub width: u16,
    /// Shown until a tab says otherwise.
    pub default: bool,
    pub subject: Subject,
    pub kind: ColumnKind,
    pub places: Places,
}

#[allow(clippy::too_many_arguments)]
const fn col(
    id: &'static str,
    title: &'static str,
    place: u16,
    width: u16,
    default: bool,
    subject: Subject,
    kind: ColumnKind,
    places: Places,
) -> ColumnDef {
    ColumnDef {
        id,
        title,
        place,
        width,
        default,
        subject,
        kind,
        places,
    }
}

use ColumnKind as K;
use Places as P;
use Subject as S;

/// Every column, as Part II lists them. Name always comes first and isn't listed; Git
/// shows as a badge on the name by default, its column only when asked for.
pub const COLUMNS: &[ColumnDef] = &[
    col(
        "progress",
        "Progress",
        1,
        72,
        true,
        S::General,
        K::Bar,
        P::Books,
    ),
    col("git", "Git", 5, 40, false, S::General, K::Badge, P::Folders),
    // Where a search result is (Part II: a search pane shows Name, Folder, Size, Modified).
    col(
        "folder",
        "Folder",
        8,
        240,
        true,
        S::NameAndPath,
        K::Text,
        P::Search,
    ),
    // A content search's first match in each file: "12: the line".
    col(
        "match",
        "Match",
        9,
        240,
        true,
        S::General,
        K::Text,
        P::Search,
    ),
    // Where an item in the Recycle Bin was, and when it went there (B-17).
    col(
        "origin",
        "Original location",
        6,
        240,
        true,
        S::NameAndPath,
        K::Text,
        P::Bin,
    ),
    col(
        "deleted",
        "Date deleted",
        7,
        156,
        true,
        S::DateAndTime,
        K::Date,
        P::Bin,
    ),
    col(
        "size",
        "Size",
        10,
        72,
        true,
        S::General,
        K::Amount,
        P::FoldersAndPc,
    ),
    col(
        "type",
        "Type",
        20,
        150,
        true,
        S::General,
        K::Text,
        P::FoldersAndPc,
    ),
    col(
        "server",
        "Server",
        35,
        150,
        true,
        S::General,
        K::Text,
        P::Books,
    ),
    col(
        "modified",
        "Modified",
        30,
        156,
        true,
        S::DateAndTime,
        K::Date,
        P::Folders,
    ),
    col(
        "created",
        "Created",
        40,
        156,
        false,
        S::DateAndTime,
        K::Date,
        P::Folders,
    ),
    col(
        "accessed",
        "Accessed",
        45,
        156,
        false,
        S::DateAndTime,
        K::Date,
        P::Folders,
    ),
    // Off by default (the owner's choice, not Part II's): few people read attribute
    // letters, and the Columns menu still has it.
    col(
        "attr",
        "Attr",
        50,
        64,
        false,
        S::General,
        K::Letters,
        P::Folders,
    ),
    col("fs", "Filesystem", 50, 72, true, S::General, K::Text, P::Pc),
    col(
        "full",
        "Percent Full",
        40,
        100,
        true,
        S::General,
        K::Bar,
        P::Pc,
    ),
    col(
        "free",
        "Free Space",
        30,
        80,
        true,
        S::General,
        K::Amount,
        P::Pc,
    ),
    col(
        "ext",
        "Extension",
        60,
        70,
        false,
        S::NameAndPath,
        K::Text,
        P::Folders,
    ),
    col(
        "path",
        "Path",
        70,
        240,
        false,
        S::NameAndPath,
        K::Text,
        P::Folders,
    ),
    col(
        "dims",
        "Dimensions",
        80,
        90,
        false,
        S::Picture,
        K::Dims,
        P::Folders,
    ),
    col("title", "Title", 85, 240, false, S::Book, K::Text, P::Books),
    col(
        "author",
        "Author",
        86,
        160,
        false,
        S::Book,
        K::Text,
        P::Books,
    ),
    col(
        "sha256",
        "SHA-256",
        90,
        240,
        false,
        S::Checksums,
        K::Hash,
        P::Folders,
    ),
    col(
        "md5",
        "MD5",
        91,
        230,
        false,
        S::Checksums,
        K::Hash,
        P::Folders,
    ),
    col(
        "sha1",
        "SHA-1",
        92,
        240,
        false,
        S::Checksums,
        K::Hash,
        P::Folders,
    ),
    col(
        "crc32",
        "CRC32",
        93,
        72,
        false,
        S::Checksums,
        K::Hash,
        P::Folders,
    ),
    col(
        "blake3",
        "BLAKE3",
        94,
        240,
        false,
        S::Checksums,
        K::Hash,
        P::Folders,
    ),
    col(
        "sha512",
        "SHA-512",
        95,
        240,
        false,
        S::Checksums,
        K::Hash,
        P::Folders,
    ),
];

/// The column of this id.
pub fn column(id: &str) -> Option<&'static ColumnDef> {
    COLUMNS.iter().find(|c| c.id == id)
}

/// The app's type names (the shell's, which this crate can't ask for), set once at start.
static TYPE_NAMES: OnceLock<fn(&str, bool) -> String> = OnceLock::new();

/// Gives listings the names the Type column shows, so sorting by Type follows them.
pub fn use_type_names(names: fn(&str, bool) -> String) {
    // Set once; a second call (another window starting) brings the same function.
    let _ = TYPE_NAMES.set(names);
}

/// What the Books shelf's columns sort a book by: its title and authors as the book names
/// them, and how far it's read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BookKeys {
    pub title: String,
    pub author: String,
    /// Whole percent; None for a book never opened.
    pub progress: Option<u32>,
}

type BookKeysOf = dyn Fn(&std::path::Path, u64, i64) -> BookKeys + Send + Sync;

/// The app's book keys (the shelf's, read from the book and reading.toml), set once.
static BOOK_KEYS: OnceLock<Box<BookKeysOf>> = OnceLock::new();

/// Gives listings each book's keys (by its path, size and modified time) so the shelf
/// sorts by Title, Author and Progress.
pub fn use_book_keys(
    keys: impl Fn(&std::path::Path, u64, i64) -> BookKeys + Send + Sync + 'static,
) {
    // Set once, as the type names are.
    let _ = BOOK_KEYS.set(Box::new(keys));
}

/// A book's keys: the app's, else none.
pub(crate) fn book_keys(path: &std::path::Path, size: u64, modified_ms: i64) -> BookKeys {
    BOOK_KEYS
        .get()
        .map_or_else(BookKeys::default, |keys| keys(path, size, modified_ms))
}

/// A row's type name: the app's, else "PNG File", "File" or "File folder".
pub fn type_name(name: &str, is_dir: bool) -> String {
    if let Some(names) = TYPE_NAMES.get() {
        return names(name, is_dir);
    }
    if is_dir {
        return "File folder".to_owned();
    }
    match name.rsplit_once('.') {
        Some((_, ext)) if !ext.is_empty() => format!("{} File", ext.to_uppercase()),
        _ => "File".to_owned(),
    }
}

/// One cell's value, for the column in the same place of the request's list.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ColumnValue {
    /// Nothing to show: a folder's dimensions, a checksum not read yet.
    None,
    Text {
        text: String,
    },
    /// A size in bytes, typed as a number for TypeScript as Row's sizes are.
    Amount {
        #[specta(type = u32)]
        bytes: u64,
    },
    /// Milliseconds since 1970.
    Date {
        #[specta(type = u32)]
        ms: i64,
    },
    Dims {
        width: u32,
        height: u32,
    },
    /// A percent for a bar.
    Percent {
        percent: u32,
    },
    /// Git's state of the row (the Git column).
    Badge {
        badge: GitBadge,
    },
}

/// A file's or folder's git state (DESIGN Part II "Git overlays"), from least to most
/// pressing: a folder takes the most pressing state of what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum GitBadge {
    /// Tracked, with nothing changed.
    Clean,
    Untracked,
    /// Changed since the last commit, not staged.
    Modified,
    Staged,
    Conflict,
}

/// The attribute letters (R, H, S, A, C, E, L): read-only, hidden, system, archive,
/// compressed, encrypted, reparse point, in that order.
pub fn attr_letters(attributes: u32) -> String {
    const LETTERS: [(u32, char); 7] = [
        (0x0001, 'R'),
        (0x0002, 'H'),
        (0x0004, 'S'),
        (0x0020, 'A'),
        (0x0800, 'C'),
        (0x4000, 'E'),
        (0x0400, 'L'),
    ];
    LETTERS
        .iter()
        .filter(|(bit, _)| attributes & bit != 0)
        .map(|&(_, letter)| letter)
        .collect()
}

/// A picture's width and height from its header alone.
pub fn dims_of(reader: &mut (impl BufRead + Seek)) -> Option<(u32, u32)> {
    let size = imagesize::reader_size(reader).ok()?;
    let width = u32::try_from(size.width).ok().filter(|&w| w > 0)?;
    let height = u32::try_from(size.height).ok().filter(|&h| h > 0)?;
    Some((width, height))
}

/// Extensions whose headers name a picture's size.
const PICTURES: &[&str] = &[
    "apng", "avif", "bmp", "cur", "dds", "dib", "exr", "gif", "hdr", "heic", "heif", "ico", "jfif",
    "jpe", "jpeg", "jpg", "jxl", "ktx2", "pbm", "pgm", "png", "pnm", "ppm", "psd", "qoi", "tga",
    "tif", "tiff", "webp",
];

/// Whether a file's name says it's a picture whose size a header names.
pub fn is_picture(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        PICTURES
            .iter()
            .any(|picture| picture.eq_ignore_ascii_case(ext))
    })
}

/// A picture file's width and height, reading only its header; None for files that
/// aren't pictures by their extension, or whose header can't be read.
pub fn picture_dims(path: &Path) -> Option<(u32, u32)> {
    if !is_picture(&path.file_name()?.to_string_lossy()) {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    dims_of(&mut std::io::BufReader::with_capacity(8 * 1024, file))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io::{BufReader, Read, SeekFrom, Write};
    use std::rc::Rc;

    use super::*;

    #[test]
    fn column_table_matches_part_ii() {
        let table: Vec<(&str, u16, u16, bool)> = COLUMNS
            .iter()
            .map(|c| (c.id, c.place, c.width, c.default))
            .collect();
        assert_eq!(
            table,
            [
                ("progress", 1, 72, true),
                ("git", 5, 40, false),
                ("folder", 8, 240, true),
                ("match", 9, 240, true),
                ("origin", 6, 240, true),
                ("deleted", 7, 156, true),
                ("size", 10, 72, true),
                ("type", 20, 150, true),
                ("server", 35, 150, true),
                ("modified", 30, 156, true),
                ("created", 40, 156, false),
                ("accessed", 45, 156, false),
                // Off by default: the owner's choice (29 Dec 2026), not Part II's.
                ("attr", 50, 64, false),
                ("fs", 50, 72, true),
                ("full", 40, 100, true),
                ("free", 30, 80, true),
                ("ext", 60, 70, false),
                ("path", 70, 240, false),
                ("dims", 80, 90, false),
                ("title", 85, 240, false),
                ("author", 86, 160, false),
                ("sha256", 90, 240, false),
                ("md5", 91, 230, false),
                ("sha1", 92, 240, false),
                ("crc32", 93, 72, false),
                ("blake3", 94, 240, false),
                ("sha512", 95, 240, false),
            ]
        );
        let subject = |id: &str| column(id).map(|c| c.subject);
        assert_eq!(subject("accessed"), Some(Subject::DateAndTime));
        assert_eq!(subject("ext"), Some(Subject::NameAndPath));
        assert_eq!(subject("path"), Some(Subject::NameAndPath));
        assert_eq!(subject("dims"), Some(Subject::Picture));
        assert_eq!(subject("md5"), Some(Subject::Checksums));
        assert_eq!(subject("author"), Some(Subject::Book));
        assert_eq!(column("free").map(|c| c.places), Some(Places::Pc));
        assert_eq!(column("size").map(|c| c.places), Some(Places::FoldersAndPc));
    }

    #[test]
    fn attr_letters_follow_part_ii() {
        assert_eq!(attr_letters(0x01 | 0x02 | 0x20), "RHA");
        assert_eq!(attr_letters(0x04 | 0x800 | 0x4000 | 0x400), "SCEL");
        // A folder with nothing else set.
        assert_eq!(attr_letters(0x10), "");
        assert_eq!(
            attr_letters(0x01 | 0x02 | 0x04 | 0x20 | 0x800 | 0x4000 | 0x400),
            "RHSACEL"
        );
    }

    /// A file that counts the bytes read from it.
    struct Counted {
        file: std::fs::File,
        read: Rc<Cell<u64>>,
    }

    impl Read for Counted {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.file.read(buf)?;
            self.read.set(self.read.get() + n as u64);
            Ok(n)
        }
    }

    impl Seek for Counted {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            self.file.seek(to)
        }
    }

    /// A PNG's signature and IHDR chunk for `width` x `height`.
    fn png_header(width: u32, height: u32) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&width.to_be_bytes());
        png.extend_from_slice(&height.to_be_bytes());
        png.extend_from_slice(&[8, 2, 0, 0, 0]);
        png.extend_from_slice(&[0; 4]);
        png
    }

    #[test]
    fn dims_reads_only_the_header() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.png");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(&png_header(1920, 1080)).unwrap();
        file.set_len(50 * 1024 * 1024).unwrap();
        drop(file);
        let read = Rc::new(Cell::new(0));
        let mut reader = BufReader::new(Counted {
            file: std::fs::File::open(&path).unwrap(),
            read: read.clone(),
        });
        assert_eq!(dims_of(&mut reader), Some((1920, 1080)));
        assert!(read.get() < 64 * 1024, "{} bytes read", read.get());
        assert_eq!(picture_dims(&path), Some((1920, 1080)));
        // Not a picture by its name: never opened.
        let notes = dir.path().join("notes.txt");
        std::fs::write(&notes, png_header(10, 10)).unwrap();
        assert_eq!(picture_dims(&notes), None);
    }
}
