use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use files_core::{ErrorCode, IpcError};
use files_jobs::JobId;
use tauri::Manager;
use tauri_specta::Event;

use crate::AppState;
use crate::commands::ops::RunningJob;

/// The folder a new pane starts in: your profile folder, as in Explorer.
#[tauri::command]
pub fn app_home() -> Result<String, IpcError> {
    std::env::var("USERPROFILE").map_err(|_| {
        IpcError::new(
            ErrorCode::NotFound,
            "Windows didn't say where your profile folder is.",
        )
    })
}

/// Sent to a window when quitting would stop jobs still running: it asks first.
#[derive(Debug, Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct QuitAsked {
    pub jobs: u32,
}

/// Whether a close or an exit asks first (final review I8): it `quits` Files while jobs
/// still run, and nobody has said to quit anyway.
pub fn asks_before_quitting(quits: bool, jobs_running: usize, confirmed: bool) -> bool {
    quits && jobs_running > 0 && !confirmed
}

/// Tells `window` to ask whether to quit with `jobs` running.
pub fn ask_before_quitting(window: &tauri::Window, jobs: usize) {
    let asked = QuitAsked {
        jobs: u32::try_from(jobs).unwrap_or(u32::MAX),
    };
    if let Err(e) = asked.emit_to(window, window.label()) {
        tracing::warn!(error = %e, "the window wasn't asked before quitting");
    }
}

/// Quits Files (`app.exit`); with jobs still running, the window asks first.
#[tauri::command]
pub fn app_exit(window: tauri::Window, state: tauri::State<'_, AppState>) -> Result<(), IpcError> {
    // Not Exit Files from the tray: a tray exit asked for earlier, then cancelled, is gone.
    state.tray_exit.store(false, Ordering::SeqCst);
    let running = state.running_jobs.list().len();
    if asks_before_quitting(true, running, state.quit_anyway.load(Ordering::SeqCst)) {
        ask_before_quitting(&window, running);
        return Ok(());
    }
    tracing::info!("exit requested");
    window.app_handle().exit(0);
    Ok(())
}

/// How long Quit anyway waits for stopped batch renames to put their items back.
const PUT_BACK_WAIT: Duration = Duration::from_secs(10);

/// The running jobs Quit anyway stops and waits for before Files ends: batch renames,
/// whose items wait under temporary names until a stop puts them back (final review B).
pub fn put_back_before_quitting(running: &[RunningJob]) -> Vec<JobId> {
    running
        .iter()
        .filter(|r| r.word == "Rename")
        .map(|r| r.progress.job)
        .collect()
}

/// Quit anyway: a batch rename stops first and puts its items back under their names
/// (for at most PUT_BACK_WAIT); the other jobs stop where they are.
#[tauri::command(async)]
pub fn app_quit_anyway(app: tauri::AppHandle, state: tauri::State<'_, AppState>) {
    state.quit_anyway.store(true, Ordering::SeqCst);
    let renames = put_back_before_quitting(&state.running_jobs.list());
    for job in &renames {
        state.jobs.cancel(*job);
    }
    let until = Instant::now() + PUT_BACK_WAIT;
    while Instant::now() < until
        && state
            .running_jobs
            .list()
            .iter()
            .any(|r| renames.contains(&r.progress.job))
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    tracing::info!("exit requested with jobs running");
    app.exit(0);
}

#[cfg(test)]
mod quit_tests {
    use super::*;

    #[test]
    fn quit_anyway_waits_only_for_batch_renames() {
        let running = |word: &str, job: u64| {
            let progress: files_jobs::JobProgress = serde_json::from_value(serde_json::json!({
                "job": job, "seq": 1, "state": "running", "itemsDone": 0, "itemsTotal": 0,
                "bytesDone": 0, "bytesTotal": 0, "current": null, "question": null,
                "error": null, "summary": null, "listed": [], "listedMore": 0
            }))
            .unwrap();
            crate::commands::ops::RunningJob {
                word: word.to_owned(),
                progress,
            }
        };
        // A copy stops where it is; a batch rename first puts its items back.
        let jobs = [
            running("Copy", 1),
            running("Rename", 2),
            running("Rename", 3),
        ];
        assert_eq!(
            put_back_before_quitting(&jobs),
            [files_jobs::JobId(2), files_jobs::JobId(3)]
        );
        assert_eq!(put_back_before_quitting(&jobs[..1]), []);
    }

    #[test]
    fn quitting_with_jobs_running_asks_first() {
        assert!(asks_before_quitting(true, 2, false));
        assert!(!asks_before_quitting(true, 2, true), "told to quit anyway");
        assert!(!asks_before_quitting(true, 0, false), "nothing running");
        assert!(
            !asks_before_quitting(false, 2, false),
            "another window stays open"
        );
    }
}
