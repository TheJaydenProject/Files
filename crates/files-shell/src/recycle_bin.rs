//! The Recycle Bin (DESIGN B-17): what is in it, read from the bin's own records, and
//! putting an item back where it was.
//!
//! Each fixed drive keeps this user's deleted items in `X:\$Recycle.Bin\<user SID>`: the
//! item itself renamed `$R…`, and beside it a `$I…` record of its size, when it was
//! deleted and the path it had.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use files_win::DriveKind;

/// FILETIME ticks (100 ns since 1601) in a millisecond, and from 1601 to 1970.
const TICKS_PER_MS: i64 = 10_000;
const MS_1601_TO_1970: i64 = 11_644_473_600_000;

/// An item in the Recycle Bin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinEntry {
    /// The item itself in the bin, its `$R…` file or folder, which names it.
    pub id: String,
    /// The name it had.
    pub name: String,
    /// The folder it was deleted from.
    pub original_location: PathBuf,
    /// When it was deleted, in ms since 1970.
    pub deleted_ms: i64,
    /// When it was last changed before that, in ms since 1970.
    pub modified_ms: i64,
    /// Its size when it was deleted, a folder's contents included.
    pub size: u64,
    pub is_dir: bool,
}

/// Every item in this user's Recycle Bin, on every fixed drive.
//
// SIMPLIFICATION: the bins of fixed drives with letters; a drive mounted in a folder, or a
// known folder moved to a share, keeps its bin where this doesn't look. Upgrade: the
// shell's own Recycle Bin folder, which merges every bin.
pub fn bin_items() -> io::Result<Vec<BinEntry>> {
    let sid = files_win::user_sid()?;
    Ok(files_win::drives()
        .into_iter()
        .filter(|drive| drive.kind == DriveKind::Fixed)
        .flat_map(|drive| {
            items_in(&PathBuf::from(format!(
                r"{}:\$Recycle.Bin\{sid}",
                drive.letter
            )))
        })
        .collect())
}

/// The items in one bin folder; a record whose item is gone is passed over, and a drive
/// with no bin yet has none.
fn items_in(bin: &Path) -> Vec<BinEntry> {
    let Ok(entries) = fs::read_dir(bin) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let rest = file_name.strip_prefix("$I")?;
            let (size, deleted, original) = read_record(&fs::read(entry.path()).ok()?)?;
            let item = bin.join(format!("$R{rest}"));
            let meta = fs::symlink_metadata(&item).ok()?;
            let original = PathBuf::from(original);
            Some(BinEntry {
                id: item.display().to_string(),
                name: original.file_name()?.to_string_lossy().into_owned(),
                original_location: original.parent()?.to_path_buf(),
                deleted_ms: deleted / TICKS_PER_MS - MS_1601_TO_1970,
                modified_ms: meta.modified().map_or(0, ms_of),
                size,
                is_dir: meta.is_dir(),
            })
        })
        .collect()
}

fn ms_of(time: SystemTime) -> i64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or(0)
}

/// Puts the item `id` (a `BinEntry`'s) back where it was, making the folder it was in
/// again if that is gone, and gives the path it went back to. It never overwrites:
/// something there now leaves the item in the bin, with `AlreadyExists`.
pub fn restore(id: &str) -> io::Result<PathBuf> {
    let item = Path::new(id);
    // Only a `$R…` item directly in a bin folder: the id comes from the window.
    let in_a_bin = item
        .parent()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .is_some_and(|name| name.eq_ignore_ascii_case("$Recycle.Bin"));
    let rest = item
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("$R"))
        .filter(|_| in_a_bin)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "That isn't an item in the Recycle Bin.",
            )
        })?;
    let record = item.with_file_name(format!("$I{rest}"));
    let (_, _, original) = read_record(&fs::read(&record)?).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "The bin's record of it is damaged.",
        )
    })?;
    let original = PathBuf::from(original);
    let target = long(&original);
    if fs::symlink_metadata(&target).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} is there now.", original.display()),
        ));
    }
    if let Some(folder) = target.parent() {
        fs::create_dir_all(folder)?;
    }
    // A move never overwrites, should something arrive there meanwhile.
    files_win::move_path(&long(item), &target)?;
    // The item is back; a record left behind would only be a stale line in the bin.
    let _stale = fs::remove_file(long(&record));
    Ok(original)
}

/// The `\\?\` form, so a path past 260 characters still works.
fn long(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if text.starts_with(r"\\?\") {
        path.to_path_buf()
    } else if let Some(share) = text.strip_prefix(r"\\") {
        PathBuf::from(format!(r"\\?\UNC\{share}"))
    } else {
        PathBuf::from(format!(r"\\?\{text}"))
    }
}

/// What a `$I…` record says: the size, when it was deleted (FILETIME ticks) and the
/// path the item had. Windows Vista to 8.1 write version 1, Windows 10 on version 2.
fn read_record(bytes: &[u8]) -> Option<(u64, i64, String)> {
    let eight = |at: usize| -> Option<[u8; 8]> { bytes.get(at..at + 8)?.try_into().ok() };
    let version = u64::from_le_bytes(eight(0)?);
    let size = u64::from_le_bytes(eight(8)?);
    let deleted = i64::from_le_bytes(eight(16)?);
    let text = match version {
        // The path in a fixed field of 260 characters.
        1 => bytes.get(24..24 + 520)?,
        // Its length in characters (with the closing NUL), then the path.
        2 => {
            let count = u32::from_le_bytes(bytes.get(24..28)?.try_into().ok()?) as usize;
            bytes.get(28..28 + count * 2)?
        }
        _ => return None,
    };
    let units: Vec<u16> = text
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|&unit| unit != 0)
        .collect();
    let path = String::from_utf16(&units).ok()?;
    (!path.is_empty()).then_some((size, deleted, path))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use files_win::{ComApartment, Recycled};

    use super::*;

    /// 1 June 2026, 10:30:00 UTC, as FILETIME ticks and as ms since 1970.
    const DELETED_TICKS: i64 = (1_780_309_800 + 11_644_473_600) * 10_000_000;
    const DELETED_MS: i64 = 1_780_309_800_000;

    fn record(version: u64, size: u64, path: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&version.to_le_bytes());
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes.extend_from_slice(&DELETED_TICKS.to_le_bytes());
        let mut units: Vec<u16> = path.encode_utf16().collect();
        units.push(0);
        if version == 1 {
            // A fixed field of 260 characters.
            units.resize(260, 0);
        } else {
            bytes.extend_from_slice(&(units.len() as u32).to_le_bytes());
        }
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn both_kinds_of_record_read() {
        for version in [1, 2] {
            assert_eq!(
                read_record(&record(version, 1234, r"C:\Users\u\report.txt")),
                Some((1234, DELETED_TICKS, r"C:\Users\u\report.txt".to_owned())),
                "version {version}"
            );
        }
        // Too short, a version Files doesn't know, or no path: no record.
        assert_eq!(read_record(&[2, 0, 0]), None);
        assert_eq!(read_record(&record(3, 1, r"C:\x")), None);
        assert_eq!(read_record(&record(2, 1, "")), None);
    }

    #[test]
    fn a_bin_folder_lists_its_items_with_where_they_were() {
        let bin = tempfile::tempdir().unwrap();
        fs::write(
            bin.path().join("$IAB12CD.txt"),
            record(2, 5, r"C:\Users\u\report.txt"),
        )
        .unwrap();
        fs::write(bin.path().join("$RAB12CD.txt"), "hello").unwrap();
        fs::write(
            bin.path().join("$IEF34GH"),
            record(2, 99, r"C:\Users\u\old folder"),
        )
        .unwrap();
        fs::create_dir(bin.path().join("$REF34GH")).unwrap();
        // A record whose item has gone, and the bin's own desktop.ini: not items.
        fs::write(
            bin.path().join("$IZZ99ZZ.txt"),
            record(2, 1, r"C:\gone.txt"),
        )
        .unwrap();
        fs::write(bin.path().join("desktop.ini"), "[.ShellClassInfo]").unwrap();
        let mut items = items_in(bin.path());
        items.sort_by(|a, b| a.name.cmp(&b.name));
        let shown: Vec<(&str, &Path, i64, u64, bool)> = items
            .iter()
            .map(|e| {
                (
                    e.name.as_str(),
                    e.original_location.as_path(),
                    e.deleted_ms,
                    e.size,
                    e.is_dir,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("old folder", Path::new(r"C:\Users\u"), DELETED_MS, 99, true),
                ("report.txt", Path::new(r"C:\Users\u"), DELETED_MS, 5, false),
            ]
        );
        assert_eq!(
            items[1].id,
            bin.path().join("$RAB12CD.txt").display().to_string()
        );
        assert!(items[1].modified_ms > 0);
    }

    /// The items a test sent to the real Recycle Bin. Dropped, it takes out any still there
    /// (back where they were, or deleted for good if that fails), so a failing test
    /// leaves nothing in the bin.
    #[derive(Default)]
    struct Binned(Vec<String>);

    impl Drop for Binned {
        fn drop(&mut self) {
            for id in &self.0 {
                let item = Path::new(id);
                if fs::symlink_metadata(item).is_err() || restore(id).is_ok() {
                    continue;
                }
                let _ = fs::remove_file(item).or_else(|_| fs::remove_dir_all(item));
                let _ = fs::remove_file(id.replacen("$R", "$I", 1));
            }
        }
    }

    /// Sends a new file `name` in `dir` to the real Recycle Bin; its `$R…` file there,
    /// which `binned` takes out at the end.
    fn recycled(binned: &mut Binned, dir: &Path, name: &str, text: &str) -> String {
        let file = dir.join(name);
        fs::write(&file, text).unwrap();
        match files_win::recycle(&file).unwrap() {
            Recycled::Bin(item) => {
                let id = item.in_bin.display().to_string();
                binned.0.push(id.clone());
                id
            }
            other => panic!("{name} didn't go to the bin: {other:?}"),
        }
    }

    #[test]
    fn recycled_file_is_listed_with_its_origin() {
        let _com = ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        // After the folder, so it is dropped first, while the folder is still there.
        let mut binned = Binned::default();
        let name = format!("files-bin-test-{}.txt", std::process::id());
        let id = recycled(&mut binned, dir.path(), &name, "in the bin");
        let found = bin_items().unwrap().into_iter().find(|e| e.id == id);
        let back = restore(&id);
        let found = found.expect("the recycled file is listed");
        assert_eq!(found.name, name);
        // As the shell wrote it: compare the folders themselves (a temp path may be short).
        assert_eq!(
            fs::canonicalize(&found.original_location).unwrap(),
            fs::canonicalize(dir.path()).unwrap()
        );
        assert_eq!((found.size, found.is_dir), (10, false));
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        assert!(
            (now_ms - found.deleted_ms).abs() < 60_000,
            "deleted just now"
        );
        assert_eq!(fs::read_to_string(back.unwrap()).unwrap(), "in the bin");
    }

    #[test]
    fn restore_puts_it_back() {
        let _com = ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        let mut binned = Binned::default();
        // Its folder deleted too: the folder is made again.
        let folder = dir.path().join("made again");
        fs::create_dir(&folder).unwrap();
        let id = recycled(&mut binned, &folder, "a.txt", "first");
        fs::remove_dir(&folder).unwrap();
        let back = restore(&id).unwrap();
        assert_eq!(fs::read_to_string(&back).unwrap(), "first");
        assert_eq!(
            fs::canonicalize(&back).unwrap(),
            fs::canonicalize(folder.join("a.txt")).unwrap()
        );
        assert!(!Path::new(&id).exists(), "out of the bin");
        assert!(
            !Path::new(&id.replacen("$R", "$I", 1)).exists(),
            "its record gone too"
        );
        // Something new there now: the item stays in the bin, and nothing is overwritten.
        let id = recycled(&mut binned, &folder, "b.txt", "binned");
        fs::write(folder.join("b.txt"), "newer").unwrap();
        let clash = restore(&id).unwrap_err();
        assert_eq!(fs::read_to_string(folder.join("b.txt")).unwrap(), "newer");
        assert!(Path::new(&id).exists());
        fs::remove_file(folder.join("b.txt")).unwrap();
        let back = restore(&id).unwrap();
        assert_eq!(clash.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(back).unwrap(), "binned");
        // Only an item in a bin can be put back.
        let elsewhere = dir.path().join("$Rnot-in-a-bin.txt");
        fs::write(&elsewhere, "x").unwrap();
        assert_eq!(
            restore(&elsewhere.display().to_string())
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }
}
