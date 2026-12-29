//! New folders and files (Part II: New Folder, New text file, New…, the New submenu), each
//! name checked against Windows' rules first; half a file never stays.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use files_core::{ErrorCode, IpcError, name_problem};

use crate::clash::keep_both_name;

/// What a new file holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewContent {
    Empty,
    Bytes(Vec<u8>),
    /// A copy of a template file.
    CopyOf(PathBuf),
}

/// A file to make: a name to take as given, or a default that takes the lowest free
/// number when it is taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewFile {
    name: String,
    takes_a_free_name: bool,
    content: NewContent,
}

impl NewFile {
    pub fn named(name: impl Into<String>, content: NewContent) -> Self {
        Self {
            name: name.into(),
            takes_a_free_name: false,
            content,
        }
    }

    pub fn default_named(name: impl Into<String>, content: NewContent) -> Self {
        Self {
            name: name.into(),
            takes_a_free_name: true,
            content,
        }
    }
}

/// Makes "New folder" in `dir`, or the lowest free "New folder (N)"; its name.
pub fn new_folder(dir: &Path) -> Result<String, IpcError> {
    // In a folder such as `x.`, never the `x` a plain path would reach (B-19).
    let dir = &files_win::verbatim(dir);
    loop {
        let name = free_name(dir, "New folder");
        match fs::create_dir(dir.join(&name)) {
            Ok(()) => return Ok(name),
            // Taken in the meantime: the next number.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// Makes `file` in `dir`; its name.
pub fn new_file(dir: &Path, file: &NewFile) -> Result<String, IpcError> {
    if let Some(problem) = name_problem(&file.name) {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            problem.explain(&file.name),
        ));
    }
    let dir = &files_win::verbatim(dir);
    loop {
        let name = if file.takes_a_free_name {
            free_name(dir, &file.name)
        } else {
            file.name.clone()
        };
        match create_new(&dir.join(&name), &file.content) {
            Ok(()) => return Ok(name),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && file.takes_a_free_name => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(already_there(&name)),
            Err(e) => return Err(e.into()),
        }
    }
}

pub(crate) fn already_there(name: &str) -> IpcError {
    IpcError::new(ErrorCode::Invalid, format!("“{name}” is already there."))
}

/// `name` while it is free in `dir`, else the lowest free numbered one.
fn free_name(dir: &Path, name: &str) -> String {
    let taken = |n: &str| fs::symlink_metadata(dir.join(n)).is_ok();
    if taken(name) {
        keep_both_name(name, &taken)
    } else {
        name.to_owned()
    }
}

/// Creates `path`, which mustn't exist yet, holding `content`.
fn create_new(path: &Path, content: &NewContent) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let written = match content {
        NewContent::Empty => Ok(()),
        NewContent::Bytes(bytes) => file.write_all(bytes),
        NewContent::CopyOf(template) => {
            fs::File::open(template).and_then(|mut t| io::copy(&mut t, &mut file).map(drop))
        }
    };
    if written.is_err() {
        drop(file);
        let _ = fs::remove_file(path);
    }
    written
}

#[cfg(test)]
mod tests {
    use std::fs;

    use files_core::ErrorCode;

    use super::*;

    #[test]
    fn new_folder_picks_a_free_name() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(new_folder(dir.path()).unwrap(), "New folder");
        assert_eq!(new_folder(dir.path()).unwrap(), "New folder (2)");
        assert!(dir.path().join("New folder (2)").is_dir());
    }

    #[test]
    fn a_new_file_takes_a_free_default_name_and_its_content() {
        let dir = tempfile::tempdir().unwrap();
        let text = NewFile::default_named("New Text Document.txt", NewContent::Empty);
        assert_eq!(
            new_file(dir.path(), &text).unwrap(),
            "New Text Document.txt"
        );
        assert_eq!(
            new_file(dir.path(), &text).unwrap(),
            "New Text Document (2).txt"
        );
        let data = NewFile::named("a.bin", NewContent::Bytes(vec![1, 2, 3]));
        new_file(dir.path(), &data).unwrap();
        assert_eq!(fs::read(dir.path().join("a.bin")).unwrap(), [1, 2, 3]);
    }

    #[test]
    fn a_name_that_is_taken_or_forbidden_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let named = |name| NewFile::named(name, NewContent::Empty);
        new_file(dir.path(), &named("a.txt")).unwrap();
        let taken = new_file(dir.path(), &named("a.txt")).unwrap_err();
        assert_eq!(taken.code, ErrorCode::Invalid);
        assert_eq!(taken.message, "“a.txt” is already there.");
        let forbidden = new_file(dir.path(), &named("con.txt")).unwrap_err();
        assert_eq!(
            forbidden.message,
            "Windows keeps “con.txt” as a device name."
        );
    }
}
