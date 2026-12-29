//! E-3 (DESIGN 12): how long the shell takes to make thumbnails, by file type, and how
//! long a screenful takes on Files' four threads.
//!
//! cargo run --release -p files-shell --example thumb-latency -- <folder> [px]
//!
//! Run it on fresh copies for a cold figure (Windows hasn't cached them yet), then again
//! for a warm one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use files_shell::{
    ShellThumbs, THUMB_TIMEOUT, Thumb, ThumbError, ThumbKey, ThumbRequest, Thumbnails,
};

/// A screenful in the thumbnails view, as NFR-10 counts it.
const SCREEN: usize = 60;

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().expect("usage: thumb-latency <folder> [px]"));
    let px: u32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(256);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&folder)
        .expect("the folder can't be read")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();

    // One at a time: each time is the shell's alone.
    let one = Thumbnails::new(Arc::new(ShellThumbs), None, 1, THUMB_TIMEOUT);
    let mut by_type: BTreeMap<String, (Vec<u128>, u32, u32)> = BTreeMap::new();
    let mut all = Vec::new();
    let (mut jpeg, mut png) = ((0usize, 0usize), (0usize, 0usize));
    for file in &files {
        let started = Instant::now();
        let answer = ask(&one, file, px);
        let ms = started.elapsed().as_millis();
        let ext = file
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let entry = by_type.entry(ext).or_default();
        match answer {
            Ok(thumb) => {
                let tally = match thumb.format {
                    files_shell::ThumbFormat::Jpeg => &mut jpeg,
                    files_shell::ThumbFormat::Png => &mut png,
                };
                *tally = (tally.0 + 1, tally.1 + thumb.bytes.len());
                entry.0.push(ms);
                all.push(ms);
            }
            Err(ThumbError::None) => entry.1 += 1,
            Err(_) => entry.2 += 1,
        }
    }
    println!("{} files at {px} px, one at a time:", files.len());
    println!("type    made  median    p95    max  no thumbnail  failed or slow");
    for (ext, (times, none, failed)) in &mut by_type {
        times.sort_unstable();
        println!(
            "{ext:<6} {:>5} {:>7} {:>6} {:>6} {none:>13} {failed:>15}",
            times.len(),
            at(times, 50),
            at(times, 95),
            times.last().copied().unwrap_or(0)
        );
    }
    all.sort_unstable();
    println!(
        "all    {:>5} {:>7} {:>6} {:>6}",
        all.len(),
        at(&all, 50),
        at(&all, 95),
        all.last().copied().unwrap_or(0)
    );

    for (name, (count, bytes)) in [("JPEG", jpeg), ("PNG", png)] {
        if let Some(each) = bytes.checked_div(count) {
            println!("{count} {name}, {each} bytes each on average");
        }
    }

    // A screenful at once on four threads, as a thumbnails view asks.
    let four = Thumbnails::new(Arc::new(ShellThumbs), None, 4, THUMB_TIMEOUT);
    let screen: Vec<&PathBuf> = files.iter().take(SCREEN).collect();
    let (tx, rx) = mpsc::channel();
    let started = Instant::now();
    for file in &screen {
        let tx = tx.clone();
        four.request(request(file, px), move |answer| {
            let _ = tx.send(answer.is_ok());
        });
    }
    let made = (0..screen.len())
        .filter(|_| rx.recv_timeout(Duration::from_secs(30)).unwrap_or(false))
        .count();
    println!(
        "a screenful ({} files, {made} with thumbnails) on 4 threads: {} ms",
        screen.len(),
        started.elapsed().as_millis()
    );
}

fn request(file: &Path, px: u32) -> ThumbRequest {
    ThumbRequest {
        key: ThumbKey::new(file, 0, 0, 0, px),
        path: file.to_path_buf(),
        px,
        visible: true,
    }
}

fn ask(thumbs: &Thumbnails, file: &Path, px: u32) -> Result<Thumb, ThumbError> {
    let (tx, rx) = mpsc::channel();
    thumbs.request(request(file, px), move |answer| {
        let _ = tx.send(answer);
    });
    rx.recv_timeout(Duration::from_secs(30))
        .unwrap_or(Err(ThumbError::Timeout))
}

fn at(sorted: &[u128], percent: usize) -> u128 {
    let rank = (sorted.len() * percent).div_ceil(100);
    sorted.get(rank.saturating_sub(1)).copied().unwrap_or(0)
}
