#![forbid(unsafe_code)]
//! Reads, validates and atomically writes the TOML files in the data folder.

mod config;
mod paths;
mod reading;
mod schema;
mod settings;
mod state;
mod store;
mod time;
mod watch;

pub use config::{
    ADMIN_MINUTES, AWAKE_MOST_HOURS, AdminConfig, AwakeConfig, BlankConfig, BookFlow, BooksConfig,
    BytesWidth, CacheConfig, CapturesConfig, Config, ConnectionConfig, ContextMenuConfig,
    CopyingConfig, DateStyle, DeletingConfig, EditorConfig, ExplorerConfig, Favourite,
    FoldersConfig, GitConfig, KeyBinding, LinkConfig, LookConfig, MAX_FPS, Material, NetConfig,
    NewMenuConfig, PastedPicturesConfig, PictureType, PicturesConfig, PinnedEntry,
    SIZES_MAX_ENTRIES, SearchConfig, SizesConfig, TerminalConfig, TerminalShell, Theme,
    ThumbsConfig, TreeConfig, UndoConfig, UpdateCheck, UpdatesConfig, ViewerConfig, WinEOpens,
    WindowConfig,
};
pub use paths::{APP_ID, DataDir};
pub use reading::{BookPos, PdfPos, PdfZoom, READING_KEPT, ReadingStore, ZoomWord, save_reading};
pub use schema::{SCHEMA_URL, config_schema};
pub use settings::{Settings, SettingsEvent};
pub use state::{
    CapturesState, EditorState, EditorTab, Flags, FrameState, LinkPeerState, LinkState,
    PaletteState, PaneState, RecentFolder, RecentState, STATE_VERSION, SavedWindow, State,
    TabState, WindowGeometry, WindowTabState, WorkspaceState, delete_workspace, save_captures,
    save_editor, save_flags, save_link_peers, save_palette, save_recent, save_ssh_keys,
    save_windows, save_workspace, unreadable_workspaces, update_link_host, update_ssh_key,
};
pub use store::{EditError, SettingsProblem, TomlStore};
pub use time::{datetime_from_unix_ms, unix_ms_of};
pub use watch::WatchGuard;
