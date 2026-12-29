//! Unpacking an archive into a folder (DESIGN Part II "Archives"): one pass over its
//! entries, each name made safe before anything is written, each file through a partial
//! file that takes its name only once it is whole.

use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::detect::{Magic, magic};
use crate::index::{
    clock_ticks, decoder, normalize, read_head, sevenz_error, sevenz_password, single_name,
    stream_format, tar_error, unix_ticks, zip_error,
};
use crate::{ArchiveError, UnsafePath, When, safe_join};

/// How much is read and written at a time, and so how often the caller hears of it.
const CHUNK: usize = 1 << 20;
/// What a file is called while it is written (DESIGN D-16), as copies are.
const PARTIAL: &str = ".files-partial";
const TICKS_PER_SECOND: i64 = 10_000_000;
const TICKS_PER_MINUTE: i64 = 60 * TICKS_PER_SECOND;
const FILETIME_TO_UNIX: i64 = 11_644_473_600;

/// One entry, as the archive stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Its name as stored ("docs/guide.md", "../x" too): what the safety check reads.
    pub stored: String,
    /// Its path inside, as the listing shows it ("docs\guide.md").
    pub path: String,
    pub is_dir: bool,
    /// Bytes once unpacked, as the archive says; more is refused as damage.
    pub size: u64,
    pub modified: When,
}

impl Item {
    fn new(stored: String, is_dir: bool, size: u64, modified: When) -> Self {
        Self {
            path: normalize(&stored),
            stored,
            is_dir,
            size: if is_dir { 0 } else { size },
            modified,
        }
    }
}

/// What to unpack, and where.
pub struct Unpacking<'a> {
    pub archive: &'a Path,
    pub password: Option<&'a str>,
    /// The folder the entries go in.
    pub target: &'a Path,
    /// The chosen entries' paths inside (as listed), a folder with all it holds; empty
    /// for the whole archive.
    pub only: &'a [String],
    /// The folder inside the archive the chosen entries are in, left off their names.
    pub base: &'a str,
    /// This PC's offset from UTC, for a zip's clock times.
    pub utc_offset_minutes: i32,
}

/// What the unpacking asks of its caller.
pub trait Unpack {
    type Error: From<ArchiveError>;
    /// Before anything is made for `item` at `at` (a safe path under the target): where
    /// to put it (a clash settled under another name), or None to leave it out.
    fn place(&mut self, item: &Item, at: &Path) -> Result<Option<PathBuf>, Self::Error>;
    /// `item` is left out: its name can't be made safe, or it is a link.
    fn refused(&mut self, item: &Item, why: UnsafePath);
    /// `bytes` more were written; an error (Stop) ends the unpacking there.
    fn wrote(&mut self, bytes: u64) -> Result<(), Self::Error>;
    /// `item` is whole in `partial`, a new file beside `at`: give it `at`'s name, never
    /// over a file that came there while it was written unless the person chose Replace.
    /// Where it landed, or None when it is left out after all (`partial` is then removed).
    fn put(
        &mut self,
        item: &Item,
        partial: &Path,
        at: &Path,
    ) -> Result<Option<PathBuf>, Self::Error>;
    /// `item` is in place at `at`.
    fn done(&mut self, item: &Item, at: &Path);
}

/// Unpacks `job.archive` into `job.target`, asking `hooks` along the way. A whole
/// archive's entries are judged by their names as stored, so one that climbs out (`..`),
/// starts at a root, a drive or a device is left out; chosen entries are named as the
/// listing shows them, from their folder inside. Links aren't made.
pub fn unpack<U: Unpack>(job: &Unpacking<'_>, hooks: &mut U) -> Result<(), U::Error> {
    let mut run = Run {
        job,
        hooks,
        buffer: vec![0; CHUNK],
    };
    match magic(&read_head(job.archive)?) {
        Some(Magic::Zip) => run.zip(),
        Some(Magic::SevenZ) => run.sevenz(),
        Some(Magic::Tar) => run.tar(File::open(job.archive).map_err(ArchiveError::from)?),
        Some(stream @ (Magic::Gz | Magic::Xz | Magic::Zst | Magic::Bz2)) => {
            let (_, single) = stream_format(job.archive, stream)?;
            let data = decoder(job.archive, stream)?;
            if single {
                run.single(data)
            } else {
                run.tar(data)
            }
        }
        Some(Magic::Rar) | None => Err(ArchiveError::Unsupported.into()),
    }
}

struct Run<'a, U: Unpack> {
    job: &'a Unpacking<'a>,
    hooks: &'a mut U,
    buffer: Vec<u8>,
}

impl<U: Unpack> Run<'_, U> {
    /// The name `item` is unpacked under; None when it isn't among the chosen.
    fn name_of(&self, item: &Item) -> Option<String> {
        if self.job.only.is_empty() {
            return Some(item.stored.clone());
        }
        let is_chosen = self.job.only.iter().any(|chosen| {
            item.path == *chosen
                || item
                    .path
                    .strip_prefix(chosen.as_str())
                    .is_some_and(|rest| rest.starts_with('\\'))
        });
        if !is_chosen {
            return None;
        }
        let base = self.job.base;
        let name = if base.is_empty() {
            item.path.as_str()
        } else {
            item.path
                .strip_prefix(base)
                .and_then(|rest| rest.strip_prefix('\\'))
                .unwrap_or(&item.path)
        };
        Some(name.to_owned())
    }

    /// Where `item` goes; None when it is left out: not chosen, refused, or as the
    /// caller says.
    fn place(&mut self, item: &Item) -> Result<Option<PathBuf>, U::Error> {
        let Some(name) = self.name_of(item) else {
            return Ok(None);
        };
        match safe_join(self.job.target, &name) {
            Ok(at) => self.hooks.place(item, &at),
            Err(why) => {
                self.hooks.refused(item, why);
                Ok(None)
            }
        }
    }

    /// A link, chosen or in a whole archive, is left out and said so.
    fn link(&mut self, item: &Item) {
        if self.name_of(item).is_some() {
            self.hooks.refused(item, UnsafePath::Link);
        }
    }

    // SIMPLIFICATION: a folder keeps the time it was made; only files take the archive's.
    // Upgrade: set each folder's time once everything inside it is written.
    fn folder(&mut self, item: &Item, at: &Path) -> Result<(), U::Error> {
        fs::create_dir_all(at).map_err(|e| unwritable(item, &e))?;
        self.hooks.done(item, at);
        Ok(())
    }

    /// Writes `item`'s data through a partial file of its own, which the caller gives
    /// `at`'s name once whole.
    fn file(
        &mut self,
        item: &Item,
        at: &Path,
        data: &mut dyn Read,
        read_error: &dyn Fn(io::Error) -> ArchiveError,
    ) -> Result<(), U::Error> {
        if let Some(folder) = at.parent() {
            fs::create_dir_all(folder).map_err(|e| unwritable(item, &e))?;
        }
        let (partial, mut out) = new_partial(at).map_err(|e| unwritable(item, &e))?;
        let written = self.write(item, &mut out, data, read_error);
        drop(out);
        if let Err(e) = written {
            let _ = fs::remove_file(&partial);
            return Err(e);
        }
        match self.hooks.put(item, &partial, at) {
            Ok(Some(landed)) => {
                self.hooks.done(item, &landed);
                Ok(())
            }
            Ok(None) => {
                let _ = fs::remove_file(&partial);
                Ok(())
            }
            Err(e) => {
                let _ = fs::remove_file(&partial);
                Err(e)
            }
        }
    }

    fn write(
        &mut self,
        item: &Item,
        out: &mut File,
        data: &mut dyn Read,
        read_error: &dyn Fn(io::Error) -> ArchiveError,
    ) -> Result<(), U::Error> {
        let mut written = 0u64;
        loop {
            let n = match data.read(&mut self.buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(read_error(e).into()),
            };
            written += n as u64;
            // An entry that unpacks past the size it gave is a zip bomb's trick.
            if written > item.size {
                return Err(ArchiveError::Corrupt(format!(
                    "“{}” holds more than it says",
                    item.path
                ))
                .into());
            }
            out.write_all(&self.buffer[..n])
                .map_err(|e| unwritable(item, &e))?;
            self.hooks.wrote(n as u64)?;
        }
        if let Some(time) = system_time(item.modified, self.job.utc_offset_minutes) {
            // A file that keeps today's time is still whole.
            let _ = out.set_modified(time);
        }
        Ok(())
    }

    fn zip(&mut self) -> Result<(), U::Error> {
        let file = File::open(self.job.archive).map_err(ArchiveError::from)?;
        let mut archive = zip::ZipArchive::new(BufReader::new(file)).map_err(zip_error)?;
        let has_password = self.job.password.is_some();
        for i in 0..archive.len() {
            let (item, is_link) = {
                let raw = archive.by_index_raw(i).map_err(zip_error)?;
                let modified = raw.last_modified().map_or(When::Unknown, |t| {
                    When::Local(clock_ticks(
                        i64::from(t.year()),
                        i64::from(t.month()),
                        i64::from(t.day()),
                        i64::from(t.hour()),
                        i64::from(t.minute()),
                        i64::from(t.second()),
                    ))
                });
                let stored = raw.name().map_err(zip_error)?.into_owned();
                (
                    Item::new(stored, raw.is_dir(), raw.size(), modified),
                    raw.is_symlink(),
                )
            };
            if is_link {
                self.link(&item);
                continue;
            }
            let Some(at) = self.place(&item)? else {
                continue;
            };
            if item.is_dir {
                self.folder(&item, &at)?;
                continue;
            }
            let mut data = match self.job.password {
                Some(password) => archive.by_index_decrypt(i, password.as_bytes()),
                None => archive.by_index(i),
            }
            .map_err(zip_error)?;
            self.file(&item, &at, &mut data, &|e| zip_read_error(e, has_password))?;
        }
        Ok(())
    }

    fn sevenz(&mut self) -> Result<(), U::Error> {
        let has_password = self.job.password.is_some();
        let file = File::open(self.job.archive).map_err(ArchiveError::from)?;
        let mut reader = sevenz_rust2::ArchiveReader::new(
            BufReader::new(file),
            sevenz_password(self.job.password),
        )
        .map_err(|e| sevenz_error(e, has_password))?;
        // The caller's own stop (Stop, a clash it couldn't settle) leaves through here.
        let mut stopped: Option<U::Error> = None;
        let walked = reader.for_each_entries_with_decision(|entry, data| {
            let modified = if entry.has_last_modified_date {
                i64::try_from(u64::from(entry.last_modified_date)).map_or(When::Unknown, When::Utc)
            } else {
                When::Unknown
            };
            let item = Item::new(entry.name.clone(), entry.is_directory, entry.size, modified);
            let step = match self.place(&item) {
                Ok(None) => Ok(()),
                Ok(Some(at)) if item.is_dir => self.folder(&item, &at),
                Ok(Some(at)) => {
                    self.file(&item, &at, data, &|e| sevenz_read_error(e, has_password))
                }
                Err(e) => Err(e),
            };
            match step {
                Ok(()) => Ok(sevenz_rust2::EntryDecision::Continue),
                Err(e) => {
                    stopped = Some(e);
                    Ok(sevenz_rust2::EntryDecision::Stop)
                }
            }
        });
        if let Some(e) = stopped {
            return Err(e);
        }
        walked.map_err(|e| match e {
            // Without a password, an encrypted block can't be read at all.
            sevenz_rust2::Error::MaybeBadPassword(_) | sevenz_rust2::Error::PasswordRequired
                if !has_password =>
            {
                ArchiveError::NeedsPassword.into()
            }
            other => sevenz_error(other, has_password).into(),
        })
    }

    fn tar(&mut self, reader: impl Read) -> Result<(), U::Error> {
        let mut archive = tar::Archive::new(reader);
        for entry in archive.entries().map_err(tar_error)? {
            let mut entry = entry.map_err(tar_error)?;
            let kind = entry.header().entry_type();
            let modified = entry
                .header()
                .mtime()
                .ok()
                .and_then(|secs| i64::try_from(secs).ok())
                .map_or(When::Unknown, |secs| When::Utc(unix_ticks(secs)));
            let stored = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
            let item = Item::new(stored, kind.is_dir(), entry.size(), modified);
            if item.path.is_empty() {
                continue;
            }
            if !(kind.is_file() || kind.is_dir()) {
                self.link(&item);
                continue;
            }
            let Some(at) = self.place(&item)? else {
                continue;
            };
            if item.is_dir {
                self.folder(&item, &at)?;
            } else {
                self.file(&item, &at, &mut entry, &|e| tar_error(e))?;
            }
        }
        Ok(())
    }

    /// A file compressed on its own: one entry, named for the archive.
    fn single(&mut self, mut data: Box<dyn Read>) -> Result<(), U::Error> {
        let modified = fs::metadata(self.job.archive)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .and_then(|since| i64::try_from(since.as_secs()).ok())
            .map_or(When::Unknown, |secs| When::Utc(unix_ticks(secs)));
        // Such a stream stores no size to hold it to; the index learns it by unpacking.
        let item = Item::new(single_name(self.job.archive), false, u64::MAX, modified);
        let Some(at) = self.place(&item)? else {
            return Ok(());
        };
        self.file(&item, &at, &mut data, &|e| {
            ArchiveError::Corrupt(e.to_string())
        })
    }
}

/// Whether `password` opens the archive at `path`, so extraction can ask for it before
/// anything is written: Ok when nothing in it is encrypted.
///
/// A 7z whose names are encrypted is checked by listing it; otherwise the first encrypted
/// entry is opened and its first bytes read, never all of it.
pub fn check_password(path: &Path, password: Option<&str>) -> Result<(), ArchiveError> {
    /// Enough of an entry to tell a wrong password, without unpacking a big one.
    const PROBE: u64 = 64 * 1024;
    let has_password = password.is_some();
    match magic(&read_head(path)?) {
        Some(Magic::Zip) => {
            let mut archive =
                zip::ZipArchive::new(BufReader::new(File::open(path)?)).map_err(zip_error)?;
            let first = (0..archive.len()).find(|&i| {
                archive
                    .by_index_raw(i)
                    .is_ok_and(|raw| raw.encrypted() && !raw.is_dir())
            });
            let Some(at) = first else {
                return Ok(());
            };
            let Some(password) = password else {
                return Err(ArchiveError::NeedsPassword);
            };
            let entry = archive
                .by_index_decrypt(at, password.as_bytes())
                .map_err(zip_error)?;
            io::copy(&mut entry.take(PROBE), &mut io::sink())
                .map(|_| ())
                .map_err(|e| zip_read_error(e, true))
        }
        Some(Magic::SevenZ) => {
            let listed = sevenz_rust2::Archive::read(
                &mut BufReader::new(File::open(path)?),
                &sevenz_password(password),
            )
            .map_err(|e| sevenz_error(e, has_password))?;
            let is_encrypted = (0..listed.files.len()).any(|i| listed.is_file_encrypted(i));
            if !is_encrypted {
                return Ok(());
            }
            if !has_password {
                return Err(ArchiveError::NeedsPassword);
            }
            let mut reader = sevenz_rust2::ArchiveReader::new(
                BufReader::new(File::open(path)?),
                sevenz_password(password),
            )
            .map_err(|e| sevenz_error(e, true))?;
            // The first entry with data: its block is decrypted with the password.
            let mut probed: Option<Result<(), ArchiveError>> = None;
            let walked = reader.for_each_entries_with_decision(|entry, data| {
                if !entry.has_stream {
                    return Ok(sevenz_rust2::EntryDecision::Continue);
                }
                probed = Some(
                    io::copy(&mut data.take(PROBE), &mut io::sink())
                        .map(|_| ())
                        .map_err(|e| sevenz_read_error(e, true)),
                );
                Ok(sevenz_rust2::EntryDecision::Stop)
            });
            match probed {
                Some(result) => result,
                None => walked.map_err(|e| sevenz_error(e, true)),
            }
        }
        // Tar and single streams can't be encrypted.
        _ => Ok(()),
    }
}

/// A zip read that failed: an AES entry checks its password again at its end.
fn zip_read_error(e: io::Error, has_password: bool) -> ArchiveError {
    if has_password && e.kind() == io::ErrorKind::InvalidData {
        ArchiveError::WrongPassword
    } else {
        ArchiveError::Corrupt(e.to_string())
    }
}

/// A 7z read that failed partway through an encrypted block: most likely the password.
fn sevenz_read_error(e: io::Error, has_password: bool) -> ArchiveError {
    if has_password {
        ArchiveError::WrongPassword
    } else {
        ArchiveError::Corrupt(e.to_string())
    }
}

fn unwritable(item: &Item, e: &io::Error) -> ArchiveError {
    item.unwritable(e)
}

impl Item {
    /// Its failure to be written, naming it as the listing does.
    pub fn unwritable(&self, e: &io::Error) -> ArchiveError {
        ArchiveError::Unwritable(format!("“{}” couldn't be written: {e}", self.path))
    }
}

/// How many partial names one entry tries before it gives up.
const PARTIAL_TRIES: u32 = 100;

/// A new partial file for `at`, never one that is there already: `name.files-partial`,
/// else `name (2).files-partial` and on, when another extraction into the same folder,
/// or an entry of that very name, holds it.
fn new_partial(at: &Path) -> io::Result<(PathBuf, File)> {
    for n in 1..=PARTIAL_TRIES {
        let partial = partial_of(at, n);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)
        {
            Ok(file) => return Ok((partial, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// `at` while it is written, the `n`th try: `name.files-partial`, then `name
/// (2).files-partial`; the name shortened when the whole would pass the 255 characters
/// Windows allows in a name.
fn partial_of(at: &Path, n: u32) -> PathBuf {
    let name = at.file_name().unwrap_or_default().to_string_lossy();
    let suffix = if n > 1 {
        format!(" ({n}){PARTIAL}")
    } else {
        PARTIAL.to_owned()
    };
    let room = 255 - suffix.len();
    let mut kept = String::new();
    let mut units = 0;
    for c in name.chars() {
        units += c.len_utf16();
        if units > room {
            break;
        }
        kept.push(c);
    }
    at.with_file_name(format!("{kept}{suffix}"))
}

/// An entry's time as the file's; a zip's clock time counts as this PC's.
fn system_time(when: When, utc_offset_minutes: i32) -> Option<SystemTime> {
    let ticks = match when {
        When::Unknown => return None,
        When::Utc(ticks) => ticks,
        When::Local(ticks) => ticks - i64::from(utc_offset_minutes) * TICKS_PER_MINUTE,
    };
    let since_unix = ticks - FILETIME_TO_UNIX * TICKS_PER_SECOND;
    let span = Duration::from_nanos(since_unix.unsigned_abs().checked_mul(100)?);
    if since_unix >= 0 {
        UNIX_EPOCH.checked_add(span)
    } else {
        UNIX_EPOCH.checked_sub(span)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    /// Takes every entry where it asks, counting what it is told.
    #[derive(Default)]
    struct Taker {
        bytes: u64,
        done: Vec<String>,
    }

    impl Unpack for Taker {
        type Error = ArchiveError;
        fn place(&mut self, _item: &Item, at: &Path) -> Result<Option<PathBuf>, ArchiveError> {
            Ok(Some(at.to_path_buf()))
        }
        fn refused(&mut self, item: &Item, why: UnsafePath) {
            panic!("{} was refused: {why}", item.stored);
        }
        fn wrote(&mut self, bytes: u64) -> Result<(), ArchiveError> {
            self.bytes += bytes;
            Ok(())
        }
        fn put(
            &mut self,
            item: &Item,
            partial: &Path,
            at: &Path,
        ) -> Result<Option<PathBuf>, ArchiveError> {
            fs::rename(partial, at).map_err(|e| item.unwritable(&e))?;
            Ok(Some(at.to_path_buf()))
        }
        fn done(&mut self, item: &Item, _at: &Path) {
            self.done.push(item.path.clone());
        }
    }

    fn unpacked(
        archive: &Path,
        password: Option<&str>,
        target: &Path,
        only: &[String],
        base: &str,
    ) -> Result<Taker, ArchiveError> {
        let mut taker = Taker::default();
        unpack(
            &Unpacking {
                archive,
                password,
                target,
                only,
                base,
                utc_offset_minutes: 0,
            },
            &mut taker,
        )?;
        Ok(taker)
    }

    /// Every file under `dir` with its bytes, by its path from `dir`.
    fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut found = Vec::new();
        let mut folders = vec![dir.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    let rel = path.strip_prefix(dir).unwrap().display().to_string();
                    found.push((rel, fs::read(&path).unwrap()));
                }
            }
        }
        found.sort();
        found
    }

    fn tree() -> Vec<(String, Vec<u8>)> {
        vec![
            (r"docs\deep\data.bin".to_owned(), vec![0, 1, 2, 3, 4]),
            (r"docs\guide.md".to_owned(), b"# Guide\n".to_vec()),
            ("readme.txt".to_owned(), b"hello archive".to_vec()),
        ]
    }

    #[test]
    fn every_format_unpacks_its_whole_tree_with_its_times() {
        let d = tempfile::tempdir().unwrap();
        let tar = fixtures::tar_bytes();
        let archives = [
            ("t.zip", fixtures::zip_bytes(None)),
            ("t.7z", fixtures::sevenz_bytes(None, false)),
            ("t.tar", tar.clone()),
            ("t.tar.gz", fixtures::gz(&tar)),
            ("t.tar.xz", fixtures::xz(&tar)),
            ("t.tar.zst", fixtures::zst(&tar)),
            ("t.tar.bz2", fixtures::bz2(&tar)),
        ];
        for (name, bytes) in archives {
            let archive = fixtures::write(d.path(), name, &bytes);
            let target = d.path().join(format!("out-{name}"));
            let taker = unpacked(&archive, None, &target, &[], "")
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(files(&target), tree(), "{name}");
            assert_eq!(taker.bytes, 26, "{name}");
            // Each file keeps the time the archive gives it: 1 June 2026, 10:30.
            let modified = fs::metadata(target.join("readme.txt"))
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs();
            assert_eq!(modified, 1_780_309_800, "{name}");
            // Nothing half-written is left beside them.
            assert!(
                !files(&target).iter().any(|(p, _)| p.ends_with(PARTIAL)),
                "{name}"
            );
        }
        let single = fixtures::write(d.path(), "notes.txt.gz", &fixtures::gz(b"some notes"));
        let target = d.path().join("out-single");
        unpacked(&single, None, &target, &[], "").unwrap();
        assert_eq!(
            files(&target),
            [("notes.txt".to_owned(), b"some notes".to_vec())]
        );
    }

    #[test]
    fn chosen_entries_unpack_from_their_folder_inside() {
        let d = tempfile::tempdir().unwrap();
        let archive = fixtures::write(d.path(), "t.zip", &fixtures::zip_bytes(None));
        // Inside docs: guide.md and the deep folder, named from docs.
        let target = d.path().join("chosen");
        let only = [r"docs\guide.md".to_owned(), r"docs\deep".to_owned()];
        let taker = unpacked(&archive, None, &target, &only, "docs").unwrap();
        assert_eq!(
            files(&target),
            [
                (r"deep\data.bin".to_owned(), vec![0, 1, 2, 3, 4]),
                ("guide.md".to_owned(), b"# Guide\n".to_vec()),
            ]
        );
        assert_eq!(taker.bytes, 13);
        // A folder chosen at the top takes all it holds, and nothing named like it.
        let target = d.path().join("top");
        unpacked(&archive, None, &target, &["docs".to_owned()], "").unwrap();
        assert_eq!(files(&target), tree()[..2]);
    }

    #[test]
    fn an_encrypted_archive_needs_its_password() {
        let d = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            ("aes.zip", fixtures::zip_bytes(Some("right"))),
            ("aes.7z", fixtures::sevenz_bytes(Some("right"), false)),
        ] {
            let archive = fixtures::write(d.path(), name, &bytes);
            let out = |n: &str| d.path().join(format!("{name}-{n}"));
            assert_eq!(
                unpacked(&archive, None, &out("none"), &[], "").err(),
                Some(ArchiveError::NeedsPassword),
                "{name}"
            );
            assert_eq!(
                unpacked(&archive, Some("wrong"), &out("wrong"), &[], "").err(),
                Some(ArchiveError::WrongPassword),
                "{name}"
            );
            unpacked(&archive, Some("right"), &out("right"), &[], "").unwrap();
            assert_eq!(files(&out("right")), tree(), "{name}");
        }
    }

    #[test]
    fn a_password_is_checked_before_anything_is_written() {
        let d = tempfile::tempdir().unwrap();
        // Nothing encrypted: no password asked for, whatever is kept.
        let plain = fixtures::write(d.path(), "plain.zip", &fixtures::zip_bytes(None));
        let tar = fixtures::write(d.path(), "t.tar", &fixtures::tar_bytes());
        for archive in [&plain, &tar] {
            assert_eq!(check_password(archive, None), Ok(()));
            assert_eq!(check_password(archive, Some("anything")), Ok(()));
        }
        for (name, bytes) in [
            ("aes.zip", fixtures::zip_bytes(Some("right"))),
            ("aes.7z", fixtures::sevenz_bytes(Some("right"), false)),
            ("hidden.7z", fixtures::sevenz_bytes(Some("right"), true)),
        ] {
            let archive = fixtures::write(d.path(), name, &bytes);
            assert_eq!(
                check_password(&archive, None),
                Err(ArchiveError::NeedsPassword),
                "{name}"
            );
            assert_eq!(
                check_password(&archive, Some("wrong")),
                Err(ArchiveError::WrongPassword),
                "{name}"
            );
            assert_eq!(check_password(&archive, Some("right")), Ok(()), "{name}");
        }
    }

    /// Gives more bytes than any entry it stands in for says it holds.
    struct Endless;

    impl Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            buf.fill(0);
            Ok(buf.len())
        }
    }

    #[test]
    fn an_entry_that_holds_more_than_it_says_is_stopped_and_left_out() {
        let d = tempfile::tempdir().unwrap();
        let job = Unpacking {
            archive: Path::new("unused.zip"),
            password: None,
            target: d.path(),
            only: &[],
            base: "",
            utc_offset_minutes: 0,
        };
        let mut taker = Taker::default();
        let mut run = Run {
            job: &job,
            hooks: &mut taker,
            buffer: vec![0; 64],
        };
        let item = Item::new("small.bin".to_owned(), false, 100, When::Unknown);
        let at = d.path().join("small.bin");
        let refused = run
            .file(&item, &at, &mut Endless, &|e| {
                ArchiveError::Corrupt(e.to_string())
            })
            .unwrap_err();
        assert_eq!(
            refused,
            ArchiveError::Corrupt("“small.bin” holds more than it says".to_owned())
        );
        // It stopped at the first chunk past its size, and left nothing behind.
        assert_eq!(taker.bytes, 64);
        assert!(fs::read_dir(d.path()).unwrap().next().is_none());
    }
}
