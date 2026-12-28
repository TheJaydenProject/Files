//! A crash that Rust's panic hook never sees leaves a minidump (DESIGN 13).

use std::path::PathBuf;
use std::process::Command;

/// Set in the child process this test starts, which crashes on purpose.
const CRASH_INTO: &str = "FILES_WIN_TEST_CRASH_INTO";

#[test]
fn a_crash_leaves_a_minidump() {
    if let Some(dir) = std::env::var_os(CRASH_INTO) {
        files_win::write_minidumps_to(PathBuf::from(dir));
        // SAFETY: none, on purpose: this child process is meant to die of the access
        // violation this write causes.
        unsafe { std::ptr::write_volatile(std::ptr::null_mut::<u8>(), 1) };
        unreachable!("the write above ends the process");
    }
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["a_crash_leaves_a_minidump", "--exact", "--test-threads=1"])
        .env(CRASH_INTO, dir.path())
        .status()
        .unwrap();
    assert!(!status.success(), "the child crashed");
    let dumps: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "dmp"))
        .collect();
    assert_eq!(dumps.len(), 1, "one minidump: {dumps:?}");
    assert!(std::fs::metadata(&dumps[0]).unwrap().len() > 0);
}
