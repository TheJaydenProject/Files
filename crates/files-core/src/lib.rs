#![forbid(unsafe_code)]
//! Types shared by every Files crate.

mod error;

pub use error::{ErrorCode, IpcError};
