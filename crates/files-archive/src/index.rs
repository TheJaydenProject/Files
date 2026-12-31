//! An archive's index: every entry with its path inside, size and time, the folders its
//! paths imply included, and reading one entry back out.

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

use crate::detect::{Magic, magic};
use crate::{ArchiveError, MAX_ENTRIES};

/// Seconds from 1601 (FILETIME's start) to 1970.
const FILETIME_TO_UNIX: i64 = 11_644_473_600;
const TICKS_PER_SECOND: i64 = 10_000_000;

/// What kind of archive a file is, as its content says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Zip,
    SevenZ,
    Tar,
    TarGz,
    TarXz,
    TarZst,
    TarBz2,
    /// One file, compressed on its own.
    Gz,
    Xz,
    Zst,
    Bz2,
}

/// When an entry last changed, as FILETIME ticks (100 ns since 1601).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Unknown,
    Utc(i64),
    /// A zip's local clock time, with no zone: the reader adds this PC's offset.
    Local(i64),
}

/// Minutes the local clock is ahead of UTC at a moment (milliseconds since 1970, UTC):
/// the app gives `files_win::utc_offset_minutes_at`, tests a zone of their own.
pub type OffsetAt = fn(i64) -> i32;

const TICKS_PER_MINUTE: i64 = 60 * TICKS_PER_SECOND;

impl When {
    /// The moment in UTC ticks; None when unknown. A zip's clock time is read with the
    /// offset this PC's zone has on that date, so a summer time stays a summer time when
    /// read in winter.
    pub fn utc_ticks(self, offset_at: OffsetAt) -> Option<i64> {
        match self {
            When::Unknown => None,
            When::Utc(ticks) => Some(ticks),
            When::Local(ticks) => Some(local_to_utc(ticks, offset_at)),
        }
    }
}

/// A clock time as UTC, with the offset of the moment it names. The moment isn't known
/// until the offset is, so the offset is looked up twice: first as if the clock time were
/// UTC, then at the moment that gives; an hour the clocks skip or repeat still lands
/// within that hour.
fn local_to_utc(local_ticks: i64, offset_at: OffsetAt) -> i64 {
    let ms_of = |ticks: i64| ticks / 10_000 - FILETIME_TO_UNIX * 1000;
    let first = local_ticks - i64::from(offset_at(ms_of(local_ticks))) * TICKS_PER_MINUTE;
    local_ticks - i64::from(offset_at(ms_of(first))) * TICKS_PER_MINUTE
}

/// One file or folder inside an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntry {
    /// Its path inside, folders joined by `\` ("docs\guide.md").
    pub path: String,
    pub is_dir: bool,
    /// Bytes once unpacked; 0 for a folder.
    pub size: u64,
    pub modified: When,
    /// Its contents need a password to read.
    pub encrypted: bool,
}

impl ArchiveEntry {
    /// Its last path part: the name a listing shows.
    pub fn name(&self) -> &str {
        self.path.rsplit('\\').next().unwrap_or(&self.path)
    }
}

/// An archive's entries, as listed when it was opened.
#[derive(Debug, Clone)]
pub struct ArchiveIndex {
    pub format: Format,
    pub entries: Vec<ArchiveEntry>,
    path: PathBuf,
}

impl ArchiveIndex {
    /// Lists the archive at `path`; `password` opens a 7z whose names are encrypted.
    pub fn open(path: &Path, password: Option<&str>) -> Result<ArchiveIndex, ArchiveError> {
        ArchiveIndex::open_with(path, password, &|| false)
    }

    /// As `open`, asking `stop` as it goes: once it says so, the read ends where it is
    /// with `Stopped` (a .tar.gz is unpacked to be listed, which can take minutes).
    pub fn open_with(
        path: &Path,
        password: Option<&str>,
        stop: &dyn Fn() -> bool,
    ) -> Result<ArchiveIndex, ArchiveError> {
        ArchiveIndex::open_limited_with(path, password, MAX_ENTRIES, stop)
    }

    /// As `open`, refusing more than `max` entries.
    pub fn open_limited(
        path: &Path,
        password: Option<&str>,
        max: u64,
    ) -> Result<ArchiveIndex, ArchiveError> {
        ArchiveIndex::open_limited_with(path, password, max, &|| false)
    }

    fn open_limited_with(
        path: &Path,
        password: Option<&str>,
        max: u64,
        stop: &dyn Fn() -> bool,
    ) -> Result<ArchiveIndex, ArchiveError> {
        let (format, entries) = match magic(&read_head(path)?) {
            Some(Magic::Zip) => (Format::Zip, zip_entries(path, max, stop)?),
            Some(Magic::SevenZ) => (Format::SevenZ, sevenz_entries(path, password, max)?),
            Some(Magic::Tar) => (Format::Tar, tar_file_entries(File::open(path)?, max, stop)?),
            Some(stream @ (Magic::Gz | Magic::Xz | Magic::Zst | Magic::Bz2)) => {
                let (format, single) = stream_format(path, stream)?;
                let entries = if single {
                    vec![single_entry(path, decoder(path, stream)?, stop)?]
                } else {
                    tar_entries(decoder(path, stream)?, max, stop)?
                };
                (format, entries)
            }
            Some(Magic::Rar) | None => return Err(ArchiveError::Unsupported),
        };
        Ok(ArchiveIndex {
            format,
            entries: with_folders(entries),
            path: path.to_path_buf(),
        })
    }

    /// The entries directly in `folder` (a path inside; "" is the top).
    pub fn children<'a>(&'a self, folder: &'a str) -> impl Iterator<Item = &'a ArchiveEntry> {
        self.entries
            .iter()
            .filter(move |e| parent_of(&e.path) == folder)
    }

    /// Writes entry `inner`'s contents to `out`; the bytes written. `password` reads an
    /// encrypted one.
    pub fn extract_entry(
        &self,
        inner: &str,
        password: Option<&str>,
        out: &mut dyn Write,
    ) -> Result<u64, ArchiveError> {
        if !self.entries.iter().any(|e| e.path == inner && !e.is_dir) {
            return Err(ArchiveError::NotFound);
        }
        let path = &self.path;
        match self.format {
            Format::Zip => zip_extract(path, inner, password, out),
            Format::SevenZ => sevenz_extract(path, inner, password, out),
            Format::Tar => tar_extract(File::open(path)?, inner, out),
            Format::TarGz => tar_extract(decoder(path, Magic::Gz)?, inner, out),
            Format::TarXz => tar_extract(decoder(path, Magic::Xz)?, inner, out),
            Format::TarZst => tar_extract(decoder(path, Magic::Zst)?, inner, out),
            Format::TarBz2 => tar_extract(decoder(path, Magic::Bz2)?, inner, out),
            Format::Gz => copy(decoder(path, Magic::Gz)?, out),
            Format::Xz => copy(decoder(path, Magic::Xz)?, out),
            Format::Zst => copy(decoder(path, Magic::Zst)?, out),
            Format::Bz2 => copy(decoder(path, Magic::Bz2)?, out),
        }
    }
}

/// The folder a path inside is in ("" at the top).
fn parent_of(path: &str) -> &str {
    path.rsplit_once('\\').map_or("", |(parent, _)| parent)
}

/// A name as stored ("docs/guide.md", "./a\b/") as a path inside: parts joined by `\`,
/// with empty and "." parts dropped. ".." stays a name here; extraction refuses it.
pub(crate) fn normalize(name: &str) -> String {
    name.split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>()
        .join("\\")
}

/// `entries`, with the folders their paths imply that the archive doesn't name, and
/// without entries whose path is empty (a tar's "./").
fn with_folders(entries: Vec<ArchiveEntry>) -> Vec<ArchiveEntry> {
    let mut entries: Vec<ArchiveEntry> =
        entries.into_iter().filter(|e| !e.path.is_empty()).collect();
    let mut known: HashSet<String> = entries
        .iter()
        .filter(|e| e.is_dir)
        .map(|e| e.path.to_lowercase())
        .collect();
    let mut implied = Vec::new();
    for entry in &entries {
        let mut folder = parent_of(&entry.path);
        while !folder.is_empty() && known.insert(folder.to_lowercase()) {
            implied.push(ArchiveEntry {
                path: folder.to_owned(),
                is_dir: true,
                size: 0,
                modified: When::Unknown,
                encrypted: false,
            });
            folder = parent_of(folder);
        }
    }
    entries.extend(implied);
    entries
}

/// A file's first 512 bytes, or all of a shorter one.
pub(crate) fn read_head(path: &Path) -> Result<Vec<u8>, ArchiveError> {
    let mut head = Vec::with_capacity(512);
    File::open(path)?.take(512).read_to_end(&mut head)?;
    Ok(head)
}

/// A compressed stream's reader, which unpacks as it is read.
pub(crate) fn decoder(path: &Path, stream: Magic) -> Result<Box<dyn Read>, ArchiveError> {
    let file = BufReader::new(File::open(path)?);
    Ok(match stream {
        Magic::Gz => Box::new(flate2::read::MultiGzDecoder::new(file)),
        Magic::Xz => Box::new(lzma_rust2::XzReader::new(file, true)),
        Magic::Zst => Box::new(
            ruzstd::decoding::StreamingDecoder::new(file)
                .map_err(|e| ArchiveError::Corrupt(e.to_string()))?,
        ),
        Magic::Bz2 => Box::new(bzip2::read::MultiBzDecoder::new(file)),
        _ => return Err(ArchiveError::Unsupported),
    })
}

/// Whether a compressed stream holds a tar (its unpacked start says "ustar"), and so its
/// format; `true` beside the format when it is one file on its own.
pub(crate) fn stream_format(path: &Path, stream: Magic) -> Result<(Format, bool), ArchiveError> {
    let mut head = Vec::with_capacity(512);
    decoder(path, stream)?
        .take(512)
        .read_to_end(&mut head)
        .map_err(|e| ArchiveError::Corrupt(e.to_string()))?;
    let is_tar = magic(&head) == Some(Magic::Tar);
    let format = match (stream, is_tar) {
        (Magic::Gz, true) => Format::TarGz,
        (Magic::Xz, true) => Format::TarXz,
        (Magic::Zst, true) => Format::TarZst,
        (Magic::Bz2, true) => Format::TarBz2,
        (Magic::Gz, false) => Format::Gz,
        (Magic::Xz, false) => Format::Xz,
        (Magic::Zst, false) => Format::Zst,
        (_, false) => Format::Bz2,
        (_, true) => return Err(ArchiveError::Unsupported),
    };
    Ok((format, !is_tar))
}

/// A file compressed on its own, as the one entry of its folder: named for the archive
/// without its compression ending, with the archive's time.
//
// SIMPLIFICATION: the stream is unpacked to its end to learn the size, so listing a big
// .log.gz takes as long as unpacking it (a stop ends it). Upgrade: gzip's and xz's own
// size records.
fn single_entry(
    path: &Path,
    stream: Box<dyn Read>,
    stop: &dyn Fn() -> bool,
) -> Result<ArchiveEntry, ArchiveError> {
    let mut stream = Stoppable::new(stream, stop);
    let size = std::io::copy(&mut stream, &mut std::io::sink()).map_err(|e| {
        if stop() {
            ArchiveError::Stopped
        } else {
            ArchiveError::Corrupt(e.to_string())
        }
    })?;
    let modified = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|since| i64::try_from(since.as_secs()).ok())
        .map_or(When::Unknown, |secs| When::Utc(unix_ticks(secs)));
    Ok(ArchiveEntry {
        path: single_name(path),
        is_dir: false,
        size,
        modified,
        encrypted: false,
    })
}

/// "notes.txt.gz" holds "notes.txt"; a name without a compression ending loses its last
/// extension ("x.bin" holds "x").
pub(crate) fn single_name(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let lower = name.to_lowercase();
    for ending in [".gz", ".xz", ".zst", ".bz2"] {
        if lower.len() > ending.len() && lower.ends_with(ending) {
            return name[..name.len() - ending.len()].to_owned();
        }
    }
    Path::new(&name)
        .file_stem()
        .map_or(name.clone(), |stem| stem.to_string_lossy().into_owned())
}

fn copy(mut from: Box<dyn Read>, out: &mut dyn Write) -> Result<u64, ArchiveError> {
    std::io::copy(&mut from, out).map_err(|e| ArchiveError::Corrupt(e.to_string()))
}

/// FILETIME ticks of Unix seconds.
pub(crate) fn unix_ticks(secs: i64) -> i64 {
    (secs + FILETIME_TO_UNIX) * TICKS_PER_SECOND
}

/// FILETIME ticks of a clock reading, counted as if it were UTC.
pub(crate) fn clock_ticks(
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
) -> i64 {
    // Days from 1970-01-01 to the date (H. Hinnant's days_from_civil).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    unix_ticks(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

pub(crate) fn zip_error(e: zip::result::ZipError) -> ArchiveError {
    match e {
        zip::result::ZipError::InvalidPassword => ArchiveError::WrongPassword,
        zip::result::ZipError::UnsupportedArchive(why)
            if why == zip::result::ZipError::PASSWORD_REQUIRED =>
        {
            ArchiveError::NeedsPassword
        }
        zip::result::ZipError::UnsupportedArchive(_) => ArchiveError::Unsupported,
        zip::result::ZipError::Io(e) => ArchiveError::Io(e.to_string()),
        other => ArchiveError::Corrupt(other.to_string()),
    }
}

fn zip_entries(
    path: &Path,
    max: u64,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    let mut archive = zip::ZipArchive::new(BufReader::new(File::open(path)?)).map_err(zip_error)?;
    let count = archive.len() as u64;
    if count > max {
        return Err(ArchiveError::TooManyEntries(count));
    }
    let mut entries = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        if stop() {
            return Err(ArchiveError::Stopped);
        }
        let file = archive.by_index_raw(i).map_err(zip_error)?;
        let modified = file.last_modified().map_or(When::Unknown, |t| {
            When::Local(clock_ticks(
                i64::from(t.year()),
                i64::from(t.month()),
                i64::from(t.day()),
                i64::from(t.hour()),
                i64::from(t.minute()),
                i64::from(t.second()),
            ))
        });
        entries.push(ArchiveEntry {
            path: normalize(&file.name().map_err(zip_error)?),
            is_dir: file.is_dir(),
            size: if file.is_dir() { 0 } else { file.size() },
            modified,
            encrypted: file.encrypted(),
        });
    }
    Ok(entries)
}

fn zip_extract(
    path: &Path,
    inner: &str,
    password: Option<&str>,
    out: &mut dyn Write,
) -> Result<u64, ArchiveError> {
    let mut archive = zip::ZipArchive::new(BufReader::new(File::open(path)?)).map_err(zip_error)?;
    let mut found = None;
    for i in 0..archive.len() {
        let file = archive.by_index_raw(i).map_err(zip_error)?;
        if !file.is_dir() && normalize(&file.name().map_err(zip_error)?) == inner {
            found = Some(i);
            break;
        }
    }
    let at = found.ok_or(ArchiveError::NotFound)?;
    let mut file = match password {
        Some(password) => archive.by_index_decrypt(at, password.as_bytes()),
        None => archive.by_index(at),
    }
    .map_err(zip_error)?;
    std::io::copy(&mut file, out).map_err(|e| {
        // An AES entry checks its password again at its end.
        if password.is_some() && e.kind() == std::io::ErrorKind::InvalidData {
            ArchiveError::WrongPassword
        } else {
            ArchiveError::Corrupt(e.to_string())
        }
    })
}

/// A 7z error as Files says it: a password asked for, or wrong; given a password, a
/// header that doesn't decode means it was wrong.
pub(crate) fn sevenz_error(e: sevenz_rust2::Error, has_password: bool) -> ArchiveError {
    use sevenz_rust2::Error as E;
    match e {
        E::PasswordRequired => ArchiveError::NeedsPassword,
        E::MaybeBadPassword(_) => ArchiveError::WrongPassword,
        E::BadSignature(_) | E::UnsupportedVersion { .. } => ArchiveError::Unsupported,
        E::UnsupportedCompressionMethod(method) => {
            ArchiveError::Corrupt(format!("it uses {method}, which Files can't unpack"))
        }
        E::EntryLimitExceeded { actual, .. } => ArchiveError::TooManyEntries(actual as u64),
        _ if has_password => ArchiveError::WrongPassword,
        other => ArchiveError::Corrupt(other.to_string()),
    }
}

pub(crate) fn sevenz_password(password: Option<&str>) -> sevenz_rust2::Password {
    password.map_or_else(sevenz_rust2::Password::empty, sevenz_rust2::Password::from)
}

fn sevenz_entries(
    path: &Path,
    password: Option<&str>,
    max: u64,
) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    let mut file = BufReader::new(File::open(path)?);
    let archive = sevenz_rust2::Archive::read(&mut file, &sevenz_password(password))
        .map_err(|e| sevenz_error(e, password.is_some()))?;
    let count = archive.files.len() as u64;
    if count > max {
        return Err(ArchiveError::TooManyEntries(count));
    }
    Ok(archive
        .files
        .iter()
        .enumerate()
        .map(|(i, file)| ArchiveEntry {
            path: normalize(&file.name),
            is_dir: file.is_directory,
            size: file.size,
            modified: if file.has_last_modified_date {
                i64::try_from(u64::from(file.last_modified_date)).map_or(When::Unknown, When::Utc)
            } else {
                When::Unknown
            },
            encrypted: archive.is_file_encrypted(i),
        })
        .collect())
}

fn sevenz_extract(
    path: &Path,
    inner: &str,
    password: Option<&str>,
    out: &mut dyn Write,
) -> Result<u64, ArchiveError> {
    let has_password = password.is_some();
    let mut reader = sevenz_rust2::ArchiveReader::new(
        BufReader::new(File::open(path)?),
        sevenz_password(password),
    )
    .map_err(|e| sevenz_error(e, has_password))?;
    let mut written = None;
    reader
        .for_each_entries(|entry, data| {
            if entry.is_directory || normalize(&entry.name) != inner {
                return Ok(true);
            }
            // A read that fails partway through an encrypted block: most likely the
            // password.
            written =
                Some(std::io::copy(data, out).map_err(sevenz_rust2::Error::MaybeBadPassword)?);
            Ok(false)
        })
        .map_err(|e| match e {
            // Without a password, an encrypted block can't be read at all.
            sevenz_rust2::Error::MaybeBadPassword(_) | sevenz_rust2::Error::PasswordRequired
                if !has_password =>
            {
                ArchiveError::NeedsPassword
            }
            other => sevenz_error(other, has_password),
        })?;
    written.ok_or(ArchiveError::NotFound)
}

pub(crate) fn tar_error(e: std::io::Error) -> ArchiveError {
    ArchiveError::Corrupt(e.to_string())
}

/// A tar's files and folders, counted as they are read; other kinds (links, devices)
/// aren't listed.
/// How much a stoppable read unpacks between asking whether to stop.
const ASK_EVERY: usize = 1 << 20;

/// A reader that asks `stop` every megabyte and fails once it says so, so a long unpack
/// (a .tar.gz listed, a big .log.gz measured) ends where it is.
struct Stoppable<'a, R> {
    inner: R,
    stop: &'a dyn Fn() -> bool,
    unasked: usize,
}

impl<'a, R> Stoppable<'a, R> {
    fn new(inner: R, stop: &'a dyn Fn() -> bool) -> Self {
        Stoppable {
            inner,
            stop,
            unasked: 0,
        }
    }
}

impl<R: Read> Read for Stoppable<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.unasked >= ASK_EVERY {
            self.unasked = 0;
            if (self.stop)() {
                return Err(std::io::Error::other("stopped"));
            }
        }
        let n = self.inner.read(buf)?;
        self.unasked += n;
        Ok(n)
    }
}

/// A compressed tar's entries: unpacked as they are read, since tar keeps no index.
fn tar_entries(
    reader: impl Read,
    max: u64,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    let mut archive = tar::Archive::new(Stoppable::new(reader, stop));
    let entries = archive.entries().map_err(tar_error)?;
    tar_list(entries, max, stop)
}

/// A plain tar's entries: each file's data is skipped by seeking, never read.
fn tar_file_entries(
    file: File,
    max: u64,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    let mut archive = tar::Archive::new(file);
    let entries = archive.entries_with_seek().map_err(tar_error)?;
    tar_list(entries, max, stop)
}

fn tar_list<R: Read>(
    found: tar::Entries<'_, R>,
    max: u64,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<ArchiveEntry>, ArchiveError> {
    // What a read error means, once the read is asked to stop: the stop.
    let failed = |e: std::io::Error| {
        if stop() {
            ArchiveError::Stopped
        } else {
            tar_error(e)
        }
    };
    let mut entries: Vec<ArchiveEntry> = Vec::new();
    for entry in found {
        if stop() {
            return Err(ArchiveError::Stopped);
        }
        let entry = entry.map_err(failed)?;
        let kind = entry.header().entry_type();
        if !(kind.is_file() || kind.is_dir()) {
            continue;
        }
        if entries.len() as u64 >= max {
            return Err(ArchiveError::TooManyEntries(entries.len() as u64 + 1));
        }
        let modified = entry
            .header()
            .mtime()
            .ok()
            .and_then(|secs| i64::try_from(secs).ok())
            .map_or(When::Unknown, |secs| When::Utc(unix_ticks(secs)));
        entries.push(ArchiveEntry {
            path: normalize(&entry.path().map_err(tar_error)?.to_string_lossy()),
            is_dir: kind.is_dir(),
            size: if kind.is_dir() { 0 } else { entry.size() },
            modified,
            encrypted: false,
        });
    }
    Ok(entries)
}

fn tar_extract(reader: impl Read, inner: &str, out: &mut dyn Write) -> Result<u64, ArchiveError> {
    let mut archive = tar::Archive::new(reader);
    for entry in archive.entries().map_err(tar_error)? {
        let mut entry = entry.map_err(tar_error)?;
        if entry.header().entry_type().is_file()
            && normalize(&entry.path().map_err(tar_error)?.to_string_lossy()) == inner
        {
            return std::io::copy(&mut entry, out).map_err(tar_error);
        }
    }
    Err(ArchiveError::NotFound)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fixtures;

    /// Central Europe in 2026: summer time (UTC+2) from 29 March to 25 October, 01:00 UTC.
    pub(crate) fn europe(ms: i64) -> i32 {
        if (1_774_746_000_000..1_792_890_000_000).contains(&ms) {
            120
        } else {
            60
        }
    }

    #[test]
    fn a_zip_clock_time_is_read_with_the_offset_of_its_own_date() {
        let ticks = |ms: i64| (ms + FILETIME_TO_UNIX * 1000) * 10_000;
        const HOUR: i64 = 3_600_000;
        // Noon on 1 July 2026 by the maker's summer clock (UTC+2) is 10:00 UTC.
        let summer = When::Local(ticks(1_782_900_000_000 + 2 * HOUR));
        assert_eq!(summer.utc_ticks(europe), Some(ticks(1_782_900_000_000)));
        // Noon on 15 January 2026 (winter, UTC+1) is 11:00 UTC.
        let winter = When::Local(ticks(1_768_474_800_000 + HOUR));
        assert_eq!(winter.utc_ticks(europe), Some(ticks(1_768_474_800_000)));
        assert_eq!(When::Utc(7).utc_ticks(europe), Some(7));
        assert_eq!(When::Unknown.utc_ticks(europe), None);
    }

    /// Every entry as "path | size" ("folder" for folders), in index order.
    fn listed(index: &ArchiveIndex) -> Vec<String> {
        let mut all: Vec<String> = index
            .entries
            .iter()
            .map(|e| {
                let size = if e.is_dir {
                    "folder".to_owned()
                } else {
                    e.size.to_string()
                };
                format!("{} | {size}", e.path)
            })
            .collect();
        all.sort();
        all
    }

    const TREE: [&str; 5] = [
        "docs | folder",
        r"docs\deep | folder",
        r"docs\deep\data.bin | 5",
        r"docs\guide.md | 8",
        "readme.txt | 13",
    ];

    #[test]
    fn lists_each_format() {
        let d = tempfile::tempdir().unwrap();
        let tar = fixtures::tar_bytes();
        let trees = [
            ("t.zip", fixtures::zip_bytes(None), Format::Zip),
            ("t.7z", fixtures::sevenz_bytes(None, false), Format::SevenZ),
            ("t.tar", tar.clone(), Format::Tar),
            ("t.tar.gz", fixtures::gz(&tar), Format::TarGz),
            ("t.tar.xz", fixtures::xz(&tar), Format::TarXz),
            ("t.tar.zst", fixtures::zst(&tar), Format::TarZst),
            ("t.tar.bz2", fixtures::bz2(&tar), Format::TarBz2),
        ];
        for (name, bytes, format) in trees {
            let path = fixtures::write(d.path(), name, &bytes);
            let index = ArchiveIndex::open(&path, None).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(index.format, format, "{name}");
            assert_eq!(listed(&index), TREE, "{name}");
            let mut inside: Vec<&str> = index.children("docs").map(ArchiveEntry::name).collect();
            inside.sort_unstable();
            assert_eq!(inside, ["deep", "guide.md"], "{name}");
            let mut guide = Vec::new();
            index
                .extract_entry(r"docs\guide.md", None, &mut guide)
                .unwrap();
            assert_eq!(guide, b"# Guide\n", "{name}");
            assert_eq!(
                index.extract_entry("nope.txt", None, &mut Vec::new()),
                Err(ArchiveError::NotFound),
                "{name}"
            );
        }
        // One file compressed on its own is a folder of that one file.
        let singles = [
            ("notes.txt.gz", fixtures::gz(b"some notes"), Format::Gz),
            ("notes.txt.xz", fixtures::xz(b"some notes"), Format::Xz),
            ("notes.txt.zst", fixtures::zst(b"some notes"), Format::Zst),
            ("notes.txt.bz2", fixtures::bz2(b"some notes"), Format::Bz2),
        ];
        for (name, bytes, format) in singles {
            let path = fixtures::write(d.path(), name, &bytes);
            let index = ArchiveIndex::open(&path, None).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(index.format, format, "{name}");
            assert_eq!(listed(&index), ["notes.txt | 10"], "{name}");
            let mut notes = Vec::new();
            index.extract_entry("notes.txt", None, &mut notes).unwrap();
            assert_eq!(notes, b"some notes", "{name}");
        }
    }

    #[test]
    fn a_stop_ends_reading_an_index_promptly() {
        // A .tar.gz keeps no index, so listing one unpacks it; a stop (the pane went
        // elsewhere, Stop on the job) ends that read where it is, not at the stream's end.
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("big.tar.gz");
        let gz = flate2::write::GzEncoder::new(
            File::create(&path).unwrap(),
            flate2::Compression::fast(),
        );
        let mut builder = tar::Builder::new(gz);
        let size = 64u64 << 20;
        let mut header = tar::Header::new_gnu();
        header.set_size(size);
        header.set_mode(0o644);
        builder
            .append_data(&mut header, "zeros.bin", std::io::repeat(0).take(size))
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();

        let asked = std::cell::Cell::new(0);
        let stopped = ArchiveIndex::open_with(&path, None, &|| {
            asked.set(asked.get() + 1);
            true
        });
        assert_eq!(stopped.unwrap_err(), ArchiveError::Stopped);
        assert!(asked.get() >= 1);
        // Not stopped, it reads to the end.
        let whole = ArchiveIndex::open_with(&path, None, &|| false).unwrap();
        assert_eq!(listed(&whole), [format!("zeros.bin | {size}")]);
    }

    #[test]
    fn times_say_whether_they_carry_a_zone() {
        let d = tempfile::tempdir().unwrap();
        let ticks = fixtures::utc_ticks() as i64;
        let zip = fixtures::write(d.path(), "t.zip", &fixtures::zip_bytes(None));
        let sevenz = fixtures::write(d.path(), "t.7z", &fixtures::sevenz_bytes(None, false));
        let tar = fixtures::write(d.path(), "t.tar", &fixtures::tar_bytes());
        let when = |path: &Path| {
            ArchiveIndex::open(path, None)
                .unwrap()
                .entries
                .into_iter()
                .find(|e| e.path == "readme.txt")
                .unwrap()
                .modified
        };
        // A zip's 10:30 is the clock on the wall where it was made.
        assert_eq!(when(&zip), When::Local(ticks));
        assert_eq!(when(&sevenz), When::Utc(ticks));
        assert_eq!(when(&tar), When::Utc(ticks));
    }

    #[test]
    fn refuses_more_than_a_million_entries() {
        let d = tempfile::tempdir().unwrap();
        let zip = fixtures::write(d.path(), "many.zip", &fixtures::zip_of(6));
        assert_eq!(
            ArchiveIndex::open_limited(&zip, None, 5).unwrap_err(),
            ArchiveError::TooManyEntries(6)
        );
        assert_eq!(
            ArchiveIndex::open_limited(&zip, None, 6)
                .unwrap()
                .entries
                .len(),
            6
        );
        // A tar is counted as it is read, and the count stops past the limit.
        let tar = fixtures::write(d.path(), "t.tar", &fixtures::tar_bytes());
        assert!(matches!(
            ArchiveIndex::open_limited(&tar, None, 2),
            Err(ArchiveError::TooManyEntries(n)) if n > 2
        ));
        assert_eq!(MAX_ENTRIES, 1_000_000);
        assert_eq!(
            ArchiveError::TooManyEntries(MAX_ENTRIES + 1).to_string(),
            "holds more than 1,000,000 entries, more than Files opens"
        );
    }

    #[test]
    fn wrong_password_is_reported_and_queue_continues() {
        let d = tempfile::tempdir().unwrap();
        let read = |index: &ArchiveIndex, password: Option<&str>| {
            let mut out = Vec::new();
            index
                .extract_entry("readme.txt", password, &mut out)
                .map(|_| out)
        };
        // A zip lists its names in the clear; each file needs the password.
        let zip = fixtures::write(d.path(), "aes.zip", &fixtures::zip_bytes(Some("right")));
        let index = ArchiveIndex::open(&zip, None).unwrap();
        assert_eq!(listed(&index), TREE);
        assert!(
            index
                .entries
                .iter()
                .filter(|e| !e.is_dir)
                .all(|e| e.encrypted)
        );
        assert_eq!(read(&index, None), Err(ArchiveError::NeedsPassword));
        assert_eq!(
            read(&index, Some("wrong")),
            Err(ArchiveError::WrongPassword)
        );
        assert_eq!(read(&index, Some("right")).unwrap(), b"hello archive");
        // A 7z with its contents encrypted lists too.
        let sevenz = fixtures::write(
            d.path(),
            "aes.7z",
            &fixtures::sevenz_bytes(Some("right"), false),
        );
        let index = ArchiveIndex::open(&sevenz, None).unwrap();
        assert_eq!(listed(&index), TREE);
        assert_eq!(read(&index, None), Err(ArchiveError::NeedsPassword));
        assert_eq!(
            read(&index, Some("wrong")),
            Err(ArchiveError::WrongPassword)
        );
        assert_eq!(read(&index, Some("right")).unwrap(), b"hello archive");
        // One with its names encrypted needs the password to list at all.
        let hidden = fixtures::write(
            d.path(),
            "hidden.7z",
            &fixtures::sevenz_bytes(Some("right"), true),
        );
        assert_eq!(
            ArchiveIndex::open(&hidden, None).unwrap_err(),
            ArchiveError::NeedsPassword
        );
        assert_eq!(
            ArchiveIndex::open(&hidden, Some("wrong")).unwrap_err(),
            ArchiveError::WrongPassword
        );
        assert_eq!(
            listed(&ArchiveIndex::open(&hidden, Some("right")).unwrap()),
            TREE
        );
        // The archive after a refused one still opens: nothing is left half done.
        assert!(ArchiveIndex::open(&zip, None).is_ok());
    }

    #[test]
    fn detects_format_by_content() {
        let d = tempfile::tempdir().unwrap();
        let zip = fixtures::write(d.path(), "data.dat", &fixtures::zip_bytes(None));
        assert_eq!(ArchiveIndex::open(&zip, None).unwrap().format, Format::Zip);
        let tgz = fixtures::write(d.path(), "x.bin", &fixtures::gz(&fixtures::tar_bytes()));
        assert_eq!(
            ArchiveIndex::open(&tgz, None).unwrap().format,
            Format::TarGz
        );
        let fake = fixtures::write(d.path(), "fake.zip", b"just some text");
        assert_eq!(
            ArchiveIndex::open(&fake, None).unwrap_err(),
            ArchiveError::Unsupported
        );
    }
}
