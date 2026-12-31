//! Safe wrappers over Win32. This is the only Files crate allowed to contain
//! `unsafe`; every `unsafe` block carries a `// SAFETY:` comment.

mod acl;
mod assoc;
mod blank;
mod caption;
mod capture;
mod clipboard;
mod cloud;
mod compose;
mod console;
mod copy;
mod crash;
mod cred;
mod d3d;
mod delete;
mod desktop_switch;
mod dir;
mod dll;
mod dragdrop;
mod everything;
mod feed;
mod file_op;
mod folder_picker;
mod fs;
mod h264;
mod held;
mod hotkey;
mod input;
mod input_block;
mod instance;
mod link;
mod media;
mod media_read;
mod pdf;
mod picture;
mod pipe;
mod power;
mod preview_host;
mod process;
mod record_bar;
mod region_overlay;
mod registry;
mod seek;
mod session_end;
mod shared_memory;
mod shell;
mod shell_icon;
mod shell_menu;
mod shell_new;
mod shell_thumb;
mod sort;
mod sound;
mod space;
#[cfg(any(test, feature = "test-window"))]
mod test_window;
mod theme;
mod time;
mod toast;
mod tonemap;
mod tray;
mod viewed_bar;
mod volume;
mod watch;
mod window;
mod window_menu;
mod wnet;

pub use acl::{AceEntry, create_private_file, dacl_entries};
pub use assoc::{assoc_is_dangerous, assoc_open_command};
pub use blank::{BlankScreens, NEEDS_2004, can_blank, windows_build};
pub use caption::{ButtonState, MaxButtonSink, SinkKind};
pub use capture::{
    CapturedFrame, MonitorInfo, foreground_window, grab_monitor, grab_window, hdr_tonemap,
    monitors, pointer_position, set_hdr_tonemap, use_physical_pixels, virtual_desktop,
    visible_windows, window_bounds,
};
pub use clipboard::{ClipFormat, clipboard_get, clipboard_has, clipboard_set};
pub use cloud::{
    CloudFacts, CloudState, FILE_ATTRIBUTE_PINNED, FILE_ATTRIBUTE_UNPINNED, cloud_state,
    free_refusal, is_cloud_tag, pinned_attributes, set_cloud_keep, set_cloud_keep_with,
};
pub use compose::FrameComposer;
pub use console::attach_parent_console;
pub use copy::{CopyControl, copy_file, move_path, move_replacing};
pub use crash::write_minidumps_to;
pub use cred::{cred_delete, cred_read, cred_write};
pub use delete::{delete_permanently, delete_permanently_with};
pub use desktop_switch::DesktopSwitchWatch;
pub use dir::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, RawEntry,
    read_dir_batches, stat_entry,
};
pub use dll::{load_pdf_renderer_first, restrict_dll_search};
pub use dragdrop::{
    DragKeys, DropEffect, DropHandler, DropRegistration, Effects, drag_out, make_shortcut,
    register_drop_target, shortcut_target,
};
pub use everything::{EverythingHit, everything_is_loaded, everything_query};
pub use feed::{FeedSource, ScreenFeed};
pub use file_op::{BinItem, Recycled, recycle};
pub use folder_picker::pick_folder;
pub use fs::{file_id, file_identity, plain, replace_file, verbatim};
pub use h264::H264Encoder;
pub use held::{Holder, folder_holders, holders};
pub use hotkey::{HotkeyChord, KeyHook, register_hotkey, unregister_hotkey};
pub use input::{SentButton, SentInput, send_input};
pub use input_block::{InputBlock, LocalEvent, passes_input_block};
pub use instance::{NamedMutex, allow_set_foreground, create_named_mutex};
pub use link::copy_link;
pub use media::{
    AudioFormat, Gpu, GpuTexture, MediaInfo, Mp4Sink, VideoFormat, can_encode_h264, media_info,
};
pub use media_read::{Decoded, DecodedFrame, MediaReader, copy_range};
pub use pdf::{PdfError, PdfPagePng, pdf_page_png};
pub use picture::{
    PictureBytes, PictureFormat, bgra_dib_v5, bgra_png, encode_picture, picture_as_png,
    picture_for_clipboard,
};
pub use pipe::{
    PipeListener, pipe_client, pipe_client_pid, pipe_server, pipe_server_pid, pipe_waiting_bytes,
    pipe_wake,
};
pub use power::KeepAwake;
pub use preview_host::{HostError, PreviewHosting, Spot};
pub use process::{
    Elevated, StartWindow, enforce_redirection_trust, enforces_redirection_trust, image_path,
    is_elevated, process_cpu_time, process_names, process_user_sid, run_elevated, set_attributes,
    sha256, shell_started, terminate_if_image, terminate_process, user_sid,
};
pub use record_bar::{BarAction, RecordBar};
pub use region_overlay::{
    OverlayEvent, OverlayKey, OverlayPicture, OverlayView, run_region_overlay,
};
#[cfg(any(test, feature = "test-support"))]
pub use registry::test_sandbox;
pub use registry::{
    RegValue, hkcr_text, hkcu_delete_key_if_empty, hkcu_delete_tree, hkcu_delete_value, hkcu_get,
    hkcu_key_exists, hkcu_key_written, hkcu_set, hkcu_subkeys,
};
pub use seek::{disk_of, seek_penalty};
pub use session_end::{SessionEnd, watch_session_end};
pub use shared_memory::SharedMemory;
pub use shell::{open_with, pictures_folder, shell_open, show_properties};
pub use shell_icon::{ComApartment, ShellIcon, pump_messages, shell_icon_png, shell_type_name};
pub use shell_menu::{ShellChosen, shell_invoke, shell_menu, shell_verbs};
pub use shell_new::{ShellNewEntry, ShellNewKind, shell_new_entries};
pub use shell_thumb::{ShellThumbnail, shell_thumbnail};
pub use sort::sort_key;
pub use sound::{RECORDED, SoundCapture, SoundSource, qpc_now_100ns};
pub use space::{free_space, same_volume, volume_root};
#[cfg(any(test, feature = "test-window"))]
pub use test_window::TestWindow;
pub use theme::apps_use_light_theme;
pub use time::{LocalTime, local_now, utc_offset_minutes, utc_offset_minutes_at};
pub use toast::{register_app_id, show_toast};
pub use tray::{Tray, TrayEntry, TrayMenu, TrayPick, TrayQuitter};
pub use viewed_bar::ViewedBar;
pub use volume::{DriveInfo, DriveKind, can_be_ejected, drive_info, drive_kind, drives};
pub use watch::{WatchEvent, WatchHandle, watch_dir, watch_tree};
pub use window::{Rect, visible_rect};
pub use window_menu::show_window_menu;
pub use wnet::{logical_drives, net_share_names, wnet_add_connection, wnet_cancel_connection};
