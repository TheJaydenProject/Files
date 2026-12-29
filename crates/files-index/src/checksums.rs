//! Checksums (DESIGN FR-9): one read of a file feeds every algorithm asked for.

use std::fmt::Write as _;
use std::fs::Metadata;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Sha256, Sha512};

/// Read in 1 MiB pieces: big enough that the disk, not the calls, sets the pace.
const CHUNK: usize = 1024 * 1024;

/// The six algorithms, as Part II's checksum columns name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum Algo {
    Sha256,
    Md5,
    Sha1,
    Crc32,
    Blake3,
    Sha512,
}

impl Algo {
    pub const ALL: [Algo; 6] = [
        Algo::Sha256,
        Algo::Md5,
        Algo::Sha1,
        Algo::Crc32,
        Algo::Blake3,
        Algo::Sha512,
    ];

    /// The column's id: "sha256".
    pub fn id(self) -> &'static str {
        match self {
            Algo::Sha256 => "sha256",
            Algo::Md5 => "md5",
            Algo::Sha1 => "sha1",
            Algo::Crc32 => "crc32",
            Algo::Blake3 => "blake3",
            Algo::Sha512 => "sha512",
        }
    }

    /// As people write it: "SHA-256".
    pub fn title(self) -> &'static str {
        match self {
            Algo::Sha256 => "SHA-256",
            Algo::Md5 => "MD5",
            Algo::Sha1 => "SHA-1",
            Algo::Crc32 => "CRC32",
            Algo::Blake3 => "BLAKE3",
            Algo::Sha512 => "SHA-512",
        }
    }

    pub fn from_id(id: &str) -> Option<Algo> {
        Algo::ALL.into_iter().find(|algo| algo.id() == id)
    }

    fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// A set of algorithms.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AlgoSet(u8);

impl AlgoSet {
    pub fn of(algos: &[Algo]) -> AlgoSet {
        AlgoSet(algos.iter().fold(0, |bits, algo| bits | algo.bit()))
    }

    pub fn all() -> AlgoSet {
        AlgoSet::of(&Algo::ALL)
    }

    pub fn contains(self, algo: Algo) -> bool {
        self.0 & algo.bit() != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn iter(self) -> impl Iterator<Item = Algo> {
        Algo::ALL.into_iter().filter(move |&a| self.contains(a))
    }
}

/// A file's checksums, and the size and modified time it had while read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hashes {
    pub size: u64,
    pub modified_ms: i64,
    /// Lower-case hexadecimal, in `Algo::ALL`'s order.
    pub values: Vec<(Algo, String)>,
}

impl Hashes {
    pub fn get(&self, algo: Algo) -> Option<&str> {
        self.values
            .iter()
            .find(|(a, _)| *a == algo)
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HashError {
    #[error("Stopped.")]
    Stopped,
    /// Its size or modified time changed while it was read: the checksum would be wrong.
    #[error("It changed while it was being read.")]
    ChangedWhileReading,
    #[error("{0}")]
    Io(String),
}

/// One algorithm's running state.
enum Hasher {
    Sha256(Sha256),
    Md5(Md5),
    Sha1(Sha1),
    Crc32(crc32fast::Hasher),
    Blake3(Box<blake3::Hasher>),
    Sha512(Sha512),
}

impl Hasher {
    fn new(algo: Algo) -> Hasher {
        match algo {
            Algo::Sha256 => Hasher::Sha256(Sha256::new()),
            Algo::Md5 => Hasher::Md5(Md5::new()),
            Algo::Sha1 => Hasher::Sha1(Sha1::new()),
            Algo::Crc32 => Hasher::Crc32(crc32fast::Hasher::new()),
            Algo::Blake3 => Hasher::Blake3(Box::new(blake3::Hasher::new())),
            Algo::Sha512 => Hasher::Sha512(Sha512::new()),
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Hasher::Sha256(h) => h.update(data),
            Hasher::Md5(h) => h.update(data),
            Hasher::Sha1(h) => h.update(data),
            Hasher::Crc32(h) => h.update(data),
            Hasher::Blake3(h) => {
                h.update(data);
            }
            Hasher::Sha512(h) => h.update(data),
        }
    }

    fn finish(self) -> String {
        match self {
            Hasher::Sha256(h) => hex(&h.finalize()),
            Hasher::Md5(h) => hex(&h.finalize()),
            Hasher::Sha1(h) => hex(&h.finalize()),
            Hasher::Crc32(h) => format!("{:08x}", h.finalize()),
            Hasher::Blake3(h) => h.finalize().to_hex().to_string(),
            Hasher::Sha512(h) => hex(&h.finalize()),
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, b| {
            let _ = write!(text, "{b:02x}");
            text
        })
}

/// Feeds everything `reader` holds to `algos`, calling `between` with the bytes read so
/// far after each piece.
fn feed(
    mut reader: impl Read,
    algos: AlgoSet,
    cancel: &AtomicBool,
    between: &mut dyn FnMut(u64),
) -> Result<(Vec<(Algo, String)>, u64), HashError> {
    let mut hashers: Vec<(Algo, Hasher)> = algos.iter().map(|a| (a, Hasher::new(a))).collect();
    let mut buf = vec![0u8; CHUNK];
    let mut read = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(HashError::Stopped);
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(HashError::Io(e.to_string())),
        };
        read += n as u64;
        for (_, hasher) in &mut hashers {
            hasher.update(&buf[..n]);
        }
        between(read);
    }
    let values = hashers.into_iter().map(|(a, h)| (a, h.finish())).collect();
    Ok((values, read))
}

/// Checksums of everything `reader` holds, read once.
pub fn hash_reader(
    reader: impl Read,
    algos: AlgoSet,
    cancel: &AtomicBool,
) -> Result<Vec<(Algo, String)>, HashError> {
    feed(reader, algos, cancel, &mut |_| {}).map(|(values, _)| values)
}

/// A file's checksums, read once; ChangedWhileReading when its size or modified time
/// differ once read.
pub fn hash_file(path: &Path, algos: AlgoSet, cancel: &AtomicBool) -> Result<Hashes, HashError> {
    hash_file_watching(path, algos, cancel, &mut |_| {})
}

/// As `hash_file`, calling `between` with the bytes read so far after each 1 MiB: a job
/// shows its progress there, and may set `cancel` to stop mid-file.
pub fn hash_file_watching(
    path: &Path,
    algos: AlgoSet,
    cancel: &AtomicBool,
    between: &mut dyn FnMut(u64),
) -> Result<Hashes, HashError> {
    let io = |e: std::io::Error| HashError::Io(e.to_string());
    let before = std::fs::metadata(path).map_err(io)?;
    let file = std::fs::File::open(path).map_err(io)?;
    let (values, read) = feed(file, algos, cancel, between)?;
    let after = std::fs::metadata(path).map_err(io)?;
    let (size, modified_ms) = (before.len(), modified_ms(&before));
    if after.len() != size || self::modified_ms(&after) != modified_ms || read != size {
        return Err(HashError::ChangedWhileReading);
    }
    Ok(Hashes {
        size,
        modified_ms,
        values,
    })
}

/// A file's modified time in milliseconds since 1970, as listings keep it.
fn modified_ms(meta: &Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::atomic::Ordering;

    use super::*;

    #[test]
    fn known_vectors() {
        let values = hash_reader(&b"abc"[..], AlgoSet::all(), &AtomicBool::new(false)).unwrap();
        let get = |algo| {
            values
                .iter()
                .find(|(a, _)| *a == algo)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        assert_eq!(
            get(Algo::Sha256),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(get(Algo::Md5), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(get(Algo::Sha1), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(get(Algo::Crc32), "352441c2");
        assert_eq!(
            get(Algo::Blake3),
            "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
        );
        assert_eq!(
            get(Algo::Sha512),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
             2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        assert_eq!(Algo::from_id("crc32"), Some(Algo::Crc32));
        assert_eq!(Algo::Sha512.title(), "SHA-512");
    }

    /// Counts what is read through it.
    struct Counted<'a> {
        data: &'a [u8],
        read: usize,
        calls: usize,
    }

    impl Read for Counted<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(self.data.len() - self.read);
            buf[..n].copy_from_slice(&self.data[self.read..self.read + n]);
            self.read += n;
            self.calls += 1;
            Ok(n)
        }
    }

    #[test]
    fn one_pass_for_all_algorithms() {
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        let mut counted = Counted {
            data: &data,
            read: 0,
            calls: 0,
        };
        let all = hash_reader(&mut counted, AlgoSet::all(), &AtomicBool::new(false)).unwrap();
        assert_eq!(counted.read, data.len(), "every byte read exactly once");
        // A 1 MiB buffer: three full reads and the one that finds the end, not six passes.
        assert!(counted.calls <= 5, "{} reads", counted.calls);
        // Each value equals the one its algorithm gives alone.
        for algo in Algo::ALL {
            let alone =
                hash_reader(&data[..], AlgoSet::of(&[algo]), &AtomicBool::new(false)).unwrap();
            assert_eq!(alone.len(), 1);
            assert!(all.contains(&alone[0]), "{algo:?}");
        }
    }

    #[test]
    fn file_changing_during_hash_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("growing.log");
        std::fs::write(&path, vec![b'x'; 3 * 1024 * 1024]).unwrap();
        let mut appended = false;
        let answer =
            hash_file_watching(&path, AlgoSet::all(), &AtomicBool::new(false), &mut |_| {
                if !appended {
                    appended = true;
                    let mut log = std::fs::OpenOptions::new()
                        .append(true)
                        .open(&path)
                        .unwrap();
                    log.write_all(b"one more line\n").unwrap();
                }
            });
        assert_eq!(answer, Err(HashError::ChangedWhileReading));
        // Left alone, the same file hashes, with the size and time it had.
        let hashes =
            hash_file(&path, AlgoSet::of(&[Algo::Crc32]), &AtomicBool::new(false)).unwrap();
        assert_eq!(hashes.size, 3 * 1024 * 1024 + 14);
        assert!(hashes.get(Algo::Crc32).is_some());
        assert_eq!(hashes.get(Algo::Md5), None, "only what was asked for");
    }

    #[test]
    fn a_stopped_hash_says_so() {
        let cancel = AtomicBool::new(true);
        cancel.store(true, Ordering::SeqCst);
        assert_eq!(
            hash_reader(&[0u8; 10][..], AlgoSet::all(), &cancel),
            Err(HashError::Stopped)
        );
    }
}
