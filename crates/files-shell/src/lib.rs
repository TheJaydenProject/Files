#![forbid(unsafe_code)]
//! File icons, thumbnails and type names from the Windows shell (DESIGN 6), and the clipboard: a pool of COM threads to
//! ask on, caches, and the `files-icon` URLs the window loads icons from. The Win32 calls
//! themselves live in files-win.

mod clipboard;
mod contextmenu;
mod dragdrop;
mod explorer;
mod icons;
mod login;
mod picture_app;
mod preview_handler;
mod properties;
mod recycle_bin;
mod registry;
mod shellnew;
mod sta;
mod thumbs;
mod types;
mod uri;
mod url;

pub use clipboard::{
    ClipPicture, Clipboard, Pasting, SystemClipboard, copy_files, copy_paths, copy_picture,
    copy_text, pasted_name, what_to_paste,
};
pub use contextmenu::{Pinned, SlowEntries};
pub use dragdrop::{create_shortcuts, default_effect};
pub use explorer::{
    ADVANCED, FOLDER_VERBS, HOTKEYS, RECORD, RestoreReport, SNIP_RECORD, Takeover, TakeoverError,
    TakeoverOptions, TakeoverStatus, WIN_E,
};
pub use icons::{IconSpec, icon_png};
pub use login::{helper_at_login, set_helper_at_login};
pub use picture_app::{
    APP_NAME, PDF_PROGID, PICTURE_PROGID, pdf_app_registered, picture_app_registered,
    register_pdf_app, register_picture_app, unregister_pdf_app, unregister_picture_app,
};
pub use preview_handler::{
    PREVIEW_HANDLER_SHELLEX, preview_handler_for, registered_preview_handler,
};
pub use properties::{CAPS, Caps, Contents, count};
pub use recycle_bin::{BinEntry, bin_items, restore as restore_from_bin};
pub use registry::RegRoot;
pub use shellnew::{ShellNewItem, shellnew_items, template_path};
pub use sta::StaPool;
pub use thumbs::{
    ShellThumbs, THUMB_TIMEOUT, Thumb, ThumbCache, ThumbError, ThumbFormat, ThumbKey, ThumbRequest,
    ThumbSource, ThumbStats, Thumbnails,
};
pub use types::{type_name, type_name_of};
pub use uri::{
    AppLink, LinkError, parse_files_app, register_scheme, requires_confirmation, scheme_is_ours,
    scheme_opens, unregister_scheme,
};
pub use url::parse_icon_url;
