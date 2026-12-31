//! The embedded terminal (DESIGN FR-15, 7.8): a shell in a pseudo-console.
#![forbid(unsafe_code)]

mod integration;
mod marks;
mod payload;
mod session;

pub use integration::{ShellOptions, spawn};
pub use marks::{Mark, MarkParser, names_a_known_place, parse_marks, parse_standard_marks};
pub use session::{Output, Session, ShellChoice, pick_shell};
