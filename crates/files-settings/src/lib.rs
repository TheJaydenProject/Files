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
    ADMIN_MINUTES, AdminConfig, CapturesConfig, Config, ContextMenuConfig, DateStyle,
    DeletingConfig, ExplorerConfig, Favourite, FoldersConfig, GitConfig, KeyBinding, LookConfig,
    MAX_FPS, Material, NewMenuConfig, PastedPicturesConfig, PictureType, PicturesConfig,
    PinnedEntry, SearchConfig, SizesConfig, Theme, ThumbsConfig, TreeConfig, UndoConfig,
    UpdateCheck, UpdatesConfig, ViewerConfig, WinEOpens, WindowConfig,
};
pub use paths::{APP_ID, DataDir};
pub use settings::{Settings, SettingsEvent};
pub use state::{
    CapturesState, Flags, FrameState, PaletteState, PaneState, RecentFolder, RecentState,
    STATE_VERSION, SavedWindow, State, TabState, WindowGeometry, WindowTabState, save_captures,
    save_flags, save_palette, save_recent, save_windows,
};
pub use store::{EditError, SettingsProblem, TomlStore};
pub use time::{datetime_from_unix_ms, unix_ms_of};
pub use watch::WatchGuard;
