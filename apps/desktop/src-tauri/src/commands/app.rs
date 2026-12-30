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

/// Sent to the windows when exiting would cut a recording short: the front one asks
/// first (DESIGN Part II `exit.ask`).
#[derive(Debug, Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
pub struct ExitDuringRecording {
    pub paused: bool,
}

/// Whether an exit asks first because a recording runs: it `quits` Files during one
/// (paused or not), which would end the helper and cut the recording short.
pub fn asks_for_recording(quits: bool, recording: files_capture::RecordingState) -> bool {
    quits && recording.running
}

/// Asks before an exit during a recording; true when it asked (the exit waits for the
/// answer: "Stop it and exit", or Cancel).
pub fn ask_if_recording(app: &tauri::AppHandle, state: &AppState) -> bool {
    let recording = *state
        .recording
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !asks_for_recording(true, recording) {
        return false;
    }
    crate::window::bring_forward(app);
    let asked = ExitDuringRecording {
        paused: recording.paused,
    };
    if let Err(e) = asked.emit(app) {
        tracing::warn!(error = %e, "the windows weren't asked before exiting");
    }
    true
}

/// Waits until `has_stopped` says so, looking every `every`, for at most `longest`.
pub fn wait_for_stop(
    has_stopped: &dyn Fn() -> bool,
    longest: Duration,
    every: Duration,
) -> Result<(), IpcError> {
    let until = Instant::now() + longest;
    while !has_stopped() {
        if Instant::now() >= until {
            return Err(IpcError::new(
                ErrorCode::Busy,
                "The recording didn't stop in time, so Files stayed open to keep it.",
            ));
        }
        std::thread::sleep(every);
    }
    Ok(())
}

/// How long "Stop it and exit" waits for the recording to be finished and kept.
const RECORDING_STOP_WAIT: Duration = Duration::from_secs(15);

/// "Stop it and exit" (exit.ask): the recording stops and is kept, then Files quits as
/// Exit does (running jobs still ask). A refusal is the dialog's second face: "Files did
/// not exit" and why.
#[tauri::command(async)]
pub fn app_stop_recording_and_exit(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), IpcError> {
    let stopped = match state
        .helper
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
    {
        Some(helper) => helper.stop_recording(),
        None => Err(files_capture::CaptureRefusal::NotRunning),
    };
    stopped.map_err(|e| IpcError::new(ErrorCode::Internal, e.to_string()))?;
    wait_for_stop(
        &|| {
            !state
                .recording
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .running
        },
        RECORDING_STOP_WAIT,
        Duration::from_millis(100),
    )?;
    crate::commands::instance::quit(&app);
    Ok(())
}

/// Quits Files (`app.exit`); with jobs still running, or a recording, the window asks
/// first.
#[tauri::command]
pub fn app_exit(window: tauri::Window, state: tauri::State<'_, AppState>) -> Result<(), IpcError> {
    // Not Exit Files from the tray: a tray exit asked for earlier, then cancelled, is gone.
    state.tray_exit.store(false, Ordering::SeqCst);
    if ask_if_recording(window.app_handle(), &state) {
        return Ok(());
    }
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
    fn exit_during_recording_asks() {
        let running = files_capture::RecordingState {
            running: true,
            paused: false,
        };
        assert!(asks_for_recording(true, running));
        let paused = files_capture::RecordingState {
            running: true,
            paused: true,
        };
        assert!(asks_for_recording(true, paused), "paused still runs");
        assert!(!asks_for_recording(
            true,
            files_capture::RecordingState::default()
        ));
        assert!(
            !asks_for_recording(false, running),
            "another window stays open"
        );
    }

    #[test]
    fn stopping_a_recording_waits_for_it_to_end() {
        let polls = std::cell::Cell::new(0);
        // Ends on the third look: stopped.
        let ended = wait_for_stop(
            &|| {
                polls.set(polls.get() + 1);
                polls.get() >= 3
            },
            Duration::from_secs(5),
            Duration::from_millis(1),
        );
        assert!(ended.is_ok());
        // Never ends: Files says so and stays.
        let stuck = wait_for_stop(
            &|| false,
            Duration::from_millis(20),
            Duration::from_millis(1),
        )
        .unwrap_err();
        assert_eq!(
            stuck.message,
            "The recording didn't stop in time, so Files stayed open to keep it."
        );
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
