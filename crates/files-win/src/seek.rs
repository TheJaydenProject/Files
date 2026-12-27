//! Whether a drive is a hard disk (DESIGN D-33): the job queue runs one job at a time per
//! hard disk, because two at once make its head jump back and forth.

use std::path::Path;

use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, STORAGE_PROPERTY_ID, StorageDeviceSeekPenaltyProperty,
};

use crate::volume::{Device, StorageQuery, local_volume_root};

impl StorageQuery for DEVICE_SEEK_PENALTY_DESCRIPTOR {
    const PROPERTY: STORAGE_PROPERTY_ID = StorageDeviceSeekPenaltyProperty;
}

/// A disk's device path starts with this.
const PHYSICAL_DRIVE: &str = r"\\.\PhysicalDrive";

/// Whether a disk has a seek penalty: `Some(true)` for a hard disk, `Some(false)` for an
/// SSD. `path` is a folder on the disk or the disk itself as `disk_of` names it. `None`
/// when Windows can't say: network places (never asked, so a server that doesn't answer
/// can't stall this) and some virtual disks.
pub fn seek_penalty(path: &Path) -> Option<bool> {
    let device = if path.to_string_lossy().starts_with(PHYSICAL_DRIVE) {
        Device::open(path)?
    } else {
        Device::of_volume(&local_volume_root(path)?)?
    };
    let answer: DEVICE_SEEK_PENALTY_DESCRIPTOR = device.query()?;
    Some(answer.IncursSeekPenalty != 0)
}

/// The physical disk holding `path`, as `\\.\PhysicalDriveN`, so two volumes on one hard
/// disk take turns (DESIGN D-33). `None` for network places and volumes spanning disks.
pub fn disk_of(path: &Path) -> Option<String> {
    let number = Device::of_volume(&local_volume_root(path)?)?.disk_number()?;
    Some(format!("{PHYSICAL_DRIVE}{number}"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn seek_penalty_of_system_drive_is_known() {
        let penalty = seek_penalty(Path::new("C:\\"));
        // A cloud CI machine's virtual disk may not say; a real PC's system drive does.
        if penalty.is_none() && std::env::var_os("GITHUB_ACTIONS").is_some() {
            eprintln!("this machine's system drive doesn't report a seek penalty");
            return;
        }
        assert!(penalty.is_some());
    }

    #[test]
    fn the_system_drive_sits_on_a_physical_disk_that_answers_the_same() {
        let disk = disk_of(Path::new("C:\\"));
        if disk.is_none() && std::env::var_os("GITHUB_ACTIONS").is_some() {
            eprintln!("this machine's system drive doesn't name its disk");
            return;
        }
        let disk = disk.unwrap();
        assert!(disk.starts_with(r"\\.\PhysicalDrive"), "{disk}");
        assert_eq!(
            seek_penalty(Path::new(&disk)),
            seek_penalty(Path::new("C:\\"))
        );
    }
}
