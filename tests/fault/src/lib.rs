//! Fault injection (Task 3.13, NFR-12): child programs that do what Files does, for the
//! tests to kill at random points, and what those tests share.

#![forbid(unsafe_code)]

use std::hash::{BuildHasher, RandomState};
use std::time::Instant;

/// A number from the environment, or `default`.
pub fn env_number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// A random number below `bound` (0 for 0), from the standard library's seeded hasher.
pub fn random_below(bound: u64) -> u64 {
    if bound == 0 {
        return 0;
    }
    RandomState::new().hash_one(Instant::now()) % bound
}
