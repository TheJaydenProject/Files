#![forbid(unsafe_code)]
//! File icons and type names from the Windows shell (DESIGN 6): a pool of COM threads to
//! ask on, caches, and the `files-icon` URLs the window loads icons from. The Win32 calls
//! themselves live in files-win.

mod icons;
mod shellnew;
mod sta;
mod types;
mod url;

pub use icons::{IconSpec, icon_png};
pub use shellnew::{ShellNewItem, shellnew_items, template_path};
pub use sta::StaPool;
pub use types::{type_name, type_name_of};
pub use url::parse_icon_url;
