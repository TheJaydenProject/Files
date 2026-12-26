//! Safe wrappers over Win32. This is the only Files crate allowed to contain
//! `unsafe`; every `unsafe` block carries a `// SAFETY:` comment.

mod caption;
mod dir;
mod fs;
mod seek;
mod shell;
mod shell_icon;
mod sort;
mod theme;
mod volume;
mod watch;
mod window;
mod window_menu;

pub use caption::{ButtonState, MaxButtonSink, SinkKind};
pub use dir::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, RawEntry,
    read_dir_batches, stat_entry,
};
pub use fs::replace_file;
pub use seek::seek_penalty;
pub use shell::shell_open;
pub use shell_icon::{ComApartment, ShellIcon, pump_messages, shell_icon_png, shell_type_name};
pub use sort::sort_key;
pub use theme::apps_use_light_theme;
pub use volume::{DriveInfo, DriveKind, can_be_ejected, drive_info, drives};
pub use watch::{WatchEvent, WatchHandle, watch_dir};
pub use window::{Rect, visible_rect};
pub use window_menu::show_window_menu;
