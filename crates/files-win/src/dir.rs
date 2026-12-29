//! Directory reading in 256 KiB batches (DESIGN D-15): each GetFileInformationByHandleEx
//! call returns hundreds of entries with names, sizes, times and 128-bit file ids.

use std::ffi::OsString;
use std::mem::offset_of;
use std::ops::ControlFlow;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES, FILETIME, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_EXTD_DIR_INFO, FILE_LIST_DIRECTORY,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FIND_FIRST_EX_FLAGS,
    FileIdExtdDirectoryInfo, FileIdExtdDirectoryRestartInfo, FindClose, FindExInfoBasic,
    FindExSearchNameMatch, FindFirstFileExW, GetFileInformationByHandleEx, OPEN_EXISTING,
    WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

use crate::fs::wide;

pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
pub const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
pub const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
/// The reparse-tag bit of a tag that names another file or folder (IsReparseTagNameSurrogate):
/// junctions and symbolic links have it; cloud placeholders such as OneDrive's don't.
const NAME_SURROGATE: u32 = 0x2000_0000;

/// One batch (DESIGN D-15).
const BATCH_BYTES: usize = 256 * 1024;

/// One directory entry as Windows reports it. Times are raw FILETIME values (100 ns
/// ticks since 1601).
#[derive(Debug, Clone, PartialEq)]
pub struct RawEntry {
    pub name: Vec<u16>,
    pub attributes: u32,
    pub size: u64,
    pub created: i64,
    pub modified: i64,
    pub accessed: i64,
    pub file_id: u128,
    /// The reparse point's tag when it has one (FILE_ATTRIBUTE_REPARSE_POINT), else 0.
    pub reparse_tag: u32,
}

impl RawEntry {
    pub fn is_dir(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0
    }

    /// Whether it leads somewhere else (a junction, a symbolic link), which a walk doesn't
    /// follow: it could lead back up, or anywhere. A reparse point that names nothing else
    /// (a OneDrive placeholder) is the folder itself and is walked.
    pub fn is_link(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            && self.reparse_tag & NAME_SURROGATE != 0
    }
}

/// Closes the directory handle however the read ends.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful CreateFileW and is closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// `dir` must be a verbatim (`\\?\`) path. Skips "." and "..". Stops early when
/// `on_batch` returns Break.
pub fn read_dir_batches(
    dir: &Path,
    on_batch: &mut dyn FnMut(&[RawEntry]) -> ControlFlow<()>,
) -> std::io::Result<()> {
    let dir_w = wide(dir)?;
    // SAFETY: `dir_w` is NUL-terminated UTF-16 that lives until the call returns; no
    // security attributes or template handle are passed.
    let handle = Handle(unsafe {
        CreateFileW(
            PCWSTR(dir_w.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }?);
    // u64 words keep the buffer 8-byte aligned, as the records in it are.
    let mut buffer = vec![0u64; BATCH_BYTES / 8];
    let mut class = FileIdExtdDirectoryRestartInfo;
    loop {
        // SAFETY: the buffer is writable for BATCH_BYTES bytes, the size passed, and
        // lives until the call returns.
        let filled = unsafe {
            GetFileInformationByHandleEx(
                handle.0,
                class,
                buffer.as_mut_ptr().cast(),
                BATCH_BYTES as u32,
            )
        };
        if let Err(e) = filled {
            if e.code() == ERROR_NO_MORE_FILES.to_hresult() {
                return Ok(());
            }
            return Err(e.into());
        }
        class = FileIdExtdDirectoryInfo;
        // SAFETY: the Vec owns BATCH_BYTES initialised bytes, and u8 has no alignment
        // or validity requirements.
        let bytes =
            unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), BATCH_BYTES) };
        let batch = parse_batch(bytes);
        if !batch.is_empty() && on_batch(&batch).is_break() {
            return Ok(());
        }
    }
}

/// One entry of `dir` (a verbatim path) by name, with the name as stored on disk. Reads
/// the folder's entry only, without opening the file, so a file another program holds
/// open still answers. `file_id` is 0: this call doesn't report one.
pub fn stat_entry(dir: &Path, name: &[u16]) -> std::io::Result<RawEntry> {
    let path = wide(&dir.join(OsString::from_wide(name)))?;
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: `path` is NUL-terminated and outlives the call; `data` is the structure
    // FindExInfoBasic fills.
    let find = unsafe {
        FindFirstFileExW(
            PCWSTR(path.as_ptr()),
            FindExInfoBasic,
            (&raw mut data).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_FLAGS(0),
        )
    }?;
    // SAFETY: `find` came from a successful FindFirstFileExW and is closed only here.
    let _ = unsafe { FindClose(find) };
    let len = data
        .cFileName
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(data.cFileName.len());
    Ok(RawEntry {
        name: data.cFileName[..len].to_vec(),
        attributes: data.dwFileAttributes,
        size: (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow),
        created: ticks(data.ftCreationTime),
        modified: ticks(data.ftLastWriteTime),
        accessed: ticks(data.ftLastAccessTime),
        file_id: 0,
        // The find data holds the tag in dwReserved0 when the entry is a reparse point.
        reparse_tag: if data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            data.dwReserved0
        } else {
            0
        },
    })
}

/// A FILETIME as the i64 count of 100 ns ticks that RawEntry keeps.
fn ticks(t: FILETIME) -> i64 {
    i64::try_from((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)).unwrap_or(0)
}

/// Walks the FILE_ID_EXTD_DIR_INFO records through their NextEntryOffset chain. Every
/// read is bounds-checked, so a malformed record ends the batch instead of panicking.
fn parse_batch(bytes: &[u8]) -> Vec<RawEntry> {
    let mut entries = Vec::new();
    let mut at = 0;
    while let Some((entry, next)) = parse_entry(bytes, at) {
        if !is_dot_or_dot_dot(&entry.name) {
            entries.push(entry);
        }
        if next == 0 {
            break;
        }
        at += next as usize;
    }
    entries
}

fn parse_entry(b: &[u8], at: usize) -> Option<(RawEntry, u32)> {
    type Info = FILE_ID_EXTD_DIR_INFO;
    let next = read_u32(b, at + offset_of!(Info, NextEntryOffset))?;
    let name_len = read_u32(b, at + offset_of!(Info, FileNameLength))? as usize;
    let name_at = at + offset_of!(Info, FileName);
    let name = b
        .get(name_at..name_at + name_len)?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let attributes = read_u32(b, at + offset_of!(Info, FileAttributes))?;
    // Defined only for a reparse point; other entries leave it undefined.
    let reparse_tag = if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        read_u32(b, at + offset_of!(Info, ReparsePointTag))?
    } else {
        0
    };
    let entry = RawEntry {
        name,
        attributes,
        size: u64::try_from(read_i64(b, at + offset_of!(Info, EndOfFile))?).unwrap_or(0),
        created: read_i64(b, at + offset_of!(Info, CreationTime))?,
        modified: read_i64(b, at + offset_of!(Info, LastWriteTime))?,
        accessed: read_i64(b, at + offset_of!(Info, LastAccessTime))?,
        file_id: u128::from_le_bytes(
            b.get(at + offset_of!(Info, FileId)..)?
                .get(..16)?
                .try_into()
                .ok()?,
        ),
        reparse_tag,
    };
    Some((entry, next))
}

fn read_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn read_i64(b: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

fn is_dot_or_dot_dot(name: &[u16]) -> bool {
    const DOT: u16 = b'.' as u16;
    matches!(name, [DOT] | [DOT, DOT])
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn names(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        read_dir_batches(dir, &mut |b| {
            out.extend(b.iter().map(|e| String::from_utf16(&e.name).unwrap()));
            ControlFlow::Continue(())
        })
        .unwrap();
        out.sort();
        out
    }

    fn verbatim(p: &Path) -> PathBuf {
        PathBuf::from(format!(r"\\?\{}", p.display()))
    }

    #[test]
    fn lists_files_and_folders_with_sizes() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.txt"), "abc").unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        let mut seen = Vec::new();
        read_dir_batches(&verbatim(d.path()), &mut |b| {
            seen.extend_from_slice(b);
            ControlFlow::Continue(())
        })
        .unwrap();
        let a = seen
            .iter()
            .find(|e| e.name == "a.txt".encode_utf16().collect::<Vec<_>>())
            .unwrap();
        assert_eq!((a.size, a.is_dir()), (3, false));
        assert!(seen.iter().any(RawEntry::is_dir));
        assert_eq!(seen.len(), 2);
    }

    #[test]
    fn lists_awkward_names_exactly() {
        let d = tempfile::tempdir().unwrap();
        let long = "x".repeat(250);
        for n in ["trailing. ", "名前.txt", "😀.txt", long.as_str()] {
            std::fs::write(verbatim(&d.path().join(n)), "").unwrap();
        }
        let mut wanted = vec![
            "trailing. ".to_string(),
            "名前.txt".into(),
            "😀.txt".into(),
            long.clone(),
        ];
        wanted.sort();
        assert_eq!(names(&verbatim(d.path())), wanted);
    }

    #[test]
    fn stat_reports_one_entry_with_its_name_as_on_disk() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Note.TXT"), "abcd").unwrap();
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let e = stat_entry(&verbatim(d.path()), &w("note.txt")).unwrap();
        assert_eq!(String::from_utf16(&e.name).unwrap(), "Note.TXT");
        assert_eq!((e.size, e.is_dir()), (4, false));
        assert!(e.modified > 0);
        let gone = stat_entry(&verbatim(d.path()), &w("gone.txt")).unwrap_err();
        assert_eq!(gone.kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn only_a_name_surrogate_is_a_link() {
        let entry = |attributes: u32, reparse_tag: u32| RawEntry {
            name: Vec::new(),
            attributes,
            size: 0,
            created: 0,
            modified: 0,
            accessed: 0,
            file_id: 0,
            reparse_tag,
        };
        let folder = FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT;
        // A junction and a symbolic link lead somewhere else.
        assert!(entry(folder, 0xA000_0003).is_link());
        assert!(entry(folder, 0xA000_000C).is_link());
        // A cloud placeholder (OneDrive's folders) is the folder itself, contents and all.
        assert!(!entry(folder, 0x9000_001A).is_link());
        assert!(!entry(folder, 0x9000_601A).is_link());
        assert!(!entry(FILE_ATTRIBUTE_DIRECTORY, 0).is_link());
    }

    #[test]
    fn a_junction_reads_with_its_reparse_tag() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("target")).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(d.path().join("link"))
            .arg(d.path().join("target"))
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        let mut seen = Vec::new();
        read_dir_batches(&verbatim(d.path()), &mut |b| {
            seen.extend_from_slice(b);
            ControlFlow::Continue(())
        })
        .unwrap();
        let named = |n: &str| {
            seen.iter()
                .find(|e| e.name == n.encode_utf16().collect::<Vec<_>>())
                .unwrap()
                .clone()
        };
        assert_eq!(named("link").reparse_tag, 0xA000_0003);
        assert!(named("link").is_link());
        assert!(!named("target").is_link());
        // One entry read by name says the same.
        let w: Vec<u16> = "link".encode_utf16().collect();
        assert!(stat_entry(&verbatim(d.path()), &w).unwrap().is_link());
    }

    #[test]
    fn empty_folder_gives_no_entries() {
        let d = tempfile::tempdir().unwrap();
        assert!(names(&verbatim(d.path())).is_empty());
    }

    #[test]
    fn missing_folder_is_not_found() {
        let e = read_dir_batches(Path::new(r"\\?\C:\does-not-exist-files-test"), &mut |_| {
            ControlFlow::Continue(())
        })
        .unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn break_stops_early() {
        let d = tempfile::tempdir().unwrap();
        for n in ["1", "2", "3"] {
            std::fs::write(d.path().join(n), "").unwrap();
        }
        let mut calls = 0;
        read_dir_batches(&verbatim(d.path()), &mut |_| {
            calls += 1;
            ControlFlow::Break(())
        })
        .unwrap();
        assert_eq!(calls, 1);
    }
}
