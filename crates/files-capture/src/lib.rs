#![forbid(unsafe_code)]
//! The resident helper (DESIGN §6.1): `files.exe --capture` keeps Files' icon in the
//! notification area and, from Slice 9, its hotkeys and screen captures. Main watches it
//! over the capture pipe and restarts it when it stops answering.

mod health;
mod helper;
mod link;

pub use health::{Beat, Health, PING_EVERY};
pub use helper::{HelperOptions, run_helper};
pub use link::{HelperEnd, HelperLaunch, MainEnd, Supervisor, TrayItem, supervise};
