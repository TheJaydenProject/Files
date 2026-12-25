//! Reads each folder once into a sorted listing and prints how long it took. The
//! criterion bench warms the cache before it measures; run this right after a reboot
//! instead, and the first read of each folder is the cold figure (E-2, E-6).
//!
//! cargo run -p files-vfs --release --example read-big-folder -- <folder> [<folder>...]

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::time::Instant;

use files_vfs::{Listing, SortSpec};

fn main() -> std::io::Result<()> {
    for folder in std::env::args().skip(1) {
        let verbatim = PathBuf::from(format!(r"\\?\{}", std::path::absolute(&folder)?.display()));
        let started = Instant::now();
        let mut listing = Listing::new(SortSpec::default());
        files_win::read_dir_batches(&verbatim, &mut |batch| {
            listing.push_batch(batch);
            ControlFlow::Continue(())
        })?;
        let seconds = started.elapsed().as_secs_f64();
        println!(
            "{folder}: {} entries in {:.0} ms ({:.0} entries a second)",
            listing.total(),
            seconds * 1000.0,
            listing.total() as f64 / seconds
        );
    }
    Ok(())
}
