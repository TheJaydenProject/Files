//! A disk that fills mid-copy (Task 3.13, Review Focus 3), on a real 64 MB virtual disk:
//! the partial file is deleted and the job pauses with the space numbers. diskpart needs
//! administrator rights, so this runs in CI, whose runner has them.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use fault_tests::VirtualDisk;
use files_core::ErrorCode;
use files_jobs::{CopyEnv, CopyJob, CopyMode, JobProgress, JobState, Queue};

static FIRST_LOOK: AtomicBool = AtomicBool::new(true);

/// Plenty of room the first time asked, so the job starts; the truth after that, for the
/// numbers its pause gives.
fn room_at_first(path: &Path) -> std::io::Result<u64> {
    if FIRST_LOOK.swap(false, Ordering::SeqCst) {
        return Ok(u64::MAX);
    }
    files_win::free_space(path)
}

#[test]
#[ignore = "needs administrator rights for diskpart; CI runs it"]
fn disk_full_deletes_partial_and_pauses() {
    let place = tempfile::tempdir().unwrap();
    let disk = VirtualDisk::new(place.path(), 64, "ntfs");
    let mount = disk.mount.clone();
    let source = place.path().join("big.bin");
    fs::write(&source, vec![1u8; 100 << 20]).unwrap();

    let env = CopyEnv {
        free_space: room_at_first,
        ..CopyEnv::default()
    };
    let job = CopyJob::new(vec![source], mount.clone(), CopyMode::Copy).with_env(env);
    let (send, progress) = mpsc::channel::<JobProgress>();
    let send = Mutex::new(send);
    let queue = Queue::new(|_| false);
    let id = queue.start(
        Box::new(job),
        Arc::new(move |p: JobProgress| {
            if let Ok(send) = send.lock() {
                let _ = send.send(p);
            }
        }),
    );
    let paused = loop {
        let p = progress.recv_timeout(Duration::from_secs(120)).unwrap();
        assert!(
            !matches!(p.state, JobState::Done | JobState::Failed),
            "{:?}",
            p.error
        );
        if p.state == JobState::Paused {
            break p;
        }
    };
    let why = paused.error.expect("a paused job says why");
    assert_eq!(why.code, ErrorCode::TooBig);
    assert!(
        why.message.starts_with("Not enough space on "),
        "{}",
        why.message
    );
    let left: Vec<String> = fs::read_dir(&mount)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with('$') && name != "System Volume Information")
        .collect();
    assert!(left.is_empty(), "left on the full disk: {left:?}");
    queue.cancel(id);
}
