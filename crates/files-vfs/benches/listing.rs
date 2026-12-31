//! Listing and sorting speed (DESIGN G4, 16): what CI compares from commit to commit, and
//! the reference PC against its stored numbers. No folder on disk is needed: the entries
//! are made in memory, as a folder read would hand them over.
//!
//!   cargo bench -p files-vfs --bench listing
//!
//! FILES_BENCH_SLOWER=30 makes each listing run 30 % slower on purpose, to show the CI
//! check catching a regression (scripts/check-bench.py).

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use files_vfs::{Listing, SortField, SortSpec};
use files_win::{FILE_ATTRIBUTE_DIRECTORY, RawEntry};

const ENTRIES: usize = 100_000;

/// A folder's worth of entries: names with numbers in them (natural order matters), one
/// in fifty a folder, in the order a disk might give them.
fn entries() -> Vec<RawEntry> {
    (0..ENTRIES)
        .map(|i| {
            let n = (i * 7_919) % ENTRIES;
            let name = match n % 4 {
                0 => format!("Report {n} final.docx"),
                1 => format!("IMG_{n:06}.jpg"),
                2 => format!("notes-{}.txt", n % 997),
                _ => format!("Projekt Übersicht {n}"),
            };
            RawEntry {
                name: name.encode_utf16().collect(),
                attributes: if n.is_multiple_of(50) {
                    FILE_ATTRIBUTE_DIRECTORY
                } else {
                    0
                },
                size: (n as u64) * 1_337,
                created: 0,
                modified: 133_000_000_000_000_000 + n as i64,
                accessed: 0,
                file_id: n as u128 + 1,
                reparse_tag: 0,
            }
        })
        .collect()
}

/// The extra share of each run to spend on purpose (FILES_BENCH_SLOWER, in percent).
fn slower() -> f64 {
    std::env::var("FILES_BENCH_SLOWER")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .map_or(0.0, |p| p / 100.0)
}

fn wait_extra(took: Duration, share: f64) {
    if share <= 0.0 {
        return;
    }
    let until = Instant::now() + took.mul_f64(share);
    while Instant::now() < until {
        std::hint::spin_loop();
    }
}

fn listing(c: &mut Criterion) {
    let batch = entries();
    let share = slower();
    let mut group = c.benchmark_group("listing");
    group.throughput(Throughput::Elements(ENTRIES as u64));
    group.sample_size(20);
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(5));
    group.bench_function("read_and_sort_100k", |b| {
        b.iter(|| {
            let start = Instant::now();
            let mut listing = Listing::new(SortSpec::default());
            listing.push_batch(black_box(&batch));
            let total = listing.total();
            wait_extra(start.elapsed(), share);
            total
        });
    });
    let mut listing = Listing::new(SortSpec::default());
    listing.push_batch(&batch);
    let by_size = SortSpec {
        field: SortField::Size,
        descending: true,
        ..SortSpec::default()
    };
    group.bench_function("sort_by_size_and_back_100k", |b| {
        b.iter(|| {
            listing.set_sort(black_box(by_size));
            listing.set_sort(black_box(SortSpec::default()));
            listing.total()
        });
    });
    let names: Vec<Vec<u16>> = batch.iter().map(|e| e.name.clone()).collect();
    group.bench_function("sort_keys_100k", |b| {
        b.iter(|| {
            names
                .iter()
                .map(|name| files_win::sort_key(black_box(name)).len())
                .sum::<usize>()
        });
    });
    group.finish();
}

criterion_group!(benches, listing);
criterion_main!(benches);
