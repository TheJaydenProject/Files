//! E-2 (DESIGN §12): how fast a big folder is read into a sorted listing.
//!
//! Make the folder first:
//!   cargo run -p files-vfs --release --example make-big-folder -- "$env:TEMP\files-100k" 100000
//! then: cargo bench -p files-vfs --bench enumerate
//! FILES_BIG_FOLDER points it elsewhere, for example at a copy on a hard disk (E-6).

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use files_vfs::{Listing, SortSpec};

fn big_folder() -> PathBuf {
    let dir = std::env::var("FILES_BIG_FOLDER")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir().join("files-100k"));
    PathBuf::from(format!(r"\\?\{}", dir.display()))
}

fn read_into_listing(dir: &Path) -> usize {
    let mut listing = Listing::new(SortSpec::default());
    files_win::read_dir_batches(dir, &mut |batch| {
        listing.push_batch(batch);
        ControlFlow::Continue(())
    })
    .expect("the big folder exists; run the make-big-folder example first");
    listing.total()
}

fn enumerate(c: &mut Criterion) {
    let dir = big_folder();
    let entries = read_into_listing(&dir) as u64;
    let mut group = c.benchmark_group("enumerate");
    group.throughput(Throughput::Elements(entries));
    group.sample_size(10);
    group.bench_function("read, sort and merge", |b| {
        b.iter(|| read_into_listing(&dir))
    });
    group.finish();
}

criterion_group!(benches, enumerate);
criterion_main!(benches);
