//! Whether a drive is a hard disk (DESIGN D-33): the job queue runs one job at a time per
//! hard disk, because two at once make its head jump back and forth.

use std::path::Path;

use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, STORAGE_PROPERTY_ID, StorageDeviceSeekPenaltyProperty,
};

use crate::volume::{StorageQuery, local_volume_root, storage_query};

impl StorageQuery for DEVICE_SEEK_PENALTY_DESCRIPTOR {
    const PROPERTY: STORAGE_PROPERTY_ID = StorageDeviceSeekPenaltyProperty;
}

/// Whether the disk holding `path` has a seek penalty: `Some(true)` for a hard disk,
/// `Some(false)` for an SSD. `None` when Windows can't say: network places (never asked,
/// so a server that doesn't answer can't stall this) and some virtual disks.
pub fn seek_penalty(path: &Path) -> Option<bool> {
    let mount = local_volume_root(path)?;
    let answer: DEVICE_SEEK_PENALTY_DESCRIPTOR = storage_query(&mount)?;
    Some(answer.IncursSeekPenalty != 0)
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
}
