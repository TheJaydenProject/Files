//! The editor's folder pane (Alt+E): a folder's entries, files found by name
//! (Ctrl+Shift+N) and text found in them (Ctrl+Shift+F, Slice 6's content search).

use std::ops::ControlFlow;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use files_core::{ErrorCode, IpcError};
use serde::{Deserialize, Serialize};

use crate::commands::ops::full_path;

/// One entry of a folder in the pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FolderEntry {
    pub name: String,
    pub is_dir: bool,
}

/// One file holding the text searched for, at its first match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FolderHit {
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub preview: String,
}

/// Whether an entry is one the pane keeps back while hidden files are off (Ctrl+H): the
/// hidden or system attribute, or a name starting with a dot, as the panes do.
fn is_hidden(attributes: u32, name: &str) -> bool {
    attributes & (files_win::FILE_ATTRIBUTE_HIDDEN | files_win::FILE_ATTRIBUTE_SYSTEM) != 0
        || name.starts_with('.')
}

/// A folder's entries, folders first, each part by name whatever its case; read through
/// `\\?\`, so a folder named `x.` is the one read (B-19).
pub(crate) fn list_folder(path: &Path, hidden: bool) -> std::io::Result<Vec<FolderEntry>> {
    let mut entries = Vec::new();
    files_win::read_dir_batches(&files_win::verbatim(path), &mut |batch| {
        for entry in batch {
            let name = String::from_utf16_lossy(&entry.name);
            if hidden || !is_hidden(entry.attributes, &name) {
                entries.push(FolderEntry {
                    name,
                    is_dir: entry.is_dir(),
                });
            }
        }
        ControlFlow::Continue(())
    })?;
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

/// Ctrl+Shift+N: files under `root` whose names hold every word typed, up to `limit`.
pub(crate) fn find_files(
    root: &Path,
    text: &str,
    hidden: bool,
    limit: usize,
    should_stop: &dyn Fn() -> bool,
) -> Result<Vec<String>, String> {
    let query = files_index::NameQuery {
        text: text.to_owned(),
        match_case: false,
        regex: false,
    };
    let visible = files_index::Visible {
        hidden,
        system: hidden,
    };
    let found = std::cell::RefCell::new(Vec::new());
    files_index::search_names(
        root,
        &query,
        visible,
        &|| found.borrow().len() >= limit || should_stop(),
        &mut |batch| {
            let mut found = found.borrow_mut();
            for item in batch {
                let name = String::from_utf16_lossy(&item.entry.name);
                if item.entry.is_dir() || (!hidden && name.starts_with('.')) {
                    continue;
                }
                if found.len() < limit {
                    found.push(item.folder.join(name).display().to_string());
                }
            }
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(found.into_inner())
}

/// Ctrl+Shift+F: the files under `root` holding the text (or a line matching the regular
/// expression), each at its first match, up to `limit`; Slice 6's content search.
#[allow(clippy::too_many_arguments)]
pub(crate) fn search_folder(
    root: &Path,
    text: &str,
    match_case: bool,
    regex: bool,
    hidden: bool,
    limit: usize,
    should_stop: &dyn Fn() -> bool,
) -> Result<Vec<FolderHit>, String> {
    let query = files_index::ContentQuery {
        text: text.to_owned(),
        match_case,
        regex,
    };
    let visible = files_index::Visible {
        hidden,
        system: hidden,
    };
    let hits = std::cell::RefCell::new(Vec::new());
    files_index::search_contents(
        root,
        &query,
        visible,
        &|| hits.borrow().len() >= limit || should_stop(),
        &mut |batch| {
            let mut hits = hits.borrow_mut();
            for hit in batch {
                if hits.len() >= limit {
                    break;
                }
                hits.push(FolderHit {
                    path: hit
                        .folder
                        .join(String::from_utf16_lossy(&hit.entry.name))
                        .display()
                        .to_string(),
                    line: u32::try_from(hit.line).unwrap_or(u32::MAX),
                    column: u32::try_from(hit.column).unwrap_or(u32::MAX),
                    preview: hit.preview,
                });
            }
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(hits.into_inner())
}

/// Each find or search counts up; one that is no longer the newest stops.
static FINDS: AtomicU64 = AtomicU64::new(0);
static SEARCHES: AtomicU64 = AtomicU64::new(0);
/// Files found by name at most, and files with the text at most.
const FIND_LIMIT: usize = 200;
const SEARCH_LIMIT: usize = 500;

#[derive(Debug, Deserialize, specta::Type)]
pub struct FolderListRequest {
    pub path: String,
    pub hidden: bool,
}

/// A folder's entries for the editor's folder pane.
#[tauri::command(async)]
pub fn editor_folder_list(request: FolderListRequest) -> Result<Vec<FolderEntry>, IpcError> {
    let path = full_path(&request.path)?;
    list_folder(&path, request.hidden).map_err(|e| {
        let error = IpcError::from(e);
        IpcError {
            message: format!("“{}”: {}", path.display(), error.message),
            ..error
        }
    })
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct FindFilesRequest {
    pub root: String,
    pub text: String,
    pub hidden: bool,
}

/// Ctrl+Shift+N in the editor: files under the folder pane's folder by name; a newer
/// find stops this one.
#[tauri::command(async)]
pub fn editor_find_files(request: FindFilesRequest) -> Result<Vec<String>, IpcError> {
    let root = full_path(&request.root)?;
    let mine = FINDS.fetch_add(1, Ordering::SeqCst) + 1;
    let stale = || FINDS.load(Ordering::SeqCst) != mine;
    find_files(&root, &request.text, request.hidden, FIND_LIMIT, &stale)
        .map_err(|e| IpcError::new(ErrorCode::Invalid, e))
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchFolderRequest {
    pub root: String,
    pub text: String,
    pub match_case: bool,
    pub regex: bool,
    pub hidden: bool,
}

/// Ctrl+Shift+F in the editor: the text in the files under the folder pane's folder; a
/// newer search, or editor_search_stop, stops this one.
#[tauri::command(async)]
pub fn editor_search_folder(request: SearchFolderRequest) -> Result<Vec<FolderHit>, IpcError> {
    let root = full_path(&request.root)?;
    let mine = SEARCHES.fetch_add(1, Ordering::SeqCst) + 1;
    let stale = || SEARCHES.load(Ordering::SeqCst) != mine;
    search_folder(
        &root,
        &request.text,
        request.match_case,
        request.regex,
        request.hidden,
        SEARCH_LIMIT,
        &stale,
    )
    .map_err(|e| IpcError::new(ErrorCode::Invalid, e))
}

/// Stops the editor's search in the folder.
#[tauri::command(async)]
pub fn editor_search_stop() {
    SEARCHES.fetch_add(1, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt;

    use super::*;

    const HIDDEN: u32 = 0x2;

    #[test]
    fn the_pane_lists_folders_first_and_keeps_hidden_ones_back() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("src")).unwrap();
        fs::create_dir(d.path().join(".git")).unwrap();
        fs::write(d.path().join("b.txt"), "b").unwrap();
        fs::write(d.path().join("A.md"), "a").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .attributes(HIDDEN)
            .open(d.path().join("secret.txt"))
            .unwrap();
        let names = |hidden| {
            list_folder(d.path(), hidden)
                .unwrap()
                .into_iter()
                .map(|e| format!("{}{}", e.name, if e.is_dir { "\\" } else { "" }))
                .collect::<Vec<_>>()
        };
        assert_eq!(names(false), ["src\\", "A.md", "b.txt"]);
        assert_eq!(
            names(true),
            [".git\\", "src\\", "A.md", "b.txt", "secret.txt"]
        );
    }

    #[test]
    fn a_file_is_found_by_name_anywhere_under_the_folder() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join(r"a\b")).unwrap();
        fs::create_dir(d.path().join("notes")).unwrap();
        fs::write(d.path().join(r"a\notes.md"), "").unwrap();
        fs::write(d.path().join(r"a\b\old notes.txt"), "").unwrap();
        fs::write(d.path().join("other.txt"), "").unwrap();
        let mut found = find_files(d.path(), "notes", false, 100, &|| false).unwrap();
        found.sort();
        let under = |p: &str| d.path().join(p).display().to_string();
        assert_eq!(found, [under(r"a\b\old notes.txt"), under(r"a\notes.md")]);
        // No more than asked for.
        assert_eq!(
            find_files(d.path(), "t", false, 1, &|| false)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn text_in_the_folder_is_found_at_each_files_first_match() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("x.txt"), "hello\nworld foo\nfoo again\n").unwrap();
        fs::write(d.path().join("y.md"), "nothing here\n").unwrap();
        fs::write(d.path().join("z.bin"), b"\x00\x01foo").unwrap();
        let hits = search_folder(d.path(), "foo", false, false, false, 100, &|| false).unwrap();
        assert_eq!(
            hits,
            [FolderHit {
                path: d.path().join("x.txt").display().to_string(),
                line: 2,
                column: 7,
                preview: "world foo".to_owned(),
            }]
        );
        assert!(search_folder(d.path(), "(", false, true, false, 100, &|| false).is_err());
    }
}
