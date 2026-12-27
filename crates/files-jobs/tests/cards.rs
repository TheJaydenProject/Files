//! What a job card shows (Task 3.13, DESIGN Part II `ops.details`): the job's first 50
//! items by name with "and N more", and a pause, with the space numbers, when the target
//! disk fills up mid-copy (Review Focus 3).

mod common;

use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::Recorder;
use files_core::ErrorCode;
use files_jobs::{CopyEnv, CopyJob, CopyMode, JobState, Queue};
use files_win::CopyControl;

#[test]
fn a_job_lists_its_first_50_items_for_its_card() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let sources: Vec<_> = (0..60)
        .map(|i| {
            let file = src.path().join(format!("f{i:02}.txt"));
            fs::write(&file, "x").unwrap();
            file
        })
        .collect();
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let id = queue.start(
        Box::new(CopyJob::new(
            sources,
            dst.path().to_path_buf(),
            CopyMode::Copy,
        )),
        rec.sink(),
    );
    let last = rec.wait_end(id);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(last.listed.len(), 50);
    assert_eq!(last.listed[0], "f00.txt");
    assert_eq!(last.listed_more, 10);
}

/// Copies the first time as a full disk does (part written, then ERROR_DISK_FULL), and
/// for real after that.
fn fills_once(
    src: &Path,
    dst: &Path,
    progress: &mut dyn FnMut(u64, u64) -> CopyControl,
) -> io::Result<()> {
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    if CALLS.fetch_add(1, Ordering::SeqCst) == 0 {
        fs::write(dst, b"par")?;
        return Err(io::Error::from_raw_os_error(112));
    }
    files_win::copy_file(src, dst, progress)
}

#[test]
fn a_full_disk_mid_copy_deletes_the_partial_and_pauses() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let file = src.path().join("big.bin");
    fs::write(&file, vec![7u8; 4096]).unwrap();
    let env = CopyEnv {
        copy: fills_once,
        // Enough room by the count before it starts: the disk fills while it copies.
        free_space: |_| Ok(1_000_000),
        ..CopyEnv::default()
    };
    let job = CopyJob::new(vec![file], dst.path().to_path_buf(), CopyMode::Copy).with_env(env);
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let id = queue.start(Box::new(job), rec.sink());

    let paused = rec.wait_state(id, JobState::Paused);
    let why = paused.error.expect("a paused job says why");
    assert_eq!(why.code, ErrorCode::TooBig);
    assert!(
        why.message.starts_with("Not enough space on ") && why.message.contains("free"),
        "{}",
        why.message
    );
    assert_eq!(
        fs::read_dir(dst.path()).unwrap().count(),
        0,
        "the partial file is gone and nothing has the real name"
    );

    queue.resume(id);
    let last = rec.wait_end(id);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(
        fs::read(dst.path().join("big.bin")).unwrap(),
        vec![7u8; 4096]
    );
}
