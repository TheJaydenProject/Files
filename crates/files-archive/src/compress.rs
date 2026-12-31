//! Making a zip or a 7z of files and folders (DESIGN Part II "Archives": "Compress to zip
//! or 7z…"). Links are never followed: they're left out.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::ArchiveError;
use crate::index::OffsetAt;

/// How much is read at a time, and so how often the caller hears of it.
const CHUNK: usize = 1 << 20;
/// A zip entry this large needs ZIP64.
const ZIP64_FROM: u64 = u32::MAX as u64;

/// The two kinds of archive Files makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewArchive {
    Zip,
    SevenZ,
}

impl NewArchive {
    /// Its file name's ending: ".zip" or ".7z".
    pub fn extension(self) -> &'static str {
        match self {
            NewArchive::Zip => ".zip",
            NewArchive::SevenZ => ".7z",
        }
    }
}

/// One file or folder going in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToPack {
    /// Its path from its chosen item's folder: "photos\2024\b.jpg".
    pub label: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// What goes in, folders before what they hold, and how many links were left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub entries: Vec<ToPack>,
    pub links_left_out: usize,
}

/// What packing asks of its caller.
pub trait Pack {
    type Error: From<ArchiveError>;
    /// `label` goes in next.
    fn adding(&mut self, label: &str) -> Result<(), Self::Error>;
    /// `bytes` more were read in; an error (Stop) ends the packing there.
    fn wrote(&mut self, bytes: u64) -> Result<(), Self::Error>;
}

/// Everything `sources` hold, each under its own name at the archive's top, walked
/// without following links (a link, or a junction, could lead back up or anywhere).
pub fn plan_pack(sources: &[PathBuf]) -> Result<Planned, ArchiveError> {
    let mut entries = Vec::new();
    let mut links_left_out = 0;
    for source in sources {
        let Some(name) = source.file_name() else {
            return Err(ArchiveError::Io(format!(
                "“{}” has no name to put in an archive",
                source.display()
            )));
        };
        let mut stack = vec![(source.clone(), name.to_string_lossy().into_owned())];
        while let Some((path, label)) = stack.pop() {
            let meta = fs::symlink_metadata(&path).map_err(|e| unreadable(&label, &e))?;
            if meta.file_type().is_symlink() {
                links_left_out += 1;
                continue;
            }
            let modified = meta.modified().ok();
            if !meta.is_dir() {
                entries.push(ToPack {
                    label,
                    path,
                    is_dir: false,
                    size: meta.len(),
                    modified,
                });
                continue;
            }
            let mut names = fs::read_dir(&path)
                .and_then(|read| {
                    read.map(|entry| entry.map(|e| e.file_name()))
                        .collect::<io::Result<Vec<OsString>>>()
                })
                .map_err(|e| unreadable(&label, &e))?;
            names.sort();
            // Taken from the end: a folder's first name comes out first.
            for child in names.into_iter().rev() {
                let child_label = format!("{label}\\{}", child.to_string_lossy());
                stack.push((path.join(&child), child_label));
            }
            entries.push(ToPack {
                label,
                path,
                is_dir: true,
                size: 0,
                modified,
            });
        }
    }
    Ok(Planned {
        entries,
        links_left_out,
    })
}

/// Writes `entries` into a new archive at `out`: a zip with Deflate, or a 7z with LZMA2.
/// A zip keeps times as this PC's clock showed them on each file's own date (`offset_at`).
pub fn pack<P: Pack>(
    entries: &[ToPack],
    out: &Path,
    kind: NewArchive,
    offset_at: OffsetAt,
    hooks: &mut P,
) -> Result<(), P::Error> {
    let file = File::create(out).map_err(|e| unwritable(&e))?;
    match kind {
        NewArchive::Zip => pack_zip(entries, file, offset_at, hooks),
        NewArchive::SevenZ => pack_7z(entries, file, hooks),
    }
}

fn pack_zip<P: Pack>(
    entries: &[ToPack],
    file: File,
    offset_at: OffsetAt,
    hooks: &mut P,
) -> Result<(), P::Error> {
    let mut writer = zip::ZipWriter::new(BufWriter::new(file));
    let plain = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut buffer = vec![0; CHUNK];
    for entry in entries {
        hooks.adding(&entry.label)?;
        let name = entry.label.replace('\\', "/");
        let options = plain
            .last_modified_time(zip_time(entry.modified, offset_at))
            .large_file(entry.size >= ZIP64_FROM);
        if entry.is_dir {
            writer
                .add_directory(name, options)
                .map_err(|e| zip_unwritable(&e))?;
            continue;
        }
        writer
            .start_file(name, options)
            .map_err(|e| zip_unwritable(&e))?;
        let mut source = File::open(&entry.path).map_err(|e| unreadable(&entry.label, &e))?;
        loop {
            let n = match source.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(unreadable(&entry.label, &e).into()),
            };
            writer.write_all(&buffer[..n]).map_err(|e| unwritable(&e))?;
            hooks.wrote(n as u64)?;
        }
    }
    writer
        .finish()
        .map_err(|e| zip_unwritable(&e))?
        .into_inner()
        .map_err(|e| unwritable(e.error()))?;
    Ok(())
}

// SIMPLIFICATION: each file is its own block (non-solid), which packs many small files less
// tightly than 7-Zip's solid default. Upgrade: push_archive_entries over a solid block.
fn pack_7z<P: Pack>(entries: &[ToPack], file: File, hooks: &mut P) -> Result<(), P::Error> {
    let mut writer = sevenz_rust2::ArchiveWriter::new(BufWriter::new(file))
        .map_err(|e| sevenz_unwritable(&e))?;
    for entry in entries {
        hooks.adding(&entry.label)?;
        // It reads the times from the file, and writes the name with `/`.
        let named = sevenz_rust2::ArchiveEntry::from_path(&entry.path, entry.label.clone());
        if entry.is_dir {
            writer
                .push_archive_entry::<File>(named, None)
                .map_err(|e| sevenz_unwritable(&e))?;
            continue;
        }
        let source = File::open(&entry.path).map_err(|e| unreadable(&entry.label, &e))?;
        let mut stopped = None;
        let pushed = writer.push_archive_entry(
            named,
            Some(Counting {
                inner: source,
                hooks: &mut *hooks,
                stopped: &mut stopped,
            }),
        );
        if let Some(e) = stopped {
            return Err(e);
        }
        if let Err(e) = pushed {
            return Err(sevenz_unwritable(&e).into());
        }
    }
    writer
        .finish()
        .map_err(|e| unwritable(&e))?
        .into_inner()
        .map_err(|e| unwritable(e.error()))?;
    Ok(())
}

/// A file read into a 7z, telling the caller each read; the caller's own stop leaves
/// through `stopped`, the read failing so the writer gives up.
struct Counting<'a, P: Pack> {
    inner: File,
    hooks: &'a mut P,
    stopped: &'a mut Option<P::Error>,
}

impl<P: Pack> Read for Counting<'_, P> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0
            && let Err(e) = self.hooks.wrote(n as u64)
        {
            *self.stopped = Some(e);
            return Err(io::Error::other("stopped"));
        }
        Ok(n)
    }
}

fn unreadable(label: &str, e: &io::Error) -> ArchiveError {
    ArchiveError::Io(format!("“{label}” couldn't be read: {e}"))
}

fn unwritable(e: &io::Error) -> ArchiveError {
    ArchiveError::Unwritable(format!("The archive couldn't be written: {e}"))
}

fn zip_unwritable(e: &zip::result::ZipError) -> ArchiveError {
    ArchiveError::Unwritable(format!("The archive couldn't be written: {e}"))
}

fn sevenz_unwritable(e: &sevenz_rust2::Error) -> ArchiveError {
    ArchiveError::Unwritable(format!("The archive couldn't be written: {e}"))
}

/// `time` as a zip keeps it: the clock time where it is made, from 1980 to 2107.
fn zip_time(time: Option<SystemTime>, offset_at: OffsetAt) -> zip::DateTime {
    let Some(secs) = time
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|since| i64::try_from(since.as_secs()).ok())
    else {
        return zip::DateTime::default();
    };
    let local = secs + i64::from(offset_at(secs.saturating_mul(1000))) * 60;
    let (days, of_day) = (local.div_euclid(86_400), local.rem_euclid(86_400));
    let (year, month, day) = civil_from_days(days);
    let parts = (
        u16::try_from(year),
        u8::try_from(month),
        u8::try_from(day),
        u8::try_from(of_day / 3_600),
        u8::try_from(of_day % 3_600 / 60),
        u8::try_from(of_day % 60),
    );
    let (Ok(year), Ok(month), Ok(day), Ok(hour), Ok(minute), Ok(second)) = parts else {
        return zip::DateTime::default();
    };
    zip::DateTime::from_date_and_time(year, month, day, hour, minute, second).unwrap_or_default()
}

/// The date `days` after 1970-01-01 (H. Hinnant's civil_from_days).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_turn_into_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        // 1 June 2026, the fixtures' day (Unix second 1,780,309,800).
        assert_eq!(civil_from_days(20_605), (2026, 6, 1));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }

    #[test]
    fn a_zip_keeps_each_files_time_on_the_clock_of_its_own_date() {
        let at = |ms: u64| Some(UNIX_EPOCH + std::time::Duration::from_millis(ms));
        // 10:00 UTC on 1 July 2026 is noon on a Central European summer clock.
        let summer = zip_time(at(1_782_900_000_000), crate::index::tests::europe);
        assert_eq!((summer.day(), summer.hour(), summer.minute()), (1, 12, 0));
        // 11:00 UTC on 15 January 2026 is noon on its winter clock.
        let winter = zip_time(at(1_768_474_800_000), crate::index::tests::europe);
        assert_eq!((winter.day(), winter.hour(), winter.minute()), (15, 12, 0));
    }
}
