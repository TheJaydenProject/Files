//! Checksum speed (DESIGN G4, 16; FR-9): one read feeding the algorithms chosen, on bytes
//! in memory, so CI measures the hashing and not a disk.
//!
//!   cargo bench -p files-index --bench hashing

use std::hint::black_box;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use files_index::{Algo, AlgoSet, hash_reader};

const BYTES: usize = 16 * 1024 * 1024;

fn hashing(c: &mut Criterion) {
    let data: Vec<u8> = (0..BYTES).map(|i| (i * 31 % 251) as u8).collect();
    let stop = AtomicBool::new(false);
    let mut group = c.benchmark_group("hashing");
    group.throughput(Throughput::Bytes(BYTES as u64));
    group.sample_size(20);
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(5));
    for (id, algos) in [
        ("sha256_16mib", AlgoSet::of(&[Algo::Sha256])),
        ("blake3_16mib", AlgoSet::of(&[Algo::Blake3])),
        ("all_six_16mib", AlgoSet::all()),
    ] {
        group.bench_function(id, |b| {
            b.iter(|| hash_reader(black_box(data.as_slice()), algos, &stop).unwrap());
        });
    }
    group.finish();
}

criterion_group!(benches, hashing);
criterion_main!(benches);
