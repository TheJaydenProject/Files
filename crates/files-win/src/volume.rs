//! The drives under This PC: letter, label, file system, kind and space (DESIGN Part
//! II: the tree's per-drive free space; This PC's columns).

use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Storage::FileSystem::{
    BusType1394, BusTypeMmc, BusTypeSd, BusTypeUsb, CreateFileW, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
    GetVolumeInformationW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW, OPEN_EXISTING,
};
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_DESCRIPTOR,
    STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
};
use windows::core::PCWSTR;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    Optical,
    Ram,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveInfo {
    pub letter: char,
    /// Empty when the drive has none, or didn't answer in time.
    pub label: String,
    pub filesystem: String,
    pub kind: DriveKind,
    /// Bytes; 0 when unknown.
    pub total: u64,
    /// Bytes you can use (quotas count).
    pub free: u64,
}

/// How long the drives get to answer, together: a network drive that has gone away
/// can take many seconds, and an empty card reader can be slow too.
const ANSWER_WITHIN: Duration = Duration::from_millis(1500);

/// Every drive letter in use, A to Z. A drive that doesn't answer in time is still
/// listed, with its kind but no label or sizes.
pub fn drives() -> Vec<DriveInfo> {
    // SAFETY: no arguments; returns a bit mask of the drive letters in use.
    let mask = unsafe { GetLogicalDrives() };
    let letters: Vec<char> = (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| char::from(b'A' + i))
        .collect();
    let (tx, rx) = mpsc::channel();
    for &letter in &letters {
        let tx = tx.clone();
        thread::spawn(move || {
            let _ = tx.send(drive(letter));
        });
    }
    drop(tx);
    let deadline = Instant::now() + ANSWER_WITHIN;
    let mut found: Vec<DriveInfo> = Vec::new();
    while found.len() < letters.len() {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(info) => found.push(info),
            Err(_) => break,
        }
    }
    for &letter in &letters {
        if !found.iter().any(|d| d.letter == letter) {
            found.push(DriveInfo {
                letter,
                label: String::new(),
                filesystem: String::new(),
                kind: kind_of(&root_of(letter)),
                total: 0,
                free: 0,
            });
        }
    }
    found.sort_by_key(|d| d.letter);
    found
}

/// `X:\`, NUL-terminated.
fn root_of(letter: char) -> Vec<u16> {
    format!("{letter}:\\")
        .encode_utf16()
        .chain(Some(0))
        .collect()
}

/// One drive, asked on this thread with no time limit (a network drive that has gone
/// away can take seconds); `drives` asks every drive at once, within a limit.
pub fn drive_info(letter: char) -> DriveInfo {
    drive(letter.to_ascii_uppercase())
}

fn drive(letter: char) -> DriveInfo {
    let root = root_of(letter);
    // SAFETY: changes only this thread's error mode, so Windows fails quietly instead
    // of asking for a disk in an empty drive.
    let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
    let mut label = [0u16; 261];
    let mut filesystem = [0u16; 261];
    // SAFETY: `root` is NUL-terminated and both buffers are passed with their lengths.
    let has_volume = unsafe {
        GetVolumeInformationW(
            PCWSTR(root.as_ptr()),
            Some(&mut label),
            None,
            None,
            None,
            Some(&mut filesystem),
        )
    }
    .is_ok();
    let (mut free, mut total) = (0u64, 0u64);
    if has_volume {
        // SAFETY: `root` is NUL-terminated; both out pointers are valid u64s.
        let _ = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(root.as_ptr()),
                Some(&raw mut free),
                Some(&raw mut total),
                None,
            )
        };
    }
    DriveInfo {
        letter,
        label: from_wide(&label),
        filesystem: from_wide(&filesystem),
        kind: kind_of(&root),
        total,
        free,
    }
}

fn kind_of(root: &[u16]) -> DriveKind {
    // SAFETY: `root` is NUL-terminated; the call reads no device, only the drive's type.
    match unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } {
        2 => DriveKind::Removable,
        3 => DriveKind::Fixed,
        4 => DriveKind::Network,
        5 => DriveKind::Optical,
        6 => DriveKind::Ram,
        _ => DriveKind::Unknown,
    }
}

fn from_wide(buffer: &[u16]) -> String {
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

/// Whether `dir` (a verbatim path) is on a drive Windows can eject: removable or optical,
/// or a fixed disk on a USB, SD, MMC or 1394 bus (a USB hard disk says "fixed"). An open
/// handle stops "Eject" (final review I-5). Network places are never asked, so a server
/// that doesn't answer can't stall this.
pub fn can_be_ejected(dir: &Path) -> bool {
    let text = dir.as_os_str().to_string_lossy();
    if text.starts_with(r"\\?\UNC\") || (text.starts_with(r"\\") && !text.starts_with(r"\\?\")) {
        return false;
    }
    let Ok(dir_w) = crate::fs::wide(dir) else {
        return false;
    };
    // SAFETY: changes only this thread's error mode, so an empty card reader fails quietly
    // instead of asking for a disk.
    let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
    let mut mount = [0u16; 1024];
    // SAFETY: `dir_w` is NUL-terminated; `mount` is passed with its length.
    if unsafe { GetVolumePathNameW(PCWSTR(dir_w.as_ptr()), &mut mount) }.is_err() {
        return false;
    }
    // SAFETY: `mount` now holds the NUL-terminated root of the folder's volume.
    match unsafe { GetDriveTypeW(PCWSTR(mount.as_ptr())) } {
        // Removable, optical.
        2 | 5 => true,
        3 => is_on_hotplug_bus(&mount),
        _ => false,
    }
}

/// Whether the volume mounted at `mount` (NUL-terminated, ending in a backslash) sits on
/// a bus whose disks can be unplugged.
fn is_on_hotplug_bus(mount: &[u16]) -> bool {
    let mut volume = [0u16; 64];
    // SAFETY: `mount` is NUL-terminated and ends in a backslash; `volume` has its length.
    if unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(mount.as_ptr()), &mut volume) }.is_err() {
        return false;
    }
    // "\\?\Volume{...}\" names the volume's root; without the last backslash, the device.
    let len = volume.iter().position(|&c| c == 0).unwrap_or(volume.len());
    if len == 0 {
        return false;
    }
    volume[len - 1] = 0;
    // SAFETY: opens the volume device asking for no access, only to ask about it.
    let Ok(handle) = (unsafe {
        CreateFileW(
            PCWSTR(volume.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }) else {
        return false;
    };
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut device = STORAGE_DEVICE_DESCRIPTOR::default();
    let mut returned = 0u32;
    // SAFETY: both buffers are locals of the types the request names, passed with their
    // sizes; no OVERLAPPED, so the call completes before it returns.
    let asked = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const query).cast()),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some((&raw mut device).cast()),
            size_of::<STORAGE_DEVICE_DESCRIPTOR>() as u32,
            Some(&raw mut returned),
            None,
        )
    };
    // SAFETY: the handle came from CreateFileW above and is used no more.
    let _ = unsafe { CloseHandle(handle) };
    asked.is_ok() && [BusTypeUsb, BusTypeSd, BusTypeMmc, BusType1394].contains(&device.BusType)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_system_drive() {
        let c = drives().into_iter().find(|d| d.letter == 'C').unwrap();
        assert!(c.total > c.free && c.free > 0, "{c:?}");
    }

    #[test]
    fn the_system_drive_cannot_be_ejected_and_network_places_are_not_asked() {
        assert!(!can_be_ejected(Path::new(r"\\?\C:\Windows")));
        let started = Instant::now();
        assert!(!can_be_ejected(Path::new(r"\\?\UNC\192.0.2.1\share\x")));
        assert!(started.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn the_system_drive_is_a_fixed_drive_with_a_filesystem() {
        let c = drives().into_iter().find(|d| d.letter == 'C').unwrap();
        assert_eq!(c.kind, DriveKind::Fixed);
        assert!(!c.filesystem.is_empty(), "{c:?}");
        assert!(drives().iter().all(|d| d.letter.is_ascii_uppercase()));
    }
}
