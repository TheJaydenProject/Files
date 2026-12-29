#![forbid(unsafe_code)]
//! Types shared by every Files crate.

mod address;
mod error;
mod names;
mod safe_name;
mod size;
mod sort;

pub use address::{Address, AddressError};
pub use error::{ErrorCode, IpcError};
pub use names::{NameProblem, name_problem, plain_path_problem, plain_path_problem_in};
pub use safe_name::{SafeStyle, safe_name};
pub use size::format_size;
pub use sort::SortField;
