//! OneDrive's file states (B-28): what a cloud file's attributes say, and the two things
//! Files may ask of it, "Free up space" and "Always keep on this device", which set the
//! attributes OneDrive watches (as `attrib -P +U` and `attrib +P -U` do). Files never
//! syncs anything itself.

use std::io;
use std::path::Path;

/// FILE_ATTRIBUTE_PINNED: always kept on this device.
pub const FILE_ATTRIBUTE_PINNED: u32 = 0x0008_0000;
/// FILE_ATTRIBUTE_UNPINNED: its data may go back to the cloud.
pub const FILE_ATTRIBUTE_UNPINNED: u32 = 0x0010_0000;
/// FILE_ATTRIBUTE_OFFLINE, RECALL_ON_OPEN and RECALL_ON_DATA_ACCESS: the data is in the
/// cloud, and reading it downloads it.
const DATA_AWAY: u32 = 0x1000 | 0x0004_0000 | 0x0040_0000;

/// What a cloud file is now, as Explorer's Status column shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloudState {
    /// Not a cloud file.
    NotCloud,
    /// Its data is in the cloud; opening it downloads it.
    OnlineOnly,
    /// Downloaded; OneDrive may free its space again.
    OnThisPc,
    /// Always kept on this device.
    AlwaysKept,
}

/// Whether a reparse tag is a cloud placeholder's (IO_REPARSE_TAG_CLOUD and its 16
/// variants, OneDrive's among them).
pub fn is_cloud_tag(tag: u32) -> bool {
    tag & 0xFFFF_0FFF == 0x9000_001A
}

/// The state `attributes` say; `is_placeholder` for a cloud reparse point whose state
/// bits say nothing (a file downloaded and never pinned or unpinned).
pub fn cloud_state(attributes: u32, is_placeholder: bool) -> CloudState {
    if attributes & FILE_ATTRIBUTE_PINNED != 0 {
        CloudState::AlwaysKept
    } else if attributes & DATA_AWAY != 0 {
        CloudState::OnlineOnly
    } else if is_placeholder || attributes & FILE_ATTRIBUTE_UNPINNED != 0 {
        CloudState::OnThisPc
    } else {
        CloudState::NotCloud
    }
}

/// What a cloud file's sync engine says of it, as far as freeing its space goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloudFacts {
    pub attributes: u32,
    /// The cloud has every change made here.
    pub is_in_sync: bool,
    /// Another program has it open.
    pub is_open: bool,
}

/// Why "Free up space" won't do for a file with `facts`; None when it will.
pub fn free_refusal(facts: &CloudFacts) -> Option<&'static str> {
    if facts.attributes & DATA_AWAY != 0 {
        return Some("It's online only already: there's no space on this PC to free.");
    }
    if !facts.is_in_sync {
        return Some(
            "It hasn't finished uploading, so the copy on this PC is the only one. Free its space once it shows as synced.",
        );
    }
    if facts.is_open {
        return Some("It's open in another program. Close it there, then free its space.");
    }
    None
}

/// The attributes Windows lets a program set (SetFileAttributesW), cloud pins included.
const SETTABLE: u32 = 0x1
    | 0x2
    | 0x4
    | 0x20
    | 0x100
    | 0x1000
    | 0x2000
    | 0x8000
    | 0x2_0000
    | FILE_ATTRIBUTE_PINNED
    | FILE_ATTRIBUTE_UNPINNED;

/// The attributes "Always keep on this device" (`keep`) or "Free up space" leave.
pub fn pinned_attributes(attributes: u32, keep: bool) -> u32 {
    let (set, clear) = if keep {
        (FILE_ATTRIBUTE_PINNED, FILE_ATTRIBUTE_UNPINNED)
    } else {
        (FILE_ATTRIBUTE_UNPINNED, FILE_ATTRIBUTE_PINNED)
    };
    (attributes | set) & !clear
}

/// "Always keep on this device" (`keep`) or "Free up space" for `path`, after asking its
/// sync engine whether it's uploaded and whether a program has it open.
pub fn set_cloud_keep(path: &Path, keep: bool) -> Result<(), String> {
    set_cloud_keep_with(path, keep, cloud_facts)
}

/// What `path`'s sync engine says of it: its attributes, whether the cloud has every
/// change (CfGetPlaceholderInfo), and whether another program has it open. Nothing here
/// reads the file's data, so nothing is downloaded.
fn cloud_facts(path: &Path) -> io::Result<CloudFacts> {
    use std::os::windows::fs::MetadataExt;
    let attributes = std::fs::symlink_metadata(path)?.file_attributes();
    let is_in_sync = placeholder_in_sync(path)?;
    // A file whose data is in the cloud isn't opened for its data: that could fetch it.
    let is_open = attributes & DATA_AWAY == 0 && is_open_elsewhere(path);
    Ok(CloudFacts {
        attributes,
        is_in_sync,
        is_open,
    })
}

/// A handle opened for `access` with `share`, closed when dropped.
struct Opened(windows::Win32::Foundation::HANDLE);

impl Drop for Opened {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful CreateFileW and is closed only here.
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.0) };
    }
}

fn open(path: &Path, access: u32, share: u32) -> io::Result<Opened> {
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_MODE, OPEN_EXISTING,
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide_with_nul().collect();
    // SAFETY: `wide` is NUL-terminated and lives across the call.
    let handle = unsafe {
        CreateFileW(
            windows_core::PCWSTR(wide.as_ptr()),
            access,
            FILE_SHARE_MODE(share),
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }
    .map_err(io::Error::from)?;
    Ok(Opened(handle))
}

/// Whether the cloud has every change made to `path` here.
fn placeholder_in_sync(path: &Path) -> io::Result<bool> {
    use windows::Win32::Storage::CloudFilters::{
        CF_IN_SYNC_STATE_IN_SYNC, CF_PLACEHOLDER_BASIC_INFO, CF_PLACEHOLDER_INFO_BASIC,
        CfGetPlaceholderInfo,
    };
    // FILE_READ_ATTRIBUTES, shared every way: reading the placeholder's state only.
    let file = open(path, 0x80, 0x7)?;
    // The basic info and the largest file identity a sync engine may keep (4 KB), in u64s
    // so the struct is aligned.
    let mut buffer = vec![0u64; (size_of::<CF_PLACEHOLDER_BASIC_INFO>() + 4096) / 8 + 1];
    let length = u32::try_from(buffer.len() * 8).unwrap_or(u32::MAX);
    // SAFETY: `buffer` is a live, aligned buffer of `length` bytes; the handle is open.
    unsafe {
        CfGetPlaceholderInfo(
            file.0,
            CF_PLACEHOLDER_INFO_BASIC,
            buffer.as_mut_ptr().cast(),
            length,
            None,
        )
    }
    .map_err(io::Error::from)?;
    // SAFETY: CfGetPlaceholderInfo filled the buffer with a CF_PLACEHOLDER_BASIC_INFO.
    let info = unsafe { &*buffer.as_ptr().cast::<CF_PLACEHOLDER_BASIC_INFO>() };
    Ok(info.InSyncState == CF_IN_SYNC_STATE_IN_SYNC)
}

/// Whether another program holds `path` open for its data: opening it to read, sharing
/// nothing, fails with a sharing violation then.
fn is_open_elsewhere(path: &Path) -> bool {
    // FILE_READ_DATA, shared with no one.
    match open(path, 0x1, 0) {
        Ok(_) => false,
        Err(e) => e.raw_os_error() == Some(32),
    }
}

/// Frees `path`'s space, or keeps it on this device, by its attributes; `facts` reads
/// what OneDrive says first. The words of a refusal when it won't.
pub fn set_cloud_keep_with(
    path: &Path,
    keep: bool,
    facts: impl FnOnce(&Path) -> io::Result<CloudFacts>,
) -> Result<(), String> {
    use std::os::windows::fs::MetadataExt;
    let found = facts(path).map_err(|e| {
        // ERROR_NOT_A_CLOUD_FILE; any sync provider's files are cloud files (13A fix X30).
        // ERROR_INVALID_FUNCTION and ERROR_NOT_SUPPORTED: no cloud filter on that drive.
        if matches!(e.raw_os_error(), Some(376 | 1 | 50)) {
            "It isn't a file a cloud provider keeps.".to_owned()
        } else {
            e.to_string()
        }
    })?;
    if !keep && let Some(refusal) = free_refusal(&found) {
        return Err(refusal.to_owned());
    }
    let now = std::fs::symlink_metadata(path)
        .map_err(|e| e.to_string())?
        .file_attributes();
    let wanted = pinned_attributes(now, keep) & SETTABLE;
    let wide: Vec<u16> = path.as_os_str().encode_wide_with_nul().collect();
    // SAFETY: `wide` is NUL-terminated and lives across the call.
    unsafe {
        windows::Win32::Storage::FileSystem::SetFileAttributesW(
            windows_core::PCWSTR(wide.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(wanted),
        )
    }
    .map_err(|e| io::Error::from(e).to_string())
}

/// `encode_wide` with the NUL Windows wants after it.
trait WideWithNul {
    fn encode_wide_with_nul(&self) -> impl Iterator<Item = u16>;
}

impl WideWithNul for std::ffi::OsStr {
    fn encode_wide_with_nul(&self) -> impl Iterator<Item = u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().chain(std::iter::once(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPARSE: u32 = 0x400;
    const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    const ARCHIVE: u32 = 0x20;

    #[test]
    fn state_from_attributes() {
        let cases = [
            // A plain file, and a junction or link (a reparse point, not a cloud one).
            (ARCHIVE, false, CloudState::NotCloud),
            (ARCHIVE | REPARSE, false, CloudState::NotCloud),
            // Downloaded, never pinned: only the tag says it's a cloud file.
            (ARCHIVE | REPARSE, true, CloudState::OnThisPc),
            (
                ARCHIVE | REPARSE | FILE_ATTRIBUTE_UNPINNED,
                true,
                CloudState::OnThisPc,
            ),
            // Its data in the cloud, in each of the ways Windows marks it.
            (
                REPARSE | RECALL_ON_DATA_ACCESS,
                true,
                CloudState::OnlineOnly,
            ),
            (
                REPARSE | RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_UNPINNED,
                true,
                CloudState::OnlineOnly,
            ),
            (REPARSE | 0x0004_0000, true, CloudState::OnlineOnly),
            (0x1000, false, CloudState::OnlineOnly),
            // Pinned: always kept, even while its download is still under way.
            (
                REPARSE | FILE_ATTRIBUTE_PINNED,
                true,
                CloudState::AlwaysKept,
            ),
            (
                REPARSE | FILE_ATTRIBUTE_PINNED | RECALL_ON_DATA_ACCESS,
                true,
                CloudState::AlwaysKept,
            ),
            // The cloud bits alone mark a cloud file, whatever the tag.
            (
                ARCHIVE | FILE_ATTRIBUTE_UNPINNED,
                false,
                CloudState::OnThisPc,
            ),
            (
                ARCHIVE | FILE_ATTRIBUTE_PINNED,
                false,
                CloudState::AlwaysKept,
            ),
        ];
        for (attributes, is_placeholder, state) in cases {
            assert_eq!(
                cloud_state(attributes, is_placeholder),
                state,
                "{attributes:#x} {is_placeholder}"
            );
        }
        assert!(is_cloud_tag(0x9000_001A));
        assert!(
            is_cloud_tag(0x9000_301A),
            "IO_REPARSE_TAG_CLOUD_3, OneDrive's"
        );
        assert!(!is_cloud_tag(0xA000_0003), "a junction");
        assert!(!is_cloud_tag(0xA000_000C), "a symbolic link");
    }

    #[test]
    fn cannot_free_space_on_unsynced_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("draft.docx");
        std::fs::write(&file, "only copy").unwrap();
        let before = std::fs::metadata(&file).unwrap();
        let unsynced = |_: &Path| {
            Ok(CloudFacts {
                attributes: REPARSE | ARCHIVE,
                is_in_sync: false,
                is_open: false,
            })
        };
        let refused = set_cloud_keep_with(&file, false, unsynced).unwrap_err();
        assert!(refused.contains("hasn't finished uploading"), "{refused}");
        // 13A fix X30: the provider isn't named; it may not be OneDrive.
        assert!(!refused.contains("OneDrive"), "{refused}");
        // Nothing was asked of OneDrive: the attributes are as they were.
        use std::os::windows::fs::MetadataExt;
        let after = std::fs::metadata(&file).unwrap();
        assert_eq!(after.file_attributes(), before.file_attributes());
        // An open file is refused with its reason too.
        let open = |_: &Path| {
            Ok(CloudFacts {
                attributes: REPARSE | ARCHIVE,
                is_in_sync: true,
                is_open: true,
            })
        };
        let refused = set_cloud_keep_with(&file, false, open).unwrap_err();
        assert!(refused.contains("open"), "{refused}");
        // Online only already: there's no space to free.
        let away = CloudFacts {
            attributes: REPARSE | RECALL_ON_DATA_ACCESS,
            is_in_sync: true,
            is_open: false,
        };
        assert!(free_refusal(&away).is_some());
    }

    #[test]
    fn a_drive_without_a_cloud_filter_is_refused_by_name() {
        // CfGetPlaceholderInfo answers ERROR_INVALID_FUNCTION where no cloud filter is
        // attached (a PC without OneDrive, an exFAT stick) and ERROR_NOT_SUPPORTED on some
        // network shares; seen on GitHub's runner, which has no OneDrive.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("plain.txt");
        std::fs::write(&file, "x").unwrap();
        for code in [1, 50] {
            let no_filter = |_: &Path| Err(io::Error::from_raw_os_error(code));
            assert_eq!(
                set_cloud_keep_with(&file, false, no_filter),
                Err("It isn't a file a cloud provider keeps.".to_owned()),
                "os error {code}"
            );
        }
    }

    #[test]
    fn a_file_outside_onedrive_is_refused_by_name() {
        // The sync engine's own answer, through CfGetPlaceholderInfo: a scratch file is no
        // placeholder, and nothing is set on it.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("plain.txt");
        std::fs::write(&file, "x").unwrap();
        // 13A fix X30: in words for any cloud provider, not only OneDrive.
        assert_eq!(
            set_cloud_keep(&file, false),
            Err("It isn't a file a cloud provider keeps.".to_owned())
        );
        use std::os::windows::fs::MetadataExt;
        let attributes = std::fs::metadata(&file).unwrap().file_attributes();
        assert_eq!(
            attributes & (FILE_ATTRIBUTE_PINNED | FILE_ATTRIBUTE_UNPINNED),
            0
        );
    }

    #[test]
    fn keeping_and_freeing_set_the_attributes_onedrive_watches() {
        assert_eq!(
            pinned_attributes(ARCHIVE | FILE_ATTRIBUTE_UNPINNED, true),
            ARCHIVE | FILE_ATTRIBUTE_PINNED
        );
        assert_eq!(
            pinned_attributes(ARCHIVE | FILE_ATTRIBUTE_PINNED, false),
            ARCHIVE | FILE_ATTRIBUTE_UNPINNED
        );
        // On a scratch file (no sync engine watches it), the attributes are what's set.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("kept.txt");
        std::fs::write(&file, "x").unwrap();
        let synced = |_: &Path| {
            Ok(CloudFacts {
                attributes: ARCHIVE,
                is_in_sync: true,
                is_open: false,
            })
        };
        set_cloud_keep_with(&file, true, synced).unwrap();
        use std::os::windows::fs::MetadataExt;
        let attributes = std::fs::metadata(&file).unwrap().file_attributes();
        assert_ne!(attributes & FILE_ATTRIBUTE_PINNED, 0, "{attributes:#x}");
        assert_eq!(attributes & FILE_ATTRIBUTE_UNPINNED, 0, "{attributes:#x}");
        set_cloud_keep_with(&file, false, synced).unwrap();
        let attributes = std::fs::metadata(&file).unwrap().file_attributes();
        assert_eq!(attributes & FILE_ATTRIBUTE_PINNED, 0, "{attributes:#x}");
        assert_ne!(attributes & FILE_ATTRIBUTE_UNPINNED, 0, "{attributes:#x}");
    }
}
