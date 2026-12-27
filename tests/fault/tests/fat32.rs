//! Deleting for good on FAT32 (final review C1): a volume without POSIX deletes gets the
//! classic one, read-only files included. diskpart needs administrator rights, so this
//! runs in CI, whose runner has them.

use std::fs;

use fault_tests::VirtualDisk;

#[test]
#[ignore = "needs administrator rights for diskpart; CI runs it"]
fn permanent_delete_works_on_fat32() {
    let place = tempfile::tempdir().unwrap();
    let disk = VirtualDisk::new(place.path(), 64, "fat32");
    let folder = disk.mount.join("folder");
    fs::create_dir(&folder).unwrap();
    let file = folder.join("ro.txt");
    fs::write(&file, "x").unwrap();
    let mut read_only = fs::metadata(&file).unwrap().permissions();
    read_only.set_readonly(true);
    fs::set_permissions(&file, read_only).unwrap();

    files_win::delete_permanently(&folder).unwrap();
    assert!(!folder.exists());
}
