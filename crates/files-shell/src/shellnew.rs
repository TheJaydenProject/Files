//! The New submenu's items (DESIGN Part II): the Windows shell's registered "New" types,
//! named as Explorer names them, minus those Settings > New menu hides; the ones that
//! would run a program are flagged.

use std::path::PathBuf;

use files_win::{ShellNewKind, shell_new_entries};

use crate::type_name;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellNewItem {
    pub extension: String,
    /// The type's name: "Compressed (zipped) Folder".
    pub label: String,
    pub kind: ShellNewKind,
}

impl ShellNewItem {
    /// Whether making one would run a program, which Files flags and never does.
    pub fn could_run_a_program(&self) -> bool {
        matches!(
            self.kind,
            ShellNewKind::Command(_) | ShellNewKind::Handler(_)
        )
    }
}

/// The New submenu, sorted by name, without the extensions in `hidden`
/// (`[new_menu] hidden`, case ignored).
pub fn shellnew_items(hidden: &[String]) -> Vec<ShellNewItem> {
    let mut items: Vec<ShellNewItem> = shell_new_entries()
        .into_iter()
        .filter(|e| !hidden.iter().any(|h| h.eq_ignore_ascii_case(&e.extension)))
        .map(|e| ShellNewItem {
            label: type_name(&e.extension),
            extension: e.extension,
            kind: e.kind,
        })
        .collect();
    items.sort_by_key(|i| i.label.to_lowercase());
    items
}

/// Where a FileName template lives: the path itself when it is a full one, else the
/// first of the user's Templates, everyone's Templates and Windows' ShellNew folders that
/// holds it.
pub fn template_path(name: &str) -> Option<PathBuf> {
    let given = PathBuf::from(name);
    if given.is_absolute() {
        return given.is_file().then_some(given);
    }
    let in_dir = |var: &str, rest: &str| std::env::var_os(var).map(|d| PathBuf::from(d).join(rest));
    [
        in_dir("APPDATA", r"Microsoft\Windows\Templates"),
        in_dir("ProgramData", r"Microsoft\Windows\Templates"),
        in_dir("SystemRoot", "ShellNew"),
    ]
    .into_iter()
    .flatten()
    .map(|folder| folder.join(name))
    .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shellnew_lists_zip_by_name_and_flags_what_would_run_a_program() {
        let items = shellnew_items(&[]);
        let find = |items: &[ShellNewItem], ext: &str| {
            items
                .iter()
                .find(|i| i.extension.eq_ignore_ascii_case(ext))
                .cloned()
        };
        let zip = find(&items, ".zip").expect("Windows registers a new .zip");
        assert!(!zip.label.is_empty());
        assert!(!zip.could_run_a_program());
        let lnk = find(&items, ".lnk").expect("Windows registers a new shortcut");
        assert!(lnk.could_run_a_program());

        let hidden = shellnew_items(&[".ZIP".to_owned()]);
        assert_eq!(find(&hidden, ".zip"), None);
    }
}
