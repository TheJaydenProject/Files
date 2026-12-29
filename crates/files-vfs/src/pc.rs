//! This PC (DESIGN Part II, "Columns"): one row per drive, a folder named as Explorer
//! names it, with the drive columns beside it.

use files_win::{DriveInfo, DriveKind, FILE_ATTRIBUTE_DIRECTORY, RawEntry};

/// The share of a drive in use, rounded: 200 GB with 50 free is 75.
pub fn percent_full(total: u64, free: u64) -> u32 {
    if total == 0 {
        return 0;
    }
    let used = u128::from(total.saturating_sub(free));
    let percent = (used * 100 + u128::from(total) / 2) / u128::from(total);
    u32::try_from(percent).unwrap_or(100)
}

/// Explorer's name for a kind of drive, used when a drive has no label and as its type.
pub fn kind_name(kind: DriveKind) -> &'static str {
    match kind {
        DriveKind::Fixed => "Local Disk",
        DriveKind::Removable => "USB Drive",
        DriveKind::Network => "Network Drive",
        DriveKind::Optical => "DVD Drive",
        DriveKind::Ram => "RAM Disk",
        DriveKind::Unknown => "Drive",
    }
}

/// "Data (D:)", or "Local Disk (C:)" for a drive with no label, as the tree shows.
pub fn drive_label(drive: &DriveInfo) -> String {
    let name = if drive.label.is_empty() {
        kind_name(drive.kind)
    } else {
        &drive.label
    };
    format!("{name} ({}:)", drive.letter)
}

/// This PC's sort key for a row: its drive letter, from the "(X:)" its name ends with, so
/// drives sort by letter as in Explorer (a name without one sorts as usual).
pub fn pc_name_key(name: &[u16]) -> Vec<u8> {
    match name {
        [.., open, letter, colon, close]
            if *open == u16::from(b'(')
                && *colon == u16::from(b':')
                && *close == u16::from(b')') =>
        {
            files_win::sort_key(&[*letter, *colon])
        }
        _ => files_win::sort_key(name),
    }
}

/// The drives as a listing's entries: folders named by their labels, each sized as the
/// drive's total, so sorting by size orders them by capacity.
pub fn pc_entries(drives: &[DriveInfo]) -> Vec<RawEntry> {
    drives
        .iter()
        .map(|d| RawEntry {
            name: drive_label(d).encode_utf16().collect(),
            attributes: FILE_ATTRIBUTE_DIRECTORY,
            size: d.total,
            created: 0,
            modified: 0,
            accessed: 0,
            file_id: 0,
            reparse_tag: 0,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use files_win::{DriveInfo, DriveKind};

    use super::*;
    use crate::{Listing, SortSpec};

    fn drive(letter: char, label: &str, kind: DriveKind) -> DriveInfo {
        DriveInfo {
            letter,
            label: label.into(),
            filesystem: "NTFS".into(),
            kind,
            total: 200,
            free: 50,
        }
    }

    #[test]
    fn percent_full_rounds_the_share_in_use() {
        assert_eq!(percent_full(200, 50), 75);
        assert_eq!(percent_full(3, 1), 67);
        assert_eq!(percent_full(0, 0), 0);
        assert_eq!(percent_full(100, 100), 0);
    }

    #[test]
    fn drives_are_named_as_explorer_names_them() {
        assert_eq!(
            drive_label(&drive('C', "", DriveKind::Fixed)),
            "Local Disk (C:)"
        );
        assert_eq!(
            drive_label(&drive('D', "Data", DriveKind::Fixed)),
            "Data (D:)"
        );
        assert_eq!(
            drive_label(&drive('E', "", DriveKind::Removable)),
            "USB Drive (E:)"
        );
        assert_eq!(kind_name(DriveKind::Network), "Network Drive");
    }

    /// Final review M-19: Explorer lists drives by letter, whatever their labels say.
    #[test]
    fn this_pc_lists_drives_by_letter_whatever_their_labels() {
        let drives = [
            drive('E', "Backup", DriveKind::Fixed),
            drive('C', "", DriveKind::Fixed),
            drive('D', "Data", DriveKind::Fixed),
        ];
        let mut listing = Listing::new(SortSpec::default());
        listing.set_name_key(pc_name_key);
        listing.push_batch(&pc_entries(&drives));
        let names: Vec<String> = listing
            .window(0, usize::MAX)
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(names, ["Local Disk (C:)", "Data (D:)", "Backup (E:)"]);
    }

    #[test]
    fn each_drive_is_a_folder_entry_holding_its_total() {
        let entries = pc_entries(&[drive('C', "", DriveKind::Fixed)]);
        let c = &entries[0];
        assert_eq!(String::from_utf16_lossy(&c.name), "Local Disk (C:)");
        assert!(c.is_dir());
        assert_eq!(c.size, 200);
    }
}
