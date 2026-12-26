#![forbid(unsafe_code)]
//! Types shared by every Files crate.

mod address;
mod error;
mod sort;

pub use address::{Address, AddressError};
pub use error::{ErrorCode, IpcError};
pub use sort::SortField;
