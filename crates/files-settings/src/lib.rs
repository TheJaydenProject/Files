#![forbid(unsafe_code)]
//! Reads, validates and atomically writes the TOML files in the data folder.

mod config;
mod paths;
mod settings;
mod state;
mod store;
mod time;
mod watch;

pub use config::{
    Config, DateStyle, Favourite, FoldersConfig, KeyBinding, LookConfig, Material, Theme,
    TreeConfig, WindowConfig,
};
pub use paths::{APP_ID, DataDir};
pub use settings::{Settings, SettingsEvent};
pub use state::{
    Flags, FrameState, PaletteState, PaneState, RecentFolder, RecentState, State, TabState,
    WindowGeometry, WindowState, save_layout, save_palette, save_recent, save_window,
};
pub use store::{EditError, SettingsProblem, TomlStore};
pub use time::{datetime_from_unix_ms, unix_ms_of};
pub use watch::WatchGuard;
