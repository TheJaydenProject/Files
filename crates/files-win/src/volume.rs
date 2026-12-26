//! The drives under This PC: letter, label, file system, kind and space (DESIGN Part
//! II: the tree's per-drive free space; This PC's columns).

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    BusType1394, BusTypeMmc, BusTypeSd, BusTypeUsb, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
};
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery,
    STORAGE_DEVICE_DESCRIPTOR, STORAGE_DEVICE_NUMBER, STORAGE_PROPERTY_ID, STORAGE_PROPERTY_QUERY,
    StorageDeviceProperty,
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

/// One drive being asked: its answer, once it comes.
#[derive(Default)]
struct Probe {
    answer: Mutex<Option<DriveInfo>>,
    answered: Condvar,
}

/// The drives being asked now, by letter.
type Probing = Arc<Mutex<HashMap<char, Arc<Probe>>>>;

/// Every drive letter in use, A to Z. A drive that doesn't answer in time is still
/// listed, with its kind but no label or sizes.
pub fn drives() -> Vec<DriveInfo> {
    static PROBING: OnceLock<Probing> = OnceLock::new();
    // SAFETY: no arguments; returns a bit mask of the drive letters in use.
    let mask = unsafe { GetLogicalDrives() };
    let letters: Vec<char> = (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| char::from(b'A' + i))
        .collect();
    drives_from(
        &letters,
        PROBING.get_or_init(Probing::default),
        ANSWER_WITHIN,
        drive,
        |letter| unanswered(letter, kind_of(&root_of(letter))),
    )
}

/// What is known of a drive that didn't answer in time: its letter and kind.
fn unanswered(letter: char, kind: DriveKind) -> DriveInfo {
    DriveInfo {
        letter,
        label: String::new(),
        filesystem: String::new(),
        kind,
        total: 0,
        free: 0,
    }
}

/// Asks every drive in `letters` at once with `probe`, each on its own thread, and waits
/// up to `within` for the answers; a drive that doesn't answer gets `unanswered`. A
/// drive already being asked (by an earlier call, or one running now) isn't asked again:
/// this call waits for that answer, so a drive that hangs (a network drive whose server
/// went away) holds one thread, not one per call (final review M-17).
fn drives_from(
    letters: &[char],
    probing: &Probing,
    within: Duration,
    probe: fn(char) -> DriveInfo,
    unanswered: impl Fn(char) -> DriveInfo,
) -> Vec<DriveInfo> {
    let deadline = Instant::now() + within;
    let asked: Vec<(char, Arc<Probe>)> = letters
        .iter()
        .map(|&letter| (letter, probe_of(letter, probing, probe)))
        .collect();
    let mut found: Vec<DriveInfo> = asked
        .iter()
        .map(|(letter, p)| answer_by(p, deadline).unwrap_or_else(|| unanswered(*letter)))
        .collect();
    found.sort_by_key(|d| d.letter);
    found
}

/// The probe asking `letter`: the one already out, or a new one on its own thread.
fn probe_of(letter: char, probing: &Probing, probe: fn(char) -> DriveInfo) -> Arc<Probe> {
    let mut asking = lock(probing);
    if let Some(out) = asking.get(&letter) {
        return out.clone();
    }
    let new = Arc::new(Probe::default());
    asking.insert(letter, new.clone());
    drop(asking);
    let (probing, mine) = (probing.clone(), new.clone());
    thread::spawn(move || {
        // A probe that panics gives no answer, but is still taken off the list below, so
        // the next call asks that drive again.
        if let Ok(info) = std::panic::catch_unwind(|| probe(letter)) {
            *lock(&mine.answer) = Some(info);
            mine.answered.notify_all();
        }
        let mut asking = lock(&probing);
        if asking.get(&letter).is_some_and(|p| Arc::ptr_eq(p, &mine)) {
            asking.remove(&letter);
        }
    });
    new
}

/// The probe's answer, if it comes before `deadline`.
fn answer_by(p: &Probe, deadline: Instant) -> Option<DriveInfo> {
    let mut answer = lock(&p.answer);
    loop {
        if let Some(info) = answer.as_ref() {
            return Some(info.clone());
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        answer = p
            .answered
            .wait_timeout(answer, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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

/// The kind of drive holding `path`. A network path answers at once, unasked, so a server
/// that doesn't answer can't stall this.
pub fn drive_kind(path: &Path) -> DriveKind {
    let text = path.as_os_str().to_string_lossy();
    if text.starts_with(r"\\?\UNC\") || (text.starts_with(r"\\") && !text.starts_with(r"\\?\")) {
        return DriveKind::Network;
    }
    local_volume_root(path).map_or(DriveKind::Unknown, |mount| kind_of(&mount))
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
    let Some(mount) = local_volume_root(dir) else {
        return false;
    };
    // SAFETY: `mount` holds the NUL-terminated root of the folder's volume.
    match unsafe { GetDriveTypeW(PCWSTR(mount.as_ptr())) } {
        // Removable, optical.
        2 | 5 => true,
        3 => is_on_hotplug_bus(&mount),
        _ => false,
    }
}

/// The root of the local volume holding `dir`, NUL-terminated and ending in a backslash.
/// `None` for network places, which are never asked, so a server that doesn't answer
/// can't stall the caller.
pub(crate) fn local_volume_root(dir: &Path) -> Option<[u16; 1024]> {
    let text = dir.as_os_str().to_string_lossy();
    if text.starts_with(r"\\?\UNC\") || (text.starts_with(r"\\") && !text.starts_with(r"\\?\")) {
        return None;
    }
    let dir_w = crate::fs::wide(dir).ok()?;
    // SAFETY: changes only this thread's error mode, so an empty card reader fails quietly
    // instead of asking for a disk.
    let _ = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
    let mut mount = [0u16; 1024];
    // SAFETY: `dir_w` is NUL-terminated; `mount` is passed with its length.
    unsafe { GetVolumePathNameW(PCWSTR(dir_w.as_ptr()), &mut mount) }.ok()?;
    Some(mount)
}

/// Whether the volume mounted at `mount` (NUL-terminated, ending in a backslash) sits on
/// a bus whose disks can be unplugged.
fn is_on_hotplug_bus(mount: &[u16]) -> bool {
    Device::of_volume(mount)
        .and_then(|d| d.query::<STORAGE_DEVICE_DESCRIPTOR>())
        .is_some_and(|d| [BusTypeUsb, BusTypeSd, BusTypeMmc, BusType1394].contains(&d.BusType))
}

/// A descriptor the storage driver fills in, paired with the property id that asks for it.
pub(crate) trait StorageQuery: Default {
    const PROPERTY: STORAGE_PROPERTY_ID;
}

impl StorageQuery for STORAGE_DEVICE_DESCRIPTOR {
    const PROPERTY: STORAGE_PROPERTY_ID = StorageDeviceProperty;
}

/// A volume or disk opened asking for no access, only to ask its driver about it; closed
/// when dropped.
pub(crate) struct Device(File);

impl Device {
    /// `name` is a device path: `\\.\PhysicalDrive0`, or `\\?\Volume{…}` without the
    /// last backslash.
    pub(crate) fn open(name: &Path) -> Option<Device> {
        OpenOptions::new()
            .access_mode(0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .open(name)
            .ok()
            .map(Device)
    }

    /// The device of the volume mounted at `mount` (NUL-terminated, ending in a backslash).
    pub(crate) fn of_volume(mount: &[u16]) -> Option<Device> {
        let mut volume = [0u16; 64];
        // SAFETY: `mount` is NUL-terminated and ends in a backslash; `volume` has its length.
        unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(mount.as_ptr()), &mut volume) }.ok()?;
        // "\\?\Volume{...}\" names the volume's root; without the last backslash, the device.
        let len = volume.iter().position(|&c| c == 0)?.checked_sub(1)?;
        Device::open(Path::new(&OsString::from_wide(&volume[..len])))
    }

    /// One descriptor from the driver; `None` when it can't say.
    pub(crate) fn query<T: StorageQuery>(&self) -> Option<T> {
        let query = STORAGE_PROPERTY_QUERY {
            PropertyId: T::PROPERTY,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut answer = T::default();
        let mut returned = 0u32;
        // SAFETY: the handle is open for as long as `self`; both buffers are locals passed
        // with their sizes, and `answer` has the descriptor type `T::PROPERTY` names (each
        // StorageQuery impl pairs the two); no OVERLAPPED, so the call completes first.
        unsafe {
            DeviceIoControl(
                self.handle(),
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some((&raw const query).cast()),
                size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                Some((&raw mut answer).cast()),
                size_of::<T>() as u32,
                Some(&raw mut returned),
                None,
            )
        }
        .ok()?;
        Some(answer)
    }

    /// The number of the physical disk under a volume; `None` for one spanning disks.
    pub(crate) fn disk_number(&self) -> Option<u32> {
        let mut number = STORAGE_DEVICE_NUMBER::default();
        let mut returned = 0u32;
        // SAFETY: the handle is open for as long as `self`; `number` is a local passed with
        // its size; no OVERLAPPED, so the call completes before it returns.
        unsafe {
            DeviceIoControl(
                self.handle(),
                IOCTL_STORAGE_GET_DEVICE_NUMBER,
                None,
                0,
                Some((&raw mut number).cast()),
                size_of::<STORAGE_DEVICE_NUMBER>() as u32,
                Some(&raw mut returned),
                None,
            )
        }
        .ok()?;
        Some(number.DeviceNumber)
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_on_the_system_drive_is_on_a_fixed_drive() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(drive_kind(dir.path()), DriveKind::Fixed);
        assert_eq!(
            drive_kind(Path::new(r"\\server\share\x")),
            DriveKind::Network
        );
    }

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

    /// Final review M-17: a network drive that stops answering keeps its probe thread
    /// blocked; listing the drives again must not start another for it each time.
    #[test]
    fn a_drive_that_hangs_costs_one_probe_not_one_per_listing() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static STARTED: AtomicU32 = AtomicU32::new(0);
        static RELEASE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
        fn hangs(letter: char) -> DriveInfo {
            STARTED.fetch_add(1, Ordering::SeqCst);
            let (gate, opened) = &RELEASE;
            let mut is_open = gate.lock().unwrap();
            while !*is_open {
                is_open = opened.wait(is_open).unwrap();
            }
            unanswered(letter, DriveKind::Network)
        }
        let probing = Probing::default();
        let quick = Duration::from_millis(50);
        let none = |letter| unanswered(letter, DriveKind::Unknown);
        let first = drives_from(&['Z'], &probing, quick, hangs, none);
        let second = drives_from(&['Z'], &probing, quick, hangs, none);
        assert_eq!((first.len(), second.len()), (1, 1), "still listed");
        let started = STARTED.load(Ordering::SeqCst);
        let (gate, opened) = &RELEASE;
        *gate.lock().unwrap() = true;
        opened.notify_all();
        assert_eq!(started, 1, "the second listing started another probe");
    }

    /// Two listings at once (the tree and This PC) share each drive's probe, and both
    /// get its answer rather than one of them a drive with no label or sizes.
    #[test]
    fn listings_at_once_share_each_probe_and_its_answer() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static ASKED: AtomicU32 = AtomicU32::new(0);
        fn slow(letter: char) -> DriveInfo {
            ASKED.fetch_add(1, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(150));
            DriveInfo {
                label: "Data".into(),
                ..unanswered(letter, DriveKind::Fixed)
            }
        }
        let probing = Probing::default();
        let list = |probing: Probing| {
            thread::spawn(move || {
                drives_from(&['Y'], &probing, Duration::from_secs(5), slow, |l| {
                    unanswered(l, DriveKind::Unknown)
                })
            })
        };
        let (a, b) = (list(probing.clone()), list(probing.clone()));
        let labels = [a.join().unwrap(), b.join().unwrap()].map(|d| d[0].label.clone());
        assert_eq!(labels, ["Data", "Data"]);
        assert_eq!(ASKED.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_system_drive_is_a_fixed_drive_with_a_filesystem() {
        let c = drives().into_iter().find(|d| d.letter == 'C').unwrap();
        assert_eq!(c.kind, DriveKind::Fixed);
        assert!(!c.filesystem.is_empty(), "{c:?}");
        assert!(drives().iter().all(|d| d.letter.is_ascii_uppercase()));
    }
}
