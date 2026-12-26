#![forbid(unsafe_code)]
//! Types shared by every Files crate.

mod address;
mod error;
mod names;
mod size;
mod sort;

pub use address::{Address, AddressError};
pub use error::{ErrorCode, IpcError};
pub use names::{NameProblem, name_problem};
pub use size::format_size;
pub use sort::SortField;
