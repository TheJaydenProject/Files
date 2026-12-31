//! Batch rename (`Ctrl+M`, DESIGN Part II `rename.dialog`): the chosen items as the dialog
//! lists them, its live preview, and the job that renames them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use files_core::{ErrorCode, IpcError};
use files_jobs::{BatchRenameJob, JobId, JobProgress, RenameItem, RenameOutcome, RenamePlan, Rule};
use serde::{Deserialize, Serialize};
use tauri::Manager;
use tauri::ipc::Channel;

use crate::AppState;
use crate::commands::ops::{Items, job_sink, resolve};

#[derive(Debug, Deserialize, specta::Type)]
pub struct RenameSourcesRequest {
    pub items: Items,
}

/// One item the dialog lists: where it is, and what the rules read of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RenameSource {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    #[specta(type = u32)]
    pub modified_ms: i64,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct BatchRenameRequest {
    pub sources: Vec<RenameSource>,
    pub rules: Vec<Rule>,
}

/// The live preview: what the rules make of each item, with the counts.
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RenamePreview {
    pub plan: RenamePlan,
    /// "Couldn't check for clashes: …" when a folder couldn't be read.
    pub clash_problem: Option<String>,
}

/// What the rules read of the item at `path`. A link counts as itself, never followed; a
/// name like `a.` is read as itself through its verbatim path, not as its neighbour `a`.
fn source_of(path: &Path) -> Result<RenameSource, IpcError> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| IpcError::new(ErrorCode::Invalid, "A drive can't be renamed by rules."))?;
    let meta = std::fs::symlink_metadata(files_win::verbatim(path))?;
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    Ok(RenameSource {
        path: path.display().to_string(),
        name,
        is_dir: meta.is_dir() && !meta.file_type().is_symlink(),
        modified_ms,
    })
}

/// What `rules` make of `sources`, each folder read for names taken, dates read with the
/// offset `offset_at` gives for each file's own moment; a rule that can't run is refused
/// with its number.
fn plan_of(
    sources: &[RenameSource],
    rules: &[Rule],
    offset_at: &dyn Fn(i64) -> i32,
) -> Result<(RenamePlan, Option<String>), IpcError> {
    let items: Vec<RenameItem> = sources
        .iter()
        .map(|source| RenameItem {
            folder: Path::new(&source.path)
                .parent()
                .map(|folder| folder.display().to_string())
                .unwrap_or_default(),
            name: source.name.clone(),
            is_dir: source.is_dir,
            modified_ms: source.modified_ms,
        })
        .collect();
    files_jobs::plan_on_disk(&items, rules, offset_at)
        .map_err(|e| IpcError::new(ErrorCode::Invalid, e.to_string()))
}

/// The renames a plan holds: each renamed item's path and new name.
fn renames_of(sources: &[RenameSource], plan: &RenamePlan) -> Vec<(PathBuf, String)> {
    sources
        .iter()
        .zip(&plan.outcomes)
        .filter_map(|(source, outcome)| match outcome {
            RenameOutcome::Renamed { name } => Some((PathBuf::from(&source.path), name.clone())),
            _ => None,
        })
        .collect()
}

/// The chosen items, as the rename dialog lists them, in the pane's order.
#[tauri::command(async)]
pub fn rename_sources(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: RenameSourcesRequest,
) -> Result<Vec<RenameSource>, IpcError> {
    resolve(request.items, &window, &state)?
        .iter()
        .map(|path| source_of(path))
        .collect()
}

/// The dialog's live preview of `request.rules` on its items.
#[tauri::command(async)]
pub fn rename_preview(request: BatchRenameRequest) -> Result<RenamePreview, IpcError> {
    let (plan, clash_problem) = plan_of(
        &request.sources,
        &request.rules,
        &files_win::utc_offset_minutes_at,
    )?;
    Ok(RenamePreview {
        plan,
        clash_problem,
    })
}

/// Renames what the preview shows, as a job on `channel` that Stop renaming cancels; one
/// undo step reverses the batch. Planned again here, as the preview may be a moment old.
#[tauri::command(async)]
pub fn rename_run(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: BatchRenameRequest,
    channel: Channel<JobProgress>,
) -> Result<JobId, IpcError> {
    let renames = renames_to_run(&request)?;
    let job = BatchRenameJob::new(renames).journal(Arc::clone(&state.journal));
    let sink = job_sink(window.app_handle(), "Rename", channel, |_| {});
    Ok(state.jobs.start(Box::new(job), sink))
}

/// The renames to run for `request`, planned again here, as the preview may be a moment
/// old; refused when there are none. Every handler showing one of them is unloaded
/// first: a handler given the path holds the file its own way (13A second round, Y5).
fn renames_to_run(request: &BatchRenameRequest) -> Result<Vec<(PathBuf, String)>, IpcError> {
    let (plan, _) = plan_of(
        &request.sources,
        &request.rules,
        &files_win::utc_offset_minutes_at,
    )?;
    let renames = renames_of(&request.sources, &plan);
    if renames.is_empty() {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Nothing would be renamed.",
        ));
    }
    let paths: Vec<PathBuf> = renames.iter().map(|(path, _)| path.clone()).collect();
    crate::commands::preview::release(&paths);
    Ok(renames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_odd_name_is_read_as_itself_not_its_neighbour() {
        // `a.` beside a folder `a`: a plain path to `a.` reaches the folder, as Windows
        // drops the trailing dot, so its facts come through its verbatim path (B-19).
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("a")).unwrap();
        let odd = d.path().join("a.");
        std::fs::write(files_win::verbatim(&odd), "trailing dot").unwrap();
        let source = source_of(&odd).unwrap();
        assert_eq!(source.name, "a.");
        assert!(!source.is_dir, "the folder beside it was read");
    }

    #[test]
    fn a_preview_and_its_run_rename_only_what_it_shows() {
        let d = tempfile::tempdir().unwrap();
        for name in ["foo_bar.txt", "plain.txt", "taken_x.txt", "taken - x.txt"] {
            std::fs::write(d.path().join(name), "x").unwrap();
        }
        std::fs::create_dir(d.path().join("my_folder")).unwrap();
        let sources: Vec<RenameSource> = ["foo_bar.txt", "plain.txt", "taken_x.txt", "my_folder"]
            .iter()
            .map(|name| source_of(&d.path().join(name)).unwrap())
            .collect();
        assert_eq!(sources[0].name, "foo_bar.txt");
        assert!(sources[3].is_dir && !sources[0].is_dir);
        assert!(sources[0].modified_ms > 0);
        let (plan, problem) = plan_of(&sources, &[Rule::default()], &|_| 0).unwrap();
        assert_eq!(problem, None);
        assert_eq!(
            plan.outcomes,
            [
                RenameOutcome::Renamed {
                    name: "foo - bar.txt".to_owned()
                },
                RenameOutcome::Unchanged,
                RenameOutcome::Skipped {
                    reason: "“taken - x.txt” is already there.".to_owned()
                },
                RenameOutcome::Renamed {
                    name: "my - folder".to_owned()
                },
            ]
        );
        assert_eq!(
            renames_of(&sources, &plan),
            [
                (d.path().join("foo_bar.txt"), "foo - bar.txt".to_owned()),
                (d.path().join("my_folder"), "my - folder".to_owned()),
            ]
        );
        // A rule that can't run is refused with its number.
        let bad = Rule {
            find: None,
            pattern: "%q".to_owned(),
        };
        let refused = plan_of(&sources, &[bad], &|_| 0).unwrap_err();
        assert_eq!(
            (refused.code, refused.message.as_str()),
            (ErrorCode::Invalid, "Rule 1: '%q' is not a part of a date")
        );
    }

    #[test]
    fn a_batch_rename_unloads_the_handlers_of_what_it_renames_first() {
        // Y5: a preview handler given one of these paths holds the file its own way.
        let d = tempfile::tempdir().unwrap();
        for name in ["foo_bar.txt", "plain.txt"] {
            std::fs::write(d.path().join(name), "x").unwrap();
        }
        let request = BatchRenameRequest {
            sources: ["foo_bar.txt", "plain.txt"]
                .iter()
                .map(|name| source_of(&d.path().join(name)).unwrap())
                .collect(),
            rules: vec![Rule::default()],
        };
        let _ = crate::commands::preview::take_released();
        let renamed = d.path().join("foo_bar.txt");
        assert_eq!(
            renames_to_run(&request).unwrap(),
            [(renamed.clone(), "foo - bar.txt".to_owned())]
        );
        assert_eq!(crate::commands::preview::take_released(), [renamed]);
    }
}
