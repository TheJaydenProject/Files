//! An archive as a place (B-18, DESIGN 7.7 `zip://file|inner`): listing a folder inside
//! reads the archive's index and sends the entries directly in that folder.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use files_archive::{ArchiveEntry, ArchiveError, ArchiveIndex, When};
use files_core::{Address, ErrorCode, IpcError};
use files_win::{FILE_ATTRIBUTE_DIRECTORY, RawEntry};

use crate::{ListingEvent, Place, PlaceCaps};

/// How many archives' indexes stay read, so moving between folders inside one doesn't read
/// it again.
const KEPT: usize = 4;
const TICKS_PER_MINUTE: i64 = 60 * 10_000_000;

/// An archive's path, its size and time when it was read, and its index.
type Kept = (PathBuf, u64, Option<SystemTime>, Arc<ArchiveIndex>);

/// The indexes read last, newest first.
//
// SIMPLIFICATION: one store for the whole process, as an archive reads the same in every
// pane; KEPT bounds it, though one huge archive's index can still be large.
static INDEXES: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

/// `file`'s index: kept while the file is unchanged, read again otherwise. `password`
/// opens a 7z whose names are encrypted.
pub fn archive_index(
    file: &Path,
    password: Option<&str>,
) -> Result<Arc<ArchiveIndex>, ArchiveError> {
    archive_index_until(file, password, &|| false)
}

/// As `archive_index`, asking `stop` while it reads: a read stopped part way ends with
/// `Stopped` and keeps nothing.
pub fn archive_index_until(
    file: &Path,
    password: Option<&str>,
    stop: &dyn Fn() -> bool,
) -> Result<Arc<ArchiveIndex>, ArchiveError> {
    // In `\\?\` form, so an archive in `x.` is the one read, never `x`'s (B-19); kept
    // under that form, whichever form a caller gave.
    let verbatim = files_win::verbatim(file);
    let file = verbatim.as_path();
    let meta = std::fs::metadata(file)?;
    let (size, time) = (meta.len(), meta.modified().ok());
    let lock = || INDEXES.lock().unwrap_or_else(PoisonError::into_inner);
    {
        let mut kept = lock();
        if let Some(at) = kept
            .iter()
            .position(|(path, s, t, _)| path == file && *s == size && *t == time)
        {
            let item = kept.remove(at);
            let index = Arc::clone(&item.3);
            kept.insert(0, item);
            return Ok(index);
        }
    }
    let index = Arc::new(ArchiveIndex::open_with(file, password, stop)?);
    let mut kept = lock();
    kept.retain(|(path, ..)| path != file);
    kept.insert(0, (file.to_path_buf(), size, time, Arc::clone(&index)));
    kept.truncate(KEPT);
    Ok(index)
}

/// Archives of every format Files reads; `password` opens a 7z whose names are encrypted.
pub struct ArchivePlace {
    password: Option<String>,
}

impl ArchivePlace {
    pub fn new(password: Option<String>) -> ArchivePlace {
        ArchivePlace { password }
    }
}

impl Place for ArchivePlace {
    fn list(&self, at: &Address, cancel: &AtomicBool, on_event: &mut dyn FnMut(ListingEvent)) {
        let Address::Archive { file, inner } = at else {
            on_event(ListingEvent::Failed(IpcError::new(
                ErrorCode::Unsupported,
                "That isn't a place inside an archive.",
            )));
            return;
        };
        // Once a newer read takes over, this one stops reading and says nothing more.
        let is_cancelled = || cancel.load(Ordering::Relaxed);
        let file = Path::new(file);
        let index = match archive_index_until(file, self.password.as_deref(), &is_cancelled) {
            Ok(index) => index,
            Err(_) if is_cancelled() => return,
            Err(e) => {
                on_event(ListingEvent::Failed(error_of(file, e)));
                return;
            }
        };
        if is_cancelled() {
            return;
        }
        if !inner.is_empty() && !index.entries.iter().any(|e| e.is_dir && e.path == *inner) {
            on_event(ListingEvent::Failed(IpcError::new(
                ErrorCode::NotFound,
                format!("{inner} isn't in {}.", name_of(file)),
            )));
            return;
        }
        // A zip's times are its maker's clock: this PC's offset makes them UTC.
        //
        // SIMPLIFICATION: today's offset, so a zip made across a daylight-saving change
        // reads an hour off. Upgrade: the offset on each entry's own date.
        let offset = i64::from(files_win::utc_offset_minutes()) * TICKS_PER_MINUTE;
        let batch = index.children(inner).map(|e| raw_of(e, offset)).collect();
        on_event(ListingEvent::Batch(batch));
        on_event(ListingEvent::Done);
    }

    fn caps(&self, _at: &Address) -> PlaceCaps {
        // Read only (making archives is Task 6.5's), and an archive doesn't change under
        // a listing often enough to watch.
        PlaceCaps {
            writable: false,
            recycle_bin: false,
            watch: false,
        }
    }
}

/// An archive's entry as a listing's record; `offset` turns a zip's local time into UTC.
fn raw_of(entry: &ArchiveEntry, offset: i64) -> RawEntry {
    RawEntry {
        name: entry.name().encode_utf16().collect(),
        attributes: if entry.is_dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            0
        },
        size: entry.size,
        created: 0,
        modified: match entry.modified {
            When::Utc(ticks) => ticks,
            When::Local(ticks) => ticks - offset,
            When::Unknown => 0,
        },
        accessed: 0,
        file_id: 0,
        reparse_tag: 0,
    }
}

/// The archive's own name, for the words the pane shows.
fn name_of(file: &Path) -> String {
    file.file_name().map_or_else(
        || file.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// An archive's failure as the pane says it, naming the archive.
pub fn error_of(file: &Path, e: ArchiveError) -> IpcError {
    let name = name_of(file);
    match e {
        ArchiveError::NeedsPassword => IpcError::new(
            ErrorCode::NeedsPassword,
            format!("{name} needs a password."),
        ),
        ArchiveError::WrongPassword => IpcError::new(
            ErrorCode::NeedsPassword,
            format!("Wrong password for {name}."),
        ),
        ArchiveError::TooManyEntries(_) => IpcError::new(ErrorCode::TooBig, format!("{name} {e}.")),
        ArchiveError::Unsupported => IpcError::new(ErrorCode::Unsupported, format!("{name} {e}.")),
        ArchiveError::Corrupt(_) => IpcError::new(ErrorCode::Invalid, format!("{name} {e}.")),
        ArchiveError::NotFound => {
            IpcError::new(ErrorCode::NotFound, format!("That isn't in {name}."))
        }
        ArchiveError::Io(why) => {
            IpcError::new(ErrorCode::Internal, format!("{name} couldn't be read.")).with_detail(why)
        }
        // Already in full: which entry, and Windows' reason.
        ArchiveError::Unwritable(why) => IpcError::new(ErrorCode::AccessDenied, why),
        ArchiveError::Stopped => {
            IpcError::new(ErrorCode::Cancelled, format!("Reading {name} was stopped."))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use files_win::FILE_ATTRIBUTE_DIRECTORY;

    use super::*;

    /// A zip of readme.txt and docs\guide.md, without a folder entry for docs.
    fn zip_in(dir: &Path) -> String {
        let path = dir.join("t.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file("readme.txt", options).unwrap();
        writer.write_all(b"hello archive").unwrap();
        writer.start_file("docs/guide.md", options).unwrap();
        writer.write_all(b"# Guide\n").unwrap();
        writer.finish().unwrap();
        path.display().to_string()
    }

    /// Each entry as "name | dir or size", sorted, or the failure's words.
    fn listed(at: &Address) -> Result<Vec<String>, IpcError> {
        let mut entries = Vec::new();
        let mut failed = None;
        let mut done = false;
        ArchivePlace::new(None).list(at, &AtomicBool::new(false), &mut |event| match event {
            ListingEvent::Batch(batch) => entries.extend(batch.into_iter().map(|e| {
                let kind = if e.attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                    "folder".to_owned()
                } else {
                    format!("{} bytes, dated {}", e.size, e.modified > 0)
                };
                format!("{} | {kind}", String::from_utf16_lossy(&e.name))
            })),
            ListingEvent::Failed(e) => failed = Some(e),
            ListingEvent::Done => done = true,
            _ => {}
        });
        if let Some(e) = failed {
            return Err(e);
        }
        assert!(done, "a listing ends with Done");
        entries.sort();
        Ok(entries)
    }

    #[test]
    fn an_archive_lists_as_folders() {
        let d = tempfile::tempdir().unwrap();
        let file = zip_in(d.path());
        let at = |inner: &str| Address::Archive {
            file: file.clone(),
            inner: inner.to_owned(),
        };
        assert_eq!(
            listed(&at("")).unwrap(),
            ["docs | folder", "readme.txt | 13 bytes, dated true"]
        );
        assert_eq!(
            listed(&at("docs")).unwrap(),
            ["guide.md | 8 bytes, dated true"]
        );
        let missing = listed(&at("nope")).unwrap_err();
        assert_eq!(missing.code, ErrorCode::NotFound);
        // Read only, and nothing to watch.
        assert_eq!(
            ArchivePlace::new(None).caps(&at("")),
            PlaceCaps {
                writable: false,
                recycle_bin: false,
                watch: false
            }
        );
        assert!(crate::place_for(&at("")).is_some());
        // Not an archive at all.
        let text = d.path().join("plain.zip");
        std::fs::write(&text, "not a zip").unwrap();
        let refused = listed(&Address::Archive {
            file: text.display().to_string(),
            inner: String::new(),
        })
        .unwrap_err();
        assert_eq!(refused.code, ErrorCode::Unsupported);
        assert_eq!(
            refused.message,
            "plain.zip isn't an archive Files can open."
        );
    }

    #[test]
    fn an_archive_in_a_folder_ending_in_a_dot_is_the_one_listed() {
        // A pane's address names the archive by its plain path, which reaches x\t.zip for
        // x.\t.zip; the place reads it in `\\?\` form (B-19).
        let d = tempfile::tempdir().unwrap();
        let dot = std::path::PathBuf::from(format!(r"\\?\{}\x.", d.path().display()));
        std::fs::create_dir(&dot).unwrap();
        std::fs::create_dir(d.path().join("x")).unwrap();
        let real = zip_in(&dot);
        // The decoy holds another file.
        let decoy = d.path().join("x").join("t.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&decoy).unwrap());
        writer
            .start_file("decoy.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"decoy").unwrap();
        writer.finish().unwrap();
        assert!(real.starts_with(r"\\?\"));
        let plain = d.path().join("x.").join("t.zip").display().to_string();
        let names = listed(&Address::Archive {
            file: plain,
            inner: String::new(),
        })
        .unwrap();
        assert_eq!(
            names,
            ["docs | folder", "readme.txt | 13 bytes, dated true"]
        );
    }

    #[test]
    fn a_cancelled_listing_sends_nothing() {
        // A newer read for the pane took over: this one says nothing more, as a folder's
        // read doesn't.
        let d = tempfile::tempdir().unwrap();
        let file = zip_in(d.path());
        let mut events = 0;
        ArchivePlace::new(None).list(
            &Address::Archive {
                file,
                inner: String::new(),
            },
            &AtomicBool::new(true),
            &mut |_| events += 1,
        );
        assert_eq!(events, 0);
    }

    #[test]
    fn archive_errors_say_what_to_do() {
        let words = |e| error_of(Path::new(r"C:\x\a.7z"), e);
        let asked = words(files_archive::ArchiveError::NeedsPassword);
        assert_eq!(
            (asked.code, asked.message.as_str()),
            (ErrorCode::NeedsPassword, "a.7z needs a password.")
        );
        let wrong = words(files_archive::ArchiveError::WrongPassword);
        assert_eq!(
            (wrong.code, wrong.message.as_str()),
            (ErrorCode::NeedsPassword, "Wrong password for a.7z.")
        );
        let huge = words(files_archive::ArchiveError::TooManyEntries(2_000_000));
        assert_eq!(huge.code, ErrorCode::TooBig);
        assert_eq!(
            huge.message,
            "a.7z holds more than 1,000,000 entries, more than Files opens."
        );
    }
}
