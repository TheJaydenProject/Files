//! Renaming one file or folder where it is (Part II `F2`), checked against Windows' rules;
//! a change of case only is a rename too.

use std::io;
use std::path::{Path, PathBuf};

use files_core::{ErrorCode, IpcError, name_problem};

use crate::create::already_there;

/// Gives `path` the name `name` in the same folder; the new path, in `path`'s form.
pub fn rename(path: &Path, name: &str) -> Result<PathBuf, IpcError> {
    if let Some(problem) = name_problem(name) {
        return Err(IpcError::new(ErrorCode::Invalid, problem.explain(name)));
    }
    // In `\\?\` form, so a name such as `nul` or `a.` is the one renamed, never another a
    // plain path would reach (B-19).
    let from = files_win::verbatim(path);
    let to = from.with_file_name(name);
    let only_case = from
        .file_name()
        .is_some_and(|old| old.to_string_lossy().to_lowercase() == name.to_lowercase());
    if !only_case && std::fs::symlink_metadata(&to).is_ok() {
        return Err(already_there(name));
    }
    match files_win::move_path(&from, &to) {
        Ok(()) => Ok(path.with_file_name(name)),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(already_there(name)),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use files_core::ErrorCode;

    use super::*;

    fn names(dir: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn rename_refuses_forbidden_names() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "a").unwrap();
        let refused = rename(&file, "a:b").unwrap_err();
        assert_eq!(refused.code, ErrorCode::Invalid);
        assert_eq!(
            refused.message,
            "“a:b” holds “:”, which Windows doesn't allow in a name."
        );
        assert_eq!(names(dir.path()), ["a.txt"]);
    }

    #[test]
    fn rename_changes_only_case() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "a").unwrap();
        assert_eq!(rename(&file, "A.txt").unwrap(), dir.path().join("A.txt"));
        assert_eq!(names(dir.path()), ["A.txt"]);
    }

    #[test]
    fn rename_refuses_a_name_that_is_taken() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "a").unwrap();
        fs::write(dir.path().join("b.txt"), "b").unwrap();
        let refused = rename(&dir.path().join("a.txt"), "b.txt").unwrap_err();
        assert_eq!(refused.code, ErrorCode::Invalid);
        assert_eq!(refused.message, "“b.txt” is already there.");
        assert_eq!(fs::read_to_string(dir.path().join("b.txt")).unwrap(), "b");
    }
}
