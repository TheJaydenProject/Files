//! Safe wrappers over Win32. This is the only Files crate allowed to contain
//! `unsafe`; every `unsafe` block carries a `// SAFETY:` comment.

mod caption;
mod copy;
mod dir;
mod fs;
mod link;
mod seek;
mod shell;
mod shell_icon;
mod sort;
mod space;
mod theme;
mod volume;
mod watch;
mod window;
mod window_menu;

pub use caption::{ButtonState, MaxButtonSink, SinkKind};
pub use copy::{CopyControl, copy_file, move_path, move_replacing};
pub use dir::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, RawEntry,
    read_dir_batches, stat_entry,
};
pub use fs::{file_id, replace_file};
pub use link::copy_link;
pub use seek::{disk_of, seek_penalty};
pub use shell::shell_open;
pub use shell_icon::{ComApartment, ShellIcon, pump_messages, shell_icon_png, shell_type_name};
pub use sort::sort_key;
pub use space::{free_space, same_volume, volume_root};
pub use theme::apps_use_light_theme;
pub use volume::{DriveInfo, DriveKind, can_be_ejected, drive_info, drives};
pub use watch::{WatchEvent, WatchHandle, watch_dir};
pub use window::{Rect, visible_rect};
pub use window_menu::show_window_menu;
