//! NFR-7 (DESIGN 3.3): Files' copy job against robocopy on this PC. One big file, local to
//! local, must reach 95 % of robocopy's speed; 10,000 small files 90 % of robocopy /MT:8.
//!
//!   cargo run --release -p files-jobs --example copy-throughput -- <folder> [GiB] [files]
//!
//! Makes its test files in a new folder inside <folder> (one 10 GiB file and 10,000 files
//! of 4 KiB unless told otherwise), copies them each way twice, keeping each copier's
//! faster run so a cold first read decides nothing, prints the ratios and deletes the
//! folder it made. The big file needs twice its size free. FILES_PERF=1 fails a ratio
//! under its target.
//!
//! Files copies big files unbuffered (CopyFile2 with COPY_FILE_NO_BUFFERING), while plain
//! robocopy leaves writes in the cache when it exits; robocopy /J, unbuffered as Files is,
//! is shown beside it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use files_jobs::{CopyJob, CopyMode, JobProgress, JobState, Queue};

const MIB: u64 = 1024 * 1024;

fn main() -> std::io::Result<()> {
    let usage = "usage: copy-throughput <folder> [GiB] [small files]";
    let mut args = std::env::args().skip(1);
    let parent = PathBuf::from(args.next().expect(usage));
    let gib: u64 = args.next().map_or(10, |a| a.parse().expect(usage));
    let count: usize = args.next().map_or(10_000, |a| a.parse().expect(usage));
    let work = parent.join(format!("files-copy-throughput-{}", std::process::id()));
    std::fs::create_dir_all(&work)?;
    let measured = measure(&work, gib, count);
    std::fs::remove_dir_all(&work)?;
    let short = measured?;
    if short && std::env::var("FILES_PERF").as_deref() == Ok("1") {
        std::process::exit(1);
    }
    Ok(())
}

/// Measures both cases; true when a ratio fell under its target.
fn measure(work: &Path, gib: u64, count: usize) -> std::io::Result<bool> {
    let source = work.join("source");
    let target = work.join("target");
    std::fs::create_dir_all(&source)?;
    let big = source.join("big.bin");
    let started = Instant::now();
    write_big(&big, gib * 1024 * MIB)?;
    println!(
        "wrote {gib} GiB in {:.1} s",
        started.elapsed().as_secs_f64()
    );
    let small = source.join("small");
    std::fs::create_dir_all(&small)?;
    for i in 0..count {
        std::fs::write(small.join(format!("file-{i:05}.txt")), [b'x'; 4096])?;
    }

    let bytes = (gib * 1024 * MIB) as f64;
    let mut short = false;
    let plain = best(&target, || robocopy(&source, &target, &["big.bin"]))?;
    let unbuffered = best(&target, || robocopy(&source, &target, &["big.bin", "/J"]))?;
    let files = best(&target, || files_copy(&big, &target))?;
    let ratio = plain.as_secs_f64() / files.as_secs_f64();
    println!(
        "one {gib} GiB file: Files {:.0} MB/s, robocopy {:.0} MB/s (/J {:.0} MB/s): {:.1} % of robocopy (target 95 %)",
        bytes / MIB as f64 / files.as_secs_f64(),
        bytes / MIB as f64 / plain.as_secs_f64(),
        bytes / MIB as f64 / unbuffered.as_secs_f64(),
        ratio * 100.0
    );
    short |= ratio < 0.95;

    let threaded = best(&target, || {
        robocopy(&small, &target.join("small"), &["/E", "/MT:8"])
    })?;
    let files = best(&target, || files_copy(&small, &target))?;
    let ratio = threaded.as_secs_f64() / files.as_secs_f64();
    println!(
        "{count} files of 4 KiB: Files {:.2} s, robocopy /MT:8 {:.2} s: {:.1} % of robocopy /MT:8 (target 90 %)",
        files.as_secs_f64(),
        threaded.as_secs_f64(),
        ratio * 100.0
    );
    short |= ratio < 0.90;
    Ok(short)
}

/// Pseudo-random bytes, so no compression or sparse file makes the copy cheaper.
fn write_big(path: &Path, size: u64) -> std::io::Result<()> {
    let mut file =
        std::io::BufWriter::with_capacity(8 * MIB as usize, std::fs::File::create(path)?);
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut chunk = vec![0u8; MIB as usize];
    for _ in 0..size / MIB {
        for word in chunk.as_chunks_mut::<8>().0 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *word = state.to_le_bytes();
        }
        file.write_all(&chunk)?;
    }
    file.into_inner()?.sync_all()
}

/// The faster of two runs, emptying `target` before each.
fn best(
    target: &Path,
    mut copy: impl FnMut() -> std::io::Result<Duration>,
) -> std::io::Result<Duration> {
    let mut fastest = Duration::MAX;
    for _ in 0..2 {
        if target.exists() {
            std::fs::remove_dir_all(target)?;
        }
        std::fs::create_dir_all(target)?;
        fastest = fastest.min(copy()?);
    }
    Ok(fastest)
}

fn robocopy(from: &Path, to: &Path, args: &[&str]) -> std::io::Result<Duration> {
    let started = Instant::now();
    let status = Command::new("robocopy")
        .arg(from)
        .arg(to)
        .args(args)
        .args(["/NJH", "/NJS", "/NFL", "/NDL", "/NP", "/R:0", "/W:0"])
        .stdout(Stdio::null())
        .status()?;
    let took = started.elapsed();
    // robocopy's codes under 8 mean it copied what it was asked to.
    match status.code() {
        Some(code) if code < 8 => Ok(took),
        code => Err(std::io::Error::other(format!(
            "robocopy failed with {code:?}"
        ))),
    }
}

/// Files' own copy job, as the app runs it, into `target`.
fn files_copy(source: &Path, target: &Path) -> std::io::Result<Duration> {
    let (send, states) = mpsc::channel();
    let send = Mutex::new(send);
    let queue = Queue::new(|_| false);
    let started = Instant::now();
    queue.start(
        Box::new(CopyJob::new(
            vec![source.to_path_buf()],
            target.to_path_buf(),
            CopyMode::Copy,
        )),
        Arc::new(move |progress: JobProgress| {
            if let Ok(send) = send.lock() {
                let _ = send.send(progress.state);
            }
        }),
    );
    for state in states {
        match state {
            JobState::Done => return Ok(started.elapsed()),
            JobState::Failed | JobState::Cancelled => break,
            _ => {}
        }
    }
    Err(std::io::Error::other("Files' copy job didn't finish"))
}
