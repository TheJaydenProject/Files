//! Safe wrappers over Win32. This is the only Files crate allowed to contain
//! `unsafe`; every `unsafe` block carries a `// SAFETY:` comment.

mod fs;
mod theme;

pub use fs::replace_file;
pub use theme::apps_use_light_theme;
