//! Type names ("Text Document", "File folder"), kept once asked.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

static NAMES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// No extension starts with a NUL, so this key can't clash with one.
const FOLDER_KEY: &str = "\u{0}folder";

fn names() -> MutexGuard<'static, Option<HashMap<String, String>>> {
    NAMES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The shell's type name for files with `extension` (".txt", or "" for none). Any thread.
pub fn type_name(extension: &str) -> String {
    cached(extension.to_lowercase(), |ext| {
        files_win::shell_type_name(ext, false)
    })
}

/// The type name of an entry called `name`. The extension is what follows the last dot,
/// as Explorer reads it, so ".gitignore" has one and "ends." has none.
pub fn type_name_of(name: &str, is_dir: bool) -> String {
    if is_dir {
        return cached(FOLDER_KEY.to_owned(), |_| {
            files_win::shell_type_name("", true)
        });
    }
    let extension = match name.rfind('.') {
        Some(at) if at + 1 < name.len() => &name[at..],
        _ => "",
    };
    type_name(extension)
}

fn cached(key: String, ask: impl FnOnce(&str) -> String) -> String {
    if let Some(name) = names().as_ref().and_then(|n| n.get(&key)) {
        return name.clone();
    }
    // Asked outside the lock: the shell can take a while the first time.
    let name = ask(&key);
    names()
        .get_or_insert_with(HashMap::new)
        .insert(key, name.clone());
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_names_are_cached_and_not_empty() {
        assert!(!type_name(".txt").is_empty());
        assert_eq!(type_name(".TXT"), type_name(".txt"));
    }

    #[test]
    fn a_name_gives_its_type_as_explorer_reads_it() {
        assert_eq!(type_name_of("notes.txt", false), type_name(".txt"));
        assert_eq!(type_name_of(".gitignore", false), type_name(".gitignore"));
        assert_eq!(type_name_of("README", false), type_name(""));
        assert_eq!(type_name_of("ends.", false), type_name(""));
        assert_eq!(type_name_of("folder.txt", true), type_name_of("x", true));
        assert_ne!(type_name_of("x", true), type_name(""));
    }
}
