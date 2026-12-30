#![forbid(unsafe_code)]
//! The resident helper (DESIGN §6.1): `files.exe --capture` keeps Files' icon in the
//! notification area, holds the capture keys and makes the captures (Slice 9). Main
//! watches it over the capture pipe and restarts it when it stops answering.

mod conflicts;
mod health;
mod helper;
mod hotkeys;
mod link;
mod messages;

pub use conflicts::{Conflict, conflicts, conflicts_in};
pub use health::{Beat, Health, PING_EVERY};
pub use helper::{HelperOptions, run_helper};
pub use hotkeys::{
    CaptureKey, Chord, HotkeyStatus, KeyBackend, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VK_S,
    VK_SNAPSHOT, register,
};
pub use link::{
    HelperCalls, HelperEnd, HelperLaunch, MainCalls, MainEnd, Supervisor, SupervisorCalls,
    TrayItem, supervise,
};
pub use messages::{CaptureSettings, KeysReport};
