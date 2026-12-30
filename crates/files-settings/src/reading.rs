//! `reading.toml` (DESIGN 8.4): where each PDF and book was left, by full path.

use serde::{Deserialize, Serialize};
use toml::value::Datetime;

use crate::paths::DataDir;
use crate::store::{EditError, SettingsProblem, TomlStore};
use crate::time::{datetime_from_unix_ms, unix_ms_of};

/// How many of each kind are kept; past it, the one read longest ago goes.
pub const READING_KEPT: usize = 1000;

/// The one word a zoom may be instead of a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum ZoomWord {
    Fit,
}

/// A PDF's zoom: `"fit"` to the window, or a scale (1 is 100 %), in the file and over
/// IPC alike.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(untagged)]
pub enum PdfZoom {
    Word(ZoomWord),
    Scale(f64),
}

impl PdfZoom {
    pub const FIT: PdfZoom = PdfZoom::Word(ZoomWord::Fit);
}

/// Where a PDF was left: its page, how far down it (a fraction), its columns and zoom.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct PdfPos {
    pub page: u32,
    pub scroll: f64,
    pub columns: u32,
    pub zoom: PdfZoom,
}

/// Where a book was left: its standard EPUB location and how far through it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct BookPos {
    pub cfi: String,
    pub progress: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct PdfEntry {
    path: String,
    #[serde(flatten)]
    pos: PdfPos,
    last: Datetime,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct BookEntry {
    path: String,
    #[serde(flatten)]
    pos: BookPos,
    last: Datetime,
}

/// Everything `reading.toml` keeps.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadingStore {
    pdf: Vec<PdfEntry>,
    book: Vec<BookEntry>,
}

/// Paths match as Windows matches them: whatever their case.
fn same_path(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// When an entry was last read, in ms since 1970, for dropping the oldest.
fn read_at(last: &Datetime) -> i64 {
    unix_ms_of(last).unwrap_or(i64::MIN)
}

impl ReadingStore {
    /// The file's contents; a missing file is empty. An entry that doesn't read is left
    /// out alone, with the problem said and the file as it was kept as
    /// `reading.toml.broken` before any save writes over it (final review M7: one bad
    /// entry cost every place). A file that isn't TOML at all is empty, with the problem;
    /// the next save keeps it as `.broken` too.
    pub fn load(dir: &DataDir) -> (ReadingStore, Option<SettingsProblem>) {
        let path = dir.reading();
        let table = TomlStore::open(&path).and_then(|store| {
            toml::from_str::<toml::Table>(&store.text())
                .map_err(|e| SettingsProblem::whole_file(&path, e.to_string()))
        });
        let table = match table {
            Ok(table) => table,
            Err(problem) => return (ReadingStore::default(), Some(problem)),
        };
        let mut dropped = 0;
        let reading = ReadingStore {
            pdf: entries(table.get("pdf"), &mut dropped),
            book: entries(table.get("book"), &mut dropped),
        };
        if dropped == 0 {
            return (reading, None);
        }
        let broken = path.with_file_name("reading.toml.broken");
        let kept = match std::fs::copy(&path, &broken) {
            Ok(_) => format!("the file as it was is kept as {}", broken.display()),
            Err(e) => format!("the file as it was couldn't be kept ({e})"),
        };
        let what = if dropped == 1 {
            "1 place in a PDF or book couldn't be read and was left out".to_owned()
        } else {
            format!("{dropped} places in PDFs and books couldn't be read and were left out")
        };
        let problem = SettingsProblem::whole_file(&path, format!("{what}; {kept}."));
        (reading, Some(problem))
    }

    pub fn pdf(&self, path: &str) -> Option<PdfPos> {
        self.pdf
            .iter()
            .find(|e| same_path(&e.path, path))
            .map(|e| e.pos.clone())
    }

    pub fn book(&self, path: &str) -> Option<BookPos> {
        self.book
            .iter()
            .find(|e| same_path(&e.path, path))
            .map(|e| e.pos.clone())
    }

    /// When the book at `path` was last read, in ms since 1970.
    pub fn book_read_at(&self, path: &str) -> Option<i64> {
        self.book
            .iter()
            .find(|e| same_path(&e.path, path))
            .and_then(|e| unix_ms_of(&e.last))
    }

    pub fn pdf_count(&self) -> usize {
        self.pdf.len()
    }

    /// Keeps `pos` as where the PDF at `path` was left, read at `now_ms`.
    pub fn set_pdf(&mut self, path: &str, pos: PdfPos, now_ms: i64) {
        self.pdf.retain(|e| !same_path(&e.path, path));
        self.pdf.push(PdfEntry {
            path: path.to_owned(),
            pos,
            last: datetime_from_unix_ms(now_ms),
        });
        keep_newest(&mut self.pdf, |e| read_at(&e.last));
    }

    /// Keeps `pos` as where the book at `path` was left, read at `now_ms`.
    pub fn set_book(&mut self, path: &str, pos: BookPos, now_ms: i64) {
        self.book.retain(|e| !same_path(&e.path, path));
        self.book.push(BookEntry {
            path: path.to_owned(),
            pos,
            last: datetime_from_unix_ms(now_ms),
        });
        keep_newest(&mut self.book, |e| read_at(&e.last));
    }
}

/// The entries of one kind that read, each on its own; `dropped` counts those that don't
/// (a kind that isn't a list counts as one).
fn entries<T: serde::de::DeserializeOwned>(
    value: Option<&toml::Value>,
    dropped: &mut usize,
) -> Vec<T> {
    let Some(value) = value else {
        return Vec::new();
    };
    let Some(items) = value.as_array() else {
        *dropped += 1;
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let read = item.clone().try_into::<T>().ok();
            if read.is_none() {
                *dropped += 1;
            }
            read
        })
        .collect()
}

/// Drops the entries read longest ago until `READING_KEPT` are left; of two read in the
/// same second, the one kept longer goes first.
fn keep_newest<T>(entries: &mut Vec<T>, read: impl Fn(&T) -> i64) {
    while entries.len() > READING_KEPT {
        let oldest = entries
            .iter()
            .enumerate()
            .min_by_key(|(at, e)| (read(e), *at))
            .map(|(at, _)| at);
        match oldest {
            Some(at) => {
                entries.remove(at);
            }
            None => break,
        }
    }
}

/// Writes `reading.toml` whole, as DESIGN 8.1 writes every file in the data folder;
/// keys this version doesn't know are kept.
pub fn save_reading(dir: &DataDir, reading: &ReadingStore) -> Result<(), EditError> {
    let path = dir.reading();
    let own = |message: String| EditError::from(SettingsProblem::whole_file(&path, message));
    let text = toml::to_string(reading).map_err(|e| own(e.to_string()))?;
    let doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| own(e.to_string()))?;
    TomlStore::edit_or_reset(&path, |store| {
        for key in ["pdf", "book"] {
            match doc.get(key) {
                Some(item) => store.set(key, item.clone())?,
                None => store.remove(key),
            }
        }
        Ok(())
    })
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> (tempfile::TempDir, DataDir) {
        let temp = tempfile::tempdir().unwrap();
        let dir = DataDir::at(temp.path().to_path_buf());
        (temp, dir)
    }

    const DAY_MS: i64 = 86_400_000;

    #[test]
    fn round_trips_pdf_and_book_positions() {
        let (_temp, dir) = dir();
        let mut reading = ReadingStore::default();
        let pdf = PdfPos {
            page: 41,
            scroll: 0.35,
            columns: 2,
            zoom: PdfZoom::FIT,
        };
        let book = BookPos {
            cfi: "epubcfi(/6/14!/4/2/1:0)".to_owned(),
            progress: 0.62,
        };
        reading.set_pdf(r"C:\books\manual.pdf", pdf.clone(), 20_000 * DAY_MS);
        reading.set_book(r"C:\books\novel.epub", book.clone(), 20_001 * DAY_MS);
        save_reading(&dir, &reading).unwrap();
        let text = std::fs::read_to_string(dir.reading()).unwrap();
        assert!(text.contains("[[pdf]]"), "{text}");
        assert!(text.contains("zoom = \"fit\""), "{text}");
        assert!(text.contains("[[book]]"), "{text}");
        let (again, problem) = ReadingStore::load(&dir);
        assert!(problem.is_none());
        assert_eq!(again.pdf(r"C:\books\manual.pdf"), Some(pdf));
        // Paths match as Windows matches them, whatever their case.
        assert_eq!(again.book(r"c:\BOOKS\novel.epub"), Some(book));
        // When it was last read, for the reader's Last read tab and the shelf.
        assert_eq!(
            again.book_read_at(r"C:\books\novel.epub"),
            Some(20_001 * DAY_MS)
        );
        assert_eq!(again.book_read_at(r"C:\books\other.epub"), None);
        assert_eq!(again.pdf(r"C:\books\other.pdf"), None);
        // A zoom set by hand is a number.
        let mut zoomed = again.clone();
        zoomed.set_pdf(
            r"C:\books\manual.pdf",
            PdfPos {
                page: 2,
                scroll: 0.0,
                columns: 1,
                zoom: PdfZoom::Scale(1.5),
            },
            20_002 * DAY_MS,
        );
        save_reading(&dir, &zoomed).unwrap();
        let (third, _) = ReadingStore::load(&dir);
        assert_eq!(
            third.pdf(r"C:\books\manual.pdf").map(|p| p.zoom),
            Some(PdfZoom::Scale(1.5))
        );
    }

    #[test]
    fn keeps_only_1000_per_kind_dropping_oldest() {
        let mut reading = ReadingStore::default();
        for n in 0..=1000_i64 {
            let path = format!(r"C:\books\{n}.pdf");
            let pos = PdfPos {
                page: 1,
                scroll: 0.0,
                columns: 1,
                zoom: PdfZoom::FIT,
            };
            reading.set_pdf(&path, pos, n * 1000);
        }
        assert_eq!(reading.pdf_count(), READING_KEPT);
        assert_eq!(reading.pdf(r"C:\books\0.pdf"), None, "the oldest went");
        assert!(reading.pdf(r"C:\books\1000.pdf").is_some());
        // Reading one again makes it the newest: it isn't the next to go.
        let pos = PdfPos {
            page: 9,
            scroll: 0.5,
            columns: 1,
            zoom: PdfZoom::FIT,
        };
        reading.set_pdf(r"C:\books\1.pdf", pos, 2_000_000);
        for n in 2000..2001_i64 {
            let book = BookPos {
                cfi: String::new(),
                progress: 0.0,
            };
            reading.set_book(&format!(r"C:\books\{n}.epub"), book, n);
        }
        reading.set_pdf(
            r"C:\books\new.pdf",
            PdfPos {
                page: 1,
                scroll: 0.0,
                columns: 1,
                zoom: PdfZoom::FIT,
            },
            2_000_001,
        );
        assert!(reading.pdf(r"C:\books\1.pdf").is_some());
        assert_eq!(reading.pdf(r"C:\books\2.pdf"), None);
        assert_eq!(reading.pdf_count(), READING_KEPT);
    }

    #[test]
    fn a_broken_reading_file_starts_afresh_and_says_so() {
        let (_temp, dir) = dir();
        std::fs::write(dir.reading(), "[[pdf]\npath = ").unwrap();
        let (reading, problem) = ReadingStore::load(&dir);
        assert_eq!(reading, ReadingStore::default());
        assert!(problem.is_some());
        // Its text is kept as reading.toml.broken by the first save over it.
        save_reading(&dir, &reading).unwrap();
        let kept = std::fs::read_to_string(dir.root().join("reading.toml.broken")).unwrap();
        assert_eq!(kept, "[[pdf]\npath = ");
    }

    #[test]
    fn one_bad_entry_costs_only_itself_and_the_file_is_kept() {
        let (_temp, dir) = dir();
        let text = r#"[[pdf]]
path = 'C:\books\good.pdf'
page = 4
scroll = 0.5
columns = 1
zoom = "fit"
last = 2026-01-01T00:00:00Z

[[pdf]]
path = 'C:\books\bad.pdf'
page = -1
scroll = 0.0
columns = 1
zoom = "fit"
last = 2026-01-01T00:00:00Z

[[book]]
path = 'C:\books\novel.epub'
cfi = "epubcfi(/6/4!/4/2/1:0)"
progress = 0.25
last = 2026-01-02T00:00:00Z
"#;
        std::fs::write(dir.reading(), text).unwrap();
        let (reading, problem) = ReadingStore::load(&dir);
        // The good PDF and the book are there; only the bad entry went.
        assert_eq!(reading.pdf(r"C:\books\good.pdf").map(|p| p.page), Some(4));
        assert_eq!(reading.pdf(r"C:\books\bad.pdf"), None);
        assert!(reading.book(r"C:\books\novel.epub").is_some());
        let problem = problem.expect("the dropped entry is said");
        assert!(problem.message.contains("1 place"), "{}", problem.message);
        assert!(
            problem.message.contains("reading.toml.broken"),
            "{}",
            problem.message
        );
        // The file as it was is kept, and saves after don't touch the copy.
        let broken = dir.root().join("reading.toml.broken");
        assert_eq!(std::fs::read_to_string(&broken).unwrap(), text);
        save_reading(&dir, &reading).unwrap();
        assert_eq!(std::fs::read_to_string(&broken).unwrap(), text);
        let (again, none) = ReadingStore::load(&dir);
        assert!(none.is_none());
        assert_eq!(again, reading);
    }
}
