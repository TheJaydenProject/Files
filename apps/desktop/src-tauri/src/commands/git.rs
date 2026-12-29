//! Git state in the panes and the tree (DESIGN Part II "Git overlays"): the status line's
//! words, the tree's badges, and word to the windows when a repository's state moves.

use std::path::Path;
use std::sync::Arc;

use files_core::{Address, ErrorCode, IpcError};
use files_index::{GitBadge, RepoMap};
use serde::{Deserialize, Serialize};
use tauri::Manager;
use tauri_specta::Event;

use crate::AppState;

/// A repository's words for a pane's status line (Part II): the branch, a green tick and
/// "clean", how the branch stands against its upstream, and conflicts.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GitLine {
    /// The branch, or the commit's short id when HEAD is detached; empty with a note.
    pub branch: String,
    pub clean: bool,
    /// "2 ahead, 1 behind origin/main" or "Up to date with origin/main".
    pub tracking: Option<String>,
    /// "1 in conflict".
    pub conflicts: Option<String>,
    /// Set instead of the rest when the state couldn't be read.
    pub note: Option<String>,
}

/// The status line's words for `work_tree` once its state has been read, or failed to be.
pub fn git_line(map: &RepoMap, work_tree: &Path) -> Option<GitLine> {
    if let Some(note) = map.note(work_tree) {
        return Some(GitLine {
            note: Some(note),
            ..GitLine::default()
        });
    }
    let status = map.status(work_tree)?;
    let summary = &status.summary;
    Some(GitLine {
        branch: summary.branch.clone(),
        clean: summary.clean,
        tracking: files_index::ahead_behind_text(summary),
        conflicts: files_index::conflicts_text(summary),
        note: None,
    })
}

/// Sent to every window when a repository's state has been read again: the tree asks for
/// its badges again.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct GitChanged {
    pub work_tree: String,
}

/// The repository map; each read it makes reaches the panes and the windows.
pub fn start_repos(app: &tauri::AppHandle) -> Arc<RepoMap> {
    let handle = app.clone();
    RepoMap::new(move |work_tree| {
        handle.state::<AppState>().panes.git_read(work_tree);
        let changed = GitChanged {
            work_tree: work_tree.display().to_string(),
        };
        if let Err(e) = changed.emit(&handle) {
            tracing::warn!(error = %e, "the windows didn't hear of a git state read");
        }
    })
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GitBadgesRequest {
    /// A folder the tree shows, as an address the panes accept.
    pub folder: String,
    /// Its subfolders' names, as the tree has them.
    pub names: Vec<String>,
}

/// The tree's badges for a folder's subfolders, in the order of `names`: None outside the
/// repositories the tabs show, while git state is hidden, and for clean ones unless
/// `git.clean` marks them.
#[tauri::command(async)]
pub fn git_badges(
    state: tauri::State<'_, AppState>,
    request: GitBadgesRequest,
) -> Result<Vec<Option<GitBadge>>, IpcError> {
    let folder = Address::parse(&request.folder)
        .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))?;
    Ok(state.panes.git_badges(&folder, &request.names))
}
