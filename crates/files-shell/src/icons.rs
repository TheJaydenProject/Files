//! Icons as PNG, kept once made.

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use files_win::ShellIcon;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum IconSpec {
    /// Any file with this extension (".pdf", or "" for none).
    Extension(String),
    /// A file's own icon: programs, icon files, shortcuts.
    Path(PathBuf),
    Folder,
    Drive(char),
}

/// Icons kept; past this the cache starts again, which is simpler than tracking use.
const CACHE_LIMIT: usize = 2048;

type Cache = HashMap<(IconSpec, u32), Vec<u8>>;

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn cache() -> MutexGuard<'static, Option<Cache>> {
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The icon for `spec` as a `size` x `size` PNG, from the cache or the shell. Run it on
/// a `StaPool` thread: the shell needs a COM single-threaded apartment.
pub fn icon_png(spec: IconSpec, size: u32) -> io::Result<Vec<u8>> {
    let spec = match spec {
        IconSpec::Extension(ext) => IconSpec::Extension(ext.to_lowercase()),
        IconSpec::Drive(letter) => IconSpec::Drive(letter.to_ascii_uppercase()),
        other => other,
    };
    let key = (spec, size);
    if let Some(png) = cache().as_ref().and_then(|c| c.get(&key)) {
        return Ok(png.clone());
    }
    let png = match &key.0 {
        IconSpec::Extension(ext) => files_win::shell_icon_png(ShellIcon::Extension(ext), size),
        IconSpec::Folder => files_win::shell_icon_png(ShellIcon::Folder, size),
        IconSpec::Drive(letter) => {
            let root = PathBuf::from(format!(r"{letter}:\"));
            files_win::shell_icon_png(ShellIcon::Path(&root), size)
        }
        IconSpec::Path(path) => files_win::shell_icon_png(ShellIcon::Path(path), size),
    }?;
    let mut cache = cache();
    let icons = cache.get_or_insert_with(HashMap::new);
    if icons.len() >= CACHE_LIMIT {
        icons.clear();
    }
    icons.insert(key, png.clone());
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StaPool;

    fn png_size(png: &[u8]) -> (u32, u32) {
        let at = |i: usize| u32::from_be_bytes(png[i..i + 4].try_into().unwrap());
        (at(16), at(20))
    }

    #[test]
    fn txt_icon_is_a_32px_png() {
        let b = StaPool::new(2)
            .run(|| icon_png(IconSpec::Extension(".txt".into()), 32))
            .unwrap();
        assert_eq!(&b[..4], b"\x89PNG");
        assert_eq!(png_size(&b), (32, 32));
    }

    #[test]
    fn a_drive_and_a_folder_have_icons_and_a_second_ask_is_cached() {
        let pool = StaPool::new(2);
        let drive = pool.run(|| icon_png(IconSpec::Drive('C'), 16)).unwrap();
        let folder = pool.run(|| icon_png(IconSpec::Folder, 16)).unwrap();
        assert_eq!((png_size(&drive), png_size(&folder)), ((16, 16), (16, 16)));
        let again = pool.run(|| icon_png(IconSpec::Folder, 16)).unwrap();
        assert_eq!(again, folder);
    }
}
