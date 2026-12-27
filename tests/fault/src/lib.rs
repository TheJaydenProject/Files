//! Fault injection (Task 3.13, NFR-12): child programs that do what Files does, for the
//! tests to kill at random points, and what those tests share.

#![forbid(unsafe_code)]

use std::hash::{BuildHasher, RandomState};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

/// A number from the environment, or `default`.
pub fn env_number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// A random number below `bound` (0 for 0), from the standard library's seeded hasher.
pub fn random_below(bound: u64) -> u64 {
    if bound == 0 {
        return 0;
    }
    RandomState::new().hash_one(Instant::now()) % bound
}

/// A small virtual disk, formatted and mounted on a folder, detached when dropped.
/// diskpart needs administrator rights.
pub struct VirtualDisk {
    vhdx: PathBuf,
    place: PathBuf,
    /// The folder the disk is mounted on.
    pub mount: PathBuf,
}

fn diskpart(script: &str, place: &Path) -> std::process::Output {
    let file = place.join(format!("diskpart-{}.txt", random_below(u64::MAX)));
    std::fs::write(&file, script).unwrap();
    Command::new("diskpart")
        .arg("/s")
        .arg(&file)
        .output()
        .unwrap()
}

impl VirtualDisk {
    /// A `megabytes` disk in `place`, formatted `file_system` (ntfs, fat32, exfat).
    pub fn new(place: &Path, megabytes: u32, file_system: &str) -> VirtualDisk {
        let vhdx = place.join(format!("disk-{file_system}.vhdx"));
        let mount = place.join(format!("mnt-{file_system}"));
        std::fs::create_dir(&mount).unwrap();
        let made = diskpart(
            &format!(
                "create vdisk file=\"{v}\" maximum={megabytes} type=expandable\nselect vdisk file=\"{v}\"\nattach vdisk\ncreate partition primary\nformat fs={file_system} quick\nassign mount=\"{m}\"\n",
                v = vhdx.display(),
                m = mount.display()
            ),
            place,
        );
        assert!(
            made.status.success(),
            "diskpart: {}",
            String::from_utf8_lossy(&made.stdout)
        );
        VirtualDisk {
            vhdx,
            place: place.to_path_buf(),
            mount,
        }
    }
}

impl Drop for VirtualDisk {
    fn drop(&mut self) {
        let _ = diskpart(
            &format!(
                "select vdisk file=\"{}\"\ndetach vdisk\n",
                self.vhdx.display()
            ),
            &self.place,
        );
    }
}
