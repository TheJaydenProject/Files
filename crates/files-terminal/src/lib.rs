//! The embedded terminal (DESIGN FR-15, 7.8): a shell in a pseudo-console.
#![forbid(unsafe_code)]

mod session;

pub use session::{Output, Session, ShellChoice, pick_shell, spawn};
