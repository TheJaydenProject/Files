//! Safe wrappers over Win32. This is the only Files crate allowed to contain
//! `unsafe`; every `unsafe` block carries a `// SAFETY:` comment.

mod assoc;
mod caption;
mod clipboard;
mod console;
mod copy;
mod crash;
mod cred;
mod delete;
mod dir;
mod dll;
mod dragdrop;
mod everything;
mod file_op;
mod fs;
mod held;
mod instance;
mod link;
mod pdf;
mod picture;
mod pipe;
mod process;
mod registry;
mod seek;
mod shared_memory;
mod shell;
mod shell_icon;
mod shell_menu;
mod shell_new;
mod shell_thumb;
mod sort;
mod space;
mod theme;
mod time;
mod toast;
mod tray;
mod volume;
mod watch;
mod window;
mod window_menu;
mod wnet;

pub use assoc::{assoc_is_dangerous, assoc_open_command};
pub use caption::{ButtonState, MaxButtonSink, SinkKind};
pub use clipboard::{ClipFormat, clipboard_get, clipboard_has, clipboard_set};
pub use console::attach_parent_console;
pub use copy::{CopyControl, copy_file, move_path, move_replacing};
pub use crash::write_minidumps_to;
pub use cred::{cred_delete, cred_read, cred_write};
pub use delete::{delete_permanently, delete_permanently_with};
pub use dir::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, RawEntry,
    read_dir_batches, stat_entry,
};
pub use dll::restrict_dll_search;
pub use dragdrop::{
    DragKeys, DropEffect, DropHandler, DropRegistration, Effects, drag_out, make_shortcut,
    register_drop_target, shortcut_target,
};
pub use everything::{EverythingHit, everything_is_loaded, everything_query};
pub use file_op::{BinItem, Recycled, recycle};
pub use fs::{file_id, file_identity, plain, replace_file, verbatim};
pub use held::{Holder, folder_holders, holders};
pub use instance::{NamedMutex, allow_set_foreground, create_named_mutex};
pub use link::copy_link;
pub use pdf::{PdfError, PdfPagePng, pdf_page_png};
pub use picture::{
    PictureBytes, PictureFormat, encode_picture, picture_as_png, picture_for_clipboard,
};
pub use pipe::{
    PipeListener, pipe_client, pipe_client_pid, pipe_server, pipe_server_pid, pipe_waiting_bytes,
    pipe_wake,
};
pub use process::{
    Elevated, StartWindow, enforce_redirection_trust, enforces_redirection_trust, image_path,
    is_elevated, process_user_sid, run_elevated, set_attributes, sha256, terminate_process,
    user_sid,
};
pub use registry::{
    RegValue, hkcu_delete_key_if_empty, hkcu_delete_tree, hkcu_delete_value, hkcu_get,
    hkcu_key_exists, hkcu_set,
};
pub use seek::{disk_of, seek_penalty};
pub use shared_memory::SharedMemory;
pub use shell::{open_with, shell_open, show_properties};
pub use shell_icon::{ComApartment, ShellIcon, pump_messages, shell_icon_png, shell_type_name};
pub use shell_menu::{ShellChosen, shell_invoke, shell_menu, shell_verbs};
pub use shell_new::{ShellNewEntry, ShellNewKind, shell_new_entries};
pub use shell_thumb::{ShellThumbnail, shell_thumbnail};
pub use sort::sort_key;
pub use space::{free_space, same_volume, volume_root};
pub use theme::apps_use_light_theme;
pub use time::{LocalTime, local_now, utc_offset_minutes, utc_offset_minutes_at};
pub use toast::{register_app_id, show_toast};
pub use tray::{Tray, TrayPick, TrayQuitter};
pub use volume::{DriveInfo, DriveKind, can_be_ejected, drive_info, drive_kind, drives};
pub use watch::{WatchEvent, WatchHandle, watch_dir, watch_tree};
pub use window::{Rect, visible_rect};
pub use window_menu::show_window_menu;
pub use wnet::{logical_drives, net_share_names, wnet_add_connection, wnet_cancel_connection};
