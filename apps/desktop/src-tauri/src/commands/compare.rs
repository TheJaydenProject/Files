//! Comparing the two panes' folders and syncing them (DESIGN B-15). The last comparison
//! is kept, so a sync copies exactly what its preview listed, and only once.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use files_core::{ErrorCode, IpcError};
use files_jobs::{
    CompareBy, CompareRow, JobId, JobProgress, SyncAction, SyncDirection, SyncJob, sync_plan,
};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

use crate::AppState;

/// The most entries on one side that a comparison takes (decided here: Part II has no
/// number). More is refused with the count, rather than hung on.
const MAX_ENTRIES: usize = 50_000;

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CompareRequest {
    pub left: String,
    pub right: String,
    pub by: CompareBy,
}

/// The copies each direction makes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SyncPlans {
    pub left_to_right: Vec<SyncAction>,
    pub right_to_left: Vec<SyncAction>,
    pub both: Vec<SyncAction>,
}

/// Why each side has no recycle bin, in words; None where it has one. The older files a
/// sync replaces there can't be brought back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NoBinSides {
    pub left: Option<String>,
    pub right: Option<String>,
}

/// A comparison, as the Compare dialog shows it, and the name its sync asks by.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    #[specta(type = u32)]
    pub id: u64,
    pub rows: Vec<CompareRow>,
    pub plans: SyncPlans,
    /// When these two folders were last synced, in ms since 1970.
    #[specta(type = Option<u32>)]
    pub last_sync_ms: Option<i64>,
    pub no_bin: NoBinSides,
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SyncRequest {
    /// The comparison whose preview is applied.
    #[specta(type = u32)]
    pub comparison: u64,
    pub direction: SyncDirection,
    /// The person agreed that the older files it replaces where there is no recycle bin
    /// go for good.
    #[serde(default)]
    pub replace_for_good: bool,
}

/// The last comparison: its folders and plans.
struct Kept {
    id: u64,
    left: PathBuf,
    right: PathBuf,
    plans: SyncPlans,
    /// Whether its both-ways sync leaves the folders agreeing (files_jobs::settles).
    settles_both: bool,
}

/// What a sync takes from the kept comparison.
#[derive(Debug)]
struct Taken {
    left: PathBuf,
    right: PathBuf,
    actions: Vec<SyncAction>,
    /// Whether the sync's time may become the pair's last sync.
    settles: bool,
}

static LAST: Mutex<Option<Kept>> = Mutex::new(None);
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// The rows and plans of two folders, `visible` saying whether hidden and system entries
/// count. Two folders one inside the other are refused: a sync would copy into itself.
fn compare_pair(
    left: &Path,
    right: &Path,
    by: CompareBy,
    visible: (bool, bool),
    last_sync_ms: Option<i64>,
) -> Result<(Vec<CompareRow>, SyncPlans), IpcError> {
    let (one, other) = (resolved(left)?, resolved(right)?);
    if is_within(&one, &other) || is_within(&other, &one) {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "One folder is inside the other. Compare two folders side by side.",
        ));
    }
    let (hidden, system) = visible;
    let left_entries = files_jobs::list_tree(left, hidden, system, MAX_ENTRIES)?;
    let right_entries = files_jobs::list_tree(right, hidden, system, MAX_ENTRIES)?;
    let rows = files_jobs::compare(
        &left_entries,
        &right_entries,
        by,
        last_sync_ms,
        &mut |path| files_jobs::same_contents(&left.join(path), &right.join(path)),
    );
    let plans = SyncPlans {
        left_to_right: sync_plan(&rows, SyncDirection::LeftToRight),
        right_to_left: sync_plan(&rows, SyncDirection::RightToLeft),
        both: sync_plan(&rows, SyncDirection::Both),
    };
    Ok((rows, plans))
}

/// Why `folder` has no recycle bin, in words; None when it has one.
fn bin_reason(folder: &Path) -> Option<String> {
    files_jobs::bin_refusal(folder, files_win::drive_kind(folder)).map(|r| r.explain().to_owned())
}

/// The folder at `path` as Windows names it, links resolved, to tell nesting.
fn resolved(path: &Path) -> Result<PathBuf, IpcError> {
    match std::fs::canonicalize(path) {
        Ok(found) if found.is_dir() => Ok(found),
        _ => Err(IpcError::new(
            ErrorCode::NotFound,
            format!("There's no folder at “{}”.", path.display()),
        )),
    }
}

/// Whether `inner` is `outer` or inside it, as Windows compares names: ignoring case.
fn is_within(inner: &Path, outer: &Path) -> bool {
    let inner = inner.to_string_lossy().to_lowercase();
    let outer = outer.to_string_lossy().to_lowercase();
    let outer = outer.trim_end_matches('\\');
    inner == outer || inner.starts_with(&format!(r"{outer}\"))
}

/// Takes the plan of comparison `id` in `direction`: its folders and copies, and whether
/// the sync settles the pair. The comparison is used up, so one preview is applied once.
fn take_plan(
    kept: &mut Option<Kept>,
    id: u64,
    direction: SyncDirection,
) -> Result<Taken, IpcError> {
    let Some(comparison) = kept.as_ref().filter(|k| k.id == id) else {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "That comparison is out of date. Compare again.",
        ));
    };
    let plan = match direction {
        SyncDirection::LeftToRight => &comparison.plans.left_to_right,
        SyncDirection::RightToLeft => &comparison.plans.right_to_left,
        SyncDirection::Both => &comparison.plans.both,
    };
    if plan.is_empty() {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Nothing to copy that way: the folders already agree.",
        ));
    }
    let actions = plan.clone();
    let comparison = kept.take().expect("found just now");
    Ok(Taken {
        left: comparison.left,
        right: comparison.right,
        actions,
        settles: direction == SyncDirection::Both && comparison.settles_both,
    })
}

fn last() -> std::sync::MutexGuard<'static, Option<Kept>> {
    LAST.lock().unwrap_or_else(PoisonError::into_inner)
}

/// "Compare the two panes…": both folders listed and compared, with each direction's
/// copies for the preview. Off the window's thread: it walks two trees, and reads files
/// when contents are compared.
//
// SIMPLIFICATION: a plain command, so a long comparison (contents of big files) shows
// only "Comparing…", with no progress and no Stop; MAX_ENTRIES bounds the walk, not the
// reading. Upgrade: run it as a job with its card, as Find duplicates does.
#[tauri::command(async)]
pub fn compare_folders(
    state: tauri::State<'_, AppState>,
    request: CompareRequest,
) -> Result<Comparison, IpcError> {
    let (left, right) = (folder(&request.left)?, folder(&request.right)?);
    let last_sync_ms = state.journal.synced(&left, &right).unwrap_or_else(|e| {
        tracing::warn!(problem = %e.message, "a pair's last sync couldn't be read");
        None
    });
    let (rows, plans) = compare_pair(
        &left,
        &right,
        request.by,
        state.panes.visibility(),
        last_sync_ms,
    )?;
    let no_bin = NoBinSides {
        left: bin_reason(&left),
        right: bin_reason(&right),
    };
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed) + 1;
    *last() = Some(Kept {
        id,
        left,
        right,
        plans: plans.clone(),
        settles_both: files_jobs::settles(&rows, SyncDirection::Both),
    });
    Ok(Comparison {
        id,
        rows,
        plans,
        last_sync_ms,
        no_bin,
    })
}

/// "Sync": the copies comparison `comparison` previewed in `direction`, as one job whose
/// progress arrives on `channel`, undone as one.
#[tauri::command(async)]
pub fn compare_sync(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    request: SyncRequest,
    channel: Channel<JobProgress>,
) -> Result<JobId, IpcError> {
    let taken = take_plan(&mut last(), request.comparison, request.direction)?;
    let job = SyncJob::new(taken.left, taken.right, taken.actions)
        .settling(taken.settles)
        .replacing_for_good(request.replace_for_good)
        .journal(Arc::clone(&state.journal));
    let sink = crate::commands::ops::job_sink(&app, "Sync", channel, |_| {});
    Ok(state.jobs.start(Box::new(job), sink))
}

/// A full path from the window, never a relative one or a device.
fn folder(text: &str) -> Result<PathBuf, IpcError> {
    crate::commands::ops::full_path(text)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;

    const BY_SIZE_AND_DATE: CompareBy = CompareBy {
        size: true,
        date: true,
        contents: false,
    };

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn two_folders_compare_with_a_plan_for_each_direction() {
        let d = tempfile::tempdir().unwrap();
        let (left, right) = (d.path().join("left"), d.path().join("right"));
        write(&left.join("a.txt"), "a");
        write(&right.join("b.txt"), "bb");
        write(&right.join("both.txt"), "old");
        let old = SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(right.join("both.txt"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        write(&left.join("both.txt"), "newer");
        let (rows, plans) =
            compare_pair(&left, &right, BY_SIZE_AND_DATE, (true, true), None).unwrap();
        assert_eq!(rows.len(), 3);
        let paths = |plan: &[SyncAction]| plan.iter().map(|a| a.path.clone()).collect::<Vec<_>>();
        assert_eq!(paths(&plans.left_to_right), ["a.txt", "both.txt"]);
        assert_eq!(paths(&plans.right_to_left), ["b.txt"]);
        assert_eq!(paths(&plans.both), ["a.txt", "b.txt", "both.txt"]);
        // One folder inside the other is refused: a sync would copy into itself.
        let inner = left.join("inner");
        std::fs::create_dir(&inner).unwrap();
        for (one, other) in [(&left, &inner), (&inner, &left)] {
            let refused =
                compare_pair(one, other, BY_SIZE_AND_DATE, (true, true), None).unwrap_err();
            assert_eq!(
                refused.message,
                "One folder is inside the other. Compare two folders side by side."
            );
        }
        // The same folder twice, in any case.
        let upper = PathBuf::from(left.display().to_string().to_uppercase());
        assert!(compare_pair(&left, &upper, BY_SIZE_AND_DATE, (true, true), None).is_err());
    }

    #[test]
    fn a_preview_is_applied_once_and_only_its_own() {
        let action = |path: &str| SyncAction {
            path: path.to_owned(),
            to_right: true,
            is_dir: false,
            replaces: false,
            items: 1,
            bytes: 1,
            from_seen: None,
            to_seen: None,
        };
        let mut kept = Some(Kept {
            id: 7,
            left: PathBuf::from(r"C:\l"),
            right: PathBuf::from(r"C:\r"),
            plans: SyncPlans {
                left_to_right: vec![action("a.txt")],
                right_to_left: Vec::new(),
                both: vec![action("a.txt")],
            },
            settles_both: true,
        });
        let stale = take_plan(&mut kept, 6, SyncDirection::LeftToRight).unwrap_err();
        assert_eq!(
            stale.message,
            "That comparison is out of date. Compare again."
        );
        let nothing = take_plan(&mut kept, 7, SyncDirection::RightToLeft).unwrap_err();
        assert_eq!(
            nothing.message,
            "Nothing to copy that way: the folders already agree."
        );
        let taken = take_plan(&mut kept, 7, SyncDirection::LeftToRight).unwrap();
        assert_eq!(
            (taken.left, taken.right),
            (PathBuf::from(r"C:\l"), PathBuf::from(r"C:\r"))
        );
        assert_eq!(taken.actions, [action("a.txt")]);
        // One way leaves the other side's changes: its time isn't the pair's last sync.
        assert!(!taken.settles);
        // Used up: applying it again would copy into what the first sync made.
        assert!(take_plan(&mut kept, 7, SyncDirection::LeftToRight).is_err());
    }

    #[test]
    fn a_folder_says_why_it_has_no_recycle_bin() {
        let d = tempfile::tempdir().unwrap();
        // The temporary folder is on this PC's fixed system drive, which has a bin.
        assert_eq!(bin_reason(d.path()), None);
        assert_eq!(
            bin_reason(Path::new(r"\\server\share\photos")).as_deref(),
            Some("network places have no recycle bin")
        );
    }

    #[test]
    fn only_both_ways_on_folders_left_agreeing_settles_the_pair() {
        let kept = |settles_both| {
            Some(Kept {
                id: 1,
                left: PathBuf::from(r"C:\l"),
                right: PathBuf::from(r"C:\r"),
                plans: SyncPlans {
                    left_to_right: Vec::new(),
                    right_to_left: Vec::new(),
                    both: vec![SyncAction {
                        path: "a.txt".to_owned(),
                        to_right: true,
                        is_dir: false,
                        replaces: false,
                        items: 1,
                        bytes: 1,
                        from_seen: None,
                        to_seen: None,
                    }],
                },
                settles_both,
            })
        };
        assert!(
            take_plan(&mut kept(true), 1, SyncDirection::Both)
                .unwrap()
                .settles
        );
        assert!(
            !take_plan(&mut kept(false), 1, SyncDirection::Both)
                .unwrap()
                .settles
        );
    }
}
