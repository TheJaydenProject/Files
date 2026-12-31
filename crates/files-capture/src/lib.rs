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
mod overlay;
mod pacing;
mod power;
mod record;
mod snip;
mod still;
mod tray;

pub use conflicts::{Conflict, conflicts, conflicts_in};
pub use health::{Beat, Health, PING_EVERY};
pub use helper::{HelperOptions, run_helper};
pub use hotkeys::{
    CaptureKey, Chord, HotkeyStatus, KeyBackend, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VK_S,
    VK_SNAPSHOT, register,
};
pub use link::{
    CaptureRefusal, HelperCalls, HelperEnd, HelperLaunch, MainCalls, MainEnd, Supervisor,
    SupervisorCalls, TrayItem, supervise,
};
pub use messages::{
    CaptureDone, CaptureEvent, CaptureKind, CaptureRequest, CaptureSettings, KeysReport, LinkTray,
    RecordingState, RemotePc,
};
pub use overlay::{
    PickerInput, PickerKey, PickerOutcome, Point, Rect, RegionPicker, layout_key, monitors_under,
    region_on_screen, screens_now,
};
pub use pacing::{Pacer, drop_files};
pub use power::{KeepAwakeChoice, keeps_awake};
pub use record::{
    Control, Ended, Endings, RecordForm, RecordTarget, RecordingStats, SoundTrouble, gif_note,
    preset_size, record, recording_note, region_at_pointer,
};
pub use snip::take_still;
pub use still::{capture_path, compose, save_png, save_still};
pub use tray::{TrayChoice, TrayView, tray_choice, tray_menu};
