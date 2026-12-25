//! Makes a folder of empty files and 100 subfolders for the design-proving test
//! (DESIGN §16) and the folder-reading benchmark (E-2).
//!
//! cargo run -p files-vfs --release --example make-big-folder -- <folder> <files>

use std::path::PathBuf;
use std::time::Instant;

fn main() -> std::io::Result<()> {
    let usage = "usage: make-big-folder <folder> <number of files>";
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect(usage));
    let files: usize = args.next().and_then(|n| n.parse().ok()).expect(usage);
    let started = Instant::now();
    std::fs::create_dir_all(&dir)?;
    for i in 1..=100 {
        std::fs::create_dir_all(dir.join(format!("folder-{i:03}")))?;
    }
    for i in 1..=files {
        std::fs::File::create(dir.join(format!("file-{i:06}.txt")))?;
    }
    println!(
        "{files} files and 100 folders in {} after {:.1} s",
        dir.display(),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}
